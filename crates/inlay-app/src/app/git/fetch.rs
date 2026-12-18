//! 定时获取（`git.autoFetch`）：每隔 [`FETCH_PERIOD`] 在后台运行一次 `git fetch --all --prune`，
//! 分支行上与上游的差异随之更新，不用等用户手动获取。
//!
//! 后台获取不经过输入请求（没有 askpass）：需要密码或口令的远程直接失败，不弹出询问，也不提示。
//! 窗口完全看不见、有其他操作在进行时不获取，下一个周期再试。

use super::GitTask;
use std::time::{Duration, Instant};

use crate::app::{App, UserEvent};
use crate::askpass::Listener;

/// 两次获取之间的间隔，与常见编辑器的默认周期相同。
pub(in crate::app) const FETCH_PERIOD: Duration = Duration::from_secs(180);

/// 定时获取的状态。
#[derive(Default)]
pub(crate) struct AutoFetch {
    /// 下一次获取的时刻；尚未安排时为 `None`。
    next: Option<Instant>,
    /// 停用、换仓和关窗均撤销当前进程并关闭回复通道。
    running: Option<Box<GitTask<()>>>,
}

impl App {
    /// 到时刻就在后台获取一次，返回下一次要醒来的时刻；没有开启定时获取时为 `None`。
    ///
    /// 开启后的第一个周期立即获取一次：打开仓库时分支行上的差异就是新的。
    pub(in crate::app) fn auto_fetch_tick(&mut self, now: Instant) -> Option<Instant> {
        let on = self.config.git_auto_fetch == Some(true) && self.git_enabled();
        if !on || self.git.root.is_none() || self.git.remotes.is_empty() {
            self.git.auto_fetch = AutoFetch::default();
            return None;
        }
        let next = *self.git.auto_fetch.next.get_or_insert(now);
        if now < next {
            return Some(next);
        }
        self.git.auto_fetch.next = Some(now + FETCH_PERIOD);
        let busy = self.git.auto_fetch.running.is_some() || self.git.branch.running.is_some();
        if busy || self.unseen() {
            return self.git.auto_fetch.next;
        }
        let root = self.git.root.clone()?;
        let job = self.git_tool_job(inlay_modules::Permission::Network)?;
        let (cancel, done) = GitTask::start(&mut self.git.auto_fetch.running, job);
        let local_creds = inlay_git::shares_local_credentials(&root);
        let remember = self.config.git_remember_credentials != Some(false) && local_creds;
        let preferred = if local_creds {
            self.preferred_git_accounts(Some(&root))
        } else {
            Vec::new()
        };
        self.spawn_git(UserEvent::GitStatus, move |tool| {
            if let Ok(git) = tool
                && !cancel.is_cancelled()
            {
                // 端点只提供已保存的凭据，在获取结束时关闭。
                let listener = super::question::listen_unattended(remember, preferred);
                let askpass = listener.as_ref().and_then(Listener::askpass);
                let _ = git
                    .with_cancel(cancel)
                    .with_askpass(askpass)
                    .fetch_unattended(&root);
            }
            let _ = done.send(());
        });
        self.take_auto_fetch();
        self.git.auto_fetch.next
    }

    /// 后台的获取结束了：重新读取状态和分支，与上游的差异随之更新。
    pub(in crate::app) fn take_auto_fetch(&mut self) {
        if GitTask::take(&mut self.git.auto_fetch.running).is_none() {
            return;
        }
        self.git_refresh();
    }
}

#[test]
fn cancelling_automatic_fetch_disarms_the_timer_and_discards_its_completion() {
    let mut app = App::for_test(Default::default(), Default::default());
    app.config.git_enabled = Some(true);
    app.config.git_auto_fetch = Some(true);
    app.git.root = Some("repository".into());
    app.git.remotes.push("origin".into());
    let now = Instant::now();
    let next = now + FETCH_PERIOD;
    app.git.auto_fetch.next = Some(next);
    let job = app
        .git_tool_job(inlay_modules::Permission::Network)
        .unwrap();
    let (cancel, sender) = GitTask::start(&mut app.git.auto_fetch.running, job);
    assert_eq!(app.auto_fetch_tick(now), Some(next));
    assert!(!cancel.is_cancelled());
    app.config.git_auto_fetch = Some(false);
    assert_eq!(app.auto_fetch_tick(now), None);
    assert!(cancel.is_cancelled());
    assert!(sender.send(()).is_err());
    assert!(app.git.auto_fetch.next.is_none());
    assert!(app.git.auto_fetch.running.is_none());
    app.take_auto_fetch();
    assert!(app.git.running.is_none());
}
