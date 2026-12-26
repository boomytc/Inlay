//! 定义应答在目标已打开、待加载及尚未打开时的导航测试。

use inlay_config::Config;
use inlay_editor::Editor;
use inlay_lsp::{Location, Position, PositionEncoding, Range, Response};

use super::*;

fn definition(app: &mut App, path: &Path, range: Range) {
    let uri = inlay_lsp::file_uri(path).unwrap();
    app.lsp_navigation_result(
        Goal::Definition,
        "main".into(),
        PositionEncoding::Utf16,
        Ok(Response::Definition(vec![Location {
            uri,
            range,
            selection: range,
            origin: None,
        }])),
    );
}

fn span(line: usize, start: usize, end: usize) -> Range {
    Range {
        start: Position {
            line,
            character: start,
        },
        end: Position {
            line,
            character: end,
        },
    }
}

#[test]
fn lsp_definition_loads_a_pending_target() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.rs");
    let target = dir.path().join("target.rs");
    std::fs::write(&source, "fn caller() { main(); }").unwrap();
    std::fs::write(&target, "\n".repeat(846) + "/*😀*/ fn main() {}\n").unwrap();
    let mut app = App::for_test(Editor::default(), Config::default());
    app.open_path(&source);
    let index = app.editor.open_pending(&target);
    let doc = &app.editor.documents[index];
    assert!(doc.is_pending());
    let path = doc.path.clone().unwrap();
    let id = doc.id;

    definition(&mut app, &path, span(846, 10, 14));

    let doc = app.editor.active().unwrap();
    assert_eq!(doc.id, id);
    assert!(!doc.is_pending());
    let selection = doc.selection;
    assert_eq!(doc.text().pos_to_line_col(selection.from()), (846, 9));
    assert_eq!(
        doc.text_range(selection.from(), selection.to()).unwrap(),
        "main"
    );
}

#[test]
fn lsp_definition_checks_the_target_line_after_opening_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("target.rs");
    std::fs::write(&file, "fn main() {}").unwrap();
    let path = inlay_config::files::canonicalize(&file).unwrap();
    let mut app = App::for_test(Editor::default(), Config::default());

    definition(&mut app, &path, span(846, 0, 4));

    let doc = app.editor.active().unwrap();
    assert_eq!(doc.path.as_deref(), Some(path.as_path()));
    assert_eq!(doc.selection.head, 0);
}

#[test]
fn late_navigation_preview_respects_new_edits_and_picker() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.rs");
    std::fs::write(&source, "fn caller() { main(); }").unwrap();
    for edit in [true, false] {
        let mut app = App::for_test(Editor::default(), Config::default());
        app.open_path(&source);
        let (sender, receiver) = mpsc::channel();
        app.lsp.previews = Some(PlacePreviews {
            _alive: Arc::new(()),
            receiver,
            kind: PlacesKind::PeekDefinition,
            name: "main".into(),
            origin: app.navigation_here(),
        });
        if edit {
            let head = app.editor.active().unwrap().selection.head;
            app.run(inlay_editor::Command::Insert(" ".into()));
            app.select(head, head);
        } else {
            app.open_picker();
        }
        let _ = sender.send(Vec::new());
        app.poll_lsp_places();
        assert!(app.overlays.picker.places.is_none());
        assert_eq!(app.overlays.picker.open, !edit);
    }
}

#[test]
fn navigation_previews_read_each_target_once_without_reordering_results() {
    let place = |file: &str, line| Place {
        path: file.into(),
        relative: file.into(),
        line,
        col: None,
        protocol_range: Some((PositionEncoding::Utf16, span(line, 0, 1))),
        preview: String::new(),
        marks: Vec::new(),
    };
    let items = vec![place("b", 1), place("a", 0), place("b", 0)];
    let mut reads = 0;
    let results = read_previews(items, |path| {
        reads += 1;
        Some(Rope::from_str(if path == Path::new("a") {
            "a"
        } else {
            "b\nc"
        }))
    });
    assert_eq!(reads, 2);
    assert_eq!(
        results
            .iter()
            .map(|p| p.preview.as_str())
            .collect::<Vec<_>>(),
        ["c", "a", "b"]
    );
}
