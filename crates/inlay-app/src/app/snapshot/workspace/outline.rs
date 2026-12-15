//! 大纲的测试：符号树与层级、光标所在符号的高亮、收起与展开符号、收起状态的记忆、点击与键盘
//! 跳转、编辑后的延迟刷新、没有符号时的说明，以及放在编辑区右侧时的位置和宽度。

use std::time::Instant;

use super::*;
use crate::app::workspace::outline::OUTLINE_DELAY;
use crate::app::{OutlineEmpty, OutlineTarget};
use crate::keymap::Action;

/// 一个类带两个方法，后面是两个顶层函数；方法的行号分别是 1、4，函数是 8、12。
const PYTHON: &str = "class Path:
    def resolve(self):
        pass

    def parent(self):
        pass


def load_config():
    pass


def main():
    pass
";

/// 打开写有 [`PYTHON`] 的 `tool.py`，按 `⌘7` 展开大纲。
fn outline_app(name: &str, dark: bool) -> (App, PathBuf) {
    let dir = sample_folder(name);
    let file = dir.join("tool.py");
    std::fs::write(&file, PYTHON).unwrap();
    let mut app = app_with(&file, dark);
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    (app, dir)
}

/// 各行的符号名，按列出的顺序。
fn row_names(app: &App) -> Vec<String> {
    let rows = app.outline_rows();
    rows.iter()
        .map(|&i| app.panels.outline.items[i].name.clone())
        .collect()
}

/// 符号按层级排成树，方法在类下面；光标所在的符号高亮，移动光标后高亮跟着变。
#[test]
fn the_outline_lists_symbols_as_a_tree_and_follows_the_caret() {
    let (mut app, dir) = outline_app("outline-tree", false);
    assert_eq!(app.focus, Focus::Outline);
    let tree: Vec<(&str, usize)> = (app.panels.outline.items.iter())
        .map(|s| (s.name.as_str(), s.depth))
        .collect();
    assert_eq!(
        tree,
        [
            ("Path", 0),
            ("resolve", 1),
            ("parent", 1),
            ("load_config", 0),
            ("main", 0)
        ]
    );
    assert_eq!(row_names(&app).len(), 5);

    // 光标在 `parent` 的方法体里：高亮 `parent`。
    app.go_to(5, 4, 0);
    paint(&mut app);
    let rows = app.outline_rows();
    assert_eq!(app.outline_highlight(&rows), Some(2));
    // 收起 `Path` 后，光标所在的方法被挡住，高亮落在 `Path` 上。
    app.press_outline(OutlineTarget::Arrow(0));
    assert_eq!(row_names(&app), ["Path", "load_config", "main"]);
    app.panels.outline.selected = None;
    let rows = app.outline_rows();
    assert_eq!(app.outline_highlight(&rows), Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 点击一行跳转到该符号并选中名字，焦点交给编辑区；点击箭头只收起、展开；标题行右端的按钮
/// 全部折叠或全部展开。
#[test]
fn clicking_the_outline_jumps_and_folds() {
    let (mut app, dir) = outline_app("outline-click", false);
    let find = |app: &App, target| {
        app.hits
            .outline
            .iter()
            .find(|(_, t)| *t == target)
            .unwrap()
            .0
    };

    let row = find(&app, OutlineTarget::Row(3));
    click(&mut app, (row.x + row.w / 2.0, row.y + row.h / 2.0));
    paint(&mut app);
    assert_eq!(app.focus, Focus::Editor);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text().pos_to_line_col(doc.selection.head).0, 8);
    let (from, to) = (doc.selection.anchor, doc.selection.head);
    assert_eq!(
        doc.text_range(from.min(to), from.max(to)).as_deref(),
        Some("load_config")
    );

    let arrow = find(&app, OutlineTarget::Arrow(0));
    click(&mut app, (arrow.x + arrow.w / 2.0, arrow.y + arrow.h / 2.0));
    paint(&mut app);
    assert_eq!(row_names(&app), ["Path", "load_config", "main"]);
    assert_eq!(app.focus, Focus::Outline);

    // 唯一有下级的符号已收起，辅助栏标题工具区的按钮是「全部展开」。
    assert!(!app.outline_any_expanded());
    let fold = app
        .hits
        .terminal_groups
        .iter()
        .flatten()
        .find(|(_, hit)| *hit == crate::app::terminal::HeaderHit::OutlineFold)
        .expect("大纲激活时辅助栏工具区应显示全部展开/折叠按钮")
        .0;
    click(&mut app, (fold.x + fold.w / 2.0, fold.y + fold.h / 2.0));
    paint(&mut app);
    assert_eq!(row_names(&app).len(), 5);
    click(&mut app, (fold.x + fold.w / 2.0, fold.y + fold.h / 2.0));
    paint(&mut app);
    assert_eq!(row_names(&app), ["Path", "load_config", "main"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 收起状态按文件记录：关闭标签后重新打开仍保持收起；状态随目录的现场保存，重新打开目录后
/// 恢复；全部展开后现场中不再记录该文件。
#[test]
fn folded_symbols_are_remembered_across_tabs_and_sessions() {
    let (mut app, dir) = outline_app("outline-remember", false);
    let file = app.editor.active().unwrap().path.clone().unwrap();
    app.press_outline(OutlineTarget::Arrow(0));
    paint(&mut app);
    assert_eq!(row_names(&app), ["Path", "load_config", "main"]);

    app.run_action(Action::CloseTab);
    paint(&mut app);
    app.open_path(&file);
    paint(&mut app);
    assert_eq!(row_names(&app), ["Path", "load_config", "main"]);

    app.remember_session();
    let root = app.editor.root().unwrap().to_path_buf();
    let state = app.state.clone();
    let session = state.session_for(&root).unwrap();
    assert_eq!(session.outline, [(file.clone(), vec!["Path".to_owned()])]);

    // 模拟重新启动：新的界面从保存的现场读入收起状态。
    let mut again = blank_app(false);
    again.state = state;
    again.open_path(&dir);
    again.open_path(&file);
    again.run_action(Action::ShowOutline);
    paint(&mut again);
    assert_eq!(row_names(&again), ["Path", "load_config", "main"]);

    // 展开后，现场中不再记录该文件。
    again.press_outline(OutlineTarget::Arrow(0));
    again.remember_session();
    assert!(again.state.session_for(&root).unwrap().outline.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 后台读取的文件：读完之前不提取（此时内容为空），读完后列出符号。读完后文档的版本号不变，
/// 不能据此判定内容没有变化。
#[test]
fn a_file_read_in_the_background_lists_its_symbols_once_read() {
    let (mut app, dir) = outline_app("outline-loading", false);
    let notes = dir.join("notes.md");
    std::fs::write(&notes, "# Title\n\n## Usage\n").unwrap();
    let index = app.editor.open_tab(&notes);
    let job = app.editor.begin_load(index).unwrap();
    let id = job.id();
    let ticket = app.disk.loads.tickets.issue(id);
    paint(&mut app);
    assert!(app.editor.active().unwrap().is_pending());
    assert_ne!(app.panels.outline.empty, Some(OutlineEmpty::NoSymbols));

    app.disk
        .loads
        .results
        .0
        .send((id, ticket, job.run()))
        .unwrap();
    app.poll_loads();
    paint(&mut app);
    assert!(!app.editor.active().unwrap().is_pending());
    let names: Vec<&str> = app
        .panels
        .outline
        .items
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(names, ["Title", "Usage"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 编辑后不立即重新提取：等 `OUTLINE_DELAY` 内没有新的修改才提取，连续输入时不逐键重算。
#[test]
fn edits_refresh_the_outline_after_a_pause() {
    let (mut app, dir) = outline_app("outline-edit", false);
    app.go_to(0, 0, 0);
    app.run(inlay_editor::Command::Insert(
        "def first():\n    pass\n\n".into(),
    ));
    let now = Instant::now();
    let due = app.sync_outline(now);
    assert!(due.is_some_and(|due| due > now));
    assert_eq!(app.panels.outline.items.len(), 5);
    assert_eq!(app.sync_outline(now + OUTLINE_DELAY), None);
    assert_eq!(app.panels.outline.items.len(), 6);
    assert_eq!(app.panels.outline.items[0].name, "first");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 大纲默认停靠右侧辅助栏，下方的终端留在原处；可移到下方辅助栏；关闭大纲标签只关闭当前标签
/// 并保留停靠位置，下次打开时在原停靠侧恢复，不会回到左侧文件树下方。
#[test]
fn the_outline_moves_between_aux_panels_and_preserves_position_on_close() {
    use crate::app::AuxTab;
    use inlay_config::OutlinePosition;
    let (mut app, dir) = outline_app("outline-aux", false);
    assert_eq!(app.outline_position(), OutlinePosition::Right);
    assert!(app.outline_shown() && app.layout.outline.x > app.layout.editor.right());

    // 下方面板里有一个终端（不启动辅助进程）。
    let primary = crate::app::terminal::Dock::Primary;
    app.config.terminal_enabled = Some(true);
    let primary_group = app.ensure_terminal_dock_group(primary);
    app.focus_terminal_group(primary_group);
    app.terminal.primary.open = true;
    let size = app.terminal_size();
    app.terminal
        .tabs
        .push(crate::app::terminal::TermTab::new(1, size));
    paint(&mut app);
    assert!(app.terminal.dock_has_tabs(primary) && app.terminal.dock_visible(primary));

    app.move_aux_tab(AuxTab::Outline, false);
    paint(&mut app);
    assert_eq!(app.config.outline_position, Some(OutlinePosition::Bottom));
    assert!(app.outline_shown() && app.layout.outline.y > app.layout.editor.bottom());

    // 关闭大纲标签只关闭当前标签，保留底部停靠位置和同一栏中的终端。
    app.close_aux_tab(AuxTab::Outline);
    paint(&mut app);
    assert_eq!(app.config.outline_position, Some(OutlinePosition::Bottom));
    assert!(!app.outline_open() && !app.outline_shown());
    assert!(app.terminal.dock_has_tabs(primary) && app.terminal.dock_visible(primary));

    // 再次打开大纲时仍在下方辅助栏恢复，不回到侧栏文件树下方。
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(app.outline_shown() && app.layout.outline.y > app.layout.editor.bottom());
    assert!(
        !app.layout
            .sidebar
            .contains(app.layout.outline.x, app.layout.outline.y)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 拖动大纲标签可在右侧与下方辅助栏之间移动并记住停靠位置；拖到左侧文件树上没有落点。
#[test]
fn the_outline_drags_between_aux_panels_and_rejects_sidebar() {
    use crate::app::AuxTab;
    use crate::app::terminal::HeaderHit;
    use inlay_config::OutlinePosition;
    let (mut app, dir) = outline_app("outline-drag", false);
    let drag = |app: &mut App, from: (f32, f32), to: (f32, f32)| {
        app.on_mouse_move(from.0, from.1);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_move(to.0, to.1);
        paint(app);
        app.on_mouse_up(MouseButton::Left);
        paint(app);
    };
    let find_tab = |app: &App| {
        app.hits
            .terminal_groups
            .iter()
            .flatten()
            .find(|(_, h)| *h == HeaderHit::AuxTab(AuxTab::Outline))
            .expect("辅助栏应有大纲标签")
            .0
    };

    // 拖到左侧文件树：无落点，仍停靠在右侧。
    let rect = find_tab(&app);
    let tree = app.layout.tree;
    assert_eq!(
        app.aux_drop_at(AuxTab::Outline, tree.x + 40.0, tree.y + 40.0),
        None
    );
    drag(
        &mut app,
        (rect.x + 10.0, rect.y + rect.h / 2.0),
        (tree.x + 40.0, tree.y + 40.0),
    );
    assert_eq!(app.outline_position(), OutlinePosition::Right);
    assert!(app.outline_shown());

    // 拖到编辑区底沿：移到下方辅助栏并记住位置。
    let rect = find_tab(&app);
    let editor = app.layout.editor;
    drag(
        &mut app,
        (rect.x + 10.0, rect.y + rect.h / 2.0),
        (editor.x + editor.w / 2.0, editor.bottom() - 20.0),
    );
    assert_eq!(app.config.outline_position, Some(OutlinePosition::Bottom));
    assert!(app.outline_shown() && app.layout.outline.y > app.layout.editor.bottom());

    // 再拖回编辑区右沿：移回右侧辅助栏。
    let rect = find_tab(&app);
    let editor = app.layout.editor;
    drag(
        &mut app,
        (rect.x + 10.0, rect.y + rect.h / 2.0),
        (editor.right() - 20.0, editor.y + editor.h / 2.0),
    );
    assert_eq!(app.config.outline_position, Some(OutlinePosition::Right));
    assert!(app.outline_shown() && app.layout.outline.x > app.layout.editor.right());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 状态栏大纲按钮、`⌘7` 快捷键交互矩阵、悬停提示区分、Esc/Enter 行为及辅助栏开关去重。
#[test]
fn outline_status_button_shortcut_matrix_and_tooltips() {
    use crate::app::StatusItem;
    use winit::keyboard::{Key, NamedKey};

    let dir = sample_folder("outline-matrix");
    let file = dir.join("tool.py");
    std::fs::write(&file, PYTHON).unwrap();
    let mut app = app_with(&file, false);
    // 明确禁用终端模块，验证大纲与状态栏按钮不依赖终端模块。
    app.config.terminal_enabled = Some(false);
    paint(&mut app);

    // 默认不自动展开，文件树底部不再出现大纲，但状态栏有独立大纲按钮。
    assert!(!app.outline_open() && !app.outline_shown());
    assert!(!app.other_terminal_button());
    let outline_btn = |app: &App| {
        app.hits
            .status
            .iter()
            .find(|(_, item)| *item == StatusItem::Outline)
            .expect("状态栏应显示大纲按钮")
            .0
    };
    let btn = outline_btn(&app);
    app.pointer.hover = Hover::Status(StatusItem::Outline);
    let open_tip = crate::view::tooltip::current_tooltip(&app)
        .expect("未打开时应有悬停提示")
        .1;
    let key = crate::keymap::shortcut(Action::ShowOutline).unwrap();
    assert!(open_tip.contains(&key), "提示应含快捷键：{open_tip}");

    // 鼠标单击状态栏按钮打开大纲（焦点保持在编辑区），且右侧只有大纲时不出现重复的辅助栏开关。
    click(&mut app, (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0));
    paint(&mut app);
    assert!(app.outline_shown());
    assert_eq!(app.focus, Focus::Editor);
    assert!(!app.other_terminal_button());

    // 大纲可见但焦点在编辑区时，状态栏提示应区分鼠标关闭和快捷键聚焦两种动作。
    app.pointer.hover = Hover::Status(StatusItem::Outline);
    let split_tip = crate::view::tooltip::current_tooltip(&app)
        .expect("可见且未聚焦时应有悬停提示")
        .1;
    assert_ne!(split_tip, open_tip);
    assert!(split_tip.contains(&key), "提示应含快捷键：{split_tip}");

    // 移动光标到 `main` 后按 `⌘7`：聚焦大纲并定位到当前光标所在的符号 `main`。
    app.go_to(12, 4, 0);
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(app.outline_shown() && app.focus == Focus::Outline);
    let rows = app.outline_rows();
    assert_eq!(app.outline_highlight(&rows), Some(4));

    // 大纲可见且已聚焦时，提示变为关闭动作。
    app.pointer.hover = Hover::Status(StatusItem::Outline);
    let close_tip = crate::view::tooltip::current_tooltip(&app)
        .expect("可见且已聚焦时应有悬停提示")
        .1;
    assert_ne!(close_tip, split_tip);
    assert!(close_tip.contains(&key), "提示应含快捷键：{close_tip}");

    // Esc 返回编辑区并保留大纲展开状态。
    app.outline_key(&Key::Named(NamedKey::Escape));
    paint(&mut app);
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.outline_shown());

    // 重新聚焦后用方向键选上一项并按 Enter：跳转并交还编辑区焦点，保留大纲。
    app.run_action(Action::ShowOutline);
    app.outline_key(&Key::Named(NamedKey::ArrowUp));
    app.outline_key(&Key::Named(NamedKey::Enter));
    paint(&mut app);
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.outline_shown());
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text().pos_to_line_col(doc.selection.head).0, 8);

    // 聚焦大纲后再按 `⌘7`：关闭大纲标签并返回编辑区。
    app.run_action(Action::ShowOutline);
    assert_eq!(app.focus, Focus::Outline);
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(!app.outline_open() && !app.outline_shown());
    assert_eq!(app.focus, Focus::Editor);

    // 状态栏按钮打开后再次点击直接关闭。
    let btn = outline_btn(&app);
    click(&mut app, (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0));
    paint(&mut app);
    assert!(app.outline_shown());
    let btn = outline_btn(&app);
    click(&mut app, (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0));
    paint(&mut app);
    assert!(!app.outline_open() && !app.outline_shown());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 大纲与搜索结果共用同一辅助栏：快捷键关闭大纲时焦点返回编辑区，剩余搜索结果保留；
/// 终端模块禁用时临时收起另一侧辅助栏再展开，能正确恢复辅助标签。
#[test]
fn outline_coexists_with_search_and_reopens_aux_dock_without_terminal() {
    use crate::app::AuxTab;
    use crate::app::terminal::{Dock, HeaderHit};

    let (mut app, dir) = outline_app("outline-coexist", false);
    app.config.terminal_enabled = Some(false);
    // 在右侧辅助栏放进搜索结果标签，与大纲同栏共存。
    app.search_dialog.docked = true;
    app.search_dialog.sides.push((None, true));
    app.show_aux_tab(AuxTab::Result(None));
    paint(&mut app);
    assert!(app.docked_search_shown());
    assert!(app.outline_open() && !app.outline_shown());
    // 此时右侧栏同时有搜索结果，状态栏应显示另一侧辅助栏开关；大纲未激活时不显示全部折叠按钮。
    assert!(app.other_terminal_button());
    assert!(
        !app.hits
            .terminal_groups
            .iter()
            .flatten()
            .any(|(_, h)| *h == HeaderHit::OutlineFold)
    );

    // 临时收起右侧辅助栏，在无终端模块下再次展开应恢复刚才激活的搜索结果标签。
    app.toggle_other_terminal_dock();
    paint(&mut app);
    assert!(!app.terminal.dock_visible(Dock::Other));
    assert!(app.outline_open() && app.search_dialog.docked);
    app.toggle_other_terminal_dock();
    paint(&mut app);
    assert!(app.terminal.dock_visible(Dock::Other));
    assert!(app.docked_search_shown());

    // 按 `⌘7` 切到大纲并聚焦，再按 `⌘7` 关闭大纲：自动露出搜索结果，但焦点必须返回编辑区。
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(app.outline_shown() && app.focus == Focus::Outline);
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(!app.outline_open() && !app.outline_shown());
    assert!(app.docked_search_shown());
    assert_eq!(app.focus, Focus::Editor);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 大纲打开状态独立持久化到工作区会话，切换工作区严格隔离，并区分关闭标签与临时收起辅助栏。
#[test]
fn outline_session_persists_open_state_and_isolates_workspaces() {
    use crate::app::AuxTab;
    use crate::app::terminal::Dock;

    let (mut app, dir_a) = outline_app("outline-sess-a", false);
    let dir_b = sample_folder("outline-sess-b");
    let file_b = dir_b.join("b.py");
    std::fs::write(&file_b, PYTHON).unwrap();

    // 工作区 A 同时打开大纲与搜索结果，并切到搜索结果后保存会话。
    app.search_dialog.docked = true;
    app.search_dialog.sides.push((None, true));
    app.search_dialog.query.set_text("def");
    app.show_aux_tab(AuxTab::Result(None));
    paint(&mut app);
    app.remember_session();
    let root_a = app.editor.root().unwrap().to_path_buf();
    let state = app.state.clone();
    let saved_aux = state.session_for(&root_a).unwrap().aux.clone().unwrap();
    assert!(
        saved_aux
            .tabs
            .iter()
            .any(|&(kind, _)| kind == inlay_config::AuxKind::Outline)
    );

    // 模拟重启并回到工作区 A：大纲标签依然存在，搜索结果保持激活，不抢占编辑器焦点。
    let mut restored = blank_app(false);
    restored.state = state;
    restored.open_path(&dir_a);
    paint(&mut restored);
    assert!(restored.outline_open());
    assert!(restored.docked_search_shown());
    assert_eq!(restored.focus, Focus::Editor);

    // 区分临时收起辅助栏与关闭大纲标签：切回大纲后收起右侧面板并保存，重启后大纲标签与激活态保留。
    restored.show_aux_tab(AuxTab::Outline);
    restored.set_dock_open(Dock::Other, false);
    paint(&mut restored);
    restored.remember_session();
    let collapsed_state = restored.state.clone();

    let mut restored_collapsed = blank_app(false);
    restored_collapsed.state = collapsed_state;
    restored_collapsed.open_path(&dir_a);
    paint(&mut restored_collapsed);
    assert!(restored_collapsed.outline_open());
    assert!(restored_collapsed.panels.outline.in_panel);
    assert!(!restored_collapsed.terminal.dock_visible(Dock::Other));

    // 切换到新工作区 B：严格隔离，默认不打开大纲。
    restored.open_path(&dir_b);
    paint(&mut restored);
    assert!(!restored.outline_open() && !restored.outline_shown());
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

/// 禁用 `editor.outline` 设置与窄窗口空间不足保护：
/// - 禁用时隐藏入口、关闭大纲标签、保留停靠位，重开不自动展开，且不影响 Markdown 文内目录；
/// - 窄窗口放不下大纲时绝不让隐藏的大纲持有键盘焦点。
#[test]
fn outline_disable_setting_and_narrow_window_guard() {
    use crate::app::StatusItem;
    use crate::layout::Setting;
    use inlay_config::OutlinePosition;

    let (mut app, dir) = outline_app("outline-guard", false);
    app.set_outline_position(OutlinePosition::Bottom);
    paint(&mut app);
    assert!(app.outline_shown());

    // 在设置中禁用大纲面板：关闭标签、交还焦点、保留底部位置、隐藏状态栏按钮。
    app.settings_toggle(Setting::Outline);
    paint(&mut app);
    assert!(!app.outline_enabled());
    assert!(!app.outline_open() && !app.outline_shown());
    assert_eq!(app.config.outline_position, Some(OutlinePosition::Bottom));
    assert_eq!(app.focus, Focus::Editor);
    assert!(
        !app.hits
            .status
            .iter()
            .any(|(_, item)| *item == StatusItem::Outline)
    );
    // 禁用后按 `⌘7` 提示关闭且不打开；Markdown 文内目录开关不受影响。
    app.run_action(Action::ShowOutline);
    assert!(!app.outline_open());
    assert_ne!(app.config.markdown_outline, Some(false));

    // 重新启用设置：恢复状态栏按钮，但不自动展开面板。
    app.settings_toggle(Setting::Outline);
    paint(&mut app);
    assert!(app.outline_enabled());
    assert!(!app.outline_open() && !app.outline_shown());
    assert!(
        app.hits
            .status
            .iter()
            .any(|(_, item)| *item == StatusItem::Outline)
    );

    // 切回右侧停靠位，在宽窗口打开并聚焦大纲，再缩窄窗口至放不下右侧面板：焦点必须交还编辑区。
    app.set_outline_position(OutlinePosition::Right);
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(app.outline_shown() && app.focus == Focus::Outline);

    let narrow = offscreen(&app, (420.0, 480.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    paint(&mut app);
    assert!(!app.outline_shown());
    assert_eq!(app.focus, Focus::Editor);

    // 窄窗口状态下再次按 `⌘7`：无法实际显示，不允许隐藏大纲获得键盘焦点。
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(!app.outline_shown());
    assert_ne!(app.focus, Focus::Outline);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 隐藏终端和隐藏搜索框绝不持有焦点或接收输入；辅助栏大纲工具按钮（折叠/关闭/移动）不把焦点污染给终端。
#[test]
fn hidden_terminal_and_search_fields_never_receive_input_on_outline_actions() {
    use crate::app::terminal::{Dock, HeaderHit};
    use crate::app::{AuxTab, StatusItem};
    use inlay_config::OutlinePosition;
    use winit::event::Ime;

    let dir = sample_folder("outline-focus-safety");
    let file = dir.join("tool.py");
    std::fs::write(&file, PYTHON).unwrap();
    let mut app = app_with(&file, false);
    app.config.terminal_enabled = Some(true);
    app.config.terminal_right = Some(false);
    app.set_outline_position(OutlinePosition::Bottom);

    // 1. 底部面板已有终端且持有焦点；点击状态栏大纲按钮切换到同栏大纲后，焦点退出隐藏终端。
    let primary = Dock::Primary;
    let g = app.ensure_terminal_dock_group(primary);
    app.focus_terminal_group(g);
    let size = app.terminal_size();
    app.terminal
        .tabs
        .push(crate::app::terminal::TermTab::new(1, size));
    app.terminal.primary.open = true;
    app.focus = Focus::Terminal;
    paint(&mut app);

    let outline_btn = app
        .hits
        .status
        .iter()
        .find(|(_, item)| *item == StatusItem::Outline)
        .unwrap()
        .0;
    click(
        &mut app,
        (
            outline_btn.x + outline_btn.w / 2.0,
            outline_btn.y + outline_btn.h / 2.0,
        ),
    );
    paint(&mut app);
    assert!(app.outline_shown());
    assert_ne!(app.focus, Focus::Terminal);

    // 2. 点击大纲的「全部折叠」按钮后，焦点也不能落入同栏隐藏终端。
    let fold = app
        .hits
        .terminal_groups
        .iter()
        .flatten()
        .find(|(_, hit)| *hit == HeaderHit::OutlineFold)
        .unwrap()
        .0;
    click(&mut app, (fold.x + fold.w / 2.0, fold.y + fold.h / 2.0));
    paint(&mut app);
    assert_ne!(app.focus, Focus::Terminal);

    // 3. 大纲移到没有终端的右侧栏后，点击标题栏移动按钮和关闭按钮都不能把焦点交给不存在的终端。
    app.set_outline_position(OutlinePosition::Right);
    paint(&mut app);
    let pos_btn = app
        .hits
        .terminal_groups
        .iter()
        .flatten()
        .find(|(_, hit)| *hit == HeaderHit::Position)
        .unwrap()
        .0;
    app.focus = Focus::Editor;
    click(
        &mut app,
        (pos_btn.x + pos_btn.w / 2.0, pos_btn.y + pos_btn.h / 2.0),
    );
    paint(&mut app);
    assert_ne!(app.focus, Focus::Terminal);

    // 切回右侧（无终端），关闭大纲标签不能把焦点交给不存在的终端。
    app.set_outline_position(OutlinePosition::Right);
    paint(&mut app);
    app.focus = Focus::Editor;
    let close_btn = app
        .hits
        .terminal_groups
        .iter()
        .flatten()
        .find(|(_, hit)| *hit == HeaderHit::AuxClose(AuxTab::Outline))
        .unwrap()
        .0;
    click(
        &mut app,
        (
            close_btn.x + close_btn.w / 2.0,
            close_btn.y + close_btn.h / 2.0,
        ),
    );
    paint(&mut app);
    assert_ne!(app.focus, Focus::Terminal);
    assert_eq!(app.focus, Focus::Editor);

    // 4. 同栏停靠搜索框持有焦点时打开大纲，继续输入不能修改已经不可见的搜索框内容。
    app.search_dialog.docked = true;
    app.search_dialog.sides.push((None, true));
    app.search_dialog.query.set_text("orig");
    app.show_aux_tab(AuxTab::Result(None));
    paint(&mut app);
    app.focus = Focus::SearchDialog;
    app.search_dialog.open = false;
    let outline_btn = app
        .hits
        .status
        .iter()
        .find(|(_, item)| *item == StatusItem::Outline)
        .unwrap()
        .0;
    click(
        &mut app,
        (
            outline_btn.x + outline_btn.w / 2.0,
            outline_btn.y + outline_btn.h / 2.0,
        ),
    );
    paint(&mut app);
    assert!(app.outline_shown());
    assert!(!app.docked_search_shown());
    assert_eq!(app.focus, Focus::Editor);
    app.on_ime(Ime::Commit("leak".into()));
    assert_eq!(app.search_dialog.query.text(), "orig");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Unix 录制辅助进程验证：同栏终端被大纲遮挡以及点击全部折叠后，隐藏终端实际收到的字节数为 0。
#[cfg(unix)]
#[test]
fn hidden_terminal_receives_zero_bytes_after_outline_toggle_and_fold() {
    use crate::app::StatusItem;
    use crate::app::terminal::{Dock, HeaderHit};
    use inlay_config::OutlinePosition;
    use inlay_pty::protocol::ToHelper;
    use winit::event::Ime;

    let dir = sample_folder("outline-focus-unix");
    let file = dir.join("tool.py");
    std::fs::write(&file, PYTHON).unwrap();
    let mut app = app_with(&file, false);
    app.config.terminal_enabled = Some(true);
    app.config.terminal_right = Some(false);
    app.set_outline_position(OutlinePosition::Bottom);

    let g = app.ensure_terminal_dock_group(Dock::Primary);
    app.focus_terminal_group(g);
    let size = app.terminal_size();
    app.terminal
        .tabs
        .push(crate::app::terminal::TermTab::new(1, size));
    app.terminal.primary.open = true;
    app.focus = Focus::Terminal;
    let log = app.attach_recording_helper(&dir);
    paint(&mut app);

    let outline_btn = app
        .hits
        .status
        .iter()
        .find(|(_, item)| *item == StatusItem::Outline)
        .unwrap()
        .0;
    click(
        &mut app,
        (
            outline_btn.x + outline_btn.w / 2.0,
            outline_btn.y + outline_btn.h / 2.0,
        ),
    );
    paint(&mut app);
    app.on_ime(Ime::Commit("abc".into()));
    let fold = app
        .hits
        .terminal_groups
        .iter()
        .flatten()
        .find(|(_, hit)| *hit == HeaderHit::OutlineFold)
        .unwrap()
        .0;
    click(&mut app, (fold.x + fold.w / 2.0, fold.y + fold.h / 2.0));
    paint(&mut app);
    app.on_ime(Ime::Commit("xyz".into()));

    let sent: Vec<u8> = app
        .sent_to_helper(&log)
        .into_iter()
        .filter_map(|m| match m {
            ToHelper::Input { bytes, .. } => Some(bytes),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        sent.is_empty(),
        "隐藏终端不应收到任何字节：{:?}",
        String::from_utf8_lossy(&sent)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 同一辅助栏任何时刻（包含临时收起与跨栏迁移）最多只激活一个辅助标签，绝不双激活重叠。
#[test]
fn single_active_aux_tab_invariant_holds_across_collapse_and_move() {
    use crate::app::terminal::Dock;
    use crate::app::{AuxTab, StatusItem};
    use inlay_config::OutlinePosition;

    let dir = sample_folder("outline-exclusive");
    let file = dir.join("tool.py");
    std::fs::write(&file, PYTHON).unwrap();
    let mut app = app_with(&file, false);
    paint(&mut app);

    // 1. 搜索结果停靠右侧 → 临时收起右侧面板 → 点击状态栏大纲按钮：仅大纲激活，搜索结果不再激活。
    app.search_dialog.docked = true;
    app.search_dialog.sides.push((None, true));
    app.show_aux_tab(AuxTab::Result(None));
    paint(&mut app);
    assert!(app.docked_search_shown());

    app.set_dock_open(Dock::Other, false);
    paint(&mut app);
    assert!(!app.terminal.dock_visible(Dock::Other));
    assert!(app.search_dialog.in_panel);

    let outline_btn = app
        .hits
        .status
        .iter()
        .find(|(_, item)| *item == StatusItem::Outline)
        .unwrap()
        .0;
    click(
        &mut app,
        (
            outline_btn.x + outline_btn.w / 2.0,
            outline_btn.y + outline_btn.h / 2.0,
        ),
    );
    paint(&mut app);
    assert!(app.outline_shown());
    assert!(!app.search_dialog.in_panel);
    assert!(!app.docked_search_shown());

    // 2. 已收起的大纲移到正显示搜索结果的另一侧辅助栏，也不能造成双激活。
    app.set_outline_position(OutlinePosition::Bottom);
    paint(&mut app);
    app.set_dock_open(Dock::Primary, false);
    app.show_aux_tab(AuxTab::Result(None));
    paint(&mut app);
    assert!(app.panels.outline.in_panel && !app.terminal.dock_visible(Dock::Primary));
    assert!(app.docked_search_shown());

    app.set_outline_position(OutlinePosition::Right);
    paint(&mut app);
    assert!(app.docked_search_shown());
    assert!(!app.outline_tab_shown() && !app.panels.outline.in_panel);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 正常窗口下展开面板动画首帧（瞬时宽度为 0）时，触发 `⌘7` 仍应聚焦大纲且不误报空间不足。
#[test]
fn outline_shortcut_focuses_on_animation_first_frame_in_normal_window() {
    let dir = sample_folder("outline-anim-first-frame");
    let file = dir.join("tool.py");
    std::fs::write(&file, PYTHON).unwrap();
    let mut app = app_with(&file, false);
    // 模拟 1280×820 正常窗口，并将面板弹簧冻结在动画第 0 帧（t = 0.0）。
    let normal = offscreen(&app, (1280.0, 820.0), SCALE);
    app.frame.renderer = Some(normal);
    app.relayout();
    paint(&mut app);
    app.terminal.frozen = Some(std::time::Duration::ZERO);

    app.run_action(Action::ShowOutline);
    assert!(
        app.outline_shown(),
        "动画首帧时窗口空间足够，大纲应视为可见"
    );
    assert_eq!(app.focus, Focus::Outline, "动画首帧不应阻止大纲获得焦点");
    assert_ne!(
        app.status_text().as_deref(),
        Some(inlay_i18n::t!("workspace-panel-too-small")),
        "正常窗口动画首帧不应误报空间不足"
    );

    // 动画完成后大纲正常排出尺寸，焦点继续停留在 `Focus::Outline`。
    app.terminal.frozen = None;
    app.terminal.other.motion = None;
    app.relayout();
    paint(&mut app);
    assert!(app.outline_drawn());
    assert_eq!(app.focus, Focus::Outline);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 在设置中禁用大纲面板时，与大纲同栏的搜索结果应立即恢复显示，不留空白面板。
#[test]
fn disabling_outline_restores_sibling_search_tab_in_same_dock() {
    use crate::app::AuxTab;
    use crate::layout::Setting;

    let (mut app, dir) = outline_app("outline-disable-sibling", false);
    app.search_dialog.docked = true;
    app.search_dialog.sides.push((None, true));
    app.show_aux_tab(AuxTab::Result(None));
    paint(&mut app);
    app.show_aux_tab(AuxTab::Outline);
    paint(&mut app);
    assert!(app.outline_shown());
    assert!(!app.docked_search_shown());

    app.settings_toggle(Setting::Outline);
    paint(&mut app);
    assert!(!app.outline_open() && !app.outline_shown());
    assert!(
        app.docked_search_shown(),
        "禁用大纲后同栏搜索结果应立即恢复显示"
    );
    assert_eq!(app.focus, Focus::Editor);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 跨窗口配置同步（`adopt_config`）与终端停靠位置变化（`toggle_terminal_position`）保持大纲状态一致。
#[test]
fn adopt_config_and_terminal_position_changes_keep_outline_consistent() {
    use crate::app::terminal::Dock;
    use inlay_config::OutlinePosition;

    let (mut app, dir) = outline_app("outline-adopt-sync", false);
    assert!(app.outline_shown());
    assert_eq!(app.outline_position(), OutlinePosition::Right);

    // 1. 另一窗口把大纲从右侧移到底部：旧右侧空栏自动收起，大纲在底部显示。
    let mut moved = app.config.clone();
    moved.outline_position = Some(OutlinePosition::Bottom);
    app.adopt_config(moved);
    paint(&mut app);
    assert!(!app.terminal.dock_visible(Dock::Other));
    assert!(app.outline_shown() && app.layout.outline.y > app.layout.editor.bottom());

    // 2. 切回右侧可见后，修改终端停靠位置（底部 -> 右侧 -> 底部），原本可见的大纲绝不消失。
    app.set_outline_position(OutlinePosition::Right);
    paint(&mut app);
    assert!(app.outline_shown() && app.layout.outline.x > app.layout.editor.right());

    app.toggle_terminal_position();
    paint(&mut app);
    assert!(app.outline_shown(), "终端改到右侧后大纲应继续保持可见");
    assert!(app.layout.outline.x > app.layout.editor.right());
    assert!(!app.terminal.dock_visible(Dock::Other));

    app.toggle_terminal_position();
    paint(&mut app);
    assert!(app.outline_shown(), "终端改回底部后大纲应继续保持可见");
    assert!(app.layout.outline.x > app.layout.editor.right());
    assert!(!app.terminal.dock_visible(Dock::Primary));

    // 3. 另一窗口禁用大纲：当前窗口关闭大纲标签并收起空栏；再次启用时绝不意外自动展开。
    let mut disabled = app.config.clone();
    disabled.outline = Some(false);
    app.adopt_config(disabled);
    paint(&mut app);
    assert!(!app.outline_open() && !app.outline_shown());
    assert!(!app.terminal.dock_visible(Dock::Other));

    let mut reenabled = app.config.clone();
    reenabled.outline = Some(true);
    app.adopt_config(reenabled);
    paint(&mut app);
    assert!(app.outline_enabled());
    assert!(!app.outline_open() && !app.outline_shown());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 点击右侧大纲或右侧搜索结果标题栏上的最大化按钮，应最大化命中的右侧面板，不得打开或启动底部终端。
#[test]
fn clicking_outline_or_search_maximize_maximizes_hit_dock_without_starting_terminal() {
    use crate::app::AuxTab;
    use crate::app::terminal::HeaderHit;

    let (mut app, dir) = outline_app("outline-maximize-hit", false);
    app.config.terminal_enabled = Some(false);
    app.focus = Focus::Editor;
    paint(&mut app);

    let max_btn = app
        .hits
        .terminal_groups
        .iter()
        .flatten()
        .find(|(_, hit)| *hit == HeaderHit::Maximize)
        .expect("右侧大纲标题栏应有最大化按钮")
        .0;
    click(
        &mut app,
        (max_btn.x + max_btn.w / 2.0, max_btn.y + max_btn.h / 2.0),
    );
    paint(&mut app);
    assert!(app.terminal.other.maximized, "应最大化命中的右侧面板");
    assert!(!app.terminal.primary.open && !app.terminal.primary.maximized);
    assert!(app.terminal.want.is_empty(), "终端禁用时不得请求启动终端");
    assert!(app.outline_shown() && app.focus == Focus::Outline);

    // 再次点击最大化按钮还原。
    let max_btn = app
        .hits
        .terminal_groups
        .iter()
        .flatten()
        .find(|(_, hit)| *hit == HeaderHit::Maximize)
        .unwrap()
        .0;
    click(
        &mut app,
        (max_btn.x + max_btn.w / 2.0, max_btn.y + max_btn.h / 2.0),
    );
    paint(&mut app);
    assert!(!app.terminal.other.maximized);

    // 右侧搜索结果面板同理。
    app.search_dialog.docked = true;
    app.search_dialog.sides.push((None, true));
    app.show_aux_tab(AuxTab::Result(None));
    app.focus = Focus::Editor;
    paint(&mut app);
    let max_btn = app
        .hits
        .terminal_groups
        .iter()
        .flatten()
        .find(|(_, hit)| *hit == HeaderHit::Maximize)
        .unwrap()
        .0;
    click(
        &mut app,
        (max_btn.x + max_btn.w / 2.0, max_btn.y + max_btn.h / 2.0),
    );
    paint(&mut app);
    assert!(app.terminal.other.maximized);
    assert!(!app.terminal.primary.open && app.terminal.want.is_empty());
    assert!(app.docked_search_shown() && app.focus == Focus::SearchDock);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 编辑器上下分屏且焦点在下方窗格时，底部可见终端和大纲仍准确判定放得下，输入不会误入编辑器。
#[test]
fn vertical_split_panes_keep_bottom_terminal_and_outline_fits_accurate() {
    use crate::app::terminal::Dock;
    use inlay_config::OutlinePosition;
    use winit::event::Ime;

    let dir = sample_folder("outline-vsplit-fits");
    let file = dir.join("tool.py");
    std::fs::write(&file, PYTHON).unwrap();
    let mut app = app_with(&file, false);
    let small = offscreen(&app, (960.0, 420.0), SCALE);
    app.frame.renderer = Some(small);
    app.config.terminal_enabled = Some(true);
    app.config.terminal_right = Some(false);
    app.terminal.height = 96.0;

    // 编辑器上下分屏并聚焦下方窗格。
    app.run_action(Action::SplitDown);
    paint(&mut app);

    // 打开底部终端，点击终端并输入：终端应保持焦点，文档版本不得被意外修改。
    let g = app.ensure_terminal_dock_group(Dock::Primary);
    app.focus_terminal_group(g);
    let size = app.terminal_size();
    app.terminal
        .tabs
        .push(crate::app::terminal::TermTab::new(1, size));
    app.terminal.primary.open = true;
    app.relayout();
    paint(&mut app);
    assert!(app.terminal_dock_fits(Dock::Primary));
    assert!(app.terminal_dock_shown(Dock::Primary));

    let view = app.terminal_view();
    click(&mut app, (view.x + 12.0, view.y + 12.0));
    paint(&mut app);
    assert_eq!(app.focus, Focus::Terminal);
    let rev_before = app.editor.active().unwrap().revision;
    app.on_ime(Ime::Commit("abc".into()));
    assert_eq!(app.editor.active().unwrap().revision, rev_before);

    // 相同上下分屏下打开底部大纲，大纲应同时满足 `outline_shown()` 和 `outline_drawn()`。
    app.set_outline_position(OutlinePosition::Bottom);
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(app.outline_shown() && app.outline_drawn());
    assert_eq!(app.focus, Focus::Outline);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 大纲最大化后，按 `Esc`、按 `Enter` 或点击符号行都会先还原面板让出编辑区，再交还焦点。
#[test]
fn exiting_maximized_outline_restores_editor_before_focusing_it() {
    use winit::keyboard::{Key, NamedKey};

    let (mut app, dir) = outline_app("outline-exit-max", false);
    // 1. 最大化后按 Esc：面板还原，编辑区宽度恢复大于 0，焦点交给编辑区。
    app.toggle_dock_maximized(crate::app::terminal::Dock::Other);
    paint(&mut app);
    assert!(app.terminal.other.maximized && app.layout.editor.w <= 0.0);
    app.outline_key(&Key::Named(NamedKey::Escape));
    paint(&mut app);
    assert!(!app.terminal.other.maximized);
    assert!(app.layout.editor.w > 0.0);
    assert_eq!(app.focus, Focus::Editor);

    // 2. 最大化后按 Enter：面板还原并跳转到选中符号。
    app.run_action(Action::ShowOutline);
    app.toggle_dock_maximized(crate::app::terminal::Dock::Other);
    paint(&mut app);
    assert!(app.terminal.other.maximized && app.layout.editor.w <= 0.0);
    app.outline_key(&Key::Named(NamedKey::ArrowDown));
    app.outline_key(&Key::Named(NamedKey::Enter));
    paint(&mut app);
    assert!(!app.terminal.other.maximized);
    assert!(app.layout.editor.w > 0.0);
    assert_eq!(app.focus, Focus::Editor);

    // 3. 最大化后鼠标点击符号行：面板还原并跳转到该符号。
    app.run_action(Action::ShowOutline);
    app.toggle_dock_maximized(crate::app::terminal::Dock::Other);
    paint(&mut app);
    let row = app
        .hits
        .outline
        .iter()
        .find(|(_, t)| *t == OutlineTarget::Row(3))
        .unwrap()
        .0;
    click(&mut app, (row.x + row.w / 2.0, row.y + row.h / 2.0));
    paint(&mut app);
    assert!(!app.terminal.other.maximized);
    assert!(app.layout.editor.w > 0.0);
    assert_eq!(app.focus, Focus::Editor);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text().pos_to_line_col(doc.selection.head).0, 8);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 动画首帧列表高度为 0 时不提前计算滚动与锁定 `revealed`，展开具备有效高度后再把当前符号滚入视口。
#[test]
fn outline_animation_first_frame_defers_scroll_until_list_has_height() {
    use std::fmt::Write as _;

    let dir = sample_folder("outline-anim-scroll");
    let file = dir.join("many.py");
    let mut source = String::new();
    for i in 0..90 {
        let _ = writeln!(source, "def func_{i}():\n    return {i}\n");
    }
    std::fs::write(&file, &source).unwrap();
    let mut app = app_with(&file, false);
    let normal = offscreen(&app, (1280.0, 820.0), SCALE);
    app.frame.renderer = Some(normal);
    app.relayout();
    paint(&mut app);

    // 场景 A：光标在第 0 个函数，首帧冻结打开大纲，展开后第 0 行完整可见（滚动量保持 0）。
    app.go_to(0, 0, 0);
    app.terminal.frozen = Some(std::time::Duration::ZERO);
    app.run_action(Action::ShowOutline);
    assert_eq!(app.focus, Focus::Outline);
    assert_eq!(app.panels.outline.scroll, 0.0);

    app.terminal.frozen = None;
    app.terminal.other.motion = None;
    app.relayout();
    paint(&mut app);
    assert_eq!(app.panels.outline.scroll, 0.0);

    // 场景 B：关掉大纲，光标移到第 40 个函数，首帧冻结打开大纲，展开后第 40 个符号完整位于视口内。
    app.close_outline_tab(true);
    app.go_to(40 * 3, 0, 0);
    app.terminal.frozen = Some(std::time::Duration::ZERO);
    app.run_action(Action::ShowOutline);
    assert_eq!(app.focus, Focus::Outline);

    app.terminal.frozen = None;
    app.terminal.other.motion = None;
    app.relayout();
    paint(&mut app);
    let list_h = app.outline_list().h;
    assert!(list_h > 0.0);
    let row_top = 40.0 * crate::theme::TREE_ROW;
    let scroll = app.panels.outline.scroll;
    assert!(
        row_top >= scroll && row_top + crate::theme::TREE_ROW <= scroll + list_h,
        "第 40 个符号（top={row_top}）应完整落在视口 [{scroll}, {}] 内",
        scroll + list_h
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 全新默认配置工作区中，在底部依次打开搜索与书签（保持搜索激活）、右侧打开大纲，
/// 移动后台书签标签到右侧不得连带迁移底部搜索结果，也不得造成搜索与大纲重叠。
#[test]
fn moving_background_bookmarks_tab_preserves_active_bottom_search_tab() {
    use crate::app::AuxTab;
    use crate::app::editor::definition::PlacesKind;
    use crate::app::terminal::Dock;

    let dir = sample_folder("outline-bg-bookmarks-default");
    let file = dir.join("tool.py");
    std::fs::write(&file, PYTHON).unwrap();
    let mut app = app_with(&file, false);
    paint(&mut app);
    assert!(
        app.search_dialog.sides.is_empty(),
        "全新工作区无预设停靠记录"
    );

    // 走真实默认路径在底部打开搜索结果和书签，并保持搜索结果激活。
    app.search_dialog.query.set_text("def");
    app.dock_search_results();
    app.run_action(Action::ToggleBookmark);
    app.run_action(Action::ListBookmarks);
    app.pin_places();
    app.show_aux_tab(AuxTab::Result(None));
    // 右侧打开大纲。
    app.run_action(Action::ShowOutline);
    paint(&mut app);
    assert!(app.docked_search_shown() && !app.result_tab_right(None));
    assert!(app.outline_shown() && app.aux_tab_right(AuxTab::Outline));

    // 将后台书签标签移动到右侧：搜索必须留在底部且保持激活，右侧仅大纲激活（含后台书签）。
    app.move_aux_tab(AuxTab::Result(Some(PlacesKind::Bookmarks)), true);
    paint(&mut app);
    assert!(
        !app.result_tab_right(None),
        "搜索标签不得被后台书签连带移到右侧"
    );
    assert!(app.result_tab_right(Some(PlacesKind::Bookmarks)));
    assert!(app.terminal.dock_visible(Dock::Primary));
    assert!(app.docked_search_shown() && app.search_dialog.in_panel);
    assert!(app.outline_shown());
    assert_eq!(app.aux_tabs_in(Dock::Primary), [AuxTab::Result(None)]);
    assert_eq!(
        app.aux_tabs_in(Dock::Other),
        [AuxTab::Outline, AuxTab::Result(Some(PlacesKind::Bookmarks))]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 停靠面板最大化遮蔽编辑区时，6 条路径均不得让隐藏编辑器持有焦点或接收文字修改文档。
#[test]
fn maximized_aux_panel_never_leaves_focus_in_hidden_editor() {
    use crate::app::terminal::Dock;
    use crate::app::{AuxTab, StatusItem};
    use crate::layout::Setting;
    use inlay_config::OutlinePosition;
    use winit::event::Ime;

    let assert_no_blind_edit = |app: &mut App, label: &str| {
        if app.layout.editor.w <= 0.0 {
            assert_ne!(
                app.focus,
                Focus::Editor,
                "{label}：编辑器不可见时不得聚焦编辑器"
            );
            let doc = app.editor.active().unwrap();
            let before_rev = doc.revision;
            let before_head = doc.text_range(0, 12);
            app.on_ime(Ime::Commit("abc".into()));
            let after = app.editor.active().unwrap();
            assert_eq!(
                after.revision, before_rev,
                "{label}：隐藏文档版本号不得变化"
            );
            assert_eq!(
                after.text_range(0, 12),
                before_head,
                "{label}：隐藏文档内容不得被修改"
            );
        }
    };
    let click_outline_status = |app: &mut App| {
        let btn = app
            .hits
            .status
            .iter()
            .find(|(_, item)| *item == StatusItem::Outline)
            .expect("状态栏应有大纲按钮")
            .0;
        click(app, (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0));
        paint(app);
    };

    // 路径 1：最大化大纲 → 收起面板 → 状态栏重新打开。
    let (mut app, dir) = outline_app("outline-max-focus", false);
    app.toggle_dock_maximized(Dock::Other);
    paint(&mut app);
    app.collapse_dock(Dock::Other);
    paint(&mut app);
    assert_eq!(app.focus, Focus::Editor);
    click_outline_status(&mut app);
    assert_no_blind_edit(&mut app, "最大化大纲收起后重开");

    // 路径 2：最大化大纲 → 关闭标签 → 状态栏重新打开（关闭空栏清除最大化，编辑器应恢复可见）。
    app.close_outline_tab(false);
    paint(&mut app);
    click_outline_status(&mut app);
    assert!(
        app.layout.editor.w > 0.0,
        "关闭唯一最大化标签后重开应恢复常规尺寸"
    );
    assert_no_blind_edit(&mut app, "最大化大纲关闭标签后重开");

    // 路径 3：保存最大化大纲的工作区 → 重新打开工作区。
    app.toggle_dock_maximized(Dock::Other);
    paint(&mut app);
    app.remember_session();
    let state = app.state.clone();
    let mut restored = blank_app(false);
    restored.state = state;
    restored.open_path(&dir);
    paint(&mut restored);
    assert!(restored.terminal.other.maximized && restored.layout.editor.w <= 0.0);
    assert_no_blind_edit(&mut restored, "恢复最大化大纲工作区");

    // 路径 4：最大化搜索结果 → 状态栏切换大纲。
    app.toggle_dock_maximized(Dock::Other);
    paint(&mut app);
    app.search_dialog.query.set_text("def");
    app.dock_search_results();
    app.move_aux_tab(AuxTab::Result(None), true);
    app.toggle_dock_maximized(Dock::Other);
    paint(&mut app);
    assert!(app.docked_search_shown() && app.terminal.other.maximized);
    click_outline_status(&mut app);
    assert!(app.outline_shown() && app.layout.editor.w <= 0.0);
    assert_no_blind_edit(&mut app, "最大化搜索结果切同栏大纲");

    // 路径 6：最大化大纲 → 设置中禁用大纲，同栏保留搜索结果。
    app.settings_toggle(Setting::Outline);
    paint(&mut app);
    assert!(app.docked_search_shown() && app.layout.editor.w <= 0.0);
    assert_no_blind_edit(&mut app, "最大化大纲禁用后同栏保留搜索结果");
    assert_eq!(app.focus, Focus::SearchDock);

    // 路径 5：最大化终端 → 状态栏切换同栏大纲。
    app.settings_toggle(Setting::Outline);
    app.toggle_dock_maximized(Dock::Other);
    app.close_result_tab(None);
    app.config.terminal_enabled = Some(true);
    app.config.terminal_right = Some(false);
    app.set_outline_position(OutlinePosition::Bottom);
    let g = app.ensure_terminal_dock_group(Dock::Primary);
    app.focus_terminal_group(g);
    let size = app.terminal_size();
    app.terminal
        .tabs
        .push(crate::app::terminal::TermTab::new(1, size));
    app.terminal.primary.open = true;
    app.toggle_dock_maximized(Dock::Primary);
    paint(&mut app);
    assert!(app.terminal.primary.maximized && app.focus == Focus::Terminal);
    click_outline_status(&mut app);
    assert!(app.outline_shown() && app.layout.editor.w <= 0.0);
    assert_no_blind_edit(&mut app, "最大化终端切同栏大纲");

    let _ = std::fs::remove_dir_all(&dir);
}
