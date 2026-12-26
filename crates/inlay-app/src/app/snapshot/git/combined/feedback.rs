//! 在真实仓库中验证批注的定位、状态、跨版本保存与合并边界。
use super::*;
use crate::app::input::context_menu::MenuCommand::Choice;

#[test]
fn branch_review_notes_anchor_selected_lines_and_export_only_open_items() {
    let Some((mut app, root)) = git_app("feedback-notes", false) else {
        return;
    };
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    git_in(&root, &["switch", "-qc", "topic"]);
    let file = root.join("note.txt");
    std::fs::write(&file, "one\ntwo\nthree\nfour\n").unwrap();
    git_in(&root, &["add", "note.txt"]);
    git_in(&root, &["commit", "-qm", "note"]);
    let review = |app: &mut App| {
        app.git_refresh();
        app.git_compare_branch("refs/heads/main".into(), "main".into(), false);
        paint(app);
        app.open_branch_review(false);
        paint(app);
    };
    review(&mut app);
    for (range, msg) in [((14, 4), "check range"), ((1, 1), "second note")] {
        let Body::Ready(v) = &mut app.git.combined.as_mut().unwrap().sections[0].body else {
            panic!()
        };
        v.read_selection = Some(inlay_editor::diff_view::ReadSelection { side: RIGHT, range });
        press_review_button(&mut app, CombinedHit::Note(0));
        app.bars.goto_input.as_mut().unwrap().set_text(msg);
        app.submit_prompt();
    }
    let notes = app.combined_tab().unwrap().branch_notes().unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!((notes[0].first, notes[0].last), (2, 3));
    assert_eq!((notes[1].first, notes[1].last), (1, 1));
    press_review_button(&mut app, CombinedHit::Notes);
    app.run_menu_command(Choice(1));
    app.run_menu_command(Choice(0));
    assert_eq!(view(&app, 0).read_selection.unwrap().range, (4, 14));
    assert!(
        app.combined_tools()
            .iter()
            .any(|(target, _)| *target == CombinedHit::Note(0))
    );
    press_review_button(&mut app, CombinedHit::Notes);
    app.run_menu_command(Choice(2));
    app.run_menu_command(Choice(5));
    app.run_menu_command(Choice(0));
    app.run_menu_command(Choice(0));
    let text = app.clipboard_text().unwrap();
    assert!(
        text.contains("note.txt · L2–3") && text.contains("check range"),
        "{text}"
    );
    assert!(!text.contains("second note") && !text.contains("one\n"));
    app.save_session();
    let state = inlay_config::State::parse(&app.state.to_json());
    let restored = &state.session_for(&root).unwrap().branch_reviews[0]
        .progress
        .comments;
    assert_eq!(restored[1].state, inlay_config::ReviewState::Resolved);
    std::fs::write(&file, "one\ntwo\nmodified\n").unwrap();
    git_in(&root, &["commit", "-qam", "change"]);
    review(&mut app);
    press_review_button(&mut app, CombinedHit::Notes);
    shoot_if_asked(&mut app, "git-feedback");
    assert!(app.menu_label(Choice(1)).title.contains("需重看"));
    app.run_menu_command(Choice(0));
    app.run_menu_command(Choice(2));
    app.run_menu_command(Choice(1));
    app.run_menu_command(Choice(0));
    let text = app.clipboard_text().unwrap();
    assert!(text.contains("second note") && !text.contains("check range"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn branch_review_merge_pins_the_reviewed_tip_and_checks_both_refs_again() {
    let Some((mut app, root)) = git_app("feedback-pinned", false) else {
        return;
    };
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    git_in(&root, &["switch", "-qc", "topic"]);
    let path = root.join("pin.txt");
    std::fs::write(&path, "seen\n").unwrap();
    git_in(&root, &["add", "pin.txt"]);
    git_in(&root, &["commit", "-qm", "seen"]);
    git_in(&root, &["switch", "-q", "main"]);
    app.git_refresh();
    app.git_compare_branch("refs/heads/topic".into(), "topic".into(), true);
    paint(&mut app);
    app.open_branch_review(false);
    paint(&mut app);
    assert!(!app.combined_tab().unwrap().can_merge_reviewed());
    press_review_button(&mut app, CombinedHit::Review(0));
    assert!(app.combined_tab().unwrap().can_merge_reviewed());
    press_review_button(&mut app, CombinedHit::MergeReviewed);
    assert!(app.menu_label(Choice(0)).title.contains("topic"));
    git_in(&root, &["switch", "-q", "topic"]);
    std::fs::write(&path, "late\n").unwrap();
    git_in(&root, &["commit", "-qam", "late"]);
    git_in(&root, &["switch", "-q", "main"]);
    app.run_menu_command(Choice(0));
    app.poll_git();
    assert!(!path.exists(), "源分支改变后旧确认必须失效");
    app.notices.clear();
    app.press_combined(CombinedHit::MergeReviewed);
    assert!(app.menu_label(Choice(0)).subtitle.unwrap().contains("更新"));
    app.run_menu_command(Choice(0));
    app.poll_git();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "seen\n");
    // 目标分支已前进，不能复用旧比较发起合并。
    app.press_combined(CombinedHit::MergeReviewed);
    assert!(app.menu_label(Choice(0)).title.contains("重新比较"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn branch_review_reusing_preview_keeps_commit_and_local_comments_separate() {
    let Some((mut app, root)) = git_app("feedback-switch", false) else {
        return;
    };
    let oid = app.git.status.as_ref().unwrap().oid.clone().unwrap();
    assert!(app.run_action(Action::GitShowAllChanges));
    paint(&mut app);
    let local = section_of(&app, "src/main.rs");
    press_review_button(&mut app, CombinedHit::Note(local));
    app.bars.goto_input.as_mut().unwrap().set_text("working");
    app.submit_prompt();
    app.save_session();
    press_review_button(&mut app, CombinedHit::Note(local));
    let crate::app::PromptKind::ReviewNote {
        review_id,
        index,
        draft,
    } = app.bars.prompt_kind.clone()
    else {
        panic!("missing note prompt")
    };
    app.submit_prompt();
    app.open_commit_changes(&oid, None, "original");
    paint(&mut app);
    app.save_review_note(review_id, index, *draft, "stale input");
    assert!(
        app.combined_tab()
            .unwrap()
            .branch_notes()
            .unwrap()
            .is_empty()
    );
    let file = section_of(&app, "src/main.rs");
    app.press_combined(CombinedHit::Note(file));
    app.bars.goto_input.as_mut().unwrap().set_text("commit");
    app.submit_prompt();
    app.save_session();
    assert!(app.run_action(Action::GitShowAllChanges));
    paint(&mut app);
    assert_eq!(
        app.combined_tab().unwrap().branch_notes().unwrap()[0].text,
        "working"
    );
    app.open_commit_changes(&oid, None, "original");
    paint(&mut app);
    assert_eq!(
        app.combined_tab().unwrap().branch_notes().unwrap()[0].text,
        "commit"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn review_notes_follow_the_repository_across_workspace_switches() {
    let Some((mut app, root)) = git_app("notes-repo-a", false) else {
        return;
    };
    let other = search_folder("notes-repo-b");
    assert!(make_repo(&other));
    for (repo, message) in [(&root, "first"), (&other, "second")] {
        app.git_set_root(Some(repo.clone()));
        app.open_combined(None);
        paint(&mut app);
        assert!(
            app.combined_tab()
                .unwrap()
                .branch_notes()
                .unwrap()
                .is_empty()
        );
        let i = section_of(&app, "src/main.rs");
        app.press_combined(CombinedHit::Note(i));
        app.bars.goto_input.as_mut().unwrap().set_text(message);
        app.submit_prompt();
        app.save_session();
    }
    app.state = inlay_config::State::parse(&app.state.to_json());
    for (repo, expected) in [(&root, "first"), (&other, "second")] {
        app.git_set_root(Some(repo.clone()));
        app.open_combined(None);
        paint(&mut app);
        let notes = app.combined_tab().unwrap().branch_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].text, expected);
        app.save_session();
    }
    let _ = std::fs::remove_dir_all(other);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn review_merge_protects_ignored_target_files() {
    for name in ["review-ignored-ff", "review-ignored-merge"] {
        let Some((mut app, root)) = git_app(name, false) else {
            return;
        };
        std::fs::write(root.join(".gitignore"), "local.env\n").unwrap();
        git_in(&root, &["add", "-A"]);
        git_in(&root, &["commit", "-qm", "base"]);
        git_in(&root, &["switch", "-qc", "topic"]);
        let path = root.join("local.env");
        std::fs::write(&path, "reviewed\n").unwrap();
        git_in(&root, &["add", "-f", "local.env"]);
        git_in(&root, &["commit", "-qm", "add"]);
        git_in(&root, &["switch", "-q", "main"]);
        if name == "review-ignored-merge" {
            git_in(
                &root,
                &["commit", "--allow-empty", "-qm", "target advanced"],
            );
        }
        app.git_refresh();
        app.git_compare_branch("refs/heads/topic".into(), "topic".into(), true);
        app.open_branch_review(false);
        app.press_combined(CombinedHit::Review(0));
        app.press_combined(CombinedHit::MergeReviewed);
        assert!(app.menu_label(Choice(0)).title.contains("topic"));
        std::fs::write(&path, "keep this\n").unwrap();
        app.run_menu_command(Choice(0));
        app.poll_git();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep this\n");
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn review_merge_requires_review_of_changed_file_mode_and_rewritten_history() {
    let Some((mut app, root)) = git_app("review-mode", false) else {
        return;
    };
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    git_in(&root, &["switch", "-qc", "topic"]);
    let path = root.join("script");
    std::fs::write(&path, "echo text\n").unwrap();
    git_in(&root, &["add", "script"]);
    git_in(&root, &["commit", "-qm", "new"]);
    let compare = |app: &mut App| {
        git_in(&root, &["switch", "-q", "main"]);
        app.git_refresh();
        app.git_compare_branch("refs/heads/topic".into(), "topic".into(), true);
    };
    compare(&mut app);
    app.open_branch_review(false);
    app.press_combined(CombinedHit::Review(0));
    assert!(app.combined_tab().unwrap().can_merge_reviewed());
    git_in(&root, &["switch", "-q", "topic"]);
    git_in(&root, &["update-index", "--chmod=+x", "script"]);
    git_in(&root, &["commit", "-qm", "execute"]);
    git_in(&root, &["restore", "script"]);
    compare(&mut app);
    app.open_branch_review(true);
    assert!(!app.combined_tab().unwrap().can_merge_reviewed());
    app.press_combined(CombinedHit::Review(0));
    assert!(app.combined_tab().unwrap().can_merge_reviewed());
    git_in(&root, &["switch", "-q", "topic"]);
    std::fs::write(&path, "echo amended\n").unwrap();
    git_in(&root, &["commit", "--amend", "-qam", "rewrite"]);
    compare(&mut app);
    let c = app.log_view().unwrap().compare.as_ref().unwrap();
    assert!(app.review_checkpoint(c).is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn review_note_exports_old_path_and_parent_after_rename_and_preserves_long_draft() {
    let Some((mut app, root)) = git_app("notes-old-side", false) else {
        return;
    };
    std::fs::write(root.join("before.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    app.git_refresh();
    let parent = app.git.status.as_ref().unwrap().oid.clone().unwrap();
    git_in(&root, &["switch", "-qc", "topic"]);
    git_in(&root, &["mv", "before.txt", "after.txt"]);
    std::fs::write(root.join("after.txt"), "new\ntwo\nthree\nfour\n").unwrap();
    git_in(&root, &["commit", "-qam", "rename"]);
    app.git_refresh();
    app.git_compare_branch("refs/heads/main".into(), "main".into(), false);
    app.open_branch_review(false);
    let Body::Ready(v) = &mut app.git.combined.as_mut().unwrap().sections[0].body else {
        panic!()
    };
    v.read_selection = Some(inlay_editor::diff_view::ReadSelection {
        side: inlay_editor::diff_view::LEFT,
        range: (0, 4),
    });
    app.press_combined(CombinedHit::Note(0));
    let long = "汉".repeat(6000);
    app.bars.goto_input.as_mut().unwrap().set_text(&long);
    app.submit_prompt();
    assert_eq!(app.bars.goto_input.as_ref().unwrap().text(), long);
    app.bars.goto_input.as_mut().unwrap().set_text("check old");
    app.submit_prompt();
    app.press_combined(CombinedHit::Notes);
    app.run_menu_command(Choice(0));
    app.run_menu_command(Choice(0));
    let text = app.clipboard_text().unwrap();
    assert!(
        text.contains("before.txt · L1") && text.contains(&parent),
        "{text}"
    );
    assert!(!text.contains("需重看"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn review_merge_cannot_mark_an_unrendered_gitlink_as_read() {
    let Some((mut app, root)) = git_app("review-submodule", false) else {
        return;
    };
    let oid = app.git.status.as_ref().unwrap().oid.clone().unwrap();
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    git_in(&root, &["switch", "-qc", "topic"]);
    git_in(
        &root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            "160000",
            &oid,
            "module",
        ],
    );
    git_in(&root, &["commit", "-qm", "submodule"]);
    git_in(&root, &["switch", "-q", "main"]);
    app.git_refresh();
    app.git_compare_branch("refs/heads/topic".into(), "topic".into(), true);
    app.open_branch_review(false);
    app.press_combined(CombinedHit::Review(0));
    let tab = app.combined_tab().unwrap();
    assert_eq!(tab.unavailable_count(), 1);
    assert!(!tab.can_merge_reviewed());
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn review_merge_preserves_ignored_dangling_parent_link() {
    let Some((mut app, root)) = git_app("review-ignored-parent", false) else {
        return;
    };
    std::fs::write(root.join(".gitignore"), "local\n").unwrap();
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    git_in(&root, &["switch", "-qc", "topic"]);
    let path = root.join("local");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("file"), "reviewed\n").unwrap();
    git_in(&root, &["add", "-f", "local/file"]);
    git_in(&root, &["commit", "-qm", "add"]);
    git_in(&root, &["switch", "-q", "main"]);
    git_in(&root, &["commit", "--allow-empty", "-qm", "diverge"]);
    app.git_refresh();
    app.git_compare_branch("refs/heads/topic".into(), "topic".into(), true);
    app.open_branch_review(false);
    app.press_combined(CombinedHit::Review(0));
    app.press_combined(CombinedHit::MergeReviewed);
    assert!(app.menu_label(Choice(0)).title.contains("topic"));
    std::os::unix::fs::symlink("absent", &path).unwrap();
    app.run_menu_command(Choice(0));
    app.poll_git();
    assert_eq!(std::fs::read_link(path).unwrap(), Path::new("absent"));
    let _ = std::fs::remove_dir_all(root);
}
