use super::*;

fn index(source: &str) -> Notebook {
    Notebook::parse(format!(r#"{{"nbformat":4,"cells":[{source}]}}"#)).unwrap()
}

#[test]
fn output_status_follows_the_cell_even_when_others_move_or_change() {
    let preview = |source: &str, value: u8, prior: Option<&Notebook>| {
        let text = format!(
            r#"{{"nbformat":4,"cells":[
            {{"cell_type":"markdown","source":"{source}"}},
            {{"cell_type":"code","id":"x","source":"{source}","outputs":[{{"output_type":"stream","text":"{value}"}}]}},
            {{"cell_type":"code","id":"y","source":"1","outputs":[{{"output_type":"stream","text":"1"}}]}},
            {{"cell_type":"code","source":"pass","outputs":[]}}
        ]}}"#
        );
        Notebook::parse_with_history(text, prior.map(|n| n.history.as_ref()), &|| false).unwrap()
    };
    let old = preview("1", 1, None);
    let edited = preview("2", 1, Some(&old));
    let again = preview("3", 1, Some(&edited));
    let states = |doc: &Notebook| {
        doc.render(&View::default())
            .cells
            .iter()
            .filter_map(|cell| cell.outputs)
            .collect::<Vec<_>>()
    };
    use OutputState::{PossiblyStale, Saved};
    assert_eq!(states(&old), [Saved, Saved]);
    assert_eq!(states(&edited), [PossiblyStale, Saved]);
    assert_eq!(states(&again), [PossiblyStale, Saved]);
    assert_eq!(states(&preview("1", 1, Some(&again))), [Saved, Saved]);
    assert_eq!(states(&preview("3", 3, Some(&again))), [Saved, Saved]);
}

#[test]
fn rejects_other_formats_and_malformed_json() {
    for input in [
        "{}",
        r#"{"nbformat":3,"cells":[]}"#,
        r#"{"nbformat":4,"cells":[0]}"#,
        r#"{"nbformat":4,"cells":["#,
    ] {
        assert!(Notebook::parse(input.to_owned()).is_err());
    }
}

#[test]
fn outputs_do_not_turn_into_markup_or_cross_cell_boundaries() {
    let doc = index(
        r##"
        {"cell_type":"markdown","source":"~~~"},
        {"cell_type":"code","source":["print(","42)"],"execution_count":17,
            "outputs":[{"output_type":"execute_result","data":{"text/html":"<aside>hidden</aside>","text/plain":["line\n","one"]}},
            {"output_type":"error","traceback":["\u001b[31mOops\u001b[0m","error"]},
            {"output_type":"display_data","data":{"application/javascript":"hidden()"}}]},
        {"cell_type":"raw","source":"# plain"}
        "##,
    );
    let result = doc.render(&View::default());
    let code: Vec<_> = result
        .parsed
        .blocks
        .iter()
        .filter_map(|block| {
            if let Block::Code { text, .. } = block {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect();
    for text in ["print(42)", "line\none", "Oops\nerror", "# plain"] {
        assert!(code.contains(&text), "{code:?}");
    }
    assert!(!format!("{:?}", result.parsed).contains("hidden"));
    assert_eq!(result.parsed.blocks.len(), result.parsed.ranges.len());
    assert_eq!(result.parsed.blocks.len(), result.parsed.hashes.len());
}

#[test]
fn truncates_at_whole_characters_and_stops_on_the_first_limit() {
    let text = "中".repeat(PAGE_BYTES / 3 + 1);
    let source = format!(
        r#"{{"cell_type":"code","source":"","outputs":[{{"output_type":"stream","text":"{text}"}}]}}"#
    );
    let doc = index(&source);
    let mut view = View::default();
    let shown = doc.render(&view);
    assert!(shown.actions.contains(&Action::More(1)));
    assert!(
        shown
            .parsed
            .blocks
            .iter()
            .any(|b| matches!(b,Block::Code{text,..} if text.len()==PAGE_BYTES-1))
    );
    view.apply(Action::More(1));
    assert!(!doc.render(&view).actions.contains(&Action::More(1)));
    view.apply(Action::Toggle(1));
    let folded = doc.render(&view);
    assert_eq!(folded.parsed.blocks.len(), 2);
    assert!(folded.cells[1].folded);
    assert_eq!(folded.cells[1].kind, Kind::Text);
    assert_eq!(folded.actions[folded.cells[1].toggle], Action::Toggle(1));
    let log = "x\\n".repeat(12_000);
    let doc = index(&source.replace(&text, &log));
    let size = |v: &View| {
        doc.render(v)
            .parsed
            .blocks
            .iter()
            .filter_map(|b| {
                if let Block::Code { text, .. } = b {
                    Some(text.lines().count())
                } else {
                    None
                }
            })
            .sum::<usize>()
    };
    let mut view = View::default();
    assert_eq!(size(&view), 200);
    view.apply(Action::More(1));
    assert_eq!(size(&view), 400);
}

#[test]
fn resources_bind_only_to_their_own_cell() {
    let doc = index(
        r#"
        {"cell_type":"markdown","source":"![x](attachment:a.png)","attachments":{"a.png":{"image/png":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"}}},
        {"cell_type":"markdown","source":"![x](attachment:a.png)\n![x](file:/example.png)\n![x](https://example.com/a.png)\n[run](file:/example)"}
    "#,
    );
    let shown = doc.render(&View::default());
    assert_eq!(shown.images.len(), 1);
    assert!(shown.images.values().next().unwrap().bytes().is_some());
    assert!(!format!("{:?}", shown.parsed).contains("example"));
}

#[test]
fn streamed_escapes_page_without_losing_full_copy_or_markdown_fence_boundaries() {
    let log = "\\ud83d\\ude03\\n".repeat(12_000);
    let doc = index(&format!(
        r#"{{"cell_type":"markdown","source":"intro\n~~~python\nprint(1)\n~~~"}},
        {{"cell_type":"code","source":"a\n","outputs":[{{"output_type":"stream","text":"{log}"}}]}}"#
    ));
    let rendered = doc.render(&View::default());
    assert!(rendered.actions.contains(&Action::More(2)));
    assert_eq!(
        doc.copy_block(doc.parts[0].range.start, "print(1)")
            .unwrap(),
        "print(1)"
    );
    assert_eq!(
        doc.copy_block(doc.parts[1].range.start, "a").unwrap(),
        "a\n"
    );
    assert_eq!(
        doc.copy_block(doc.parts[2].range.start, "first page")
            .unwrap(),
        "😃\n".repeat(12_000)
    );
}

#[test]
fn dense_index_geometry_and_window_rendering_honor_cancellation() {
    let cells = vec![r#"{"cell_type":"code","source":"x"}"#; 10_000];
    let source = format!(r#"{{"nbformat":4,"cells":[{}]}}"#, cells.join(","));
    let calls = std::cell::Cell::new(0);
    let cancel = || {
        calls.set(calls.get() + 1);
        calls.get() == 24
    };
    assert!(Notebook::parse_until(source.clone(), &cancel).is_err());
    let notebook = Notebook::parse(source).unwrap();
    let view = View::default();
    calls.set(0);
    assert!(Geometry::new(&notebook, &view, &cancel).is_none());
    let plan = Geometry::new(&notebook, &view, &|| false).unwrap();
    let loaded = plan.window(&notebook, &view, plan.top(5000));
    assert!(loaded.contains(&5000) && loaded.len() <= 128);
    calls.set(0);
    assert!(notebook.render_range(&view, loaded, &cancel).is_none());
}

#[test]
fn expanded_outputs_do_not_prevent_jumping_to_the_following_cell() {
    let mut cells = vec![r#"{"cell_type":"code","source":"next"}"#.to_string(); 200];
    cells[100] = format!(
        r#"{{"cell_type":"code","source":"{}"}}"#,
        "a".repeat(BATCH_BYTES + 100)
    );
    let notebook = index(&cells.join(","));
    let mut view = View::default();
    view.pages.insert(100, 64);
    let plan = Geometry::new(&notebook, &view, &|| false).unwrap();
    let at = plan.window(&notebook, &view, plan.top(100));
    assert_eq!(at, 100..101);
    let after = plan.window(&notebook, &view, plan.top(101));
    assert!(after.contains(&101) && !after.contains(&100));
    let rendered = notebook.render_range(&view, after, &|| false).unwrap();
    assert!(rendered.actions.contains(&Action::Toggle(101)));
    assert!(!rendered.actions.contains(&Action::Continue));
}

#[test]
fn cell_headers_do_not_participate_in_copy_or_find_and_identical_outputs_use_their_own_style() {
    let book = index(
        r#"{"cell_type":"code","source":"42","execution_count":27,"outputs":[{"output_type":"execute_result","execution_count":27,"data":{"text/plain":"42"}}]}"#,
    );
    let view = View::default();
    let shown = book.render(&view);
    assert_eq!(shown.cells.len(), 2);
    assert_eq!(shown.cells[0].kind, Kind::Code);
    assert_eq!(shown.cells[1].kind, Kind::Text);
    assert!(shown.cells.iter().all(|c| c.count == Some(27)));
    assert_ne!(shown.parsed.hashes[0], shown.parsed.hashes[1]);
    assert_eq!(TextIndex::new(&book, &view).text(), "42\n42\n");
}
