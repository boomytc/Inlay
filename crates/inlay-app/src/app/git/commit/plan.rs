//! 确认、提交和推送共用的仓库范围。当前仓库只决定窗口归属，不自动加入提交。
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AfterCommit {
    Local,
    Push,
    Sync,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommitPlan {
    pub(super) after: AfterCommit,
    current: PathBuf,
    message: String,
    pub(super) targets: Vec<Repository>,
    pub(super) indexes: HashMap<PathBuf, inlay_git::IndexSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Repository {
    pub root: PathBuf,
    name: String,
    head: Option<Head>,
    oid: Option<String>,
    ahead: u32,
    operation: Option<Operation>,
    pub(super) files: Vec<PathBuf>,
    pub options: inlay_git::CommitOptions,
}

/// 只有提交成功的仓库才有后续推送的目标。
#[derive(Debug, Clone)]
pub(super) struct Transfer {
    pub root: PathBuf,
    pub head: Option<Head>,
    pub oid: String,
}

impl Repository {
    fn files(status: &Status) -> Vec<PathBuf> {
        let mut files: Vec<_> = status
            .entries
            .iter()
            .filter(|e| e.staged.is_some() || e.conflicted())
            .map(|e| e.path.clone())
            .collect();
        files.sort_unstable();
        files
    }

    pub fn committed(self, oid: String) -> Transfer {
        Transfer {
            root: self.root,
            head: self.head,
            oid,
        }
    }

    fn describe(&self, after: AfterCommit) -> String {
        let branch = match &self.head {
            Some(Head::Branch(name) | Head::Detached(name)) => name.as_str(),
            None => "HEAD",
        };
        let files = if self.options.amend {
            t!("menu-commit-amend").to_owned()
        } else {
            t!("git-commit-target-files", count = self.files.len())
        };
        let mut label = format!("{} · {branch} · {files}", self.name);
        if after != AfterCommit::Local && self.ahead > 0 {
            label.push_str(" · ");
            label.push_str(&t!("git-commit-empty-ahead", count = self.ahead));
        }
        label
    }
}

impl CommitPlan {
    pub(super) fn cross_repo(&self) -> bool {
        self.targets
            .iter()
            .any(|target| target.root != self.current)
    }

    /// 界面可能还没读到提交前整理产生的对象号。实际索引在锁内单独核验。
    pub(super) fn same_scope(&self, current: &Self) -> bool {
        self.current == current.current
            && self.after == current.after
            && self.message == current.message
            && self.targets == current.targets
    }

    /// 暂存后 Git 可能把“删除 + 新增”合成一个改名。核对两端路径后，采用索引中的分组。
    pub(super) fn record_stage_all(
        &mut self,
        paths: &[PathBuf],
        status: &Status,
    ) -> Result<(), String> {
        let changed = || t!("git-commit-scope-changed").to_owned();
        let [repo] = self.targets.as_mut_slice() else {
            return Err(changed());
        };
        let staged = status
            .entries
            .iter()
            .filter(|e| e.staged.is_some())
            .flat_map(|e| e.from.iter().chain([&e.path]))
            .collect::<HashSet<_>>();
        if repo.root != self.current || staged != paths.iter().collect() {
            return Err(changed());
        }
        repo.files = Repository::files(status);
        self.indexes.insert(
            self.current.clone(),
            status.index.clone().ok_or_else(changed)?,
        );
        self.check_status(&self.targets[0], status)
    }

    fn check_status(&self, repo: &Repository, status: &Status) -> Result<(), String> {
        if status.head != repo.head
            || status.oid != repo.oid
            || status.operation != repo.operation
            || (self.after != AfterCommit::Local && status.ahead != repo.ahead)
            || status.truncated
            || Repository::files(status) != repo.files
            || status.index.is_none()
            || status.index.as_ref() != self.indexes.get(&repo.root)
        {
            return Err(format!("{}: {}", repo.name, t!("git-commit-scope-changed")));
        }
        Ok(())
    }

    /// 已经失效的确认不能先运行提交前工具。写回和提交仍各自在锁内检查。
    pub(super) fn verify(&self, git: &Git) -> Result<(), String> {
        for repo in &self.targets {
            self.check_status(repo, &git.status(&repo.root, &Default::default())?)?;
        }
        Ok(())
    }

    /// 所有仓库都核对通过后才允许提交第一个。核对和真正的 commit 使用同一份受保护的索引。
    pub(super) fn lock_indexes(&self, git: &Git) -> Result<Vec<inlay_git::LockedIndex>, String> {
        self.targets
            .iter()
            .map(|repo| {
                let lock = git.lock_index(&repo.root)?;
                self.check_status(repo, &lock.status()?)?;
                Ok(lock)
            })
            .collect()
    }
}

impl App {
    pub(super) fn commit_plan(&self, after: AfterCommit) -> Option<CommitPlan> {
        let current = self.git.root.clone()?;
        let status = self.git.status.as_ref()?;
        let mut targets = Vec::new();
        let mut indexes = HashMap::new();
        let mut include = |root: &Path, name: String, status: &Status, amend: bool| {
            if let Some(index) = &status.index {
                indexes.insert(root.to_owned(), index.clone());
            }
            targets.push(Repository {
                root: root.to_owned(),
                name,
                head: status.head.clone(),
                oid: status.oid.clone(),
                ahead: status.ahead,
                operation: status.operation,
                files: Repository::files(status),
                options: inlay_git::CommitOptions {
                    amend,
                    sign_off: self.state.sign_off_repos.iter().any(|r| r == root),
                    no_verify: self.git.commit.no_verify,
                },
            });
        };
        let amend = self.git.commit.amend;
        if amend
            || status.operation.is_some()
            || status
                .entries
                .iter()
                .any(|e| e.staged.is_some() || e.conflicted())
        {
            include(&current, self.git_current_repository_name(), status, amend);
        }
        if self.include_other_repositories() {
            for (i, root) in self.git.repositories.iter().enumerate() {
                if root != &current
                    && let Some(status) = self.git.summaries.get(root)
                    && status.operation.is_none()
                    && status.entries.iter().any(others::commits_staged)
                {
                    include(root, self.git_repository_name(i), status, false);
                }
            }
        }
        Some(CommitPlan {
            after,
            current,
            message: self.git.commit.message.text().trim().to_owned(),
            targets,
            indexes,
        })
    }

    pub(super) fn start_commit(&mut self, after: AfterCommit) {
        if self.git.commit.pending() {
            return;
        }
        let after = if self.git.commit.into.is_some() {
            AfterCommit::Local
        } else {
            after
        };
        let Some(plan) = self.commit_plan(after) else {
            return;
        };
        if self.missing_commit_message() {
            return;
        }
        if plan.targets.is_empty() {
            self.flash(t!("git-commit-nothing-checked"));
            return;
        }
        // 暂存时先更新行和勾选，真实对象号稍后才有。等它到达再显示确认框。
        if self.git.commit.staging_active()
            || self.git.commit.other_staging_active()
            || plan.indexes.len() != plan.targets.len()
        {
            self.git.commit.commit_queued = Some(plan);
            self.resume_queued_commit();
            return;
        }
        if after == AfterCommit::Local && !plan.cross_repo() {
            self.commit_confirmed(plan);
            return;
        }
        if after != AfterCommit::Local
            && plan
                .targets
                .iter()
                .any(|repo| !matches!(repo.head, Some(Head::Branch(_))))
        {
            self.flash(t!("git-push-detached"));
            return;
        }
        let names = plan
            .targets
            .iter()
            .map(|repo| repo.describe(after))
            .collect::<Vec<_>>()
            .join("\n");
        let count = plan.targets.len();
        let (message, detail, button) = match after {
            AfterCommit::Local => (
                t!("git-commit-multi-repo-confirm", count = count),
                t!(
                    "git-commit-multi-repo-confirm-detail",
                    count = count,
                    names = names
                ),
                t!("git-commit-multi-repo-confirm-button"),
            ),
            AfterCommit::Push => (
                t!("git-commit-push-confirm").to_owned(),
                format!("{}\n{names}", t!("git-commit-push-confirm-detail")),
                t!("git-commit-push-confirm-button"),
            ),
            AfterCommit::Sync => (
                t!("git-commit-sync-confirm").to_owned(),
                format!("{}\n{names}", t!("git-commit-sync-confirm-detail")),
                t!("git-commit-sync-confirm-button"),
            ),
        };
        let buttons = vec![
            AlertButton::new(button),
            AlertButton::cancel(t!("common-cancel")),
        ];
        self.show_alert(&message, &detail, buttons, None, move |choice, _| {
            (choice == 0).then(|| UserEvent::GitCommitConfirmed(Box::new(plan.clone())))
        });
    }

    /// 当前仓库与其他仓库可能分批刷新。在此期间不能把先前已确定的目标换成另一版。
    pub(in crate::app::git) fn resume_queued_commit(&mut self) {
        if self.git.commit.staging_active()
            || self.git.commit.other_staging_active()
            || self.git.running.is_some()
            || self.git.summaries_running.is_some()
        {
            return;
        }
        let Some(queued) = self.git.commit.commit_queued.take() else {
            return;
        };
        if self.commit_plan(queued.after).is_some_and(|plan| {
            queued.same_scope(&plan)
                && plan.indexes.len() == plan.targets.len()
                && queued
                    .indexes
                    .iter()
                    .all(|(root, index)| plan.indexes.get(root) == Some(index))
        }) {
            self.start_commit(queued.after);
        } else {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("git-commit-scope-changed"),
            );
        }
    }

    pub(in crate::app) fn commit_confirmed(&mut self, plan: CommitPlan) {
        if self.git.commit.pending() {
            return;
        }
        self.git.commit.plan = Some(plan);
        self.git_commit_resumed();
    }

    pub(super) fn warn_unverified(&mut self) -> bool {
        if self.git.commit.tests_overridden || !self.checks.suite.has_runs() {
            return false;
        }
        self.refresh_test_inputs();
        let Some(plan) = self.git.commit.plan.as_ref() else {
            return false;
        };
        // 测试读磁盘，部分暂存的索引内容即使刚跑完也未被验证。
        let partial = plan
            .targets
            .iter()
            .filter_map(|r| {
                if r.root == plan.current {
                    self.git.status.as_ref()
                } else {
                    self.git.summaries.get(&r.root)
                }
            })
            .flat_map(|s| &s.entries)
            .filter(|e| (e.staged.is_some() && e.unstaged.is_some()) || e.conflicted())
            .map(|e| &e.path)
            .collect();
        let paths = self.unverified_sources(plan.targets.iter().flat_map(|r| &r.files), &partial);
        if !paths.is_empty() {
            let plan = plan.clone();
            let formatted = self.git.commit.reformat_passed;
            let todo = self.git.commit.todo_passed;
            use crate::app::input::context_menu::MenuLabel;
            let detail = paths.join("\n");
            let cancel = MenuLabel {
                title: t!("common-cancel").to_owned(),
                subtitle: Some(t!("checks-stale-commit").to_owned()),
                tooltip: Some(detail.clone()),
            };
            let proceed = MenuLabel {
                title: t!("checks-continue").to_owned(),
                subtitle: Some(detail.clone()),
                tooltip: Some(detail),
            };
            self.show_choices(vec![(cancel, None), (proceed, None)], move |app, i| {
                if i != 1 || app.git.commit.pending() {
                    return;
                }
                // 仅本次确认免于重复提示，恢复后仍须验证计划和锁内索引。
                app.git.commit.tests_overridden = true;
                app.git.commit.reformat_passed = formatted;
                app.git.commit.todo_passed = todo;
                app.git.commit.plan = Some(plan.clone());
                app.git_commit_resumed();
            });
            return true;
        }
        false
    }

    pub(super) fn missing_commit_message(&mut self) -> bool {
        if self.git.commit.message.text().trim().is_empty()
            && !self
                .git
                .status
                .as_ref()
                .is_some_and(|s| s.operation == Some(Operation::Rebase))
        {
            self.flash(t!("git-commit-message-required"));
            self.focus = Focus::CommitMessage;
            return true;
        }
        false
    }
}

impl App {
    /// 只处理本次真实产生提交的仓库。每个仓库依据自己的上游决定同步、推送或发布。
    pub(super) fn transfer_commits(
        &mut self,
        transfers: Vec<Transfer>,
        after: AfterCommit,
        force: bool,
    ) {
        use crate::app::git::branch::{Then, keep_changes};
        let Some(first) = transfers.first() else {
            return;
        };
        let current = self.git.root.as_ref() == Some(&first.root);
        let sync = after == AfterCommit::Sync;
        if current && transfers.len() == 1 && self.push_intent().is_none() {
            return;
        }
        let rebase = self.pull_mode();
        let what = if sync {
            t!("git-op-sync")
        } else {
            t!("git-op-push")
        };
        // 强推询问只适用于当前仓库。其他仓库需要单独确认，不能代入当前仓库的授权。
        if sync && current && !force {
            self.git.commit.force_sync = transfers.clone();
        }
        self.git_operate_in(first.root.clone(), what.into(), move |git, _| {
            let mut warnings = Vec::new();
            let mut failures = Vec::new();
            let mut summary = String::new();
            for (index, transfer) in transfers.iter().enumerate() {
                let root = &transfer.root;
                let own = current && index == 0;
                let run = || {
                    let branch = git
                        .branches(root, &Default::default())?
                        .into_iter()
                        .find(|b| b.current && !b.remote);
                    let Some(branch) = branch.filter(|b| {
                        matches!(&transfer.head, Some(Head::Branch(name)) if name == &b.name)
                            && b.oid.starts_with(&transfer.oid)
                    }) else {
                        return Err(t!("git-commit-head-changed").to_owned());
                    };
                    let tracked = branch.upstream.is_some();
                    if sync && tracked {
                        keep_changes(git, root, what, |git| git.sync(root, force && own, rebase))
                    } else {
                        git.push(root, tracked)
                            .map(|s| (inlay_git::Synced::Done(s), Then::Nothing))
                    }
                };
                let name = inlay_editor::display_name(root);
                match run() {
                    Ok((inlay_git::Synced::NeedsForce(count), _)) if own => {
                        return Ok((String::new(), Then::ConfirmForcePush(count)));
                    }
                    Ok((inlay_git::Synced::NeedsForce(_), _)) => {
                        failures.push(format!("{name}: {}", t!("git-commit-sync-force")))
                    }
                    Ok((inlay_git::Synced::Done(s), then)) => {
                        if transfers.len() == 1 {
                            summary = s;
                        }
                        if let Then::Warn(warning) = then {
                            warnings.push(format!("{name}: {warning}"));
                        }
                    }
                    Err(error) => failures.push(format!("{name}: {error}")),
                }
            }
            let then = if warnings.is_empty() {
                Then::Nothing
            } else {
                Then::Warn(warnings.join("\n"))
            };
            if !failures.is_empty() {
                failures.extend(warnings);
                return Err(failures.join("\n"));
            }
            Ok((summary, then))
        });
    }
}
