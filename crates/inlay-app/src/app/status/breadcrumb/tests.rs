//! 顶部路径导航栏的测试：点击路径段列出的目录、项数过多时的截断、符号祖先链与同级符号。

use super::*;

#[test]
fn huge_folders_are_cut_short_with_a_note() {
    let dir = std::env::temp_dir().join(format!("inlay-folder-menu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..FOLDER_MENU_MAX + 5 {
        std::fs::write(dir.join(format!("f{i:04}.txt")), "").unwrap();
    }

    let entries = folder_entries(&dir, &dir.join("f0000.txt"));
    let items = entries
        .iter()
        .filter(|e| matches!(e, FolderEntry::Item { .. }))
        .count();
    assert_eq!(items, FOLDER_MENU_MAX);
    assert_eq!(
        entries.last(),
        Some(&FolderEntry::Note("还有 5 项未列出".to_owned()))
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn symbol_path_and_siblings_handle_nesting_and_boundaries() {
    use inlay_editor::symbols::SymbolKind;

    let sym = |name: &str, kind: SymbolKind, line: usize, depth: usize| Symbol {
        name: name.to_owned(),
        kind,
        line,
        col: 0,
        container: None,
        depth,
        heading: 0,
    };
    let items = vec![
        sym("Alpha", SymbolKind::Type, 1, 0),
        sym("foo", SymbolKind::Method, 2, 1),
        sym("inner", SymbolKind::Function, 4, 2),
        sym("bar", SymbolKind::Method, 8, 1),
        sym("Beta", SymbolKind::Type, 15, 0),
        sym("baz", SymbolKind::Method, 16, 1),
    ];

    assert_eq!(symbol_path(&[], 0), Vec::<usize>::new());
    assert_eq!(symbol_path(&items, 0), Vec::<usize>::new());
    assert_eq!(symbol_path(&items, 1), vec![0]);
    assert_eq!(symbol_path(&items, 5), vec![0, 1, 2]);
    assert_eq!(symbol_path(&items, 9), vec![0, 3]);
    assert_eq!(symbol_path(&items, 16), vec![4, 5]);

    // 顶层同级：Alpha、Beta。
    assert_eq!(sibling_symbols(&items, 0), vec![0, 4]);
    assert_eq!(sibling_symbols(&items, 4), vec![0, 4]);
    // Alpha 下的方法同级：foo、bar。
    assert_eq!(sibling_symbols(&items, 1), vec![1, 3]);
    assert_eq!(sibling_symbols(&items, 3), vec![1, 3]);
    // foo 下的内层函数：只有自身。
    assert_eq!(sibling_symbols(&items, 2), vec![2]);
    // Beta 下的方法：只有 baz。
    assert_eq!(sibling_symbols(&items, 5), vec![5]);
    // 越界下标安全返回空。
    assert_eq!(sibling_symbols(&items, 99), Vec::<usize>::new());

    // 深度跳跃时，不能把中间节点的子节点误判为更外层节点的同级符号。
    let skipped = vec![
        sym("Mod", SymbolKind::Module, 0, 0),
        sym("direct_deep", SymbolKind::Function, 2, 2),
        sym("Struct", SymbolKind::Type, 4, 1),
        sym("method", SymbolKind::Method, 5, 2),
    ];
    assert_eq!(sibling_symbols(&skipped, 1), vec![1, 2]);
    assert_eq!(sibling_symbols(&skipped, 3), vec![3]);
}

#[test]
fn crumb_folder_always_resolves_parent_for_dir_and_file() {
    let dir = Path::new("/workspace/explore/detect");
    let file = Path::new("/workspace/explore/detect/demo.py");
    assert_eq!(crumb_folder(dir), Some(Path::new("/workspace/explore")));
    assert_eq!(
        crumb_folder(file),
        Some(Path::new("/workspace/explore/detect"))
    );
    assert_eq!(crumb_folder(Path::new("/")), None);

    // 远端路径不能越过远端根目录逃逸到本地虚拟路径前缀。
    let target = inlay_backend::Target::new("demo-host").unwrap();
    let remote_root = inlay_backend::virtual_path(&target, b"/");
    let remote_sub = inlay_backend::virtual_path(&target, b"/etc/hosts");
    assert_eq!(crumb_folder(&remote_root), None);
    assert!(crumb_folder(&remote_sub).is_some_and(inlay_backend::is_remote));
}

#[test]
fn symbol_display_name_formats_markdown_headings_and_plain_symbols() {
    use inlay_editor::symbols::SymbolKind;

    let heading = Symbol {
        name: "Section".to_owned(),
        kind: SymbolKind::Heading,
        line: 0,
        col: 0,
        container: None,
        depth: 1,
        heading: 2,
    };
    let func = Symbol {
        name: "compute".to_owned(),
        kind: SymbolKind::Function,
        line: 3,
        col: 0,
        container: None,
        depth: 0,
        heading: 0,
    };
    assert_eq!(symbol_display_name(&heading), "## Section");
    assert_eq!(symbol_display_name(&func), "compute");
}

#[test]
fn crumb_clickable_rejects_untitled_and_filesystem_or_remote_roots() {
    let untitled = Crumb {
        name: "未命名".to_owned(),
        path: None,
    };
    let fs_root = Crumb {
        name: "/".to_owned(),
        path: Some(PathBuf::from("/")),
    };
    let target = inlay_backend::Target::new("demo-host").unwrap();
    let remote_root = Crumb {
        name: "/".to_owned(),
        path: Some(inlay_backend::virtual_path(&target, b"/")),
    };
    let file = Crumb {
        name: "main.rs".to_owned(),
        path: Some(PathBuf::from("/workspace/src/main.rs")),
    };
    assert!(!untitled.clickable());
    assert!(!fs_root.clickable());
    assert!(!remote_root.clickable());
    assert!(file.clickable());
}
