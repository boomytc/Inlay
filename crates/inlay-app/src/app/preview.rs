//! 预览：Markdown（后台解析、滚动、链接和图片）、图片和 SVG（后台解码、分栏预览）、表格（后台
//! 读取 xlsx、csv）、PDF（渲染线程逐页渲染）、LaTeX（本机的 TeX 编译出 PDF）。
//!
//! 各种预览都在后台线程完成解码、解析和绘制，界面只收结果；排版与绘制在 `view` 模块中完成。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use inlay_editor::{DocumentId, PreviewKind, PreviewMode};
use inlay_i18n::t;

use crate::app::{App, NoticeKind, UserEvent};

pub(crate) mod images;
pub(crate) mod latex;
pub(crate) mod markdown;
pub(crate) mod pdf;
pub(crate) mod tables;
mod work;

/// 能在浏览器中打开的网页文件的扩展名（小写）。
const PAGE_EXTENSIONS: &[&str] = &["html", "htm", "xhtml"];
/// 找段落的边界时往前、往后各看多少行：很长的一段不再找下去。
const PARAGRAPH_LOOK: usize = 500;

/// 第 `line` 行的文字，不含换行符。
fn line_text(rope: &ropey::Rope, line: usize) -> String {
    let text = rope.line(line).to_string();
    text.trim_end_matches(['\n', '\r']).to_owned()
}

/// 计算三段模式切换在带短标签展开模式下的等宽总宽度（逻辑像素），兼顾中英文标签宽度。
pub(in crate::app) fn preview_labeled_group_width(font_size: f32) -> f32 {
    let labels = [
        t!("preview-mode-source"),
        t!("preview-mode-split"),
        t!("preview-mode-edit"),
        t!("preview-mode-readonly"),
    ];
    let max_text: f32 = labels
        .into_iter()
        .map(|s| {
            s.chars()
                .map(|c| {
                    if c.is_ascii() {
                        font_size * 0.62
                    } else {
                        font_size
                    }
                })
                .sum::<f32>()
        })
        .fold(0.0_f32, f32::max);
    let seg_w = (14.0_f32 + 5.0 + max_text + 14.0).ceil().max(58.0);
    seg_w * 3.0 + crate::layout::PREVIEW_SEG_GAP * 2.0 + crate::layout::PREVIEW_TRACK_PAD * 2.0
}

impl App {
    /// 标签栏展示切到预览后能进行的操作，与预览键盘输入共用可编辑性判断。
    pub(crate) fn preview_editable(&self) -> bool {
        self.editor.active().is_some_and(|doc| {
            doc.preview_kind() == Some(PreviewKind::Markdown) && doc.readonly_reason().is_none()
        })
    }

    pub(crate) fn preview_label(&self) -> &'static str {
        if self.preview_editable() {
            t!("preview-mode-edit")
        } else {
            t!("preview-mode-readonly")
        }
    }

    /// 分栏时预览所在的位置（`markdown.splitPreviewPosition`），没有设置时在右侧。
    pub(crate) fn split_position(&self) -> inlay_config::SplitPosition {
        self.config.split_preview_position.unwrap_or_default()
    }

    /// 当前标签是否在编辑 `kind` 类文件的源代码：可以修改，显示着源代码（纯源码或分栏）。
    pub(crate) fn writes_source(&self, kind: PreviewKind) -> bool {
        self.editor.active().is_some_and(|d| {
            d.preview_kind() == Some(kind)
                && d.edits_text()
                && d.readonly_reason().is_none()
                && self.effective_preview_mode() != Some(PreviewMode::Preview)
        })
    }

    /// 返回当前活动文档的分栏回退与最后交互侧状态（按文档隔离，不跨标签串扰）。
    pub(crate) fn active_split_state(&self) -> SplitDocState {
        let Some(id) = self.editor.active().map(|d| d.id) else {
            return SplitDocState::default();
        };
        self.preview
            .split_states
            .get(&id)
            .copied()
            .unwrap_or_default()
    }

    /// 记录当前活动文档在分栏模式下最近一次主动交互的一侧（`Source` 或 `Preview`）。
    pub(crate) fn record_split_side(&mut self, side: PreviewMode) {
        if !matches!(side, PreviewMode::Source | PreviewMode::Preview) {
            return;
        }
        let Some(id) = self.editor.active().map(|d| d.id) else {
            return;
        };
        let entry = self.preview.split_states.entry(id).or_default();
        entry.last_side = side;
    }

    /// 设置当前活动文档的窄窗口分栏临时回退模式。
    pub(crate) fn set_active_split_fallback(&mut self, fallback: Option<PreviewMode>) {
        let Some(id) = self.editor.active().map(|d| d.id) else {
            return;
        };
        let entry = self.preview.split_states.entry(id).or_default();
        entry.fallback = fallback;
    }

    /// 返回当前可预览文档实际正在显示的模式：当用户偏好为分栏但编辑区空间不足时，返回该文档
    /// 临时退回的单栏模式（优先该文档最后操作的一侧，默认源代码）。
    pub(crate) fn effective_preview_mode(&self) -> Option<PreviewMode> {
        let doc = self.editor.active()?;
        let mode = doc.preview_mode();
        if mode == PreviewMode::Split
            && let Some(fallback) = self.active_split_state().fallback
        {
            return Some(fallback);
        }
        Some(mode)
    }

    /// 当前标签的编辑区是否实际显示源代码文本（排除图片、工作簿、差异/日志/十六进制等非文本视图，
    /// 以及处于仅预览或窄窗口分栏临时回退到预览的文档）。
    pub(crate) fn active_shows_text(&self) -> bool {
        self.editor.active().is_some_and(|d| d.shows_text())
            && self.effective_preview_mode() != Some(PreviewMode::Preview)
            && !self.combined_active()
    }

    /// 当前标签的编辑区是否允许直接编辑文档文本：显示着源代码，或者是可直接编辑的 Markdown
    /// 预览（含分栏因空间不足临时退回 Markdown 预览时）。
    ///
    /// 表格（CSV/TSV）、SVG、LaTeX 与 Mermaid 在仅预览或窄窗口临时退回预览时均不可编辑源码。
    pub(crate) fn active_edits_text(&self) -> bool {
        let Some(doc) = self.editor.active() else {
            return false;
        };
        if !doc.edits_text() || self.combined_active() {
            return false;
        }
        if self.effective_preview_mode() == Some(PreviewMode::Preview) {
            return doc.preview_kind() == Some(PreviewKind::Markdown);
        }
        true
    }

    /// 当前标签偏好分栏预览、但因空间不足暂时退回单栏显示。
    pub(crate) fn split_collapsed_for_space(&self) -> bool {
        self.editor
            .active()
            .is_some_and(|d| d.preview_mode() == PreviewMode::Split)
            && self.active_split_state().fallback.is_some()
    }

    /// 分栏预览中间的分隔线是否可拖动且正被悬停或拖动。
    pub(crate) fn split_divider_active(&self) -> bool {
        self.preview.split_can_drag
            && (self.pointer.hover == crate::app::Hover::SplitDivider
                || matches!(self.pointer.drag, crate::app::Drag::SplitDivider { .. }))
    }

    /// 分栏预览中间的分隔线是否正在被拖动。
    pub(crate) fn split_divider_dragging(&self) -> bool {
        self.preview.split_can_drag
            && matches!(self.pointer.drag, crate::app::Drag::SplitDivider { .. })
    }

    /// `(x, y)` 是否命中分栏分隔线或其中央短柄的加宽热区（13px）。
    pub(crate) fn split_divider_contains(&self, x: f32, y: f32) -> bool {
        let d = self.layout.split_divider;
        if d.w <= 0.0 || d.h <= 0.0 {
            return false;
        }
        if d.contains(x, y) {
            return true;
        }
        if !self.preview.split_can_drag {
            return false;
        }
        let cx = d.x + d.w / 2.0;
        let cy = d.y + d.h / 2.0;
        let handle_hit = if self.split_position().vertical() {
            cpui_render::Rect::new(cx - 22.0, cy - 6.5, 44.0, 13.0)
        } else {
            cpui_render::Rect::new(cx - 6.5, cy - 22.0, 13.0, 44.0)
        };
        handle_hit.contains(x, y)
    }

    /// 当前文档的预览模式。键盘、鼠标和绘制使用同一份顺序。
    pub(crate) fn preview_modes(&self) -> &'static [PreviewMode] {
        self.editor
            .active()
            .and_then(|doc| doc.preview_kind())
            .unwrap_or(PreviewKind::Markdown)
            .descriptor()
            .modes
    }

    fn preview_index_for_mode(&self) -> usize {
        self.preview_modes()
            .iter()
            .position(|&mode| Some(mode) == self.effective_preview_mode())
            .unwrap_or_default()
    }

    /// 处理标签栏右端「源代码 / 分栏 / 预览」模式切换组的键盘导航。
    pub(crate) fn on_key_preview_mode(&mut self, key: &winit::keyboard::Key) {
        use winit::keyboard::{Key, NamedKey};
        let modes = self.preview_modes();
        let last = modes.len() - 1;
        let current = self
            .preview
            .preview_focus_index
            .unwrap_or_else(|| self.preview_index_for_mode())
            .min(last);
        match key {
            Key::Named(NamedKey::ArrowLeft) => {
                self.preview.preview_focus_index = Some(current.saturating_sub(1));
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.preview.preview_focus_index = Some((current + 1).min(last));
                self.request_redraw();
            }
            Key::Named(NamedKey::Home) => {
                self.preview.preview_focus_index = Some(0);
                self.request_redraw();
            }
            Key::Named(NamedKey::End) => {
                self.preview.preview_focus_index = Some(last);
                self.request_redraw();
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                self.choose_preview_mode(modes[current]);
                self.preview.preview_focus_index = None;
                self.focus = crate::app::Focus::Editor;
                self.request_redraw();
            }
            Key::Named(NamedKey::Escape) => {
                self.preview.preview_focus_index = None;
                self.focus = crate::app::Focus::Editor;
                self.request_redraw();
            }
            _ => {}
        }
    }

    /// 键盘聚焦顶栏「源代码 / 分栏 / 预览」模式切换组（仅当前文档可预览且按钮组可见时生效）。
    pub(crate) fn focus_preview_mode(&mut self) -> bool {
        if !self.editor.active().is_some_and(|d| d.can_preview()) || self.layout.preview.w <= 0.0 {
            return false;
        }
        let idx = self.preview_index_for_mode();
        self.preview.preview_focus_index = Some(idx);
        self.focus = crate::app::Focus::PreviewMode;
        self.pointer.keyboard_focus = true;
        self.request_redraw();
        true
    }

    /// Notebook 提供系统默认应用入口。未映射的远端路径不能交给本机程序。
    pub(crate) fn external_notebook(&self) -> Option<&Path> {
        let doc = self.editor.active()?;
        let path = doc.path.as_deref()?;
        (PreviewKind::of("json", Some(path)) == Some(PreviewKind::Notebook)
            && !doc.is_pending()
            && !doc.is_new_file()
            && (!inlay_backend::is_remote(path) || self.local_folder(path).is_some()))
        .then_some(path)
    }

    /// 复用网页的外部打开按钮，两个目标不会同时出现。
    pub(crate) fn external_button(&self) -> bool {
        self.external_notebook().is_some() || self.browser_page().is_some()
    }

    pub(in crate::app) fn open_external_button(&mut self) {
        if let Some(path) = self.external_notebook().map(Path::to_owned) {
            self.open_with_default_app(&path);
        } else {
            self.open_in_browser();
        }
    }

    /// 当前标签是本机磁盘上的网页文件时返回它的路径（标签栏右端显示「在浏览器中打开」）。
    ///
    /// 远端主机上的文件没有本机浏览器可以打开的地址。
    pub(crate) fn browser_page(&self) -> Option<&Path> {
        let doc = self.editor.active()?;
        if doc.file_view.is_some() || doc.title.is_some() {
            return None;
        }
        let path = doc
            .path
            .as_deref()
            .filter(|p| !inlay_backend::is_remote(p))?;
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        PAGE_EXTENSIONS
            .contains(&extension.as_str())
            .then_some(path)
    }

    /// 用默认浏览器打开当前的网页文件。
    ///
    /// 查询和启动浏览器在后台线程进行，没有事件循环时（测试中）在本线程进行。浏览器读的是
    /// 磁盘上的文件：启动后有未保存的修改时在状态栏提示。
    pub(in crate::app) fn open_in_browser(&mut self) {
        let Some(path) = self.browser_page().map(Path::to_path_buf) else {
            return;
        };
        let dirty = self.editor.active().is_some_and(|d| d.is_dirty());
        let Some(proxy) = self.link.proxy.clone() else {
            let result = crate::system::open_in_browser(&path);
            self.browser_opened(result, dirty);
            return;
        };
        inlay_editor::background::spawn_blocking(move || {
            let result = crate::system::open_in_browser(&path);
            let _ = proxy.send_event(UserEvent::BrowserOpened(result, dirty));
        });
    }

    /// 在界面线程显示浏览器启动失败或网页有未保存修改的提示。
    pub(in crate::app) fn browser_opened(&mut self, result: std::io::Result<()>, dirty: bool) {
        match result {
            Ok(()) if dirty => self.flash(t!("preview-browser-unsaved")),
            Ok(()) => {}
            Err(e) => self.notify(
                NoticeKind::Error,
                t!("preview-browser-failed", error = e.to_string()),
            ),
        }
    }
}

/// 单个文档在分栏模式下的交互记忆与窄窗口回退状态，按 `DocumentId` 隔离存储。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SplitDocState {
    /// 该文档在分栏模式下最近一次主动交互的一侧（`Source` 或 `Preview`）。
    pub(crate) last_side: PreviewMode,
    /// 该文档偏好分栏但当前因空间不足临时退回的单栏模式；正常分栏或非分栏时为 `None`。
    pub(crate) fallback: Option<PreviewMode>,
}

impl Default for SplitDocState {
    fn default() -> Self {
        Self {
            last_side: PreviewMode::Source,
            fallback: None,
        }
    }
}

/// 各类预览的状态：图片、表格、分栏、Markdown 与 PDF。
pub(crate) struct PreviewState {
    /// 当前窗格使用的实例。一次绘制只比较已解析的文档与模块标识。
    pub(super) session: Option<PreviewSession>,
    /// 图片预览缩放后的图片缓存。
    pub(crate) picture_cache: Option<images::PictureCache>,
    /// 当前图片预览的缩放倍数与滚动位置。
    pub(crate) picture_view: images::PictureView,
    /// 后台的图片解码和 SVG 绘制任务。
    pub(in crate::app) images: images::ImageJobs,
    /// 后台的表格读取任务。
    pub(in crate::app) tables: tables::TableJobs,
    /// 表格预览上次绘制的几何：工作表标签、最大滚动距离和列宽缓存。
    pub(crate) table_layout: tables::TableLayout,
    /// 分栏中的图片预览。
    pub(crate) split: images::SplitPreview,
    /// Markdown 预览（分栏或仅预览模式）。
    pub(crate) markdown: markdown::MarkdownPreview,
    /// 当前标签的 PDF 预览。
    pub(crate) pdf: pdf::PdfPreview,
    /// LaTeX 文档的编译，各窗格共用。
    pub(crate) latex: latex::LatexBuilds,
    /// 分栏预览时在前的一边（左边或上边）占分栏前宽度或高度的比例，取值 0 到 1，`None` 表示
    /// 各占一半。
    ///
    /// 拖动中间的分隔线时改变，所有分栏预览的标签共用该值。
    pub(in crate::app) split_share: Option<f32>,
    /// 各文档独立的分栏最后操作侧与窄窗口临时回退状态，按 `DocumentId` 隔离，避免跨标签串扰。
    pub(crate) split_states: HashMap<DocumentId, SplitDocState>,
    /// 当前分栏中缝是否存在可调整空间（编辑区尺寸严格大于两侧最小尺寸之和）。
    pub(crate) split_can_drag: bool,
    /// 当前分栏生效的在前一侧比例（0..1）及是否触及最小尺寸边界，用于拖动时展示实际比例胶囊。
    pub(crate) split_effective_share: Option<(f32, bool)>,
    /// 标签栏右端的模式切换组当前是否展示短标签（带宽度缓冲，避免临界宽度反复跳变）。
    pub(crate) preview_labels: bool,
    /// 键盘聚焦模式切换组时的焦点项下标（0: 代码、1: 分栏、2: 预览）。
    pub(crate) preview_focus_index: Option<usize>,
}

/// 随窗格走的预览状态：拆分后每个窗格各有一份，见 [`PreviewState::exchange`]。
#[derive(Default)]
pub(crate) struct PanePreview {
    session: Option<PreviewSession>,
    picture_cache: Option<images::PictureCache>,
    picture_view: images::PictureView,
    table_layout: tables::TableLayout,
    split: images::SplitPreview,
    markdown: markdown::MarkdownPreview,
    pdf: pdf::PdfPreview,
    split_states: HashMap<DocumentId, SplitDocState>,
}

impl std::fmt::Debug for PanePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PanePreview")
    }
}

impl PanePreview {
    /// 这个窗格正在预览的 PDF 文件和它此刻的阅读位置。
    pub(crate) fn pdf_place(&self) -> Option<(&PathBuf, &pdf::Place)> {
        self.pdf.current_place()
    }
}

impl PreviewState {
    /// 和 `other` 交换随窗格走的预览状态；PDF 和书的阅读位置不随窗格走。
    pub(crate) fn exchange(&mut self, other: &mut PanePreview) {
        std::mem::swap(&mut self.session, &mut other.session);
        std::mem::swap(&mut self.picture_cache, &mut other.picture_cache);
        std::mem::swap(&mut self.picture_view, &mut other.picture_view);
        std::mem::swap(&mut self.table_layout, &mut other.table_layout);
        std::mem::swap(&mut self.split, &mut other.split);
        std::mem::swap(&mut self.markdown, &mut other.markdown);
        std::mem::swap(&mut self.pdf, &mut other.pdf);
        std::mem::swap(&mut self.split_states, &mut other.split_states);
        self.markdown.trade_places(&mut other.markdown);
        self.pdf.trade_places(&mut other.pdf);
    }
}

/// 窗格关闭或切换文档时放弃使用权。后台任务只拿可跨线程的票据。
pub(super) struct PreviewSession {
    key: (DocumentId, inlay_modules::Builtin, u64),
    handle: inlay_host::ModuleHandle,
    /// 宿主撤销或离开当前视图时释放最后一份解码数据。
    asset: Option<inlay_host::Cleanup>,
    /// 同一文档可出现在多个窗格，离开一个窗格时只取消它自己的后台工作。
    pane: std::sync::Arc<()>,
}

impl PreviewSession {
    /// 拆分窗格可同时显示同一文档。已有解码结果时各使用者都持有它。
    fn join(&mut self, doc: &inlay_editor::Document) {
        if self.asset.is_none() {
            if let Some(value) = doc.picture() {
                self.publish(value);
            } else if let Some(value) = doc.presentation.table().and_then(|view| view.table()) {
                self.publish(value);
            }
        }
    }

    /// 返回给文档的只是一份弱引用，布局或绘制时可以临时借用资源。
    fn publish<T: 'static>(&mut self, value: std::sync::Arc<T>) -> Option<std::sync::Weak<T>> {
        let weak = std::sync::Arc::downgrade(&value);
        self.asset = Some(self.handle.on_release(move || drop(value)).ok()?);
        Some(weak)
    }
}

impl App {
    pub(in crate::app) fn sync_preview_session(&mut self) {
        let key = self
            .editor
            .active()
            .and_then(|doc| Some((doc.id, doc.active_preview()?.module, self.module_window())));
        if self.preview.session.as_ref().map(|s| s.key) == key
            && self
                .preview
                .session
                .as_ref()
                .is_none_or(|s| s.handle.phase() == inlay_host::Phase::Running)
        {
            if let Some(session) = &mut self.preview.session
                && let Some(doc) = self.editor.active()
            {
                session.join(doc);
            }
            return;
        }
        if let Some(stale) = self.preview.session.take() {
            if !self
                .editor
                .panes
                .others
                .iter()
                .any(|p| p.active == Some(stale.key.0))
                && let Some(i) = self.editor.index_of(stale.key.0)
            {
                self.editor.documents[i].presentation.release_hidden();
            }
            self.preview.picture_cache = None;
            self.preview.split = Default::default();
            self.preview.table_layout = Default::default();
            self.preview.markdown.reset(None);
            self.preview.pdf.leave();
            self.keep_markdown_drag_current();
        }
        if let Some(key @ (id, module, window)) = key
            && let Ok((handle, _)) = self.link.shared.modules.acquire(
                self.settings_modules(),
                module,
                inlay_modules::Scope::Document(window, id.0),
                inlay_modules::Capability::Preview,
                inlay_modules::Permission::Snapshot,
            )
        {
            handle.ready();
            let mut session = PreviewSession {
                key,
                handle,
                asset: None,
                pane: std::sync::Arc::new(()),
            };
            if let Some(doc) = self.editor.active() {
                session.join(doc);
            }
            self.preview.session = Some(session);
        }
    }
}
