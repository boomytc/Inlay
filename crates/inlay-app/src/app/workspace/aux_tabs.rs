//! 辅助栏：编辑区下方和右侧的两个停靠面板。除终端外，大纲（打开时）和放进面板的结果
//! （查找结果、书签、用法、定义）也以标签的形式放在这里，统称辅助标签。
//!
//! 每个辅助标签各自在下方或右侧的辅助栏中，排在所在面板第一栏的标签栏最左边，可以单独移到
//! 另一个辅助栏（菜单、标签栏上的移动按钮或拖动）。大纲的停靠位置写在配置中
//! （`editor.outlinePosition`，默认右侧），打开状态随目录现场保存；结果标签的位置只在本次
//! 运行中记住，新放进的结果标签与最近移动过的结果标签在同一侧，没有移动过时在默认面板。
//!
//! 一个面板同一时刻只显示一个辅助标签或终端；结果标签共用一份列表，同一时刻只显示其中一个。

mod session;

use inlay_config::OutlinePosition;

use super::search_dialog::ResultTab;
use super::*;
use cpui_render::Rect;

use crate::app::terminal::{DEFAULT_HEIGHT, DEFAULT_WIDTH, Dock};

/// 拖动的辅助标签松开后放到哪里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuxDrop {
    /// 右侧（`true`）或下方的辅助栏。
    Panel(bool),
}

/// 编辑区边上接住拖动的辅助标签的一条的宽度（逻辑像素）：那一侧的辅助栏收着时拖到这里打开它。
const DROP_EDGE: f32 = 96.0;

/// 面板标签栏上的一个辅助标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuxTab {
    /// 大纲。
    Outline,
    /// 结果标签，见 [`ResultTab`]。
    Result(ResultTab),
}

impl App {
    /// 结果标签 `tab` 是否在右侧的辅助栏（见本模块的说明）。
    pub(crate) fn result_tab_right(&self, tab: ResultTab) -> bool {
        let sides = &self.search_dialog.sides;
        let side = sides.iter().find(|(t, _)| *t == tab).or(sides.last());
        side.map_or_else(|| self.terminal_right(), |&(_, right)| right)
    }

    /// 固定已有结果标签 `tab` 的停靠侧（尚无显式记录时按当前解析位置写入），使移动其他标签时不会
    /// 动态改变已有标签的位置。
    pub(in crate::app) fn ensure_result_tab_side(&mut self, tab: ResultTab) {
        if self.search_dialog.sides.iter().any(|(t, _)| *t == tab) {
            return;
        }
        let right = self.result_tab_right(tab);
        self.search_dialog.sides.push((tab, right));
    }

    /// 辅助标签 `tab` 是否在右侧的辅助栏。
    pub(crate) fn aux_tab_right(&self, tab: AuxTab) -> bool {
        match tab {
            AuxTab::Outline => self.outline_position() == OutlinePosition::Right,
            AuxTab::Result(tab) => self.result_tab_right(tab),
        }
    }

    /// 辅助标签 `tab` 所在的停靠面板。
    pub(crate) fn aux_tab_dock(&self, tab: AuxTab) -> Dock {
        if self.aux_tab_right(tab) == self.terminal_right() {
            Dock::Primary
        } else {
            Dock::Other
        }
    }

    /// 面板 `dock` 中的辅助标签，按标签栏上的顺序：大纲在前，其后是结果标签。
    pub(crate) fn aux_tabs_in(&self, dock: Dock) -> Vec<AuxTab> {
        let outline = self.outline_open().then_some(AuxTab::Outline);
        let results = self.result_tabs().into_iter().map(AuxTab::Result);
        (outline.into_iter().chain(results))
            .filter(|&tab| self.aux_tab_dock(tab) == dock)
            .collect()
    }

    /// 面板 `dock` 中有没有辅助标签。
    pub(crate) fn has_aux_tabs_in(&self, dock: Dock) -> bool {
        !self.aux_tabs_in(dock).is_empty()
    }

    /// 大纲的标签正在显示（大纲标签已打开、在其辅助栏中处于激活态，且该辅助栏未收起或被遮挡）。
    pub(crate) fn outline_tab_shown(&self) -> bool {
        self.outline_open()
            && self.panels.outline.in_panel
            && self
                .terminal
                .dock_visible(self.aux_tab_dock(AuxTab::Outline))
    }

    /// 面板 `dock` 正在显示的辅助标签；显示的是终端时为 `None`。
    pub(crate) fn shown_aux_tab_in(&self, dock: Dock) -> Option<AuxTab> {
        let outline = AuxTab::Outline;
        let result = AuxTab::Result(self.search_dialog.pinned);
        if self.outline_tab_shown() && self.aux_tab_dock(outline) == dock {
            Some(outline)
        } else if self.docked_search_shown() && self.aux_tab_dock(result) == dock {
            Some(result)
        } else {
            None
        }
    }

    /// 第 `group` 栏放着辅助标签：它是面板的第一栏，面板中有辅助标签。
    pub(crate) fn aux_tab_group(&self, group: usize) -> bool {
        let dock = self.terminal.group_dock(group);
        self.terminal.dock_groups(dock).next() == Some(group) && self.has_aux_tabs_in(dock)
    }

    /// 第 `group` 栏正在显示辅助标签（而不是终端）。
    pub(crate) fn aux_tab_shown_in_group(&self, group: usize) -> bool {
        let dock = self.terminal.group_dock(group);
        self.aux_tab_group(group) && self.shown_aux_tab_in(dock).is_some()
    }

    /// 清除面板 `dock` 上全部辅助标签的激活态（无论该面板当前是否展开），维持单辅助栏最多只有
    /// 一个激活内容的约束。
    pub(in crate::app) fn hide_aux_tab(&mut self, dock: Dock) {
        self.forget_suspended_pin_in(dock);
        if self.aux_tab_dock(AuxTab::Outline) == dock {
            self.panels.outline.in_panel = false;
        }
        let result = AuxTab::Result(self.search_dialog.pinned);
        if self.aux_tab_dock(result) == dock {
            self.search_dialog.in_panel = false;
        }
    }

    /// 面板 `dock` 当前是否有实际可显示的激活内容（激活的辅助标签，或存在终端标签）。
    ///
    /// 使用 `active_aux_tab_in` 而不依赖 `dock_visible`，避免另一侧面板最大化暂时遮挡本侧时
    /// 误判本侧为空白面板。
    pub(crate) fn dock_has_active_content(&self, dock: Dock) -> bool {
        self.active_aux_tab_in(dock).is_some() || self.terminal.dock_has_tabs(dock)
    }

    /// 按辅助栏三条不变量收敛两侧停靠面板的状态：
    /// 1. 每个辅助栏（含收起态）最多只有一个激活的辅助标签；
    /// 2. 每个展开的辅助栏必须有且只有一个有效激活内容（优先恢复该栏大纲，其次未占用的结果标签，
    ///    无内容可显示时自动收起并清除最大化状态）；
    /// 3. 任何时刻焦点只落在可见、可交互的控件上，不允许无内容的最大化面板遮蔽编辑器。
    pub(in crate::app) fn reconcile_aux_docks(&mut self, prefer: Option<(Dock, AuxTab)>) {
        // 不变量 1：同一辅助栏最多一个激活辅助标签（无论展开或收起）。
        let outline_active = self.outline_open() && self.panels.outline.in_panel;
        let result_tab = AuxTab::Result(self.search_dialog.pinned);
        let result_active = (self.search_dialog.docked || self.search_dialog.pinned.is_some())
            && self.search_dialog.in_panel;
        if outline_active && result_active {
            let outline_dock = self.aux_tab_dock(AuxTab::Outline);
            if outline_dock == self.aux_tab_dock(result_tab) {
                match prefer {
                    Some((dock, AuxTab::Outline)) if dock == outline_dock => {
                        self.search_dialog.in_panel = false;
                    }
                    _ => {
                        self.panels.outline.in_panel = false;
                    }
                }
            }
        }

        // 不变量 2：每个展开的辅助栏都必须有可显示的激活内容，否则优先恢复其余可用标签或自动收起。
        let mut changed = false;
        for dock in Dock::ALL {
            if !self.terminal.dock(dock).open || self.dock_has_active_content(dock) {
                continue;
            }
            if self.outline_open() && self.aux_tab_dock(AuxTab::Outline) == dock {
                self.panels.outline.in_panel = true;
                changed = true;
                continue;
            }
            if !self.search_dialog.open
                && !self.docked_search_shown()
                && let Some(res) = self
                    .aux_tabs_in(dock)
                    .into_iter()
                    .rev()
                    .find_map(|t| match t {
                        AuxTab::Result(r) => Some(r),
                        AuxTab::Outline => None,
                    })
            {
                self.show_restored_result(res);
                changed = true;
                continue;
            }
            // 无终端、无大纲且无可用结果标签：禁止保留空白展开面板，自动收起并清最大化。
            self.set_dock_open(dock, false);
            let state = self.terminal.dock_mut(dock);
            state.maximized = false;
            state.grow = None;
            changed = true;
        }
        if changed {
            self.relayout();
        }
        self.reconcile_aux_focus();
    }

    /// 保证所有实际可接收输入的控件（含辅助栏控件与编辑区本身）均处于可见、可交互状态：
    /// - 不可见、被同栏其他标签遮挡或空间不足的大纲/搜索框/终端绝不持有焦点；
    /// - 编辑区被最大化停靠面板完全遮挡时，编辑区（含其查找/替换框）也不持有焦点，改由占满
    ///   该区域的辅助标签或终端持有焦点。
    ///
    /// 只负责校正焦点，不在布局过程中修改面板的展开或最大化状态。
    pub(in crate::app) fn reconcile_aux_focus(&mut self) {
        if self.focus == Focus::Outline && !self.outline_shown() {
            self.focus = Focus::Editor;
        } else if self.focus_in_docked_search() {
            let dock = self.aux_tab_dock(AuxTab::Result(self.search_dialog.pinned));
            if !self.docked_search_shown() || !self.terminal_dock_fits(dock) {
                self.focus = Focus::Editor;
            }
        } else if self.focus.in_terminal() && !self.terminal_in_editor() {
            let dock = self.terminal.group_dock(self.terminal.group_at);
            let terminal_visible = self.terminal.dock_visible(dock)
                && self.terminal_dock_fits(dock)
                && self.terminal.dock_has_tabs(dock)
                && self.shown_aux_tab_in(dock).is_none();
            if !terminal_visible {
                self.finish_terminal_rename(false);
                self.blur_terminal_tab();
                self.focus = Focus::Editor;
            }
        }
        if let Some(full) = self.terminal.fullscreen_dock()
            && self.terminal.dock(full).open
            && self.terminal.dock(full).maximized
            && matches!(self.focus, Focus::Editor | Focus::Search | Focus::Replace)
        {
            self.focus_maximized_dock(full);
        }
    }

    /// 编辑区当前是否被最大化展开的停靠面板完全遮蔽。
    pub(crate) fn editor_occluded_by_dock(&self) -> bool {
        self.terminal.fullscreen_dock().is_some_and(|dock| {
            let state = self.terminal.dock(dock);
            state.open && state.maximized
        })
    }

    /// 打开面板 `dock`，换到放辅助标签的第一栏（没有栏时建一个空栏），不改变当前键盘焦点。
    ///
    /// 若键盘焦点正位于另一侧仍可见的终端中，保持原终端组为活跃组，避免打断另一侧终端的输入。
    pub(in crate::app) fn reveal_aux_panel(&mut self, dock: Dock) {
        let focus = self.focus;
        let keep_other_terminal = self.focus.in_terminal()
            && !self.terminal_in_editor()
            && self.terminal.group_dock(self.terminal.group_at) != dock;
        self.reveal_terminal_dock(dock);
        let group = self.ensure_terminal_dock_group(dock);
        if !keep_other_terminal {
            self.focus_terminal_group(group);
            self.focus = focus;
        }
        if !self.terminal.dock(dock).open {
            self.set_dock_open(dock, true);
        }
        if self.dock_right(dock) {
            if self.terminal.width <= 0.0 {
                self.terminal.width = DEFAULT_WIDTH;
            }
        } else if self.terminal.height <= 0.0 {
            self.terminal.height = DEFAULT_HEIGHT;
        }
    }

    /// 打开并在辅助栏中显示大纲标签；`focus` 为真且窗口能容纳该辅助栏时把键盘焦点交给大纲并
    /// 定位当前符号（即使展开动画刚处于首帧也正常聚焦）。
    ///
    /// 窗口空间不足导致大纲无法容纳时提示用户，绝不让不可见的大纲、终端或搜索框持有焦点。
    pub(in crate::app) fn open_outline_tab(&mut self, focus: bool) {
        if !self.outline_enabled() {
            return;
        }
        self.panels.outline.open = true;
        let dock = self.aux_tab_dock(AuxTab::Outline);
        self.hide_aux_tab(dock);
        self.panels.outline.in_panel = true;
        self.reveal_aux_panel(dock);
        self.relayout();
        if self.outline_shown() {
            if focus {
                self.focus = Focus::Outline;
                self.panels.outline.selected = None;
                self.panels.outline.revealed = None;
            }
            self.sync_outline(std::time::Instant::now());
            self.reveal_outline_current();
        } else {
            self.flash(inlay_i18n::t!("workspace-panel-too-small"));
        }
        self.reconcile_aux_docks(Some((dock, AuxTab::Outline)));
        self.request_redraw();
    }

    /// 关闭大纲标签，保留停靠位置偏好；同栏中还有其他辅助标签或终端时保留它们并切回显示，
    /// 否则收起该辅助栏。`return_focus` 为真或关闭前焦点在大纲上时，焦点返回编辑区。
    ///
    /// 不依赖当前 `editor.outline` 是否仍为开启状态，因此禁用设置后调用同样会恢复同栏剩余标签。
    pub(in crate::app) fn close_outline_tab(&mut self, return_focus: bool) {
        let dock = self.aux_tab_dock(AuxTab::Outline);
        self.close_outline_tab_in(dock, return_focus);
    }

    /// 关闭原本停靠在 `dock` 上的大纲标签（供跨窗口配置同时改停靠位并禁用大纲时清理旧栏）。
    pub(in crate::app) fn close_outline_tab_in(&mut self, dock: Dock, return_focus: bool) {
        let was_focused = self.focus == Focus::Outline;
        if !self.panels.outline.open {
            if return_focus && was_focused {
                self.focus = Focus::Editor;
                self.request_redraw();
            }
            return;
        }
        let was_shown = self.panels.outline.in_panel && self.terminal.dock_visible(dock);
        self.panels.outline.open = false;
        self.panels.outline.in_panel = false;
        if was_shown {
            self.after_aux_tab_closed_with_focus(dock, false);
        } else {
            self.leave_dock(dock);
            self.relayout();
        }
        if return_focus {
            if self.terminal.fullscreen_dock().is_some() {
                self.make_room_for_editor();
                self.relayout();
            }
            self.focus = Focus::Editor;
        } else if was_focused || self.focus == Focus::Outline {
            self.focus = Focus::Editor;
        }
        self.reconcile_aux_docks(None);
        self.request_redraw();
    }

    /// 显示辅助标签 `tab` 并尝试聚焦。
    pub(in crate::app) fn show_aux_tab(&mut self, tab: AuxTab) {
        self.show_aux_tab_with_focus(tab, true);
    }

    /// 显示辅助标签 `tab`；`focus` 为真且窗口能容纳该辅助栏时把焦点交给该标签。
    pub(in crate::app) fn show_aux_tab_with_focus(&mut self, tab: AuxTab, focus: bool) {
        match tab {
            AuxTab::Outline => self.open_outline_tab(focus),
            AuxTab::Result(result) => {
                let dock = self.aux_tab_dock(tab);
                self.hide_aux_tab(dock);
                self.show_result_tab_with_focus(result, focus);
            }
        }
    }

    /// 关闭辅助标签 `tab`：大纲关闭当前标签（保留停靠位置），结果标签关掉。
    pub(in crate::app) fn close_aux_tab(&mut self, tab: AuxTab) {
        match tab {
            AuxTab::Outline => self.close_outline_tab(self.focus == Focus::Outline),
            AuxTab::Result(tab) => self.close_result_tab(tab),
        }
    }

    /// 把大纲停靠位置改为 `position`（右侧或下方辅助栏）并写回配置；大纲已打开时将其移到新侧。
    pub(in crate::app) fn set_outline_position(&mut self, position: OutlinePosition) {
        let old = self.aux_tab_dock(AuxTab::Outline);
        let was_open = self.outline_open();
        let was_shown = self.outline_tab_shown();
        let was_focused = self.focus == Focus::Outline;
        self.config.outline_position = Some(position);
        self.save_config();
        if was_open {
            self.relocate_outline_after_dock_change(old, was_shown, was_focused);
        }
        self.relayout();
        self.reconcile_aux_focus();
        self.request_redraw();
    }

    /// 大纲的停靠面板从 `old` 变更后同步面板与标签状态，保证新旧两侧各自满足单激活约束。
    pub(in crate::app) fn relocate_outline_after_dock_change(
        &mut self,
        old: Dock,
        was_shown: bool,
        was_focused: bool,
    ) {
        let next = self.aux_tab_dock(AuxTab::Outline);
        if next == old {
            return;
        }
        if was_shown {
            self.panels.outline.in_panel = false;
            self.open_outline_tab(was_focused);
            self.after_aux_tab_closed_with_focus(old, false);
        } else {
            // 未显示的大纲迁到新栏时，若新栏已有激活辅助标签或正开着终端，清除其 `in_panel`
            // 以避免同一辅助栏同时激活两个标签。
            let result = AuxTab::Result(self.search_dialog.pinned);
            let next_has_result_active = (self.search_dialog.docked
                || self.search_dialog.pinned.is_some())
                && self.search_dialog.in_panel
                && self.aux_tab_dock(result) == next;
            if next_has_result_active
                || (self.terminal.dock_visible(next) && self.terminal.dock_has_tabs(next))
            {
                self.panels.outline.in_panel = false;
            }
            self.leave_dock(old);
        }
        self.reconcile_aux_docks(None);
    }

    /// 把辅助标签 `tab` 移到右侧（`right` 为真）或下方的辅助栏；移的是正在显示的标签时，在新的
    /// 面板里显示它，原来的面板改为显示余下的辅助标签或终端。
    pub(in crate::app) fn move_aux_tab(&mut self, tab: AuxTab, right: bool) {
        if right == self.aux_tab_right(tab) {
            return;
        }
        if tab == AuxTab::Outline {
            let position = if right {
                OutlinePosition::Right
            } else {
                OutlinePosition::Bottom
            };
            self.set_outline_position(position);
            return;
        }
        let old = self.aux_tab_dock(tab);
        let shown = self.shown_aux_tab_in(old) == Some(tab);
        if let AuxTab::Result(result) = tab {
            // 先把所有已有结果标签的停靠侧独立固定下来，避免移动单个标签连带改变其他已有标签的位置。
            for existing in self.result_tabs() {
                self.ensure_result_tab_side(existing);
            }
            let sides = &mut self.search_dialog.sides;
            sides.retain(|(t, _)| *t != result);
            sides.push((result, right));
        }
        let next = self.aux_tab_dock(tab);
        if shown {
            self.show_aux_tab(tab);
            self.after_aux_tab_closed_with_focus(old, false);
        } else {
            // 仅当被移动的标签就是当前 `search_dialog.pinned` 对应的结果标签时，才同步其在目标栏的
            // `in_panel` 互斥态；移动其他后台结果标签不得清除原栏正在显示的激活结果标签。
            if tab == AuxTab::Result(self.search_dialog.pinned)
                && self.outline_open()
                && self.panels.outline.in_panel
                && self.aux_tab_dock(AuxTab::Outline) == next
            {
                self.search_dialog.in_panel = false;
            }
            self.leave_dock(old);
            self.relayout();
        }
        self.reconcile_aux_docks(None);
        self.request_redraw();
    }

    /// 辅助标签离开了面板 `dock`：面板里没有终端、也没有别的辅助标签时收起并清除最大化状态。
    fn leave_dock(&mut self, dock: Dock) {
        if !self.terminal.dock_has_tabs(dock) && !self.has_aux_tabs_in(dock) {
            self.set_dock_open(dock, false);
            let state = self.terminal.dock_mut(dock);
            state.maximized = false;
            state.grow = None;
        }
    }

    /// 面板 `dock` 中显示的辅助标签关掉或移走了：面板里还有辅助标签时显示最后一个，否则显示
    /// 终端；面板里也没有终端时收起。
    pub(in crate::app) fn after_aux_tab_closed(&mut self, dock: Dock) {
        self.after_aux_tab_closed_with_focus(dock, true);
    }

    /// 同 [`Self::after_aux_tab_closed`]；`focus_next` 为假时切到剩余辅助标签但不抢占键盘焦点。
    fn after_aux_tab_closed_with_focus(&mut self, dock: Dock, focus_next: bool) {
        if self.shown_aux_tab_in(dock).is_some() {
            return;
        }
        if let Some(&next) = self.aux_tabs_in(dock).last() {
            self.show_aux_tab_with_focus(next, focus_next);
            return;
        }
        // 焦点所在的辅助标签已不再显示时交还编辑区。
        let left = match self.focus {
            Focus::Outline => !self.outline_tab_shown(),
            _ => self.focus_in_docked_search() && !self.docked_search_shown(),
        };
        if left {
            self.focus = Focus::Editor;
        }
        self.leave_dock(dock);
        self.relayout();
        self.reconcile_aux_focus();
        self.request_redraw();
    }

    /// 正在拖动的辅助标签 `tab` 在 (`x`, `y`) 松开时放到哪里，以及标出落点的区域；不能放或放回
    /// 原处时返回 `None`。辅助栏开着时落点是整个面板，收着时是编辑区靠那一侧的一条。
    pub(crate) fn aux_drop_at(&self, tab: AuxTab, x: f32, y: f32) -> Option<(AuxDrop, Rect)> {
        let here = self.aux_tab_right(tab);
        let editor = self.layout.editor;
        let found = Dock::ALL.into_iter().find_map(|dock| {
            let card = self.terminal_dock_card(dock);
            (card.w > 0.0 && card.h > 0.0 && card.contains(x, y))
                .then(|| (self.dock_right(dock), card))
        });
        let (right, area) = found.or_else(|| {
            if !editor.contains(x, y) {
                return None;
            }
            if x > editor.right() - DROP_EDGE {
                let strip = Rect::new(editor.right() - DROP_EDGE, editor.y, DROP_EDGE, editor.h);
                Some((true, strip))
            } else if y > editor.bottom() - DROP_EDGE {
                let strip = Rect::new(editor.x, editor.bottom() - DROP_EDGE, editor.w, DROP_EDGE);
                Some((false, strip))
            } else {
                None
            }
        })?;
        (here != right).then_some((AuxDrop::Panel(right), area))
    }

    /// 把拖动的辅助标签 `tab` 放到 `drop`。
    pub(in crate::app) fn drop_aux_tab(&mut self, tab: AuxTab, drop: AuxDrop) {
        let AuxDrop::Panel(right) = drop;
        self.move_aux_tab(tab, right);
    }

    /// 正在拖出的辅助标签：拖出了一段距离时返回它。
    pub(crate) fn dragged_aux_tab(&self) -> Option<AuxTab> {
        match self.pointer.drag {
            crate::app::Drag::AuxTab {
                tab, moving: true, ..
            } => Some(tab),
            _ => None,
        }
    }
}
