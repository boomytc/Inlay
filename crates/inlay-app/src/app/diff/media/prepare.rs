//! 媒体（图片、SVG、音视频）差异的后台探测、自动加载、Git LFS 识别与流式提取落盘。
//!
//! 所有入口（Git 提交视图、Git 日志、提交与工作区比较、储藏/历史预览、文件两两比较、`--diff`、
//! 合并差异）统一复用本模块。本机且不超过 [`AUTO_MEDIA_LIMIT`]（64 MiB）的媒体自动加载；
//! 超过阈值或位于远端时返回 [`MediaSideState::NeedsFetch`]，由用户按需触发流式提取/下载；
//! 遇到未拉取的 Git LFS 指针时返回 [`MediaSideState::LfsPointer`]。

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use inlay_editor::diff_view::{
    AUTO_MEDIA_LIMIT, DiffSide, DiffView, MediaDiff, MediaDiffKind, MediaSideState, MediaSource,
    TempMedia,
};
use inlay_editor::format::Cancel;
use inlay_editor::git::{
    BlobMeta, CommitFile, Git, LFS_POINTER_MAX, VersionContent, lfs_object_path, parse_lfs_pointer,
};
use inlay_editor::shell::Shell;
use inlay_i18n::t;
use inlay_preview::image::{self, Picture};
use inlay_preview::media::{self, MediaKind};
use inlay_preview::svg;
use tempfile::TempPath;

use crate::app::git::DiffKind;
use crate::app::git::log::short;
use crate::app::preview::images::system_glyphs;
use crate::app::preview::media::ffmpeg;

/// 远端或大文件分块复制大小（1 MiB）。
const STREAM_CHUNK: u32 = 1 << 20;
/// 合并差异与静态预览截取首帧的尺寸上限（物理像素）。
const THUMB_MAX_W: u32 = 720;
const THUMB_MAX_H: u32 = 420;

/// 按路径扩展名识别媒体差异类别；非图片/SVG/音视频时返回 `None`。
pub(crate) fn classify_path(path: &Path) -> Option<MediaDiffKind> {
    if image::is_image(path) {
        Some(MediaDiffKind::Image)
    } else if image::is_svg(path) {
        Some(MediaDiffKind::Svg)
    } else {
        media::kind_of(path).map(MediaDiffKind::AudioVideo)
    }
}

/// 按一对路径判断两两比较是否属于媒体差异（两张位图、位图与 SVG、两段音视频，或两份 SVG）。
pub(crate) fn classify_pair(left: &Path, right: &Path) -> Option<MediaDiffKind> {
    match (classify_path(left), classify_path(right)) {
        (Some(MediaDiffKind::Image), Some(MediaDiffKind::Image))
        | (Some(MediaDiffKind::Image), Some(MediaDiffKind::Svg))
        | (Some(MediaDiffKind::Svg), Some(MediaDiffKind::Image)) => Some(MediaDiffKind::Image),
        (Some(MediaDiffKind::Svg), Some(MediaDiffKind::Svg)) => Some(MediaDiffKind::Svg),
        (Some(MediaDiffKind::AudioVideo(a)), Some(MediaDiffKind::AudioVideo(b))) => {
            let kind = if a == MediaKind::Video || b == MediaKind::Video {
                MediaKind::Video
            } else {
                MediaKind::Audio
            };
            Some(MediaDiffKind::AudioVideo(kind))
        }
        _ => None,
    }
}

/// 若路径是 SVG，则给已构造好的文本 [`DiffView`] 附加 SVG 视觉对比元数据（默认保持源码差异模式）。
///
/// 同时检测未拉取的 Git LFS 指针并记录两侧内容轻量指纹，以便刷新时复用未变动侧的光栅化结果。
pub(crate) fn attach_svg_media(view: &mut DiffView, path: &Path) {
    attach_svg_media_with_absent(view, path, view.old.missing, view.new.missing);
}

/// 同 [`attach_svg_media`]，允许调用方显式指定某侧在语义上不存在（例如根提交之前 `old == None`）。
pub(crate) fn attach_svg_media_with_absent(
    view: &mut DiffView,
    path: &Path,
    old_absent: bool,
    new_absent: bool,
) {
    if !image::is_svg(path) {
        return;
    }
    let base = path.parent().map(Path::to_path_buf);
    let mut media = MediaDiff::svg(old_absent, new_absent, base);
    for (idx, (side, absent)) in [(&view.old, old_absent), (&view.new, new_absent)]
        .into_iter()
        .enumerate()
    {
        if absent {
            media.signatures[idx] = Some("absent".to_owned());
            continue;
        }
        let text = side.text.to_string();
        let bytes = text.as_bytes();
        let (hash, len) = bytes_fingerprint(bytes);
        media.signatures[idx] = Some(format!("svg:{hash:016x}:{len}"));
        media.content_hashes[idx] = Some((hash, len));
        if let Some(pointer) = parse_lfs_pointer(bytes) {
            media.sides[idx] = MediaSideState::LfsPointer {
                oid: pointer.oid,
                size: pointer.size,
            };
        }
    }
    view.media = Some(media);
}

/// 计算原始字节的轻量内容摘要 `(FNV-64, 字节数)`。
fn bytes_fingerprint(bytes: &[u8]) -> (u64, u64) {
    let mut hasher = inlay_core::hash::Fnv::new();
    hasher.write(bytes);
    (hasher.finish(), bytes.len() as u64)
}

/// 刷新差异时从现有视图携带的轻量指纹与已就绪侧状态，避免未变动侧重复提取临时文件与解码。
pub(crate) struct ReuseMedia {
    pub(crate) signatures: [Option<String>; 2],
    pub(crate) sides: [MediaSideState; 2],
    pub(crate) content_hashes: [Option<(u64, u64)>; 2],
}

impl ReuseMedia {
    /// 从现有 [`MediaDiff`] 提取可复用的指纹与就绪状态（仅 `Arc` 克隆，无 IO）。
    pub(crate) fn from_media(media: &MediaDiff) -> Self {
        Self {
            signatures: media.signatures.clone(),
            sides: media.sides.clone(),
            content_hashes: media.content_hashes,
        }
    }

    fn reuse(
        &self,
        side: usize,
        signature: &Option<String>,
    ) -> Option<(MediaSideState, Option<(u64, u64)>)> {
        if signature.is_some()
            && self.signatures[side] == *signature
            && matches!(
                self.sides[side],
                MediaSideState::Image(_) | MediaSideState::AudioVideo { .. }
            )
        {
            Some((self.sides[side].clone(), self.content_hashes[side]))
        } else {
            None
        }
    }
}

/// 探测一侧后的结果：界面状态、轻量指纹以及（若已在内存/本地自动加载）用于判等的数据。
struct ProbedSide {
    state: MediaSideState,
    signature: Option<String>,
    /// 自动加载到内存中的原始字节（图片判等用）。
    bytes: Option<Vec<u8>>,
    /// 原始字节轻量摘要 `(FNV-64, 字节数)`，在刷新复用一侧时仍可与另一侧字节判等。
    content_hash: Option<(u64, u64)>,
    /// Git blob OID 或 LFS SHA-256 OID（免读取判等用）。
    oid: Option<String>,
}

impl ProbedSide {
    fn absent() -> Self {
        Self {
            state: MediaSideState::Absent,
            signature: Some("absent".to_owned()),
            bytes: None,
            content_hash: None,
            oid: None,
        }
    }
}

/// 在后台准备 Git 提交视图的位图或音视频差异（`HEAD` / 暂存区 ↔ 暂存区 / 工作区）。
pub(crate) fn prepare_git_worktree_media(
    git: &Git,
    root: &Path,
    path: &Path,
    oid: Option<&str>,
    kind: DiffKind,
    media_kind: MediaDiffKind,
    reuse: Option<&ReuseMedia>,
) -> Result<DiffView, String> {
    let cancel = Cancel::default();
    let left_rev = match kind {
        DiffKind::Unstaged => "",
        DiffKind::Whole | DiffKind::Staged => "HEAD",
    };
    let left_reuse = reuse.map(|r| (r, inlay_editor::diff_view::LEFT));
    let right_reuse = reuse.map(|r| (r, inlay_editor::diff_view::RIGHT));
    let left = probe_git_blob(git, root, left_rev, path, media_kind, left_reuse, &cancel)?;
    let right = match kind {
        DiffKind::Staged => probe_git_blob(git, root, "", path, media_kind, right_reuse, &cancel)?,
        DiffKind::Whole | DiffKind::Unstaged => probe_disk_file(
            Some((git, root, &cancel)),
            path,
            media_kind,
            right_reuse,
            Some(git.shell()),
        ),
    };

    let old_title = match (kind, left.state.is_absent(), oid) {
        (DiffKind::Unstaged, true, _) => t!("git-diff-side-index-missing").to_owned(),
        (DiffKind::Unstaged, false, _) => t!("git-diff-side-index").to_owned(),
        (_, true, _) => t!("git-diff-side-head-missing").to_owned(),
        (_, false, Some(oid)) => format!("HEAD · {}", &oid[..oid.len().min(7)]),
        (_, false, None) => "HEAD".to_owned(),
    };
    let new_title = match (kind, right.state.is_absent()) {
        (DiffKind::Staged, true) => t!("git-diff-side-index-missing").to_owned(),
        (DiffKind::Staged, false) => t!("git-diff-side-index").to_owned(),
        (_, true) => t!("git-diff-side-worktree-deleted").to_owned(),
        (_, false) => t!("git-diff-side-worktree").to_owned(),
    };

    let mut view = build_media_view(media_kind, (old_title, left), (new_title, right));
    view.repo_path = Some(path.to_path_buf());
    view.snapshot_path = Some(path.to_path_buf());
    Ok(view)
}

/// 在后台准备两个提交之间单个媒体文件的差异（Git 日志、储藏/历史预览、合并差异提交视图）。
pub(crate) fn prepare_commit_media(
    git: &Git,
    root: &Path,
    (old_rev, new_rev): (Option<&str>, &str),
    file: &CommitFile,
    media_kind: MediaDiffKind,
    cancel: &Cancel,
) -> Result<DiffView, String> {
    let from = file.from.as_deref().unwrap_or(file.path.as_path());
    let left = match old_rev {
        Some(rev) => probe_git_blob(git, root, rev, from, media_kind, None, cancel)?,
        None => ProbedSide::absent(),
    };
    let right = probe_git_blob(git, root, new_rev, &file.path, media_kind, None, cancel)?;

    let side_title = |oid: Option<&str>, absent: bool| match (oid, absent) {
        (Some(oid), false) => short(oid).to_owned(),
        (Some(oid), true) => t!("git-diff-side-commit-missing", commit = short(oid)),
        (None, _) => t!("git-diff-side-before-root").to_owned(),
    };
    let old_title = side_title(old_rev, left.state.is_absent());
    let new_title = side_title(Some(new_rev), right.state.is_absent());

    let mut view = build_media_view(media_kind, (old_title, left), (new_title, right));
    view.snapshot_path = Some(file.path.clone());
    Ok(view)
}

/// 在后台准备某个历史版本/分支与工作区之间单个媒体文件的差异。
pub(crate) fn prepare_revision_worktree_media(
    git: &Git,
    root: &Path,
    rev: &str,
    left_titles: (String, String),
    right_title: String,
    path: &Path,
    media_kind: MediaDiffKind,
) -> Result<DiffView, String> {
    let cancel = Cancel::default();
    let left = probe_git_blob(git, root, rev, path, media_kind, None, &cancel)?;
    let right = probe_disk_file(
        Some((git, root, &cancel)),
        path,
        media_kind,
        None,
        Some(git.shell()),
    );
    let (left_title_present, left_title_missing) = left_titles;
    let old_title = if left.state.is_absent() {
        left_title_missing
    } else {
        left_title_present
    };
    let new_title = if right.state.is_absent() {
        t!("git-diff-side-worktree-deleted").to_owned()
    } else {
        right_title
    };
    let mut view = build_media_view(media_kind, (old_title, left), (new_title, right));
    view.snapshot_path = Some(path.to_path_buf());
    Ok(view)
}

/// 在后台准备两个磁盘文件（文件树 / 标签 / `--diff`）之间的媒体差异。
pub(crate) fn prepare_file_pair_media(
    paths: [PathBuf; 2],
    titles: [String; 2],
    media_kind: MediaDiffKind,
    shell: Option<&Shell>,
) -> Result<DiffView, String> {
    let [left_path, right_path] = paths;
    let left = probe_disk_file(None, &left_path, media_kind, None, shell);
    let right = probe_disk_file(None, &right_path, media_kind, None, shell);
    let [old_title, new_title] = titles;
    let mut view = build_media_view(media_kind, (old_title, left), (new_title, right));
    view.snapshot_path = Some(right_path);
    Ok(view)
}

/// 组装 [`DiffView`] 并根据两侧探测信息计算 `identical` 与 `signatures`。
fn build_media_view(
    media_kind: MediaDiffKind,
    (old_title, left): (String, ProbedSide),
    (new_title, right): (String, ProbedSide),
) -> DiffView {
    let identical = sides_identical(&left, &right);
    let old_missing = left.state.is_absent();
    let new_missing = right.state.is_absent();
    let signatures = [left.signature, right.signature];
    let content_hashes = [left.content_hash, right.content_hash];
    let sides = [left.state, right.state];

    let mut media = match media_kind {
        MediaDiffKind::Image | MediaDiffKind::Svg => MediaDiff::image(sides, identical),
        MediaDiffKind::AudioVideo(kind) => MediaDiff::audio_video(kind, sides, identical),
    };
    media.signatures = signatures;
    media.content_hashes = content_hashes;

    let language = inlay_syntax::detect("");
    let old_side = DiffSide::new(old_title, "", None, language).with_missing(old_missing);
    let new_side = DiffSide::new(new_title, "", None, language).with_missing(new_missing);
    DiffView::with_media_only(old_side, new_side, media)
}

/// 判断两侧媒体是否完全一致：优先比 OID，再比已读取字节或本机同体积文件内容。
fn sides_identical(left: &ProbedSide, right: &ProbedSide) -> bool {
    if left.state.is_absent() && right.state.is_absent() {
        return true;
    }
    if left.state.is_absent() || right.state.is_absent() {
        return false;
    }
    if let (Some(a), Some(b)) = (&left.oid, &right.oid) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (&left.bytes, &right.bytes) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (left.content_hash, right.content_hash) {
        return a == b;
    }
    if let (
        MediaSideState::AudioVideo {
            media: a, size: sa, ..
        },
        MediaSideState::AudioVideo {
            media: b, size: sb, ..
        },
    ) = (&left.state, &right.state)
    {
        if sa != sb {
            return false;
        }
        if a.path() == b.path() {
            return true;
        }
        if *sa <= AUTO_MEDIA_LIMIT {
            return files_equal(a.path(), b.path());
        }
    }
    false
}

/// 按块比较两个本机文件内容是否逐字节一致。
#[allow(
    clippy::disallowed_methods,
    reason = "TempMedia 路径必定位于本机文件系统"
)]
fn files_equal(a: &Path, b: &Path) -> bool {
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let mut ba = vec![0u8; 64 << 10];
    let mut bb = vec![0u8; 64 << 10];
    loop {
        let Ok(na) = fa.read(&mut ba) else {
            return false;
        };
        if na == 0 {
            return fb.read(&mut bb).is_ok_and(|nb| nb == 0);
        }
        if fb.read_exact(&mut bb[..na]).is_err() || ba[..na] != bb[..na] {
            return false;
        }
    }
}

/// 探测 Git 对象库中 `(root, rev, path)` 的一侧媒体：
/// - 先查 `blob_meta`（不读大对象）
/// - 若 ≤ 1 KiB 检查是否为 Git LFS 指针并尝试定位默认或 `lfs.storage` 中的实体
/// - 本机且 ≤ 64 MiB 时自动解码图片或落盘提取音视频并截首帧；远端或 > 64 MiB 返回 `NeedsFetch`
fn probe_git_blob(
    git: &Git,
    root: &Path,
    rev: &str,
    path: &Path,
    media_kind: MediaDiffKind,
    reuse: Option<(&ReuseMedia, usize)>,
    cancel: &Cancel,
) -> Result<ProbedSide, String> {
    let Some(meta) = git.blob_meta(root, rev, path, cancel)? else {
        return Ok(ProbedSide::absent());
    };
    let BlobMeta { oid, size } = meta;
    let remote = inlay_backend::is_remote(root);

    // 小对象先读出原始字节检查是否为 Git LFS 指针（即使在远端，≤ 1 KiB 往返代价极小且必须识别 LFS）。
    let mut small_raw: Option<Vec<u8>> = None;
    if size <= LFS_POINTER_MAX
        && let Ok(VersionContent::Bytes(raw)) =
            git.blob_bytes(root, rev, path, LFS_POINTER_MAX, cancel)
    {
        if let Some(pointer) = parse_lfs_pointer(&raw) {
            return Ok(probe_lfs_pointer(
                Some((git, cancel)),
                root,
                path,
                &pointer.oid,
                pointer.size,
                media_kind,
                reuse,
            ));
        }
        small_raw = Some(raw);
    }

    let source = MediaSource::GitBlob {
        root: root.to_path_buf(),
        rev: rev.to_owned(),
        path: path.to_path_buf(),
    };
    let signature = Some(format!("blob:{oid}"));

    if let Some((prev, side)) = reuse
        && let Some((state, content_hash)) = prev.reuse(side, &signature)
    {
        return Ok(ProbedSide {
            state,
            signature,
            bytes: None,
            content_hash,
            oid: Some(oid),
        });
    }

    if remote || size > AUTO_MEDIA_LIMIT {
        return Ok(ProbedSide {
            state: MediaSideState::NeedsFetch {
                size,
                remote,
                source,
            },
            signature,
            bytes: None,
            content_hash: None,
            oid: Some(oid),
        });
    }

    // 本机且 ≤ 64 MiB：自动加载。
    match media_kind {
        MediaDiffKind::Image | MediaDiffKind::Svg => {
            if let Some(raw) = small_raw {
                let decoded = decode_image_bytes(Some(path), &raw, size, remote, source.clone());
                if matches!(decoded, MediaSideState::Image(_)) || git.untrusted(root).is_some() {
                    let content_hash = Some(bytes_fingerprint(&raw));
                    return Ok(ProbedSide {
                        state: decoded,
                        signature,
                        bytes: Some(raw),
                        content_hash,
                        oid: Some(oid),
                    });
                }
                // 小文件解码失败且仓库可信时，再尝试套用非 LFS 过滤器（如 `git-crypt`）。
                if let Ok(VersionContent::Bytes(filtered)) =
                    git.blob_bytes_filtered(root, rev, path, AUTO_MEDIA_LIMIT, cancel)
                {
                    let state =
                        decode_image_bytes(Some(path), &filtered, size, remote, source.clone());
                    if matches!(state, MediaSideState::Image(_)) {
                        let content_hash = Some(bytes_fingerprint(&filtered));
                        return Ok(ProbedSide {
                            state,
                            signature,
                            bytes: Some(filtered),
                            content_hash,
                            oid: Some(oid),
                        });
                    }
                }
                let content_hash = Some(bytes_fingerprint(&raw));
                return Ok(ProbedSide {
                    state: decoded,
                    signature,
                    bytes: Some(raw),
                    content_hash,
                    oid: Some(oid),
                });
            }
            match git.blob_bytes_filtered(root, rev, path, AUTO_MEDIA_LIMIT, cancel) {
                Ok(VersionContent::Bytes(bytes)) => {
                    let state = decode_image_bytes(Some(path), &bytes, size, remote, source);
                    let content_hash = Some(bytes_fingerprint(&bytes));
                    Ok(ProbedSide {
                        state,
                        signature,
                        bytes: Some(bytes),
                        content_hash,
                        oid: Some(oid),
                    })
                }
                Ok(VersionContent::Absent) => Ok(ProbedSide::absent()),
                Ok(VersionContent::TooLarge(actual)) => Ok(ProbedSide {
                    state: MediaSideState::NeedsFetch {
                        size: actual,
                        remote,
                        source,
                    },
                    signature,
                    bytes: None,
                    content_hash: None,
                    oid: Some(oid),
                }),
                Err(reason) => Ok(ProbedSide {
                    state: MediaSideState::Failed {
                        reason,
                        retry: Some((size, remote, source)),
                    },
                    signature,
                    bytes: None,
                    content_hash: None,
                    oid: Some(oid),
                }),
            }
        }
        MediaDiffKind::AudioVideo(kind) => {
            if cancel.is_cancelled() {
                return Err(t!("editor-process-cancelled").to_owned());
            }
            let local_cancel = AtomicBool::new(false);
            let extracted = extract_source_to_temp(Some(git), &source, &local_cancel, |_| {});
            let state = match extracted {
                Ok((temp_path, written)) => {
                    if cancel.is_cancelled() {
                        return Err(t!("editor-process-cancelled").to_owned());
                    }
                    build_audio_video_state(
                        TempMedia::temporary(temp_path.to_path_buf(), Arc::new(temp_path)),
                        path,
                        written.max(size),
                        kind,
                        Some(git.shell()),
                        &local_cancel,
                    )
                }
                Err(reason) => MediaSideState::Failed {
                    reason,
                    retry: Some((size, remote, source)),
                },
            };
            Ok(ProbedSide {
                state,
                signature,
                bytes: None,
                content_hash: None,
                oid: Some(oid),
            })
        }
    }
}

/// 探测磁盘文件（工作区或文件两两比较）的一侧媒体。
fn probe_disk_file(
    git_ctx: Option<(&Git, &Path, &Cancel)>,
    path: &Path,
    media_kind: MediaDiffKind,
    reuse: Option<(&ReuseMedia, usize)>,
    shell: Option<&Shell>,
) -> ProbedSide {
    let meta = match inlay_backend::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if inlay_backend::fs::is_absent(&e) => return ProbedSide::absent(),
        Err(e) => {
            return ProbedSide {
                state: MediaSideState::Failed {
                    reason: e.to_string(),
                    retry: None,
                },
                signature: None,
                bytes: None,
                content_hash: None,
                oid: None,
            };
        }
    };
    if !meta.is_file() {
        return ProbedSide {
            state: MediaSideState::Failed {
                reason: t!("preview-image-not-regular-file").to_owned(),
                retry: None,
            },
            signature: None,
            bytes: None,
            content_hash: None,
            oid: None,
        };
    }

    let size = meta.len;
    let remote = inlay_backend::is_remote(path);
    let signature = Some(format!(
        "file:{}:{size}:{:?}",
        path.display(),
        meta.modified
    ));

    // 小文件检查是否为未检出实体的 Git LFS 指针。
    if size <= LFS_POINTER_MAX
        && let Ok(raw) = inlay_backend::fs::read(path)
        && let Some(pointer) = parse_lfs_pointer(&raw)
    {
        if let Some((git, root, cancel)) = git_ctx {
            return probe_lfs_pointer(
                Some((git, cancel)),
                root,
                path,
                &pointer.oid,
                pointer.size,
                media_kind,
                reuse,
            );
        }
        return ProbedSide {
            state: MediaSideState::LfsPointer {
                oid: pointer.oid.clone(),
                size: pointer.size,
            },
            signature: Some(format!("lfs:{}", pointer.oid)),
            bytes: None,
            content_hash: None,
            oid: Some(pointer.oid),
        };
    }

    if let Some((prev, side)) = reuse
        && let Some((state, content_hash)) = prev.reuse(side, &signature)
    {
        return ProbedSide {
            state,
            signature,
            bytes: None,
            content_hash,
            oid: None,
        };
    }

    let source = MediaSource::File(path.to_path_buf());
    if remote || size > AUTO_MEDIA_LIMIT {
        return ProbedSide {
            state: MediaSideState::NeedsFetch {
                size,
                remote,
                source,
            },
            signature,
            bytes: None,
            content_hash: None,
            oid: None,
        };
    }

    match media_kind {
        MediaDiffKind::Image | MediaDiffKind::Svg => match inlay_backend::fs::read(path) {
            Ok(bytes) => {
                let state = decode_image_bytes(Some(path), &bytes, size, remote, source);
                let content_hash = Some(bytes_fingerprint(&bytes));
                ProbedSide {
                    state,
                    signature,
                    bytes: Some(bytes),
                    content_hash,
                    oid: None,
                }
            }
            Err(e) => ProbedSide {
                state: MediaSideState::Failed {
                    reason: e.to_string(),
                    retry: Some((size, remote, source)),
                },
                signature,
                bytes: None,
                content_hash: None,
                oid: None,
            },
        },
        MediaDiffKind::AudioVideo(kind) => {
            // 本机工作区音视频文件已落盘：直接就地读取，无需复制到临时目录。
            let local_cancel = AtomicBool::new(git_ctx.is_some_and(|(_, _, c)| c.is_cancelled()));
            let effective_shell = shell.or_else(|| git_ctx.map(|(git, _, _)| git.shell()));
            let state = build_audio_video_state(
                TempMedia::local(path.to_path_buf()),
                path,
                size,
                kind,
                effective_shell,
                &local_cancel,
            );
            ProbedSide {
                state,
                signature,
                bytes: None,
                content_hash: None,
                oid: None,
            }
        }
    }
}

/// 处理检测到的 Git LFS 指针：若 `.git/lfs/objects/` 或 `lfs.storage` 中存在实体则按本机/远端和
/// 体积策略加载，否则返回明确提示的 [`MediaSideState::LfsPointer`]。
fn probe_lfs_pointer(
    git_ctx: Option<(&Git, &Cancel)>,
    root: &Path,
    logical_path: &Path,
    oid: &str,
    declared_size: u64,
    media_kind: MediaDiffKind,
    reuse: Option<(&ReuseMedia, usize)>,
) -> ProbedSide {
    let signature = Some(format!("lfs:{oid}"));
    let found = match git_ctx {
        Some((git, cancel)) => git.lfs_object_path(root, oid, cancel),
        None => lfs_object_path(root, oid),
    };
    let Some(object_path) = found else {
        return ProbedSide {
            state: MediaSideState::LfsPointer {
                oid: oid.to_owned(),
                size: declared_size,
            },
            signature,
            bytes: None,
            content_hash: None,
            oid: Some(oid.to_owned()),
        };
    };
    if let Some((prev, side)) = reuse
        && let Some((state, content_hash)) = prev.reuse(side, &signature)
    {
        return ProbedSide {
            state,
            signature,
            bytes: None,
            content_hash,
            oid: Some(oid.to_owned()),
        };
    }
    let remote = inlay_backend::is_remote(&object_path);
    let size = inlay_backend::fs::metadata(&object_path).map_or(declared_size, |m| m.len);
    let source = MediaSource::LfsObject {
        object_path: object_path.clone(),
        logical_path: logical_path.to_path_buf(),
    };
    if remote || size > AUTO_MEDIA_LIMIT {
        return ProbedSide {
            state: MediaSideState::NeedsFetch {
                size,
                remote,
                source,
            },
            signature,
            bytes: None,
            content_hash: None,
            oid: Some(oid.to_owned()),
        };
    }

    match media_kind {
        MediaDiffKind::Image | MediaDiffKind::Svg => match inlay_backend::fs::read(&object_path) {
            Ok(bytes) => {
                let state = decode_image_bytes(Some(logical_path), &bytes, size, remote, source);
                let content_hash = Some(bytes_fingerprint(&bytes));
                ProbedSide {
                    state,
                    signature,
                    bytes: Some(bytes),
                    content_hash,
                    oid: Some(oid.to_owned()),
                }
            }
            Err(e) => ProbedSide {
                state: MediaSideState::Failed {
                    reason: e.to_string(),
                    retry: Some((size, remote, source)),
                },
                signature,
                bytes: None,
                content_hash: None,
                oid: Some(oid.to_owned()),
            },
        },
        MediaDiffKind::AudioVideo(kind) => {
            // LFS 对象文件没有扩展名，音视频引擎需要原扩展名，复制到带后缀的临时文件。
            let local_cancel = AtomicBool::new(git_ctx.is_some_and(|(_, c)| c.is_cancelled()));
            let effective_shell = git_ctx.map(|(git, _)| git.shell());
            let extracted = extract_source_to_temp(None, &source, &local_cancel, |_| {});
            let state = match extracted {
                Ok((temp_path, written)) => build_audio_video_state(
                    TempMedia::temporary(temp_path.to_path_buf(), Arc::new(temp_path)),
                    logical_path,
                    written.max(size),
                    kind,
                    effective_shell,
                    &local_cancel,
                ),
                Err(reason) => MediaSideState::Failed {
                    reason,
                    retry: Some((size, remote, source)),
                },
            };
            ProbedSide {
                state,
                signature,
                bytes: None,
                content_hash: None,
                oid: Some(oid.to_owned()),
            }
        }
    }
}

/// 解码图片或 SVG 字节（支持 SVG 与位图混比场景）。
fn decode_image_bytes(
    logical_path: Option<&Path>,
    bytes: &[u8],
    size: u64,
    remote: bool,
    source: MediaSource,
) -> MediaSideState {
    let decoded = if logical_path.is_some_and(image::is_svg) {
        let base = logical_path.and_then(|p| p.parent());
        let text = String::from_utf8_lossy(bytes);
        svg::load(&text, base, Some(system_glyphs()))
    } else {
        image::load_bytes_named(logical_path, bytes)
    };
    match decoded {
        Ok(pic) => MediaSideState::Image(Arc::new(pic)),
        Err(reason) => MediaSideState::Failed {
            reason,
            retry: Some((size, remote, source)),
        },
    }
}

/// 构造就绪的音视频侧状态，并尝试截取静态首帧与元数据（原生解码器不支持时优先尝试本机
/// `FFmpeg` 回退；仍不可用时保留 `thumb: None`，播放时由 `MediaSession` 引导转码）。
pub(crate) fn build_audio_video_state(
    temp_media: TempMedia,
    logical_path: &Path,
    size: u64,
    fallback_kind: MediaKind,
    shell: Option<&Shell>,
    cancel: &AtomicBool,
) -> MediaSideState {
    let inferred_kind = media::kind_of(logical_path).unwrap_or(fallback_kind);
    let format = media::format_label(logical_path).unwrap_or(match inferred_kind {
        MediaKind::Video => "VIDEO",
        MediaKind::Audio => "AUDIO",
    });
    let thumb = media::first_frame(temp_media.path(), THUMB_MAX_W, THUMB_MAX_H)
        .or_else(|native_err| {
            // 仅对视频轨尝试 FFmpeg 首帧回退：纯音频或带专辑封面的音频不应被误判为视频。
            if inferred_kind != MediaKind::Video || cancel.load(Ordering::Relaxed) {
                return Err(native_err);
            }
            let Some(bin) = ffmpeg::find_any(shell) else {
                return Err(native_err);
            };
            ffmpeg::first_frame(&bin, temp_media.path(), THUMB_MAX_W, THUMB_MAX_H, cancel)
        })
        .ok()
        .map(|(info, frame)| (info, frame.map(Arc::new)));
    let kind = thumb
        .as_ref()
        .map(|(info, _)| info.kind)
        .unwrap_or(inferred_kind);
    MediaSideState::AudioVideo {
        media: temp_media,
        size,
        kind,
        format,
        thumb,
    }
}

/// 将媒体来源流式提取或下载到本地带原扩展名的临时文件（突破 64 MiB 限制），支持进度回调和取消。
///
/// 本机 `MediaSource::File` 若已位于本地磁盘则直接跳过复制，调用方可使用原路径（见 [`fetch_media_side`]）。
pub(crate) fn extract_source_to_temp(
    git: Option<&Git>,
    source: &MediaSource,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64),
) -> Result<(TempPath, u64), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(t!("editor-process-cancelled").to_owned());
    }
    let logical = source.logical_path();
    let suffix = logical
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let mut temp = tempfile::Builder::new()
        .prefix("inlay-diff-")
        .suffix(&suffix)
        .tempfile()
        .map_err(|e| e.to_string())?;

    let written = match source {
        MediaSource::GitBlob { root, rev, path } => {
            let git = git.ok_or_else(|| t!("git-run-failed").to_owned())?;
            git.extract_blob_to_writer(root, rev, path, temp.as_file_mut(), cancel, on_progress)?
        }
        MediaSource::File(path)
        | MediaSource::LfsObject {
            object_path: path, ..
        } => {
            let mut offset = 0u64;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(t!("editor-process-cancelled").to_owned());
                }
                let (bytes, eof) = inlay_backend::fs::read_range(path, offset, STREAM_CHUNK)
                    .map_err(|e| e.to_string())?;
                if !bytes.is_empty() {
                    temp.as_file_mut()
                        .write_all(&bytes)
                        .map_err(|e| e.to_string())?;
                    offset += bytes.len() as u64;
                    on_progress(offset);
                }
                if eof || bytes.is_empty() {
                    break;
                }
            }
            offset
        }
    };
    temp.as_file_mut().flush().map_err(|e| e.to_string())?;
    Ok((temp.into_temp_path(), written))
}

/// 按需提取/下载单侧媒体并完成解码或音视频落盘（供「提取/下载并预览」按钮在后台线程调用）。
pub(crate) fn fetch_media_side(
    git: Option<&Git>,
    source: &MediaSource,
    media_kind: MediaDiffKind,
    total_hint: u64,
    shell: Option<&Shell>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64),
) -> Result<MediaSideState, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(t!("editor-process-cancelled").to_owned());
    }
    let logical = source.logical_path();
    // 本机超大文件无需二次复制：直接读取/播放原文件。
    if let MediaSource::File(path) = source
        && !inlay_backend::is_remote(path)
    {
        let size = inlay_backend::fs::metadata(path).map_or(total_hint, |m| m.len);
        on_progress(size);
        return match media_kind {
            MediaDiffKind::Image | MediaDiffKind::Svg => {
                let pic = if image::is_svg(path) {
                    let text =
                        inlay_backend::fs::read_to_string(path).map_err(|e| e.to_string())?;
                    svg::load(&text, path.parent(), Some(system_glyphs()))?
                } else {
                    image::load_file_named(path, Some(logical))?
                };
                Ok(MediaSideState::Image(Arc::new(pic)))
            }
            MediaDiffKind::AudioVideo(kind) => {
                let state = build_audio_video_state(
                    TempMedia::local(path.clone()),
                    logical,
                    size,
                    kind,
                    shell,
                    cancel,
                );
                if cancel.load(Ordering::Relaxed) {
                    return Err(t!("editor-process-cancelled").to_owned());
                }
                Ok(state)
            }
        };
    }

    let (temp_path, written) = extract_source_to_temp(git, source, cancel, on_progress)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(t!("editor-process-cancelled").to_owned());
    }
    let size = written.max(total_hint);
    match media_kind {
        MediaDiffKind::Image | MediaDiffKind::Svg => {
            let pic = decode_temp_image(&temp_path, logical)?;
            Ok(MediaSideState::Image(Arc::new(pic)))
        }
        MediaDiffKind::AudioVideo(kind) => {
            let disk = temp_path.to_path_buf();
            let state = build_audio_video_state(
                TempMedia::temporary(disk, Arc::new(temp_path)),
                logical,
                size,
                kind,
                shell,
                cancel,
            );
            if cancel.load(Ordering::Relaxed) {
                return Err(t!("editor-process-cancelled").to_owned());
            }
            Ok(state)
        }
    }
}

fn decode_temp_image(temp_path: &Path, logical: &Path) -> Result<Picture, String> {
    if image::is_svg(logical) {
        let text = inlay_backend::fs::read_to_string(temp_path).map_err(|e| e.to_string())?;
        svg::load(&text, logical.parent(), Some(system_glyphs()))
    } else {
        image::load_file_named(temp_path, Some(logical))
    }
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    use super::*;

    #[test]
    fn audio_video_diff_state_falls_back_to_ffmpeg_thumbnail_when_available() {
        let shell = Shell::with_vars(std::env::vars_os().collect());
        let Some(bin) = ffmpeg::find(&shell) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let avi = dir.path().join("diff-sample.avi");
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
                "color=c=green:s=64x64:d=0.2",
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

        let size = inlay_backend::fs::metadata(&avi).unwrap().len;
        let cancel = AtomicBool::new(false);
        let state = build_audio_video_state(
            TempMedia::local(avi.clone()),
            &avi,
            size,
            MediaKind::Video,
            Some(&shell),
            &cancel,
        );
        match state {
            MediaSideState::AudioVideo { kind, thumb, .. } => {
                assert_eq!(kind, MediaKind::Video);
                let (info, frame) = thumb.expect("expected ffmpeg fallback thumbnail");
                assert!(info.width > 0 && info.height > 0);
                assert!(frame.is_some());
            }
            other => panic!("unexpected side state: {other:?}"),
        }

        // 带内嵌封面的音频文件在 Diff 探测中不得被 FFmpeg 首帧回退误判为视频。
        let cover_ogg = dir.path().join("cover-audio.ogg");
        let audio_ok = crate::web::command(&bin)
            .args([
                "-y",
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.2",
                "-c:a",
                "libvorbis",
            ])
            .arg(&cover_ogg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if audio_ok {
            let audio_size = inlay_backend::fs::metadata(&cover_ogg).unwrap().len;
            let audio_state = build_audio_video_state(
                TempMedia::local(cover_ogg.clone()),
                &cover_ogg,
                audio_size,
                MediaKind::Audio,
                Some(&shell),
                &cancel,
            );
            match audio_state {
                MediaSideState::AudioVideo { kind, .. } => {
                    assert_eq!(kind, MediaKind::Audio);
                }
                other => panic!("unexpected audio side state: {other:?}"),
            }
        }
    }
}
