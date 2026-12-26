//! 写提交信息时的辅助的测试：提交过的信息、首行提示、提交前检查 TODO、共同作者。

use super::*;
use crate::app::input::context_menu::{MenuCommand, MenuEntry, MenuTarget};

/// 最近一次提交的完整信息。
fn last_message(root: &Path) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "-1", "--format=%B"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// 勾上全部更改并写好提交信息 `message`。
fn ready_to_commit(app: &mut App, message: &str) {
    let entries = app.git.status.iter().flat_map(|s| &s.entries);
    let paths: Vec<PathBuf> = entries.map(|e| e.path.clone()).collect();
    app.stage_paths(&paths, true);
    app.poll_commit();
    app.git.commit.message.set_text(message);
}

/// 提交过的信息记在状态文件里：换仓库（提交视图重建）后在空的信息框里按 `↑` 翻到它，提交按钮
/// 的菜单里也列着它，选了填回信息框。
#[test]
fn commit_messages_are_remembered_and_offered_again() {
    let Some((mut app, root)) = git_app("git-message-history", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    ready_to_commit(&mut app, "修复登录\n\n说明原因");
    app.git_commit();
    app.poll_commit();
    assert_eq!(app.state.commit_messages, ["修复登录\n\n说明原因"]);

    // 提交视图重建后输入历史是空的；按 `↑` 时从状态文件里取回。
    app.git.commit = Default::default();
    app.focus = Focus::CommitMessage;
    assert!(app.commit_message_key(&Key::Named(NamedKey::ArrowUp), false, false));
    assert_eq!(app.git.commit.message.text(), "修复登录\n\n说明原因");

    // 提交按钮的菜单：「最近的提交信息」里第一条的标题是首行，下一行小字是正文。
    app.git.commit.message.set_text("");
    let label = app
        .compose_menu_label(MenuCommand::CommitMessage(0))
        .unwrap();
    assert_eq!(label.title, "修复登录");
    assert_eq!(label.subtitle.as_deref(), Some("说明原因"));
    // 工作区干净时主按钮用于配置远程，仍可通过「⋯」里的提交菜单取回记录。
    app.open_context_menu(MenuTarget::CommitMore, (0.0, 0.0));
    app.run_menu_command(MenuCommand::CommitMessage(0));
    assert_eq!(app.git.commit.message.text(), "修复登录\n\n说明原因");
    std::fs::write(root.join("next.txt"), "next").unwrap();
    app.git_refresh();
    app.git.commit.message.set_text("");
    app.open_context_menu(MenuTarget::CommitButton, (0.0, 0.0));
    app.run_menu_command(MenuCommand::CommitMessage(0));
    assert_eq!(app.git.commit.message.text(), "修复登录\n\n说明原因");
    let _ = std::fs::remove_dir_all(&root);
}

/// 「提交并推送」确认之后没有提交成（信息已被清空）：推送的意图不留给下一次提交。
#[test]
fn a_commit_and_push_that_never_starts_leaves_no_push_behind() {
    let Some((mut app, root)) = git_app("git-push-intent", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.open_context_menu(MenuTarget::CommitButton, (0.0, 0.0));
    app.run_menu_command(MenuCommand::CommitCheckTodo);
    std::fs::write(root.join("src/main.rs"), "fn main() {} // TODO: 加日志\n").unwrap();
    app.git_refresh();
    ready_to_commit(&mut app, "带 TODO");
    app.confirm_commit_and_push();
    press_alert(&mut app, 0);
    assert!(app.overlays.alert.is_some());
    assert!(app.git.commit.pushes_after());
    app.git.commit.message.set_text("");
    press_alert(&mut app, 0);
    app.poll_commit();
    assert_eq!(last_message(&root), "first");
    assert!(!app.git.commit.pushes_after());
    let _ = std::fs::remove_dir_all(&root);
}

/// 开着提交前检查时，新增的内容里有 TODO 先确认：取消不提交，仍然提交才提交；没有 TODO 时
/// 直接提交。
#[test]
fn new_todos_are_confirmed_before_committing() {
    let Some((mut app, root)) = git_app("git-check-todo", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.open_context_menu(MenuTarget::CommitButton, (0.0, 0.0));
    app.run_menu_command(MenuCommand::CommitCheckTodo);
    assert!(app.state.commit_check_todo);
    std::fs::write(root.join("src/main.rs"), "fn main() {} // TODO: 加日志\n").unwrap();
    app.git_refresh();
    ready_to_commit(&mut app, "带 TODO");
    app.git_commit();
    let alert = app.overlays.alert.as_ref().expect("有 TODO 时先确认");
    assert!(alert.message.contains('1'), "{}", alert.message);
    press_alert(&mut app, 1);
    app.poll_commit();
    assert_eq!(last_message(&root), "first");

    app.git_commit();
    press_alert(&mut app, 0);
    app.poll_commit();
    assert_eq!(last_message(&root), "带 TODO");

    // 没有新增 TODO：不问，直接提交。
    std::fs::write(root.join("src/main.rs"), "fn main() { run(); }\n").unwrap();
    app.git_refresh();
    ready_to_commit(&mut app, "没有 TODO");
    app.git_commit();
    app.poll_commit();
    assert!(app.overlays.alert.is_none());
    assert_eq!(last_message(&root), "没有 TODO");
    let _ = std::fs::remove_dir_all(&root);
}

/// 提交前格式化：开着时要提交的文件先用格式化工具整理再提交，关着时
/// 照原样提交。提交前修复同时开着时先修复、再格式化，其中一步失败时照原样提交。
#[cfg(unix)]
#[test]
fn files_are_reformatted_before_committing() {
    let Some((mut app, root)) = git_app("git-reformat", false) else {
        return;
    };
    let committed = |path: &str| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["show", &format!("HEAD:{path}")])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // 用户设置里的命令不用询问；把小写换成大写，看得出整理过。
    let command = "tr a-z A-Z".to_owned();
    app.config
        .format_commands
        .insert("rust".to_owned(), command);
    app.run_action(Action::ShowCommit);
    app.open_context_menu(MenuTarget::CommitButton, (0.0, 0.0));
    app.run_menu_command(MenuCommand::CommitReformat);
    assert!(app.state.commit_reformat && app.menu_checked(MenuCommand::CommitReformat));

    ready_to_commit(&mut app, "整理暂存文件");
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), "整理暂存文件");
    assert_eq!(committed("src/main.rs"), "FN MAIN() {}\n");
    assert_eq!(committed("src/new.rs"), "\n");
    assert_eq!(
        std::fs::read_to_string(root.join("src/main.rs")).unwrap(),
        "FN MAIN() {}\n"
    );

    // 暂存视图：整个暂存的文件整理后重新暂存，提交的是整理过的内容。
    std::fs::write(root.join("src/main.rs"), "fn other() {}\n").unwrap();
    git_in(&root, &["add", "src/main.rs"]);
    app.git_refresh();
    app.git.commit.message.set_text("暂存视图");
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), "暂存视图");
    assert_eq!(committed("src/main.rs"), "FN OTHER() {}\n");

    // 关掉以后照原样提交。
    app.run_commit_menu_command(MenuCommand::CommitReformat);
    std::fs::write(root.join("src/main.rs"), "fn third() {}\n").unwrap();
    git_in(&root, &["add", "src/main.rs"]);
    app.git_refresh();
    app.git.commit.message.set_text("原样");
    app.git_commit();
    app.poll_commit();
    assert_eq!(committed("src/main.rs"), "fn third() {}\n");

    // 修复只认小写的 `fn`：先格式化就改不到，看得出先后。
    let fix = "sed s/fn/pubfn/".to_owned();
    app.config.fix_commands.insert("rust".to_owned(), fix);
    app.run_commit_menu_command(MenuCommand::CommitFix);
    app.run_commit_menu_command(MenuCommand::CommitReformat);
    std::fs::write(root.join("src/main.rs"), "fn fourth() {}\n").unwrap();
    git_in(&root, &["add", "src/main.rs"]);
    app.git_refresh();
    app.git.commit.message.set_text("修复");
    app.git_commit();
    app.poll_commit();
    assert_eq!(committed("src/main.rs"), "PUBFN FOURTH() {}\n");
    // 修复之后格式化失败：修复的结果也不写下，文件照原样提交。
    app.config
        .format_commands
        .insert("rust".to_owned(), "false".to_owned());
    std::fs::write(root.join("src/main.rs"), "fn fifth() {}\n").unwrap();
    git_in(&root, &["add", "src/main.rs"]);
    app.git_refresh();
    app.git.commit.message.set_text("修复失败");
    app.git_commit();
    app.poll_commit();
    assert_eq!(committed("src/main.rs"), "fn fifth() {}\n");
    let _ = std::fs::remove_dir_all(&root);
}

/// 暂存视图里提交前格式化只整理磁盘上与暂存区相同的文件：没有暂存的修改（磁盘上的、编辑器里
/// 还没保存的）不会被带进提交；工具失败时照原样提交并说明。
#[cfg(unix)]
#[test]
fn reformatting_staged_files_leaves_unstaged_edits_out() {
    let Some((mut app, root)) = git_app("git-reformat-staged", false) else {
        return;
    };
    let committed = |path: &str| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["show", &format!("HEAD:{path}")])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let main = root.join("src/main.rs");
    let command = "tr a-z A-Z".to_owned();
    app.config
        .format_commands
        .insert("rust".to_owned(), command);
    app.run_action(Action::ShowCommit);
    app.run_commit_menu_command(MenuCommand::CommitReformat);

    // 暂存之后磁盘上又改了，状态还没有刷新：照暂存的内容提交，磁盘上的修改留着。
    std::fs::write(&main, "fn staged() {}\n").unwrap();
    git_in(&root, &["add", "-A"]);
    app.git_refresh();
    std::fs::write(&main, "fn staged() {}\nfn later() {}\n").unwrap();
    app.git.commit.message.set_text("磁盘上改过");
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), "磁盘上改过");
    assert_eq!(committed("src/main.rs"), "fn staged() {}\n");
    let on_disk = std::fs::read_to_string(&main).unwrap();
    assert_eq!(on_disk, "fn staged() {}\nfn later() {}\n");

    // 编辑器里有未保存的修改：不保存、不整理，照暂存的内容提交。
    git_in(&root, &["add", "-A"]);
    app.open_path(&main);
    app.git_refresh();
    app.run(inlay_editor::Command::Insert("// 还没存\n".into()));
    std::fs::write(root.join("src/new.rs"), "fn fresh() {}\n").unwrap();
    git_in(&root, &["add", "-A"]);
    app.git_refresh();
    app.git.commit.message.set_text("没有保存");
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), "没有保存");
    assert_eq!(committed("src/main.rs"), on_disk);
    assert_eq!(committed("src/new.rs"), "FN FRESH() {}\n");
    assert!(app.editor.active().unwrap().is_dirty());
    assert_eq!(std::fs::read_to_string(&main).unwrap(), on_disk);

    // 工具失败：照原样提交，并说明有文件没能格式化。
    let failing = "false".to_owned();
    app.config
        .format_commands
        .insert("rust".to_owned(), failing);
    std::fs::write(root.join("src/new.rs"), "fn again() {}\n").unwrap();
    git_in(&root, &["add", "src/new.rs"]);
    app.git_refresh();
    app.git.commit.message.set_text("工具失败");
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), "工具失败");
    assert_eq!(committed("src/new.rs"), "fn again() {}\n");
    let said = app.notices.text().map(str::to_owned).unwrap_or_default();
    assert!(said.contains("未能格式化"), "{said}");
    let _ = std::fs::remove_dir_all(&root);
}

/// 「提交并同步」：确认后提交，再与上游同步：上游的新提交先拉下来，本地的提交再推上去。
#[test]
fn commit_and_sync_pulls_then_pushes() {
    let dir = sample_folder("git-commit-and-sync");
    let (work, other) = (dir.join("work"), dir.join("other"));
    let git = |at: &Path, args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(at)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let made = git(&dir, &["init", "-q", "--bare", "-b", "main", "bare.git"])
        && git(&dir, &["clone", "-q", "bare.git", "work"])
        && git(&work, &["commit", "-q", "--allow-empty", "-m", "first"])
        && git(&work, &["push", "-q", "-u", "origin", "main"])
        && git(&dir, &["clone", "-q", "bare.git", "other"])
        && git(&other, &["commit", "-q", "--allow-empty", "-m", "upstream"])
        && git(&other, &["push", "-q", "origin", "main"]);
    let configured = ["user.name=t", "user.email=t@t", "pull.rebase=true"]
        .iter()
        .all(|kv| {
            let (key, value) = kv.split_once('=').unwrap();
            git(&work, &["config", key, value])
        });
    if !made || !configured {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    std::fs::write(work.join("a.txt"), "a\n").unwrap();
    let mut app = app_with(&work, false);
    app.settings_toggle(Setting::GitModule);
    if git_unusable(&app) {
        return;
    }
    app.git_refresh();
    git_wait(&mut app, |app| app.git.settled_for_test());
    app.run_action(Action::ShowCommit);
    ready_to_commit(&mut app, "本地的提交");
    let menu = app.commit_button_menu();
    assert!(menu.contains(&MenuEntry::Item(MenuCommand::CommitSync, true)));
    app.open_context_menu(MenuTarget::CommitButton, (0.0, 0.0));
    app.run_menu_command(MenuCommand::CommitSync);
    // 提交完成后才询问如何同步。
    git_wait(&mut app, |app| {
        app.overlays.alert.is_some() || app.overlays.form_dialog.is_some()
    });
    press_alert(&mut app, 0);
    let pushed = || {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir.join("bare.git"))
            .args(["log", "--format=%s", "main"])
            .output()
            .unwrap();
        (String::from_utf8_lossy(&out.stdout).lines())
            .map(str::to_owned)
            .collect::<Vec<String>>()
    };
    // 提交、拉取和推送依次在后台进行：等到远端出现这次提交，最长 10 秒。
    let want = ["本地的提交", "upstream", "first"];
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while pushed() != want && std::time::Instant::now() < deadline {
        app.poll_commit();
        app.poll_branch_ops();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(pushed(), want);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn legacy_generation_settings_cannot_send_a_commit() {
    use crate::keymap::{Context, KeyCode, Lookup, Mods, Stroke};
    let Some((mut app, root)) = git_app("git-legacy-commit", false) else {
        return;
    };
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let path = root.join(".git/config.json");
    let legacy = r#"{"git":{"enabled":true,"generateCommitMessage":true},"ai":{"baseUrl":"http://TEST","model":"m"},"keyboard":{"shortcuts":{"gitGenerateCommitMessage":["ctrl+alt+shift+9"]}}}"#;
    fs::write(
        &path,
        legacy.replace("TEST", &server.local_addr().unwrap().to_string()),
    )
    .unwrap();
    let (config, problems) = inlay_config::Config::load_from(&path);
    assert!(problems.is_empty());
    assert_eq!(config.git_enabled, Some(true));
    assert_eq!(
        inlay_config::Config::reload_from(&path),
        Some((config, vec![]))
    );
    app.store.config_path = Some(root.join(".git/active.json"));
    app.import_settings(&path);
    assert!(Action::from_id("gitGenerateCommitMessage").is_none());
    let key = Stroke {
        key: KeyCode::Char('9'),
        mods: Mods::CTRL | Mods::ALT | Mods::SHIFT,
    };
    assert!(!matches!(
        crate::keymap::lookup(&crate::keymap::current(), key, None, Context::Editor),
        Lookup::Run(_)
    ));
    app.run_action(Action::ShowCommit);
    ready_to_commit(&mut app, "manual");
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), "manual");
    assert_eq!(server.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    let _ = fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn reformatting_does_not_overwrite_edits_made_while_the_tool_runs() {
    let Some((mut app, root)) = git_app("git-reformat-race", false) else {
        return;
    };
    let main = root.join("src/main.rs");
    app.run_action(Action::ShowCommit);
    app.stage_paths(std::slice::from_ref(&main), true);
    app.poll_commit();
    app.git.commit.message.set_text("保留整理期间的编辑");
    let script = root.join("format.sh");
    std::fs::write(
        &script,
        format!("echo later > '{}'\ntr a-z A-Z\n", main.display()),
    )
    .unwrap();
    app.config
        .format_commands
        .insert("rust".to_owned(), format!("sh '{}'", script.display()));
    app.run_commit_menu_command(MenuCommand::CommitReformat);
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), "保留整理期间的编辑");
    assert_eq!(std::fs::read_to_string(&main).unwrap(), "later\n");
    let committed = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["show", "HEAD:src/main.rs"])
        .output()
        .unwrap();
    assert_eq!(committed.stdout, b"fn main() {}\n");
    let _ = std::fs::remove_dir_all(root);
}

fn revision(repo: &Path, name: &str) -> String {
    let out = Command::new(git_program())
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--verify", name])
        .output()
        .unwrap();
    assert!(out.status.success(), "{name}: {:?}", out.stderr);
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn only_the_committed_repository_is_pushed_or_synced() {
    let Some((mut app, a, b)) = super::others::two_repositories("git-other-only-publish", false)
    else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let remote_a = temp.path().join("a.git");
    let remote_b = temp.path().join("b.git");
    for (repo, remote) in [(&a, &remote_a), (&b, &remote_b)] {
        let url = remote.to_str().unwrap();
        git_in(repo, &["init", "-q", "--bare", "-b", "main", url]);
        git_in(repo, &["remote", "add", "origin", url]);
        git_in(repo, &["push", "-q", "-u", "origin", "main"]);
    }
    let remote_before = revision(&remote_a, "HEAD");
    git_in(&a, &["commit", "--allow-empty", "-qm", "private"]);
    let private = revision(&a, "HEAD");
    git_in(&b, &["branch", "-m", "topic"]);
    git_in(&b, &["branch", "--unset-upstream"]);
    git_in(&b, &["add", "src/main.rs"]);
    app.run_action(Action::ShowCommit);
    app.run_commit_menu_command(MenuCommand::CommitAllRepositories);
    app.git_refresh();
    app.git_read_summaries();
    app.poll_git();
    assert_eq!(app.git.root.as_ref(), Some(&a));
    app.git.commit.message.set_text("publish-b");
    app.run_commit_menu_command(MenuCommand::CommitPush);
    let detail = &app.overlays.alert.as_ref().unwrap().detail;
    assert!(detail.contains("b · topic · 1"), "{detail}");
    assert!(!detail.contains("main"), "{detail}");
    shoot_if_asked(&mut app, "commit-only-b");
    press_alert(&mut app, 0);
    app.poll_commit();
    app.poll_branch_ops();
    assert_eq!(last_message(&b), "publish-b");
    assert_eq!(
        revision(&remote_b, "refs/heads/topic"),
        revision(&b, "HEAD")
    );
    assert_eq!(revision(&a, "HEAD"), private);
    assert_eq!(revision(&remote_a, "HEAD"), remote_before);

    // A 的旧提交数只在 A 也被纳入范围时显示。取消后不推送。
    git_in(&a, &["add", "src/main.rs"]);
    app.git_refresh();
    app.git.commit.message.set_text("cancel-a");
    app.run_commit_menu_command(MenuCommand::CommitPush);
    let detail = &app.overlays.alert.as_ref().unwrap().detail;
    assert!(
        detail.contains("a · main · 1") && detail.contains("领先 1 个提交"),
        "{detail}"
    );
    press_alert(&mut app, 1);
    assert_eq!(revision(&a, "HEAD"), private);
    assert_eq!(revision(&remote_a, "HEAD"), remote_before);

    // A 没有远程且工作区干净。B 上游新增提交，必须同步 B，不能只推送。
    git_in(&a, &["remote", "remove", "origin"]);
    git_in(&a, &["add", "-A"]);
    git_in(&a, &["commit", "-qm", "clean-a"]);
    let clean = revision(&a, "HEAD");
    let other = temp.path().join("other");
    git_in(
        &b,
        &[
            "clone",
            "-q",
            "-b",
            "topic",
            remote_b.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git_in(
        &other,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "upstream",
        ],
    );
    git_in(&other, &["push", "-q", "origin", "topic"]);
    git_in(&b, &["config", "pull.rebase", "true"]);
    git_in(&b, &["add", "src/new.rs"]);
    app.git_refresh();
    app.git_read_summaries();
    app.poll_git();
    assert!(app.git.status.as_ref().unwrap().entries.is_empty());
    assert!(
        app.commit_button_menu()
            .contains(&MenuEntry::Item(MenuCommand::CommitSync, true))
    );
    app.git.commit.message.set_text("sync-b");
    app.run_commit_menu_command(MenuCommand::CommitSync);
    let detail = &app.overlays.alert.as_ref().unwrap().detail;
    assert!(
        detail.contains("b · topic · 1") && !detail.contains("main"),
        "{detail}"
    );
    press_alert(&mut app, 0);
    app.poll_commit();
    app.poll_branch_ops();
    assert_eq!(
        revision(&remote_b, "refs/heads/topic"),
        revision(&b, "HEAD")
    );
    assert_eq!(revision(&b, "HEAD~1"), revision(&other, "HEAD"));
    assert_eq!(last_message(&b), "sync-b");
    assert_eq!(revision(&a, "HEAD"), clean);
    assert_eq!(revision(&remote_a, "HEAD"), remote_before);
    std::fs::remove_dir_all(a.parent().unwrap()).unwrap();
}

#[test]
fn confirmed_commit_rejects_new_targets_and_external_branch_changes() {
    let Some((mut app, a, b)) = super::others::two_repositories("git-confirm-stale", false) else {
        return;
    };
    git_in(&b, &["add", "src/main.rs"]);
    app.run_action(Action::ShowCommit);
    app.run_commit_menu_command(MenuCommand::CommitAllRepositories);
    app.git_read_summaries();
    app.poll_git();
    app.git.commit.message.set_text("draft");
    app.git_commit();
    app.git.commit.message.set_text("only b");
    press_alert(&mut app, 0);
    app.poll_commit();
    assert_eq!(last_message(&b), "first");
    app.git_commit();
    git_in(&a, &["add", "src/main.rs"]);
    app.git_refresh();
    press_alert(&mut app, 0);
    assert_eq!(last_message(&a), "first");
    assert_eq!(last_message(&b), "first");

    app.git_commit();
    git_in(&b, &["checkout", "-qb", "other"]);
    press_alert(&mut app, 0);
    app.poll_commit();
    assert_eq!(last_message(&a), "first");
    assert_eq!(last_message(&b), "first");
    std::fs::remove_dir_all(a.parent().unwrap()).unwrap();
}

#[cfg(unix)]
#[test]
fn empty_message_cannot_run_tools_or_restage_files() {
    let Some((mut app, root)) = git_app("git-empty-message-tools", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    let file = root.join("src/main.rs");
    let marker = root.join("ran");
    app.config.format_commands.insert(
        "rust".into(),
        format!(r#"sh -c "touch '{}'; tr a-z A-Z""#, marker.display()),
    );
    app.run_commit_menu_command(MenuCommand::CommitReformat);
    ready_to_commit(&mut app, "  \n ");
    let before = std::fs::read(&file).unwrap();
    let staged = revision(&root, ":src/main.rs");
    let head = revision(&root, "HEAD");
    assert!(app.commit_message_key(&Key::Named(NamedKey::Enter), true, false));
    app.run_commit_menu_command(MenuCommand::CommitPush);
    app.run_commit_menu_command(MenuCommand::CommitSync);
    app.poll_commit();
    assert!(!marker.exists());
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(revision(&root, ":src/main.rs"), staged);
    assert_eq!(revision(&root, "HEAD"), head);
    assert!(app.overlays.alert.is_none());
    assert!(!app.git.commit.pushes_after());
    assert_eq!(app.focus, Focus::CommitMessage);
    // 正常提交会运行同一工具，证明前面确实有可执行的配置。
    app.git.commit.message.set_text("valid");
    app.git_commit();
    app.poll_commit();
    assert!(marker.exists());
    assert_ne!(revision(&root, "HEAD"), head);
    assert_ne!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_dir_all(root).unwrap();
}

/// 修改上次提交时即使当前仓库没有暂存内容，也只改当前仓库。
#[test]
fn amend_never_includes_the_other_repository() {
    let Some((mut app, a, b)) = super::others::two_repositories("git-amend-selected", false) else {
        return;
    };
    git_in(&b, &["add", "src/main.rs"]);
    let other_head = revision(&b, "HEAD");
    let other_index = revision(&b, ":src/main.rs");
    let tree = revision(&a, "HEAD^{tree}");
    app.run_action(Action::ShowCommit);
    app.run_commit_menu_command(MenuCommand::CommitAllRepositories);
    app.git_read_summaries();
    app.poll_git();
    assert_eq!(app.other_staged_count(), 1);
    app.run_commit_menu_command(MenuCommand::CommitAmend);
    app.poll_commit();
    app.git.commit.message.set_text("amended");
    app.git_commit();
    app.poll_commit();
    assert!(app.overlays.alert.is_none());
    assert_eq!(last_message(&a), "amended");
    assert_eq!(revision(&a, "HEAD^{tree}"), tree);
    assert_eq!(revision(&b, "HEAD"), other_head);
    assert_eq!(revision(&b, ":src/main.rs"), other_index);
    std::fs::remove_dir_all(a.parent().unwrap()).unwrap();
}

/// 确认时用户看到的是暂存内容，不只是文件数。用本地裸仓库检查失败时不会触发推送。
#[test]
fn confirmed_commit_rejects_replaced_index_content_and_mode() {
    for (case, refresh) in [("content", false), ("mode", true)] {
        let Some((mut app, root)) = git_app(&format!("git-stale-index-{case}"), false) else {
            return;
        };
        let remote = tempfile::tempdir().unwrap();
        git_in(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
        git_in(
            &root,
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );
        git_in(&root, &["push", "-q", "-u", "origin", "main"]);
        app.git_refresh();
        app.run_action(Action::ShowCommit);
        ready_to_commit(&mut app, "reviewed");
        let head = revision(&root, "HEAD");
        let before = revision(&root, ":src/main.rs");
        app.confirm_commit_and_push();
        assert!(app.overlays.alert.is_some());
        if case == "content" {
            fs::write(root.join("src/main.rs"), "fn swapped_after_prompt() {}\n").unwrap();
            git_in(&root, &["add", "src/main.rs"]);
        } else {
            git_in(&root, &["update-index", "--chmod=+x", "src/main.rs"]);
        }
        let tree = revision(&root, ":src/main.rs");
        assert_eq!(before == tree, case == "mode");
        if refresh {
            app.git_refresh();
        }
        press_alert(&mut app, 0);
        app.poll_commit();
        app.poll_branch_ops();
        assert_eq!(revision(&root, "HEAD"), head, "{case}");
        assert_eq!(revision(remote.path(), "refs/heads/main"), head);
        assert_eq!(app.git.commit.message.text(), "reviewed");
        assert_eq!(revision(&root, ":src/main.rs"), tree);
        assert!(!app.git.commit.pushes_after());
        assert!(!root.join(".git/index.lock").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn confirmed_commit_preflights_every_index_before_the_first_commit() {
    let Some((mut app, a, b)) = super::others::two_repositories("git-stale-cross", false) else {
        return;
    };
    for repo in [&a, &b] {
        git_in(repo, &["add", "src/main.rs"]);
    }
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    app.run_commit_menu_command(MenuCommand::CommitAllRepositories);
    app.git_read_summaries();
    app.poll_git();
    app.git.commit.message.set_text("reviewed");
    app.git_commit();
    assert!(app.overlays.alert.is_some());
    fs::write(b.join("src/main.rs"), "fn swapped() {}\n").unwrap();
    git_in(&b, &["add", "src/main.rs"]);
    press_alert(&mut app, 0);
    app.poll_commit();
    for repo in [&a, &b] {
        assert_eq!(last_message(repo), "first");
        assert!(!repo.join(".git/index.lock").exists());
    }
    fs::remove_dir_all(a.parent().unwrap()).unwrap();
}

/// 整理程序运行期间，外部重新暂存同一路径。不能把外部内容当作本次整理的结果。
#[cfg(unix)]
#[test]
fn reformatting_rejects_external_staging_during_the_tool() {
    let Some((mut app, root)) = git_app("git-reformat-restage", false) else {
        return;
    };
    let main = root.join("src/main.rs");
    app.run_action(Action::ShowCommit);
    ready_to_commit(&mut app, "reviewed");
    let script = root.join("format.sh");
    fs::write(&script, format!("cd '{}' || exit 1\necho swapped > src/main.rs\ngit add src/main.rs || exit 1\ntr a-z A-Z\n",root.display())).unwrap();
    app.config
        .format_commands
        .insert("rust".into(), format!("sh '{}'", script.display()));
    app.run_commit_menu_command(MenuCommand::CommitReformat);
    app.confirm_commit_and_sync();
    press_alert(&mut app, 0);
    app.poll_commit();
    assert_eq!(last_message(&root), "first");
    assert_eq!(app.git.commit.message.text(), "reviewed");
    assert_eq!(fs::read_to_string(&main).unwrap(), "swapped\n");
    let index = Command::new(git_program())
        .arg("-C")
        .arg(&root)
        .args(["show", ":src/main.rs"])
        .output()
        .unwrap();
    assert_eq!(index.stdout, b"swapped\n");
    assert!(!app.git.commit.pushes_after());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn queued_push_binds_the_index_after_staging_before_confirmation() {
    let Some((mut app, root)) = git_app("git-queued-confirm", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    ready_to_commit(&mut app, "reviewed");
    let head = revision(&root, "HEAD");
    app.wait_for_staging_before_push_confirmation();
    fs::write(root.join("src/main.rs"), "fn swapped_after_prompt() {}\n").unwrap();
    git_in(&root, &["add", "src/main.rs"]);
    press_alert(&mut app, 0);
    app.poll_commit();
    assert_eq!(revision(&root, "HEAD"), head);
    assert_eq!(app.git.commit.message.text(), "reviewed");
    assert!(!app.git.commit.pushes_after());
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn an_expired_confirmation_cannot_launch_a_formatter_on_the_replacement() {
    let Some((mut app, root)) = git_app("git-preflight-format", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    let marker = root.join("ran");
    app.config.format_commands.insert(
        "rust".into(),
        format!(r#"sh -c "touch '{}'; tr a-z A-Z""#, marker.display()),
    );
    app.run_commit_menu_command(MenuCommand::CommitReformat);
    ready_to_commit(&mut app, "reviewed");
    app.confirm_commit_and_push();
    fs::write(root.join("src/main.rs"), "fn swapped() {}\n").unwrap();
    git_in(&root, &["add", "src/main.rs"]);
    press_alert(&mut app, 0);
    app.poll_commit();
    assert!(!marker.exists());
    assert_eq!(last_message(&root), "first");
    assert!(!app.git.commit.pushes_after());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn stale_test_warning_allows_cancel_then_rechecks_the_commit_plan() {
    let Some((mut app, root)) = git_app("commit-stale-results", false) else {
        return;
    };
    app.config.terminal_enabled = Some(true);
    app.run_action(Action::ShowCommit);
    ready_to_commit(&mut app, "verified later");
    app.seed_passing_test(&root);
    app.test_sources_changed(false, &[root.join("src/main.rs")]);
    let before = last_message(&root);
    app.git_commit();
    assert!(
        app.menu_label(MenuCommand::Choice(1))
            .subtitle
            .unwrap()
            .contains("main.rs")
    );
    app.run_menu_command(MenuCommand::Choice(0));
    assert_eq!(last_message(&root), before);
    app.git_commit();
    app.git.commit.message.set_text("changed while confirming");
    app.run_menu_command(MenuCommand::Choice(1));
    assert_eq!(last_message(&root), before);
    app.git_commit();
    app.run_menu_command(MenuCommand::Choice(1));
    app.poll_commit();
    assert_eq!(last_message(&root), "changed while confirming");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn stale_test_warning_does_not_validate_a_partially_staged_version() {
    let Some((mut app, root)) = git_app("stale-partial", false) else {
        return;
    };
    app.config.terminal_enabled = Some(true);
    app.run_action(Action::ShowCommit);
    ready_to_commit(&mut app, "only the index");
    let before = last_message(&root);
    fs::write(root.join("src/main.rs"), "fn fixed_only_on_disk() {}\n").unwrap();
    app.git_refresh();
    app.seed_passing_test(&root);
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), before);
    assert!(
        app.menu_label(MenuCommand::Choice(1))
            .subtitle
            .unwrap()
            .contains("main.rs")
    );
    app.run_menu_command(MenuCommand::Choice(0));
    let _ = fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn stale_test_warning_rechecks_after_commit_formatting() {
    let Some((mut app, root)) = git_app("stale-after-format", false) else {
        return;
    };
    app.config.terminal_enabled = Some(true);
    app.run_action(Action::ShowCommit);
    app.state.commit_reformat = true;
    app.config
        .format_commands
        .insert("rust".into(), "tr a-z A-Z".into());
    ready_to_commit(&mut app, "formatted");
    app.seed_passing_test(&root);
    let before = last_message(&root);
    app.git_commit();
    app.poll_commit();
    assert_eq!(last_message(&root), before);
    assert!(
        fs::read_to_string(root.join("src/main.rs"))
            .unwrap()
            .contains("FN MAIN")
    );
    assert!(
        app.menu_label(MenuCommand::Choice(1))
            .subtitle
            .unwrap()
            .contains("main.rs")
    );
    app.run_menu_command(MenuCommand::Choice(1));
    app.poll_commit();
    assert_eq!(last_message(&root), "formatted");
    let _ = fs::remove_dir_all(root);
}
