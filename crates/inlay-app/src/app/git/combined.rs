//! 合并差异标签：「未提交的更改」或一个提交（见 `commit`）的全部更改按文件依次排成一段段。
//! 每段是段头（路径、状态、增删行数）和该文件的差异，比较的内容与单独打开时相同（[`DiffKind`]），
//! 部分暂存的文件分成两段。合并差异中可以查找、选择和暂存，编辑与回滚使用单文件差异。
//!
//! 各段在后台比较，可见的先比较；未提交的更改随 Git 状态和编辑器中的修改重新比较，正在看的
//! 位置不动。绘制和鼠标操作把一段的差异临时换进标签（[`App::with_combined_section`]）。

use std::sync::mpsc::{Receiver, Sender, channel};

use inlay_git::Entry;

use super::diffs::{Target, prepare};
use super::*;
use crate::app::animation::{Spring, SpringPreset};
use crate::app::diff::{DIFF_HEADER, DiffTarget};
use crate::app::diff_parts;
use crate::app::git::blame::{BlameKey, blame_label};
use crate::app::git::commit::CommitGroup;
use cpui_render::Rect;
use inlay_core::Selection;
use inlay_editor::diff_view::{LEFT, RIGHT};
use inlay_git::BlameCommit;
use winit::event::MouseButton;

mod blame;
mod comments;
mod commit;
mod find;
mod review;
pub(crate) use comments::comment_location;
mod review_merge;
mod section;
mod selection;

use commit::Arrival;
pub(crate) use commit::Source;

use find::FindText;

/// 同时在后台比较的段数（取自调参）：看得见的段很快出来，又不让许多文件同时读进内存。
const RUNNING: usize = 2;

/// 段头那一行的高度（逻辑像素），与提交视图的文件行相近。上方的间隔见 [`App::combined_gap`]。
pub(crate) const SECTION_ROW: f32 = 32.0;

/// 跳到一处更改后，它的第一行离视口顶边几行：与差异标签打开时的位置相同。
const LEAD: f64 = 3.0;

/// 一段的内容。
pub(crate) enum Body {
    /// 还没有比较完。
    Waiting,
    /// 这个文件的差异，排法见 [`arrange`]。
    Ready(Box<DiffView>),
    /// 不显示内容的原因：二进制、过大、子模块、无法读取，或文字没有变化。
    Skipped(String),
}

/// 一个文件的一段。
pub(crate) struct Section {
    /// 这一段的编号，在标签里不重复，不随段的增减变化：逐行追溯按它记结果。
    pub(crate) id: u32,
    /// 文件的路径。
    pub(crate) path: PathBuf,
    /// 本段比较跨越改名时的旧路径。
    pub(crate) from: Option<PathBuf>,
    /// 比较的两份内容。
    pub(crate) kind: DiffKind,
    /// 段头上显示的状态，与提交视图中这一行的字母相同。
    pub(crate) change: Change,
    /// 这一段的内容。
    pub(crate) body: Body,
    object: String,
    version: Option<String>,
    /// 是否折叠：只显示段头。
    pub(crate) folded: bool,
    /// 需要（重新）比较。
    stale: bool,
    /// 正在后台比较。
    running: bool,
    /// 比较时编辑器中这个文件的版本号；比较的是磁盘内容时为 `None`。
    revision: Option<u64>,
    /// 比较磁盘内容时文件的版本（读文件之前取）；比较的是编辑器中的内容、远端的文件
    /// 或者取不到时为 `None`。
    stamp: Option<FileStamp>,
}

/// 仅在未收到具体文件事件时，按文件身份、大小、修改时间和变更时间复用比较。
type FileStamp = inlay_editor::DiskVersion;

/// `a` 与 `b` 两侧的内容是否都相同。
fn same_text(a: &DiffView, b: &DiffView) -> bool {
    match (&a.media, &b.media) {
        (Some(ma), Some(mb))
            if ma.kind != inlay_editor::diff_view::MediaDiffKind::Svg
                && mb.kind != inlay_editor::diff_view::MediaDiffKind::Svg =>
        {
            ma.kind == mb.kind
                && ma.signatures == mb.signatures
                && ma.signatures.iter().all(Option::is_some)
                && [LEFT, RIGHT].into_iter().all(|s| {
                    std::mem::discriminant(&ma.sides[s]) == std::mem::discriminant(&mb.sides[s])
                })
        }
        (None, None) => a.old.text == b.old.text && a.new.text == b.new.text,
        (Some(ma), Some(mb))
            if ma.kind == inlay_editor::diff_view::MediaDiffKind::Svg
                && mb.kind == inlay_editor::diff_view::MediaDiffKind::Svg =>
        {
            a.old.text == b.old.text && a.new.text == b.new.text
        }
        _ => false,
    }
}

/// 本机文件 `path` 现在的版本；远端的文件、取不到时为 `None`（每次都重新比较）。
fn file_stamp(path: &Path) -> Option<FileStamp> {
    if inlay_backend::is_remote(path) {
        return None;
    }
    let meta = inlay_backend::fs::metadata(path).ok()?;
    Some(meta.into())
}

/// 逐级核对路径是否存在。遇到链接或读取失败时返回 None，不能把被替换的目录当成空目录。
fn exists_without_links(root: &Path, path: &Path) -> Option<bool> {
    let relative = path.strip_prefix(root).ok()?;
    let mut current = root.to_owned();
    for part in relative.components() {
        let std::path::Component::Normal(name) = part else {
            return None;
        };
        current.push(name);
        match inlay_backend::fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_symlink() => return None,
            Err(error) => return (error.kind() == std::io::ErrorKind::NotFound).then_some(false),
            _ => {}
        }
    }
    Some(true)
}

impl Section {
    /// 可执行、符号链接等模式不一定伴随文字变化。
    pub(crate) fn object_mode(&self) -> Option<&str> {
        let (mode, _) = self.object.split_once(':')?;
        (mode != "000000" && (mode != "100644" || matches!(self.body, Body::Skipped(_))))
            .then_some(mode)
    }

    /// 段头以下的显示行数：折叠、不显示内容时为 0，还没比较完时留一行写「正在比较」；
    /// 图片段按固定限高折算为显示行数。
    pub(crate) fn body_rows(&self, line_height: f32) -> f64 {
        match &self.body {
            _ if self.folded => 0.0,
            Body::Waiting => 1.0,
            Body::Ready(view) if view.shows_visual_media() => {
                let px = view.media.as_ref().map_or(
                    240.0,
                    inlay_editor::diff_view::MediaDiff::combined_height_px,
                );
                f64::from(px / line_height.max(1.0))
            }
            Body::Ready(view) => view.scroll_rows() as f64,
            Body::Skipped(_) => 0.0,
        }
    }

    /// 增删行数；还没比较完、不显示内容时为 `None`。
    pub(crate) fn stats(&self) -> Option<(usize, usize)> {
        match &self.body {
            Body::Ready(view) => Some(view.stats()),
            _ => None,
        }
    }
}

/// 后台比较完的一段。
struct Compared {
    /// 比较时的仓库；之后换了目录时丢弃。
    root: PathBuf,
    /// 文件的路径。
    path: PathBuf,
    /// 比较的两份内容。
    kind: DiffKind,
    /// 比较时编辑器中这个文件的版本号（见 [`Section::revision`]）。
    revision: Option<u64>,
    /// 比较前取到的磁盘版本（见 [`Section::stamp`]）。
    stamp: Option<FileStamp>,
    /// 比较结果；不能比较时为原因。
    version: Option<String>,
    view: Result<DiffView, String>,
}

/// 「未提交的更改」标签。
pub(crate) struct CombinedTab {
    // 同一个文档标签可以换成另一份审阅，旧输入框和菜单不能作用到新列表。
    review_id: usize,
    /// 标签对应的文档（一个空的只读文档，内容由这里绘制）。
    pub(crate) doc: DocumentId,
    /// 各段，顺序同提交视图的列表。
    pub(crate) sections: Vec<Section>,
    /// 上一次列段时 `HEAD` 的提交号：变了时左侧的内容都变了，全部重新比较。
    oid: Option<String>,
    /// 显示的内容：未提交的更改，或者一个提交。
    pub(crate) source: Source,
    /// 后台交回的结果。
    results: (Sender<Arrival>, Receiver<Arrival>),
    /// 正在把段交给后台（见 [`App::pump_combined`]）。
    pumping: bool,
    /// 最近一次跳到的更改开头的位置（显示行），以及跳过去以后的滚动位置。
    ///
    /// 滚动位置没变时「上一处」「下一处」从这一处算起：内容不满一屏、最后几处滚不到顶部时，
    /// 按滚动位置算会一直停在同一处。用户滚动以后改按滚动位置算。
    focus: Option<(f64, f64)>,
    /// 下一段的编号（见 [`Section::id`]）。
    next_id: u32,
    /// 正换进标签的段（见 [`App::with_combined_section`]）。
    pub(crate) inside: Option<usize>,
    /// 当前段：最近点选或跳转到的段，按键和编辑的命令交给它。
    pub(crate) current: Option<usize>,
    /// 按着鼠标的那一段：松开之前移动、松开都交给它。
    pressed: Option<usize>,
    /// 鼠标下的那一段：它的部件按差异的悬停绘制。
    pub(crate) hovered: Option<usize>,
    /// 各段上一帧画出的差异部件（展开、勾选、「»」、逐行追溯等），换进标签时交给差异使用。
    pub(crate) section_hits: Vec<(usize, Vec<(Rect, DiffTarget)>)>,
    /// 各段内容的代数：有段换了内容、增减了段时加一，查找据此重新开始。
    generation: u64,
    pub(crate) scope: find::FindScope,
    review: inlay_config::GitReview,
    branch: Option<review::Branch>,
    resume: bool,
    counts: std::cell::OnceCell<review::Progress>,
    /// 查找用的快照（见 [`App::update_combined_find`]）。
    find: Option<FindText>,
    /// 查找选中的匹配在快照中的位置。
    found: Option<(usize, usize)>,
    /// 正在折叠、展开的一段。
    pub(crate) fold: Option<SectionFold>,
}

/// 一段折叠或展开的过渡：正文的高度在全高和 0 之间变化，后面的段跟着移动。
pub(crate) struct SectionFold {
    /// 这一段的编号（见 [`Section::id`]）。
    id: u32,
    /// 是否为折叠；折叠在过渡结束后才写入 [`Section::folded`]。
    folding: bool,
    /// 过渡的弹簧（0 到 1）。
    pub(crate) spring: crate::app::animation::Spring,
}

impl SectionFold {
    /// 正文露出的比例：0 为折叠，1 为展开。
    fn open(&self) -> f32 {
        let progress = self.spring.value();
        if self.folding {
            1.0 - progress
        } else {
            progress
        }
    }
}

fn next_review_id() -> usize {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl CombinedTab {
    /// 是否有一段正在折叠、展开：过渡期间逐帧绘制。
    pub(crate) fn folding(&self) -> bool {
        self.fold.is_some()
    }
}

/// 「未提交的更改」标签上可以点的地方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CombinedHit {
    /// 第几段的段头：折叠或展开这一段；按住 ⌥ 时全部折叠或展开。
    Header(usize),
    Scope,
    More,
    Review(usize),
    Note(usize),
    Notes,
    MergeReviewed,
    NextUnread,
    /// 段头上的「打开文件」。
    OpenFile(usize),
    /// 段头上的「在差异标签中打开」。
    OpenDiff(usize),
    /// SVG 段头上的「视觉对比 / 源码差异」切换按钮。
    ToggleVisual(usize),
    /// 工具栏上的「上一处更改」。
    Previous,
    /// 工具栏上的「折叠所有文件」或「展开所有文件」。
    FoldFiles,
    /// 工具栏上的「下一处更改」。
    Next,
    /// 工具栏上的「折叠未更改的行」开关，同差异标签。
    Collapse,
    /// 工具栏上的单栏、并排切换，同差异标签。
    Layout,
    /// 工具栏最右端的「合并差异视图」开关（开着）：关掉后换回单个文件的差异。
    View,
}

/// 「未提交的更改」标签的排版。
#[derive(Debug, Clone, Copy)]
pub(crate) struct CombinedParts {
    /// 顶部的工具栏：标题、文件数、增删行数和按钮。
    pub(crate) toolbar: Rect,
    /// 工具栏下面排各段的区域。
    pub(crate) body: Rect,
}

/// 文件在组 `group` 里比较哪两份内容，同单独打开它的差异（见 `App::commit_diff_kind`）。
fn group_kind(entry: &Entry, group: CommitGroup) -> DiffKind {
    match group {
        // 暂存区等于 HEAD 时直接复用未改变的文件和媒体。发生部分暂存后重新按两侧比较。
        _ if entry.conflicted() || entry.staged.is_none() => DiffKind::Whole,
        CommitGroup::Staged => DiffKind::Staged,
        CommitGroup::Changes => DiffKind::Unstaged,
        CommitGroup::Conflicts => DiffKind::Whole,
    }
}

/// 文件在组 `group` 里显示的状态，同提交视图中这一行的字母。
fn group_change(entry: &Entry, group: CommitGroup) -> Change {
    match group {
        CommitGroup::Staged => entry.staged.unwrap_or_else(|| entry.shown()),
        CommitGroup::Changes => entry.unstaged.unwrap_or_else(|| entry.shown()),
        _ => entry.shown(),
    }
}

impl App {
    /// 「未提交的更改」标签；没有打开时为 `None`。
    pub(crate) fn combined_tab(&self) -> Option<&CombinedTab> {
        self.git.combined.as_ref()
    }

    /// 当前标签是不是「未提交的更改」。
    ///
    /// 某一段换进标签期间（[`Self::with_combined_section`]）不算：标签此时就是那一段的差异，
    /// 按差异标签处理。
    pub(crate) fn combined_active(&self) -> bool {
        let active = self.editor.active().map(|d| d.id);
        (self.combined_tab()).is_some_and(|tab| Some(tab.doc) == active && tab.inside.is_none())
    }

    /// 当前标签是不是提交视图中文件的差异：标题栏上有「合并差异视图」开关。
    pub(crate) fn diff_combinable(&self) -> bool {
        let active = self.editor.active().map(|d| d.id);
        active.is_some_and(|id| self.git.diff_tabs.contains_key(&id))
    }

    /// 「未提交的更改」标签对应的文档在第几个。
    fn combined_index(&self) -> Option<usize> {
        let id = self.combined_tab()?.doc;
        self.editor.documents.iter().position(|d| d.id == id)
    }

    /// 窄栏将进度和操作分成两行，查找条和内容区沿用同一高度。
    pub(in crate::app) fn combined_toolbar_height(&self) -> f32 {
        let narrow = if self.layout.search.h > 0.0 {
            480.0
        } else {
            340.0
        };
        if self.layout.editor.w < narrow {
            DIFF_HEADER + 30.0
        } else {
            DIFF_HEADER
        }
    }

    /// 标签的排版：工具栏和排各段的区域。
    pub(crate) fn combined_parts(&self) -> CombinedParts {
        let editor = self.layout.editor;
        let toolbar = Rect::new(editor.x, editor.y, editor.w, self.combined_toolbar_height());
        let search = self.layout.search;
        let top = if search.h > 0.0 {
            toolbar.bottom().max(search.bottom() + 4.0)
        } else {
            toolbar.bottom()
        };
        let body = Rect::new(editor.x, top, editor.w, (editor.bottom() - top).max(0.0));
        CombinedParts { toolbar, body }
    }

    /// 第 `i` 段的段头上方到上一段的间隔（逻辑像素）：上一段展开时一行高，画成斜线纹；折叠时只留
    /// 1 逻辑像素的分隔线；过渡中按上一段露出的比例取两者之间。
    pub(crate) fn combined_gap(&self, i: usize) -> f32 {
        let open = i
            .checked_sub(1)
            .map_or(1.0, |previous| self.combined_section_open(previous));
        1.0 + (self.fonts.line_height - 1.0) * open
    }

    /// 窄栏把比较两端放到文件名下面，段头吸顶和查找定位也用这个高度。
    pub(crate) fn combined_section_height(&self) -> f32 {
        if self.layout.editor.w < 545.0 && self.combined_commit().is_none_or(|c| c.external) {
            SECTION_ROW + 20.0
        } else {
            SECTION_ROW
        }
    }

    /// 段头的高度（逻辑像素），含前面的间隔。
    pub(crate) fn combined_header(&self, i: usize) -> f32 {
        self.combined_gap(i) + self.combined_section_height()
    }

    /// 段头占几个显示行（可以是小数）。
    pub(crate) fn combined_header_rows(&self, i: usize) -> f64 {
        f64::from(self.combined_header(i) / self.fonts.line_height)
    }

    /// 各段的起始位置（显示行，含段头上面的间隔），最后一项是总长。第一段没有间隔：它的起始
    /// 位置在 0 之上一个间隔处。
    ///
    /// 一段正在展开、折叠未更改的内容时，按过渡中还没露出的高度算短，后面的段跟着移动。
    pub(crate) fn combined_starts(&self) -> Vec<f64> {
        let lh = self.fonts.line_height;
        let moving = self
            .motion
            .diff_fold
            .as_ref()
            .and_then(|m| Some((m.section?, m)));
        // 段与段之间才有间隔：第一段的间隔放在滚动范围的顶边之上，看不见。
        let tab_fold = self.combined_tab().and_then(|t| t.fold.as_ref());
        let mut at = -f64::from(self.combined_gap(0) / lh);
        let mut starts = vec![at];
        let sections = self.combined_tab().map_or(&[][..], |t| &t.sections);
        for (i, section) in sections.iter().enumerate() {
            let hidden = match (moving, &section.body) {
                (Some((id, m)), Body::Ready(view)) if id == section.id && view.is_open(m.gap) => {
                    f64::from(m.hidden(lh) / lh)
                }
                _ => 0.0,
            };
            let open = match tab_fold {
                Some(fold) if fold.id == section.id => f64::from(fold.open()),
                _ => 1.0,
            };
            at += self.combined_header_rows(i) + (section.body_rows(lh) - hidden).max(0.0) * open;
            starts.push(at);
        }
        starts
    }

    /// 各段段头那一行的位置（显示行，间隔之下）：跳到某个文件时停在这里，顶边不留间隔。
    pub(crate) fn combined_heads(&self) -> Vec<f64> {
        let starts = self.combined_starts();
        let count = starts.len().saturating_sub(1);
        starts[..count]
            .iter()
            .enumerate()
            .map(|(i, start)| start + f64::from(self.combined_gap(i) / self.fonts.line_height))
            .collect()
    }

    /// 正换进标签的段的编号（见 [`Section::id`]）；没有时为 `None`。
    pub(crate) fn combined_inside_id(&self) -> Option<u32> {
        let tab = self.combined_tab()?;
        Some(tab.sections.get(tab.inside?)?.id)
    }

    /// 编号为 `id` 的段在第几段。
    pub(crate) fn combined_section_index(&self, id: u32) -> Option<usize> {
        self.combined_tab()?
            .sections
            .iter()
            .position(|s| s.id == id)
    }

    /// 标签的总长（显示行），滚动的范围按它算。
    pub(crate) fn combined_rows(&self) -> usize {
        self.combined_starts().last().copied().unwrap_or(0.0).ceil() as usize
    }

    /// 当前的滚动位置（显示行）。
    pub(crate) fn combined_scroll(&self) -> f64 {
        let index = self.combined_index();
        index.map_or(0.0, |i| self.editor.documents[i].scroll_line.max(0.0))
    }

    /// 视口顶边落在第几段、离这一段开头多远：重新排版后据此把这个位置放回原处。
    fn combined_anchor(&self) -> Option<(usize, f64)> {
        let scroll = self.combined_scroll();
        let starts = self.combined_starts();
        let i = starts.partition_point(|&s| s <= scroll).checked_sub(1)?;
        (i + 1 < starts.len()).then(|| (i, scroll - starts[i]))
    }

    /// 视口顶边所在那一段（重新排版之前）的段头那一行回到视口顶边。
    fn combined_restore_head(&mut self, anchor: Option<(usize, f64)>) {
        if let Some((i, _)) = anchor {
            let gap = f64::from(self.combined_gap(i) / self.fonts.line_height);
            self.combined_restore((i, gap));
        }
    }

    /// 让第 `i` 段的开头之后 `offset` 行处回到视口顶边（见 [`Self::combined_anchor`]）。
    fn combined_restore(&mut self, (i, offset): (usize, f64)) {
        let starts = self.combined_starts();
        let Some(&start) = starts.get(i) else {
            return;
        };
        let end = starts.get(i + 1).copied().unwrap_or(start);
        let before = self.combined_scroll();
        self.set_combined_scroll(start + offset.min(end - start));
        // 平滑滚动的起点跟着移动：屏幕上正在滚过的内容不因上面的段变高、变矮而跳开。
        let delta = self.combined_scroll() - before;
        if let Some(doc) = self.combined_tab().map(|t| t.doc)
            && delta != 0.0
        {
            self.shift_scroll_glide(doc, delta);
        }
    }

    /// 把滚动位置设为 `row`，限制在这个标签可滚动的范围内（它不是当前标签时也按它自己算）。
    pub(crate) fn set_combined_scroll(&mut self, row: f64) {
        let Some(index) = self.combined_index() else {
            return;
        };
        let (rows, view) = (self.combined_rows(), self.combined_parts().body.h);
        let max = crate::layout::editor_max_scroll(rows, view, self.fonts.line_height);
        let row = row.clamp(0.0, max.max(0.0));
        set_scroll_line(&mut self.editor.documents[index], row);
        self.request_redraw();
    }

    /// 打开「未提交的更改」（命令面板、提交视图），`reveal` 是要停在的文件和比较的内容。
    ///
    /// 已经打开时切换过去；否则用提交视图的预览标签（没有时新开一个），与单个文件的差异共用
    /// 一个标签。
    pub(in crate::app) fn open_combined(&mut self, reveal: Option<(PathBuf, DiffKind)>) {
        if self.git.root.is_none() {
            self.flash(t!("git-not-a-repository"));
            return;
        }
        match self.combined_index() {
            Some(index) if self.combined_commit().is_none() => self.activate_tab(index),
            // 正在显示一个提交：换回未提交的更改。
            Some(index) => {
                self.activate_tab(index);
                self.start_combined_in(index);
            }
            None => {
                let preview = (self.git.commit.preview)
                    .and_then(|id| self.editor.documents.iter().position(|d| d.id == id));
                let index = match preview {
                    Some(index) => {
                        self.activate_tab(index);
                        index
                    }
                    None => self.editor.show_output(t!("git-combined-title"), ""),
                };
                self.start_combined_in(index);
            }
        }
        if let Some(tab) = self.git.combined.as_mut() {
            tab.resume =
                reveal.is_none() && tab.sections.is_empty() && !tab.review.anchor.is_empty();
        }
        self.refresh_combined();
        self.resume_review_position();
        if let Some((path, kind)) = reveal {
            self.combined_reveal_file(&path, kind);
        }
        self.sync_combined_title();
        self.relayout();
        self.request_redraw();
    }

    /// 让第 `index` 个文档成为「未提交的更改」：原来是差异时差异不要了，标签留着。
    fn start_combined_in(&mut self, index: usize) {
        let review = self.saved_review();
        let doc = &mut self.editor.documents[index];
        let id = doc.id;
        doc.set_diff(None);
        self.git.diff_tabs.remove(&id);
        // 各段的编号从头开始：此前按编号记下的逐行追溯不再适用。
        self.git.blame.forget(id);
        self.git.commit.preview = Some(id);
        self.git.combined = Some(CombinedTab {
            review_id: next_review_id(),
            doc: id,
            sections: Vec::new(),
            oid: None,
            source: Source::Changes,
            results: channel(),
            pumping: false,
            focus: None,
            next_id: 0,
            inside: None,
            current: None,
            pressed: None,
            hovered: None,
            section_hits: Vec::new(),
            generation: 0,
            scope: find::FindScope::default(),
            review,
            branch: None,
            resume: false,
            counts: Default::default(),
            find: None,
            found: None,
            fold: None,
        });
    }

    /// 标签标明整组更改，避免与当前文件的独立差异混淆。
    fn sync_combined_title(&mut self) {
        let Some(index) = self.combined_index() else {
            return;
        };
        let title = self.commit_title().unwrap_or_else(|| {
            let count = self.combined_tab().map_or(0, CombinedTab::file_count);
            t!("git-combined-group-title", count = count)
        });
        let doc = &mut self.editor.documents[index];
        if doc.title.as_deref() != Some(title.as_str()) {
            doc.title = Some(title);
        }
    }

    /// 切换「合并差异视图」（`git.combinedDiff`）：差异标题栏上的按钮和命令面板，与设置中的
    /// 是同一项；正在看的视图随之切换（见 [`Self::apply_combined_view`]）。
    pub(in crate::app) fn toggle_combined_diff(&mut self) {
        self.settings_toggle(crate::layout::Setting::GitCombinedDiff);
    }

    /// 提交视图列出的各个文件：（路径和旧路径，比较的内容，状态），顺序同列表，收起的组和目录也算。
    fn combined_entries(&self) -> Vec<(Entry, DiffKind, Change)> {
        let Some(status) = self.git.status.as_ref() else {
            return Vec::new();
        };
        let rows = self.commit_rows();
        rows.files()
            .filter_map(|(group, index)| {
                let entry = status.entries.get(index)?;
                let kind = group_kind(entry, group);
                Some((entry.clone(), kind, group_change(entry, group)))
            })
            .collect()
    }

    /// 收到明确的文件事件时，未在编辑器中打开的工作区文件不能仅凭元数据复用旧比较。
    pub(in crate::app) fn invalidate_combined_paths(
        &mut self,
        paths: &std::collections::HashSet<&Path>,
    ) {
        if paths.is_empty() {
            return;
        }
        let Some(tab) = self
            .git
            .combined
            .as_mut()
            .filter(|t| t.source == Source::Changes)
        else {
            return;
        };
        for section in &mut tab.sections {
            if section.kind == DiffKind::Whole
                && section.revision.is_none()
                && paths.contains(section.path.as_path())
            {
                section.stale = true;
            }
        }
    }

    /// 按现在的 Git 状态重新列出各段：新增的文件加进来，没有了的去掉，留下的保留折叠和已有的
    /// 内容，需要时在后台重新比较。视口顶边的内容不动。
    ///
    /// 标签已经关掉时丢掉它的状态。
    pub(in crate::app) fn refresh_combined(&mut self) {
        if self.git.combined.is_some() && self.combined_index().is_none() {
            self.git.combined = None;
        }
        // 显示提交时内容不随工作区变化。
        if self
            .combined_tab()
            .is_none_or(|t| t.source != Source::Changes)
        {
            return;
        }
        let anchor = self.combined_anchor();
        let entries = self.combined_entries();
        let oid = self.git.status.as_ref().and_then(|s| s.oid.clone());
        let revisions: Vec<Option<u64>> = (entries.iter())
            .map(|(entry, _, _)| self.editor_revision(&entry.path))
            .collect();
        // 未在编辑器中打开的文件按磁盘版本判断是否重新比较。
        let stamps: Vec<Option<FileStamp>> = (entries.iter().zip(&revisions))
            .map(|((entry, kind, _), revision)| {
                (*kind == DiffKind::Whole && revision.is_none())
                    .then(|| file_stamp(&entry.path))
                    .flatten()
            })
            .collect();
        let switched = self.combined_tab().is_some_and(|t| {
            self.git
                .root
                .as_ref()
                .is_some_and(|root| *root != t.review.root)
        });
        let restored = switched.then(|| self.saved_review());
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        tab.counts.take();
        if let Some(review) = restored {
            tab.review_id = next_review_id();
            tab.review = review;
            tab.resume = false;
        }
        let moved = tab.oid != oid;
        tab.oid = oid;
        // 按下标记的状态先换成编号：段增减、换了顺序以后仍然指向原来的文件。
        let id_of = |at: Option<usize>| Some(tab.sections.get(at?)?.id);
        let (current, pressed, hovered) =
            (id_of(tab.current), id_of(tab.pressed), id_of(tab.hovered));
        let anchor = anchor.map(|(i, offset)| (i, id_of(Some(i)), offset));
        let section_hits: Vec<(u32, Vec<(Rect, DiffTarget)>)> = (tab.section_hits.drain(..))
            .filter_map(|(at, hits)| Some((tab.sections.get(at)?.id, hits)))
            .collect();
        let before: Vec<u32> = tab.sections.iter().map(|s| s.id).collect();
        let mut old = std::mem::take(&mut tab.sections);
        let entries = entries.into_iter().zip(revisions).zip(stamps);
        for (((entry, kind, change), revision), stamp) in entries {
            let from = kind.renamed_from(&entry);
            let path = entry.path;
            let found = old
                .iter()
                .position(|s| s.path == path && s.kind == kind && s.from == from);
            let section = match found.map(|i| old.swap_remove(i)) {
                // 提交号和状态都没变，比较的是编辑器里的同一个版本、或者磁盘上没改过的文件：
                // 内容不会变，不必重新比较。有一侧是暂存区的总是重新比较：暂存区可能在别处改变，
                // 同差异标签。
                Some(mut section) => {
                    let unchanged = match revision {
                        Some(_) => section.revision == revision,
                        None => {
                            section.revision.is_none() && stamp.is_some() && section.stamp == stamp
                        }
                    };
                    let retry_media = matches!(
                        &section.body,
                        Body::Ready(view) if view.media.as_ref().is_some_and(|m| {
                            let is_svg = m.kind == inlay_editor::diff_view::MediaDiffKind::Svg;
                            m.sides.iter().any(|s| match s {
                                inlay_editor::diff_view::MediaSideState::LfsPointer { .. } => true,
                                inlay_editor::diff_view::MediaSideState::Failed { .. } => !is_svg,
                                _ => false,
                            })
                        })
                    );
                    let same = !moved
                        && section.kind == DiffKind::Whole
                        && section.change == change
                        && unchanged
                        && !retry_media;
                    section.stale |= !same;
                    section.change = change;
                    section
                }
                None => Section {
                    object: String::new(),
                    id: {
                        tab.next_id += 1;
                        tab.next_id
                    },
                    path,
                    from,
                    kind,
                    change,
                    body: Body::Waiting,
                    version: None,
                    folded: false,
                    stale: true,
                    running: false,
                    revision: None,
                    stamp: None,
                },
            };
            tab.sections.push(section);
        }
        let index_of = |id: Option<u32>| tab.sections.iter().position(|s| Some(s.id) == id);
        (tab.current, tab.pressed, tab.hovered) =
            (index_of(current), index_of(pressed), index_of(hovered));
        tab.section_hits = (section_hits.into_iter())
            .filter_map(|(id, hits)| Some((index_of(Some(id))?, hits)))
            .collect();
        // 段增减、换了顺序时查找重新开始；内容变了的段比较完时另算（见 `poll_combined`）。
        if tab.sections.iter().map(|s| s.id).ne(before) {
            tab.generation += 1;
        }
        if let Some((i, id, offset)) = anchor {
            // 视口顶边所在的那一段按编号找回来（前面增减了段也不错位）；它没了时停在原来位置上
            // 现在的那一段。
            let count = self.combined_tab().map_or(0, |t| t.sections.len());
            let i = id
                .and_then(|id| self.combined_section_index(id))
                .unwrap_or_else(|| i.min(count.saturating_sub(1)));
            self.combined_restore((i, offset));
        }
        self.pump_combined();
        self.resume_review_position();
        self.request_redraw();
    }

    /// 编辑器中打开着的 `path` 的版本号；没有打开时为 `None`。
    fn editor_revision(&self, path: &Path) -> Option<u64> {
        let canonical = self.editor.document_path(path);
        (self.editor.documents.iter())
            .find(|d| d.path.as_deref() == Some(canonical.as_path()) && d.holds_file_text())
            .map(|d| d.revision)
    }

    /// 绘制之前同步各段、断行和文件总数。各段高度变了时视口顶边的内容不动。
    ///
    /// 在算各段的位置、绘制之前做完：绘制中途改变高度，已经排好的段头和正文会错开。
    pub(crate) fn prepare_combined(&mut self) {
        if !self.combined_active() {
            return;
        }
        let anchor = self.combined_anchor();
        let before = self.combined_starts();
        // 用同一条比较路径刷新正文、搜索快照和审阅摘要。换入绘制时右侧路径已隐藏，
        // 不能依赖独立差异的编辑回调发现缓冲区的变化。
        let changed = self.combined_out_of_sync();
        if !changed.is_empty()
            && let Some(tab) = self.git.combined.as_mut()
        {
            for i in changed {
                tab.sections[i].stale = true;
            }
            self.pump_combined();
        }
        self.sync_combined_wrap();
        // 折叠的过渡中标签逐帧变短：滚到底时跟着往回收，不在结束时跳一下。
        if self.combined_tab().is_some_and(CombinedTab::folding) {
            self.clamp_scroll();
        }
        if self.combined_starts() != before
            && let Some(anchor) = anchor
        {
            self.combined_restore(anchor);
        }
        self.sync_combined_title();
    }

    /// 右侧跟着的编辑器文档有了新版本、需要重新比较的段（见 `App::sync_diff_source`）：每帧
    /// 只换进这些段，不逐段换进换出。
    fn combined_out_of_sync(&self) -> Vec<usize> {
        let Some(tab) = self.combined_tab() else {
            return Vec::new();
        };
        let revision = |path: &Path| {
            (self.editor.documents.iter())
                .find(|d| d.path.as_deref() == Some(path))
                .map(|d| d.revision)
        };
        (tab.sections.iter().enumerate())
            .filter_map(|(i, section)| {
                let Body::Ready(view) = &section.body else {
                    return None;
                };
                if section.running || section.stale || view.media.is_some() {
                    return None;
                }
                let now = revision(view.new.path.as_deref()?)?;
                (view.source != Some(now)).then_some(i)
            })
            .collect()
    }

    /// 后台重新比较完的差异（大文件在编辑器中改了以后，见 `App::poll_rediffs`）属于「未提交的
    /// 更改」标签 `doc` 中哪一段：右侧是 `path`、左侧是 `old` 的那一段。
    pub(in crate::app) fn combined_view_mut(
        &mut self,
        doc: DocumentId,
        path: &Path,
        old: &Rope,
    ) -> Option<&mut DiffView> {
        let tab = self.git.combined.as_mut().filter(|t| t.doc == doc)?;
        tab.sections.iter_mut().find_map(|s| match &mut s.body {
            Body::Ready(view)
                if view.new.path.as_deref() == Some(path) && view.old.text == *old =>
            {
                Some(&mut **view)
            }
            _ => None,
        })
    }

    /// 绘制前按屏幕上的位置重新找鼠标下的那一段：滚动时鼠标没动，下面的段也会换。
    pub(crate) fn note_combined_hover(&mut self) {
        let (x, y) = self.pointer.mouse;
        let under = self.combined_pointer_section(x, y);
        if let Some(tab) = self.git.combined.as_mut() {
            tab.hovered = under;
        }
    }

    /// 需要比较的段交给后台，同时最多 [`RUNNING`] 段；先比较看得见的，再按顺序比较其余的。
    ///
    /// 没有窗口时（测试）后台的工作当场做完，收结果时又会回到这里：只由最外层的一次往下交。
    fn pump_combined(&mut self) {
        match self.git.combined.as_mut() {
            Some(tab) if !tab.pumping => tab.pumping = true,
            _ => return,
        }
        while let Some(i) = self.next_stale_section() {
            self.compare_section(i);
        }
        if let Some(tab) = self.git.combined.as_mut() {
            tab.pumping = false;
        }
    }

    /// 下一段要比较的：看得见的在前；已经有 [`RUNNING`] 段在比较时为 `None`。
    fn next_stale_section(&self) -> Option<usize> {
        let tab = self.combined_tab()?;
        // 仓库关闭或切换期间没有工作树可供比较，不能反复调度同一个无法开始的任务。
        if tab.source == Source::Changes && self.git.root.is_none() {
            return None;
        }
        // 提交的段按批比较，限制同时比较的批数；未提交的更改逐段比较。
        let running = tab.sections.iter().filter(|s| s.running).count();
        if self.commit_batches_full()
            || tab.source.commit().is_none_or(|c| c.external) && running >= RUNNING
        {
            return None;
        }
        let scroll = self.combined_scroll();
        let visible = f64::from(self.combined_parts().body.h / self.fonts.line_height);
        let starts = self.combined_starts();
        let shown = |i: &usize| starts[*i + 1] > scroll && starts[*i] < scroll + visible;
        let waiting = |i: &usize| tab.sections[*i].stale && !tab.sections[*i].running;
        let all = 0..tab.sections.len();
        (all.clone().filter(shown).find(waiting)).or_else(|| all.clone().find(waiting))
    }

    /// 在后台比较第 `i` 段；结果由 [`Self::poll_combined`] 收下。
    fn compare_section(&mut self, i: usize) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let (root, external) = match tab.source.commit() {
            Some(c) if c.external => (c.root.clone(), true),
            Some(_) => return self.compare_commit_batch(i),
            None => {
                let Some(root) = self.git.root.clone() else {
                    return;
                };
                (root, false)
            }
        };
        let Some(section) = tab.sections.get(i) else {
            return;
        };
        let (path, kind) = (section.path.clone(), section.kind);
        let from = section.from.clone();
        let sender = tab.results.0.clone();
        let snapshot = if external {
            Ok(None)
        } else {
            self.editor_snapshot(&path)
        };
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let section = &mut tab.sections[i];
        section.stale = false;
        // 编辑器中打开的是大文件：不比较，与单独打开它的差异相同。
        let Ok(snapshot) = snapshot else {
            let name = inlay_editor::display_name(&path).into_owned();
            section.body = Body::Skipped(t!("git-diff-too-large", name = name));
            section.version = None;
            tab.counts.take();
            tab.generation += 1;
            section.revision = None;
            section.stamp = None;
            return;
        };
        section.running = true;
        let reuse = match &section.body {
            Body::Ready(old) => old
                .media
                .as_ref()
                .map(crate::app::diff::media::prepare::ReuseMedia::from_media),
            _ => None,
        };
        let revision = snapshot.as_ref().map(|s| s.revision);
        let oid = tab.oid.clone();
        let links = self.editor.folder_links();
        self.spawn_git(UserEvent::GitCombined, move |tool| {
            // 先取磁盘版本再读，读取期间发生的变化留给下次刷新核对。
            let stamp = (!external && kind == DiffKind::Whole && revision.is_none())
                .then(|| file_stamp(&path))
                .flatten();
            let mut view = match &tool {
                Ok(_) if external && exists_without_links(&root, &path).is_none() => {
                    Err(t!("git-review-symlink").to_owned())
                }
                Ok(git) => prepare(
                    git,
                    &root,
                    &path,
                    from.as_deref(),
                    snapshot,
                    oid.as_deref(),
                    kind,
                    &links,
                    reuse.as_ref(),
                ),
                Err(e) => Err(unusable(e)),
            };
            if external && let Ok(view) = &mut view {
                view.new.path = None;
                view.repo_path = None;
            }
            let _ = sender.send(Arrival::Compared(Compared {
                root,
                path,
                kind,
                revision,
                stamp,
                version: view.as_ref().ok().and_then(review::version),
                view,
            }));
        });
    }

    /// 收下后台比较完的段：换上新的内容（已经展开的未改动内容保持展开），视口顶边的内容不动；
    /// 再交下一批给后台。
    pub(in crate::app) fn poll_combined(&mut self) {
        let (mut done, mut other) = (Vec::new(), Vec::new());
        if let Some(tab) = self.combined_tab() {
            while let Ok(arrival) = tab.results.1.try_recv() {
                match arrival {
                    Arrival::Compared(compared) => done.push(compared),
                    arrival => other.push(arrival),
                }
            }
        }
        self.commit_arrived(other);
        if done.is_empty() {
            return;
        }
        let anchor = self.combined_anchor();
        // 显示提交时按提交所在的仓库核对，其余按当前仓库。
        let root = match self.combined_commit() {
            Some(commit) => Some(commit.root.clone()),
            None => self.git.root.clone(),
        };
        for compared in done {
            if root.as_deref() != Some(compared.root.as_path()) {
                continue;
            }
            let Some(tab) = self.git.combined.as_mut() else {
                return;
            };
            let found = (tab.sections.iter_mut())
                .find(|s| s.path == compared.path && s.kind == compared.kind);
            let Some(section) = found else {
                continue;
            };
            if let Some(branch) = &mut tab.branch {
                branch.compared += 1;
            }
            section.running = false;
            section.version = compared.version;
            tab.counts.take();
            section.revision = compared.revision;
            section.stamp = compared.stamp;
            let kept = matches!((&section.body, &compared.view),
                (Body::Ready(old), Ok(view)) if !view.is_identical() && same_text(old, view));
            if !kept {
                tab.generation += 1;
            }
            section.body = match compared.view {
                Ok(view) if view.is_identical() => {
                    let msg = if view.media.is_some() {
                        t!("editor-diff-identical")
                    } else {
                        t!("git-combined-no-text-change")
                    };
                    Body::Skipped(msg.to_owned())
                }
                // 两侧的内容都没变：留着原来的差异，高亮、光标、展开的内容、追溯和查找都不用重来。
                Ok(view) if kept => {
                    let mut body = std::mem::replace(&mut section.body, Body::Waiting);
                    if let Body::Ready(old) = &mut body {
                        old.source = view.source;
                        old.old.title = view.old.title;
                        old.new.title = view.new.title;
                    }
                    body
                }
                Ok(mut view) => {
                    arrange(
                        &mut view,
                        self.editor.diff_unified,
                        self.editor.diff_collapse,
                    );
                    if let Body::Ready(old) = &section.body {
                        view.inherit(old);
                        view.set_unified(self.editor.diff_unified);
                    }
                    Body::Ready(Box::new(view))
                }
                Err(reason) => Body::Skipped(reason),
            };
        }
        if let Some(anchor) = anchor {
            self.combined_restore(anchor);
        }
        self.pump_combined();
        self.resume_review_position();
        if self
            .git
            .combined
            .as_mut()
            .is_some_and(CombinedTab::complete_branch_review)
        {
            self.remember_session();
        }
        self.request_redraw();
    }

    /// 折叠或展开第 `i` 段（点段头），带过渡。视口顶边在这一段里时停在它的段头上。
    pub(in crate::app) fn toggle_combined_section(&mut self, i: usize) {
        let spring = self.unit_spring(0.0, 1.0, SpringPreset::Layout);
        self.fold_combined_section(i, spring);
    }

    /// 同 [`Self::toggle_combined_section`]，过渡按 `spring` 计时；为 `None`（动态效果关闭、
    /// 没有窗口）或者这一段没有差异时直接到位。
    pub(in crate::app) fn fold_combined_section(&mut self, i: usize, spring: Option<Spring>) {
        self.finish_combined_fold(true);
        let head = self.combined_heads().get(i).copied();
        let scroll = self.combined_scroll();
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Some(section) = tab.sections.get_mut(i) else {
            return;
        };
        let folding = !section.folded;
        match spring.filter(|_| matches!(section.body, Body::Ready(_))) {
            // 过渡中这一段按展开算，正文的高度由过渡决定；折叠在过渡结束时写入。
            Some(spring) => {
                section.folded = false;
                tab.fold = Some(SectionFold {
                    id: section.id,
                    folding,
                    spring,
                });
            }
            None => section.folded = folding,
        }
        if let Some(head) = head.filter(|&h| scroll > h) {
            self.set_combined_scroll(head);
        }
        self.clamp_scroll();
        self.request_redraw();
    }

    /// 结束进行中的段折叠、展开过渡：`force` 为假时只在时钟走完后结束（每帧绘制之前），为真
    /// 时立即结束（改变折叠状态之前）。折叠的过渡此时写入折叠。
    pub(in crate::app) fn finish_combined_fold(&mut self, force: bool) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Some(fold) = tab.fold.take_if(|f| force || f.spring.done()) else {
            return;
        };
        if fold.folding
            && let Some(section) = tab.sections.iter_mut().find(|s| s.id == fold.id)
        {
            section.folded = true;
        }
        if self.combined_active() {
            self.clamp_scroll();
        }
        self.request_redraw();
    }

    /// 第 `i` 段的正文展开的比例：0 为折叠，1 为展开，过渡中在两者之间。段头的箭头据此转动。
    pub(crate) fn combined_section_open(&self, i: usize) -> f32 {
        let Some(tab) = self.combined_tab() else {
            return 1.0;
        };
        let Some(section) = tab.sections.get(i) else {
            return 1.0;
        };
        match &tab.fold {
            Some(fold) if fold.id == section.id => fold.open(),
            _ if section.folded => 0.0,
            _ => 1.0,
        }
    }

    /// 所有段是否都已折叠；有一段正在过渡时按它将变成的样子算。
    pub(crate) fn combined_files_folded(&self) -> bool {
        self.combined_tab().is_some_and(|tab| {
            tab.sections.iter().all(|section| {
                (tab.fold.as_ref())
                    .filter(|fold| fold.id == section.id)
                    .map_or(section.folded, |fold| fold.folding)
            })
        })
    }

    /// 全部折叠（`fold`）或全部展开；停在视口顶边所在那一段的段头上。
    pub(in crate::app) fn fold_all_combined(&mut self, fold: bool) {
        self.finish_combined_fold(true);
        let anchor = self.combined_anchor();
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        for section in &mut tab.sections {
            section.folded = fold;
        }
        self.combined_restore_head(anchor);
        self.clamp_scroll();
        self.request_redraw();
    }

    /// 按设置给各段断行（`editor.wordWrap`），宽度按各段的文字区算；断行变了时视口顶边的内容
    /// 不动。
    fn sync_combined_wrap(&mut self) {
        let wrap = self.config.word_wrap == Some(true);
        let tab_width = self.editor.active_tab_width();
        let (body, cell) = (self.combined_parts().body, self.metrics.cell);
        let anchor = self.combined_anchor();
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let mut changed = false;
        for section in &mut tab.sections {
            let Body::Ready(view) = &mut section.body else {
                continue;
            };
            let parts = diff_parts(body, view, cell, self.diff.split_share);
            let cols = parts.wrap_columns(cell);
            changed |= view.set_wrap(wrap.then_some((cols, tab_width)));
        }
        if changed && let Some(anchor) = anchor {
            self.combined_restore(anchor);
        }
    }

    /// 各段是否折叠未更改的行：工具栏上的开关据此换图标。没有比较完的段时按打开算。
    pub(crate) fn combined_collapses(&self) -> bool {
        let views = self.combined_tab().into_iter().flat_map(|t| &t.sections);
        let mut views = views.filter_map(|s| match &s.body {
            Body::Ready(view) => Some(view),
            _ => None,
        });
        views.next().is_none_or(|view| view.collapses())
    }

    /// 是否有比较完的段因文件过大而不自动换行（见 [`DiffView::set_wrap`]）。
    pub(in crate::app) fn combined_wrap_refused(&self) -> bool {
        let mut sections = self.combined_tab().into_iter().flat_map(|t| &t.sections);
        sections.any(|s| matches!(&s.body, Body::Ready(view) if !view.is_wrapping()))
    }

    /// 「折叠未更改的内容」变了（工具栏、差异标题栏上的开关和设置是同一项）：各段一起折叠或
    /// 展开，视口顶边所在的段停在原处。
    pub(in crate::app) fn apply_combined_collapse(&mut self, on: bool) {
        let anchor = self.combined_anchor();
        if let Some(tab) = self.git.combined.as_mut() {
            for section in &mut tab.sections {
                if let Body::Ready(view) = &mut section.body {
                    view.set_collapse(on, 0);
                }
            }
        }
        self.combined_restore_head(anchor);
        self.clamp_scroll();
        self.request_redraw();
    }

    /// 单栏、并排变了（`editor.diffInline`）：各段跟着换，视口顶边所在的段停在原处。
    pub(in crate::app) fn apply_combined_layout(&mut self, unified: bool) {
        let anchor = self.combined_anchor();
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        for section in &mut tab.sections {
            if let Body::Ready(view) = &mut section.body {
                view.set_unified(unified);
            }
        }
        self.combined_restore_head(anchor);
    }

    /// 「合并差异视图」开关变了（标题栏的按钮、设置、命令面板）：正在看的差异原地换一种
    /// 显示，标签不变。
    ///
    /// 打开时，正在看的是提交视图中文件的差异就换成「未提交的更改」，停在这个文件；关闭时，
    /// 正在看「未提交的更改」就换回视口顶边那个文件的差异，停在原来的位置。
    pub(in crate::app) fn apply_combined_view(&mut self) {
        let on = self.config.git_combined_diff == Some(true);
        let Some(index) = self.editor.active else {
            return;
        };
        let id = self.editor.documents[index].id;
        if on {
            let Some(tab) = self.git.diff_tabs.get(&id) else {
                return;
            };
            let (path, kind) = (tab.path.clone(), tab.kind);
            // 已经有「未提交的更改」标签（这是从它打开的单独的差异）：换到那个标签，这个留着。
            if self.combined_index().is_none() {
                self.start_combined_in(index);
            }
            self.open_combined(Some((path, kind)));
            return;
        }
        if !self.combined_active() || self.combined_commit().is_some() {
            return;
        }
        let Some((i, offset)) = self.combined_anchor() else {
            return;
        };
        let header = self.combined_header_rows(i);
        let Some(mut tab) = self.git.combined.take() else {
            return;
        };
        self.git.blame.forget(id);
        let section = tab.sections.swap_remove(i);
        let Body::Ready(mut view) = section.body else {
            // 这一段还没比较完：按单个文件的差异重新读。
            self.git.preview_seq += 1;
            let seq = self.git.preview_seq;
            self.fetch_diff(&section.path, Target::Preview(seq), section.kind);
            return;
        };
        view.aligned = false;
        // 切回独立差异标签时合并差异的 section 级后台提取会被清理，将进行中的 `Fetching` 复原为待触发态，
        // 避免界面永久停留在加载中。
        if let Some(media) = &mut view.media {
            for side in [LEFT, RIGHT] {
                if let inlay_editor::diff_view::MediaSideState::Fetching {
                    total,
                    remote,
                    source,
                    ..
                } = &media.sides[side]
                {
                    media.sides[side] = inlay_editor::diff_view::MediaSideState::NeedsFetch {
                        size: *total,
                        remote: *remote,
                        source: source.clone(),
                    };
                }
            }
        }
        let title = super::diffs::diff_title(&section.path, section.kind);
        let doc = &mut self.editor.documents[index];
        doc.set_diff(Some(view));
        doc.title = Some(title);
        set_scroll_line(doc, (offset - header).max(0.0));
        let tab = super::diffs::DiffTab::new(section.path, section.from, tab.oid, section.kind);
        self.git.diff_tabs.insert(id, tab);
        self.git.commit.preview = Some(id);
        self.clamp_scroll();
        self.relayout();
        self.request_redraw();
    }

    /// 各处更改：（开头的位置（显示行），第几段，段里第几处），按顺序；折叠的段不算。
    fn combined_hunks(&self) -> Vec<(f64, usize, usize)> {
        let Some(tab) = self.combined_tab() else {
            return Vec::new();
        };
        let starts = self.combined_starts();
        let mut out = Vec::new();
        for (i, section) in tab.sections.iter().enumerate() {
            if let (false, Body::Ready(view)) = (section.folded, &section.body)
                && !view.shows_visual_media()
            {
                let base = starts[i] + self.combined_header_rows(i);
                out.extend((0..view.hunks.len()).map(|h| (base + view.hunk_pos(h), i, h)));
            }
        }
        out
    }

    /// 最近一次跳到的更改开头的位置（显示行）；之后滚动过、或者还没跳过时为 `None`。
    pub(crate) fn combined_focus(&self) -> Option<f64> {
        let (pos, at) = self.combined_tab()?.focus?;
        (at == self.combined_scroll()).then_some(pos)
    }

    /// 跳到下一处（`forward`）或上一处更改，可以跨文件；跳到的更改离视口顶边 [`LEAD`] 行。
    ///
    /// 已经是最后一处、第一处时在状态栏说明。
    pub(in crate::app) fn step_combined_change(&mut self, forward: bool) {
        let at = self
            .combined_focus()
            .unwrap_or(self.combined_scroll() + LEAD);
        let hunks = self.combined_hunks();
        let target = if forward {
            hunks.into_iter().find(|h| h.0 > at + 0.5)
        } else {
            hunks.into_iter().rev().find(|h| h.0 < at - 0.5)
        };
        let Some((pos, i, hunk)) = target else {
            let none = if forward {
                t!("git-change-no-next")
            } else {
                t!("git-change-no-previous")
            };
            self.flash(none);
            return;
        };
        // 交给那一段跳：光标、当前标记和高亮与差异标签相同。
        if let Some(tab) = self.git.combined.as_mut() {
            tab.select_section(i);
        }
        self.with_combined_section(i, |app| app.go_to_hunk(hunk));
        let scroll = self.combined_scroll();
        if let Some(tab) = self.git.combined.as_mut() {
            tab.focus = Some((pos, scroll));
        }
    }

    /// 打开第 `i` 段的文件（段头上的「打开文件」）。
    pub(in crate::app) fn open_combined_file(&mut self, i: usize) {
        let Some(section) = self.combined_tab().and_then(|t| t.sections.get(i)) else {
            return;
        };
        let path = section.path.clone();
        if !self.may_be_file(&path) {
            self.flash(t!("git-commit-open-deleted"));
            return;
        }
        self.open_path(&path);
        self.focus = Focus::Editor;
    }

    /// 在单独的差异标签中打开第 `i` 段（段头上的按钮）：可以在那里编辑、按块暂存和逐行追溯。
    pub(in crate::app) fn open_combined_diff(&mut self, i: usize) {
        if let Some(source) = self.combined_commit() {
            if source.external {
                return;
            }
            return self.open_commit_section(i);
        }
        let Some(section) = self.combined_tab().and_then(|t| t.sections.get(i)) else {
            return;
        };
        let (path, kind) = (section.path.clone(), section.kind);
        self.fetch_diff(&path, Target::Open, kind);
    }
}

/// 排好一段的差异：按设置单栏（`unified`）或并排，并排时两侧按改动对齐（见
/// `DiffView::aligned`），按设置折叠（`collapse`）未更改的内容。其余与单独打开这个文件的差异
/// 共用排版；合并视图仅审阅和暂存，编辑需打开独立差异。
fn arrange(view: &mut DiffView, unified: bool, collapse: bool) {
    view.aligned = true;
    view.set_unified(unified);
    view.set_collapse(collapse, 0);
}

#[cfg(test)]
mod tests;
