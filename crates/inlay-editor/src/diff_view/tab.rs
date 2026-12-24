//! 并排比较负责自己的只读标签、滚动范围和替换策略。通用文档只保留单个面板。
use super::DiffView;
use crate::{Document, DocumentId, Editor, replace_document};
use inlay_modules::{DocumentProvider, PanelModel};

struct Comparison;
impl DocumentProvider<(DocumentId, &str, DiffView)> for Comparison {
    type Output = Document;
    fn provide(&self, (id, title, view): (DocumentId, &str, DiffView)) -> Document {
        let mut doc = Document::snapshot(id, view.new.text.clone());
        doc.title = Some(title.to_owned());
        doc.panel = Some(Box::new(view));
        doc
    }
}

impl PanelModel for DiffView {
    fn row_count(&self) -> usize {
        self.scroll_rows().max(1)
    }
    fn replaced(&mut self, previous: &dyn PanelModel) {
        if let Some(old) = (previous as &dyn std::any::Any).downcast_ref::<Self>() {
            self.keep_blame(old);
        }
    }
}

impl Document {
    /// 当前标签的并排比较。
    pub fn diff_view(&self) -> Option<&DiffView> {
        self.panel_ref()
    }

    /// 更新当前标签的比较模型。
    pub fn diff_view_mut(&mut self) -> Option<&mut DiffView> {
        self.panel_mut()
    }

    /// 绘制或临时合并视图时移交当前比较，保留其他模块的面板。
    pub fn take_diff(&mut self) -> Option<Box<DiffView>> {
        if !self.displays::<DiffView>() {
            return None;
        }
        (self.panel.take()? as Box<dyn std::any::Any + Send>)
            .downcast()
            .ok()
    }

    /// 归还临时取出的比较模型。不能覆盖其他面板。
    pub fn set_diff(&mut self, view: Option<Box<DiffView>>) {
        if self.panel.is_none() || self.displays::<DiffView>() {
            self.panel = view.map(|v| v as Box<dyn PanelModel>);
        }
    }
}

impl Editor {
    /// 在标签 `slot` 中显示并排差异（替换原有内容）并切换到该标签，返回标签序号（从 0 起）。
    ///
    /// `slot` 不可用时按标题查找或新建。查找标签时跳过 `except`。
    pub fn show_diff_in(
        &mut self,
        slot: Option<DocumentId>,
        title: &str,
        mut view: DiffView,
        except: Option<DocumentId>,
    ) -> usize {
        view.set_unified(self.diff_unified);
        view.set_collapse(self.diff_collapse, 0);
        let index = slot.filter(|&id| Some(id) != except).and_then(|id| {
            self.documents
                .iter()
                .position(|d| d.id == id && d.displays::<DiffView>())
        });
        let Some(index) = index else {
            return self.show_readonly(title, except, Document::displays::<DiffView>, |id| {
                Comparison.provide((id, title, view))
            });
        };
        let doc = &mut self.documents[index];
        let fresh = Comparison.provide((doc.id, title, view));
        replace_document(doc, fresh);
        self.active = Some(index);
        index
    }

    /// 把差异标签 `id` 的内容替换为差异 `view`（标题改为 `title`），返回其序号，不切换标签。
    ///
    /// 滚动位置保持不变，折叠状态与光标是否在右侧沿用原差异。
    /// 标签已经关闭或不是差异标签时返回 `None`。
    pub fn replace_diff(&mut self, id: DocumentId, title: &str, view: DiffView) -> Option<usize> {
        let index = self
            .documents
            .iter()
            .position(|d| d.id == id && d.displays::<DiffView>())?;
        let doc = &mut self.documents[index];
        let (scroll, scroll_x) = (doc.scroll_line, doc.scroll_x);
        let mut view = view;
        if let Some(old) = doc.diff_view() {
            view.inherit(old);
            view.set_unified(self.diff_unified);
        }
        let fresh = Comparison.provide((id, title, view));
        replace_document(doc, fresh);
        doc.scroll_line = scroll;
        doc.scroll_x = scroll_x;
        Some(index)
    }

    /// 在只读标签中显示并排差异，标签标题为 `title`，并切换到该标签。
    ///
    /// 已存在标题相同的差异标签时，替换为新的差异而不新开标签。返回标签序号（从 0 起）。
    pub fn show_diff(&mut self, title: &str, view: DiffView) -> usize {
        self.show_diff_in(None, title, view, None)
    }
}
