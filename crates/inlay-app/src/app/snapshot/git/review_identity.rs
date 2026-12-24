//! 已阅跟随比较两侧，不随整份暂存、撤回、恢复现场而丢失。
use super::*;
use crate::app::git::combined::CombinedHit;

#[test]
fn review_survives_whole_stage_and_unstage_but_not_changed_sides() {
    let Some((mut app, root)) = git_app("review-identity", true) else {
        return;
    };
    app.show_commit();
    assert!(app.run_action(Action::GitShowAllChanges));
    let path = root.join("src/main.rs");
    let reviewed = |app: &App| {
        let tab = app.combined_tab().unwrap();
        tab.sections
            .iter()
            .filter(|s| s.path == path)
            .map(|s| tab.reviewed(s))
            .collect::<Vec<_>>()
    };
    let index = |app: &App| {
        app.combined_tab()
            .unwrap()
            .sections
            .iter()
            .position(|s| s.path == path)
            .unwrap()
    };
    app.press_combined(CombinedHit::Review(index(&app)));
    assert_eq!(reviewed(&app), [true]);
    app.stage_paths(std::slice::from_ref(&path), true);
    app.poll_commit();
    app.git_refresh();
    shoot_if_asked(&mut app, "review-on-stage");
    assert_eq!(reviewed(&app), [true]);
    app.save_session();
    let state = inlay_config::State::parse(&app.state.to_json());
    drop(app);
    let mut app = blank_app(false);
    app.config.git_enabled = Some(true);
    app.state = state;
    app.open_folder_now(&root);
    paint(&mut app);
    assert_eq!(reviewed(&app), [true]);
    app.stage_paths(std::slice::from_ref(&path), false);
    app.poll_commit();
    app.git_refresh();
    paint(&mut app);
    assert_eq!(reviewed(&app), [true]);

    // 只把另一版内容放进暂存区，两段均必须重新核对。
    let original = fs::read(&path).unwrap();
    fs::write(&path, "fn changed() {}\n").unwrap();
    git_in(&root, &["add", "src/main.rs"]);
    fs::write(&path, original).unwrap();
    app.git_refresh();
    paint(&mut app);
    assert_eq!(reviewed(&app), [false, false]);
    app.press_combined(CombinedHit::Review(index(&app)));
    assert_eq!(reviewed(&app), [true, false]);
    git_in(&root, &["add", "src/main.rs"]);
    app.git_refresh();
    paint(&mut app);
    assert_eq!(reviewed(&app), [false]);
    app.press_combined(CombinedHit::Review(index(&app)));
    app.press_combined(CombinedHit::Review(index(&app)));
    app.stage_paths(std::slice::from_ref(&path), false);
    app.poll_commit();
    app.git_refresh();
    paint(&mut app);
    assert_eq!(reviewed(&app), [false]);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn review_completion_discloses_skipped_sections() {
    let Some((mut app, root)) = git_app("review-incomplete", false) else {
        return;
    };
    fs::write(root.join("src/blob.bin"), [0u8, 1, 2]).unwrap();
    app.git_refresh();
    assert!(app.run_action(Action::GitShowAllChanges));
    paint(&mut app);
    let tab = app.combined_tab().unwrap();
    assert_eq!(tab.unavailable_count(), 1);
    for i in 0..tab.sections.len() {
        app.press_combined(CombinedHit::Review(i));
    }
    app.press_combined(CombinedHit::NextUnread);
    assert!(
        app.status
            .message
            .as_deref()
            .unwrap()
            .contains("1 段无法比较")
    );
    let _ = fs::remove_dir_all(root);
}
