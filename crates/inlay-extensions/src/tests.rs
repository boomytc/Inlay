//! 每个场景使用独立的本机配置目录和只读来源。
use super::*;
use std::fs;
use std::sync::Arc;

const SAMPLE: &str = r#"{"schemaVersion":1,"apiVersion":1,"publisher":"example","id":"example.paper","name":"Paper","version":"1.0.0","contributes":{"themes":["themes/paper.json"]}}"#;
const ID: &str = "example.paper";

fn fixture() -> tempfile::TempDir {
    let source = tempfile::tempdir().unwrap();
    fs::create_dir(source.path().join("themes")).unwrap();
    fs::write(source.path().join(MANIFEST), SAMPLE).unwrap();
    fs::write(
        source.path().join("themes/paper.json"),
        r#"{"name":"Paper"}"#,
    )
    .unwrap();
    source
}

fn install(source: &Path) -> Change {
    Change::Install(Arc::new(Candidate::read(source).unwrap()), true)
}

fn store(config: &Path) -> Store {
    Store::beside(&config.join("config.json"))
}

#[test]
fn rejects_entrypoints_duplicates_unrecognized_api_and_paths_before_reading() {
    let source = fixture();
    let dir = source.path();
    for (from, to) in [
        ("example.paper", "inlay.paper"),
        ("example.paper", "Example.paper"),
        (r#""publisher":"example""#, r#""publisher":"other""#),
        (r#""apiVersion":1"#, r#""apiVersion":2"#),
        (
            r#""schemaVersion":1"#,
            r#""schemaVersion":1,"schemaVersion":1"#,
        ),
        (
            r#""version":"1.0.0""#,
            r#""version":"1.0.0","main":"run.js""#,
        ),
        (r#""themes":"#, r#""commands":[],"themes":"#),
        ("themes/paper.json", "../themes/paper.json"),
        ("themes/paper.json", "/tmp/paper.json"),
        ("themes/paper.json", r"themes\\paper.json"),
        ("themes/paper.json", "themes/../themes/paper.json"),
        ("themes/paper.json", "themes/con.json"),
        (
            "themes/paper.json",
            r#"themes/paper.json","themes/paper.json"#,
        ),
    ] {
        let json = SAMPLE.replace(from, to);
        assert_ne!(json, SAMPLE);
        assert!(manifest::parse(&json).is_err(), "{json}");
        fs::write(dir.join(MANIFEST), json).unwrap();
        assert!(Candidate::read(dir).is_err());
    }
    fs::write(dir.join(MANIFEST), SAMPLE).unwrap();
    fs::write(dir.join("themes/paper.json"), " ".repeat(MAX_FILE + 1)).unwrap();
    assert!(Candidate::read(dir).is_err());
}

#[cfg(unix)]
#[test]
fn links_to_internal_or_external_sources_are_rejected() {
    use std::os::unix::fs::symlink;
    let source = fixture();
    let dir = source.path();
    let outside = fixture();
    let themes = dir.join("themes");
    let file = themes.join("paper.json");
    fs::rename(&file, themes.join("other.json")).unwrap();
    symlink("other.json", &file).unwrap();
    assert!(Candidate::read(dir).is_err());
    fs::rename(&themes, dir.join("old")).unwrap();
    symlink(outside.path().join("themes"), &themes).unwrap();
    assert!(Candidate::read(dir).is_err());
}

#[test]
fn immutable_preview_atomic_publish_rollback_and_stale_request() {
    let portable = tempfile::tempdir().unwrap();
    let store = store(portable.path());
    let empty = store.index().unwrap();
    assert!(!portable.path().join("extensions").exists());
    let source = fixture();
    fs::write(
        source.path().join("unexpected.js"),
        "should not be imported",
    )
    .unwrap();
    let first = install(source.path());
    fs::write(source.path().join("themes/paper.json"), "broken").unwrap();
    let one = store.commit(&empty, &first).unwrap();
    assert!(
        store
            .package(&one.entries()[0], false)
            .unwrap()
            .resources
            .themes["paper"]
            .contains("Paper")
    );
    assert_eq!(one.entries()[0].previous(), None);
    assert!(!portable.path().join("extensions/unexpected.js").exists());
    assert!(Candidate::read(source.path()).is_err());
    assert_eq!(store.index().unwrap(), one);

    let new = fixture();
    fs::write(new.path().join(MANIFEST), SAMPLE.replace("1.0.0", "1.1.0")).unwrap();
    let second = install(new.path());
    let two = store.commit(&one, &second).unwrap();
    assert_eq!(two.entries()[0].version(), "1.1.0");
    assert_eq!(two.entries()[0].previous(), Some("1.0.0"));
    assert!(store.commit(&one, &Change::Uninstall(ID.into())).is_err());
    assert_eq!(store.index().unwrap(), two);
    let same = store.commit(&two, &second).unwrap();
    assert_eq!(same, two);
    let reverted = store.commit(&two, &Change::Rollback(ID.into())).unwrap();
    assert_eq!(reverted.entries()[0].version(), "1.0.0");
    let off = store
        .commit(&reverted, &Change::Enable(ID.into(), false))
        .unwrap();
    assert!(!off.entries()[0].enabled());
    let on = store
        .commit(&off, &Change::Enable(ID.into(), true))
        .unwrap();
    assert!(on.entries()[0].enabled());
    assert_eq!(
        store.commit(&on, &Change::Uninstall(ID.into())).unwrap(),
        empty
    );
    assert_eq!(
        fs::read_dir(portable.path().join("extensions"))
            .unwrap()
            .count(),
        2
    );
    assert!(new.path().join(MANIFEST).exists());
}

#[test]
fn corrupt_snapshot_preserves_index_and_recovery_route() {
    let root = tempfile::tempdir().unwrap();
    let store = store(root.path());
    let change = install(fixture().path());
    let index = store.commit(&Index::default(), &change).unwrap();
    let dir = root.path().join("extensions");
    let snapshot = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.file_stem().unwrap().len() == 64)
        .unwrap();
    fs::write(&snapshot, "{}").unwrap();
    assert!(store.package(&index.entries()[0], false).is_err());
    let off = store
        .commit(&index, &Change::Enable(ID.into(), false))
        .unwrap();
    assert!(
        store
            .commit(&off, &Change::Enable(ID.into(), true))
            .is_err()
    );
    assert_eq!(store.index().unwrap(), off);
    let restored = store.commit(&off, &change).unwrap();
    assert!(store.package(&restored.entries()[0], false).is_ok());
    fs::write(dir.join("index.json"), "invalid").unwrap();
    assert!(store.index().is_err());
    assert!(store.commit(&restored, &change).is_err());
    assert_eq!(
        fs::read_to_string(dir.join("index.json")).unwrap(),
        "invalid"
    );
}

#[test]
fn lock_serializes_concurrent_publish_and_only_confirmed_index_wins() {
    let cfg = tempfile::tempdir().unwrap();
    let store = store(cfg.path());
    let change = install(fixture().path());
    let ok = std::thread::scope(|scope| {
        let attempts: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| store.commit(&Index::default(), &change)))
            .collect();
        attempts
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(Result::is_ok)
            .count()
    });
    assert_eq!(ok, 1);
    assert_eq!(store.index().unwrap().entries().len(), 1);
}

#[test]
fn recovery_keeps_the_last_good_snapshot_and_respects_disabled_versions() {
    let root = tempfile::tempdir().unwrap();
    let store = store(root.path());
    let source = fixture();
    let version = |v: &str| {
        fs::write(source.path().join(MANIFEST), SAMPLE.replace("1.0.0", v)).unwrap();
        install(source.path())
    };
    let v1 = store.commit(&Index::default(), &version("1.0.0")).unwrap();
    let v2 = store.commit(&v1, &version("2.0.0")).unwrap();
    assert!(store.index().unwrap().entries()[0].can_fallback());
    let snapshot = fs::read_dir(root.path().join("extensions"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_stem().unwrap().len() == 64 && fs::read_to_string(p).unwrap().contains("2.0.0")
        })
        .unwrap();
    fs::write(snapshot, "{}").unwrap();
    let v3 = store.commit(&v2, &version("3.0.0")).unwrap();
    assert!(v3.entries()[0].can_fallback());
    assert_eq!(v3.entries()[0].previous(), Some("1.0.0"));
    assert_eq!(
        store.package(&v3.entries()[0], true).unwrap().version(),
        "1.0.0"
    );

    let off = store
        .commit(&v3, &Change::Enable(ID.to_owned(), false))
        .unwrap();
    let v4 = store.commit(&off, &version("4.0.0")).unwrap();
    assert_eq!(v4.entries()[0].previous(), Some("3.0.0"));
    assert!(!store.index().unwrap().entries()[0].can_fallback());
    let path = root.path().join("extensions/index.json");
    let mut legacy = json(&fs::read_to_string(&path).unwrap()).unwrap();
    if let Json::Object(top) = &mut legacy
        && let Some(Json::Array(entries)) = top.get_mut("extensions")
        && let Json::Object(entry) = &mut entries[0]
    {
        entry.remove("previousEnabled");
    }
    assert!(!legacy.compact().contains("previousEnabled"));
    fs::write(path, legacy.compact()).unwrap();
    assert_eq!(store.index().unwrap(), v4);
}

fn language_fixture(directives: &str) -> tempfile::TempDir {
    let source = tempfile::tempdir().unwrap();
    fs::create_dir_all(source.path().join("languages")).unwrap();
    let manifest = SAMPLE
        .replace("themes/paper.json", "languages/flower.syntax")
        .replace("\"themes\"", "\"languages\"");
    fs::write(source.path().join(MANIFEST), manifest).unwrap();
    let syntax = format!(
        "language flower\nname Flower\nextensions petal\n{directives}\nmode code\n  /hello/ keyword\n# {}\n",
        "x".repeat(50_000)
    );
    fs::write(source.path().join("languages/flower.syntax"), syntax).unwrap();
    source
}

#[test]
fn extension_routes_defer_rules_verify_on_use_and_recover_if_index_cache_is_bad() {
    let source = language_fixture("indent-unit \"  \"\ncomment line \"#\"");
    let root = tempfile::tempdir().unwrap();
    let store = store(root.path());
    let index = store
        .commit(&Index::default(), &install(source.path()))
        .unwrap();
    let entry = &index.entries()[0];
    let hash = entry.fingerprint(false).unwrap();
    let dir = root.path().join("extensions");
    let routes = dir.join(format!("routes-{hash}.map"));
    let snapshot = dir.join(format!("{hash}.json"));
    assert!(fs::metadata(&routes).unwrap().len() < 1024);
    let package = store.declarations(entry, false).unwrap();
    let definition = &package.resources().languages["flower"];
    assert!(definition.modes.is_empty());
    assert_eq!(definition.editing.indent_unit.as_deref(), Some("  "));
    assert_eq!(definition.line_comments, ["#"]);
    definition.validate().unwrap();
    // 目录损坏须回到经校验的完整快照，不能直接采用目录中的修改。
    let replaced = fs::read_to_string(&routes)
        .unwrap()
        .replace("petal", "other");
    fs::write(routes, replaced).unwrap();
    let repaired = store.declarations(entry, false).unwrap();
    assert_eq!(
        repaired.resources().languages["flower"].extensions,
        ["petal"]
    );
    // 真正着色时重新核验内容。之前的验证不能替代本次读盘。
    fs::write(snapshot, "{}").unwrap();
    assert!(definition.validate().unwrap_err().contains("checksum"));
    assert!(store.declarations(entry, false).is_err());
}

#[test]
fn extension_routes_migrate_old_indexes_only_when_enabled() {
    let source = language_fixture("");
    let root = tempfile::tempdir().unwrap();
    let store = store(root.path());
    let index = store
        .commit(&Index::default(), &install(source.path()))
        .unwrap();
    let entry = &index.entries()[0];
    let hash = entry.fingerprint(false).unwrap();
    let dir = root.path().join("extensions");
    let routes = dir.join(format!("routes-{hash}.map"));
    fs::remove_file(&routes).unwrap();
    let path = dir.join("index.json");
    let mut data = json(&fs::read_to_string(&path).unwrap()).unwrap();
    let Json::Object(ref mut outer) = data else {
        unreachable!()
    };
    let Json::Array(entries) = outer.get_mut("extensions").unwrap() else {
        unreachable!()
    };
    let Json::Object(entry) = &mut entries[0] else {
        unreachable!()
    };
    let Json::Object(version) = entry.get_mut("current").unwrap() else {
        unreachable!()
    };
    version.remove("routes");
    entry.insert("enabled".into(), Json::Bool(false));
    fs::write(path, data.compact()).unwrap();
    let old = store.startup_index().unwrap();
    assert!(!routes.exists());
    store
        .commit(&old, &Change::Enable(ID.to_owned(), true))
        .unwrap();
    let active = store.startup_index().unwrap();
    assert!(routes.is_file());
    assert_eq!(active, store.index().unwrap());
    let loaded = store.declarations(&active.entries()[0], false).unwrap();
    assert!(loaded.resources().languages["flower"].modes.is_empty());
    loaded.validate_syntax().unwrap();
}

#[test]
fn extension_language_configuration_rejects_invalid_editing_text() {
    for rule in [
        "indent-unit \" \\t\"",
        "indent-unit \"         \"",
        "comment line \"   \"",
        "comment block \"x\" \"\"",
        "indent-after abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz",
    ] {
        let folder = language_fixture(rule);
        assert!(Candidate::read(folder.path()).is_err(), "{rule}");
    }
}
