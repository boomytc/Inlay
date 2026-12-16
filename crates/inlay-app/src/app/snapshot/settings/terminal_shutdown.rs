//! 从所有配置入口发起停用，确认的范围涵盖其他窗口和应答前新启动的程序。
use super::*;
use crate::app::terminal::TermTab;
use crate::inlay::Inlay;
use winit::keyboard::{Key, NamedKey};

fn add_task(app: &mut App, id: u16) {
    let mut tab = TermTab::new(id, app.terminal_size());
    tab.process = "long-build".into();
    app.terminal.tabs.push(tab);
}

fn running() -> App {
    let mut app = blank_app(false);
    app.config.terminal_enabled = Some(true);
    app.config.terminal_confirm_close = Some(true);
    app.store.saved_config = app.config.clone();
    #[cfg(unix)]
    app.attach_idle_helper();
    add_task(&mut app, 1);
    assert!(app.terminal_busy());
    app
}

fn answer(app: &mut App, yes: bool) {
    assert!(app.overlays.alert.as_ref().unwrap().buttons[0].destructive);
    let key = if yes {
        NamedKey::Enter
    } else {
        NamedKey::Escape
    };
    assert!(app.alert_key(&Key::Named(key), false));
}

fn assert_kept(app: &App) {
    assert!(app.terminal_enabled());
    assert!(app.terminal_busy());
    assert_eq!(app.terminal.tabs.len(), 1);
    #[cfg(unix)]
    assert!(app.terminal_connected());
}

fn assert_stopped(app: &App) {
    assert!(!app.terminal_enabled());
    assert!(app.terminal.tabs.is_empty());
    #[cfg(unix)]
    assert!(!app.terminal_connected());
    assert!(app.overlays.alert.is_none());
}

#[test]
fn terminal_shutdown_preflights_toggle_and_reset_before_writing() {
    for reset in [false, true] {
        let mut app = running();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        app.config.save_to(&path, &Config::default()).unwrap();
        app.store.config_path = Some(path.clone());
        let previous = std::fs::read(&path).unwrap();
        for confirm in [false, true] {
            if reset {
                app.settings_reset(Setting::TerminalModule);
            } else {
                app.settings_toggle(Setting::TerminalModule);
            }
            assert_kept(&app);
            assert_eq!(app.store.config_rev, 0);
            assert_eq!(std::fs::read(&path).unwrap(), previous);
            answer(&mut app, confirm);
            if !confirm {
                assert_kept(&app);
                assert_eq!(std::fs::read(&path).unwrap(), previous);
            }
        }
        assert_stopped(&app);
        let expected = (!reset).then_some(false);
        assert_eq!(
            Config::reload_from(&path).unwrap().0.terminal_enabled,
            expected
        );
        assert_eq!(app.store.config_rev, 1);
    }
}

#[test]
fn terminal_shutdown_rechecks_all_windows_including_new_jobs() {
    let mut inlay = Inlay::new(None, None);
    let mut origin = blank_app(false);
    origin.config.terminal_enabled = Some(true);
    origin.config.terminal_confirm_close = Some(true);
    let a = inlay.add_detached(origin);
    let b = inlay.add_detached(running());
    for approved in [false, true] {
        inlay.app(a).settings_toggle(Setting::TerminalModule);
        inlay.settle_for_test();
        assert_kept(inlay.app(b));
        assert!(inlay.app(b).overlays.alert.is_none());
        assert!(inlay.app(a).terminal_enabled());
        if approved {
            add_task(inlay.app(b), 2);
        }
        answer(inlay.app(a), approved);
        inlay.settle_for_test();
        if !approved {
            assert_kept(inlay.app(b));
            assert!(inlay.app(a).terminal_enabled());
        }
    }
    assert_eq!(inlay.app(b).terminal.tabs.len(), 2);
    answer(inlay.app(a), true);
    inlay.settle_for_test();
    assert_stopped(inlay.app(a));
    assert_stopped(inlay.app(b));
    assert_eq!(inlay.app(a).store.config_rev, 1);
}

#[test]
fn terminal_shutdown_cancelled_import_and_snapshot_replacement() {
    let mut app = running();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let source = dir.path().join("transfer.json");
    let backup = path.with_extension("json.bak");
    app.config.save_to(&path, &Config::default()).unwrap();
    app.store.config_path = Some(path.clone());
    let prior = std::fs::read(&path).unwrap();
    let disabled = Config {
        terminal_confirm_close: Some(false),
        terminal_enabled: Some(false),
        ..Default::default()
    };
    disabled.save_to(&source, &Config::default()).unwrap();
    for approved in [false, true] {
        app.import_settings(&source);
        assert_kept(&app);
        assert!(!backup.exists());
        if approved {
            std::fs::write(&source, b"{}").unwrap();
        }
        answer(&mut app, approved);
        if !approved {
            assert_eq!(std::fs::read(&path).unwrap(), prior);
            assert!(!backup.exists());
            assert_kept(&app);
        }
    }
    assert_stopped(&app);
    assert_eq!(std::fs::read(&backup).unwrap(), prior);
    assert_eq!(Config::reload_from(&path).unwrap().0, disabled);
}

#[test]
fn terminal_shutdown_reload_is_idempotent_and_uses_the_prior_confirmation_policy() {
    let mut app = running();
    let mut change = app.config.clone();
    change.terminal_enabled = None;
    change.terminal_confirm_close = Some(false);
    for approved in [false, true] {
        app.adopt_config(change.clone());
        app.adopt_config(change.clone());
        assert_kept(&app);
        assert_eq!(app.config.terminal_confirm_close, Some(true));
        answer(&mut app, approved);
        if !approved {
            assert_kept(&app);
        }
    }
    assert_stopped(&app);
    assert_eq!(app.store.config_rev, 1);
    app.adopt_config(change);
    assert_eq!(app.store.config_rev, 1);
    assert_stopped(&app);
    let mut app = running();
    app.config.terminal_confirm_close = Some(false);
    app.settings_toggle(Setting::TerminalModule);
    assert_stopped(&app);
}

#[test]
fn terminal_shutdown_merged_disk_edit_cannot_stop_jobs_by_saving_another_option() {
    let mut app = running();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    app.store.config_path = Some(path.clone());
    let mut disk = app.config.clone();
    disk.terminal_enabled = Some(false);
    disk.save_to(&path, &Config::default()).unwrap();
    app.settings_toggle(Setting::WordWrap);
    assert_kept(&app);
    answer(&mut app, false);
    assert_kept(&app);
    assert_eq!(
        Config::reload_from(&path).unwrap().0.terminal_enabled,
        Some(false)
    );
}
