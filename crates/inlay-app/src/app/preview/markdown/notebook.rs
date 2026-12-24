//! 点击只修改预览状态。每次后台排版的输入是文档快照或同一快照的索引。

use super::*;
use inlay_preview::notebook::{Action, Attachment, Geometry, Notebook, Rendered, TextIndex, View};
use std::sync::atomic::{AtomicU64, Ordering};

/// 命中测试只保留共享文字和定位信息。笔记本只允许复制，不能作为运行命令使用。
pub(crate) enum CodeCopy {
    Literal(Arc<str>),
    Notebook {
        serial: usize,
        block: usize,
        visible: Arc<str>,
    },
}

impl MarkdownPreview {
    pub(crate) fn cells(&self) -> Option<&Arc<[inlay_preview::notebook::Cell]>> {
        self.notebook.as_ref().map(|r| &r.cells)
    }

    pub(crate) fn cell_language(&self) -> &str {
        let Some(reader) = &self.notebook else {
            return "";
        };
        reader.language.unwrap_or_else(|| reader.index.language())
    }

    pub(crate) fn code_copy(&self, block: usize, text: &Arc<str>) -> CodeCopy {
        if self.notebook.is_some() {
            CodeCopy::Notebook {
                serial: self.parse_serial,
                block,
                visible: Arc::clone(text),
            }
        } else {
            CodeCopy::Literal(Arc::clone(text))
        }
    }
}

pub(super) struct Reader {
    language: Option<&'static str>,
    index: Arc<Notebook>,
    geometry: Arc<Geometry>,
    window: std::ops::Range<usize>,
    lookup: Option<Arc<TextIndex>>,
    /// 标记同一显示状态的纯滚动换批，保留选区与查找文档。
    moving: bool,
    changed: bool,
    jump: Option<usize>,
    view: View,
    actions: Vec<Action>,
    cells: Arc<[inlay_preview::notebook::Cell]>,
    pub(super) images: HashMap<String, Attachment>,
    rasters: HashMap<PathBuf, Raster>,
    revision: u64,
}

pub(super) struct Loaded {
    id: DocumentId,
    revision: u64,
    serial: usize,
    ticket: inlay_host::Ticket,
    result: Result<(Reader, Markdown), String>,
}

impl App {
    pub(super) fn copied_code(&self) -> Option<String> {
        match self.hits.markdown_copy.as_ref()? {
            CodeCopy::Literal(text) => Some(text.to_string()),
            CodeCopy::Notebook {
                serial,
                block,
                visible,
            } => {
                let md = &self.preview.markdown;
                let reader = md.notebook.as_ref()?;
                let doc = self.editor.active()?;
                if *serial != md.parse_serial
                    || md.doc != Some(doc.id)
                    || reader.revision != doc.revision
                    || !self.notebook_preview()
                {
                    return None;
                }
                let start = md.parsed.as_ref()?.ranges.get(*block)?.start;
                reader.index.copy_block(start, visible)
            }
        }
    }

    /// 默认应用只能读取磁盘版本，避免用户误把未保存的修改当成已交付。
    pub(in crate::app) fn confirm_saved_notebook(&mut self, path: &Path) -> bool {
        use crate::app::AlertButton;
        if inlay_editor::PreviewKind::of("json", Some(path))
            == Some(inlay_editor::PreviewKind::Notebook)
            && self
                .editor
                .documents
                .iter()
                .any(|d| d.path.as_deref() == Some(path) && d.is_dirty())
        {
            let path = path.to_owned();
            self.show_alert(
                t!("common-open-with-default-app"),
                t!("preview-notebook-external"),
                vec![
                    AlertButton::new(t!("preview-notebook-open-saved")),
                    AlertButton::cancel(t!("common-cancel")),
                ],
                None,
                move |i, _| (i == 0).then(|| UserEvent::OpenSavedNotebook(path.clone())),
            );
            return true;
        }
        false
    }

    /// 当前文档是笔记本的阅读视图。原文与预览各自保留选区。
    pub(crate) fn notebook_preview(&self) -> bool {
        self.editor.active().is_some_and(|doc| {
            doc.preview_kind() == Some(PreviewKind::Notebook)
                && doc.preview_mode() == PreviewMode::Preview
        })
    }

    /// 从源位置跳转时暂时显示原文，不改变以后打开笔记本的方式。
    pub(in crate::app) fn reveal_notebook_json(&mut self) {
        if self.notebook_preview() {
            self.set_preview_mode(PreviewMode::Source);
        }
    }

    pub(super) fn parse_notebook(
        &mut self,
        id: DocumentId,
        revision: u64,
        ticket: inlay_host::Ticket,
        rope: ropey::Rope,
    ) {
        let md = &mut self.preview.markdown;
        let Some(session) = self.preview.session.as_ref() else {
            return;
        };
        let pane = Arc::downgrade(&session.pane);
        let history = md.notebook_outputs.get(&id).cloned();
        let scroll = md.scroll();
        let previous = md
            .notebook
            .as_ref()
            .filter(|reader| reader.revision == revision)
            .map(|reader| {
                (
                    Arc::clone(&reader.index),
                    reader.view.clone(),
                    reader.geometry.clone(),
                    !reader.changed,
                )
            });
        let serial = md.parse_serial;
        md.pending = Some(revision);
        let (sender, proxy) = (md.results.sender(), self.link.proxy.clone());
        inlay_editor::background::spawn(move || {
            let load = || {
                let cancelled = || ticket.cancelled() || pane.strong_count() == 0;
                let (index, view, geometry, moving) = match previous {
                    Some(loaded) => loaded,
                    None if rope.len_bytes() as u64 > inlay_editor::LARGE_FILE => {
                        return Err(t!("preview-notebook-limit").to_owned());
                    }
                    None => {
                        let mut text = String::with_capacity(rope.len_bytes());
                        for chunk in rope.chunks() {
                            if cancelled() {
                                return Err(String::new());
                            }
                            text.push_str(chunk);
                        }
                        let index = Arc::new(Notebook::parse_with_history(
                            text,
                            history.as_deref(),
                            &cancelled,
                        )?);
                        let view = View::default();
                        let geometry =
                            Geometry::new(&index, &view, &cancelled).ok_or_else(String::new)?;
                        (index, view, Arc::new(geometry), false)
                    }
                };
                let window = geometry.window(&index, &view, scroll);
                let Rendered {
                    parsed,
                    images,
                    actions,
                    cells,
                } = index
                    .render_range(&view, window.clone(), &cancelled)
                    .ok_or_else(String::new)?;
                Ok((
                    Reader {
                        language: inlay_syntax::find(index.language()).map(|l| l.name),
                        index,
                        geometry,
                        window,
                        lookup: None,
                        moving,
                        changed: false,
                        jump: None,
                        view,
                        images,
                        rasters: HashMap::new(),
                        revision,
                        actions,
                        cells: cells.into(),
                    },
                    parsed,
                ))
            };
            if ticket.cancelled() {
                return;
            }
            let result = load();
            if ticket.cancelled() || pane.strong_count() == 0 {
                return;
            }
            let done = Done::Notebook(Box::new(Loaded {
                id,
                revision,
                serial,
                ticket,
                result,
            }));
            if sender.send(done).is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        });
    }

    pub(super) fn install_notebook(&mut self, loaded: Loaded) {
        let Loaded {
            id,
            revision,
            serial,
            ticket,
            result,
        } = loaded;
        if !self
            .preview
            .session
            .as_ref()
            .is_some_and(|s| s.handle.accepts(&ticket, revision))
        {
            return;
        }
        let md = &mut self.preview.markdown;
        if md.doc != Some(id) || md.pending != Some(revision) || md.parse_serial != serial {
            return;
        }
        md.pending = None;
        if !self
            .editor
            .active()
            .is_some_and(|d| d.id == id && d.revision == revision)
            || !self.notebook_preview()
        {
            return;
        }
        let md = &mut self.preview.markdown;
        md.checked = Some(revision);
        md.lines = None;
        md.failed = None;
        md.embedded.clear();
        let previous = md.notebook.take();
        md.loaded.clear();
        md.parse_serial = md.parse_serial.wrapping_add(1);
        match result {
            Ok((mut reader, parsed)) => {
                if let Some(old) = previous.filter(|_| reader.moving) {
                    reader.lookup = old.lookup;
                    reader.jump = old.jump;
                    reader.rasters = old.rasters;
                    md.urls.retain(|_, url| reader.images.contains_key(url));
                    md.images.retain(|path, _| md.urls.contains_key(path));
                    reader
                        .rasters
                        .retain(|path, _| md.images.contains_key(path));
                } else {
                    md.forget_images();
                    md.find_doc = None;
                }
                md.notebook_outputs
                    .insert(id, reader.index.output_history());
                md.notebook = Some(Box::new(reader));
                md.register_notebook_images();
                md.parsed = Some(Arc::new(parsed));
            }
            Err(reason) => {
                md.reset(None);
                self.reveal_notebook_json();
                self.notify(crate::app::NoticeKind::Warning, reason);
            }
        }
    }

    pub(super) fn notebook_control(&mut self, index: &str) {
        if !self.notebook_preview() {
            return;
        }
        let md = &mut self.preview.markdown;
        let Some(reader) = md.notebook.as_mut() else {
            return;
        };
        let Some(action) = index
            .parse::<usize>()
            .ok()
            .and_then(|i| reader.actions.get(i).copied())
        else {
            return;
        };
        if md.pending.is_some()
            || !self
                .editor
                .active()
                .is_some_and(|d| d.revision == reader.revision && Some(d.id) == md.doc)
        {
            return;
        }
        reader.view.apply(action);
        reader.changed = true;
        md.checked = None;
        self.request_redraw();
    }
}

mod window;

/// 所有窗口当前可见的内嵌图片共享缓存，包括正在渲染的目标位图。
const PIXEL_BUDGET: u64 = 32 << 20;

impl MarkdownPreview {
    /// 预先提供布局所需的尺寸。只有图像进入视口时才请求解码和渲染。
    pub(super) fn register_notebook_images(&mut self) {
        let Some(reader) = &mut self.notebook else {
            return;
        };
        if self.images.is_empty() {
            reader.rasters.clear();
        }
        for (url, attachment) in &reader.images {
            let path = PathBuf::from(url);
            if self.images.contains_key(&path) {
                continue;
            }
            self.urls.insert(path.clone(), url.clone());
            let slot = match attachment.dimensions {
                Some((width, height)) => ImageSlot::Ready {
                    width,
                    height,
                    density: 1,
                    picture: None,
                    pixels: Vec::new(),
                    drawing: Vec::new(),
                },
                None => ImageSlot::Failed,
            };
            self.images.insert(path, slot);
        }
    }

    /// 分辨率不足时复用按预算采样的图。放大过的图也能在正文中缩小显示，
    /// 查看层与正文同时出现时不会轮流请求不同大小。
    pub(crate) fn notebook_raster_size(&self, path: &Path, size: (u32, u32)) -> (u32, u32) {
        self.notebook
            .as_ref()
            .and_then(|reader| reader.rasters.get(path))
            .filter(|slot| slot.requested.0 >= size.0 && slot.requested.1 >= size.1)
            .map_or(size, |slot| slot.size)
    }

    /// 只遍历已申请像素的图片，避免每帧遍历全部附件索引。
    pub(super) fn release_notebook_pixels(&mut self, shown: &[PathBuf]) -> bool {
        let Some(reader) = &mut self.notebook else {
            return false;
        };
        let viewer = self.diagram.as_ref().and_then(|v| match &v.content {
            ViewerContent::Image(path) if Some(v.doc) == self.doc => Some(path),
            _ => None,
        });
        reader.rasters.retain(|path, slot| {
            if slot.pending || Some(path) == viewer || shown.contains(path) {
                return true;
            }
            if let Some(ImageSlot::Ready { pixels, .. }) = self.images.get_mut(path) {
                pixels.clear();
            }
            false
        });
        true
    }
}

/// 与视图同寿命，窗口关闭、文档切换、版本失效、解码失败与离开视口都会归还配额。
struct Raster {
    used: Arc<AtomicU64>,
    requested: (u32, u32),
    size: (u32, u32),
    pending: bool,
}

fn bytes((w, h): (u32, u32)) -> u64 {
    (u64::from(w) * u64::from(h)).saturating_mul(4)
}

impl Drop for Raster {
    fn drop(&mut self) {
        self.used.fetch_sub(bytes(self.size), Ordering::Relaxed);
    }
}

impl Reader {
    /// 仅在界面线程申请。每窗口至多两个解码任务，其余由完成事件驱动，无需计时器轮询。
    pub(super) fn reserve(
        &mut self,
        app: &crate::inlay::Shared,
        path: &Path,
        requested: (u32, u32),
    ) -> Option<(u32, u32)> {
        if self.rasters.values().filter(|slot| slot.pending).count() >= 2 {
            return None;
        }
        let used = app.notebook_pixels.get_or_init(Default::default);
        let reclaim = self.rasters.get(path).map_or(0, |slot| bytes(slot.size));
        let remaining = PIXEL_BUDGET - used.load(Ordering::Relaxed) + reclaim;
        let size = sample_size(requested, remaining)?;
        self.rasters.remove(path);
        used.fetch_add(bytes(size), Ordering::Relaxed);
        self.rasters.insert(
            path.to_owned(),
            Raster {
                used: Arc::clone(used),
                requested,
                size,
                pending: true,
            },
        );
        Some(size)
    }

    pub(super) fn ready(&mut self, path: &Path) {
        if let Some(slot) = self.rasters.get_mut(path) {
            slot.pending = false;
        }
    }

    pub(super) fn failed(&mut self, path: &Path) {
        self.rasters.remove(path);
    }
}

/// 后打开的窗口即使遇到多张大图仍能分到像素，保持长宽比并向下取整。
fn sample_size(requested: (u32, u32), remaining: u64) -> Option<(u32, u32)> {
    let budget = (remaining / 2).max(4).min(remaining);
    let ratio = (budget as f64 / bytes(requested).max(1) as f64)
        .sqrt()
        .min(1.0);
    let side = |value| ((f64::from(value) * ratio) as u32).max(1);
    let size = (side(requested.0), side(requested.1));
    (bytes(size) <= budget).then_some(size)
}
