//! 从本机目录预览、启用、回退和卸载扩展。所有文件都在测试专用的配置目录中。
use super::*;
use crate::app::Pick;
use crate::icons::FileGlyph;
use crate::keymap::{self, Action};

fn press(app: &mut App, i: usize) {
    paint(app);
    let r = app.overlays.alert.as_ref().unwrap().parts.buttons[i];
    app.on_mouse_move(r.x + 4.0, r.y + 4.0);
    assert!(app.alert_mouse_down());
}

fn write_bundle(dir: &Path, version: &str) {
    use std::fs;
    for part in ["themes", "languages", "icons", "keymaps"] {
        fs::create_dir_all(dir.join(part)).unwrap();
    }
    fs::write(
        dir.join("manifest.json"),
        r#"{
        "id":"demo.orchid","name":"Orchid","publisher":"demo","version":"VERSION",
        "schemaVersion":1,"apiVersion":1,
        "contributes":{"themes":["themes/petal.json"],"icons":["icons/orchid.json"],
        "languages":["languages/orchid.syntax"],"keymaps":["keymaps/keys.json"]}
    }"#
        .replace("VERSION", version),
    )
    .unwrap();
    fs::write(
        dir.join("themes/petal.json"),
        r##"{"name":"Petal","dark":false,"colors":{"frame":"#CC99EE"}}"##,
    )
    .unwrap();
    fs::write(dir.join("icons/orchid.json"),r##"{"orchid":{"glyph":"database","light":"#550022","dark":"#EEAAFF"},"phalaenopsis":{"points":[[2,5],[9,3],[11,6]],"light":"#000000","dark":"#FFFFFF"}}"##).unwrap();
    fs::write(
        dir.join("languages/orchid.syntax"),
        "language orchid\nname Orchid\nextensions orchid\nmode code\n  /hello/ keyword\n",
    )
    .unwrap();
    fs::write(dir.join("keymaps/keys.json"), r#"{"paste":["ctrl+alt+v"]}"#).unwrap();
}

fn select(app: &mut App, dir: &Path) {
    app.on_picked(Pick::InstallExtension, Some(dir.to_owned()));
    assert!(app.overlays.alert.is_some(), "{:?}", app.notices.text());
}

#[test]
fn offline_install_activate_disable_update_revert_and_remove() {
    let root = sample_folder("extension-install");
    let folder = root.join("source");
    write_bundle(&folder, "1.0.0");
    let document = root.join("hello.orchid");
    std::fs::write(&document, "hello").unwrap();
    let mut app = app_with(&document, false);
    let cfg = root.join("fake/config.json");
    app.store.config_path = Some(cfg.clone());
    app.open_settings();
    app.settings_show_page(SettingsPage::Modules);
    let old = keymap::shortcut(Action::Paste);
    let open = |app: &mut App| click_part(app, SettingsPart::Action(Setting::Extension(0)));
    select(&mut app, &folder);
    assert!(
        app.overlays
            .alert
            .as_ref()
            .unwrap()
            .detail
            .contains("ctrl+alt+v")
    );
    assert!(!cfg.parent().unwrap().exists());
    press(&mut app, 2);
    assert_eq!(app.enabled_extensions().count(), 0);
    select(&mut app, &folder);
    std::fs::remove_dir_all(&folder).unwrap();
    press(&mut app, 0);
    let (id, version, flags, digest) = app.enabled_extensions().next().unwrap();
    assert_eq!((id, version, flags), ("demo.orchid", "1.0.0", [true; 4]));
    assert_eq!(digest.len(), 64);
    shoot_if_asked(&mut app, "extensions");
    assert!(app.themes.index_of(false, "demo.orchid.petal").is_some());
    assert_eq!(app.palette.file_icon("f.orchid").0, FileGlyph::Database);
    assert!(matches!(
        app.palette.file_icon("f.phalaenopsis").0,
        FileGlyph::Polyline(_)
    ));
    assert_ne!(keymap::shortcut(Action::Paste), old);
    assert_eq!(
        app.editor.active().unwrap().highlighter.syntax_name(),
        Some("Orchid")
    );
    let doc = app.editor.active_mut().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !doc.prepare_highlight(0) {
        assert!(std::time::Instant::now() < until);
        std::thread::yield_now();
    }
    let mut tokens = Vec::new();
    assert!(doc.highlighter.known_tokens(0, &mut tokens));
    assert_eq!(
        tokens.first().map(|t| t.kind),
        Some(inlay_syntax::TokenKind::Keyword)
    );
    let loaded = crate::theme::Themes::load(Some(&cfg.with_file_name("themes")));
    assert!(loaded.1.is_empty());
    assert_eq!(loaded.0.extensions.index, app.themes.extensions.index);

    open(&mut app);
    press(&mut app, 0);
    assert_eq!(app.enabled_extensions().count(), 0);
    assert!(app.themes.index_of(false, "demo.orchid.petal").is_none());
    assert_eq!(app.editor.active().unwrap().highlighter.syntax_name(), None);
    assert_eq!(keymap::shortcut(Action::Paste), old);
    open(&mut app);
    press(&mut app, 0);
    press(&mut app, 0);
    assert_eq!(app.enabled_extensions().count(), 1);

    write_bundle(&folder, "2.0.0");
    select(&mut app, &folder);
    assert!(
        app.overlays
            .alert
            .as_ref()
            .unwrap()
            .detail
            .contains("1.0.0")
    );
    press(&mut app, 0);
    assert_eq!(app.enabled_extensions().next().unwrap().1, "2.0.0");
    open(&mut app);
    press(&mut app, 1);
    press(&mut app, 0);
    assert_eq!(app.enabled_extensions().next().unwrap().1, "1.0.0");
    open(&mut app);
    press(&mut app, 2);
    press(&mut app, 0);
    assert!(app.themes.extensions.index.entries().is_empty());
    assert_eq!(keymap::shortcut(Action::Paste), old);
    assert!(!cfg.exists());
    assert!(folder.join("manifest.json").is_file());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn extension_user_shortcuts_win_and_invalid_install_keeps_previous_version() {
    let root = sample_folder("extension-protected");
    let folder = root.join("source");
    write_bundle(&folder, "1.0.0");
    let mut app = app_with(&root, false);
    app.store.config_path = Some(root.join("cfg/config.json"));
    let (config, _) = Config::parse(r#"{"keyboard":{"shortcuts":{"copy":["ctrl+alt+v"]}}}"#);
    app.adopt_config(config);
    let old = keymap::shortcut(Action::Copy);
    app.open_settings();
    app.settings_show_page(SettingsPage::Modules);
    select(&mut app, &folder);
    assert!(
        app.overlays
            .alert
            .as_ref()
            .unwrap()
            .detail
            .contains("检测到重叠")
    );
    shoot_if_asked(&mut app, "extension-conflicts");
    press(&mut app, 0);
    assert_eq!(keymap::shortcut(Action::Copy), old);
    let id = app.themes.extensions.index.clone();
    for (file, content) in [
        ("keymaps/keys.json", r#"{"notACommand":["ctrl+alt+f"]}"#),
        ("themes/petal.json", r#"{"colors":{"frame":"red"}}"#),
        (
            "icons/orchid.json",
            r##"{"f":{"glyph":"unknown","light":"#000000","dark":"#AAAAAA"}}"##,
        ),
        (
            "languages/orchid.syntax",
            "language rust\nname Rust\nextensions rs\nmode root\n  /x/ number\n",
        ),
    ] {
        write_bundle(&folder, "2.0.0");
        std::fs::write(folder.join(file), content).unwrap();
        app.on_picked(Pick::InstallExtension, Some(folder.clone()));
        assert!(app.overlays.alert.is_none(), "{file}");
        assert_eq!(app.notices.kind(), Some(NoticeKind::Error));
        assert_eq!(app.themes.extensions.index, id);
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// 交付的四份扩展分别走和命令行预检相同的代码。
#[test]
fn extension_examples_are_installable() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/examples");
    for name in [
        "orchid-icons",
        "orchid-theme",
        "orchid-syntax",
        "reading-keys",
    ] {
        let result = crate::check_extension(&root.join(name)).unwrap();
        assert!(result.starts_with(&format!("example.{name} 1.0.0")));
    }
}

#[test]
fn extension_recovery_is_reported_and_disabling_restores_builtin_resources() {
    use std::fs;
    let root = sample_folder("extension-recovery");
    let folder = root.join("source");
    let document = root.join("hello.orchid");
    fs::write(&document, "hello").unwrap();
    let mut app = app_with(&document, false);
    let config = root.join("cfg");
    let dir = config.join("themes");
    app.store.config_path = Some(config.join("config.json"));
    app.open_settings();
    app.settings_show_page(SettingsPage::Modules);
    for version in ["1.0.0", "2.0.0"] {
        write_bundle(&folder, version);
        select(&mut app, &folder);
        press(&mut app, 0);
    }
    let current = fs::read_dir(config.join("extensions"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_stem().unwrap().len() == 64 && fs::read_to_string(p).unwrap().contains("2.0.0")
        })
        .unwrap();
    fs::write(&current, "{}").unwrap();
    let (themes, warnings) = crate::theme::Themes::reload(Some(&dir), Some(&app.themes.extensions));
    assert!(warnings[0].contains("checksum"));
    assert_eq!(themes.extensions.fallback("demo.orchid"), Some("1.0.0"));
    let cold = crate::theme::Themes::load(Some(&dir));
    assert_eq!(cold.0.extensions, themes.extensions);
    app.reload_themes(std::sync::Arc::new(themes));
    assert_eq!(app.enabled_extensions().next().unwrap().1, "1.0.0");
    assert_eq!(
        Some(app.enabled_extensions().next().unwrap().3),
        app.themes.extensions.index.entries()[0].fingerprint(true)
    );
    assert_eq!(
        app.editor.active().unwrap().highlighter.syntax_name(),
        Some("Orchid")
    );
    click_part(&mut app, SettingsPart::Action(Setting::Extension(0)));
    let detail = &app.overlays.alert.as_ref().unwrap().detail;
    assert!(detail.contains("checksum") && detail.contains("1.0.0"));
    press(&mut app, 0);
    assert_eq!(app.enabled_extensions().count(), 0);
    assert_eq!(app.editor.active().unwrap().highlighter.syntax_name(), None);
    assert_eq!(fs::read_to_string(&current).unwrap(), "{}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn extension_language_rules_edit_existing_document_without_granting_tool_identity() {
    use inlay_editor::Command;
    use std::fs;

    let root = sample_folder("extension-editing-rules");
    let folder = root.join("source");
    write_bundle(&folder, "1.0.0");
    let rules = folder.join("languages/orchid.syntax");
    let source = "language orchid\nname Orchid\nextensions orchid\ncomment line \"##\"\nindent-unit \"  \"\nindent-after \":\"\nmode code\n  /hello/ keyword\n";
    fs::write(&rules, source).unwrap();
    let path = root.join("test.orchid");
    fs::write(&path, "hello:").unwrap();
    let mut app = app_with(&path, false);
    let previous = app.editor.active().unwrap().highlighter.language().id;
    app.store.config_path = Some(root.join("cfg/config.json"));
    app.open_settings();
    app.settings_show_page(SettingsPage::Modules);
    select(&mut app, &folder);
    press(&mut app, 0);
    let fingerprint = app.enabled_extensions().next().unwrap().3.to_owned();
    let id = inlay_modules::ModuleId::extension("demo.orchid").unwrap();
    let host = app.link.shared.modules.clone();
    let (owner, created) = host.extension(&id).unwrap();
    assert!(!created);
    let ticket = owner.ticket(1);
    let doc = app.editor.active_mut().unwrap();
    assert_eq!(doc.highlighter.language().id, previous);
    assert_eq!(doc.indent().unit(), "  ");
    doc.execute(Command::ToggleComment, 10, 4);
    assert_eq!(doc.text_range(0, usize::MAX).unwrap(), "## hello:");
    doc.execute(Command::ToggleComment, 10, 4);
    doc.selection = inlay_core::Selection::point(6);
    doc.execute(Command::Newline, 10, 4);
    assert_eq!(doc.text_range(0, usize::MAX).unwrap(), "hello:\n  ");
    doc.execute(Command::Undo, 10, 4);
    doc.set_indent_size(7);
    assert_eq!(doc.indent().unit(), "       ");

    // 同版本、同贡献种类重新安装，旧票据必须失效。文档的显式缩进保留。
    fs::write(
        &rules,
        source.replace("comment line \"##\"", "comment block \"/*\" \"*/\""),
    )
    .unwrap();
    select(&mut app, &folder);
    press(&mut app, 0);
    assert_ne!(app.enabled_extensions().next().unwrap().3, fingerprint);
    assert!(ticket.cancelled());
    let doc = app.editor.active_mut().unwrap();
    assert_eq!(doc.indent().unit(), "       ");
    doc.execute(Command::ToggleComment, 10, 4);
    let commented = doc.text_range(0, usize::MAX).unwrap();
    assert!(
        commented.contains("/*") && commented.contains("*/"),
        "{commented}"
    );
    doc.execute(Command::Undo, 10, 4);
    assert_eq!(doc.text_range(0, usize::MAX).unwrap(), "hello:");
    doc.choose_language(inlay_syntax::by_id("rust").unwrap());
    assert_eq!(doc.highlighter.syntax_name(), None);
    doc.execute(Command::ToggleComment, 10, 4);
    assert_eq!(doc.text_range(0, usize::MAX).unwrap(), "// hello:");
    click_part(&mut app, SettingsPart::Action(Setting::Extension(0)));
    press(&mut app, 0);
    assert_eq!(
        app.editor.active().unwrap().highlighter.language().id,
        "rust"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_full_language_registry_only_restricts_activation() {
    use std::fs;
    let root = sample_folder("extension-capacity");
    let full = root.join("languages-pack");
    fs::create_dir_all(full.join("languages")).unwrap();
    let count = inlay_syntax::runtime::MAX_LANGUAGES;
    let mut paths = Vec::new();
    for i in 0..count {
        let id = format!("flower{i}");
        let path = format!("languages/{id}.syntax");
        fs::write(
            full.join(&path),
            format!("language {id}\nname {id}\nextensions {id}\nmode code\n  /hello/ keyword\n"),
        )
        .unwrap();
        paths.push(format!(r#""{path}""#));
    }
    fs::write(
        full.join("manifest.json"),
        r#"{"id":"demo.pack","name":"Pack","publisher":"demo","version":"1.0.0",
        "schemaVersion":1,"apiVersion":1,"contributes":{"languages":[LIST]}}"#
            .replace("LIST", &paths.join(",")),
    )
    .unwrap();
    let mut app = app_with(&root, false);
    app.store.config_path = Some(root.join("config/config.json"));
    app.open_settings();
    app.settings_show_page(SettingsPage::Modules);
    select(&mut app, &full);
    press(&mut app, 0);
    assert_eq!(app.themes.extensions.language_ids["demo.pack"].len(), count);

    let next = root.join("next");
    for version in ["1.0.0", "2.0.0"] {
        write_bundle(&next, version);
        select(&mut app, &next);
        assert!(
            app.overlays
                .alert
                .as_ref()
                .unwrap()
                .detail
                .contains(inlay_i18n::t!("settings-extension-capacity"))
        );
        press(&mut app, 0);
        let extra = &app.themes.extensions.index.entries()[1];
        assert_eq!(extra.version(), version);
        assert!(!extra.enabled());
        assert_eq!(app.enabled_extensions().count(), 1);
        assert!(crate::extensions::file_icon("new.orchid").is_none());
    }
    let manage = |app: &mut App, i| click_part(app, SettingsPart::Action(Setting::Extension(i)));
    manage(&mut app, 1);
    press(&mut app, 1);
    press(&mut app, 0);
    let extra = &app.themes.extensions.index.entries()[1];
    assert_eq!(extra.version(), "1.0.0");
    assert!(!extra.enabled());
    manage(&mut app, 1);
    press(&mut app, 0);
    assert!(!app.themes.extensions.index.entries()[1].enabled());
    assert!(app.overlays.alert.is_none());

    manage(&mut app, 0);
    press(&mut app, 0);
    manage(&mut app, 0);
    press(&mut app, 0);
    press(&mut app, 0);
    assert_eq!(app.enabled_extensions().next().unwrap().0, "demo.orchid");
    assert!(crate::extensions::file_icon("new.orchid").is_some());
    manage(&mut app, 1);
    press(&mut app, 0);
    assert_eq!(app.enabled_extensions().count(), 0);
    fs::remove_dir_all(root).unwrap();
}
