use super::*;

/// 提交视图里文件的右键菜单：未跟踪的文件可以加入 `.gitignore` 或 `.git/info/exclude`，任何
/// 文件都可以单独储藏。
#[test]
fn a_changed_file_can_be_ignored_or_stashed_from_its_menu() {
    use inlay_git::IgnoreFile;

    use crate::app::git::commit::IgnoreKind;
    use crate::app::input::context_menu::MenuCommand::{GitIgnore, GitStashFiles};
    use crate::app::input::context_menu::MenuTarget;
    let Some((mut app, root)) = git_app("git-ignore-and-stash", false) else {
        return;
    };
    let (main, new) = (root.join("src/main.rs"), root.join("src/new.rs"));
    let commands = |app: &mut App, path: &Path| -> Vec<_> {
        app.open_context_menu(MenuTarget::CommitFile(path.to_path_buf()), (0.0, 0.0));
        menu_commands(app).into_iter().map(|(c, _)| c).collect()
    };

    // 已跟踪的文件没有忽略规则的子菜单；未跟踪的文件两个子菜单各有三种范围。
    let listed = commands(&mut app, &main);
    assert!(listed.contains(&GitStashFiles));
    assert!(
        !listed.iter().any(|c| matches!(c, GitIgnore(..))),
        "{listed:?}"
    );
    let listed = commands(&mut app, &new);
    for file in [IgnoreFile::Gitignore, IgnoreFile::Exclude] {
        for kind in [IgnoreKind::File, IgnoreKind::Extension, IgnoreKind::Folder] {
            let item = GitIgnore(file, kind);
            assert!(listed.contains(&item), "{item:?} {listed:?}");
        }
    }

    // 忽略这一个文件：写入仓库根目录的 `.gitignore`，它不再列在更改中；重复忽略不重复写入。
    app.run_menu_command(GitIgnore(IgnoreFile::Gitignore, IgnoreKind::File));
    let ignore = root.join(".gitignore");
    assert_eq!(std::fs::read_to_string(&ignore).unwrap(), "/src/new.rs\n");
    let listed_paths = |app: &App| -> Vec<PathBuf> {
        let status = app.git.status.as_ref().unwrap();
        status.entries.iter().map(|e| e.path.clone()).collect()
    };
    assert_eq!(listed_paths(&app), [main.clone(), ignore.clone()]);
    app.git_ignore(&new, IgnoreFile::Gitignore, IgnoreKind::File);
    assert_eq!(std::fs::read_to_string(&ignore).unwrap(), "/src/new.rs\n");

    // 只储藏 `src/main.rs`：它恢复为上次提交的内容，`.gitignore` 仍在更改中。
    let changed = std::fs::read_to_string(&main).unwrap();
    let _ = commands(&mut app, &main);
    app.run_menu_command(GitStashFiles);
    assert_eq!(app.focus, Focus::Prompt);
    app.edit_field(|f| f.insert("只有 main"));
    app.submit_prompt();
    assert_ne!(std::fs::read_to_string(&main).unwrap(), changed);
    assert_eq!(listed_paths(&app), std::slice::from_ref(&ignore));
    assert_eq!(app.git.stashes.len(), 1);
    assert!(app.git.stashes[0].message.contains("只有 main"));
    let _ = std::fs::remove_dir_all(&root);
}

/// 文件树和标签页中未跟踪的文件、文件树中含有未跟踪文件的目录有同样的两个子菜单，已跟踪的
/// 文件没有；目录只能整个忽略。加入 `.git/info/exclude` 后目录中的文件不再列在更改中，
/// `.gitignore` 不变。
#[test]
fn the_tree_and_tab_menus_ignore_untracked_files_and_folders() {
    use inlay_git::IgnoreFile;

    use crate::app::git::commit::IgnoreKind;
    use crate::app::input::context_menu::MenuCommand::GitIgnore;
    use crate::app::input::context_menu::MenuTarget;
    let Some((mut app, root)) = git_app("git-tree-exclude", false) else {
        return;
    };
    let out = root.join("out");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(out.join("a.txt"), "").unwrap();
    app.git_refresh();
    let ignore_items = |app: &mut App, target: MenuTarget| -> Vec<_> {
        app.open_context_menu(target, (0.0, 0.0));
        let commands = menu_commands(app).into_iter().map(|(c, _)| c);
        commands.filter(|c| matches!(c, GitIgnore(..))).collect()
    };
    let tree = |path: &Path| MenuTarget::Tree(Some(path.to_path_buf()));

    assert_eq!(ignore_items(&mut app, tree(&root.join("src/main.rs"))), []);
    let new = root.join("src/new.rs");
    assert_eq!(ignore_items(&mut app, tree(&new)).len(), 6);
    app.open_path(&new);
    let id = app.editor.active().unwrap().id;
    assert_eq!(ignore_items(&mut app, MenuTarget::Tab(id)).len(), 6);
    let directory = |file| GitIgnore(file, IgnoreKind::Directory);
    assert_eq!(
        ignore_items(&mut app, tree(&out)),
        [
            directory(IgnoreFile::Gitignore),
            directory(IgnoreFile::Exclude)
        ]
    );

    app.run_menu_command(directory(IgnoreFile::Exclude));
    let exclude = std::fs::read_to_string(root.join(".git/info/exclude")).unwrap();
    assert!(exclude.ends_with("\n/out/\n"), "{exclude:?}");
    let status = app.git.status.as_ref().unwrap();
    assert!(!status.entries.iter().any(|e| e.path.starts_with(&out)));
    assert!(!root.join(".gitignore").exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// 提交按钮的菜单：签署按仓库记住，跳过钩子只对下一次提交有效。
#[test]
fn the_commit_menu_signs_off_and_skips_hooks_once() {
    use crate::app::input::context_menu::MenuCommand::{CommitNoVerify, CommitSignOff};
    use crate::app::input::context_menu::MenuEntry;
    let Some((mut app, root)) = git_app("git-commit-options", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    let menu = app.commit_button_menu();
    for command in [CommitSignOff, CommitNoVerify] {
        assert!(
            menu.contains(&MenuEntry::Item(command, true)),
            "{command:?}"
        );
        assert!(!app.menu_checked(command));
    }
    app.run_commit_button_command(CommitSignOff);
    app.run_commit_button_command(CommitNoVerify);
    assert!(app.menu_checked(CommitSignOff) && app.menu_checked(CommitNoVerify));
    assert_eq!(app.state.sign_off_repos, std::slice::from_ref(&root));

    app.stage_paths(&[root.join("src/main.rs")], true);
    app.poll_commit();
    app.git.commit.message.set_text("带签署的提交");
    app.git_commit();
    let out = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["log", "-1", "--format=%B"])
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(message.contains("Signed-off-by: t <t@t>"), "{message}");
    // 提交成功后「跳过钩子」关闭，签署仍然开着；再点一次关闭签署。
    assert!(!app.menu_checked(CommitNoVerify) && app.menu_checked(CommitSignOff));
    app.run_commit_button_command(CommitSignOff);
    assert!(app.state.sign_off_repos.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

/// 提交卡片底部的激活态修饰胶囊（修改上次提交、Sign-off、跳过钩子）仅在对应模式开启时显现、
/// 点击可直接关闭；存在未暂存更改但暂存区为空时主按钮提供暂存全部并提交，暂存或开启 amend 后消失。
#[test]
fn commit_card_modifier_pills_and_stage_all_action() {
    use crate::app::input::context_menu::MenuCommand::{
        CommitAmend, CommitNoVerify, CommitSignOff,
    };

    let Some((mut app, root)) = git_app("git-commit-pills-hint", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    paint(&mut app);

    // 存在未暂存更改且暂存区为空时，提供整组提交；无修饰模式开启时不显示任何胶囊。
    let parts = app.commit_parts();
    assert!(app.can_stage_and_commit());
    assert!(parts.amend.is_none());
    assert!(parts.sign_off.is_none());
    assert!(parts.no_verify.is_none());
    assert_eq!(app.commit_primary(), CommitTarget::StageAndCommit);

    // 开启「修改上次提交」后：空暂存区允许修改提交信息，整组提交消失，同时显现修改上次提交胶囊。
    app.run_commit_button_command(CommitAmend);
    app.run_commit_button_command(CommitSignOff);
    app.run_commit_button_command(CommitNoVerify);
    paint(&mut app);
    let parts = app.commit_parts();
    assert!(!app.can_stage_and_commit());
    assert_eq!(app.commit_primary(), CommitTarget::Commit);
    let amend_rect = parts.amend.expect("missing amend pill");
    let sign_off_rect = parts.sign_off.expect("missing sign-off pill");
    let no_verify_rect = parts.no_verify.expect("missing no-verify pill");
    // 所有胶囊均位于提交按钮下方，不遮挡提交信息输入框，且均已登记命中区并支持悬停提示。
    for (rect, target) in [
        (amend_rect, CommitTarget::Amend),
        (sign_off_rect, CommitTarget::SignOff),
        (no_verify_rect, CommitTarget::NoVerify),
    ] {
        assert!(rect.y >= parts.commit.bottom());
        assert!(rect.y >= parts.message.bottom());
        assert!(
            app.hits.commit.iter().any(|(_, t)| *t == target),
            "missing pill hit for {target:?}"
        );
        assert!(Hover::Commit(target).has_tooltip());
    }

    // 窄侧栏下多枚胶囊自动折行，不越界且不与提交输入框重叠。
    app.layout.sidebar.w = 190.0;
    paint(&mut app);
    let narrow = app.commit_parts();
    let card = narrow.card.unwrap();
    for rect in [
        narrow.amend.unwrap(),
        narrow.sign_off.unwrap(),
        narrow.no_verify.unwrap(),
    ] {
        assert!(rect.y >= narrow.commit.bottom());
        assert!(rect.right() <= card.right() + 0.5);
        assert!(rect.bottom() <= card.bottom() + 0.5);
    }

    // 点击各胶囊可直接关闭对应模式。
    app.press_commit(CommitTarget::NoVerify);
    assert!(!app.git.commit.no_verify);
    app.press_commit(CommitTarget::SignOff);
    assert!(!app.commit_signs_off());
    app.press_commit(CommitTarget::Amend);
    assert!(!app.git.commit.amend);
    paint(&mut app);
    let after_clear = app.commit_parts();
    assert!(after_clear.amend.is_none());
    assert!(after_clear.sign_off.is_none());
    assert!(after_clear.no_verify.is_none());
    assert_eq!(app.commit_primary(), CommitTarget::StageAndCommit);

    // 暂存更改后，恢复普通提交。
    app.stage_paths(&[root.join("src/main.rs")], true);
    app.poll_commit();
    paint(&mut app);
    assert!(!app.can_stage_and_commit());
    assert_eq!(app.commit_primary(), CommitTarget::Commit);

    let _ = std::fs::remove_dir_all(&root);
}

/// 更改列表中的三个键：显示差异、打开源文件、回滚；它们只在焦点位于更改列表时生效，同一个键
/// 在别处仍是原来的命令。右键菜单按这些键显示快捷键。
#[test]
fn the_changes_list_has_keys_for_diff_source_and_rollback() {
    use crate::keymap::{self, Action, Context, Lookup};
    let Some((mut app, root)) = git_app("git-changes-keys", false) else {
        return;
    };
    let main = root.join("src/main.rs");
    let before = std::fs::read_to_string(&main).unwrap();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    let key = |action: Action| keymap::single_stroke(action, Context::Changes).unwrap();
    let first = |context: Context, action: Action| match keymap::lookup(
        &keymap::current(),
        key(action),
        None,
        context,
    ) {
        Lookup::Run(actions) => actions.first().copied(),
        _ => None,
    };
    // 在更改列表中这三个键先执行列表的命令；在编辑区、文件树中不是。
    let actions = [
        Action::ChangesShowDiff,
        Action::ChangesOpenSource,
        Action::ChangesRollback,
    ];
    for action in actions {
        assert_eq!(first(Context::Changes, action), Some(action), "{action:?}");
        assert_ne!(first(Context::Editor, action), Some(action), "{action:?}");
        assert_ne!(first(Context::Tree, action), Some(action), "{action:?}");
    }

    // 右键菜单中这三项显示各自的键；同样的菜单项在文件树的菜单中没有键。
    use crate::app::input::context_menu::MenuCommand;
    let items = [
        MenuCommand::GitShowDiff,
        MenuCommand::GitOpenFile,
        MenuCommand::GitRollbackFile,
    ];
    for (item, action) in items.into_iter().zip(actions) {
        assert_eq!(
            item.shortcut(Context::Changes),
            Some(key(action)),
            "{item:?}"
        );
        assert_eq!(item.shortcut(Context::Tree), None, "{item:?}");
    }

    // 选中改过的文件：差异在预览标签中，焦点仍在列表上。
    let status = app.git.status.as_ref().unwrap();
    let index = status.entries.iter().position(|e| e.path == main);
    app.press_commit(CommitTarget::File(index.unwrap()));
    assert_eq!(app.focus, Focus::CommitList);
    // 显示差异：焦点移到差异上。焦点不在列表时这个键不归列表处理。
    assert!(app.on_shortcut(key(Action::ChangesShowDiff)));
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.editor.active().unwrap().diff_view().is_some());
    assert!(!app.run_changes_action(Action::ChangesShowDiff));

    // 打开源文件：编辑区打开的是文件本身，不是差异。
    app.focus = Focus::CommitList;
    assert!(app.on_shortcut(key(Action::ChangesOpenSource)));
    let doc = app.editor.active().unwrap();
    assert!(doc.diff_view().is_none());
    assert_eq!(doc.path.as_deref(), Some(main.as_path()));

    // 回滚选中的文件（没有窗口时确认直接通过）。
    app.focus = Focus::CommitList;
    assert!(app.on_shortcut(key(Action::ChangesRollback)));
    assert_ne!(std::fs::read_to_string(&main).unwrap(), before);
    let _ = std::fs::remove_dir_all(&root);
}

/// 回归：在终端里 `git mv` 改名后提交。改名已经暂存，原来的路径不在暂存区和工作区中，不再交给
/// `git add`，否则整个暂存失败、无法提交。
#[test]
fn a_rename_staged_in_the_terminal_commits() {
    let dir = search_folder("git-staged-rename");
    if !make_repo(&dir) {
        return;
    }
    git_in(&dir, &["mv", "src/config.rs", "src/settings.rs"]);
    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    if git_unusable(&app) {
        return;
    }
    let root = app.git.root.clone().unwrap();
    let status = app.git.status.clone().unwrap();
    let renamed = (status.entries.iter())
        .find(|e| e.path == root.join("src/settings.rs"))
        .unwrap();
    assert_eq!(renamed.from, Some(root.join("src/config.rs")));
    assert_eq!(renamed.unstaged_from(), None);

    let text = pending_text(&mut app);
    assert!(
        text.contains("rename from src/config.rs") && text.contains("rename to src/settings.rs"),
        "{text}"
    );
    app.git.commit.message.set_text("rename config");
    app.git_commit();
    let out = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["ls-tree", "-r", "--name-only", "HEAD"])
        .output()
        .unwrap();
    let files = String::from_utf8(out.stdout).unwrap();
    assert!(files.contains("src/settings.rs"), "{files}");
    assert!(!files.contains("src/config.rs"), "{files}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归（#622）：在终端里 `git rm` 删掉文件后提交。删除已经暂存，路径不在暂存区和工作区中，不再
/// 交给 `git add`，否则暂存失败、无法提交。只取消跟踪（`git rm --cached`）时磁盘上的文件不再被
/// 重新暂存，提交后它成为未跟踪的文件。
#[test]
fn deletions_staged_in_the_terminal_commit() {
    let dir = search_folder("git-staged-deletion");
    if !make_repo(&dir) {
        return;
    }
    git_in(&dir, &["rm", "-q", "src/config.rs"]);
    git_in(&dir, &["rm", "-q", "--cached", "Cargo.toml"]);
    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    if git_unusable(&app) {
        return;
    }
    let root = app.git.root.clone().unwrap();
    let status = app.git.status.clone().unwrap();
    let deleted = |name: &str| {
        let path = root.join(name);
        (status.entries.iter()).any(|e| e.path == path && e.staged_deletion())
    };
    assert!(deleted("src/config.rs") && deleted("Cargo.toml"));

    let text = pending_text(&mut app);
    assert!(
        text.contains("Cargo.toml")
            && text.contains("src/config.rs")
            && text.matches("deleted file mode").count() == 2,
        "{text}"
    );
    app.git.commit.message.set_text("remove config");
    app.git_commit();
    let git = |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(&root).args(args).output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    let files = git(&["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(!files.contains("src/config.rs"), "{files}");
    assert!(!files.contains("Cargo.toml"), "{files}");
    assert_eq!(git(&["log", "-1", "--format=%s"]).trim(), "remove config");
    assert!(
        root.join("Cargo.toml").exists(),
        "只取消跟踪的文件留在磁盘上"
    );
    assert!(git(&["status", "--porcelain"]).contains("?? Cargo.toml"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage_and_commit_confirms_scope_and_respects_partial_staging() {
    let Some((mut app, root)) = git_app("stage-confirm", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.git.commit.message.set_text("first changes");
    paint(&mut app);
    let first = app.git.status.as_ref().unwrap().oid.clone();
    app.press_commit(CommitTarget::ChangesTitle);
    paint(&mut app);
    assert!(app.commit_parts().card.is_none());
    assert_eq!(app.commit_parts().list.h, 0.0);
    assert!(app.commit_parts().history.is_some());
    app.press_commit(CommitTarget::ChangesTitle);
    paint(&mut app);
    assert_eq!(app.git.commit.message.text(), "first changes");
    assert_eq!(app.commit_primary(), CommitTarget::StageAndCommit);
    app.press_commit(CommitTarget::StageAndCommit);
    assert!(!app.overlays.alert.as_ref().unwrap().buttons[0].destructive);
    press_alert(&mut app, 1);
    assert_eq!(app.git.status.as_ref().unwrap().oid, first);
    assert!(app.can_stage_and_commit());
    app.press_commit(CommitTarget::StageAndCommit);
    git_in(&root, &["add", "src/main.rs"]);
    press_alert(&mut app, 0);
    app.poll_commit();
    app.git_refresh();
    assert_eq!(app.git.status.as_ref().unwrap().oid, first);
    assert_eq!(app.commit_primary(), CommitTarget::Commit);
    paint(&mut app);
    app.press_commit(CommitTarget::Commit);
    app.poll_commit();
    assert_ne!(app.git.status.as_ref().unwrap().oid, first);
    assert_eq!(app.git.status.as_ref().unwrap().entries.len(), 1);
    assert!(
        app.git.status.as_ref().unwrap().entries[0]
            .path
            .ends_with("new.rs")
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn confirmed_stage_and_commit_runs_the_local_commit_pipeline() {
    let Some((mut app, root)) = git_app("stage-confirm-success", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.git.commit.message.set_text("all changes");
    paint(&mut app);
    assert!(app.commit_message_key(&Key::Named(NamedKey::Enter), true, false));
    press_alert(&mut app, 0);
    app.poll_commit();
    assert!(app.git.status.as_ref().unwrap().entries.is_empty());
    assert_eq!(app.commit_undoable().unwrap().subject, "all changes");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn confirmed_stage_all_handles_a_rename_discovered_by_git_add() {
    let Some((mut app, root)) = git_app("stage-all-rename", false) else {
        return;
    };
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    std::fs::rename(root.join("src/main.rs"), root.join("src/renamed.rs")).unwrap();
    app.run_action(Action::ShowCommit);
    app.git.commit.message.set_text("rename entry");
    paint(&mut app);
    assert_eq!(app.commit_primary(), CommitTarget::StageAndCommit);
    app.press_commit(CommitTarget::StageAndCommit);
    press_alert(&mut app, 0);
    app.poll_commit();
    assert!(app.git.status.as_ref().unwrap().entries.is_empty());
    assert_eq!(app.commit_undoable().unwrap().subject, "rename entry");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stage_all_declines_a_file_replaced_while_confirming() {
    let Some((mut app, root)) = git_app("stage-all-replaced", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.git.commit.message.set_text("original changes");
    paint(&mut app);
    let before = app.git.status.as_ref().unwrap().oid.clone();
    app.press_commit(CommitTarget::StageAndCommit);
    std::fs::write(root.join("src/main.rs"), "fn replacement() {}\n").unwrap();
    press_alert(&mut app, 0);
    app.poll_commit();
    app.git_refresh();
    let status = app.git.status.as_ref().unwrap();
    assert_eq!(status.oid, before);
    assert!(status.entries.iter().all(|e| e.staged.is_none()));
    let _ = std::fs::remove_dir_all(&root);
}
