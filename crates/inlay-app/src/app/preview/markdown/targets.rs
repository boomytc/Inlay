//! 预览中图片和链接地址的去向：本地文件的路径、网络图片的下载和缓存。

use std::path::{Path, PathBuf};

use inlay_i18n::t;
use inlay_preview::image::{self, Picture};
use inlay_preview::svg;
use inlay_tools::shell::{Cancel, run_quiet};

use crate::app::preview::images::system_glyphs;

/// 将格式声明、预览会话和用户网络设置收窄为本次允许的资源来源。
/// 未激活的预览与只读转换器默认不允许读取路径。
#[derive(Clone, Copy)]
pub(super) struct Access {
    local: bool,
    pub(super) network: bool,
}

impl crate::app::App {
    pub(super) fn preview_access(&self) -> Access {
        use inlay_modules::Permission;
        use inlay_preview::formats::ResourcePolicy;
        let descriptor = self.editor.active().and_then(|doc| {
            let session = self.preview.session.as_ref()?;
            let desc = doc.active_preview()?;
            (session.key.0 == doc.id
                && session.key.1 == desc.module
                && session.handle.phase() == inlay_host::Phase::Running
                && desc.resources == ResourcePolicy::Document)
                .then_some(desc)
        });
        let allowed = |permission| {
            descriptor.is_some_and(|desc| desc.module.spec().permissions.contains(&permission))
        };
        Access {
            local: allowed(Permission::File),
            network: allowed(Permission::Network) && self.config.markdown_network_allowed(),
        }
    }

    pub(crate) fn embedded_preview(&self) -> bool {
        self.editor
            .active()
            .and_then(inlay_editor::Document::active_preview)
            .is_some_and(|d| d.resources == inlay_preview::formats::ResourcePolicy::Embedded)
    }
}

impl Access {
    /// 内嵌媒体只能由当前解析结果提供。即使其中的 URL 是合法路径，缺少内嵌内容时也不能回退到文件系统。
    pub(super) fn image(
        self,
        doc: Option<&Path>,
        url: &str,
        reader: Option<&super::notebook::Reader>,
        embedded: &std::collections::HashMap<PathBuf, std::sync::Arc<[u8]>>,
    ) -> Option<PathBuf> {
        if let Some(reader) = reader {
            return reader.images.contains_key(url).then(|| PathBuf::from(url));
        }
        let path = image_path(doc, url, self.network)?;
        (embedded.contains_key(&path)
            || if is_remote(url) {
                self.network
            } else {
                self.local
            })
        .then_some(path)
    }
}

/// 网址图片的下载缓存目录，文件名为网址的哈希。
const REMOTE_CACHE: &str = "inlay-markdown-images";

/// 下载一张图片的最长等待时间（秒），传给 `curl` 的 `--max-time`。
const REMOTE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// 单张图片的最大下载大小（字节，20 MB），传给 `curl` 的 `--max-filesize`。
const REMOTE_MAX: u64 = 20_000_000;

/// 下载一张图片时最多跟随的重定向次数，传给 `curl` 的 `--max-redirs`。
///
/// 图片托管服务通常经一到两次重定向到达内容分发的地址；取 5 次留出余量，并限制一个地址能
/// 引出的请求数。
const REMOTE_REDIRECTS: &str = "5";

/// `url` 是否为需要联网的地址。
pub(super) fn is_remote(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// 返回文档 `doc`（未保存过的文档为 `None`）中图片地址 `url` 对应的文件：本地图片见
/// [`local_target`]；网址的图片为下载的缓存文件，`remote` 为假（不允许联网）时返回 `None`。
pub(crate) fn image_path(doc: Option<&Path>, url: &str, remote: bool) -> Option<PathBuf> {
    if is_remote(url) {
        // FNV-1a：同一网址在每次启动时都映射到同一个文件，已下载的图片无需重新下载。
        let hash = url.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        // 扩展名统一按位图写，读取时按内容判断真实格式。
        return remote.then(|| {
            std::env::temp_dir()
                .join(REMOTE_CACHE)
                .join(format!("{hash:016x}.png"))
        });
    }
    local_target(doc?, url)
}

/// 缓存图片的最长未使用时间（30 天），超过时删除。
pub(in crate::app) const CACHE_AGE: std::time::Duration =
    std::time::Duration::from_secs(30 * 24 * 3600);

/// 缓存目录占用的磁盘上限（字节），200 MB。
const CACHE_MAX: u64 = 200 * 1024 * 1024;

/// 把 `url` 下载到 `path`。
///
/// 已下载过时只更新修改时间（清理缓存时据此判断最久未使用的文件）。先写入同目录的临时
/// 文件，下载完成后再改名，中途失败不会留下不完整的文件。每次启动后首次下载前清理一次缓存
/// （[`clean_cache`]）。
#[allow(clippy::disallowed_methods, reason = "只访问本机：图片缓存在本机")]
pub(super) fn download(url: &str, path: &Path, cancel: &Cancel) -> Result<(), String> {
    if cancel.is_cancelled() || !is_remote(url) || url.chars().any(char::is_control) {
        return Err(t!("preview-markdown-download-failed").to_owned());
    }
    let dir = path
        .parent()
        .ok_or(t!("preview-markdown-cache-folder-invalid"))?;
    static CLEANED: std::sync::Once = std::sync::Once::new();
    CLEANED.call_once(|| clean_cache(dir, std::time::SystemTime::now()));
    if path.is_file() {
        if !path.metadata().is_ok_and(|m| m.len() <= REMOTE_MAX) {
            return Err(t!("preview-markdown-download-failed").to_owned());
        }
        if let Ok(file) = std::fs::File::options().write(true).open(path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        return Ok(());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    receive(dir, path, cancel, |part| download_curl_command(url, part))
}

#[allow(clippy::disallowed_methods, reason = "只访问本机：图片缓存在本机")]
fn receive(
    dir: &Path,
    path: &Path,
    cancel: &Cancel,
    command: impl FnOnce(&Path) -> std::process::Command,
) -> Result<(), String> {
    // 多窗格同时请求相同图片时，各自拥有可独立撤销的临时文件。
    let part = tempfile::Builder::new()
        .suffix(".part")
        .tempfile_in(dir)
        .map_err(|e| e.to_string())?
        .into_temp_path();
    if !run_quiet(&mut command(&part), REMOTE_TIMEOUT, cancel)?
        || !part.metadata().is_ok_and(|m| m.len() <= REMOTE_MAX)
        || cancel.is_cancelled()
    {
        return Err(t!("preview-markdown-download-failed").to_owned());
    }
    inlay_config::files::replace_file(&part, path).map_err(|e| e.to_string())
}

/// 构造下载 Markdown 远程图片的 `curl` 命令，限定协议、重定向与体积上限。
fn download_curl_command(url: &str, part: &Path) -> std::process::Command {
    let mut command = crate::web::curl();
    command
        .args([
            "-fsSL",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
        ])
        .args(["--max-redirs", REMOTE_REDIRECTS])
        .arg("--max-time")
        .arg(REMOTE_TIMEOUT.as_secs().to_string())
        .arg("--max-filesize")
        .arg(REMOTE_MAX.to_string())
        .arg("-o")
        .arg(part)
        .arg("--")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

/// 删除 `dir` 中超过 [`CACHE_AGE`] 未使用的图片，以及超过一小时未下载完成的临时文件；
/// 剩余文件超过 [`CACHE_MAX`] 时从最久未使用的开始删除。
#[allow(clippy::disallowed_methods, reason = "只访问本机：图片缓存在本机")]
pub(in crate::app) fn clean_cache(dir: &Path, now: std::time::SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut kept = Vec::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let path = entry.path();
        let age = meta
            .modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .unwrap_or_default();
        let partial = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.starts_with("part"));
        let stale = if partial {
            age > std::time::Duration::from_secs(3600)
        } else {
            age > CACHE_AGE
        };
        if stale {
            let _ = std::fs::remove_file(&path);
        } else if !partial {
            kept.push((age, meta.len(), path));
        }
    }
    let mut total: u64 = kept.iter().map(|k| k.1).sum();
    // 最久未使用的排在前面。
    kept.sort_by_key(|k| std::cmp::Reverse(k.0));
    for (_, len, path) in kept {
        if total <= CACHE_MAX {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

/// 读取下载的图片：内容为 SVG（徽章多为 SVG）时按 SVG 读取，否则按位图读取。
///
/// SVG 中的文字（徽章上的字）用系统字体绘制，与直接预览 SVG 文件时相同。
#[allow(clippy::disallowed_methods, reason = "只访问本机：图片缓存在本机")]
pub(super) fn load_downloaded(path: &Path) -> Result<Picture, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let head = &bytes[..bytes.len().min(1024)];
    if head.windows(4).any(|w| w == b"<svg") {
        let text = String::from_utf8_lossy(&bytes);
        return svg::load(&text, None, Some(system_glyphs()));
    }
    image::load(path)
}

/// 返回 `url` 指向的文件；绝对路径以文档 `doc` 所在的主机为准。网址、`mailto:` 等返回 `None`。
///
/// 去掉 `#…`、`?…`，相对路径按文档所在目录解析，并还原 `%20` 等转义。`file://主机/路径`
/// 取其中的路径：本地文件都在编辑区中打开，不交给系统，因为系统打开 `.app`、`.command`
/// 时会运行这些文件。
pub(crate) fn local_target(doc: &Path, url: &str) -> Option<PathBuf> {
    let url = match url.strip_prefix("file://") {
        Some(rest) => &rest[rest.find('/')?..],
        None if url.is_empty()
            || url.contains("://")
            || url.starts_with("mailto:")
            || url.starts_with("data:") =>
        {
            return None;
        }
        None => url,
    };
    let path = url.split(['#', '?']).next().unwrap_or_default();
    if path.is_empty() {
        return None;
    }
    let path = percent_decode(path);
    if inlay_backend::names_host(&path) {
        return None;
    }
    if inlay_backend::is_remote(doc) {
        return inlay_backend::resolve(doc.parent()?, &path);
    }
    let path = match path.strip_prefix('/') {
        Some(drive) if cfg!(windows) && drive_path(&path) => Path::new(drive),
        _ => Path::new(&path),
    };
    Some(if path.is_absolute() {
        path.to_path_buf()
    } else {
        doc.parent()?.join(path)
    })
}

/// `path` 是否为 `/C:/…` 形式的盘符路径：文件 URI 中的 Windows 路径这样写。
fn drive_path(path: &str) -> bool {
    matches!(path.as_bytes(), [b'/', drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

/// 还原网址里 `%xx` 形式的转义；不是合法 UTF-8 时原样返回。
pub(crate) fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_curl_command_restricts_protocols_redirects_and_size() {
        let cmd =
            download_curl_command("https://example.invalid/img.png", Path::new("/tmp/a.part"));
        let args: Vec<&str> = cmd.get_args().filter_map(|a| a.to_str()).collect();
        assert!(args.windows(2).any(|w| w == ["--proto", "=http,https"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["--proto-redir", "=http,https"])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--max-redirs", REMOTE_REDIRECTS])
        );
        assert!(args.windows(2).any(|w| w == ["--max-filesize", "20000000"]));
        assert!(args.windows(2).any(|w| w == ["--max-time", "20"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["--", "https://example.invalid/img.png"])
        );
    }

    #[cfg(unix)]
    #[test]
    fn cancelling_one_download_stops_its_process_and_preserves_another_panes_copy() {
        use std::time::{Duration, Instant};
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("badge.png");
        let marker = folder.path().join("started");
        let cancel = Cancel::default();
        let signal = cancel.clone();
        let target = path.clone();
        let ready = marker.clone();
        let task = std::thread::spawn(move || {
            receive(target.parent().unwrap(), &target, &signal, |part| {
                let mut program = std::process::Command::new("/bin/sh");
                program
                    .args([
                        "-c",
                        r#"printf partial > "$1"; printf started > "$2"; exec sleep 15"#,
                        "download",
                    ])
                    .arg(part)
                    .arg(ready);
                program
            })
        });
        let limit = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(marker.exists());
        receive(folder.path(), &path, &Cancel::default(), |part| {
            let mut program = std::process::Command::new("/bin/sh");
            program
                .args(["-c", r#"printf complete > "$1""#, "other"])
                .arg(part);
            program
        })
        .unwrap();
        let now = Instant::now();
        cancel.cancel();
        assert!(task.join().unwrap().is_err());
        assert!(now.elapsed() < Duration::from_secs(5));
        assert_eq!(std::fs::read(path).unwrap(), b"complete");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
    }
}
