//! 导出与导入设置的测试。

use super::*;

/// 返回本测试独用的空目录。
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("inlay-transfer-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn exporting_copies_the_config_file_with_its_comments() {
    let dir = scratch("export");
    let config = dir.join("config.json");
    let to = dir.join("exported.json");
    let text = "{\n  // 字号\n  \"editor\": { \"size\": 15 }\n}\n";
    std::fs::write(&config, text).unwrap();
    export_config(&config, &to).unwrap();
    assert_eq!(std::fs::read_to_string(&to).unwrap(), text);

    // 没有配置文件：导出的文件为空对象，导入后全部为默认值。
    std::fs::remove_file(&config).unwrap();
    export_config(&config, &to).unwrap();
    assert_eq!(
        Config::parse(&std::fs::read_to_string(&to).unwrap()).0,
        Config::default()
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn importing_replaces_the_config_file_and_keeps_a_backup() {
    let dir = scratch("import");
    let config = dir.join("config.json");
    let from = dir.join("settings.json");
    let old = "{\"editor\":{\"size\":13}}\n";
    let new = "{\n  // 字号\n  \"editor\": { \"size\": 15, \"unknown\": 1 },\n}\n";
    std::fs::write(&config, old).unwrap();
    std::fs::write(&from, new).unwrap();

    let imported = import_config(&from, &config).unwrap();
    assert_eq!(imported.config.editor_size, Some(15.0));
    assert_eq!(imported.problems.len(), 1, "{:?}", imported.problems);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), new);
    let backup = imported.backup.unwrap();
    assert_eq!(backup, dir.join("config.json.bak"));
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), old);

    // 原来没有配置文件时不另存。
    std::fs::remove_file(&config).unwrap();
    std::fs::remove_file(&backup).unwrap();
    assert_eq!(import_config(&from, &config).unwrap().backup, None);
    assert!(!backup.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_that_is_not_a_json_object_is_not_imported() {
    let dir = scratch("invalid");
    let config = dir.join("config.json");
    let from = dir.join("settings.json");
    let old = "{\"editor\":{\"size\":13}}\n";
    std::fs::write(&config, old).unwrap();
    for content in [&b"not json"[..], b"[1, 2]", b"{\"editor\": \xff}"] {
        std::fs::write(&from, content).unwrap();
        let error = import_config(&from, &config).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read_to_string(&config).unwrap(), old);
        assert!(!dir.join("config.json.bak").exists());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn retired_fields_do_not_survive_save_transfer_or_portable_import() {
    let dir = scratch("retired");
    let path = dir.join("config.json");
    let legacy = r#"{
        // preserve this original in the local backup
        "a\u0069":{"baseUrl":"http://127.0.0.1:1","apiKey":"secret","headers":{"X-Token":"secret"},"protocol":"messages","model":"m","timeout":60,"verifyCertificate":false},
        "git":{"generateCommitMessage":true,"systemProxy":true},
        "keyboard":{"shortcuts":{"gitGenerateCommitMessage":["ctrl+m"],"paste":["ctrl+v"]}},
        "editor":{"size":15,"future":true},
        "future":{"ai":42},
    }"#;
    std::fs::write(&path, legacy).unwrap();
    let (base, problems) = Config::load_from(&path);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(!format!("{base:?}{problems:?}").contains("secret"));
    assert_eq!(base.system_proxy, Some(true));
    assert_eq!(base.shortcuts.len(), 1);
    assert_eq!(base.shortcuts["paste"], ["ctrl+v"]);
    assert_eq!(Config::reload_from(&path), Some((base.clone(), problems)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), legacy);
    let check = |file: &Path| {
        let s = std::fs::read_to_string(file).unwrap();
        for marker in [
            "secret",
            "generateCommitMessage",
            "gitGenerateCommitMessage",
        ] {
            assert!(!s.contains(marker));
        }
        let parsed = Json::parse_jsonc(&s).unwrap().0;
        assert!(parsed.get("ai").is_none());
        assert_eq!(
            parsed.get("future").unwrap().get("ai"),
            Some(&Json::Number(42.0))
        );
        assert_eq!(
            parsed.get("editor").unwrap().get("future"),
            Some(&Json::Bool(true))
        );
    };
    let export = dir.join("out.json");
    export_config(&path, &export).unwrap();
    check(&export);
    let data = dir.join("data");
    std::fs::create_dir(&data).unwrap();
    assert!(
        crate::files::import_missing(
            &data,
            [(Some(dir.clone()), "config.json"), (None, "state.json")]
        )
        .unwrap()
    );
    check(&data.join("config.json"));
    let imported = dir.join("import.json");
    std::fs::write(&imported, legacy).unwrap();
    let backup = import_config(&path, &imported).unwrap().backup.unwrap();
    check(&imported);
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), legacy);
    let mut updated = base.clone();
    updated.tab_width = Some(3);
    std::fs::write(&path, legacy.replace("15", "18")).unwrap();
    let saved = updated.save_to(&path, &base).unwrap();
    assert_eq!(saved.config.editor_size, Some(18.0));
    check(&path);
    let first = std::fs::read(&path).unwrap();
    saved.config.save_to(&path, &saved.config).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), first);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for file in [backup, saved.backup.unwrap().path] {
            assert_eq!(
                std::fs::metadata(file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn hidden_legacy_bindings_and_invalid_documents_are_not_transferred() {
    let dir = scratch("shadow");
    let from = dir.join("config.json");
    let to = dir.join("out.json");
    std::fs::write(&from,r#"{"keyboard":{"shortcuts":{"gitGenerateCommitMessage":[]}},"keyboard":{},"git":{"generateCommitMessage":true},"git":{}}"#).unwrap();
    export_config(&from, &to).unwrap();
    let good = std::fs::read_to_string(&to).unwrap();
    assert!(!good.contains("CommitMessage"));
    std::fs::write(&from, r#"{"ai":{"apiKey":"secret"}"#).unwrap();
    assert!(export_config(&from, &to).is_err());
    assert_eq!(std::fs::read_to_string(&to).unwrap(), good);
    let data = dir.join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(dir.join("state.json"), "{}").unwrap();
    assert!(
        crate::files::import_missing(
            &data,
            [
                (Some(dir.clone()), "config.json"),
                (Some(dir.clone()), "state.json")
            ]
        )
        .is_err()
    );
    assert!(!data.join("config.json").exists());
    assert!(data.join("state.json").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn backup_failure_keeps_original_and_reimport_filters_old_credentials() {
    let dir = scratch("protected-backup");
    let file = dir.join("config.json");
    let backup = dir.join("config.json.bak");
    let from = dir.join("settings.json");
    let old = r#"{/* original */"ai":{"apiKey":"old value"},"editor":{"size":18}}"#;
    std::fs::write(&file, old).unwrap();
    std::fs::write(&from, "{}").unwrap();
    std::fs::create_dir(&backup).unwrap();
    let base = Config::load_from(&file).0;
    assert!(base.save_to(&file, &base).is_err());
    assert!(import_config(&from, &file).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), old);
    std::fs::remove_dir(&backup).unwrap();
    base.save_to(&file, &base).unwrap();
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), old);
    let restored = dir.join("restored.json");
    let imported = import_config(&backup, &restored).unwrap();
    assert_eq!(imported.config.editor_size, Some(18.0));
    assert!(
        !std::fs::read_to_string(restored)
            .unwrap()
            .contains("old value")
    );
    assert_eq!(std::fs::read_to_string(backup).unwrap(), old);
    std::fs::remove_dir_all(dir).unwrap();
}
