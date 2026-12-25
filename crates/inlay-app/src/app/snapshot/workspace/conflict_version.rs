//! 文件事件、手动保存和用户的冲突决定都要核对磁盘上实际的版本。

use super::*;
use inlay_editor::Changes;
use std::fs;

fn changed(app: &mut App, path: &Path) {
    app.apply_changes(Changes {
        paths: vec![path.to_owned()],
        rescan: false,
        git: false,
        repository: false,
    });
}

fn conflict() -> (tempfile::TempDir, PathBuf, App) {
    let (dir, path, mut app) = open("A");
    app.run(Command::Insert("mine ".into()));
    fs::write(&path, "B first").unwrap();
    changed(&mut app, &path);
    assert!(app.active_conflict().is_some());
    (dir, path, app)
}

fn open(text: &str) -> (tempfile::TempDir, PathBuf, App) {
    let dir = tempfile::tempdir().unwrap();
    let path = inlay_config::files::canonicalize(dir.path())
        .unwrap()
        .join("a.txt");
    fs::write(&path, text).unwrap();
    let app = app_with(&path, false);
    (dir, path, app)
}

fn compare(app: &mut App, path: &Path, expected: &str) {
    app.resolve_conflict(ConflictAction::Compare);
    let diff = app.editor.active().unwrap().diff_view().unwrap();
    assert_eq!(diff.old.text.to_string(), expected);
    app.open_path(path);
}

#[test]
fn clean_buffer_reloads_after_in_place_rewrite() {
    let (_dir, path, mut app) = open("old");
    rewrite_preserving_mtime(&path, "new");
    changed(&mut app, &path);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text_range(0, usize::MAX).as_deref(), Some("new"));
    assert!(!doc.is_dirty() && !doc.in_conflict());
}

#[test]
fn dirty_buffer_cannot_save_over_in_place_rewrite_before_watch_event() {
    let (_dir, path, mut app) = open("old");
    app.run(Command::Insert("mine ".into()));
    rewrite_preserving_mtime(&path, "new");
    app.save_active();
    assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text_range(0, usize::MAX).as_deref(), Some("mine old"));
    assert!(doc.is_dirty() && doc.in_conflict());
}

#[test]
fn automatic_save_skips_an_in_place_rewrite_without_a_watch_event() {
    let (_dir, path, mut app) = open("old");
    let id = app.editor.active().unwrap().id;
    app.config.auto_save = Some(inlay_config::AutoSave::OnFocusChange);
    app.run(Command::Insert("mine ".into()));
    rewrite_preserving_mtime(&path, "new");
    app.auto_save(&[id]);
    assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    assert!(app.editor.document(id).unwrap().is_dirty());
}

#[test]
fn equivalent_in_place_rewrite_keeps_unsaved_edits_and_undo() {
    let (_dir, path, mut app) = open("old");
    app.run(Command::Insert("mine ".into()));
    rewrite_preserving_mtime(&path, "old");
    changed(&mut app, &path);
    let doc = app.editor.active().unwrap();
    assert!(doc.is_dirty() && !doc.in_conflict());
    assert_eq!(doc.text_range(0, usize::MAX).as_deref(), Some("mine old"));
    app.run(Command::Undo);
    assert!(!app.editor.active().unwrap().is_dirty());
}

#[test]
fn explicit_file_event_checks_content_even_if_metadata_looks_unchanged() {
    use crate::app::workspace::watch::DiskBack;

    let (_dir, path, mut app) = open("old");
    let id = app.editor.active().unwrap().id;
    let metadata = inlay_backend::fs::metadata(&path).unwrap();
    app.run(Command::Insert("mine ".into()));
    rewrite_preserving_mtime(&path, "new");
    // 模拟精度不足的文件系统，连变更时间也相同。仅轮询时不读取正文。
    let checked = |app: &mut App| {
        let ticket = app.disk.rereads.tickets.issue(id);
        app.disk
            .rereads
            .results
            .0
            .send((id, ticket, DiskBack::Checked(Some(metadata))))
            .unwrap();
        app.poll_rereads();
    };
    if metadata.changed.is_some() {
        checked(&mut app);
        assert!(app.active_conflict().is_none());
    }
    // 在保存期间到达具体路径的事件，补做检查时仍须核对正文。
    app.disk.saves.running.insert(id);
    changed(&mut app, &path);
    app.disk.saves.running.remove(&id);
    checked(&mut app);
    assert!(app.active_conflict().is_some());
    assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text_range(0, usize::MAX).as_deref(), Some("mine old"));
}

#[test]
fn comparison_cannot_authorize_a_later_in_place_rewrite() {
    let (_dir, path, mut app) = conflict();
    compare(&mut app, &path, "B first");
    rewrite_preserving_mtime(&path, "C later");
    app.resolve_conflict(ConflictAction::KeepMine);
    app.save_active();
    assert_eq!(fs::read_to_string(&path).unwrap(), "C later");
    assert!(app.active_conflict().is_some());
}

#[test]
fn keeping_mine_does_not_authorize_a_later_disk_version() {
    let (_dir, path, mut app) = conflict();
    app.resolve_conflict(ConflictAction::Compare);
    fs::write(&path, "C second").unwrap();
    changed(&mut app, &path);
    let diff = app.editor.active().unwrap().diff_view().unwrap();
    assert_eq!(diff.old.text.to_string(), "B first");
    app.open_path(&path);
    // 反复点击不能悄悄更新允许覆盖的版本。
    for _ in 0..2 {
        app.resolve_conflict(ConflictAction::KeepMine);
        app.save_active();
        assert_eq!(fs::read_to_string(&path).unwrap(), "C second");
        let doc = app.editor.active().unwrap();
        assert!(doc.in_conflict() && doc.is_dirty());
        assert_eq!(doc.text_range(0, usize::MAX).as_deref(), Some("mine A"));
        changed(&mut app, &path);
    }
    compare(&mut app, &path, "C second");
    app.resolve_conflict(ConflictAction::KeepMine);
    app.save_active();
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine A");
}

#[test]
fn same_size_replacement_with_original_mtime_requires_a_new_comparison() {
    let (_dir, path, mut app) = conflict();
    compare(&mut app, &path, "B first");
    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    let replacement = path.with_extension("tmp");
    fs::write(&replacement, "C later").unwrap();
    fs::File::options()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    fs::rename(replacement, &path).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), stamp);
    app.resolve_conflict(ConflictAction::KeepMine);
    assert!(app.active_conflict().is_some());
    assert!(app.notices.text().unwrap().contains("重新比较"));
    let id = app.editor.active().unwrap().id;
    app.config.auto_save = Some(inlay_config::AutoSave::OnFocusChange);
    app.auto_save(&[id]);
    assert_eq!(fs::read_to_string(&path).unwrap(), "C later");
}

#[test]
fn overwrite_prompt_does_not_follow_watcher_updates() {
    let (_dir, path, mut app) = conflict();
    let id = app.editor.active().unwrap().id;
    assert!(app.confirm_overwrite(id, true));
    let answer = OverwriteChoice::Overwrite {
        as_is: true,
        version: app.editor.active().unwrap().disk_stamp(),
    };
    rewrite_preserving_mtime(&path, "C later");
    changed(&mut app, &path);
    app.answer_overwrite(id, answer);
    assert_eq!(fs::read_to_string(&path).unwrap(), "C later");
    assert!(app.active_conflict().is_some());
    compare(&mut app, &path, "C later");
    // 旧确认框的迟到回调不能解除新比较的冲突。
    app.answer_overwrite(id, answer);
    assert_eq!(fs::read_to_string(&path).unwrap(), "C later");
    assert!(app.active_conflict().is_some());
    let fresh = OverwriteChoice::Overwrite {
        as_is: true,
        version: app.editor.active().unwrap().disk_stamp(),
    };
    app.answer_overwrite(id, fresh);
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine A");
}

#[test]
fn choosing_keep_mine_does_not_authorize_a_change_before_save() {
    let (_dir, path, mut app) = conflict();
    compare(&mut app, &path, "B first");
    app.resolve_conflict(ConflictAction::KeepMine);
    assert!(app.active_conflict().is_none());
    fs::write(&path, "C after the choice").unwrap();
    app.save_active();
    assert_eq!(fs::read_to_string(&path).unwrap(), "C after the choice");
    assert!(app.active_conflict().is_some());
}

#[test]
fn hot_exit_protects_in_place_rewrite_with_original_mtime() {
    check_hot_exit_save(Some("new"), false);
}

#[test]
fn hot_exit_protects_a_same_size_replacement_with_the_original_mtime() {
    check_hot_exit_save(Some("new"), true);
}

#[test]
fn hot_exit_protects_a_resize_with_the_original_mtime() {
    check_hot_exit_save(Some("longer"), false);
}

#[test]
fn hot_exit_allows_saving_over_the_unchanged_original() {
    check_hot_exit_save(None, false);
}

#[test]
fn hot_exit_protects_a_different_size_replacement_with_the_original_mtime() {
    check_hot_exit_save(Some("longer"), true);
}

fn check_hot_exit_save(external: Option<&str>, replace: bool) {
    let temp = tempfile::tempdir().unwrap();
    let dir = inlay_config::files::canonicalize(temp.path()).unwrap();
    let root = dir.join("backups");
    let path = dir.join("a.txt");
    fs::write(&path, "old").unwrap();
    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    let original = inlay_backend::fs::metadata(&path).unwrap();
    let mut app = app_with(&path, false);
    app.backup.root = Some(root.clone());
    app.run(Command::Insert("mine ".into()));
    app.request_quit();
    app.save_session();
    let session = app.state.last_session().cloned().unwrap();
    drop(app);

    if let Some(text) = external {
        let target = if replace {
            dir.join("tmp")
        } else {
            path.clone()
        };
        fs::write(&target, text).unwrap();
        fs::File::options()
            .write(true)
            .open(&target)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        if target != path {
            fs::rename(target, &path).unwrap();
        }
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), stamp);
        if !replace {
            let rewritten = inlay_backend::fs::metadata(&path).unwrap();
            assert_eq!(rewritten.identity(), original.identity());
        }
    }

    let mut editor = Editor::default();
    assert!(crate::open_session_folder(&mut editor, &session));
    let restored = crate::app::restore_at_launch(&mut editor, Some(&session), Some(&root));
    let mut next = App::for_test(editor, Config::default());
    next.backup.root = Some(root);
    next.adopt_restored(restored);
    next.config.auto_save = Some(inlay_config::AutoSave::OnFocusChange);
    let doc = next.editor.active().unwrap();
    let id = doc.id;
    assert_eq!(doc.text_range(0, usize::MAX).as_deref(), Some("mine old"));
    assert!(doc.is_dirty());
    assert_eq!(doc.in_conflict(), external.is_some());
    next.auto_save(&[id]);
    if let Some(text) = external {
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
    next.save_active();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        external.unwrap_or("mine old")
    );
    assert_eq!(next.active_conflict().is_some(), external.is_some());
}

#[test]
fn keeping_local_edits_cannot_recover_invalidated_large_file_pieces() {
    let line = format!("{}\n", "a".repeat(255));
    let mut text = line.repeat(inlay_editor::LARGE_FILE as usize / line.len() + 1);
    let (_dir, path, mut app) = open(&text);
    assert!(app.editor.active().unwrap().is_large());
    app.run(Command::Insert("mine ".into()));
    let middle = text.len() / 2;
    text.replace_range(middle..middle + 3, "NEW");
    rewrite_preserving_mtime(&path, &text);
    changed(&mut app, &path);
    assert!(app.active_conflict().is_some());
    app.resolve_conflict(ConflictAction::KeepMine);
    assert!(app.notices.text().unwrap().contains("大文件按需读取"));
    assert!(app.active_conflict().is_some());
    assert!(app.editor.active().unwrap().is_dirty());
    assert!(fs::read_to_string(&path).unwrap() == text);
}
