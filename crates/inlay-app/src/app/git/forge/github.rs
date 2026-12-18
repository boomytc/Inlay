//! GitHub 与自建 GitHub Enterprise 的 API 交互：设备授权流（Device Flow）、令牌校验、
//! `gh` CLI 凭据检测、仓库列表与组织列表读取以及新建远程仓库。

use std::process::Stdio;
use std::time::Duration;

use inlay_config::Json;
use inlay_i18n::t;
use inlay_tools::shell::{self, Cancel, Shell};

use crate::web::{self, HttpRequest};

/// 内置的 GitHub OAuth App 公开 Client ID（启用 Device Flow，无 Client Secret）。
///
/// 发布构建可通过编译期环境变量 `INLAY_GITHUB_CLIENT_ID` 注入，也可在设置 `git.githubClientId`
/// 中为自建 GitHub Enterprise 或自行构建覆盖。
pub(crate) const DEFAULT_CLIENT_ID: Option<&str> = option_env!("INLAY_GITHUB_CLIENT_ID");

/// API 请求单次超时（秒）。
const API_TIMEOUT_SECS: u64 = 20;
/// `gh` CLI 令牌探测超时（秒）。
const GH_CLI_TIMEOUT: Duration = Duration::from_secs(5);
/// 设备授权流最小/最大轮询间隔（秒）。
const MIN_DEVICE_INTERVAL_SECS: u64 = 5;
const MAX_DEVICE_INTERVAL_SECS: u64 = 60;
/// 设备授权流最小/最大有效期（秒）。
const MIN_DEVICE_EXPIRES_SECS: u64 = 60;
const MAX_DEVICE_EXPIRES_SECS: u64 = 3600;
/// 响应体大小上限（4 MiB，足以容纳百余个仓库元数据）。
const API_LIMIT_BYTES: u64 = 4 << 20;
/// GitHub REST API 版本。
const GITHUB_API_VERSION: &str = "2022-11-28";
/// 申请的 OAuth 权限范围：读写仓库与读取所属组织。
const OAUTH_SCOPE: &str = "repo read:org";

/// GitHub 设备授权流启动结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceFlow {
    /// 目标主机名（如 `github.com`）。
    pub host: String,
    /// 本次使用的 OAuth Client ID。
    pub client_id: String,
    /// 轮询用的设备码。
    pub device_code: String,
    /// 展示给用户在浏览器输入的 8 位短码。
    pub user_code: String,
    /// 浏览器授权页地址。
    pub verification_uri: String,
    /// 建议轮询间隔（秒）。
    pub interval_secs: u64,
    /// 设备码有效期（秒）。
    pub expires_in_secs: u64,
}

/// 轮询设备授权流的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DevicePoll {
    /// 用户尚未完成浏览器授权。
    Pending,
    /// 平台要求降低轮询频率，内容为新的最小间隔（秒）。
    SlowDown(u64),
    /// 授权完成，内容为 OAuth Access Token。
    Authorized(String),
    /// 设备码已过期。
    Expired,
    /// 用户拒绝了授权。
    Denied,
    /// 发生其他错误。
    Error(String),
}

/// 令牌校验后的用户信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerifiedUser {
    /// 登录用户名（`login`）。
    pub login: String,
    /// 显示名（`name`），未设置时为 `None`。
    pub name: Option<String>,
}

/// 托管平台上的一个远程仓库。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteRepo {
    /// 完整名称（`owner/name`）。
    pub full_name: String,
    /// 所属用户或组织。
    pub owner: String,
    /// 仓库名。
    pub name: String,
    /// 简介。
    pub description: String,
    /// 是否私有仓库。
    pub private: bool,
    /// HTTPS 克隆地址。
    pub https_url: String,
    /// SSH 克隆地址。
    pub ssh_url: String,
    /// 仓库网页地址。
    pub html_url: String,
}

/// 建仓时可选的归属（个人或组织）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepoOwner {
    /// 个人登录名或组织名。
    pub login: String,
    /// 是否为组织（决定调用 `/orgs/{org}/repos` 还是 `/user/repos`）。
    pub is_org: bool,
}

/// 返回主机 `host` 的 REST API 根地址（末尾不带 `/`）。
pub(crate) fn api_base(host: &str) -> String {
    let host = normalize_host(host);
    if host == "github.com" {
        "https://api.github.com".to_owned()
    } else {
        format!("https://{host}/api/v3")
    }
}

/// 规范化主机名为小写，去掉协议前缀、用户前缀、路径、查询串和片段；含非法主机字符时返回空串。
pub(crate) fn normalize_host(host: &str) -> String {
    let host = host.trim();
    let without_scheme = host.split_once("://").map_or(host, |(_, rest)| rest);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);
    // 拒绝带 `user@` 的输入或直接剥离用户信息，避免主机名被污染。
    let host = authority.rsplit('@').next().unwrap_or(authority).trim();
    if host.is_empty()
        || host.starts_with(['.', '-'])
        || host.ends_with(['.', '-'])
        || host.contains("..")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
    {
        return String::new();
    }
    host.to_ascii_lowercase()
}

/// 将服务端返回的设备授权轮询间隔钳位到合理范围。
fn clamp_device_interval(raw: Option<f64>) -> u64 {
    raw.filter(|n| n.is_finite() && *n > 0.0)
        .map_or(MIN_DEVICE_INTERVAL_SECS, |n| {
            (n as u64).clamp(MIN_DEVICE_INTERVAL_SECS, MAX_DEVICE_INTERVAL_SECS)
        })
}

/// 将服务端返回的设备授权有效期钳位到合理范围。
fn clamp_device_expires(raw: Option<f64>) -> u64 {
    raw.filter(|n| n.is_finite() && *n > 0.0).map_or(900, |n| {
        (n as u64).clamp(MIN_DEVICE_EXPIRES_SECS, MAX_DEVICE_EXPIRES_SECS)
    })
}

/// 返回主机 `host` 的 HTTPS `origin`（如 `https://github.com`）。
pub(crate) fn https_origin(host: &str) -> String {
    format!("https://{}", normalize_host(host))
}

/// 返回有效的 GitHub OAuth Client ID：优先取配置项，其次取编译期内置值。
pub(crate) fn resolved_client_id(configured: Option<&str>) -> Option<String> {
    configured
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(DEFAULT_CLIENT_ID.map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_owned)
}

/// 启动 GitHub 设备授权流（RFC 8628）。
///
/// # Errors
///
/// 网络失败、Client ID 无效或平台未开启 Device Flow 时返回人类可读原因。
pub(crate) fn start_device_flow(host: &str, client_id: &str) -> Result<DeviceFlow, String> {
    let host = normalize_host(host);
    let url = format!("https://{host}/login/device/code");
    let body = Json::object([
        ("client_id", Json::String(client_id.to_owned())),
        ("scope", Json::String(OAUTH_SCOPE.to_owned())),
    ])
    .write(0);
    let resp = web::request(&HttpRequest {
        method: "POST",
        url: &url,
        headers: &[
            ("Accept", "application/json"),
            ("Content-Type", "application/json"),
            ("User-Agent", "Inlay"),
        ],
        body: Some(body.as_bytes()),
        timeout_secs: API_TIMEOUT_SECS,
        limit_bytes: API_LIMIT_BYTES,
    })
    .map_err(|e| e.message())?;
    let json = parse_json(&resp.body)?;
    if let Some(err) = api_error(&json, resp.status) {
        return Err(err);
    }
    let device_code = str_field(&json, "device_code")?;
    let user_code = str_field(&json, "user_code")?;
    let verification_uri = str_field(&json, "verification_uri")?;
    let interval_secs = clamp_device_interval(json.get("interval").and_then(Json::as_number));
    let expires_in_secs = clamp_device_expires(json.get("expires_in").and_then(Json::as_number));
    Ok(DeviceFlow {
        host,
        client_id: client_id.to_owned(),
        device_code,
        user_code,
        verification_uri,
        interval_secs,
        expires_in_secs,
    })
}

/// 解析一次设备授权轮询响应，`current_interval_secs` 为当前实际使用的轮询间隔（用于 `slow_down` 递增退避）。
pub(crate) fn parse_device_poll(
    status: u16,
    body: &[u8],
    current_interval_secs: u64,
) -> DevicePoll {
    let Ok(json) = parse_json(body) else {
        return DevicePoll::Error(format!("HTTP {status}"));
    };
    if let Some(token) = json
        .get("access_token")
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
    {
        return DevicePoll::Authorized(token.to_owned());
    }
    match json.get("error").and_then(Json::as_str) {
        Some("authorization_pending") => DevicePoll::Pending,
        Some("slow_down") => {
            let fallback = current_interval_secs
                .saturating_add(5)
                .clamp(MIN_DEVICE_INTERVAL_SECS, MAX_DEVICE_INTERVAL_SECS);
            let next = match json.get("interval").and_then(Json::as_number) {
                Some(n) if n.is_finite() && n > 0.0 => (n as u64)
                    .clamp(MIN_DEVICE_INTERVAL_SECS, MAX_DEVICE_INTERVAL_SECS)
                    .max(
                        current_interval_secs
                            .saturating_add(1)
                            .min(MAX_DEVICE_INTERVAL_SECS),
                    ),
                _ => fallback,
            };
            DevicePoll::SlowDown(next)
        }
        Some("expired_token") => DevicePoll::Expired,
        Some("access_denied") => DevicePoll::Denied,
        _ => {
            DevicePoll::Error(api_error(&json, status).unwrap_or_else(|| format!("HTTP {status}")))
        }
    }
}

/// 轮询一次设备授权状态，`current_interval_secs` 为当前轮询间隔。
pub(crate) fn poll_device_flow(flow: &DeviceFlow, current_interval_secs: u64) -> DevicePoll {
    let url = format!("https://{}/login/oauth/access_token", flow.host);
    let body = Json::object([
        ("client_id", Json::String(flow.client_id.clone())),
        ("device_code", Json::String(flow.device_code.clone())),
        (
            "grant_type",
            Json::String("urn:ietf:params:oauth:grant-type:device_code".to_owned()),
        ),
    ])
    .write(0);
    let resp = match web::request(&HttpRequest {
        method: "POST",
        url: &url,
        headers: &[
            ("Accept", "application/json"),
            ("Content-Type", "application/json"),
            ("User-Agent", "Inlay"),
        ],
        body: Some(body.as_bytes()),
        timeout_secs: API_TIMEOUT_SECS,
        limit_bytes: API_LIMIT_BYTES,
    }) {
        Ok(resp) => resp,
        Err(err) => return DevicePoll::Error(err.message()),
    };
    parse_device_poll(resp.status, &resp.body, current_interval_secs)
}

/// 校验访问令牌并读取对应 GitHub 用户信息。
///
/// # Errors
///
/// 令牌无效、网络失败或响应格式不符时返回原因。
pub(crate) fn verify_token(host: &str, token: &str) -> Result<VerifiedUser, String> {
    let url = format!("{}/user", api_base(host));
    let auth = format!("Bearer {token}");
    let resp = web::request(&HttpRequest {
        method: "GET",
        url: &url,
        headers: &[
            ("Accept", "application/vnd.github+json"),
            ("Authorization", &auth),
            ("X-GitHub-Api-Version", GITHUB_API_VERSION),
            ("User-Agent", "Inlay"),
        ],
        body: None,
        timeout_secs: API_TIMEOUT_SECS,
        limit_bytes: API_LIMIT_BYTES,
    })
    .map_err(|e| e.message())?;
    let json = parse_json(&resp.body)?;
    if let Some(err) = api_error(&json, resp.status) {
        return Err(err);
    }
    let login = str_field(&json, "login")?;
    let name = json
        .get("name")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(VerifiedUser { login, name })
}

/// 校验 GitLab 个人访问令牌（或 OAuth 令牌）并返回真实用户信息。
///
/// # Errors
///
/// 令牌无效、网络失败或响应格式不符时返回原因。
pub(crate) fn verify_gitlab_token(host: &str, token: &str) -> Result<VerifiedUser, String> {
    let host = normalize_host(host);
    let url = format!("https://{host}/api/v4/user");
    let mut resp = web::request(&HttpRequest {
        method: "GET",
        url: &url,
        headers: &[
            ("Accept", "application/json"),
            ("PRIVATE-TOKEN", token),
            ("User-Agent", "Inlay"),
        ],
        body: None,
        timeout_secs: API_TIMEOUT_SECS,
        limit_bytes: API_LIMIT_BYTES,
    })
    .map_err(|e| e.message())?;
    if resp.status == 401 {
        let auth = format!("Bearer {token}");
        resp = web::request(&HttpRequest {
            method: "GET",
            url: &url,
            headers: &[
                ("Accept", "application/json"),
                ("Authorization", &auth),
                ("User-Agent", "Inlay"),
            ],
            body: None,
            timeout_secs: API_TIMEOUT_SECS,
            limit_bytes: API_LIMIT_BYTES,
        })
        .map_err(|e| e.message())?;
    }
    let json = parse_json(&resp.body)?;
    if let Some(err) = api_error(&json, resp.status) {
        return Err(err);
    }
    let login = str_field(&json, "username")?;
    let name = json
        .get("name")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(VerifiedUser { login, name })
}

/// 校验 Gitea / Forgejo 访问令牌并返回真实用户信息。
///
/// # Errors
///
/// 令牌无效、网络失败或响应格式不符时返回原因。
pub(crate) fn verify_gitea_token(host: &str, token: &str) -> Result<VerifiedUser, String> {
    let host = normalize_host(host);
    let url = format!("https://{host}/api/v1/user");
    let auth = format!("token {token}");
    let resp = web::request(&HttpRequest {
        method: "GET",
        url: &url,
        headers: &[
            ("Accept", "application/json"),
            ("Authorization", &auth),
            ("User-Agent", "Inlay"),
        ],
        body: None,
        timeout_secs: API_TIMEOUT_SECS,
        limit_bytes: API_LIMIT_BYTES,
    })
    .map_err(|e| e.message())?;
    let json = parse_json(&resp.body)?;
    if let Some(err) = api_error(&json, resp.status) {
        return Err(err);
    }
    let login = json
        .get("login")
        .or_else(|| json.get("username"))
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| t!("git-api-invalid-response").to_owned())?;
    let name = json
        .get("full_name")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(VerifiedUser { login, name })
}

/// 校验 Bitbucket App Password / 访问令牌并返回用户信息；`bitbucket.org` 走 2.0 API 实测校验，
/// 自建实例保留用户填写的用户名。
///
/// # Errors
///
/// 凭据无效、网络失败或响应格式不符时返回原因。
pub(crate) fn verify_bitbucket_token(
    host: &str,
    username: &str,
    token: &str,
) -> Result<VerifiedUser, String> {
    let host = normalize_host(host);
    if host != "bitbucket.org" {
        return Ok(VerifiedUser {
            login: username.to_owned(),
            name: None,
        });
    }
    let basic = encode_base64(format!("{username}:{token}").as_bytes());
    let auth = format!("Basic {basic}");
    let resp = web::request(&HttpRequest {
        method: "GET",
        url: "https://api.bitbucket.org/2.0/user",
        headers: &[
            ("Accept", "application/json"),
            ("Authorization", &auth),
            ("User-Agent", "Inlay"),
        ],
        body: None,
        timeout_secs: API_TIMEOUT_SECS,
        limit_bytes: API_LIMIT_BYTES,
    })
    .map_err(|e| e.message())?;
    if resp.status >= 400 {
        let msg = parse_json(&resp.body)
            .ok()
            .and_then(|json| {
                json.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Json::as_str)
                    .map(str::to_owned)
                    .or_else(|| api_error(&json, resp.status))
            })
            .unwrap_or_else(|| format!("HTTP {}", resp.status));
        return Err(msg);
    }
    let json = parse_json(&resp.body)?;
    let login = json
        .get("username")
        .or_else(|| json.get("nickname"))
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
        .map_or_else(|| username.to_owned(), str::to_owned);
    let name = json
        .get("display_name")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(VerifiedUser { login, name })
}

/// 标准 Base64 编码，用于 HTTP Basic 鉴权头。
fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// 检测本机是否已通过 `gh` CLI 登录了 `host`，若已登录则返回其访问令牌。
///
/// 通过用户 [`Shell`] 查找 `gh`（确保 macOS 从 Finder 启动时能找到 Homebrew 路径），
/// 禁用交互式提示并限制最长执行时间避免永久阻塞。
pub(crate) fn detect_gh_token(shell: &Shell, host: &str) -> Option<String> {
    let host = normalize_host(host);
    if host.is_empty() {
        return None;
    }
    let gh = shell.find("gh")?;
    let mut cmd = shell.command(&gh);
    cmd.args(["auth", "token", "--hostname", &host])
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = shell::run_output(&mut cmd, 64 * 1024, GH_CLI_TIMEOUT, &Cancel::default()).ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!token.is_empty() && !token.contains(['\r', '\n'])).then_some(token)
}

/// 读取已登录账号有权限访问的最近更新仓库列表（最多 2 页 / 200 个）。
///
/// # Errors
///
/// 认证失效或网络失败时返回原因。
pub(crate) fn list_repos(host: &str, token: &str) -> Result<Vec<RemoteRepo>, String> {
    let auth = format!("Bearer {token}");
    let base = api_base(host);
    let mut repos = Vec::new();
    for page in 1..=2 {
        let url = format!(
            "{base}/user/repos?per_page=100&page={page}&sort=updated&affiliation=owner,collaborator,organization_member"
        );
        let resp = web::request(&HttpRequest {
            method: "GET",
            url: &url,
            headers: &[
                ("Accept", "application/vnd.github+json"),
                ("Authorization", &auth),
                ("X-GitHub-Api-Version", GITHUB_API_VERSION),
                ("User-Agent", "Inlay"),
            ],
            body: None,
            timeout_secs: API_TIMEOUT_SECS,
            limit_bytes: API_LIMIT_BYTES,
        })
        .map_err(|e| e.message())?;
        let json = parse_json(&resp.body)?;
        if resp.status >= 400 {
            return Err(
                api_error(&json, resp.status).unwrap_or_else(|| format!("HTTP {}", resp.status))
            );
        }
        let Some(items) = json.as_array() else {
            return Err(t!("git-api-invalid-response").to_owned());
        };
        let count = items.len();
        for item in items {
            if let Some(repo) = parse_repo(item) {
                repos.push(repo);
            }
        }
        if count < 100 {
            break;
        }
    }
    Ok(repos)
}

/// 读取当前账号可选的建仓归属：个人账号排在最前，其后是所属组织。
///
/// 组织列表读取失败（例如细粒度令牌缺少 `read:org`）时静默降级为仅个人账号，不阻断建仓。
pub(crate) fn list_owners(host: &str, token: &str, username: &str) -> Vec<RepoOwner> {
    let mut owners = vec![RepoOwner {
        login: username.to_owned(),
        is_org: false,
    }];
    let auth = format!("Bearer {token}");
    let url = format!("{}/user/orgs?per_page=100", api_base(host));
    let Ok(resp) = web::request(&HttpRequest {
        method: "GET",
        url: &url,
        headers: &[
            ("Accept", "application/vnd.github+json"),
            ("Authorization", &auth),
            ("X-GitHub-Api-Version", GITHUB_API_VERSION),
            ("User-Agent", "Inlay"),
        ],
        body: None,
        timeout_secs: API_TIMEOUT_SECS,
        limit_bytes: API_LIMIT_BYTES,
    }) else {
        return owners;
    };
    if resp.status >= 400 {
        return owners;
    }
    if let Ok(json) = parse_json(&resp.body)
        && let Some(items) = json.as_array()
    {
        for item in items {
            if let Some(login) = item
                .get("login")
                .and_then(Json::as_str)
                .filter(|s| !s.is_empty())
                && !owners.iter().any(|o| o.login.eq_ignore_ascii_case(login))
            {
                owners.push(RepoOwner {
                    login: login.to_owned(),
                    is_org: true,
                });
            }
        }
    }
    owners
}

/// 在 GitHub（个人或组织下）创建新仓库。
///
/// # Errors
///
/// 仓库名冲突、权限不足或网络失败时返回原因。
pub(crate) fn create_repo(
    host: &str,
    token: &str,
    owner: &RepoOwner,
    name: &str,
    description: &str,
    private: bool,
) -> Result<RemoteRepo, String> {
    let auth = format!("Bearer {token}");
    let base = api_base(host);
    let url = if owner.is_org {
        format!("{base}/orgs/{}/repos", owner.login)
    } else {
        format!("{base}/user/repos")
    };
    let mut fields = vec![
        ("name", Json::String(name.to_owned())),
        ("private", Json::Bool(private)),
    ];
    if !description.trim().is_empty() {
        fields.push(("description", Json::String(description.trim().to_owned())));
    }
    let body = Json::object(fields).write(0);
    let resp = web::request(&HttpRequest {
        method: "POST",
        url: &url,
        headers: &[
            ("Accept", "application/vnd.github+json"),
            ("Authorization", &auth),
            ("Content-Type", "application/json"),
            ("X-GitHub-Api-Version", GITHUB_API_VERSION),
            ("User-Agent", "Inlay"),
        ],
        body: Some(body.as_bytes()),
        timeout_secs: API_TIMEOUT_SECS,
        limit_bytes: API_LIMIT_BYTES,
    })
    .map_err(|e| e.message())?;
    let json = parse_json(&resp.body)?;
    if resp.status >= 400 {
        return Err(
            api_error(&json, resp.status).unwrap_or_else(|| format!("HTTP {}", resp.status))
        );
    }
    parse_repo(&json).ok_or_else(|| t!("git-api-invalid-response").to_owned())
}

fn parse_json(bytes: &[u8]) -> Result<Json, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| t!("git-api-invalid-response").to_owned())?;
    Json::parse(text).ok_or_else(|| t!("git-api-invalid-response").to_owned())
}

fn str_field(json: &Json, key: &str) -> Result<String, String> {
    json.get(key)
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| t!("git-api-invalid-response").to_owned())
}

fn api_error(json: &Json, status: u16) -> Option<String> {
    if let Some(desc) = json
        .get("error_description")
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
    {
        return Some(desc.to_owned());
    }
    if let Some(err) = json
        .get("error")
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
    {
        return Some(err.to_owned());
    }
    if status >= 400 {
        if let Some(errors) = json.get("errors").and_then(Json::as_array) {
            for item in errors {
                if let Some(msg) = item
                    .get("message")
                    .and_then(Json::as_str)
                    .filter(|s| !s.is_empty())
                {
                    return Some(msg.to_owned());
                }
            }
        }
        if let Some(msg) = json
            .get("message")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(msg.to_owned());
        }
        return Some(format!("HTTP {status}"));
    }
    None
}

fn parse_repo(item: &Json) -> Option<RemoteRepo> {
    let full_name = item.get("full_name")?.as_str()?.to_owned();
    let name = item.get("name")?.as_str()?.to_owned();
    let owner = item
        .get("owner")
        .and_then(|o| o.get("login"))
        .and_then(Json::as_str)
        .map(str::to_owned)
        .or_else(|| full_name.split_once('/').map(|(o, _)| o.to_owned()))?;
    let https_url = item.get("clone_url")?.as_str()?.to_owned();
    let ssh_url = item
        .get("ssh_url")
        .and_then(Json::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| https_url.clone());
    let html_url = item
        .get("html_url")
        .and_then(Json::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| https_url.trim_end_matches(".git").to_owned());
    let description = item
        .get("description")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned();
    let private = item.get("private").and_then(Json::as_bool) == Some(true);
    Some(RemoteRepo {
        full_name,
        owner,
        name,
        description,
        private,
        https_url,
        ssh_url,
        html_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_base_handles_github_and_enterprise() {
        assert_eq!(api_base("github.com"), "https://api.github.com");
        assert_eq!(api_base("https://GitHub.com/"), "https://api.github.com");
        assert_eq!(api_base("ghe.corp.com"), "https://ghe.corp.com/api/v3");
    }

    #[test]
    fn normalize_host_strips_scheme_user_query_and_rejects_invalid_chars() {
        assert_eq!(
            normalize_host("https://user@GitHub.com/path?q=1#frag"),
            "github.com"
        );
        assert_eq!(
            normalize_host("git.corp.local:8443/org"),
            "git.corp.local:8443"
        );
        assert_eq!(normalize_host("bad host.com"), "");
        assert_eq!(normalize_host("..bad.."), "");
        assert_eq!(normalize_host("-bad.com"), "");
        assert_eq!(normalize_host("host\ninjection"), "");
    }

    #[test]
    fn device_poll_slow_down_increments_and_clamps_interval() {
        // 省略 `interval` 时在当前间隔上持续 +5 递增并钳位在 60 秒以内。
        assert_eq!(
            parse_device_poll(200, br#"{"error":"slow_down"}"#, 5),
            DevicePoll::SlowDown(10)
        );
        assert_eq!(
            parse_device_poll(200, br#"{"error":"slow_down"}"#, 10),
            DevicePoll::SlowDown(15)
        );
        assert_eq!(
            parse_device_poll(200, br#"{"error":"slow_down"}"#, 58),
            DevicePoll::SlowDown(60)
        );
        // 服务端给定更大 `interval` 时采纳并受 60 秒上限钳位。
        assert_eq!(
            parse_device_poll(200, br#"{"error":"slow_down","interval":25}"#, 10),
            DevicePoll::SlowDown(25)
        );
        assert_eq!(
            parse_device_poll(200, br#"{"error":"slow_down","interval":999}"#, 10),
            DevicePoll::SlowDown(60)
        );
        assert_eq!(
            parse_device_poll(200, br#"{"access_token":"gho_ok"}"#, 10),
            DevicePoll::Authorized("gho_ok".to_owned())
        );
    }

    #[test]
    fn parse_repo_extracts_urls_and_flags() {
        let raw = r#"{
            "full_name": "acme/demo",
            "name": "demo",
            "owner": {"login": "acme"},
            "description": "hello",
            "private": true,
            "clone_url": "https://github.com/acme/demo.git",
            "ssh_url": "git@github.com:acme/demo.git",
            "html_url": "https://github.com/acme/demo"
        }"#;
        let json = Json::parse(raw).unwrap();
        let repo = parse_repo(&json).unwrap();
        assert_eq!(repo.full_name, "acme/demo");
        assert_eq!(repo.owner, "acme");
        assert!(repo.private);
        assert_eq!(repo.https_url, "https://github.com/acme/demo.git");
        assert_eq!(repo.ssh_url, "git@github.com:acme/demo.git");
    }
}
