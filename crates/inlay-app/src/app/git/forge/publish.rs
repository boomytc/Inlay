//! 「发布到 GitHub…」工作流：支持未初始化目录自动初始化、无提交时勾选初始提交文件、
//! 选择个人/组织归属、Private/Public 可见性与 HTTPS/SSH 协议，一键建仓、绑定 `origin` 并推送。

use std::path::{Path, PathBuf};

use inlay_config::{GitAccount, GitProtocol};
use inlay_git::Git;
use inlay_i18n::t;
use inlay_tools::format::Cancel;

use super::github::{self, RepoOwner};
use super::{AfterLogin, ForgeEvent};
use crate::app::git::form::{FormDialog, FormKind, FormPlan};
use crate::app::git::question;
use crate::app::{App, NoticeKind, TextField, UserEvent};
use crate::askpass::Listener;
use crate::credentials;
use crate::layout::DialogPart;

/// 初始提交文件勾选列表展示的上限（防止超大目录卡顿界面）。
const MAX_CANDIDATE_FILES: usize = 500;

/// 扫描完成后才能区分主动选择空仓库和文件列表尚不可用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PublishSource {
    Loading(u64),
    Failed(String),
    Initial,
    Existing(String),
}

pub(crate) enum Candidates {
    Initial(Vec<String>, bool),
    Existing(String),
}

/// 「发布到 GitHub…」对话框的状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublishGitHubForm {
    /// 目标工作区目录（可能是尚未初始化的普通目录，也可能是已有 Git 仓库根）。
    pub dir: PathBuf,
    /// `dir` 当前是否已经是 Git 仓库。
    pub is_repo: bool,
    pub source: PublishSource,
    /// 初始提交可选文件（相对路径，是否勾选）。
    pub files: Vec<(String, bool)>,
    /// 候选文件数是否超过上限而发生了截断。
    pub truncated: bool,
    /// 初始提交文件列表的滚动量（逻辑像素整数）。
    pub scroll: i32,
    /// 本次发布使用的 GitHub / GHE 账号。
    pub account: GitAccount,
    /// 可选的归属（个人账号 + 所属组织）。
    pub owners: Vec<RepoOwner>,
    /// 当前选中的归属在 `owners` 中的下标。
    pub owner_index: usize,
}

impl PublishGitHubForm {
    pub(crate) fn has_commits(&self) -> bool {
        matches!(self.source, PublishSource::Existing(_))
    }

    fn ready(&self) -> bool {
        matches!(
            self.source,
            PublishSource::Initial | PublishSource::Existing(_)
        )
    }

    pub(crate) fn loaded(&mut self, id: u64, result: Result<Candidates, String>) {
        if self.source != PublishSource::Loading(id) {
            return;
        }
        self.source = match result {
            Err(error) => PublishSource::Failed(error),
            Ok(Candidates::Existing(oid)) => PublishSource::Existing(oid),
            Ok(Candidates::Initial(files, truncated)) => {
                self.files = files.into_iter().map(|path| (path, true)).collect();
                self.truncated = truncated;
                PublishSource::Initial
            }
        };
    }

    /// 返回当前选中的归属。
    pub(crate) fn selected_owner(&self) -> RepoOwner {
        self.owners
            .get(self.owner_index)
            .cloned()
            .unwrap_or_else(|| RepoOwner {
                login: self.account.username.clone(),
                is_org: false,
            })
    }

    /// 返回当前勾选的初始提交文件个数。
    pub(crate) fn selected_count(&self) -> usize {
        self.files.iter().filter(|(_, on)| *on).count()
    }
}

/// 校验 GitHub 仓库名称是否合法。
pub(crate) fn valid_repo_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && !name.starts_with('-')
        && !name.ends_with(".git")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// 扫描尚未初始化的目录 `dir` 中的首批相对文件路径（支持本机与远端目录，自动跳过 `.git`、
/// `target`、`node_modules`、`.venv` 等），返回文件列表及是否因超过 `limit` 而截断。
fn scan_uninitialized_files(dir: &Path, limit: usize) -> Result<Candidates, String> {
    let mut found = Vec::new();
    let mut truncated = false;
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((current, prefix)) = stack.pop() {
        let entries = inlay_backend::fs::read_dir(&current).map_err(|err| err.to_string())?;
        let mut children = entries
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| err.to_string())?;
        children.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in children {
            let name = entry
                .name
                .to_str()
                .ok_or_else(|| t!("git-publish-files-changed").to_owned())?
                .to_owned();
            if matches!(
                name.as_str(),
                ".git"
                    | "target"
                    | "node_modules"
                    | ".venv"
                    | "__pycache__"
                    | ".DS_Store"
                    | "Thumbs.db"
            ) {
                continue;
            }
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            match entry.kind {
                inlay_backend::fs::Kind::Dir => {
                    stack.push((entry.path(), rel));
                }
                inlay_backend::fs::Kind::File | inlay_backend::fs::Kind::Symlink => {
                    if found.len() >= limit {
                        truncated = true;
                        found.sort();
                        return Ok(Candidates::Initial(found, truncated));
                    }
                    found.push(rel);
                }
                _ => {}
            }
        }
    }
    found.sort();
    Ok(Candidates::Initial(found, truncated))
}

impl App {
    /// 打开「发布到 GitHub…」对话框；未登录时自动引导先登录 GitHub，登录完成后自动回到这里。
    pub(in crate::app) fn open_publish_github_dialog(&mut self) {
        let Some(dir) = self
            .git
            .root
            .clone()
            .or_else(|| self.editor.root().map(Path::to_path_buf))
        else {
            self.notify(NoticeKind::Warning, t!("git-publish-no-folder"));
            return;
        };
        if self.git.root.is_some() && self.git.remote_list.iter().any(|r| r.name == "origin") {
            self.notify(NoticeKind::Warning, t!("git-publish-has-origin"));
            return;
        }
        let Some(account) = self.active_github_account() else {
            self.open_git_account_picker_for(Some(AfterLogin::PublishGitHub));
            return;
        };
        if self.overlays.form_dialog.is_some() {
            self.close_form_dialog();
        }
        let is_repo = self.git.root.is_some();
        self.git.forge.scan_id += 1;
        let id = self.git.forge.scan_id;
        let head = self
            .git
            .status
            .as_ref()
            .and_then(|status| status.oid.clone());
        let has_commits = head.is_some();
        let default_name = inlay_editor::display_name(&dir).into_owned();
        let mut name_field = TextField::default();
        name_field.set_text(&default_name);
        name_field.set_caret(default_name.len(), false);

        let initial_owner = RepoOwner {
            login: account.username.clone(),
            is_org: false,
        };
        let form = PublishGitHubForm {
            dir: dir.clone(),
            is_repo,
            source: head.map_or(PublishSource::Loading(id), PublishSource::Existing),
            files: Vec::new(),
            truncated: false,
            scroll: 0,
            account: account.clone(),
            owners: vec![initial_owner],
            owner_index: 0,
        };
        self.show_form_dialog(
            FormKind::PublishGitHub(Box::new(form)),
            name_field,
            DialogPart::Branch,
        );
        let use_ssh = self.git_default_protocol() == GitProtocol::Ssh;
        if let Some(dialog) = &mut self.overlays.form_dialog {
            dialog.second = TextField::default();
            // `copy` 复用为「私有仓库」（默认 Private）；`new_window` 复用为「使用 SSH 地址」。
            dialog.copy = true;
            dialog.new_window = use_ssh;
        }

        // 后台拉取归属组织列表。
        let tx = self.git.forge.events.sender();
        let host = account.host.clone();
        let username = account.username.clone();
        self.spawn_blocking_then(UserEvent::GitStatus, move || {
            let origin = github::https_origin(&host);
            let owners = credentials::find_account(&origin, &username)
                .map(|cred| github::list_owners(&host, &cred.password, &username))
                .unwrap_or_else(|| {
                    vec![RepoOwner {
                        login: username.clone(),
                        is_org: false,
                    }]
                });
            let _ = tx.send(ForgeEvent::OwnersLoaded {
                host,
                username,
                owners,
            });
        });

        // 尚无提交时，后台列出未忽略文件供用户勾选。
        if !has_commits {
            let tx = self.git.forge.events.sender();
            if is_repo {
                self.spawn_git(UserEvent::GitStatus, move |tool| {
                    let cancel = Cancel::default();
                    let result = tool
                        .map_err(|e| crate::app::git::unusable(&e))
                        .and_then(|git| {
                            if let Some(oid) = git.status(&dir, &cancel)?.oid {
                                return Ok(Candidates::Existing(oid));
                            }
                            git.publish_candidates(&dir, MAX_CANDIDATE_FILES, &cancel)
                                .map(|(files, truncated)| Candidates::Initial(files, truncated))
                        });
                    let _ = tx.send(ForgeEvent::PublishCandidatesLoaded { id, result });
                });
            } else {
                self.spawn_blocking_then(UserEvent::GitStatus, move || {
                    let result = scan_uninitialized_files(&dir, MAX_CANDIDATE_FILES);
                    let _ = tx.send(ForgeEvent::PublishCandidatesLoaded { id, result });
                });
            }
        }
    }

    /// 切换「发布到 GitHub…」中的归属（个人 / 下一个组织）。
    pub(in crate::app) fn cycle_publish_owner(&mut self) {
        if let Some(dialog) = &mut self.overlays.form_dialog
            && let FormKind::PublishGitHub(form) = &mut dialog.kind
            && form.owners.len() > 1
        {
            form.owner_index = (form.owner_index + 1) % form.owners.len();
            self.request_redraw();
        }
    }

    /// 滚动「发布到 GitHub…」初始提交文件列表；仅在鼠标位于列表区域内时滚动。
    pub(in crate::app) fn publish_github_wheel(&mut self, origin: (f32, f32), dy: f32) {
        let list = self.dialog_layout().list;
        if list.h <= 0.0 || !list.contains(origin.0, origin.1) {
            return;
        }
        if let Some(dialog) = &mut self.overlays.form_dialog
            && let FormKind::PublishGitHub(form) = &mut dialog.kind
            && !form.has_commits()
        {
            let content = form.files.len() as f32 * 24.0;
            let max_scroll = (content - list.h).max(0.0);
            let next = (form.scroll as f32 - dy).clamp(0.0, max_scroll).round() as i32;
            if next != form.scroll {
                form.scroll = next;
                self.request_redraw();
            }
        }
    }

    /// 切换「发布到 GitHub…」初始提交文件列表第 `index` 项的勾选状态。
    pub(in crate::app) fn toggle_publish_file(&mut self, index: usize) {
        if let Some(dialog) = &mut self.overlays.form_dialog
            && let FormKind::PublishGitHub(form) = &mut dialog.kind
            && dialog.running.is_none()
            && let Some((_, checked)) = form.files.get_mut(index)
        {
            *checked = !*checked;
            self.request_redraw();
        }
    }

    /// 计算「发布到 GitHub…」对话框的计划状态。
    pub(in crate::app) fn publish_github_plan(
        &self,
        dialog: &FormDialog,
        form: &PublishGitHubForm,
    ) -> FormPlan {
        let name = dialog.name.text().trim();
        let problem = if !name.is_empty() && !valid_repo_name(name) {
            Some(t!("git-publish-name-invalid").to_owned())
        } else {
            None
        };
        let owner = form.selected_owner();
        let base = if owner.is_org {
            t!("git-publish-owner-org", owner = owner.login.as_str())
        } else {
            owner.login
        };
        FormPlan {
            problem,
            problem_in: None,
            confirm: if form.source == PublishSource::Initial && form.selected_count() == 0 {
                t!("git-publish-create-empty")
            } else {
                t!("git-publish-button")
            },
            enabled: form.ready() && valid_repo_name(name) && dialog.running.is_none(),
            base,
            base_enabled: form.owners.len() > 1 && dialog.running.is_none(),
            dir: None,
        }
    }

    /// 提交「发布到 GitHub…」：在后台执行初始化、初始提交、建仓、绑定 `origin` 并推送。
    ///
    /// 与 `git.branch.running` 互斥，并注册为当前活跃 Git 操作以正确路由 SSH / HTTPS askpass 询问。
    pub(in crate::app) fn submit_publish_github(&mut self) {
        if self.git.branch.running.is_some() {
            self.flash(t!("git-op-busy"));
            return;
        }
        let Some(dialog) = &mut self.overlays.form_dialog else {
            return;
        };
        let FormKind::PublishGitHub(form) = &dialog.kind else {
            return;
        };
        let name = dialog.name.text().trim().to_owned();
        if dialog.running.is_some() || !valid_repo_name(&name) {
            return;
        }
        let description = dialog.second.text().trim().to_owned();
        let private = dialog.copy;
        let use_ssh = dialog.new_window;
        let dir = form.dir.clone();
        let is_repo = form.is_repo;
        let expected_head = match &form.source {
            PublishSource::Existing(oid) => Some(oid.clone()),
            PublishSource::Initial => None,
            _ => return,
        };
        let selected_files: Vec<PathBuf> = form
            .files
            .iter()
            .filter(|(_, checked)| *checked)
            .map(|(rel, _)| dir.join(rel))
            .collect();
        let account = form.account.clone();
        let owner = form.selected_owner();

        self.git.branch.running = Some(t!("git-publish-running").to_owned());
        self.git.branch.finished = None;
        self.git.branch.declined = false;
        self.git.branch.started += 1;
        let op_id = self.git.branch.started;
        let cancel = Cancel::default();
        self.git.branch.cancel = Some((op_id, cancel.clone()));
        self.git.forge.publish_id = op_id;
        dialog.running = Some(op_id);
        dialog.error = None;

        let protocol = if use_ssh {
            GitProtocol::Ssh
        } else {
            GitProtocol::Https
        };
        self.set_git_protocol(protocol);

        let remember = self.config.git_remember_credentials != Some(false)
            && inlay_git::shares_local_credentials(&dir);
        let preferred = if inlay_git::shares_local_credentials(&dir) {
            vec![(
                github::https_origin(&account.host),
                account.username.clone(),
            )]
        } else {
            Vec::new()
        };
        let wake = self.link.proxy.clone();
        let questions = self.git.branch.questions.sender();
        let tx = self.git.forge.events.sender();

        self.spawn_git(UserEvent::GitStatus, move |tool| {
            let outcome = match tool {
                Ok(git) => {
                    let origin = github::https_origin(&account.host);
                    match credentials::find_account(&origin, &account.username) {
                        Some(cred) => run_publish_pipeline(
                            &git,
                            &dir,
                            is_repo,
                            expected_head.as_deref(),
                            &selected_files,
                            &account.host,
                            &cred.password,
                            &owner,
                            &name,
                            &description,
                            private,
                            use_ssh,
                            remember,
                            preferred,
                            wake,
                            questions,
                            op_id,
                            cancel,
                        ),
                        None => PublishOutcome {
                            repo_changed: false,
                            created_repo: None,
                            result: Err(t!("git-account-token-missing").to_owned()),
                        },
                    }
                }
                Err(e) => PublishOutcome {
                    repo_changed: false,
                    created_repo: None,
                    result: Err(crate::app::git::unusable(&e)),
                },
            };
            let _ = tx.send(ForgeEvent::Published(Box::new(super::PublishedEvent {
                id: op_id,
                dir,
                account,
                repo_changed: outcome.repo_changed,
                created_repo: outcome.created_repo,
                result: outcome.result,
            })));
        });
        self.request_redraw();
    }
}

/// 发布流水线执行结果（保留部分成功状态，便于推送失败时仍刷新仓库与绑定账号）。
struct PublishOutcome {
    repo_changed: bool,
    created_repo: Option<github::RemoteRepo>,
    result: Result<(github::RemoteRepo, Option<String>), String>,
}

#[allow(clippy::too_many_arguments)]
fn run_publish_pipeline(
    git: &Git,
    dir: &Path,
    is_repo: bool,
    expected_head: Option<&str>,
    selected_files: &[PathBuf],
    host: &str,
    token: &str,
    owner: &RepoOwner,
    name: &str,
    description: &str,
    private: bool,
    use_ssh: bool,
    remember: bool,
    preferred: Vec<(String, String)>,
    wake: Option<crate::inlay::WindowProxy>,
    questions: std::sync::mpsc::Sender<(u64, crate::askpass::Question)>,
    op_id: u64,
    cancel: Cancel,
) -> PublishOutcome {
    let mut repo_changed = false;
    let mut created_repo = None;

    if !is_repo {
        if let Err(err) = git.init(dir) {
            return PublishOutcome {
                repo_changed,
                created_repo,
                result: Err(err),
            };
        }
        repo_changed = true;
        // 新生成的规则用于本地过滤；未在清单中勾选的文件不加入提交。
        git.write_starter_ignore(dir);
    }
    let initial = expected_head.is_none() && !selected_files.is_empty();
    let prepared = if initial {
        repo_changed = true;
        git.commit_initial_selection(dir, selected_files, &cancel)
            .map(Some)
    } else {
        git.status(dir, &cancel).and_then(|status| {
            if matches!(status.head, Some(inlay_git::Head::Detached(_))) {
                Err(t!("git-push-detached").to_owned())
            } else if status.oid.as_deref() == expected_head {
                Ok(status.oid)
            } else {
                Err(t!("git-publish-files-changed").to_owned())
            }
        })
    };
    let head = match prepared {
        Ok(head) => head,
        Err(err) => {
            return PublishOutcome {
                repo_changed,
                created_repo,
                result: Err(err),
            };
        }
    };
    let repo = match github::create_repo(host, token, owner, name, description, private) {
        Ok(repo) => repo,
        Err(err) => {
            return PublishOutcome {
                repo_changed,
                created_repo,
                result: Err(err),
            };
        }
    };
    let url = if use_ssh {
        &repo.ssh_url
    } else {
        &repo.https_url
    };
    if let Err(err) = git.remote_add(dir, "origin", url) {
        return PublishOutcome {
            repo_changed,
            created_repo: Some(repo),
            result: Err(err),
        };
    }
    repo_changed = true;
    created_repo = Some(repo.clone());
    if let Some(oid) = &head {
        let listener =
            wake.and_then(|proxy| question::listen(proxy, questions, op_id, remember, preferred));
        let askpass = listener.as_ref().and_then(Listener::askpass);
        if let Err(err) = git
            .clone()
            .with_askpass(askpass)
            .with_cancel(cancel)
            .publish_checked_commit(dir, oid)
        {
            return PublishOutcome {
                repo_changed,
                created_repo,
                result: Err(err),
            };
        }
    }
    PublishOutcome {
        repo_changed,
        created_repo,
        result: Ok((repo, head)),
    }
}
