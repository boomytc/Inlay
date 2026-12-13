//! 语言服务器会话管理中独立函数的测试。用到符号链接，只在 Unix 上编译。

use super::*;

/// 主目录是符号链接时同时给出链接写法和真实路径；不是链接时只有一种写法。
#[test]
fn home_spellings_include_the_real_path_of_a_linked_home() {
    let dir = std::env::temp_dir().join(format!("inlay-lsp-home-spellings-{}", std::process::id()));
    let real = dir.join("real-home");
    let link = dir.join("home");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let real = inlay_config::files::canonicalize(&real).unwrap();
    assert_eq!(home_spellings(Some(link.clone())), [link, real.clone()]);
    assert_eq!(home_spellings(Some(real.clone())), [real]);
    assert!(home_spellings(None).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn previous_probe_cannot_consume_a_new_request_for_the_same_document() {
    let mut editor = inlay_editor::Editor::default();
    let path = PathBuf::from("/p/main.rs");
    let at = editor.open_pending(&path);
    let id = editor.documents[at].id;
    let mut app = App::for_test(editor, inlay_config::Config::default());
    app.lsp.pending.insert(id, (path.clone(), "rust", 2));
    app.lsp_probed(Probe {
        request: 1,
        id,
        path,
        language: "rust",
        folder: None,
        configured: None,
        start: true,
        servers: vec![],
    });
    assert_eq!(app.lsp.pending.get(&id).unwrap().2, 2);
    assert!(!app.lsp.probes.contains_key(&id));
}
