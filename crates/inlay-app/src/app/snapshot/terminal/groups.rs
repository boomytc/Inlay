use super::*;
use crate::app::terminal::HeaderHit;

/// 面板开着、接着记录消息的辅助进程，有两个标签（编号 1、2），看着第 2 个；返回应用、目录和
/// 记录的文件。
fn grouped(name: &str) -> (App, std::path::PathBuf, std::path::PathBuf) {
    let dir = sample_folder(name);
    let mut app = app_with(&dir.join("short.rs"), false);
    let _term = show_terminal(&mut app, "left\r\n");
    let _ = add_tab(&mut app, "cargo", "right\r\n");
    let log = app.attach_recording_helper(&dir);
    paint(&mut app);
    (app, dir, log)
}

/// 各栏的标签编号，按排列顺序。
fn tab_ids(app: &App) -> Vec<Vec<u16>> {
    let t = &app.terminal;
    (0..t.group_count())
        .map(|at| t.group_tabs(at).iter().map(|tab| tab.id).collect())
        .collect()
}

/// 第 `at` 栏标签栏上 `hit` 的位置。
fn group_hit(app: &App, at: usize, hit: HeaderHit) -> Option<Rect> {
    let hits = &app.hits.terminal_groups[at];
    hits.iter().find(|(_, h)| *h == hit).map(|(rect, _)| *rect)
}

/// 拖着标签切到别的应用（收不到松开）：拖动结束，标签留在原来那一栏。
#[test]
fn losing_focus_cancels_a_tab_drag() {
    let (mut app, dir, _log) = grouped("terminal-groups-cancel");
    let tab = group_hit(&app, 0, HeaderHit::Tab(1)).unwrap();
    let card = app.terminal_group_cards()[0];
    app.on_mouse_move(tab.x + 10.0, tab.y + tab.h / 2.0);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(card.right() - 20.0, card.bottom() - 20.0);
    assert!(app.terminal_tab_dragged_out());
    app.drop_drags();
    assert!(!app.terminal_tab_dragged_out());
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(tab_ids(&app), [vec![1, 2]]);
    let _ = std::fs::remove_dir_all(&dir);
}
