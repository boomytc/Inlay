//! Git 的窗口、仓库与只读任务分别持有资源。切换目录不会清掉用户的提交草稿。
use super::*;
use inlay_modules::{Builtin, Permission, Scope};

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
            self.git
                .summaries
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
            self.git.summaries_changed();
            self.git
                .summary_worktrees
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
            self.git.kept.clear();
        }
        self.git_discover();
        let root = self.git.repositories.first().cloned();
        self.git_set_root(root);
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
        let Ok((owner, _)) = self.link.shared.modules.activate(
            self.settings_modules(),
            Builtin::Git,
            Scope::Window(self.module_window()),
            Permission::File,
            false,
        ) else {
            return;
        };
        let listener = git::on_output(move || proxy.send_event(UserEvent::GitOutput).is_ok());
        self.git.output_subscription = owner.on_release(move || drop(listener)).ok();
        owner.ready();
    }

    /// 只读任务的取消信号由工作区接管，换目录、停用、退出窗口都会触发。
    pub(in crate::app) fn git_job(&self) -> Option<(Cancel, inlay_host::Cleanup)> {
        let (owner, _) = self
            .link
            .shared
            .modules
            .activate(
                self.settings_modules(),
                Builtin::GitTool,
                Scope::Workspace(self.module_window()),
                Permission::Process,
                false,
            )
            .ok()?;
        let signal = Cancel::default();
        let cancel = signal.clone();
        let guard = owner.on_release(move || cancel.cancel()).ok()?;
        owner.ready();
        Some((signal, guard))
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
        self.git.running = None;
        self.git.line_counts_running = None;
        self.git.summaries_running = None;
        self.git.scan_running = None;
        self.git.scan_again = false;
        if enabled {
            if self.editor.root().is_some()
                && let Ok((owner, _)) = self.link.shared.modules.activate(
                    self.settings_modules(),
                    Builtin::Git,
                    scope,
                    Permission::File,
                    false,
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
    /// 后台可能仍持有旧结果槽。替换整代而非清空容器，避免迟到写入再次填充缓存。
    fn release_workspace(&mut self) {
        self.repositories = Vec::new();
        self.followed = None;
        self.kept = HashMap::new();
        self.summaries = Default::default();
        self.summary_worktrees = Default::default();
        self.summary_divergence = Default::default();
        self.scanned = Default::default();
        self.added = Default::default();
        self.line_counts_done = Default::default();
        self.untracked_lines = Default::default();
        self.summaries_version = Default::default();
        self.summaries_changed();
        self.recent_branches = Vec::new();
        self.version_read = HashSet::new();
        self.auto_fetch = Default::default();
        self.decorations = HashMap::new();
        self.ignored_paths = HashSet::new();
        self.outcomes = Mailbox::default();
        self.prepared = Mailbox::default();
        self.recheck_due = None;
        self.again = false;
    }
}

#[cfg(all(test, unix))]
impl GitState {
    pub(in crate::app) fn detached(&self) -> bool {
        self.workspace.is_none()
            && self.summaries.lock().unwrap().is_empty()
            && self.kept.is_empty()
            && self.summary_worktrees.lock().unwrap().is_empty()
            && self.running.is_none()
            && self.scan_running.is_none()
            && self.summaries_running.is_none()
            && self.output_subscription.is_none()
    }
}
