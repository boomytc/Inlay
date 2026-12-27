//! 分栏预览的位置、鼠标交互与设置写回。

use inlay_config::SplitPosition;
use winit::keyboard::{Key, NamedKey};

use super::*;
use crate::app::input::context_menu::MenuCommand;
use crate::app::input::keyboard::EditorKey;
use crate::layout::SettingControl;

/// 宽窗带短标签、窄窗仅显示图标时，左右面板的切换控件和内容区各自对齐。
#[test]
fn workspace_rows_align_across_preview_widths() {
    let (mut app, dir) = readme("workspace-grid", false, PreviewMode::Source);
    for width in [1280.0, 720.0] {
        app.frame.renderer = Some(offscreen(&app, (width, 640.0), SCALE));
        paint(&mut app);
        let layout = &app.layout;
        let sidebar = app.sidebar_tabs()[0].0;
        let preview = crate::layout::preview_segments(layout.preview)[0];
        assert_eq!(app.preview.preview_labels, width > 720.0);
        assert_eq!((sidebar.y, sidebar.h), (preview.y, preview.h));
        assert_eq!(layout.preview.h, app.hits.tabs[0].tab.h);
        assert_eq!(layout.sidebar_header.y, layout.breadcrumb.y);
        assert_eq!(layout.tree.y, layout.editor.y);
        assert!(layout.tabs.right() <= layout.preview.x);
        if !app.preview.preview_labels {
            assert_eq!(sidebar.w, preview.w);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn markdown_settings_save_split_preview_position_and_relayout_immediately() {
    let (mut app, dir) = readme("md-split-position-setting", false, PreviewMode::Split);
    let config_path = dir.join("settings.json");
    app.store.config_path = Some(config_path.clone());
    app.open_settings();
    app.settings_show_page(SettingsPage::Markdown);
    paint(&mut app);

    let setting = Setting::SplitPreviewPosition;
    assert_eq!(setting.control(), SettingControl::Choice);
    let commands = SplitPosition::ALL.map(MenuCommand::SplitPreviewPosition);
    use SplitPosition::*;
    for position in [Left, Bottom, Top, Right] {
        app.settings_open_menu(setting);
        assert_eq!(menu_commands(&app), commands.map(|c| (c, true)));
        let selected = MenuCommand::SplitPreviewPosition(position);
        app.run_menu_command(selected);
        for command in commands {
            assert_eq!(app.menu_checked(command), command == selected);
        }
        assert_eq!(app.config.split_preview_position, Some(position));
        let (saved, problems) = Config::load_from(&config_path);
        assert!(problems.is_empty());
        assert_eq!(saved.split_preview_position, Some(position));
        let (source, preview) = (app.layout.editor, app.layout.split);
        let first = if position.vertical() {
            preview.y < source.y
        } else {
            preview.x < source.x
        };
        assert_eq!(first, position.preview_first());
    }
    app.settings.search.set_text(setting.label());
    app.settings_search_changed();
    assert!(app.settings_layout().row(setting).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 上下分栏时分隔线上下拖动，改变两边的高度；双击恢复各占一半。
#[test]
fn the_split_divider_drags_across_the_split() {
    let (mut app, dir) = readme("md-split-rows", false, PreviewMode::Split);
    app.config.split_preview_position = Some(SplitPosition::Top);
    app.relayout();
    paint(&mut app);
    let (source, preview) = (app.layout.editor, app.layout.split);
    assert_eq!(preview.bottom() + 1.0, source.y);

    let divider = app.layout.split_divider;
    let (x, y) = (divider.x + divider.w / 2.0, divider.y + divider.h / 2.0);
    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(x + 30.0, y + 60.0);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert_eq!(app.layout.split.h, preview.h + 60.0);
    assert_eq!(app.layout.editor.h, source.h - 60.0);

    let divider = app.layout.split_divider;
    double_click(&mut app, (x, divider.y + divider.h / 2.0));
    paint(&mut app);
    assert_eq!((app.layout.split, app.layout.editor), (preview, source));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 窄窗口下分栏退回用户最后操作的一侧并带防抖缓冲，变宽后恢复原比例；零可调空间不可拖动。
#[test]
fn narrow_split_falls_back_with_hysteresis_and_restores_share() {
    let (mut app, dir) = readme("md-split-narrow", false, PreviewMode::Split);
    app.preview.split_share = Some(0.35);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Split));
    assert!(app.preview.split_can_drag);

    // 主动操作预览侧，然后缩窄到无法容纳两栏（编辑区 < 480）。
    let preview_area = app.layout.split;
    click(&mut app, (preview_area.x + 20.0, preview_area.y + 20.0));
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);

    let narrow = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    paint(&mut app);
    assert!(app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));
    assert_eq!(app.layout.split.w, 0.0);

    // 刚好回到 484（未跨过 480 + 16 缓冲）时不反复跳回分栏。
    let hysteresis = offscreen(&app, (496.0, 600.0), SCALE);
    app.frame.renderer = Some(hysteresis);
    app.relayout();
    paint(&mut app);
    assert!(app.split_collapsed_for_space());

    // 变宽到足够空间后自动恢复分栏并保留原比例。
    let wide = offscreen(&app, (900.0, 600.0), SCALE);
    app.frame.renderer = Some(wide);
    app.relayout();
    paint(&mut app);
    assert!(!app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Split));
    assert_eq!(app.preview.split_share, Some(0.35));

    // 零可调空间（总宽刚好 480）下不可拖动。
    let exact = offscreen(&app, (492.0, 600.0), SCALE);
    app.frame.renderer = Some(exact);
    app.relayout();
    paint(&mut app);
    if app.layout.split.w > 0.0 {
        let total = app.layout.editor.w + app.layout.split.w + 1.0;
        if total <= 481.0 {
            assert!(!app.preview.split_can_drag);
        }
    }

    // 键盘聚焦模式切换组，方向键移动并回车确认切换到源代码。
    let wide2 = offscreen(&app, (1200.0, 600.0), SCALE);
    app.frame.renderer = Some(wide2);
    app.relayout();
    paint(&mut app);
    assert!(app.preview.preview_labels, "宽窗下三段切换应显示短标签");
    assert!(app.run_action(crate::keymap::Action::FocusPreviewMode));
    assert_eq!(app.focus, Focus::PreviewMode);
    app.on_key_preview_mode(&winit::keyboard::Key::Named(
        winit::keyboard::NamedKey::ArrowLeft,
    ));
    app.on_key_preview_mode(&winit::keyboard::Key::Named(
        winit::keyboard::NamedKey::Enter,
    ));
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Source));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 分栏因空间不足临时退回预览后，TogglePreview 应直接切回源代码而非原地不动。
#[test]
fn narrow_split_fallback_preview_toggles_back_to_source() {
    let (mut app, dir) = readme("md-split-toggle", false, PreviewMode::Split);
    let preview_area = app.layout.split;
    click(&mut app, (preview_area.x + 20.0, preview_area.y + 20.0));
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);

    let narrow = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    paint(&mut app);
    assert!(app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));

    assert_eq!(app.preview_label(), "排版编辑");
    assert!(app.run_action(crate::keymap::Action::TogglePreview));
    paint(&mut app);
    assert_eq!(
        app.editor.active().unwrap().preview_mode(),
        PreviewMode::Source
    );
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Source));
    assert!(!app.split_collapsed_for_space());
    assert!(crate::app::preview::markdown::shown_area(&app).is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

/// 分栏最后操作侧与窄窗口临时回退状态按文档隔离，不跨标签串扰。
#[test]
fn split_last_side_and_fallback_are_isolated_per_tab() {
    let (mut app, dir) = readme("md-split-tab-isolation", false, PreviewMode::Split);
    let second = dir.join("OTHER.md");
    std::fs::write(&second, "# 另一篇\n\n独立标签内容。\n").unwrap();
    app.open_path(&second);
    app.set_preview_mode(PreviewMode::Split);
    settle(&mut app);

    // 切回第一个标签并主动操作预览侧；第二个标签从未操作预览侧（默认源码侧）。
    app.activate_tab(0);
    app.relayout();
    paint(&mut app);
    let preview_area = app.layout.split;
    click(&mut app, (preview_area.x + 20.0, preview_area.y + 20.0));
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);

    // 切到第二个标签并缩窄窗口：第二个标签应退回源码侧，不受第一个标签影响。
    app.activate_tab(1);
    let narrow = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.active_split_state().last_side, PreviewMode::Source);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Source));
    assert!(app.split_collapsed_for_space());

    // 切回第一个标签：仍保持预览侧退回，不受第二个标签影响。
    app.activate_tab(0);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));
    assert!(app.split_collapsed_for_space());

    // 切到第二个标签变宽后再切回第一个标签，两个标签均正常恢复分栏。
    app.activate_tab(1);
    let wide = offscreen(&app, (960.0, 600.0), SCALE);
    app.frame.renderer = Some(wide);
    app.relayout();
    paint(&mut app);
    assert!(!app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Split));

    app.activate_tab(0);
    app.relayout();
    paint(&mut app);
    assert!(!app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Split));

    let _ = std::fs::remove_dir_all(&dir);
}

/// 窄窗口下分栏临时退回预览（或纯预览）时，「在源代码中显示」必须实际显示源码并定位到目标字。
#[test]
fn reveal_source_from_narrow_fallback_preview_shows_and_locates_source() {
    use crate::app::input::context_menu::MenuCommand;

    let (mut app, dir) = readme("md-split-reveal-source", false, PreviewMode::Split);
    let preview_area = app.layout.split;
    click(&mut app, (preview_area.x + 20.0, preview_area.y + 20.0));

    let narrow = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    settle(&mut app);
    assert!(app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));

    // 在窄窗口临时退回的预览中右键选中目标字并执行「在源代码中显示」。
    let shown = crate::app::preview::markdown::laid::full_text(&app).unwrap();
    let target = "启动快";
    let at = shown[..shown.find(target).unwrap()].chars().count();
    app.select_in_markdown(at, at + 1);
    paint(&mut app);
    let pt = point_of(&app, at);
    right_click(&mut app, pt);
    assert!(app.preview.markdown.menu_source.is_some());
    app.run_menu_command(MenuCommand::RevealSource);
    paint(&mut app);

    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Source));
    assert!(crate::app::preview::markdown::shown_area(&app).is_none());
    assert_eq!(
        app.editor.active().unwrap().preview_mode(),
        PreviewMode::Split,
        "应保留分栏偏好，以便变宽后自动恢复分栏"
    );
    let expected = SAMPLE[..SAMPLE.find(target).unwrap()].chars().count();
    assert_eq!(app.editor.active().unwrap().selection.head, expected);

    // 变宽后仍可自动恢复分栏。
    let wide = offscreen(&app, (960.0, 600.0), SCALE);
    app.frame.renderer = Some(wide);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Split));

    // 纯预览在窄窗口下执行「在源代码中显示」同样必须实际显示源代码并定位。
    let narrow2 = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow2);
    app.choose_preview_mode(PreviewMode::Preview);
    settle(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));
    let pt2 = point_of(&app, at);
    right_click(&mut app, pt2);
    app.run_menu_command(MenuCommand::RevealSource);
    paint(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Source));
    assert!(crate::app::preview::markdown::shown_area(&app).is_none());
    assert_eq!(app.editor.active().unwrap().selection.head, expected);

    let _ = std::fs::remove_dir_all(&dir);
}

fn press_editor_char(app: &mut App, ch: &str) {
    let key = Key::Character(ch.into());
    app.on_key_editor(
        &EditorKey {
            key: &key,
            text: Some(ch),
            repeat: false,
        },
        false,
    );
}

fn press_editor_named(app: &mut App, named: NamedKey) {
    let key = Key::Named(named);
    app.on_key_editor(
        &EditorKey {
            key: &key,
            text: None,
            repeat: false,
        },
        false,
    );
}

fn wait_for_split_svg(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.preview.split.picture.is_none() {
        assert!(std::time::Instant::now() < deadline, "SVG 分栏预览未就绪");
        app.advance_previews();
        app.poll_images();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// CSV/TSV 分栏在窄窗口下退回预览或源码时，实际显示模式、表格绘制区域、鼠标命中与键盘焦点保持一致。
#[test]
fn csv_tsv_narrow_split_fallback_unifies_area_hit_test_and_focus() {
    let dir = sample_folder("csv-tsv-narrow-split");
    let csv = dir.join("data.csv");
    let tsv = dir.join("data.tsv");
    let csv_text = "name,score,city\nalice,10,beijing\nbob,20,shanghai\ncharlie,30,hangzhou\n";
    std::fs::write(&csv, csv_text).unwrap();
    std::fs::write(&tsv, "k\tv\na\t1\nb\t2\n").unwrap();

    let mut app = app_with(&csv, false);
    app.panels.sidebar.visible = true;
    app.set_preview_mode(PreviewMode::Split);
    app.wait_for_tables();
    app.relayout();
    paint(&mut app);

    let wide_split = app.layout.split;
    assert!(wide_split.w >= 240.0);
    assert_eq!(app.preview.table_layout.area, wide_split);

    // 在分栏表格中点击单元格，随后用方向键导航：最后交互侧应保持 Preview，不被方向键覆盖为 Source。
    let wide_body = app.preview.table_layout.body;
    let row_h = app.preview.table_layout.row_h;
    click(&mut app, (wide_body.x + 16.0, wide_body.y + row_h * 0.5));
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);
    assert!(app.table_focused());
    let sel_after_click = app
        .editor
        .active()
        .unwrap()
        .presentation
        .table()
        .unwrap()
        .selection;
    press_editor_named(&mut app, NamedKey::ArrowDown);
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .presentation
            .table()
            .unwrap()
            .selection
            .1
            .0,
        sel_after_click.1.0 + 1
    );

    // 缩窄至 710×468（带侧栏，编辑区宽度小于 480px）：退回预览并重绘到 layout.editor。
    let narrow = offscreen(&app, (710.0, 468.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    paint(&mut app);
    assert!(app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));
    assert!(!app.active_shows_text());
    assert!(!app.active_edits_text());
    assert_eq!(app.shown_table_area(), Some(app.layout.editor));
    assert_eq!(app.preview.table_layout.area, app.layout.editor);
    assert!(app.table_focused());

    // 在新表格区域左侧（旧分栏区域之外）点击单元格，应准确命中表格并切换选区。
    let narrow_body = app.preview.table_layout.body;
    let target_pt = (narrow_body.x + 16.0, narrow_body.y + row_h * 2.5);
    assert!(target_pt.0 < wide_split.x);
    assert!(app.table_at(target_pt.0, target_pt.1));
    click(&mut app, target_pt);
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .presentation
            .table()
            .unwrap()
            .selection
            .1,
        (2, 0)
    );

    // 键盘方向键作用于可见表格，键入字符不得修改不可见的 CSV 源码。
    let rev_before = app.editor.active().unwrap().revision;
    press_editor_named(&mut app, NamedKey::ArrowDown);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .presentation
            .table()
            .unwrap()
            .selection
            .1,
        (3, 0)
    );
    press_editor_char(&mut app, "x");
    assert_eq!(app.editor.active().unwrap().revision, rev_before);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        csv_text
    );

    // 变宽后恢复分栏与原偏好，再点击源码侧后缩窄：必须退回源码，旧表格坐标清空且键盘不得改表格选区。
    let wide = offscreen(&app, (1200.0, 720.0), SCALE);
    app.frame.renderer = Some(wide);
    app.relayout();
    paint(&mut app);
    assert!(!app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Split));
    assert_eq!(app.preview.table_layout.area, app.layout.split);

    let source_area = app.layout.text;
    click(&mut app, (source_area.x + 16.0, source_area.y + 12.0));
    assert_eq!(app.active_split_state().last_side, PreviewMode::Source);
    let narrow2 = offscreen(&app, (710.0, 468.0), SCALE);
    app.frame.renderer = Some(narrow2);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Source));
    assert!(app.active_shows_text());
    assert!(app.active_edits_text());
    assert_eq!(app.shown_table_area(), None);
    assert_eq!(app.preview.table_layout.area, Rect::default());
    assert!(!app.table_at(wide_body.x + 16.0, wide_body.y + 12.0));
    // 即使残留旧的表格焦点标记，退回源码后 table_focused 也必须为假，方向键只移动源码光标。
    app.preview.table_layout.focused = true;
    assert!(!app.table_focused());
    let table_sel_before = app
        .editor
        .active()
        .unwrap()
        .presentation
        .table()
        .unwrap()
        .selection;
    let head_before = app.editor.active().unwrap().selection.head;
    press_editor_named(&mut app, NamedKey::ArrowDown);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .presentation
            .table()
            .unwrap()
            .selection,
        table_sel_before
    );
    assert_ne!(app.editor.active().unwrap().selection.head, head_before);

    // TSV 共享表格分栏机制：退回预览后绘制区域与 TogglePreview 同样一致。
    app.open_path(&tsv);
    let wide2 = offscreen(&app, (1200.0, 720.0), SCALE);
    app.frame.renderer = Some(wide2);
    app.set_preview_mode(PreviewMode::Split);
    app.wait_for_tables();
    app.relayout();
    paint(&mut app);
    let tsv_body = app.preview.table_layout.body;
    click(&mut app, (tsv_body.x + 16.0, tsv_body.y + 12.0));
    let narrow3 = offscreen(&app, (710.0, 468.0), SCALE);
    app.frame.renderer = Some(narrow3);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));
    assert_eq!(app.preview.table_layout.area, app.layout.editor);
    assert!(app.run_action(crate::keymap::Action::TogglePreview));
    paint(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Source));
    assert_eq!(app.preview.table_layout.area, Rect::default());

    let _ = std::fs::remove_dir_all(&dir);
}

/// SVG 分栏窄窗口回退预览与源码时，图片区域、命中、缩放、源码编辑拦截及分栏恢复保持一致。
#[test]
fn svg_narrow_split_fallback_unifies_render_hit_test_and_editing() {
    let dir = sample_folder("svg-narrow-split");
    let svg = dir.join("icon.svg");
    let svg_text = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"120\"><rect width=\"120\" height=\"120\" fill=\"#3b82f6\"/></svg>\n";
    std::fs::write(&svg, svg_text).unwrap();

    let mut app = app_with(&svg, false);
    app.set_preview_mode(PreviewMode::Split);
    app.relayout();
    wait_for_split_svg(&mut app);
    paint(&mut app);

    let split_area = app.layout.split;
    assert_eq!(app.shown_picture().map(|(_, area)| area), Some(split_area));
    click(&mut app, (split_area.x + 24.0, split_area.y + 24.0));
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);

    // 缩窄退回预览：SVG 占满编辑区、鼠标命中新区域、不能误改不可见源码、支持图片缩放与 TogglePreview。
    let narrow = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    paint(&mut app);
    assert!(app.split_collapsed_for_space());
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));
    assert!(!app.active_shows_text());
    assert!(!app.active_edits_text());
    assert_eq!(
        app.shown_picture().map(|(_, area)| area),
        Some(app.layout.editor)
    );
    assert!(app.picture_at(app.layout.editor.x + 20.0, app.layout.editor.y + 20.0));
    let rev = app.editor.active().unwrap().revision;
    press_editor_char(&mut app, "z");
    assert_eq!(app.editor.active().unwrap().revision, rev);
    assert!(app.zoom_picture(Some(true), None));

    // 变宽恢复分栏，再点源码侧后缩窄退回源码：图片不再命中，源码可正常编辑。
    let wide = offscreen(&app, (960.0, 600.0), SCALE);
    app.frame.renderer = Some(wide);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Split));
    assert_eq!(
        app.shown_picture().map(|(_, area)| area),
        Some(app.layout.split)
    );

    let text_area = app.layout.text;
    click(&mut app, (text_area.x + 16.0, text_area.y + 12.0));
    assert_eq!(app.active_split_state().last_side, PreviewMode::Source);
    let narrow2 = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow2);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Source));
    assert!(app.shown_picture().is_none());
    assert!(!app.picture_at(app.layout.editor.x + 20.0, app.layout.editor.y + 20.0));
    assert!(app.active_shows_text());
    assert!(app.active_edits_text());
    press_editor_char(&mut app, " ");
    assert_ne!(app.editor.active().unwrap().revision, rev);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Mermaid 与无 TeX 编译器时的 LaTeX 阅读视图在分栏窄窗口退回预览后保持只读，不得进入 Markdown 实时编辑。
#[test]
fn mermaid_and_latex_reading_narrow_split_fallback_stay_readonly() {
    let dir = sample_folder("mermaid-latex-readonly-fallback");
    let mmd = dir.join("flow.mmd");
    let tex = dir.join("paper.tex");
    let mmd_text = "graph TD\n    A[Start] --> B[End]\n";
    let tex_text = "\\section{Intro}\nHello world.\n";
    std::fs::write(&mmd, mmd_text).unwrap();
    std::fs::write(&tex, tex_text).unwrap();

    // Mermaid 分栏点击预览后缩窄：退回只读预览。
    let mut app = app_with(&mmd, false);
    app.set_preview_mode(PreviewMode::Split);
    settle(&mut app);
    let split = app.layout.split;
    click(&mut app, (split.x + 20.0, split.y + 20.0));
    let narrow = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    settle(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));
    assert!(!app.active_shows_text());
    assert!(!app.active_edits_text());
    assert!(!app.markdown_live());
    assert!(app.markdown_focused());
    let rev = app.editor.active().unwrap().revision;
    press_editor_char(&mut app, "x");
    assert_eq!(app.editor.active().unwrap().revision, rev);

    // LaTeX 无编译器时走阅读视图：分栏点击预览后缩窄，同样保持只读。
    let mut app = app_with(&tex, false);
    app.config.latex_path = Some("/no/such/latexmk".to_owned());
    app.set_preview_mode(PreviewMode::Split);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.latex_waiting() {
        assert!(std::time::Instant::now() < deadline, "仍在等 LaTeX 探测");
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.advance_previews();
    }
    settle(&mut app);
    let split = app.layout.split;
    click(&mut app, (split.x + 20.0, split.y + 20.0));
    assert_eq!(app.active_split_state().last_side, PreviewMode::Preview);
    let narrow = offscreen(&app, (460.0, 600.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.relayout();
    settle(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Preview));
    assert!(!app.active_shows_text());
    assert!(!app.active_edits_text());
    assert!(!app.markdown_live());
    assert!(app.markdown_focused());
    let rev = app.editor.active().unwrap().revision;
    press_editor_char(&mut app, "x");
    assert_eq!(app.editor.active().unwrap().revision, rev);

    let wide = offscreen(&app, (960.0, 600.0), SCALE);
    app.frame.renderer = Some(wide);
    app.relayout();
    settle(&mut app);
    assert_eq!(app.effective_preview_mode(), Some(PreviewMode::Split));

    let _ = std::fs::remove_dir_all(&dir);
}
