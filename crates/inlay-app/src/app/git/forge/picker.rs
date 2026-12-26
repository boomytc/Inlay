//! 托管账号、远程仓库管理、GitHub 选仓克隆与无远程引导的快速选择面板（复用 `Picker`）。

use inlay_config::{GitAccount, GitProtocol};
use inlay_git::{Forge, WebRepo};
use inlay_i18n::t;

use super::github::{self, RemoteRepo};
use super::{AfterLogin, ForgeEvent};
use crate::app::{App, Focus, UserEvent};
use crate::credentials;

/// 选择面板中一行的数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForgeRow {
    /// 主标题。
    pub title: String,
    /// 右侧淡色详情。
    pub detail: String,
    /// 回车执行的动作。
    pub action: ForgeRowAction,
}

/// 面板的当前模式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ForgeListKind {
    Delivery {
        ticket: std::sync::Arc<super::delivery::Source>,
        pull: bool,
    },
    /// 账号与已保存凭据管理。
    Accounts {
        after: Option<AfterLogin>,
        host: Option<String>,
    },
    /// 单个账号的二级操作菜单。
    AccountActions { host: String, username: String },
    /// 远程仓库管理。
    Remotes,
    /// 单个远程仓库的二级操作菜单。
    RemoteActions { name: String, url: String },
    /// 从 GitHub 搜索选择仓库以克隆。
    GitHubRepos { account: GitAccount },
    /// 无远程仓库时点击推送/发布的引导。
    NoRemoteGuide,
}

/// 选中一行后执行的动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ForgeRowAction {
    Delivery(super::delivery::Action),
    /// 使用浏览器 Device Flow 登录 GitHub / GHE。
    SignInGitHubDevice(String, Option<AfterLogin>),
    /// 使用访问令牌（PAT）登录。
    SignInPat(String, Option<AfterLogin>),
    /// 导入本机已登录的 `gh` CLI。
    ImportGhCli(String, Option<AfterLogin>),
    /// 展开账号二级菜单。
    OpenAccountActions {
        host: String,
        username: String,
    },
    /// 设为该主机默认账号。
    SetDefaultAccount {
        host: String,
        username: String,
    },
    /// 为当前仓库绑定该账号（`None` 表示取消覆盖）。
    BindRepoAccount {
        host: String,
        username: Option<String>,
    },
    /// 退出账号。
    SignOutAccount {
        host: String,
        username: String,
    },
    /// 删除某已保存主机的 HTTPS 凭据。
    ForgetSavedOrigin(String),
    /// 返回上一级账号面板（保留待续接操作与可选目标主机）。
    BackToAccounts(Option<AfterLogin>, Option<String>),
    /// 展开某个远程仓库的二级菜单。
    OpenRemoteActions {
        name: String,
        url: String,
    },
    /// 添加远程仓库。
    AddRemote,
    /// 编辑远程仓库地址。
    EditRemote {
        name: String,
        url: String,
    },
    /// 重命名远程仓库。
    RenameRemote {
        name: String,
    },
    /// 立即从该远程获取更新。
    FetchRemote {
        name: String,
    },
    /// 复制远程地址。
    CopyRemoteUrl(String),
    /// 在浏览器中打开远程网页。
    OpenRemoteWeb(String),
    /// 确认移除远程仓库。
    RemoveRemote {
        name: String,
    },
    /// 返回远程仓库列表。
    BackToRemotes,
    /// 启动「发布到 GitHub…」。
    PublishToGitHub,
    /// 切换克隆协议（HTTPS / SSH）。
    ToggleProtocol,
    /// 选中一个 GitHub 仓库回填到克隆对话框。
    SelectCloneRepo {
        repo: Box<RemoteRepo>,
        account: Box<GitAccount>,
    },
    /// 纯信息行（如加载中/空提示），不可触发。
    None,
}

/// 挂载在 `Picker::git_forge` 上的状态。
pub(crate) struct ForgeList {
    /// 当前面板类型。
    pub kind: ForgeListKind,
    /// 全部原始行。
    pub rows: Vec<ForgeRow>,
}

impl ForgeList {
    /// 返回输入框占位提示语。
    pub(crate) fn placeholder(&self) -> &'static str {
        match &self.kind {
            ForgeListKind::Accounts { .. } | ForgeListKind::AccountActions { .. } => {
                t!("git-account-picker-placeholder")
            }
            ForgeListKind::Remotes
            | ForgeListKind::RemoteActions { .. }
            | ForgeListKind::NoRemoteGuide => t!("git-remote-manage-placeholder"),
            ForgeListKind::Delivery { .. } => t!("github-delivery-placeholder"),
            ForgeListKind::GitHubRepos { .. } => t!("git-clone-repo-picker-placeholder"),
        }
    }

    /// 返回按关键字过滤后无匹配行时的空态文案。
    pub(crate) fn empty_message(&self) -> &'static str {
        match &self.kind {
            ForgeListKind::Accounts { .. } | ForgeListKind::AccountActions { .. } => {
                t!("git-account-picker-empty")
            }
            ForgeListKind::Remotes
            | ForgeListKind::RemoteActions { .. }
            | ForgeListKind::NoRemoteGuide => t!("git-remote-picker-empty"),
            ForgeListKind::Delivery { .. } | ForgeListKind::GitHubRepos { .. } => {
                t!("git-clone-repo-empty")
            }
        }
    }
}

/// 返回登录来源标识（`oauth` / `pat` / `gh`）的本地化显示名称。
fn account_source_label(source: &str) -> &'static str {
    match source {
        "oauth" => t!("git-account-source-oauth"),
        "gh" => t!("git-account-source-gh"),
        _ => t!("git-account-source-pat"),
    }
}

impl App {
    /// 打开托管账号与已保存凭据管理面板。
    pub(in crate::app) fn open_git_account_picker(&mut self) {
        self.open_git_account_picker_for_host(Some(AfterLogin::ManageAccounts), None);
    }

    /// 打开托管账号面板，并记住登录后要续接的原操作 `after`。
    pub(in crate::app) fn open_git_account_picker_for(&mut self, after: Option<AfterLogin>) {
        self.open_git_account_picker_for_host(after, None);
    }

    /// 打开托管账号面板，透传目标主机 `host`（如认证失败的主机名）与待续接操作 `after`。
    pub(in crate::app) fn open_git_account_picker_for_host(
        &mut self,
        after: Option<AfterLogin>,
        host: Option<String>,
    ) {
        let host = host
            .map(|h| github::normalize_host(&h))
            .filter(|h| !h.is_empty());
        self.refresh_saved_git_origins();
        let kind = ForgeListKind::Accounts { after, host };
        let rows = self.build_forge_rows(&kind);
        self.open_forge_picker(ForgeList { kind, rows });
    }

    /// 打开远程仓库管理面板。
    pub(in crate::app) fn open_remote_manager_picker(&mut self) {
        if self.git.root.is_none() {
            self.flash(t!("git-not-a-repository"));
            return;
        }
        let kind = ForgeListKind::Remotes;
        let rows = self.build_forge_rows(&kind);
        self.open_forge_picker(ForgeList { kind, rows });
    }

    /// 打开「无远程仓库」引导面板（选择发布到 GitHub 或手动添加远程仓库）。
    pub(in crate::app) fn open_no_remote_guide(&mut self) {
        let kind = ForgeListKind::NoRemoteGuide;
        let rows = self.build_forge_rows(&kind);
        self.open_forge_picker(ForgeList { kind, rows });
    }

    /// 打开 GitHub 仓库模糊选择面板（用于克隆）；未登录时先引导登录，登录后自动回来。
    pub(in crate::app) fn open_github_repo_picker(&mut self) {
        let Some(account) = self.active_github_account() else {
            self.open_git_account_picker_for(Some(AfterLogin::ClonePickRepo));
            return;
        };
        let need_fetch = self
            .git
            .forge
            .repos_account
            .as_ref()
            .is_none_or(|a| a.host != account.host || a.username != account.username)
            || self.git.forge.repos.is_empty();
        if need_fetch && !self.git.forge.repos_loading {
            self.git.forge.repos_loading = true;
            self.git.forge.repos_error = None;
            let acc_bg = account.clone();
            let tx = self.git.forge.events.sender();
            self.spawn_blocking_then(UserEvent::GitStatus, move || {
                let origin = github::https_origin(&acc_bg.host);
                let result = match credentials::find_account(&origin, &acc_bg.username) {
                    Some(cred) => github::list_repos(&acc_bg.host, &cred.password),
                    None => Err(t!("git-account-token-missing").to_owned()),
                };
                let _ = tx.send(ForgeEvent::ReposLoaded {
                    account: acc_bg,
                    result,
                });
            });
        }
        let kind = ForgeListKind::GitHubRepos { account };
        let rows = self.build_forge_rows(&kind);
        self.open_forge_picker(ForgeList { kind, rows });
    }

    /// 内部公共入口：重置其他列表模式并以 `list` 打开快速选择面板。
    pub(super) fn open_forge_picker(&mut self, list: ForgeList) {
        self.close_settings();
        if let Some(dialog) = &self.overlays.form_dialog
            && matches!(dialog.kind, crate::app::git::form::FormKind::Clone(_))
        {
            self.git.forge.clone_folder = dialog.folder.clone();
        }
        if self.overlays.form_dialog.is_some() {
            self.close_form_dialog();
        }
        self.overlays.picker.open = true;
        self.overlays.picker.doc = self.editor.active().map(|d| d.id);
        self.overlays.picker.input.set_text("");
        self.overlays.picker.query.clear();
        self.overlays.picker.symbols = None;
        self.overlays.picker.places = None;
        self.overlays.picker.branch_rows = None;
        self.overlays.picker.location_rows = None;
        self.overlays.picker.folders = false;
        self.overlays.picker.recent_files = false;
        self.overlays.picker.languages = false;
        self.overlays.picker.python = None;
        self.overlays.picker.notices = false;
        self.overlays.picker.remote = None;
        self.overlays.picker.vim_list = None;
        self.overlays.picker.git_forge = Some(list);
        self.overlays.picker.selected = 0;
        self.overlays.picker.scroll = 0.0;
        self.overlays.picker.pill_snap = true;
        self.filter_forge_picker();
        self.focus = Focus::Picker;
        self.relayout();
        self.reset_blink();
        self.request_redraw();
    }

    /// 后台数据到达后重建当前打开的托管面板行项。
    pub(in crate::app) fn refresh_forge_picker(&mut self) {
        let Some(kind) = self
            .overlays
            .picker
            .git_forge
            .as_ref()
            .map(|l| l.kind.clone())
        else {
            return;
        };
        if matches!(kind, ForgeListKind::Delivery { .. }) {
            return;
        }
        let rows = self.build_forge_rows(&kind);
        if let Some(list) = &mut self.overlays.picker.git_forge {
            list.rows = rows;
        }
        self.filter_forge_picker();
        self.relayout();
    }

    /// 按当前输入过滤 `ForgeList::rows`，把命中的行号写入 `Picker::hits`。
    pub(in crate::app) fn filter_forge_picker(&mut self) {
        let query = self
            .overlays
            .picker
            .input
            .text()
            .trim()
            .to_ascii_lowercase();
        let Some(list) = &self.overlays.picker.git_forge else {
            return;
        };
        let hits: Vec<usize> = list
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                if query.is_empty() {
                    return true;
                }
                row.title.to_ascii_lowercase().contains(&query)
                    || row.detail.to_ascii_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();
        self.overlays.picker.hits = hits;
        self.overlays.picker.selected = self
            .overlays
            .picker
            .selected
            .min(self.overlays.picker.hits.len().saturating_sub(1));
        self.overlays.picker.scroll = 0.0;
        self.overlays.picker.pill_snap = true;
    }

    /// 生成不同面板模式对应的行列表。
    fn build_forge_rows(&self, kind: &ForgeListKind) -> Vec<ForgeRow> {
        let mut rows = Vec::new();
        match kind {
            ForgeListKind::Delivery { .. } => return rows,
            ForgeListKind::Accounts { after, host } => {
                let target_host = host.as_deref().unwrap_or("github.com");
                let forges = &self.config.git_forges;
                let target_forge =
                    Forge::of_host(target_host, |h| forges.get(h).and_then(|f| Forge::parse(f)));
                let is_github_target =
                    target_host == "github.com" || target_forge == Some(Forge::GitHub);
                let pat_detail = match host.as_deref() {
                    Some(h) => h.to_owned(),
                    None => t!("git-account-pat-detail").to_owned(),
                };
                if !is_github_target {
                    // 非 GitHub 主机（如 GitLab / Bitbucket / Gitea / 自建域名）优先展示预填主机的 PAT 登录。
                    rows.push(ForgeRow {
                        title: t!("git-account-sign-in-pat").to_owned(),
                        detail: pat_detail.clone(),
                        action: ForgeRowAction::SignInPat(target_host.to_owned(), after.clone()),
                    });
                }
                rows.push(ForgeRow {
                    title: t!("git-account-sign-in-github").to_owned(),
                    detail: if is_github_target && target_host != "github.com" {
                        target_host.to_owned()
                    } else {
                        t!("git-account-oauth-detail").to_owned()
                    },
                    action: ForgeRowAction::SignInGitHubDevice(
                        if is_github_target {
                            target_host.to_owned()
                        } else {
                            "github.com".to_owned()
                        },
                        after.clone(),
                    ),
                });
                if is_github_target {
                    rows.push(ForgeRow {
                        title: t!("git-account-sign-in-pat").to_owned(),
                        detail: pat_detail,
                        action: ForgeRowAction::SignInPat(target_host.to_owned(), after.clone()),
                    });
                    rows.push(ForgeRow {
                        title: t!("git-account-import-gh").to_owned(),
                        detail: t!("git-account-gh-detail", host = target_host),
                        action: ForgeRowAction::ImportGhCli(target_host.to_owned(), after.clone()),
                    });
                }
                let repo = self.git.root.as_deref();
                for account in &self.state.git_accounts {
                    let mut tags = Vec::new();
                    if account.default {
                        tags.push(t!("git-account-default-badge"));
                    }
                    if let Some(root) = repo
                        && self.state.repo_git_account(root, &account.host)
                            == Some(account.username.as_str())
                    {
                        tags.push(t!("git-account-repo-badge"));
                    }
                    let tag_str = if tags.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", tags.join(" · "))
                    };
                    let source = account_source_label(&account.source);
                    let detail = format!("{} · {source}{tag_str}", account.host);
                    rows.push(ForgeRow {
                        title: format!("@{}", account.username),
                        detail,
                        action: ForgeRowAction::OpenAccountActions {
                            host: account.host.clone(),
                            username: account.username.clone(),
                        },
                    });
                }
                // 列出系统钥匙串中保存的普通 HTTPS 来源，支持单条清除。
                for origin in &self.git.forge.saved_origins {
                    rows.push(ForgeRow {
                        title: origin.clone(),
                        detail: t!("git-account-saved-origin").to_owned(),
                        action: ForgeRowAction::ForgetSavedOrigin(origin.clone()),
                    });
                }
            }
            ForgeListKind::AccountActions { host, username } => {
                let is_default = self
                    .state
                    .git_accounts
                    .iter()
                    .any(|a| a.host == *host && a.username == *username && a.default);
                if !is_default {
                    rows.push(ForgeRow {
                        title: t!("git-account-set-default").to_owned(),
                        detail: format!("@{username} ({host})"),
                        action: ForgeRowAction::SetDefaultAccount {
                            host: host.clone(),
                            username: username.clone(),
                        },
                    });
                }
                if let Some(root) = self.git.root.as_deref() {
                    let bound = self.state.repo_git_account(root, host) == Some(username.as_str());
                    if bound {
                        rows.push(ForgeRow {
                            title: t!("git-account-unbind-repo").to_owned(),
                            detail: host.clone(),
                            action: ForgeRowAction::BindRepoAccount {
                                host: host.clone(),
                                username: None,
                            },
                        });
                    } else {
                        rows.push(ForgeRow {
                            title: t!("git-account-bind-repo").to_owned(),
                            detail: format!("@{username}"),
                            action: ForgeRowAction::BindRepoAccount {
                                host: host.clone(),
                                username: Some(username.clone()),
                            },
                        });
                    }
                }
                rows.push(ForgeRow {
                    title: t!("git-account-sign-out").to_owned(),
                    detail: format!("@{username} ({host})"),
                    action: ForgeRowAction::SignOutAccount {
                        host: host.clone(),
                        username: username.clone(),
                    },
                });
                rows.push(ForgeRow {
                    title: t!("git-account-back").to_owned(),
                    detail: String::new(),
                    action: ForgeRowAction::BackToAccounts(Some(AfterLogin::ManageAccounts), None),
                });
            }
            ForgeListKind::Remotes => {
                if self.git.remote_list.is_empty() {
                    rows.push(ForgeRow {
                        title: t!("git-remote-manage-empty").to_owned(),
                        detail: String::new(),
                        action: ForgeRowAction::None,
                    });
                }
                for remote in &self.git.remote_list {
                    rows.push(ForgeRow {
                        title: remote.name.clone(),
                        detail: remote.url.clone(),
                        action: ForgeRowAction::OpenRemoteActions {
                            name: remote.name.clone(),
                            url: remote.url.clone(),
                        },
                    });
                }
                rows.push(ForgeRow {
                    title: t!("git-remote-manage-add").to_owned(),
                    detail: String::new(),
                    action: ForgeRowAction::AddRemote,
                });
                if !self.git.remote_list.iter().any(|r| r.name == "origin") {
                    rows.push(ForgeRow {
                        title: t!("git-remote-manage-publish").to_owned(),
                        detail: "GitHub".to_owned(),
                        action: ForgeRowAction::PublishToGitHub,
                    });
                }
                rows.push(ForgeRow {
                    title: t!("git-remote-manage-bind").to_owned(),
                    detail: self.git_accounts_summary(),
                    action: ForgeRowAction::BackToAccounts(
                        Some(AfterLogin::ManageAccounts),
                        self.current_repo_remote_host(),
                    ),
                });
            }
            ForgeListKind::RemoteActions { name, url } => {
                rows.push(ForgeRow {
                    title: t!("git-remote-edit").to_owned(),
                    detail: url.clone(),
                    action: ForgeRowAction::EditRemote {
                        name: name.clone(),
                        url: url.clone(),
                    },
                });
                rows.push(ForgeRow {
                    title: t!("git-remote-rename").to_owned(),
                    detail: name.clone(),
                    action: ForgeRowAction::RenameRemote { name: name.clone() },
                });
                rows.push(ForgeRow {
                    title: t!("git-remote-fetch-now").to_owned(),
                    detail: name.clone(),
                    action: ForgeRowAction::FetchRemote { name: name.clone() },
                });
                rows.push(ForgeRow {
                    title: t!("git-remote-copy-url").to_owned(),
                    detail: url.clone(),
                    action: ForgeRowAction::CopyRemoteUrl(url.clone()),
                });
                let forges = &self.config.git_forges;
                if let Some(web) = WebRepo::of(url, |h| forges.get(h).and_then(|f| Forge::parse(f)))
                {
                    rows.push(ForgeRow {
                        title: t!("git-remote-open-web").to_owned(),
                        detail: web.base.clone(),
                        action: ForgeRowAction::OpenRemoteWeb(web.base),
                    });
                }
                rows.push(ForgeRow {
                    title: t!("git-remote-remove").to_owned(),
                    detail: name.clone(),
                    action: ForgeRowAction::RemoveRemote { name: name.clone() },
                });
                rows.push(ForgeRow {
                    title: t!("git-remote-back").to_owned(),
                    detail: String::new(),
                    action: ForgeRowAction::BackToRemotes,
                });
            }
            ForgeListKind::GitHubRepos { account } => {
                let proto = self.git_default_protocol();
                let proto_label = match proto {
                    GitProtocol::Https => t!("git-remote-protocol-https"),
                    GitProtocol::Ssh => t!("git-remote-protocol-ssh"),
                };
                rows.push(ForgeRow {
                    title: format!("@{} · {proto_label}", account.username),
                    detail: t!("git-clone-protocol-hint", host = account.host.as_str()),
                    action: ForgeRowAction::ToggleProtocol,
                });
                if self.git.forge.repos_loading {
                    rows.push(ForgeRow {
                        title: t!("git-clone-repo-loading").to_owned(),
                        detail: String::new(),
                        action: ForgeRowAction::None,
                    });
                } else if let Some(err) = &self.git.forge.repos_error {
                    rows.push(ForgeRow {
                        title: err.clone(),
                        detail: t!("git-auth-sign-in-button").to_owned(),
                        action: ForgeRowAction::BackToAccounts(
                            Some(AfterLogin::ClonePickRepo),
                            Some(account.host.clone()),
                        ),
                    });
                } else if self.git.forge.repos.is_empty() {
                    rows.push(ForgeRow {
                        title: t!("git-clone-repo-empty").to_owned(),
                        detail: String::new(),
                        action: ForgeRowAction::None,
                    });
                } else {
                    for repo in &self.git.forge.repos {
                        let vis = if repo.private {
                            t!("git-clone-repo-private")
                        } else {
                            t!("git-clone-repo-public")
                        };
                        let detail = if repo.description.is_empty() {
                            vis.to_owned()
                        } else {
                            format!("{vis} · {}", repo.description)
                        };
                        rows.push(ForgeRow {
                            title: repo.full_name.clone(),
                            detail,
                            action: ForgeRowAction::SelectCloneRepo {
                                repo: Box::new(repo.clone()),
                                account: Box::new(account.clone()),
                            },
                        });
                    }
                }
            }
            ForgeListKind::NoRemoteGuide => {
                rows.push(ForgeRow {
                    title: t!("git-remote-manage-publish").to_owned(),
                    detail: "GitHub".to_owned(),
                    action: ForgeRowAction::PublishToGitHub,
                });
                rows.push(ForgeRow {
                    title: t!("git-remote-manage-add").to_owned(),
                    detail: "origin".to_owned(),
                    action: ForgeRowAction::AddRemote,
                });
            }
        }
        rows
    }

    /// 若当前托管面板处于二级操作菜单（账号操作 / 远程操作），按 `Esc` 返回上一级并返回 `true`。
    pub(in crate::app) fn forge_picker_back(&mut self) -> bool {
        let kind = self
            .overlays
            .picker
            .git_forge
            .as_ref()
            .map(|l| l.kind.clone());
        match kind {
            Some(ForgeListKind::Delivery { pull: true, .. }) => {
                self.open_github_delivery();
                true
            }
            Some(ForgeListKind::AccountActions { .. }) => {
                self.open_git_account_picker();
                true
            }
            Some(ForgeListKind::RemoteActions { .. }) => {
                self.open_remote_manager_picker();
                true
            }
            _ => false,
        }
    }

    /// 执行当前选中的 `ForgeList` 行动作。
    pub(in crate::app) fn accept_forge_picker(&mut self) {
        let action = self
            .overlays
            .picker
            .hits
            .get(self.overlays.picker.selected)
            .and_then(|&i| {
                self.overlays
                    .picker
                    .git_forge
                    .as_ref()?
                    .rows
                    .get(i)
                    .map(|r| r.action.clone())
            });
        let Some(action) = action else {
            return;
        };
        match action {
            ForgeRowAction::Delivery(action) => self.accept_delivery(action),
            ForgeRowAction::None => {}
            ForgeRowAction::SignInGitHubDevice(host, after) => {
                self.close_picker();
                self.start_github_device_login(host, after);
            }
            ForgeRowAction::SignInPat(host, after) => {
                self.close_picker();
                self.open_pat_auth_dialog(&host, after);
            }
            ForgeRowAction::ImportGhCli(host, after) => {
                self.close_picker();
                self.import_gh_cli_account(host, after);
            }
            ForgeRowAction::OpenAccountActions { host, username } => {
                let kind = ForgeListKind::AccountActions { host, username };
                let rows = self.build_forge_rows(&kind);
                self.open_forge_picker(ForgeList { kind, rows });
            }
            ForgeRowAction::SetDefaultAccount { host, username } => {
                self.set_default_git_account(&host, &username);
                self.open_git_account_picker();
            }
            ForgeRowAction::BindRepoAccount { host, username } => {
                self.bind_current_repo_account(&host, username.as_deref());
                self.open_git_account_picker();
            }
            ForgeRowAction::SignOutAccount { host, username } => {
                self.sign_out_git_account(&host, &username);
                self.open_git_account_picker();
            }
            ForgeRowAction::ForgetSavedOrigin(origin) => {
                self.forget_saved_git_origin(&origin);
            }
            ForgeRowAction::BackToAccounts(after, host) => {
                self.open_git_account_picker_for_host(after, host);
            }
            ForgeRowAction::OpenRemoteActions { name, url } => {
                let kind = ForgeListKind::RemoteActions { name, url };
                let rows = self.build_forge_rows(&kind);
                self.open_forge_picker(ForgeList { kind, rows });
            }
            ForgeRowAction::AddRemote => {
                if self.git.branch.running.is_some() {
                    self.flash(t!("git-op-busy"));
                    return;
                }
                self.close_picker();
                self.open_remote_dialog(None);
            }
            ForgeRowAction::EditRemote { name, url } => {
                if self.git.branch.running.is_some() {
                    self.flash(t!("git-op-busy"));
                    return;
                }
                self.close_picker();
                self.open_remote_dialog(Some(inlay_git::Remote { name, url }));
            }
            ForgeRowAction::RenameRemote { name } => {
                if self.git.branch.running.is_some() {
                    self.flash(t!("git-op-busy"));
                    return;
                }
                self.close_picker();
                self.open_remote_rename_dialog(name);
            }
            ForgeRowAction::FetchRemote { name } => {
                if self.git.branch.running.is_some() {
                    self.flash(t!("git-op-busy"));
                    return;
                }
                self.close_picker();
                self.fetch_remote_by_name(name);
            }
            ForgeRowAction::CopyRemoteUrl(url) => {
                self.close_picker();
                self.set_clipboard(url, false);
                self.flash(t!("git-remote-url-copied"));
            }
            ForgeRowAction::OpenRemoteWeb(url) => {
                self.close_picker();
                self.open_web_link(url, false);
            }
            ForgeRowAction::RemoveRemote { name } => {
                if self.git.branch.running.is_some() {
                    self.flash(t!("git-op-busy"));
                    return;
                }
                self.close_picker();
                self.confirm_remove_remote(name);
            }
            ForgeRowAction::BackToRemotes => {
                self.open_remote_manager_picker();
            }
            ForgeRowAction::PublishToGitHub => {
                if self.git.branch.running.is_some() {
                    self.flash(t!("git-op-busy"));
                    return;
                }
                self.close_picker();
                self.open_publish_github_dialog();
            }
            ForgeRowAction::ToggleProtocol => {
                let next = match self.git_default_protocol() {
                    GitProtocol::Https => GitProtocol::Ssh,
                    GitProtocol::Ssh => GitProtocol::Https,
                };
                self.set_git_protocol(next);
                self.refresh_forge_picker();
            }
            ForgeRowAction::SelectCloneRepo { repo, account } => {
                let url = match self.git_default_protocol() {
                    GitProtocol::Https => repo.https_url,
                    GitProtocol::Ssh => repo.ssh_url,
                };
                let folder = self.git.forge.clone_folder.take();
                self.close_picker();
                self.fill_clone_repo_url(&url, folder, Some(*account));
            }
        }
    }
}
