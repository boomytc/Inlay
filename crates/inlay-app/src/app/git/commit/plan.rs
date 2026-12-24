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
    pub(super) targets: Vec<Repository>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Repository {
    pub root: PathBuf,
    name: String,
    head: Option<Head>,
    oid: Option<String>,
    ahead: u32,
    operation: Option<Operation>,
    files: Vec<PathBuf>,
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

    /// 桌面状态尚未刷新时，也拒绝把新换上的分支或其他文件带进确认过的提交。
    pub(super) fn verify(&self, git: &Git) -> Result<(), String> {
        if self.after != AfterCommit::Local || self.cross_repo() {
            for repo in &self.targets {
                let status = git.status(&repo.root, &Default::default())?;
                if status.head != repo.head
                    || status.oid != repo.oid
                    || status.operation != repo.operation
                    || (self.after != AfterCommit::Local && status.ahead != repo.ahead)
                    || status.truncated
                    || Repository::files(&status) != repo.files
                {
                    return Err(t!("git-commit-scope-changed").into());
                }
            }
        }
        Ok(())
    }
}

impl App {
    pub(super) fn commit_plan(&self, after: AfterCommit) -> Option<CommitPlan> {
        let current = self.git.root.clone()?;
        let status = self.git.status.as_ref()?;
        let mut targets = Vec::new();
        let mut include = |root: &Path, name: String, status: &Status, amend: bool| {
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
            targets,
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
            (choice == 0).then(|| UserEvent::GitCommitConfirmed(plan.clone()))
        });
    }

    pub(in crate::app) fn commit_confirmed(&mut self, plan: CommitPlan) {
        if self.git.commit.pending() {
            return;
        }
        self.git.commit.plan = Some(plan);
        self.git_commit_resumed();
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
