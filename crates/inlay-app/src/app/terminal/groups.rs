//! 终端共用一个停靠标签栏。编辑器中的终端独立占用编辑器标签，另一侧只供大纲和搜索使用。
//! 当前标签栏的
//! 标签放在 [`TerminalPanel`] 的 `tabs`、`active`、`strip` 中，其余各栏存在 `groups` 中。绘制或
//! 处理其他栏时临时换入（[`App::with_terminal_group`]）；归属和可见性始终保留在原始栏槽位中。
//! 栏内终端仍可拆分（[`super::split`]）。

use super::strip::Strip;
use super::*;

#[derive(Default)]
pub(crate) struct TermGroup {
    /// 各标签。
    pub tabs: Vec<TermTab>,
    /// 这一栏正在看的标签。
    pub active: usize,
    /// 这一栏标签栏的动画和拖动。
    pub strip: Strip,
    /// 这一栏所属的停靠面板。
    pub dock: Dock,
    /// 编辑器中的终端标签；为 `None` 时这一栏停靠在终端面板里。
    pub editor: Option<inlay_editor::DocumentId>,
    /// 编辑器标签正在某个窗格中显示。面板栏的可见性由所属面板的展开和最大化状态决定。
    pub shown: bool,
}

/// 编辑器终端拖回面板时的插入位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GroupDrop {
    pub group: usize,
    /// 标签插入位置，None 表示末尾。
    pub at: Option<usize>,
}

impl TerminalPanel {
    /// 是否临时换进了不在用的一栏（[`App::with_terminal_group`]）。
    pub(crate) fn borrowed(&self) -> bool {
        self.borrowed
    }

    /// 面板分成了几栏；没有分栏时为 1。
    pub(crate) fn group_count(&self) -> usize {
        self.groups.len().max(1)
    }

    /// 第 `at` 栏所在的编辑器标签；面板栏没有编辑器标签。
    pub(crate) fn editor_at(&self, at: usize) -> Option<inlay_editor::DocumentId> {
        self.groups.get(at).and_then(|group| group.editor)
    }

    /// 正在用的终端是否位于编辑器标签里。
    pub(crate) fn editor_document(&self) -> Option<inlay_editor::DocumentId> {
        self.editor_at(self.group_at)
    }

    /// 第 `at` 栏的内容是否正在显示。
    pub(crate) fn group_shown(&self, at: usize) -> bool {
        match self.groups.get(at).filter(|group| group.editor.is_some()) {
            Some(group) => group.shown,
            None => self.dock_visible(self.group_dock(at)),
        }
    }

    /// 停靠在终端面板里的栏，按排列顺序。
    pub(crate) fn panel_groups(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.group_count()).filter(|&at| self.editor_at(at).is_none())
    }

    /// 返回第 `at` 栏所属的停靠面板，省略分栏记录时使用默认面板。
    pub(crate) fn group_dock(&self, at: usize) -> Dock {
        self.groups
            .get(at)
            .map_or(Dock::Primary, |group| group.dock)
    }

    /// 按排列顺序返回指定面板的栏序号，不包含编辑器终端。
    pub(crate) fn dock_groups(&self, dock: Dock) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..self.group_count())
            .filter(move |&at| self.editor_at(at).is_none() && self.group_dock(at) == dock)
    }

    /// 上一次使用的栏属于指定面板时返回该栏，否则返回该面板第一栏。
    pub(in crate::app) fn last_dock_group(&self, dock: Dock) -> Option<usize> {
        self.dock_groups(dock)
            .find(|&at| at == self.panel_at)
            .or_else(|| self.dock_groups(dock).next())
    }

    /// 指定面板是否有现有标签或等候创建的终端标签。
    pub(in crate::app) fn dock_has_tabs(&self, dock: Dock) -> bool {
        self.dock_groups(dock)
            .any(|at| !self.group_tabs(at).is_empty())
            || self.want.iter().enumerate().any(|(i, _)| {
                let at = self.want_groups.get(i).copied().unwrap_or(self.group_at);
                self.editor_at(at).is_none() && self.group_dock(at) == dock
            })
            || (dock == Dock::Primary && !self.run_queue.is_empty())
    }

    /// 第 `at` 栏的标签。
    pub(crate) fn group_tabs(&self, at: usize) -> &[TermTab] {
        match self.groups.get(at) {
            Some(group) if at != self.group_at => &group.tabs,
            _ => &self.tabs,
        }
    }

    /// 各栏的全部标签，按排列顺序。
    pub(crate) fn all_tabs(&self) -> impl Iterator<Item = &TermTab> {
        (0..self.group_count()).flat_map(|at| self.group_tabs(at))
    }

    /// 各栏的标签一共有几个。
    pub(crate) fn tab_count(&self) -> usize {
        (0..self.group_count())
            .map(|at| self.group_tabs(at).len())
            .sum()
    }

    /// 各栏正在看的标签：都在眼前，都要收新的帧。
    pub(crate) fn shown_tabs(&self) -> impl Iterator<Item = &TermTab> {
        (0..self.group_count())
            .filter(|&at| self.group_shown(at))
            .filter_map(|at| match self.groups.get(at) {
                Some(group) if at != self.group_at => group.tabs.get(group.active),
                _ => self.tab(),
            })
    }

    /// 编号为 `id` 的终端（可以是拆分出的）在第几栏。
    pub(crate) fn group_of(&self, id: u16) -> Option<usize> {
        (0..self.group_count()).find(|&at| {
            (self.group_tabs(at).iter()).any(|tab| tab.panes().any(|pane| pane.id == id))
        })
    }

    /// 把第 `at` 栏换成正在用的一栏，原来正在用的一栏放回它的位置。
    ///
    /// 只换数据，不管焦点、滚动条和重绘（见 [`App::focus_terminal_group`]）。
    pub(crate) fn swap_group(&mut self, at: usize) {
        if at == self.group_at || at >= self.groups.len() {
            return;
        }
        for to in [self.group_at, at] {
            let group = &mut self.groups[to];
            std::mem::swap(&mut self.tabs, &mut group.tabs);
            std::mem::swap(&mut self.active, &mut group.active);
            std::mem::swap(&mut self.strip, &mut group.strip);
        }
        self.group_at = at;
        if self.editor_at(at).is_none() {
            self.panel_at = at;
        }
    }

    /// 在第 `at` 个位置加一个空的栏，加了以后所属面板的各栏平分该面板。
    pub(crate) fn insert_group(&mut self, at: usize, dock: Dock) {
        if self.groups.is_empty() {
            self.groups.push(TermGroup::default());
        }
        let at = at.min(self.groups.len());
        self.groups.insert(
            at,
            TermGroup {
                dock,
                ..TermGroup::default()
            },
        );
        for group in &mut self.want_groups {
            if at <= *group {
                *group += 1;
            }
        }
        if at <= self.group_at {
            self.group_at += 1;
        }
        if at <= self.panel_at {
            self.panel_at += 1;
        }
    }

    /// 去掉不在用的空栏；正在用的一栏空了、也没有等着建的标签时同样去掉，改用它前面一栏
    /// （它是第一栏时用后面一栏）。返回是否去掉了。
    pub(crate) fn drop_empty_groups(&mut self) -> bool {
        // 还有等着建的标签：它们可能要放进现在空着的栏（恢复现场时）。
        if !self.want.is_empty() || !self.run_queue.is_empty() {
            return false;
        }
        if self.groups.len() > 1 && self.tabs.is_empty() {
            let dock = self.group_dock(self.group_at);
            let nearest = |at: &usize| at.abs_diff(self.group_at);
            let next = self
                .dock_groups(dock)
                .filter(|&at| !self.group_tabs(at).is_empty())
                .min_by_key(nearest)
                .or_else(|| {
                    (0..self.group_count())
                        .filter(|&at| !self.group_tabs(at).is_empty())
                        .min_by_key(nearest)
                });
            if let Some(next) = next {
                self.swap_group(next);
            }
        }
        let before = self.groups.len();
        let focused = self.group_at;
        let panel = self.panel_at;
        let mut panel_at = None;
        let mut kept = Vec::with_capacity(before);
        for (at, group) in std::mem::take(&mut self.groups).into_iter().enumerate() {
            if at == focused {
                self.group_at = kept.len();
            }
            if at == focused || !group.tabs.is_empty() {
                if at == panel {
                    panel_at = Some(kept.len());
                }
                kept.push(group);
            }
        }
        self.groups = kept;
        if self.groups.len() == 1
            && self.groups[0].editor.is_none()
            && self.groups[0].dock == Dock::Primary
        {
            self.groups.clear();
            self.group_at = 0;
        }
        self.panel_at = if self.groups.is_empty() {
            0
        } else {
            panel_at.or_else(|| self.panel_groups().next()).unwrap_or(0)
        };
        self.groups.len() != before
    }

    /// 把标签 `tab` 放进第 `at` 栏的第 `slot` 个位置（`None` 是最后），并让那一栏看它。没有
    /// 这一栏时先加上。
    pub(crate) fn place_tab(&mut self, at: usize, tab: TermTab, slot: Option<usize>) {
        while at >= self.group_count() {
            let n = self.group_count();
            self.insert_group(n, Dock::Primary);
        }
        let editor = self.editor_at(at).is_some();
        let (tabs, active) = match self.groups.get_mut(at) {
            Some(group) if at != self.group_at => (&mut group.tabs, &mut group.active),
            _ => (&mut self.tabs, &mut self.active),
        };
        if editor && !tabs.is_empty() {
            super::insert_pane(tabs, 0, tab);
            *active = 0;
        } else {
            let slot = slot.unwrap_or(tabs.len()).min(tabs.len());
            tabs.insert(slot, tab);
            *active = slot;
        }
    }

    /// 按保存现场时各 shell 的顺序恢复前台终端，包含编辑器标签中合并恢复的拆分终端。
    pub(crate) fn focus_shell(&mut self, index: usize) {
        let mut remaining = index;
        let mut target = None;
        for at in 0..self.group_count() {
            for (root, tab) in self.group_tabs(at).iter().enumerate() {
                if remaining < tab.pane_count() {
                    target = Some((at, root, remaining));
                    break;
                }
                remaining -= tab.pane_count();
            }
            if target.is_some() {
                break;
            }
        }
        if let Some((at, root, pane)) = target {
            self.swap_group(at);
            self.active = root;
            let (all, _) = self.take_group(root);
            self.put_group(root, all, pane);
            self.focus_sent = false;
        }
    }

    /// 关闭尚未启动的编辑器终端时，移除该栏的请求，其他栏的启动顺序不变。
    pub(crate) fn cancel_group_wants(&mut self, group: usize) {
        let mut removed = false;
        for i in (0..self.want.len()).rev() {
            if self.want_groups.get(i).copied().unwrap_or(self.group_at) != group {
                continue;
            }
            self.want.remove(i);
            if i < self.want_runs.len() {
                self.want_runs.remove(i);
            }
            if i < self.want_groups.len() {
                self.want_groups.remove(i);
            }
            if i < self.want_names.len() {
                self.want_names.remove(i);
            }
            if i < self.want_shells.len() {
                self.want_shells.remove(i);
            }
            if i < self.want_outputs.len() {
                self.want_outputs.remove(i);
            }
            if i < self.want_into.len() {
                self.want_into.remove(i);
            }
            if i < self.want_editor.len() {
                self.want_editor.remove(i);
            }
            removed = true;
        }
        if removed {
            self.want_active = None;
            if self.want.is_empty() {
                self.pending_input = None;
            }
        }
    }
}

impl App {
    /// 终端栏可以按当前布局更新网格。所在面板尚未滑入时保留原网格与回滚范围。
    pub(super) fn terminal_group_laid_out(&self, at: usize) -> bool {
        if !self.terminal.group_shown(at) {
            return false;
        }
        if self.terminal.editor_at(at).is_some() {
            return true;
        }
        let card = self.terminal_dock_card(self.terminal.group_dock(at));
        card.w > 0.0 && card.h > 0.0
    }

    /// 面板栏的位置按全局分栏编号存放。编辑器终端和未排入布局的栏使用空矩形。
    pub(crate) fn terminal_group_cards(&self) -> Vec<Rect> {
        let mut cards = vec![Rect::default(); self.terminal.group_count()];
        for dock in Dock::ALL {
            let card = self.terminal_dock_card(dock);
            if card.w <= 0.0 || card.h <= 0.0 {
                continue;
            }
            if let Some(at) = self.terminal.last_dock_group(dock) {
                cards[at] = card;
            }
        }
        cards
    }

    /// 当前终端的卡片：停靠栏使用面板的位置，编辑器终端使用所在窗格的位置。
    pub(crate) fn terminal_group_card_in(&self, card: Rect) -> Rect {
        if let Some(document) = self.terminal.editor_document() {
            return self.editor_terminal_card(document);
        }
        card
    }

    /// 鼠标所在的可见终端栏：面板标签栏也算，编辑器终端只包含内容区。
    pub(crate) fn terminal_group_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.overlay_covers(x, y) {
            return None;
        }
        for dock in Dock::ALL {
            let card = self.terminal_dock_card(dock);
            if self.shown_aux_tab_in(dock).is_some() && card.contains(x, y) {
                if y < card.y + header_height(card) {
                    return self.terminal.dock_groups(dock).next();
                }
                return None;
            }
        }
        if self.terminal_dock_at(x, y).is_some() {
            let cards = self.terminal_group_cards();
            if let Some(at) = cards.iter().position(|card| card.contains(x, y)) {
                return Some(at);
            }
        }
        self.terminal
            .groups
            .iter()
            .enumerate()
            .find_map(|(at, group)| {
                let document = group.editor.filter(|_| group.shown)?;
                self.editor_terminal_pane(document)
                    .filter(|pane| pane.editor.contains(x, y))
                    .map(|_| at)
            })
    }

    /// `(x, y)` 位于当前终端正在显示的范围内。
    ///
    /// 不在前台的编辑器终端仍按所在窗格排版以保持网格大小，其滚动条、分隔线和各终端的范围与该
    /// 窗格前台的文件重叠；按这些范围做命中测试前先经此判断。
    pub(in crate::app) fn terminal_shown_at(&self, x: f32, y: f32) -> bool {
        self.terminal_group_at(x, y) == Some(self.terminal.group_at)
    }

    /// 面板级按钮只放在面板右上角的停靠栏里，不放在编辑器终端中。
    pub(crate) fn terminal_panel_actions_here(&self) -> bool {
        let t = &self.terminal;
        if t.editor_document().is_some() {
            return false;
        }
        let dock = t.group_dock(t.group_at);
        let mut groups = t.dock_groups(dock);
        let corner = if self.dock_shown(dock).1 {
            groups.next()
        } else {
            groups.next_back()
        };
        corner == Some(t.group_at)
    }

    /// 鼠标所在那一栏标签栏上 `hit` 的位置（悬停提示用）。
    pub(crate) fn terminal_hovered_hit(&self, hit: HeaderHit) -> Option<Rect> {
        let (x, y) = self.pointer.mouse;
        let hits = self.terminal_hits_at(x, y);
        hits.iter().find(|(_, h)| *h == hit).map(|(rect, _)| *rect)
    }

    /// 鼠标所在那一栏的第 `index` 个标签（悬停提示用）。
    pub(crate) fn terminal_hovered_tab(&self, index: usize) -> Option<&TermTab> {
        let at = self.terminal_group_under_pointer();
        let tabs = at.map_or(&self.terminal.tabs[..], |at| self.terminal.group_tabs(at));
        tabs.get(index)
    }

    /// `(x, y)` 在正在用的一栏里：悬停的链接和上报给程序的鼠标移动只看这一栏。
    pub(crate) fn terminal_group_focused_at(&self, x: f32, y: f32) -> bool {
        self.terminal_group_at(x, y) == Some(self.terminal.group_at)
    }

    /// 鼠标在第几栏里（见 [`Self::terminal_group_at`]）。
    pub(crate) fn terminal_group_under_pointer(&self) -> Option<usize> {
        let (x, y) = self.pointer.mouse;
        self.terminal_group_at(x, y)
    }

    /// 临时把第 `at` 栏换成正在用的一栏，运行 `f`，再换回原来的。
    ///
    /// 其间不整理空栏、不建等着的标签（见 [`App::sync_terminal`]），换回来以后再做。
    pub(crate) fn with_terminal_group<T>(&mut self, at: usize, f: impl FnOnce(&mut App) -> T) -> T {
        let back = self.terminal.group_at;
        let panel = self.terminal.panel_at;
        if at == back || at >= self.terminal.groups.len() {
            return f(self);
        }
        let borrowed = std::mem::replace(&mut self.terminal.borrowed, true);
        self.rotate_terminal_group(at);
        let result = f(self);
        self.rotate_terminal_group(back);
        self.terminal.borrowed = borrowed;
        self.terminal.panel_at = panel;
        if !borrowed && std::mem::take(&mut self.terminal.resync) {
            self.sync_terminal();
        }
        result
    }

    /// 把第 `at` 栏换成正在用的一栏，滚动条的显示状态跟着正在看的标签换。
    pub(in crate::app) fn rotate_terminal_group(&mut self, at: usize) {
        if at == self.terminal.group_at {
            return;
        }
        let area = [crate::app::ScrollArea::Terminal];
        if let Some(tab) = self.terminal.tab_mut() {
            self.scroll.bars.exchange(&mut tab.scrollbars, &area);
        }
        self.terminal.swap_group(at);
        if let Some(tab) = self.terminal.tab_mut() {
            self.scroll.bars.exchange(&mut tab.scrollbars, &area);
        }
    }

    /// 改用第 `at` 栏：焦点放进该栏正在看的标签；当前栏保持原有焦点。
    pub(in crate::app) fn focus_terminal_group(&mut self, at: usize) {
        if at >= self.terminal.group_count() || at == self.terminal.group_at {
            return;
        }
        if let Some(document) = self.terminal.editor_at(at) {
            self.focus_editor_terminal_document(document);
            return;
        }
        self.finish_terminal_rename(true);
        self.blur_terminal_tab();
        self.rotate_terminal_group(at);
        // 点下去的这一下还要按这一栏标签栏上的位置处理：换上它上一帧记下的按钮。
        if let Some(hits) = self.hits.terminal_groups.get(at) {
            self.hits.terminal.clone_from(hits);
        }
        self.terminal_activated();
        let dock = self.terminal.group_dock(at);
        if !self.aux_tab_shown_in_group(at) && self.terminal.dock_has_tabs(dock) {
            self.focus = Focus::Terminal;
        }
        self.relayout();
        self.request_redraw();
    }

    /// 点在不在用的一栏上：先改用那一栏，再按平常处理这一下。
    pub(in crate::app) fn focus_terminal_group_at(&mut self, x: f32, y: f32) {
        if let Some(at) = self.terminal_group_at(x, y) {
            self.focus_terminal_group(at);
        }
    }

    /// `(x, y)` 所在那一栏标签栏上的按钮：不在用的一栏取它上一帧记下的。
    pub(in crate::app) fn terminal_hits_at(&self, x: f32, y: f32) -> &[(Rect, HeaderHit)] {
        match self.terminal_group_at(x, y) {
            Some(at) if at != self.terminal.group_at || self.terminal.editor_at(at).is_some() => {
                self.hits
                    .terminal_groups
                    .get(at)
                    .map_or(&[][..], Vec::as_slice)
            }
            Some(_) => &self.hits.terminal,
            None => &[],
        }
    }

    /// 面板中的放置目标；来自编辑器时不受原栏中只有一个标签的限制。
    pub(crate) fn terminal_panel_drop_at(&self, (x, y): (f32, f32)) -> Option<(GroupDrop, Rect)> {
        let dock = self.terminal_dock_at(x, y)?;
        if dock != Dock::Primary {
            return None;
        }
        if self.overlay_covers(x, y) || self.shown_aux_tab_in(dock).is_some() {
            return None;
        }
        let cards = self.terminal_group_cards();
        let group = cards.iter().position(|card| card.contains(x, y))?;
        let card = cards[group];
        let top = card.y + header_height(card);
        if y < top {
            return Some(self.terminal_tab_slot(group, card, x));
        }
        Some((GroupDrop { group, at: None }, card))
    }

    /// 拖到第 `group` 栏（在 `card`）的标签栏那一行横坐标 `x` 处：插在哪个位置，以及那里的竖线。
    /// 这一栏是竖排的标签列表时放在最后，标出整栏。
    fn terminal_tab_slot(&self, group: usize, card: Rect, x: f32) -> (GroupDrop, Rect) {
        let hits = self
            .hits
            .terminal_groups
            .get(group)
            .map_or(&[][..], Vec::as_slice);
        let tabs: Vec<Rect> = (hits.iter())
            .filter_map(|(rect, hit)| matches!(hit, HeaderHit::Tab(_)).then_some(*rect))
            .collect();
        let (Some(first), Some(last)) = (tabs.first(), tabs.last()) else {
            return (GroupDrop { group, at: None }, card);
        };
        let at = tabs.iter().filter(|r| r.x + r.w / 2.0 < x).count();
        let gap = super::strip::TAB_GAP;
        let line_x = tabs
            .get(at)
            .map_or(last.right() + gap / 2.0, |r| r.x - gap / 2.0);
        let line = Rect::new(line_x - 1.0, first.y, 2.0, first.h);
        (
            GroupDrop {
                group,
                at: Some(at),
            },
            line,
        )
    }

    /// 去掉空了的栏（见 [`TerminalPanel::drop_empty_groups`]）；临时换进别的栏时不做。
    pub(in crate::app) fn tidy_terminal_groups(&mut self) {
        if self.terminal.borrowed {
            return;
        }
        if self.terminal.want.is_empty() && self.terminal.run_queue.is_empty() {
            while let Some((at, document)) =
                (self.terminal.groups.iter().enumerate()).find_map(|(at, group)| {
                    group
                        .editor
                        .filter(|_| self.terminal.group_tabs(at).is_empty())
                        .map(|document| (at, document))
                })
            {
                self.terminal.groups[at].editor = None;
                self.terminal.groups[at].shown = false;
                self.detach_terminal_editor_document(document);
            }
        }
        self.collapse_empty_docks(true);
        let area = [crate::app::ScrollArea::Terminal];
        if let Some(tab) = self.terminal.tab_mut() {
            self.scroll.bars.exchange(&mut tab.scrollbars, &area);
        }
        let dropped = self.terminal.drop_empty_groups();
        if let Some(tab) = self.terminal.tab_mut() {
            self.scroll.bars.exchange(&mut tab.scrollbars, &area);
        }
        for dock in Dock::ALL {
            if self.has_aux_tabs_in(dock) && self.terminal.dock(dock).open {
                self.ensure_terminal_dock_group(dock);
            }
        }
        if dropped {
            if self.focus.in_terminal() && !self.terminal.group_shown(self.terminal.group_at) {
                self.focus = Focus::Editor;
            }
            self.terminal_activated();
            self.relayout();
            self.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests;
