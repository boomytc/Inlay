//! 编辑器终端：移动时保留会话，复用文件标签的拖放和窗格，并可移回面板。

use super::*;
use crate::app::terminal::TerminalTab;
use crate::app::terminal::{HeaderHit, TermTab};
use crate::app::workspace::panes::TabDrop;
use inlay_editor::panes::Axis;
use inlay_pty::protocol::{Event, FromHelper, Line};

fn terminal_app(name: &str) -> (App, PathBuf, DocumentId) {
    let dir = sample_folder(name);
    let mut app = app_with(&dir.join("short.rs"), false);
    let file = app.editor.active().unwrap().id;
    app.config.terminal_enabled = Some(true);
    app.terminal.primary.open = true;
    app.terminal.height = crate::app::terminal::DEFAULT_HEIGHT;
    app.relayout();
    let mut tab = TermTab::new(1, app.terminal_size());
    tab.name = "session".into();
    tab.rows[0] = Line {
        text: "retained output".into(),
        ..Line::default()
    };
    app.terminal.tabs.push(tab);
    app.focus = Focus::Terminal;
    paint(&mut app);
    (app, dir, file)
}

fn editor_tab(app: &App, document: DocumentId) -> Rect {
    app.hits
        .tabs
        .iter()
        .find(|hit| {
            app.editor
                .documents
                .get(hit.index)
                .is_some_and(|doc| doc.id == document)
        })
        .unwrap()
        .tab
}

fn drag(app: &mut App, from: Rect, to: (f32, f32)) {
    let start = (from.x + 12.0, from.y + from.h / 2.0);
    app.pointer.last_click = None;
    app.on_mouse_move(start.0, start.1);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(to.0, to.1);
    paint(app);
    app.on_mouse_up(MouseButton::Left);
    paint(app);
}

/// 终端的查找框沿用终端的键位：终端的复制、粘贴键作用于查找框，而不是终端。
#[test]
fn terminal_copy_and_paste_follow_the_find_focus() {
    use super::editor::navigation::press;
    use crate::keymap::KeyCode::Char;

    use_vscode_keys();
    let (mut app, dir, _) = terminal_app("terminal-find-paste");
    // 查找的文字不在终端的输出中：没有匹配，终端没有选区，复制键作用于终端时剪贴板不变。
    app.set_clipboard("absent".into(), false);

    assert!(press(&mut app, &["term"], Char('f')));
    assert_eq!(app.focus, Focus::TerminalFind);
    assert!(press(&mut app, &["term"], Char('v')));
    assert_eq!(app.terminal.find.as_ref().unwrap().field.text(), "absent");

    assert!(press(&mut app, &["term"], Char('a')));
    app.set_clipboard("other".into(), false);
    assert!(press(&mut app, &["term"], Char('c')));
    assert_eq!(app.clipboard.copied.as_deref(), Some("absent"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn terminal_editor_move_keeps_output_scrollback_and_split_layout() {
    let (mut app, dir, file) = terminal_app("terminal-editor-move");
    let size = app.terminal_size();
    crate::app::terminal::insert_pane(&mut app.terminal.tabs, 0, TermTab::new(2, size));
    app.terminal.tabs[0].share = 3.0;
    let first = &mut app.terminal.tabs[0].split.as_mut().unwrap().others[0];
    first.history = (0, 100);
    first.scroll = 3;
    first.scroll_frac = 0.25;
    first.cwd = b"/retained/cwd".to_vec();
    let shares = app.terminal.tab().unwrap().pane_shares();

    app.move_terminal_to_editor();
    paint(&mut app);
    let document = app.editor.active().unwrap();
    assert!(
        document.displays::<crate::app::terminal::TerminalTab>()
            && !document.shows_text()
            && !document.edits_text()
    );
    let document = document.id;
    assert!(!app.terminal.primary.open);
    assert_eq!(app.terminal.editor_document(), Some(document));
    assert_eq!(app.terminal.groups.len(), 1);
    assert_eq!(app.terminal.tab().unwrap().pane_shares(), shares);
    let retained = app
        .terminal
        .tab()
        .unwrap()
        .panes()
        .find(|tab| tab.id == 1)
        .unwrap();
    assert_eq!(retained.rows[0].text, "retained output");
    assert_eq!(
        (retained.history, retained.scroll, retained.scroll_frac),
        ((0, 100), 3, 0.25)
    );
    assert_eq!(retained.cwd, b"/retained/cwd");
    assert_eq!(app.terminal_view().y, app.layout.editor.y);

    app.move_editor_terminal_to_panel(document);
    paint(&mut app);
    assert!(app.editor.document(document).is_none());
    assert_eq!(app.editor.active().unwrap().id, file);
    assert!(app.terminal.primary.open);
    assert_eq!(app.terminal.editor_document(), None);
    assert_eq!(app.terminal.tab().unwrap().pane_shares(), shares);
    let retained = app
        .terminal
        .tab()
        .unwrap()
        .panes()
        .find(|tab| tab.id == 1)
        .unwrap();
    assert_eq!(retained.rows[0].text, "retained output");
    assert_eq!(
        (retained.history, retained.scroll, retained.scroll_frac),
        ((0, 100), 3, 0.25)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// 新窗口里打开目录时标签在后台读取，窗口建好时不抢先恢复终端：编辑区里的终端只有一个标签。
#[test]
fn reopening_a_project_restores_one_editor_terminal_tab() {
    let (mut previous, dir, _) = terminal_app("terminal-editor-project-restore");
    let root = previous.editor.root().unwrap().to_path_buf();
    previous.move_terminal_to_editor();
    previous.remember_session();
    let session = previous.state.session_for(&root).unwrap();

    let mut next = blank_app(false);
    next.config.terminal_enabled = Some(true);
    next.state = previous.state.clone();
    next.editor.open_folder(&root).unwrap();
    next.disk.restoring = Some(root.clone());
    next.restore_terminal_for_window();
    let prepared = crate::app::prepare_restore(Some(&root), Some(session), None);
    *next.disk.prepared.lock().unwrap() = vec![(root, Some(session.clone()), prepared)];
    next.poll_prepared_tabs();

    let terminals: Vec<_> = (next.editor.tabs().iter())
        .filter(|doc| doc.displays::<TerminalTab>())
        .map(|doc| doc.id)
        .collect();
    assert_eq!(terminals, [next.terminal.editor_document().unwrap()]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn terminal_editor_drag_reorders_splits_and_returns_to_the_dock() {
    let (mut app, dir, file) = terminal_app("terminal-editor-drag");
    let panel_tab = app
        .hits
        .terminal
        .iter()
        .find(|(_, hit)| *hit == HeaderHit::Tab(0))
        .unwrap()
        .0;
    let body = app.layout.editor;
    drag(
        &mut app,
        panel_tab,
        (body.x + body.w / 2.0, body.y + body.h / 2.0),
    );
    let terminal = app.editor.active().unwrap().id;
    assert!(
        app.editor
            .active()
            .unwrap()
            .displays::<crate::app::terminal::TerminalTab>()
    );
    assert_eq!(app.terminal.tab().unwrap().id, 1);

    let source = editor_tab(&app, terminal);
    let target = editor_tab(&app, file);
    drag(
        &mut app,
        source,
        (target.x + 4.0, target.y + target.h / 2.0),
    );
    assert_eq!(
        app.editor
            .tabs()
            .iter()
            .map(|doc| doc.id)
            .collect::<Vec<_>>(),
        [terminal, file]
    );

    let source = editor_tab(&app, terminal);
    let body = app.layout.editor;
    drag(
        &mut app,
        source,
        (body.right() - 12.0, body.y + body.h / 2.0),
    );
    assert!(app.editor.panes.is_split());
    assert_eq!(
        app.editor
            .tabs()
            .iter()
            .map(|doc| doc.id)
            .collect::<Vec<_>>(),
        [terminal]
    );
    assert!(
        app.editor
            .panes
            .others
            .iter()
            .any(|pane| pane.tabs == [file])
    );
    assert_eq!(app.terminal.tab().unwrap().id, 1);

    let source = editor_tab(&app, terminal);
    let start = (source.x + 12.0, source.y + source.h / 2.0);
    app.pointer.last_click = None;
    app.on_mouse_move(start.0, start.1);
    app.on_mouse_down(MouseButton::Left);
    let body = app.layout.editor;
    app.on_mouse_move(body.x + body.w / 2.0, body.bottom() - 2.0);
    paint(&mut app);
    assert!(app.terminal.primary.open);
    assert!(app.terminal.want.is_empty());
    let panel = app.layout.terminal;
    app.on_mouse_move(panel.x + panel.w / 2.0, panel.y + panel.h / 2.0);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert!(!app.editor.panes.is_split());
    assert!(app.editor.document(terminal).is_none());
    assert_eq!(app.editor.active().unwrap().id, file);
    assert_eq!(app.terminal.tab().unwrap().id, 1);
    assert_eq!(app.terminal.tab().unwrap().rows[0].text, "retained output");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn terminal_editor_hidden_tabs_keep_messages_without_claiming_visible_frames() {
    let (mut app, dir, file) = terminal_app("terminal-editor-hidden");
    app.move_terminal_to_editor();
    let terminal = app.editor.active().unwrap().id;
    app.activate_tab(app.editor.index_of(file).unwrap());
    let blocks = FromHelper::Blocks {
        tab: 1,
        blocks: Vec::new(),
        early: false,
    };
    assert!(!app.terminal.message_is_shown(&blocks));
    app.terminal_message(FromHelper::Event {
        tab: 1,
        event: Event::Title("background title".into()),
    });
    app.terminal.tabs[0].name.clear();
    paint(&mut app);
    assert_eq!(
        app.editor.document(terminal).unwrap().name(),
        "background title"
    );
    app.activate_tab(app.editor.index_of(terminal).unwrap());
    assert!(app.terminal.message_is_shown(&blocks));
    assert_eq!(app.focus, Focus::Terminal);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn terminal_editor_close_removes_only_its_session_and_native_tab() {
    let (mut app, dir, file) = terminal_app("terminal-editor-close");
    app.terminal.tabs.push(TermTab::new(2, app.terminal_size()));
    app.move_terminal_to_editor();
    let terminal = app.editor.active().unwrap().id;
    app.close_tab(app.editor.index_of(terminal).unwrap());
    paint(&mut app);
    assert!(app.editor.document(terminal).is_none());
    assert_eq!(app.editor.active().unwrap().id, file);
    assert_eq!(
        app.terminal
            .all_tabs()
            .map(|tab| tab.id)
            .collect::<Vec<_>>(),
        [2]
    );
    assert!(
        app.terminal
            .groups
            .iter()
            .all(|group| group.editor.is_none())
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn terminal_editor_invalid_drop_and_cancellation_leave_the_session_in_place() {
    let (mut app, dir, _) = terminal_app("terminal-editor-cancel");
    app.move_terminal_to_editor();
    paint(&mut app);
    let terminal = app.editor.active().unwrap().id;
    let source = editor_tab(&app, terminal);
    let outside = (app.layout.window.right() + 100.0, -40.0);
    drag(&mut app, source, outside);
    assert_eq!(app.terminal.editor_document(), Some(terminal));
    assert_eq!(app.terminal.tab().unwrap().id, 1);
    assert!(!app.terminal.primary.open);

    let source = editor_tab(&app, terminal);
    app.pointer.last_click = None;
    app.on_mouse_move(source.x + 12.0, source.y + source.h / 2.0);
    app.on_mouse_down(MouseButton::Left);
    let body = app.layout.editor;
    app.on_mouse_move(body.x + body.w / 2.0, body.bottom() - 2.0);
    assert!(app.terminal.primary.open);
    app.cancel_tab_drag();
    paint(&mut app);
    assert!(!app.terminal.primary.open);
    assert_eq!(app.terminal.editor_document(), Some(terminal));
    assert_eq!(app.terminal.tab().unwrap().id, 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn terminal_editor_alt_drag_moves_a_single_live_session_instead_of_duplicating_it() {
    let (mut app, dir, file) = terminal_app("terminal-editor-alt");
    app.move_terminal_to_editor();
    paint(&mut app);
    let terminal = app.editor.active().unwrap().id;
    let source = app.editor.panes.focused;
    app.pointer.modifiers = winit::keyboard::ModifiersState::ALT;
    app.drop_tabs(
        &[terminal],
        terminal,
        TabDrop::Split {
            pane: source,
            axis: Axis::Row,
            before: false,
        },
        true,
    );
    paint(&mut app);
    assert_eq!(
        app.editor
            .tabs()
            .iter()
            .map(|doc| doc.id)
            .collect::<Vec<_>>(),
        [terminal]
    );
    let other = app
        .editor
        .panes
        .others
        .iter()
        .find(|pane| pane.id == source)
        .unwrap();
    assert_eq!(other.tabs, [file]);
    assert_eq!(
        app.terminal
            .all_tabs()
            .map(|tab| tab.id)
            .collect::<Vec<_>>(),
        [1]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn input_region_pixels(app: &App, rect: Rect) -> Vec<u32> {
    let image = app.frame.renderer.as_ref().unwrap().snapshot().unwrap();
    let left = (rect.x * SCALE).round() as usize;
    let top = (rect.y * SCALE).round() as usize;
    let width = (rect.w * SCALE).round() as usize;
    let height = (rect.h * SCALE).round() as usize;
    let stride = image.width as usize;
    let mut pixels = Vec::with_capacity(width * height);
    for row in top..top + height {
        pixels.extend_from_slice(&image.pixels[row * stride + left..row * stride + left + width]);
    }
    pixels
}

#[test]
fn terminal_editor_composition_is_visible_only_in_the_focused_session() {
    let (mut app, dir, _) = terminal_app("terminal-editor-ime-owner");
    let size = app.terminal_size();
    app.terminal.tabs.push(TermTab::new(2, size));
    app.move_terminal_to_editor();
    paint(&mut app);
    let panel = app.terminal.panel_groups().next().unwrap();
    let region = |app: &App| {
        let grid = app.terminal_grid();
        Rect::new(grid.x, grid.y, 240.0, app.fonts.terminal_line_height + 2.0)
    };
    let editor_region = region(&app);
    let panel_region = app.with_terminal_group(panel, |app| region(app));
    let editor_before = input_region_pixels(&app, editor_region);
    let panel_before = input_region_pixels(&app, panel_region);
    app.on_ime(winit::event::Ime::Preedit("EDITOR_ONLY".into(), None));
    paint(&mut app);
    assert_eq!(input_region_pixels(&app, panel_region), panel_before);
    assert_ne!(input_region_pixels(&app, editor_region), editor_before);

    app.on_ime(winit::event::Ime::Preedit(String::new(), None));
    app.focus_terminal_group(panel);
    paint(&mut app);
    let editor_before = input_region_pixels(&app, editor_region);
    let panel_before = input_region_pixels(&app, panel_region);
    app.on_ime(winit::event::Ime::Preedit("PANEL_ONLY".into(), None));
    paint(&mut app);
    assert_eq!(input_region_pixels(&app, editor_region), editor_before);
    assert_ne!(input_region_pixels(&app, panel_region), panel_before);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 「终端：在编辑区新建」：面板收起、还没有任何终端时同样在当前窗格建一个编辑器终端，面板保持
/// 收起；终端按窗格的大小启动，建好后不必再改大小。
#[cfg(unix)]
#[test]
fn the_new_editor_terminal_command_works_without_a_panel() {
    let dir = sample_folder("terminal-editor-command");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.config.terminal_enabled = Some(true);
    let log = app.attach_recording_helper(&dir);
    assert!(!app.terminal.primary.open && app.terminal.tab_count() == 0);
    app.run_action(crate::keymap::Action::NewEditorTerminal);
    paint(&mut app);
    assert!(
        app.editor
            .active()
            .is_some_and(|doc| doc.displays::<TerminalTab>())
    );
    assert!(!app.terminal.primary.open);
    paint(&mut app);
    let sent = app.sent_to_helper(&log);
    let spawned = sent
        .iter()
        .filter(|m| matches!(m, inlay_pty::protocol::ToHelper::Spawn { .. }));
    assert_eq!(spawned.count(), 1);
    let resized = sent
        .iter()
        .any(|m| matches!(m, inlay_pty::protocol::ToHelper::Resize { .. }));
    assert!(!resized, "{sent:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：目标终端位于编辑区标签时，`run_in_terminal`（⌃⇧↩）仅确保该终端标签/窗格可见，
/// 不误弹空底栏，也不会因同底互斥顶掉底部 Git 面板。
#[cfg(unix)]
#[test]
fn run_in_terminal_targets_editor_terminal_without_opening_dock_or_closing_git_panel() {
    let (mut app, dir, file) = terminal_app("terminal-editor-run-no-dock");
    let other_path = dir.join("a.txt");
    app.open_path(&other_path);
    let other_doc = app.editor.active().unwrap().id;
    app.activate_tab(app.editor.index_of(file).unwrap());

    app.move_terminal_to_editor();
    let term_doc = app.editor.active().unwrap().id;
    // 把终端与另一个文件放到右侧拆分窗格，且让右侧窗格先显示非终端文件，左侧聚焦 short.rs。
    let left_pane = app.editor.panes.focused;
    app.drop_tabs(
        &[term_doc, other_doc],
        other_doc,
        TabDrop::Split {
            pane: left_pane,
            axis: Axis::Row,
            before: false,
        },
        false,
    );
    app.focus_pane(left_pane);
    app.git.panel.open = true;
    app.git.panel.docked = true;
    paint(&mut app);
    assert!(!app.terminal.primary.open);
    assert!(app.terminal_in_editor());
    assert!(app.editor_terminal_pane(term_doc).is_none());

    let log = app.attach_recording_helper(&dir);
    app.send_to_terminal();
    assert!(!app.terminal.primary.open, "不应误弹空底部终端面板");
    assert!(app.git.panel.open, "不应按同底互斥顶掉 Git 面板");
    assert!(
        app.editor_terminal_pane(term_doc).is_some(),
        "右侧拆分窗格中的编辑器终端应被激活可见"
    );
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(app.editor.active().unwrap().id, file);
    assert_eq!(
        app.input_sent_to(&log, 1),
        b"fn main() {\r    println!(\"hello\");\r}\r"
    );

    // 单窗格内后台编辑器终端：发送代码后切到该标签可见，仍不打开底栏也不顶掉 Git 面板。
    let (mut single, dir2, file2) = terminal_app("terminal-editor-run-single-pane");
    single.move_terminal_to_editor();
    let term_doc2 = single.editor.active().unwrap().id;
    single.activate_tab(single.editor.index_of(file2).unwrap());
    single.git.panel.open = true;
    single.git.panel.docked = true;
    paint(&mut single);
    let log2 = single.attach_recording_helper(&dir2);

    single.send_to_terminal();
    assert!(!single.terminal.primary.open);
    assert!(single.git.panel.open);
    assert_eq!(single.editor.active().unwrap().id, term_doc2);
    assert_eq!(single.focus, Focus::Terminal);
    assert_eq!(
        single.input_sent_to(&log2, 1),
        b"fn main() {\r    println!(\"hello\");\r}\r"
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

/// 回归：焦点已在编辑器终端标签内时，⌃\`（`toggle_terminal`）优先切回上一个非终端代码窗格/标签
/// （若无非终端标签则切回编辑区焦点），不再反手拉起底栏并新建多余 shell。
#[test]
fn toggle_terminal_from_editor_terminal_focuses_previous_code_without_opening_dock() {
    // 1. 分栏场景：左窗格是代码，右窗格是编辑器终端。
    let (mut app, dir, file) = terminal_app("terminal-editor-toggle-split");
    app.move_terminal_to_editor();
    let term_doc = app.editor.active().unwrap().id;
    let left_pane = app.editor.panes.focused;
    app.drop_tabs(
        &[term_doc],
        term_doc,
        TabDrop::Split {
            pane: left_pane,
            axis: Axis::Row,
            before: false,
        },
        false,
    );
    paint(&mut app);
    assert_eq!(app.focus, Focus::Terminal);
    assert!(app.terminal_in_editor());
    assert!(!app.terminal.primary.open);

    app.toggle_terminal();
    assert!(!app.terminal.primary.open, "不应拉起底部终端面板");
    assert!(app.terminal.want.is_empty(), "不应新建多余 shell");
    assert_eq!(app.focus, Focus::Editor);
    assert_eq!(app.editor.active().unwrap().id, file);

    // 2. 同窗格多标签场景：从编辑器终端按 ⌃\` 切回上一个代码标签。
    let (mut same, dir2, file2) = terminal_app("terminal-editor-toggle-same");
    same.move_terminal_to_editor();
    let term_doc2 = same.editor.active().unwrap().id;
    paint(&mut same);
    assert_eq!(same.editor.active().unwrap().id, term_doc2);
    assert_eq!(same.focus, Focus::Terminal);

    same.toggle_terminal();
    assert!(!same.terminal.primary.open);
    assert!(same.terminal.want.is_empty());
    assert_eq!(same.focus, Focus::Editor);
    assert_eq!(same.editor.active().unwrap().id, file2);

    // 3. 仅有编辑器终端标签（无非终端标签）：切回编辑区焦点，不拉起底栏、不建新 shell。
    same.activate_tab(same.editor.index_of(term_doc2).unwrap());
    same.close_tab(same.editor.index_of(file2).unwrap());
    paint(&mut same);
    assert_eq!(same.focus, Focus::Terminal);
    assert!(same.terminal_in_editor());

    same.toggle_terminal();
    assert!(!same.terminal.primary.open);
    assert!(same.terminal.want.is_empty());
    assert_eq!(same.focus, Focus::Editor);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}
