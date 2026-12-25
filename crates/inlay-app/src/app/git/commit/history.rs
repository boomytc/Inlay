//! 提交视图中的提交历史：改动列表下面一组可以收起的行，列出当前分支与上游最近的提交和提交图。
//!
//! 尚未推送、尚未拉取的提交带有标记。悬停显示提交的详情卡片，点击在预览标签中依次显示该提交的
//! 全部更改，双击在日志中选中该提交，右键弹出提交菜单。拖动上沿分隔线可调整高度（双击恢复
//! 默认），内容超出可见高度时在组内滚动；更早的提交在日志中查看。提交在后台读取，`HEAD`、上游
//! 或引用变化后重新读取，提交视图不可见时推迟到下次显示。

use inlay_git::Commit;
use inlay_git::log::LogView;
use inlay_git::recent::{Recent, RecentScope, Side};

use std::collections::HashMap;

use super::*;
use crate::app::scroll::ScrollTarget;
use crate::app::{Hover, NoticeKind};

mod card;
pub(crate) use card::{CardState, CommitCard};

/// 提交历史一组展开时最多露出的行数（行），更多的行在组内滚动。
///
/// 取自调参：展开时连同标题约 225 逻辑像素，在 800 逻辑像素高的侧栏中不超过三分之一，
/// 改动列表仍占主要的高度。
pub(crate) const HISTORY_ROWS: usize = 8;

/// 提交历史一组给上方的改动列表至少留出的高度（逻辑像素）：四行。
///
/// 侧栏较矮（窗口矮、下方有 Git 面板、改动和储藏多）时提交历史先让出高度，组内露出的行变少；
/// 改动是提交视图的主要内容，取自调参：四行足够看出有哪些改动并滚动查看。
pub(crate) const HISTORY_LIST_KEEP: f32 = 4.0 * COMMIT_ROW;

/// 拖动调整提交历史高度时，各行区域至少保留的高度（逻辑像素）：三行，与大纲面板一致。
pub(crate) const HISTORY_MIN: f32 = 3.0 * COMMIT_ROW;

/// 提交历史一组中可点击的位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryTarget {
    /// 历史中当前提交行的「撤销」。
    Undo,
    /// 历史中当前提交行的「⋯」。
    LastCommit,
    Remote(crate::app::PickerPart),
    /// 标题：收起或展开。
    Title,
    /// 标题栏的分支范围筛选器（「自动」「全部分支」等）：展开分支筛选浮层。
    Scope,
    /// 标题栏的「定位 HEAD」：滚到当前 HEAD 所在的提交。
    LocateHead,
    /// 第几个提交（`Recent::commits` 的下标）：查看该提交的全部更改，双击在日志中选中该提交。
    Commit(usize),
    /// 最后一行「在日志中查看更早的提交」。
    More,
}

/// 提交历史一组展开时标题下面的一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryLine {
    /// 第几个提交（`Recent::commits` 的下标）。
    Commit(usize),
    /// 还有更早的提交：在日志中查看。
    More,
    /// 当前筛选条件下没有可显示的提交。
    Empty,
}

/// 读取提交历史的依据，任何一项变化时重新读取。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HistoryKey {
    /// 仓库的根目录。
    root: PathBuf,
    /// `HEAD` 指向的提交号。
    head: String,
    /// 当前分支的上游（`origin/main`）和它指向的提交号；没有上游时为 `None`。
    upstream: Option<(String, String)>,
    /// 读取的引用范围。
    scope: RecentScope,
    /// 引用的版本：分支、标签变化时加 1。
    refs: u64,
}

/// 借用自当前仓库状态的读取依据，与 [`HistoryKey`] 的各项对应；每帧比较时不复制。
#[derive(Debug, Clone, Copy)]
struct Basis<'a> {
    root: &'a Path,
    head: &'a str,
    upstream: Option<(&'a str, &'a str)>,
    scope: &'a RecentScope,
}

impl Basis<'_> {
    /// 是否与按引用版本 `refs` 记下的依据 `key` 相同。
    fn matches(&self, key: &HistoryKey, refs: u64) -> bool {
        let upstream = (key.upstream.as_ref()).map(|(name, oid)| (name.as_str(), oid.as_str()));
        key.root == self.root
            && key.head == self.head
            && upstream == self.upstream
            && &key.scope == self.scope
            && key.refs == refs
    }

    /// 返回引用版本为 `refs` 时的依据。
    fn key(&self, refs: u64) -> HistoryKey {
        HistoryKey {
            root: self.root.to_path_buf(),
            head: self.head.to_owned(),
            upstream: (self.upstream).map(|(name, oid)| (name.to_owned(), oid.to_owned())),
            scope: self.scope.clone(),
            refs,
        }
    }
}

/// 后台读取提交历史的结果。
pub(super) enum HistoryOutcome {
    /// 按 `HistoryKey` 读取到的提交，或失败的原因。
    Loaded(Box<HistoryKey>, Result<Recent, String>),
    /// 读取到的完整提交说明，复制到剪贴板。
    Message(Result<String, String>),
    /// 读取到的提交（提交号）的详情，用于悬停时的卡片。
    Card(String, Result<CommitCard, String>),
}

/// 提交历史一组的状态。
pub(crate) struct History {
    /// 读取到的提交；尚未读取、仓库还没有提交或读取失败时为 `None`，这时不显示这一组。
    pub(crate) recent: Option<Recent>,
    /// 已读取或正在读取的依据；与当前的依据不同时重新读取。
    asked: Option<HistoryKey>,
    /// 是否有一次读取在后台进行；同一时刻只进行一次，结束后按最新的依据补读。
    running: bool,
    /// 读取的引用范围，默认自动（当前分支与上游）。
    pub(crate) scope: RecentScope,
    /// 引用的版本：分支、标签变化时加 1，提交上的引用随之重新读取。
    refs: u64,
    /// 展开状态和高度的过渡，默认展开。
    pub(crate) drawer: Drawer,
    /// 当前的高度过渡是否来自手动折叠/展开（[`App::toggle_history`]）；
    /// 因日志压制隐藏、恢复或内容高度变化触发的 [`Drawer::track`] 不旋转标题箭头。
    toggling: bool,
    /// 用户拖动调整后的各行区域高度（逻辑像素，不含标题与上下留白）；`None` 表示使用默认高度。
    pub(crate) height: Option<f32>,
    /// 组内滚动的距离（逻辑像素）。
    pub(crate) scroll: f32,
    /// `recent` 的版本，每换一次加 1。
    version: u64,
    /// 绘制时记下的 `version`：之后 `recent` 换过，记下的下标就对不上了，点击不处理。
    drawn: u64,
    /// 各提交的详情卡片的读取状态，按提交号。
    cards: HashMap<String, CardState>,
    /// 详情卡片换到另一个提交时从原来的行滑过去：相对新位置的纵向偏移弹簧；不在滑动中时为 `None`。
    pub(crate) card_slide: Option<crate::app::animation::Spring>,
}

impl Default for History {
    fn default() -> Self {
        History {
            recent: None,
            asked: None,
            running: false,
            scope: RecentScope::Auto,
            refs: 0,
            drawer: Drawer::new(true),
            toggling: false,
            height: None,
            scroll: 0.0,
            version: 0,
            drawn: 0,
            cards: HashMap::new(),
            card_slide: None,
        }
    }
}

impl History {
    /// 换了仓库时的新状态：保留展开状态、高度和全局范围模式，具体分支筛选回退为 `fallback`，提交按
    /// 新仓库重新读取。
    /// 此前仓库仍在进行的读取结束时按依据不符丢弃（见 [`App::history_arrived`]）。
    pub(super) fn switched(&self, fallback: RecentScope) -> History {
        let scope = if self.scope.persist_key().is_some() {
            self.scope.clone()
        } else {
            fallback
        };
        History {
            scope,
            drawer: Drawer {
                motion: None,
                ..self.drawer
            },
            height: self.height,
            ..History::default()
        }
    }

    /// 绘制完这一组后调用：记下绘制时的版本。
    pub(crate) fn hits_drawn(&mut self) {
        self.drawn = self.version;
    }

    /// 绘制时记下的各提交的下标是否仍然有效。
    pub(in crate::app) fn hits_current(&self) -> bool {
        self.drawn == self.version
    }

    /// 分支或标签变化了：下次绘制时重新读取。
    pub(in crate::app) fn outdate(&mut self) {
        self.refs += 1;
    }

    /// 返回第 `i` 个提交和它的位置。
    pub(crate) fn commit(&self, i: usize) -> Option<(&Commit, Side)> {
        let recent = self.recent.as_ref()?;
        Some((recent.commits.get(i)?, *recent.sides.get(i)?))
    }
}

impl App {
    /// 返回提交历史一组展开时标题下面的各行：各个提交，还有更早的提交时最后是「在日志中查看更早
    /// 的提交」；非自动筛选范围下没有提交时显示空状态提示。
    pub(crate) fn history_lines(&self) -> Vec<HistoryLine> {
        let Some(recent) = self.git.commit.history.recent.as_ref() else {
            return Vec::new();
        };
        if recent.commits.is_empty() {
            return vec![HistoryLine::Empty];
        }
        let mut lines: Vec<HistoryLine> =
            (0..recent.commits.len()).map(HistoryLine::Commit).collect();
        if recent.more {
            lines.push(HistoryLine::More);
        }
        lines
    }

    /// 鼠标从提交历史的一个提交移到（或随列表滚动换到）另一个提交时，返回详情卡片是否直接换成
    /// 新提交的卡片：卡片已显示时不重新计时，从原来的行滑到新的行；否则返回 `false`。
    pub(crate) fn move_history_card(&mut self, from: Hover, to: Hover) -> bool {
        let commit = |hover| match hover {
            Hover::Commit(CommitTarget::History(HistoryTarget::Commit(i))) => Some(i),
            _ => None,
        };
        let (Some(from), Some(to)) = (commit(from), commit(to)) else {
            return false;
        };
        if !self.overlays.tooltip.shown {
            return false;
        }
        let offset = (from as f32 - to as f32) * COMMIT_ROW;
        let current = self
            .git
            .commit
            .history
            .card_slide
            .map_or(offset, |s| s.value() + offset);
        self.git.commit.history.card_slide = self.animate_ready().then(|| {
            crate::app::animation::Spring::new(
                current,
                0.0,
                0.0,
                crate::app::animation::SpringPreset::Snappy,
            )
        });
        true
    }

    /// 当前是否正在显示仓库的 Git 日志（而非单文件历史）。
    ///
    /// 面板模式下要求 Git 面板打开、窗口高度排得下（含打开动画首帧）且当前选中的标签为仓库日志；
    /// 编辑区模式下检查所有可见窗格的当前标签，任一窗格显示着仓库日志即返回 `true`。
    pub(crate) fn repo_log_visible(&self) -> bool {
        let is_repo_log = |doc: &inlay_editor::Document| {
            doc.panel_ref::<LogView>()
                .is_some_and(|view| view.query.path.is_none() && view.root == self.git.root)
        };
        if self.git.panel.docked {
            let panel = &self.git.panel;
            let visible = self.git_panel_shown()
                || (panel.open && !panel.docs.is_empty() && self.git_panel_fits());
            return visible && self.log_doc().is_some_and(is_repo_log);
        }
        if self.editor.active().is_some_and(is_repo_log) {
            return true;
        }
        self.editor
            .panes
            .others
            .iter()
            .filter_map(|pane| pane.active.and_then(|id| self.editor.document(id)))
            .any(is_repo_log)
    }

    /// 设置中是否关闭了提交视图中的提交历史。
    fn history_off(&self) -> bool {
        self.config.git_commit_history == Some(inlay_config::CommitHistory::Off)
    }

    /// 提交视图中的提交历史当前是否被仓库 Git 日志压制（自动模式下日志可见时动态隐藏）。
    pub(crate) fn history_suppressed(&self) -> bool {
        self.config.git_commit_history.unwrap_or_default() == inlay_config::CommitHistory::Auto
            && self.repo_log_visible()
    }

    /// 提交视图中的提交历史当前是否处于隐藏状态（设置关闭或被仓库 Git 日志压制）。
    pub(crate) fn history_hidden(&self) -> bool {
        self.history_off() || self.history_suppressed()
    }

    /// 提交历史关闭或被日志压制而隐藏时，收起附属浮层、悬停态、拖动状态并清理残留命中区。
    fn dismiss_history_overlays(&mut self) {
        use crate::app::{Drag, Scrollbar};

        if self.picker_filters_history() {
            self.close_picker();
        }
        let mut cursor_dirty = false;
        if self.history_dividing()
            || matches!(
                self.pointer.drag,
                Drag::Scrollbar {
                    bar: Scrollbar::CommitHistory,
                    ..
                }
            )
        {
            self.pointer.drag = Drag::None;
            cursor_dirty = true;
        }
        if matches!(
            self.pointer.hover,
            Hover::Commit(CommitTarget::History(_))
                | Hover::HistoryDivider
                | Hover::Scrollbar(Scrollbar::CommitHistory)
        ) {
            if self.pointer.hover == Hover::HistoryDivider {
                cursor_dirty = true;
            }
            self.set_hover(Hover::None);
        }
        self.hits
            .commit
            .retain(|(_, target)| !matches!(target, CommitTarget::History(_)));
        if cursor_dirty {
            self.update_cursor_icon();
        }
    }

    /// 关闭提交历史（`CommitHistory::Off`）时立刻清理缓存数据、终止高度过渡并收起附属浮层，
    /// 避免改动列表下方留下空白占位缓慢收缩。
    fn clear_disabled_history(&mut self) {
        let history = &mut self.git.commit.history;
        let had = history.recent.is_some() || (!history.running && history.asked.is_some());
        if !history.running {
            history.asked = None;
        }
        history.recent = None;
        history.cards.clear();
        history.card_slide = None;
        if had {
            history.version += 1;
        }
        history.drawer.settled = 0.0;
        history.drawer.motion = None;
        history.toggling = false;
        self.dismiss_history_overlays();
    }

    /// 当提交视图当前不可见时，直接同步提交历史的终点高度而不播过渡动画，避免之后切回提交视图时
    /// 闪出再滑走；若当前已关闭或被日志压制，一并清理状态并收起附属浮层与悬停状态。
    pub(in crate::app) fn sync_history_visibility(&mut self) {
        if self.history_off() {
            self.clear_disabled_history();
            return;
        }
        if self.history_suppressed() {
            self.dismiss_history_overlays();
        }
        if !self.commit_shown() {
            self.snap_history_visibility();
        }
    }

    /// 按当前可见性直接对齐提交历史高度（不播过渡动画），用于切入提交视图或侧栏隐藏期间的同步。
    pub(in crate::app) fn snap_history_visibility(&mut self) {
        if self.history_off() {
            self.clear_disabled_history();
            return;
        }
        if self.history_suppressed() {
            self.dismiss_history_overlays();
        }
        let settled = self.history_settled_height();
        let history = &mut self.git.commit.history;
        history.drawer.settled = settled;
        history.drawer.motion = None;
        history.toggling = false;
    }

    /// 每帧绘制提交视图之前调用：依据变化时在后台重新读取，终点高度变化时开始过渡，滚动位置
    /// 限制在范围内。
    pub(crate) fn track_history(&mut self) {
        if self.history_off() {
            self.clear_disabled_history();
            let scroll = self.git.commit.history.scroll;
            self.set_pane_scroll(ScrollTarget::CommitHistory, scroll);
            return;
        }
        self.load_history();
        if self.history_suppressed() {
            self.dismiss_history_overlays();
        } else {
            self.track_history_card();
        }
        let settled = self.history_settled_height();
        let animate = self.section_animate();
        let history = &mut self.git.commit.history;
        if (settled - history.drawer.settled).abs() >= 0.5 || history.drawer.motion.is_none() {
            history.toggling = false;
        }
        history.drawer.track(settled, animate);
        let scroll = self.git.commit.history.scroll;
        self.set_pane_scroll(ScrollTarget::CommitHistory, scroll);
    }

    /// 当前的读取依据；设置中关闭了提交历史、没有仓库、尚未读到状态或还没有提交时为 `None`。
    /// 每帧调用，只借用不复制。
    fn history_basis(&self) -> Option<Basis<'_>> {
        if self.history_off() {
            return None;
        }
        let root = self.git.root.as_deref()?;
        let head = self.git.status.as_ref()?.oid.as_deref()?;
        let branch = self.git.branches.iter().find(|b| b.current && !b.remote);
        let upstream = branch.and_then(|b| {
            let name = b.upstream.as_deref()?;
            let remote = (self.git.branches.iter()).find(|r| r.remote && r.name == name)?;
            Some((name, remote.oid.as_str()))
        });
        Some(Basis {
            root,
            head,
            upstream,
            scope: &self.git.commit.history.scope,
        })
    }

    /// 依据与已读取的不同时在后台重新读取；已有一次读取在进行时等它结束。
    fn load_history(&mut self) {
        let basis = self.history_basis();
        let history = &self.git.commit.history;
        let same = match (basis, history.asked.as_ref()) {
            (None, None) => true,
            (Some(basis), Some(key)) => basis.matches(key, history.refs),
            _ => false,
        };
        let key = basis.map(|basis| basis.key(history.refs));
        let history = &mut self.git.commit.history;
        if same || history.running {
            return;
        }
        let Some(key) = key else {
            history.asked = None;
            history.recent = None;
            history.version += 1;
            return;
        };
        history.asked = Some(key.clone());
        history.running = true;
        let sender = self.git.commit.results.sender();
        self.run_git_job(move |git, root| {
            let upstream = key.upstream.as_ref().map(|(name, _)| name.as_str());
            let recent = git.and_then(|git| git.recent(root, &key.scope, upstream));
            let _ = sender.send(Outcome::History(HistoryOutcome::Loaded(
                Box::new(key),
                recent,
            )));
        });
    }

    /// 后台读取历史的结果到达。
    pub(super) fn history_arrived(&mut self, outcome: HistoryOutcome) {
        match outcome {
            HistoryOutcome::Loaded(key, recent) => {
                let off = self.history_off();
                let history = &mut self.git.commit.history;
                // 不是正在进行的那次读取（换仓库前发出的）：丢弃，不影响此后发出的读取。读取
                // 失败（例如超时）时保留上一次的结果，直到依据再次变化。
                if history.asked.as_ref() != Some(&*key) {
                    return;
                }
                history.running = false;
                if off {
                    history.asked = None;
                    return;
                }
                match recent {
                    Ok(recent) => {
                        // 只留仍在列出的提交的详情卡片。
                        let listed = |oid: &String| recent.commits.iter().any(|c| &c.oid == oid);
                        history.cards.retain(|oid, _| listed(oid));
                        // 自动范围为空说明仓库尚无提交，隐藏这一组；处于其他筛选范围时仍保留
                        // 标题栏与空状态行，避免选了无提交的范围（如无远程分支时选「远程」）后
                        // 整个提交历史消失、无法切回。
                        let keep = !recent.commits.is_empty() || key.scope != RecentScope::Auto;
                        history.recent = keep.then_some(recent);
                        history.version += 1;
                    }
                    // 指定分支或标签已不存在时回退为持久化的范围模式，避免提交历史卡在失效筛选上；
                    // 仅在本次失败的请求正是当前生效的引用筛选时回退，不误伤并发切换的新筛选。
                    Err(_)
                        if matches!(key.scope, RecentScope::Ref { .. })
                            && history.scope == key.scope =>
                    {
                        history.scope =
                            RecentScope::from_persist_key(&self.state.commit_history_scope);
                        history.asked = None;
                    }
                    Err(_) => {}
                }
                // 读取期间依据可能又变过（如切换筛选范围或失效回退），立即按最新依据补读。
                self.load_history();
            }
            HistoryOutcome::Message(Ok(message)) => {
                self.flash(t!("git-log-copied-message"));
                self.set_clipboard(message, false);
            }
            HistoryOutcome::Message(Err(e)) => self.notify(NoticeKind::Error, e),
            HistoryOutcome::Card(oid, card) => self.history_card_arrived(oid, card),
        }
        self.request_redraw();
    }

    /// 返回提交历史一组的高度（逻辑像素），过渡中按时钟插值；没有提交时为 0。
    pub(in crate::app) fn history_section_height(&self) -> f32 {
        let history = &self.git.commit.history;
        history.drawer.height(self.history_settled_height())
    }

    /// 返回提交历史一组展开时露出的行数，不多于 [`HISTORY_ROWS`]。
    fn history_open_rows(&self) -> usize {
        self.history_line_count().min(HISTORY_ROWS)
    }

    /// 返回 [`App::history_lines`] 的行数，不排出各行。
    pub(in crate::app) fn history_line_count(&self) -> usize {
        let Some(recent) = self.git.commit.history.recent.as_ref() else {
            return 0;
        };
        if recent.commits.is_empty() {
            return 1;
        }
        recent.commits.len() + usize::from(recent.more)
    }

    /// 返回提交历史一组展开时，拖动允许的最小各行区域高度（逻辑像素）。
    ///
    /// 常规仓库（不少于 3 行）为 [`HISTORY_MIN`]（三行）；提交少于 3 行时取实际内容高度，避免
    /// 从默认紧凑高度轻微拖动时突然向上跳高。
    fn history_min_height(&self) -> f32 {
        HISTORY_MIN.min(self.history_line_count() as f32 * COMMIT_ROW)
    }

    /// 返回提交历史一组展开时标题下面各行区域的目标高度（逻辑像素）。
    ///
    /// 未手动调整时按实际行数（不多于 [`HISTORY_ROWS`]）计算；拖动调整后采用用户设定的高度。
    fn history_open_height(&self) -> f32 {
        let min = self.history_min_height();
        self.git.commit.history.height.map_or_else(
            || self.history_open_rows() as f32 * COMMIT_ROW,
            |h| h.max(min),
        )
    }

    /// 返回提交历史一组不在过渡中时的高度（逻辑像素）。
    fn history_settled_height(&self) -> f32 {
        if self.history_hidden() || self.git.commit.history.recent.is_none() {
            return 0.0;
        }
        if self.git.commit.history.drawer.open {
            DRAWER_CLOSED + self.history_open_height()
        } else {
            DRAWER_CLOSED
        }
    }

    /// 返回提交历史一组标题上箭头的角度比例，见 [`Drawer::chevron`]。
    ///
    /// 仅在手动折叠/展开过渡中旋转箭头；因日志压制隐藏、恢复或中途反向时保持当前 `drawer.open`
    /// 朝向，避免错误旋转或单帧瞬跳。
    pub(crate) fn history_chevron(&self) -> f32 {
        let history = &self.git.commit.history;
        if !history.toggling || history.drawer.motion.is_none() || self.history_hidden() {
            return f32::from(u8::from(history.drawer.open));
        }
        let span = self.history_open_height();
        history.drawer.chevron(self.history_settled_height(), span)
    }

    /// 返回组内最大的滚动距离（逻辑像素）：各行的总高度减去露出的高度，露出的行数受
    /// 用户设定的高度（未调整时为 [`HISTORY_ROWS`]）和侧栏的高度限制。
    ///
    /// 收起和过渡中按展开时露出的高度算：收起的过渡中各行不跳回顶部，再展开时停在原来的位置。
    pub(crate) fn history_max_scroll(&self) -> f32 {
        let lines = self.history_line_count();
        let mut shown = self.history_open_height();
        let history = &self.git.commit.history;
        if history.drawer.open && history.drawer.motion.is_none() {
            shown = shown.min(self.history_rows_area().map_or(shown, |rows| rows.h));
        }
        (lines as f32 * COMMIT_ROW - shown).max(0.0)
    }

    /// 返回提交历史一组中各行所在的范围（标题下面、下沿留白上面）；这一组不显示时为 `None`。
    pub(crate) fn history_rows_area(&self) -> Option<Rect> {
        let area = self.commit_parts().history?;
        let top = area.y + DRAWER_TOP + COMMIT_ROW;
        let h = (area.bottom() - STASH_GAP - top).max(0.0);
        Some(Rect::new(area.x, top, area.w, h))
    }

    /// 拖动调整提交历史高度的一条：上沿分隔线上下各 3 逻辑像素；未显示、收起或内容区放不下时为空。
    pub(crate) fn history_divider(&self) -> Rect {
        if self.git.commit.changes_closed
            || !self.commit_shown()
            || self.history_hidden()
            || !self.git.commit.history.drawer.open
        {
            return Rect::default();
        }
        let Some(area) = self.commit_parts().history else {
            return Rect::default();
        };
        if area.w <= 0.0 || area.h <= DRAWER_CLOSED {
            return Rect::default();
        }
        Rect::new(area.x, area.y - 3.0, area.w, 6.0)
    }

    /// 开始拖动 [`Self::history_divider`]：返回鼠标的纵坐标和各行区域现在的高度。
    pub(in crate::app) fn history_drag_start(&self, y: f32) -> (f32, f32) {
        (y, self.history_rows_area().map_or(0.0, |rows| rows.h))
    }

    /// 是否正在拖动提交历史上沿的分隔线。
    pub(crate) fn history_dividing(&self) -> bool {
        matches!(self.pointer.drag, crate::app::Drag::HistoryDivider { .. })
    }

    /// 拖动 [`Self::history_divider`]：按下时鼠标的纵坐标为 `start`、各行区域高度为 `size`，鼠标移到
    /// 纵坐标 `y`。向上拖动使提交历史变高。
    pub(in crate::app) fn drag_history_divider(&mut self, start: f32, size: f32, y: f32) {
        let min = self.history_min_height();
        let wanted = (size - (y - start)).max(min);
        self.git.commit.history.height = Some(wanted);
        self.git.commit.history.drawer.motion = None;
        self.git.commit.history.toggling = false;
        if let Some(rows) = self.history_rows_area() {
            self.git.commit.history.height = Some(rows.h.max(min));
        }
        self.git.commit.history.drawer.settled = self.history_settled_height();
        self.git.commit.history.scroll = self
            .git
            .commit
            .history
            .scroll
            .min(self.history_max_scroll());
        self.git.commit.scroll = self.git.commit.scroll.min(self.commit_max_scroll());
        self.request_redraw();
    }

    /// 双击分隔线恢复默认高度（最多显示 [`HISTORY_ROWS`] 行）。
    pub(in crate::app) fn reset_history_height(&mut self) {
        if self.git.commit.history.height.is_none() {
            return;
        }
        self.git.commit.history.height = None;
        self.remember_history_height();
        self.git.commit.history.scroll = self
            .git
            .commit
            .history
            .scroll
            .min(self.history_max_scroll());
        self.git.commit.scroll = self.git.commit.scroll.min(self.commit_max_scroll());
        self.refresh_pointer_hover();
        self.update_cursor_icon();
        self.request_redraw();
    }

    /// 用状态文件里记下的提交历史高度（启动、新开窗口时）。
    pub(crate) fn restore_commit_history_height(&mut self) {
        if let Some(height) = self.state.commit_history_height
            && height.is_finite()
        {
            self.git.commit.history.height = Some(height.max(COMMIT_ROW));
        }
    }

    /// 用状态文件里记下的提交历史引用范围（启动、新开窗口时）。
    pub(crate) fn restore_commit_history_scope(&mut self) {
        self.git.commit.history.scope =
            RecentScope::from_persist_key(&self.state.commit_history_scope);
    }

    /// 切换提交历史的引用范围，并在属于全局模式时持久化到状态文件；提交历史收起时先展开。
    pub(in crate::app) fn set_history_scope(&mut self, scope: RecentScope) {
        if self.git.commit.history.scope == scope {
            return;
        }
        if let Some(key) = scope.persist_key()
            && self.state.commit_history_scope != key
        {
            let value = key.to_owned();
            self.update_state(move |state| state.commit_history_scope = value);
        }
        self.git.commit.history.scope = scope;
        self.git.commit.history.scroll = 0.0;
        if !self.git.commit.history.drawer.open {
            self.toggle_history();
        }
        self.load_history();
        self.request_redraw();
    }

    /// 返回当前提交历史列表中 `HEAD` 所在提交的下标；当前筛选未包含 `HEAD` 时为 `None`。
    pub(crate) fn history_head_index(&self) -> Option<usize> {
        let recent = self.git.commit.history.recent.as_ref()?;
        recent.commits.iter().position(|commit| {
            commit
                .refs
                .iter()
                .any(|r| matches!(r, inlay_git::Ref::Head(_) | inlay_git::Ref::Detached))
        })
    }

    /// 定位到当前 `HEAD` 所在的提交行；提交历史收起时先展开。
    fn locate_history_head(&mut self) {
        let Some(index) = self.history_head_index() else {
            return;
        };
        if !self.git.commit.history.drawer.open {
            self.toggle_history();
        }
        let target = (index as f32 * COMMIT_ROW).min(self.history_max_scroll());
        self.git.commit.history.scroll = target;
        self.set_pane_scroll(ScrollTarget::CommitHistory, target);
    }

    /// 把提交历史一组的高度记进状态文件：以后打开的窗口、下次启动都用这个高度。
    pub(in crate::app) fn remember_history_height(&mut self) {
        let height = self.git.commit.history.height.map(f32::round);
        if self.state.commit_history_height != height {
            self.update_state(move |state| state.commit_history_height = height);
        }
    }

    /// 收起或展开提交历史一组。
    fn toggle_history(&mut self) {
        let from = self.history_section_height();
        let animate = self.animate_ready();
        let settled = {
            self.git.commit.history.drawer.open = !self.git.commit.history.drawer.open;
            let settled = self.history_settled_height();
            self.git.commit.history.drawer.open = !self.git.commit.history.drawer.open;
            settled
        };
        self.git
            .commit
            .history
            .drawer
            .toggle(from, settled, animate);
        self.git.commit.history.toggling = self.git.commit.history.drawer.motion.is_some();
        if !self.git.commit.history.drawer.open && self.picker_filters_history() {
            self.close_picker();
        }
        self.git.commit.scroll = self.git.commit.scroll.min(self.commit_max_scroll());
    }

    /// 处理提交历史一组中的点击。
    pub(super) fn press_history(&mut self, target: HistoryTarget) {
        if self.history_hidden() {
            return;
        }
        match target {
            HistoryTarget::Undo => {
                if let Some(last) = self.commit_undoable().cloned() {
                    self.confirm_undo_commit(&last);
                }
            }
            HistoryTarget::LastCommit => {
                let Some(&(button, _)) = self
                    .hits
                    .commit
                    .iter()
                    .find(|(_, t)| *t == CommitTarget::History(target))
                else {
                    return;
                };
                self.open_button_menu(
                    MenuButton::LastCommit,
                    MenuTarget::LastCommit,
                    menu_below(button),
                );
            }
            HistoryTarget::Remote(part) => self.run_remote_action(part),
            HistoryTarget::Title => self.toggle_history(),
            HistoryTarget::Scope => {
                if self.picker_filters_history() {
                    self.close_picker();
                } else {
                    self.open_branch_picker(GitAnchor::History);
                }
            }
            HistoryTarget::LocateHead => self.locate_history_head(),
            HistoryTarget::Commit(i) => {
                let Some((commit, _)) = self.git.commit.history.commit(i) else {
                    return;
                };
                let (oid, subject) = (commit.oid.clone(), commit.subject.clone());
                let parent = commit.parents.first().cloned();
                let (x, y) = self.pointer.mouse;
                if self.click_count(x, y) >= 2 {
                    self.git_show_log_at(&oid);
                } else {
                    self.open_commit_changes(&oid, parent.as_deref(), &subject);
                }
            }
            // 选中列出的最后一个提交：日志从该提交起继续查看。
            HistoryTarget::More => {
                let recent = self.git.commit.history.recent.as_ref();
                match recent.and_then(|r| r.commits.last()).map(|c| c.oid.clone()) {
                    Some(oid) => self.git_show_log_at(&oid),
                    None => self.git_show_log(),
                }
            }
        }
        self.request_redraw();
    }

    /// 右键点在提交历史的一个提交上：返回它的提交号。
    pub(in crate::app) fn history_context_target(&self, x: f32, y: f32) -> Option<String> {
        let current = self.git.commit.hits_generation == self.git.generation;
        if !self.commit_shown()
            || self.history_hidden()
            || !current
            || !self.git.commit.history.hits_current()
        {
            return None;
        }
        let CommitTarget::History(HistoryTarget::Commit(i)) =
            crate::layout::hit(&self.hits.commit, x, y)?
        else {
            return None;
        };
        let (commit, _) = self.git.commit.history.commit(i)?;
        Some(commit.oid.clone())
    }

    /// 提交历史中提交号为 `oid` 的提交及其位置。
    pub(in crate::app) fn history_commit(&self, oid: &str) -> Option<(Commit, Side)> {
        let recent = self.git.commit.history.recent.as_ref()?;
        let i = recent.commits.iter().position(|c| c.oid == oid)?;
        Some((recent.commits[i].clone(), recent.sides[i]))
    }

    /// 在后台读取提交 `oid` 的完整说明，读取到后复制到剪贴板。
    pub(in crate::app) fn copy_history_message(&mut self, oid: String) {
        let sender = self.git.commit.results.sender();
        self.run_git_job(move |git, root| {
            let cancel = inlay_tools::format::Cancel::default();
            let message = git.and_then(|git| git.commit_message(root, &oid, &cancel));
            let _ = sender.send(Outcome::History(HistoryOutcome::Message(message)));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_history_error_does_not_reset_newly_selected_ref_scope() {
        let mut app = App::for_test(Default::default(), Default::default());
        let old_key = HistoryKey {
            root: PathBuf::from("/tmp/repo"),
            head: "deadbeef".into(),
            upstream: None,
            scope: RecentScope::Auto,
            refs: 0,
        };
        let chosen = RecentScope::Ref {
            rev: "refs/heads/feature".into(),
            label: "feature".into(),
        };
        app.git.commit.history.asked = Some(old_key.clone());
        app.git.commit.history.running = true;
        app.git.commit.history.scope = chosen.clone();

        // 之前发出的 Auto 读取失败时，不应覆盖用户并发切到的具体分支筛选。
        app.history_arrived(HistoryOutcome::Loaded(
            Box::new(old_key),
            Err("transient error".into()),
        ));
        assert_eq!(app.git.commit.history.scope, chosen);

        // 当针对该引用本身的读取失败时，则回退到持久化的全局范围模式。
        app.state.commit_history_scope = "local".into();
        let ref_key = HistoryKey {
            root: PathBuf::from("/tmp/repo"),
            head: "deadbeef".into(),
            upstream: None,
            scope: chosen,
            refs: 0,
        };
        app.git.commit.history.asked = Some(ref_key.clone());
        app.git.commit.history.running = true;
        app.history_arrived(HistoryOutcome::Loaded(
            Box::new(ref_key),
            Err("unknown revision".into()),
        ));
        assert_eq!(app.git.commit.history.scope, RecentScope::Local);
    }

    #[test]
    fn history_chevron_rotates_only_during_manual_toggle() {
        use crate::app::animation::{Spring, SpringPreset};

        let mut app = App::for_test(Default::default(), Default::default());
        app.git.commit.history.recent = Some(Recent {
            commits: vec![
                Commit {
                    oid: "1111111".into(),
                    parents: Vec::new(),
                    author: "dev".into(),
                    email: "dev@example.com".into(),
                    time: 0,
                    local: "2026-01-01 00:00".into(),
                    refs: Vec::new(),
                    subject: "first".into(),
                };
                5
            ],
            sides: vec![Side::Both; 5],
            graph: Vec::new(),
            more: false,
        });
        let open_h = app.history_settled_height();
        let mid_h = DRAWER_CLOSED + app.history_open_height() * 0.5;

        // 因日志压制隐藏或恢复途中（toggling == false）：箭头始终保持 drawer.open 朝向，不旋转也不瞬跳。
        app.git.commit.history.drawer.open = true;
        app.git.commit.history.toggling = false;
        app.git.commit.history.drawer.settled = open_h;
        app.git.commit.history.drawer.motion =
            Some(Spring::new(10.0, open_h, 0.0, SpringPreset::Layout));
        assert_eq!(app.history_chevron(), 1.0);
        app.git.commit.history.drawer.motion =
            Some(Spring::new(mid_h, open_h, 0.0, SpringPreset::Layout));
        assert_eq!(app.history_chevron(), 1.0);

        // 折叠态恢复或隐藏途中同样保持 0.0。
        app.git.commit.history.drawer.open = false;
        app.git.commit.history.drawer.settled = DRAWER_CLOSED;
        app.git.commit.history.drawer.motion =
            Some(Spring::new(10.0, DRAWER_CLOSED, 0.0, SpringPreset::Layout));
        assert_eq!(app.history_chevron(), 0.0);

        // 仅手动折叠/展开（toggling == true）时按当前高度插值旋转箭头。
        app.git.commit.history.drawer.open = true;
        app.git.commit.history.toggling = true;
        app.git.commit.history.drawer.settled = open_h;
        app.git.commit.history.drawer.motion =
            Some(Spring::new(mid_h, open_h, 0.0, SpringPreset::Layout));
        let angle = app.history_chevron();
        assert!(angle > 0.1 && angle < 0.9, "unexpected angle {angle}");
    }

    #[test]
    fn toggling_off_during_inflight_load_preserves_single_flight_and_cleans_up() {
        let sample_recent = || Recent {
            commits: vec![Commit {
                oid: "deadbeef".into(),
                parents: Vec::new(),
                author: "dev".into(),
                email: "dev@example.com".into(),
                time: 0,
                local: "2026-01-01 00:00".into(),
                refs: Vec::new(),
                subject: "initial".into(),
            }],
            sides: vec![Side::Both],
            graph: Vec::new(),
            more: false,
        };
        let key = HistoryKey {
            root: PathBuf::from("/tmp/repo"),
            head: "deadbeef".into(),
            upstream: None,
            scope: RecentScope::Ref {
                rev: "refs/heads/feature".into(),
                label: "feature".into(),
            },
            refs: 0,
        };

        // 1. 后台任务在途时切到 Off：保留 running/asked 维持单飞，重复 track 不反复递增 version；
        //    任务返回时仍为 Off：清空 asked/running 且不写回 recent、不改写 scope。
        let mut app = App::for_test(Default::default(), Default::default());
        app.git.root = Some(PathBuf::from("/tmp/repo"));
        app.git.status = Some(inlay_git::Status {
            oid: Some("deadbeef".into()),
            ..Default::default()
        });
        app.git.commit.history.scope = key.scope.clone();
        app.git.commit.history.asked = Some(key.clone());
        app.git.commit.history.running = true;
        app.git.commit.history.recent = Some(sample_recent());

        app.config.git_commit_history = Some(inlay_config::CommitHistory::Off);
        app.sync_history_visibility();
        assert!(app.git.commit.history.recent.is_none());
        assert!(app.git.commit.history.running);
        assert_eq!(app.git.commit.history.asked.as_ref(), Some(&key));
        let version_after_off = app.git.commit.history.version;
        app.track_history();
        assert_eq!(app.git.commit.history.version, version_after_off);

        app.history_arrived(HistoryOutcome::Loaded(
            Box::new(key.clone()),
            Ok(sample_recent()),
        ));
        assert!(!app.git.commit.history.running);
        assert!(app.git.commit.history.asked.is_none());
        assert!(app.git.commit.history.recent.is_none());
        assert_eq!(app.git.commit.history.scope, key.scope);

        // 2. 在途时切到 Off 再切回 Auto：返回前 load_history 不重入并发起第二任务；
        //    原任务返回后恢复 recent 且 running == false。
        let auto_key = HistoryKey {
            scope: RecentScope::Auto,
            ..key
        };
        app.git.commit.history.scope = RecentScope::Auto;
        app.git.commit.history.asked = Some(auto_key.clone());
        app.git.commit.history.running = true;
        app.git.commit.history.recent = Some(sample_recent());
        let refs_before = app.git.commit.history.refs;

        app.config.git_commit_history = Some(inlay_config::CommitHistory::Off);
        app.sync_history_visibility();
        assert!(app.git.commit.history.running);
        assert_eq!(app.git.commit.history.refs, refs_before);

        app.config.git_commit_history = Some(inlay_config::CommitHistory::Auto);
        app.sync_history_visibility();
        app.load_history();
        assert!(app.git.commit.history.running);
        assert_eq!(app.git.commit.history.asked.as_ref(), Some(&auto_key));

        app.history_arrived(HistoryOutcome::Loaded(
            Box::new(auto_key),
            Ok(sample_recent()),
        ));
        assert!(!app.git.commit.history.running);
        assert!(app.git.commit.history.recent.is_some());
    }
}
