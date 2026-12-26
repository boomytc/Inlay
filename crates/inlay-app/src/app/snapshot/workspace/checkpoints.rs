//! 从命令、按钮和差异列表走完整的恢复、取消、三方合并和迟到改写流程。
use super::*;
use crate::app::input::context_menu::MenuCommand::Choice;
use crate::app::workspace::batch::BatchAction;
use crate::keymap::Action;

fn record(app: &mut App, name: &str) {
    assert!(app.run_action(Action::WorkspaceCheckpoints));
    app.run_menu_command(Choice(0));
    assert!(matches!(app.bars.prompt_kind, PromptKind::Checkpoint(_)));
    app.bars.goto_input.as_mut().unwrap().set_text(name);
    app.submit_prompt();
}

fn latest(app: &mut App) {
    assert!(app.run_action(Action::WorkspaceCheckpoints));
    app.run_menu_command(Choice(1));
    app.run_menu_command(Choice(0));
    paint(app);
}

fn text(app: &App) -> String {
    app.editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string()
}

#[test]
fn workspace_checkpoints_restore_selected_hunks_unopened_files_and_undo() {
    let dir = sample_folder("workspace-checkpoint");
    let home = tempfile::tempdir().unwrap();
    let file = dir.join("a.txt");
    let other = dir.join("short.rs");
    let missing = dir.join("gone.md");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    std::fs::write(&missing, "restore me\n").unwrap();
    let mut app = app_with(&file, false);
    app.backup.root = Some(home.path().join("backups"));
    app.run(Command::Insert("local ".into()));
    record(&mut app, "baseline");
    app.run(Command::Undo);
    app.jump_to(2, 0, 0);
    app.run(Command::Insert("later ".into()));
    std::fs::write(&other, "new disk content").unwrap();
    std::fs::remove_file(&missing).unwrap();
    latest(&mut app);
    let rows = &app.batch_review().unwrap().rows;
    assert_eq!(
        rows.len(),
        5,
        "{:?}",
        rows.iter().map(|r| &r.name).collect::<Vec<_>>()
    );
    assert!(rows[0].name.contains("a.txt"));
    assert!(rows[1].name.contains("L1"));
    assert!(rows[2].name.contains("L3"));
    assert!(!app.batch_review().unwrap().apply_enabled());
    app.press_batch(BatchAction::All);
    app.press_batch(BatchAction::Toggle(2));
    app.press_batch(BatchAction::Select(2));
    shoot_if_asked(&mut app, "workspace-checkpoint");
    app.press_batch(BatchAction::Apply);
    app.run_menu_command(Choice(1));
    assert!(app.batch_review().is_some());
    assert!(!missing.exists());
    app.press_batch(BatchAction::Apply);
    app.run_menu_command(Choice(0));
    assert_eq!(text(&app), "local one\ntwo\nlater three\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\nthree\n");
    assert_eq!(std::fs::read_to_string(&missing).unwrap(), "restore me\n");
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "new disk content");
    assert!(
        app.editor
            .documents
            .iter()
            .any(|d| d.path.as_ref() == Some(&other) && d.is_dirty())
    );
    assert!(app.run_action(Action::UndoBatch));
    assert_eq!(text(&app), "one\ntwo\nlater three\n");
    assert!(app.run_action(Action::WorkspaceCheckpoints));
    assert_eq!(app.overlays.context_menu.as_ref().unwrap().entries.len(), 3);
    app.run_menu_command(Choice(1));
    app.run_menu_command(Choice(1));
    app.run_menu_command(Choice(0));
    assert!(!app.batch_review().unwrap().checkable());
    assert!(!app.batch_review().unwrap().apply_enabled());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn workspace_checkpoints_reject_late_edits_and_show_unambiguous_renames() {
    let dir = sample_folder("workspace-checkpoint-late");
    let home = tempfile::tempdir().unwrap();
    let file = dir.join("a.txt");
    let prior = dir.join("s.md");
    std::fs::write(&prior, "moved text").unwrap();
    let mut app = app_with(&file, false);
    app.backup.root = Some(home.path().join("backups"));
    record(&mut app, "base");
    std::fs::rename(&prior, dir.join("t.md")).unwrap();
    app.run(Command::Insert("user ".into()));
    latest(&mut app);
    assert_eq!(app.batch_review().unwrap().rows.len(), 2);
    assert!(app.batch_review().unwrap().rows[1].name.starts_with("R "));
    app.press_batch(BatchAction::All);
    app.press_batch(BatchAction::Apply);
    std::fs::write(&file, "external\n").unwrap();
    app.run_menu_command(Choice(0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "external\n");
    assert!(text(&app).starts_with("user "));
    assert!(!prior.exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn three_way_merge_previews_conflicts_uses_choice_and_keeps_undo() {
    let dir = sample_folder("disk-merge");
    let file = dir.join("a.txt");
    std::fs::write(&file, "a\nb\nc\n").unwrap();
    let mut app = app_with(&file, false);
    app.run(Command::Insert("mine ".into()));
    std::fs::write(&file, "disk a\nb\nchanged c\n").unwrap();
    app.check_disk();
    paint(&mut app);
    let (_, buttons) = app.hits.conflict_card.as_ref().unwrap();
    assert!(
        buttons
            .iter()
            .any(|(_, action)| *action == ConflictAction::Merge)
    );
    app.resolve_conflict(ConflictAction::Merge);
    assert!(!app.batch_review().unwrap().apply_enabled());
    assert_eq!(app.batch_review().unwrap().rows.len(), 2);
    app.press_batch(BatchAction::Select(1));
    app.press_batch(BatchAction::Apply);
    app.run_menu_command(Choice(2));
    shoot_if_asked(&mut app, "merge-disk");
    assert_eq!(app.batch_review().unwrap().selected, 0);
    app.press_batch(BatchAction::Apply);
    assert_eq!(text(&app), "mine a\ndisk a\nb\nchanged c\n");
    assert!(!app.editor.active().unwrap().in_conflict());
    assert!(app.editor.active().unwrap().is_dirty());
    app.run(Command::Undo);
    assert_eq!(text(&app), "mine a\nb\nc\n");
    app.run(Command::Undo);
    assert!(app.editor.active().unwrap().is_dirty());
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "disk a\nb\nchanged c\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn three_way_merge_rechecks_disk_when_unchanged_timestamp_would_hide_a_write() {
    let dir = sample_folder("disk-merge-late");
    let file = dir.join("a.txt");
    std::fs::write(&file, "a\nb\nc\n").unwrap();
    let mut app = app_with(&file, false);
    app.run(Command::Insert("mine ".into()));
    std::fs::write(&file, "a\nb\nchanged\n").unwrap();
    app.check_disk();
    app.resolve_conflict(ConflictAction::Merge);
    assert!(app.batch_review().unwrap().apply_enabled());
    rewrite_preserving_mtime(&file, "a\nb\nCHANGED\n");
    app.press_batch(BatchAction::Apply);
    assert_eq!(text(&app), "mine a\nb\nc\n");
    assert!(app.editor.active().unwrap().in_conflict());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn workspace_checkpoints_preserve_crlf_and_bom_for_selected_hunks() {
    let dir = sample_folder("checkpoint-crlf");
    let home = tempfile::tempdir().unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, "\u{feff}a\r\nb\r\nc\r\n").unwrap();
    let mut app = app_with(&file, false);
    app.backup.root = Some(home.path().join("backups"));
    app.run(Command::Insert("target ".into()));
    record(&mut app, "base");
    app.run(Command::Undo);
    app.jump_to(2, 0, 0);
    app.run(Command::Insert("keep ".into()));
    latest(&mut app);
    assert_eq!(app.batch_review().unwrap().rows.len(), 3);
    app.press_batch(BatchAction::Toggle(1));
    app.press_batch(BatchAction::Apply);
    app.run_menu_command(Choice(0));
    assert_eq!(text(&app), "target a\r\nb\r\nkeep c\r\n");
    app.editor.active_mut().unwrap().save().unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "\u{feff}target a\r\nb\r\nkeep c\r\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn workspace_checkpoints_restore_last_file_under_an_empty_directory() {
    let dir = sample_folder("checkpoint-empty-directory");
    let home = tempfile::tempdir().unwrap();
    let sub = dir.join("code");
    let path = sub.join("a.rs");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(&path, "text").unwrap();
    let mut app = app_with(&dir.join("a.txt"), false);
    app.backup.root = Some(home.path().join("backups"));
    record(&mut app, "base");
    std::fs::remove_file(&path).unwrap();
    latest(&mut app);
    assert_eq!(app.batch_review().unwrap().rows.len(), 1);
    app.press_batch(BatchAction::All);
    app.press_batch(BatchAction::Apply);
    app.run_menu_command(Choice(0));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "text");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn three_way_merge_preserves_external_line_ending_change() {
    let dir = sample_folder("disk-merge-crlf");
    let file = dir.join("a.txt");
    std::fs::write(&file, "a\r\nb\r\n").unwrap();
    let mut app = app_with(&file, false);
    app.run(Command::Insert("mine ".into()));
    std::fs::write(&file, "a\r\nb\n").unwrap();
    app.check_disk();
    app.resolve_conflict(ConflictAction::Merge);
    assert!(app.batch_review().unwrap().apply_enabled());
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .diff_view()
            .unwrap()
            .hunks
            .len(),
        1
    );
    app.press_batch(BatchAction::Apply);
    assert_eq!(text(&app), "mine a\r\nb\n");
    assert!(app.editor.active().unwrap().is_dirty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn workspace_checkpoints_confirm_only_the_reviewed_selection() {
    let dir = sample_folder("checkpoint-confirm");
    let home = tempfile::tempdir().unwrap();
    let file = dir.join("a.txt");
    let missing = dir.join("removed.txt");
    std::fs::write(&missing, "saved").unwrap();
    let mut app = app_with(&file, false);
    app.backup.root = Some(home.path().join("backups"));
    record(&mut app, "base");
    app.run(Command::Insert("local ".into()));
    std::fs::remove_file(&missing).unwrap();
    latest(&mut app);
    app.press_batch(BatchAction::Toggle(0));
    app.press_batch(BatchAction::Apply);
    app.press_batch(BatchAction::Toggle(1));
    app.run_menu_command(Choice(0));
    assert!(!missing.exists());
    assert!(app.batch_review().is_some());
    let _ = std::fs::remove_dir_all(dir);
}
