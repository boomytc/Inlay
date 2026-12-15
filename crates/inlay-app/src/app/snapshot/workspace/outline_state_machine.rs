//! 辅助栏状态机不变量与连续跨栏交互回归测试。
//!
//! 覆盖大纲、搜索结果、书签及搜索对话框在默认配置下的跨栏切换、移动、收起、最大化、会话恢复，
//! 每一步校验三条核心不变量（单栏单激活、展开栏必有有效内容、焦点必落在可见控件且隐藏文档不被修改）。

use super::*;
use crate::app::editor::definition::PlacesKind;
use crate::app::terminal::Dock;
use crate::app::{AuxTab, StatusItem};
use crate::keymap::Action;
use crate::layout::Setting;
use inlay_config::OutlinePosition;
use winit::event::Ime;

const SAMPLE: &str = "fn main() {\n    let x = 1;\n}\n\nfn helper() {\n    let y = 2;\n}\n";

/// 校验辅助栏三条核心不变量，并在编辑器被最大化面板遮挡时实际发送字符确认不会修改隐藏文档。
fn assert_aux_invariants(app: &mut App, step: &str) {
    // 1. 同一辅助栏（含收起态）最多只有一个激活辅助标签。
    let outline_active = app.outline_open() && app.panels.outline.in_panel;
    let result_active = (app.search_dialog.docked || app.search_dialog.pinned.is_some())
        && app.search_dialog.in_panel;
    if outline_active && result_active {
        let outline_dock = app.aux_tab_dock(AuxTab::Outline);
        let result_dock = app.aux_tab_dock(AuxTab::Result(app.search_dialog.pinned));
        assert_ne!(
            outline_dock, result_dock,
            "{step}：同一辅助栏不得同时激活大纲和结果标签"
        );
    }

    // 2. 每个展开的辅助栏必须有且只有一个有效激活内容（不得出现空白展开面板）。
    for dock in Dock::ALL {
        if app.terminal.dock(dock).open {
            assert!(
                app.dock_has_active_content(dock),
                "{step}：展开的面板 {dock:?} 不得成为无激活内容的空白面板"
            );
        }
    }

    // 3. 焦点必须落在可见、可交互的控件上；编辑器被遮挡时实际输入绝不能修改隐藏文档。
    if app.focus == Focus::Outline {
        assert!(app.outline_shown(), "{step}：大纲不可见时不得持有焦点");
    }
    if app.focus_in_docked_search() {
        assert!(
            app.docked_search_shown(),
            "{step}：停靠搜索结果不可见时不得持有焦点"
        );
    }
    if app.layout.editor.w <= 0.0 && !app.search_dialog.open {
        assert_ne!(
            app.focus,
            Focus::Editor,
            "{step}：编辑区宽度为 0 时焦点不得留在编辑器"
        );
        if let Some(doc) = app.editor.active() {
            let rev = doc.revision;
            let head = doc.text_range(0, 12);
            app.on_ime(Ime::Commit("abc".into()));
            let after = app.editor.active().unwrap();
            assert_eq!(after.revision, rev, "{step}：隐藏文档版本号不得变化");
            assert_eq!(
                after.text_range(0, 12),
                head,
                "{step}：隐藏文档内容不得被修改"
            );
        }
    }
}

/// 跨栏切换搜索、书签与大纲不得产生空白面板，最大化后输入不得修改隐藏文档。
#[test]
fn cross_dock_switch_and_maximize_never_creates_blank_panel_or_blind_edit() {
    let dir = sample_folder("outline-cross-dock-blank");
    let file = dir.join("main.rs");
    std::fs::write(&file, SAMPLE).unwrap();
    let mut app = app_with(&file, false);
    paint(&mut app);

    // 1. 底部打开搜索与书签（走默认路径），右侧打开大纲。
    app.search_dialog.query.set_text("fn");
    app.dock_search_results();
    app.run_action(Action::ToggleBookmark);
    app.run_action(Action::ListBookmarks);
    app.pin_places();
    app.show_aux_tab(AuxTab::Result(None));
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert_aux_invariants(&mut app, "初始布局");

    // 2. 将后台书签移至右侧。
    app.move_aux_tab(AuxTab::Result(Some(PlacesKind::Bookmarks)), true);
    paint(&mut app);
    assert_aux_invariants(&mut app, "后台书签移至右侧");

    // 3. 点击右侧书签，再切回底部搜索：右侧必须恢复大纲（不出现空白面板）。
    app.show_aux_tab(AuxTab::Result(Some(PlacesKind::Bookmarks)));
    paint(&mut app);
    assert!(
        !app.terminal.dock(Dock::Primary).open,
        "底部无可用内容时应自动收起"
    );
    assert_aux_invariants(&mut app, "点击右侧书签");

    app.show_aux_tab(AuxTab::Result(None));
    paint(&mut app);
    assert!(
        app.outline_shown(),
        "切回底部搜索后右侧应自动恢复大纲而非空白面板"
    );
    assert_aux_invariants(&mut app, "切回底部搜索");

    // 4. 最大化右侧面板并输入 `abc`：右侧大纲持有焦点，隐藏文档不被修改。
    app.toggle_dock_maximized(Dock::Other);
    paint(&mut app);
    assert!(app.terminal.other.maximized && app.layout.editor.w <= 0.0);
    assert_eq!(app.focus, Focus::Outline);
    assert_aux_invariants(&mut app, "最大化右侧面板");

    // 5. 反向测试：还原后切到右侧书签（底部自动收起），尝试最大化底部再还原，均不得误改隐藏文档。
    app.toggle_dock_maximized(Dock::Other);
    app.show_aux_tab(AuxTab::Result(Some(PlacesKind::Bookmarks)));
    paint(&mut app);
    app.toggle_dock_maximized(Dock::Primary);
    paint(&mut app);
    assert_aux_invariants(&mut app, "最大化底部面板");

    let _ = std::fs::remove_dir_all(&dir);
}

/// 底部激活书签、右侧激活大纲且后台搜索在右侧时，打开「在文件中查找」对话框再按 Esc 关闭，
/// 不得破坏大纲与搜索的互斥状态，也不得留下空白面板。
#[test]
fn search_dialog_open_and_escape_preserves_aux_tab_exclusivity() {
    let dir = sample_folder("outline-dialog-exclusivity");
    let file = dir.join("main.rs");
    std::fs::write(&file, SAMPLE).unwrap();
    let mut app = app_with(&file, false);
    paint(&mut app);

    // 1. 底部打开搜索与书签（保持书签激活），右侧打开大纲，再把后台搜索移到右侧。
    app.search_dialog.query.set_text("fn");
    app.dock_search_results();
    app.run_action(Action::ToggleBookmark);
    app.run_action(Action::ListBookmarks);
    app.pin_places();
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(app.docked_search_shown() && app.search_dialog.pinned == Some(PlacesKind::Bookmarks));
    assert!(app.outline_shown());

    app.move_aux_tab(AuxTab::Result(None), true);
    paint(&mut app);
    assert_aux_invariants(&mut app, "后台搜索移至右侧");

    // 2. 打开「在文件中查找」对话框：右侧只有大纲激活（无重叠），底部无空白面板。
    app.open_search_dialog_with(None);
    paint(&mut app);
    assert!(app.search_dialog.open);
    assert!(app.outline_shown());
    assert!(!app.docked_search_shown());
    assert_aux_invariants(&mut app, "打开搜索对话框");

    // 3. 按 Esc 关闭对话框：底部恢复书签，右侧仅大纲激活，焦点在可见编辑区。
    app.search_dialog_escape();
    paint(&mut app);
    assert!(!app.search_dialog.open);
    assert!(app.outline_shown());
    assert!(app.docked_search_shown() && app.search_dialog.pinned == Some(PlacesKind::Bookmarks));
    assert!(!app.result_tab_right(Some(PlacesKind::Bookmarks)));
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.layout.editor.w > 0.0);
    assert_aux_invariants(&mut app, "Esc 关闭搜索对话框");

    let _ = std::fs::remove_dir_all(&dir);
}

const BOOKMARKS: AuxTab = AuxTab::Result(Some(PlacesKind::Bookmarks));

fn with_bookmarks(name: &str, check: impl FnOnce(&mut App)) {
    let dir = sample_folder(name);
    let mut app = app_with(&dir.join("short.rs"), false);
    paint(&mut app);
    app.run_action(Action::ToggleBookmark);
    app.run_action(Action::ListBookmarks);
    app.pin_places();
    paint(&mut app);
    assert_eq!(app.shown_aux_tab_in(Dock::Primary), Some(BOOKMARKS));
    check(&mut app);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 取消查找前后两栏的选中标签、展开和最大化状态都应相同，包含暂时被另一栏遮挡的面板。
fn check_cancel(app: &mut App) {
    paint(app);
    let layout = |app: &App| {
        Dock::ALL.map(|dock| {
            let panel = app.terminal.dock(dock);
            (app.active_aux_tab_in(dock), panel.open, panel.maximized)
        })
    };
    let before = layout(app);
    let saved = app.aux_session().unwrap();
    assert_eq!(
        app.active_aux_tab_in(app.aux_tab_dock(BOOKMARKS)),
        Some(BOOKMARKS)
    );
    app.run_action(Action::OpenSearchDialog);
    paint(app);
    assert!(app.search_dialog.open);
    assert_aux_invariants(app, "打开查找");
    let during = app.aux_session().unwrap();
    assert_eq!((during.bottom, during.right), (saved.bottom, saved.right));
    app.search_dialog_escape();
    paint(app);
    assert!(!app.search_dialog.open);
    assert_eq!(layout(app), before);
    assert_aux_invariants(app, "取消查找");
}

#[test]
fn restoring_a_workspace_saved_during_search_keeps_the_selected_tab() {
    with_bookmarks("cancel-save-session", |app| {
        app.show_aux_tab(AuxTab::Outline);
        app.move_aux_tab(BOOKMARKS, true);
        app.toggle_dock_maximized(Dock::Other);
        assert_eq!(app.shown_aux_tab_in(Dock::Other), Some(BOOKMARKS));
        app.open_search_dialog_with(None);
        assert!(app.outline_shown());
        app.remember_session();
        let mut restored = blank_app(false);
        restored.state = app.state.clone();
        restored.open_path(app.editor.root().unwrap());
        paint(&mut restored);
        assert_eq!(restored.shown_aux_tab_in(Dock::Other), Some(BOOKMARKS));
        assert!(restored.terminal.other.maximized);
        assert_aux_invariants(&mut restored, "查找期间保存后重开目录");
    });
}

#[test]
fn cancel_search_restores_bookmarks_over_bottom_outline() {
    with_bookmarks("cancel-bottom-outline", |app| {
        app.set_outline_position(OutlinePosition::Bottom);
        app.show_aux_tab(AuxTab::Outline);
        app.show_aux_tab(BOOKMARKS);
        check_cancel(app);
        assert_eq!(app.shown_aux_tab_in(Dock::Primary), Some(BOOKMARKS));
    });
}

#[test]
fn cancel_search_restores_moved_bookmarks_over_right_outline() {
    with_bookmarks("cancel-right-outline", |app| {
        app.open_search_dialog_with(None);
        app.dock_search_results();
        app.show_aux_tab(AuxTab::Outline);
        app.move_aux_tab(BOOKMARKS, true);
        app.show_aux_tab(BOOKMARKS);
        check_cancel(app);
        assert_eq!(app.shown_aux_tab_in(Dock::Other), Some(BOOKMARKS));
        app.toggle_dock_maximized(Dock::Other);
        check_cancel(app);
        assert_eq!(app.focus, Focus::SearchDock);
    });
}

#[test]
fn cancel_search_restores_maximized_bookmarks_without_other_tabs() {
    with_bookmarks("cancel-max-bookmarks", |app| {
        app.toggle_dock_maximized(Dock::Primary);
        check_cancel(app);
        assert_eq!(app.focus, Focus::SearchDock);
        assert_eq!(app.layout.editor.w, 0.0);
    });
}

#[test]
fn cancel_search_preserves_bookmarks_behind_maximized_outline() {
    with_bookmarks("cancel-covered-bookmarks", |app| {
        app.show_aux_tab(AuxTab::Outline);
        app.toggle_dock_maximized(Dock::Other);
        check_cancel(app);
        assert_eq!(app.focus, Focus::Outline);
        app.toggle_dock_maximized(Dock::Other);
        paint(app);
        assert_eq!(app.shown_aux_tab_in(Dock::Primary), Some(BOOKMARKS));
    });
}

#[test]
fn delayed_search_does_not_displace_restored_bookmarks() {
    with_bookmarks("cancel-pending-search", |app| {
        app.open_search_dialog_with(None);
        app.on_ime(Ime::Commit("main".into()));
        let due = app.search_dialog.due.unwrap();
        app.search_dialog_escape();
        assert_eq!(app.shown_aux_tab_in(Dock::Primary), Some(BOOKMARKS));
        app.poll_search_dialog(due);
        app.search_dialog.engine.wait();
        app.poll_search_dialog(due);
        paint(app);
        assert_eq!(app.shown_aux_tab_in(Dock::Primary), Some(BOOKMARKS));
        assert_aux_invariants(app, "取消后延迟查找完成");
        app.open_search_dialog_with(None);
        assert_eq!(app.search_dialog.query.text(), "main");
        assert!(app.search_dialog.hits.len() > 1);
        app.dock_search_results();
        assert_eq!(
            app.shown_aux_tab_in(Dock::Primary),
            Some(AuxTab::Result(None))
        );
    });
}

#[test]
fn closing_search_respects_panel_changes_made_while_open() {
    with_bookmarks("cancel-explicit-selection", |app| {
        app.set_outline_position(OutlinePosition::Bottom);
        app.show_aux_tab(AuxTab::Outline);
        app.show_aux_tab(BOOKMARKS);
        app.open_search_dialog_with(None);
        assert!(app.outline_shown());
        app.show_aux_tab(AuxTab::Outline);
        app.close_search_dialog();
        assert!(app.outline_shown());

        app.show_aux_tab(BOOKMARKS);
        app.open_search_dialog_with(None);
        app.run_action(Action::ShowOutline);
        app.close_search_dialog();
        assert!(app.outline_shown() && app.focus == Focus::Outline);

        app.show_aux_tab(BOOKMARKS);
        app.open_search_dialog_with(None);
        app.collapse_dock(Dock::Primary);
        app.search_dialog_escape();
        assert!(!app.terminal.primary.open);

        app.show_aux_tab(BOOKMARKS);
        app.open_search_dialog_with(None);
        app.move_aux_tab(BOOKMARKS, true);
        app.search_dialog_escape();
        assert!(app.outline_shown());
        assert!(!app.terminal.other.open);
        assert!(app.aux_tabs_in(Dock::Other).contains(&BOOKMARKS));

        app.show_aux_tab(BOOKMARKS);
        app.open_search_dialog_with(None);
        app.close_aux_tab(BOOKMARKS);
        app.search_dialog_escape();
        assert!(!app.aux_tabs_in(Dock::Other).contains(&BOOKMARKS));
        assert_aux_invariants(app, "对话框打开期间关闭书签");
    });
}

/// 参数化连续状态转换测试：串联打开、关闭、切换、移动、收起、最大化、恢复与搜索对话框进出，
/// 每一步检验激活唯一性、面板有效性、焦点可见性与隐藏文档防误改。
#[test]
fn parameterized_aux_panel_state_machine_invariants() {
    #[derive(Debug, Clone, Copy)]
    enum Step {
        ToggleOutlineStatus,
        ShowOutlineKey,
        MoveOutline(OutlinePosition),
        DockSearch,
        PinBookmarks,
        ShowTab(AuxTab),
        MoveResult(Option<PlacesKind>, bool),
        OpenDialogAndEscape,
        ToggleMaximize(Dock),
        Collapse(Dock),
        ToggleOtherDock,
        ToggleTerminalPosition,
        ToggleOutlineSetting,
        SaveAndRestoreSession,
    }

    let sequences: &[(&str, &[Step])] = &[
        (
            "跨栏连续切换与最大化",
            &[
                Step::DockSearch,
                Step::PinBookmarks,
                Step::ShowTab(AuxTab::Result(None)),
                Step::ShowOutlineKey,
                Step::MoveResult(Some(PlacesKind::Bookmarks), true),
                Step::ShowTab(AuxTab::Result(Some(PlacesKind::Bookmarks))),
                Step::ShowTab(AuxTab::Result(None)),
                Step::ToggleMaximize(Dock::Other),
                Step::ToggleOutlineStatus,
                Step::ToggleOutlineStatus,
                Step::ToggleMaximize(Dock::Primary),
                Step::SaveAndRestoreSession,
            ],
        ),
        (
            "对话框进出、停靠迁移与禁用重开",
            &[
                Step::DockSearch,
                Step::PinBookmarks,
                Step::ShowOutlineKey,
                Step::MoveResult(None, true),
                Step::OpenDialogAndEscape,
                Step::ToggleMaximize(Dock::Other),
                Step::OpenDialogAndEscape,
                Step::ToggleOutlineSetting,
                Step::ToggleOutlineSetting,
                Step::ToggleOutlineStatus,
                Step::MoveOutline(OutlinePosition::Bottom),
                Step::ToggleTerminalPosition,
                Step::Collapse(Dock::Other),
                Step::ToggleOtherDock,
            ],
        ),
    ];

    for (name, steps) in sequences {
        let dir = sample_folder(&format!("outline-sm-{name}"));
        let file = dir.join("main.rs");
        std::fs::write(&file, SAMPLE).unwrap();
        let mut app = app_with(&file, false);
        paint(&mut app);

        for (idx, &step) in steps.iter().enumerate() {
            match step {
                Step::ToggleOutlineStatus => {
                    if let Some((btn, _)) = app
                        .hits
                        .status
                        .iter()
                        .find(|(_, item)| *item == StatusItem::Outline)
                        .copied()
                    {
                        click(&mut app, (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0));
                    }
                }
                Step::ShowOutlineKey => {
                    app.run_action(Action::ShowOutline);
                }
                Step::MoveOutline(pos) => app.set_outline_position(pos),
                Step::DockSearch => {
                    app.search_dialog.query.set_text("fn");
                    app.dock_search_results();
                }
                Step::PinBookmarks => {
                    app.run_action(Action::ToggleBookmark);
                    app.run_action(Action::ListBookmarks);
                    app.pin_places();
                }
                Step::ShowTab(tab) => app.show_aux_tab(tab),
                Step::MoveResult(kind, right) => app.move_aux_tab(AuxTab::Result(kind), right),
                Step::OpenDialogAndEscape => {
                    app.open_search_dialog_with(None);
                    paint(&mut app);
                    assert_aux_invariants(&mut app, &format!("{name}[{idx}] open dialog"));
                    app.search_dialog_escape();
                }
                Step::ToggleMaximize(dock) => app.toggle_dock_maximized(dock),
                Step::Collapse(dock) => app.collapse_dock(dock),
                Step::ToggleOtherDock => app.toggle_other_terminal_dock(),
                Step::ToggleTerminalPosition => app.toggle_terminal_position(),
                Step::ToggleOutlineSetting => app.settings_toggle(Setting::Outline),
                Step::SaveAndRestoreSession => {
                    app.remember_session();
                    let state = app.state.clone();
                    let mut restored = blank_app(false);
                    restored.state = state;
                    restored.open_path(&dir);
                    paint(&mut restored);
                    assert_aux_invariants(&mut restored, &format!("{name}[{idx}] restore"));
                }
            }
            paint(&mut app);
            assert_aux_invariants(&mut app, &format!("{name}[{idx}] {step:?}"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
