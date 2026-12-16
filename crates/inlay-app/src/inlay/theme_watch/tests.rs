use std::fs;

use notify::event::{AccessKind, CreateKind, RenameMode};

use super::*;
use inlay_config::{Config, ThemeChoice};

#[test]
fn theme_paths_exclude_other_config_files() {
    let config = Path::new("/config");
    let dir = config.join("themes");
    let create = |path: &str| {
        notify::Event::new(EventKind::Create(CreateKind::Any)).add_path(config.join(path))
    };
    for path in ["themes", "themes/dark.json", "themes/.dark.json.tmp"] {
        assert!(theme_event(&dir, &create(path)), "{path}");
    }
    for path in [
        "config.json",
        "state.json",
        "backups/file",
        "themes-old/dark.json",
    ] {
        assert!(!theme_event(&dir, &create(path)), "{path}");
    }
    let read =
        notify::Event::new(EventKind::Access(AccessKind::Read)).add_path(dir.join("dark.json"));
    assert!(!theme_event(&dir, &read));
    let rename = notify::Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
        .add_path(dir.join("dark.json"))
        .add_path(config.join("archived.json"));
    assert!(theme_event(&dir, &rename));
}

#[test]
fn theme_reload_updates_every_window_and_retains_the_configured_id() {
    let root = std::env::temp_dir().join(format!("inlay-theme-reload-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let dir = root.join("themes");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("custom.json");
    let config_path = root.join("config.json");
    let config_text = r#"{"theme":"dark","darkTheme":"custom"}"#;
    fs::write(&config_path, config_text).unwrap();
    let custom =
        |colour| format!(r##"{{"dark":true,"name":"Custom","colors":{{"frame":"#{colour}"}}}}"##);
    let themes = Arc::new(Themes::built_in());
    let template = Template {
        state_path: None,
        config_path: Some(config_path.clone()),
        backup_root: None,
        themes: Arc::clone(&themes),
    };
    let mut inlay = Inlay::new(None, Some(template));
    let dark = inlay.add_detached(App::for_test(
        Editor::default(),
        Config {
            theme: Some(ThemeChoice::Dark),
            dark_theme: Some("custom".to_owned()),
            ..Config::default()
        },
    ));
    let light = inlay.add_detached(App::for_test(
        Editor::default(),
        Config {
            theme: Some(ThemeChoice::Light),
            ..Config::default()
        },
    ));
    let light_palette = Arc::clone(&inlay.app(light).palette);
    inlay.app(dark).store.config_path = Some(config_path.clone());
    inlay.app(dark).window.focused = false;

    let reload = |inlay: &mut Inlay| {
        let (themes, problems) = Themes::load(Some(&dir));
        inlay.apply_theme_reload(Instant::now(), themes, problems);
    };
    fs::write(&file, custom("123456")).unwrap();
    reload(&mut inlay);
    let loaded = Arc::clone(&inlay.template.as_ref().unwrap().themes);
    assert_eq!(loaded.list(true).last().unwrap().name(), "Custom");
    for key in [dark, light] {
        assert!(Arc::ptr_eq(&inlay.app(key).themes, &loaded));
    }
    assert_eq!(
        inlay.app(dark).palette.frame_bg,
        cpui_render::Color::hex(0x123456)
    );
    assert!(Arc::ptr_eq(&inlay.app(light).palette, &light_palette));

    reload(&mut inlay);
    assert!(Arc::ptr_eq(
        &loaded,
        &inlay.template.as_ref().unwrap().themes
    ));
    for key in [dark, light] {
        assert!(Arc::ptr_eq(&inlay.app(key).themes, &loaded));
    }

    fs::write(&file, custom("654321")).unwrap();
    reload(&mut inlay);
    assert_eq!(
        inlay.app(dark).palette.frame_bg,
        cpui_render::Color::hex(0x654321)
    );

    let edited_at = Instant::now();
    if let Some(stale_started) = edited_at.checked_sub(Duration::from_secs(1)) {
        let (stale_themes, stale_problems) = Themes::load(Some(&dir));
        fs::remove_file(&file).unwrap();
        let (fresh_themes, _) = Themes::load(Some(&dir));
        let app = inlay.app(dark);
        app.themes_edited_at = Some(edited_at);
        app.reload_themes(Arc::new(fresh_themes));
        inlay.apply_theme_reload(stale_started, stale_themes, stale_problems);
        assert!(inlay.app(dark).themes.index_of(true, "custom").is_none());
    } else {
        fs::remove_file(&file).unwrap();
    }
    reload(&mut inlay);
    let app = inlay.app(dark);
    assert_eq!(&app.palette, themes.list(true)[0].palette());
    assert_eq!(app.config.dark_theme.as_deref(), Some("custom"));
    assert_eq!(fs::read_to_string(config_path).unwrap(), config_text);

    fs::write(&file, custom("654321")).unwrap();
    reload(&mut inlay);
    assert_eq!(
        inlay.app(dark).palette.frame_bg,
        cpui_render::Color::hex(0x654321)
    );

    let broken = dir.join("broken.json");
    fs::write(&broken, "{").unwrap();
    inlay.app(light).window.focused = true;
    reload(&mut inlay);
    assert!(inlay.app(dark).notices.is_empty());
    assert_eq!(inlay.app(light).notices.kind(), Some(NoticeKind::Warning));
    assert!(
        inlay
            .app(light)
            .notices
            .take_text()
            .unwrap()
            .contains("broken.json")
    );
    reload(&mut inlay);
    assert!(inlay.app(light).notices.is_empty());

    fs::remove_file(&broken).unwrap();
    reload(&mut inlay);
    fs::write(&broken, "{").unwrap();
    inlay.app(light).window.focused = false;
    reload(&mut inlay);
    assert_eq!(inlay.app(dark).notices.kind(), Some(NoticeKind::Warning));
    assert!(
        inlay
            .app(dark)
            .notices
            .text()
            .unwrap()
            .contains("broken.json")
    );
    assert!(inlay.app(light).notices.is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn extension_catalog_reloads_across_windows_and_ignores_late_results() {
    use inlay_extensions::{Candidate, Change, Index, Store};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cfg = root.join("config.json");
    let store = Store::beside(&cfg);
    let theme_dir = root.join("themes");
    let file = root.join("source.orchid");
    let plain = root.join("plain.txt");
    fs::write(&file, "show 44").unwrap();
    fs::write(&plain, "other").unwrap();
    let template = Template {
        state_path: None,
        config_path: Some(cfg),
        backup_root: None,
        themes: Arc::new(Themes::built_in()),
    };
    let mut inlay = Inlay::new(None, Some(template));
    let tab = || {
        let mut editor = Editor::default();
        editor.open(&plain);
        editor.open(&file);
        App::for_test(editor, Config::default())
    };
    let a = inlay.add_detached(tab());
    let b = inlay.add_detached(tab());
    let rev = inlay.app(b).editor.documents[0].revision;
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/examples/orchid-syntax");
    let candidate = Arc::new(Candidate::read(&source).unwrap());
    let install = Change::Install(candidate, true);
    let stale = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    let index = store.commit(&Index::default(), &install).unwrap();
    let (themes, errors) = Themes::load(Some(&theme_dir));
    assert!(errors.is_empty());
    inlay.apply_theme_reload(Instant::now(), themes, errors);
    inlay.apply_theme_reload(stale, Themes::built_in(), vec![]);
    for key in [a, b] {
        assert_eq!(inlay.app(key).enabled_extensions().count(), 1);
        assert_eq!(inlay.app(key).extension_leases.len(), 1);
        assert_eq!(
            inlay
                .app(key)
                .link
                .shared
                .modules
                .diagnostics("test")
                .iter()
                .filter(|d| d.id.as_str().starts_with("example."))
                .count(),
            1
        );
        assert_eq!(
            inlay
                .app(key)
                .editor
                .active()
                .unwrap()
                .highlighter
                .syntax_name(),
            Some("Orchid")
        );
    }
    let rev_syntax = inlay.app(b).editor.active().unwrap().revision;
    let old = Arc::downgrade(inlay.app(a).themes.extensions.syntax.as_ref().unwrap());
    let cache = Arc::downgrade(&inlay.app(a).themes.extensions);
    // 首次启动的监视器补读及后续用户主题重载，复用同一份已校验的包。
    fs::create_dir_all(&theme_dir).unwrap();
    fs::write(
        theme_dir.join("user.json"),
        r#"{"dark":true,"name":"User"}"#,
    )
    .unwrap();
    let (themes, errors) = Themes::reload(Some(&theme_dir), cache.upgrade().as_ref());
    assert!(errors.is_empty());
    assert!(Arc::ptr_eq(&cache.upgrade().unwrap(), &themes.extensions));
    inlay.apply_theme_reload(Instant::now(), themes, errors);

    // 安装图标时已有的语法缓存与文档版本不应变化。
    let icons = source.with_file_name("orchid-icons");
    let install = Change::Install(Arc::new(Candidate::read(&icons).unwrap()), true);
    let index = store.commit(&index, &install).unwrap();
    let (themes, errors) = Themes::reload(Some(&theme_dir), cache.upgrade().as_ref());
    assert!(errors.is_empty());
    assert!(Arc::ptr_eq(
        &old.upgrade().unwrap(),
        themes.extensions.syntax.as_ref().unwrap()
    ));
    inlay.apply_theme_reload(Instant::now(), themes, errors);
    assert!(cache.upgrade().is_none());
    assert_eq!(inlay.app(b).editor.active().unwrap().revision, rev_syntax);
    let pending = inlay
        .app(a)
        .editor
        .open_pending(&root.join("pending.orchid"));
    assert!(inlay.app(a).editor.documents[pending].is_pending());
    assert_eq!(
        inlay.app(a).editor.documents[pending]
            .highlighter
            .syntax_name(),
        Some("Orchid")
    );

    let setup = "example.orchid-syntax";
    store
        .commit(&index, &Change::Enable(setup.into(), false))
        .unwrap();
    let (themes, errors) = Themes::load(Some(&theme_dir));
    inlay.apply_theme_reload(Instant::now(), themes, errors);
    for key in [a, b] {
        assert_eq!(inlay.app(key).enabled_extensions().count(), 1);
        assert_eq!(
            inlay.app(key).enabled_extensions().next().unwrap().0,
            "example.orchid-icons"
        );
        assert_eq!(inlay.app(key).extension_leases.len(), 1);
        assert_eq!(
            inlay
                .app(key)
                .editor
                .active()
                .unwrap()
                .highlighter
                .syntax_name(),
            None
        );
    }
    assert!(old.upgrade().is_none());
    assert_eq!(
        inlay.app(a).editor.documents[pending]
            .highlighter
            .syntax_name(),
        None
    );
    assert_eq!(inlay.app(b).editor.documents[0].revision, rev);
}
