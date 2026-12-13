//! 仅识别音视频文件和 Markdown 链接，播放交给外部应用。
use std::path::Path;
/// 媒体文件种类：视频或音频。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// 视频（可能含音轨）。
    Video,
    /// 纯音频。
    Audio,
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

/// `path` 是否按扩展名识别为音视频文件。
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

#[cfg(test)]
mod tests;
