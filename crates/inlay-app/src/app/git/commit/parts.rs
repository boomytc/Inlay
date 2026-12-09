//! 提交视图的布局：标题行、多仓库按需切换条、提交区、更改列表、提交历史、工作树、储藏与上一次提交。

use super::*;

/// 提交区的按钮：提交、下拉箭头和「生成提交信息」（没有时为 `None`）。
type CardButtons = (Rect, Rect, Option<Rect>);

impl App {
    /// 计算提交视图的布局。
    ///
    /// 自上而下依次为标题行、多仓库按需切换条（仅多仓库且未展开全部仓库时）、说明条（有进行中的操作时）、置顶的提交区（输入框、全宽
    /// 「✓ 提交 | ⌄」按钮及按需显示的辅助行）、改动列表、提交历史、工作树、储藏和尚未推送的
    /// 上一次提交。
    pub(crate) fn commit_parts(&self) -> CommitParts {
        let s = self.layout.sidebar;
        let panel = Rect::new(s.x, TOP_BAR_END, s.w, (s.bottom() - TOP_BAR_END).max(0.0));
        let header = Rect::new(panel.x, panel.y, panel.w, SIDEBAR_HEADER);
        let tool = |i: usize| {
            let x = header.right() - 8.0 - (5 - i) as f32 * TOOL;
            Rect::new(x, header.y + (header.h - TOOL) / 2.0, TOOL, TOOL)
        };
        let tools = [
            (tool(0), CommitTarget::ToggleLayout),
            (tool(1), CommitTarget::CollapseAll),
            (tool(2), CommitTarget::Log),
            (tool(3), CommitTarget::Refresh),
            (tool(4), CommitTarget::More),
        ];
        let inner_x = panel.x + MARGIN;
        let inner_w = (panel.w - 2.0 * MARGIN).max(0.0);
        let inner = Rect::new(inner_x, header.bottom(), inner_w, 0.0);

        // 仅在工作区包含多个仓库且未开启「显示全部仓库」时按需显示仓库切换条；单仓库不占高度。
        let location = (self.git.root.is_some()
            && self.git.repositories.len() >= 2
            && !self.commit_shows_others())
        .then(|| Rect::new(inner_x, header.bottom(), inner_w, CONTEXT_ROW));
        let top_after_header = location.map_or(header.bottom() + SIDEBAR_FIRST, |loc| {
            loc.bottom() + SIDEBAR_GAP
        });
        let banner = (self.commit_banner_height() > 0.0).then(|| {
            let rect = Rect::new(inner_x, top_after_header, inner_w, BANNER_H);
            let w = BANNER_ABORT_W.min(rect.w);
            let abort = Rect::new(rect.right() - 2.0 - w, rect.y + 2.0, w, rect.h - 4.0);
            (rect, abort)
        });
        let compose_top = banner.map_or(top_after_header, |(rect, _)| rect.bottom() + SIDEBAR_GAP);

        // 「上一次提交」在视图的最底部，栏内上下各留 4；显示、隐藏的过渡中按露出的高度计算。
        let undo_share = self.git.commit.undo.share(self.commit_undoable().is_some());
        let undo = (undo_share > 0.0).then(|| {
            let h = UNDO_H * undo_share;
            let bar = Rect::new(panel.x, panel.bottom() - h, panel.w, h);
            // 「⋯」比标题行的工具按钮小，中心和它们对齐，从上到下是一列。
            let h = UNDO_H - 8.0;
            let more = Rect::new(inner_x + inner_w - (TOOL + h) / 2.0, bar.y + 4.0, h, h);
            let w = self.git.commit.labels.undo + 2.0 * UNDO_PAD;
            let undo = Rect::new(more.x - BUTTON_GAP - w, more.y, w, h);
            (bar, undo, more)
        });
        let bottom_edge = undo.map_or(panel.bottom(), |(bar, ..)| bar.y);

        // 提交区置顶：紧接在标题行（或按需出现的多仓库切换条、说明条）下方。
        let (card, message, message_settled, amend, buttons) = if self.commit_compose_shown() {
            let avail_h = (bottom_edge - compose_top).max(0.0);
            self.commit_card_parts(compose_top, avail_h, inner_x, inner_w)
        } else {
            Default::default()
        };
        let (commit, commit_menu, generate) = buttons;

        let list_y = card.map_or(
            banner.map_or(
                location.map_or(header.bottom() + SIDEBAR_LIST_GAP, |loc| {
                    loc.bottom() + SIDEBAR_LIST_GAP
                }),
                |(rect, _)| rect.bottom() + SIDEBAR_LIST_GAP,
            ),
            |c| c.bottom() + SIDEBAR_GAP,
        );
        // 储藏、工作树、提交历史依次贴在底边（或「上一次提交」栏）上方，中间没有间隔。
        let h = self.stash_section_height();
        let stashes = (h > 0.0).then(|| Rect::new(panel.x, bottom_edge - h, panel.w, h));
        let h = self.worktree_section_height();
        let bottom = stashes.map_or(bottom_edge, |rect| rect.y);
        let worktrees = (h > 0.0).then(|| Rect::new(panel.x, bottom - h, panel.w, h));
        // 侧栏较矮时提交历史先让出高度：给改动列表留足 `HISTORY_LIST_KEEP`，组内露出的行变少
        // （可以滚动）；连标题都放不下时不显示。
        let bottom = worktrees.or(stashes).map_or(bottom_edge, |rect| rect.y);
        let room = bottom - list_y - HISTORY_LIST_KEEP;
        let h = self.history_section_height().min(room);
        let history =
            (h > 0.0 && room >= DRAWER_CLOSED).then(|| Rect::new(panel.x, bottom - h, panel.w, h));
        let list_end = (history.or(worktrees).or(stashes)).map_or(bottom_edge, |rect| rect.y);
        let list = Rect::new(panel.x, list_y, panel.w, (list_end - list_y).max(0.0));
        CommitParts {
            header,
            tools,
            location,
            inner,
            banner,
            card,
            message,
            message_settled,
            amend,
            commit,
            commit_menu,
            generate,
            undo,
            stashes,
            worktrees,
            history,
            list,
        }
    }

    /// 置顶提交区的各部分：包围框、提交信息框（当前的和过渡结束后的）、辅助行和按钮。
    ///
    /// 自上而下是提交信息框（1 至 10 行，右上角内置 AI 生成按钮）、全宽「✓ 提交 | ⌄」拆分按钮，
    /// 以及按需出现的辅助行（「修改上次提交」或格式提示）。
    fn commit_card_parts(
        &self,
        compose_top: f32,
        avail_h: f32,
        inner_x: f32,
        inner_w: f32,
    ) -> (Option<Rect>, Rect, Rect, Option<Rect>, CardButtons) {
        let settled_h = self.commit_message_target(avail_h);
        let message_h = self
            .git
            .commit
            .message_motion
            .map_or(settled_h, crate::app::animation::Spring::value);
        let message = Rect::new(inner_x, compose_top, inner_w, message_h);
        let message_settled = Rect::new(inner_x, compose_top, inner_w, settled_h);
        let generate = (self.commit_generation_on() && inner_w >= 64.0).then(|| {
            Rect::new(
                message.right() - GENERATE_INSET - GENERATE_SIZE,
                message.y + GENERATE_INSET,
                GENERATE_SIZE,
                GENERATE_SIZE,
            )
        });
        let btn_y = message.bottom() + FOOTER_GAP;
        let menu_w = BUTTON_MENU_W.min(inner_w);
        let commit_menu = Rect::new(inner_x + inner_w - menu_w, btn_y, menu_w, FOOTER_H);
        let commit = Rect::new(inner_x, btn_y, (inner_w - menu_w).max(0.0), FOOTER_H);

        let show_amend = self.git.commit.amend || self.git.commit.into.is_some();
        let aux_y = btn_y + FOOTER_H + AMEND_TOP;
        let amend = show_amend.then(|| {
            Rect::new(
                inner_x - 1.0,
                aux_y,
                self.git.commit.labels.amend.min(inner_w + 1.0),
                AMEND_H,
            )
        });
        let card_bottom = if show_amend {
            aux_y + AMEND_H
        } else {
            btn_y + FOOTER_H
        };
        let card = Some(Rect::new(
            inner_x,
            compose_top,
            inner_w,
            (card_bottom - compose_top).max(0.0),
        ));
        (
            card,
            message,
            message_settled,
            amend,
            (commit, commit_menu, generate),
        )
    }
}
