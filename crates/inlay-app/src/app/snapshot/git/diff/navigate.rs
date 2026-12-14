//! 在差异中转到定义、查找符号的测试。

use inlay_editor::diff_view::{DiffSide, DiffView, LEFT, RIGHT, ReadSelection};

use super::*;

/// 打开 `dir` 中 `src/main.rs` 的差异：左侧是改动前的内容，右侧是工作区中的这个文件。
fn main_diff(dir: &Path) -> App {
    let main = inlay_editor::canonical_path(&dir.join("src/main.rs"));
    std::fs::write(
        &main,
        "fn helper() {}\n\nfn main() {\n    helper();\n    shared();\n}\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/lib.rs"), "pub fn shared() {}\n").unwrap();
    let old = "fn main() {\n    shared();\n}\n";
    let new = std::fs::read_to_string(&main).unwrap();
    let rust = inlay_syntax::detect("main.rs");
    let mut app = app_with(dir, false);
    let view = DiffView::new(
        DiffSide::new("HEAD", old, None, rust),
        DiffSide::new("main.rs", &new, Some(main), rust),
    );
    app.editor.show_diff("main.rs", view);
    paint(&mut app);
    app
}

/// 把只读光标放到差异第 `side` 侧第 `line` 行第 `col` 列。
fn read_caret(app: &mut App, side: usize, line: usize, col: usize) {
    let view = app
        .editor
        .active_mut()
        .unwrap()
        .diff
        .as_deref_mut()
        .unwrap();
    let pos = view.side(side).text.line_to_char(line) + col;
    view.editing = false;
    view.read_selection = Some(ReadSelection {
        side,
        range: (pos, pos),
    });
}

/// 当前标签的名字。
fn active_name(app: &App) -> String {
    app.editor.active().unwrap().name().into_owned()
}

/// 右侧文件中选中的文字。
fn selected(app: &App) -> String {
    let doc = app.diff_navigation_doc().unwrap();
    doc.text_range(doc.selection.from(), doc.selection.to())
        .unwrap_or_default()
}

/// 右侧的名字交给文件的文档查找：定义在同一文件中时差异中的光标移过去，在其他文件中时打开
/// 那个文件；只读的左侧按名字在项目中查找。
#[test]
fn definitions_are_found_from_either_side_of_a_diff() {
    let dir = sample_folder("diff-navigate-definition");
    let mut app = main_diff(&dir);

    read_caret(&mut app, RIGHT, 3, 5);
    app.go_to_definition();
    assert!(app.editor.active().unwrap().diff.is_some());
    assert_eq!(selected(&app), "helper");
    assert_eq!(app.diff_caret_place(), Some((RIGHT, 0)));

    read_caret(&mut app, RIGHT, 4, 5);
    app.go_to_definition();
    assert_eq!(active_name(&app), "lib.rs");

    app.editor.active = app.editor.documents.iter().position(|d| d.diff.is_some());
    read_caret(&mut app, LEFT, 1, 5);
    app.go_to_definition();
    assert_eq!(active_name(&app), "lib.rs");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `⌘` 单击（其他平台为 `Ctrl` 单击）右侧的名字：转到定义，不拖选。
#[test]
fn a_jump_click_in_a_diff_goes_to_the_definition() {
    use crate::app::diff::DIFF_TEXT_PAD;
    use winit::keyboard::ModifiersState;

    let dir = sample_folder("diff-navigate-click");
    let mut app = main_diff(&dir);
    let (x, y) = {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        let parts = app.diff_parts(view);
        let row = view.row_of(RIGHT, 3) as f32;
        let pane = parts.panes[RIGHT].text;
        let x = pane.x + DIFF_TEXT_PAD + 6.3 * app.metrics.cell;
        (x, parts.body.y + (row + 0.5) * app.fonts.line_height)
    };
    app.pointer.modifiers = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(selected(&app), "helper");
    assert_eq!(app.diff_caret_place(), Some((RIGHT, 0)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 转到符号列出光标所在一侧的符号，选中后差异中的光标移到该符号。
#[test]
fn symbols_of_the_caret_side_are_listed_in_a_diff() {
    let dir = sample_folder("diff-navigate-symbols");
    let mut app = main_diff(&dir);
    let names = |app: &App| -> Vec<String> {
        let list = app.overlays.picker.symbols.as_ref().unwrap();
        (app.overlays.picker.hits.iter())
            .map(|&i| list.items[i].name.clone())
            .collect()
    };

    read_caret(&mut app, LEFT, 0, 0);
    app.open_symbols();
    assert_eq!(names(&app), ["main"]);
    app.close_picker();

    read_caret(&mut app, RIGHT, 0, 0);
    app.open_symbols();
    assert_eq!(names(&app), ["helper", "main"]);
    app.overlays.picker.input.set_text("@main");
    app.picker_refresh();
    app.symbols_accept();
    assert_eq!(selected(&app), "main");
    assert_eq!(app.diff_caret_place(), Some((RIGHT, 2)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：窄宽并排差异标题栏按功能组留出细竖线间距，并为右栏版本标题预留保底空间。
#[test]
fn narrow_side_by_side_diff_keeps_right_title_floor_and_grouped_hits() {
    use crate::app::DiffTarget;

    let dir = sample_folder("diff-header-group-floor");
    let mut app = main_diff(&dir);
    // 820px 窗口含侧栏后编辑区约 530px，右栏仅约 220px：此前统计 + 全套图标会直接挤掉右栏版本标题。
    let renderer = offscreen(&app, (820.0, 500.0), SCALE);
    app.frame.renderer = Some(renderer);
    app.relayout();
    paint(&mut app);

    let view = app.editor.active().unwrap().diff.as_deref().unwrap();
    let parts = app.diff_parts(view);
    let right_start = parts.panes[RIGHT].text.x;

    // 所有标题栏按钮都不能侵入右栏版本标题的保底区域。
    let header_hits: Vec<_> = app
        .hits
        .diff
        .iter()
        .filter(|(rect, _)| rect.y >= parts.header.y && rect.bottom() <= parts.header.bottom())
        .copied()
        .collect();
    assert!(!header_hits.is_empty());
    let leftmost_btn = header_hits
        .iter()
        .map(|(r, _)| r.x)
        .fold(f32::INFINITY, f32::min);
    assert!(
        leftmost_btn >= right_start + 64.0,
        "右栏版本标题被工具按钮挤压: leftmost_btn={leftmost_btn}, right_start={right_start}"
    );

    // 宽屏下「块导航 ↑↓」与「视图控制 折叠/布局」之间存在分组细竖线间隔（大于同组 2px 间距）。
    let renderer = offscreen(&app, (1280.0, 720.0), SCALE);
    app.frame.renderer = Some(renderer);
    app.relayout();
    paint(&mut app);
    let rect_of = |target: DiffTarget| {
        app.hits
            .diff
            .iter()
            .find(|(_, t)| *t == target)
            .map(|(r, _)| *r)
    };
    let next = rect_of(DiffTarget::Next).expect("应有下一处按钮");
    let prev = rect_of(DiffTarget::Previous).expect("应有上一处按钮");
    let collapse = rect_of(DiffTarget::Collapse).expect("应有折叠按钮");
    let intra_gap = next.x - prev.right();
    let group_gap = collapse.x - next.right();
    assert!(
        group_gap > intra_gap + 4.0,
        "块导航与视图组之间应有细竖线分隔: intra_gap={intra_gap}, group_gap={group_gap}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：从日志打开的差异中打开查找条后按 `Esc` 先关闭查找条，不被 `diff_key` 截胡跳回日志。
#[test]
fn diff_find_escape_closes_find_before_returning_to_log() {
    use crate::app::input::keyboard::EditorKey;
    use inlay_editor::diff_view::DiffBanner;
    use winit::keyboard::{Key, NamedKey};

    let Some((mut app, root)) = git_app("diff-find-esc", true) else {
        return;
    };
    let main = inlay_editor::canonical_path(&root.join("src/main.rs"));
    let text = std::fs::read_to_string(&main).unwrap();
    let rust = inlay_syntax::detect("main.rs");
    let mut view = DiffView::new(
        DiffSide::new("HEAD", &text, None, rust),
        DiffSide::new("工作区", &text, Some(main), rust),
    );
    view.banner = Some(DiffBanner {
        version: "1234567".into(),
        subject: "test commit".into(),
        detail: "Alice".into(),
    });
    app.editor.show_diff("main.rs", view);
    paint(&mut app);

    app.focus = Focus::Editor;
    app.open_search(false);
    assert!(app.bars.find.open);
    // 焦点回到差异编辑区后按 Esc：优先关闭查找条，留在差异标签。
    app.focus = Focus::Editor;
    let esc = Key::Named(NamedKey::Escape);
    let key = EditorKey {
        key: &esc,
        text: None,
        repeat: false,
    };
    app.on_key_editor(&key, false);
    assert!(!app.bars.find.open);
    assert!(app.editor.active().is_some_and(|d| d.diff.is_some()));
    assert!(!app.log_active());

    // 查找条关闭后再按 Esc（清掉编辑/选区态后）：按原逻辑返回日志。
    app.on_key_editor(&key, false);
    if app.editor.active().is_some_and(|d| d.diff.is_some()) {
        app.on_key_editor(&key, false);
    }
    assert!(app.log_active());
    let _ = std::fs::remove_dir_all(&root);
}
