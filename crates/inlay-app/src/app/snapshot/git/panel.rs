//! Git 面板的测试：面板模式下日志在编辑区下方的面板中，与编辑区的标签之间整体移动。

use super::*;
use crate::app::git::log::LogTarget;
use crate::app::git::panel::PanelHit;
use inlay_git::log::LogView;

/// 打开一个有历史的仓库，切到面板模式（测试默认是编辑区模式），按 ⌘9 显示面板。
fn panel_app(name: &str, dark: bool) -> Option<(App, PathBuf)> {
    let dir = search_folder(name);
    let made = use_template(&dir, Template::Panel, |dir| {
        if !build_repo(dir) {
            return false;
        }
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-q", "-m", "base"]);
        build_log_history(dir, 6);
        true
    });
    if !made {
        skip_without_git("无法用 git 建测试仓库");
        return None;
    }
    let (mut app, root) = open_git_app(&dir, dark)?;
    app.config.git_log_placement = Some(inlay_config::LogPlacement::Panel);
    app.git.panel.docked = true;
    app.git_refresh();
    app.run_action(Action::GitShowLog);
    paint(&mut app);
    Some((app, root))
}

/// ⌘9 在窗口底部显示 Git 面板，横跨侧栏和编辑区，日志在其中、不占编辑区的标签；焦点在面板上
/// 时再按隐藏，再按显示原来的日志。
#[test]
fn the_log_opens_in_a_panel_below_the_editor() {
    let Some((mut app, root)) = panel_app("git-panel", false) else {
        return;
    };
    assert!(app.git_panel_shown() && app.log_active());
    assert_eq!(app.focus, Focus::GitPanel);
    let (panel, editor, sidebar) = (app.layout.git_panel, app.layout.editor, app.layout.sidebar);
    assert!(panel.h > 0.0 && editor.bottom() < panel.y && sidebar.bottom() < panel.y);
    assert_eq!((panel.x, panel.right()), (sidebar.x, editor.right()));
    assert_eq!(panel.bottom(), app.layout.status.y);
    assert!(
        !app.editor
            .documents
            .iter()
            .any(|d| d.panel_ref::<LogView>().is_some())
    );
    let view = app.log_view().unwrap();
    assert!(view.commits.len() > 3);
    // 日志画在面板里：提交的行在面板中，点击、按键都作用于面板里的日志。
    let (row, _) = *(app.hits.log.iter())
        .find(|(_, t)| *t == LogTarget::Row(2))
        .unwrap();
    assert!(panel.contains(row.x + 4.0, row.y + 4.0));
    app.press_log(LogTarget::Row(2));
    app.log_key(&Key::Named(NamedKey::ArrowDown));
    assert_eq!(app.log_view().unwrap().selected, Some(3));
    // 编辑文字的命令不作用于编辑区的文档。
    assert!(!app.action_available(Action::SelectAll));
    assert!(app.action_available(Action::Copy));

    let id = app.log_doc().unwrap().id;
    app.run_action(Action::GitShowLog);
    assert!(!app.git_panel_shown());
    assert_ne!(app.focus, Focus::GitPanel);
    app.run_action(Action::GitShowLog);
    assert!(app.git_panel_shown());
    assert_eq!(app.log_doc().unwrap().id, id);
    assert_eq!(app.log_view().unwrap().selected, Some(3));
    let _ = std::fs::remove_dir_all(&root);
}

/// 「移至编辑区」把日志变成编辑区的标签、关闭面板；标签栏右端的「移至面板」再移回去，选中的
/// 提交不变。两个按钮不改设置中的日志位置：移到编辑区的日志关闭后，状态栏仍有 Git 面板开关。
#[test]
fn the_log_moves_between_the_panel_and_an_editor_tab() {
    let Some((mut app, root)) = panel_app("git-panel-move", false) else {
        return;
    };
    app.press_log(LogTarget::Row(1));
    app.press_git_panel(PanelHit::ToEditor);
    assert!(!app.git.panel.docked && !app.git_panel_shown());
    assert_eq!(app.layout.git_panel.h, 0.0);
    let doc = app.editor.active().unwrap();
    assert!(doc.panel_ref::<LogView>().is_some());
    assert_eq!(app.log_view().unwrap().selected, Some(1));
    paint(&mut app);
    assert!(app.layout.terminal_return.w > 0.0);

    app.press_git_panel(PanelHit::ToPanel);
    assert!(app.git.panel.docked && app.git_panel_shown());
    assert!(
        !app.editor
            .documents
            .iter()
            .any(|d| d.panel_ref::<LogView>().is_some())
    );
    assert_eq!(app.log_view().unwrap().selected, Some(1));

    app.press_git_panel(PanelHit::ToEditor);
    app.run_action(Action::CloseTab);
    assert!(app.git.panel.docked && app.git_panel_button());
    let placement = app.config.git_log_placement;
    assert_eq!(placement, Some(inlay_config::LogPlacement::Panel));
    let _ = std::fs::remove_dir_all(&root);
}

/// 最大化的面板盖在侧栏、编辑区和终端上面：其中的悬停、滚轮和右键都归面板里的日志，不落到
/// 下面的文件树或编辑区。
#[test]
fn a_maximized_panel_takes_the_input_over_the_sidebar() {
    use crate::app::input::context_menu::MenuTarget;
    use crate::app::scroll::ScrollTarget;

    let Some((mut app, root)) = panel_app("git-panel-full", false) else {
        return;
    };
    app.press_git_panel(PanelHit::Maximize);
    paint(&mut app);
    // 分支面板在侧栏的位置上。
    let branches = app.log_parts().branches;
    assert!(
        app.layout
            .sidebar
            .contains(branches.x + 20.0, branches.y + 20.0)
    );
    let at = (branches.x + 20.0, branches.y + 60.0);
    app.on_mouse_move(at.0, at.1);
    assert!(matches!(
        app.pointer.hover,
        Hover::Log(_) | Hover::GitPanel(_)
    ));
    assert_eq!(app.scroll_target_at(at.0, at.1), ScrollTarget::LogBranches);
    // 分支面板的一行在文件树的位置上：右键是分支的菜单，不是文件树的菜单。
    let sidebar = app.layout.sidebar;
    let (row, _) = *(app.hits.log.iter())
        .find(|(r, t)| {
            let (x, y) = (r.x + 20.0, r.y + r.h / 2.0);
            matches!(t, LogTarget::BranchRow(_))
                && sidebar.contains(x, y)
                && app.log_branch_context_target(x, y).is_some()
        })
        .unwrap();
    assert!(app.layout.tree.contains(row.x + 20.0, row.y + row.h / 2.0));
    right_click(&mut app, (row.x + 20.0, row.y + row.h / 2.0));
    let menu = app.overlays.context_menu.as_ref().map(|m| m.target.clone());
    assert!(matches!(menu, Some(MenuTarget::BranchOps(_))), "{menu:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// 设置里的「日志位置」：改为编辑区时已打开的日志变成编辑区的标签，并写入配置；启动时按配置
/// 决定日志在哪里。
#[test]
fn the_log_placement_setting_moves_the_logs_and_is_remembered() {
    use inlay_config::LogPlacement;

    let Some((mut app, root)) = panel_app("git-panel-setting", false) else {
        return;
    };
    app.set_log_placement(LogPlacement::Editor);
    assert!(!app.git.panel.docked && !app.git_panel_shown());
    assert!(
        app.editor
            .active()
            .unwrap()
            .panel_ref::<LogView>()
            .is_some()
    );
    app.set_log_placement(LogPlacement::Panel);
    assert!(app.git_panel_shown());
    // 另一个窗口改了配置文件：本窗口随之移动日志。
    let mut config = app.config.clone();
    config.git_log_placement = Some(LogPlacement::Editor);
    app.adopt_config(config);
    assert!(!app.git.panel.docked);
    // 另一个窗口改回面板：日志移回面板，但不抢本窗口的焦点。
    app.focus = Focus::Editor;
    let mut config = app.config.clone();
    config.git_log_placement = Some(LogPlacement::Panel);
    app.adopt_config(config);
    assert!(app.git_panel_shown());
    assert_eq!(app.focus, Focus::Editor);
    app.set_log_placement(LogPlacement::Editor);
    assert!(
        app.editor
            .active()
            .unwrap()
            .panel_ref::<LogView>()
            .is_some()
    );

    let config = Config {
        git_log_placement: Some(LogPlacement::Editor),
        ..Config::default()
    };
    let fresh = App::for_test(Editor::default(), config);
    assert!(!fresh.git.panel.docked);
    let fresh = App::for_test(Editor::default(), Config::default());
    assert!(fresh.git.panel.docked);
    let _ = std::fs::remove_dir_all(&root);
}

/// 焦点不在面板上时，编辑区的后退、前进不被面板中的日志接走；焦点在面板上时 `⌘W` 关的是面板
/// 中的日志，没有编辑区标签时也不改为关闭窗口。
#[test]
fn editor_keys_stay_with_the_editor_unless_the_panel_has_focus() {
    let Some((mut app, root)) = panel_app("git-panel-keys", false) else {
        return;
    };
    let oid = app.log_view().unwrap().commits[2].oid.clone();
    app.git.log.back.push(oid);
    app.focus = Focus::Editor;
    assert!(!app.log_navigate(false));
    assert_eq!(app.git.log.back.len(), 1);
    app.focus = Focus::GitPanel;
    assert!(app.log_navigate(false));

    assert!(app.editor.documents.is_empty());
    assert_eq!(app.keyboard_action(Action::CloseTab), Action::CloseTab);
    app.focus = Focus::LogFilter;
    app.run_action(Action::CloseTab);
    assert!(app.git.panel.docs.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

/// 关闭目录时面板中的日志一同关闭，面板隐藏。
#[test]
fn closing_the_folder_closes_the_panel_logs() {
    let Some((mut app, root)) = panel_app("git-panel-close-folder", false) else {
        return;
    };
    app.git_file_history(&root.join("src/main.rs"));
    assert_eq!(app.git.panel.docs.len(), 2);
    app.close_folder_now();
    assert!(app.git.panel.docs.is_empty());
    assert!(!app.git_panel_shown() && !app.git.panel.open);
    let _ = std::fs::remove_dir_all(&root);
}

/// 同底互斥、右停靠并存：底部终端与底部 Git 面板互不叠放；终端停靠在右侧时允许两者同时打开。
#[test]
fn bottom_terminal_and_git_panel_are_mutually_exclusive_while_right_terminal_coexists() {
    use crate::app::terminal::Dock;

    let Some((mut app, root)) = panel_app("git-panel-terminal-coop", false) else {
        return;
    };
    app.config.terminal_enabled = Some(true);
    app.config.terminal_right = Some(false);
    assert!(app.git_panel_shown());

    // 终端停靠在底部：打开底部终端自动隐藏 Git 面板。
    app.set_dock_open(Dock::Primary, true);
    app.relayout();
    paint(&mut app);
    assert!(app.terminal_dock_shown(Dock::Primary));
    assert!(!app.git.panel.open && !app.git_panel_shown());

    // 再打开 Git 面板时自动隐藏底部终端面板。
    app.toggle_git_panel();
    paint(&mut app);
    assert!(app.git_panel_shown());
    assert!(!app.terminal.primary.open && !app.terminal_dock_shown(Dock::Primary));

    // 终端改停靠在右侧：打开右侧终端与底部 Git 面板允许并存。
    app.config.terminal_right = Some(true);
    app.set_dock_open(Dock::Primary, true);
    app.relayout();
    paint(&mut app);
    assert!(app.terminal_dock_shown(Dock::Primary));
    assert!(app.git_panel_shown());

    // 再次切换（先关再开）Git 面板时，右侧终端保持打开不被隐藏。
    app.hide_git_panel();
    app.toggle_git_panel();
    paint(&mut app);
    assert!(app.terminal_dock_shown(Dock::Primary));
    assert!(app.git_panel_shown());

    let _ = std::fs::remove_dir_all(&root);
}

/// 退出 Git 面板最大化防遮挡：`make_room_for_editor`、打开文件、切换标签与切换侧栏视图均自动还原 `full`。
#[test]
fn git_panel_full_exits_when_revealing_editor_or_sidebar() {
    use crate::layout::SidebarView;

    let Some((mut app, root)) = panel_app("git-panel-exit-full", false) else {
        return;
    };
    app.open_path(&root.join("src/main.rs"));
    app.new_file();
    assert_eq!(app.editor.tab_count(), 2);

    // 1. `make_room_for_editor`（供打开差异、本地差异等共用）还原 `git.panel.full`。
    app.press_git_panel(PanelHit::Maximize);
    assert!(app.git.panel.full);
    app.make_room_for_editor();
    app.relayout();
    assert!(!app.git.panel.full && app.git_panel_shown());

    // 2. 点击/切换编辑区顶栏标签自动退出 `git.panel.full`。
    app.press_git_panel(PanelHit::Maximize);
    assert!(app.git.panel.full);
    app.activate_tab(0);
    assert!(!app.git.panel.full);

    // 3. 通过打开文件（快速打开同路径）自动退出 `git.panel.full`。
    app.press_git_panel(PanelHit::Maximize);
    assert!(app.git.panel.full);
    app.open_path(&root.join("src/main.rs"));
    assert!(!app.git.panel.full);

    // 4. 切换侧栏视图自动退出 `git.panel.full`。
    app.press_git_panel(PanelHit::Maximize);
    assert!(app.git.panel.full);
    app.set_sidebar_view(SidebarView::Search);
    assert!(!app.git.panel.full);

    // 即使切到当前已选中的侧栏视图，同样退出 `git.panel.full` 露出侧栏。
    app.press_git_panel(PanelHit::Maximize);
    assert!(app.git.panel.full);
    app.set_sidebar_view(SidebarView::Search);
    assert!(!app.git.panel.full);

    let _ = std::fs::remove_dir_all(&root);
}

/// 矮窗口下状态栏终端图标按实际可见尺寸判断高亮；空间不足时打开面板给出 `flash` 提示。
#[test]
fn short_window_flashes_space_hint_and_terminal_visibility_matches_layout() {
    use crate::app::terminal::Dock;

    let Some((mut app, root)) = panel_app("git-panel-short-hint", false) else {
        return;
    };
    app.config.terminal_enabled = Some(true);
    app.config.terminal_right = Some(false);
    app.hide_git_panel();

    let short = offscreen(&app, (1200.0, 280.0), SCALE);
    app.frame.renderer = Some(short);
    app.relayout();
    paint(&mut app);

    // 矮窗口打开 Git 面板：放不下，给出窗口空间不足提示且面板未显示。
    app.clear_flash();
    app.click_git_panel_button();
    paint(&mut app);
    assert!(!app.git_panel_shown());
    assert_eq!(
        app.status.message.as_deref(),
        Some(inlay_i18n::t!("workspace-panel-too-small"))
    );

    // 矮窗口打开底部终端：放不下，实际可见判断为假且给出提示。
    app.clear_flash();
    app.click_terminal_button();
    paint(&mut app);
    assert_eq!(app.layout.terminal.h, 0.0);
    assert!(!app.terminal_dock_shown(Dock::Primary));
    assert_eq!(
        app.status.message.as_deref(),
        Some(inlay_i18n::t!("workspace-panel-too-small"))
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Git 面板标题行在多标签溢出时支持横向滚动，且切换标签后自动滚入当前标签。
#[test]
fn git_panel_header_tabs_scroll_horizontally_when_overflowing() {
    use crate::app::scroll::ScrollTarget;

    let Some((mut app, root)) = panel_app("git-panel-tab-scroll", false) else {
        return;
    };
    let narrow = offscreen(&app, (560.0, 680.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.measure_fonts();
    for i in 0..8 {
        app.open_log_document(&format!("Long File History Tab Name {i}"));
    }
    app.relayout();
    paint(&mut app);

    assert!(
        app.git.panel.tab_max_scroll > 0.0,
        "多标签溢出时应产生正的最大横向滚动量"
    );
    let header_pt = (app.layout.git_panel.x + 40.0, app.layout.git_panel.y + 12.0);
    assert_eq!(
        app.scroll_target_at(header_pt.0, header_pt.1),
        ScrollTarget::GitPanelTabs
    );
    let before = app.git.panel.tab_scroll;
    app.scroll_target_by(ScrollTarget::GitPanelTabs, header_pt, false, (0.0, 120.0));
    assert!(app.git.panel.tab_scroll < before);

    // 切回第 0 个标签后，下一次绘制自动滚到最左端使其可见。
    app.select_panel_log(0);
    paint(&mut app);
    assert_eq!(app.git.panel.tab_scroll, 0.0);

    let _ = std::fs::remove_dir_all(&root);
}

/// 回归：编辑区 Git 日志标签的筛选框内嵌 `✕` 按钮被最大化终端遮挡时，悬停与点击不得穿透。
#[test]
fn maximized_terminal_blocks_occluded_editor_log_clear_button() {
    use crate::app::{Focus, Hover, terminal::Dock};

    let Some((mut app, root)) = panel_app("git-log-clear-occluded", false) else {
        return;
    };
    app.press_git_panel(PanelHit::ToEditor);
    app.git.log.filter.set_text("hello");
    app.log_filter_changed();
    app.relayout();
    paint(&mut app);

    let (clear_rect, _) = *app
        .hits
        .search_field_clears
        .iter()
        .find(|(_, f)| *f == Focus::LogFilter)
        .expect("编辑区 Git 日志筛选框有内容时应绘制内嵌清除按钮");
    let pt = (
        clear_rect.x + clear_rect.w / 2.0,
        clear_rect.y + clear_rect.h / 2.0,
    );

    // 打开并最大化终端面板盖住编辑区。
    app.config.terminal_enabled = Some(true);
    app.config.terminal_right = Some(false);
    app.set_dock_open(Dock::Primary, true);
    app.set_terminal_maximized(Dock::Primary, true);
    app.settle_animations();
    app.relayout();
    paint(&mut app);
    assert!(
        app.terminal_contains(pt.0, pt.1),
        "最大化终端应覆盖编辑区日志筛选框清除按钮位置：{pt:?}"
    );

    app.on_mouse_move(pt.0, pt.1);
    assert_ne!(
        app.pointer.hover,
        Hover::SearchFieldClear(Focus::LogFilter),
        "最大化终端遮挡下不应悬停命中底层日志筛选框清除按钮"
    );
    click(&mut app, pt);
    assert_eq!(
        app.git.log.filter.text(),
        "hello",
        "点击被最大化终端遮挡的坐标不应清空底层日志筛选框"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// 底部 Git 面板 `Esc` 退出链：依次退出比较/范围多选 → 还原最大化 → 切回编辑区焦点；
/// 筛选结果为 0 条提交时同样生效。
#[test]
fn git_panel_escape_exits_compare_range_maximize_and_focus_even_when_empty() {
    let Some((mut app, root)) = panel_app("git-panel-esc-chain", false) else {
        return;
    };
    assert_eq!(app.focus, Focus::GitPanel);
    assert!(app.log_view().unwrap().commits.len() >= 3);

    // 1. 比较 + 最大化：依次取消比较 → 退出最大化 → 切回编辑区焦点。
    app.press_log(LogTarget::Row(0));
    app.pointer.modifiers = command_modifiers();
    app.press_log(LogTarget::Row(2));
    app.pointer.modifiers = ModifiersState::empty();
    app.press_git_panel(PanelHit::Maximize);
    assert!(app.log_view().unwrap().compare.is_some());
    assert!(app.git.panel.full);

    app.log_key(&Key::Named(NamedKey::Escape));
    assert!(app.log_view().unwrap().compare.is_none());
    assert!(app.git.panel.full);
    assert_eq!(app.focus, Focus::GitPanel);

    app.log_key(&Key::Named(NamedKey::Escape));
    assert!(!app.git.panel.full);
    assert_eq!(app.focus, Focus::GitPanel);

    app.log_key(&Key::Named(NamedKey::Escape));
    assert_eq!(app.focus, Focus::Editor);

    // 2. 范围多选：先取消范围多选，再切回编辑区焦点。
    app.focus = Focus::GitPanel;
    app.press_log(LogTarget::Row(0));
    app.extend_log_selection(2);
    assert!(app.log_view().unwrap().anchor.is_some());

    app.log_key(&Key::Named(NamedKey::Escape));
    assert!(app.log_view().unwrap().anchor.is_none());
    assert_eq!(app.focus, Focus::GitPanel);

    app.log_key(&Key::Named(NamedKey::Escape));
    assert_eq!(app.focus, Focus::Editor);

    // 3. 筛选 0 结果态 + 最大化：`Esc` 依然顺畅还原最大化并切回编辑区焦点。
    app.focus = Focus::GitPanel;
    app.press_git_panel(PanelHit::Maximize);
    app.change_log_query(|q| q.text = "no-such-commit-xyz-99999".into());
    app.poll_log();
    assert!(app.log_view().unwrap().commits.is_empty());
    assert!(app.git.panel.full);

    app.log_key(&Key::Named(NamedKey::Escape));
    assert!(!app.git.panel.full);
    assert_eq!(app.focus, Focus::GitPanel);

    app.log_key(&Key::Named(NamedKey::Escape));
    assert_eq!(app.focus, Focus::Editor);

    let _ = std::fs::remove_dir_all(&root);
}

/// 截图：窗口底部的 Git 面板（`git-panel`、`git-panel-dark`），选中一个提交，打开着一个
/// 文件历史的标签；状态栏的面板开关（`git-panel-status`）；设置中的「日志位置」
/// （`git-panel-settings`）。
///
/// 运行：`INLAY_SNAPSHOT_DIR=… cargo test -p inlay-app shoot_git_panel -- --ignored`。
#[test]
#[ignore = "截图，手动运行"]
fn shoot_git_panel() {
    for dark in [false, true] {
        let name = if dark { "git-panel-dark" } else { "git-panel" };
        let Some((mut app, root)) = panel_app(name, dark) else {
            return;
        };
        git_in(&root, &["remote", "add", "origin", "."]);
        git_in(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git_in(&root, &["branch", "-q", "--set-upstream-to=origin/main"]);
        app.git_refresh();
        app.open_path(&root.join("src/main.rs"));
        app.git_file_history(&root.join("src/main.rs"));
        app.press_git_panel(PanelHit::Tab(0));
        app.change_log_query(|q| q.branches.clear());
        paint(&mut app);
        app.press_log(LogTarget::Row(2));
        paint(&mut app);
        shoot(&mut app, name);
        if !dark {
            // 状态栏右端的 Git 面板开关和它的提示。
            let item = crate::app::StatusItem::GitPanel;
            let (pill, _) = *(app.hits.status.iter()).find(|(_, i)| *i == item).unwrap();
            app.on_mouse_move(pill.x + 4.0, pill.y + 4.0);
            app.overlays.tooltip.since = Some(
                std::time::Instant::now()
                    - crate::theme::TOOLTIP_DELAY
                    - crate::app::animation::TOOLTIP_FADE,
            );
            shoot(&mut app, "git-panel-status");
            // 设置 → Git 中的「日志位置」。
            app.open_settings();
            app.settings_show_page(crate::layout::SettingsPage::Git);
            app.settle_animations();
            shoot(&mut app, "git-panel-settings");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn repository_log_takes_over_history_actions_until_file_history_or_hide() {
    use crate::app::{HistoryTarget, PickerPart};
    let Some((mut app, root)) = panel_app("git-panel-actions", false) else {
        return;
    };
    app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    assert!(app.history_suppressed());
    let fetch = LogTarget::Remote(PickerPart::Fetch);
    app.press_log(fetch);
    assert!(app.git.branch.running.is_none());
    git_in(&root, &["remote", "add", "origin", "."]);
    app.git_refresh();
    let check = |app: &mut App| {
        app.settle_animations();
        paint(app);
        assert!(app.history_suppressed());
        assert!(
            !app.hits
                .commit
                .iter()
                .any(|(_, t)| matches!(t, CommitTarget::History(_)))
        );
        for part in [PickerPart::Fetch, PickerPart::Pull, PickerPart::Push] {
            let target = LogTarget::Remote(part);
            let rect = app.hits.log.iter().find(|(_, t)| *t == target).unwrap().0;
            let (x, y) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
            app.on_mouse_move(x, y);
            assert_eq!(app.pointer.hover, Hover::Log(target));
            assert!(crate::view::tests::tooltip(app).is_some());
        }
    };
    check(&mut app);
    let rect = app.hits.log.iter().find(|(_, t)| *t == fetch).unwrap().0;
    click(&mut app, (rect.x + 10.0, rect.y + 10.0));
    app.poll_branch_ops();
    assert!(root.join(".git/refs/remotes/origin/main").exists());
    app.press_git_panel(PanelHit::Maximize);
    check(&mut app);
    app.press_git_panel(PanelHit::ToEditor);
    check(&mut app);
    app.press_git_panel(PanelHit::ToPanel);
    app.press_log(LogTarget::DetailsToggle);
    check(&mut app);
    app.git_file_history(&root.join("src/main.rs"));
    app.settle_animations();
    paint(&mut app);
    assert!(!app.history_suppressed());
    assert!(
        !app.hits
            .log
            .iter()
            .any(|(_, t)| matches!(t, LogTarget::Remote(_)))
    );
    assert!(
        app.hits
            .commit
            .iter()
            .any(|(_, t)| matches!(t, CommitTarget::History(HistoryTarget::Remote(_))))
    );
    app.press_git_panel(PanelHit::Tab(0));
    check(&mut app);
    app.press_git_panel(PanelHit::Hide);
    app.settle_animations();
    paint(&mut app);
    assert!(!app.history_suppressed());
    assert!(
        app.hits
            .commit
            .iter()
            .any(|(_, t)| matches!(t, CommitTarget::History(HistoryTarget::Remote(_))))
    );
    let _ = std::fs::remove_dir_all(root);
}
