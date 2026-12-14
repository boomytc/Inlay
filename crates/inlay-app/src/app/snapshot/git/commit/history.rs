//! 提交视图中提交历史一组的测试。

use super::*;
use crate::app::git::commit::{HISTORY_LIST_KEEP, HISTORY_MIN};
use crate::app::{CardState, HistoryTarget};
use inlay_editor::git::recent::Side;

/// 先建立带上游引用的提交历史，再打开 Git 模块。
fn commit_history_app(name: &str, dark: bool) -> Option<(App, PathBuf)> {
    let dir = search_folder(name);
    let made = use_template(&dir, Template::CommitHistory, |dir| {
        if !build_repo(dir) {
            return false;
        }
        build_commit_history(dir);
        true
    });
    if !made {
        skip_without_git("无法用 git 建测试仓库");
        return None;
    }
    open_git_app(&dir, dark)
}

/// 建立一段含合并和标签的历史。两个本地提交尚未推送，另有一个提交只在上游。
fn build_commit_history(root: &Path) {
    git_in(root, &["add", "-A"]);
    git_in(root, &["commit", "-q", "-m", "Add entry point"]);
    git_in(root, &["switch", "-q", "-c", "feature"]);
    std::fs::write(root.join("src/new.rs"), "pub fn parse() {}\n").unwrap();
    git_in(root, &["commit", "-q", "-am", "Parse the config file"]);
    git_in(root, &["switch", "-q", "main"]);
    std::fs::write(root.join("README.md"), "# Demo\n").unwrap();
    git_in(root, &["add", "-A"]);
    git_in(root, &["commit", "-q", "-m", "Write the readme"]);
    git_in(
        root,
        &[
            "merge",
            "-q",
            "--no-ff",
            "feature",
            "-m",
            "Merge branch 'feature'",
        ],
    );
    git_in(root, &["branch", "-q", "-D", "feature"]);
    git_in(root, &["tag", "v0.1"]);
    // 上游：在合并提交之上多一个提交。
    git_in(root, &["switch", "-q", "-c", "upstream"]);
    git_in(
        root,
        &["commit", "-q", "--allow-empty", "-m", "Fix a typo upstream"],
    );
    git_in(
        root,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/demo.git",
        ],
    );
    git_in(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git_in(root, &["switch", "-q", "main"]);
    git_in(root, &["branch", "-q", "-D", "upstream"]);
    git_in(root, &["branch", "-q", "--set-upstream-to=origin/main"]);
    std::fs::write(root.join("src/main.rs"), "fn main() { run(); }\n").unwrap();
    git_in(root, &["commit", "-q", "-am", "Run the app on start"]);
    std::fs::write(root.join("src/main.rs"), "fn main() { run(); log(); }\n").unwrap();
    git_in(root, &["commit", "-q", "-am", "Log startup"]);
}

/// 检查不排出各行的行数与排出的各行一致。
fn check_line_count(app: &App) {
    assert_eq!(app.history_line_count(), app.history_lines().len());
}

/// 返回提交历史中说明为 `subject` 的提交的下标和位置。
fn find(app: &App, subject: &str) -> (usize, Side) {
    let recent = app.git.commit.history.recent.as_ref().unwrap();
    let i = (recent.commits.iter()).position(|c| c.subject == subject);
    let i = i.unwrap_or_else(|| panic!("{subject}"));
    (i, recent.sides[i])
}

/// 提交历史在改动列表下面，默认展开；列出当前分支和上游的提交，尚未推送、尚未拉取的各有
/// 区分。点击一个提交在预览标签中依次显示该提交的全部更改，双击在日志中选中该提交；悬停时读取详情
/// 卡片的内容；右键点在提交上弹出提交菜单。
#[test]
fn history_lists_the_branch_and_its_upstream_below_the_changes() {
    let Some((mut app, root)) = commit_history_app("git-commit-history", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    std::fs::write(root.join("notes.txt"), "draft\n").unwrap();
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);

    assert_eq!(find(&app, "Log startup").1, Side::Outgoing);
    assert_eq!(find(&app, "Run the app on start").1, Side::Outgoing);
    assert_eq!(find(&app, "Fix a typo upstream").1, Side::Incoming);
    assert_eq!(find(&app, "Merge branch 'feature'").1, Side::Both);
    assert_eq!(find(&app, "first").1, Side::Both);
    let parts = app.commit_parts();
    let history = parts.history.unwrap();
    assert!(parts.card.unwrap().bottom() < parts.list.y);
    assert_eq!(parts.list.bottom(), history.y);
    assert!(history.bottom() <= app.layout.sidebar.bottom());
    let (i, _) = find(&app, "Write the readme");
    let target = CommitTarget::History(HistoryTarget::Commit(i));
    let (row, _) = *(app.hits.commit.iter())
        .find(|(_, t)| *t == target)
        .unwrap();
    let menu = app.history_context_target(row.x + 40.0, row.y + row.h / 2.0);
    assert_eq!(
        menu.as_deref(),
        Some(app.git.commit.history.commit(i).unwrap().0.oid.as_str())
    );

    // 单击：预览标签中依次显示该提交的全部更改，只读；该行铺选中的底色，各行不变。
    let oid = app.git.commit.history.commit(i).unwrap().0.oid.clone();
    let count = app.history_lines().len();
    app.pointer.last_click = None;
    app.press_commit(target);
    app.poll_combined();
    paint(&mut app);
    assert_eq!(
        app.combined_commit().map(|c| c.oid.as_str()),
        Some(oid.as_str())
    );
    assert!(app.combined_active());
    let title = app.editor.active().unwrap().title.clone().unwrap();
    assert_eq!(title, format!("{} - Write the readme", &oid[..7]));
    let tab = app.combined_tab().unwrap();
    let paths: Vec<_> = tab.sections.iter().map(|s| s.path.clone()).collect();
    assert_eq!(paths, [root.join("README.md")]);
    assert!(matches!(
        tab.sections[0].body,
        crate::app::git::combined::Body::Ready(_)
    ));
    assert_eq!(app.history_lines().len(), count);
    check_line_count(&app);

    // 打开「未提交的更改」：同一个预览标签换回未提交的更改。
    app.open_combined(None);
    assert!(app.combined_commit().is_none() && app.combined_active());
    let tab = app.combined_tab().unwrap();
    assert!(
        tab.sections
            .iter()
            .any(|s| s.path == root.join("notes.txt"))
    );

    // 后台重新读取到新的结果、还没重新绘制时，绘制时记下的下标已对不上：点击和右键不处理。
    app.git.commit.history.outdate();
    app.track_history();
    app.pointer.last_click = None;
    app.press_commit(target);
    assert!(app.combined_commit().is_none());
    assert!(
        app.history_context_target(row.x + 40.0, row.y + row.h / 2.0)
            .is_none()
    );
    paint(&mut app);

    // 双击：在日志标签中选中该提交。
    app.pointer.last_click = None;
    app.on_mouse_move(row.x + 40.0, row.y + row.h / 2.0);
    app.press_commit(target);
    // 第一次按下可能就地读取 Git，耗时超过连击的间隔：第二次按下紧接着第一次（见
    // `double_click`）。
    if let Some(last) = &mut app.pointer.last_click {
        last.at = std::time::Instant::now();
    }
    app.press_commit(target);
    let view = app.editor.active().unwrap().log.as_deref().unwrap();
    assert_eq!(view.selected_oid(), Some(oid.as_str()));
    // 自动模式下日志标签打开时会隐藏提交历史，关闭该日志标签以继续测试提交历史卡片和工具栏。
    app.run_action(Action::CloseTab);
    app.run_action(Action::ShowCommit);
    app.settle_animations();
    paint(&mut app);

    // 悬停提交：在后台读取完整的说明和改动的统计，按提交号记下，显示为详情卡片。
    app.on_mouse_move(row.x + 40.0, row.y + row.h / 2.0);
    paint(&mut app);
    app.poll_commit();
    let Some(CardState::Ready(card)) = app.history_card(i) else {
        panic!("{:?}", app.history_card(i));
    };
    assert_eq!(card.message, "Write the readme");
    assert_eq!((card.files, card.added, card.removed), (1, 1, 0));
    assert!(Hover::Commit(target).has_tooltip());

    // 读取失败：记为失败，鼠标仍停在这一行时不反复读取。
    let oid = app.git.commit.history.commit(i).unwrap().0.oid.clone();
    app.history_card_arrived(oid, Err("failed".into()));
    paint(&mut app);
    assert_eq!(app.history_card(i), Some(&CardState::Failed));

    // 提交历史标题行展开时显示筛选、定位 HEAD、获取、拉取与推送按钮（不含重复的刷新）；
    // 完整日志仍可从顶部按钮打开，且自动模式下打开仓库日志时自动隐藏提交历史。
    let tools = [
        HistoryTarget::Scope,
        HistoryTarget::LocateHead,
        HistoryTarget::Fetch,
        HistoryTarget::Pull,
        HistoryTarget::Push,
    ];
    for tool in tools {
        let hit = CommitTarget::History(tool);
        assert!(
            (app.hits.commit.iter()).any(|(_, t)| *t == hit),
            "missing history toolbar button {tool:?}"
        );
    }
    app.press_commit(CommitTarget::Log);
    assert!(app.editor.active().unwrap().log.is_some());
    app.run_action(Action::ShowCommit);
    app.settle_animations();
    paint(&mut app);
    assert!(app.commit_parts().history.is_none());

    // 关闭日志标签后，提交历史自动恢复。
    app.run_action(Action::CloseTab);
    app.settle_animations();
    paint(&mut app);
    assert!(app.commit_parts().history.is_some());

    // 手动收起整组：只剩标题一行，标题行右侧的工具按钮同步隐藏。
    app.press_commit(CommitTarget::History(HistoryTarget::Title));
    app.settle_animations();
    paint(&mut app);
    let closed = app.commit_parts().history.unwrap();
    assert_eq!(closed.h, crate::app::git::commit::DRAWER_CLOSED);
    assert!(!(app.hits.commit.iter()).any(|(_, t)| *t == target));
    for tool in tools {
        let hit = CommitTarget::History(tool);
        assert!(
            !(app.hits.commit.iter()).any(|(_, t)| *t == hit),
            "collapsed history should hide toolbar button {tool:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// 右键点在提交历史的提交上弹出提交菜单：第一项是「在日志中显示」，没有依赖日志标签的比较和
/// 转到；尚未拉取的提交不能改写。命令作用于提交视图所在的仓库。
#[test]
fn history_commits_offer_the_commit_menu() {
    use crate::app::input::context_menu::{MenuCommand, MenuEntry, MenuTarget};

    let Some((mut app, root)) = commit_history_app("git-commit-history-menu", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    git_in(
        &root,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Tidy up\n\nWith a body.",
        ],
    );
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);
    let right_click_on = |app: &mut App, subject: &str| {
        let (i, _) = find(app, subject);
        let target = CommitTarget::History(HistoryTarget::Commit(i));
        let (row, _) = *(app.hits.commit.iter())
            .find(|(_, t)| *t == target)
            .unwrap();
        right_click(app, (row.x + 60.0, row.y + row.h / 2.0));
        app.git.commit.history.commit(i).unwrap().0.oid.clone()
    };

    let oid = right_click_on(&mut app, "Run the app on start");
    let menu = app.overlays.context_menu.as_ref().unwrap();
    assert_eq!(menu.target, MenuTarget::HistoryCommit(oid.clone()));
    assert_eq!(
        menu.entries[0],
        MenuEntry::Item(MenuCommand::LogShowInLog, true)
    );
    let commands = menu_commands(&app);
    assert!(commands.contains(&(MenuCommand::LogReword, true)));
    assert!(commands.contains(&(MenuCommand::LogPushUpTo, true)));
    for absent in [MenuCommand::LogGoTo, MenuCommand::LogCompareRevision] {
        assert!(!commands.iter().any(|(c, _)| *c == absent), "{absent:?}");
    }
    app.run_menu_command(MenuCommand::LogCopyShortOid);
    assert_eq!(app.clipboard.copied.as_deref(), Some(&oid[..7]));

    // 完整的说明在后台读取后复制。
    right_click_on(&mut app, "Tidy up");
    app.run_menu_command(MenuCommand::LogCopyMessage);
    assert_eq!(
        app.clipboard.copied.as_deref(),
        Some("Tidy up\n\nWith a body.")
    );

    // 尚未拉取的提交不在当前分支上：不能改写。
    right_click_on(&mut app, "Fix a typo upstream");
    assert!(menu_commands(&app).contains(&(MenuCommand::LogReword, false)));

    // 「在日志中显示」：打开日志标签并选中该提交。
    right_click_on(&mut app, "Run the app on start");
    app.run_menu_command(MenuCommand::LogShowInLog);
    paint(&mut app);
    let view = app.editor.active().unwrap().log.as_deref().unwrap();
    assert_eq!(view.selected_oid(), Some(oid.as_str()));
    let _ = std::fs::remove_dir_all(&root);
}

/// 新的提交和移动的引用使提交历史重新读取；换了仓库或仓库还没有提交时不显示这一组。
#[test]
fn history_follows_new_commits_and_hides_without_any() {
    let Some((mut app, root)) = git_app("git-commit-history-follow", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    let count = |app: &App| (app.git.commit.history.recent.as_ref()).map_or(0, |r| r.commits.len());
    assert_eq!(count(&app), 1);
    assert!(
        app.git
            .commit
            .history
            .recent
            .as_ref()
            .unwrap()
            .sides
            .iter()
            .all(|s| *s == Side::Both)
    );

    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-q", "-m", "second"]);
    app.git_refresh();
    paint(&mut app);
    assert_eq!(count(&app), 2);
    // 只移动标签也重新读取：提交上的徽章随之更新。
    git_in(&root, &["tag", "v1"]);
    app.git_refresh();
    paint(&mut app);
    let recent = app.git.commit.history.recent.as_ref().unwrap();
    assert!(
        recent.commits[0]
            .refs
            .contains(&inlay_editor::git::Ref::Tag("v1".into()))
    );

    let empty = search_folder("git-commit-history-empty");
    git_in(&empty, &["init", "-q", "-b", "main"]);
    // 换到另一个仓库：此前仓库的提交立即不再显示，收起的状态保留。
    app.press_commit(CommitTarget::History(HistoryTarget::Title));
    app.git_set_root(Some(empty.clone()));
    app.track_history();
    assert!(app.git.commit.history.recent.is_none());
    assert!(!app.git.commit.history.drawer.open);
    let mut app = app_with(&empty, false);
    app.settings_toggle(Setting::GitModule);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    assert!(app.git.status.is_some());
    assert!(app.git.commit.history.recent.is_none());
    assert!(app.commit_parts().history.is_none());
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&empty);
}

/// 拖动提交历史顶部的分隔线可调整高度（不设内容上限，下限三行，保留上方改动列表四行），
/// 松手后记入全局状态；双击分隔线恢复默认高度，收起时不显示分隔线，换仓库保留自定义高度。
#[test]
fn history_divider_resizes_persists_and_resets_height() {
    let Some((mut app, root)) = commit_history_app("git-commit-history-resize", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    std::fs::write(root.join("notes.txt"), "draft\n").unwrap();
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);

    let default_rows_h = app.history_rows_area().unwrap().h;
    let total_lines = app.history_line_count();
    assert_eq!(default_rows_h, total_lines as f32 * crate::app::COMMIT_ROW);

    // 悬停在分隔线上：变为行高调整光标，悬停目标为 HistoryDivider。
    let div = app.history_divider();
    assert!(div.w > 0.0 && div.h > 0.0);
    let cx = div.x + div.w / 2.0;
    let cy = div.y + div.h / 2.0;
    app.on_mouse_move(cx, cy);
    assert_eq!(app.pointer.hover, Hover::HistoryDivider);
    assert_eq!(
        app.pointer.cursor_icon,
        winit::window::CursorIcon::RowResize
    );

    // 默认状态下仅单击而不拖动，不会锁定高度或写入全局状态。
    click(&mut app, (cx, cy));
    assert_eq!(app.git.commit.history.height, None);
    assert_eq!(app.state.commit_history_height, None);
    app.pointer.last_click = None;

    // 向上拖动：即使超过仓库实际提交总行数也允许拉高并留空，松手后持久化到全局状态。
    let grow = 72.0;
    app.on_mouse_move(cx, cy);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(cx, cy - grow);
    assert_eq!(app.pointer.hover, Hover::HistoryDivider);
    let raised_h = app.history_rows_area().unwrap().h;
    assert!((raised_h - (default_rows_h + grow)).abs() < 0.5);
    assert!(raised_h > total_lines as f32 * crate::app::COMMIT_ROW);
    assert_eq!(app.history_max_scroll(), 0.0);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert_eq!(app.state.commit_history_height, Some(raised_h.round()));

    // 换一个仓库仍保留自定义高度。
    let other = search_folder("git-commit-history-resize-other");
    git_in(&other, &["init", "-q", "-b", "main"]);
    app.git_set_root(Some(other.clone()));
    assert_eq!(app.git.commit.history.height, Some(raised_h));
    app.git_set_root(Some(root.clone()));
    app.git_refresh();
    paint(&mut app);

    // 拖到极高：上方改动列表至少保留 HISTORY_LIST_KEEP，且记录的高度被钳制到实际绘制高度。
    let div = app.history_divider();
    let (cx, cy) = (div.x + div.w / 2.0, div.y + div.h / 2.0);
    app.on_mouse_move(cx, cy);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(cx, 0.0);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    let parts = app.commit_parts();
    assert!(parts.list.h >= HISTORY_LIST_KEEP - 0.5);
    let max_rows_h = app.history_rows_area().unwrap().h;
    assert_eq!(app.git.commit.history.height, Some(max_rows_h));

    // 拖到极矮：钳制在 HISTORY_MIN（三行），不会自动收起。
    let div = app.history_divider();
    let (cx, cy) = (div.x + div.w / 2.0, div.y + div.h / 2.0);
    app.on_mouse_move(cx, cy);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(cx, app.layout.window.bottom());
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert!(app.git.commit.history.drawer.open);
    assert!((app.history_rows_area().unwrap().h - HISTORY_MIN).abs() < 0.5);
    assert_eq!(app.state.commit_history_height, Some(HISTORY_MIN.round()));

    // 双击分隔线恢复默认紧凑高度、清除全局持久化值并即时刷新悬停与光标。
    let div = app.history_divider();
    let (cx, cy) = (div.x + div.w / 2.0, div.y + div.h / 2.0);
    double_click(&mut app, (cx, cy));
    assert_ne!(app.pointer.hover, Hover::HistoryDivider);
    assert_ne!(
        app.pointer.cursor_icon,
        winit::window::CursorIcon::RowResize
    );
    paint(&mut app);
    assert_eq!(app.git.commit.history.height, None);
    assert_eq!(app.state.commit_history_height, None);
    assert!((app.history_rows_area().unwrap().h - default_rows_h).abs() < 0.5);

    // 收起提交历史时不再提供拖动分隔线。
    app.press_commit(CommitTarget::History(HistoryTarget::Title));
    paint(&mut app);
    assert!(!app.git.commit.history.drawer.open);
    assert_eq!(app.history_divider(), Rect::default());

    // 从状态恢复时过小的值按一行保底，且在常规仓库中展开高度仍受 HISTORY_MIN 约束。
    app.state.commit_history_height = Some(10.0);
    app.restore_commit_history_height();
    assert_eq!(app.git.commit.history.height, Some(crate::app::COMMIT_ROW));
    app.press_commit(CommitTarget::History(HistoryTarget::Title));
    paint(&mut app);
    assert!((app.history_rows_area().unwrap().h - HISTORY_MIN).abs() < 0.5);

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&other);
}

/// 提交少于三行时，拖动分隔线以实际行数为下限，不会在轻微拖动时突然跳高到三行。
#[test]
fn short_history_drag_does_not_jump_upward() {
    let Some((mut app, root)) = git_app("git-commit-history-short", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);

    assert_eq!(app.history_line_count(), 1);
    assert_eq!(app.history_rows_area().unwrap().h, crate::app::COMMIT_ROW);

    // 向下拖动仍保持一行高度，不跳高到 HISTORY_MIN。
    let div = app.history_divider();
    let (cx, cy) = (div.x + div.w / 2.0, div.y + div.h / 2.0);
    app.on_mouse_move(cx, cy);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(cx, cy + 20.0);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert!((app.history_rows_area().unwrap().h - crate::app::COMMIT_ROW).abs() < 0.5);
    app.pointer.last_click = None;

    // 向上轻微拖动 12 像素平滑增长到 36 像素，也不跳高到 HISTORY_MIN。
    let div = app.history_divider();
    let (cx, cy) = (div.x + div.w / 2.0, div.y + div.h / 2.0);
    app.on_mouse_move(cx, cy);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(cx, cy - 12.0);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert!((app.history_rows_area().unwrap().h - (crate::app::COMMIT_ROW + 12.0)).abs() < 0.5);

    let _ = std::fs::remove_dir_all(&root);
}

/// 提交历史标题行的分支范围筛选、持久化与定位 HEAD，以及顶部树形/列表切换。
#[test]
fn history_scope_filter_persists_and_locate_head_scrolls_to_head() {
    use inlay_editor::git::recent::RecentScope;

    let Some((mut app, root)) = commit_history_app("git-commit-history-scope", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    // 另建一个分支提交，与 main 区分。
    git_in(&root, &["switch", "-q", "-c", "feature"]);
    git_in(
        &root,
        &["commit", "-q", "--allow-empty", "-m", "Feature tip"],
    );
    git_in(&root, &["switch", "-q", "main"]);
    for n in 1..=12 {
        git_in(
            &root,
            &["commit", "-q", "--allow-empty", "-m", &format!("Main {n}")],
        );
    }
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);

    // 默认自动范围只包含当前分支（main），不含未合并的 feature 分支提交。
    assert_eq!(app.git.commit.history.scope, RecentScope::Auto);
    assert!(
        !app.git
            .commit
            .history
            .recent
            .as_ref()
            .unwrap()
            .commits
            .iter()
            .any(|c| c.subject == "Feature tip")
    );

    // 点击范围按钮展开筛选浮层，选中「全部分支」后可见 feature 提交且写入持久化状态。
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    assert!(app.picker_filters_history());
    let all_row = app
        .overlays
        .picker
        .branch_rows
        .as_ref()
        .unwrap()
        .iter()
        .position(|r| *r == crate::app::git::branch::picker::BranchRow::All)
        .unwrap();
    app.overlays.picker.selected = all_row;
    app.branch_picker_accept();
    paint(&mut app);
    paint(&mut app);
    assert_eq!(app.git.commit.history.scope, RecentScope::All);
    assert_eq!(app.state.commit_history_scope, "all");
    assert!(
        app.git
            .commit
            .history
            .recent
            .as_ref()
            .unwrap()
            .commits
            .iter()
            .any(|c| c.subject == "Feature tip")
    );

    // 向下滚动历史后点击「定位 HEAD」应滚回 HEAD 所在行。
    app.git.commit.history.scroll = app.history_max_scroll();
    assert!(app.git.commit.history.scroll > 0.0);
    app.press_commit(CommitTarget::History(HistoryTarget::LocateHead));
    let expected = (app.history_head_index().unwrap() as f32 * crate::app::COMMIT_ROW)
        .min(app.history_max_scroll());
    assert!((app.git.commit.history.scroll - expected).abs() < 0.5);

    // 顶部「树形/列表切换」按钮即时切换视图模式。
    let before_flat = app.git.commit.flat();
    app.press_commit(CommitTarget::ToggleLayout);
    assert_eq!(app.git.commit.flat(), !before_flat);

    // 恢复持久化范围时能够还原「all」。
    app.git.commit.history.scope = RecentScope::Auto;
    app.restore_commit_history_scope();
    assert_eq!(app.git.commit.history.scope, RecentScope::All);

    let _ = std::fs::remove_dir_all(&root);
}

/// 空筛选结果（如无远程分支时选「远程」）仍保留提交历史标题栏与筛选入口，且收起时切换范围会自动展开；
/// 同时校验拉取（含 ⌥ 变基）、游离 HEAD 推送及筛选按钮的悬停提示与去重。
#[test]
fn empty_filtered_history_stays_accessible_and_tooltips_reflect_state() {
    use inlay_editor::git::recent::RecentScope;
    use winit::keyboard::ModifiersState;

    let Some((mut app, root)) = git_app("git-commit-history-edge", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    // 准备超过一屏数量的本地分支并写入最近分支，确认历史筛选浮层不重复列出「最近」分组。
    for n in 1..=18 {
        git_in(&root, &["branch", "-q", &format!("topic-{n:02}")]);
    }
    app.git.recent_branches = vec!["topic-01".into(), "topic-02".into()];
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);

    // 打开提交历史筛选浮层：顶部包含 Auto/All/Local/Remote，不含重复的 Recent 分组。
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    assert!(app.picker_filters_history());
    let rows = app.overlays.picker.branch_rows.as_ref().unwrap();
    assert!(!rows.iter().any(|r| matches!(
        r,
        crate::app::git::branch::picker::BranchRow::Locals { recent: true, .. }
    )));
    let remote_row = rows
        .iter()
        .position(|r| *r == crate::app::git::branch::picker::BranchRow::RemoteAll)
        .unwrap();
    app.close_picker();

    // 先收起提交历史，再切换为「远程」（本地仓库尚无远程分支）：应自动展开并保留标题栏与空状态行。
    app.press_commit(CommitTarget::History(HistoryTarget::Title));
    assert!(!app.git.commit.history.drawer.open);
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    app.overlays.picker.selected = remote_row;
    app.branch_picker_accept();
    paint(&mut app);
    paint(&mut app);
    assert!(app.git.commit.history.drawer.open);
    assert_eq!(app.git.commit.history.scope, RecentScope::Remote);
    assert!(app.commit_parts().history.is_some());
    assert_eq!(app.history_lines(), vec![crate::app::HistoryLine::Empty]);
    assert!(
        app.hits
            .commit
            .iter()
            .any(|(_, t)| *t == CommitTarget::History(HistoryTarget::Scope))
    );

    // 切回「自动」后恢复正常提交列表。
    app.set_history_scope(RecentScope::Auto);
    paint(&mut app);
    paint(&mut app);
    assert!(matches!(
        app.history_lines().first(),
        Some(crate::app::HistoryLine::Commit(0))
    ));

    // 筛选按钮的悬停提示通过真实绘制链路展示，包含当前范围名称（窄侧栏仅留图标时也能看清当前筛选）。
    let scope_rect = app
        .hits
        .commit
        .iter()
        .find(|(_, t)| *t == CommitTarget::History(HistoryTarget::Scope))
        .unwrap()
        .0;
    app.on_mouse_move(scope_rect.x + 4.0, scope_rect.y + 4.0);
    app.overlays.tooltip.since = Some(
        std::time::Instant::now() - crate::theme::TOOLTIP_DELAY - std::time::Duration::from_secs(1),
    );
    paint(&mut app);
    let scope_tip = app
        .overlays
        .tooltip
        .last
        .borrow()
        .as_ref()
        .map(|(_, text, _)| text.clone())
        .unwrap();
    assert!(
        scope_tip.contains("自动"),
        "scope tip missing active scope: {scope_tip}"
    );

    // 模拟当前分支落后上游 2 个提交：按住 ⌥ 时悬停「拉取」按钮的真实提示包含提交数、上游名与变基说明。
    app.git.remotes = vec!["origin".into()];
    if let Some(branch) = app.git.branches.iter_mut().find(|b| b.current) {
        branch.upstream = Some("origin/main".into());
    }
    if let Some(status) = app.git.status.as_mut() {
        status.behind = 2;
    }
    app.pointer.modifiers = ModifiersState::ALT;
    let pull_rect = app
        .hits
        .commit
        .iter()
        .find(|(_, t)| *t == CommitTarget::History(HistoryTarget::Pull))
        .unwrap()
        .0;
    app.on_mouse_move(pull_rect.x + 4.0, pull_rect.y + 4.0);
    app.overlays.tooltip.since = Some(
        std::time::Instant::now() - crate::theme::TOOLTIP_DELAY - std::time::Duration::from_secs(1),
    );
    paint(&mut app);
    let pull_tip = app
        .overlays
        .tooltip
        .last
        .borrow()
        .as_ref()
        .map(|(_, text, _)| text.clone())
        .unwrap();
    assert!(
        pull_tip.starts_with("拉取并变基\n"),
        "pull tip missing action title: {pull_tip}"
    );
    assert!(pull_tip.contains("2"), "pull tip missing count: {pull_tip}");
    assert!(
        pull_tip.contains("origin/main"),
        "pull tip missing upstream: {pull_tip}"
    );
    assert!(
        pull_tip.contains("变基"),
        "pull tip missing rebase: {pull_tip}"
    );
    app.pointer.modifiers = ModifiersState::empty();

    // 游离 HEAD 时推送不可用，悬停真实提示包含操作名与分离 HEAD 原因。
    git_in(&root, &["checkout", "-q", "--detach", "HEAD"]);
    app.git_refresh();
    app.git.remotes = vec!["origin".into()];
    paint(&mut app);
    assert!(!app.picker_action_enabled(crate::app::PickerPart::Push));
    let push_rect = app
        .hits
        .commit
        .iter()
        .find(|(_, t)| *t == CommitTarget::History(HistoryTarget::Push))
        .unwrap()
        .0;
    app.on_mouse_move(push_rect.x + 4.0, push_rect.y + 4.0);
    app.overlays.tooltip.since = Some(
        std::time::Instant::now() - crate::theme::TOOLTIP_DELAY - std::time::Duration::from_secs(1),
    );
    paint(&mut app);
    let push_tip = app
        .overlays
        .tooltip
        .last
        .borrow()
        .as_ref()
        .map(|(_, text, _)| text.clone())
        .unwrap();
    assert_eq!(push_tip, "推送\n分离 HEAD 状态无法推送");

    let _ = std::fs::remove_dir_all(&root);
}

/// 同名本地分支与标签通过完整引用路径精确区分，重开提交历史筛选浮层时自动展开对应分组/目录并选中当前项；
/// 窄侧栏遍历各种小数宽度时筛选按钮始终保留、不因向上取整溢出而消失；无远程仓库运行时也不在状态栏误显示同步按钮。
#[test]
fn history_scope_disambiguates_refs_reopens_nested_groups_and_survives_narrow_widths() {
    use crate::app::git::branch::picker::BranchRow;
    use inlay_editor::git::recent::RecentScope;

    let Some((mut app, root)) = commit_history_app("git-commit-history-disambiguate", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    // 创建与已有标签 `v0.1` 同名的本地分支并多提交一次，以及嵌套目录下的本地分支 `feature/auth`。
    git_in(&root, &["switch", "-q", "-c", "v0.1"]);
    git_in(
        &root,
        &["commit", "-q", "--allow-empty", "-m", "Branch v0.1 tip"],
    );
    git_in(&root, &["switch", "-q", "-c", "feature/auth"]);
    git_in(
        &root,
        &["commit", "-q", "--allow-empty", "-m", "Feature auth tip"],
    );
    git_in(&root, &["switch", "-q", "main"]);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);

    // 1. 选中标签 `v0.1`：写入完整引用 `refs/tags/v0.1`，提交列表不包含同名本地分支的新提交。
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    let tags_header = app
        .overlays
        .picker
        .branch_rows
        .as_ref()
        .unwrap()
        .iter()
        .position(|r| matches!(r, BranchRow::Tags { .. }))
        .unwrap();
    app.overlays.picker.selected = tags_header;
    app.branch_picker_accept();
    let tag_row = app
        .overlays
        .picker
        .branch_rows
        .as_ref()
        .unwrap()
        .iter()
        .position(|r| matches!(r, BranchRow::Tag(i) if app.git.tags.get(*i).map(String::as_str) == Some("v0.1")))
        .unwrap();
    app.overlays.picker.selected = tag_row;
    app.branch_picker_accept();
    paint(&mut app);
    paint(&mut app);
    assert_eq!(
        app.git.commit.history.scope,
        RecentScope::Ref {
            rev: "refs/tags/v0.1".into(),
            label: "v0.1".into(),
        }
    );
    assert!(
        !app.git
            .commit
            .history
            .recent
            .as_ref()
            .unwrap()
            .commits
            .iter()
            .any(|c| c.subject == "Branch v0.1 tip")
    );

    // 重开提交历史筛选浮层：自动展开标签分组，默认选中且仅在标签行打勾，不误选同名本地分支或回退自动。
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    let rows = app.overlays.picker.branch_rows.as_ref().unwrap();
    let selected = &rows[app.overlays.picker.selected];
    assert!(
        matches!(selected, BranchRow::Tag(i) if app.git.tags.get(*i).map(String::as_str) == Some("v0.1")),
        "expected tag v0.1 selected on reopen, got {selected:?}"
    );
    // 改选同名本地分支 `v0.1`：应切到 `refs/heads/v0.1` 并看到 `Branch v0.1 tip`。
    let branch_v01 = rows
        .iter()
        .position(|r| {
            matches!(r, BranchRow::Branch { index, .. }
                if app.git.branches.get(*index).is_some_and(|b| !b.remote && b.name == "v0.1"))
        })
        .unwrap();
    app.overlays.picker.selected = branch_v01;
    app.branch_picker_accept();
    paint(&mut app);
    paint(&mut app);
    assert_eq!(
        app.git.commit.history.scope,
        RecentScope::Ref {
            rev: "refs/heads/v0.1".into(),
            label: "v0.1".into(),
        }
    );
    assert!(
        app.git
            .commit
            .history
            .recent
            .as_ref()
            .unwrap()
            .commits
            .iter()
            .any(|c| c.subject == "Branch v0.1 tip")
    );

    // 2. 选中嵌套目录下的分支 `feature/auth` 后重开浮层：自动展开 `feature` 目录并选中该分支。
    app.set_history_scope(RecentScope::Ref {
        rev: "refs/heads/feature/auth".into(),
        label: "feature/auth".into(),
    });
    paint(&mut app);
    paint(&mut app);
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    let rows = app.overlays.picker.branch_rows.as_ref().unwrap();
    let selected = &rows[app.overlays.picker.selected];
    assert!(
        matches!(selected, BranchRow::Branch { index, .. }
            if app.git.branches.get(*index).is_some_and(|b| !b.remote && b.name == "feature/auth")),
        "expected nested branch feature/auth selected on reopen, got {selected:?}"
    );
    app.close_picker();

    // 3. 窄侧栏连续宽度（含小数）扫描：筛选按钮始终存在且不与右侧图标按钮重叠。
    for step in 0..=400 {
        let width = 180.0 + step as f32 * 0.35;
        app.layout.sidebar.w = width;
        paint(&mut app);
        let scope = app
            .hits
            .commit
            .iter()
            .find(|(_, t)| *t == CommitTarget::History(HistoryTarget::Scope))
            .map(|(r, _)| *r);
        assert!(
            scope.is_some(),
            "scope button vanished at sidebar width {width}"
        );
        let scope = scope.unwrap();
        for tool in [
            HistoryTarget::LocateHead,
            HistoryTarget::Fetch,
            HistoryTarget::Pull,
            HistoryTarget::Push,
        ] {
            if let Some((rect, _)) = app
                .hits
                .commit
                .iter()
                .find(|(_, t)| *t == CommitTarget::History(tool))
            {
                assert!(
                    scope.right() <= rect.x + 0.5,
                    "scope button overlaps {tool:?} at sidebar width {width}: {scope:?} vs {rect:?}"
                );
            }
        }
    }

    // 4. 无远程仓库即便有本地分支操作正在进行或刚完成，状态栏也不应误显示同步按钮。
    app.git.remotes.clear();
    app.git.branch.running = Some("切换分支".into());
    paint(&mut app);
    assert!(
        !app.hits
            .status
            .iter()
            .any(|(_, item)| *item == crate::app::StatusItem::GitSync)
    );
    app.git.branch.running = None;

    let _ = std::fs::remove_dir_all(&root);
}

/// 提交历史与仓库 Git 日志的动态隐藏联动：
/// 1. 先开底部 Git 日志再切到提交视图时不会错误展开（修复旧的时序漏洞）；
/// 2. 面板中切到单文件历史时不隐藏，切回仓库日志时再次隐藏；
/// 3. 隐藏时自动关闭筛选浮层，且退出日志后保留用户原有的手动折叠状态；
/// 4. 编辑区模式下激活仓库日志标签时隐藏，切到普通文件标签时恢复；
/// 5. 设置为 `Always` 时与日志同屏显示且不自动折叠，设置为 `Off` 时彻底隐藏。
#[test]
fn history_dynamically_hides_with_repo_log_and_respects_setting() {
    use inlay_config::{CommitHistory, LogPlacement};

    let Some((mut app, root)) = commit_history_app("git-commit-history-log-sync", false) else {
        return;
    };
    app.config.git_log_placement = Some(LogPlacement::Panel);
    app.git.panel.docked = true;
    app.config.git_commit_history = Some(CommitHistory::Auto);
    app.git_refresh();

    // 1. 先打开底部仓库 Git 日志，再切到提交视图（此前 recent 尚未加载）：提交历史应保持隐藏。
    app.git_show_log();
    assert!(app.git.panel.open);
    app.run_action(Action::ShowCommit);
    app.settle_animations();
    paint(&mut app);
    paint(&mut app);
    assert!(app.history_suppressed());
    assert!(app.commit_parts().history.is_none());

    // 2. 在底部面板中打开单文件历史：单文件历史不替代仓库提交历史，侧栏提交历史应恢复显示。
    let readme = root.join("README.md");
    app.git_file_history(&readme);
    app.settle_animations();
    paint(&mut app);
    assert!(!app.history_suppressed());
    assert!(app.commit_parts().history.is_some());

    // 切回底部面板里的仓库 Git 日志标签：提交历史再次隐藏。
    app.select_panel_log(0);
    app.settle_animations();
    paint(&mut app);
    assert!(app.history_suppressed());
    assert!(app.commit_parts().history.is_none());

    // 3. 隐藏面板后提交历史恢复；打开筛选浮层后再次打开面板，浮层应自动关闭。
    app.hide_git_panel();
    app.settle_animations();
    paint(&mut app);
    assert!(app.commit_parts().history.is_some());
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    assert!(app.picker_filters_history());
    app.toggle_git_panel();
    app.settle_animations();
    paint(&mut app);
    assert!(!app.picker_filters_history());
    assert!(app.commit_parts().history.is_none());

    // 退出面板后手动折叠提交历史，再开关面板，应保持用户的手动折叠状态（不被强行展开）。
    app.hide_git_panel();
    app.settle_animations();
    paint(&mut app);
    app.press_commit(CommitTarget::History(HistoryTarget::Title));
    app.settle_animations();
    paint(&mut app);
    assert!(!app.git.commit.history.drawer.open);
    app.toggle_git_panel();
    app.settle_animations();
    paint(&mut app);
    assert!(app.commit_parts().history.is_none());
    app.hide_git_panel();
    app.settle_animations();
    paint(&mut app);
    assert!(!app.git.commit.history.drawer.open);
    let closed = app.commit_parts().history.unwrap();
    assert_eq!(closed.h, crate::app::git::commit::DRAWER_CLOSED);

    // 重新展开提交历史以继续验证编辑区模式与设置项。
    app.press_commit(CommitTarget::History(HistoryTarget::Title));
    app.settle_animations();
    paint(&mut app);
    assert!(app.git.commit.history.drawer.open);

    // 4. 编辑区模式：激活仓库日志标签时隐藏，切到普通文件标签时恢复。
    app.set_log_placement(LogPlacement::Editor);
    app.git_show_log();
    app.settle_animations();
    paint(&mut app);
    assert!(app.history_suppressed());
    assert!(app.commit_parts().history.is_none());

    app.open_path(&readme);
    app.settle_animations();
    paint(&mut app);
    assert!(!app.history_suppressed());
    assert!(app.commit_parts().history.is_some());

    // 切回仓库日志标签：再次隐藏。
    app.git_show_log();
    app.settle_animations();
    paint(&mut app);
    assert!(app.history_suppressed());
    assert!(app.commit_parts().history.is_none());

    // 5. 设置切换：Always 时与仓库日志同屏显示且保持展开；Off 时即使关掉日志也不显示。
    app.set_commit_history(CommitHistory::Always);
    app.settle_animations();
    paint(&mut app);
    assert!(!app.history_suppressed());
    assert!(app.git.commit.history.drawer.open);
    assert!(app.commit_parts().history.is_some());

    app.set_commit_history(CommitHistory::Off);
    app.run_action(Action::CloseTab);
    app.settle_animations();
    paint(&mut app);
    assert!(app.git.commit.history.recent.is_none());
    assert!(app.commit_parts().history.is_none());

    app.set_commit_history(CommitHistory::Auto);
    app.settle_animations();
    paint(&mut app);
    paint(&mut app);
    assert!(app.commit_parts().history.is_some());

    let _ = std::fs::remove_dir_all(&root);
}

/// 设置页「提交历史」下拉菜单完整交互：打开菜单 -> 校验勾选态 -> 选择项 -> 校验变更状态 -> 重置回默认。
#[test]
fn history_commit_history_settings_menu_and_reset() {
    use crate::app::input::context_menu::{MenuCommand, MenuTarget};
    use crate::layout::{Setting, SettingControl};
    use inlay_config::CommitHistory;

    let Some((mut app, root)) = commit_history_app("git-commit-history-settings-ui", false) else {
        return;
    };
    app.config.git_commit_history = None;
    app.open_settings();
    app.settings_show_page(crate::layout::SettingsPage::Git);
    paint(&mut app);
    assert_eq!(Setting::GitCommitHistory.control(), SettingControl::Choice);

    // 默认选中「自动」（下标 0）。
    app.settings_open_menu(Setting::GitCommitHistory);
    assert_eq!(
        app.overlays.context_menu.as_ref().map(|m| &m.target),
        Some(&MenuTarget::CommitHistory)
    );
    assert!(app.menu_checked(MenuCommand::CommitHistory(0)));
    assert!(!app.menu_checked(MenuCommand::CommitHistory(1)));
    assert!(!app.menu_checked(MenuCommand::CommitHistory(2)));

    // 选择「始终显示」（下标 1），配置与已修改标记同步更新。
    app.run_menu_command(MenuCommand::CommitHistory(1));
    assert_eq!(app.config.git_commit_history, Some(CommitHistory::Always));
    app.refresh_changed_settings();
    assert!(app.settings.changed.contains(&Setting::GitCommitHistory));
    app.settings_open_menu(Setting::GitCommitHistory);
    assert!(app.menu_checked(MenuCommand::CommitHistory(1)));

    // 选择「关闭」（下标 2），再重置回默认。
    app.run_menu_command(MenuCommand::CommitHistory(2));
    assert_eq!(app.config.git_commit_history, Some(CommitHistory::Off));
    app.refresh_changed_settings();
    assert!(app.settings.changed.contains(&Setting::GitCommitHistory));

    app.settings_reset(Setting::GitCommitHistory);
    assert_eq!(app.config.git_commit_history, None);
    assert!(!app.config.is_set("git.commitHistory"));
    app.refresh_changed_settings();
    assert!(!app.settings.changed.contains(&Setting::GitCommitHistory));
    app.settings_open_menu(Setting::GitCommitHistory);
    assert!(app.menu_checked(MenuCommand::CommitHistory(0)));

    let _ = std::fs::remove_dir_all(&root);
}

/// 矮窗口面板排不下、面板/编辑区迁移、编辑区分栏显示仓库日志，以及隐藏侧栏期间切日志再重开侧栏的联动。
#[test]
fn history_handles_short_window_log_moves_split_panes_and_hidden_sidebar() {
    use crate::app::animation::{Spring, SpringPreset};
    use crate::layout::SidebarView;
    use inlay_config::{CommitHistory, LogPlacement};

    let Some((mut app, root)) = commit_history_app("git-commit-history-edges", false) else {
        return;
    };
    app.config.git_log_placement = Some(LogPlacement::Panel);
    app.git.panel.docked = true;
    app.config.git_commit_history = Some(CommitHistory::Auto);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);
    assert!(app.commit_parts().history.is_some());

    // 1. 面板打开动画首帧（share == 0、layout.git_panel.h == 0）但窗口高度足够：仍应立即判定可见，
    //    让提交历史随面板同步开始隐藏。
    app.git_show_log();
    assert!(app.git_panel_shown());
    app.git.panel.motion = Some(Spring::unit(0.0, 1.0, SpringPreset::Layout));
    app.layout.git_panel = Rect::default();
    assert!(!app.git_panel_shown());
    assert!(app.git_panel_fits());
    assert!(app.repo_log_visible());
    assert!(app.history_suppressed());
    app.git.panel.motion = None;
    app.relayout();

    // 2. 窗口缩矮到放不下 Git 面板（!full && room < MIN_HEIGHT）：面板不显示时提交历史不能被压制。
    let short = offscreen(&app, (1200.0, 390.0), SCALE);
    app.frame.renderer = Some(short);
    app.relayout();
    assert!(app.git.panel.open);
    assert_eq!(app.layout.git_panel.h, 0.0);
    assert!(!app.git_panel_shown());
    assert!(!app.git_panel_fits());
    assert!(!app.repo_log_visible());
    assert!(!app.history_suppressed());
    paint(&mut app);
    assert!(app.commit_parts().history.is_some());

    // 矮窗口下最大化 Git 面板：面板可见，提交历史重新隐藏。
    app.toggle_git_panel_full();
    assert!(app.git.panel.full && app.git_panel_fits());
    assert!(app.repo_log_visible() && app.history_suppressed());
    paint(&mut app);
    assert!(app.commit_parts().history.is_none());
    app.toggle_git_panel_full();

    // 恢复常规窗口高度。
    let normal = offscreen(&app, SIZE, SCALE);
    app.frame.renderer = Some(normal);
    app.relayout();
    paint(&mut app);
    assert!(app.history_suppressed());

    // 3. 面板隐藏时把仓库日志移至编辑区：立即收起提交历史筛选浮层并压制提交历史；
    //    移回面板或关闭全部面板日志后状态始终自洽。
    app.hide_git_panel();
    paint(&mut app);
    assert!(app.commit_parts().history.is_some());
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    assert!(app.picker_filters_history());
    app.move_logs_to_editor();
    assert!(!app.git.panel.docked);
    assert!(app.history_suppressed());
    assert!(!app.picker_filters_history());
    paint(&mut app);
    assert!(app.commit_parts().history.is_none());

    // 在非提交视图下把日志移回面板并关闭全部面板日志：drawer.settled 直接对齐，无残留状态。
    app.set_sidebar_view(SidebarView::Files);
    app.move_logs_to_panel(true);
    assert!(app.git.panel.docked && app.git.panel.open);
    assert!(app.history_suppressed());
    assert_eq!(app.git.commit.history.drawer.settled, 0.0);
    app.close_panel_logs();
    assert!(!app.git.panel.open && !app.history_suppressed());
    assert!(app.git.commit.history.drawer.settled > 0.0);
    app.set_sidebar_view(SidebarView::Commit);
    paint(&mut app);
    assert!(app.commit_parts().history.is_some());

    // 4. 编辑区分栏：一侧显示仓库日志、焦点切到另一侧普通文件时，提交历史保持隐藏不反复跳动。
    app.set_log_placement(LogPlacement::Editor);
    app.git_show_log();
    paint(&mut app);
    assert!(app.history_suppressed());
    assert!(app.run_action(Action::SplitRight));
    let readme = root.join("README.md");
    app.open_path(&readme);
    paint(&mut app);
    assert!(app.editor.active().and_then(|d| d.log.as_ref()).is_none());
    assert!(app.repo_log_visible());
    assert!(app.history_suppressed());
    assert!(app.commit_parts().history.is_none());
    // 关掉另一窗格里的仓库日志后恢复显示。
    let other = app.editor.panes.others[0].id;
    app.focus_pane(other);
    app.run_action(Action::CloseTab);
    paint(&mut app);
    assert!(!app.repo_log_visible());
    assert!(!app.history_suppressed());
    assert!(app.commit_parts().history.is_some());

    // 5. 隐藏侧栏（视图保持 Commit）期间切换仓库日志，再展开侧栏时直接 snap，无残留动画。
    app.set_sidebar(false);
    app.git_show_log();
    app.set_sidebar(true);
    assert_eq!(app.panels.sidebar.view, SidebarView::Commit);
    assert!(app.history_suppressed());
    assert_eq!(app.git.commit.history.drawer.settled, 0.0);
    assert!(app.git.commit.history.drawer.motion.is_none());
    assert!(app.commit_parts().history.is_none());

    app.set_sidebar(false);
    app.open_path(&readme);
    app.set_sidebar(true);
    assert!(!app.history_suppressed());
    assert!(app.git.commit.history.drawer.settled > 0.0);
    assert!(app.git.commit.history.drawer.motion.is_none());

    let _ = std::fs::remove_dir_all(&root);
}

/// 恢复过渡期间标题命中区不溢出覆盖下方抽屉、箭头保持稳定；
/// 热切到 `CommitHistory::Off` 时立即清理浮层/悬停/拖动/光标且无空白占位，重绘前窗口期不误触发。
#[test]
fn history_recovery_clips_title_hit_and_off_clears_overlays_immediately() {
    use crate::app::animation::{Spring, SpringPreset};
    use crate::app::{Drag, Scrollbar};
    use inlay_config::CommitHistory;
    use winit::window::CursorIcon;

    let Some((mut app, root)) = commit_history_app("git-commit-history-clip-and-off", false) else {
        return;
    };
    // 制造一条储藏，使「储藏」抽屉紧跟在提交历史下方，验证标题命中区裁剪不抢占下方点击。
    std::fs::write(root.join("README.md"), "stashed edit\n").unwrap();
    git_in(&root, &["stash", "push", "-q", "-m", "below-history"]);

    app.config.git_commit_history = Some(CommitHistory::Auto);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    paint(&mut app);
    assert!(app.commit_parts().history.is_some());
    assert!(app.commit_parts().stashes.is_some());

    // 1. 模拟恢复过渡初期（0 < area.h < DRAWER_CLOSED）：箭头稳定为 1.0，标题命中区严格裁剪在
    //    area 内，不会向下溢出覆盖下方的储藏标题。
    let open_h = app.git.commit.history.drawer.settled;
    app.git.commit.history.drawer.motion =
        Some(Spring::new(10.0, open_h, 0.0, SpringPreset::Layout));
    assert_eq!(app.history_chevron(), 1.0);
    let area = app.commit_parts().history.unwrap();
    let stashes = app.commit_parts().stashes.unwrap();
    assert!(area.h < crate::app::git::commit::DRAWER_CLOSED);
    paint(&mut app);
    let title_hit = app
        .hits
        .commit
        .iter()
        .find(|(_, target)| *target == CommitTarget::History(HistoryTarget::Title))
        .map(|(rect, _)| *rect)
        .unwrap();
    assert!(
        title_hit.bottom() <= area.bottom() + 0.5,
        "title hit spilled below history area: {title_hit:?} vs {area:?}"
    );
    let stash_y = stashes.y + crate::app::DRAWER_TOP + 10.0;
    assert_eq!(
        crate::layout::hit(&app.hits.commit, stashes.x + 24.0, stash_y),
        Some(CommitTarget::Stashes)
    );

    // 恢复正常展开态。
    app.git.commit.history.drawer.motion = None;
    paint(&mut app);

    // 2. 跨窗口热切到 CommitHistory::Off：立即清理 recent/asked、浮层、滚动条拖动、分隔线悬停、
    //    光标样式与残留命中区，且不留空白占位高度。
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    assert!(app.picker_filters_history());
    app.pointer.drag = Drag::Scrollbar {
        bar: Scrollbar::CommitHistory,
        grab: 0.0,
    };
    app.set_hover(Hover::HistoryDivider);
    app.pointer.cursor_icon = CursorIcon::RowResize;
    assert!(
        app.hits
            .commit
            .iter()
            .any(|(_, t)| matches!(t, CommitTarget::History(_)))
    );

    let mut config = app.config.clone();
    config.git_commit_history = Some(CommitHistory::Off);
    app.adopt_config(config);
    assert!(app.git.commit.history.recent.is_none());
    assert_eq!(app.git.commit.history.drawer.settled, 0.0);
    assert!(app.git.commit.history.drawer.motion.is_none());
    assert_eq!(app.history_section_height(), 0.0);
    assert!(app.commit_parts().history.is_none());
    assert!(!app.picker_filters_history());
    assert!(matches!(app.pointer.drag, Drag::None));
    assert_eq!(app.pointer.hover, Hover::None);
    assert_eq!(app.pointer.cursor_icon, CursorIcon::Default);
    assert!(
        !app.hits
            .commit
            .iter()
            .any(|(_, t)| matches!(t, CommitTarget::History(_)))
    );

    // 3. 切回 Auto 重绘后，模拟重绘前窗口期（config 已改为 Off 但尚未重绘）：
    //    press_history 与 history_context_target 均应拒绝误触发。
    app.set_commit_history(CommitHistory::Auto);
    paint(&mut app);
    paint(&mut app);
    let commit_rect = app
        .hits
        .commit
        .iter()
        .find(|(_, t)| matches!(t, CommitTarget::History(HistoryTarget::Commit(0))))
        .map(|(rect, _)| *rect)
        .unwrap();
    assert!(
        app.history_context_target(commit_rect.x + 8.0, commit_rect.y + 8.0)
            .is_some()
    );
    app.config.git_commit_history = Some(CommitHistory::Off);
    assert!(
        app.history_context_target(commit_rect.x + 8.0, commit_rect.y + 8.0)
            .is_none()
    );
    let open_before = app.git.commit.history.drawer.open;
    app.press_commit(CommitTarget::History(HistoryTarget::Title));
    app.press_commit(CommitTarget::History(HistoryTarget::Scope));
    assert_eq!(app.git.commit.history.drawer.open, open_before);
    assert!(!app.picker_filters_history());

    let _ = std::fs::remove_dir_all(&root);
}
