//! 测试按钮和真实命中框，含取消、跨版本及模块撤销。
use super::*;
use crate::app::input::context_menu::MenuCommand::Choice;

#[test]
fn test_gutter_click_uses_the_rendered_case_and_preserves_bookmarks() {
    let root = sample_folder("test-gutter");
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='probe'\nversion='0.0.1'\n",
    )
    .unwrap();
    let source = root.join("src/main.rs");
    std::fs::write(
        &source,
        "fn main() {}\n#[cfg(test)]\nmod tests {\n    #[test] fn first() {}\n    #[tokio::test]\n    async fn second() {}\n}\n",
    ).unwrap();
    let mut app = app_with(&root, false);
    app.open_path(&source);
    app.config.terminal_enabled = Some(true);
    app.jump_to(5, 4, 0);
    app.set_bookmark(true);
    app.jump_to(0, 0, 0);
    app.relayout();
    shoot_if_asked(&mut app, "test-gutter");
    let lines: Vec<_> = app.hits.tests.iter().map(|hit| hit.line).collect();
    assert_eq!(lines, [3, 5]);
    let rect = app.hits.tests[1].rect;
    let marks = app.gutter_marks(app.editor.active());
    assert!(
        rect.x
            >= app.layout.gutter.x + marks.bookmark_x + crate::app::editor::GutterMarks::MARK_WIDTH
    );
    let point = (rect.x + rect.w / 2., rect.y + rect.h / 2.);
    app.pointer.cursor_inside = true;
    app.on_mouse_move(point.0, point.1);
    assert_eq!(app.pointer.hover, Hover::RunTest(5));
    click(&mut app, point);
    let command = app.menu_label(Choice(0)).subtitle.unwrap();
    assert!(
        command.contains("cargo test --bin probe -- --exact tests::second"),
        "{command}"
    );
    assert!(!command.contains("first"));
    assert_eq!(app.editor.active().unwrap().selection.head, 0);
    app.run_menu_command(Choice(1));
    assert!(app.terminal.tabs.is_empty());

    app.run(Command::Insert("// pending\n".to_owned()));
    assert!(app.test_button_at(point.0, point.1).is_none());
    app.config.terminal_enabled = Some(false);
    app.relayout();
    paint(&mut app);
    assert!(app.hits.tests.is_empty());
    assert!(app.gutter_marks(app.editor.active()).test_x.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn test_gutter_only_marks_declared_go_and_python_tests() {
    let root = sample_folder("test-gutter-languages");
    let go = root.join("parser_test.go");
    let py = root.join("test_parser.py");
    std::fs::write(
        &go,
        "package test\nfunc TestMain(m *testing.M) {}\nfunc TestParse(t *testing.T) {}\nfunc Example() {}\n",
    ).unwrap();
    std::fs::write(&py, "def helper(): pass\nasync def test_parser(): pass\n").unwrap();
    let mut app = app_with(&go, false);
    app.config.terminal_enabled = Some(true);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.hits.tests.len(), 1);
    assert_eq!(app.hits.tests[0].line, 2);
    app.open_path(&py);
    paint(&mut app);
    assert_eq!(app.hits.tests.len(), 1);
    assert_eq!(app.hits.tests[0].line, 1);
    app.config.line_numbers = Some(false);
    app.relayout();
    paint(&mut app);
    assert!(app.hits.tests.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}
