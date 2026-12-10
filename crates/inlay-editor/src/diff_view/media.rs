//! 差异视图中的媒体（图片、SVG、音视频）数据模型与状态。
//!
//! 位图和音视频差异直接以可视化/播放模式展示（[`MediaDiff::visual`] 恒为 `true`）；
//! SVG 默认以文本源码差异展示（[`MediaDiff::visual`] 默认为 `false`），顶栏和合并差异段头
//! 提供「视觉对比 / 源码差异」一键切换。

use std::any::Any;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use inlay_preview::image::{Picture, Pixels};
use inlay_preview::media::{MediaInfo, MediaKind};

use super::{LEFT, RIGHT};

/// 本机媒体自动加载的体积上限（64 MiB）；超过该大小或位于远端时改为按需流式提取/下载。
pub const AUTO_MEDIA_LIMIT: u64 = 64 << 20;

/// 图片 / 视觉 SVG 差异的对比模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageDiffMode {
    /// 并排对比（默认），支持联动缩放与平移。
    #[default]
    SideBySide,
    /// 卷帘滑块对比：两侧以较大尺寸为共同画布居中对齐，拖动竖向分割线对比。
    Swipe,
    /// 叠图透明对比：两侧以较大尺寸为共同画布居中对齐，调节上方新图不透明度。
    Overlay,
}

/// 媒体差异的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaDiffKind {
    /// 位图图片（PNG、JPEG、GIF、WebP、BMP、ICO、CUR）。
    Image,
    /// SVG 矢量图：默认展示文本源码差异，可切换到视觉对比。
    Svg,
    /// 音频或视频。
    AudioVideo(MediaKind),
}

/// 媒体差异一侧的原始数据来源，供按需流式提取/下载或失败重试使用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaSource {
    /// 磁盘文件（本机或远端虚拟路径）。
    File(PathBuf),
    /// Git 仓库对象库中的某个版本（`rev` 为空字符串表示暂存区）。
    GitBlob {
        /// 仓库根目录（可为本机或远端虚拟路径）。
        root: PathBuf,
        /// 版本名（提交号、`"HEAD"` 或 `""` 暂存区）。
        rev: String,
        /// 文件路径。
        path: PathBuf,
    },
    /// 已拉取到本地或远端 `.git/lfs/objects/` 的 Git LFS 实体文件。
    LfsObject {
        /// LFS 对象实体路径。
        object_path: PathBuf,
        /// 对应的逻辑文件路径（保留扩展名和 `@2x` 信息）。
        logical_path: PathBuf,
    },
}

impl MediaSource {
    /// 返回用于识别扩展名和文件名的逻辑路径。
    pub fn logical_path(&self) -> &Path {
        match self {
            MediaSource::File(path) | MediaSource::GitBlob { path, .. } => path,
            MediaSource::LfsObject { logical_path, .. } => logical_path,
        }
    }
}

/// 本地可直接交给媒体引擎打开的文件路径，附带可选的临时文件生命周期守卫。
///
/// 守卫通过 `Arc` 共享：播放会话克隆一份后，即使差异标签先关闭，临时文件也会在播放线程彻底
/// 释放文件句柄后才自动删除（Windows 必需）。
#[derive(Clone)]
pub struct TempMedia {
    path: PathBuf,
    guard: Option<Arc<dyn Any + Send + Sync>>,
}

impl TempMedia {
    /// 引用工作区中已存在的本机文件（不删除）。
    pub fn local(path: PathBuf) -> Self {
        Self { path, guard: None }
    }

    /// 持有提取/下载到本机临时目录的文件，随最后一个持有者释放而删除。
    pub fn temporary(path: PathBuf, guard: Arc<dyn Any + Send + Sync>) -> Self {
        Self {
            path,
            guard: Some(guard),
        }
    }

    /// 返回本机磁盘路径。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 返回内部临时文件守卫的共享引用（供播放会话延长临时文件寿命）。
    pub fn guard(&self) -> Option<Arc<dyn Any + Send + Sync>> {
        self.guard.clone()
    }
}

impl fmt::Debug for TempMedia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TempMedia")
            .field("path", &self.path)
            .field("temporary", &self.guard.is_some())
            .finish()
    }
}

/// 媒体差异一侧的状态。
#[derive(Debug, Clone)]
pub enum MediaSideState {
    /// 该侧不存在该文件（新增或删除）。
    Absent,
    /// 等待后台渲染或探测（例如 SVG 尚未完成光栅化）。
    Pending,
    /// 文件超过自动加载阈值或位于远端，等待用户点击提取/下载。
    NeedsFetch {
        /// 文件字节大小（已知时 > 0）。
        size: u64,
        /// 是否位于远端主机（决定文案用「下载」还是「提取」）。
        remote: bool,
        /// 用于提取/下载的数据来源。
        source: MediaSource,
    },
    /// 正在后台流式提取/下载或解码。
    Fetching {
        /// 已读取/写入的字节数。
        downloaded: u64,
        /// 总字节数（未知时为 0）。
        total: u64,
        /// 是否位于远端主机。
        remote: bool,
        /// 取消时回退到 `NeedsFetch` 所需的数据来源。
        source: MediaSource,
    },
    /// 遇到尚未拉取的 Git LFS 指针文件。
    LfsPointer {
        /// SHA-256 对象散列。
        oid: String,
        /// 指针记录的实际文件大小（字节）。
        size: u64,
    },
    /// 图片或 SVG 已解码就绪。
    Image(Arc<Picture>),
    /// 音视频已落盘就绪，可直接打开播放或截取首帧。
    AudioVideo {
        /// 本机文件路径及可选临时文件守卫。
        media: TempMedia,
        /// 文件大小（字节）。
        size: u64,
        /// 媒体种类（视频或音频）。
        kind: MediaKind,
        /// 格式标签（例如 `"MP4"`、`"MP3"`）。
        format: &'static str,
        /// 静态元数据与可选首帧像素（用于合并差异静态预览和元信息展示）。
        thumb: Option<(MediaInfo, Option<Arc<Pixels>>)>,
    },
    /// 读取、提取或解码失败。
    Failed {
        /// 给用户展示的失败原因。
        reason: String,
        /// 允许用户重新触发提取/下载的原始信息。
        retry: Option<(u64, bool, MediaSource)>,
    },
}

impl MediaSideState {
    /// 该侧是否不存在文件。
    pub fn is_absent(&self) -> bool {
        matches!(self, MediaSideState::Absent)
    }

    /// 该侧已知的文件字节大小（未知或不存在时为 `None`）。
    pub fn file_size(&self) -> Option<u64> {
        match self {
            MediaSideState::Absent | MediaSideState::Pending => None,
            MediaSideState::NeedsFetch { size, .. }
            | MediaSideState::LfsPointer { size, .. }
            | MediaSideState::AudioVideo { size, .. } => Some(*size),
            MediaSideState::Fetching { total, .. } if *total > 0 => Some(*total),
            MediaSideState::Image(pic) => Some(pic.file_size),
            MediaSideState::Failed {
                retry: Some((size, ..)),
                ..
            } if *size > 0 => Some(*size),
            _ => None,
        }
    }

    /// 若已解码为图片，返回该图片。
    pub fn picture(&self) -> Option<&Arc<Picture>> {
        match self {
            MediaSideState::Image(pic) => Some(pic),
            _ => None,
        }
    }
}

/// 附加在 [`super::DiffView`] 上的媒体差异数据与视图控制状态。
#[derive(Debug)]
pub struct MediaDiff {
    /// 媒体类别（位图 / SVG / 音视频）。
    pub kind: MediaDiffKind,
    /// 两侧内容是否已知完全一致。
    pub identical: bool,
    /// 是否以媒体视觉/播放器视图绘制正文（位图和音视频恒为 `true`，SVG 默认 `false`）。
    pub visual: bool,
    /// 左侧（改动前）和右侧（改动后）的状态。
    pub sides: [MediaSideState; 2],
    /// 图片 / 视觉 SVG 差异的展示模式。
    pub image_mode: ImageDiffMode,
    /// 卷帘模式下分割线的相对横坐标（0.0 到 1.0，默认 0.5）。
    pub swipe: f32,
    /// 叠图模式下右侧新图的不透明度（0.0 到 1.0，默认 0.5）。
    pub overlay_opacity: f32,
    /// 音视频对比是否开启同步播放（默认关闭，左右单活互斥）。
    pub sync_playback: bool,
    /// SVG 视觉对比两侧已渲染对应的文本版本号，用于检测编辑后重新渲染。
    pub svg_revisions: [Option<u64>; 2],
    /// SVG 解析相对 `<image>` 路径时的基础目录。
    pub svg_base: Option<PathBuf>,
    /// 两侧轻量指纹（如 Git blob OID、大小与修改时间），用于在刷新时保留已提取状态。
    pub signatures: [Option<String>; 2],
    /// 两侧原始字节内容摘要 `(FNV-64, 字节数)`，用于在刷新复用一侧后仍能准确判断两侧是否一致。
    pub content_hashes: [Option<(u64, u64)>; 2],
}

impl MediaDiff {
    /// 创建位图图片差异。
    pub fn image(sides: [MediaSideState; 2], identical: bool) -> Self {
        Self {
            kind: MediaDiffKind::Image,
            identical,
            visual: true,
            sides,
            image_mode: ImageDiffMode::SideBySide,
            swipe: 0.5,
            overlay_opacity: 0.5,
            sync_playback: false,
            svg_revisions: [None, None],
            svg_base: None,
            signatures: [None, None],
            content_hashes: [None, None],
        }
    }

    /// 创建音视频差异。
    pub fn audio_video(kind: MediaKind, sides: [MediaSideState; 2], identical: bool) -> Self {
        Self {
            kind: MediaDiffKind::AudioVideo(kind),
            identical,
            visual: true,
            sides,
            image_mode: ImageDiffMode::SideBySide,
            swipe: 0.5,
            overlay_opacity: 0.5,
            sync_playback: false,
            svg_revisions: [None, None],
            svg_base: None,
            signatures: [None, None],
            content_hashes: [None, None],
        }
    }

    /// 创建附加到文本差异上的 SVG 视觉对比元数据（默认保持源码差异模式）。
    pub fn svg(old_missing: bool, new_missing: bool, base: Option<PathBuf>) -> Self {
        let side = |missing| {
            if missing {
                MediaSideState::Absent
            } else {
                MediaSideState::Pending
            }
        };
        Self {
            kind: MediaDiffKind::Svg,
            identical: false,
            visual: false,
            sides: [side(old_missing), side(new_missing)],
            image_mode: ImageDiffMode::SideBySide,
            swipe: 0.5,
            overlay_opacity: 0.5,
            sync_playback: false,
            svg_revisions: [None, None],
            svg_base: base,
            signatures: [None, None],
            content_hashes: [None, None],
        }
    }

    /// 是否按图片方式对比（位图或处于视觉对比模式的 SVG）。
    pub fn is_image_visual(&self) -> bool {
        matches!(self.kind, MediaDiffKind::Image)
            || (self.kind == MediaDiffKind::Svg && self.visual)
    }

    /// 是否为音视频差异。
    pub fn is_audio_video(&self) -> bool {
        matches!(self.kind, MediaDiffKind::AudioVideo(_))
    }

    /// 两侧是否都存在文件（非纯新增、非纯删除）。
    pub fn has_both_sides(&self) -> bool {
        !self.sides[LEFT].is_absent() && !self.sides[RIGHT].is_absent()
    }

    /// 两侧均已解码出图片时，返回 `(左侧图片, 右侧图片)`。
    pub fn both_pictures(&self) -> Option<(&Arc<Picture>, &Arc<Picture>)> {
        Some((self.sides[LEFT].picture()?, self.sides[RIGHT].picture()?))
    }

    /// 仅有一侧存在文件时，返回存在的那一侧下标（[`LEFT`] 或 [`RIGHT`]）。
    pub fn single_side(&self) -> Option<usize> {
        match (self.sides[LEFT].is_absent(), self.sides[RIGHT].is_absent()) {
            (false, true) => Some(LEFT),
            (true, false) => Some(RIGHT),
            _ => None,
        }
    }

    /// 刷新差异时从旧视图继承交互状态（对比模式、卷帘位置、透明度、同步播放开关、SVG 视觉模式，
    /// 以及指纹未变一侧已经按需下载/解码好的结果）。
    pub fn inherit(&mut self, old: &MediaDiff) {
        if self.kind != old.kind {
            return;
        }
        self.image_mode = old.image_mode;
        self.swipe = old.swipe;
        self.overlay_opacity = old.overlay_opacity;
        self.sync_playback = old.sync_playback;
        if self.kind == MediaDiffKind::Svg {
            self.visual = old.visual;
        }
        for side in [LEFT, RIGHT] {
            if self.signatures[side].is_some()
                && self.signatures[side] == old.signatures[side]
                && matches!(
                    old.sides[side],
                    MediaSideState::Image(_)
                        | MediaSideState::AudioVideo { .. }
                        | MediaSideState::Fetching { .. }
                )
            {
                self.sides[side] = old.sides[side].clone();
                if self.content_hashes[side].is_none() {
                    self.content_hashes[side] = old.content_hashes[side];
                }
                if self.kind == MediaDiffKind::Svg
                    && matches!(self.sides[side], MediaSideState::Image(_))
                {
                    // 新构造的文本差异修订号从 0 起算，内容指纹未变时无需重复光栅化。
                    self.svg_revisions[side] = Some(0);
                }
            }
        }
    }

    /// 在合并差异标签中渲染该媒体段正文时的固定高度（逻辑像素）。
    pub fn combined_height_px(&self) -> f32 {
        let all_prompt = self.sides.iter().all(|s| {
            matches!(
                s,
                MediaSideState::Absent
                    | MediaSideState::NeedsFetch { .. }
                    | MediaSideState::Fetching { .. }
                    | MediaSideState::LfsPointer { .. }
                    | MediaSideState::Failed { .. }
            )
        });
        if all_prompt {
            return 140.0;
        }
        match self.kind {
            MediaDiffKind::Image | MediaDiffKind::Svg => {
                if self.has_both_sides() {
                    320.0
                } else {
                    260.0
                }
            }
            MediaDiffKind::AudioVideo(MediaKind::Video) => 256.0,
            MediaDiffKind::AudioVideo(MediaKind::Audio) => 176.0,
        }
    }
}
