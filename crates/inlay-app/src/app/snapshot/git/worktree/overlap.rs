//! 从工作树行菜单核对分析结果和实际打开的提交内容。
use super::*;
use crate::app::input::context_menu::MenuCommand::{Choice, LocationOverlap};

#[test]
fn worktree_overlap_compares_the_same_base_and_opens_pinned_versions() {
    let Some((mut app, root)) = git_app("worktree-overlap", false) else {
        return;
    };
    for file in ["common.txt", "shared.txt"] {
        std::fs::write(root.join(file), "one\ntwo\nthree\n").unwrap();
    }
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    let linked = add_worktree(&root);
    for (dir, content, separate) in [
        (&root, "left\ntwo\nthree\n", "one\ntwo\nleft\n"),
        (&linked, "right\ntwo\nthree\n", "right\ntwo\nthree\n"),
    ] {
        std::fs::write(dir.join("common.txt"), content).unwrap();
        std::fs::write(dir.join("shared.txt"), separate).unwrap();
        std::fs::write(dir.join("binary.bin"), format!("\0{content}")).unwrap();
        git_in(dir, &["add", "-A"]);
        git_in(dir, &["commit", "-qm", "change"]);
    }
    std::fs::write(linked.join("only.txt"), "unique").unwrap();
    git_in(&linked, &["add", "only.txt"]);
    git_in(&linked, &["commit", "-qm", "unique"]);
    std::fs::write(linked.join("common.txt"), "do not include").unwrap();
    app.git_refresh();
    let i = app
        .git
        .worktrees
        .iter()
        .position(|tree| tree.path == linked)
        .unwrap();
    app.run_location_command(linked.clone(), Some(i), LocationOverlap);
    assert!(app.menu_label(Choice(0)).title.contains('2'));
    app.run_menu_command(Choice(0));
    shoot_if_asked(&mut app, "git-worktree-overlap");
    for (i, category, file) in [
        (1, "同区段", "common.txt"),
        (2, "需核对", "binary.bin"),
        (3, "不同区段", "shared.txt"),
        (4, "独有", "only.txt"),
    ] {
        let name = app.menu_label(Choice(i)).title;
        assert!(name.contains(category) && name.contains(file), "{name}");
    }
    app.run_menu_command(Choice(1));
    let other = (1..=2)
        .find(|i| app.menu_label(Choice(*i)).title.contains("feat"))
        .unwrap();
    app.run_menu_command(Choice(other));
    paint(&mut app);
    let doc = app.editor.active().unwrap();
    let v = doc.diff_view().expect("diff");
    assert_eq!(v.old.text, "one\ntwo\nthree\n");
    assert_eq!(v.new.text, "right\ntwo\nthree\n");
    assert_eq!(
        std::fs::read_to_string(linked.join("common.txt")).unwrap(),
        "do not include"
    );
    let _ = std::fs::remove_dir_all(linked);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn worktree_overlap_uses_all_three_tips_and_rejects_stale_choices() {
    let Some((mut app, root)) = git_app("worktree-criss-cross", false) else {
        return;
    };
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-qm", "base"]);
    let linked = add_worktree(&root);
    for (repo, name) in [(&root, "left"), (&linked, "right")] {
        std::fs::write(repo.join(name), name).unwrap();
        git_in(repo, &["add", name]);
        git_in(repo, &["commit", "-qm", name]);
        git_in(repo, &["branch", name]);
    }
    git_in(&root, &["merge", "-q", "--no-edit", "right"]);
    git_in(&linked, &["merge", "-q", "--no-edit", "left"]);
    // 前两个分支有两个最佳基线。第三个工作树取另一个，逐对归并会退回两者的祖先。
    let revision = |args: &[&str]| {
        let output = Command::new(git_program())
            .arg("-C")
            .arg(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let pair = revision(&["merge-base", "main", "feat"]);
    let left = revision(&["rev-parse", "left"]);
    let expected = if left == pair {
        revision(&["rev-parse", "right"])
    } else {
        left
    };
    let third = linked.with_extension("third");
    git_in(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            third.to_str().unwrap(),
            &expected,
        ],
    );
    app.git_refresh();
    let begin = |app: &mut App| {
        let at = |path: &Path| {
            app.git
                .worktrees
                .iter()
                .position(|tree| tree.path == path)
                .unwrap()
        };
        let (second, last) = (at(&linked), at(&third));
        app.run_location_command(linked.clone(), Some(second), LocationOverlap);
        app.run_menu_command(Choice(last + 1));
        assert!(app.menu_label(Choice(0)).title.contains('3'));
    };
    begin(&mut app);
    git_in(&root, &["commit", "--allow-empty", "-qm", "advance"]);
    app.run_menu_command(Choice(0));
    assert!(
        app.notices
            .text()
            .is_some_and(|msg| msg.contains("重新选择"))
    );
    app.notices.clear();
    app.git_refresh();
    begin(&mut app);
    app.run_menu_command(Choice(0));
    assert!(
        app.menu_label(Choice(0))
            .title
            .contains(crate::app::git::log::short(&expected))
    );
    for dir in [third, linked, root] {
        let _ = std::fs::remove_dir_all(dir);
    }
}
