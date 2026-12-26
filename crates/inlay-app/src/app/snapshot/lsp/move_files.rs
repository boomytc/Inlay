//! 真实管道里的文件移动。服务器只有在原路径仍可读时才给出修改。
use super::*;
use crate::app::workspace::batch::BatchAction;
use inlay_editor::Command;

fn with_server(name: &str) -> (App, PathBuf, PathBuf) {
    let (app, dir, key, trace) = server_app(name, false);
    let server=SERVER.replace(r#""definitionProvider":true"#, r#""workspace":{"fileOperations":{"willRename":{"filters":[{"scheme":"file","pattern":{"glob":"**/*.rs","matches":"file"}}]}}},"definitionProvider":true"#)
        .replace(r#"        *'"method":"textDocument/hover"'*)"#,
        r#"        *'"method":"workspace/willRenameFiles"'*)
            [ -f "${trace%/*}/short.rs" ] || { reply null; continue; }
            edit='[{"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":7}},"newText":"renamed"}]'
            reply "{\"changes\":{\"$uri\":$edit,\"${uri%/*}/a.txt\":$edit}}"
            ;;
        *'"method":"textDocument/hover"'*)"#);
    inlay_backend::testing::write_script(&key.program, &server);
    (interactive::attach(app, key), dir, trace)
}

#[test]
fn will_rename_files_proposes_edits_only_after_move_and_supports_undo() {
    let (mut app, dir, trace) = with_server("will-rename-move");
    let old = dir.join("short.rs");
    let dest = dir.join("src");
    let new = dest.join("short.rs");
    app.move_entries(std::slice::from_ref(&old), &dest);
    assert!(old.exists() && !new.exists());
    assert!(app.batch_review().is_none());
    wait_for(&mut app, |app| app.batch_review().is_some());
    assert!(!old.exists() && new.exists());
    let messages = std::fs::read_to_string(&trace).unwrap();
    let request = messages
        .lines()
        .find(|line| line.contains("workspace/willRenameFiles"))
        .unwrap();
    for path in [&old, &new] {
        assert!(request.contains(&inlay_lsp::file_uri(path).unwrap()));
    }
    assert_eq!(app.batch_review().unwrap().rows.len(), 2);
    assert!(!app.editor.documents.iter().any(|d| d.is_dirty()));
    app.press_batch(BatchAction::Apply);
    let edited = app
        .editor
        .documents
        .iter()
        .filter(|d| d.is_dirty())
        .collect::<Vec<_>>();
    assert_eq!(edited.len(), 2);
    assert!(edited.iter().all(|d| {
        d.text()
            .rope()
            .unwrap()
            .to_string()
            .starts_with("fn renamed(")
    }));
    assert!(
        std::fs::read_to_string(&new)
            .unwrap()
            .starts_with("fn main(")
    );
    app.undo_batch();
    assert!(!app.editor.documents.iter().any(|d| d.is_dirty()));
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn will_rename_files_aborts_when_destination_directory_was_replaced() {
    let (mut app, dir, _) = with_server("will-rename-destination");
    let old = dir.join("short.rs");
    let dest = dir.join("src");
    app.move_entries(std::slice::from_ref(&old), &dest);
    std::fs::rename(&dest, dir.join("original")).unwrap();
    std::fs::create_dir(&dest).unwrap();
    wait_for(&mut app, |app| {
        !old.exists() || app.status.message.as_deref() == Some(t!("batch-changed"))
    });
    assert!(old.exists() && !dest.join("short.rs").exists());
    assert!(app.batch_review().is_none());
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn will_rename_files_ignores_unmatched_names_conflicts_and_edited_buffers() {
    let (mut app, dir, trace) = with_server("will-rename-conflict");
    let old = dir.join("short.rs");
    let rename = |app: &mut App, source: &std::path::Path, target: &str| {
        app.start_rename(source);
        app.panels
            .name_input
            .as_mut()
            .unwrap()
            .field
            .set_text(target);
        app.submit_prompt();
    };
    rename(&mut app, &dir.join("a.txt"), "b.txt");
    assert!(dir.join("b.txt").exists());
    assert!(
        !methods(&trace)
            .iter()
            .any(|m| m == "workspace/willRenameFiles")
    );
    rename(&mut app, &dir.join("b.txt"), "a.txt");
    rename(&mut app, &old, "a.txt");
    wait_for(&mut app, |app| {
        app.panels
            .name_input
            .as_ref()
            .is_some_and(|e| e.error.is_some())
    });
    assert!(old.exists() && app.batch_review().is_none());
    app.close_prompt();
    rename(&mut app, &old, "updated.rs");
    app.focus = crate::app::Focus::Editor;
    app.run(Command::Insert("User".into()));
    wait_for(&mut app, |_| dir.join("updated.rs").exists());
    assert!(app.batch_review().is_none());
    assert!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string()
            .contains("User")
    );
    assert_eq!(
        methods(&trace)
            .iter()
            .filter(|m| *m == "workspace/willRenameFiles")
            .count(),
        2
    );
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}
