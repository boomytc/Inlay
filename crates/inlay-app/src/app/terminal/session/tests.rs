//! 终端现场的测试：混合标签位置、原始栏份额和连续的 shell 启动条目。

use super::*;
use crate::app::terminal::TerminalTab;
use inlay_editor::Editor;

#[test]
fn mixed_positions_skip_ephemeral_tabs_and_shell_entries_stay_grouped() {
    let mut editor = Editor::default();
    let a = editor.open_pending(std::path::Path::new("/p/a.rs"));
    let a = editor.documents[a].id;
    editor.show_output("temporary", "output");
    let first = editor.new_panel("first", TerminalTab);
    let first = editor.documents[first].id;
    editor.show_output("unpersisted", "output");
    let b = editor.open_pending(std::path::Path::new("/p/b.rs"));
    let b = editor.documents[b].id;
    let second = editor.new_panel("second", TerminalTab);
    let second = editor.documents[second].id;
    let mut app = App::for_test(editor, inlay_config::Config::default());
    let second_group = groups::TermGroup {
        editor: Some(second),
        ..Default::default()
    };
    let first_group = groups::TermGroup {
        editor: Some(first),
        ..Default::default()
    };
    app.terminal.groups = vec![second_group, first_group];
    app.terminal.want = vec![
        b"/p/first-one".to_vec(),
        b"/p/second".to_vec(),
        b"/p/first-two".to_vec(),
    ];
    app.terminal.want_groups = vec![1, 0, 1];
    app.terminal.want_names = vec!["one".into(), "second".into(), "two".into()];
    app.terminal.want_shells = vec![Some("sh".into()), None, Some("bash".into())];

    let saved = app.terminal_session_with_tabs(&[(a, 0), (b, 1)]).unwrap();
    assert_eq!(
        saved.tabs,
        ["/p/second", "/p/first-one", "/p/first-two"].map(PathBuf::from)
    );
    assert_eq!(saved.names, ["second", "one", "two"]);
    assert_eq!(saved.shells, ["", "sh", "bash"]);
    assert_eq!(saved.groups[0].tabs, 1);
    assert_eq!(saved.groups[1].tabs, 2);
    assert_eq!(
        saved.groups[0].editor,
        Some(TerminalEditor {
            pane: 0,
            tab: 3,
            active: true
        })
    );
    assert_eq!(
        saved.groups[1].editor,
        Some(TerminalEditor {
            pane: 0,
            tab: 1,
            active: false
        })
    );
    assert!(!saved.open);
}
#[test]
fn old_docks_merge_preserving_shell_order_and_focus() {
    use inlay_config::{TerminalGroup, TerminalSession};
    let mut app = App::for_test(Editor::default(), inlay_config::Config::default());
    app.config.terminal_enabled = Some(true);
    let old = TerminalSession {
        tabs: ["/tmp", "/", "/tmp"].map(std::path::PathBuf::from).to_vec(),
        names: ["first", "second", "third"].map(String::from).to_vec(),
        outputs: ["alpha", "beta", "gamma"].map(String::from).to_vec(),
        active: 2,
        groups: vec![
            TerminalGroup {
                tabs: 1,
                share: 0.3,
                editor: None,
                other_dock: false,
            },
            TerminalGroup {
                tabs: 2,
                share: 0.7,
                editor: None,
                other_dock: true,
            },
        ],
        ..Default::default()
    };
    app.restore_terminal(&old);
    assert_eq!(app.terminal.want_groups, [0, 0, 0]);
    assert_eq!(app.terminal.want_outputs, old.outputs);
    assert_eq!(app.terminal.want_active, Some(2));
    let saved = app.terminal_session_with_tabs(&[]).unwrap();
    assert_eq!(saved.tabs, old.tabs);
    assert_eq!(saved.names, old.names);
    assert_eq!(saved.active, old.active);
    assert!(saved.groups.is_empty());
}

#[test]
fn interleaved_editor_and_legacy_docks_keep_the_focused_shell() {
    let groups = [0, 1, 0, 0, 2];
    assert_eq!(
        [0, 1, 2, 3, 4].map(|i| restored_focus(&groups, i)),
        [0, 3, 1, 2, 4]
    );
    assert_eq!(restored_focus(&[], 2), 2);
}
