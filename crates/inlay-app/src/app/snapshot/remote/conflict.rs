//! 远端冲突处理。界面线程不允许直接等待远端，只有后台任务能读文件。

use super::*;
use std::fs;

fn with_conflict(host: &str, test: impl FnOnce(&mut App, &Path, &Path)) {
    let _connections = remote_test();
    let dir = tempfile::tempdir().unwrap();
    let dir_path = dir.path().canonicalize().unwrap();
    let local = dir_path.join("a.txt");
    fs::write(&local, "old").unwrap();
    let target = loopback(host);
    let root = inlay_backend::virtual_path(&target, dir_path.as_os_str().as_bytes());
    let file = root.join("a.txt");
    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app.open_folder(&root);
    app.open_path(&file);
    app.run(Command::Insert("mine ".into()));
    fs::write(&local, "B first").unwrap();
    app.apply_changes(inlay_editor::Changes {
        paths: vec![file.clone()],
        ..Default::default()
    });
    assert!(app.active_conflict().is_some());
    assert!(!remote::may_block());
    test(&mut app, &local, &file);
    assert!(!remote::may_block());
    remote::disconnect(&target);
}

#[test]
fn a_new_edit_invalidates_both_in_flight_decisions() {
    with_conflict("app-remote-stale", |app, local, _| {
        let doc = app.editor.active().unwrap();
        let compare = doc.prepare_disk_comparison();
        let keep = doc.prepare_keep_mine(doc.disk_stamp());
        let pending = std::thread::spawn(move || (compare().unwrap(), keep().unwrap()));
        app.run(Command::Insert("more ".into()));
        let (read, checked) = pending.join().unwrap();
        let doc = app.editor.active_mut().unwrap();
        assert!(doc.finish_disk_comparison(read).is_err());
        assert!(!doc.finish_keep_mine(Some(checked)));
        assert!(doc.in_conflict() && doc.is_dirty());
        assert_eq!(fs::read_to_string(local).unwrap(), "B first");
    });
}

#[test]
fn keep_mine_checks_the_host_before_saving() {
    with_conflict("app-remote-keep", |app, local, _| {
        app.resolve_conflict(ConflictAction::KeepMine);
        assert!(app.active_conflict().is_none());
        app.save_active();
        assert_eq!(fs::read_to_string(local).unwrap(), "mine old");
        assert!(!app.editor.active().unwrap().is_dirty());
    });
}

#[test]
fn comparison_protects_the_later_version_on_the_host() {
    with_conflict("app-remote-compare", |app, local, file| {
        let compare = |app: &mut App, expected: &str| {
            app.resolve_conflict(ConflictAction::Compare);
            let view = app.editor.active().unwrap().diff_view().unwrap();
            assert_eq!(view.old.text.to_string(), expected);
            assert_eq!(view.new.text.to_string(), "mine old");
            app.open_path(file);
        };
        compare(app, "B first");
        rewrite_preserving_mtime(local, "C later");
        app.resolve_conflict(ConflictAction::KeepMine);
        app.save_active();
        assert_eq!(fs::read_to_string(local).unwrap(), "C later");
        assert!(app.active_conflict().is_some());
        compare(app, "C later");
        app.resolve_conflict(ConflictAction::KeepMine);
        app.save_active();
        assert_eq!(fs::read_to_string(local).unwrap(), "mine old");
    });
}
