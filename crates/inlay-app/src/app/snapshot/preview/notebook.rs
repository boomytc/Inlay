//! 笔记本按文本打开，同一个缓冲区派生只读预览。
use super::*;
use crate::app::preview::markdown::{ImageSlot, laid};
use inlay_editor::{Command, PreviewKind};
use inlay_preview::notebook::CONTROL;

const SAMPLE: &str = r##"{
  "nbformat":4, "nbformat_minor":4,
  "metadata":{"language_info":{"name":"python"}},
  "cells":[
    {"cell_type":"markdown","source":["# 季度报告\n","公式 $x^2$"]},
    {"cell_type":"code","execution_count":1,"source":"print(9)","outputs":[
        {"output_type":"stream","text":["saved: 9\n"]},
        {"output_type":"display_data","data":{"image/png":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"}}
    ]}
  ]
}"##;

fn open_sample(name: &str, text: &str) -> (App, PathBuf) {
    let dir = sample_folder(name);
    let file = dir.join("example.ipynb");
    std::fs::write(&file, text).unwrap();
    let mut app = app_with(&file, false);
    settle(&mut app);
    (app, dir)
}

#[test]
fn notebook_reading_uses_one_edit_history_and_the_current_buffer() {
    use inlay_preview::notebook::OutputState;
    let state = |app: &App| {
        app.preview
            .markdown
            .cells()
            .unwrap()
            .iter()
            .find_map(|c| c.outputs)
    };
    let (mut app, dir) = open_sample("nb-source", SAMPLE);
    assert_eq!(app.preview_label(), "只读预览");
    assert!(!app.can_replace());
    assert_eq!(state(&app), Some(OutputState::Saved));
    let doc = app.editor.active().unwrap();
    let id = doc.id;
    assert_eq!(doc.highlighter.language().id, "json");
    assert_eq!(doc.preview_kind(), Some(PreviewKind::Notebook));
    assert_eq!(doc.preview_mode(), PreviewMode::Preview);
    assert!(doc.readonly && !doc.edits_text() && doc.text_editable());
    assert_eq!(
        app.preview_modes(),
        [PreviewMode::Source, PreviewMode::Preview]
    );
    assert!(app.external_notebook().is_some());
    let shown = laid::full_text(&app).unwrap();
    for s in ["季度报告", "print(9)", "saved: 9"] {
        assert!(shown.contains(s), "{shown}");
    }
    assert!(app.markdown_find_doc().is_some());
    assert!(
        app.preview
            .markdown
            .images
            .values()
            .any(|s| matches!(s,ImageSlot::Ready{pixels,..} if !pixels.is_empty()))
    );
    app.choose_preview_mode(PreviewMode::Source);
    assert_eq!(
        app.state.preview_modes.get("notebook").map(String::as_str),
        Some("source")
    );
    let n = SAMPLE[..SAMPLE.find("print(9)").unwrap()].chars().count();
    app.select(n, n + "print(9)".len());
    app.run(Command::Insert("print(100)".into()));
    let selection = app.editor.active().unwrap().selection;
    app.choose_preview_mode(PreviewMode::Preview);
    settle(&mut app);
    assert!(laid::full_text(&app).unwrap().contains("print(100)"));
    assert!(laid::full_text(&app).unwrap().contains("saved: 9"));
    assert_eq!(state(&app), Some(OutputState::PossiblyStale));
    shoot_if_asked(&mut app, "notebook-output-stale");
    assert_eq!(app.editor.active().unwrap().id, id);
    assert!(app.editor.active().unwrap().is_dirty());
    app.reveal_notebook_json();
    assert_eq!(app.editor.active().unwrap().selection, selection);
    app.run(Command::Undo);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        SAMPLE
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("example.ipynb")).unwrap(),
        SAMPLE
    );
    assert_eq!(
        app.state.preview_modes.get("notebook").map(String::as_str),
        Some("preview")
    );
    app.choose_preview_mode(PreviewMode::Preview);
    settle(&mut app);
    assert_eq!(state(&app), Some(OutputState::Saved));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_invalid_input_falls_back_without_setting_a_preference() {
    let (mut app, dir) = open_sample("nb-bad", "{");
    assert!(app.active_shows_text());
    assert!(!app.state.preview_modes.contains_key("notebook"));
    let other = dir.join("ok.IPYNB");
    std::fs::write(&other, SAMPLE).unwrap();
    app.open_path(&other);
    settle(&mut app);
    assert!(app.notebook_preview());
    app.go_to(3, 2, 5);
    assert!(app.active_shows_text());
    assert!(!app.state.preview_modes.contains_key("notebook"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_untrusted_markdown_never_runs_or_resolves_files() {
    let sample = r#"{"nbformat":4,"cells":[{"cell_type":"markdown","source":"![disk](external.png) ![net](https://example.invalid/pixel.png)\n\n[file](file:/a)\n\n~~~bash\necho ok\n~~~\n\n- [ ] task"}]}"#;
    let (mut app, dir) = open_sample("nb-trust", sample);
    app.config.terminal_enabled = Some(true);
    app.config.markdown_remote_images = Some(true);
    settle(&mut app);
    assert!(app.preview.markdown.images.is_empty() && app.preview.markdown.urls.is_empty());
    assert!(
        app.hits
            .markdown_links
            .iter()
            .all(|(_, url, _)| url.starts_with(CONTROL))
    );
    app.hits
        .markdown_links
        .push((Rect::default(), laid::RUN.to_owned(), None));
    let attempted = app.hits.markdown_links.len() - 1;
    assert!(!app.markdown_link_is_control(attempted));
    app.open_markdown_link(attempted);
    assert!(!app.editor.active().unwrap().is_dirty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_control_changes_only_the_selected_output() {
    let (mut app, dir) = open_sample("nb-fold", SAMPLE);
    let toggle = |a: &mut App| {
        let i = a
            .hits
            .markdown_links
            .iter()
            .position(|(_, url, _)| *url == format!("{CONTROL}2"))
            .unwrap();
        a.open_markdown_link(i);
        settle(a);
    };
    toggle(&mut app);
    let text = laid::full_text(&app).unwrap();
    assert!(!text.contains("saved: 9") && text.contains("print(9)"));
    toggle(&mut app);
    assert!(laid::full_text(&app).unwrap().contains("saved: 9"));
    assert!(!app.editor.active().unwrap().is_dirty());
    app.open_path(&dir.join("a.txt"));
    settle(&mut app);
    let md = &app.preview.markdown;
    assert!(md.images.is_empty() && md.parsed.is_none() && md.layout.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn notebook_remote_uses_the_same_snapshot_without_external_open() {
    use crate::app::snapshot::remote::{loopback, remote_test};
    use std::os::unix::ffi::OsStrExt;
    let _guard = remote_test();
    let dir = sample_folder("remote-notebook");
    std::fs::write(dir.join("demo.ipynb"), SAMPLE).unwrap();
    let target = loopback("app-remote-notebook");
    let root = inlay_backend::virtual_path(&target, dir.as_os_str().as_bytes());
    let mut app = blank_app(true);
    app.config.remote_enabled = Some(true);
    app.open_folder(&root);
    app.open_path(&root.join("demo.ipynb"));
    settle(&mut app);
    assert!(app.notebook_preview());
    assert!(laid::full_text(&app).unwrap().contains("print(9)"));
    assert!(app.external_notebook().is_none());
    inlay_backend::remote::disconnect(&target);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_large_inputs_use_the_large_text_path_and_backups_restore_in_place() {
    let (mut app, dir) = open_sample("nb-backup", SAMPLE);
    let doc = app.editor.active_mut().unwrap();
    let original = doc.id;
    let selected = doc.selection;
    let replacement = SAMPLE.replace("print(9)", "print(44)");
    assert!(
        doc.restore_unsaved(&replacement, None, selected, false)
            .is_some()
    );
    assert_eq!(doc.id, original);
    assert!(doc.shows_text() && doc.is_dirty());
    assert_eq!(doc.text().rope().unwrap().to_string(), replacement);
    let giant = dir.join("large.ipynb");
    let mut data = SAMPLE.to_owned();
    data.push_str(&" ".repeat(inlay_editor::LARGE_FILE as usize));
    std::fs::write(&giant, data).unwrap();
    app.open_path(&giant);
    settle(&mut app);
    let doc = app.editor.active().unwrap();
    assert!(doc.is_large() && doc.shows_text() && !doc.can_preview());
    assert!(!app.state.preview_modes.contains_key("notebook"));
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_nonvisible_images_and_code_are_materialized_on_demand() {
    let cells=(0..130).map(|i|format!(r#"{{"cell_type":"code","source":"print({i})","outputs":[{{"output_type":"display_data","data":{{"image/png":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"}}}}]}}"#)).collect::<Vec<_>>();
    let json = format!(r#"{{"nbformat":4,"cells":[{}]}}"#, cells.join(","));
    let (mut app, dir) = open_sample("nb-many", &json);
    let md = &app.preview.markdown;
    let laid = md.layout.as_ref().unwrap();
    let first = laid.text(0, laid.chars());
    assert!(first.contains("print(0)"));
    assert!(!first.contains("print(129)"));
    assert!(md.notebook_text().is_none());
    assert!(md.images.len() < 130);
    assert!(
        md.images
            .values()
            .filter(|entry| matches!(entry,ImageSlot::Ready{pixels,..} if !pixels.is_empty()))
            .count()
            < 12
    );
    let bottom = md.max_scroll();
    let search = app.markdown_find_doc().unwrap().id;
    let shown = laid::full_text(&app).unwrap();
    assert!(shown.contains("print(129)"));
    app.preview.markdown.scroll_to(bottom);
    settle(&mut app);
    let laid = app.preview.markdown.layout.as_ref().unwrap();
    assert!(
        laid.blocks
            .iter()
            .any(|b| !b.block.is_shed() && b.block.text.contains("print(129)"))
    );
    assert!(!laid.text(0, laid.chars()).contains("print(0)"));
    assert_eq!(app.markdown_find_doc().unwrap().id, search);
    assert_eq!(laid::full_text(&app).unwrap(), shown);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_repeated_closing_drops_derived_views() {
    let (mut app, dir) = open_sample("nb-reload", SAMPLE);
    for _ in 0..100 {
        let idx = app.editor.active.unwrap();
        app.editor.close(idx);
        app.advance_previews();
        assert!(
            app.link
                .shared
                .modules
                .diagnostics("test")
                .iter()
                .all(|d| d.id != inlay_modules::Builtin::Notebook.spec().id)
        );
        assert!(app.preview.markdown.parsed.is_none());
        assert!(app.preview.markdown.images.is_empty());
        app.open_path(&dir.join("example.ipynb"));
        app.wait_for_markdown();
        assert!(app.preview.markdown.parsed.is_some());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_windows_share_one_pixel_budget_and_return_it_on_close() {
    use crate::inlay::Inlay;
    use std::sync::atomic::Ordering;

    let dir = sample_folder("nb-budget");
    let mut inlay = Inlay::new(None, None);
    let mut owners = Vec::new();
    let mut total = 0;
    for number in 0..3 {
        let window = inlay.add_detached(blank_app(false));
        let app = inlay.app(window);
        let path = dir.join(format!("demo-{number}.ipynb"));
        std::fs::write(&path, SAMPLE).unwrap();
        app.open_path(&path);
        app.wait_for_markdown();
        let asset = app.preview.markdown.images.keys().next().unwrap().clone();
        let requested = (2048, 2048);
        app.request_markdown_pixels(&asset, requested);
        let actual = app.preview.markdown.notebook_raster_size(&asset, requested);
        let counter = app.link.shared.notebook_pixels.get().unwrap();
        let claimed = u64::from(actual.0) * u64::from(actual.1) * 4;
        assert!(claimed > 0);
        total += claimed;
        assert!(total <= 32 << 20);
        assert_eq!(counter.load(Ordering::Relaxed), total);
        app.wait_for_markdown();
        let ImageSlot::Ready { pixels, .. } = &app.preview.markdown.images[&asset] else {
            panic!("内嵌图片应可绘制");
        };
        assert_eq!(pixels.len(), 1);
        assert_eq!(pixels[0].rgba.len() as u64, claimed);
        // 正文复用同一张图，不和放大查看反复争用缓存。
        assert_eq!(
            actual,
            app.preview.markdown.notebook_raster_size(&asset, (16, 16))
        );
        owners.push((window, claimed));
    }
    let counter = inlay
        .app(owners[0].0)
        .link
        .shared
        .notebook_pixels
        .get()
        .unwrap()
        .clone();
    let first = inlay.app(owners[0].0);
    first.release_markdown_images(&[], &[]);
    total -= owners[0].1;
    assert_eq!(counter.load(Ordering::Relaxed), total);
    let second = inlay.app(owners[1].0);
    second.set_preview_mode(PreviewMode::Source);
    second.advance_markdown();
    assert_eq!(counter.load(Ordering::Relaxed), owners[2].1);
    drop(inlay);
    assert_eq!(counter.load(Ordering::Relaxed), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_copy_uses_the_index_for_code_beyond_the_first_page() {
    let lines = "print(123)\\n".repeat(204);
    let book = format!(
        r#"{{"nbformat":4,"cells":[{{"cell_type":"code","source":["{lines}","print(\"end\")\n"]}}]}}"#
    );
    let (mut app, dir) = open_sample("nb-copy", &book);
    assert!(!laid::full_text(&app).unwrap().contains("end"));
    let block = app.hits.markdown_codes[0];
    app.on_mouse_move(block.x + 8., block.y + 8.);
    paint(&mut app);
    let (rect, ..) = app
        .hits
        .markdown_links
        .iter()
        .find(|(_, url, _)| url == laid::COPY)
        .unwrap();
    let point = (rect.x + rect.w / 2., rect.y + rect.h / 2.);
    click(&mut app, point);
    assert_eq!(
        app.clipboard_text(),
        Some(format!("{}print(\"end\")\n", "print(123)\n".repeat(204)))
    );
    assert!(!app.editor.active().unwrap().is_dirty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_rich_outputs_use_their_text_fallback_in_the_reading_view() {
    let text = r##"{
      "nbformat":4, "nbformat_minor":4,
      "metadata":{"language_info":{"name":"python"}},
      "cells":[
        {"cell_type":"markdown","metadata":{},"source":"# 每周阅读时长\n\n按天汇总阅读记录，计算本周的日均阅读时长 $\\bar{x}$。"},
        {"cell_type":"code","metadata":{},"execution_count":1,
          "source":["minutes = [25, 30, 45, 20, 55, 35, 42]\n","sum(minutes) / len(minutes)"],
          "outputs":[{"output_type":"execute_result","execution_count":1,"metadata":{},
            "data":{"text/plain":"36.0","text/html":"<b>unsafe</b>","application/javascript":"alert(1)"}}]},
        {"cell_type":"code","metadata":{},"execution_count":2,"source":"max(minutes)",
          "outputs":[{"output_type":"execute_result","execution_count":2,"metadata":{},"data":{"text/plain":"55"}}]},
        {"cell_type":"raw","metadata":{},"source":"统计单位为分钟。"}
      ]
    }"##;
    let (mut app, dir) = open_sample("reading", text);
    let shown = laid::full_text(&app).unwrap();
    for part in ["36.0", "55", "统计单位为分钟。"] {
        assert!(shown.contains(part), "{part}");
    }
    assert!(!shown.contains("unsafe") && !shown.contains("alert(1)"));
    let cells = app.preview.markdown.cells().unwrap();
    assert_eq!(cells.len(), 6);
    assert_eq!(cells[1].count, Some(1));
    assert_eq!(cells[2].count, Some(1));
    assert_eq!(cells[3].count, Some(2));
    assert_eq!(cells[4].count, Some(2));
    assert!(!shown.contains("In [") && !shown.contains("Out [") && !shown.contains("Markdown"));
    assert!(!app.preview.markdown.layout.as_ref().unwrap().key.numbers);
    shoot_if_asked(&mut app, "notebook");
    app.set_theme(winit::window::Theme::Dark);
    settle(&mut app);
    shoot_if_asked(&mut app, "notebook-dark");
    app.set_theme(winit::window::Theme::Light);
    app.choose_preview_mode(PreviewMode::Source);
    settle(&mut app);
    assert!(app.active_shows_text());
    shoot_if_asked(&mut app, "notebook-json");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_dense_windows_keep_folding_search_and_global_copy() {
    let cells = (0..10_000)
        .map(|i| {
            format!(
                r#"{{"cell_type":"code","source":"print({i})","execution_count":{i},"outputs":[]}}"#
            )
        })
        .collect::<Vec<_>>();
    let json = format!(r#"{{"nbformat":4,"cells":[{}]}}"#, cells.join(","));
    let (mut app, dir) = open_sample("nb-dense", &json);
    let bounds = |a: &App| {
        let md = &a.preview.markdown;
        let parsed = md.parsed.as_ref().unwrap();
        let laid = md.layout.as_ref().unwrap();
        assert!(parsed.blocks.len() <= 256);
        assert_eq!(parsed.blocks.len(), laid.blocks.len());
        assert!(laid.tops.windows(2).all(|w| w[1] >= w[0]));
        assert!(laid.starts.windows(2).all(|w| w[1] >= w[0]));
        assert!(
            laid.blocks
                .iter()
                .zip(&laid.tops)
                .any(|(b, y)| *y <= md.scroll() + md.area.h
                    && *y + b.block.height >= md.scroll() - laid.pad
                    && !b.block.is_shed())
        );
    };
    bounds(&app);
    assert!(app.preview.markdown.notebook_text().is_none());
    let i = app
        .hits
        .markdown_links
        .iter()
        .position(|(_, url, _)| *url == format!("{CONTROL}0"))
        .unwrap();
    app.open_markdown_link(i);
    settle(&mut app);
    let end = app.preview.markdown.max_scroll();
    for y in [end * 0.51, end, 0.0] {
        app.preview.markdown.scroll_to(y);
        settle(&mut app);
        bounds(&app);
    }
    assert!(app.preview.markdown.notebook_text().is_none());
    let global = app
        .markdown_find_doc()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string();
    assert!(!global.contains("print(0)"));
    let target = "print(8357)";
    let from = global[..global.find(target).unwrap()].chars().count();
    app.select_in_markdown(from, from + target.len());
    settle(&mut app);
    bounds(&app);
    assert_eq!(app.markdown_selected_text().as_deref(), Some(target));
    let md = &app.preview.markdown;
    let laid = md.layout.as_ref().unwrap();
    assert!(
        laid.blocks
            .iter()
            .zip(&laid.tops)
            .any(|(b, y)| b.block.text.contains(target)
                && !b.block.is_shed()
                && *y >= md.scroll() - laid.pad
                && *y < md.scroll() + md.area.h)
    );
    app.markdown_select_all();
    assert_eq!(app.markdown_selected_text().unwrap(), global);
    app.new_file();
    app.advance_previews();
    assert!(app.preview.markdown.notebook_text().is_none());
    assert!(app.preview.markdown.find_doc.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notebook_gutter_clicks_fold_only_one_cell_and_never_cover_code() {
    let (mut app, dir) = open_sample("nb-compact", SAMPLE);
    app.set_sidebar(false);
    app.frame.renderer = Some(offscreen(&app, (392., 710.), SCALE));
    app.relayout();
    settle(&mut app);
    let control = |app: &App, index: usize| {
        let target = format!("{CONTROL}{index}");
        app.hits
            .markdown_links
            .iter()
            .find(|(_, url, _)| *url == target)
            .unwrap()
            .0
    };
    let gutter = control(&app, 1);
    let code = app.hits.markdown_codes[0];
    let area = app.preview.markdown.area;
    assert!(gutter.x >= area.x && gutter.right() <= code.x && code.right() <= area.right());
    let hit = |app: &mut App| {
        let r = control(app, 1);
        let point = (r.x + r.w / 2., r.y + r.h / 2.);
        app.on_mouse_move(point.0, point.1);
        paint(app);
        click(app, point);
        settle(app);
    };
    hit(&mut app);
    let collapsed = laid::full_text(&app).unwrap();
    assert!(!collapsed.contains("print(9)") && collapsed.contains("saved: 9"));
    assert!(app.preview.markdown.cells().unwrap()[1].folded);
    shoot_if_asked(&mut app, "notebook-folded");
    hit(&mut app);
    assert!(laid::full_text(&app).unwrap().contains("print(9)"));
    assert!(!app.editor.active().unwrap().is_dirty());
    std::fs::remove_dir_all(dir).unwrap();
}
