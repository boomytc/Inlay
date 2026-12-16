//! 文档预览：图片、SVG、Markdown 与表格的呈现、编辑区与预览之间的切换，以及解码好的图片、
//! 读好的表格等派生状态。

use super::*;

impl inlay_modules::PanelModel for Reading {
    fn row_count(&self) -> usize {
        1
    }
}

impl Document {
    /// 阅读标签把排版源文与可编辑文档分开。
    pub fn reading_view(&self) -> Option<&Reading> {
        self.panel_ref()
    }

    /// 视图类型同时标识标签归属，和标题、语言及路径无关。
    pub fn displays<T: inlay_modules::PanelModel>(&self) -> bool {
        self.panel_ref::<T>().is_some()
    }

    /// 只有声明该视图的模块才能取得其具体模型。
    pub fn panel_ref<T: inlay_modules::PanelModel>(&self) -> Option<&T> {
        (self.panel.as_deref()? as &dyn std::any::Any).downcast_ref()
    }
    /// 取得与当前面板类型相符的可变模型。
    pub fn panel_mut<T: inlay_modules::PanelModel>(&mut self) -> Option<&mut T> {
        (self.panel.as_deref_mut()? as &mut dyn std::any::Any).downcast_mut()
    }

    /// 返回编辑区显示的图；尚未解码完成或没有图时返回 `None`。
    pub fn picture(&self) -> Option<Arc<Picture>> {
        match self.presentation.picture() {
            Some(PictureState::Ready(picture)) => picture.upgrade(),
            _ => None,
        }
    }

    /// 是否在编辑区显示文本：不是图片、差异、日志、阅读、终端标签或无法打开的文件，且 SVG
    /// 没有切换到预览。
    ///
    /// 光标、查找、折叠等只对文本有意义。
    pub fn shows_text(&self) -> bool {
        self.file_view.is_none() && !self.previewing() && self.panel.is_none() && self.hex.is_none()
    }

    /// 是否能编辑文本：显示文本（见 [`Document::shows_text`]），或者是 Markdown 的预览（预览
    /// 上直接编辑，光标所在的块显示原文）。
    ///
    /// 编辑命令、粘贴、查找按它判断；只与编辑区的文本区有关的（折叠、粘滞滚动、逐行追溯）
    /// 仍按 [`Document::shows_text`]。
    pub fn edits_text(&self) -> bool {
        self.shows_text()
            || (self.previewing() && self.preview_kind().is_some_and(|k| k.descriptor().editable))
    }

    /// 当前文档能否切换到预览。大文件只有可从磁盘分块加载的表格可用。
    pub fn can_preview(&self) -> bool {
        self.preview_kind().is_some()
    }

    /// 当前显示的预览描述，含不可切换的阅读标签。普通源码按显示状态直接返回。
    pub fn active_preview(&self) -> Option<&'static inlay_formats::PreviewDescriptor> {
        if let Some(FileView::Preview(view)) = &self.file_view {
            Some(view.descriptor())
        } else if matches!(self.reading_view(), Some(Reading::Ready(_))) {
            Some(PreviewKind::Markdown.descriptor())
        } else if self.presentation.mode() != PreviewMode::Source {
            Some(self.preview_kind()?.descriptor())
        } else {
            None
        }
    }

    /// 能预览时是哪一种；不能预览时返回 `None`（见 [`Document::can_preview`]）。
    ///
    /// 按当前语言判断，JSON 另根据路径区分笔记本：未保存的新文件和扩展名不符的文件选择语言后同样可以预览。
    pub fn preview_kind(&self) -> Option<PreviewKind> {
        if self.file_view.is_some() || self.title.is_some() {
            return None;
        }
        let kind = PreviewKind::of(self.highlighter.language().id, self.path.as_deref())?;
        // 大文件的原文不在内存中：只有表格可以预览，内容取自磁盘上的文件。
        (!self.is_large() || kind.descriptor().streaming).then_some(kind)
    }

    /// 是否正在只看预览（SVG 的图、排好版的 Markdown 或 csv 的表格）。
    pub(super) fn previewing(&self) -> bool {
        self.presentation.mode() == PreviewMode::Preview
    }

    /// 文本是否可以编辑。
    ///
    /// 与 `readonly` 不同：正在预览的 SVG 在预览期间暂时只读，文本仍可编辑，切回源代码即可
    /// 修改；未保存的修改仍需备份，也可以换成磁盘版本。
    pub fn text_editable(&self) -> bool {
        if self.previewing() && self.can_preview() {
            !self.presentation.source_readonly(self.readonly)
        } else {
            !self.readonly
        }
    }

    /// 返回文档的显示方式：不能预览的文件总是 [`PreviewMode::Source`]。
    pub fn preview_mode(&self) -> PreviewMode {
        if self.can_preview() {
            self.presentation.mode()
        } else {
            PreviewMode::Source
        }
    }

    /// 换成 `mode` 显示。
    ///
    /// 只看 SVG、表格、LaTeX 的预览期间文档只读（看不到文字），离开时恢复原来的只读状态；
    /// Markdown 的预览可以直接编辑，不改只读状态。不满足 [`Document::can_preview`] 时不切换，
    /// 返回 `false`。
    pub fn set_preview_mode(&mut self, mode: PreviewMode) -> bool {
        let Some(kind) = self.preview_kind() else {
            return false;
        };
        self.presentation
            .switch(kind, mode, self.revision, &mut self.readonly)
    }

    /// 在 SVG 的源代码（或分栏）和只看预览之间切换，返回切换后是否处于预览。
    ///
    /// 不满足 [`Document::can_preview`] 时不切换，返回 `false`。
    pub fn toggle_preview(&mut self) -> bool {
        let mode = match self.preview_mode() {
            PreviewMode::Preview => PreviewMode::Source,
            PreviewMode::Source | PreviewMode::Split => PreviewMode::Preview,
        };
        self.set_preview_mode(mode) && mode == PreviewMode::Preview
    }

    /// 接收后台解码或绘制完成的结果，返回是否采用。
    ///
    /// `revision` 是生成该结果所依据的文档版本。版本已变化（例如文件被重新读取），或当前不在
    /// [`PictureState::Loading`] 状态时丢弃结果并返回 `false`。图片文件解码失败时，文档转为
    /// 无法读取的文件（`unsupported`），用户可以「重试」。
    pub fn set_picture(
        &mut self,
        revision: u64,
        result: Result<std::sync::Weak<Picture>, String>,
    ) -> bool {
        if revision != self.revision
            || !matches!(self.presentation.picture(), Some(PictureState::Loading))
        {
            return false;
        }
        match result {
            Ok(picture) => self.presentation.set_picture(PictureState::Ready(picture)),
            Err(reason) if self.file_view.is_some() => {
                self.presentation = Presentation::default();
                self.file_view = Some(FileView::Unreadable(reason));
            }
            Err(reason) => self.presentation.set_picture(PictureState::Failed(reason)),
        }
        true
    }
}
