//! Git 托管平台（GitHub / 自建 GHE 及通用 Forge）的账号管理、登录流、凭据优先级与发布协同。
//!
//! 所有网络请求与 `gh` CLI 检测都在后台线程执行，结果通过 [`Mailbox`] 回传界面线程，并在
//! [`App::poll_git`] 中收割。令牌只保存在操作系统的凭据存储（[`crate::credentials`]），状态文件
//! 仅记录不含机密的账号元数据。

pub(crate) mod delivery;
pub(crate) mod github;
pub(crate) mod picker;
pub(crate) mod publish;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use inlay_config::{GitAccount, GitProtocol};
use inlay_git::Forge;
use inlay_i18n::t;

use super::form::FormKind;
use crate::app::mailbox::Mailbox;
use crate::app::{App, NoticeAction, NoticeKind, TextField, UserEvent};
use crate::credentials;
use crate::layout::DialogPart;

use github::{DeviceFlow, DevicePoll, RemoteRepo, RepoOwner, VerifiedUser};

/// 登录成功后继续执行的原操作，避免打断用户的克隆或发布工作流。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AfterLogin {
    /// 打开 GitHub 仓库列表供克隆选择。
    ClonePickRepo,
    /// 打开「发布到 GitHub…」对话框。
    PublishGitHub,
    /// 回到账号与凭据管理面板。
    ManageAccounts,
}

/// 认证失败的细分类别，用于提供针对性的一键修复动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AuthFailure {
    /// HTTPS 凭据失效、密码认证被拒或权限不足；可附带识别到的主机名。
    HttpsAuth(Option<String>),
    /// SSH 公钥认证失败或主机密钥问题。
    SshKey,
}

/// 后台托管平台任务回传给界面线程的事件。
pub(crate) enum ForgeEvent {
    /// 设备授权流已启动（拿到 8 位验证码与授权链接）。
    DeviceStarted {
        id: u64,
        flow: Result<DeviceFlow, String>,
    },
    /// 设备授权流完成（已验证并同步写入钥匙串）或结束。
    DeviceFinished {
        id: u64,
        host: String,
        result: Result<VerifiedUser, String>,
        after: Option<AfterLogin>,
    },
    /// PAT 登录校验与钥匙串写入结果。
    PatVerified {
        id: u64,
        forge: Option<Forge>,
        host: String,
        result: Result<VerifiedUser, String>,
        after: Option<AfterLogin>,
    },
    /// `gh` CLI 检测导入与钥匙串写入结果。
    GhImported {
        host: String,
        result: Option<Result<VerifiedUser, String>>,
        after: Option<AfterLogin>,
    },
    /// 已读取 GitHub 仓库列表。
    ReposLoaded {
        account: GitAccount,
        result: Result<Vec<RemoteRepo>, String>,
    },
    /// 已读取建仓归属列表（个人 + 组织）。
    OwnersLoaded {
        host: String,
        username: String,
        owners: Vec<RepoOwner>,
    },
    /// 已读取初始提交可选文件列表。
    PublishCandidatesLoaded {
        id: u64,
        result: Result<publish::Candidates, String>,
    },
    /// 「发布到 GitHub…」后台流水线结束。
    Published(Box<PublishedEvent>),
    /// 已刷新系统钥匙串中保存的 Git 来源列表。
    SavedOriginsLoaded(Vec<String>),
}

/// 「发布到 GitHub…」后台流水线回传结果。
pub(crate) struct PublishedEvent {
    pub id: u64,
    pub dir: PathBuf,
    pub account: GitAccount,
    pub repo_changed: bool,
    pub created_repo: Option<RemoteRepo>,
    pub result: Result<(RemoteRepo, Option<String>), String>,
}

/// 当前正在进行的设备授权会话。
#[derive(Clone)]
pub(crate) struct ActiveDeviceAuth {
    /// 会话序号，用于忽略过期回调。
    pub id: u64,
    /// 取消标记：关闭对话框即停止后台轮询。
    pub cancel: Arc<AtomicBool>,
}

/// 托管平台与账号交互的界面线程状态。
#[derive(Default)]
pub(crate) struct ForgeState {
    /// 后台任务回传事件。
    events: Mailbox<ForgeEvent>,
    /// 设备授权会话自增序号。
    next_auth_id: u64,
    /// 正在进行的设备授权会话。
    pub(crate) device: Option<ActiveDeviceAuth>,
    /// PAT 登录校验会话序号，用于过滤旧回调。
    pub(crate) pat_auth_id: u64,
    /// PAT 登录校验完成后待续接的操作。
    pub(crate) pat_after: Option<AfterLogin>,
    /// 是否正在后台导入 `gh` CLI 登录态（防重入）。
    pub(crate) gh_importing: bool,
    /// 最近一次「发布到 GitHub…」会话序号，用于过滤旧回调。
    pub(crate) publish_id: u64,
    /// 关闭后立即重开同一路径时，忽略上次扫描的回调。
    scan_id: u64,
    /// 最近读取的 GitHub 仓库列表（用于克隆模糊搜索）。
    pub(crate) repos: Vec<RemoteRepo>,
    /// `repos` 对应的账号。
    pub(crate) repos_account: Option<GitAccount>,
    /// 是否正在加载仓库列表。
    pub(crate) repos_loading: bool,
    /// 仓库列表加载失败的原因。
    pub(crate) repos_error: Option<String>,
    /// 系统钥匙串中保存的 Git 来源列表缓存（供账号管理面板展示与单条清除）。
    pub(crate) saved_origins: Vec<String>,
    /// 从克隆对话框跳转选 GitHub 仓库时暂存的目标父目录，选完回填时恢复。
    pub(crate) clone_folder: Option<PathBuf>,
    /// 从 GitHub 选仓克隆时记录的来源账号，克隆期间优先用于鉴权并在克隆后绑定到新目录。
    pub(crate) clone_account: Option<GitAccount>,
}

/// 在后台线程中同步将托管账号令牌写入系统钥匙串，写入失败时直接返回错误，绝不留下无令牌僵尸账号。
fn persist_account_token(
    host: &str,
    username: &str,
    token: &str,
    make_default: bool,
) -> Result<(), String> {
    if !credentials::available() {
        return Err(t!("git-account-keychain-unavailable").to_owned());
    }
    let origin = github::https_origin(host);
    let ok = if make_default {
        credentials::save_account_default(&origin, username, token)
    } else {
        credentials::save_account(&origin, username, token)
    };
    if ok {
        Ok(())
    } else {
        Err(t!("git-account-keychain-save-failed").to_owned())
    }
}

/// 判断 Git 操作失败原因是否属于可引导修复的认证错误。
pub(crate) fn classify_auth_failure(message: &str) -> Option<AuthFailure> {
    let lower = message.to_ascii_lowercase();
    if lower.contains("permission denied (publickey)")
        || lower.contains("host key verification failed")
        || message.contains("主机密钥验证失败")
        || (lower.contains("could not read from remote repository")
            && (lower.contains("ssh") || lower.contains("publickey") || lower.contains("git@")))
    {
        return Some(AuthFailure::SshKey);
    }
    let https_auth = lower.contains("authentication failed")
        || lower.contains("support for password authentication was removed")
        || lower.contains("could not read username")
        || lower.contains("could not read password")
        || lower.contains("terminal prompts disabled")
        || lower.contains("invalid username or token")
        || lower.contains("invalid username or password")
        || lower.contains("returned error: 401")
        || lower.contains("returned error: 403")
        || lower.contains("logon failed")
        || message.contains("鉴权失败")
        || message.contains("认证失败")
        || message.contains("身份验证失败")
        || message.contains("无法读取用户名")
        || message.contains("无法读取密码")
        || message.contains("终端提示已禁用")
        || message.contains("返回错误：401")
        || message.contains("返回错误：403");
    if https_auth {
        let host = extract_host_from_error(message);
        return Some(AuthFailure::HttpsAuth(host));
    }
    None
}

/// 尝试从 `git` 错误消息的 URL 中提取主机名（如 `https://github.com/...` → `github.com`）。
fn extract_host_from_error(message: &str) -> Option<String> {
    for scheme in ["https://", "http://"] {
        if let Some(at) = message.find(scheme) {
            let tail = &message[at + scheme.len()..];
            let end = tail
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '/' | '\'' | '"' | '`' | ')' | ']')
                })
                .unwrap_or(tail.len());
            let authority = &tail[..end];
            let host = authority.rsplit('@').next().unwrap_or(authority);
            let host = host.trim().to_ascii_lowercase();
            if !host.is_empty() {
                return Some(host);
            }
        }
    }
    None
}

impl App {
    /// 返回当前克隆和发布默认使用的连接协议。
    pub(crate) fn git_default_protocol(&self) -> GitProtocol {
        self.config.git_protocol.unwrap_or(GitProtocol::Https)
    }

    /// 记住用户选择的默认连接协议（HTTPS / SSH）并写回配置。
    pub(in crate::app) fn set_git_protocol(&mut self, protocol: GitProtocol) {
        if self.git_default_protocol() != protocol || self.config.git_protocol != Some(protocol) {
            self.config.git_protocol = Some(protocol);
            self.save_config();
        }
    }

    /// 返回按仓库与主机计算出的优先托管账号列表：`[(https://host, username)]`。
    ///
    /// 用于传给 [`crate::askpass::Listener::bind_with_accounts`]，让已登录/绑定的托管主机优先使用
    /// Inlay 账号凭据，其余未纳管主机透明放行给用户原有 `credential.helper`。
    pub(in crate::app) fn preferred_git_accounts(
        &self,
        repo: Option<&Path>,
    ) -> Vec<(String, String)> {
        let mut hosts: Vec<String> = self
            .state
            .git_accounts
            .iter()
            .map(|a| a.host.clone())
            .collect();
        hosts.sort();
        hosts.dedup();
        let mut pairs = Vec::with_capacity(hosts.len());
        for host in hosts {
            if let Some(account) = self.state.git_account_for(repo, &host) {
                pairs.push((
                    github::https_origin(&account.host),
                    account.username.clone(),
                ));
            }
        }
        pairs
    }

    /// 返回当前应使用的 GitHub（含自建 GHE）账号：优先按当前仓库远程匹配主机，其次取 `github.com`，
    /// 再其次取任意已登录的 GitHub/GHE 账号。
    pub(crate) fn active_github_account(&self) -> Option<GitAccount> {
        let repo = self.git.root.as_deref();
        if let Some(remote_host) = self.current_repo_remote_host()
            && let Some(account) = self.state.git_account_for(repo, &remote_host)
            && account.forge == "github"
        {
            return Some(account.clone());
        }
        if let Some(account) = self.state.git_account_for(repo, "github.com")
            && account.forge == "github"
        {
            return Some(account.clone());
        }
        self.state
            .git_accounts
            .iter()
            .find(|a| a.forge == "github" && a.default)
            .or_else(|| self.state.git_accounts.iter().find(|a| a.forge == "github"))
            .cloned()
    }

    /// 返回当前仓库主要远程（优先 `origin`，否则第一个）的主机名。
    pub(crate) fn current_repo_remote_host(&self) -> Option<String> {
        let remote = self
            .git
            .remote_list
            .iter()
            .find(|r| r.name == "origin")
            .or_else(|| self.git.remote_list.first())?;
        inlay_git::remote_host(&remote.url)
    }

    /// 返回设置页中托管账号的摘要文字。
    pub(crate) fn git_accounts_summary(&self) -> String {
        let count = self.state.git_accounts.len();
        if count == 0 {
            return t!("settings-git-accounts-none").to_owned();
        }
        let primary = self
            .active_github_account()
            .or_else(|| self.state.git_accounts.first().cloned())
            .map(|a| format!("@{} ({})", a.username, a.host))
            .unwrap_or_default();
        t!(
            "settings-git-accounts-summary",
            count = count,
            primary = primary.as_str()
        )
    }

    /// 在后台刷新钥匙串中已保存的 Git 来源列表。
    pub(in crate::app) fn refresh_saved_git_origins(&mut self) {
        let tx = self.git.forge.events.sender();
        self.spawn_blocking_then(UserEvent::GitStatus, move || {
            let origins = if credentials::available() {
                credentials::list_git_origins()
            } else {
                Vec::new()
            };
            let _ = tx.send(ForgeEvent::SavedOriginsLoaded(origins));
        });
    }

    /// 启动 GitHub 浏览器设备授权登录；若未配置 Client ID 则平滑切换到 PAT 登录并给出提示。
    pub(in crate::app) fn start_github_device_login(
        &mut self,
        host: String,
        after: Option<AfterLogin>,
    ) {
        let host = github::normalize_host(&host);
        let host = if host.is_empty() {
            "github.com".to_owned()
        } else {
            host
        };
        let Some(client_id) =
            github::resolved_client_id(self.config.git_github_client_id.as_deref())
        else {
            self.flash(t!("git-account-no-client-id"));
            self.open_pat_auth_dialog(&host, after);
            return;
        };
        self.cancel_device_login();
        self.git.forge.next_auth_id += 1;
        let id = self.git.forge.next_auth_id;
        let cancel = Arc::new(AtomicBool::new(false));
        self.git.forge.device = Some(ActiveDeviceAuth {
            id,
            cancel: Arc::clone(&cancel),
        });
        self.show_form_dialog(
            FormKind::DeviceAuth {
                host: host.clone(),
                code: None,
                uri: None,
            },
            TextField::default(),
            DialogPart::Cancel,
        );
        let has_default = self
            .state
            .git_accounts
            .iter()
            .any(|a| a.host == host && a.default);
        let tx = self.git.forge.events.sender();
        let wake = self.link.proxy.clone();
        let host_bg = host.clone();
        self.spawn_blocking_then(UserEvent::GitStatus, move || {
            let started = github::start_device_flow(&host_bg, &client_id);
            let flow = match started {
                Ok(flow) => {
                    let _ = tx.send(ForgeEvent::DeviceStarted {
                        id,
                        flow: Ok(flow.clone()),
                    });
                    if let Some(proxy) = &wake {
                        let _ = proxy.send_event(UserEvent::GitStatus);
                    }
                    flow
                }
                Err(err) => {
                    let _ = tx.send(ForgeEvent::DeviceStarted { id, flow: Err(err) });
                    return;
                }
            };
            let deadline = Instant::now() + Duration::from_secs(flow.expires_in_secs);
            let mut interval_secs = flow.interval_secs.max(5);
            while !cancel.load(Ordering::Relaxed) {
                let sleep_until = Instant::now() + Duration::from_secs(interval_secs);
                while Instant::now() < sleep_until {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if Instant::now() >= deadline {
                    let _ = tx.send(ForgeEvent::DeviceFinished {
                        id,
                        host: host_bg,
                        result: Err(t!("git-device-expired").to_owned()),
                        after,
                    });
                    return;
                }
                match github::poll_device_flow(&flow, interval_secs) {
                    DevicePoll::Pending => continue,
                    DevicePoll::SlowDown(secs) => {
                        interval_secs = secs.max(5);
                    }
                    DevicePoll::Authorized(token) => {
                        let verified = github::verify_token(&host_bg, &token).and_then(|user| {
                            persist_account_token(&host_bg, &user.login, &token, !has_default)
                                .map(|()| user)
                        });
                        let _ = tx.send(ForgeEvent::DeviceFinished {
                            id,
                            host: host_bg,
                            result: verified,
                            after,
                        });
                        return;
                    }
                    DevicePoll::Expired => {
                        let _ = tx.send(ForgeEvent::DeviceFinished {
                            id,
                            host: host_bg,
                            result: Err(t!("git-device-expired").to_owned()),
                            after,
                        });
                        return;
                    }
                    DevicePoll::Denied => {
                        let _ = tx.send(ForgeEvent::DeviceFinished {
                            id,
                            host: host_bg,
                            result: Err(t!("git-device-denied").to_owned()),
                            after,
                        });
                        return;
                    }
                    DevicePoll::Error(err) => {
                        let _ = tx.send(ForgeEvent::DeviceFinished {
                            id,
                            host: host_bg,
                            result: Err(err),
                            after,
                        });
                        return;
                    }
                }
            }
        });
    }

    /// 取消正在进行的设备授权轮询。
    pub(in crate::app) fn cancel_device_login(&mut self) {
        if let Some(active) = self.git.forge.device.take() {
            active.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// 打开使用访问令牌（PAT）登录的对话框。
    pub(in crate::app) fn open_pat_auth_dialog(&mut self, host: &str, after: Option<AfterLogin>) {
        if self.overlays.form_dialog.is_some() {
            self.close_form_dialog();
        }
        self.git.forge.pat_auth_id += 1;
        self.git.forge.pat_after = after;
        let mut host_field = TextField::default();
        let host = if host.trim().is_empty() {
            "github.com"
        } else {
            host.trim()
        };
        host_field.set_text(host);
        host_field.set_caret(host.len(), false);
        self.show_form_dialog(FormKind::PatAuth, host_field, DialogPart::Second);
        if let Some(dialog) = &mut self.overlays.form_dialog {
            dialog.second = TextField::masked();
            dialog.third = TextField::default();
        }
    }

    /// 提交访问令牌（PAT）登录对话框：在后台校验并同步写入钥匙串。
    pub(in crate::app) fn submit_pat_auth(&mut self) {
        let Some(dialog) = &mut self.overlays.form_dialog else {
            return;
        };
        let host = github::normalize_host(dialog.name.text());
        let token = dialog.second.text().trim().to_owned();
        let typed_user = dialog.third.text().trim().to_owned();
        if host.is_empty() || token.is_empty() {
            return;
        }
        let forges = &self.config.git_forges;
        let forge = Forge::of_host(&host, |h| forges.get(h).and_then(|f| Forge::parse(f)));
        let needs_user = matches!(forge, Some(Forge::Bitbucket) | None);
        if needs_user && typed_user.is_empty() {
            return;
        }
        self.git.forge.pat_auth_id += 1;
        let id = self.git.forge.pat_auth_id;
        dialog.running = Some(id);
        dialog.error = None;
        let has_default = self
            .state
            .git_accounts
            .iter()
            .any(|a| a.host == host && a.default);
        let after = self.git.forge.pat_after.clone();
        let tx = self.git.forge.events.sender();
        self.spawn_blocking_then(UserEvent::GitStatus, move || {
            let verified = match forge {
                Some(Forge::GitHub) => github::verify_token(&host, &token),
                Some(Forge::GitLab) => github::verify_gitlab_token(&host, &token),
                Some(Forge::Gitea) => github::verify_gitea_token(&host, &token),
                Some(Forge::Bitbucket) => {
                    github::verify_bitbucket_token(&host, &typed_user, &token)
                }
                None => Ok(VerifiedUser {
                    login: typed_user,
                    name: None,
                }),
            };
            let result = verified.and_then(|user| {
                persist_account_token(&host, &user.login, &token, !has_default).map(|()| user)
            });
            let _ = tx.send(ForgeEvent::PatVerified {
                id,
                forge,
                host,
                result,
                after,
            });
        });
        self.request_redraw();
    }

    /// 检测并一键导入本机已登录的 `gh` CLI 账号。
    pub(in crate::app) fn import_gh_cli_account(
        &mut self,
        host: String,
        after: Option<AfterLogin>,
    ) {
        if self.git.forge.gh_importing {
            return;
        }
        let host = github::normalize_host(&host);
        let host = if host.is_empty() {
            "github.com".to_owned()
        } else {
            host
        };
        let has_default = self
            .state
            .git_accounts
            .iter()
            .any(|a| a.host == host && a.default);
        self.git.forge.gh_importing = true;
        let shell = self.format.formatter.shell().clone();
        let tx = self.git.forge.events.sender();
        self.spawn_blocking_then(UserEvent::GitStatus, move || {
            let result = github::detect_gh_token(&shell, &host).map(|token| {
                github::verify_token(&host, &token).and_then(|user| {
                    persist_account_token(&host, &user.login, &token, !has_default).map(|()| user)
                })
            });
            let _ = tx.send(ForgeEvent::GhImported {
                host,
                result,
                after,
            });
        });
    }

    /// 保存已校验且已成功写入钥匙串的托管平台账号元数据到 `state.json`。
    fn finish_account_sign_in(
        &mut self,
        forge: Option<Forge>,
        host: &str,
        user: VerifiedUser,
        source: &str,
        after: Option<AfterLogin>,
    ) {
        let host = github::normalize_host(host);
        let has_default = self
            .state
            .git_accounts
            .iter()
            .any(|a| a.host == host && a.default && a.username != user.login);
        let make_default = !has_default;
        let username = user.login.clone();
        let account = GitAccount {
            forge: forge.map_or("generic", Forge::id).to_owned(),
            host: host.clone(),
            username: username.clone(),
            display_name: user.name,
            source: source.to_owned(),
            default: make_default,
        };
        let account_clone = account.clone();
        self.update_state(move |state| state.upsert_git_account(account_clone));
        if make_default {
            let origin = github::https_origin(&host);
            let user_sync = username.clone();
            self.spawn_blocking_then(UserEvent::GitStatus, move || {
                credentials::sync_default_account(&origin, Some(&user_sync));
            });
        }
        self.flash(t!(
            "git-account-signed-in",
            user = username.as_str(),
            host = host.as_str()
        ));
        match after {
            Some(AfterLogin::ClonePickRepo) => self.open_github_repo_picker(),
            Some(AfterLogin::PublishGitHub) => self.open_publish_github_dialog(),
            Some(AfterLogin::ManageAccounts) => self.open_git_account_picker(),
            None => {}
        }
    }

    /// 退出并移除指定托管账号：更新 `state.json` 并在同一后台闭包中删除旧凭据与回写新默认账号共享条目。
    pub(in crate::app) fn sign_out_git_account(&mut self, host: &str, username: &str) {
        let host = github::normalize_host(host);
        let host_clone = host.clone();
        let user_clone = username.to_owned();
        self.update_state(move |state| {
            state.remove_git_account(&host_clone, &user_clone);
        });
        let next_default = self
            .state
            .git_accounts
            .iter()
            .find(|a| a.host == host && a.default)
            .map(|a| a.username.clone());
        let origin = github::https_origin(&host);
        let user = username.to_owned();
        self.spawn_blocking_then(UserEvent::GitStatus, move || {
            credentials::forget_account(&origin, &user);
            credentials::sync_default_account(&origin, next_default.as_deref());
        });
        if self
            .git
            .forge
            .repos_account
            .as_ref()
            .is_some_and(|a| a.host == host && a.username == username)
        {
            self.git.forge.repos.clear();
            self.git.forge.repos_account = None;
        }
        self.flash(t!(
            "git-account-signed-out",
            user = username,
            host = host.as_str()
        ));
    }

    /// 将指定账号设为该主机的默认账号，并同步更新共享凭据条目。
    pub(in crate::app) fn set_default_git_account(&mut self, host: &str, username: &str) {
        let host = github::normalize_host(host);
        let origin = github::https_origin(&host);
        let user = username.to_owned();
        self.spawn_blocking_then(UserEvent::GitStatus, move || {
            credentials::sync_default_account(&origin, Some(&user));
        });
        let host_clone = host.clone();
        let user_clone = username.to_owned();
        self.update_state(move |state| {
            state.set_default_git_account(&host_clone, &user_clone);
        });
        self.flash(t!(
            "git-account-default-set",
            user = username,
            host = host.as_str()
        ));
    }

    /// 为当前仓库绑定指定主机和账号；`username` 为 `None` 时取消覆盖，恢复使用主机默认。
    pub(in crate::app) fn bind_current_repo_account(&mut self, host: &str, username: Option<&str>) {
        let Some(root) = self.git.root.clone() else {
            return;
        };
        let host = github::normalize_host(host);
        let user = username.map(str::to_owned);
        self.update_state(move |state| {
            state.set_repo_git_account(&root, &host, user.as_deref());
        });
        match username {
            Some(user) => self.flash(t!("git-account-repo-bound", user = user)),
            None => self.flash(t!("git-account-repo-unbound")),
        }
    }

    /// 删除系统钥匙串中指定来源（`scheme://host`）保存的全部普通凭据条目（含共享与每用户条目）。
    pub(in crate::app) fn forget_saved_git_origin(&mut self, origin: &str) {
        let target = origin.to_owned();
        let tx = self.git.forge.events.sender();
        self.spawn_blocking_then(UserEvent::GitStatus, move || {
            credentials::forget_origin(&target);
            let remaining = if credentials::available() {
                credentials::list_git_origins()
            } else {
                Vec::new()
            };
            let _ = tx.send(ForgeEvent::SavedOriginsLoaded(remaining));
        });
        self.flash(t!("git-account-origin-cleared", origin = origin));
    }

    /// 收割所有托管平台后台任务的事件（由 [`App::poll_git`] 调用）。
    pub(in crate::app) fn take_forge_events(&mut self) {
        while let Ok(event) = self.git.forge.events.try_recv() {
            match event {
                ForgeEvent::DeviceStarted { id, flow } => {
                    if self.git.forge.device.as_ref().is_none_or(|d| d.id != id) {
                        continue;
                    }
                    match flow {
                        Ok(flow) => {
                            let host = flow.host.clone();
                            let code = flow.user_code.clone();
                            let uri = flow.verification_uri.clone();
                            self.set_clipboard(code.clone(), false);
                            if let Some(dialog) = &mut self.overlays.form_dialog
                                && matches!(dialog.kind, FormKind::DeviceAuth { .. })
                            {
                                dialog.kind = FormKind::DeviceAuth {
                                    host,
                                    code: Some(code),
                                    uri: Some(uri.clone()),
                                };
                                dialog.focus = DialogPart::Confirm;
                            }
                            self.open_web_link(uri, false);
                        }
                        Err(err) => {
                            if let Some(dialog) = &mut self.overlays.form_dialog
                                && matches!(dialog.kind, FormKind::DeviceAuth { .. })
                            {
                                dialog.error = Some(err);
                            }
                        }
                    }
                    self.request_redraw();
                }
                ForgeEvent::DeviceFinished {
                    id,
                    host,
                    result,
                    after,
                } => {
                    if self.git.forge.device.as_ref().is_none_or(|d| d.id != id) {
                        continue;
                    }
                    self.git.forge.device = None;
                    match result {
                        Ok(user) => {
                            if self
                                .overlays
                                .form_dialog
                                .as_ref()
                                .is_some_and(|d| matches!(d.kind, FormKind::DeviceAuth { .. }))
                            {
                                self.close_form_dialog();
                            }
                            self.finish_account_sign_in(
                                Some(Forge::GitHub),
                                &host,
                                user,
                                "oauth",
                                after,
                            );
                        }
                        Err(err) => {
                            if let Some(dialog) = &mut self.overlays.form_dialog
                                && matches!(dialog.kind, FormKind::DeviceAuth { .. })
                            {
                                dialog.error = Some(err);
                            } else {
                                self.notify(NoticeKind::Error, err);
                            }
                        }
                    }
                    self.request_redraw();
                }
                ForgeEvent::PatVerified {
                    id,
                    forge,
                    host,
                    result,
                    after,
                } => {
                    if id != self.git.forge.pat_auth_id {
                        continue;
                    }
                    match result {
                        Ok(user) => {
                            if self
                                .overlays
                                .form_dialog
                                .as_ref()
                                .is_some_and(|d| matches!(d.kind, FormKind::PatAuth))
                            {
                                self.close_form_dialog();
                            }
                            self.finish_account_sign_in(forge, &host, user, "pat", after);
                        }
                        Err(err) => {
                            if let Some(dialog) = &mut self.overlays.form_dialog
                                && matches!(dialog.kind, FormKind::PatAuth)
                                && dialog.running == Some(id)
                            {
                                dialog.running = None;
                                dialog.error = Some(err);
                            } else {
                                self.notify(NoticeKind::Error, err);
                            }
                        }
                    }
                    self.request_redraw();
                }
                ForgeEvent::GhImported {
                    host,
                    result,
                    after,
                } => {
                    self.git.forge.gh_importing = false;
                    match result {
                        Some(Ok(user)) => {
                            self.finish_account_sign_in(
                                Some(Forge::GitHub),
                                &host,
                                user,
                                "gh",
                                after,
                            );
                        }
                        Some(Err(err)) => self.notify(NoticeKind::Error, err),
                        None => self.notify(NoticeKind::Warning, t!("git-account-gh-not-found")),
                    }
                }
                ForgeEvent::ReposLoaded { account, result } => {
                    self.git.forge.repos_loading = false;
                    self.git.forge.repos_account = Some(account);
                    match result {
                        Ok(repos) => {
                            self.git.forge.repos = repos;
                            self.git.forge.repos_error = None;
                        }
                        Err(err) => {
                            self.git.forge.repos.clear();
                            self.git.forge.repos_error = Some(err);
                        }
                    }
                    self.refresh_forge_picker();
                    self.request_redraw();
                }
                ForgeEvent::OwnersLoaded {
                    host,
                    username,
                    owners,
                } => {
                    if let Some(dialog) = &mut self.overlays.form_dialog
                        && let FormKind::PublishGitHub(form) = &mut dialog.kind
                        && form.account.host == host
                        && form.account.username == username
                    {
                        form.owners = owners;
                        if form.owner_index >= form.owners.len() {
                            form.owner_index = 0;
                        }
                    }
                    self.request_redraw();
                }
                ForgeEvent::PublishCandidatesLoaded { id, result } => {
                    if let Some(dialog) = &mut self.overlays.form_dialog
                        && let FormKind::PublishGitHub(form) = &mut dialog.kind
                    {
                        form.loaded(id, result);
                    }
                    self.request_redraw();
                }
                ForgeEvent::Published(event) => {
                    let PublishedEvent {
                        id,
                        dir,
                        account,
                        repo_changed,
                        created_repo,
                        result,
                    } = *event;
                    if self.git.branch.started == id {
                        self.git.branch.running = None;
                        self.git.branch.cancel = None;
                        self.end_git_questions(id);
                    }
                    if created_repo.is_some() {
                        let repo_root = dir.clone();
                        let host_bind = account.host.clone();
                        let user_bind = account.username.clone();
                        self.update_state(move |state| {
                            state.set_repo_git_account(&repo_root, &host_bind, Some(&user_bind));
                        });
                    }
                    if repo_changed {
                        if self.git.root.as_deref() == Some(dir.as_path()) {
                            self.git_refresh();
                        } else {
                            self.git_folder_changed();
                        }
                    }
                    if id != self.git.forge.publish_id {
                        self.request_redraw();
                        continue;
                    }
                    match result {
                        Ok((repo, head)) => {
                            if self
                                .overlays
                                .form_dialog
                                .as_ref()
                                .is_some_and(|d| matches!(d.kind, FormKind::PublishGitHub(_)))
                            {
                                self.close_form_dialog();
                            }
                            self.notify_with(
                                NoticeKind::Done,
                                match head {
                                    Some(oid) => t!(
                                        "git-publish-done",
                                        repo = repo.full_name.as_str(),
                                        oid = oid.chars().take(7).collect::<String>()
                                    ),
                                    None => t!("git-publish-empty", repo = repo.full_name.as_str()),
                                },
                                NoticeAction::OpenUrl(repo.html_url),
                            );
                        }
                        Err(err) => {
                            if created_repo.is_some() {
                                // 远端仓库与本地 `origin` 已建好，仅推送失败：关闭发布对话框防止重试冲突，
                                // 通过标准失败提示给出 SSH / 登录 / 输出修复入口。
                                if self
                                    .overlays
                                    .form_dialog
                                    .as_ref()
                                    .is_some_and(|d| matches!(d.kind, FormKind::PublishGitHub(_)))
                                {
                                    self.close_form_dialog();
                                }
                                let what = t!("git-publish-title");
                                let message = t!("git-publish-failed", error = err.as_str());
                                self.report_git_failure(Some(&dir), what, message);
                            } else if let Some(dialog) = &mut self.overlays.form_dialog
                                && matches!(dialog.kind, FormKind::PublishGitHub(_))
                                && dialog.running == Some(id)
                            {
                                dialog.running = None;
                                dialog.error = Some(err);
                            } else {
                                let what = t!("git-publish-title");
                                let message = t!("git-publish-failed", error = err.as_str());
                                self.report_git_failure(Some(&dir), what, message);
                            }
                        }
                    }
                    self.request_redraw();
                }
                ForgeEvent::SavedOriginsLoaded(origins) => {
                    self.git.forge.saved_origins = origins;
                    self.refresh_forge_picker();
                    self.request_redraw();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
