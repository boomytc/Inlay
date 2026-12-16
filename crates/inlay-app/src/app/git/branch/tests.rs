//! 分支操作的测试：提交视图「⋯」里的拉取、分支菜单里的拉取和推送、被占用的分支不能签出到
//! 新工作树。

use super::*;

impl App {
    /// 测试用：在 `root` 里做完了「拉取」，收下结果。
    #[cfg(unix)] // 只有 Unix 上的 Git 测试用到
    pub(in crate::app) fn pulled_in(&mut self, root: &Path) {
        let what = "拉取".to_owned();
        // 换目录之前起的操作：编号比后来起的都小。
        let _ = self.git.branch.results.sender().send(Done {
            id: 0,
            root: Some(root.into()),
            what,
            result: Ok((String::new(), Then::Nothing)),
        });
        self.poll_branch_ops();
    }
}

fn branch(name: &str, remote: bool, current: bool, upstream: Option<&str>) -> Branch {
    Branch {
        name: name.to_owned(),
        remote,
        current,
        upstream: upstream.map(str::to_owned),
        gone: false,
        oid: String::new(),
        time: 0,
        local: String::new(),
        ahead: 0,
        behind: 0,
    }
}

#[test]
fn branches_held_by_another_worktree_cannot_go_into_a_new_one() {
    use MenuCommand::GitBranch;
    let branches = [
        branch("main", false, true, None),
        branch("dev", false, false, None),
        branch("feat", false, false, None),
        branch("origin/feat", true, false, None),
        branch("origin/main", true, false, None),
        branch("gone", false, false, None),
    ];
    let items: Vec<MenuEntry> = (0..branches.len())
        .flat_map(|i| branch_ops(i, &branches, &["feat"], &["gone"], false, true, false))
        .collect();
    // 当前分支、被占用的（远程分支看同名的本地分支，`origin/main` 在 `main` 上）没有「在新
    // 工作树中签出」。
    // 被目录已不在的工作树占着：签出、删除都灰掉（git 不让），要先清理。
    for op in [BranchOp::Checkout, BranchOp::Delete] {
        assert!(items.contains(&MenuEntry::Item(GitBranch(op, 5), false)));
    }
    let offered: Vec<usize> = items
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item(GitBranch(BranchOp::NewWorktree, i), true) => Some(*i),
            _ => None,
        })
        .collect();
    assert_eq!(offered, [1]);
}

/// 本地分支有「拉取」「推送」：没有上游（含上游已被删除）、在其他工作树签出时不能拉取，没有
/// 远程时没有拉取；远程分支没有这两项。
#[test]
fn local_branches_can_be_pulled_and_pushed() {
    use MenuCommand::GitBranch;
    let states = |b: Branch, held: &[&str], busy: bool, remotes: bool| {
        let entries = branch_ops(0, &[b], held, &[], busy, remotes, false);
        let state = |op| {
            entries.iter().find_map(|e| match e {
                MenuEntry::Item(GitBranch(o, _), on) if *o == op => Some(*on),
                _ => None,
            })
        };
        (state(BranchOp::Pull), state(BranchOp::Push))
    };
    let tracked = || branch("dev", false, false, Some("origin/dev"));
    let mut gone = branch("old", false, false, None);
    gone.gone = true;
    let both = (Some(true), Some(true));
    assert_eq!(states(tracked(), &[], false, true), both);
    assert_eq!(
        states(
            branch("dev", false, true, Some("origin/dev")),
            &[],
            false,
            true
        ),
        both
    );
    assert_eq!(states(gone, &[], false, true), (Some(false), Some(true)));
    assert_eq!(
        states(tracked(), &["dev"], false, true),
        (Some(false), Some(true))
    );
    assert_eq!(
        states(tracked(), &[], true, true),
        (Some(false), Some(false))
    );
    assert_eq!(states(tracked(), &[], false, false), (None, Some(true)));
    let remote = branch("origin/dev", true, false, None);
    assert_eq!(states(remote, &[], false, true), (None, None));
}

#[test]
fn split_upstream_picks_the_longest_remote_prefix() {
    let remotes = ["origin".into(), "my/fork".into()];
    assert_eq!(
        split_upstream("my/fork/feat", &remotes),
        Some(("my/fork", "feat"))
    );
    assert_eq!(
        split_upstream("origin/dev", &remotes),
        Some(("origin", "dev"))
    );
    assert_eq!(split_upstream("other/dev", &remotes), None);
}

/// 网页两项（#1226）：远程仓库有网页、分支在远程仓库里（远程分支，或有上游的本地分支）时才有。
#[test]
fn web_links_are_offered_for_branches_on_the_remote() {
    use MenuCommand::GitBranch;
    let offered = |b: Branch, web: bool| {
        branch_ops(0, &[b], &[], &[], false, true, web)
            .iter()
            .any(|e| {
                matches!(
                    e,
                    MenuEntry::Item(GitBranch(BranchOp::OpenInBrowser, _), true)
                )
            })
    };
    assert!(offered(
        branch("dev", false, true, Some("origin/dev")),
        true
    ));
    assert!(offered(branch("origin/dev", true, false, None), true));
    assert!(!offered(branch("topic", false, false, None), true));
    assert!(!offered(branch("origin/dev", true, false, None), false));
}

/// 长耗时 Git 操作超过 `OP_NOTICE_DELAY` 后自动升格为右上角可点击「取消」的常驻进度通知，
/// 快速完成时保持安静；点击取消会触发 `Cancel` 令牌并关闭通知，子进程返回后释放 `running` 槽位。
#[test]
fn long_running_git_op_promotes_to_cancellable_notice_and_clears() {
    let mut app = App::for_test(Default::default(), Default::default());
    let now = Instant::now();
    let cancel = inlay_tools::format::Cancel::default();
    app.git.branch.started = 1;
    app.git.branch.running = Some(t!("git-op-pull").to_owned());
    app.git.branch.cancel = Some((1, cancel.clone()));
    app.git.branch.notice_due = Some(now + OP_NOTICE_DELAY);

    // 未到 1.5s 阈值前不弹出常驻通知，保持轻盈无打扰。
    let remaining = app.git_op_tick(now + Duration::from_millis(500));
    assert_eq!(remaining, Some(now + OP_NOTICE_DELAY));
    assert!(!app.notices.shows(NoticeKey::GitOp));

    // 超过阈值后自动升格为右上角可取消的进度通知。
    assert_eq!(app.git_op_tick(now + OP_NOTICE_DELAY), None);
    assert!(app.notices.shows(NoticeKey::GitOp));
    let notice = app.notices.top().expect("expected pinned git op notice");
    assert_eq!(notice.action, Some(NoticeAction::CancelGitOp));
    assert!(notice.busy());
    let notice_id = notice.id;

    // 点击通知上的「取消」：触发 Cancel 令牌、标记 declined 并立即关闭通知。
    app.run_notice_action(notice_id);
    assert!(cancel.is_cancelled());
    assert!(app.git.branch.declined);
    assert!(app.git.branch.cancel.is_none());
    assert!(!app.notices.shows(NoticeKey::GitOp));

    // 后台操作收到取消退出并回传结果后，释放 `running` 槽位且不弹错误通知。
    let _ = app.git.branch.results.sender().send(Done {
        id: 1,
        root: app.git.root.clone(),
        what: t!("git-op-pull").to_owned(),
        result: Err("cancelled".to_owned()),
    });
    app.poll_branch_ops();
    assert!(app.git.branch.running.is_none());
    assert!(!app.git.branch.declined);
    assert!(app.notices.top().is_none());

    // 操作超时升格后正常完成：自动关闭常驻进度通知并释放 `running`。
    let cancel2 = inlay_tools::format::Cancel::default();
    app.git.branch.started = 2;
    app.git.branch.running = Some(t!("git-op-fetch").to_owned());
    app.git.branch.cancel = Some((2, cancel2));
    app.git.branch.notice_due = Some(now + OP_NOTICE_DELAY);
    app.git_op_tick(now + OP_NOTICE_DELAY);
    assert!(app.notices.shows(NoticeKey::GitOp));
    let _ = app.git.branch.results.sender().send(Done {
        id: 2,
        root: app.git.root.clone(),
        what: t!("git-op-fetch").to_owned(),
        result: Ok((String::new(), Then::Nothing)),
    });
    app.poll_branch_ops();
    assert!(app.git.branch.running.is_none());
    assert!(app.git.branch.cancel.is_none());
    assert!(app.git.branch.notice_due.is_none());
    assert!(!app.notices.shows(NoticeKey::GitOp));
}

/// 高危破坏性确认弹窗的主按钮统一使用危险视觉标识（`destructive: true` 且绘制角色为
/// `ButtonRole::Destructive`），与常规确认弹窗（`ButtonRole::Primary`）明确区分。
#[test]
fn destructive_git_confirmations_use_danger_button_role() {
    use crate::view::{ButtonRole, alert_button_role as button_role};

    let mut app = App::for_test(Default::default(), Default::default());
    app.git.root = Some(PathBuf::from("/tmp/repo"));
    app.git.branches = vec![branch("main", false, true, Some("origin/main"))];

    // 强制推送确认：主按钮为危险操作。
    app.confirm_force_push(2);
    let alert = app.overlays.alert.take().unwrap();
    assert!(alert.buttons[0].destructive);
    assert_eq!(button_role(0, &alert.buttons[0]), ButtonRole::Destructive);
    assert_eq!(button_role(1, &alert.buttons[1]), ButtonRole::Normal);

    // 删除分支与强制删除分支确认：主按钮为危险操作。
    app.confirm_delete_branch("feature".into());
    let alert = app.overlays.alert.take().unwrap();
    assert!(alert.buttons[0].destructive);
    assert_eq!(button_role(0, &alert.buttons[0]), ButtonRole::Destructive);

    app.confirm_force_delete_branch("feature".into());
    let alert = app.overlays.alert.take().unwrap();
    assert!(alert.buttons[0].destructive);
    assert_eq!(button_role(0, &alert.buttons[0]), ButtonRole::Destructive);

    // 删除全部储藏确认：主按钮为危险操作。
    app.git.stashes.push(Stash {
        name: "stash@{0}".into(),
        oid: "1111111".into(),
        parents: Vec::new(),
        time: 0,
        local: String::new(),
        message: "WIP on main: test".into(),
    });
    app.confirm_drop_all_stashes();
    let alert = app.overlays.alert.take().unwrap();
    assert!(alert.buttons[0].destructive);
    assert_eq!(button_role(0, &alert.buttons[0]), ButtonRole::Destructive);

    // 常规撤销上次提交（不丢弃更改）：主按钮为普通 Primary，不是危险色。
    app.confirm_undo_commit(&inlay_git::LastCommit {
        oid: "abcdef1234567".into(),
        subject: "test".into(),
        message: "test".into(),
        time: 0,
        local: String::new(),
    });
    let alert = app.overlays.alert.take().unwrap();
    assert!(!alert.buttons[0].destructive);
    assert_eq!(button_role(0, &alert.buttons[0]), ButtonRole::Primary);
}
