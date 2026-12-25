//! 提交视图中同步、横幅、撤销与修改上一次提交的测试。

use super::*;
use crate::app::HistoryTarget;

#[test]
fn clean_local_repository_has_one_remote_setup_menu() {
    use crate::app::git::form::FormKind;
    let Some((mut app, root)) = git_app("git-remote-setup-menu", false) else {
        return;
    };
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-q", "-m", "Clean workspace"]);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    shoot_if_asked(&mut app, "remote-setup");
    let parts = app.commit_parts();
    let setup = CommitTarget::NextStep(SyncState::NoRemote);
    assert_eq!(app.commit_primary(), setup);
    let center = |rect: Rect| (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    for rect in [parts.commit, parts.commit_menu] {
        let (x, y) = center(rect);
        assert_eq!(crate::layout::hit(&app.hits.commit, x, y), Some(setup));
    }
    click(&mut app, center(parts.commit));
    shoot_if_asked(&mut app, "remote-setup-menu");
    assert_eq!(
        menu_commands(&app),
        [
            (MenuCommand::GitAction(Action::GitPublishGitHub), true),
            (MenuCommand::GitAddRemote, true),
        ]
    );
    app.run_menu_command(MenuCommand::GitAddRemote);
    assert!(matches!(
        app.overlays.form_dialog.as_ref().map(|d| &d.kind),
        Some(FormKind::Remote { editing: None })
    ));
    assert!(app.git.remotes.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_commit_button_menu_pushes_after_committing_or_amends() {
    use crate::app::input::context_menu::{MenuCommand, MenuEntry};

    // 与右键菜单的测试使用不同的仓库：两个测试并行运行，同一仓库会互相改写和删除文件。
    let Some((mut app, root)) = git_app("git-commit-button-menu", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    // 菜单里始终列出「提交并推送」和「修改上次提交」，默认不显示辅助行的「修改上次提交」勾选框，
    // 拆分按钮占满整行宽度。
    let amend = MenuEntry::Item(MenuCommand::CommitAmend, true);
    let pushes = |menu: &[MenuEntry]| {
        (menu.iter()).find_map(|entry| match entry {
            MenuEntry::Item(MenuCommand::CommitPush, enabled) => Some(*enabled),
            _ => None,
        })
    };
    app.stage_paths(&[root.join("src/main.rs")], true);
    app.poll_commit();
    let menu = app.commit_button_menu();
    assert_eq!(pushes(&menu), Some(true));
    assert!(menu.contains(&amend));
    let parts = app.commit_parts();
    assert!(parts.amend.is_none());
    assert!((parts.commit.right() - parts.commit_menu.x).abs() < 0.5);
    assert_eq!(parts.commit.x, parts.message.x);
    assert_eq!(parts.commit_menu.right(), parts.message.right());

    // 修改上一次提交时「修改上次提交」勾选框出现在按钮下方，即使没有改动也可以「提交并推送」；
    // 没有要提交的更改且不在修改上一次提交时，菜单里的「提交并推送」灰显。
    let entries = std::mem::take(&mut app.git.status.as_mut().unwrap().entries);
    app.git.commit.amend = true;
    assert!(app.commit_parts().amend.is_some());
    assert_eq!(pushes(&app.commit_button_menu()), Some(true));
    app.git.commit.amend = false;
    assert!(app.commit_parts().amend.is_none());
    assert_eq!(pushes(&app.commit_button_menu()), Some(false));
    app.git.status.as_mut().unwrap().entries = entries;

    // 「修改上次提交」启用时打勾，按钮写「修改提交」。
    assert!(!app.menu_checked(MenuCommand::CommitAmend));
    app.run_commit_menu_command(MenuCommand::CommitAmend);
    assert!(app.git.commit.amend);
    assert!(app.menu_checked(MenuCommand::CommitAmend));
    app.run_commit_menu_command(MenuCommand::CommitAmend);
    assert!(!app.git.commit.amend);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_last_local_commit_can_be_undone() {
    let Some((mut app, root)) = git_app("git-undo-commit", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.git_refresh();
    // 没有上游：上一次提交还没推送，可以撤销。
    let first = app.git.status.as_ref().unwrap().oid.clone().unwrap();
    assert_eq!(
        app.commit_undoable().map(|l| l.oid.clone()),
        Some(first.clone())
    );

    app.stage_paths(&[root.join("src/main.rs")], true);
    app.poll_commit();
    app.git.commit.message.set_text("加上改动\n\n正文");
    app.git_commit();
    let second = app.git.status.as_ref().unwrap().oid.clone().unwrap();
    assert_ne!(second, first);
    assert_eq!(app.commit_undoable().unwrap().subject, "加上改动");
    paint(&mut app);
    let parts = app.commit_parts();
    assert_eq!(parts.history.unwrap().bottom(), parts.worktrees.unwrap().y);
    assert_eq!(
        parts.worktrees.unwrap().bottom(),
        app.layout.sidebar.bottom()
    );
    assert!(
        !app.hits
            .commit
            .iter()
            .any(|(_, t)| *t == CommitTarget::History(HistoryTarget::Undo))
    );
    let i = app.history_head_index().unwrap();
    let target = CommitTarget::History(HistoryTarget::Commit(i));
    let row = app
        .hits
        .commit
        .iter()
        .find(|(_, t)| *t == target)
        .unwrap()
        .0;
    app.on_mouse_move(row.x + 40.0, row.y + row.h / 2.0);
    paint(&mut app);
    for target in [
        CommitTarget::History(HistoryTarget::Undo),
        CommitTarget::History(HistoryTarget::LastCommit),
    ] {
        let rect = app
            .hits
            .commit
            .iter()
            .find(|(_, t)| *t == target)
            .unwrap()
            .0;
        assert_eq!(
            crate::layout::hit(&app.hits.commit, rect.x + 1.0, rect.y + 1.0),
            Some(target)
        );
    }

    // 撤销：分支退回上一个提交，改动回到列表里，提交信息填回输入框。
    app.press_commit(CommitTarget::History(HistoryTarget::LastCommit));
    app.run_menu_command(MenuCommand::CommitCopyOid);
    let oid = app.commit_undoable().unwrap().oid.clone();
    assert_eq!(app.clipboard.copied.as_deref(), Some(oid.as_str()));
    app.press_commit(CommitTarget::History(HistoryTarget::LastCommit));
    let commands: Vec<_> = menu_commands(&app).into_iter().map(|(c, _)| c).collect();
    assert_eq!(
        commands,
        [
            MenuCommand::CommitUndo,
            MenuCommand::CommitAmend,
            MenuCommand::CommitCopyOid
        ]
    );
    // 「撤销」显示在当前提交行上，和菜单里的「撤销提交」是同一件事。
    app.press_commit(CommitTarget::History(HistoryTarget::Undo));
    // 先用提示框询问，确认按钮不标记为危险操作；确认后才撤销。
    assert_eq!(
        app.git.status.as_ref().unwrap().oid.as_deref(),
        Some(oid.as_str())
    );
    assert!(!app.overlays.alert.as_ref().unwrap().buttons[0].destructive);
    press_alert(&mut app, 0);
    let status = app.git.status.clone().unwrap();
    assert_eq!(status.oid.as_deref(), Some(first.as_str()));
    assert!(!status.entries.is_empty());
    assert_eq!(app.git.commit.message.text(), "加上改动\n\n正文");

    // 推送到上游以后不能撤销。
    git_in(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/repo.git",
        ],
    );
    git_in(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git_in(&root, &["branch", "-q", "--set-upstream-to=origin/main"]);
    app.git_refresh();
    assert!(app.commit_undoable().is_none());
    paint(&mut app);
    assert!(
        !app.hits
            .commit
            .iter()
            .any(|(_, t)| *t == CommitTarget::History(HistoryTarget::Undo))
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 上游被删除的分支：已经发布过的提交不能撤销；发布时推到它原来配置的远程，不是排在第一个的远程。
#[test]
fn a_deleted_upstream_keeps_its_commits_and_its_remote() {
    let Some((mut app, root)) = git_app("git-sync-gone", false) else {
        return;
    };
    let bare = |name: &str| root.with_extension(name);
    let (first, wanted) = (bare("gone-a.git"), bare("gone-z.git"));
    for (name, dir) in [("a-fork", &first), ("z-origin", &wanted)] {
        let _ = std::fs::remove_dir_all(dir);
        git_in(&root, &["init", "-q", "--bare", dir.to_str().unwrap()]);
        git_in(&root, &["remote", "add", name, dir.to_str().unwrap()]);
    }
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-q", "-m", "one"]);
    git_in(&root, &["push", "-q", "-u", "z-origin", "main"]);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    git_in(&root, &["commit", "-q", "--allow-empty", "-m", "two"]);
    git_in(&root, &["push", "-q", "z-origin", "main"]);
    git_in(&wanted, &["update-ref", "-d", "refs/heads/main"]);
    git_in(&root, &["update-ref", "-d", "refs/remotes/z-origin/main"]);
    app.git_refresh();
    paint(&mut app);
    let branch = (app.git.branches.iter()).find(|b| b.current).unwrap();
    assert!(branch.upstream.is_none() && branch.gone);
    let oid = app.git.status.as_ref().unwrap().oid.clone().unwrap();
    app.git.commit.last = Some(inlay_git::LastCommit {
        oid,
        subject: "two".to_owned(),
        message: String::new(),
        time: 0,
        local: String::new(),
    });
    assert!(app.commit_undoable().is_none());
    app.git.commit.last = None;

    assert_eq!(app.git_sync_state(), SyncState::Publish);
    app.open_status_menu(crate::app::StatusItem::GitSync);
    press_alert(&mut app, 0);
    let remote_has = |dir: &Path| {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "--verify", "--quiet", "refs/heads/main"])
            .output()
            .is_ok_and(|o| o.status.success())
    };
    assert!(remote_has(&wanted));
    assert!(!remote_has(&first));

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&first);
    let _ = std::fs::remove_dir_all(&wanted);
}

/// 和上游一致时点击同步控件获取远程更新：提示写明这一点，获取到的新提交随后显示出来。
#[test]
fn the_sync_control_fetches_when_in_sync() {
    let Some((mut app, root)) = git_app("git-sync-fetch", false) else {
        return;
    };
    let remote = root.with_extension("fetch-remote.git");
    let _ = std::fs::remove_dir_all(&remote);
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-q", "-m", "one"]);
    git_in(&root, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git_in(
        &root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git_in(&root, &["push", "-q", "-u", "origin", "main"]);
    git_in(&root, &["commit", "-q", "--allow-empty", "-m", "two"]);
    git_in(&root, &["push", "-q", "origin", "main"]);
    git_in(&root, &["reset", "-q", "--hard", "HEAD~1"]);
    git_in(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    assert_eq!(app.git_sync_state(), SyncState::InSync);
    let rect = (app.hits.status.iter())
        .find(|(_, item)| *item == crate::app::StatusItem::GitSync)
        .unwrap()
        .0;
    app.on_mouse_move(rect.x + 4.0, rect.y + 4.0);
    let tip = crate::view::tests::tooltip(&app).map(|(_, text)| text);
    assert_eq!(
        tip.as_deref(),
        Some("获取远程更新（已与 origin/main 同步）")
    );

    app.open_status_menu(crate::app::StatusItem::GitSync);
    assert_eq!(app.git_sync_state(), SyncState::Pull(1));

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&remote);
}

#[test]
fn a_rewritten_branch_is_not_force_pushed_without_confirmation() {
    let Some((mut app, root)) = git_app("git-sync-force", false) else {
        return;
    };
    let remote = root.with_extension("sync-remote.git");
    let _ = std::fs::remove_dir_all(&remote);
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-q", "-m", "one"]);
    git_in(&root, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git_in(
        &root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git_in(&root, &["push", "-q", "-u", "origin", "main"]);
    let pushed = |root: &Path| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["rev-parse", "origin/main"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    git_in(&root, &["commit", "-q", "--amend", "-m", "one, reworded"]);
    let before = pushed(&root);
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    assert!(matches!(app.git_sync_state(), SyncState::Both { .. }));

    // 同步发现需要强制推送：只用提示框询问，确认按钮标记为危险操作，上游不变。同步本身先确认
    // （见 `App::ask_push`）。
    app.open_status_menu(crate::app::StatusItem::GitSync);
    press_alert(&mut app, 0);
    assert_eq!(pushed(&root), before);
    assert!(app.overlays.alert.as_ref().unwrap().buttons[0].destructive);
    // 取消后还是不推送，可以再问一次。
    press_alert(&mut app, 1);
    assert_eq!(pushed(&root), before);
    app.open_status_menu(crate::app::StatusItem::GitSync);
    press_alert(&mut app, 0);

    // 确认后才替换上游。
    press_alert(&mut app, 0);
    assert_ne!(pushed(&root), before);
    assert_eq!(app.git_sync_state(), SyncState::InSync);

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&remote);
}

/// 仅领先上游（`behind == 0`）时点击状态栏同步控件直接走推送流程（`PushIntent::Push`），
/// 而不是先拉再推的同步确认框。
#[test]
fn the_sync_control_pushes_directly_when_only_ahead() {
    use crate::app::git::commit::PushIntent;
    use crate::app::git::form::{Direction, FormKind};

    let Some((mut app, root)) = git_app("git-sync-push-only", false) else {
        return;
    };
    let remote = root.with_extension("push-only-remote.git");
    let _ = std::fs::remove_dir_all(&remote);
    git_in(&root, &["add", "-A"]);
    git_in(&root, &["commit", "-q", "-m", "one"]);
    git_in(&root, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    git_in(
        &root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git_in(&root, &["push", "-q", "-u", "origin", "main"]);
    git_in(
        &root,
        &["commit", "-q", "--allow-empty", "-m", "local only"],
    );
    app.git_refresh();
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    assert_eq!(app.git_sync_state(), SyncState::Push(1));
    assert_eq!(
        app.commit_primary(),
        CommitTarget::NextStep(SyncState::Push(1))
    );
    for action in [
        crate::app::PickerPart::Fetch,
        crate::app::PickerPart::Pull,
        crate::app::PickerPart::Push,
    ] {
        let target = CommitTarget::History(HistoryTarget::Remote(action));
        let rect = app
            .hits
            .commit
            .iter()
            .find(|(_, t)| *t == target)
            .unwrap()
            .0;
        assert_eq!(
            crate::layout::hit(&app.hits.commit, rect.x + 3.0, rect.y + 3.0),
            Some(target)
        );
    }

    let menu = app.primary_action_menu();
    assert!(
        menu.contains(&crate::app::input::context_menu::MenuEntry::Item(
            MenuCommand::GitPush,
            true
        ))
    );
    assert!(!menu.iter().any(|entry| matches!(
        entry,
        crate::app::input::context_menu::MenuEntry::Item(MenuCommand::CommitPush, _)
    )));
    // 打开推送对话框（PushIntent::Push），而非同步确认提示框。
    app.open_status_menu(crate::app::StatusItem::GitSync);
    assert!(app.overlays.alert.is_none());
    let dialog = app.overlays.form_dialog.as_ref().unwrap();
    let FormKind::Transfer(form) = &dialog.kind else {
        panic!("expected transfer push dialog, got {:?}", dialog.kind);
    };
    assert_eq!(form.direction, Direction::Push(PushIntent::Push));

    // 提交后直接推送到上游并同步一致。
    app.submit_form_dialog();
    app.poll_branch_ops();
    assert!(app.overlays.form_dialog.is_none());
    assert_eq!(app.git_sync_state(), SyncState::InSync);

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&remote);
}

#[test]
fn undo_from_history_cannot_undo_a_different_head() {
    let Some((mut app, root)) = git_app("undo-stale-head", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    let last = app.commit_undoable().unwrap().clone();
    app.confirm_undo_commit(&last);
    git_in(&root, &["commit", "--allow-empty", "-qm", "replacement"]);
    app.git_refresh();
    let replacement = app.commit_undoable().unwrap().oid.clone();
    assert_ne!(replacement, last.oid);
    press_alert(&mut app, 0);
    app.poll_commit();
    app.git_refresh();
    assert_eq!(app.commit_undoable().unwrap().oid, replacement);
    let _ = std::fs::remove_dir_all(root);
}
