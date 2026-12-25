//! Git 日志标签的绘制：顶部标题栏分成与分支面板、提交列表、详情一栏对齐的三段，左侧为提交
//! 列表（提交图、引用徽章、说明、作者、时间），右侧一栏为选中提交的详情（说明、作者、时间、
//! 提交号、父提交、改动的文件和增删行数）。
//!
//! 交互逻辑位于 `crate::app::git::log`。列表每个提交占一行，行高等于编辑区的行高（逻辑像素），
//! 滚动使用文档的通用逻辑；详情一栏单独滚动。

mod badges;
mod branches;
mod details;
pub(in crate::view) mod files;
mod graph;

use badges::*;
pub(in crate::view::git) use badges::{badges, badges_width, draw_badges, fit_badges};
use branches::*;
use details::*;
use files::*;
use graph::*;
pub(in crate::view::git) use graph::{GraphStyle, draw_graph_row};

use std::f32::consts::{FRAC_PI_2, PI};
use std::ops::Range;
use std::time::{SystemTime, UNIX_EPOCH};

use cpui_render::{Font, Stroke};
use inlay_core::graph::GraphRow;
use inlay_git::log::LogView;
use inlay_git::{BranchScope, Change, Commit, Ref};
use inlay_i18n::t;

use crate::app::Focus;
use crate::app::git::log::{
    AUTHOR_PAD, LOG_FILTER_GAP, LOG_LIST_PAD, LogColumn, LogParts, LogPill, LogTarget, TextRun,
    details_top, display_time, is_relative_time, list_time, log_author_width, short,
};
use crate::app::{StatusEntry, StatusRow};
use crate::icons::Direction;
use crate::keymap::{self, Action};
use crate::layout::editor_content_height;
use crate::view::workspace::sidebar::git_color;
use crate::view::*;
use inlay_editor::DocumentId;
use inlay_git::LogQuery;

/// 提交图中相邻两条车道的间距（逻辑像素）。
pub(in crate::view::git) const LANE: f32 = 12.0;
/// 提交图线条的粗细（逻辑像素）。
///
/// 取自调参：多条车道并排时仍可区分，在浅色底上走向清晰，且不比说明文字的笔画更重。
pub(in crate::view::git) const GRAPH_LINE: f32 = 1.5;
/// 换车道的线在拐弯处的圆角半径（逻辑像素）。
const CORNER: f32 = 6.0;
/// 拐弯处圆弧的折线近似段数（段）：段数越多越圆滑，绘制开销也越大。
const CORNER_STEPS: usize = 6;
/// 选中提交时，不在选中提交所在线上的线和圆点保留的不透明度（0 到 1）。
///
/// 取自调参：淡化后仍可辨认走向和颜色，同时选中的线更突出。
const GRAPH_FADED: f32 = 0.55;
/// 提交图最多绘制的车道数（条）：超出的车道压缩在最右侧，避免提交说明的可用宽度被占满。
const MAX_LANES: usize = 10;
/// 时间一列中时间左边的留白（逻辑像素），与作者一列隔开。
const DATE_PAD: f32 = 12.0;
/// 单个引用徽章的最大宽度（逻辑像素）；更长的名字从末尾截短，详情中显示全名。
const BADGE_MAX: f32 = 140.0;
/// 截短后徽章的最小宽度（逻辑像素）；更窄时无法辨认引用名，改为计入「+N」。
const BADGE_MIN: f32 = 64.0;
/// 一行中引用徽章占说明区宽度的最大比例（0 到 1）。
///
/// 多个分支、远程分支、标签指向同一提交时，说明仍保留足够的宽度；放不下的徽章合并为「+N」。
pub(in crate::view::git) const BADGE_SHARE: f32 = 0.45;
/// 相邻两个徽章之间、徽章与说明之间的间隔（逻辑像素）。
pub(in crate::view::git) const BADGE_GAP: f32 = 6.0;
/// 提交图各颜色序号对应的调色板下标。
///
/// 相邻序号的色相相差较大（蓝、绿、红、紫等），并排的车道不会使用红、橙、黄等相近色；
/// 第一种颜色（通常为主线）是蓝色。
const LANE_ORDER: [usize; 10] = [6, 3, 0, 7, 4, 1, 8, 5, 2, 9];
/// 详情一栏的左右留白（逻辑像素）。
const PAD: f32 = 18.0;
/// 详情中文件列表每行的高度（逻辑像素）。
const FILE_ROW: f32 = crate::app::git::log::LOG_FILE_ROW;

/// 绘制日志文档 `id`：编辑区的日志标签，或 Git 面板中的日志（见 `App::log_area`）。
pub(in crate::view) fn draw_log(app: &mut App, frame: &mut Frame<'_>, id: DocumentId) {
    let parts = app.log_parts();
    let lh = app.fonts.line_height;
    let Some((scroll, rows)) = app
        .log_document(id)
        .map(|doc| (drawn_scroll_line(doc.scroll_line, lh), doc.row_count()))
    else {
        return;
    };
    let first = scroll.floor().max(0.0) as usize;
    let visible = (parts.list.h / lh).ceil() as usize + 1;
    // 可见范围接近已读取的最后一个提交时，继续读取下一批。
    app.log_near_end(id, first + visible);

    let mut hits = Vec::new();
    let mut clipped = None;
    let mut long_files = Vec::new();
    let mut long_branches = Vec::new();
    let mut runs = Vec::new();
    let details_bottom;
    let branches_max;
    let shown = (app.log_document(id))
        .and_then(|d| d.panel_ref::<LogView>())
        .and_then(|view| shown_oid(app, view));
    app.note_log_details_shown(shown);
    {
        let p = &*app.palette;
        frame.surface(app.log_area(), p.editor_bg);
    }
    // 筛选输入框需要更新自身的排版状态（供点击、拖选使用），因此先单独绘制。
    app.sync_log_filter();
    let search = draw_search(app, frame, &parts);
    hits.push((search, LogTarget::Search));
    let branch_search = draw_branch_search(app, frame, &parts);
    if branch_search.w > 0.0 {
        hits.push((branch_search, LogTarget::BranchSearch));
    }
    // 「筛选」始终可达，窄栏折叠为图标。先留出它的空间，再分配活动条件。
    let room = (parts.header_limit() - (search.right() + LOG_FILTER_GAP)).max(0.0);
    let label_width =
        frame.measure(Font::ui(app.fonts.ui_small), t!("git-log-filters")) + PILL_PAD_L + PILL_TAIL;
    let mut filters_width = search.h;
    let pills = match app.log_document(id).and_then(|d| d.panel_ref::<LogView>()) {
        Some(view) => {
            // 优先保留「清除筛选」按钮与已激活筛选值，空间紧张时先压缩或让出未激活下拉。
            // `file_chip` 绘制前后各占一个 `PILL_GAP`，并预留微小浮点余量防止完整「清除筛选」误降级。
            let chip = file_chip(app, frame, &view.query).map_or(0.0, |(_, w)| w + 2.0 * PILL_GAP);
            let clear = clear_filter_width(app, frame, &view.query).map_or(0.0, |w| w + PILL_GAP);
            let budget = (room - chip - clear - PILL_GAP - 0.25).max(0.0);
            let compact = log_pills(app, frame, &view.query, (budget - filters_width).max(0.0));
            let needed = compact
                .iter()
                .map(|entry| entry.width + PILL_GAP)
                .sum::<f32>();
            if budget >= needed + label_width {
                filters_width = label_width;
            }
            compact
        }
        None => Vec::new(),
    };
    let animate = app.animate_status();
    let pills = app.git.log.pills.sync(&LogPill::ALL, pills, animate);
    fit_log_author(app, frame, id);
    fit_log_date(app, frame);
    let names = app.animate_log_names();
    app.git.log.details_names.begin_frame(names);
    app.git.log.branch_names.begin_frame(names);
    {
        let app = &*app;
        let Some(view) = app.log_document(id).and_then(|d| d.panel_ref::<LogView>()) else {
            return;
        };
        draw_header(
            app,
            frame,
            view,
            &parts,
            (search, &pills, filters_width),
            &mut hits,
        );
        draw_branches_button(app, frame, &parts, &mut hits);
        draw_list(app, frame, view, &parts, scroll, &mut hits, &mut clipped);
        // 分支面板放不下的名字可以伸到提交列表上面，后画。
        branches_max = draw_branches(app, frame, view, &parts, (&mut hits, &mut long_branches));
        // 切换到另一个提交时内容淡入（`App::note_log_details_shown`）。
        draw_details_footer(app, frame, view, &parts);
        let opacity = app
            .motion
            .animator
            .tween(crate::app::animation::AnimKey::LogFade)
            .map_or(1.0, |c| 0.4 + 0.6 * c.progress());
        details_bottom = frame.with_opacity(opacity, |frame| {
            draw_details(
                app,
                frame,
                view,
                &parts,
                (&mut hits, &mut long_files, &mut runs),
            )
        });
    }
    app.git.log.details_names.end_frame();
    app.git.log.branch_names.end_frame();
    // 详情一栏的最大滚动位置：内容下方留 16 逻辑像素，使底部的提示行（高 30 逻辑像素）不遮挡
    // 最后一行内容。
    let details = parts.details;
    if let Some(view) =
        (app.git.panel.doc_mut(&mut app.editor, id)).and_then(|d| d.panel_mut::<LogView>())
    {
        let content = details_bottom + view.details_scroll - details.y + 16.0;
        let max = (content - (details.h - 30.0)).max(0.0);
        app.git.log.details_max = max;
        view.details_scroll = view.details_scroll.min(max);
    }
    app.git.log.branches_max = branches_max;
    app.git.log.branches_scroll = app.git.log.branches_scroll.min(branches_max);
    app.git.log.long_branches = long_branches;
    // 分支面板的滚动条贴在面板右边，与侧栏各列表相同。
    let panel = parts.branches;
    if panel.w > 0.0 {
        let track = Rect::new(panel.x, panel.y, panel.w - 1.0, panel.h);
        let scroll = app.git.log.branches_scroll;
        let content = branches_max + panel.h;
        draw_scrollbar(
            app,
            frame,
            ScrollArea::LogBranches,
            0,
            track,
            scroll,
            content,
        );
    }
    app.hits.log = hits;
    app.git.log.clipped = clipped;
    app.git.log.long_files = long_files;
    app.git.log.runs = runs;

    // 列表的滚动条紧贴列表右边缘。
    let top = {
        let view = app.log_document(id).and_then(|d| d.panel_ref::<LogView>());
        let extra = view.is_some_and(|v| app.log_uncommitted(v) > 0);
        LOG_LIST_PAD + if extra { lh } else { 0.0 }
    };
    let content = editor_content_height(rows, parts.list.h, lh) + top;
    // 面板中的日志有自己的滚动条，拖动时不作用于编辑区的文档。
    let area = match app.git.panel.docked {
        true => ScrollArea::GitPanel,
        false => ScrollArea::Editor,
    };
    draw_scrollbar(
        app,
        frame,
        area,
        id.0,
        parts.list,
        (scroll * f64::from(lh)) as f32,
        content,
    );
}

/// 绘制列表标题栏的提交筛选输入框，返回其位置（窗口坐标，逻辑像素）。
fn draw_search(app: &mut App, frame: &mut Frame<'_>, parts: &LogParts) -> Rect {
    let search = parts.search();
    // draw_search_field 在放大镜和右边距之间绘制提示。仅在完整放得下时附上快捷键。
    let room = (search.w - 32.0).max(0.0);
    let font = Font::ui(app.fonts.ui);
    let placeholder = keymap::shortcut(Action::Find)
        .map(|key| t!("git-log-filter-placeholder-key", key = key))
        .filter(|s| frame.measure(font, s) <= room)
        .unwrap_or_else(|| {
            fit(
                frame,
                t!("git-log-filter-placeholder"),
                app.fonts.ui,
                room,
                false,
            )
            .into_owned()
        });
    let mut field = std::mem::take(&mut app.git.log.filter);
    let base = app.palette.editor_bg;
    let focus = Focus::LogFilter;
    draw_search_field(app, frame, search, base, &mut field, focus, &placeholder);
    app.git.log.filter = field;
    search
}

/// 绘制左侧标题栏的分支、标签搜索输入框，返回其位置；分支面板关闭时宽度为 0，不绘制。
fn draw_branch_search(app: &mut App, frame: &mut Frame<'_>, parts: &LogParts) -> Rect {
    let search = parts.branch_search();
    if search.w > 0.0 {
        let placeholder = t!("git-log-branch-search-placeholder");
        let mut field = std::mem::take(&mut app.git.log.branch_filter);
        let (base, focus) = (app.palette.editor_bg, Focus::LogBranchSearch);
        draw_search_field(app, frame, search, base, &mut field, focus, placeholder);
        app.git.log.branch_filter = field;
    }
    search
}

/// 绘制标题栏：搜索框右侧保留分支和已启用的条件，其他条件从「筛选」展开。
/// 文件历史另有一个显示文件名的标签，已筛选时最后是「清除筛选」；右端是提交
/// 数、「⋯」和刷新。详情栏开关在详情并排显示时位于右侧标题栏，否则在列表标题栏最右边。
fn draw_header(
    app: &App,
    frame: &mut Frame<'_>,
    view: &LogView,
    parts: &LogParts,
    (search, pills, filters_width): (Rect, &[StatusRow<LogPill>], f32),
    hits: &mut Vec<(Rect, LogTarget)>,
) {
    let p = &*app.palette;
    let header = parts.header;
    frame.rect(
        Rect::new(header.x, header.bottom() - 1.0, header.w, 1.0),
        p.separator,
    );
    let query = &view.query;
    let mut x = search.right() + LOG_FILTER_GAP;
    let pill_h = search.h;
    let y = search.y;
    // 刷新和「⋯」总在右端；已筛选时优先为「清除筛选」留出位置，左边的各项画到它之前为止。
    // 下拉或 `file_chip` 绘制后会推进一个 `PILL_GAP`，而「清除筛选」从 `x + PILL_GAP` 起画，共占两个间隔。
    let limit = parts.header_limit();
    let clear_width = clear_filter_width(app, frame, query);
    let items_limit = clear_width
        .map(|w| (limit - (w + 2.0 * PILL_GAP)).max(x))
        .unwrap_or(limit);

    let pills_limit = items_limit - filters_width - PILL_GAP;

    // 各个下拉框，宽度和文字随筛选条件过渡（`log_pills`）。
    let font = Font::ui(app.fonts.ui_small);
    for row in pills {
        let (target, name, on) = pill_info(row.key, query);
        let rect = Rect::new(x, y, row.width, pill_h);
        if rect.w < 1.0 || rect.right() > pills_limit {
            continue;
        }
        x = rect.right() + PILL_GAP * row.share;
        let shown = row.share >= 1.0;
        let hovered = shown && app.pointer.hover == Hover::Log(target);
        let fade = |c: Color| c.alpha(c.a * row.share);
        if on {
            frame.rounded(rect, RADIUS_ROW, fade(p.accent.alpha(p.accent.a * 0.14)));
        } else if hovered || (target == LogTarget::Branch && app.picker_filters_log()) {
            frame.rounded(rect, RADIUS_ROW, p.hover);
        }
        let name_w = frame.measure(font, name);
        let (text, _) = &row.text;
        let compact_inactive = !on && row.width < PILL_PAD_L + name_w + PILL_TAIL - 0.5;
        let compact_active = on
            && (text.is_empty()
                || row.width
                    < PILL_PAD_L
                        + name_w
                        + PILL_VALUE_GAP
                        + frame.measure(font, text).min(PILL_VALUE_MAX)
                        + PILL_TAIL
                        - 0.5);
        let (pad_l, gap, tail, chevron_inset) =
            if compact_inactive || (on && text.is_empty() && compact_active) {
                (
                    PILL_COMPACT_PAD_L,
                    0.0,
                    PILL_COMPACT_TAIL,
                    PILL_COMPACT_CHEVRON,
                )
            } else if compact_active {
                (
                    PILL_ACTIVE_COMPACT_PAD_L,
                    PILL_ACTIVE_COMPACT_GAP,
                    PILL_ACTIVE_COMPACT_TAIL,
                    PILL_ACTIVE_COMPACT_CHEVRON,
                )
            } else {
                (PILL_PAD_L, PILL_VALUE_GAP, PILL_TAIL, PILL_CHEVRON)
            };
        let end = ui_text_small(
            frame,
            app,
            rect.x + pad_l,
            rect,
            name,
            fade(p.text_dim),
            rect,
        );
        // 旧的值先淡出、新的值再淡入（与状态栏相同），过长时按剩余宽度截断并加省略号。
        let value_x = end + gap;
        let value_room = (rect.right() - tail - value_x).max(0.0);
        let value_clip = Rect::new(value_x, rect.y, value_room, rect.h);
        let ink = if on { p.accent } else { p.text_muted };
        if let Some((prev, _, alpha)) = &row.previous
            && !prev.is_empty()
            && value_room > 0.0
        {
            let shown_prev = fit(frame, prev, app.fonts.ui_small, value_room, false);
            ui_text_small(
                frame,
                app,
                value_x,
                rect,
                &shown_prev,
                ink.alpha(ink.a * alpha),
                value_clip,
            );
        }
        if !text.is_empty() && value_room > 0.0 {
            let shown_text = fit(frame, text, app.fonts.ui_small, value_room, false);
            ui_text_small(
                frame,
                app,
                value_x,
                rect,
                &shown_text,
                ink.alpha(ink.a * row.alpha),
                value_clip,
            );
        }
        let chevron = (rect.right() - chevron_inset, rect.y + rect.h / 2.0);
        icons::chevron(frame, chevron, 6.0, Direction::Down, fade(ink), rect);
        if shown {
            hits.push((rect, target));
        }
    }

    let filters = Rect::new(x, y, filters_width, pill_h);
    if filters.right() <= limit {
        let target = LogTarget::Filters;
        let hovered = app.pointer.hover == Hover::Log(target);
        let active = !query.authors.is_empty()
            || query.since_days.is_some()
            || !query.paths.is_empty()
            || (query.filtered() && !hits.iter().any(|(_, t)| *t == LogTarget::Branch));
        draw_button(frame, p, filters, header, hovered, active);
        let ink = if active {
            p.accent
        } else if hovered {
            p.text
        } else {
            p.text_muted
        };
        if filters_width > pill_h {
            ui_text_small(
                frame,
                app,
                filters.x + PILL_PAD_L,
                filters,
                t!("git-log-filters"),
                ink,
                filters,
            );
            icons::chevron(
                frame,
                (filters.right() - PILL_CHEVRON, y + pill_h * 0.5),
                6.0,
                Direction::Down,
                ink,
                filters,
            );
        } else {
            icons::filter(frame, center(filters), ink, filters);
        }
        hits.push((filters, target));
        x = filters.right() + PILL_GAP;
    }

    // 文件历史：显示所查看的文件。
    if let Some((text, w)) = file_chip(app, frame, query) {
        let rect = Rect::new(x + PILL_GAP, y, w, pill_h);
        if rect.right() <= items_limit {
            frame.rounded(rect, RADIUS_ROW, p.hover);
            ui_text_small(frame, app, rect.x + 10.0, rect, &text, p.text_muted, rect);
            x = rect.right() + PILL_GAP;
        }
    }

    // 已筛选时优先保留紧凑的「清除筛选」按钮，不被右侧提交计数挤掉；极窄时退化为图标按钮。
    if let Some(w) = clear_width {
        let text = t!("git-log-clear-filter");
        let rect = Rect::new(x + PILL_GAP, y, w, pill_h);
        let hovered = app.pointer.hover == Hover::Log(LogTarget::ClearFilters);
        let ink = if hovered { p.text } else { p.accent };
        if rect.right() <= limit {
            if hovered {
                frame.rounded(rect, RADIUS_ROW, p.hover);
            }
            ui_text_small(frame, app, rect.x + CLEAR_FILTER_PAD, rect, text, ink, rect);
            hits.push((rect, LogTarget::ClearFilters));
            x = rect.right();
        } else {
            let compact = Rect::new(x + PILL_GAP, y, pill_h, pill_h);
            if compact.right() <= limit {
                if hovered {
                    frame.rounded(compact, RADIUS_ROW, p.hover);
                }
                icons::close(frame, center(compact), 8.0, ink, compact);
                hits.push((compact, LogTarget::ClearFilters));
                x = compact.right();
            }
        }
    }

    // 列表标题栏右端是刷新、「⋯」和提交数；详情并排时最右侧的详情标题栏只放折叠开关，详情
    // 收起或上下排列时开关回到列表标题栏最右，刷新在它左边。
    let details_toggle = parts.details_toggle();
    let hovered = app.pointer.hover == Hover::Log(LogTarget::DetailsToggle);
    let details_on =
        app.state.log_details.unwrap_or(true) && parts.details.w > 0.0 && parts.details.h > 0.0;
    let details_clip = if parts.details_header.w > 0.0 {
        parts.details_header
    } else {
        parts.list_header
    };
    draw_button(frame, p, details_toggle, details_clip, hovered, details_on);
    let ink = if hovered || details_on {
        p.text
    } else {
        p.text_muted
    };
    icons::panel(
        frame,
        center(details_toggle),
        !parts.stacked,
        ink,
        details_clip,
    );
    hits.push((details_toggle, LogTarget::DetailsToggle));
    if let Some(rect) = parts.worktrees {
        let target = LogTarget::Worktrees;
        let hovered = app.pointer.hover == Hover::Log(target);
        draw_button(frame, p, rect, rect, hovered, false);
        icons::worktree_small(
            frame,
            center(rect),
            if hovered { p.text } else { p.text_muted },
            rect,
        );
        hits.push((rect, target));
    }
    if let Some(tools) = parts.remote {
        for (part, rect) in super::REMOTE_TOOLS.into_iter().zip(tools) {
            let target = LogTarget::Remote(part);
            super::draw_remote_tool(
                app,
                frame,
                part,
                rect,
                header,
                app.pointer.hover == Hover::Log(target),
            );
            hits.push((rect, target));
        }
    }
    let refresh = parts.refresh_button();
    let hovered = app.pointer.hover == Hover::Log(LogTarget::Refresh);
    draw_button(frame, p, refresh, parts.list_header, hovered, false);
    icons::refresh(frame, center(refresh), p.text_muted, refresh);
    hits.push((refresh, LogTarget::Refresh));
    let options = parts.columns_button();
    let hovered = app.pointer.hover == Hover::Log(LogTarget::Columns);
    draw_button(frame, p, options, parts.list_header, hovered, false);
    icons::more(frame, center(options), p.text_muted, options);
    hits.push((options, LogTarget::Columns));
    let count = view.commits.len();
    let more = if view.complete { "" } else { "+" };
    // 重新读取时列表仍为旧数据（`stale`），超过 `LOADING_DELAY`（300 ms）仍未返回才显示正在刷新；
    // 多数读取在此之前完成，立即显示提示再恢复提交数会产生一次闪烁。
    let quiet = app.log_list_quiet();
    let note = if app.log_seeking() {
        t!("git-log-loading-target", count = count)
    } else if view.stale && !quiet {
        t!("git-log-refreshing").to_owned()
    } else if app.log_loading(view) && count == 0 {
        if quiet {
            String::new()
        } else {
            t!("git-log-loading").to_owned()
        }
    } else {
        t!("git-log-commit-count", count = count, more = more)
    };
    let note_w = frame.measure(Font::ui(app.fonts.ui_small), &note);
    let note_x = parts.header_limit() - 2.0 - note_w;
    // 提交数与左边的各项（含「清除筛选」）挤在一起时自动让出，不压盖筛选控件。
    if x + 8.0 <= note_x {
        ui_text_small(frame, app, note_x, header, &note, p.text_dim, header);
    }
}

/// 文件历史标题栏中显示所查看文件的标签：文字和宽度；不是文件历史时为 `None`。
fn file_chip(app: &App, frame: &mut Frame<'_>, query: &LogQuery) -> Option<(String, f32)> {
    let path = query.path.as_ref()?;
    let root = app.git.root.as_deref();
    let shown = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path);
    let text = t!("git-log-filter-file", path = shown.to_string_lossy());
    let w = frame
        .measure(Font::ui(app.fonts.ui_small), &text)
        .min(320.0)
        + 20.0;
    Some((text, w))
}

/// 画列表右边缘与详情之间的分隔线，并记下它的命中范围。
///
/// 分隔线可以左右拖动，悬停或拖动时改为较粗的强调色线条。可拖动范围向详情一侧扩展 4 逻辑像素：
/// 分隔线左侧紧邻列表的滚动条。
fn draw_divider(
    app: &App,
    frame: &mut Frame<'_>,
    parts: &LogParts,
    hits: &mut Vec<(Rect, LogTarget)>,
) {
    let p = &*app.palette;
    let list = parts.list;
    let top = parts.header.y;
    let h = list.bottom() - top;
    let divider = Rect::new(list.right() - 1.0, top, 5.0, h);
    let active = app.log_dividing() || app.pointer.hover == Hover::Log(LogTarget::Divider);
    if active {
        frame.rect(Rect::new(list.right() - 1.5, top, 2.0, h), p.accent);
    } else {
        frame.rect(Rect::new(list.right() - 1.0, top, 1.0, h), p.separator);
    }
    // 命中范围放在命中表最前面，先于各行和详情判定；包含标题栏，使三段标题与分隔线一起拖动。
    hits.insert(0, (divider, LogTarget::Divider));
}

/// 筛选下拉 `pill` 的目标、名字，以及是否在按它筛选。
fn pill_info(pill: LogPill, query: &LogQuery) -> (LogTarget, &'static str, bool) {
    let (name, on) = match pill {
        LogPill::Branch => (
            t!("git-log-filter-branch"),
            !query.branches.is_empty() || query.branch_scope != BranchScope::All,
        ),
        LogPill::Author => (t!("git-log-filter-author"), !query.authors.is_empty()),
        LogPill::Date => (t!("git-log-filter-date"), query.since_days.is_some()),
        LogPill::Path => (t!("git-log-filter-path"), !query.paths.is_empty()),
    };
    (pill.target(), name, on)
}

/// 筛选下拉之间的间隔（逻辑像素）。
const PILL_GAP: f32 = 4.0;
/// 常规筛选下拉左侧留白、名值间距、右侧箭头区与箭头中心距右缘（逻辑像素）。
const PILL_PAD_L: f32 = 10.0;
const PILL_VALUE_GAP: f32 = 6.0;
const PILL_TAIL: f32 = 20.0;
const PILL_CHEVRON: f32 = 10.0;
/// 紧凑未激活下拉的左侧留白、右侧箭头区与箭头中心距右缘（逻辑像素）。
const PILL_COMPACT_PAD_L: f32 = 6.0;
const PILL_COMPACT_TAIL: f32 = 14.0;
const PILL_COMPACT_CHEVRON: f32 = 7.0;
/// 紧凑已激活下拉的左侧留白、名值间距、右侧箭头区与箭头中心距右缘（逻辑像素）。
const PILL_ACTIVE_COMPACT_PAD_L: f32 = 7.0;
const PILL_ACTIVE_COMPACT_GAP: f32 = 4.0;
const PILL_ACTIVE_COMPACT_TAIL: f32 = 16.0;
const PILL_ACTIVE_COMPACT_CHEVRON: f32 = 8.0;
/// 单个已激活筛选值的最大与保底宽度（逻辑像素）。
const PILL_VALUE_MAX: f32 = 160.0;
const PILL_VALUE_MIN: f32 = 40.0;
/// 紧凑「清除筛选」按钮两侧的留白（逻辑像素）。
const CLEAR_FILTER_PAD: f32 = 7.0;

/// 返回已筛选时「清除筛选」按钮的紧凑宽度；未筛选时返回 `None`。
fn clear_filter_width(app: &App, frame: &mut Frame<'_>, query: &LogQuery) -> Option<f32> {
    query.filtered().then(|| {
        let text = t!("git-log-clear-filter");
        (frame.measure(Font::ui(app.fonts.ui_small), text) + 2.0 * CLEAR_FILTER_PAD).ceil()
    })
}

/// 单个筛选下拉的排版输入（供 [`fit_pill_specs`] 与回归测试共用）。
#[derive(Debug, Clone, Copy)]
pub(super) struct PillSpec {
    pub(super) key: LogPill,
    pub(super) active: bool,
    pub(super) name_w: f32,
    pub(super) value_w: f32,
}

/// 单个筛选下拉的排版结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PillFit {
    pub(super) key: LogPill,
    pub(super) width: f32,
    pub(super) show_value: bool,
}

/// 按可用宽度 `room` 决定各筛选下拉的宽度与去留：
/// 未激活项省略「全部」且优先压缩；空间继续吃紧时先缩窄或让出未激活项，保住已激活筛选值不被抹空。
pub(super) fn fit_pill_specs(specs: &[PillSpec], room: f32) -> Vec<PillFit> {
    let normal_w = |s: &PillSpec| {
        if s.active {
            PILL_PAD_L + s.name_w + PILL_VALUE_GAP + s.value_w + PILL_TAIL
        } else {
            PILL_PAD_L + s.name_w + PILL_TAIL
        }
    };
    let compact_inactive_w = |s: &PillSpec| PILL_COMPACT_PAD_L + s.name_w + PILL_COMPACT_TAIL;
    let active_fixed_w = |s: &PillSpec| {
        PILL_ACTIVE_COMPACT_PAD_L + s.name_w + PILL_ACTIVE_COMPACT_GAP + PILL_ACTIVE_COMPACT_TAIL
    };
    let fits = |items: &[PillFit]| items.iter().map(|p| p.width + PILL_GAP).sum::<f32>() <= room;

    // 0) 常规排布：未激活项仅显示标签名，已激活项显示完整值（上限 `PILL_VALUE_MAX`）。
    let normal: Vec<PillFit> = specs
        .iter()
        .map(|s| PillFit {
            key: s.key,
            width: normal_w(s),
            show_value: s.active,
        })
        .collect();
    if fits(&normal) {
        return normal;
    }

    // 1) 优先压缩未激活下拉的左右留白，已激活下拉保持完整宽度。
    let inactive_tight: Vec<PillFit> = specs
        .iter()
        .map(|s| PillFit {
            key: s.key,
            width: if s.active {
                normal_w(s)
            } else {
                compact_inactive_w(s)
            },
            show_value: s.active,
        })
        .collect();
    if fits(&inactive_tight) || !specs.iter().any(|s| s.active) {
        return inactive_tight;
    }

    // 按注水法把 `budget` 分配给已激活项的值宽度：短值保留完整宽度，长值按剩余空间截断。
    let allocate = |kept: &[bool], min_floor: f32| -> Option<Vec<PillFit>> {
        let mut fixed = 0.0;
        let mut active_indices = Vec::new();
        for (i, s) in specs.iter().enumerate() {
            if !kept[i] {
                continue;
            }
            fixed += PILL_GAP
                + if s.active {
                    active_fixed_w(s)
                } else {
                    compact_inactive_w(s)
                };
            if s.active {
                active_indices.push(i);
            }
        }
        let budget = room - fixed;
        let min_need: f32 = active_indices
            .iter()
            .map(|&i| specs[i].value_w.min(min_floor))
            .sum();
        if budget < min_need {
            return None;
        }
        let mut alloc = vec![0.0; specs.len()];
        let mut rest = active_indices;
        let mut left = budget.max(0.0);
        while !rest.is_empty() {
            let share = left / rest.len() as f32;
            let mut next = Vec::new();
            let mut locked = false;
            for i in rest {
                if specs[i].value_w <= share {
                    let take = specs[i].value_w.min(left);
                    alloc[i] = take;
                    left = (left - take).max(0.0);
                    locked = true;
                } else {
                    next.push(i);
                }
            }
            if !locked {
                let share = (left / next.len() as f32).floor();
                for i in next {
                    alloc[i] = share.min(specs[i].value_w);
                }
                break;
            }
            rest = next;
        }
        let mut out: Vec<PillFit> = specs
            .iter()
            .enumerate()
            .filter(|(i, _)| kept[*i])
            .map(|(i, s)| PillFit {
                key: s.key,
                width: if s.active {
                    active_fixed_w(s) + alloc[i]
                } else {
                    compact_inactive_w(s)
                },
                show_value: s.active,
            })
            .collect();
        // 消除浮点累加误差，确保返回值总宽严格不超 `room`。
        let excess = out.iter().map(|p| p.width + PILL_GAP).sum::<f32>() - room;
        if excess > 0.0
            && let Some(pill) = out.iter_mut().rev().find(|p| p.show_value)
        {
            pill.width = (pill.width - excess).max(0.0);
        }
        Some(out)
    };

    // 2) 未激活下拉保持紧凑，同时收紧已激活下拉并按注水法截短长值（保证值不低于 `PILL_VALUE_MIN`）。
    let mut kept = vec![true; specs.len()];
    if let Some(out) = allocate(&kept, PILL_VALUE_MIN) {
        return out;
    }

    // 3) 空间仍不足：从右向左让出未激活下拉，优先保住已激活筛选及其值文字。
    for i in (0..specs.len()).rev() {
        if !specs[i].active {
            kept[i] = false;
            if let Some(out) = allocate(&kept, PILL_VALUE_MIN) {
                return out;
            }
        }
    }

    // 4) 仅剩已激活下拉仍不足 `PILL_VALUE_MIN`：尽量保留短值，实在放不下再退化为无值标签。
    if let Some(out) = allocate(&kept, 20.0) {
        return out;
    }
    specs
        .iter()
        .enumerate()
        .filter(|(i, _)| kept[*i])
        .map(|(_, s)| PillFit {
            key: s.key,
            width: compact_inactive_w(s),
            show_value: false,
        })
        .collect()
}

/// 本帧标题栏的各个筛选下拉：分支默认保留，其他项启用时显示筛选值，按可用宽度
/// `room` 优先压缩未激活项、保住已激活筛选值，再交给过渡（`LogState::pills`）。文件历史没有「路径」。
fn log_pills(
    app: &App,
    frame: &mut Frame<'_>,
    query: &LogQuery,
    room: f32,
) -> Vec<StatusEntry<LogPill>> {
    let size = app.fonts.ui_small;
    let font = Font::ui(size);
    let items: Vec<(LogPill, Option<String>, PillSpec)> = LogPill::ALL
        .into_iter()
        .filter(|p| *p != LogPill::Path || query.path.is_none())
        .filter_map(|pill| {
            let (_, name, on) = pill_info(pill, query);
            if pill != LogPill::Branch && !on {
                return None;
            }
            let value = app.log_filter_value(pill, query);
            let name_w = frame.measure(font, name);
            let value_w = value
                .as_deref()
                .map_or(0.0, |v| frame.measure(font, v).min(PILL_VALUE_MAX));
            let spec = PillSpec {
                key: pill,
                active: on && value.is_some(),
                name_w,
                value_w,
            };
            Some((pill, value, spec))
        })
        .collect();
    let specs: Vec<PillSpec> = items.iter().map(|(_, _, spec)| *spec).collect();
    let fitted = fit_pill_specs(&specs, room);
    fitted
        .into_iter()
        .map(|fit| {
            let text = if fit.show_value {
                items
                    .iter()
                    .find(|(p, _, _)| *p == fit.key)
                    .and_then(|(_, v, _)| v.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            StatusEntry {
                key: fit.key,
                text,
                item: None,
                content: fit.width,
                width: fit.width,
            }
        })
        .collect()
}

/// 返回 `HEAD` 提交在提交图中的车道和颜色；该提交尚未读取（不在列表中）时返回 `None`。
fn head_lane(view: &LogView) -> Option<(usize, u8)> {
    let graph = view.graph.get(view.head_row()?)?;
    Some((graph.lane, graph.color))
}

/// 绘制列表最上方的「未提交的更改（N）」一行；`y` 为该行上沿，文字从 `text_x` 开始。
///
/// 在提交图中 `HEAD` 的车道上绘制空心圆（`lane` 是提交图左边的 x 坐标与 `HEAD` 的车道、
/// 颜色）；`HEAD` 正是下方第一个提交时，以一段淡色线向下连接。点击该行打开提交视图。
fn draw_uncommitted(
    app: &App,
    frame: &mut Frame<'_>,
    (list, y, text_x): (Rect, f32, f32),
    (lane, head_first): (Option<(f32, usize, u8)>, bool),
    count: usize,
    hits: &mut Vec<(Rect, LogTarget)>,
) {
    let p = &*app.palette;
    let lh = app.fonts.line_height;
    let row = Rect::new(list.x, y, list.w, lh);
    if row.bottom() <= list.y {
        return;
    }
    let band = Rect::new(list.x + 4.0, y, list.w - 8.0, lh);
    let hovered = app.pointer.hover == Hover::Log(LogTarget::Uncommitted);
    if let Some(color) = row_color(p, false, false, hovered) {
        frame.rect_clipped(band, RADIUS_ROW, color, list);
    }
    if let Some((x0, lane, color)) = lane {
        let ink = lane_color(p, color);
        let cx = x0 + lane.min(MAX_LANES - 1) as f32 * LANE + LANE / 2.0;
        let cy = y + lh / 2.0;
        if head_first {
            let line = Rect::new(cx - GRAPH_LINE / 2.0, cy, GRAPH_LINE, lh);
            frame.rect_clipped(line, 0.0, ink.alpha(ink.a * GRAPH_FADED), list);
        }
        let r = 3.75; // 空心圆的半径（逻辑像素），与 `HEAD` 的圆点相近
        let dot = Rect::new(cx - r, cy - r, 2.0 * r, 2.0 * r);
        frame.rect_clipped(dot, r, ink, list);
        let inner = r - GRAPH_LINE;
        let hole = Rect::new(cx - inner, cy - inner, 2.0 * inner, 2.0 * inner);
        // 圆内露出编辑区的底面，悬停时再铺上与行相同的高亮。
        frame.surface_clipped(hole, inner, p.editor_bg, list);
        if hovered {
            frame.rect_clipped(hole, inner, p.hover, list);
        }
    }
    let end = ui_text(
        frame,
        app,
        text_x,
        row,
        t!("git-log-uncommitted"),
        p.text_muted,
        list,
    );
    ui_text_small(
        frame,
        app,
        end + 6.0,
        row,
        &t!("git-log-uncommitted-files", count = count),
        p.text_dim,
        list,
    );
    hits.push((band.intersect(list), LogTarget::Uncommitted));
}

fn draw_list(
    app: &App,
    frame: &mut Frame<'_>,
    view: &LogView,
    parts: &LogParts,
    scroll: f64,
    hits: &mut Vec<(Rect, LogTarget)>,
    clipped: &mut Option<usize>,
) {
    let p = &*app.palette;
    let list = parts.list;
    let lh = app.fonts.line_height;
    if view.commits.is_empty() {
        // 与侧栏的空列表共用 `draw_empty_state`。
        let (title, detail) = match &view.error {
            Some(e) => (t!("git-log-error"), Some(e.as_str())),
            // 开始读取时保持空白，超过 `LOADING_DELAY`（300 ms）仍未返回才显示提示。
            None if app.log_loading(view) && app.log_list_quiet() => return,
            None if app.log_loading(view) => (t!("git-log-loading-commits"), None),
            None if view.query.filtered() => (
                t!("git-log-no-matches"),
                Some(t!("git-log-no-matches-detail")),
            ),
            None => (t!("git-log-empty"), Some(t!("git-log-empty-detail"))),
        };
        // 列表为空时详情一栏同样没有内容（`draw_details` 不绘制），提示在整个标签内居中。
        let whole = Rect::new(list.x, list.y, parts.details.right() - list.x, list.h);
        draw_empty_state(app, frame, (whole, whole), title, detail);
        return;
    }

    let first = scroll.floor().max(0.0) as usize;
    let visible = (list.h / lh).ceil() as usize + 1;
    // 从上一行开始绘制：第一行上方有 `LOG_LIST_PAD` 的留白，滚动时上一行的下半部分显示在留白中。
    let rows = first.saturating_sub(1)..(first + visible).min(view.commits.len());
    // 提交图一列的宽度按可见范围上下各扩展一屏计算：车道数随滚动变化时说明文字会左右移动，
    // 扩大范围可以减少移动。
    let around = first.saturating_sub(visible)..first + 2 * visible;
    let lanes = view.graph_width(around).min(MAX_LANES);
    let graph_x = list.x + 12.0;
    // 按说明、作者、文件筛选时不绘制提交图（父提交大多不在列表中，图无法连通），说明从左侧开始。
    let graphless = view.query.graphless();
    let text_x = if graphless {
        list.x + 16.0
    } else {
        graph_x + lanes as f32 * LANE + 8.0
    };
    // 作者一列随列表宽度从仅头像连续展宽为头像加名字（见 `App::log_author_show`）。
    let show = app.log_author_show(list.w);
    // 右边几列从右往左排：提交号、时间、作者，隐藏的列不占宽度（见 `LogColumn`）。
    let author_full = app.log_author_full();
    let columns = Columns {
        author: app
            .log_column_shown(LogColumn::Author)
            .then_some(author_full),
        date: app.log_column_shown(LogColumn::Date),
        hash: app.log_column_shown(LogColumn::Hash),
    };
    let hash_w = match columns.hash {
        true => frame.measure(Font::mono(app.fonts.ui_small), "0000000") + 16.0,
        false => 0.0,
    };
    let hash_x = list.right() - SCROLLBAR_HIT - hash_w;
    let date_w = app.git.log.date_fit.map_or(0.0, |(_, w)| w);
    let date_x = hash_x - if columns.date { date_w } else { 0.0 };
    let author_w = columns.author.map_or(0.0, |w| log_author_width(w, show));
    let author_x = date_x - author_w;
    let subject_end = author_x - 12.0;
    let spill_end = list.right() - SCROLLBAR_HIT - 4.0;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    // 键盘焦点位于详情的文件列表时，选中的提交铺无焦点时的底色。
    let focused = app.focus == app.log_focus() && app.git.log.file.is_none();
    // 高亮选中提交所在的线，其他线淡化。比较两个版本时两端不在同一条线上，不高亮。鼠标指向
    // 一条线时高亮该线：点击后沿该线跳转，高亮用于提示跳转目标。
    let line = match app.pointer.hover {
        Hover::Log(LogTarget::Line(_, l)) => Some(l),
        _ => view
            .selected
            .filter(|_| view.compare.is_none())
            .and_then(|i| view.graph.get(i))
            .map(|g| g.line),
    };

    // 工作区有改动时，第一个提交上方增加一行「未提交的更改」。
    let uncommitted = app.log_uncommitted(view);
    let top = LOG_LIST_PAD + if uncommitted > 0 { lh } else { 0.0 };
    if uncommitted > 0 {
        let y = list.y + LOG_LIST_PAD - (scroll * f64::from(lh)) as f32;
        let lane = (!graphless)
            .then(|| head_lane(view).map(|(lane, color)| (graph_x, lane, color)))
            .flatten();
        let head_first = view.head_row() == Some(0);
        let graph = (lane, head_first);
        draw_uncommitted(app, frame, (list, y, text_x), graph, uncommitted, hits);
    }

    let cuts = match graphless {
        true => Vec::new(),
        false => long_cuts(view, rows.clone(), line),
    };
    // 比较两个版本时两端的提交均视为选中；选中一段时其中的提交都选中。
    let range = view.selected_range();
    let is_selected = |i: usize| {
        let Some(commit) = view.commits.get(i) else {
            return false;
        };
        match &view.compare {
            Some(c) => rev_matches(commit, &c.from) || rev_matches(commit, &c.to),
            None => view.selected == Some(i) || range.is_some_and(|(a, b)| (a..=b).contains(&i)),
        }
    };
    for i in rows.clone() {
        let commit = &view.commits[i];
        let y = list.y + top + (i as f64 - scroll) as f32 * lh;
        let row = Rect::new(list.x, y, list.w, lh);
        let band = Rect::new(list.x + 4.0, y, list.w - 8.0, lh);
        let selected = is_selected(i);
        let hovered = matches!(app.pointer.hover, Hover::Log(LogTarget::Row(r) | LogTarget::Avatar(r)) if r == i);
        let fill = row_color(p, selected, focused, hovered);
        if let Some(color) = fill {
            // 相邻的选中行连成一块：与上一行、下一行相接的一侧不留圆角。
            let up = selected && i.checked_sub(1).is_some_and(is_selected);
            let down = selected && is_selected(i + 1);
            let upper = if up { 0.0 } else { RADIUS_ROW };
            let lower = if down { 0.0 } else { RADIUS_ROW };
            frame.rect_corners(band, [upper, upper, lower, lower], color, list);
        }

        if let Some(graph) = view.graph.get(i).filter(|_| !graphless) {
            let cuts = cuts.get(i - rows.start).map_or(&[][..], Vec::as_slice);
            let style = GraphStyle {
                height: lh,
                bg: p.editor_bg,
                lanes: MAX_LANES,
                lane: LANE,
            };
            draw_graph_row(
                app,
                frame,
                (graph, line, cuts),
                (commit, i),
                (style, graph_x, y, fill),
                list,
                hits,
            );
        }

        // 说明从提交图右侧的同一列开始，引用徽章靠右排在说明区末尾，使各行说明对齐，便于逐行
        // 浏览。徽章最多占说明区宽度的 `BADGE_SHARE`（45%），放不下的合并为「+N」。
        let x = text_x;
        let room = ((subject_end - text_x) * BADGE_SHARE).max(0.0);
        let fitted = fit_badges(app, frame, &badges(p, commit), room);
        let badges_w = badges_width(app, frame, &fitted);
        let gap = if fitted.is_empty() {
            0.0
        } else {
            BADGE_GAP * 2.0
        };
        let merge = commit.parents.len() > 1;
        let color = if merge { p.text_muted } else { p.text };
        // 悬停的行说明放不下时，说明延伸到列表右边缘，覆盖该行的作者和时间（详情中仍可查看），
        // 徽章随之右移；仍放不下时，悬停片刻后提示整句（`clipped`）。
        let full = frame.measure(Font::ui(app.fonts.ui), &commit.subject);
        let spill = hovered && x + full + gap + badges_w > subject_end;
        let row_end = if spill { spill_end } else { subject_end };
        let badges_x = row_end - badges_w;
        let end = badges_x - gap;
        if spill && x + full > end {
            *clipped = Some(i);
        }
        let badge_clip = Rect::new(list.x, y, row_end - list.x, lh).intersect(list);
        draw_badges(app, frame, (badges_x, row), &fitted, badge_clip);
        let clip = Rect::new(list.x, y, end - list.x, lh).intersect(list);
        let room = (end - x).max(0.0);
        let subject = truncate_end(frame, &commit.subject, app.fonts.ui, room);
        // 按说明筛选时，说明中匹配的部分以查找结果的底色标出。
        for range in matches(&subject, view.query.text.trim()) {
            let font = app.fonts.ui;
            let left = x + frame.measure(Font::ui(font), &subject[..range.start]);
            let w = frame.measure(Font::ui(font), &subject[range]);
            let mark = Rect::new(left - 1.0, row.y + 5.0, w + 2.0, row.h - 10.0);
            frame.rect_clipped(mark, 3.0, p.search_match, clip);
        }
        ui_text(frame, app, x, row, &subject, color, clip);

        if !spill {
            draw_author_and_time(
                app,
                frame,
                commit,
                (author_x, (date_x, date_w), hash_x, row, show),
                columns,
                now,
                list,
                hits,
                i,
            );
        }
        hits.push((band.intersect(list), LogTarget::Row(i)));
    }

    // 详情栏收起时不画分隔线，在列表下方时画一道横线且不可拖动。
    if parts.details.w > 0.0 && parts.details.h > 0.0 {
        if parts.stacked {
            let line = Rect::new(list.x, list.bottom() - 1.0, list.w, 1.0);
            frame.rect(line, p.separator);
        } else if app.log_details_shown() >= 1.0 {
            draw_divider(app, frame, parts, hits);
        } else {
            let top = parts.header.y;
            let h = list.bottom() - top;
            frame.rect(Rect::new(list.right() - 1.0, top, 1.0, h), p.separator);
        }
    }
    // 作者一列的左边缘：左右拖动改宽度，悬停、拖动时画一道强调色的竖线。
    if columns.author.is_some() {
        let edge = Rect::new(author_x - 4.0, list.y, 8.0, list.h);
        let active =
            app.log_column_dragging() || app.pointer.hover == Hover::Log(LogTarget::AuthorEdge);
        if active {
            frame.rect(Rect::new(author_x - 1.0, list.y, 2.0, list.h), p.accent);
        }
        hits.insert(0, (edge, LogTarget::AuthorEdge));
    }
}

/// 列表右边显示哪几列（见 `LogColumn`）。
#[derive(Clone, Copy)]
struct Columns {
    /// 作者一列完全展开时的宽度（逻辑像素）；不显示时为 `None`。
    author: Option<f32>,
    /// 是否显示时间。
    date: bool,
    /// 是否显示提交号。
    hash: bool,
}

/// 绘制一行右侧的作者（头像加名字，或仅头像）、时间（右对齐）和提交号，不显示的列不画。
///
/// `show` 是名字的显示程度（0 到 1），名字按该值淡入；为 0 时只绘制头像。
/// 时间、提交号使用等宽字体，各行逐位对齐，便于浏览。
#[allow(clippy::too_many_arguments)]
fn draw_author_and_time(
    app: &App,
    frame: &mut Frame<'_>,
    commit: &Commit,
    (author_x, (date_x, date_w), hash_x, row, show): (f32, (f32, f32), f32, Rect, f32),
    columns: Columns,
    now: i64,
    list: Rect,
    hits: &mut Vec<(Rect, LogTarget)>,
    i: usize,
) {
    let p = &*app.palette;
    let (y, lh) = (row.y, row.h);
    if let Some(author_w) = columns.author {
        let clip = Rect::new(author_x, y, date_x - author_x - 8.0, lh).intersect(list);
        draw_avatar(app, frame, commit, (author_x + 8.0, y + lh / 2.0), clip);
        // 头像的可点击范围：宽 16 逻辑像素、高为整行，略大于头像本身。
        let avatar = Rect::new(author_x, y, 16.0, lh).intersect(list);
        hits.push((avatar, LogTarget::Avatar(i)));
        if show > 0.0 {
            // 按完全展开后的宽度截短，展开过程中由该列裁切，「…」的位置不随展开变化。
            let room = author_w - AUTHOR_PAD;
            let name = truncate_end(frame, &commit.author, app.fonts.ui_small, room);
            let ink = p.text_muted.alpha(p.text_muted.a * show);
            ui_text_small(frame, app, author_x + 22.0, row, &name, ink, clip);
        }
    }
    if columns.hash {
        let clip = Rect::new(hash_x, y, list.right() - hash_x, lh).intersect(list);
        mono(
            app,
            frame,
            (hash_x + 12.0, row),
            short(&commit.oid),
            p.text_dim,
            clip,
        );
    }
    if !columns.date {
        return;
    }
    // 等宽字体、右对齐，使各行的时、分逐位对齐（见 `list_time`）。
    let time = list_time(commit, now);
    // 作者一列在时间左边让出 8：较长的写法（英文的「Yesterday」）可以伸进这一段。
    let clip = Rect::new(date_x - 8.0, y, date_w + 8.0, lh).intersect(list);
    let w = frame.measure(Font::mono(app.fonts.ui_small), &time);
    mono(
        app,
        frame,
        (date_x + date_w - w, row),
        &time,
        p.text_dim,
        clip,
    );
}

/// 算出时间一列的宽度（逻辑像素）：列表中时间各种写法（今天、昨天、今年、往年）里最宽的一种，
/// 加上左边的留白；字号和界面语言都没变时沿用上次的结果。
fn fit_log_date(app: &mut App, frame: &mut Frame<'_>) {
    let size = app.fonts.ui_small;
    let key = (size.to_bits(), inlay_i18n::locale());
    if app.git.log.date_fit.is_some_and(|(k, _)| k == key) {
        return;
    }
    let forms = [
        t!("git-time-today", time = "00:00"),
        t!("git-time-yesterday", time = "00:00"),
        "00-00 00:00".to_owned(),
        "0000-00-00".to_owned(),
    ];
    let widest = (forms.iter())
        .map(|form| frame.measure(Font::mono(size), form))
        .fold(0.0, f32::max);
    app.git.log.date_fit = Some((key, (widest + DATE_PAD).ceil()));
}

/// 按日志文档 `id` 已读取的提交中最宽的作者名字算出作者一列的宽度（见
/// [`crate::app::git::log::author_fit`]）；依据（[`crate::app::git::log::AuthorFitKey`]）没变时
/// 沿用上次的结果。
fn fit_log_author(app: &mut App, frame: &mut Frame<'_>, id: DocumentId) {
    let Some(doc) = app.log_document(id) else {
        return;
    };
    let Some(view) = doc.panel_ref::<LogView>() else {
        return;
    };
    let size = app.fonts.ui_small;
    let key = (
        doc.id,
        view.generation(),
        view.stale,
        view.commits.len(),
        size.to_bits(),
    );
    if app.git.log.author_fit.is_some_and(|(k, _)| k == key) {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    let widest = (view.commits.iter())
        .filter(|c| seen.insert(c.author.as_str()))
        .map(|c| frame.measure(Font::ui(size), &c.author))
        .fold(0.0, f32::max);
    app.git.log.author_fit = Some((key, crate::app::git::log::author_fit(widest)));
}

/// 返回可点击的提交号的颜色：平时为强调色，悬停时为正文色。
fn link(p: &Palette, hovered: bool) -> Color {
    if hovered { p.text } else { p.accent }
}

/// 用等宽字体绘制一段文字（提交号），在 `row` 内垂直居中，返回末尾的 x 坐标（逻辑像素）。
pub(in crate::view) fn mono(
    app: &App,
    frame: &mut Frame<'_>,
    (x, row): (f32, Rect),
    text: &str,
    color: Color,
    clip: Rect,
) -> f32 {
    let (ascent, descent) = (app.metrics.mono.ascent, app.metrics.mono.descent);
    let size = app.fonts.ui_small;
    let scale = size / app.fonts.code;
    let baseline = baseline_in(row, ascent * scale, descent * scale);
    frame.text(Font::mono(size), (x, baseline), text, color, clip)
}

/// 把一段文字按宽度 `width`（逻辑像素）折行，返回各行的文字；折行规则见
/// [`crate::layout::wrap_text`]。
pub(in crate::view) fn wrap<'a>(
    frame: &mut Frame<'_>,
    size: f32,
    text: &'a str,
    width: f32,
) -> Vec<&'a str> {
    crate::layout::wrap_text(text, width, |s| frame.measure(Font::ui(size), s))
}

#[cfg(test)]
mod tests;

/// 返回 `text` 中不区分大小写匹配 `needle` 的各段（字节范围，互不重叠）；`needle` 为空时返回空。
fn matches(text: &str, needle: &str) -> Vec<Range<usize>> {
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    // 从 `start` 起匹配时返回匹配段的末尾。
    let match_at = |start: usize| {
        let mut chars = text[start..].chars();
        let mut end = start;
        for n in needle.chars() {
            let c = chars.next().filter(|&c| same(c, n))?;
            end += c.len_utf8();
        }
        Some(end)
    };
    let mut found = Vec::new();
    let mut at = 0;
    while !needle.is_empty() && at < text.len() {
        match match_at(at) {
            Some(end) => {
                found.push(at..end);
                at = end;
            }
            None => at += text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    found
}

/// 返回提交图第 `color` 种颜色（[`GraphRow::color`]、[`inlay_core::graph::Segment::color`]）的线色。
pub(in crate::view::git) fn lane_color(p: &Palette, color: u8) -> Color {
    let i = LANE_ORDER[color as usize % LANE_ORDER.len()];
    p.badges[i % p.badges.len()].0
}
