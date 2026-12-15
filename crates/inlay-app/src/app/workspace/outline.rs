//! 辅助栏中的大纲面板：当前文档的函数、类型、标题等符号，按层级排成可以收起的树。
//!
//! 大纲作为编辑区右侧或下方辅助栏中的一个标签（停靠位置由 `editor.outlinePosition` 决定，默认
//! 右侧，见 [`super::aux_tabs`]）：标签就是它的标题，列表铺满面板。符号由
//! [`inlay_editor::symbols`] 逐行识别，没有可用的语言服务器符号时在后台提取，结果到达前列表
//! 保持原样。切换文档时立即开始提取；内容停止变化 [`OUTLINE_DELAY`] 后提取；尚未读完的文档
//! （`Document::is_pending`）读完后再提取。
//!
//! 收起的符号按名字记录，已保存的文件按路径区分，状态随目录的现场（`Session::outline`）保存；
//! 大纲标签是否打开随目录的辅助栏现场（`Session::aux`）保存。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use inlay_config::OutlinePosition;
use inlay_editor::DocumentId;
use inlay_editor::symbols::{self, Symbol};
use inlay_i18n::t;
use winit::keyboard::{Key, NamedKey};

use super::*;
use crate::app::animation::{Spring, SpringPreset};
use crate::app::status::breadcrumb::SymbolSync;

/// 同一文档的内容变化后，到重新提取符号之间的等待时长。
///
/// 与全局搜索合并连续输入的延迟（`SEARCH_DELAY`）相同：连续键入时只在停顿之后提取一次。
pub(crate) const OUTLINE_DELAY: Duration = super::global::SEARCH_DELAY;

/// 大纲里可以点击的位置，绘制时记下矩形（见 [`OutlineState::hits`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineTarget {
    /// 一个符号所在的行，值为 [`OutlineState::items`] 的下标：跳转到该符号。
    Row(usize),
    /// 有下级的符号行首的箭头，值同上：收起或展开。
    Arrow(usize),
}

/// 一个符号的下级正在展开或收起：下级的行从它下面逐渐露出（或逐渐收回），再下面的行随之移动，
/// 它的箭头同时转向，与文件树里目录的展开、收起相同。
#[derive(Debug, Clone, Copy)]
pub struct OutlineFold {
    /// 展开或收起的符号（[`OutlineState::items`] 的下标）。
    pub symbol: usize,
    /// 是否为展开；`false` 表示收起。
    pub expanding: bool,
    /// 动画的弹簧（0 到 1）。
    pub spring: Spring,
}

impl OutlineFold {
    /// 下级已露出的比例：0 表示完全收起，1 表示完全展开。
    pub fn reveal(&self) -> f32 {
        let eased = self.spring.value();
        if self.expanding { eased } else { 1.0 - eased }
    }
}

/// 绘制大纲列表时的各行：按展开后的样子排列，正在收起的下级仍在其中（见 [`OutlineFold`]）。
pub struct OutlineLayout {
    /// 各行的符号（[`OutlineState::items`] 的下标），按顺序排列。
    pub rows: Vec<usize>,
    /// 正在展开或收起的下级所占的行区间 `[起, 止)`；没有动画时为 `None`。
    pub block: Option<(usize, usize)>,
    /// 下级尚未露出的高度（逻辑像素）：其下方的行向上移动相应的距离。
    pub hidden: f32,
    /// 正在展开或收起的符号及其箭头转到的比例（0 朝右，1 朝下）。
    pub turning: Option<(usize, f32)>,
}

/// 大纲没有可列出的符号时的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineEmpty {
    /// 没有打开的文档。
    NoFile,
    /// 当前标签不是文本（图片、差异、日志等），没有大纲。
    NotText,
    /// 当前文档为大文件，没有读入内存，不提取符号。
    TooLarge,
    /// 文档里没有识别出符号。
    NoSymbols,
    /// PDF 的目录还在读。
    Reading,
    /// PDF 没有目录（书签）。
    NoBookmarks,
    /// EPUB 没有目录。
    NoContents,
}

/// 大纲的状态。
pub struct OutlineState {
    /// 大纲标签当前是否打开（存在于辅助栏标签栏中）；默认不打开，按工作区会话恢复。
    pub open: bool,
    /// 大纲所在辅助栏当前是否激活了大纲标签（而不是终端或结果标签）。
    pub in_panel: bool,
    /// 一个符号的下级正在展开或收起；没有时为 `None`。
    pub fold: Option<OutlineFold>,
    /// 最近一次已应用到大纲的文档及其版本号（`revision`）；尚未同步时为 `None`。
    source: Option<(DocumentId, u64)>,
    /// 当前列出的符号属于哪个文档；换成另一个文档的符号时重置滚动和选中。
    shown: Option<DocumentId>,
    /// 当前文档的符号，按在文件中出现的顺序排列。
    pub items: Vec<Symbol>,
    /// 列出的内容的种类：决定点击一项时转到哪里、当前项怎样确定。
    pub kind: OutlineKind,
    /// EPUB 目录各项在预览中的高度（见 [`AnchorTops`]）；排版改变后在下一次查询时重新计算。
    anchor_tops: std::cell::RefCell<Option<AnchorTops>>,
    /// 各符号的路径（见 [`symbol_paths`]），随 `items` 一起更新，绘制时不再逐帧拼接。
    paths: Vec<String>,
    /// 没有符号时的原因；有符号时为 `None`。
    pub empty: Option<OutlineEmpty>,
    /// 各文档中已收起的符号的路径（见 [`symbol_paths`]）。
    ///
    /// 按名字而不按行号记录，编辑使符号移动位置后仍保持收起。文件首次列出符号时从目录的现场
    /// 读入，此后以本字段为准。
    collapsed: HashMap<OutlineDoc, HashSet<String>>,
    /// 当前列出的符号所属的文档，作为查询 `collapsed` 的键。
    shown_doc: Option<OutlineDoc>,
    /// 列表的滚动量（逻辑像素）。
    pub scroll: f32,
    /// 键盘选中的符号（[`OutlineState::items`] 的下标）；为 `None` 时选中光标所在的符号。
    pub selected: Option<usize>,
    /// 上次滚动到可见的光标所在符号：光标移到另一个符号时才再次滚动，用户滚动列表后不被拉回。
    pub(super) revealed: Option<usize>,
}

impl Default for OutlineState {
    /// 尚未提取符号的状态：与没有打开文档时相同，写「未打开文件」。
    fn default() -> Self {
        OutlineState {
            open: false,
            in_panel: false,
            fold: None,
            source: None,
            shown: None,
            items: Vec::new(),
            paths: Vec::new(),
            empty: Some(OutlineEmpty::NoFile),
            collapsed: HashMap::new(),
            shown_doc: None,
            scroll: 0.0,
            selected: None,
            revealed: None,
            kind: OutlineKind::Symbols,
            anchor_tops: std::cell::RefCell::new(None),
        }
    }
}

/// 记录收起状态时区分文档的键。
///
/// 已保存的文件按路径区分，关闭后重新打开、重新启动后仍能对应；未保存过的文档按文档标识区分。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum OutlineDoc {
    /// 磁盘上的文件。
    File(PathBuf),
    /// 未保存过的文档。
    Untitled(DocumentId),
}

/// 把 PDF 或 EPUB 的目录（各条的标题、层级和指向的页）换成大纲的各项：页记在 `line`（没有页
/// 时为 `usize::MAX`），上级是外一层最近的一条，收起状态按名字记录时与代码的符号相同。
fn contents_symbols<'a>(
    entries: impl Iterator<Item = (&'a str, usize, Option<usize>)>,
) -> Vec<Symbol> {
    let mut parents: Vec<String> = Vec::new();
    entries
        .map(|(title, level, page)| {
            parents.truncate(level);
            let symbol = Symbol {
                name: title.to_owned(),
                kind: symbols::SymbolKind::Heading,
                line: page.unwrap_or(usize::MAX),
                col: 0,
                container: parents.last().cloned(),
                depth: parents.len(),
                heading: 0,
            };
            parents.push(title.to_owned());
            symbol
        })
        .collect()
}

/// 大纲列出的内容的种类。
#[derive(Debug, Clone, PartialEq)]
pub enum OutlineKind {
    /// 文档中的符号：各项的 `line` 是起始行，点击时移动光标，当前项按光标所在的行确定。
    Symbols,
    /// PDF 的书签：各项的 `line` 是指向的页（从 0 起，没有页时为 `usize::MAX`）；值是各项在
    /// 页内的位置（到页面上沿的距离与页高之比，只指向整页时为 0）。
    Pages(Vec<f32>),
    /// EPUB 的目录：值是各项指向的锚点（指向书外时为 `None`），点击时预览转到该锚点。
    Anchors(Vec<Option<String>>),
}

/// EPUB 目录各项的锚点在预览中的高度（逻辑像素，相对内容顶部；找不到锚点时为 `None`），
/// 以及计算时的排版：解析结果的地址、排版条件、总高度（`f32` 的位）和块数，任一项变化即重算。
type AnchorTops = (
    (usize, crate::app::preview::markdown::laid::Key, u32, usize),
    Vec<Option<f32>>,
);

/// 返回各符号的路径：从最外层上级到自身的名字，以 `\u{1f}`（单元分隔符）连接。
///
/// 路径用于记住收起的符号；同名的同级符号共用一个路径，一起收起、展开。
fn symbol_paths(items: &[Symbol]) -> Vec<String> {
    let mut stack: Vec<&str> = Vec::new();
    items
        .iter()
        .map(|symbol| {
            stack.truncate(symbol.depth);
            stack.push(&symbol.name);
            stack.join("\u{1f}")
        })
        .collect()
}

/// 第 `i` 个符号是否有下级：下一个符号的层级比它深。
pub(crate) fn has_children(items: &[Symbol], i: usize) -> bool {
    let depth = items.get(i).map(|s| s.depth);
    items
        .get(i + 1)
        .is_some_and(|next| Some(next.depth) > depth)
}

impl App {
    /// 设置中是否启用了大纲面板（`editor.outline`）。
    pub(crate) fn outline_enabled(&self) -> bool {
        self.config.outline != Some(false)
    }

    /// 大纲面板的停靠位置（`editor.outlinePosition`），未设置时默认在右侧辅助栏。
    pub(crate) fn outline_position(&self) -> OutlinePosition {
        self.config.outline_position.unwrap_or_default()
    }

    /// 大纲标签当前是否打开（启用且存在于辅助栏标签列表中）。
    pub(crate) fn outline_open(&self) -> bool {
        self.outline_enabled() && self.panels.outline.open
    }

    /// 符号列表逻辑上处于可见状态：大纲标签已打开且在对应辅助栏中激活、面板未收起或被遮挡，
    /// 且当前窗口尺寸能容纳该辅助栏（区分于打开动画首帧尚未展开宽度的瞬时绘制状态）。
    pub(crate) fn outline_shown(&self) -> bool {
        let dock = self.aux_tab_dock(super::aux_tabs::AuxTab::Outline);
        self.outline_tab_shown() && self.terminal_dock_fits(dock)
    }

    /// 符号列表当前帧已实际绘出有效矩形（用于鼠标点击与悬停命中）。
    pub(crate) fn outline_drawn(&self) -> bool {
        let o = self.layout.outline;
        self.outline_shown() && o.w > 0.0 && o.h > 0.0
    }

    /// 大纲在辅助栏中显示时，列表铺满辅助标签所在面板标签栏以下的部分；在终端面板排好之后调用。
    ///
    /// 窗口空间不足导致大纲无法容纳时，不允许隐藏的大纲继续持有键盘焦点。
    pub(in crate::app) fn place_docked_outline(&mut self) {
        self.layout.outline = Rect::default();
        if self.outline_tab_shown() {
            let dock = self.aux_tab_dock(super::aux_tabs::AuxTab::Outline);
            let card = self.terminal_dock_card(dock);
            if card.w > 0.0 && card.h > 0.0 {
                let top = card.y + crate::app::terminal::header_height(card);
                self.layout.outline =
                    Rect::new(card.x, top, card.w, (card.bottom() - top).max(0.0));
            }
        }
        self.reconcile_aux_focus();
    }

    /// 把键盘焦点交给已实际可见的大纲，并优先定位到当前光标所在的符号。
    fn focus_outline(&mut self) {
        if !self.outline_shown() {
            return;
        }
        self.forget_suspended_pin_in(self.aux_tab_dock(AuxTab::Outline));
        self.focus = Focus::Outline;
        self.panels.outline.selected = None;
        self.panels.outline.revealed = None;
        self.sync_outline(Instant::now());
        self.reveal_outline_current();
        self.request_redraw();
    }

    /// 快捷键 `⌘7` / `Alt+7` 或命令触发大纲：
    /// - 大纲已禁用时在状态栏提示；
    /// - 已实际可见且焦点在大纲时关闭大纲标签并返回编辑区；
    /// - 已实际可见但焦点不在大纲时聚焦大纲并定位当前光标所在符号；
    /// - 否则打开大纲标签（实际可见时聚焦，空间不足时提示且不聚焦）。
    pub(in crate::app) fn show_outline(&mut self) {
        if !self.outline_enabled() {
            self.flash(t!("workspace-outline-off"));
            return;
        }
        if self.outline_shown() {
            if self.focus == Focus::Outline {
                self.close_outline_tab(true);
            } else {
                self.focus_outline();
            }
            return;
        }
        self.open_outline_tab(true);
    }

    /// 状态栏大纲按钮：大纲实际可见时关闭大纲标签，否则打开并显示大纲。
    pub(in crate::app) fn toggle_outline_button(&mut self) {
        if !self.outline_enabled() {
            return;
        }
        if self.outline_shown() {
            self.close_outline_tab(self.focus == Focus::Outline);
        } else {
            self.open_outline_tab(false);
        }
    }

    /// 按当前文档更新符号，返回下次需要检查的时刻。
    ///
    /// 文档切换后立即提取；同一文档的版本号变化后，等 [`OUTLINE_DELAY`] 内不再变化时提取。大纲
    /// 不显示时不提取，再次显示时按当时的文档更新。文本词法符号与顶部路径导航栏共用后台缓存。
    pub(crate) fn sync_outline(&mut self, now: Instant) -> Option<Instant> {
        if !self.outline_shown() {
            return None;
        }
        // 尚未读取完的文档内容为空，读完后版本号不变：等读完再提取，否则读完后不再更新。
        if self.editor.active().is_some_and(|doc| doc.is_pending()) {
            return None;
        }
        let Some(doc) = self.editor.active() else {
            let o = &mut self.panels.outline;
            if o.source.is_some() || o.shown.is_some() {
                o.source = None;
                self.apply_outline(None, Vec::new(), Some(OutlineEmpty::NoFile));
            }
            return None;
        };
        let (id, revision) = (doc.id, doc.revision);
        if self.panels.outline.source == Some((id, revision)) {
            return None;
        }
        let pdf = doc.file_view
            == Some(inlay_editor::FileView::Preview(
                inlay_editor::FilePreview::Pdf,
            ));
        if pdf && inlay_preview::pdf::supported() {
            let path = doc.path.clone();
            let o = &mut self.panels.outline;
            o.source = Some((id, revision));
            o.anchor_tops.replace(None);
            let outline = self.preview.pdf.outline_of(path.as_deref());
            let empty = match outline.as_deref() {
                Some([]) => Some(OutlineEmpty::NoBookmarks),
                Some(_) => None,
                None => Some(OutlineEmpty::Reading),
            };
            let items = outline.as_deref().unwrap_or_default();
            let tops = items.iter().map(|i| i.top.unwrap_or(0.0)).collect();
            self.panels.outline.kind = OutlineKind::Pages(tops);
            let entries = items.iter().map(|i| (i.title.as_str(), i.level, i.page));
            self.apply_outline(Some(id), contents_symbols(entries), empty);
            return None;
        }
        if doc.file_view
            == Some(inlay_editor::FileView::Preview(
                inlay_editor::FilePreview::Reading(inlay_editor::ReadingKind::Epub),
            ))
        {
            let o = &mut self.panels.outline;
            o.source = Some((id, revision));
            o.anchor_tops.replace(None);
            let md = &self.preview.markdown;
            let current = md.doc == Some(id);
            let contents = current.then(|| md.contents.clone()).flatten();
            // 转换失败的书没有目录可读。
            let empty = match contents.as_deref() {
                Some([]) => Some(OutlineEmpty::NoContents),
                Some(_) => None,
                None if current && md.failed.is_some() => Some(OutlineEmpty::NotText),
                None => Some(OutlineEmpty::Reading),
            };
            let entries = contents.as_deref().unwrap_or_default();
            let anchors = entries.iter().map(|e| e.anchor.clone()).collect();
            self.panels.outline.kind = OutlineKind::Anchors(anchors);
            let rows =
                (entries.iter()).map(|e| (e.title.as_str(), e.level, e.anchor.as_ref().map(|_| 0)));
            self.apply_outline(Some(id), contents_symbols(rows), empty);
            return None;
        }
        if let Some(items) = self.lsp_symbols(doc).map(<[Symbol]>::to_vec) {
            let language = doc.highlighter.language().id;
            self.note_lsp_symbols(id, revision, language);
            let o = &mut self.panels.outline;
            o.source = Some((id, revision));
            o.anchor_tops.replace(None);
            o.kind = OutlineKind::Symbols;
            self.apply_outline(Some(id), items, None);
            return None;
        }
        // Markdown 的预览也是可以编辑的文本，同样列出标题。
        let empty = if !doc.edits_text() {
            Some(OutlineEmpty::NotText)
        } else if doc.is_large() || doc.text().rope().is_none() {
            Some(OutlineEmpty::TooLarge)
        } else {
            None
        };
        if let Some(empty) = empty {
            let o = &mut self.panels.outline;
            o.source = Some((id, revision));
            o.anchor_tops.replace(None);
            o.kind = OutlineKind::Symbols;
            self.apply_outline(Some(id), Vec::new(), Some(empty));
            return None;
        }
        let language = doc.highlighter.language().id;
        match self.sync_document_symbols(id, now) {
            SymbolSync::Ready => {
                let items = self
                    .cached_document_symbols(id, revision, language)
                    .map(<[Symbol]>::to_vec)
                    .unwrap_or_default();
                let o = &mut self.panels.outline;
                o.source = Some((id, revision));
                o.anchor_tops.replace(None);
                o.kind = OutlineKind::Symbols;
                self.apply_outline(Some(id), items, None);
                None
            }
            SymbolSync::Pending(wake) => wake,
            SymbolSync::Unavailable => {
                let o = &mut self.panels.outline;
                o.source = Some((id, revision));
                o.anchor_tops.replace(None);
                o.kind = OutlineKind::Symbols;
                self.apply_outline(Some(id), Vec::new(), Some(OutlineEmpty::TooLarge));
                None
            }
        }
    }

    /// EPUB 目录各项 `anchors` 中已经读到的最后一项的序号：锚点不低于视口上沿。滚到底时预览中
    /// 露出的都算读到，末尾的几项滚不到上沿。
    fn book_reached(&self, anchors: &[Option<String>]) -> Option<usize> {
        let md = &self.preview.markdown;
        let laid = md.layout.as_ref()?;
        let key = (
            laid.source,
            laid.key,
            laid.height.to_bits(),
            laid.blocks.len(),
        );
        let mut cache = self.panels.outline.anchor_tops.borrow_mut();
        if cache.as_ref().is_none_or(|(k, _)| *k != key) {
            let mut found: HashMap<&str, f32> = HashMap::new();
            for (entry, top) in laid.blocks.iter().zip(&laid.tops) {
                for (id, y) in &entry.block.anchors {
                    found.entry(id.as_str()).or_insert(top + y);
                }
            }
            let tops = anchors
                .iter()
                .map(|a| a.as_deref().and_then(|a| found.get(a).copied()));
            *cache = Some((key, tops.collect()));
        }
        let (_, tops) = cache.as_ref()?;
        let (scroll, max) = (md.scroll(), md.max_scroll());
        let probe = if max > 0.0 && scroll >= max - 1.0 {
            scroll + md.area.h
        } else {
            scroll + 1.0
        };
        tops.iter().rposition(|t| t.is_some_and(|y| y <= probe))
    }

    /// 列出的内容来源变了（PDF、EPUB 的目录读完了）：下一帧重新提取。
    pub(in crate::app) fn outline_source_changed(&mut self) {
        self.panels.outline.source = None;
        self.request_redraw();
    }

    /// 换上文档 `id` 的符号 `items`；`empty` 为没有符号时的原因，为 `None` 时按 `items` 是否为空
    /// 判断。换成另一个文档的符号时，滚动、选中和正在进行的展开收起一并重置。
    fn apply_outline(
        &mut self,
        id: Option<DocumentId>,
        items: Vec<Symbol>,
        empty: Option<OutlineEmpty>,
    ) {
        let doc = id.map(|id| {
            match self
                .editor
                .documents
                .iter()
                .find(|d| d.id == id)
                .and_then(|d| d.path.clone())
            {
                Some(path) => OutlineDoc::File(path),
                None => OutlineDoc::Untitled(id),
            }
        });
        // 文件首次列出符号时，从目录的现场读入上次的收起状态。
        if let Some(key @ OutlineDoc::File(path)) = &doc
            && !self.panels.outline.collapsed.contains_key(key)
        {
            let saved = self.saved_outline(path);
            self.panels.outline.collapsed.insert(key.clone(), saved);
        }
        let o = &mut self.panels.outline;
        let switched = o.shown != id;
        o.shown_doc = doc;
        o.empty = empty.or_else(|| items.is_empty().then_some(OutlineEmpty::NoSymbols));
        o.paths = symbol_paths(&items);
        o.items = items;
        o.shown = id;
        if switched {
            o.fold = None;
            o.scroll = 0.0;
            o.selected = None;
            o.revealed = None;
        } else {
            o.selected = o.selected.filter(|&i| i < o.items.len());
            o.fold = o.fold.filter(|f| f.symbol < o.items.len());
        }
        self.request_redraw();
    }

    /// 返回目录的现场中记录的、文件 `path` 的大纲里收起的符号。
    fn saved_outline(&self, path: &Path) -> HashSet<String> {
        self.current_session()
            .and_then(|s| s.outline.iter().find(|(file, _)| file == path))
            .map(|(_, symbols)| symbols.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// 返回现场 `root`（见 [`App::session_key`]）中各文件的大纲里收起的符号，按路径排序，用于
    /// 保存现场。
    ///
    /// 以现场中已有的记录为基础，本次运行中列出过符号的文件改用当前状态；没有收起符号的文件
    /// 不记录。
    pub(in crate::app) fn outline_session(&self, root: &Path) -> Vec<(PathBuf, Vec<String>)> {
        let mut files: BTreeMap<PathBuf, Vec<String>> = self
            .state
            .session_for(root)
            .map(|s| s.outline.iter().cloned().collect())
            .unwrap_or_default();
        for (doc, set) in &self.panels.outline.collapsed {
            let OutlineDoc::File(path) = doc else {
                continue;
            };
            if !path.starts_with(root) {
                continue;
            }
            if set.is_empty() {
                files.remove(path);
            } else {
                let mut symbols: Vec<String> = set.iter().cloned().collect();
                symbols.sort_unstable();
                files.insert(path.clone(), symbols);
            }
        }
        files.into_iter().collect()
    }

    /// 第 `i` 个符号的路径是否记为已收起。
    fn path_collapsed(&self, i: usize) -> bool {
        let o = &self.panels.outline;
        let (Some(doc), Some(path)) = (&o.shown_doc, o.paths.get(i)) else {
            return false;
        };
        o.collapsed.get(doc).is_some_and(|set| set.contains(path))
    }

    /// 当前列出的各行：未被收起的上级挡住的符号（[`OutlineState::items`] 的下标），按顺序排列。
    pub(crate) fn outline_rows(&self) -> Vec<usize> {
        self.outline_rows_opening(None)
    }

    /// 绘制时的各行：下级正在展开或收起时，按展开后的样子排列，并给出动画中的那一段。
    pub(crate) fn outline_layout(&self) -> OutlineLayout {
        let Some(fold) = self
            .panels
            .outline
            .fold
            .filter(|f| f.symbol < self.panels.outline.items.len())
        else {
            return OutlineLayout {
                rows: self.outline_rows(),
                block: None,
                hidden: 0.0,
                turning: None,
            };
        };
        let rows = self.outline_rows_opening(Some(fold.symbol));
        let items = &self.panels.outline.items;
        let depth = items[fold.symbol].depth;
        let block = rows.iter().position(|&i| i == fold.symbol).map(|parent| {
            let count = rows[parent + 1..]
                .iter()
                .take_while(|&&i| items[i].depth > depth)
                .count();
            (parent + 1, parent + 1 + count)
        });
        let reveal = fold.reveal();
        let count = block.map_or(0, |(start, end)| end - start);
        OutlineLayout {
            rows,
            block,
            hidden: (1.0 - reveal) * count as f32 * TREE_ROW,
            turning: Some((fold.symbol, reveal)),
        }
    }

    /// 列出的各行，`opening` 指定的符号按展开着处理（它的下级正在收起时仍要绘制）。
    fn outline_rows_opening(&self, opening: Option<usize>) -> Vec<usize> {
        let o = &self.panels.outline;
        let mut rows = Vec::with_capacity(o.items.len());
        // 正在隐藏的下级：收起的符号的层级，比它深的符号不列出。
        let mut hidden_below: Option<usize> = None;
        for (i, symbol) in o.items.iter().enumerate() {
            if hidden_below.is_some_and(|depth| symbol.depth > depth) {
                continue;
            }
            hidden_below = None;
            rows.push(i);
            if Some(i) != opening && has_children(&o.items, i) && self.path_collapsed(i) {
                hidden_below = Some(symbol.depth);
            }
        }
        rows
    }

    /// 第 `i` 个符号是否已收起。
    pub(crate) fn outline_collapsed(&self, i: usize) -> bool {
        self.path_collapsed(i)
    }

    /// 光标所在的符号：起始行不晚于光标所在行的最后一个符号；它被收起的上级挡住时为该上级。
    /// PDF 和 EPUB 的目录按预览读到的位置：指向的位置已经到了视口上沿的最后一项。
    pub(crate) fn outline_current(&self, rows: &[usize]) -> Option<usize> {
        let doc = self.editor.active()?;
        let o = &self.panels.outline;
        let at = match &o.kind {
            OutlineKind::Symbols => {
                let line = doc.text().pos_to_line_col(doc.selection.head).0;
                o.items.iter().rposition(|s| s.line <= line)?
            }
            OutlineKind::Pages(tops) => {
                let marks = (o.items.iter().zip(tops)).map(|(s, &top)| (s.line, top));
                self.pdf_reached(marks)?
            }
            OutlineKind::Anchors(anchors) => self.book_reached(anchors)?,
        };
        // 被挡住的符号属于它前面最近的那个列出的符号（收起的上级）。
        rows.iter().rev().copied().find(|&i| i <= at)
    }

    /// 高亮的行：键盘选中的符号，没有时为光标所在的符号。
    pub(crate) fn outline_highlight(&self, rows: &[usize]) -> Option<usize> {
        let selected = self.panels.outline.selected.filter(|i| rows.contains(i));
        selected.or_else(|| self.outline_current(rows))
    }

    /// 符号列表的区域；大纲未实际显示时为空矩形。
    pub(crate) fn outline_list(&self) -> Rect {
        self.layout.outline
    }

    /// 列表的最大滚动量（逻辑像素）：内容比列表高时多留一行空白。
    pub(crate) fn outline_max_scroll(&self) -> f32 {
        let content = (self.outline_rows().len() as f32 + 1.0) * TREE_ROW;
        (content - self.outline_list().h).max(0.0)
    }

    /// 光标移到另一个符号时，把它所在的行滚动到可见；每帧绘制大纲之前调用。
    ///
    /// 展开动画首帧等列表尚无有效高度时暂不滚动也不标记已定位，待具备有效尺寸后再精确定位。
    pub(crate) fn reveal_outline_current(&mut self) {
        if self.outline_list().h <= 0.0 {
            return;
        }
        let rows = self.outline_rows();
        let Some(current) = self.outline_current(&rows) else {
            return;
        };
        if self.panels.outline.revealed == Some(current) || self.panels.outline.selected.is_some() {
            return;
        }
        self.panels.outline.revealed = Some(current);
        if let Some(row) = rows.iter().position(|&i| i == current) {
            self.scroll_outline_to(row);
        }
    }

    /// 滚动列表使第 `row` 行完整可见；已经可见或列表尚无高度时不滚动。
    fn scroll_outline_to(&mut self, row: usize) {
        let list = self.outline_list();
        if list.h <= 0.0 {
            return;
        }
        let max = self.outline_max_scroll();
        let top = row as f32 * TREE_ROW;
        let before = self.panels.outline.scroll;
        let o = &mut self.panels.outline;
        if top < o.scroll {
            o.scroll = top;
        } else if top + TREE_ROW > o.scroll + list.h {
            o.scroll = top + TREE_ROW - list.h;
        }
        o.scroll = o.scroll.clamp(0.0, max);
        self.glide_pane(ScrollTarget::Outline, before);
    }

    /// 收起或展开第 `i` 个符号。
    pub(in crate::app) fn toggle_outline(&mut self, i: usize) {
        let o = &mut self.panels.outline;
        let (Some(doc), Some(path)) = (o.shown_doc.clone(), o.paths.get(i)) else {
            return;
        };
        let set = o.collapsed.entry(doc).or_default();
        let expanding = set.remove(path);
        if !expanding {
            set.insert(path.clone());
        }
        let spring = self.unit_spring(0.0, 1.0, SpringPreset::Layout);
        self.panels.outline.fold = spring.map(|spring| OutlineFold {
            symbol: i,
            expanding,
            spring,
        });
        self.request_redraw();
    }

    /// 是否有展开着的、带下级的符号：有时「全部折叠」，否则「全部展开」。
    pub(crate) fn outline_any_expanded(&self) -> bool {
        (0..self.panels.outline.items.len())
            .any(|i| has_children(&self.panels.outline.items, i) && !self.outline_collapsed(i))
    }

    /// 全部折叠（有展开着的符号时）或全部展开。
    pub(in crate::app) fn fold_all_outline(&mut self) {
        let collapse = self.outline_any_expanded();
        let o = &mut self.panels.outline;
        let Some(doc) = o.shown_doc.clone() else {
            return;
        };
        let set = o.collapsed.entry(doc).or_default();
        for (i, path) in o.paths.iter().enumerate() {
            if !has_children(&o.items, i) {
                continue;
            }
            if collapse {
                set.insert(path.clone());
            } else {
                set.remove(path);
            }
        }
        o.selected = None;
        o.fold = None;
        self.panels.outline.scroll = self.panels.outline.scroll.min(self.outline_max_scroll());
        self.request_redraw();
    }

    /// 跳转到第 `i` 个符号并选中它的名字，若面板处于最大化则先还原让出编辑区，再交还焦点。
    pub(in crate::app) fn jump_to_outline(&mut self, i: usize) {
        let Some(symbol) = self.panels.outline.items.get(i) else {
            return;
        };
        let (line, col, len) = (symbol.line, symbol.col, symbol.name.chars().count());
        self.panels.outline.selected = None;
        self.panels.outline.revealed = Some(i);
        match &self.panels.outline.kind {
            OutlineKind::Symbols => {
                self.make_room_for_editor();
                self.relayout();
                self.jump_to(line, col, len);
            }
            // PDF 的书签、EPUB 的目录：转到指向的位置；指向书外（网址、别的文件）的不动。
            OutlineKind::Pages(tops) => {
                if line != usize::MAX {
                    let top = tops.get(i).copied().unwrap_or(0.0);
                    self.make_room_for_editor();
                    self.focus = Focus::Editor;
                    self.relayout();
                    self.scroll_pdf_to_place(line, top);
                }
            }
            OutlineKind::Anchors(anchors) => {
                if let Some(anchor) = anchors.get(i).cloned().flatten() {
                    self.make_room_for_editor();
                    self.focus = Focus::Editor;
                    self.relayout();
                    self.jump_to_anchor(&anchor);
                }
            }
        }
    }

    /// 点击了大纲里的 `target`。
    pub(in crate::app) fn press_outline(&mut self, target: OutlineTarget) {
        match target {
            OutlineTarget::Row(i) => self.jump_to_outline(i),
            OutlineTarget::Arrow(i) => {
                self.focus = Focus::Outline;
                self.panels.outline.selected = Some(i);
                self.toggle_outline(i);
            }
        }
    }

    /// 焦点在大纲上时按下 `key`：上下键在行之间移动，左键收起或移到上级，右键展开或移到第一个
    /// 下级，回车跳转，`Esc` 把焦点还给编辑区。
    pub(in crate::app) fn outline_key(&mut self, key: &Key) {
        if !self.outline_shown() {
            self.focus = Focus::Editor;
            return;
        }
        let rows = self.outline_rows();
        let Some(at) = self.outline_highlight(&rows) else {
            if matches!(key, Key::Named(NamedKey::Escape)) {
                self.make_room_for_editor();
                self.focus = Focus::Editor;
                self.relayout();
                self.request_redraw();
            }
            return;
        };
        let row = rows.iter().position(|&i| i == at).unwrap_or(0);
        let items = &self.panels.outline.items;
        let depth = items[at].depth;
        let target = match key {
            Key::Named(NamedKey::ArrowUp) => rows.get(row.wrapping_sub(1)).copied(),
            Key::Named(NamedKey::ArrowDown) => rows.get(row + 1).copied(),
            Key::Named(NamedKey::Home) => rows.first().copied(),
            Key::Named(NamedKey::End) => rows.last().copied(),
            Key::Named(NamedKey::ArrowLeft) => {
                if has_children(items, at) && !self.outline_collapsed(at) {
                    self.toggle_outline(at);
                    return;
                }
                // 上级：它前面最近的、层级更浅的符号。
                items[..at].iter().rposition(|s| s.depth < depth)
            }
            Key::Named(NamedKey::ArrowRight) => {
                if has_children(items, at) && self.outline_collapsed(at) {
                    self.toggle_outline(at);
                    return;
                }
                has_children(items, at).then_some(at + 1)
            }
            Key::Named(NamedKey::Enter) => {
                self.jump_to_outline(at);
                return;
            }
            Key::Named(NamedKey::Escape) => {
                self.make_room_for_editor();
                self.focus = Focus::Editor;
                self.relayout();
                self.request_redraw();
                return;
            }
            _ => None,
        };
        if let Some(target) = target {
            self.panels.outline.selected = Some(target);
            let rows = self.outline_rows();
            if let Some(row) = rows.iter().position(|&i| i == target) {
                self.scroll_outline_to(row);
            }
            self.request_redraw();
        }
    }
}
