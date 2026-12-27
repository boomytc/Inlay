//! 应用内更新（macOS 以外的平台）：以 AppImage 运行时（`appimage`）、由 NSIS 安装包安装时
//! （`installer`）检查新版本，下载核对后安装。其他安装方式（deb、社区包管理器等）
//! 同样检查，找到新版本时只提醒，由下载页或包管理器取得（[`Delivery`]）。
//!
//! 更新通道和 EdDSA 公钥在构建时由 `INLAY_UPDATE_CHANNELS`、`INLAY_UPDATE_PUBLIC_KEY` 给出，两者
//! 都有才启用；检查由应用统一安排。用户选择
//! 状态栏的提示后才下载（[`install`]），核对长度和签名后提示重新启动（[`restart`]）。

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError, mpsc};
use std::time::Duration;

use ed25519_dalek::{Signature, VerifyingKey};
use inlay_i18n::t;
use inlay_version::Release;

use crate::inlay::UpdateState;
use crate::web::{Failure, curl, fetch, wget};
#[cfg(unix)]
use appimage as platform;
#[cfg(windows)]
use installer as platform;
pub use platform::FEED_FILE;

/// 请求一个通道的 appcast 的等待上限（秒）。
///
/// 超过该时长仍未返回时，该通道按没有回应处理。
const FEED_TIMEOUT: u64 = 15;
/// 下载时读取已下载大小的间隔。
///
/// 取 200 毫秒：进度每秒更新五次，看起来是连续的，读取文件大小的开销可以忽略。
const PROGRESS_POLL: Duration = Duration::from_millis(200);
/// 下载更新包的等待上限（秒）。
///
/// 超过该时长仍未返回时按下载失败处理；该时长按慢速网络下传输完整个安装包留出余量。
const DOWNLOAD_TIMEOUT: u64 = 1800;
/// appcast 中 Sparkle 扩展元素的 XML 命名空间。
///
/// appcast 格式来自 Sparkle，各更新项用该命名空间下的元素和属性描述。
const SPARKLE: &str = "http://www.andymatuschak.org/xml-namespaces/sparkle";

/// appcast 中的一个更新包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// 版本号，如 `26.1227.1`。
    pub version: String,
    /// 下载地址。
    pub url: String,
    /// 文件大小（字节）。
    pub length: u64,
    /// 整个文件的 Ed25519 签名。
    pub signature: [u8; 64],
}

/// 应用交给更新器的回调，可在任意线程调用。
struct Hooks {
    /// 通知应用找到的新版本号；没有新版本时为 `None`，应用据此撤下提示。
    found: Box<dyn Fn(Option<String>) + Send + Sync>,
    /// 通知应用更新状态的变化。
    state: Box<dyn Fn(UpdateState) + Send + Sync>,
}

/// 找到新版本以后怎样取得它。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// 由应用下载、核对后安装：AppImage 和 Windows 的 NSIS 安装包。
    Install,
    /// 由 pacman 从软件源更新：社区 Arch 包。
    Pacman,
    /// 由 Scoop 更新：Scoop 装的副本。
    Scoop,
    /// 只提醒，从下载页取得：deb 及未安装副本。
    Download,
}

/// 启用后的更新器。
struct Updater {
    /// 各通道 appcast 的完整下载地址。
    feeds: Vec<String>,
    /// 核对签名用的公钥。
    key: VerifyingKey,
    /// 由应用自己更新的安装路径：AppImage 文件，或安装包安装的 `inlay.exe`；其他安装方式为
    /// `None`，只提醒。
    target: Option<PathBuf>,
    /// 找到新版本以后怎样取得它。
    delivery: Delivery,
    hooks: Hooks,
}

/// 更新器进行中的任务与已找到的更新包。
#[derive(Default)]
struct Work {
    /// 是否有检查或下载正在进行；同一时间只进行一项任务。
    busy: bool,
    /// 上次检查找到的更新包。
    item: Option<Item>,
    /// 已核对签名、等待进程退出后运行的程序：替换完成的 AppImage 或下载完成的安装包。
    ready: Option<PathBuf>,
}

static UPDATER: OnceLock<Updater> = OnceLock::new();
static WORK: Mutex<Work> = Mutex::new(Work {
    busy: false,
    item: None,
    ready: None,
});
/// 进程退出后是否启动新版本：由 [`restart`] 置位，由 [`cancel_restart`] 清除。
static RELAUNCH: AtomicBool = AtomicBool::new(false);

/// 构建时给出更新通道和公钥才启用。首次启用时返回通道，供应用安排检查。
pub fn start(
    found: impl Fn(Option<String>) + Send + Sync + 'static,
    state: impl Fn(UpdateState) + Send + Sync + 'static,
) -> Option<Vec<String>> {
    let feeds = feeds(option_env!("INLAY_UPDATE_CHANNELS").unwrap_or_default());
    let key = public_key(option_env!("INLAY_UPDATE_PUBLIC_KEY")?)?;
    if feeds.is_empty() {
        return None;
    }
    let target = platform::locate();
    let delivery = match &target {
        Some(_) => Delivery::Install,
        None if from_pacman() => Delivery::Pacman,
        None if cfg!(windows) && std::env::current_exe().is_ok_and(|exe| from_scoop(&exe)) => {
            Delivery::Scoop
        }
        None => Delivery::Download,
    };
    let hooks = Hooks {
        found: Box::new(found),
        state: Box::new(state),
    };
    let updater = Updater {
        feeds: feeds.clone(),
        key,
        target,
        delivery,
        hooks,
    };
    UPDATER.set(updater).ok()?;
    Some(feeds)
}

/// 找到新版本以后怎样取得它；没有启用更新检查时返回 `None`。
pub fn delivery() -> Option<Delivery> {
    UPDATER.get().map(|updater| updater.delivery)
}

/// 是否由 Arch 的 pacman 安装：程序是 `/usr/bin/inlay`，pacman 的本地数据库里有 inlay 包。
#[allow(
    clippy::disallowed_methods,
    reason = "只访问本机：程序自身和 pacman 的数据库在本机"
)]
fn from_pacman() -> bool {
    cfg!(unix)
        && std::env::current_exe().is_ok_and(|exe| exe == Path::new("/usr/bin/inlay"))
        && std::fs::read_dir("/var/lib/pacman/local").is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with("inlay-"))
        })
}

/// 程序 `exe` 是否由 Scoop 安装：Scoop 在所装程序的目录里留下安装记录，新版叫
/// `scoop-install.json`，旧版叫 `install.json` 和 `manifest.json`。
#[allow(clippy::disallowed_methods, reason = "只访问本机：程序自身所在的目录")]
fn from_scoop(exe: &Path) -> bool {
    let Some(dir) = exe.parent() else {
        return false;
    };
    let has = |name: &str| dir.join(name).is_file();
    has("scoop-install.json") || (has("install.json") && has("manifest.json"))
}

/// 在后台检查更新。
pub fn check() {
    request(None);
}

/// 只安装用户点击的版本。重启后只有版本提示，需要重新取得并核对签名清单。
pub fn install(version: &str) {
    request(Some(version));
}

impl Work {
    /// 检查、下载互斥，等待重启时保留已核对的更新。
    fn begin(&mut self) -> bool {
        self.ready.is_none() && !std::mem::replace(&mut self.busy, true)
    }

    fn selected(&self, version: Option<&str>) -> Option<Item> {
        self.item
            .as_ref()
            .filter(|item| Some(item.version.as_str()) == version)
            .cloned()
    }
}

fn request(version: Option<&str>) {
    let Some(updater) = UPDATER.get() else { return };
    if !work(Work::begin) {
        return;
    }
    if let Some(item) = work(|w| w.selected(version)) {
        return download_verified(updater, item);
    }
    let requested = version.map(str::to_owned);
    report(UpdateState::Checking);
    std::thread::spawn(move || {
        let result = race(&updater.feeds, &updater.key).map(|xml| {
            newest(&xml, std::env::consts::ARCH).filter(|item| {
                Release::parse(&item.version).is_some_and(|v| v > inlay_version::CURRENT)
            })
        });
        let install = work(|w| {
            if let Ok(found) = &result {
                w.item.clone_from(found);
                w.selected(requested.as_deref())
            } else {
                None
            }
        });
        match result {
            Err(failure) => report(UpdateState::Failed(Some(failure))),
            Ok(None) => {
                (updater.hooks.found)(None);
                report(UpdateState::Latest);
            }
            Ok(Some(item)) => {
                (updater.hooks.found)(Some(item.version.clone()));
                report(UpdateState::Found(item.version));
            }
        }
        if let Some(item) = install {
            download_verified(updater, item);
        } else {
            work(|w| w.busy = false);
        }
    });
}

/// 检查后直接进入下载时保持 busy，中间不允许另一次请求更换更新包。
fn download_verified(updater: &'static Updater, item: Item) {
    let Some(target) = &updater.target else {
        work(|w| w.busy = false);
        return;
    };
    report(UpdateState::Downloading(item.version.clone(), 0));
    std::thread::spawn(move || {
        // 百分比变了才通知应用，每次通知都会重画各个窗口。
        let shown = std::cell::Cell::new(0);
        let progress = |percent: u8| {
            if percent != shown.replace(percent) {
                report(UpdateState::Downloading(item.version.clone(), percent));
            }
        };
        let result = platform::prepare(&item, target, &updater.key, &progress);
        work(|w| {
            w.busy = false;
            if let Ok(program) = &result {
                w.ready = Some(program.clone());
            }
        });
        match result {
            Ok(_) => report(UpdateState::Ready(item.version)),
            Err(e) => {
                eprintln!("inlay: 无法安装更新 {}：{e}", item.version);
                report(UpdateState::InstallFailed(e));
            }
        }
    });
}

/// 要求进程退出后启动新版本；调用方随后正常退出。
pub fn restart() {
    RELAUNCH.store(true, Ordering::Relaxed);
}

/// 清除退出后启动新版本的要求。
pub fn cancel_restart() {
    RELAUNCH.store(false, Ordering::Relaxed);
}

/// 事件循环结束、进程退出前调用：把准备好的更新交给 `platform::after_exit`。
/// 该函数在要求过重新启动时于本进程结束后启动新版本；返回是否会启动新版本。
pub fn after_exit() -> bool {
    let Some(program) = work(|w| w.ready.take()) else {
        return false;
    };
    let relaunch = RELAUNCH.load(Ordering::Relaxed);
    platform::after_exit(&program, relaunch);
    relaunch
}

/// 调用应用注册的回调，通知更新状态的变化。
fn report(state: UpdateState) {
    if let Some(updater) = UPDATER.get() {
        (updater.hooks.state)(state);
    }
}

/// 持有 [`WORK`] 锁执行 `f`；锁中毒时取回内部数据继续执行。
fn work<T>(f: impl FnOnce(&mut Work) -> T) -> T {
    f(&mut WORK.lock().unwrap_or_else(PoisonError::into_inner))
}

/// 由以空格分隔的 `名字=地址` 通道列表得出各通道 appcast 的完整地址。
fn feeds(channels: &str) -> Vec<String> {
    channels
        .split_whitespace()
        .filter_map(|pair| pair.split_once('=').map(|(_, base)| base))
        .filter(|base| !base.is_empty())
        .map(|base| format!("{}/{FEED_FILE}", base.trim_end_matches('/')))
        .collect()
}

/// 由 base64 编码的 32 字节公钥得出 [`VerifyingKey`]。
fn public_key(base64: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = decode_base64(base64)?.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes).ok()
}

/// 解码标准 base64，允许 `=` 补齐并忽略空白。
///
/// 出现其他字符时返回 `None`。
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = acc << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// 并发请求各通道的 appcast，返回最先取到的、签名核对通过的内容中签名覆盖的部分。
///
/// 内容须以 `<rss>` 为根元素；所有通道都失败时返回最先失败的原因。
fn race(feeds: &[String], key: &VerifyingKey) -> Result<String, Failure> {
    let (tx, rx) = mpsc::channel();
    for feed in feeds {
        let (tx, feed, key) = (tx.clone(), feed.clone(), *key);
        std::thread::spawn(move || {
            let body = fetch(&feed, FEED_TIMEOUT, None).and_then(|bytes| {
                (signed_part(&bytes, &key).map(<[u8]>::to_vec))
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .filter(|text| text.contains("<rss") && text.contains("</rss>"))
                    .ok_or(Failure::Invalid)
            });
            let _ = tx.send(body);
        });
    }
    drop(tx);
    let mut first = None;
    for body in rx {
        match body {
            Ok(text) => return Ok(text),
            Err(failure) => {
                first.get_or_insert(failure);
            }
        }
    }
    Err(first.unwrap_or(Failure::Invalid))
}

/// appcast 末尾 Sparkle 格式的签名注释所签的内容。
///
/// 注释以 `<!-- sparkle-signatures:` 开头，下一行起是 `edSignature: …`、`length: …`。签名用
/// `key` 核对通过时返回开头的 `length` 个字节；没有签名或核对失败时返回 `None`。
pub fn signed_part<'a>(feed: &'a [u8], key: &VerifyingKey) -> Option<&'a [u8]> {
    const MARK: &[u8] = b"<!-- sparkle-signatures:";
    let at = feed.windows(MARK.len()).rposition(|w| w == MARK)?;
    let comment = std::str::from_utf8(&feed[at + MARK.len()..]).ok()?;
    let comment = &comment[..comment.find("-->")?];
    let field = |name: &str| {
        comment
            .lines()
            .filter_map(|line| line.trim().split_once(':'))
            .find(|(k, _)| k.trim() == name)
            .map(|(_, v)| v.trim())
    };
    let signature: [u8; 64] = decode_base64(field("edSignature")?)?.try_into().ok()?;
    let length: usize = field("length")?.parse().ok()?;
    let signed = feed.get(..length).filter(|_| length <= at)?;
    key.verify_strict(signed, &Signature::from_bytes(&signature))
        .ok()
        .map(|()| signed)
}

/// 构造 [`download`] 使用的 `curl` 命令，限定仅允许 HTTP/HTTPS 协议与重定向。
fn download_curl_command(url: &str, path: &Path, timeout: &str) -> std::process::Command {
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
    .args(["--max-time", timeout, "--output"])
    .arg(path)
    .arg("--")
    .arg(url)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    cmd
}

/// 构造 [`download`] 在未安装 `curl` 时回退使用的 `wget` 命令。
fn download_wget_command(url: &str, path: &Path, timeout: &str) -> std::process::Command {
    let mut cmd = wget();
    cmd.args([
        "--quiet",
        "--max-redirect=10",
        "--timeout",
        timeout,
        "--output-document",
    ])
    .arg(path)
    .arg("--")
    .arg(url)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    cmd
}

/// 把 `url` 下载到 `path`：优先使用 `curl`，未安装时使用 `wget`。
///
/// 下载期间每隔 [`PROGRESS_POLL`] 按 `path` 的大小与预期的 `length`（字节）算出已下载的百分比，
/// 交给 `progress`。
///
/// # Errors
///
/// 命令无法运行或下载失败时返回给用户看的原因。
fn download(url: &str, path: &Path, length: u64, progress: &dyn Fn(u8)) -> Result<(), String> {
    let timeout = DOWNLOAD_TIMEOUT.to_string();
    let mut curl = download_curl_command(url, path, &timeout);
    let proxied = inlay_tools::proxy::configured(&curl);
    let curl = curl.spawn();
    let (child, wget) = match curl {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let child = download_wget_command(url, path, &timeout)
                .spawn()
                .map_err(|e| t!("settings-updates-error-tool", error = e.to_string()))?;
            (child, true)
        }
        result => {
            let failed = |e: io::Error| t!("settings-updates-error-tool", error = e.to_string());
            (result.map_err(failed)?, false)
        }
    };
    let output = watch(child, path, length, progress).map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    Err(crate::web::failure(&output, wget, proxied).message())
}

/// 等下载命令 `child` 结束，期间按 `path` 的大小报告进度（见 [`download`]），返回命令的输出。
///
/// 两个命令都只在出错时写标准错误，内容很少，结束前不读也不会写满管道。
#[allow(clippy::disallowed_methods, reason = "只访问本机：更新包下载到本机")]
fn watch(
    mut child: Child,
    path: &Path,
    length: u64,
    progress: &dyn Fn(u8),
) -> io::Result<std::process::Output> {
    while child.try_wait()?.is_none() {
        let done = std::fs::metadata(path).map_or(0, |m| m.len());
        progress(percent(done, length));
        std::thread::sleep(PROGRESS_POLL);
    }
    child.wait_with_output()
}

/// 已下载 `done` 字节、共 `length` 字节时的百分比，0 到 100；`length` 为 0 时为 0。
pub(crate) fn percent(done: u64, length: u64) -> u8 {
    if length == 0 {
        return 0;
    }
    u8::try_from(done.min(length) * 100 / length).unwrap_or(100)
}

/// 核对下载的内容：长度与 appcast 中的一致，且签名由 `key` 对应的私钥签出。
///
/// # Errors
///
/// 长度或签名不符时返回错误信息。
fn verify(item: &Item, bytes: &[u8], key: &VerifyingKey) -> Result<(), String> {
    if bytes.len() as u64 != item.length {
        return Err(t!(
            "settings-updates-error-size",
            expected = item.length as usize,
            actual = bytes.len()
        ));
    }
    key.verify_strict(bytes, &Signature::from_bytes(&item.signature))
        .map_err(|_| t!("settings-updates-error-signature").to_owned())
}

/// 无法写入更新包存放的目录 `dir` 时给用户看的原因。
fn cannot_write(dir: &Path, error: &io::Error) -> String {
    let path = dir.display().to_string();
    t!(
        "settings-updates-error-write",
        path = path,
        error = error.to_string()
    )
}

/// 返回 appcast 中本机架构 `arch`（如 `x86_64`）上版本号最大的一项。
///
/// 没有匹配的更新项或格式不符合时返回 `None`。
///
/// 每项一个 `enclosure`：`sparkle:os` 为本平台（`platform` 模块的 `OS`），`arch` 为架构，
/// `length` 和 `sparkle:edSignature`。
pub fn newest(xml: &str, arch: &str) -> Option<Item> {
    #[cfg(windows)]
    let installer = platform::is_installed().then_some("nsis");
    #[cfg(not(windows))]
    let installer = None;
    newest_for_installer(xml, arch, installer)
}

/// 按架构和安装类型筛选更新包；不需要安装包的平台不指定安装类型。
fn newest_for_installer(xml: &str, arch: &str, installer: Option<&str>) -> Option<Item> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let items = doc.descendants().filter(|n| n.has_tag_name("item"));
    let parsed = items.filter_map(|node| {
        let text = |name: &str| {
            node.children()
                .find(|c| c.has_tag_name((SPARKLE, name)))
                .and_then(|c| c.text())
                .map(str::trim)
        };
        let version = text("shortVersionString")?;
        let release = Release::parse(version)?;
        if text("version")? != version {
            return None;
        }
        let enclosure = node.children().find(|c| {
            c.has_tag_name("enclosure")
                && c.attribute((SPARKLE, "os")) == Some(platform::OS)
                && c.attribute("arch") == Some(arch)
                && installer.is_none_or(|kind| c.attribute("installer") == Some(kind))
        })?;
        let signature = enclosure.attribute((SPARKLE, "edSignature"))?;
        Some((
            release,
            Item {
                version: version.to_owned(),
                url: enclosure.attribute("url")?.to_owned(),
                length: enclosure.attribute("length")?.parse().ok()?,
                signature: decode_base64(signature)?.try_into().ok()?,
            },
        ))
    });
    parsed
        .max_by_key(|(release, _)| *release)
        .map(|(_, item)| item)
}

/// 是否由 NSIS 安装包装在当前用户之下。
#[cfg(windows)]
pub(crate) fn installed_per_user() -> bool {
    installer::is_installed()
}

#[cfg(unix)]
mod appimage;
#[cfg(windows)]
mod installer;
#[cfg(test)]
mod tests;
