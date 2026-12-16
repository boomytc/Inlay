//! 图片与 SVG 预览。
//!
//! 位图解码和 SVG 光栅化都在后台线程中进行：标签先打开，任务完成后再显示。只处理当前标签，
//! 因此恢复上次打开的多个图片标签时不会同时解码全部图片。

use std::collections::HashSet;
use std::sync::{Arc, OnceLock, mpsc};

use cpui_render::{FontSpec, FontWeight, GenericFamily, OutlineFont};

use inlay_editor::DocumentId;
use inlay_editor::{PictureState, PreviewKind, PreviewMode};
use inlay_preview::image::{self, Picture, Pixels, Source};
use inlay_preview::svg;

use crate::app::{App, UserEvent};

mod copy;
mod viewport;
pub(crate) use copy::is_picture_file;
pub(crate) use viewport::PictureView;

/// 后台完成的加载任务：文档、任务依据的文档版本号（`revision`）、加载结果。
type Done = (DocumentId, u64, inlay_host::Ticket, Result<Picture, String>);
/// 后台绘制完成的图片：文档、源图片、光栅化的结果，以及结果是否为整张图的低分辨率位图
/// （[`PictureCache::base`]）。
type Rendered = (DocumentId, Arc<Picture>, Raster, bool);

/// 一次图片后台绘制：（文档，图片的 `Arc` 指针地址，整张图的大小，绘制的部分，是否为低分辨率
/// 位图），大小和位置的单位为物理像素。
type Drawing = (DocumentId, usize, (u32, u32), [u32; 4], bool);

/// 图片与 SVG 的后台任务状态：任务结果的通道，以及进行中的任务记录。
pub(crate) struct ImageJobs {
    sender: mpsc::Sender<Done>,
    receiver: mpsc::Receiver<Done>,
    /// 已提交后台、尚未返回的加载任务，键为（文档，文档版本号）。
    pending: HashSet<(DocumentId, u64)>,
    rendered_sender: mpsc::Sender<Rendered>,
    rendered: mpsc::Receiver<Rendered>,
    /// 正在后台绘制的图片；完成前不提交新的绘制（见 [`App::render_picture`]）。
    drawing: Option<Drawing>,
    split_sender: mpsc::Sender<Done>,
    split_done: mpsc::Receiver<Done>,
    copied_sender: mpsc::Sender<copy::Copied>,
    /// 后台完成的复制图片，见 [`App::copy_shown_picture`]。
    copied: mpsc::Receiver<copy::Copied>,
}

/// 分栏预览（[`PreviewMode::Split`]）右边那张图：跟着文字实时重画。
///
/// 同一时刻只在后台解析一版：打字快过解析时，上一版回来以后直接解析最新的，中间的版本跳过，
/// 不用定时器。写到一半、解析不了的时候还显示上一张画好的图，下面一行写出错在哪里，不会每
/// 输入一个字符就显示一页报错。
#[derive(Debug, Default)]
pub(crate) struct SplitPreview {
    /// 预览的是哪个文档；当前标签换了时从头开始。
    pub doc: Option<DocumentId>,
    /// 最近一次解析成功的图。
    pub picture: Option<Arc<Picture>>,
    /// 最新解析过的那一版解析不了时的原因。
    pub error: Option<String>,
    /// 最新解析过的文档版本（`Document::revision`），成功与否都算。
    checked: Option<u64>,
    /// 正在后台解析的版本。
    pending: Option<u64>,
}

impl Default for ImageJobs {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        let (rendered_sender, rendered) = mpsc::channel();
        let (split_sender, split_done) = mpsc::channel();
        let (copied_sender, copied) = mpsc::channel();
        Self {
            sender,
            receiver,
            pending: HashSet::new(),
            rendered_sender,
            rendered,
            drawing: None,
            split_sender,
            split_done,
            copied_sender,
            copied,
        }
    }
}

/// 使用系统字体绘制 SVG 中的文字。
///
/// 字体文件在第一次用到时才映射，之后常驻内存，所有 SVG 共用。
struct SystemGlyphs(cpui_render::OutlineFonts);

impl svg::Glyphs for SystemGlyphs {
    fn glyph(&self, families: &[String], weight: u16, italic: bool, c: char) -> Option<svg::Glyph> {
        let fonts = outline_fonts(families);
        self.0
            .glyph(outline_font(&fonts, weight, italic), c)
            .map(|g| svg::Glyph {
                outline: g.outline,
                advance: g.advance,
            })
    }

    fn metrics(&self, families: &[String], weight: u16, italic: bool) -> svg::FontMetrics {
        let fonts = outline_fonts(families);
        let m = self.0.metrics(outline_font(&fonts, weight, italic));
        svg::FontMetrics {
            ascent: m.ascent,
            descent: m.descent,
            x_height: m.x_height,
        }
    }
}

/// 把 SVG 的字体族名换成字体请求：`serif`、`monospace` 等通用族名取系统的同类字体，其余按名字
/// 查找。
fn outline_fonts(families: &[String]) -> Vec<FontSpec> {
    let spec = |name: &String| {
        GenericFamily::from_name(name)
            .map_or_else(|| FontSpec::Name(name.clone()), FontSpec::Generic)
    };
    families.iter().map(spec).collect()
}

/// 返回字体 `fonts` 按字重 `weight`、是否斜体 `italic` 取轮廓的请求。
fn outline_font(fonts: &[FontSpec], weight: u16, italic: bool) -> OutlineFont<'_> {
    let font = OutlineFont::new(fonts).weight(FontWeight(weight));
    if italic { font.italic() } else { font }
}

/// 返回所有 SVG 共用的系统字体字形来源，首次调用时创建。
pub(crate) fn system_glyphs() -> Arc<dyn svg::Glyphs> {
    static GLYPHS: OnceLock<Arc<SystemGlyphs>> = OnceLock::new();
    GLYPHS
        .get_or_init(|| Arc::new(SystemGlyphs(cpui_render::OutlineFonts::new())))
        .clone()
}

impl App {
    /// 推进当前标签的各种预览：收下后台完成的结果，提交落后的解析、读取和绘制任务。
    ///
    /// 拆分后画其他窗格之前也调用：每个窗格有自己的预览状态。
    pub(crate) fn advance_previews(&mut self) {
        let leaving = self.preview.session.is_some();
        self.sync_preview_session();
        self.advance_diff_media();
        // 编译可在文件切换后结束，设置页也可显式请求工具发现。
        self.poll_latex();
        if !leaving && self.preview.session.is_none() {
            return;
        }
        self.poll_markdown();
        self.poll_pdf();
        self.advance_split();
        self.advance_latex();
        self.advance_markdown();
        self.advance_pdf();
        self.sync_latex_pdf();
        self.advance_picture_view();
        self.advance_tables();
        self.sync_table_split();
        let Some(doc) = self.editor.active() else {
            return;
        };
        if !matches!(doc.presentation.picture(), Some(PictureState::Loading)) {
            return;
        }
        let key = (doc.id, doc.revision);
        if self.preview.images.pending.contains(&key) {
            return;
        }
        // 位图按路径读取；SVG 使用文档当前文本渲染，因此包含未保存的修改。
        let job: Box<dyn FnOnce() -> Result<Picture, String> + Send> = if doc.file_view.is_none() {
            let Some(rope) = doc.text().rope() else {
                return;
            };
            // 文本在后台线程上取出：rope 的克隆共享内容，取出全文的耗时与文档大小成正比。
            let rope = rope.clone();
            let base = doc
                .path
                .as_deref()
                .and_then(|p| p.parent())
                .map(|p| p.to_path_buf());
            Box::new(move || svg::load(&rope.to_string(), base.as_deref(), Some(system_glyphs())))
        } else {
            let Some(path) = doc.path.clone() else {
                return;
            };
            Box::new(move || image::load(&path))
        };
        let Some(session) = &self.preview.session else {
            return;
        };
        let ticket = session.handle.ticket(key.1);
        self.preview.images.pending.insert(key);
        let (sender, proxy) = (self.preview.images.sender.clone(), self.link.proxy.clone());
        inlay_editor::background::spawn(move || {
            let result = job();
            if sender.send((key.0, key.1, ticket, result)).is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        });
    }

    /// 当前标签分栏预览、右边的图落后于文字时，在后台解析最新的文字（没保存的修改也算）。
    fn advance_split(&mut self) {
        let Some(doc) = self
            .editor
            .active()
            .filter(|d| d.preview_mode() == PreviewMode::Split)
            .filter(|d| d.preview_kind() == Some(inlay_editor::PreviewKind::Svg))
        else {
            return;
        };
        let (id, revision) = (doc.id, doc.revision);
        if self.preview.split.doc != Some(id) {
            self.preview.split = SplitPreview {
                doc: Some(id),
                ..SplitPreview::default()
            };
        }
        if self.preview.split.checked == Some(revision) || self.preview.split.pending.is_some() {
            return;
        }
        let Some(rope) = doc.text().rope() else {
            return;
        };
        let rope = rope.clone();
        let base = doc.path.as_deref().and_then(|p| p.parent()).map(Into::into);
        let Some(session) = &self.preview.session else {
            return;
        };
        let ticket = session.handle.ticket(revision);
        self.preview.split.pending = Some(revision);
        let (sender, proxy) = (
            self.preview.images.split_sender.clone(),
            self.link.proxy.clone(),
        );
        inlay_editor::background::spawn(move || {
            let base: Option<std::path::PathBuf> = base;
            let result = svg::load(&rope.to_string(), base.as_deref(), Some(system_glyphs()));
            if sender.send((id, revision, ticket, result)).is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        });
    }

    /// 收下分栏预览解析好的一版；文字又改了时下一帧再解析最新的版本。不是前台窗格在等的
    /// 那一版时原样交回。
    fn accept_split(&mut self, (id, revision, ticket, result): Done) -> Option<Done> {
        let split = &mut self.preview.split;
        // 不是正在等的那一版（换过标签，或从预览切过来时已经接手了现成的图）就交回。
        if split.doc != Some(id) || split.pending != Some(revision) {
            return Some((id, revision, ticket, result));
        }
        split.pending = None;
        if ticket.cancelled() {
            self.request_redraw();
            return None;
        }
        split.checked = Some(revision);
        match result {
            Ok(picture) => {
                split.picture = Some(Arc::new(picture));
                split.error = None;
            }
            Err(reason) => split.error = Some(reason),
        }
        self.request_redraw();
        None
    }

    /// 提交后台任务，绘制图片 `picture` 的一部分：整张图为 `size`（宽、高）时的 `region`（左上角的
    /// 横、纵坐标和宽、高），单位为物理像素。`base` 表示结果用作 SVG 整张图的低分辨率位图。
    ///
    /// 拖动窗口边缘时 `size` 每帧都在变化，因此同一时刻只在后台绘制一张：已有绘制在进行时不提交，
    /// 那一张完成后界面重绘，届时仍不符合的尺寸再提交，避免过时的绘制挤满共用的线程池。
    pub(crate) fn render_picture(
        &mut self,
        id: DocumentId,
        picture: &Arc<Picture>,
        size: (u32, u32),
        region: [u32; 4],
        base: bool,
    ) {
        if self.preview.images.drawing.is_some() {
            return;
        }
        self.preview.images.drawing = Some((id, Arc::as_ptr(picture) as usize, size, region, base));
        let (sender, proxy, picture) = (
            self.preview.images.rendered_sender.clone(),
            self.link.proxy.clone(),
            Arc::clone(picture),
        );
        inlay_editor::background::spawn(move || {
            let raster = Raster {
                pixels: match &picture.source {
                    Source::Vector(drawing) => drawing.render_region(size, region),
                    Source::Raster(pixels) => pixels.bilinear_region(size, region),
                },
                size,
                origin: (region[0], region[1]),
            };
            if sender.send((id, picture, raster, base)).is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        });
    }

    /// 接收后台完成的结果：加载好的图片放入对应文档，绘制好的部分放入缩放缓存。
    pub(crate) fn poll_images(&mut self) {
        while let Ok(done) = self.preview.images.receiver.try_recv() {
            self.dispatch_image(done);
        }
        while let Ok(done) = self.preview.images.split_done.try_recv() {
            self.offer_to_panes(done, Self::accept_split);
        }
        while let Ok(rendered) = self.preview.images.rendered.try_recv() {
            self.offer_to_panes(rendered, Self::accept_rendered);
            // 即使结果属于已经切走的标签，也要让新标签提交先前因后台繁忙而推迟的绘制。
            self.request_redraw();
        }
        // 其他窗格的预览各自收结果，画它们时收下。
        if self.editor.panes.is_split() {
            self.request_redraw();
        }
        self.poll_copied_images();
        self.poll_markdown();
        self.poll_pdf();
        self.poll_diff_media();
        self.poll_tables();
    }

    /// 先交给前台窗格收下 `item`，不要时依次交给其他窗格。
    pub(super) fn offer_to_panes<T>(&mut self, item: T, accept: fn(&mut App, T) -> Option<T>) {
        let Some(mut item) = accept(self, item) else {
            return;
        };
        for pane in self.background_panes() {
            match self.with_pane(pane, move |app| accept(app, item)) {
                Some(rest) => item = rest,
                None => return,
            }
        }
    }

    /// 收下后台绘制好的图片区域；不是前台窗格正在显示的图时原样交回。
    fn accept_rendered(&mut self, (id, picture, raster, base): Rendered) -> Option<Rendered> {
        let px = &raster.pixels;
        let region = [raster.origin.0, raster.origin.1, px.width, px.height];
        let key = (
            id,
            Arc::as_ptr(&picture) as usize,
            raster.size,
            region,
            base,
        );
        if self.preview.images.drawing == Some(key) {
            self.preview.images.drawing = None;
        }
        // 文档或图片已经切换时丢弃结果。大小或位置与最新的显示不符的结果仍先使用，
        // 其清晰度高于拉伸旧图；下一帧会按新的大小和位置重新提交绘制。
        let split = self
            .preview
            .split
            .picture
            .as_ref()
            .filter(|_| self.preview.split.doc == Some(id));
        let current = self
            .editor
            .active()
            .filter(|d| d.id == id)
            .and_then(|d| d.picture().or_else(|| split.cloned()));
        if !current.is_some_and(|p| Arc::ptr_eq(&p, &picture)) {
            return Some((id, picture, raster, base));
        }
        let cache = self
            .preview
            .picture_cache
            .take()
            .filter(|c| c.doc == id && Arc::ptr_eq(&c.picture, &picture));
        let mut cache = cache.unwrap_or(PictureCache {
            doc: id,
            picture,
            sharp: None,
            base: None,
        });
        if base {
            cache.base = Some(raster.pixels);
        } else {
            cache.sharp = Some(raster);
        }
        self.preview.picture_cache = Some(cache);
        None
    }

    fn dispatch_image(&mut self, done: Done) {
        self.preview.images.pending.remove(&(done.0, done.1));
        self.offer_to_panes(done, Self::accept_image);
        self.request_redraw();
    }

    fn accept_image(&mut self, done: Done) -> Option<Done> {
        let (id, revision, ticket, result) = done;
        let Some(doc) = self.editor.active_mut().filter(|doc| doc.id == id) else {
            return Some((id, revision, ticket, result));
        };
        let session = self.preview.session.as_mut()?;
        if session.key.0 == id
            && session.handle.accepts(&ticket, doc.revision)
            && matches!(doc.presentation.picture(), Some(PictureState::Loading))
        {
            let resource = match result {
                Ok(picture) => Ok(session.publish(Arc::new(picture))?),
                Err(error) => Err(error),
            };
            doc.set_picture(revision, resource);
        }
        None
    }

    /// 切换源代码与预览（SVG、Markdown）；当前文件不能预览时在状态栏提示。
    ///
    /// 按当前实际显示的模式切换：分栏因空间不足临时退回预览时，再次切换应直接回到源代码。
    pub(in crate::app) fn toggle_preview(&mut self) {
        let Some(effective) = self.effective_preview_mode() else {
            return;
        };
        let mode = match effective {
            PreviewMode::Preview => PreviewMode::Source,
            PreviewMode::Source | PreviewMode::Split => PreviewMode::Preview,
        };
        self.choose_preview_mode(mode);
    }

    /// 用户选择以 `mode` 显示当前标签（标签栏右端的三段切换、切换预览的命令）：切换成功时
    /// 为同类文件记住该方式，之后打开的同类文件按它显示，下次启动沿用。
    pub(in crate::app) fn choose_preview_mode(&mut self, mode: PreviewMode) {
        if mode != PreviewMode::Split {
            self.record_split_side(mode);
        }
        self.set_preview_mode(mode);
        let Some(doc) = self.editor.active().filter(|d| d.preview_mode() == mode) else {
            return;
        };
        let Some(kind) = doc.preview_kind() else {
            return;
        };
        self.editor.preview_defaults[kind as usize] = mode;
        let saved = match mode {
            PreviewMode::Source if kind.descriptor().default_mode != mode => Some("source"),
            PreviewMode::Source => None,
            PreviewMode::Split => Some("split"),
            PreviewMode::Preview => Some("preview"),
        };
        let key = kind.descriptor().key.to_owned();
        self.update_state(move |state| match saved {
            Some(mode) => _ = state.preview_modes.insert(key, mode.to_owned()),
            None => _ = state.preview_modes.remove(&key),
        });
    }

    /// 按 `state.json` 记下的方式设定之后打开的各类能预览的文件的显示方式（新开窗口时）。
    pub(crate) fn apply_preview_state(&mut self) {
        self.editor.preview_defaults = preview_defaults(&self.state);
    }

    /// 当前标签换成 `mode` 显示（标签栏右端的三段切换）。
    pub(in crate::app) fn set_preview_mode(&mut self, mode: PreviewMode) {
        // 换了显示方式，键盘先回到文字（只看预览时原本就对着预览）。
        self.preview.markdown.focused = false;
        self.preview.table_layout.focused = false;
        let top = self.leave_markdown_mode(mode);
        if mode != PreviewMode::Split {
            self.set_active_split_fallback(None);
        }
        let Some(doc) = self.editor.active_mut() else {
            return;
        };
        // 分栏和预览解析的是同一段文字：版本没变时把已经解析好的图交过去，不再解析一遍，
        // 只按新的大小重画。
        let (id, revision) = (doc.id, doc.revision);
        let split = &self.preview.split;
        let from_split = split
            .picture
            .clone()
            .filter(|_| split.doc == Some(id) && split.checked == Some(revision))
            .filter(|_| split.error.is_none());
        let from_preview = doc.picture();
        if !doc.set_preview_mode(mode) {
            self.flash(inlay_i18n::t!("preview-mode-unsupported"));
            return;
        }
        match mode {
            PreviewMode::Preview => {
                if let Some(picture) = from_split
                    && let Some(session) = self
                        .preview
                        .session
                        .as_mut()
                        .filter(|session| session.key.0 == id)
                    && let Some(resource) = session.publish(picture)
                {
                    doc.presentation.set_picture(PictureState::Ready(resource));
                }
                self.preview.split = Default::default();
            }
            PreviewMode::Split => {
                if let Some(picture) = from_preview
                    && !(self.preview.split.doc == Some(id)
                        && self.preview.split.checked == Some(revision))
                {
                    self.preview.split = SplitPreview {
                        doc: Some(id),
                        picture: Some(picture),
                        checked: Some(revision),
                        ..SplitPreview::default()
                    };
                }
            }
            PreviewMode::Source => {}
        }
        self.relayout();
        // 从只看预览换回来：文字滚到预览顶上的那一处，不回到换走之前的位置。
        if let Some(line) = top {
            self.scroll_text_to(line);
        }
        self.request_redraw();
    }
}

/// 图片光栅化的结果：整张图为 `size` 时自 `origin` 起的部分。
pub(crate) struct Raster {
    /// 这一部分的像素。
    pub(crate) pixels: Pixels,
    /// 光栅化时整张图的大小（宽、高，物理像素）。
    pub(crate) size: (u32, u32),
    /// `pixels` 的左上角在整张图中的位置（物理像素）。
    pub(crate) origin: (u32, u32),
}

impl Raster {
    /// 当前缓存是否按目标大小绘制，并且覆盖所需的部分（物理像素）。
    pub(crate) fn covers(&self, size: (u32, u32), [x0, y0, x1, y1]: [u32; 4]) -> bool {
        self.size == size
            && self.origin.0 <= x0
            && self.origin.1 <= y0
            && self.origin.0 + self.pixels.width >= x1
            && self.origin.1 + self.pixels.height >= y1
    }
}

/// 按显示大小光栅化的图片缓存：缩小后的整张位图，或放大的位图、SVG 可见的部分。
///
/// 大小有上限：缩小后的位图不超过解码后保留的像素；可见的部分不超过预览区域加四周多绘制的
/// 宽度，SVG 的 `base` 长边不超过固定的上限。与原图大小相同、或放大到检查单个像素的位图直接
/// 取样绘制，不使用缓存（见 `view::editor::picture`）。
pub(crate) struct PictureCache {
    /// 图片所属的文档。
    pub(crate) doc: DocumentId,
    /// 缩放前的原图。
    pub(crate) picture: Arc<Picture>,
    /// 按显示大小光栅化的部分；SVG 尚未绘制完成时为 `None`。
    pub(crate) sharp: Option<Raster>,
    /// SVG 整张图的低分辨率位图：`sharp` 尚未覆盖的位置（缩放、平移之后）先放大显示它，
    /// 不留空白。位图不使用。
    pub(crate) base: Option<Pixels>,
}

/// 返回 `state` 中记下的各类能预览的文件的显示方式，按 [`PreviewKind::ALL`] 的顺序。
pub(crate) fn preview_defaults(
    state: &inlay_config::State,
) -> [PreviewMode; PreviewKind::ALL.len()] {
    PreviewKind::ALL.map(|kind| {
        match state
            .preview_modes
            .get(kind.descriptor().key)
            .map(String::as_str)
        {
            Some("split") if kind.descriptor().modes.contains(&PreviewMode::Split) => {
                PreviewMode::Split
            }
            Some("preview") => PreviewMode::Preview,
            Some("source") => PreviewMode::Source,
            _ => kind.descriptor().default_mode,
        }
    })
}

#[cfg(test)]
mod tests;
