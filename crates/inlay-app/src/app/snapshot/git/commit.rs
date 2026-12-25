//! 提交视图的测试：改动列表、勾选、提交、菜单、提交信息、滚动与固定行、折叠、长文件名。

use super::*;

use crate::app::SyncState;

mod actions;
mod checks;
mod prompt;
use prompt::pending_text;
mod compose;
mod history;
mod names;
mod others;
mod staging;
mod stash;
mod sync;

/// 创建含大量深层新文件（已暂存）的仓库：`assets/pets/a`、`assets/pets/b` 下各 12 张图，
/// 另加 3 个散文件。
fn deep_changes_repo(name: &str) -> Option<PathBuf> {
    let dir = search_folder(name);
    if !make_repo(&dir) {
        return None;
    }
    git_in(&dir, &["add", "-A"]);
    git_in(&dir, &["commit", "-q", "-m", "all"]);
    for sub in ["a", "b"] {
        let folder = dir.join("assets/pets").join(sub);
        std::fs::create_dir_all(&folder).unwrap();
        for i in 0..12 {
            std::fs::write(folder.join(format!("{i}.png")), "x").unwrap();
        }
    }
    for f in ["arm_L.png", "arm_R.png", "bg.png"] {
        std::fs::write(dir.join("assets/pets").join(f), "x").unwrap();
    }
    git_in(&dir, &["add", "-A"]);
    Some(dir)
}

#[test]
fn right_clicking_a_changed_file_offers_diff_open_and_rollback() {
    use crate::app::input::context_menu::{MenuCommand, MenuTarget};

    let Some((mut app, root)) = git_app("git-commit-menu", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    // `make_repo` 修改过 `src/main.rs`：右键该文件所在的行。
    let main = root.join("src/main.rs");
    let index = app
        .git
        .status
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|e| e.path == main)
        .unwrap();
    let row = app
        .hits
        .commit
        .iter()
        .find(|(_, t)| *t == CommitTarget::File(index))
        .unwrap()
        .0;
    right_click(&mut app, (row.x + 120.0, row.y + row.h / 2.0));
    assert_eq!(
        app.overlays.context_menu.as_ref().map(|m| m.target.clone()),
        Some(MenuTarget::CommitFile(main.clone()))
    );
    assert_eq!(app.git.commit.selected.as_deref(), Some(main.as_path()));
    let commands: Vec<MenuCommand> = menu_commands(&app).into_iter().map(|(c, _)| c).collect();
    assert_eq!(
        commands,
        [
            MenuCommand::GitShowDiff,
            MenuCommand::GitOpenFile,
            MenuCommand::CommitCheck(true),
            MenuCommand::GitRollbackFile,
            MenuCommand::GitStashFiles,
            MenuCommand::RevealInTree,
            MenuCommand::Reveal,
            MenuCommand::CopyPath,
            MenuCommand::CopyRelativePath,
            MenuCommand::CopyFileName,
        ]
    );
    app.run_menu_command(MenuCommand::CopyFileName);
    assert_eq!(app.clipboard.copied.as_deref(), Some("main.rs"));

    // 「回滚」只作用于该文件（没有窗口时不弹确认框）。
    let before = std::fs::read_to_string(&main).unwrap();
    right_click(&mut app, (row.x + 120.0, row.y + row.h / 2.0));
    app.run_menu_command(MenuCommand::GitRollbackFile);
    for _ in 0..200 {
        app.poll_commit();
        if std::fs::read_to_string(&main).unwrap() != before {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_ne!(std::fs::read_to_string(&main).unwrap(), before);
    let _ = std::fs::remove_dir_all(&root);
}

/// 截图：提交视图，深浅两套配色。
#[test]
#[ignore]
fn shoot_commit_view() {
    for dark in [false, true] {
        let dir = search_folder(if dark { "commit-dark" } else { "commit-light" });
        if !long_repo(&dir) {
            return;
        }
        std::fs::write(dir.join("src/config.rs"), "pub struct Config;\n").unwrap();
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("docs/notes.md"), "# notes\n").unwrap();
        std::fs::create_dir_all(dir.join("src/core/model")).unwrap();
        std::fs::write(dir.join("src/core/model/user.rs"), "pub struct User;\n").unwrap();
        std::fs::write(dir.join("src/core/model/order.rs"), "pub struct Order;\n").unwrap();
        let mut app = app_with(&dir, dark);
        app.settings_toggle(Setting::GitModule);
        app.run_action(Action::ShowCommit);
        app.edit_field(|f| f.insert("修复配置读取\n\n启动时配置文件不存在不再错误，改用默认值。"));
        // 选中 `src/main.rs`：列表中高亮，右侧预览该文件的差异。
        let main = app.editor.root().unwrap().join("src/main.rs");
        let index = app
            .git
            .status
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .position(|e| e.path == main);
        paint(&mut app);
        app.press_commit(CommitTarget::File(index.unwrap()));
        app.focus = Focus::CommitMessage;
        shoot(
            &mut app,
            if dark {
                "stage-all-dark"
            } else {
                "stage-all-light"
            },
        );
        git_in(
            &dir,
            &[
                "remote",
                "add",
                "origin",
                "https://example.invalid/demo.git",
            ],
        );
        git_in(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git_in(&dir, &["branch", "-q", "--set-upstream-to=origin/main"]);
        git_in(&dir, &["add", "src/config.rs"]);
        app.git_refresh();
        paint(&mut app);
        shoot(&mut app, if dark { "staged-dark" } else { "staged-light" });
        // 鼠标停在标题行的「Git 日志」按钮上，提示已显示。
        let log = app
            .commit_parts()
            .tools
            .iter()
            .find(|(_, t)| *t == CommitTarget::Log)
            .unwrap()
            .0;
        app.on_mouse_move(log.x + 4.0, log.y + 4.0);
        app.overlays.tooltip.since = Some(
            std::time::Instant::now()
                - crate::theme::TOOLTIP_DELAY
                - crate::app::animation::TOOLTIP_FADE,
        );
        shoot(&mut app, if dark { "commit-dark" } else { "commit-light" });
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn clicks_on_rows_drawn_before_a_refresh_are_ignored() {
    let Some((mut app, root)) = git_app("git-stale-click", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    let before = app
        .git
        .commit
        .checked(&app.git.status.as_ref().unwrap().entries[0]);
    // 状态在绘制以后刷新过：按上一帧记下的行号点，不处理。
    git_in(&root, &["add", "src/new.rs"]);
    app.git_refresh();
    app.press_commit(CommitTarget::StageFile(0, true));
    assert_eq!(
        app.git
            .commit
            .checked(&app.git.status.as_ref().unwrap().entries[0]),
        before
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 所有视图共用一个侧栏宽度：切换不变，用真实的鼠标事件拖动分隔条，新窗口、下次启动也沿用。
#[test]
fn the_sidebar_keeps_one_width_across_views() {
    use crate::theme::DEFAULT_PANEL_WIDTH;

    let Some((mut app, root)) = git_app("git-commit-width", false) else {
        return;
    };
    paint(&mut app);
    assert_eq!(app.panels.sidebar.width, DEFAULT_PANEL_WIDTH);
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    assert_eq!(app.panels.sidebar.width, DEFAULT_PANEL_WIDTH);

    // 提交视图里按住分隔条拖动：列表、提交信息框旁边都能拖。
    let drag = |app: &mut App, y: f32, by: f32| {
        let x = app.layout.splitter.x + 1.0;
        app.on_mouse_move(x, y);
        assert_eq!(app.pointer.hover, Hover::Splitter);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_move(x + by, y);
        app.on_mouse_up(MouseButton::Left);
        paint(app);
    };
    let message = app.commit_parts().message;
    drag(&mut app, message.y + 4.0, 40.0);
    let dragged = DEFAULT_PANEL_WIDTH + 40.0;
    assert_eq!(app.panels.sidebar.width, dragged);
    assert_eq!(app.state.panel_width, Some(dragged));

    // 切到文件树、搜索还是这个宽度。
    app.show_files();
    assert_eq!(app.panels.sidebar.width, dragged);
    app.set_sidebar_view(SidebarView::Search);
    assert_eq!(app.panels.sidebar.width, dragged);

    // 文件树里拖动，切回提交视图也是拖过的宽度。
    app.show_files();
    paint(&mut app);
    drag(&mut app, 400.0, -20.0);
    let dragged = dragged - 20.0;
    assert_eq!(app.state.panel_width, Some(dragged));
    app.run_action(Action::ShowCommit);
    assert_eq!(app.panels.sidebar.width, dragged);

    // 记下的宽度比这个窗口放得下的大：从看到的宽度开始拖，一动就有反应。
    app.panels.sidebar.width = 5000.0;
    paint(&mut app);
    let shown = app.layout.window.w - 320.0;
    drag(&mut app, 400.0, -20.0);
    assert_eq!(app.panels.sidebar.width, shown - 20.0);

    // 新窗口、下次启动从状态恢复，太窄的值抬到最小宽度。
    app.state.panel_width = Some(10.0);
    app.restore_panel_width();
    assert_eq!(app.panels.sidebar.width, crate::theme::MIN_PANEL_WIDTH);

    let _ = std::fs::remove_dir_all(&root);
}

/// 回归：滚动到长列表下方后提交，剩下的改动比滚动位置少，列表不能一片空白。
#[test]
fn a_shorter_list_is_visible_after_scrolling_far_down() {
    let Some(dir) = deep_changes_repo("git-commit-shrink") else {
        return;
    };
    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    if git_unusable(&app) {
        return;
    }
    app.show_commit();
    paint(&mut app);
    let max = app.commit_max_scroll();
    assert!(max > 0.0, "样本需要超出列表高度");
    app.git.commit.scroll = max;
    paint(&mut app);

    // 只留下一个改动：其余的全部提交到仓库。
    let keep = dir.join("kept-change.txt");
    git_in(&dir, &["add", "--all"]);
    git_in(
        &dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "all",
        ],
    );
    std::fs::write(&keep, "x").unwrap();
    app.git_refresh();
    paint(&mut app);

    assert!(app.git.commit.scroll <= app.commit_max_scroll());
    assert_eq!(app.git.commit.scroll, 0.0);
    assert!(
        (app.hits.commit.iter()).any(|(_, target)| matches!(target, CommitTarget::File(_))),
        "列表应当画出剩下的改动"
    );
}

#[test]
fn review_branch_from_changes_opens_committed_files_and_steps_through_them() {
    use crate::app::git::log::LogTarget;

    let Some((mut app, root)) = git_app("git-commit-review-branch", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    let button = |app: &App| {
        app.hits
            .commit
            .iter()
            .find(|(_, t)| *t == CommitTarget::ReviewBranch)
            .map(|(rect, _)| *rect)
    };
    paint(&mut app);
    assert!(button(&app).is_none());

    git_in(&root, &["add", "."]);
    git_in(&root, &["commit", "-q", "-m", "base"]);
    git_in(&root, &["switch", "-q", "-c", "topic"]);
    for name in ["a.txt", "b.txt"] {
        fs::write(root.join(name), name).unwrap();
    }
    git_in(&root, &["add", "."]);
    git_in(&root, &["commit", "-q", "-m", "topic changes"]);
    fs::write(root.join("a.txt"), "working tree").unwrap();
    app.git_refresh();
    // 日志里刚刚审阅的是反方向，而且用户收起了详情栏。
    app.git_compare_branch("refs/heads/main".to_owned(), "main".to_owned(), true);
    paint(&mut app);
    let previous = app.log_view().unwrap().compare.as_ref().unwrap();
    assert!(previous.branches.as_ref().unwrap().reversed);
    app.press_log(LogTarget::DetailsToggle);
    assert_eq!(app.log_details_shown(), 0.0);
    paint(&mut app);
    let rect = button(&app).expect("审阅分支");
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    assert!(app.picker_compares_branch());
    shoot_if_asked(&mut app, "git-review-base");
    app.picker_accept();
    shoot_if_asked(&mut app, "git-review-files");
    assert!(app.log_details_shown() > 0.0);
    let compare = app.log_view().unwrap().compare.as_ref().unwrap();
    let sides = compare.branches.as_ref().unwrap();
    assert_eq!(sides.current, "topic");
    assert_eq!(sides.other, "refs/heads/main");
    assert!(!sides.reversed);
    assert_eq!(compare.files.as_ref().unwrap().len(), 2);
    app.press_log(LogTarget::File(0));
    let text = |app: &App| {
        app.editor
            .active()
            .unwrap()
            .diff_view()
            .unwrap()
            .new
            .text
            .clone()
    };
    assert_eq!(text(&app), "a.txt");
    assert!(app.step_log_file(true));
    assert_eq!(text(&app), "b.txt");
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "working tree"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn review_can_start_with_only_a_remote_branch_or_tag() {
    let Some((mut app, root)) = git_app("git-review-only-base", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.panels.sidebar.width = crate::theme::MIN_PANEL_WIDTH;
    for reference in ["refs/tags/start", "refs/remotes/origin/main"] {
        git_in(&root, &["update-ref", reference, "HEAD"]);
        app.git_refresh();
        paint(&mut app);
        let (rect, _) = app
            .hits
            .commit
            .iter()
            .find(|(_, t)| *t == CommitTarget::ReviewBranch)
            .copied()
            .unwrap();
        click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
        assert!(app.picker_compares_branch());
        app.picker_accept();
        paint(&mut app);
        let compare = app
            .log_view()
            .and_then(|v| v.compare.as_ref())
            .expect(reference);
        assert_eq!(compare.branches.as_ref().unwrap().other, reference);
        git_in(&root, &["update-ref", "-d", reference]);
    }
    let _ = fs::remove_dir_all(root);
}
