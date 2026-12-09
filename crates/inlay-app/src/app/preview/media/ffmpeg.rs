//! 本机与按需内置的 `FFmpeg` 查找、安装、转码回退与首帧提取。
//!
//! 系统原生媒体后端（`AVFoundation`、WinRT、GStreamer）无法解码某些容器或编码（如 `FMP4`
//! 编码的 `.avi`、部分 `.mkv`/`.webm`）时，优先复用用户环境 `PATH` 或应用附带的 `ffmpeg`
//! 自动转码后播放；若机器未安装 `ffmpeg`，允许用户一键下载到 Inlay 私有缓存目录后立即可用。

#![allow(
    clippy::disallowed_methods,
    reason = "只操作本机 FFmpeg 可执行文件与本地缓存/临时转码文件"
)]

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use inlay_editor::shell::Shell;
use inlay_i18n::t;
use inlay_preview::image::Pixels;
use inlay_preview::media::{MAX_FRAME_SIDE, MediaInfo, MediaKind};
use tempfile::TempPath;

const TRANSCODE_TIMEOUT: Duration = Duration::from_secs(300);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
const POLL_STEP: Duration = Duration::from_millis(40);
static PART_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg(windows)]
const EXE_EXT: &str = ".exe";
#[cfg(not(windows))]
const EXE_EXT: &str = "";

#[cfg(windows)]
const EXE_NAME: &str = "ffmpeg.exe";
#[cfg(not(windows))]
const EXE_NAME: &str = "ffmpeg";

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

/// Inlay 私有缓存目录下存放内置 `ffmpeg` 的路径。
pub(crate) fn managed_path() -> Option<PathBuf> {
    inlay_config::files::cache_dir().map(|dir| dir.join("tools").join("ffmpeg").join(EXE_NAME))
}

/// 当前系统架构对应的预编译静态 `ffmpeg` 下载地址；未知平台/架构返回 `None`。
pub(crate) fn download_url() -> Option<String> {
    if let Ok(custom) = std::env::var("INLAY_FFMPEG_URL") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    let asset = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "ffmpeg-darwin-arm64",
        ("macos", "x86_64") => "ffmpeg-darwin-x64",
        ("windows", "x86_64") => "ffmpeg-win32-x64",
        ("windows", "aarch64") => "ffmpeg-win32-arm64",
        ("linux", "x86_64") => "ffmpeg-linux-x64",
        ("linux", "aarch64") => "ffmpeg-linux-arm64",
        _ => return None,
    };
    Some(format!(
        "https://github.com/eugeneware/ffmpeg-static/releases/latest/download/{asset}"
    ))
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

/// 下载内置静态 `ffmpeg` 到 Inlay 私有缓存目录并校验可执行性。
///
/// # Errors
///
/// 平台无下载包、网络下载失败、用户取消或校验失败时返回原因。
pub(crate) fn install(cancel: &AtomicBool, on_progress: impl Fn(u64)) -> Result<PathBuf, String> {
    let url =
        download_url().ok_or_else(|| t!("preview-media-ffmpeg-unsupported-arch").to_owned())?;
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

    let mut stderr_file = tempfile::tempfile().map_err(|e| e.to_string())?;
    let stderr_stdio = Stdio::from(stderr_file.try_clone().map_err(|e| e.to_string())?);

    let mut cmd = crate::web::curl();
    cmd.args([
        "-fsSL",
        "--connect-timeout",
        "20",
        "--max-time",
        "600",
        "-o",
    ])
    .arg(&tmp_path)
    .arg(&url)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(stderr_stdio);

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(t!("preview-media-cancel").to_owned());
        }
        if started.elapsed() >= INSTALL_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(crate::web::Failure::Timeout.message());
        }
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => {
                if !status.success() {
                    let mut stderr = String::new();
                    let _ = stderr_file.seek(SeekFrom::Start(0));
                    let _ = stderr_file.read_to_string(&mut stderr);
                    let failure = crate::web::Failure::from_curl(status.code(), &stderr, false);
                    return Err(failure.message());
                }
                break;
            }
            None => {
                let bytes = std::fs::metadata(&tmp_path).map_or(0, |m| m.len());
                if bytes > 0 {
                    on_progress(bytes);
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut perms = std::fs::metadata(&tmp_path)
            .map_err(|e| e.to_string())?
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&tmp_path, perms).map_err(|e| e.to_string())?;
    }

    let ok = crate::web::command(&tmp_path)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err(crate::web::Failure::Invalid.message());
    }

    #[cfg(windows)]
    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&tmp_path, &dest).map_err(|e| e.to_string())?;
    guard.disarm();
    Ok(dest)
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
            cancel,
        )?;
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
            "0:v:0?",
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
        match run_ffmpeg_to(ffmpeg, src, &temp_path, &extra, cancel) {
            Ok(()) => return Ok(temp_path),
            Err(err) => last_err = Some(err),
        }
    }

    Err(last_err.unwrap_or_else(|| t!("preview-media-unsupported").to_owned()))
}

fn run_ffmpeg_to(
    ffmpeg: &Path,
    src: &Path,
    dst: &Path,
    extra_args: &[&str],
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut stderr_file = tempfile::tempfile().map_err(|e| e.to_string())?;
    let stderr_stdio = Stdio::from(stderr_file.try_clone().map_err(|e| e.to_string())?);

    let mut cmd = crate::web::command(ffmpeg);
    cmd.args(["-y", "-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(src)
        .args(extra_args)
        .arg(dst)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr_stdio);

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(t!("preview-media-cancel").to_owned());
        }
        if started.elapsed() >= TRANSCODE_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(t!("preview-media-transcode-failed", error = "timed out").to_owned());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if !status.success() {
                let mut stderr = String::new();
                let _ = stderr_file.seek(SeekFrom::Start(0));
                let _ = stderr_file.read_to_string(&mut stderr);
                let line = stderr
                    .lines()
                    .map(str::trim)
                    .rfind(|l| !l.is_empty())
                    .unwrap_or("ffmpeg exited with error");
                return Err(t!("preview-media-transcode-failed", error = line).to_owned());
            }
            let size = std::fs::metadata(dst).map_or(0, |m| m.len());
            if size == 0 {
                return Err(t!("preview-media-transcode-failed", error = "empty output").to_owned());
            }
            return Ok(());
        }
        std::thread::sleep(POLL_STEP);
    }
}

/// 当原生引擎不支持时，使用 `ffmpeg` 为 Markdown 内嵌视频抓取首帧与时长。
///
/// # Errors
///
/// `ffmpeg` 执行失败或输出无法解码为位图时返回原因。
pub(crate) fn first_frame(
    ffmpeg: &Path,
    src: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(MediaInfo, Option<Pixels>), String> {
    let w = max_width.clamp(1, MAX_FRAME_SIDE);
    let h = max_height.clamp(1, MAX_FRAME_SIDE);
    let vf = format!("scale=min(iw\\,{w}):min(ih\\,{h}):force_original_aspect_ratio=decrease");
    let output = crate::web::command(ffmpeg)
        .args(["-nostdin", "-hide_banner", "-ss", "0", "-i"])
        .arg(src)
        .args([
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
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err(t!("preview-media-unsupported").to_owned());
    }
    let px = inlay_preview::image::decode_bytes(&output.stdout)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let duration_secs = parse_duration(&stderr).unwrap_or(0.0);
    let info = MediaInfo {
        kind: MediaKind::Video,
        duration_secs,
        width: px.width,
        height: px.height,
        has_video: true,
        has_audio: false,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffmpeg_duration_line() {
        let log = "  Duration: 00:01:23.45, start: 0.000000, bitrate: 2935 kb/s\n";
        assert!((parse_duration(log).unwrap() - 83.45).abs() < 0.01);
        assert_eq!(parse_duration("Duration: N/A, bitrate: N/A"), None);
    }

    #[test]
    fn detects_download_url_on_supported_targets() {
        let supported = matches!(
            (std::env::consts::OS, std::env::consts::ARCH),
            ("macos" | "windows" | "linux", "aarch64" | "x86_64")
        );
        if supported {
            let url = download_url().expect("expected ffmpeg download url");
            assert!(url.contains("ffmpeg-"));
        }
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
                "color=c=blue:s=64x64:d=0.2",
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
            first_frame(&bin, &avi, 160, 120).expect("ffmpeg first_frame should succeed");
        assert!(thumb_info.width > 0 && thumb_info.height > 0);
        assert!(thumb_frame.is_some());
    }
}
