//! Git 的窗口、仓库与只读任务分别持有资源。切换目录不会清掉用户的提交草稿。
use super::*;
use inlay_modules::{Builtin, Capability, Permission, Scope};

/// 一个任务独占一个结果通道。放弃任务会同时触发取消并断开通道，
/// 即使用户很快切回同一路径，旧结果也不能结束或覆盖新任务。
pub(super) struct GitTask<T> {
    signal: Cancel,
    _cancel: inlay_host::Cleanup,
    results: std::sync::mpsc::Receiver<T>,
}

impl<T> GitTask<T> {
    pub(super) fn start(
        slot: &mut Option<Box<Self>>,
        (signal, guard): (Cancel, inlay_host::Cleanup),
    ) -> (Cancel, std::sync::mpsc::Sender<T>) {
        let (sender, results) = std::sync::mpsc::channel();
        *slot = Some(Box::new(Self {
            signal: signal.clone(),
            _cancel: guard,
            results,
        }));
        (signal, sender)
    }

    pub(super) fn take(slot: &mut Option<Box<Self>>) -> Option<T> {
        use std::sync::mpsc::TryRecvError;
        let task = slot.as_ref()?;
        let result = if task.signal.is_cancelled() {
            None
        } else {
            match task.results.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
                Ok(value) => Some(value),
            }
        };
        *slot = None;
        result
    }
}

pub(super) struct Workspace {
    owner: inlay_host::ModuleHandle,
    directory: Option<inlay_host::ResourceLease<PathBuf>>,
}

impl App {
    pub(super) fn update_git_watch(&mut self, dir: Option<PathBuf>) {
        if let Some(workspace) = &mut self.git.workspace {
            workspace.directory = dir
                .filter(|path| {
                    !self
                        .editor
                        .root()
                        .is_some_and(|root| path.starts_with(root))
                })
                .and_then(|path| workspace.owner.try_own(path, |_| {}).ok());
        }
        if let Some(watcher) = &mut self.disk.watcher {
            let path = self
                .git
                .workspace
                .as_ref()
                .and_then(|ws| ws.directory.as_deref());
            watcher.watch_git_dir(path.map(PathBuf::as_path));
        }
    }

    pub(in crate::app) fn attach_git_watch(&self, watcher: &mut inlay_editor::Watcher) {
        if let Some(dir) = self
            .git
            .workspace
            .as_ref()
            .and_then(|ws| ws.directory.as_deref())
        {
            watcher.watch_git_dir(Some(dir));
        }
    }
    /// 在打开的目录或模块开关变化后重新确定仓库，并刷新一次。
    ///
    /// 目录本身不是仓库而第一层子目录中有仓库时使用第一个，其余仓库在位置选择器中切换；更深的
    /// 仓库由后台查找（[`App::git_scan_repositories`]）加入。
    pub(in crate::app) fn git_folder_changed(&mut self) {
        self.sync_git_lifetime();
        if !self.git_enabled() {
            return;
        }
        self.git.repositories.clear();
        self.load_repository_edits();
        self.git.followed = None;
        // 切换到同一仓库的另一个工作树时，已读取的状态仍然有效，切换后可立即显示。
        let same_repository = (self.editor.root()).is_some_and(|r| self.git.shares_repository(r));
        if !same_repository {
            self.git.summaries.clear();
            self.git.summaries_changed();
            self.git.summary_worktrees.clear();
            self.git.kept.clear();
            self.git.summary_divergence.clear();
            self.git.other_lines = Default::default();
        }
        self.git_discover();
        let root = self.git.repositories.first().cloned();
        if self.git.root == root && root.is_some() {
            // 同一仓库下切换工作区也会撤销在途读取和外部目录监听。
            self.git_refresh();
        } else {
            self.git_set_root(root);
        }
        self.git_scan_repositories();
    }

    /// 只有输出标签持有事件订阅。关闭最后一个视图无需等待下一次日志输出。
    pub(super) fn subscribe_git_output(&mut self) {
        if self.git.output_subscription.is_some() {
            return;
        }
        let Some(proxy) = self.link.proxy.clone() else {
            return;
        };
        let Ok((owner, _)) = self.link.shared.modules.acquire(
            self.settings_modules(),
            Builtin::Git,
            Scope::Window(self.module_window()),
            Capability::Panel,
            Permission::File,
        ) else {
            return;
        };
        let listener = git::on_output(move || proxy.send_event(UserEvent::GitOutput).is_ok());
        self.git.output_subscription = owner.on_release(move || drop(listener)).ok();
        owner.ready();
    }

    /// 只读任务的取消信号由工作区接管，换目录、停用、退出窗口都会触发。
    pub(in crate::app) fn git_job(&self) -> Option<(Cancel, inlay_host::Cleanup)> {
        self.git_tool_job(Permission::Process)
    }
    pub(super) fn git_file_job(&self) -> Option<(Cancel, inlay_host::Cleanup)> {
        let owner = self.native(
            Builtin::Git,
            Scope::Workspace(self.module_window()),
            Capability::Command,
            Permission::File,
        )?;
        Self::cancellable_git(&owner)
    }
    pub(super) fn git_tool_job(
        &self,
        permission: Permission,
    ) -> Option<(Cancel, inlay_host::Cleanup)> {
        let owner = self.native(
            Builtin::GitTool,
            Scope::Workspace(self.module_window()),
            Capability::Tool,
            permission,
        )?;
        Self::cancellable_git(&owner)
    }
    fn cancellable_git(owner: &inlay_host::ModuleHandle) -> Option<(Cancel, inlay_host::Cleanup)> {
        let signal = Cancel::default();
        let cancel = signal.clone();
        let guard = owner.on_release(move || cancel.cancel()).ok()?;
        Some((signal, guard))
    }

    pub(super) fn track_git_worker(&mut self) -> Option<inlay_host::Completion> {
        let owner = self.native(
            Builtin::GitTool,
            Scope::Window(self.module_window()),
            Capability::Tool,
            Permission::Process,
        )?;
        let completion = owner.background().ok()?;
        self.git.workers = Some(owner);
        Some(completion)
    }

    pub(super) fn sync_git_lifetime(&mut self) {
        let enabled = self.git_enabled();
        for watcher in self
            .disk
            .watcher
            .iter_mut()
            .chain(self.disk.extra_watchers.iter_mut())
        {
            watcher.set_git_enabled(enabled);
        }
        if !enabled
            && self.git.workspace.is_none()
            && self.git.root.is_none()
            && self.git.output_subscription.is_none()
            && self.git.scan_running.is_none()
        {
            return;
        }
        self.update_git_watch(None);
        self.git.workspace = None;
        let scope = Scope::Workspace(self.module_window());
        for module in [Builtin::Git, Builtin::GitTool] {
            self.link.shared.modules.revoke(&module.spec().id, scope);
        }
        self.git.cancel_refreshes();
        self.git.scan_running = None;
        self.git.added = None;
        self.git.scan_again = false;
        if enabled {
            if self.editor.root().is_some()
                && let Ok((owner, _)) = self.link.shared.modules.acquire(
                    self.settings_modules(),
                    Builtin::Git,
                    scope,
                    Capability::Command,
                    Permission::File,
                )
            {
                owner.ready();
                self.git.workspace = Some(Workspace {
                    owner,
                    directory: None,
                });
            }
            if self
                .git
                .output_document
                .is_some_and(|id| self.editor.document(id).is_some())
            {
                self.subscribe_git_output();
                self.refresh_git_output();
            }
            return;
        }
        self.git.output_subscription = None;
        self.git_set_root(None);
        self.git.release_workspace();
    }
}
impl GitState {
    pub(in crate::app) fn reap_workers(&mut self) {
        self.workers.take_if(|owner| owner.in_flight() == 0);
    }

    pub(super) fn cancel_refreshes(&mut self) {
        self.running = None;
        self.line_counts_running = None;
        self.summaries_running = None;
        self.auto_fetch = Default::default();
    }

    /// 后台可能仍持有旧结果槽。替换整代而非清空容器，避免迟到写入再次填充缓存。
    fn release_workspace(&mut self) {
        self.repositories = Vec::new();
        self.followed = None;
        self.kept = HashMap::new();
        self.summaries = Default::default();
        self.summary_worktrees = Default::default();
        self.summary_divergence = Default::default();
        self.other_lines = Default::default();
        self.untracked_lines = Default::default();
        self.summaries_changed();
        self.recent_branches = Vec::new();
        self.version_read = HashSet::new();
        self.tool.forget();
        self.decorations = HashMap::new();
        self.ignored_paths = HashSet::new();
        *self.places.get_mut() = None;
        self.push_preview = Default::default();
        self.transfer_commits = Default::default();
        self.clone_check = Default::default();
        self.prepared = Mailbox::default();
        self.recheck_due = None;
        self.again = false;
    }
}

#[cfg(all(test, unix))]
impl GitState {
    pub(in crate::app) fn detached(&self) -> bool {
        self.workspace.is_none()
            && self.summaries.is_empty()
            && self.kept.is_empty()
            && self.summary_worktrees.is_empty()
            && self.running.is_none()
            && self.scan_running.is_none()
            && self.line_counts_running.is_none()
            && self.added.is_none()
            && self.summaries_running.is_none()
            && self.output_subscription.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled() -> App {
        let mut app = App::for_test(Default::default(), Default::default());
        app.config.git_enabled = Some(true);
        app
    }

    fn tool_idle(app: &App) -> bool {
        app.link
            .shared
            .modules
            .diagnostics("test")
            .iter()
            .all(|d| d.id != Builtin::GitTool.spec().id)
    }

    #[test]
    fn disabled_git_refuses_discovery_and_releases_workers_after_actual_exit() {
        let mut app = enabled();
        assert!(app.git.clone_progress.is_none());
        let a = app.track_git_worker().unwrap();
        let b = app.track_git_worker().unwrap();
        app.config.git_enabled = Some(false);
        assert!(app.track_git_worker().is_none());
        drop(a);
        app.git.reap_workers();
        assert!(!tool_idle(&app));
        drop(b);
        app.git.reap_workers();
        assert!(tool_idle(&app));
        app.spawn_git(UserEvent::GitStatus, |result| {
            assert!(matches!(result, Err(inlay_git::Unavailable::Disabled)))
        });
        assert!(app.git.tool.0.get().is_none());
        assert!(tool_idle(&app));
    }

    #[test]
    fn worker_exit_without_delivery_releases_the_pending_slot() {
        let mut app = enabled();
        let job = app.git_job().unwrap();
        let (cancel, reply) = GitTask::start(&mut app.git.running, job);
        assert!(GitTask::take(&mut app.git.running).is_none());
        assert!(!cancel.is_cancelled());
        drop(reply);
        assert!(GitTask::take(&mut app.git.running).is_none());
        assert!(app.git.running.is_none());
        assert!(cancel.is_cancelled());
        assert!(tool_idle(&app));
    }

    #[test]
    fn returning_to_the_same_repository_rejects_the_first_status_even_if_queued() {
        let mut app = enabled();
        let root = PathBuf::from("project-a");
        app.git.root = Some(root.clone());
        let job = app.git_job().unwrap();
        let (first, late) = GitTask::start(&mut app.git.running, job);
        let stale = || Outcome {
            root: root.clone(),
            status: Err("retired".into()),
            missing: false,
            refs: None,
        };
        assert!(late.send(stale()).is_ok());
        app.git.clear_for(Some(Path::new("project-b")));
        app.git.root = Some(PathBuf::from("project-b"));
        app.git.clear_for(Some(&root));
        app.git.root = Some(root.clone());
        assert!(first.is_cancelled());
        let job = app.git_job().unwrap();
        let (current, sender) = GitTask::start(&mut app.git.running, job);
        assert!(late.send(stale()).is_err());
        app.poll_git();
        assert!(app.git.problem.is_none());
        assert!(!current.is_cancelled());
        assert!(app.git.running.is_some());
        let fresh = Outcome {
            status: Err("current".into()),
            ..stale()
        };
        assert!(sender.send(fresh).is_ok());
        app.poll_git();
        assert_eq!(app.git.problem.as_deref(), Some("current"));
        assert!(tool_idle(&app));
    }

    #[test]
    fn disabled_counts_and_replaced_summaries_cannot_install_late_results() {
        let mut app = enabled();
        let job = app.git_job().unwrap();
        let (lines, late) = GitTask::start(&mut app.git.line_counts_running, job);
        app.config.git_line_counts = Some(false);
        app.apply_git_line_counts();
        assert!(lines.is_cancelled());
        assert!(late.send(None).is_err());

        let job = app.git_job().unwrap();
        let (summary, late) = GitTask::start(&mut app.git.summaries_running, job);
        assert!(late.send(Some(Default::default())).is_ok());
        let job = app.git_job().unwrap();
        let (current, sender) = GitTask::start(&mut app.git.summaries_running, job);
        let version = app.git.summaries_version();
        assert!(summary.is_cancelled());
        assert!(late.send(None).is_err());
        app.poll_git();
        assert!(!current.is_cancelled());
        assert_eq!(app.git.summaries_version(), version);
        assert!(sender.send(Some(Default::default())).is_ok());
        app.poll_git();
        assert_eq!(app.git.summaries_version(), version + 1);
        assert!(tool_idle(&app));
    }

    #[test]
    fn failed_tool_lookup_releases_line_counts_and_summary_tasks() {
        let mut app = enabled();
        app.config.git_path = Some("missing-inlay-test-program/nonexistent".into());
        app.git.repositories = vec![PathBuf::from("first"), PathBuf::from("second")];
        app.git.root = Some(app.git.repositories[0].clone());
        app.git.status = Some(Status::default());
        app.panels.sidebar.view = SidebarView::Commit;
        app.git_read_summaries();
        app.git_count_lines();
        assert!(app.git.summaries_running.is_none());
        assert!(app.git.line_counts_running.is_none());
        assert!(tool_idle(&app));
    }

    #[test]
    fn scope_revocation_disallows_queued_results() {
        let mut app = enabled();
        let job = app.git_job().unwrap();
        let (current, sender) = GitTask::start(&mut app.git.summaries_running, job);
        assert!(sender.send(Some(Default::default())).is_ok());
        let version = app.git.summaries_version();
        app.link.shared.modules.close_window(app.module_window());
        assert!(current.is_cancelled());
        app.poll_git();
        assert_eq!(app.git.summaries_version(), version);
        assert!(app.git.summaries_running.is_none());
        assert!(tool_idle(&app));
    }
}
