//! 停靠面板的可见性、动画和焦点。

use super::*;
use crate::theme::ISLAND_GAP;

/// 终端面板相对于 `terminal.position` 所指定默认位置的归属。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dock {
    /// 停靠在默认位置的面板。
    #[default]
    Primary,
    /// 停靠在默认位置另一侧的面板。
    Other,
}

impl Dock {
    /// 两个停靠面板，按默认面板在前的顺序排列。
    pub(crate) const ALL: [Self; 2] = [Self::Primary, Self::Other];

    /// 返回另一侧的停靠面板。
    pub(crate) fn opposite(self) -> Self {
        match self {
            Self::Primary => Self::Other,
            Self::Other => Self::Primary,
        }
    }
}

/// 一个停靠面板的展开状态、最大化状态及其动画。
#[derive(Default)]
pub(crate) struct DockState {
    /// 面板开着。
    pub open: bool,
    /// 最大化（⌘⇧↩）：面板铺满编辑区一栏，编辑区和另一侧面板不占地方。随现场保存。
    pub maximized: bool,
    /// 出现、收起、换位置的动画。
    pub motion: Option<PanelMotion>,
    /// 最大化、还原的过渡：面板在平常的大小和整栏之间伸缩。
    pub grow: Option<crate::app::animation::Spring>,
}

impl DockState {
    /// 终端面板铺满编辑区一栏的程度：0 是平常的大小，1 是铺满。最大化、还原时随弹簧过渡。
    pub(in crate::app) fn fill(&self) -> f32 {
        self.grow.map_or(
            if self.maximized { 1.0 } else { 0.0 },
            crate::app::animation::Spring::value,
        )
    }
}

impl TerminalPanel {
    /// 读取指定面板的展开、最大化和动画状态。
    pub(crate) fn dock(&self, dock: Dock) -> &DockState {
        match dock {
            Dock::Primary => &self.primary,
            Dock::Other => &self.other,
        }
    }

    /// 返回指定面板状态的可变引用。
    pub(in crate::app) fn dock_mut(&mut self, dock: Dock) -> &mut DockState {
        match dock {
            Dock::Primary => &mut self.primary,
            Dock::Other => &mut self.other,
        }
    }

    /// 正在最大化、还原或以最大尺寸滑出的面板暂时独占编辑区一栏。
    pub(in crate::app) fn fullscreen_dock(&self) -> Option<Dock> {
        Dock::ALL.into_iter().find(|&dock| {
            let state = self.dock(dock);
            (state.open || state.motion.is_some()) && (state.maximized || state.grow.is_some())
        })
    }

    /// 面板是否展开且未被占满编辑区一栏的另一侧面板隐藏。
    pub(in crate::app) fn dock_visible(&self, dock: Dock) -> bool {
        self.dock(dock).open && self.fullscreen_dock().is_none_or(|full| full == dock)
    }
}

impl App {
    /// 状态栏是否有另一侧面板的开关：该面板中有终端（终端模块开着时），或者放着除大纲以外的
    /// 辅助标签。大纲是另一侧面板唯一内容时由独立的大纲按钮控制，避免出现功能重复的开关。
    pub(crate) fn other_terminal_button(&self) -> bool {
        (self.terminal_enabled() && self.terminal.dock_has_tabs(Dock::Other))
            || self
                .aux_tabs_in(Dock::Other)
                .iter()
                .any(|&tab| tab != crate::app::AuxTab::Outline)
    }

    /// 是否把默认面板放在编辑区右边（`terminal.position` 为 `"right"`）。
    pub(crate) fn terminal_right(&self) -> bool {
        self.config.terminal_right == Some(true)
    }

    /// 指定面板的停靠位置是否在编辑区右边。
    pub(crate) fn dock_right(&self, dock: Dock) -> bool {
        self.terminal_right() ^ (dock == Dock::Other)
    }

    /// 当前停靠栏是否属于右侧面板。编辑器终端沿用默认面板的拆分方向。
    pub(crate) fn terminal_group_right(&self) -> bool {
        self.dock_right(self.terminal.group_dock(self.terminal.group_at))
    }

    /// 返回指定停靠面板的卡片，包含标签栏。未排入布局时为空矩形。
    pub(crate) fn terminal_dock_card(&self, dock: Dock) -> Rect {
        match dock {
            Dock::Primary => self.layout.terminal,
            Dock::Other => self.layout.other_terminal,
        }
    }

    /// 返回正在用的一栏所对应的停靠面板卡片。
    pub(crate) fn active_terminal_dock_card(&self) -> Rect {
        self.terminal_dock_card(self.terminal.group_dock(self.terminal.group_at))
    }

    /// 指定停靠面板当前是否实际可见（已打开且排出了正宽高）。
    pub(crate) fn terminal_dock_shown(&self, dock: Dock) -> bool {
        let card = self.terminal_dock_card(dock);
        self.terminal.dock(dock).open && card.w > 0.0 && card.h > 0.0
    }

    /// 当前窗口尺寸下是否放得下指定停靠面板（与 `App::place_terminal_dock` 同口径，不受打开动画
    /// 瞬时展开进度或上下分屏窗格坐标影响）。
    pub(crate) fn terminal_dock_fits(&self, dock: Dock) -> bool {
        if self.terminal.dock(dock).maximized {
            return true;
        }
        let l = &self.layout;
        if self.dock_right(dock) {
            let col_w = if l.column.w > 0.0 {
                l.column.w
            } else {
                l.editor.w
            };
            col_w - EDITOR_MIN_WIDTH - ISLAND_GAP >= MIN_WIDTH
        } else {
            let room = if l.column.h > 0.0 {
                (l.column.h - crate::theme::TOP_BAR).max(0.0) - EDITOR_MIN - ISLAND_GAP
            } else {
                let bottom = l.status.y.max(0.0);
                (bottom - l.top_bar.bottom()).max(0.0) - EDITOR_MIN - ISLAND_GAP
            };
            room >= MIN_HEIGHT
        }
    }

    /// 指定停靠面板的分隔条是否正被悬停或拖动。
    pub(crate) fn terminal_divider_active(&self, dock: Dock) -> bool {
        self.pointer.hover == crate::app::Hover::TerminalDivider(dock)
            || matches!(
                self.pointer.drag,
                crate::app::Drag::TerminalDivider { dock: d, .. } if d == dock
            )
    }

    /// 双击终端分隔条后恢复默认尺寸（右侧恢复默认宽度，底部恢复默认高度）。
    pub(in crate::app) fn reset_terminal_dock_size(&mut self, dock: Dock) {
        let state = self.terminal.dock_mut(dock);
        state.maximized = false;
        state.grow = None;
        if self.dock_right(dock) {
            self.terminal.width = DEFAULT_WIDTH;
        } else {
            self.terminal.height = DEFAULT_HEIGHT;
        }
        self.relayout();
        self.request_redraw();
    }

    /// 返回卡片包含逻辑坐标 `(x, y)` 的停靠面板，未命中时为 `None`。
    pub(in crate::app) fn terminal_dock_at(&self, x: f32, y: f32) -> Option<Dock> {
        Dock::ALL
            .into_iter()
            .find(|&dock| self.terminal_dock_card(dock).contains(x, y))
    }

    /// 网格放得下几列几行，以及像素尺寸（物理像素，程序查询时回答它）。
    pub(in crate::app) fn terminal_size(&self) -> Size {
        self.grid_size(self.terminal_content_card())
    }

    /// 内容范围为 `card` 的终端网格放得下几列几行，以及像素尺寸（见 [`Self::terminal_size`]）。
    pub(in crate::app) fn grid_size(&self, card: Rect) -> Size {
        let grid = grid_rect(card, self.fonts.terminal_line_height);
        let cols = (grid.w / self.metrics.terminal_cell).floor().max(2.0);
        let rows = (grid.h / self.fonts.terminal_line_height).floor().max(1.0);
        let scale = self
            .frame
            .renderer
            .as_ref()
            .map_or(1.0, |renderer| renderer.scale());
        Size {
            cols: cols.min(f32::from(u16::MAX)) as u16,
            rows: rows.min(f32::from(u16::MAX)) as u16,
            width: (cols * self.metrics.terminal_cell * scale) as u16,
            height: (rows * self.fonts.terminal_line_height * scale) as u16,
        }
    }

    /// 正在用的一栏的网格放不下一整行的零头（见 [`grid_slack`]）。
    pub(super) fn terminal_slack(&self) -> f32 {
        let card = self.terminal_group_card_in(self.active_terminal_dock_card());
        grid_slack(card, self.fonts.terminal_line_height)
    }

    /// 按各可见栏的网格尺寸启动终端，避免用另一侧面板的尺寸绘制第一屏。
    pub(super) fn terminal_spawn_geometry(&mut self) -> Vec<Option<(Size, f32)>> {
        (0..self.terminal.group_count())
            .map(|at| {
                self.terminal.group_shown(at).then(|| {
                    self.with_terminal_group(at, |app| (app.terminal_size(), app.terminal_slack()))
                })
            })
            .collect()
    }

    fn panel_unit_spring(
        &mut self,
        from: f32,
        to: f32,
        preset: crate::app::animation::SpringPreset,
    ) -> Option<crate::app::animation::Spring> {
        #[cfg(test)]
        if let Some(at) = self.terminal.frozen {
            return Some(crate::app::animation::Spring::stopped_unit(
                from, to, preset, at,
            ));
        }
        self.unit_spring(from, to, preset)
    }

    /// 显示或收起默认面板，带动画。收起时，面板内的焦点回到编辑区。
    ///
    /// 只改面板，不新建、不关标签。
    pub(in crate::app) fn set_terminal_open(&mut self, open: bool) {
        self.set_dock_open(Dock::Primary, open);
    }

    /// 显示或收起指定面板，带动画。收起时，面板内的焦点回到编辑区。
    ///
    /// 只改面板，不新建、不关标签。
    pub(in crate::app) fn set_dock_open(&mut self, dock: Dock, open: bool) {
        if open {
            // 同底互斥：打开底部终端面板时自动隐藏底部 Git 面板；打开右侧终端面板时
            // 允许与 Git 面板并存，但若 Git 面板最大化着则先还原以免遮挡。
            if !self.dock_right(dock) && self.git.panel.open {
                self.dismiss_git_panel_for_bottom_dock();
            } else if self.git.panel.full {
                self.restore_git_panel_full();
            }
        }
        if open == self.terminal.dock(dock).open {
            return;
        }
        self.forget_suspended_pin_in(dock);
        // 换位置动画的前半段仍在原处收起默认面板，该处也是另一侧面板的目标位置。
        // 展开另一侧面板前结束换位置动画，使两个面板在各自的位置上显示。
        if open
            && dock == Dock::Other
            && self
                .terminal
                .primary
                .motion
                .is_some_and(|motion| motion.moved)
        {
            self.terminal.primary.motion = None;
        }
        let from = self.dock_shown(dock).0;
        let selected =
            !self.terminal_in_editor() && self.terminal.group_dock(self.terminal.group_at) == dock;
        let aux_focus = self.focus_in_docked_search()
            || (self.focus == Focus::Outline
                && self.aux_tab_dock(crate::app::AuxTab::Outline) == dock);
        if !open && self.shown_aux_tab_in(dock).is_some() && aux_focus {
            self.focus = Focus::Editor;
        }
        self.terminal.dock_mut(dock).open = open;
        if open {
            // 打开时各栏正在看的标签就在眼前，它们的未读点不需要保留。
            let t = &mut self.terminal;
            if t.dock_visible(dock) {
                if selected && let Some(tab) = t.tab_mut() {
                    tab.mark_seen();
                }
                for (at, group) in t.groups.iter_mut().enumerate() {
                    if at != t.group_at
                        && group.dock == dock
                        && group.editor.is_none()
                        && let Some(tab) = group.tabs.get_mut(group.active)
                    {
                        tab.mark_seen();
                    }
                }
            }
            if selected {
                self.drop_other_tab_state();
            }
        } else if selected {
            self.finish_terminal_rename(true);
            if self.focus.in_terminal() {
                self.blur_terminal_tab();
                self.focus = Focus::Editor;
            }
        }
        if !open {
            self.reconcile_aux_focus();
        }
        let target = if open { 1.0 } else { 0.0 };
        self.terminal.dock_mut(dock).motion = self
            .panel_unit_spring(from, target, crate::app::animation::SpringPreset::Layout)
            .map(|spring| PanelMotion {
                moved: false,
                spring,
            });
    }

    /// 状态栏上的终端按钮和 ⌘J：默认面板开着就收起，收起时就打开（没有标签时开一个）。
    ///
    /// 与焦点位置无关，收起时焦点在面板外的留在原处。
    pub(in crate::app) fn click_terminal_button(&mut self) {
        if self.terminal.primary.open && self.terminal_dock_fits(Dock::Primary) {
            self.set_terminal_open(false);
        } else {
            self.open_terminal_panel();
            if !self.terminal_dock_fits(Dock::Primary) {
                self.flash(inlay_i18n::t!("workspace-panel-too-small"));
            }
        }
        self.reset_blink();
        self.relayout();
        self.reconcile_aux_focus();
        self.request_redraw();
    }

    /// 切换另一侧面板并在展开后恢复该处内容（终端或辅助标签）。
    pub(in crate::app) fn toggle_other_terminal_dock(&mut self) {
        if self.terminal.other.open && self.terminal_dock_fits(Dock::Other) {
            self.set_dock_open(Dock::Other, false);
        } else if self.terminal.dock_has_tabs(Dock::Other) || self.has_aux_tabs_in(Dock::Other) {
            if let Some(tab) = self.active_aux_tab_in(Dock::Other) {
                self.show_aux_tab_with_focus(tab, false);
            } else if self.terminal.dock_has_tabs(Dock::Other) {
                self.reveal_terminal_dock(Dock::Other);
                self.set_dock_open(Dock::Other, true);
                if self.dock_right(Dock::Other) {
                    if self.terminal.width <= 0.0 {
                        self.terminal.width = DEFAULT_WIDTH;
                    }
                } else if self.terminal.height <= 0.0 {
                    self.terminal.height = DEFAULT_HEIGHT;
                }
            } else if let Some(&tab) = self.aux_tabs_in(Dock::Other).last() {
                self.show_aux_tab_with_focus(tab, false);
            }
            if !self.terminal_dock_fits(Dock::Other) {
                self.flash(inlay_i18n::t!("workspace-panel-too-small"));
            }
        }
        self.reset_blink();
        self.relayout();
        self.reconcile_aux_focus();
        self.request_redraw();
    }

    /// 面板 `dock` 里有东西可显示：终端（含等着建的和排队的运行）、辅助标签，或者是拖动时临时
    /// 展开的默认面板。空的面板不应开着，见 [`Self::collapse_empty_docks`]。
    pub(in crate::app) fn dock_in_use(&self, dock: Dock) -> bool {
        let t = &self.terminal;
        t.dock_has_tabs(dock)
            || self.has_aux_tabs_in(dock)
            || (dock == Dock::Primary && t.drag_opened)
    }

    /// 收起空了的面板（见 [`Self::dock_in_use`]），清掉开着和最大化的记录，存下来也是收着；
    /// `animate` 为假时直接收好，不播动画。最后一个标签离开面板时和恢复现场之后调用。
    pub(in crate::app) fn collapse_empty_docks(&mut self, animate: bool) {
        for dock in Dock::ALL {
            if self.dock_in_use(dock) {
                continue;
            }
            self.set_dock_open(dock, false);
            let state = self.terminal.dock_mut(dock);
            state.maximized = false;
            state.grow = None;
            if !animate {
                state.motion = None;
            }
        }
    }

    /// 收起指定的停靠面板（供鼠标点击该面板标题栏上的收起按钮使用）。
    pub(in crate::app) fn collapse_dock(&mut self, dock: Dock) {
        self.set_dock_open(dock, false);
        self.reset_blink();
        self.relayout();
        self.reconcile_aux_focus();
        self.request_redraw();
    }

    /// 打开面板时让出被另一面板占用的编辑区一栏。
    pub(in crate::app) fn reveal_terminal_dock(&mut self, dock: Dock) {
        if self.terminal.fullscreen_dock() == Some(dock.opposite()) {
            let other = self.terminal.dock_mut(dock.opposite());
            other.maximized = false;
            other.grow = None;
        }
    }

    /// 将焦点放进指定面板。上一次使用的栏属于该面板时优先使用该栏，否则使用第一栏。
    pub(in crate::app) fn focus_terminal_dock(&mut self, dock: Dock) {
        if dock == Dock::Other {
            if let Some(&tab) = self.aux_tabs_in(dock).last() {
                self.show_aux_tab(tab);
            }
            return;
        }
        self.hide_aux_tab(dock);
        if let Some(at) = self.terminal.last_dock_group(dock) {
            self.focus_terminal_group(at);
        }
        self.focus = Focus::Terminal;
        self.terminal_activated();
    }

    /// 面板露出的比例（0 到 1）和动画中所在的一侧（在右边为真）。
    pub(in crate::app) fn dock_shown(&self, dock: Dock) -> (f32, bool) {
        let right = self.dock_right(dock);
        let state = self.terminal.dock(dock);
        let target = if state.open { 1.0 } else { 0.0 };
        let Some(motion) = state.motion else {
            return (target, right);
        };
        if !motion.moved {
            return (motion.spring.value(), right);
        }
        let t = motion.spring.value() * 2.0;
        if t < 1.0 {
            (1.0 - t, !right)
        } else {
            (t - 1.0, right)
        }
    }

    /// 返回面板命令的目标：焦点所在的停靠面板（含终端、大纲与停靠搜索结果）、占满编辑区一栏的
    /// 面板或默认面板。
    pub(crate) fn terminal_action_dock(&self) -> Dock {
        if self.focus == Focus::Outline && self.outline_tab_shown() {
            self.aux_tab_dock(crate::app::AuxTab::Outline)
        } else if self.focus_in_docked_search() && self.docked_search_shown() {
            self.aux_tab_dock(crate::app::AuxTab::Result(self.search_dialog.pinned))
        } else if self.focus.in_terminal() && !self.terminal_in_editor() {
            self.terminal.group_dock(self.terminal.group_at)
        } else {
            self.terminal.fullscreen_dock().unwrap_or(Dock::Primary)
        }
    }

    /// 最大化或还原焦点所在的面板（⌘⇧↩）。
    pub(in crate::app) fn toggle_terminal_maximized(&mut self) {
        let dock = self.terminal_action_dock();
        self.toggle_dock_maximized(dock);
    }

    /// 最大化或还原指定停靠面板 `dock`。
    ///
    /// 面板必须存在可显示的激活内容（或可激活的辅助标签 / 启用终端时的默认面板）才允许最大化；
    /// 没有任何可显示内容的空白面板禁止最大化，终端模块禁用时也不会意外启动终端。
    pub(in crate::app) fn toggle_dock_maximized(&mut self, dock: Dock) {
        self.reconcile_aux_docks(None);
        if !self.terminal.dock(dock).open {
            if let Some(tab) = self
                .active_aux_tab_in(dock)
                .or_else(|| self.aux_tabs_in(dock).last().copied())
            {
                self.terminal.dock_mut(dock).maximized = true;
                self.show_aux_tab_with_focus(tab, true);
            } else if dock == Dock::Primary && self.terminal_enabled() {
                self.terminal.primary.maximized = true;
                self.open_terminal_panel();
            } else {
                return;
            }
        } else {
            let maximized = !self.terminal.dock(dock).maximized;
            if maximized && !self.dock_has_active_content(dock) {
                return;
            }
            self.set_terminal_maximized(dock, maximized);
            if maximized {
                self.focus_maximized_dock(dock);
            }
        }
        self.reset_blink();
        self.relayout();
        self.reconcile_aux_docks(None);
        self.request_redraw();
    }

    /// 最大化面板 `dock` 后焦点放进其中：正显示辅助标签时放进它（结果列表或大纲），标签不换成
    /// 终端；没有辅助标签且存在终端标签时聚焦终端。
    pub(in crate::app) fn focus_maximized_dock(&mut self, dock: Dock) {
        match self.shown_aux_tab_in(dock) {
            Some(crate::app::AuxTab::Result(_)) => self.focus = Focus::SearchDock,
            Some(crate::app::AuxTab::Outline) => self.focus = Focus::Outline,
            None if self.terminal.dock_has_tabs(dock) => self.focus_terminal_dock(dock),
            None => {}
        }
    }

    /// 设置最大化状态并开始过渡：面板在平常大小和整栏之间伸缩，方向由 `maximized` 决定。
    ///
    /// 上一段过渡还没走完时（例如拖动时吸附又松开）从当前的位置往回走。
    pub(in crate::app) fn set_terminal_maximized(&mut self, dock: Dock, maximized: bool) {
        if maximized {
            self.reveal_terminal_dock(dock);
        }
        if self.terminal.dock(dock).maximized != maximized {
            let to = if maximized { 1.0 } else { 0.0 };
            let grow = match self.terminal.dock(dock).grow.filter(|s| !s.done()) {
                Some(prev) => Some(prev.retarget(to)),
                None => self.panel_unit_spring(
                    1.0 - to,
                    to,
                    crate::app::animation::SpringPreset::Layout,
                ),
            };
            let state = self.terminal.dock_mut(dock);
            state.maximized = maximized;
            state.grow = grow;
        }
    }

    /// 要在编辑区里打开或切换文件：面板最大化着时先还原，让出编辑区。
    pub(in crate::app) fn make_room_for_editor(&mut self) {
        if let Some(dock) = self.terminal.fullscreen_dock() {
            self.set_terminal_maximized(dock, false);
        }
        self.restore_git_panel_full();
    }

    /// 切换默认面板的位置（编辑区右边或下面），写回配置文件并重新排版（见
    /// [`Self::apply_terminal_position_change`]）。
    pub(in crate::app) fn toggle_terminal_position(&mut self) {
        let snapshot = self.terminal_position_snapshot();
        self.config.terminal_right = Some(!self.terminal_right());
        self.save_config();
        self.apply_terminal_position_change(snapshot);
        self.relayout();
        self.reconcile_aux_focus();
        self.request_redraw();
    }

    /// 记录切换 `terminal.position` 前的面板与辅助标签可见状态，供切换后重建正确的停靠面板。
    pub(in crate::app) fn terminal_position_snapshot(&self) -> TerminalPositionSnapshot {
        TerminalPositionSnapshot {
            primary_had_terminal: self.terminal.dock_has_tabs(Dock::Primary),
            primary_was_open: self.terminal.primary.open,
            outline_was_visible: self.outline_tab_shown(),
            result_was_visible: self.docked_search_shown(),
        }
    }

    /// 在 `config.terminal_right` 变更后同步辅助栏：终端跟随默认面板移动，大纲和搜索结果保留各自的
    /// 物理停靠侧并在需要时保持展开，变空的面板自动收起。
    pub(in crate::app) fn apply_terminal_position_change(
        &mut self,
        snapshot: TerminalPositionSnapshot,
    ) {
        // 先恢复原本可见的辅助标签到各自物理侧对应的新 `Dock`，避免先收起时丢失展开态。
        if snapshot.outline_was_visible && self.outline_open() {
            let dock = self.aux_tab_dock(crate::app::AuxTab::Outline);
            self.hide_aux_tab(dock);
            self.panels.outline.in_panel = true;
            self.ensure_terminal_dock_group(dock);
            self.set_dock_open(dock, true);
            self.ensure_dock_size(dock);
        }
        if snapshot.result_was_visible
            && (self.search_dialog.docked || self.search_dialog.pinned.is_some())
        {
            let tab = crate::app::AuxTab::Result(self.search_dialog.pinned);
            let dock = self.aux_tab_dock(tab);
            if !snapshot.outline_was_visible
                || self.aux_tab_dock(crate::app::AuxTab::Outline) != dock
            {
                self.hide_aux_tab(dock);
                self.search_dialog.in_panel = true;
                self.ensure_terminal_dock_group(dock);
                self.set_dock_open(dock, true);
                self.ensure_dock_size(dock);
            }
        }
        // 兜底维持单辅助栏最多一个激活辅助标签（覆盖未显示辅助标签与搜索结果落到同栏的情形）。
        if self.outline_open()
            && self.panels.outline.in_panel
            && (self.search_dialog.docked || self.search_dialog.pinned.is_some())
            && self.search_dialog.in_panel
            && self.aux_tab_dock(crate::app::AuxTab::Outline)
                == self.aux_tab_dock(crate::app::AuxTab::Result(self.search_dialog.pinned))
        {
            if snapshot.outline_was_visible {
                self.search_dialog.in_panel = false;
            } else {
                self.panels.outline.in_panel = false;
            }
        }
        // 原来仅承载辅助标签的面板移走后不再留空展开；若另一侧无可见内容则保持收起。
        let outline_dock = self
            .outline_open()
            .then(|| self.aux_tab_dock(crate::app::AuxTab::Outline));
        let result_dock = (self.search_dialog.docked || self.search_dialog.pinned.is_some())
            .then(|| self.aux_tab_dock(crate::app::AuxTab::Result(self.search_dialog.pinned)));
        for dock in Dock::ALL {
            let keep_terminal =
                dock == Dock::Primary && snapshot.primary_was_open && snapshot.primary_had_terminal;
            let keep_outline = snapshot.outline_was_visible && outline_dock == Some(dock);
            let keep_result = snapshot.result_was_visible && result_dock == Some(dock);
            if !keep_terminal && !keep_outline && !keep_result && self.terminal.dock(dock).open {
                self.set_dock_open(dock, false);
                self.terminal.dock_mut(dock).motion = None;
            }
        }
        self.collapse_empty_docks(false);
        if snapshot.primary_was_open && snapshot.primary_had_terminal && self.terminal.primary.open
        {
            if !self.dock_right(Dock::Primary) && self.git.panel.open {
                self.dismiss_git_panel_for_bottom_dock();
            }
            self.terminal.primary.motion = self
                .panel_unit_spring(0.0, 1.0, crate::app::animation::SpringPreset::Layout)
                .map(|spring| PanelMotion {
                    moved: true,
                    spring,
                });
        }
        self.reconcile_aux_focus();
    }

    fn ensure_dock_size(&mut self, dock: Dock) {
        if self.dock_right(dock) {
            if self.terminal.width <= 0.0 {
                self.terminal.width = DEFAULT_WIDTH;
            }
        } else if self.terminal.height <= 0.0 {
            self.terminal.height = DEFAULT_HEIGHT;
        }
    }
}

/// 切换 `terminal.position` 前的面板与辅助标签可见快照。
#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct TerminalPositionSnapshot {
    primary_had_terminal: bool,
    primary_was_open: bool,
    outline_was_visible: bool,
    result_was_visible: bool,
}
