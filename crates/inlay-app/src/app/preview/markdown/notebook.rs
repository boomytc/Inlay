//! 点击只修改预览状态。每次后台排版的输入是文档快照或同一快照的索引。

use super::*;
use inlay_preview::notebook::{Action, Attachment, Notebook, Rendered, View};

pub(super) struct Reader {
    index: Arc<Notebook>,
    view: View,
    actions: Vec<Action>,
    pub(super) images: HashMap<String, Attachment>,
    revision: u64,
}

pub(super) struct Loaded {
    id: DocumentId,
    revision: u64,
    serial: usize,
    result: Result<(Reader, Markdown), String>,
}

impl App {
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
            doc.preview_kind().is_some_and(|k| {
                k.descriptor().resources == inlay_preview::formats::ResourcePolicy::Embedded
            }) && doc.preview_mode() == PreviewMode::Preview
        })
    }

    /// 从源位置跳转时暂时显示原文，不改变以后打开笔记本的方式。
    pub(in crate::app) fn reveal_notebook_json(&mut self) {
        if self.notebook_preview() {
            self.set_preview_mode(PreviewMode::Source);
        }
    }

    pub(super) fn parse_notebook(&mut self, id: DocumentId, revision: u64, rope: ropey::Rope) {
        let md = &mut self.preview.markdown;
        let previous = md
            .notebook
            .as_ref()
            .filter(|reader| reader.revision == revision)
            .map(|reader| (Arc::clone(&reader.index), reader.view.clone()));
        let serial = md.parse_serial;
        md.pending = Some(revision);
        let (sender, proxy) = (md.sender.clone(), self.link.proxy.clone());
        inlay_editor::background::spawn(move || {
            let load = || {
                let (index, view) = match previous {
                    Some(loaded) => loaded,
                    None if rope.len_bytes() as u64 > inlay_editor::LARGE_FILE => {
                        return Err(t!("preview-notebook-limit").to_owned());
                    }
                    None => (
                        Arc::new(Notebook::parse(rope.to_string())?),
                        View::default(),
                    ),
                };
                let Rendered {
                    parsed,
                    images,
                    actions,
                } = index.render(&view);
                Ok((
                    Reader {
                        index,
                        view,
                        images,
                        revision,
                        actions,
                    },
                    parsed,
                ))
            };
            let result = load();
            let done = Done::Notebook(Box::new(Loaded {
                id,
                revision,
                serial,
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
            result,
        } = loaded;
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
        md.notebook = None;
        md.forget_images();
        md.loaded.clear();
        md.parse_serial = md.parse_serial.wrapping_add(1);
        match result {
            Ok((reader, parsed)) => {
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
        md.checked = None;
        self.request_redraw();
    }
}

/// 预览缓存包括尚在渲染的目标位图；最多两张 2048 × 2048 的 RGBA。
const PIXEL_BUDGET: u64 = 32 << 20;

impl MarkdownPreview {
    /// 预先提供布局所需的尺寸。只有图像进入视口时才请求解码和渲染。
    pub(super) fn register_notebook_images(&mut self) {
        let Some(reader) = &self.notebook else {
            return;
        };
        for (url, attachment) in &reader.images {
            let path = PathBuf::from(url);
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

    /// 包含尚未绘制完成的图片预留空间。旧尺寸会在新请求成功分配后释放。
    pub(super) fn fits_notebook_cache(&self, path: &Path, size: (u32, u32)) -> bool {
        if self.notebook.is_none() {
            return true;
        }
        let bytes = |(w, h): (u32, u32)| u64::from(w) * u64::from(h) * 4;
        let mut used = bytes(size);
        let mut pending = 0;
        for (name, slot) in &self.images {
            if let ImageSlot::Ready {
                pixels, drawing, ..
            } = slot
            {
                pending += drawing.len();
                used += drawing.iter().copied().map(bytes).sum::<u64>();
                if name != path {
                    used += pixels.iter().map(|p| p.rgba.len() as u64).sum::<u64>();
                }
            }
        }
        used <= PIXEL_BUDGET && pending < 2
    }
}
