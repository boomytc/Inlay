//! 音视频预览与播放：调用系统原生媒体引擎（macOS 为 `AVFoundation`，Windows 为
//! `Windows.Media.Playback.MediaPlayer`，Linux 为运行期动态加载的 GStreamer）打开本地音视频
//! 文件、截取首帧、控制播放并按目标尺寸拉取 RGBA 视频帧。
//!
//! 远端主机上的文件不在此模块读取，由应用层按需下载到本地临时文件后再交给 [`Player`] 或
//! [`first_frame`] 打开。

use std::path::Path;

use crate::image::Pixels;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as platform;

#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as platform;

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(all(unix, not(target_os = "macos")))]
use linux as platform;

/// 视频拉帧时的单边像素上限，避免 4K 以上分辨率在 CPU 合成路径造成过大内存与拷贝开销。
pub const MAX_FRAME_SIDE: u32 = 1920;

/// 媒体文件种类：视频或音频。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// 视频（可能含音轨）。
    Video,
    /// 纯音频。
    Audio,
}

/// 打开媒体后获得的静态元数据。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaInfo {
    /// 媒体种类（按文件类型或实际轨道推导）。
    pub kind: MediaKind,
    /// 总时长（秒）；未知或流式长度时为 0.0。
    pub duration_secs: f64,
    /// 视频宽度（显示方向，像素）；纯音频时为 0。
    pub width: u32,
    /// 视频高度（显示方向，像素）；纯音频时为 0。
    pub height: u32,
    /// 是否包含视频轨道。
    pub has_video: bool,
    /// 是否包含音频轨道。
    pub has_audio: bool,
}

/// 播放器在某一时刻的运行状态快照。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlaybackSnapshot {
    /// 是否正在播放。
    pub playing: bool,
    /// 是否已播放到末尾并自然停止（非循环模式下）。
    pub ended: bool,
    /// 当前播放位置（秒）。
    pub position_secs: f64,
    /// 总时长（秒）。
    pub duration_secs: f64,
}

/// 按扩展名识别媒体种类；无法识别时返回 `None`。
pub fn kind_of(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?;
    kind_of_ext(ext)
}

/// 按路径或 URL 识别媒体种类（会先剥离 `?query` 与 `#fragment`）。
pub fn is_media_url(url: &str) -> Option<MediaKind> {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    let file = clean.rsplit('/').next().unwrap_or(clean);
    let ext = file.rsplit_once('.')?.1;
    kind_of_ext(ext)
}

fn kind_of_ext(ext: &str) -> Option<MediaKind> {
    match ext.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" => Some(MediaKind::Video),
        "mp3" | "wav" | "m4a" | "flac" | "ogg" => Some(MediaKind::Audio),
        _ => None,
    }
}

/// `path` 是否按扩展名识别为可预览的音视频文件。
pub fn is_media(path: &Path) -> bool {
    kind_of(path).is_some()
}

/// 返回媒体文件用于状态栏和音频卡片展示的格式名称（例如 `"MP4"`、`"MP3"`）。
pub fn format_label(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mp4" => "MP4",
        "m4v" => "M4V",
        "mov" => "MOV",
        "webm" => "WebM",
        "mkv" => "MKV",
        "avi" => "AVI",
        "mp3" => "MP3",
        "wav" => "WAV",
        "m4a" => "M4A",
        "flac" => "FLAC",
        "ogg" => "OGG",
        _ => return None,
    })
}

/// 当前平台是否具备可用的媒体播放后端。
pub fn supported() -> bool {
    #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
    {
        platform::supported()
    }
    #[cfg(not(any(target_os = "macos", windows, all(unix, not(target_os = "macos")))))]
    {
        false
    }
}

/// 读取本地媒体文件 `path` 的元数据，并在包含视频轨时截取首帧缩放到不超过
/// `max_width × max_height` 的 RGBA 位图后立即释放底层资源。
///
/// # Errors
///
/// 当前平台缺少媒体后端、文件不是普通文件、文件损坏或系统无法解码该媒体格式时返回给用户看的
/// 原因。
pub fn first_frame(
    path: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(MediaInfo, Option<Pixels>), String> {
    ensure_local_regular_file(path)?;
    #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
    {
        platform::first_frame(path, max_width, max_height)
    }
    #[cfg(not(any(target_os = "macos", windows, all(unix, not(target_os = "macos")))))]
    {
        let _ = (max_width, max_height);
        Err(inlay_i18n::t!("preview-media-unsupported").to_owned())
    }
}

/// 本机音视频播放器，限定在打开它的线程上使用。
pub struct Player {
    #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
    inner: platform::Player,
}

impl Player {
    /// 打开本机音视频文件 `path`，等待媒体就绪并停在首帧（不自动播放），返回播放器、媒体信息
    /// 以及（存在视频轨时）首帧像素。
    ///
    /// # Errors
    ///
    /// 当前平台不支持、文件不是普通文件、文件无法读取、缺少系统解码器或媒体损坏时返回原因。
    pub fn open(
        path: &Path,
        volume: f32,
        muted: bool,
        rate: f32,
        looping: bool,
    ) -> Result<(Player, MediaInfo, Option<Pixels>), String> {
        ensure_local_regular_file(path)?;
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        {
            let volume = volume.clamp(0.0, 1.0);
            let rate = rate.clamp(0.25, 4.0);
            let (inner, info, frame) = platform::Player::open(path, volume, muted, rate, looping)?;
            Ok((Player { inner }, info, frame))
        }
        #[cfg(not(any(target_os = "macos", windows, all(unix, not(target_os = "macos")))))]
        {
            let _ = (volume, muted, rate, looping);
            Err(inlay_i18n::t!("preview-media-unsupported").to_owned())
        }
    }

    /// 开始或恢复播放；若已播放到结尾且未开启循环，会先回到开头再播放。
    pub fn play(&mut self) {
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        self.inner.play();
    }

    /// 暂停播放。
    pub fn pause(&mut self) {
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        self.inner.pause();
    }

    /// 跳转到指定时间点（秒）。
    pub fn seek(&mut self, secs: f64) {
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        self.inner.seek(secs.max(0.0));
    }

    /// 设置音量（0.0 到 1.0）。
    pub fn set_volume(&mut self, volume: f32) {
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        self.inner.set_volume(volume.clamp(0.0, 1.0));
    }

    /// 设置是否静音。
    pub fn set_muted(&mut self, muted: bool) {
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        self.inner.set_muted(muted);
    }

    /// 设置播放倍速（0.25 到 4.0）。
    pub fn set_rate(&mut self, rate: f32) {
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        self.inner.set_rate(rate.clamp(0.25, 4.0));
    }

    /// 设置是否循环播放。
    pub fn set_looping(&mut self, looping: bool) {
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        self.inner.set_looping(looping);
    }

    /// 轮询最新播放状态并在有新视频帧到达时返回按 `max_width × max_height` 适配缩放后的
    /// RGBA 位图。
    pub fn poll(&mut self, max_width: u32, max_height: u32) -> (PlaybackSnapshot, Option<Pixels>) {
        #[cfg(any(target_os = "macos", windows, all(unix, not(target_os = "macos"))))]
        {
            self.inner.poll(max_width, max_height)
        }
        #[cfg(not(any(target_os = "macos", windows, all(unix, not(target_os = "macos")))))]
        {
            let _ = (max_width, max_height);
            (PlaybackSnapshot::default(), None)
        }
    }
}

fn ensure_local_regular_file(path: &Path) -> Result<(), String> {
    let metadata = inlay_backend::fs::metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err(inlay_i18n::t!("preview-media-not-regular-file").to_owned());
    }
    Ok(())
}

/// 保持原宽高比将 `src_w × src_h` 缩放到不超过 `max_w × max_h` 且不超过 [`MAX_FRAME_SIDE`]，
/// 不会放大超过原始分辨率，最小为 1 × 1。
pub fn fit_size(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (1, 1);
    }
    let lim_w = max_w.clamp(1, MAX_FRAME_SIDE).min(src_w) as f64;
    let lim_h = max_h.clamp(1, MAX_FRAME_SIDE).min(src_h) as f64;
    let scale = (lim_w / f64::from(src_w))
        .min(lim_h / f64::from(src_h))
        .min(1.0);
    let w = (f64::from(src_w) * scale).round().max(1.0) as u32;
    let h = (f64::from(src_h) * scale).round().max(1.0) as u32;
    (w.min(MAX_FRAME_SIDE), h.min(MAX_FRAME_SIDE))
}

/// 将 32 位 BGRA 缓冲区按 `rotation_cw_deg`（0、90、180、270 度顺时针）转正并缩放到
/// `dst_w × dst_h` 的不透明 RGBA 位图。
///
/// 尺寸与方向完全一致时走逐行直拷路径，否则做双线性插值；通道顺序固定为 R、G、B、255。
#[cfg_attr(not(any(target_os = "macos", windows, test)), allow(dead_code))]
pub(crate) fn bgra_to_rgba_scaled(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    stride: usize,
    dst_w: u32,
    dst_h: u32,
    rotation_cw_deg: i32,
) -> Pixels {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    let rot = rotation_cw_deg.rem_euclid(360);
    let len = dst_w as usize * dst_h as usize * 4;
    let mut rgba = vec![0u8; len];
    if src_w == 0
        || src_h == 0
        || stride < src_w as usize * 4
        || src.len() < (src_h as usize - 1) * stride + src_w as usize * 4
    {
        return Pixels {
            width: dst_w,
            height: dst_h,
            rgba,
        };
    }

    // 未旋转且无需缩放：逐像素交换 B/R 通道并置 A = 255。
    if rot == 0 && src_w == dst_w && src_h == dst_h {
        let row_bytes = dst_w as usize * 4;
        for y in 0..dst_h as usize {
            let srow = &src[y * stride..y * stride + row_bytes];
            let drow = &mut rgba[y * row_bytes..(y + 1) * row_bytes];
            for (sp, dp) in srow
                .as_chunks::<4>()
                .0
                .iter()
                .zip(drow.as_chunks_mut::<4>().0.iter_mut())
            {
                dp[0] = sp[2];
                dp[1] = sp[1];
                dp[2] = sp[0];
                dp[3] = 255;
            }
        }
        return Pixels {
            width: dst_w,
            height: dst_h,
            rgba,
        };
    }

    // 16.16 定点双线性采样：映射显示坐标到未旋转的源帧坐标。
    let (sw, sh) = (src_w as i64, src_h as i64);
    let (dw, dh) = (dst_w as i64, dst_h as i64);
    let max_sx = (src_w - 1) as i64;
    let max_sy = (src_h - 1) as i64;

    for dy in 0..dh {
        // 归一化中心 (dy + 0.5) / dh，采用 16 位小数精度。
        let v_fp = ((dy * 2 + 1) << 15) / dh;
        let row_out =
            &mut rgba[dy as usize * dst_w as usize * 4..(dy as usize + 1) * dst_w as usize * 4];
        for (dx, dp) in (0..dw).zip(row_out.as_chunks_mut::<4>().0.iter_mut()) {
            let u_fp = ((dx * 2 + 1) << 15) / dw;
            let (su_fp, sv_fp) = match rot {
                90 => (v_fp, (1 << 16) - u_fp),
                180 => ((1 << 16) - u_fp, (1 << 16) - v_fp),
                270 => ((1 << 16) - v_fp, u_fp),
                _ => (u_fp, v_fp),
            };
            // 源坐标 (su * sw - 0.5, sv * sh - 0.5)，以 16.16 定点表示。
            let sx_fp = (su_fp * sw - (1 << 15)).clamp(0, max_sx << 16);
            let sy_fp = (sv_fp * sh - (1 << 15)).clamp(0, max_sy << 16);

            let x0 = (sx_fp >> 16) as usize;
            let y0 = (sy_fp >> 16) as usize;
            let x1 = (x0 + 1).min(max_sx as usize);
            let y1 = (y0 + 1).min(max_sy as usize);
            let fx = (sx_fp & 0xFFFF) as u32 >> 8; // 0..255
            let fy = (sy_fp & 0xFFFF) as u32 >> 8; // 0..255
            let ix = 256 - fx;
            let iy = 256 - fy;

            let w00 = ix * iy;
            let w10 = fx * iy;
            let w01 = ix * fy;
            let w11 = fx * fy;

            let i00 = y0 * stride + x0 * 4;
            let i10 = y0 * stride + x1 * 4;
            let i01 = y1 * stride + x0 * 4;
            let i11 = y1 * stride + x1 * 4;

            let r = (u32::from(src[i00 + 2]) * w00
                + u32::from(src[i10 + 2]) * w10
                + u32::from(src[i01 + 2]) * w01
                + u32::from(src[i11 + 2]) * w11
                + 32768)
                >> 16;
            let g = (u32::from(src[i00 + 1]) * w00
                + u32::from(src[i10 + 1]) * w10
                + u32::from(src[i01 + 1]) * w01
                + u32::from(src[i11 + 1]) * w11
                + 32768)
                >> 16;
            let b = (u32::from(src[i00]) * w00
                + u32::from(src[i10]) * w10
                + u32::from(src[i01]) * w01
                + u32::from(src[i11]) * w11
                + 32768)
                >> 16;

            dp[0] = r as u8;
            dp[1] = g as u8;
            dp[2] = b as u8;
            dp[3] = 255;
        }
    }

    Pixels {
        width: dst_w,
        height: dst_h,
        rgba,
    }
}

#[cfg(test)]
mod tests;
