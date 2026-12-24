//! 侧栏搜索结果以树形显示：标题行的切换按钮、按目录排成的各行、目录的折叠和按键、目录行上的
//! 移除、替换和菜单。

use super::*;
use crate::app::input::context_menu::{MenuCommand, MenuTarget};

/// 一个有几级目录的文件夹，「config」出现在：`Cargo.toml`、`src/main.rs`、`src/config.rs`、
/// `src/app/deep/settings.rs`（`app` 只有一个子目录，与 `deep` 合成一行）、`docs/guide.md`。
fn tree_folder(name: &str) -> PathBuf {
    let dir = search_folder(name);
    std::fs::create_dir_all(dir.join("src/app/deep")).unwrap();
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(
        dir.join("src/app/deep/settings.rs"),
        "use crate::config;\nfn read() { config::load_config(); }\n",
    )
    .unwrap();
    std::fs::write(dir.join("docs/guide.md"), "Edit the config file.\n").unwrap();
    dir
}

/// 打开 `dir`，在侧栏搜索「config」并等搜完。
fn searched(dir: &Path) -> App {
    let mut app = app_with(dir, false);
    paint(&mut app);
    app.open_global_search(false);
    app.edit_field(|f| f.insert("config"));
    app.run_global_search();
    finish_search(&mut app);
    app
}

/// 各结果行写成文字：目录是 `名字/`，文件是文件名，匹配是 `·`；前面按层数缩进两格。
fn outline(app: &App) -> Vec<String> {
    let g = &app.panels.global;
    (g.rows().iter())
        .map(|&row| {
            let indent = "  ".repeat(g.row_depth(row));
            let text = match row {
                ResultRow::Dir(d) => format!("{}/", g.dir(d).unwrap().label),
                ResultRow::File(f) => {
                    let path = &g.engine.results[f].path;
                    path.file_name().unwrap().to_string_lossy().into_owned()
                }
                ResultRow::Match(..) => "·".to_owned(),
                ResultRow::More(_) => "…".to_owned(),
            };
            format!("{indent}{text}")
        })
        .collect()
}

/// 结果行里写着 `text`（见 [`outline`]，不含缩进）的第一行。
fn row_named(app: &App, text: &str) -> usize {
    outline(app)
        .iter()
        .position(|t| t.trim_start() == text)
        .unwrap_or_else(|| panic!("没有 {text}：{:?}", outline(app)))
}

/// 目录行上的「从结果中移除」移除其中的各个文件，「全部替换」替换其中的各个文件；右键菜单没有
/// 「打开」，其余同文件行。
#[test]
fn directory_rows_dismiss_replace_and_offer_a_menu() {
    let dir = tree_folder("search-tree-rows");
    let mut app = searched(&dir);
    app.toggle_search_tree();
    let root = inlay_config::files::canonicalize(&dir).unwrap();

    let docs = row_named(&app, "docs/");
    let rect = app.result_row_rect(docs);
    right_click(&mut app, (rect.x + 60.0, rect.y + rect.h / 2.0));
    assert_eq!(
        app.overlays.context_menu.as_ref().map(|m| m.target.clone()),
        Some(MenuTarget::SearchResult(root.join("docs"), None))
    );
    let commands: Vec<MenuCommand> = menu_commands(&app).into_iter().map(|(c, _)| c).collect();
    assert_eq!(
        commands,
        [
            MenuCommand::CopyPath,
            MenuCommand::CopyRelativePath,
            MenuCommand::CopyFileName,
            MenuCommand::RevealInTree,
            MenuCommand::DismissResult,
        ]
    );
    app.overlays.context_menu = None;

    app.dismiss_row(docs);
    assert!(!outline(&app).iter().any(|t| t.trim_start() == "guide.md"));

    app.panels.global.replace_open = true;
    app.panels.global.replace.set_text("setting");
    let deep = row_named(&app, "app/deep/");
    app.press_row_action(deep, crate::layout::RowAction::Replace);
    super::confirm_direct_replacement(&mut app);
    let text = std::fs::read_to_string(root.join("src/app/deep/settings.rs")).unwrap();
    assert!(
        !text.contains("config") && text.contains("setting::load_setting"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 树形结果中选中目录行后，F4 按树显示顺序进入该目录第一处匹配，Shift+F4 回到该目录之前的
/// 上一处匹配；自动展开目标所需折叠与渐进截断，同时保留无关分组的折叠和截断状态。
#[test]
fn tree_f4_and_shift_f4_follow_display_order_from_dirs_through_folds_and_truncation() {
    let dir = sample_folder("search-tree-f4");
    std::fs::create_dir_all(dir.join("alpha")).unwrap();
    std::fs::create_dir_all(dir.join("beta/sub")).unwrap();

    let a1 = dir.join("alpha/a1.txt");
    let a2 = dir.join("alpha/a2.txt");
    let b1 = dir.join("beta/sub/b1.txt");
    let root_file = dir.join("root.txt");

    std::fs::write(&a1, "a1 needle 0\na1 needle 1\n").unwrap();
    let a2_body: String = (0..12).map(|i| format!("a2 needle {i}\n")).collect();
    std::fs::write(&a2, a2_body).unwrap();
    std::fs::write(&b1, "b1 needle 0\nb1 needle 1\n").unwrap();
    std::fs::write(&root_file, "root needle 0\n").unwrap();

    let mut app = app_with(&root_file, true);
    app.state.search_tree = true;
    app.panels.sidebar.view = SidebarView::Search;
    app.panels.global.query.set_text("needle");
    app.run_global_search();
    finish_search(&mut app);
    paint(&mut app);
    assert!(app.panels.global.tree.is_some());

    let a2_idx = app
        .panels
        .global
        .engine
        .results
        .iter()
        .position(|r| r.path.ends_with("a2.txt"))
        .unwrap();
    let b1_idx = app
        .panels
        .global
        .engine
        .results
        .iter()
        .position(|r| r.path.ends_with("b1.txt"))
        .unwrap();
    let root_idx = app
        .panels
        .global
        .engine
        .results
        .iter()
        .position(|r| r.path.ends_with("root.txt"))
        .unwrap();
    let a2_canon = app.panels.global.engine.results[a2_idx].path.clone();
    let b1_canon = app.panels.global.engine.results[b1_idx].path.clone();
    let root_canon = app.panels.global.engine.results[root_idx].path.clone();

    // 确认 a2.txt（12 条 > 10）处于渐进截断状态。
    assert!(app.panels.global.rows().contains(&ResultRow::More(a2_idx)));

    // 折叠 beta/sub 目录并选中该目录行，按 F4 应按显示顺序进入 beta/sub/b1.txt 第 0 处匹配，
    // 且不意外展开 alpha/a2.txt 的渐进截断。
    let beta_row = row_named(&app, "beta/sub/");
    app.fold_result_row(beta_row, true, true);
    app.panels.global.select_row(beta_row);
    app.next_result(false);
    assert_eq!(
        app.panels.global.selected,
        Some((b1_canon.clone(), Some(0)))
    );
    assert!(
        app.panels.global.rows().contains(&ResultRow::More(a2_idx)),
        "进入 beta 目录不应展开无关的 alpha/a2.txt"
    );

    // 重新折叠 beta/sub 并选中它，按 Shift+F4 应退到显示顺序中它前面的 alpha/a2.txt 最后一处
    // 匹配（第 11 条），自动展开 a2 截断，同时保持 beta/sub 折叠。
    let beta_row = row_named(&app, "beta/sub/");
    app.fold_result_row(beta_row, true, true);
    app.panels.global.select_row(beta_row);
    app.next_result(true);
    assert_eq!(
        app.panels.global.selected,
        Some((a2_canon.clone(), Some(11)))
    );
    assert!(!app.panels.global.rows().contains(&ResultRow::More(a2_idx)));
    assert!(app.result_row_collapsed(row_named(&app, "beta/sub/")));

    // 重新截断 a2，验证选中 More 行时 F4 进入第 5 条并展开，Shift+F4 回到第 4 条且不展开。
    app.panels.global.expanded_files.clear();
    app.panels.global.rebuild_rows();
    let more_idx = app
        .panels
        .global
        .rows()
        .iter()
        .position(|&r| r == ResultRow::More(a2_idx))
        .unwrap();
    app.panels.global.select_row(more_idx);
    app.next_result(true);
    assert_eq!(
        app.panels.global.selected,
        Some((a2_canon.clone(), Some(4)))
    );
    assert!(app.panels.global.rows().contains(&ResultRow::More(a2_idx)));

    let more_idx = app
        .panels
        .global
        .rows()
        .iter()
        .position(|&r| r == ResultRow::More(a2_idx))
        .unwrap();
    app.panels.global.select_row(more_idx);
    app.next_result(false);
    assert_eq!(app.panels.global.selected, Some((a2_canon, Some(5))));
    assert!(!app.panels.global.rows().contains(&ResultRow::More(a2_idx)));

    // 选中树中第一个目录 alpha/ 后按 Shift+F4，应按显示顺序绕回到最后的 root.txt 第 0 处匹配。
    let alpha_row = row_named(&app, "alpha/");
    app.panels.global.select_row(alpha_row);
    app.next_result(true);
    assert_eq!(app.panels.global.selected, Some((root_canon, Some(0))));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn directory_review_is_scoped_and_cancel_never_writes_files() {
    use crate::app::input::context_menu::MenuCommand::Choice;
    use winit::keyboard::{Key, NamedKey};
    let dir = tree_folder("search-tree-review");
    let mut app = searched(&dir);
    app.open_path(&dir.join("src/main.rs"));
    app.toggle_search_tree();
    app.panels.global.replace_open = true;
    app.panels.global.replace.set_text("");
    app.relayout();
    paint(&mut app);
    let src = row_named(&app, "src/");
    let button = app.result_actions(src).0.unwrap();
    let point = (button.x + button.w / 2.0, button.y + button.h / 2.0);
    let before = std::fs::read(dir.join("src/config.rs")).unwrap();
    click(&mut app, point);
    let alert = app.overlays.alert.as_ref().unwrap();
    assert!(
        alert.message.contains("删除")
            && alert.message.contains("3 个文件")
            && alert.message.contains("10 处"),
        "{:?}",
        alert.message
    );
    assert!(
        alert.detail.contains("src/") && alert.detail.contains("2 个未打开"),
        "{:?}",
        alert.detail
    );
    assert!(alert.buttons[1].title.contains("删除"));
    shoot_if_asked(&mut app, "search-dir-confirm");
    assert!(app.alert_key(&Key::Named(NamedKey::Escape), false));
    assert!(app.overlays.alert.is_none());
    assert_eq!(std::fs::read(dir.join("src/config.rs")).unwrap(), before);
    assert!(!app.editor.documents.iter().any(|d| d.is_dirty()));

    let r = app.result_row_rect(src);
    right_click(&mut app, (r.x + 40.0, r.y + r.h / 2.0));
    assert!(
        menu_commands(&app)
            .iter()
            .any(|(cmd, _)| *cmd == MenuCommand::ReplaceDirResults)
    );
    app.run_menu_command(MenuCommand::ReplaceDirResults);
    assert!(app.alert_key(&Key::Named(NamedKey::Enter), false));
    assert!(app.overlays.context_menu.is_some());
    app.run_menu_command(Choice(0));
    let edited: Vec<_> = app
        .editor
        .documents
        .iter()
        .filter(|d| d.is_dirty())
        .collect();
    assert_eq!(edited.len(), 3);
    for doc in edited {
        assert!(doc.path.as_ref().unwrap().starts_with(dir.join("src")));
        assert!(
            !doc.text()
                .substring(0, 1000)
                .to_lowercase()
                .contains("config")
        );
    }
    assert_eq!(std::fs::read(dir.join("src/config.rs")).unwrap(), before);
    app.undo_batch();
    assert!(!app.editor.documents.iter().any(|d| d.is_dirty()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn file_confirmation_cannot_change_scope_or_write_after_document_closes() {
    let dir = tree_folder("search-tree-closed");
    let mut app = searched(&dir);
    app.toggle_search_tree();
    app.open_path(&dir.join("src/config.rs"));
    app.panels.global.replace_open = true;
    app.panels.global.replace.set_text("setting");
    let file = row_named(&app, "config.rs");
    let before = std::fs::read(dir.join("src/config.rs")).unwrap();
    app.press_row_action(file, RowAction::Replace);
    let alert = app.overlays.alert.as_ref().unwrap();
    assert!(
        alert.detail.contains("src/config.rs") && alert.detail.contains("不会直接写入磁盘"),
        "{:?}",
        alert.detail
    );
    assert!(alert.message.contains("1 个文件") && alert.message.contains("4 处"));
    app.discard_tab(app.editor.active().unwrap().id);
    super::confirm_direct_replacement(&mut app);
    assert_eq!(std::fs::read(dir.join("src/config.rs")).unwrap(), before);
    app.press_row_action(row_named(&app, "config.rs"), RowAction::Replace);
    super::confirm_direct_replacement(&mut app);
    assert_ne!(std::fs::read(dir.join("src/config.rs")).unwrap(), before);
    assert!(
        std::fs::read_to_string(dir.join("src/main.rs"))
            .unwrap()
            .contains("config")
    );
    std::fs::remove_dir_all(dir).unwrap();
}
