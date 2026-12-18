//! 取回网络上的文件：运行系统的 `curl`，未安装时运行 `wget`，本程序不链接网络库。
//!
//! 应用内更新、更新日志和 Markdown 网络图片都经过这里，跟随系统的代理设置。

use std::io;
use std::process::{Command, Output, Stdio};

use inlay_i18n::t;

/// 构造运行 `program` 的命令。
#[cfg(unix)]
pub(crate) fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    Command::new(program)
}

/// 构造运行 `program` 的命令，不为它创建控制台窗口。
#[cfg(windows)]
pub(crate) fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    use std::os::windows::process::CommandExt;
    /// `CREATE_NO_WINDOW`：不为控制台程序创建窗口。
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// 运行 `curl` 的命令：跟随系统的代理，按代理的要求选认证方式；Windows 上查不到证书的吊销状态
/// 时不算失败，证书链、主机名和有效期仍然验证。
///
/// 地址按字面请求（`--globoff`）：`curl` 默认把地址中的 `[1-100]`、`{a,b}` 展开成多个请求，
/// 来自文档的地址可借此让一次下载发出任意数量的请求。
pub(crate) fn curl() -> Command {
    let mut curl = command("curl");
    curl.args(["--proxy-anyauth", "--globoff"]);
    #[cfg(windows)]
    if revoke_best_effort() {
        curl.arg("--ssl-revoke-best-effort");
    }
    inlay_tools::proxy::apply(&mut curl);
    curl
}

/// 运行 `wget` 的命令：跟随系统的代理。
pub(crate) fn wget() -> Command {
    let mut wget = command("wget");
    inlay_tools::proxy::apply(&mut wget);
    wget
}

/// 本机的 `curl` 是否认得 `--ssl-revoke-best-effort`（7.70 起才有），只试一次。
#[cfg(windows)]
fn revoke_best_effort() -> bool {
    static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KNOWN.get_or_init(|| {
        command("curl")
            .args(["--ssl-revoke-best-effort", "--version"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

/// 联网请求失败的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// 连不上代理服务器。
    Proxy,
    /// 代理服务器要求认证，或认证没有通过。
    ProxyAuth,
    /// 服务器的证书无法验证。
    Certificate,
    /// 超过了等待时间。
    Timeout,
    /// 连不上服务器。
    Network,
    /// 服务器返回了错误。
    Server,
    /// 取回的内容不对。
    Invalid,
    /// 其他原因：命令的错误输出，去掉了其中的用户名和密码。
    Other(String),
}

impl Failure {
    /// 按 `curl` 的退出码 `code` 和错误输出 `stderr` 归类；`proxied` 是请求是否经过代理。
    pub(crate) fn from_curl(code: Option<i32>, stderr: &str, proxied: bool) -> Failure {
        let proxy = stderr.to_ascii_lowercase().contains("proxy");
        match code {
            _ if stderr.contains("407") => Failure::ProxyAuth,
            Some(5 | 97) => Failure::Proxy,
            Some(7) if proxied => Failure::Proxy,
            Some(56) if proxied && proxy => Failure::Proxy,
            Some(6 | 7 | 52 | 55 | 56) => Failure::Network,
            Some(22) => Failure::Server,
            Some(28) => Failure::Timeout,
            Some(63) => Failure::Invalid,
            Some(35 | 51 | 58 | 60 | 77 | 83 | 90 | 91) => Failure::Certificate,
            _ => Failure::other(stderr, code),
        }
    }

    /// 按 `wget` 的退出码 `code` 归类。
    fn from_wget(code: Option<i32>, stderr: &str) -> Failure {
        match code {
            _ if stderr.contains("407") => Failure::ProxyAuth,
            Some(4) => Failure::Network,
            Some(5) => Failure::Certificate,
            Some(8) => Failure::Server,
            _ => Failure::other(stderr, code),
        }
    }

    /// 没有归类的失败：错误输出的第一行，没有输出时为退出码。
    fn other(stderr: &str, code: Option<i32>) -> Failure {
        let line = stderr.lines().map(str::trim).find(|line| !line.is_empty());
        let code = code.map_or_else(|| "?".to_owned(), |code| code.to_string());
        Failure::Other(line.map_or_else(|| format!("exit {code}"), redact))
    }

    /// 给用户看的原因。
    pub fn message(&self) -> String {
        match self {
            Failure::Proxy => t!("net-proxy").to_owned(),
            Failure::ProxyAuth => t!("net-proxy-auth").to_owned(),
            Failure::Certificate => t!("net-certificate").to_owned(),
            Failure::Timeout => t!("net-timeout").to_owned(),
            Failure::Network => t!("net-network").to_owned(),
            Failure::Server => t!("net-server").to_owned(),
            Failure::Invalid => t!("net-invalid").to_owned(),
            Failure::Other(message) => message.clone(),
        }
    }
}

/// 去掉 `text` 中网址里的用户名和密码（`scheme://用户:密码@主机` 中的 `用户:密码@`）。
pub(crate) fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(tail.len());
        rest = match tail[..end].rfind('@') {
            Some(user) => &tail[user + 1..],
            None => tail,
        };
    }
    out.push_str(rest);
    out
}

/// 构造 [`fetch`] 使用的 `curl` 命令，限定仅允许 HTTP/HTTPS 协议及重定向并设置跳转上限。
fn fetch_curl_command(url: &str, timeout: &str, limit: Option<&str>) -> Command {
    let bound = limit
        .into_iter()
        .flat_map(|limit| ["--max-filesize", limit]);
    let mut cmd = curl();
    cmd.args([
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--max-redirs",
        "10",
    ])
    .args(["--max-time", timeout])
    .args(bound)
    .arg("--")
    .arg(url)
    .stdin(Stdio::null());
    cmd
}

/// 构造 [`fetch`] 在未安装 `curl` 时回退使用的 `wget` 命令。
fn fetch_wget_command(url: &str, timeout: &str) -> Command {
    let mut cmd = wget();
    cmd.args([
        "--quiet",
        "--max-redirect=10",
        "--timeout",
        timeout,
        "--output-document",
        "-",
        "--",
    ])
    .arg(url)
    .stdin(Stdio::null());
    cmd
}

/// 取回 `url` 的内容，最长等待 `timeout` 秒：优先使用 `curl`，未安装时使用 `wget`。
///
/// `limit` 是内容长度的上限（字节）：服务器声明的长度超过它时 `curl` 不下载，取回的内容超过它
/// 时丢弃。
///
/// # Errors
///
/// 请求失败或超过上限时返回失败的原因。
pub(crate) fn fetch(url: &str, timeout: u64, limit: Option<u64>) -> Result<Vec<u8>, Failure> {
    let timeout = timeout.to_string();
    let within = limit.map(|limit| limit.to_string());
    let mut curl = fetch_curl_command(url, &timeout, within.as_deref());
    let proxied = inlay_tools::proxy::configured(&curl);
    let output = curl.output();
    let (output, wget) = match output {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            (fetch_wget_command(url, &timeout).output(), true)
        }
        output => (output, false),
    };
    let output = output.map_err(|e| Failure::Other(e.to_string()))?;
    if !output.status.success() {
        return Err(failure(&output, wget, proxied));
    }
    let fits = limit.is_none_or(|limit| output.stdout.len() as u64 <= limit);
    fits.then_some(output.stdout).ok_or(Failure::Invalid)
}

/// 一次 HTTP JSON / API 请求的参数，见 [`request`]。
pub(crate) struct HttpRequest<'a> {
    /// 请求方法（如 `GET`、`POST`）。
    pub method: &'a str,
    /// 请求地址（仅允许 `http://` 或 `https://`）。
    pub url: &'a str,
    /// 请求头列表（通过临时配置文件传给 `curl`，不出现在进程命令行中）。
    pub headers: &'a [(&'a str, &'a str)],
    /// 可选请求体（经标准输入传给 `curl`）。
    pub body: Option<&'a [u8]>,
    /// 超时秒数。
    pub timeout_secs: u64,
    /// 响应体大小上限（字节）。
    pub limit_bytes: u64,
}

/// [`request`] 的响应。
#[derive(Debug, Clone)]
pub(crate) struct HttpResponse {
    /// HTTP 状态码（如 `200`、`201`、`401`、`422`）。
    pub status: u16,
    /// 响应正文。
    pub body: Vec<u8>,
}

/// 将一条 HTTP 请求头格式化为 `curl --config` 行，过滤回车、换行与 NUL 并转义反斜杠和双引号。
fn format_curl_header(name: &str, value: &str) -> String {
    let safe_name = name.replace(['\r', '\n', '\0'], "");
    let safe_val = value.replace(['\r', '\n', '\0'], "");
    let escaped = format!("{safe_name}: {safe_val}")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(r#"header = "{escaped}""#)
}

/// 解析 `curl --write-out "\n%{http_code}"` 的标准输出并校验正文长度上限。
fn parse_http_response(stdout: &[u8], limit_bytes: u64) -> Result<HttpResponse, Failure> {
    let split = stdout
        .iter()
        .rposition(|&b| b == b'\n')
        .ok_or(Failure::Invalid)?;
    let status: u16 = std::str::from_utf8(&stdout[split + 1..])
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .ok_or(Failure::Invalid)?;
    let body = stdout[..split].to_vec();
    if body.len() as u64 > limit_bytes {
        return Err(Failure::Invalid);
    }
    Ok(HttpResponse { status, body })
}

/// 构造 [`request`] 使用的 `curl` 命令：HTTPS 源地址禁止重定向降级为 HTTP；带请求体的请求
/// （如 POST）不启用 `--location`，避免重定向丢弃标准输入正文或改变方法语义。
fn request_curl_command(req: &HttpRequest<'_>, cfg_path: &std::path::Path) -> Command {
    let timeout = req.timeout_secs.to_string();
    let limit = req.limit_bytes.to_string();
    let mut cmd = curl();
    cmd.args(["--silent", "--show-error", "--proto", "=http,https"]);
    if req.body.is_none() {
        let proto_redir = if req.url.starts_with("https://") {
            "=https"
        } else {
            "=http,https"
        };
        cmd.args([
            "--location",
            "--proto-redir",
            proto_redir,
            "--max-redirs",
            "5",
        ]);
    }
    cmd.args([
        "--request",
        req.method,
        "--max-time",
        &timeout,
        "--max-filesize",
        &limit,
        "--write-out",
        "\n%{http_code}",
        "--config",
    ])
    .arg(cfg_path);
    if req.body.is_some() {
        cmd.args(["--data-binary", "@-"]).stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.arg("--")
        .arg(req.url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// 向 `req.url` 发送 HTTP(S) 请求并返回状态码与响应正文。
///
/// 请求头（包含可能的 `Authorization` 令牌）写入仅当前用户可读的临时文件后经 `--config` 传给
/// `curl`，不会出现在进程参数列表；请求体经标准输入并发写入，同时对响应实施流式大小上限控制。
/// 不设 `--fail`，由调用方按 [`HttpResponse::status`] 解析平台返回的 JSON 错误。
///
/// # Errors
///
/// `curl` 未安装、网络/代理/证书故障、超时或响应超限/解析失败时返回 [`Failure`]。
#[allow(
    clippy::disallowed_methods,
    reason = "只访问本机：向本机 curl 传递临时配置与读写管道"
)]
pub(crate) fn request(req: &HttpRequest<'_>) -> Result<HttpResponse, Failure> {
    use std::io::{Read, Write};

    if !req.url.starts_with("https://") && !req.url.starts_with("http://") {
        return Err(Failure::Invalid);
    }
    let mut cfg = tempfile::NamedTempFile::new().map_err(|e| Failure::Other(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(cfg.path(), std::fs::Permissions::from_mode(0o600));
    }
    for &(name, value) in req.headers {
        writeln!(cfg, "{}", format_curl_header(name, value))
            .map_err(|e| Failure::Other(e.to_string()))?;
    }
    cfg.flush().map_err(|e| Failure::Other(e.to_string()))?;

    let mut cmd = request_curl_command(req, cfg.path());
    let proxied = inlay_tools::proxy::configured(&cmd);
    let mut child = cmd.spawn().map_err(|e| Failure::Other(e.to_string()))?;

    let stdin = child.stdin.take();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    // 预留 32 字节容纳末尾 `\n%{http_code}`，流式读满上限即终止子进程。
    let max_stdout = req.limit_bytes.saturating_add(32);
    let max_stderr: u64 = 64 << 10;

    let (stdout_res, stderr_res) = std::thread::scope(|scope| {
        let writer = req.body.zip(stdin).map(|(body, mut pipe)| {
            scope.spawn(move || {
                let _ = pipe.write_all(body);
            })
        });
        let err_reader = stderr_pipe.map(|pipe| {
            scope.spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.take(max_stderr).read_to_end(&mut buf);
                buf
            })
        });
        let mut stdout = Vec::new();
        let mut overflow = false;
        if let Some(pipe) = stdout_pipe {
            let _ = pipe
                .take(max_stdout.saturating_add(1))
                .read_to_end(&mut stdout);
            if stdout.len() as u64 > max_stdout {
                overflow = true;
            }
        }
        if overflow {
            let _ = child.kill();
        }
        if let Some(handle) = writer {
            let _ = handle.join();
        }
        let stderr = err_reader.and_then(|h| h.join().ok()).unwrap_or_default();
        ((stdout, overflow), stderr)
    });

    let status = child.wait().map_err(|e| Failure::Other(e.to_string()))?;
    let (stdout, overflow) = stdout_res;
    if overflow {
        return Err(Failure::Invalid);
    }
    let output = Output {
        status,
        stdout,
        stderr: stderr_res,
    };
    if !output.status.success() {
        return Err(failure(&output, false, proxied));
    }
    parse_http_response(&output.stdout, req.limit_bytes)
}

/// 下载命令（`wget` 为真时是 `wget`，否则是 `curl`）失败的原因；`proxied` 见
/// [`Failure::from_curl`]。
pub(crate) fn failure(output: &Output, wget: bool, proxied: bool) -> Failure {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let code = output.status.code();
    if wget {
        Failure::from_wget(code, &stderr)
    } else {
        Failure::from_curl(code, &stderr, proxied)
    }
}

#[cfg(test)]
mod tests;
