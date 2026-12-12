//! 待提交更改的剪贴板范围与交付时序。
use super::*;
use crate::app::input::context_menu::{MenuCommand, MenuEntry};

pub(super) fn pending_text(app: &mut App) -> String {
    app.set_clipboard("unchanged".into(), false);
    assert!(app.run_action(Action::GitCopyPendingChangesAsPrompt));
    app.poll_commit();
    let text = app.clipboard_text().unwrap();
    assert!(text.contains("```diff"), "{text} {:?}", app.notices.text());
    text
}

#[test]
fn pending_copy_rechecks_the_selection_and_clipboard_on_delivery() {
    let Some((mut app, root)) = git_app("prompt-races", false) else {
        return;
    };
    let action = Action::GitCopyPendingChangesAsPrompt;
    app.run_action(Action::ShowCommit);
    let copy = MenuEntry::Item(MenuCommand::GitAction(action), true);
    assert!(
        app.commit_more_menu()
            .iter()
            .any(|item| matches!(item, MenuEntry::Submenu(_, items) if items.contains(&copy)))
    );
    app.open_palette();
    app.overlays
        .picker
        .input
        .set_text(">Copy Pending Changes as Prompt");
    app.picker_refresh();
    shoot_if_asked(&mut app, "copy-pending-palette");
    app.palette_accept();
    app.poll_commit();
    assert!(app.clipboard_text().unwrap().contains("src/main.rs"));
    let main = root.join("src/main.rs");
    app.set_clipboard("keep".into(), false);
    let deliver = app.delayed_prompt();
    app.set_commit_checked(std::slice::from_ref(&main), false);
    deliver(&mut app);
    assert_eq!(app.clipboard_text().as_deref(), Some("keep"));
    app.run_action(action);
    app.poll_commit();
    assert_eq!(app.clipboard_text().as_deref(), Some("keep"));
    app.set_commit_checked(&[main], true);
    let deliver = app.delayed_prompt();
    app.set_clipboard("newer".into(), false);
    deliver(&mut app);
    assert_eq!(app.clipboard_text().as_deref(), Some("newer"));
    app.git.commit.set_staging(true);
    app.run_action(action);
    app.poll_commit();
    assert_eq!(app.clipboard_text().as_deref(), Some("newer"));
    app.git.commit.set_staging(false);
    let deliver = app.delayed_prompt();
    app.settings_toggle(Setting::GitModule);
    deliver(&mut app);
    assert!(!app.action_available(action));
    assert_eq!(app.clipboard_text().as_deref(), Some("newer"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn new_file_prompt_bounds_binary_and_markdown_content() {
    let Some((mut app, root)) = git_app("prompt-bounds", false) else {
        return;
    };
    let binary = root.join("aa.dat");
    fs::write(&binary, b"\0private binary").unwrap();
    let md = root.join("ab.md");
    fs::write(
        &md,
        format!("```rs\n{}\n```\nend marker", "example\n".repeat(8000)),
    )
    .unwrap();
    let mut selected = vec![binary, md];
    for n in 0..65 {
        let file = root.join(format!("more-{n:02}.txt"));
        fs::write(&file, "example\n".repeat(500)).unwrap();
        selected.push(file);
    }
    app.git_refresh();
    app.set_commit_checked(&selected, true);
    let text = pending_text(&mut app);
    assert!(text.contains("Binary file") && !text.contains("private binary"));
    assert!(text.contains("````diff") && !text.contains("end marker"));
    assert!(text.contains("Truncated") && !text.contains("more-64.txt"));
    assert!(text.len() < 96 * 1024);
    assert!(!text.contains(root.to_str().unwrap()));
    assert_eq!(
        app.notices.text(),
        Some("已复制部分更改，内容有截断，仅供阅读")
    );
    let _ = fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn untracked_link_does_not_read_its_target() {
    let Some((mut app, root)) = git_app("prompt-link", false) else {
        return;
    };
    let path = root.join("link");
    fs::write(root.join(".git/target"), "do not copy").unwrap();
    std::os::unix::fs::symlink(".git/target", &path).unwrap();
    app.git_refresh();
    app.set_commit_checked(&[path], true);
    let text = pending_text(&mut app);
    assert!(text.contains("symbolic link") && !text.contains("do not copy"));
    let _ = fs::remove_dir_all(root);
}
