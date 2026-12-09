//! 提交视图中文件行的测试：名称的省略、目录的显示和按钮的收起。

use super::*;

#[test]
fn long_commit_messages_scroll_with_the_wheel() {
    // 回归：提交信息超过最大行数时，滚轮无法滚动，每帧都回到光标所在的行。
    let Some((mut app, root)) = git_app("git-commit-message-scroll", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    let text: Vec<String> = (1..=30).map(|i| format!("第 {i} 行")).collect();
    app.git.commit.message.set_text(&text.join("\n"));
    paint(&mut app);
    // 光标在末尾，框内露出的是最后几行。
    let bottom = app.git.commit.message.view.scroll;
    assert!(bottom > 0.0);

    let message = app.commit_parts().message;
    app.pointer.mouse = (message.x + 20.0, message.y + 20.0);
    app.on_wheel(MouseScrollDelta::LineDelta(0.0, 2.0));
    paint(&mut app);
    let up = app.git.commit.message.view.scroll;
    assert!(up < bottom);
    // 往上滚过头停在第一行，不出现负的滚动量。
    for _ in 0..20 {
        app.on_wheel(MouseScrollDelta::LineDelta(0.0, 5.0));
    }
    paint(&mut app);
    assert_eq!(app.git.commit.message.view.scroll, 0.0);
    // 往下滚过头停在最后一行。
    for _ in 0..20 {
        app.on_wheel(MouseScrollDelta::LineDelta(0.0, -5.0));
    }
    paint(&mut app);
    assert_eq!(app.git.commit.message.view.scroll, bottom);

    // 键入文字后回到光标所在的行。
    app.on_wheel(MouseScrollDelta::LineDelta(0.0, 5.0));
    paint(&mut app);
    app.focus = Focus::CommitMessage;
    let end = app.git.commit.message.text().len();
    app.edit_field(|f| {
        f.set_caret(end, false);
        f.insert("！")
    });
    paint(&mut app);
    assert_eq!(app.git.commit.message.view.scroll, bottom);
    let _ = std::fs::remove_dir_all(&root);
}

/// 在终端里只暂存了一部分的文件与其他文件的处理相同：勾选框为全选，提交的是工作区里的内容，
/// 与暂存区无关。
#[test]
fn files_staged_in_the_terminal_commit_what_is_in_the_working_tree() {
    let Some((mut app, root)) = git_app("git-commit-partly-staged", false) else {
        return;
    };
    let main = root.join("src/main.rs");
    std::fs::write(&main, "staged\n").unwrap();
    git_in(&root, &["add", "src/main.rs"]);
    std::fs::write(&main, "staged\nnot staged\n").unwrap();
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    let status = app.git.status.clone().unwrap();
    let entry = status.entries.iter().find(|e| e.path == main).unwrap();
    assert!(entry.staged.is_some() && entry.unstaged.is_some());
    assert_eq!(app.git.commit.file_state(entry), Some(true));

    app.git.commit.message.set_text("提交工作区里的内容");
    app.git_commit();
    let head = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["show", "HEAD:src/main.rs"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&head.stdout),
        "staged\nnot staged\n"
    );
    let status = app.git.status.clone().unwrap();
    assert!(status.entries.iter().all(|e| e.path != main));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn top_compose_layout_and_line_height_limits() {
    let Some((mut app, root)) = git_app("git-commit-top-layout", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    paint(&mut app);

    // 顶部布局顺序：单仓库无独立分支行，标题行 -> 提交信息框 -> 提交按钮 -> 改动列表。
    let parts = app.commit_parts();
    let card = parts.card.unwrap();
    assert!(parts.location.is_none());
    assert!(parts.header.bottom() < parts.message.y);
    assert!(parts.message.bottom() < parts.commit.y);
    assert!(card.bottom() < parts.list.y);
    assert_eq!(parts.commit.x, parts.message.x);
    assert!((parts.commit.right() - parts.commit_menu.x).abs() < 0.5);
    assert_eq!(parts.commit_menu.right(), parts.message.right());

    // 默认 1 行高度，随行数长高到最多 10 行，超出 10 行时框高不再增加并允许滚动。
    let line_h = |n: usize| n as f32 * crate::app::MESSAGE_LINE + 2.0 * crate::app::MESSAGE_PAD;
    assert_eq!(parts.message_settled.h, line_h(1));
    for count in [1usize, 5, 10, 15] {
        let lines: Vec<String> = (1..=count).map(|i| format!("line {i}")).collect();
        app.git.commit.message.set_text(&lines.join("\n"));
        paint(&mut app);
        app.git.commit.message_motion = None;
        paint(&mut app);
        let expected = line_h(count.min(10));
        let p = app.commit_parts();
        assert_eq!(p.message_settled.h, expected, "count={count}");
        assert_eq!(p.message.h, expected, "count={count}");
    }
    assert!(app.git.commit.message.view.scroll > 0.0);

    // 开启「AI 生成提交信息」时按钮位于输入框内部右上角，不与文字区域重叠。
    app.config.git_generate_commit_message = Some(true);
    app.git.commit.message.set_text("");
    paint(&mut app);
    app.git.commit.message_motion = None;
    paint(&mut app);
    let p = app.commit_parts();
    let gen_rect = p.generate.unwrap();
    assert!(gen_rect.x >= p.message.x && gen_rect.right() <= p.message.right());
    assert!(gen_rect.y >= p.message.y && gen_rect.bottom() <= p.message.bottom());
    assert!(app.git.commit.message.view.area.right() <= gen_rect.x);

    // 工作区干净时顶部提交区仍保持显示。
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-q", "-m", "clean"]);
    app.git_refresh();
    paint(&mut app);
    assert!(app.commit_compose_shown() && app.commit_parts().card.is_some());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn commit_message_shortcuts_and_line_undo_with_diff_open() {
    let Some((mut app, root)) = git_app("git-commit-shortcuts-undo", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.git_preview_changes(&root.join("src/main.rs"));
    paint(&mut app);
    let active_id = app.editor.active().unwrap().id;
    let diff_before = app
        .editor
        .active()
        .unwrap()
        .diff
        .as_ref()
        .unwrap()
        .new
        .text
        .to_string();

    app.focus = Focus::CommitMessage;
    app.edit_field(|f| f.insert("first"));
    app.edit_field(|f| f.insert("\n"));
    app.edit_field(|f| f.insert("second"));
    assert_eq!(app.git.commit.message.text(), "first\nsecond");

    // 换行形成独立撤销边界，且打开差异预览时 Undo/Redo/SelectAll/Copy/Cut/Paste 仍作用于输入框。
    assert!(app.run_action(Action::Undo));
    assert_eq!(app.git.commit.message.text(), "first\n");
    assert_eq!(app.focus, Focus::CommitMessage);
    assert!(app.run_action(Action::Undo));
    assert_eq!(app.git.commit.message.text(), "first");
    assert!(app.run_action(Action::Redo));
    assert_eq!(app.git.commit.message.text(), "first\n");
    assert!(app.run_action(Action::Redo));
    assert_eq!(app.git.commit.message.text(), "first\nsecond");

    assert!(app.run_action(Action::SelectAll));
    assert!(app.run_action(Action::Copy));
    assert_eq!(app.clipboard.copied.as_deref(), Some("first\nsecond"));
    assert!(app.run_action(Action::Cut));
    assert_eq!(app.git.commit.message.text(), "");
    assert!(app.run_action(Action::Paste));
    assert_eq!(app.git.commit.message.text(), "first\nsecond");
    assert!(app.run_action(Action::Undo));
    assert_eq!(app.git.commit.message.text(), "");
    assert!(app.run_action(Action::Redo));
    assert_eq!(app.git.commit.message.text(), "first\nsecond");
    assert_eq!(app.focus, Focus::CommitMessage);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.id, active_id);
    let diff = doc.diff.as_ref().unwrap();
    assert!(!diff.editing);
    assert_eq!(diff.new.text.to_string(), diff_before);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn verbose_format_hints_are_omitted_and_short_sidebar_renders_safely() {
    let Some((mut app, root)) = git_app("git-commit-hints-tiny", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    let long_subject = "a".repeat(80);
    app.git
        .commit
        .message
        .set_text(&format!("{long_subject}\nsecond line without blank"));
    paint(&mut app);
    assert!(app.commit_message_hint().is_none());
    assert!(app.commit_parts().amend.is_none());

    // 侧栏极矮且启用 AI 按钮时，多行输入滚动条指示器不能因轨道过短而越界 panic。
    app.config.git_generate_commit_message = Some(true);
    let lines: Vec<String> = (1..=15).map(|i| format!("line {i}")).collect();
    app.git.commit.message.set_text(&lines.join("\n"));
    let renderer = offscreen(&app, (800.0, 180.0), SCALE);
    app.frame.renderer = Some(renderer);
    app.relayout();
    app.git.commit.message_motion = None;
    paint(&mut app);

    let _ = std::fs::remove_dir_all(&root);
}
