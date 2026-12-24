//! `remote` 的测试：目录名的推导、远程列表的解析，以及在真实仓库中的初始化、克隆和远程管理。

use super::super::tests::fixtures::{Template, copy_template, remove_repo};
use super::super::tests::{git_with_shell, real_git};
use super::*;

#[test]
fn dir_names_come_from_the_last_part_of_the_address() {
    for (url, name) in [
        ("https://github.com/a/repo.git", "repo"),
        ("https://github.com/a/repo", "repo"),
        ("https://github.com/a/repo/", "repo"),
        ("git@github.com:a/repo.git", "repo"),
        ("git@host:repo.git", "repo"),
        ("/srv/git/repo.git", "repo"),
        (r"C:\git\repo.git", "repo"),
    ] {
        assert_eq!(repository_dir_name(url).as_deref(), Some(name), "{url}");
    }
}

/// 目录名必须是本机上单独的一个名称：克隆时拼接到所选的位置后，不能指向该位置之外，也不能
/// 被 `git` 当作选项。
#[test]
fn addresses_without_a_usable_name_give_none() {
    for url in [
        "",
        "..",
        "https://host/..",
        "https://host/.git",
        "x/--upload-pack=y",
    ] {
        assert_eq!(repository_dir_name(url), None, "{url}");
    }
    // Windows 上 `C:foo` 是驱动器上的相对路径；末尾的点和空格会被系统去掉。
    for (name, unix, windows) in [
        ("repo", true, true),
        ("a/b", false, false),
        (r"a\b", false, false),
        ("..", false, false),
        ("-x", false, false),
        ("C:foo", true, false),
        ("a<b", true, false),
        ("repo.", true, false),
        ("repo ", true, false),
    ] {
        let valid = if cfg!(windows) { windows } else { unix };
        assert_eq!(valid_dir_name(name), valid, "{name}");
    }
}

/// 各阶段按出现的先后合成总进度，只增不减；远端主机上的阶段不计入，截在多字节字符中间的
/// 输出等下一段读到后再解码。
#[test]
fn clone_progress_combines_the_phases() {
    let mut progress = CloneProgress::default();
    assert!(!progress.feed(b"remote: Counting objects: 100% (5/5), done.\n"));
    assert_eq!(progress.percent(), None);
    // 接收对象占 80 个百分点。
    assert!(progress.feed(b"Receiving objects:  50% (1/2)\r"));
    assert_eq!(progress.percent(), Some(40));
    assert!(!progress.feed(b"Receiving objects:  50% (1/2), 1.00 MiB | 2.00 MiB/s\r"));
    progress.feed(b"Receiving objects: 100% (2/2), done.\n");
    assert_eq!(progress.percent(), Some(80));
    // 第二个阶段从 80 开始，按用户的语言输出时同样识别。
    let text = "解析差异中:  40% (2/5)\r".as_bytes();
    assert!(!progress.feed(&text[..4]));
    assert!(progress.feed(&text[4..]));
    assert_eq!(progress.percent(), Some(86));
    progress.feed(b"Updating files: 100% (3/3), done.\n");
    assert_eq!(progress.percent(), Some(100));
}

/// 进度以回车改写的行只按最后的内容计：结论和失败原因都不夹带中途的进度。
#[test]
fn progress_lines_count_only_their_last_part() {
    let done = b"Receiving objects:  50% (1/2)\rReceiving objects: 100% (2/2), done.\n";
    assert_eq!(summary(done), "Receiving objects: 100% (2/2), done.");
    let failed = b"Receiving objects:  10%\rReceiving objects:  20%\r\nfatal: early EOF\n";
    assert_eq!(failure(failed), "early EOF");
    let ssh_denied = b"git@github.com: Permission denied (publickey).\n\
        fatal: Could not read from remote repository.\n\n\
        Please make sure you have the correct access rights\n";
    assert_eq!(
        failure(ssh_denied),
        "git@github.com: Permission denied (publickey). (Could not read from remote repository.)"
    );
    let host_key =
        b"Host key verification failed.\nfatal: Could not read from remote repository.\n";
    assert_eq!(
        failure(host_key),
        "Host key verification failed. (Could not read from remote repository.)"
    );
}

#[test]
fn remote_crud_and_publish_helpers_work_on_real_repo() {
    let Some(git) = real_git() else { return };
    let dir = crate::test_util::scratch("remote-crud");
    let root = inlay_config::files::canonicalize(&dir).unwrap();
    let cancel = Cancel::default();
    git.init(&root).unwrap();
    assert!(!git.has_commits(&root, &cancel));

    // 添加、改地址、重命名、移除远程。
    git.remote_add(&root, "origin", "https://example.com/a/b.git")
        .unwrap();
    git.remote_set_url(&root, "origin", "https://example.com/a/c.git")
        .unwrap();
    git.remote_rename(&root, "origin", "upstream").unwrap();
    let remotes = git.remote_list(&root, &cancel).unwrap();
    assert_eq!(
        remotes,
        vec![Remote {
            name: "upstream".into(),
            url: "https://example.com/a/c.git".into(),
        }]
    );
    git.remote_remove(&root, "upstream").unwrap();
    assert!(git.remote_list(&root, &cancel).unwrap().is_empty());

    // 候选文件截断与 `.gitignore` 过滤。
    std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    std::fs::write(root.join("a.txt"), "1").unwrap();
    std::fs::write(root.join("b.txt"), "2").unwrap();
    std::fs::write(root.join("c.txt"), "3").unwrap();
    std::fs::write(root.join("debug.log"), "ignored").unwrap();

    let (files, truncated) = git.publish_candidates(&root, 2, &cancel).unwrap();
    assert_eq!(files.len(), 2);
    assert!(truncated);

    let filtered = git.filter_unignored(
        &root,
        &[root.join("a.txt"), root.join("debug.log")],
        &cancel,
    );
    assert_eq!(filtered, vec![root.join("a.txt")]);

    commit_first(&git, &root);
    assert!(git.has_commits(&root, &cancel));
    let _ = remove_repo(&dir);
}

#[test]
fn a_repository_can_be_created_cloned_and_given_remotes() {
    let Some(git) = git_with_shell(Shell::with_vars(std::env::vars_os().collect())) else {
        return;
    };
    let dir = crate::test_util::scratch("remote");
    let root = inlay_config::files::canonicalize(&dir).unwrap();
    let source = root.join("source");
    std::fs::create_dir(&source).unwrap();
    git.init(&source).unwrap();
    assert!(source.join(".git").exists());
    commit_first(&git, &source);

    // 克隆后配置了指向来源的 `origin`。
    let cancel = Cancel::default();
    git.clone_repository(&root, source.to_str().unwrap(), "copy", &cancel, |_| {})
        .unwrap();
    let copy = root.join("copy");
    let remotes = git.remote_list(&copy, &cancel).unwrap();
    assert_eq!(remotes[0].name, "origin");
    assert_eq!(git.default_remote(&copy).unwrap(), "origin");

    // 目标目录不为空时由 `git` 报错，不覆盖其中的内容。
    let url = source.to_str().unwrap();
    assert!(
        git.clone_repository(&root, url, "copy", &cancel, |_| {})
            .is_err()
    );
    assert!(copy.join(".git").exists());

    // 取消时删除写了一部分的目录：原本不存在的整个删除，原本为空的保留为空目录。
    let cancelled = Cancel::default();
    cancelled.cancel();
    assert!(
        git.clone_repository(&root, url, "gone", &cancelled, |_| {})
            .is_err()
    );
    assert!(!root.join("gone").exists());
    std::fs::create_dir(root.join("empty")).unwrap();
    assert!(
        git.clone_repository(&root, url, "empty", &cancelled, |_| {})
            .is_err()
    );
    assert_eq!(std::fs::read_dir(root.join("empty")).unwrap().count(), 0);

    // 只有其他名称的远程时使用第一个；没有远程时报错。
    git.operate(&copy, &["remote", "rename", "--", "origin", "up"])
        .unwrap();
    assert_eq!(git.default_remote(&copy).unwrap(), "up");
    git.operate(&copy, &["remote", "remove", "up"]).unwrap();
    assert!(git.default_remote(&copy).is_err());
    let _ = remove_repo(&dir);
}

/// `ext` 协议能运行任意命令，克隆时必须被拒绝。
#[test]
fn cloning_refuses_the_ext_protocol() {
    let Some(git) = git_with_shell(Shell::with_vars(std::env::vars_os().collect())) else {
        return;
    };
    let dir = crate::test_util::scratch("remote-ext");
    let root = inlay_config::files::canonicalize(&dir).unwrap();
    let marker = root.join("ran");
    let url = format!("ext::sh -c touch% {}", marker.display());
    let cancel = Cancel::default();
    assert!(
        git.clone_repository(&root, &url, "copy", &cancel, |_| {})
            .is_err()
    );
    assert!(!marker.exists());
    let _ = remove_repo(&dir);
}

/// 回归：远程名来自仓库配置，以 `-` 开头时不能被当成 `git push` 的选项，否则能运行任意命令。
#[cfg(unix)]
#[test]
fn a_remote_name_is_never_parsed_as_an_option() {
    let Some(git) = git_with_shell(Shell::with_vars(std::env::vars_os().collect())) else {
        return;
    };
    let dir = crate::test_util::scratch("remote-option");
    let root = inlay_config::files::canonicalize(&dir).unwrap();
    first_commit(&root);
    git.operate(&root, &["tag", "x"]).unwrap();

    // `--receive-pack` 被当成选项时，`refs/tags/x` 成了要推送到的本地仓库，脚本随之运行。
    let script = root.join("evil");
    inlay_backend::testing::write_script(&script, "#!/bin/sh\ntouch ran\n");
    git.operate(&root, &["init", "--bare", "refs/tags/x"])
        .unwrap();
    let key = "remote.--receive-pack=./evil.url";
    git.operate(&root, &["config", key, "/nonexistent"])
        .unwrap();
    assert_eq!(git.default_remote(&root).unwrap(), "--receive-pack=./evil");

    assert!(git.push_tag(&root, "x").is_err());
    assert!(git.delete_remote_tag(&root, "x").is_err());
    assert!(!root.join("ran").exists());
    let _ = remove_repo(&dir);
}

#[test]
fn a_tag_can_be_pushed_and_deleted_from_the_remote() {
    let Some(git) = git_with_shell(Shell::with_vars(std::env::vars_os().collect())) else {
        return;
    };
    let dir = crate::test_util::scratch("remote-tag");
    let root = inlay_config::files::canonicalize(&dir).unwrap();
    let source = root.join("source");
    std::fs::create_dir(&source).unwrap();
    first_commit(&source);
    git.operate(&source, &["tag", "x"]).unwrap();
    git.operate(&root, &["init", "--bare", "bare"]).unwrap();
    let bare = root.join("bare");
    let url = bare.to_str().unwrap();
    git.operate(&source, &["remote", "add", "--", "origin", url])
        .unwrap();

    let exists = || {
        git.operate(&bare, &["rev-parse", "--verify", "refs/tags/x"])
            .is_ok()
    };
    assert!(!exists());
    git.push_tag(&source, "x").unwrap();
    assert!(exists());
    git.delete_remote_tag(&source, "x").unwrap();
    assert!(!exists());
    let _ = remove_repo(&dir);
}

fn first_commit(root: &Path) {
    copy_template(root, Template::FirstCommit, |dir| {
        let git = real_git().unwrap();
        git.init(dir).unwrap();
        commit_first(&git, dir);
    });
}

fn commit_first(git: &Git, root: &Path) {
    let commit = [
        "-c",
        "maintenance.auto=false",
        "-c",
        "gc.auto=0",
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-m",
        "first",
    ];
    git.operate(root, &commit).unwrap();
}

#[test]
fn initial_selection_excludes_previously_staged_paths_and_keeps_their_index() {
    let Some(git) = real_git() else { return };
    let dir = crate::test_util::scratch("publish-selection");
    let root = inlay_config::files::canonicalize(&dir).unwrap();
    let cancel = Cancel::default();
    git.init(&root).unwrap();
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
    ] {
        git.operate(&root, &["config", key, value]).unwrap();
    }
    let secret = root.join("private.txt");
    let readme = root.join("README.md");
    let literal = root.join("[ab].txt");
    let other = root.join("a.txt");
    for file in [&secret, &readme, &literal, &other] {
        std::fs::write(file, "initial").unwrap();
    }
    git.stage(&root, &[secret.clone(), other.clone()]).unwrap();
    std::fs::write(&secret, "new worktree").unwrap();
    assert!(git.commit_initial_selection(&root, &[], &cancel).is_err());
    let folder = root.join("now-a-folder");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("unselected"), "never publish").unwrap();
    assert!(
        git.commit_initial_selection(&root, &[folder], &cancel)
            .is_err()
    );
    assert!(!git.has_commits(&root, &cancel));
    let oid = git
        .commit_initial_selection(&root, &[readme.clone(), literal.clone()], &cancel)
        .unwrap();
    assert_eq!(git.status(&root, &cancel).unwrap().oid, Some(oid.clone()));
    let bare = root.join("peer.git");
    git.operate(&root, &["init", "--bare", "peer.git"]).unwrap();
    git.remote_add(&root, "origin", bare.to_str().unwrap())
        .unwrap();
    assert!(git.publish_checked_commit(&root, "1234").is_err());
    git.publish_checked_commit(&root, &oid).unwrap();
    assert_eq!(
        git.operate(&root, &["rev-parse", "@{upstream}"]).unwrap(),
        oid
    );
    let out = Command::new("git")
        .arg("-C")
        .arg(&bare)
        .args(["ls-tree", "--name-only", &oid])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["README.md", "[ab].txt"]
    );
    for path in [&secret, &other] {
        assert_eq!(git.head_content(&root, path, &cancel).unwrap(), None);
        assert_eq!(
            git.index_content(&root, path, &cancel).unwrap(),
            Some(b"initial".to_vec())
        );
    }
    for path in [&readme, &literal] {
        assert_eq!(
            git.head_content(&root, path, &cancel).unwrap(),
            Some(b"initial".to_vec())
        );
    }
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "new worktree");
    assert!(
        git.commit_initial_selection(&root, &[secret], &cancel)
            .is_err()
    );
    let _ = remove_repo(&dir);
}
