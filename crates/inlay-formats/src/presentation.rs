//! 预览模型与切换规则。位图、表格互斥，阅读排版由当前可见的窗格持有。
use crate::{FilePreview, PreviewKind, PreviewMode, image::Picture, table::Table};
use std::sync::{Arc, Weak};

/// 编辑区中显示的图像的状态：解码或绘制中、已就绪，或失败原因。
#[derive(Debug, Clone)]
pub enum PictureState {
    /// 已交给后台线程解码（图片）或绘制（SVG）。
    Loading,
    /// 已生成可直接显示的位图。
    Ready(Weak<Picture>),
    /// 生成失败的原因（例如 SVG 语法错误）。
    Failed(String),
}

/// 表格读取的状态，见 [`TableView`]。
#[derive(Debug, Clone)]
pub enum TableState {
    /// 已交给后台线程读取。
    Loading,
    /// 已读取的表格。
    Ready(Weak<Table>),
    /// 读取失败的原因（例如文件损坏）。
    Failed(String),
}

/// 编辑区中只读的表格：xlsx 工作簿，或切换到预览、分栏的 csv、tsv。
#[derive(Debug, Clone)]
pub struct TableView {
    /// 读取的状态。
    pub state: TableState,
    /// 显示的表格依据的文档版本号（`revision`）：落后于文档时重新读取表格。
    pub revision: u64,
    /// 显示的是第几张工作表（从 0 起）。
    pub sheet: usize,
    /// 横向、纵向的滚动位置（逻辑像素）。纵向用 `f64`：行数很多时总高度超出 `f32` 能精确
    /// 表示的范围。
    pub scroll: (f32, f64),
    /// 选中的单元格：起点（按下处，或按住 `⇧` 之前所在的单元格）和当前格，均为（行号，列号）。
    ///
    /// 选区是以两者为对角的区域，打开时选中 A1。
    pub selection: ((usize, usize), (usize, usize)),
    /// 当前格卡片（完整显示单元格中未显示全的文字）的滚动位置（逻辑像素）。
    pub card_scroll: f32,
    /// 当前格的卡片是否已按 Esc 收起；切换到另一格时重新显示。
    pub card_closed: bool,
    /// 底部工作表标签栏的横向滚动位置（逻辑像素）。
    pub bar_scroll: f32,
    /// 当前工作表的标签是否已滚入标签栏的可见范围。
    pub bar_revealed: bool,
}

impl TableView {
    /// 待读取的表格，依据文档版本 `revision`。
    fn loading(revision: u64) -> Box<Self> {
        Box::new(Self {
            state: TableState::Loading,
            revision,
            sheet: 0,
            scroll: (0.0, 0.0),
            selection: ((0, 0), (0, 0)),
            card_scroll: 0.0,
            card_closed: false,
            bar_scroll: 0.0,
            bar_revealed: false,
        })
    }

    /// 返回已读取的表格；尚未读完或读取失败时返回 `None`。
    pub fn table(&self) -> Option<Arc<Table>> {
        match &self.state {
            TableState::Ready(table) => table.upgrade(),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
enum Display {
    #[default]
    Source,
    Split,
    Preview {
        source_readonly: bool,
    },
}

#[derive(Debug, Default)]
enum Model {
    #[default]
    None,
    Picture(PictureState),
    Table(Box<TableView>),
}

/// 文档只记录模式、交互位置和对当前预览资源的弱引用。
/// 位图、工作簿内容由预览使用者持有，最后一个使用者离开后即使文档仍打开也会释放。
#[derive(Debug, Default)]
pub struct Presentation {
    display: Display,
    model: Model,
}

impl Presentation {
    /// 只读二进制文档。阅读类文档和 PDF 由可见窗格维护布局和页面。
    pub fn file(kind: FilePreview, revision: u64) -> Self {
        let model = match kind {
            FilePreview::Image => Model::Picture(PictureState::Loading),
            FilePreview::Workbook => Model::Table(TableView::loading(revision)),
            FilePreview::Reading(_) | FilePreview::Pdf => Model::None,
        };
        Self {
            display: Display::Preview {
                source_readonly: true,
            },
            model,
        }
    }

    /// 按格式声明切换文本视图。禁止的模式不会改变用户的编辑状态或现有模型。
    pub fn switch(
        &mut self,
        kind: PreviewKind,
        mode: PreviewMode,
        revision: u64,
        readonly: &mut bool,
    ) -> bool {
        if !kind.descriptor().modes.contains(&mode) {
            return false;
        }
        *readonly = self.source_readonly(*readonly);
        self.display = match mode {
            PreviewMode::Source => Display::Source,
            PreviewMode::Split => Display::Split,
            PreviewMode::Preview => {
                let source_readonly = *readonly;
                *readonly |= !kind.descriptor().editable;
                Display::Preview { source_readonly }
            }
        };
        self.model = match (kind, mode) {
            (PreviewKind::Svg, PreviewMode::Preview) => Model::Picture(PictureState::Loading),
            (PreviewKind::Table, PreviewMode::Preview | PreviewMode::Split) => {
                Model::Table(TableView::loading(revision))
            }
            _ => Model::None,
        };
        true
    }

    /// 展示原文、分栏还是整页预览。
    pub fn mode(&self) -> PreviewMode {
        match self.display {
            Display::Source => PreviewMode::Source,
            Display::Split => PreviewMode::Split,
            Display::Preview { .. } => PreviewMode::Preview,
        }
    }

    /// 临时只读的阅读模式也保留原文编辑权。
    pub fn source_readonly(&self, current: bool) -> bool {
        match self.display {
            Display::Preview { source_readonly } => source_readonly,
            _ => current,
        }
    }

    /// 以磁盘新内容的属性更新原文编辑权。
    pub fn update_source(&mut self, readonly: bool) {
        if let Display::Preview { source_readonly } = &mut self.display {
            *source_readonly = readonly;
        }
    }

    /// 当前图像和错误状态。
    pub fn picture(&self) -> Option<&PictureState> {
        match &self.model {
            Model::Picture(PictureState::Ready(p)) if p.strong_count() == 0 => {
                Some(&PictureState::Loading)
            }
            Model::Picture(picture) => Some(picture),
            _ => None,
        }
    }
    /// 使上一版的位图或错误失效。
    pub fn reload_picture(&mut self) {
        if let Model::Picture(state) = &mut self.model {
            *state = PictureState::Loading;
        }
    }
    /// 只在图像模式中接收结果。
    pub fn set_picture(&mut self, state: PictureState) {
        if let Model::Picture(current) = &mut self.model {
            *current = state;
        }
    }

    /// 当前工作表及其可见位置。
    pub fn table(&self) -> Option<&TableView> {
        if let Model::Table(ref table) = self.model {
            Some(table)
        } else {
            None
        }
    }
    /// 更新工作表选择或滚动位置。
    pub fn table_mut(&mut self) -> Option<&mut TableView> {
        if let Model::Table(ref mut table) = self.model {
            Some(table)
        } else {
            None
        }
    }

    /// 标签不可见时回收大对象，保留工作表、选择、阅读位置以及可显示的错误。
    pub fn release_hidden(&mut self) {
        match &mut self.model {
            Model::Picture(state @ PictureState::Ready(_)) => *state = PictureState::Loading,
            Model::Table(view) if matches!(view.state, TableState::Ready(_)) => {
                view.state = TableState::Loading
            }
            _ => {}
        }
    }

    /// 未加载或快照已过期时，请求按当前版本重新生成表格。
    pub fn table_to_load(&self, revision: u64) -> Option<u64> {
        let view = self.table()?;
        let missing = match &view.state {
            TableState::Loading => true,
            TableState::Ready(weak) => weak.strong_count() == 0,
            TableState::Failed(_) => false,
        };
        (missing || view.revision != revision).then_some(revision)
    }

    /// 只有当前模型与文档版本都匹配时才接纳表格。
    pub fn set_table(
        &mut self,
        current: u64,
        revision: u64,
        result: Result<Weak<Table>, String>,
    ) -> bool {
        if current != revision {
            return false;
        }
        let Some(view) = self.table_mut() else {
            return false;
        };
        view.revision = revision;
        view.state = match result {
            Ok(resource) => {
                let Some(table) = resource.upgrade() else {
                    return false;
                };
                view.sheet = view.sheet.min(table.sheets.len().saturating_sub(1));
                TableState::Ready(resource)
            }
            Err(reason) => TableState::Failed(reason),
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_modes_keep_the_previous_view_and_source_permissions() {
        for mut locked in [false, true] {
            let initial = locked;
            let mut view = Presentation::default();
            assert!(view.switch(PreviewKind::Notebook, PreviewMode::Preview, 5, &mut locked));
            assert!(locked);
            assert!(!view.switch(PreviewKind::Notebook, PreviewMode::Split, 5, &mut locked));
            assert_eq!(view.mode(), PreviewMode::Preview);
            assert!(view.switch(PreviewKind::Notebook, PreviewMode::Source, 5, &mut locked));
            assert_eq!(locked, initial);
        }
    }

    #[test]
    fn stale_results_and_invisible_tables_release_rows_and_keep_position() {
        let mut view = Presentation::file(FilePreview::Workbook, 1);
        view.table_mut().unwrap().selection = ((1, 2), (3, 4));
        assert!(!view.set_table(2, 1, Err("stale".into())));
        assert_eq!(view.table_to_load(2), Some(2));
        let table = Arc::new(Table { sheets: Vec::new() });
        let weak = Arc::downgrade(&table);
        assert!(view.set_table(2, 2, Ok(weak.clone())));
        assert_eq!(view.table_to_load(2), None);
        drop(table);
        assert_eq!(view.table_to_load(2), Some(2));
        view.release_hidden();
        assert!(weak.upgrade().is_none());
        assert_eq!(view.table().unwrap().selection, ((1, 2), (3, 4)));
        assert_eq!(view.table_to_load(2), Some(2));
    }
}
