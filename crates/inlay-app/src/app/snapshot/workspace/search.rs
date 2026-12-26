//! 侧栏全局搜索面板与查找条行筛选的测试：搜索与结果行、单个与全部替换、「只显示匹配的
//! 行」、结果菜单、滚动条，以及悬停与按下的目标一致。

use super::*;
use crate::keymap::Action;

#[test]
fn the_exclude_field_toggles_searching_ignored_files() {
    let dir = search_folder("global-ignored");
    std::fs::write(dir.join(".gitignore"), "dist/\n").unwrap();
    std::fs::create_dir_all(dir.join("dist")).unwrap();
    std::fs::write(dir.join("dist/out.js"), "ignoredneedle\n").unwrap();
    let mut app = app_with(&dir, false);
    paint(&mut app);
    app.set_sidebar_view(SidebarView::Search);
    app.panels.global.details_open = true;
    app.panels.global.query.insert("ignoredneedle");
    app.global_changed(true);
    app.panels.global.engine.wait();
    paint(&mut app);
    assert!(app.no_search_results());

    // 默认不搜索被忽略的文件；点「排除」输入框右端的开关后能搜到，再点一次恢复。
    let toggle = app.panel_parts().ignored_toggle;
    assert!(toggle.w > 0.0);
    let at = (toggle.x + 4.0, toggle.y + 4.0);
    app.on_mouse_move(at.0, at.1);
    assert_eq!(app.pointer.hover, Hover::Panel(PanelButton::Ignored));
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert!(app.panels.global.include_ignored);
    app.panels.global.engine.wait();
    paint(&mut app);
    assert!(!app.no_search_results());

    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert!(!app.panels.global.include_ignored);
    app.panels.global.engine.wait();
    paint(&mut app);
    assert!(app.no_search_results());

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn multiline_large_files_block_partial_replacements() {
    let dir = sample_folder("multiline-large-files");
    let small = dir.join("small.txt");
    std::fs::write(&small, "foo\nbar\n").unwrap();
    let large = dir.join("large.txt");
    let mut bytes = b"foo-bar\n".to_vec();
    bytes.resize(inlay_editor::LARGE_FILE as usize + 1, b'x');
    std::fs::write(&large, &bytes).unwrap();
    let mut app = app_with(&dir, false);
    app.open_global_search(true);
    app.panels.global.regex = true;
    app.panels.global.query.set_text(r"foo\Wbar");
    app.panels.global.replace.set_text("changed");
    app.run_global_search();
    finish_search(&mut app);
    assert_eq!(app.panels.global.engine.total(), 2);
    let reason = app.panels.global.engine.scope_warning().unwrap();
    let summary = app.panel_parts().summary;
    app.on_mouse_move(summary.x + 44.0, summary.y + summary.h / 2.0);
    let (_, tip) = crate::view::tooltip::current_tooltip(&app).unwrap();
    assert!(tip.contains("large.txt") && tip.contains("16 MiB"), "{tip}");
    shoot_if_asked(&mut app, "search-limited");
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(app.focus, Focus::GlobalExclude);
    assert!(app.panels.global.details_open);
    let plan = app.replacement_confirmation();
    assert!(!app.confirmation_current(&plan));
    app.ask_replace_all();
    assert!(app.overlays.alert.is_none());
    assert!(app.status.message.as_deref().unwrap().contains(reason));
    app.status.message = None;
    let row = app
        .panels
        .global
        .rows()
        .iter()
        .position(|r| matches!(r, ResultRow::Match(_, _)))
        .unwrap();
    app.press_row_action(row, RowAction::Replace);
    assert!(app.status.message.as_deref().unwrap().contains(reason));
    app.replace_all_confirmed(plan);
    assert_eq!(std::fs::read_to_string(&small).unwrap(), "foo\nbar\n");
    assert_eq!(std::fs::read(&large).unwrap(), bytes);
    app.panels.global.query.set_text(r"miss\nmissing");
    app.run_global_search();
    finish_search(&mut app);
    assert!(app.no_search_results() && app.panel_parts().summary.h > 0.0);
    app.panels.global.query.set_text(r"foo\Wbar");
    app.panels.global.exclude.set_text("large.txt");
    app.run_global_search();
    finish_search(&mut app);
    assert_eq!(app.panels.global.engine.total(), 1);
    assert!(app.panels.global.engine.scope_warning().is_none());
    app.ask_replace_all();
    super::confirm_direct_replacement(&mut app);
    assert_eq!(std::fs::read_to_string(&small).unwrap(), "changed\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn multiline_large_files_show_paths_in_dialog_and_dock() {
    let dir = sample_folder("multiline-large-tip");
    let mut bytes = b"foo\nbar\n".to_vec();
    bytes.resize(inlay_editor::LARGE_FILE as usize + 1, b'x');
    std::fs::write(dir.join("src/日志.txt"), bytes).unwrap();
    let mut app = app_with(&dir, false);
    app.search_dialog.regex = true;
    app.open_search_dialog_with(Some(r"foo\nbar".to_owned()));
    app.search_dialog_changed(true);
    app.search_dialog.engine.wait();
    app.poll_search_dialog(Instant::now());
    assert_eq!(app.search_dialog.engine.total(), 0);
    for dock in [false, true] {
        if dock {
            app.dock_search_results();
        }
        paint(&mut app);
        let area = app.hits.search_scope.unwrap();
        app.on_mouse_move(area.x + area.w / 2.0, area.y + area.h / 2.0);
        assert!(app.pointer.hover.has_tooltip());
        let (_, tip) = crate::view::tooltip::current_tooltip(&app).unwrap();
        assert!(
            tip.contains("src/日志.txt") && tip.contains("16 MiB"),
            "{tip}"
        );
    }
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(app.focus, Focus::GlobalExclude);
    assert_eq!(app.panels.global.query.text(), r"foo\nbar");
    app.panels.global.engine.wait();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn global_regex_replace_all_uses_the_same_groups_as_the_preview() {
    let dir = search_folder("global-regex-replace");
    let open = dir.join("open.txt");
    let closed = dir.join("closed.txt");
    std::fs::write(&open, "Hello World\n").unwrap();
    std::fs::write(&closed, "Hello World\n").unwrap();
    let mut app = app_with(&dir, false);
    app.open_path(&open);
    app.open_global_search(true);
    app.panels.global.regex = true;
    app.panels.global.query.set_text(r"(Hello)\s+(World)");
    app.panels.global.replace.set_text(r"\2 \1");
    app.run_global_search();
    finish_search(&mut app);
    assert_eq!(app.panels.global.engine.total(), 2);
    let preview = app.panels.global.preview().unwrap();
    assert_eq!(preview.apply("Hello World", 0..11), "World Hello");

    app.ask_replace_all();
    super::confirm_direct_replacement(&mut app);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.name(), "open.txt");
    assert_eq!(doc.text().substring(0, 100), "World Hello\n");
    assert_eq!(std::fs::read_to_string(&closed).unwrap(), "World Hello\n");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn global_search_finds_opens_and_replaces() {
    let dir = search_folder("global");
    let mut app = app_with(&dir, false);
    paint(&mut app);

    // 点击侧栏顶部的「搜索」：侧栏切换为搜索面板，焦点在查找输入框，文件树高度变为 0。
    let (search_tab, _) = app.sidebar_tabs()[1];
    app.on_mouse_move(search_tab.x + 4.0, search_tab.y + 4.0);
    assert_eq!(app.pointer.hover, Hover::ViewTab(SidebarView::Search));
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(app.panels.sidebar.view, SidebarView::Search);
    assert_eq!(app.focus, Focus::GlobalQuery);
    assert_eq!(app.layout.tree.h, 0.0);

    // 输入后延迟一段时间才搜索（`due` 记录触发时间）；回车（这里直接调用）立即搜索。
    app.edit_field(|f| f.insert("config"));
    assert!(app.panels.global.due.is_some());
    app.run_global_search();
    finish_search(&mut app);
    let files: Vec<_> = app
        .panels
        .global
        .engine
        .results
        .iter()
        .map(|f| f.relative.as_str())
        .collect();
    assert_eq!(files, ["Cargo.toml", "src/config.rs", "src/main.rs"]);
    assert_eq!(app.panels.global.engine.total(), 8);
    assert_eq!(app.panels.global.rows().len(), 3 + 8);

    // 点击文件行收起其下的匹配，再次点击展开。
    let file_row = app.result_row_rect(0);
    app.on_mouse_move(file_row.x + 40.0, file_row.y + 10.0);
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(app.panels.global.rows().len(), 3 + 7);
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(app.panels.global.rows().len(), 3 + 8);

    // 点击一处匹配：打开文件并选中该匹配，焦点仍在结果列表。
    let index = app
        .panels
        .global
        .rows()
        .iter()
        .position(|&r| r == ResultRow::Match(1, 1))
        .unwrap();
    let row = app.result_row_rect(index);
    app.on_mouse_move(row.x + 60.0, row.y + 10.0);
    assert_eq!(app.pointer.hover, Hover::Result(index));
    app.on_mouse_down(MouseButton::Left);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.name(), "config.rs");
    let selected = doc
        .text_range(doc.selection.from(), doc.selection.to())
        .unwrap();
    assert_eq!(selected, "config");
    assert_eq!(doc.text().line_of(doc.selection.head), 2);
    assert_eq!(app.focus, Focus::Results);

    // F4 跳到下一处匹配。
    app.next_result(false);
    let doc = app.editor.active().unwrap();
    assert_eq!(
        doc.text_range(doc.selection.from(), doc.selection.to())
            .unwrap(),
        "Config"
    );

    // 从结果中移除 `Cargo.toml`（不改动文件），再全部替换：未打开的文件直接写盘，
    // 已打开的文件在文档中修改。
    let cargo = app.result_row_rect(0);
    paint(&mut app);
    let (_, dismiss) = row_actions(cargo, false);
    app.on_mouse_move(dismiss.x + 4.0, dismiss.y + 4.0);
    assert_eq!(app.pointer.hover, Hover::RowAction(0, RowAction::Dismiss));
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(app.panels.global.engine.results.len(), 2);

    // 弹出确认框后结果发生变化（替换文字已改变）时不替换，等待用户重新确认。
    app.panels.global.replace_open = true;
    app.panels.global.replace.set_text("settings");
    let total = app.panels.global.engine.total();
    let prior = app.replacement_confirmation();
    app.panels.global.replace.set_text("another");
    app.replace_all_confirmed(prior);
    app.panels.global.replace.set_text("settings");
    assert_eq!(app.panels.global.engine.total(), total);
    assert!(
        std::fs::read_to_string(dir.join("src/main.rs"))
            .unwrap()
            .contains("config")
    );

    // 在确认框里选择直接替换。
    app.ask_replace_all();
    super::confirm_direct_replacement(&mut app);

    assert_eq!(
        std::fs::read_to_string(dir.join("src/main.rs")).unwrap(),
        "fn main() {\n    let settings = load_settings();\n    println!(\"{settings:?}\");\n}\n"
    );
    assert!(
        std::fs::read_to_string(dir.join("Cargo.toml"))
            .unwrap()
            .contains("config-demo")
    );
    // `config.rs` 已打开：替换发生在文档中，可以撤销；尚未保存，磁盘上的文件不变。
    let config = app.editor.active().unwrap();
    assert!(config.is_dirty());
    assert!(
        config
            .text()
            .substring(0, config.text().end_pos())
            .contains("load_settings")
    );
    assert!(
        std::fs::read_to_string(dir.join("src/config.rs"))
            .unwrap()
            .contains("load_config")
    );
    // 替换后重新搜索：被移除（因而未被替换）的 `Cargo.toml` 仍有匹配，其余文件已没有匹配。
    let left: Vec<_> = app
        .panels
        .global
        .engine
        .results
        .iter()
        .map(|f| f.relative.as_str())
        .collect();
    assert_eq!(left, ["Cargo.toml"]);

    // 点击「文件」回到文件树，焦点在文件树。
    let (files_tab, _) = app.sidebar_tabs()[0];
    app.on_mouse_move(files_tab.x + 4.0, files_tab.y + 4.0);
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(app.panels.sidebar.view, SidebarView::Files);
    assert_eq!(app.focus, Focus::Tree);
    assert!(app.layout.tree.h > 0.0);

    std::fs::remove_dir_all(&dir).unwrap();
}

/// 部分文件无法写入时，跨文件替换的结果以警告显示在右上角，说明未替换的文件数。
#[test]
fn replace_all_warns_in_the_corner_when_files_cannot_be_written() {
    let dir = search_folder("global-replace-readonly");
    let main = dir.join("src/main.rs");
    let set_readonly = |readonly: bool| {
        let mut permissions = std::fs::metadata(&main).unwrap().permissions();
        permissions.set_readonly(readonly);
        std::fs::set_permissions(&main, permissions).unwrap();
    };
    set_readonly(true);
    let mut app = app_with(&dir, false);
    app.set_sidebar_view(SidebarView::Search);
    app.focus = Focus::GlobalQuery;
    app.edit_field(|f| f.insert("config"));
    app.run_global_search();
    finish_search(&mut app);
    app.panels.global.replace_open = true;
    app.panels.global.replace.set_text("settings");
    app.ask_replace_all();
    super::confirm_direct_replacement(&mut app);

    assert_eq!(app.notices.kind(), Some(crate::app::NoticeKind::Warning));
    assert!(
        app.notices
            .text()
            .is_some_and(|text| text.contains("未替换")),
        "{:?}",
        app.notices.text()
    );
    set_readonly(false);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn global_search_replaces_one_match_and_filters() {
    let dir = search_folder("global-one");
    let mut app = app_with(&dir, false);
    app.open_global_search(true);
    assert!(app.panels.global.replace_open);
    paint(&mut app);

    // 只搜 `src` 目录，并排除 `main.rs`。
    app.panels.global.details_open = true;
    app.panels.global.include.set_text("src");
    app.panels.global.exclude.set_text("main.rs");
    app.panels.global.query.set_text("Config");
    app.panels.global.case_sensitive = true;
    app.run_global_search();
    finish_search(&mut app);
    let files: Vec<_> = app
        .panels
        .global
        .engine
        .results
        .iter()
        .map(|f| f.relative.as_str())
        .collect();
    assert_eq!(files, ["src/config.rs"]);
    assert_eq!(app.panels.global.engine.total(), 3);

    // 悬停在一处匹配上并点击「替换」：只替换该处，写回磁盘，之后重新搜索该文件。
    app.panels.global.replace.set_text("Settings");
    paint(&mut app);
    let row = app.result_row_rect(1);
    let (replace, _) = row_actions(row, true);
    let replace = replace.unwrap();
    app.on_mouse_move(replace.x + 4.0, replace.y + 4.0);
    assert_eq!(app.pointer.hover, Hover::RowAction(1, RowAction::Replace));
    app.on_mouse_down(MouseButton::Left);
    assert_eq!(
        std::fs::read_to_string(dir.join("src/config.rs")).unwrap(),
        "pub struct Settings;\n\npub fn load_config() -> Config {\n    Config\n}\n"
    );
    assert_eq!(app.panels.global.engine.total(), 2);

    // 替换输入框中按 ↩：先选中下一处匹配（不替换），再按一次才替换该处，焦点留在替换输入框。
    app.focus = Focus::GlobalReplace;
    app.panels.global.selected = None;
    app.replace_from_field();
    assert_eq!(app.focus, Focus::GlobalReplace);
    assert!(
        app.panels
            .global
            .selected
            .as_ref()
            .is_some_and(|(_, m)| m.is_some())
    );
    assert_eq!(app.panels.global.engine.total(), 2);
    app.replace_from_field();
    assert_eq!(app.panels.global.engine.total(), 1);
    assert_eq!(app.focus, Focus::GlobalReplace);

    // 查找输入框中按 ↩ / ⇧↩：在结果之间跳转，焦点留在查找输入框；搜索条件已改变但尚未搜索时，
    // 先执行搜索。
    app.focus = Focus::GlobalQuery;
    app.step_from_field(false);
    assert_eq!(app.focus, Focus::GlobalQuery);
    app.panels.global.query.set_text("struct");
    app.step_from_field(false);
    assert_eq!(app.panels.global.engine.query().unwrap().text, "struct");

    // 正则表达式有误：统计行显示原因，不执行搜索。
    app.panels.global.regex = true;
    app.panels.global.query.set_text("(");
    app.run_global_search();
    assert!(
        app.panels
            .global
            .engine
            .error()
            .unwrap()
            .starts_with("正则表达式有误")
    );
    assert!(app.panels.global.rows().is_empty());

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn closing_the_last_tab_drops_a_pending_jump() {
    let dir = sample_folder("pending-jump");
    let mut app = app_with(&dir.join("a.txt"), false);
    let id = app.editor.active().unwrap().id;
    // 大文件中按 ⌘G，一个时间片内没有搜到下一处：记录待跳转，搜到后再跳。
    app.bars.find.pending_jump = Some((id, 0, false));
    app.run_action(Action::CloseTab);
    assert!(app.editor.documents.is_empty());
    // 已没有标签，等待中的跳转作废；否则每帧都会视为仍在搜索，导致持续重绘。
    app.advance_search();
    assert!(app.bars.find.pending_jump.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switching_folders_keeps_the_search_view_and_searches_the_new_folder() {
    let first = search_folder("switch-keep-a");
    let second = search_folder("switch-keep-b");
    let mut app = app_with(&first, false);
    paint(&mut app);
    app.open_global_search(false);
    app.edit_field(|f| f.insert("config"));
    app.run_global_search();
    finish_search(&mut app);

    // 换目录：侧栏还在「搜索」，查的还是「config」，结果是新目录里的。
    app.switch_folder(&second);
    assert_eq!(
        app.editor.root(),
        Some(
            inlay_config::files::canonicalize(&second)
                .unwrap()
                .as_path()
        )
    );
    assert_eq!(app.panels.sidebar.view, SidebarView::Search);
    assert_eq!(app.panels.global.query.text(), "config");
    finish_search(&mut app);
    let root = inlay_config::files::canonicalize(&second).unwrap();
    assert!(!app.panels.global.engine.results.is_empty());
    assert!(
        app.panels
            .global
            .engine
            .results
            .iter()
            .all(|r| r.path.starts_with(&root))
    );
    let _ = std::fs::remove_dir_all(&first);
    let _ = std::fs::remove_dir_all(&second);
}

#[test]
fn deleting_the_query_clears_the_results_at_once() {
    let dir = search_folder("global-clear");
    let mut app = app_with(&dir, false);
    paint(&mut app);
    app.open_global_search(false);
    app.edit_field(|f| f.insert("config"));
    app.run_global_search();
    finish_search(&mut app);
    assert!(!app.panels.global.rows().is_empty());
    assert!(app.panel_parts().summary.h > 0.0);

    // 删空查找内容时，统计行与结果在同一帧清除，不等待搜索延迟结束。
    app.edit_field(|f| {
        f.select_all();
        f.delete(crate::field::Unit::Char, false)
    });
    assert!(app.panels.global.query.text().is_empty());
    assert!(app.panels.global.due.is_none());
    assert!(app.panels.global.rows().is_empty());
    assert_eq!(app.panel_parts().summary.h, 0.0);

    // 查找内容非空时，仍然等待搜索延迟结束后再搜索。
    app.edit_field(|f| f.insert("c"));
    assert!(app.panels.global.due.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn search_results_open_in_the_preview_tab_until_double_clicked() {
    let dir = search_folder("global-preview");
    let mut app = app_with(&dir, false);
    app.config.preview_on_click = Some(true);
    app.panels.sidebar.view = SidebarView::Search;
    app.relayout();
    paint(&mut app);
    app.focus = Focus::GlobalQuery;
    app.edit_field(|f| f.insert("config"));
    app.run_global_search();
    finish_search(&mut app);
    paint(&mut app);
    let press = |app: &mut App, row: ResultRow| {
        let index = app
            .panels
            .global
            .rows()
            .iter()
            .position(|&r| r == row)
            .unwrap();
        let rect = app.result_row_rect(index);
        app.on_mouse_move(rect.x + 60.0, rect.y + 10.0);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_up(MouseButton::Left);
        paint(app);
    };
    let name = |app: &App| app.editor.active().unwrap().name().to_string();
    let tabs = app.editor.documents.len();

    // 单击一处匹配：在预览标签中打开，焦点留在结果列表。
    press(&mut app, ResultRow::Match(1, 0));
    assert_eq!(name(&app), "config.rs");
    assert_eq!(app.preview_index(), app.editor.active);
    assert_eq!(app.focus, Focus::Results);
    let opened = app.editor.documents.len();
    assert!(opened <= tabs + 1);

    // 单击另一个文件中的匹配：复用预览标签，标签数量不变。
    press(&mut app, ResultRow::Match(2, 0));
    assert_eq!(name(&app), "main.rs");
    assert_eq!(app.editor.documents.len(), opened);
    assert_eq!(app.preview_index(), app.editor.active);

    // 双击：成为普通标签，焦点进入编辑区；此后单击其他结果新开预览标签。
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(app.preview_index(), None);
    assert_eq!(app.focus, Focus::Editor);
    press(&mut app, ResultRow::Match(1, 0));
    assert_eq!(app.editor.documents.len(), opened + 1);
    assert_eq!(app.preview_index(), app.editor.active);

    // 未启用预览标签时，单击在普通标签中打开。
    app.config.preview_on_click = Some(false);
    press(&mut app, ResultRow::Match(0, 0));
    assert_eq!(app.preview_index(), None);
    assert_eq!(name(&app), "Cargo.toml");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn refresh_with_same_count_cannot_replace_a_dismissed_match() {
    let dir = sample_folder("replace-confirmation");
    let file = dir.join("test.txt");
    std::fs::write(&file, "keep=needle123\nedit=needle123\n").unwrap();
    let mut app = app_with(&dir, false);
    app.open_global_search(true);
    app.panels.global.query.set_text("needle123");
    app.panels.global.replace.set_text("changed");
    app.run_global_search();
    finish_search(&mut app);
    let idx = app
        .panels
        .global
        .rows()
        .iter()
        .position(|&r| r == ResultRow::Match(0, 0))
        .unwrap();
    app.press_row_action(idx, RowAction::Dismiss);
    let confirmation = app.replacement_confirmation();
    assert_eq!(app.panels.global.engine.total(), 1);
    assert_eq!(app.panels.global.engine.results[0].matches[0].line, 1);
    let external = "keep=needle123\nedit=external\n";
    std::fs::write(&file, external).unwrap();
    app.apply_changes(inlay_editor::Changes {
        paths: vec![file.clone()],
        ..Default::default()
    });
    finish_search(&mut app);
    assert_eq!(app.panels.global.engine.total(), 1);
    assert_eq!(app.panels.global.engine.results[0].matches[0].line, 0);
    app.replace_all_confirmed(confirmation);
    finish_search(&mut app);
    assert_eq!(std::fs::read_to_string(file).unwrap(), external);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn readonly_blocks_row_and_batch_even_for_closed_files() {
    let dir = sample_folder("readonly-global");
    let open = dir.join("open.txt");
    let closed = dir.join("closed.txt");
    for path in [&open, &closed] {
        std::fs::write(path, "needle123\n").unwrap();
    }
    let mut app = app_with(&dir, false);
    app.open_path(&open);
    app.open_global_search(true);
    app.panels.global.query.set_text("needle123");
    app.panels.global.replace.set_text("changed");
    app.run_global_search();
    finish_search(&mut app);
    let plan = app.replacement_confirmation();
    app.run_action(Action::ToggleReadOnlyAll);
    assert!(app.editor.all_locked());
    app.replace_all_confirmed(plan);
    app.run_action(Action::ReplaceAllInFiles);
    app.press_row_action(0, RowAction::Replace);
    finish_search(&mut app);
    assert_eq!(app.panels.global.engine.total(), 2);
    assert_eq!(
        app.editor.active().unwrap().text().substring(0, 100),
        "needle123\n"
    );
    assert_eq!(std::fs::read_to_string(&closed).unwrap(), "needle123\n");
    std::fs::remove_dir_all(dir).unwrap();
}

use crate::app::workspace::batch::BatchAction;

pub(super) fn click_batch(app: &mut App, action: BatchAction) {
    paint(app);
    let r = app
        .hits
        .diff
        .iter()
        .find(|(_, h)| *h == crate::app::DiffTarget::Batch(action))
        .unwrap()
        .0;
    app.pointer.last_click = None;
    click(app, (r.x + r.w / 2., r.y + r.h / 2.));
    paint(app);
}

#[test]
fn batch_list_keeps_one_preview_while_selecting_three_files() {
    let dir = sample_folder("batch-list");
    for name in ["a", "b", "c"] {
        std::fs::write(dir.join(format!("{name}.txt")), format!("needle {name}")).unwrap();
    }
    let mut app = app_with(&dir, false);
    app.open_global_search(true);
    app.panels.global.query.set_text("needle");
    app.panels.global.replace.set_text("replacement");
    app.run_global_search();
    finish_search(&mut app);
    app.run_action(Action::ReviewBatch);
    let id = app.editor.active().unwrap().id;
    for i in 0..3 {
        click_batch(&mut app, BatchAction::Select(i));
        assert_eq!(app.editor.active().unwrap().id, id);
        let r = app.batch_review().unwrap();
        assert_eq!(r.selected, i);
        let name = r.rows[i].name.trim_end_matches(".txt");
        assert_eq!(
            app.editor
                .active()
                .unwrap()
                .diff_view()
                .unwrap()
                .new
                .text
                .to_string(),
            format!("replacement {name}")
        );
        if i == 1 {
            click_batch(&mut app, BatchAction::Toggle(i));
        }
    }
    shoot_if_asked(&mut app, "batch-review-wide");
    app.frame.renderer = Some(offscreen(&app, (690., 570.), SCALE));
    app.relayout();
    assert!(app.run_action(Action::PreviousDiffFile));
    shoot_if_asked(&mut app, "batch-review-compact");
    app.focus = Focus::Editor;
    app.run_action(Action::Find);
    paint(&mut app);
    assert!(app.layout.search.y >= app.batch_panel().unwrap().area.bottom());
    app.close_search();
    let r = app.batch_review().unwrap();
    assert_eq!(r.selected, 1);
    assert!(!r.rows[1].checked);
    click_batch(&mut app, BatchAction::Apply);
    assert!(app.batch_review().is_none());
    assert_eq!(
        app.editor.documents.iter().filter(|d| d.is_dirty()).count(),
        2
    );
    assert!(app.editor.documents.iter().all(|d| d.name() != "b.txt"));
    for name in ["a", "b", "c"] {
        assert_eq!(
            std::fs::read_to_string(dir.join(format!("{name}.txt"))).unwrap(),
            format!("needle {name}")
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_close_resumes_choices_and_cancel_discards_only_preview() {
    let (mut app, path) = batch_fixture("batch-resume");
    click_batch(&mut app, BatchAction::Toggle(1));
    app.close_tab(app.editor.active.unwrap());
    assert!(app.batch_review().is_none());
    app.run_action(Action::ReviewBatch);
    assert!(!app.batch_review().unwrap().rows[1].checked);
    click_batch(&mut app, BatchAction::All);
    click_batch(&mut app, BatchAction::All);
    assert!(app.batch_review().unwrap().rows.iter().all(|r| !r.checked));
    assert!(
        !app.hits
            .diff
            .iter()
            .any(|(_, h)| *h == crate::app::DiffTarget::Batch(BatchAction::Apply))
    );
    click_batch(&mut app, BatchAction::Cancel);
    assert!(app.batch_review().is_none());
    assert!(app.editor.documents.iter().all(|d| !d.is_dirty()));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "a=needle123\r\n");
}

fn batch_fixture(name: &str) -> (App, PathBuf) {
    let dir = sample_folder(name);
    let path = dir.join("closed.txt");
    let open = dir.join("open.txt");
    for file in [&open, &path] {
        std::fs::write(file, "a=needle123\r\n").unwrap();
    }
    let mut app = app_with(&dir, false);
    app.open_path(&open);
    app.open_global_search(true);
    app.panels.global.regex = true;
    app.panels.global.query.set_text(r"needle(\d+)");
    app.panels.global.replace.set_text(r"new$1\nend");
    app.run_global_search();
    finish_search(&mut app);
    app.run_action(Action::ReviewBatch);
    assert!(app.batch_review().is_some());
    (app, path)
}

#[test]
fn batch_preview_and_undo_include_previously_unopened_files() {
    let (mut app, path) = batch_fixture("review-batch");
    click_batch(&mut app, BatchAction::Select(1));
    let view = app.editor.active().unwrap().diff_view().unwrap();
    assert_eq!(view.old.text.to_string(), "a=needle123\r\n");
    assert_eq!(view.new.text.to_string(), "a=new123\r\nend\r\n");
    assert!(view.new.path.is_none());
    click_batch(&mut app, BatchAction::Apply);
    assert_eq!(
        app.editor.documents.iter().filter(|d| d.is_dirty()).count(),
        2
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a=needle123\r\n");
    app.run_action(Action::UndoBatch);
    assert!(!app.editor.documents.iter().any(|d| d.is_dirty()));
}

#[test]
fn batch_respects_checks_and_rejects_late_external_or_editor_changes() {
    let (mut app, path) = batch_fixture("batch-stale");
    std::fs::write(&path, "external").unwrap();
    click_batch(&mut app, BatchAction::Apply);
    assert!(!app.editor.documents.iter().any(|d| d.is_dirty()));
    let (mut app, _) = batch_fixture("batch-checks");
    click_batch(&mut app, BatchAction::Toggle(1));
    assert!(!app.batch_review().unwrap().rows[1].checked);
    click_batch(&mut app, BatchAction::Apply);
    assert_eq!(
        app.editor.documents.iter().filter(|d| d.is_dirty()).count(),
        1
    );
    let (mut app, _) = batch_fixture("batch-undo-stale");
    click_batch(&mut app, BatchAction::Apply);
    app.run(Command::Insert("mine".into()));
    app.undo_batch();
    assert_eq!(
        app.editor.documents.iter().filter(|d| d.is_dirty()).count(),
        2
    );
    assert!(
        app.editor
            .active()
            .unwrap()
            .text()
            .substring(0, 50)
            .contains("mine")
    );
}

/// 单文件超过 10 条命中时默认展示前 5 条与「显示其余 N 处」；点击展开、F4 跨隐藏命中自动
/// 揭示以及跨文件替换均基于完整结果集，且不打乱其他文件的折叠与截断状态。
#[test]
fn large_file_matches_progressively_disclose_while_navigation_and_replace_use_full_set() {
    let dir = sample_folder("search-progressive");
    let big = dir.join("big.txt");
    let small = dir.join("small.txt");
    let big_body: String = (1..=14)
        .map(|i| format!("line {i} needle value\n"))
        .collect();
    let small_body: String = (1..=6).map(|i| format!("small {i} needle ok\n")).collect();
    std::fs::write(&big, &big_body).unwrap();
    std::fs::write(&small, &small_body).unwrap();

    let mut app = app_with(&small, true);
    app.panels.sidebar.view = SidebarView::Search;
    app.panels.global.query.set_text("needle");
    app.run_global_search();
    finish_search(&mut app);

    let big_idx = app
        .panels
        .global
        .engine
        .results
        .iter()
        .position(|r| r.path.ends_with("big.txt"))
        .unwrap();
    let small_idx = app
        .panels
        .global
        .engine
        .results
        .iter()
        .position(|r| r.path.ends_with("small.txt"))
        .unwrap();

    // big.txt (14 条 > 10)：默认仅展示 5 条 + More 行；small.txt (6 条 <= 10)：完整展示 6 条。
    let rows = app.panels.global.rows();
    let big_shown = rows
        .iter()
        .filter(|r| matches!(r, ResultRow::Match(f, _) if *f == big_idx))
        .count();
    let small_shown = rows
        .iter()
        .filter(|r| matches!(r, ResultRow::Match(f, _) if *f == small_idx))
        .count();
    assert_eq!(big_shown, 5);
    assert_eq!(small_shown, 6);
    assert!(rows.contains(&ResultRow::More(big_idx)));
    assert!(!rows.contains(&ResultRow::More(small_idx)));
    assert_eq!(app.panels.global.engine.total(), 20);

    // F4 连续跳到 big.txt 第 6 条（原本被截断隐藏），应自动揭示且准确落到第 6 条。
    let big_path = app.panels.global.engine.results[big_idx].path.clone();
    app.panels.global.selected = Some((big_path, Some(4)));
    app.next_result(false);
    assert_eq!(
        app.panels.global.selected.as_ref().and_then(|(_, m)| *m),
        Some(5)
    );
    assert!(
        !app.panels.global.rows().contains(&ResultRow::More(big_idx)),
        "自动揭示隐藏命中后应展开该文件全部命中"
    );

    // 重新收起并验证点击 More 行展开。
    app.panels.global.expanded_files.clear();
    app.panels.global.rebuild_rows();
    let more_row = app
        .panels
        .global
        .rows()
        .iter()
        .position(|&r| r == ResultRow::More(big_idx))
        .unwrap();
    app.click_result(more_row, false);
    assert_eq!(
        app.panels.global.selected.as_ref().and_then(|(_, m)| *m),
        Some(5)
    );
    assert!(!app.panels.global.rows().contains(&ResultRow::More(big_idx)));

    // 截断状态下执行整文件替换，必须替换完整 14 处而非仅替换可见 5 处。
    app.panels.global.expanded_files.clear();
    app.panels.global.rebuild_rows();
    app.panels.global.replace.set_text("FOUND");
    let big_file_row = app
        .panels
        .global
        .rows()
        .iter()
        .position(|&r| r == ResultRow::File(big_idx))
        .unwrap();
    app.press_row_action(big_file_row, RowAction::Replace);
    super::confirm_direct_replacement(&mut app);
    let big_doc = app
        .editor
        .documents
        .iter()
        .find(|d| d.path.as_ref().is_some_and(|p| p.ends_with("big.txt")))
        .expect("big.txt 已在预览标签中打开");
    let body = big_doc.text().substring(0, big_doc.text().end_pos());
    assert_eq!(body.matches("FOUND").count(), 14);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn moved_references_review_updates_moved_source_and_unopened_inbound_links() {
    let dir = sample_folder("moved-reference-preview");
    let old = dir.join("guide.md");
    let moved = dir.join("docs");
    let readme = dir.join("README.md");
    std::fs::create_dir_all(&moved).unwrap();
    std::fs::write(dir.join("icon.png"), "png").unwrap();
    std::fs::write(&old, "# Guide\n![icon](icon.png)\n").unwrap();
    let original = "[guide](guide.md#Guide) [extra][ref]\n\n[ref]: guide.md?view=1#Guide\n\n`[code](guide.md)`";
    std::fs::write(&readme, original).unwrap();
    let mut app = app_with(&dir, false);
    app.open_path(&old);
    app.run(Command::Insert("开头\n".into()));
    app.move_entries(&[old], &moved);
    shoot_if_asked(&mut app, "moved-references");
    assert_eq!(app.batch_review().unwrap().rows.len(), 2);
    click_batch(&mut app, BatchAction::Apply);
    let current = |app: &App, p: &std::path::Path| {
        app.editor
            .documents
            .iter()
            .find(|doc| doc.path.as_deref() == Some(p))
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string()
    };
    assert_eq!(
        current(&app, &moved.join("guide.md")),
        "开头\n# Guide\n![icon](../icon.png)\n"
    );
    assert_eq!(
        current(&app, &readme),
        "[guide](docs/guide.md#Guide) [extra][ref]\n\n[ref]: docs/guide.md?view=1#Guide\n\n`[code](guide.md)`"
    );
    assert_eq!(std::fs::read_to_string(&readme).unwrap(), original);
    app.run_action(Action::UndoBatch);
    assert_eq!(current(&app, &readme), original);
    assert_eq!(
        current(&app, &moved.join("guide.md")),
        "开头\n# Guide\n![icon](icon.png)\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn moved_references_include_explicit_asset_imports() {
    let dir = sample_folder("moved-reference-asset");
    let asset = dir.join("theme.css");
    let dest = dir.join("src");
    std::fs::write(&asset, "body {}").unwrap();
    std::fs::write(dir.join("main.ts"), "import './theme.css';\n").unwrap();
    let mut app = app_with(&dir, false);
    app.move_entries(&[asset], &dest);
    assert_eq!(app.batch_review().unwrap().rows.len(), 1);
    let diff = app.editor.active().unwrap().diff_view().unwrap();
    assert_eq!(diff.new.text, "import './src/theme.css';\n");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn moved_references_rename_previews_relative_script_imports_and_rejects_late_disk_edits() {
    let dir = sample_folder("moved-reference-script");
    let file = dir.join("lib.ts");
    let script = dir.join("consumer.ts");
    std::fs::write(&file, "export const x=0;").unwrap();
    std::fs::write(
        &script,
        "import {x} from './lib';\n/*\nimport {y} from './lib';\n*/\nconst n='./lib';\n",
    )
    .unwrap();
    let mut app = app_with(&dir, false);
    app.start_rename(&file);
    app.panels
        .name_input
        .as_mut()
        .unwrap()
        .field
        .set_text("renamed.ts");
    app.submit_prompt();
    assert!(dir.join("renamed.ts").exists());
    assert_eq!(app.batch_review().unwrap().rows.len(), 1);
    let diff = app.editor.active().unwrap().diff_view().unwrap();
    assert_eq!(
        diff.new.text,
        "import {x} from './renamed';\n/*\nimport {y} from './lib';\n*/\nconst n='./lib';\n"
    );
    std::fs::write(&script, "external").unwrap();
    click_batch(&mut app, BatchAction::Apply);
    assert!(!app.editor.documents.iter().any(|d| d.is_dirty()));
    assert_eq!(std::fs::read_to_string(&script).unwrap(), "external");
    let _ = std::fs::remove_dir_all(dir);
}
