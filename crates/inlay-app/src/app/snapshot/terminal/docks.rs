use super::*;
#[test]
fn terminal_position_moves_all_tabs_together() {
    let mut app = blank_app(false);
    show_terminal(&mut app, "$ ");
    assert!(app.layout.terminal.y > app.layout.editor.y);
    assert_eq!(app.layout.other_terminal, Rect::default());
    assert!(
        app.terminal_session_with_tabs(&[])
            .unwrap()
            .groups
            .is_empty()
    );
    app.set_terminal_position(true);
    assert!(app.layout.terminal.x > app.layout.editor.right());
    assert_eq!(app.layout.other_terminal, Rect::default());

    add_tab(&mut app, "sh", "$ ");

    app.set_terminal_position(false);
    assert_eq!(app.terminal.tab_count(), 2);
    assert_eq!(app.layout.other_terminal, Rect::default());
    assert!(app.layout.terminal.y > app.layout.editor.y);
    assert!(
        app.terminal_session_with_tabs(&[])
            .unwrap()
            .groups
            .is_empty()
    );
}
