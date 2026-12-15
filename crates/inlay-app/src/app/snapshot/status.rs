//! 顶部路径导航栏（面包屑）与底部状态栏的测试：工作区内省略根目录、路径段与符号段悬停/点击、
//! 向下弹出的同级目录/符号菜单、多窗格独立路径栏、显示范围与设置开关，以及底部状态栏菜单定位。

use crate::app::terminal::TerminalTab;
use inlay_editor::EntryKind;

use super::*;
use crate::app::BreadcrumbTarget;
use crate::app::input::context_menu::PopupRow;
use crate::app::status::breadcrumb::{FolderEntry, folder_entries};

mod responsive;

#[test]
fn every_crumb_opens_sibling_folder_below_top_bar() {
    let dir = search_folder("breadcrumb");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    let main = root.join("src/main.rs");
    app.open_path(&main);
    paint(&mut app);

    // 工作区内文件省略工作区根目录名：由 `src`、`main.rs` 两段路径组成，位于顶部路径导航栏。
    let bar = app.layout.breadcrumb;
    assert_eq!(bar.h, crate::theme::BREADCRUMB_HEIGHT);
    assert_eq!(bar.y, crate::theme::TOP_BAR_END);
    assert!(app.layout.editor.y >= bar.bottom());

    let crumbs = app.crumbs();
    let names: Vec<&str> = crumbs.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["src", "main.rs"]);
    assert_eq!(crumbs[0].path.as_deref(), Some(root.join("src").as_path()));
    assert_eq!(crumbs[1].path.as_deref(), Some(main.as_path()));

    let path_hits: Vec<_> = app
        .hits
        .crumbs
        .iter()
        .copied()
        .filter(|(_, target)| matches!(target, BreadcrumbTarget::Path(_)))
        .collect();
    assert_eq!(path_hits.len(), 2);
    for (rect, _) in &path_hits {
        assert!(rect.y >= bar.y && rect.bottom() <= bar.bottom());
        assert!(rect.bottom() < app.layout.status.y);
    }

    // 鼠标位于某一段内时悬停该段；位于两段之间的箭头上时没有悬停项。
    let (file_rect, _) = path_hits[1];
    let y = file_rect.y + file_rect.h / 2.0;
    app.on_mouse_move(file_rect.x + 4.0, y);
    assert_eq!(app.pointer.hover, Hover::Crumb(BreadcrumbTarget::Path(1)));
    app.on_mouse_move(file_rect.x - 4.0, y);
    assert_eq!(app.pointer.hover, Hover::None);

    // 点击目录段 `src`（第 0 段）：向下弹出同级目录/文件（工作区根目录内容），并勾选 `src`。
    let (src_rect, _) = path_hits[0];
    click(&mut app, (src_rect.x + 4.0, src_rect.y + src_rect.h / 2.0));
    paint(&mut app);
    assert_eq!(
        app.overlays.menu_button,
        Some(crate::app::MenuButton::Crumb(BreadcrumbTarget::Path(0)))
    );
    let menu = app.popup().expect("点击目录段应当弹出同级菜单");
    assert!(
        menu.levels[0].rect.y >= bar.bottom(),
        "菜单应向下弹出：{:?} {bar:?}",
        menu.levels[0].rect
    );
    assert!(menu.levels[0].rows.iter().any(|row| matches!(
        row,
        PopupRow::Entry { path, dir: true, checked: true, .. } if path == &root.join("src")
    )));
    assert!(menu.levels[0].rows.iter().any(|row| matches!(
        row,
        PopupRow::Entry { path, dir: true, checked: false, .. } if path == &root.join("empty")
    )));
    app.popup_logical_key(&winit::keyboard::Key::Named(
        winit::keyboard::NamedKey::Escape,
    ));
    assert_eq!(app.overlays.menu_button, None);

    // 点击文件段 `main.rs`（第 1 段）：向下弹出 `src` 目录内容，并勾选 `main.rs`。
    click(&mut app, (file_rect.x + 4.0, y));
    paint(&mut app);
    let menu = app.popup().expect("点击文件段应当弹出同级菜单");
    assert!(menu.levels[0].rect.y >= bar.bottom());
    assert!(menu.levels[0].rows.iter().any(|row| matches!(
        row,
        PopupRow::Entry { path, dir: false, checked: true, .. } if path == &main
    )));
    assert!(menu.levels[0].rows.iter().any(|row| matches!(
        row,
        PopupRow::Entry { path, dir: false, checked: false, .. } if path == &root.join("src/config.rs")
    )));
    // 点击下拉菜单中的同级文件 `config.rs`，实际打开并切换到该文件。
    let config_row = menu.levels[0]
        .rows
        .iter()
        .position(|row| {
            matches!(
                row,
                PopupRow::Entry { path, dir: false, .. } if path == &root.join("src/config.rs")
            )
        })
        .expect("菜单中应包含同级文件 config.rs");
    let config_rect = menu.levels[0].row_rects[config_row];
    click(
        &mut app,
        (
            config_rect.x + config_rect.w / 2.0,
            config_rect.y + config_rect.h / 2.0,
        ),
    );
    paint(&mut app);
    assert!(app.popup().is_none());
    assert_eq!(
        app.editor.active().unwrap().path.as_deref(),
        Some(root.join("src/config.rs").as_path())
    );

    // 工作区根目录下的单段文件（`Cargo.toml`）：省略工作区根目录后仅显示 `Cargo.toml`，
    // 点击时列出工作区根目录并勾选 `Cargo.toml`。
    let cargo = root.join("Cargo.toml");
    app.open_path(&cargo);
    paint(&mut app);
    let root_crumbs: Vec<String> = app.crumbs().into_iter().map(|c| c.name).collect();
    assert_eq!(root_crumbs, ["Cargo.toml"]);
    let (cargo_rect, _) = app
        .hits
        .crumbs
        .iter()
        .copied()
        .find(|(_, t)| *t == BreadcrumbTarget::Path(0))
        .expect("根目录单段文件应可点击");
    click(
        &mut app,
        (
            cargo_rect.x + cargo_rect.w / 2.0,
            cargo_rect.y + cargo_rect.h / 2.0,
        ),
    );
    paint(&mut app);
    let menu = app.popup().expect("点击根目录文件段应弹出工作区根目录列表");
    assert!(menu.levels[0].rows.iter().any(|row| matches!(
        row,
        PopupRow::Entry { path, dir: false, checked: true, .. } if path == &cargo
    )));
    app.dismiss_popup();

    // 工作区外的文件：以单段 `display_path` 显示，点击列出其父目录并勾选自身。
    let outside_dir = sample_folder("breadcrumb-outside");
    let outside_file = outside_dir.join("notes.txt");
    let outside_sibling = outside_dir.join("other.txt");
    std::fs::write(&outside_file, "outside\n").unwrap();
    std::fs::write(&outside_sibling, "other\n").unwrap();
    let outside_canon = inlay_config::files::canonicalize(&outside_file).unwrap();
    app.open_path(&outside_canon);
    paint(&mut app);
    let outside_crumbs = app.crumbs();
    assert_eq!(outside_crumbs.len(), 1);
    assert_eq!(
        outside_crumbs[0].name,
        inlay_editor::display_path(&outside_canon, None)
    );
    app.open_crumb_menu(0);
    paint(&mut app);
    let menu = app.popup().expect("点击工作区外文件段应列出其父目录");
    assert!(menu.levels[0].rows.iter().any(|row| matches!(
        row,
        PopupRow::Entry { path, dir: false, checked: true, .. } if path == &outside_canon
    )));
    app.dismiss_popup();
    let _ = std::fs::remove_dir_all(&outside_dir);
    app.open_path(&main);
    paint(&mut app);

    // 目录内容的过滤与排序规则保持不变。
    let summary = |entries: Vec<FolderEntry>| -> Vec<String> {
        entries
            .into_iter()
            .map(|e| match e {
                FolderEntry::Item {
                    name,
                    kind,
                    checked,
                    ..
                } => {
                    let slash = if kind == EntryKind::Dir { "/" } else { "" };
                    let tick = if checked { " ✓" } else { "" };
                    format!("{name}{slash}{tick}")
                }
                FolderEntry::Separator => "—".to_owned(),
                FolderEntry::Note(text) => format!("（{text}）"),
            })
            .collect()
    };
    assert_eq!(
        summary(folder_entries(&root, &main)),
        [
            "empty/",
            "src/ ✓",
            "—",
            "a.txt",
            "Cargo.toml",
            "data.bin",
            "Dockerfile",
            "img_CubLwUlc3Adg-NoCRm7Qz2Kp.txt",
            "img_WNoiTOenBOrb4lcV1xYt8.json",
            "short.rs",
        ]
    );
    assert_eq!(
        summary(folder_entries(&root.join("src"), &main)),
        ["config.rs", "main.rs ✓"]
    );
    assert_eq!(
        summary(folder_entries(&root.join("empty"), &main)),
        ["（空目录）"]
    );
    let gone = folder_entries(&root.join("gone"), &main);
    assert!(matches!(&gone[..], [FolderEntry::Note(text)] if text.starts_with("无法读取：")));

    // 未命名的文档没有路径，只显示名字，路径段不可点击。
    app.new_file();
    paint(&mut app);
    assert_eq!(app.crumbs().len(), 1);
    assert!(app.crumbs()[0].path.is_none());
    assert!(
        !app.hits
            .crumbs
            .iter()
            .any(|(_, t)| matches!(t, BreadcrumbTarget::Path(_)))
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn breadcrumb_visibility_matches_view_types_and_setting() {
    use inlay_editor::diff_view::{DiffSide, DiffView};

    let dir = search_folder("breadcrumb-visibility");
    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    // 启动页/欢迎页（无打开文档）不显示顶部路径栏。
    paint(&mut app);
    assert_eq!(app.layout.breadcrumb.h, 0.0);
    assert!(app.hits.crumbs.is_empty());

    // 代码文件显示顶部路径栏；关闭「路径导航栏」设置开关后隐藏并释放垂直空间。
    let main = root.join("src/main.rs");
    app.open_path(&main);
    paint(&mut app);
    let editor_y_with_bar = app.layout.editor.y;
    assert_eq!(app.layout.breadcrumb.h, crate::theme::BREADCRUMB_HEIGHT);
    assert!(app.switch_on(crate::layout::Setting::Breadcrumbs));

    app.settings_toggle(crate::layout::Setting::Breadcrumbs);
    paint(&mut app);
    assert!(!app.switch_on(crate::layout::Setting::Breadcrumbs));
    assert_eq!(app.layout.breadcrumb.h, 0.0);
    assert!(app.hits.crumbs.is_empty());
    assert_eq!(
        app.layout.editor.y,
        editor_y_with_bar - crate::theme::BREADCRUMB_HEIGHT
    );
    // 关闭路径导航栏后，底部状态栏不显示路径段，同时 Vim 状态与临时提示消息保持正常。
    app.config.vim_enabled = Some(true);
    app.flash("无法保存：".repeat(30));
    paint(&mut app);
    assert!(app.hits.crumbs.is_empty());
    assert!(app.hits.status_message.is_some());
    app.clear_flash();
    app.config.vim_enabled = None;

    // 重新开启开关后恢复显示。
    app.settings_toggle(crate::layout::Setting::Breadcrumbs);
    paint(&mut app);
    assert_eq!(app.layout.breadcrumb.h, crate::theme::BREADCRUMB_HEIGHT);

    // 十六进制视图显示顶部路径栏；因顶部有固定列标题栏，滚动时不叠加路径栏下沿阴影。
    app.show_hex();
    paint(&mut app);
    assert!(app.hex_active());
    assert_eq!(app.layout.breadcrumb.h, crate::theme::BREADCRUMB_HEIGHT);
    app.editor.active_mut().unwrap().scroll_line = 2.0;
    assert!(!app.breadcrumb_scrolled());

    // 差异视图不显示顶部路径栏。
    let language = inlay_syntax::detect("main.rs");
    let view = DiffView::new(
        DiffSide::new("old", "old\n", Some(root.join("a.txt")), language),
        DiffSide::new("new", "new\n", Some(main.clone()), language),
    );
    app.editor.show_diff("main.rs", view);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.layout.breadcrumb.h, 0.0);
    assert!(app.hits.crumbs.is_empty());

    // 普通代码文本：顶部无阴影，向下滚动后显示阴影；粘滞滚动出现固定行时不叠加路径栏下沿阴影。
    let long_rs = root.join("src/long.rs");
    let body = std::iter::once("fn outer() {\n".to_owned())
        .chain((0..60).map(|i| format!("    let x_{i} = {i};\n")))
        .chain(std::iter::once("}\n".to_owned()))
        .collect::<String>();
    std::fs::write(&long_rs, body).unwrap();
    app.open_path(&long_rs);
    paint(&mut app);
    assert!(!app.breadcrumb_scrolled());
    app.editor.active_mut().unwrap().scroll_line = 2.0;
    paint(&mut app);
    assert!(
        !app.hits.sticky.is_empty(),
        "滚动过函数头后粘滞滚动应固定函数行"
    );
    assert!(
        !app.breadcrumb_scrolled(),
        "粘滞滚动固定行可见时不应再叠加路径栏下沿阴影"
    );
    app.config.sticky_scroll = Some(false);
    paint(&mut app);
    assert!(app.hits.sticky.is_empty());
    assert!(app.breadcrumb_scrolled());
    app.config.sticky_scroll = None;

    // 图片、PDF 与音视频文件预览均显示顶部路径栏。
    for (name, unsupported) in [
        (
            "pic.png",
            inlay_editor::FileView::Preview(inlay_editor::FilePreview::Image),
        ),
        (
            "doc.pdf",
            inlay_editor::FileView::Preview(inlay_editor::FilePreview::Pdf),
        ),
        ("clip.mp4", inlay_editor::FileView::Media(1024)),
    ] {
        app.new_file();
        let doc = app.editor.active_mut().unwrap();
        doc.path = Some(root.join(name));
        doc.file_view = Some(unsupported);
        app.relayout();
        paint(&mut app);
        assert_eq!(
            app.layout.breadcrumb.h,
            crate::theme::BREADCRUMB_HEIGHT,
            "{name} 预览应显示顶部路径栏"
        );
    }

    // 终端、Git 日志、无文件路径的阅读标签与无文件路径的输出标签均不显示顶部路径栏。
    app.new_file();
    app.editor.new_panel("Terminal", TerminalTab);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.layout.breadcrumb.h, 0.0);
    assert!(app.hits.crumbs.is_empty());

    app.editor.show_panel(&inlay_git::log::LogPanel, "log");
    app.relayout();
    paint(&mut app);
    assert_eq!(app.layout.breadcrumb.h, 0.0);
    assert!(app.hits.crumbs.is_empty());

    app.new_file();
    app.editor.active_mut().unwrap().reading = Some(inlay_editor::Reading::Loading);
    app.relayout();
    paint(&mut app);
    assert_eq!(app.layout.breadcrumb.h, 0.0);

    app.new_file();
    app.editor.active_mut().unwrap().title = Some("HTTP 响应".to_owned());
    app.relayout();
    paint(&mut app);
    assert_eq!(app.layout.breadcrumb.h, 0.0);

    #[cfg(unix)]
    {
        // 合并未提交更改汇总页不显示顶部路径栏。
        if let Some((mut git, git_dir)) = super::git::git_app("breadcrumb-combined", true) {
            assert!(git.run_action(crate::keymap::Action::GitShowAllChanges));
            assert!(git.combined_active());
            paint(&mut git);
            assert_eq!(git.layout.breadcrumb.h, 0.0);
            assert!(git.hits.crumbs.is_empty());
            let _ = std::fs::remove_dir_all(&git_dir);
        }

        // 三栏合并审阅页不显示顶部路径栏。
        if let Some((mut review, review_dir)) =
            super::git::merge::merge_review_app("breadcrumb-review", false)
        {
            let id = review.editor.active().unwrap().id;
            assert!(review.review_panes(id).is_some());
            paint(&mut review);
            assert_eq!(review.layout.breadcrumb.h, 0.0);
            assert!(review.hits.crumbs.is_empty());
            let _ = std::fs::remove_dir_all(&review_dir);
        }
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn symbol_breadcrumbs_work_without_sidebar_outline_and_jump_on_select() {
    let dir = sample_folder("breadcrumb-symbols");
    let demo = dir.join("explore/detect/demo.py");
    std::fs::create_dir_all(demo.parent().unwrap()).unwrap();
    let source = concat!(
        "class Detector:\n",
        "    def load(self):\n",
        "        return 1\n",
        "\n",
        "    def run(self):\n",
        "        return 2\n",
        "\n",
        "class Exporter:\n",
        "    def save(self):\n",
        "        return 3\n",
    );
    std::fs::write(&demo, source).unwrap();

    let mut app = app_with(&dir, false);
    // 明确关闭侧栏大纲，验证路径导航栏后台独立解析符号。
    app.panels.outline.open = false;
    assert!(!app.outline_shown());

    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    app.open_path(&root.join("explore/detect/demo.py"));
    // 光标停在 `Detector.run` 内部（第 5 行）。
    let pos = app.editor.active().unwrap().text().line_start(5) + 8;
    app.select(pos, pos);
    paint(&mut app);

    let crumbs: Vec<String> = app.crumbs().into_iter().map(|c| c.name).collect();
    assert_eq!(crumbs, ["explore", "detect", "demo.py"]);

    let all_symbols = app.breadcrumb_symbols().expect("后台应已解析符号");
    let sym_path = app.breadcrumb_symbol_path();
    let sym_names: Vec<&str> = sym_path
        .iter()
        .map(|&i| all_symbols[i].name.as_str())
        .collect();
    assert_eq!(sym_names, ["Detector", "run"]);

    // 符号段有独立命中区。
    let sym_hits: Vec<_> = app
        .hits
        .crumbs
        .iter()
        .copied()
        .filter_map(|(rect, target)| match target {
            BreadcrumbTarget::Symbol(idx) => Some((rect, idx)),
            BreadcrumbTarget::Path(_) => None,
        })
        .collect();
    assert_eq!(sym_hits.len(), 2);
    assert_eq!(sym_hits[0].1, sym_path[0]);
    assert_eq!(sym_hits[1].1, sym_path[1]);

    // 点击方法段 `run`：向下弹出同级方法菜单（`load`, `run ✓`），选中 `load` 跳转到第 1 行。
    let bar = app.layout.breadcrumb;
    let (method_rect, _) = sym_hits[1];
    click(
        &mut app,
        (
            method_rect.x + method_rect.w / 2.0,
            method_rect.y + method_rect.h / 2.0,
        ),
    );
    paint(&mut app);
    let menu = app.popup().expect("点击符号段应弹出同级符号菜单");
    assert!(menu.levels[0].rect.y >= bar.bottom());
    let titles: Vec<(&str, bool)> = menu.levels[0]
        .rows
        .iter()
        .filter_map(|row| match row {
            PopupRow::Item { label, checked, .. } => Some((label.title.as_str(), *checked)),
            _ => None,
        })
        .collect();
    assert_eq!(titles, [("load", false), ("run", true)]);

    // 点击 `load` 项进行跳转。
    let load_rect = menu.levels[0].row_rects[0];
    click(
        &mut app,
        (
            load_rect.x + load_rect.w / 2.0,
            load_rect.y + load_rect.h / 2.0,
        ),
    );
    paint(&mut app);
    let caret_line = app
        .editor
        .active()
        .unwrap()
        .text()
        .pos_to_line_col(app.editor.active().unwrap().selection.head)
        .0;
    assert_eq!(caret_line, 1);

    // 点击类段 `Detector`：向下弹出同级类菜单（`Detector ✓`, `Exporter`），选中 `Exporter` 跳转。
    let class_rect = app
        .hits
        .crumbs
        .iter()
        .find_map(|&(rect, target)| {
            (target == BreadcrumbTarget::Symbol(sym_path[0])).then_some(rect)
        })
        .expect("应存在类符号段命中区");
    click(
        &mut app,
        (
            class_rect.x + class_rect.w / 2.0,
            class_rect.y + class_rect.h / 2.0,
        ),
    );
    paint(&mut app);
    let menu = app.popup().expect("点击类符号段应弹出同级类菜单");
    let titles: Vec<(&str, bool)> = menu.levels[0]
        .rows
        .iter()
        .filter_map(|row| match row {
            PopupRow::Item { label, checked, .. } => Some((label.title.as_str(), *checked)),
            _ => None,
        })
        .collect();
    assert_eq!(titles, [("Detector", true), ("Exporter", false)]);
    let exporter_rect = menu.levels[0].row_rects[1];
    click(
        &mut app,
        (
            exporter_rect.x + exporter_rect.w / 2.0,
            exporter_rect.y + exporter_rect.h / 2.0,
        ),
    );
    paint(&mut app);
    let caret_line = app
        .editor
        .active()
        .unwrap()
        .text()
        .pos_to_line_col(app.editor.active().unwrap().selection.head)
        .0;
    assert_eq!(caret_line, 7);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_panes_show_aligned_independent_breadcrumbs() {
    let dir = search_folder("breadcrumb-split");
    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    let main = root.join("src/main.rs");
    let config = root.join("src/config.rs");
    app.open_path(&main);
    app.run_action(crate::keymap::Action::SplitRight);
    app.open_path(&config);
    paint(&mut app);

    assert!(app.editor.panes.is_split());
    let right_bar = app.layout.breadcrumb;
    assert_eq!(right_bar.h, crate::theme::BREADCRUMB_HEIGHT);
    assert_eq!(right_bar.y, crate::theme::TOP_BAR_END);
    assert_eq!(
        app.crumbs().last().map(|c| c.name.as_str()),
        Some("config.rs")
    );

    // 切到左侧窗格验证其路径栏与右侧窗格顶部对齐且显示各自文件。
    let other = app.background_panes()[0];
    let (left_bar, left_file) = app.with_pane(other, |app| {
        (
            app.layout.breadcrumb,
            app.crumbs().last().map(|c| c.name.clone()),
        )
    });
    assert_eq!(left_bar.h, crate::theme::BREADCRUMB_HEIGHT);
    assert_eq!(left_bar.y, right_bar.y);
    assert!(left_bar.right() <= right_bar.x);
    assert_eq!(left_file.as_deref(), Some("main.rs"));

    // 点击后台窗格（左侧窗格）的路径段时，自动聚焦该窗格并弹出该文件的同级菜单。
    let left_file_hit = app.with_pane(other, |app| {
        app.hits
            .crumbs
            .iter()
            .find(|(_, t)| *t == BreadcrumbTarget::Path(1))
            .map(|(r, _)| *r)
    });
    let left_file_hit = left_file_hit.expect("后台窗格应保留其路径段命中区");
    click(
        &mut app,
        (
            left_file_hit.x + left_file_hit.w / 2.0,
            left_file_hit.y + left_file_hit.h / 2.0,
        ),
    );
    paint(&mut app);
    assert_eq!(app.editor.panes.focused, other);
    let menu = app.popup().expect("点击后台窗格路径段应弹出目录菜单");
    assert!(menu.levels[0].rows.iter().any(|row| matches!(
        row,
        PopupRow::Entry { path, checked: true, .. } if path == &main
    )));
    app.dismiss_popup();

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn config_files_show_and_copy_the_key_under_the_caret() {
    let dir = std::env::temp_dir().join(format!("inlay-keypath-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("package.json");
    std::fs::write(
        &file,
        "{\n  \"scripts\": {\n    \"build\": \"tsc\"\n  }\n}\n",
    )
    .unwrap();
    let mut app = app_with(&file, false);

    let at = app.editor.active().unwrap().text().line_start(2) + 15;
    app.select(at, at);
    paint(&mut app);
    assert_eq!(app.key_path().as_deref(), Some("scripts.build"));
    app.run_action(crate::keymap::Action::CopyKeyPath);
    assert_eq!(app.clipboard.copied.as_deref(), Some("scripts.build"));

    // 光标移出键所在的位置后，没有可显示的键路径。
    app.select(0, 0);
    assert_eq!(app.key_path(), None);
    app.run_action(crate::keymap::Action::CopyKeyPath);
    assert_eq!(
        app.status.message.as_deref(),
        Some("光标不在 JSON、YAML 或 TOML 的键中")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 窄窗格下的深层路径在顶部路径导航栏折叠中间目录，且不受底部状态栏消息挤压。
#[test]
fn long_crumbs_fold_in_top_bar_without_affecting_status_bar() {
    let dir = sample_folder("crumbs-fold");
    let deep: PathBuf = (1..=8).map(|n| format!("directory-{n}")).collect();
    std::fs::create_dir_all(dir.join(&deep)).unwrap();
    let file = dir.join(&deep).join("settings.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let mut app = app_with(&dir, false);
    let narrow = offscreen(&app, (620.0, 420.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.measure_fonts();
    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    app.open_path(&root.join(&deep).join("settings.rs"));
    paint(&mut app);
    // 省略根目录后共 9 段（directory-1..directory-8 + settings.rs）。
    assert_eq!(app.crumbs().len(), 9);
    let last = app.crumbs().len() - 1;
    let shown = |app: &App| {
        let indices: Vec<usize> = app
            .hits
            .crumbs
            .iter()
            .filter_map(|&(_, target)| match target {
                BreadcrumbTarget::Path(i) => Some(i),
                BreadcrumbTarget::Symbol(_) => None,
            })
            .collect();
        let file = app
            .hits
            .crumbs
            .iter()
            .rfind(|(_, t)| matches!(t, BreadcrumbTarget::Path(_)))
            .unwrap()
            .0;
        (indices, file.right())
    };

    // 放不下时折叠靠近第一段的目录：第一段、最近的几级目录和文件名仍可点击，位于顶部栏内。
    let (before, edge) = shown(&app);
    assert!(before.len() < last + 1, "{before:?}");
    assert_eq!((before[0], *before.last().unwrap()), (0, last));
    assert!(before[1..].windows(2).all(|pair| pair[1] == pair[0] + 1));
    assert!(edge <= app.layout.breadcrumb.right());

    // 底部状态栏弹出长消息不再挤压顶部路径栏，顶部路径栏保持不变。
    app.flash("无法保存：".repeat(40));
    paint(&mut app);
    assert_eq!(shown(&app), (before.clone(), edge));
    assert!(app.hits.status_message.is_some());
    app.clear_flash();
    paint(&mut app);
    assert_eq!(shown(&app), (before.clone(), edge));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 顶部路径导航栏菜单向下展开于路径栏下方，底部状态栏菜单仍向上展开于状态栏上方。
#[test]
fn breadcrumb_menus_open_below_and_status_bar_menus_open_above() {
    let dir = search_folder("crumb-below");
    for i in 0..80 {
        std::fs::write(dir.join(format!("f{i:02}.txt")), "x").unwrap();
    }
    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    app.open_path(&root.join("src/main.rs"));
    paint(&mut app);
    let breadcrumb = app.layout.breadcrumb;
    let status = app.layout.status;

    // 点击第 0 段 `src` 列出根目录（含 80+ 文件）：向下弹出并在可见区域内滚动。
    app.open_crumb_menu(0);
    paint(&mut app);
    let level = &app.popup().unwrap().levels[0];
    assert!(
        level.rect.y >= breadcrumb.bottom(),
        "{:?} {breadcrumb:?}",
        level.rect
    );
    assert!(level.content > level.rect.h, "放不下的部分滚动");
    app.dismiss_popup();

    // 状态栏右侧菜单仍然附在底部状态栏上方。
    app.open_line_ending_menu();
    paint(&mut app);
    let rect = app.popup().unwrap().levels[0].rect;
    assert!(rect.bottom() <= status.y, "{rect:?} {status:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：Markdown/CSV/SVG 各类预览与分栏模式的滚动阴影判断各自读取对应的滚动位置，互不串扰。
#[test]
fn breadcrumb_scroll_shadow_tracks_preview_and_split_modes_accurately() {
    use inlay_editor::PreviewMode;

    let dir = sample_folder("breadcrumb-preview-scroll");
    let md = dir.join("doc.md");
    let csv = dir.join("data.csv");
    let svg = dir.join("icon.svg");
    let long_md = (0..120)
        .map(|i| format!("Paragraph line {i}\n\n"))
        .collect::<String>();
    let long_csv = std::iter::once("a,b\n".to_owned())
        .chain((0..120).map(|i| format!("{i},val{i}\n")))
        .collect::<String>();
    std::fs::write(&md, long_md).unwrap();
    std::fs::write(&csv, long_csv).unwrap();
    std::fs::write(
        &svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"></svg>\n",
    )
    .unwrap();

    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    // Markdown 纯预览模式（`doc.shows_text() == false`）：未滚动不显示阴影，向下滚动后显示阴影。
    app.open_path(&root.join("doc.md"));
    app.set_preview_mode(PreviewMode::Preview);
    for _ in 0..3 {
        app.wait_for_markdown();
        paint(&mut app);
    }
    assert_eq!(app.layout.breadcrumb.h, crate::theme::BREADCRUMB_HEIGHT);
    assert!(!app.editor.active().unwrap().shows_text());
    assert!(!app.breadcrumb_scrolled());
    app.scroll_markdown_to(40.0);
    assert!(
        app.breadcrumb_scrolled(),
        "Markdown 纯预览向下滚动应触发阴影"
    );

    // 切到 SVG 分栏模式（顶部未滚动）：不能错误沿用残留的 Markdown 滚动量。
    app.open_path(&root.join("icon.svg"));
    app.set_preview_mode(PreviewMode::Split);
    paint(&mut app);
    assert!(
        !app.breadcrumb_scrolled(),
        "SVG 分栏未滚动时不应误判为已滚动"
    );

    // CSV 分栏模式：表格侧有固定列标题栏，仅滚动表格侧不应绘制路径栏阴影；
    // 滚动源码侧时仅在源码半区绘制阴影，不压在表格列标题上。
    app.open_path(&root.join("data.csv"));
    app.set_preview_mode(PreviewMode::Split);
    paint(&mut app);
    assert!(!app.breadcrumb_scrolled());
    if let Some(table) = app.editor.active_mut().unwrap().presentation.table_mut() {
        table.scroll.1 = 32.0;
    }
    assert!(
        !app.breadcrumb_scrolled(),
        "表格顶部有固定列标题栏，表格滚动不应叠加路径栏阴影"
    );
    app.editor.active_mut().unwrap().scroll_line = 3.0;
    assert_eq!(
        app.breadcrumb_shadow_range(),
        Some((app.layout.editor.x, app.layout.editor.w)),
        "CSV 左右分栏滚动源码时，阴影应只覆盖源码半区"
    );

    // Markdown 上下分栏模式（源码在上、预览在下）：仅预览侧滚动不应在源码顶部错误显示阴影；
    // 同时 `view::base()` 的编辑区底色需覆盖到下方预览底边。
    app.open_path(&root.join("doc.md"));
    app.config.split_preview_position = Some(inlay_config::SplitPosition::Bottom);
    app.set_preview_mode(PreviewMode::Split);
    app.relayout();
    for _ in 0..3 {
        app.wait_for_markdown();
        paint(&mut app);
    }
    let base_body = crate::view::base(&app)[2].0;
    assert!(
        base_body.bottom() >= app.layout.split.bottom(),
        "单窗格上下分栏底色应覆盖下方预览：{base_body:?} {:?}",
        app.layout.split
    );
    app.editor.active_mut().unwrap().scroll_line = 0.0;
    app.scroll_markdown_to(40.0);
    assert!(app.preview.markdown.scroll() > 0.5);
    app.editor.active_mut().unwrap().scroll_line = 0.0;
    assert!(
        !app.breadcrumb_scrolled(),
        "上下分栏且源码在上时，下方预览滚动不应在顶部显示阴影"
    );
    app.editor.active_mut().unwrap().scroll_line = 3.0;
    assert!(app.breadcrumb_scrolled());

    // 窄窗格折叠分栏预览（`layout.split.w <= 0.0`）时仅显示源码，隐藏的预览滚动量不应误判。
    app.config.split_preview_position = Some(inlay_config::SplitPosition::Right);
    let narrow = offscreen(&app, (420.0, 420.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.measure_fonts();
    app.panels.sidebar.visible = false;
    app.relayout();
    paint(&mut app);
    assert_eq!(app.layout.split.w, 0.0);
    app.editor.active_mut().unwrap().scroll_line = 0.0;
    assert!(app.preview.markdown.scroll() > 0.5);
    assert!(
        !app.breadcrumb_scrolled(),
        "折叠分栏预览后仅显示源码，隐藏预览的滚动量不应触发顶部阴影"
    );

    // PDF 滚动状态必须校验属于当前文档：残留的 `preview.pdf.scroll` 不应串扰到新打开的 PDF 标签。
    app.new_file();
    let pdf_doc = app.editor.active_mut().unwrap();
    pdf_doc.path = Some(root.join("other.pdf"));
    pdf_doc.file_view = Some(inlay_editor::FileView::Preview(
        inlay_editor::FilePreview::Pdf,
    ));
    app.preview.pdf.scroll = 120.0;
    assert!(
        !app.breadcrumb_scrolled(),
        "未绑定当前文档的残留 PDF 滚动量不应触发阴影"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：多根目录工作区（附加目录）内文件逐段可点击；切换语言后立即清除旧语言符号。
#[test]
fn extra_folder_crumbs_and_language_switch_clear_stale_symbols() {
    let dir = sample_folder("breadcrumb-extra-root");
    let extra = sample_folder("breadcrumb-extra-lib");
    std::fs::create_dir_all(extra.join("pkg")).unwrap();
    let util = extra.join("pkg/util.rs");
    std::fs::write(&util, "pub fn helper() {}\n").unwrap();

    let mut app = app_with(&dir, false);
    app.add_folder(&extra);
    let extra_canon = extra.canonicalize().unwrap();
    app.open_path(&extra_canon.join("pkg/util.rs"));
    paint(&mut app);

    let names: Vec<String> = app.crumbs().into_iter().map(|c| c.name).collect();
    let extra_name = extra_canon
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(names, [extra_name.as_str(), "pkg", "util.rs"]);
    assert!(app.breadcrumb_symbols().is_some_and(|s| s.len() == 1));

    // 手动切换为纯文本后，不应继续返回旧 Rust 语言的缓存符号。
    app.editor.active_mut().unwrap().set_language("");
    assert_eq!(app.breadcrumb_symbols(), None);
    paint(&mut app);
    assert!(
        !app.hits
            .crumbs
            .iter()
            .any(|(_, t)| matches!(t, BreadcrumbTarget::Symbol(_)))
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&extra);
}

/// 回归：两段路径窄屏截短不虚构中间「…」，极窄窗格下带符号路径优雅退化；双窗格 JSON 键路径不互相驱逐缓存。
#[test]
fn narrow_two_segment_path_and_multi_pane_json_key_path() {
    let dir = sample_folder("breadcrumb-narrow-json");
    let long_dir = dir.join("very_long_directory_name_for_narrow_test");
    std::fs::create_dir_all(&long_dir).unwrap();
    let txt = long_dir.join("notes.txt");
    std::fs::write(&txt, "hello\n").unwrap();
    let py = long_dir.join("demo.py");
    std::fs::write(
        &py,
        "class VeryLongClassName:\n    def very_long_method_name(self):\n        return 1\n",
    )
    .unwrap();
    let json_a = dir.join("a.json");
    let json_b = dir.join("b.json");
    std::fs::write(&json_a, "{\n  \"alpha\": {\n    \"one\": 1\n  }\n}\n").unwrap();
    std::fs::write(&json_b, "{\n  \"beta\": {\n    \"two\": 2\n  }\n}\n").unwrap();

    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    // 两段路径（目录 + 文件名）窄屏截短时，目录段与文件段之间不应虚构多余的「…」。
    let mid = offscreen(&app, (240.0, 420.0), SCALE);
    app.frame.renderer = Some(mid);
    app.measure_fonts();
    app.panels.sidebar.visible = false;
    app.open_path(&root.join("very_long_directory_name_for_narrow_test/notes.txt"));
    paint(&mut app);
    assert_eq!(app.hits.crumbs.len(), 2);
    let gap = app.hits.crumbs[1].0.x - app.hits.crumbs[0].0.right();
    assert!(
        gap < 20.0,
        "两段路径之间不应出现多余省略号段，实测间距={gap}"
    );

    // 极窄窗格下带深层符号时优先保住可读路径并隐藏符号，避免满屏省略号。
    let tiny = offscreen(&app, (160.0, 420.0), SCALE);
    app.frame.renderer = Some(tiny);
    app.measure_fonts();
    app.open_path(&root.join("very_long_directory_name_for_narrow_test/demo.py"));
    let pos = app.editor.active().unwrap().text().line_start(2) + 8;
    app.select(pos, pos);
    paint(&mut app);
    let bar = app.layout.breadcrumb;
    for &(rect, _) in &app.hits.crumbs {
        assert!(rect.x >= bar.x && rect.right() <= bar.right() + 0.5);
    }
    assert!(
        !app.hits
            .crumbs
            .iter()
            .any(|(_, t)| matches!(t, BreadcrumbTarget::Symbol(_))),
        "极窄窗格应优雅隐藏符号以保住可读路径"
    );

    // 双窗格同时打开两个 JSON 文件，各自键路径独立缓存不互相覆盖。
    let wide = offscreen(&app, (1100.0, 600.0), SCALE);
    app.frame.renderer = Some(wide);
    app.measure_fonts();
    app.open_path(&root.join("a.json"));
    let pos_a = app.editor.active().unwrap().text().line_start(2) + 11;
    app.select(pos_a, pos_a);
    app.run_action(crate::keymap::Action::SplitRight);
    app.open_path(&root.join("b.json"));
    let pos_b = app.editor.active().unwrap().text().line_start(2) + 11;
    app.select(pos_b, pos_b);
    paint(&mut app);

    assert_eq!(app.key_path().as_deref(), Some("beta.two"));
    let other = app.background_panes()[0];
    let left_key = app.with_pane(other, |app| app.key_path());
    assert_eq!(left_key.as_deref(), Some("alpha.one"));
    assert_eq!(app.key_path.cache.len(), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：配置文件热重载（`adopt_config`）切换 `editor.breadcrumbs` 时触发布局重排并立即同步符号。
#[test]
fn adopt_config_hot_reloads_breadcrumbs_and_syncs_symbols() {
    let dir = sample_folder("breadcrumb-adopt");
    let demo = dir.join("demo.rs");
    std::fs::write(&demo, "fn alpha() {}\n").unwrap();

    let mut app = app_with(&dir, false);
    app.panels.outline.open = false;
    let mut off = app.config.clone();
    off.breadcrumbs = Some(false);
    app.adopt_config(off);
    app.open_path(&demo.canonicalize().unwrap());
    paint(&mut app);
    assert_eq!(app.layout.breadcrumb.h, 0.0);
    assert_eq!(app.breadcrumb_symbols(), None);

    let mut on = app.config.clone();
    on.breadcrumbs = Some(true);
    app.adopt_config(on);
    assert_eq!(app.layout.breadcrumb.h, crate::theme::BREADCRUMB_HEIGHT);
    assert!(
        app.breadcrumb_symbols().is_some_and(|s| s.len() == 1),
        "热重载开启路径导航栏后应立即同步符号"
    );

    let mut off_again = app.config.clone();
    off_again.breadcrumbs = Some(false);
    app.adopt_config(off_again);
    assert_eq!(app.layout.breadcrumb.h, 0.0);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：共享符号缓存与大纲复用、编辑防抖、LSP 覆盖与后台窗格重绘、旧下标/旧文档保护、
/// 以及关闭标签与关闭路径栏时的缓存回收和同文件分屏键路径防抖动。
#[test]
fn breadcrumb_symbols_debounce_lsp_eviction_and_same_file_split_key_path() {
    use crate::app::input::context_menu::MenuCommand;
    use crate::app::workspace::outline::OUTLINE_DELAY;
    use inlay_lsp::{DocumentSymbol, Position, PositionEncoding, Range};

    let dir = sample_folder("breadcrumb-symbol-lifecycle");
    let rs_a = dir.join("a.rs");
    let rs_b = dir.join("b.rs");
    let json = dir.join("cfg.json");
    std::fs::write(&rs_a, "fn alpha() {\n    let x = 1;\n}\n").unwrap();
    std::fs::write(&rs_b, "fn beta() {}\n").unwrap();
    std::fs::write(
        &json,
        "{\n  \"first\": {\n    \"a\": 1\n  },\n  \"second\": {\n    \"b\": 2\n  }\n}\n",
    )
    .unwrap();

    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    app.open_path(&root.join("a.rs"));
    app.run_action(crate::keymap::Action::ShowOutline);
    paint(&mut app);

    // 面包屑与大纲共用同一份符号缓存。
    let id_a = app.editor.active().unwrap().id;
    assert_eq!(app.breadcrumb_symbols().unwrap().len(), 1);
    assert_eq!(app.panels.outline.items.len(), 1);
    assert_eq!(app.panels.outline.items[0].name, "alpha");

    // 编辑文档后按 `OUTLINE_DELAY` 防抖，未到时不立即重算，到期后更新。
    app.go_to(0, 0, 0);
    app.run(inlay_editor::Command::Insert("fn added() {}\n".into()));
    let now = std::time::Instant::now();
    let due = app.sync_breadcrumb_symbols(now);
    assert!(due.is_some_and(|t| t > now), "同语言编辑应进入防抖等待");
    assert_eq!(app.breadcrumb_symbols().unwrap().len(), 1);
    assert_eq!(app.sync_breadcrumb_symbols(now + OUTLINE_DELAY), None);
    assert_eq!(app.breadcrumb_symbols().unwrap().len(), 2);

    // LSP 符号覆盖本地词法缓存；若在下一帧重绘前点击旧符号下标则安全忽略，且编辑 LSP 文档也走防抖。
    let pos = app.editor.active().unwrap().text().line_start(1);
    app.select(pos, pos);
    paint(&mut app);
    let old_sym_idx = app
        .hits
        .crumbs
        .iter()
        .find_map(|&(_, t)| match t {
            BreadcrumbTarget::Symbol(i) => Some(i),
            BreadcrumbTarget::Path(_) => None,
        })
        .expect("应有符号段命中");
    let doc_a = app.editor.active_mut().unwrap();
    doc_a.attach_lsp(1, PositionEncoding::Utf16, inlay_lsp::SyncKind::Full);
    let rev_a = doc_a.revision;
    let lsp_sym = |name: &str, line: usize| DocumentSymbol {
        name: name.to_owned(),
        kind: 12,
        range: Range {
            start: Position { line, character: 0 },
            end: Position { line, character: 5 },
        },
        selection: Range {
            start: Position { line, character: 0 },
            end: Position { line, character: 5 },
        },
        children: Vec::new(),
    };
    app.accept_lsp_symbols(
        id_a,
        rev_a,
        PositionEncoding::Utf16,
        vec![lsp_sym("LspFirst", 0), lsp_sym("LspSecond", 1)],
    );
    assert_eq!(app.breadcrumb_symbols().unwrap()[0].name, "LspFirst");
    // 在下一帧重绘前直接用旧下标打开菜单，应被版本校验拦住。
    app.open_symbol_crumb_menu(old_sym_idx);
    assert!(
        app.popup().is_none(),
        "符号列表被异步替换后、下一帧重绘前不应按旧下标弹出菜单"
    );

    // LSP 符号已同步后编辑文档，仍应按防抖等待而非立即词法重算。
    paint(&mut app);
    app.go_to(0, 0, 0);
    app.run(inlay_editor::Command::Insert(" ".into()));
    let now = std::time::Instant::now();
    assert!(
        app.sync_breadcrumb_symbols(now).is_some(),
        "编辑已挂 LSP 的文档时不应跳过防抖"
    );

    // `run_breadcrumb_symbol_command` 带有旧文档保护：切到别的文档后执行旧文档跳转命令应忽略。
    let stale_items = app.breadcrumb_symbols().unwrap().to_vec();
    app.open_path(&root.join("b.rs"));
    app.go_to(0, 0, 0);
    app.run_breadcrumb_symbol_command(id_a, &stale_items, MenuCommand::JumpToBreadcrumbSymbol(1));
    assert_eq!(app.editor.active().unwrap().selection.head, 0);

    // 后台分屏窗格的文档收到 LSP 符号时应请求重绘。
    app.run_action(crate::keymap::Action::SplitRight);
    app.open_path(&root.join("a.rs"));
    let other_pane = app.background_panes()[0];
    app.focus_pane(other_pane);
    app.open_path(&root.join("b.rs"));
    paint(&mut app);
    let rev_a_bg = app.editor.document(id_a).unwrap().revision;
    app.frame.dirty = false;
    app.accept_lsp_symbols(
        id_a,
        rev_a_bg,
        PositionEncoding::Utf16,
        vec![lsp_sym("BgLsp", 0)],
    );
    assert!(app.frame.dirty, "后台窗格收到 LSP 符号后应请求重绘");

    // 同一 JSON 文件在两个分屏窗格停在不同光标位置时，各自缓存键路径且不互相覆盖。
    app.open_path(&root.join("cfg.json"));
    let p1 = app.editor.active().unwrap().text().line_start(2) + 6;
    app.select(p1, p1);
    let right_pane = app.background_panes()[0];
    app.focus_pane(right_pane);
    app.open_path(&root.join("cfg.json"));
    let p2 = app.editor.active().unwrap().text().line_start(5) + 6;
    app.select(p2, p2);
    paint(&mut app);
    assert_eq!(app.key_path().as_deref(), Some("second.b"));
    let left_pane = app.background_panes()[0];
    assert_eq!(
        app.with_pane(left_pane, |app| app.key_path()).as_deref(),
        Some("first.a")
    );
    assert_eq!(
        app.key_path.cache.len(),
        2,
        "同文件在双窗格不同光标处应保留两份独立缓存"
    );

    // 关闭路径导航栏后关闭文档，仍会回收已关闭文档的 `key_path` 与符号缓存。
    app.config.breadcrumbs = Some(false);
    let ids: Vec<_> = app.editor.documents.iter().map(|d| d.id).collect();
    for id in ids {
        app.editor.close_everywhere(id);
    }
    app.sync_breadcrumb_symbols(std::time::Instant::now());
    assert!(app.key_path.cache.is_empty());
    assert!(app.key_path.scans.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：展开前台窗格模式下点击后台窗格面包屑松手展开后菜单随之对齐；
/// 窄窗格舍弃 `key_path` 时保留完整路径而非压缩路径；分栏预览下新建终端尺寸取整窗格。
#[test]
fn expanded_pane_realigns_breadcrumb_popup_and_split_terminal_size_uses_full_pane() {
    let dir = sample_folder("breadcrumb-expanded-pane");
    let file_a = dir.join("alpha/one.rs");
    let file_b = dir.join("beta/two.rs");
    let md = dir.join("doc.md");
    std::fs::create_dir_all(file_a.parent().unwrap()).unwrap();
    std::fs::create_dir_all(file_b.parent().unwrap()).unwrap();
    std::fs::write(&file_a, "fn one() {}\n").unwrap();
    std::fs::write(&file_b, "fn two() {}\n").unwrap();
    std::fs::write(&md, "# Title\n\nBody\n").unwrap();

    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    app.panels.sidebar.visible = false;
    app.open_path(&root.join("alpha/one.rs"));
    app.run_action(crate::keymap::Action::SplitRight);
    app.open_path(&root.join("beta/two.rs"));
    app.toggle_expanded_pane();
    assert!(app.editor.panes.expanded);
    paint(&mut app);

    // 展开模式下切回左窗格，此时右窗格被压缩在右侧。
    let left_pane = app.background_panes()[0];
    app.focus_pane(left_pane);
    paint(&mut app);
    let right_pane = app.background_panes()[0];
    let bg_hit = app.with_pane(right_pane, |app| {
        app.hits
            .crumbs
            .iter()
            .copied()
            .find(|(_, t)| *t == BreadcrumbTarget::Path(0))
            .map(|(r, _)| r)
    });
    let compressed_rect = bg_hit.expect("后台压缩窗格应有可点击面包屑段");

    // 模拟真实点击（按下在压缩坐标处打开自绘菜单，松手结束 pane hold 并展开右窗格）。
    let cx = compressed_rect.x + compressed_rect.w / 2.0;
    let cy = compressed_rect.y + compressed_rect.h / 2.0;
    app.on_mouse_move(cx, cy);
    app.on_mouse_down(winit::event::MouseButton::Left);
    assert!(app.popup().is_some());
    app.on_mouse_up(winit::event::MouseButton::Left);
    paint(&mut app);

    let expanded_rect = app
        .hits
        .crumbs
        .iter()
        .copied()
        .find(|(_, t)| *t == BreadcrumbTarget::Path(0))
        .expect("展开后的右窗格应有第 0 段面包屑")
        .0;
    assert!(
        (expanded_rect.x - compressed_rect.x).abs() > 40.0,
        "展开后右窗格面包屑横坐标应显著左移：{compressed_rect:?} -> {expanded_rect:?}"
    );
    let popup = app.popup().expect("松手后菜单仍保持打开");
    assert!(
        (popup.at.0 - expanded_rect.x).abs() < 1.0,
        "自绘菜单锚点应重对齐到展开后的面包屑位置：{:?} vs {expanded_rect:?}",
        popup.at
    );
    app.dismiss_popup();
    app.toggle_expanded_pane();
    if let Some(i) = app.editor.active {
        app.close_tab(i);
    }

    // 分栏预览（含预览在上方）下新建编辑器终端的初始网格尺寸应与整窗格尺寸一致。
    let wide = offscreen(&app, (1000.0, 700.0), SCALE);
    app.frame.renderer = Some(wide);
    app.measure_fonts();
    app.open_path(&root.join("doc.md"));
    app.set_preview_mode(inlay_editor::PreviewMode::Source);
    app.relayout();
    let full_size = app.editor_terminal_size();

    app.config.split_preview_position = Some(inlay_config::SplitPosition::Top);
    app.set_preview_mode(inlay_editor::PreviewMode::Split);
    app.relayout();
    assert!(app.layout.split.h > 0.0);
    assert_eq!(
        app.editor_terminal_size(),
        full_size,
        "上下分栏预览下新建终端应使用整窗格尺寸而非半高编辑区"
    );

    app.config.split_preview_position = Some(inlay_config::SplitPosition::Left);
    app.relayout();
    assert!(app.layout.split.w > 0.0);
    assert_eq!(
        app.editor_terminal_size(),
        full_size,
        "左右分栏预览下新建终端应使用整窗格尺寸而非半宽编辑区"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
