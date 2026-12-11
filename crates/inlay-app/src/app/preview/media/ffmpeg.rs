//! 本机与按需内置的 `FFmpeg` 查找、安装、转码回退与首帧提取。
//!
//! 系统原生媒体后端（`AVFoundation`、WinRT、GStreamer）无法解码某些容器或编码（如 `FMP4`
//! 编码的 `.avi`、部分 `.mkv`/`.webm`）时，优先复用用户环境 `PATH` 或应用附带的 `ffmpeg`
//! 自动转码后播放；若机器未安装 `ffmpeg`，允许用户一键下载固定版本并核对 SHA-256 后落盘使用。
//!
//! 本模块启动的 `curl` 与 `ffmpeg` 子进程统一登记在活跃进程表中，应用退出时在 Unix 按进程组、
//! 在 Windows 直接终止子进程并清理未完成的临时文件，避免遗留孤儿进程。

#![allow(
    clippy::disallowed_methods,
    reason = "只操作本机 FFmpeg 可执行文件与本地缓存/临时转码文件"
)]

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use inlay_editor::shell::Shell;
use inlay_i18n::t;
use inlay_preview::image::Pixels;
use inlay_preview::media::{MAX_FRAME_SIDE, MediaInfo, MediaKind};
use sha2::{Digest as _, Sha256};
use tempfile::TempPath;

const TRANSCODE_TIMEOUT: Duration = Duration::from_secs(300);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_FIRST_FRAME_BYTES: u64 = 32 << 20;
const MAX_STDERR_BYTES: u64 = 64 << 10;
const MAX_INSTALL_BYTES: &str = "268435456";
const POLL_STEP: Duration = Duration::from_millis(40);
const RELEASE_TAG: &str = "b6.1.1";
const MIRROR_BASE: &str = "https://dl.amazingboom.app/shared/tools/ffmpeg";

static PART_SEQ: AtomicU64 = AtomicU64::new(0);
static ACTIVE_CHILDREN: OnceLock<ActiveChildren> = OnceLock::new();

#[cfg(windows)]
const EXE_EXT: &str = ".exe";
#[cfg(not(windows))]
const EXE_EXT: &str = "";

#[cfg(windows)]
const EXE_NAME: &str = "ffmpeg.exe";
#[cfg(not(windows))]
const EXE_NAME: &str = "ffmpeg";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ReleaseAsset {
    name: &'static str,
    sha256: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DownloadSpec {
    urls: Vec<String>,
    expected_sha256: Option<String>,
    https_only: bool,
}

/// 固定版本的预编译静态 `ffmpeg` 发布资产与 SHA-256 摘要（`eugeneware/ffmpeg-static`）。
fn pinned_asset(os: &str, arch: &str) -> Option<ReleaseAsset> {
    match (os, arch) {
        ("macos", "aarch64") => Some(ReleaseAsset {
            name: "ffmpeg-darwin-arm64",
            sha256: "a90e3db6a3fd35f6074b013f948b1aa45b31c6375489d39e572bea3f18336584",
        }),
        ("macos", "x86_64") => Some(ReleaseAsset {
            name: "ffmpeg-darwin-x64",
            sha256: "ebdddc936f61e14049a2d4b549a412b8a40deeff6540e58a9f2a2da9e6b18894",
        }),
        ("linux", "aarch64") => Some(ReleaseAsset {
            name: "ffmpeg-linux-arm64",
            sha256: "6bb182d0d75d23028db82e9e4f723ca69b853d055698486e6984ddb2c06fb8ce",
        }),
        ("linux", "x86_64") => Some(ReleaseAsset {
            name: "ffmpeg-linux-x64",
            sha256: "e7e7fb30477f717e6f55f9180a70386c62677ef8a4d4d1a5d948f4098aa3eb99",
        }),
        ("windows", "x86_64") => Some(ReleaseAsset {
            name: "ffmpeg-win32-x64",
            sha256: "04e1307997530f9cf2fe35cba2ca7e8875ca91da02f89d6c7243df819c94ad00",
        }),
        _ => None,
    }
}

fn is_valid_sha256(hex: &str) -> bool {
    hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn download_spec() -> Result<Option<DownloadSpec>, String> {
    if let Ok(custom) = std::env::var("INLAY_FFMPEG_URL") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let expected_sha256 = match std::env::var("INLAY_FFMPEG_SHA256") {
                Ok(raw) => {
                    let normalized = raw.trim().to_ascii_lowercase();
                    if normalized.is_empty() {
                        None
                    } else if is_valid_sha256(&normalized) {
                        Some(normalized)
                    } else {
                        return Err(crate::web::Failure::Invalid.message());
                    }
                }
                Err(std::env::VarError::NotPresent) => None,
                Err(std::env::VarError::NotUnicode(_)) => {
                    return Err(crate::web::Failure::Invalid.message());
                }
            };
            return Ok(Some(DownloadSpec {
                urls: vec![trimmed.to_owned()],
                expected_sha256,
                https_only: false,
            }));
        }
    }
    Ok(
        pinned_asset(std::env::consts::OS, std::env::consts::ARCH).map(|asset| {
            let mut urls = Vec::new();
            let mut push = |url: String| {
                if !urls.contains(&url) {
                    urls.push(url);
                }
            };
            if let Some(mirrors) = option_env!("INLAY_FFMPEG_MIRRORS") {
                for base in mirrors.split_whitespace() {
                    let base = base.trim_end_matches('/');
                    if !base.is_empty() {
                        push(format!("{base}/{RELEASE_TAG}/{}", asset.name));
                    }
                }
            } else {
                push(format!("{MIRROR_BASE}/{RELEASE_TAG}/{}", asset.name));
            }
            push(format!(
                "https://github.com/eugeneware/ffmpeg-static/releases/download/{RELEASE_TAG}/{}",
                asset.name
            ));
            DownloadSpec {
                urls,
                expected_sha256: Some(asset.sha256.to_owned()),
                https_only: true,
            }
        }),
    )
}

#[derive(Default)]
struct ActiveState {
    exiting: bool,
    next_token: u64,
    entries: HashMap<u64, ActiveEntry>,
}

struct ActiveEntry {
    pid: u32,
    temp_path: Option<PathBuf>,
}

/// 活跃子进程登记表：用于在应用退出时立即终止本模块启动的 `ffmpeg`/`curl` 子进程并清理临时文件。
///
/// 子进程的回收（`try_wait`）与退出发信号都在同一互斥锁下串行化，防止进程被回收并复用 PID 后
/// 再收到迟到的终止信号。
#[derive(Default)]
struct ActiveChildren {
    state: Mutex<ActiveState>,
}

impl ActiveChildren {
    fn lock(&self) -> std::sync::MutexGuard<'_, ActiveState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_exiting(&self) -> bool {
        self.lock().exiting
    }

    fn register(&self, pid: u32, temp_path: Option<PathBuf>) -> Option<u64> {
        let mut state = self.lock();
        if state.exiting {
            return None;
        }
        state.next_token = state.next_token.wrapping_add(1);
        let token = state.next_token;
        state.entries.insert(token, ActiveEntry { pid, temp_path });
        Some(token)
    }

    /// 标记进入退出状态，持锁终止全部仍在运行的子进程，释放锁后再等待句柄释放并清理临时文件。
    fn shutdown(&self) {
        let mut temp_paths = Vec::new();
        #[cfg(windows)]
        let mut handles = Vec::new();
        {
            let mut state = self.lock();
            state.exiting = true;
            for (_, entry) in state.entries.drain() {
                #[cfg(unix)]
                kill_process_tree(entry.pid);
                #[cfg(windows)]
                if let Some(handle) = terminate_process_for_shutdown(entry.pid) {
                    handles.push(handle);
                }
                if let Some(path) = entry.temp_path {
                    temp_paths.push(path);
                }
            }
        }
        #[cfg(windows)]
        wait_and_close_handles(handles);
        for path in temp_paths {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn global_active() -> &'static ActiveChildren {
    ACTIVE_CHILDREN.get_or_init(ActiveChildren::default)
}

/// 应用退出前调用：标记进入退出态，终止全部活跃子进程并阻止退出途中新启动 `ffmpeg`/`curl`。
pub(crate) fn shutdown_all() {
    global_active().shutdown();
}

/// 终止进程 `pid` 及其进程组。
#[cfg(unix)]
#[allow(unsafe_code)]
fn kill_process_tree(pid: u32) {
    let Ok(pgid) = libc::pid_t::try_from(pid) else {
        return;
    };
    if pgid <= 0 {
        return;
    }
    // SAFETY: `libc::kill` 只接受整数参数，不涉及指针或内存访问；`pgid > 0` 确保 `-pgid` 只发给
    // 子进程经 `process_group(0)` 创建的进程组，不会误发给当前进程组（0）或全部进程（-1）。
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
}

/// 终止进程 `pid`。
#[cfg(windows)]
#[allow(unsafe_code)]
fn kill_process_tree(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};

    // SAFETY: `OpenProcess` 返回空句柄或需由 `CloseHandle` 释放的有效内核句柄；
    // `TerminateProcess` 仅在句柄非空时调用，并在返回前无条件关闭句柄。
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !handle.is_null() {
            let _ = TerminateProcess(handle, 1);
            let _ = CloseHandle(handle);
        }
    }
}

/// 退出阶段终止进程 `pid` 并返回带同步权限的句柄，供释放锁后短等句柄关闭再删除临时文件。
#[cfg(windows)]
#[allow(unsafe_code)]
fn terminate_process_for_shutdown(pid: u32) -> Option<windows_sys::Win32::Foundation::HANDLE> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
    };

    // SAFETY: `OpenProcess` 返回空句柄或需由调用方经 `wait_and_close_handles` 释放的有效句柄。
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return None;
        }
        let _ = TerminateProcess(handle, 1);
        Some(handle)
    }
}

/// 短等已终止进程退出并关闭句柄，避免 Windows 上立即删除临时文件时遇到句柄占用失败。
#[cfg(windows)]
#[allow(unsafe_code)]
fn wait_and_close_handles(handles: Vec<windows_sys::Win32::Foundation::HANDLE>) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::WaitForSingleObject;

    // SAFETY: 每个句柄均由 `terminate_process_for_shutdown` 刚打开且尚未关闭。
    for handle in handles {
        unsafe {
            let _ = WaitForSingleObject(handle, 500);
            let _ = CloseHandle(handle);
        }
    }
}

/// 受登记表管理的子进程守卫：回收与终止均与 [`ActiveChildren::shutdown`] 互斥串行，避免 PID 复用误杀。
struct TrackedChild<'a> {
    registry: &'a ActiveChildren,
    token: Option<u64>,
    pid: u32,
    child: Child,
}

impl<'a> TrackedChild<'a> {
    fn spawn_in(
        registry: &'a ActiveChildren,
        cmd: &mut Command,
        temp_path: Option<PathBuf>,
    ) -> Result<Self, SpawnError> {
        if registry.is_exiting() {
            return Err(SpawnError::Exiting);
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(cmd, 0);
        let mut child = cmd.spawn().map_err(SpawnError::Io)?;
        let pid = child.id();
        let Some(token) = registry.register(pid, temp_path.clone()) else {
            kill_process_tree(pid);
            let _ = child.wait();
            if let Some(path) = temp_path {
                let _ = std::fs::remove_file(path);
            }
            return Err(SpawnError::Exiting);
        };
        Ok(Self {
            registry,
            token: Some(token),
            pid,
            child,
        })
    }

    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        let mut state = self.registry.lock();
        let status = self.child.try_wait()?;
        if status.is_some()
            && let Some(token) = self.token.take()
        {
            state.entries.remove(&token);
        }
        Ok(status)
    }

    fn kill_and_wait(&mut self) {
        {
            let mut state = self.registry.lock();
            if let Some(token) = self.token.take() {
                state.entries.remove(&token);
            }
            kill_process_tree(self.pid);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    #[cfg(test)]
    fn wait_reaped(&mut self) -> std::io::Result<ExitStatus> {
        {
            let mut state = self.registry.lock();
            if let Some(token) = self.token.take() {
                state.entries.remove(&token);
            }
        }
        self.child.wait()
    }
}

impl Drop for TrackedChild<'_> {
    fn drop(&mut self) {
        if self.token.is_some() {
            self.kill_and_wait();
        }
    }
}

#[derive(Debug)]
enum SpawnError {
    Exiting,
    Io(std::io::Error),
}

impl SpawnError {
    fn into_message(self) -> String {
        match self {
            Self::Exiting => t!("preview-media-cancel").to_owned(),
            Self::Io(e) => e.to_string(),
        }
    }
}

enum RunError {
    Abort(String),
    Retryable(String),
}

struct TempGuard(Option<PathBuf>);

impl TempGuard {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// 读取文件开头至多 `limit` 字节为文本（避免畸形输入撑爆内存）。
fn read_capped_prefix(file: &mut std::fs::File, limit: u64) -> String {
    let mut buf = Vec::new();
    let _ = file.seek(SeekFrom::Start(0));
    let _ = file.take(limit).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// 读取文件末尾至多 `limit` 字节为文本（用于提取最后的错误行）。
fn read_capped_tail(file: &mut std::fs::File, limit: u64) -> String {
    let len = file.metadata().map_or(0, |m| m.len());
    let start = len.saturating_sub(limit);
    let mut buf = Vec::new();
    let _ = file.seek(SeekFrom::Start(start));
    let _ = file.take(limit).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// 以 64 KiB 分块计算文件 `path` 的 SHA-256（小写十六进制），中途响应 `cancel`。
fn sha256_file(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 << 10];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(t!("preview-media-cancel").to_owned());
        }
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// Inlay 私有缓存目录下存放内置 `ffmpeg` 的路径。
pub(crate) fn managed_path() -> Option<PathBuf> {
    inlay_config::files::cache_dir().map(|dir| dir.join("tools").join("ffmpeg").join(EXE_NAME))
}

/// 当前系统架构对应的预编译静态 `ffmpeg` 下载地址；未知或暂无预编译包的平台/架构返回 `None`。
///
/// 仅判断来源是否存在，不吞掉 `INLAY_FFMPEG_SHA256` 的配置错误（真正安装时报告错误）。
pub(crate) fn download_url() -> Option<String> {
    if let Ok(custom) = std::env::var("INLAY_FFMPEG_URL") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    download_spec()
        .ok()
        .flatten()
        .and_then(|spec| spec.urls.into_iter().next())
}

/// 按「环境变量 `INLAY_FFMPEG` -> 用户环境 `PATH` -> 应用安装包附带位置 -> 私有缓存」顺序查找
/// 可用的 `ffmpeg` 可执行文件。
pub(crate) fn find(shell: &Shell) -> Option<PathBuf> {
    if let Some(env_path) = std::env::var_os("INLAY_FFMPEG").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(env_path);
        if is_executable_file(&p) {
            return Some(p);
        }
    }
    if let Some(in_path) = shell.find("ffmpeg").filter(|p| is_executable_file(p)) {
        return Some(in_path);
    }
    for dir in bundled_dirs() {
        let candidate = dir.join(EXE_NAME);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    managed_path().filter(|p| is_executable_file(p))
}

/// 同 [`find`]，当调用方没有传入已捕获的 [`Shell`] 时回退到默认 shell 环境解析（含 Homebrew 等常见路径）。
pub(crate) fn find_any(shell: Option<&Shell>) -> Option<PathBuf> {
    if let Some(shell) = shell {
        return find(shell);
    }
    find(&Shell::default())
}

fn bundled_dirs() -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    let Some(beside) = exe.parent() else {
        return Vec::new();
    };
    let mut dirs = vec![beside.to_path_buf()];
    if let Some(prefix) = beside.parent() {
        if cfg!(target_os = "macos") {
            dirs.push(prefix.join("Resources"));
        } else if cfg!(unix) {
            dirs.push(prefix.join("lib/inlay"));
        }
    }
    dirs
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// 构造下载内置 `ffmpeg` 的 `curl` 命令，收紧协议、重定向协议、跳转次数与体积上限。
fn install_curl_command(
    url: &str,
    https_only: bool,
    tmp_path: &Path,
    stderr_stdio: Stdio,
) -> Command {
    let proto = if https_only { "=https" } else { "=http,https" };
    let mut cmd = crate::web::curl();
    cmd.args([
        "-fsSL",
        "--proto",
        proto,
        "--proto-redir",
        proto,
        "--max-redirs",
        "5",
        "--max-filesize",
        MAX_INSTALL_BYTES,
        "--connect-timeout",
        "20",
        "--max-time",
        "600",
        "-o",
    ])
    .arg(tmp_path)
    .arg("--")
    .arg(url)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(stderr_stdio);
    cmd
}

/// 下载内置静态 `ffmpeg` 到 Inlay 私有缓存目录，按候选源顺序回退并核对 SHA-256 与可执行性后再原子落盘。
///
/// # Errors
///
/// 平台无下载包、全部来源下载失败、用户取消、SHA-256 校验失败或可执行探测失败时返回原因。
pub(crate) fn install(cancel: &AtomicBool, on_progress: impl Fn(u64)) -> Result<PathBuf, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(t!("preview-media-cancel").to_owned());
    }
    let spec =
        download_spec()?.ok_or_else(|| t!("preview-media-ffmpeg-unsupported-arch").to_owned())?;
    let dest = managed_path()
        .ok_or_else(|| t!("preview-media-open-failed", error = "no cache dir").to_owned())?;
    let Some(dir) = dest.parent() else {
        return Err(t!("preview-media-open-failed", error = "invalid cache path").to_owned());
    };
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;

    let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!(
        ".ffmpeg-part-{}-{seq}{EXE_EXT}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&tmp_path);
    let mut guard = TempGuard(Some(tmp_path.clone()));

    let mut first_err = None;
    let mut installed = false;
    for url in &spec.urls {
        if cancel.load(Ordering::Relaxed) {
            return Err(t!("preview-media-cancel").to_owned());
        }
        let _ = std::fs::remove_file(&tmp_path);
        match install_from_url(url, &spec, &tmp_path, cancel, &on_progress) {
            Ok(()) => {
                installed = true;
                break;
            }
            Err(RunError::Abort(msg)) => return Err(msg),
            Err(RunError::Retryable(msg)) => {
                first_err.get_or_insert(msg);
            }
        }
    }
    if !installed {
        return Err(first_err.unwrap_or_else(|| crate::web::Failure::Invalid.message()));
    }

    #[cfg(windows)]
    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&tmp_path, &dest).map_err(|e| e.to_string())?;
    guard.disarm();
    Ok(dest)
}

fn install_from_url(
    url: &str,
    spec: &DownloadSpec,
    tmp_path: &Path,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(u64),
) -> Result<(), RunError> {
    let mut stderr_file = tempfile::tempfile().map_err(|e| RunError::Retryable(e.to_string()))?;
    let stderr_stdio = Stdio::from(
        stderr_file
            .try_clone()
            .map_err(|e| RunError::Retryable(e.to_string()))?,
    );

    let mut cmd = install_curl_command(url, spec.https_only, tmp_path, stderr_stdio);
    let proxied = inlay_editor::proxy::configured(&cmd);
    let mut child = TrackedChild::spawn_in(global_active(), &mut cmd, Some(tmp_path.to_path_buf()))
        .map_err(|err| match err {
            SpawnError::Exiting => RunError::Abort(err.into_message()),
            SpawnError::Io(_) => RunError::Retryable(err.into_message()),
        })?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            child.kill_and_wait();
            return Err(RunError::Abort(t!("preview-media-cancel").to_owned()));
        }
        if started.elapsed() >= INSTALL_TIMEOUT {
            child.kill_and_wait();
            return Err(RunError::Retryable(crate::web::Failure::Timeout.message()));
        }
        match child
            .try_wait()
            .map_err(|e| RunError::Retryable(e.to_string()))?
        {
            Some(status) => {
                if !status.success() {
                    let stderr = read_capped_prefix(&mut stderr_file, MAX_STDERR_BYTES);
                    let failure = crate::web::Failure::from_curl(status.code(), &stderr, proxied);
                    return Err(RunError::Retryable(failure.message()));
                }
                break;
            }
            None => {
                let bytes = std::fs::metadata(tmp_path).map_or(0, |m| m.len());
                if bytes > 0 {
                    on_progress(bytes);
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        }
    }

    if let Some(expected) = &spec.expected_sha256 {
        let actual = sha256_file(tmp_path, cancel).map_err(|err| {
            if cancel.load(Ordering::Relaxed) {
                RunError::Abort(err)
            } else {
                RunError::Retryable(err)
            }
        })?;
        if actual != *expected {
            return Err(RunError::Retryable(crate::web::Failure::Invalid.message()));
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut perms = std::fs::metadata(tmp_path)
            .map_err(|e| RunError::Retryable(e.to_string()))?
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(tmp_path, perms)
            .map_err(|e| RunError::Retryable(e.to_string()))?;
    }

    verify_executable(tmp_path, cancel).map_err(|err| {
        if cancel.load(Ordering::Relaxed) {
            RunError::Abort(err)
        } else {
            RunError::Retryable(err)
        }
    })
}

/// 带超时与取消保护地探测 `path -version`，避免损坏的可执行文件无限期阻塞安装。
fn verify_executable(path: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let mut cmd = crate::web::command(path);
    cmd.arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = TrackedChild::spawn_in(global_active(), &mut cmd, Some(path.to_path_buf()))
        .map_err(SpawnError::into_message)?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            child.kill_and_wait();
            return Err(t!("preview-media-cancel").to_owned());
        }
        if started.elapsed() >= PROBE_TIMEOUT {
            child.kill_and_wait();
            return Err(crate::web::Failure::Invalid.message());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if status.success() {
                return Ok(());
            }
            return Err(crate::web::Failure::Invalid.message());
        }
        std::thread::sleep(POLL_STEP);
    }
}

/// 使用 `ffmpeg` 将原生后端无法解码的音视频转码为系统普遍兼容的 `.mp4` / `.m4a` 临时文件。
///
/// # Errors
///
/// 取消、超时、目标进程失败或所有编码器均不可用时返回原因。
pub(crate) fn transcode(
    ffmpeg: &Path,
    src: &Path,
    kind: MediaKind,
    cancel: &AtomicBool,
) -> Result<TempPath, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(t!("preview-media-cancel").to_owned());
    }

    let deadline = Instant::now() + TRANSCODE_TIMEOUT;
    let suffix = match kind {
        MediaKind::Video => ".mp4",
        MediaKind::Audio => ".m4a",
    };
    let temp = tempfile::Builder::new()
        .prefix("inlay-transcode-")
        .suffix(suffix)
        .tempfile()
        .map_err(|e| e.to_string())?;
    let temp_path = temp.into_temp_path();

    if kind == MediaKind::Audio {
        run_ffmpeg_to(
            ffmpeg,
            src,
            &temp_path,
            &[
                "-vn",
                "-sn",
                "-dn",
                "-map",
                "0:a:0?",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-movflags",
                "+faststart",
            ],
            deadline,
            cancel,
        )
        .map_err(|err| match err {
            RunError::Abort(msg) | RunError::Retryable(msg) => msg,
        })?;
        return Ok(temp_path);
    }

    let encoders: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[
            ("h264_videotoolbox", &["-q:v", "65"]),
            ("libx264", &["-preset", "ultrafast", "-crf", "22"]),
            ("libopenh264", &[]),
        ]
    } else if cfg!(windows) {
        &[
            ("h264_mf", &[]),
            ("libx264", &["-preset", "ultrafast", "-crf", "22"]),
            ("libopenh264", &[]),
        ]
    } else {
        &[
            ("libx264", &["-preset", "ultrafast", "-crf", "22"]),
            ("libopenh264", &[]),
        ]
    };

    let mut last_err = None;
    for &(enc, enc_args) in encoders {
        if cancel.load(Ordering::Relaxed) {
            return Err(t!("preview-media-cancel").to_owned());
        }
        let mut extra = vec![
            "-map",
            "0:V:0?",
            "-map",
            "0:a:0?",
            "-sn",
            "-dn",
            "-vf",
            "scale=trunc(iw/2)*2:trunc(ih/2)*2",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            enc,
        ];
        extra.extend_from_slice(enc_args);
        extra.extend_from_slice(&["-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart"]);
        match run_ffmpeg_to(ffmpeg, src, &temp_path, &extra, deadline, cancel) {
            Ok(()) => return Ok(temp_path),
            Err(RunError::Abort(err)) => return Err(err),
            Err(RunError::Retryable(err)) => last_err = Some(err),
        }
    }

    Err(last_err.unwrap_or_else(|| t!("preview-media-unsupported").to_owned()))
}

fn run_ffmpeg_to(
    ffmpeg: &Path,
    src: &Path,
    dst: &Path,
    extra_args: &[&str],
    deadline: Instant,
    cancel: &AtomicBool,
) -> Result<(), RunError> {
    if Instant::now() >= deadline {
        return Err(RunError::Abort(
            t!("preview-media-transcode-failed", error = "timed out").to_owned(),
        ));
    }
    let mut stderr_file = tempfile::tempfile().map_err(|e| RunError::Abort(e.to_string()))?;
    let stderr_stdio = Stdio::from(
        stderr_file
            .try_clone()
            .map_err(|e| RunError::Abort(e.to_string()))?,
    );

    let mut cmd = crate::web::command(ffmpeg);
    cmd.args(["-y", "-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(src)
        .args(extra_args)
        .arg(dst)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr_stdio);

    let mut child = TrackedChild::spawn_in(global_active(), &mut cmd, Some(dst.to_path_buf()))
        .map_err(|e| RunError::Abort(e.into_message()))?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            child.kill_and_wait();
            return Err(RunError::Abort(t!("preview-media-cancel").to_owned()));
        }
        if Instant::now() >= deadline {
            child.kill_and_wait();
            return Err(RunError::Abort(
                t!("preview-media-transcode-failed", error = "timed out").to_owned(),
            ));
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|e| RunError::Abort(e.to_string()))?
        {
            if !status.success() {
                let stderr = read_capped_tail(&mut stderr_file, MAX_STDERR_BYTES);
                let line = stderr
                    .lines()
                    .map(str::trim)
                    .rfind(|l| !l.is_empty())
                    .unwrap_or("ffmpeg exited with error");
                return Err(RunError::Retryable(
                    t!("preview-media-transcode-failed", error = line).to_owned(),
                ));
            }
            let size = std::fs::metadata(dst).map_or(0, |m| m.len());
            if size == 0 {
                return Err(RunError::Retryable(
                    t!("preview-media-transcode-failed", error = "empty output").to_owned(),
                ));
            }
            return Ok(());
        }
        std::thread::sleep(POLL_STEP);
    }
}

/// 当原生引擎不支持时，使用 `ffmpeg` 抓取视频首帧、原始分辨率与时长（排除内嵌封面流，带超时、
/// 输出上限与取消保护）。
///
/// # Errors
///
/// 取消、超时、输出超限、`ffmpeg` 执行失败或输出无法解码为位图时返回原因。
pub(crate) fn first_frame(
    ffmpeg: &Path,
    src: &Path,
    max_width: u32,
    max_height: u32,
    cancel: &AtomicBool,
) -> Result<(MediaInfo, Option<Pixels>), String> {
    first_frame_with_timeout(
        global_active(),
        ffmpeg,
        src,
        max_width,
        max_height,
        FIRST_FRAME_TIMEOUT,
        cancel,
    )
}

fn first_frame_with_timeout(
    registry: &ActiveChildren,
    ffmpeg: &Path,
    src: &Path,
    max_width: u32,
    max_height: u32,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<(MediaInfo, Option<Pixels>), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(t!("preview-media-cancel").to_owned());
    }
    let w = max_width.clamp(1, MAX_FRAME_SIDE);
    let h = max_height.clamp(1, MAX_FRAME_SIDE);
    let vf = format!("scale=min(iw\\,{w}):min(ih\\,{h}):force_original_aspect_ratio=decrease");

    let mut stdout_file = tempfile::tempfile().map_err(|e| e.to_string())?;
    let stdout_stdio = Stdio::from(stdout_file.try_clone().map_err(|e| e.to_string())?);
    let mut stderr_file = tempfile::tempfile().map_err(|e| e.to_string())?;
    let stderr_stdio = Stdio::from(stderr_file.try_clone().map_err(|e| e.to_string())?);

    let mut cmd = crate::web::command(ffmpeg);
    // `-map 0:V:0`（大写 V）只选取真正的视频轨，排除音频文件中附带的专辑封面（attached pic）。
    cmd.args(["-nostdin", "-hide_banner", "-ss", "0", "-i"])
        .arg(src)
        .args([
            "-map",
            "0:V:0",
            "-frames:v",
            "1",
            "-vf",
            &vf,
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(stdout_stdio)
        .stderr(stderr_stdio);

    let mut child =
        TrackedChild::spawn_in(registry, &mut cmd, None).map_err(SpawnError::into_message)?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            child.kill_and_wait();
            return Err(t!("preview-media-cancel").to_owned());
        }
        if started.elapsed() >= timeout {
            child.kill_and_wait();
            return Err(crate::web::Failure::Timeout.message());
        }
        if stdout_file.metadata().map_or(0, |m| m.len()) > MAX_FIRST_FRAME_BYTES {
            child.kill_and_wait();
            return Err(t!("preview-media-unsupported").to_owned());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if !status.success() {
                return Err(t!("preview-media-unsupported").to_owned());
            }
            break;
        }
        std::thread::sleep(POLL_STEP);
    }

    let mut stdout = Vec::new();
    stdout_file
        .seek(SeekFrom::Start(0))
        .map_err(|e| e.to_string())?;
    (&mut stdout_file)
        .take(MAX_FIRST_FRAME_BYTES + 1)
        .read_to_end(&mut stdout)
        .map_err(|e| e.to_string())?;
    if stdout.is_empty() || stdout.len() as u64 > MAX_FIRST_FRAME_BYTES {
        return Err(t!("preview-media-unsupported").to_owned());
    }

    let px = inlay_preview::image::decode_bytes(&stdout)?;
    let stderr = read_capped_prefix(&mut stderr_file, MAX_STDERR_BYTES);
    let duration_secs = parse_duration(&stderr).unwrap_or(0.0);
    let (width, height) = parse_video_dimensions(&stderr).unwrap_or((px.width, px.height));
    let info = MediaInfo {
        kind: MediaKind::Video,
        duration_secs,
        width,
        height,
        has_video: true,
        has_audio: stderr.contains("Audio:"),
    };
    Ok((info, Some(px)))
}

fn parse_duration(stderr: &str) -> Option<f64> {
    let after = stderr.split("Duration:").nth(1)?;
    let token = after.trim_start().split([',', ' ']).next()?;
    let mut parts = token.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    let secs = h * 3600.0 + m * 60.0 + s;
    (secs.is_finite() && secs >= 0.0).then_some(secs)
}

/// 从 `ffmpeg` 标准错误的 `Stream #...: Video: ...` 行解析源视频分辨率（如 `1920x1080`）。
fn parse_video_dimensions(stderr: &str) -> Option<(u32, u32)> {
    for line in stderr.lines() {
        let Some((_, rest)) = line.split_once("Video:") else {
            continue;
        };
        if rest.contains("(attached pic)") {
            continue;
        }
        for part in rest.split(',') {
            let token = part.split_whitespace().next().unwrap_or("");
            let Some((w, h)) = token.split_once('x') else {
                continue;
            };
            if let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>())
                && w > 0
                && h > 0
            {
                return Some((w, h));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffmpeg_duration_and_video_dimensions() {
        let log = "  Duration: 00:01:23.45, start: 0.000000, bitrate: 2935 kb/s\n\
                   Stream #0:0: Video: mpeg4 (Simple Profile) (FMP4 / 0x34504D46), yuv420p, 1920x1080 [SAR 1:1 DAR 16:9], 30 fps\n\
                   Stream #0:1: Audio: aac, 48000 Hz, stereo\n";
        assert!((parse_duration(log).unwrap() - 83.45).abs() < 0.01);
        assert_eq!(parse_video_dimensions(log), Some((1920, 1080)));
        assert_eq!(parse_duration("Duration: N/A, bitrate: N/A"), None);
        assert_eq!(
            parse_video_dimensions("Stream #0:1: Video: mjpeg, yuvj444p, 500x500 (attached pic)\n"),
            None
        );
    }

    #[test]
    fn pinned_assets_have_valid_sha256_and_fixed_release_tag() {
        for (os, arch) in [
            ("macos", "aarch64"),
            ("macos", "x86_64"),
            ("linux", "aarch64"),
            ("linux", "x86_64"),
            ("windows", "x86_64"),
        ] {
            let asset = pinned_asset(os, arch).expect("expected pinned ffmpeg asset");
            assert!(is_valid_sha256(asset.sha256), "{os}/{arch}");
            assert!(asset.name.starts_with("ffmpeg-"));
        }
        assert_eq!(pinned_asset("windows", "aarch64"), None);

        if pinned_asset(std::env::consts::OS, std::env::consts::ARCH).is_some()
            && std::env::var_os("INLAY_FFMPEG_URL").is_none()
        {
            let spec = download_spec().unwrap().unwrap();
            assert!(spec.https_only);
            assert!(spec.expected_sha256.is_some());
            assert_eq!(spec.urls.len(), 2);
            assert!(spec.urls[0].starts_with(&format!("{MIRROR_BASE}/{RELEASE_TAG}/")));
            assert!(spec.urls[1].contains(&format!("/download/{RELEASE_TAG}/")));
            assert!(!spec.urls[1].contains("/latest/"));
        }
    }

    #[test]
    fn install_curl_command_restricts_protocols_size_and_url_separator() {
        let cmd = install_curl_command(
            "https://example.invalid/ffmpeg",
            true,
            Path::new("/tmp/ffmpeg.part"),
            Stdio::null(),
        );
        let args: Vec<&str> = cmd.get_args().filter_map(|a| a.to_str()).collect();
        assert!(args.windows(2).any(|w| w == ["--proto", "=https"]));
        assert!(args.windows(2).any(|w| w == ["--proto-redir", "=https"]));
        assert!(args.windows(2).any(|w| w == ["--max-redirs", "5"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["--max-filesize", MAX_INSTALL_BYTES])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--", "https://example.invalid/ffmpeg"])
        );
    }

    #[test]
    fn sha256_file_verifies_contents_and_honors_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bin");
        std::fs::write(&file, b"inlay-ffmpeg-check").unwrap();

        let cancel = AtomicBool::new(false);
        let digest = sha256_file(&file, &cancel).unwrap();
        assert!(is_valid_sha256(&digest));
        let expected: String = Sha256::digest(b"inlay-ffmpeg-check")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(digest, expected);

        cancel.store(true, Ordering::Relaxed);
        assert!(sha256_file(&file, &cancel).is_err());
    }

    #[test]
    fn install_and_first_frame_respect_pre_cancellation() {
        let cancel = AtomicBool::new(true);
        assert_eq!(
            install(&cancel, |_| {}).unwrap_err(),
            t!("preview-media-cancel")
        );
        let res = first_frame(
            Path::new("nonexistent-ffmpeg"),
            Path::new("nonexistent.avi"),
            160,
            120,
            &cancel,
        );
        assert_eq!(res.unwrap_err(), t!("preview-media-cancel"));
    }

    #[cfg(unix)]
    #[test]
    fn first_frame_times_out_and_active_registry_shuts_down_children() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let hanger = dir.path().join("hang-ffmpeg.sh");
        std::fs::write(&hanger, "#!/bin/sh\nsleep 30\n").unwrap();
        let mut perms = std::fs::metadata(&hanger).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hanger, perms).unwrap();

        // 1. 首帧提取遇到卡死进程在超时后立刻终止并返回超时错误。
        let registry = ActiveChildren::default();
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let err = first_frame_with_timeout(
            &registry,
            &hanger,
            Path::new("dummy.avi"),
            160,
            120,
            Duration::from_millis(120),
            &cancel,
        )
        .unwrap_err();
        assert_eq!(err, crate::web::Failure::Timeout.message());
        assert!(started.elapsed() < Duration::from_secs(3));

        // 2. 应用退出时 shutdown 立即杀死活跃子进程并清理登记的临时文件。
        let temp_file = dir.path().join("partial.mp4");
        std::fs::write(&temp_file, b"partial").unwrap();
        let mut cmd = Command::new(&hanger);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut tracked =
            TrackedChild::spawn_in(&registry, &mut cmd, Some(temp_file.clone())).unwrap();
        registry.shutdown();
        let status = tracked.wait_reaped().unwrap();
        assert!(!status.success());
        assert!(!temp_file.exists());
        // 退出标记置位后拒绝新启动子进程。
        let mut rejected = Command::new(&hanger);
        assert!(matches!(
            TrackedChild::spawn_in(&registry, &mut rejected, None),
            Err(SpawnError::Exiting)
        ));
    }

    #[test]
    fn find_respects_empty_path_without_panicking() {
        let shell = Shell::with_vars(Vec::new());
        let _ = find(&shell);
    }

    #[test]
    fn transcodes_synthetic_mpeg4_avi_and_extracts_first_frame_when_ffmpeg_exists() {
        let shell = Shell::with_vars(std::env::vars_os().collect());
        let Some(bin) = find(&shell) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let avi = dir.path().join("synthetic.avi");
        let generated = crate::web::command(&bin)
            .args([
                "-y",
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=320x240:d=0.2",
                "-c:v",
                "mpeg4",
                "-vtag",
                "FMP4",
            ])
            .arg(&avi)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !generated {
            return;
        }

        let cancel = AtomicBool::new(false);
        let transcoded =
            transcode(&bin, &avi, MediaKind::Video, &cancel).expect("ffmpeg transcode should pass");
        let (_, info, first) =
            inlay_preview::media::Player::open(&transcoded, 1.0, false, 1.0, false)
                .expect("native player should open transcoded mp4");
        assert!(info.has_video);
        assert!(first.is_some());

        let (thumb_info, thumb_frame) =
            first_frame(&bin, &avi, 160, 120, &cancel).expect("ffmpeg first_frame should succeed");
        // 元数据保留源视频真实分辨率（320×240），缩略图按上限缩放至 160×120。
        assert_eq!((thumb_info.width, thumb_info.height), (320, 240));
        let px = thumb_frame.expect("expected first frame");
        assert_eq!((px.width, px.height), (160, 120));
    }
}
