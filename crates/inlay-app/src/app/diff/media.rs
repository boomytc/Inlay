//! 图片、SVG 差异的运行时状态：联动缩放/平移视口、按需流式提取/下载、

mod fetch;
pub(crate) mod prepare;
mod viewport;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use cpui_render::Rect;
use inlay_editor::DocumentId;
use inlay_editor::diff_view::{
    DiffView, ImageDiffMode, LEFT, MediaDiff, MediaDiffKind, MediaSideState, RIGHT,
};

use self::fetch::{ActiveFetch, FetchEvent, SvgRendered};
pub(crate) use self::viewport::{
    COMBINED_IMAGE_MARGIN, IMAGE_DIFF_MARGIN, ImageDiffRenderCache, ImageDiffViewport,
    OVERLAY_STRIP_H, canvas_metrics, standalone_image_stage,
};
use crate::app::App;
use crate::app::git::combined::Body;

/// 标识一个媒体差异的目标位置：独立差异标签（`section = None`）或合并差异某一段（`section = Some(id)`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MediaTargetKey {
    pub(crate) doc: DocumentId,
    pub(crate) section: Option<u32>,
    pub(crate) side: usize,
}

/// 差异视图的媒体运行期状态，挂载在 [`crate::app::diff::DiffState`] 中。
pub(crate) struct DiffMediaState {
    pub(crate) viewport: ImageDiffViewport,
    pub(crate) cache: ImageDiffRenderCache,
    /// 上一帧独立图片差异绘制时各模式的可交互矩形（用于缩放锚点与卷帘拖拽）。
    pub(crate) last_panes: [Rect; 2],
    pub(crate) last_canvas: Rect,
    /// 合并差异中各图片段本帧绘制的共同画布矩形，按 `Section::id` 区分，避免多段同时可见时互相覆盖。
    pub(crate) combined_canvases: HashMap<u32, Rect>,
    fetch_tx: mpsc::Sender<FetchEvent>,
    fetch_rx: mpsc::Receiver<FetchEvent>,
    fetch_gen: u64,
    fetches: HashMap<MediaTargetKey, ActiveFetch>,
    svg_tx: mpsc::Sender<SvgRendered>,
    svg_rx: mpsc::Receiver<SvgRendered>,
    svg_pending: HashSet<(MediaTargetKey, u64)>,
}

impl Default for DiffMediaState {
    fn default() -> Self {
        let (fetch_tx, fetch_rx) = mpsc::channel();
        let (svg_tx, svg_rx) = mpsc::channel();
        Self {
            viewport: ImageDiffViewport::default(),
            cache: ImageDiffRenderCache::default(),
            last_panes: [Rect::default(), Rect::default()],
            last_canvas: Rect::default(),
            combined_canvases: HashMap::new(),
            fetch_tx,
            fetch_rx,
            fetch_gen: 0,
            fetches: HashMap::new(),
            svg_tx,
            svg_rx,
            svg_pending: HashSet::new(),
        }
    }
}

impl Drop for DiffMediaState {
    fn drop(&mut self) {
        for (_, active) in self.fetches.drain() {
            active.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl App {
    /// 获取当前标签（或正在换入的合并差异段）对应的 [`MediaTargetKey`] 前缀 `(doc, section)`。
    fn active_diff_media_scope(&self) -> Option<(DocumentId, Option<u32>)> {
        let doc = self.editor.active()?.id;
        let section = self.combined_inside_id();
        Some((doc, section))
    }

    /// 定位 `(doc, section)` 对应的可变 [`DiffView`]（同时支持独立差异标签与合并差异段，
    /// 包括当前正通过 `with_combined_section` 临时换入 `doc.diff` 的段）。
    fn diff_view_at_mut(
        &mut self,
        doc_id: DocumentId,
        section_id: Option<u32>,
    ) -> Option<&mut DiffView> {
        if let Some(sec_id) = section_id {
            self.editor.document(doc_id)?;
            if self.combined_inside_id() == Some(sec_id)
                && self.combined_tab().is_some_and(|t| t.doc == doc_id)
            {
                return self
                    .editor
                    .documents
                    .iter_mut()
                    .find(|d| d.id == doc_id)?
                    .diff
                    .as_deref_mut();
            }
            let tab = self.git.combined.as_mut().filter(|t| t.doc == doc_id)?;
            let sec = tab.sections.iter_mut().find(|s| s.id == sec_id)?;
            match &mut sec.body {
                Body::Ready(view) => Some(view),
                _ => None,
            }
        } else {
            self.editor
                .documents
                .iter_mut()
                .find(|d| d.id == doc_id)?
                .diff
                .as_deref_mut()
        }
    }

    /// 定位 `(doc_id, section_id)` 对应的 [`DiffView`] 并执行 `f`。
    fn with_diff_view_mut<R>(
        &mut self,
        doc_id: DocumentId,
        section_id: Option<u32>,
        mut f: impl FnMut(&mut DiffView) -> R,
    ) -> Option<R> {
        self.diff_view_at_mut(doc_id, section_id).map(&mut f)
    }

    pub(crate) fn advance_diff_media(&mut self) {
        self.poll_diff_media();

        // 后台分屏中的独立/合并 SVG 视觉对比同样需要在编辑后即时提交光栅化，不受前台状态闸门阻断。
        if let Some(doc) = self.editor.active()
            && let Some(view) = doc.diff.as_deref()
            && view.is_svg()
            && view.shows_visual_media()
        {
            let doc_id = doc.id;
            self.queue_svg_renders(doc_id, None);
        }
        if self.combined_active()
            && let Some(tab) = self.combined_tab()
        {
            let doc_id = tab.doc;
            let svg_sections: Vec<u32> = tab
                .sections
                .iter()
                .filter_map(|s| match &s.body {
                    Body::Ready(v) if !s.folded && v.is_svg() && v.shows_visual_media() => {
                        Some(s.id)
                    }
                    _ => None,
                })
                .collect();
            for sec_id in svg_sections {
                self.queue_svg_renders(doc_id, Some(sec_id));
            }
        }

        if self.is_background_pane() {
            return;
        }

        // 合并差异标签已关闭时立即释放 `self.git.combined`，以便下一行立即取消残留提取任务并释放临时文件。
        if self
            .git
            .combined
            .as_ref()
            .is_some_and(|t| self.editor.document(t.doc).is_none())
        {
            self.git.combined = None;
        }

        // 清理已关闭标签或刷新失效的提取任务。
        self.prune_orphan_fetches();

        // 1. 更新图片差异联动视口的绑定键 `(DocumentId, file_path)`。
        self.sync_diff_image_viewport();
    }

    /// 切换 SVG 差异的「视觉对比 / 源码差异」模式（支持独立差异与合并差异）。
    pub(crate) fn toggle_diff_media_visual(&mut self) {
        let Some(view) = self.editor.active_mut().and_then(|d| d.diff.as_deref_mut()) else {
            return;
        };
        if let Some(media) = &mut view.media
            && media.kind == MediaDiffKind::Svg
        {
            media.visual = !media.visual;
            if media.visual {
                view.editing = false;
                view.read_selection = None;
            }
            self.diff.media.viewport.reset();
            self.request_redraw();
        }
    }

    /// 在合并差异中直接切换第 `i` 段 SVG 的「视觉对比 / 源码差异」模式。
    pub(crate) fn toggle_combined_svg_visual(&mut self, i: usize) {
        let head = self.combined_heads().get(i).copied();
        let scroll = self.combined_scroll();
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Some(section) = tab.sections.get_mut(i) else {
            return;
        };
        if let Body::Ready(view) = &mut section.body
            && let Some(media) = &mut view.media
            && media.kind == MediaDiffKind::Svg
        {
            media.visual = !media.visual;
            if media.visual {
                view.editing = false;
                view.read_selection = None;
            }
            if let Some(head) = head.filter(|&h| scroll > h) {
                self.set_combined_scroll(head);
            }
            self.clamp_scroll();
            self.request_redraw();
        }
    }

    /// 切换图片差异的对比模式（并排 / 卷帘 / 叠图）。
    pub(crate) fn set_diff_image_mode(&mut self, mode: ImageDiffMode) {
        if let Some(media) = self
            .editor
            .active_mut()
            .and_then(|d| d.diff.as_deref_mut())
            .and_then(|v| v.media.as_mut())
            && media.image_mode != mode
        {
            media.image_mode = mode;
            if self.combined_inside_id().is_none() {
                self.diff.media.viewport.reset();
            }
            self.request_redraw();
        }
    }

    /// 设置卷帘分割线位置（0.0 到 1.0）。
    pub(crate) fn set_diff_swipe(&mut self, ratio: f32) {
        if let Some(media) = self
            .editor
            .active_mut()
            .and_then(|d| d.diff.as_deref_mut())
            .and_then(|v| v.media.as_mut())
        {
            media.swipe = ratio.clamp(0.0, 1.0);
            self.request_redraw();
        }
    }

    /// 设置叠图模式的新图不透明度（0.0 到 1.0）。
    pub(crate) fn set_diff_overlay_opacity(&mut self, opacity: f32) {
        if let Some(media) = self
            .editor
            .active_mut()
            .and_then(|d| d.diff.as_deref_mut())
            .and_then(|v| v.media.as_mut())
        {
            media.overlay_opacity = opacity.clamp(0.0, 1.0);
            self.request_redraw();
        }
    }
}

/// 生成媒体差异侧的简洁元数据摘要（例如 `"PNG · 800×600 · 42 KB"` 或 `"MP4 · 1920×1080 · 00:12 · 4.2 MB"`）。
pub(crate) fn media_side_meta(state: &MediaSideState) -> Option<String> {
    use inlay_editor::size_text;
    match state {
        MediaSideState::Image(pic) => Some(format!(
            "{} · {}×{} · {}",
            pic.format,
            pic.width,
            pic.height,
            size_text(pic.file_size)
        )),
        MediaSideState::NeedsFetch { size, .. } | MediaSideState::LfsPointer { size, .. } => {
            Some(size_text(*size))
        }
        _ => None,
    }
}

/// 计算媒体差异两侧的文件大小变化（返回格式化文案与有符号字节差，如 `("+12 KB", 12288)` / `("−4 KB", -4096)`）。
pub(crate) fn media_size_delta(media: &MediaDiff) -> Option<(String, i128)> {
    use inlay_editor::size_text;
    match (
        media.sides[LEFT].file_size(),
        media.sides[RIGHT].file_size(),
    ) {
        (Some(l), Some(r)) => {
            let diff = i128::from(r) - i128::from(l);
            let label = match diff.cmp(&0) {
                std::cmp::Ordering::Greater => format!("+{}", size_text(diff as u64)),
                std::cmp::Ordering::Less => format!("−{}", size_text(diff.unsigned_abs() as u64)),
                std::cmp::Ordering::Equal => "±0 B".to_owned(),
            };
            Some((label, diff))
        }
        (None, Some(r)) if media.sides[LEFT].is_absent() => {
            Some((format!("+{}", size_text(r)), i128::from(r)))
        }
        (Some(l), None) if media.sides[RIGHT].is_absent() => {
            Some((format!("−{}", size_text(l)), -i128::from(l)))
        }
        _ => None,
    }
}

/// 生成合并差异段头显示的媒体双侧元信息摘要（两侧均存在且不同时以 `→` 连接）。
pub(crate) fn media_combined_summary(media: &MediaDiff) -> Option<String> {
    let l = media_side_meta(&media.sides[LEFT]);
    let r = media_side_meta(&media.sides[RIGHT]);
    match (l, r) {
        (Some(l), Some(r)) if l == r => Some(r),
        (Some(l), Some(r)) => Some(format!("{l} → {r}")),
        (Some(l), None) => Some(l),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}
