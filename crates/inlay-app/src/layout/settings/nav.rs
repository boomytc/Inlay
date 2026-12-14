//! 设置浮层左侧的分类栏：顶部固定的搜索框、快捷筛选与配置文件入口，以及其下方可以单独滚动的分类列表。

use super::*;

/// 搜索框下方快捷工具行的高度（逻辑像素）。
const NAV_TOOL_H: f32 = 24.0;
/// 快捷工具行与搜索框之间的间距（逻辑像素）。
const NAV_TOOL_GAP: f32 = 6.0;

/// 分类栏中各部分的位置。
pub(super) struct NavParts {
    /// 顶部的搜索框，与右侧标题行垂直居中对齐。
    pub(super) search: Rect,
    /// 「已修改 (N)」筛选切换按钮。
    pub(super) modified_filter: Rect,
    /// 「打开配置文件」直达按钮。
    pub(super) open_config: Rect,
    /// 分类列表可滚动的区域，在搜索框与快捷工具行下方。
    pub(super) list: Rect,
    /// 限制到有效范围内的滚动量。
    pub(super) scroll: f32,
    /// 最大滚动量；分类放得下时为 0。
    pub(super) max_scroll: f32,
    /// 各分类及其位置（已减去滚动量）。
    pub(super) pages: Vec<(SettingsPage, Rect)>,
}

impl NavParts {
    /// 计算分类栏 `nav` 中各部分的位置：列表滚动到 `scroll`，`config_label_w` 为配置文件按钮文字宽度，
    /// `share` 返回每一页的显示比例（模块开关时按比例收放，为 0 时不列出）。
    pub(super) fn compute(
        nav: Rect,
        scroll: f32,
        config_label_w: f32,
        share: impl Fn(SettingsPage) -> f32,
    ) -> Self {
        let row_w = (nav.w - 16.0).max(0.0);
        let search = Rect::new(
            nav.x + 8.0,
            nav.y + (SETTINGS_HEADER - SETTINGS_CONTROL_H) / 2.0,
            row_w,
            SETTINGS_CONTROL_H,
        );
        let tool_y = search.bottom() + NAV_TOOL_GAP;
        let gap = 6.0;
        let max_config_w = ((row_w - gap) * 0.44).max(0.0);
        let config_w = (config_label_w + 14.0).max(48.0).min(max_config_w).round();
        let modified_w = (row_w - gap - config_w).max(0.0);
        let modified_filter = Rect::new(search.x, tool_y, modified_w, NAV_TOOL_H);
        let open_config = Rect::new(search.right() - config_w, tool_y, config_w, NAV_TOOL_H);

        let top = (modified_filter.bottom() + 6.0).min(nav.bottom());
        let list = Rect::new(nav.x, top, nav.w, (nav.bottom() - top - 4.0).max(0.0));
        let mut y = modified_filter.bottom() + 8.0;
        let mut pages: Vec<_> = SettingsPage::ALL
            .into_iter()
            .filter_map(|page| {
                let share = share(page);
                let row = Rect::new(nav.x + 8.0, y, row_w, SETTINGS_NAV_ROW * share);
                y += (SETTINGS_NAV_ROW + SETTINGS_NAV_GAP) * share;
                (share > 0.0).then_some((page, row))
            })
            .collect();
        let max_scroll = (pages.last()).map_or(0.0, |(_, row)| {
            (row.bottom() + 4.0 - list.bottom()).max(0.0)
        });
        let scroll = scroll.clamp(0.0, max_scroll);
        // 能滚动时各项右侧让出滚动条的位置。
        let inset = if max_scroll > 0.0 {
            SCROLLBAR_HIT - 8.0
        } else {
            0.0
        };
        for (_, row) in &mut pages {
            row.y -= crate::layout::drawn_scroll(scroll);
            row.w = (row.w - inset).max(0.0);
        }
        NavParts {
            search,
            modified_filter,
            open_config,
            list,
            scroll,
            max_scroll,
            pages,
        }
    }
}
