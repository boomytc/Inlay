//! 提交历史一组的绘制：提交图、说明、引用徽章、时间，以及尚未推送、尚未拉取的标记。

use inlay_editor::git::recent::{Recent, RecentScope, Side};

use super::*;
use crate::app::{HistoryLine, HistoryTarget, PickerPart};
use crate::view::git::log::{
    BADGE_GAP, GraphStyle, badges, badges_width, draw_badges, draw_graph_row, fit_badges,
};

/// 提交图最多画的车道数（条）：侧栏较窄，更多的车道压在最右边一条上，给说明留出宽度。
const HISTORY_LANES: usize = 4;
/// 提交图中相邻两条车道的间距（逻辑像素）。
///
/// 取自调参：比日志的车道窄，侧栏中提交图更紧凑；圆点之间仍留有间隙，并排的线可以区分。
const HISTORY_LANE: f32 = 10.0;
/// 提交图第一条车道的中心与标题的箭头对齐：车道的左边离行左边的距离（逻辑像素）。
const GRAPH_LEFT: f32 = ARROW - HISTORY_LANE / 2.0;
/// 说明离提交图右边的距离（逻辑像素）：只有一条车道时说明与标题的文字对齐。
const SUBJECT_GAP: f32 = STASH_TITLE - GRAPH_LEFT - HISTORY_LANE;
/// 行右端推送、拉取标记的图标宽度（逻辑像素）。
const MARK_ICON: f32 = 10.0;
/// 行右端推送、拉取标记占的宽度（逻辑像素）：图标右边留 2，与左边的时间相隔 6。
const MARK_ROOM: f32 = MARK_ICON + 8.0;
/// 时间离说明或徽章的最小距离（逻辑像素）。
const TIME_GAP: f32 = 8.0;
/// 引用徽章最多占说明区宽度的比例：侧栏较窄，说明优先，多的徽章收成「+N」。取自调参：三成时
/// 常见的分支名截短后仍可辨认，说明保留一半以上的宽度。
const HISTORY_BADGE_SHARE: f32 = 0.3;
/// 说明区窄于该宽度（逻辑像素）时不显示时间，先保证说明可读。取自调参：约六个汉字。
const TIME_MIN_ROOM: f32 = 140.0;

/// 提交历史标题行内筛选按钮文字的最大宽度（逻辑像素）：长分支名截断，给右侧操作按钮留出空间。
const SCOPE_TEXT_MAX: f32 = 56.0;
/// 提交历史标题行内筛选按钮（带文字时）左侧图标中心离按钮左边缘的距离（逻辑像素）。
const SCOPE_ICON_X: f32 = 9.0;
/// 提交历史标题行内筛选按钮（带文字时）文字左边缘离按钮左边缘的距离（逻辑像素）。
const SCOPE_TEXT_X: f32 = 17.0;
/// 提交历史标题行内筛选按钮（带文字时）文字右边缘离按钮右边缘的留白（逻辑像素）。
const SCOPE_TEXT_PAD: f32 = 5.0;
/// 提交历史标题行内工具按钮之间的水平间距（逻辑像素）。
const HISTORY_TOOL_GAP: f32 = 2.0;

/// 绘制提交历史一组：上沿一条分隔线，标题是箭头和「提交历史」，展开时右端显示分支范围筛选、
/// 定位 HEAD、获取、拉取和推送按钮，收起时仅保留标题；展开时每个提交一行，正在查看的提交铺选中的
/// 底色，还有更早的提交时最后一行在日志中查看。行多于显示的行数时在组内滚动，上下两端有内容未显示时
/// 渐隐。
pub(super) fn draw_history(
    app: &App,
    frame: &mut Frame<'_>,
    parts: &CommitParts,
    hits: &mut Vec<(Rect, CommitTarget)>,
) {
    let (Some(area), Some(recent)) = (parts.history, app.git.commit.history.recent.as_ref()) else {
        return;
    };
    let hidden = app.history_hidden();
    let p = &*app.palette;
    let clip = app.layout.sidebar.intersect(area);
    let active = !hidden && (app.history_dividing() || app.pointer.hover == Hover::HistoryDivider);
    let (line, color) = if active {
        (Rect::new(area.x, area.y, area.w, 2.0), p.accent)
    } else {
        (Rect::new(area.x, area.y, area.w, 1.0), p.separator)
    };
    frame.rect_clipped(line, 0.0, color, clip);
    let band = |y: f32| Rect::new(area.x + 8.0, y, area.w - 16.0, COMMIT_ROW);
    let shade = |band: Rect| Rect::new(band.x, band.y + 1.0, band.w, band.h - 2.0);

    let head = band(area.y + crate::app::DRAWER_TOP);
    let title_target = CommitTarget::History(HistoryTarget::Title);
    if !hidden && app.pointer.hover == Hover::Commit(title_target) {
        frame.rect_clipped(shade(head), RADIUS_ROW, p.hover, clip);
    }
    let cy = head.y + head.h / 2.0;
    let turned = app.history_chevron() * FRAC_PI_2;
    icons::chevron_turned(frame, (head.x + ARROW, cy), 6.0, turned, p.text_dim, clip);
    let size = app.fonts.ui_small;
    let at = (head.x + STASH_TITLE, head);
    let title_end = label(
        frame,
        app,
        size,
        at,
        t!("git-history-group"),
        p.text_muted,
        clip,
    );
    let mut still = Vec::new();
    let open = app.git.commit.history.drawer.open;
    if open {
        let tool_hits = if hidden { &mut still } else { &mut *hits };
        draw_history_tools(app, frame, head, title_end + 6.0, clip, tool_hits);
    }
    if !hidden {
        let hit = head.intersect(clip);
        if hit.w > 0.0 && hit.h > 0.0 {
            hits.push((hit, title_target));
        }
    }
    let moving = app.git.commit.history.drawer.motion.is_some();
    if !open && !moving {
        return;
    }
    // 展开、收起或因日志隐藏的过渡途中各行还没停稳，不响应点击。
    let hits = if moving || hidden { &mut still } else { hits };
    let Some(rows) = app.history_rows_area() else {
        return;
    };
    let rows_clip = clip.intersect(rows);
    let style = GraphStyle {
        height: COMMIT_ROW,
        bg: p.sidebar_bg,
        lanes: HISTORY_LANES,
        lane: HISTORY_LANE,
    };
    let graph_x = head.x + GRAPH_LEFT;
    // 说明紧接本行的提交图：只用到主线的行不为其他行的分支留出空白。
    let text_x =
        |lanes: usize| graph_x + lanes.clamp(1, HISTORY_LANES) as f32 * HISTORY_LANE + SUBJECT_GAP;
    let marks = recent.sides.iter().any(|side| *side != Side::Both);
    let viewing = app.combined_commit().map(|c| c.oid.as_str());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    for (n, line) in app.history_lines().into_iter().enumerate() {
        let row = band(rows.y + n as f32 * COMMIT_ROW - app.git.commit.history.scroll);
        if row.bottom() <= rows_clip.y || row.y >= rows_clip.bottom() {
            continue;
        }
        let grab = row.intersect(rows_clip);
        match line {
            HistoryLine::Commit(i) => {
                let target = CommitTarget::History(HistoryTarget::Commit(i));
                let hovered = app.pointer.hover == Hover::Commit(target);
                let selected = viewing == Some(recent.commits[i].oid.as_str());
                let fill = row_color(p, selected, false, hovered);
                if let Some(color) = fill {
                    frame.rect_clipped(shade(row), RADIUS_ROW, color, rows_clip);
                }
                let lanes = recent.graph.get(i).map_or(1, |g| g.width);
                let cells = (graph_x, text_x(lanes), marks, now);
                draw_commit_row(
                    app,
                    frame,
                    (row, cells),
                    (recent, i),
                    (style, fill),
                    rows_clip,
                );
                if grab.w > 0.0 && grab.h > 0.0 {
                    hits.push((grab, target));
                }
            }
            HistoryLine::More => {
                let target = CommitTarget::History(HistoryTarget::More);
                if app.pointer.hover == Hover::Commit(target) {
                    frame.rect_clipped(shade(row), RADIUS_ROW, p.hover, rows_clip);
                }
                let text = t!("git-history-more");
                ui_text_small(frame, app, text_x(1), row, text, p.text_muted, rows_clip);
                if grab.w > 0.0 && grab.h > 0.0 {
                    hits.push((grab, target));
                }
            }
            HistoryLine::Empty => {
                let text = t!("git-history-empty");
                ui_text_small(frame, app, text_x(1), row, text, p.text_dim, rows_clip);
            }
        }
    }
    draw_history_fades(app, frame, rows_clip);
}

/// 返回提交历史标题栏筛选按钮上显示的短标签。
fn history_scope_label(app: &App) -> Cow<'_, str> {
    match &app.git.commit.history.scope {
        RecentScope::Auto => Cow::Borrowed(t!("git-history-scope-auto")),
        RecentScope::All => Cow::Borrowed(t!("git-history-scope-all")),
        RecentScope::Local => Cow::Borrowed(t!("git-history-scope-local")),
        RecentScope::Remote => Cow::Borrowed(t!("git-history-scope-remote")),
        RecentScope::Ref { label, .. } => Cow::Borrowed(label.as_str()),
    }
}

/// 返回当前正在后台执行的远程操作是否对应 `target`（用于在标题栏原地旋转对应图标）。
fn history_op_running(app: &App, target: HistoryTarget) -> bool {
    let Some(running) = app.git.branch.running.as_deref() else {
        return false;
    };
    match target {
        HistoryTarget::Fetch => running == t!("git-op-fetch"),
        HistoryTarget::Pull => {
            running == t!("git-op-pull")
                || running == t!("git-op-pull-rebase")
                || running == t!("git-op-pull-merge")
        }
        HistoryTarget::Push => running == t!("git-op-push"),
        _ => false,
    }
}

/// 绘制提交历史标题行右端的工具栏：`[⑂ 范围] [◎ 定位 HEAD] [Fetch] [Pull] [Push]`（展开时显示）。
///
/// 侧栏较窄时优先收起筛选文字仅留图标，再按优先级依次隐藏次要按钮，避免与左侧标题重叠。
fn draw_history_tools(
    app: &App,
    frame: &mut Frame<'_>,
    head: Rect,
    left_limit: f32,
    clip: Rect,
    hits: &mut Vec<(Rect, CommitTarget)>,
) {
    let p = &*app.palette;
    let size = app.fonts.ui_small;
    let right_edge = end_slot(head).right();
    let avail = (right_edge - left_limit).max(0.0);
    if avail < ACTION {
        return;
    }

    // 侧栏窄时按优先级逐级降级：先压缩筛选文字，再收起为纯图标，最后依次隐藏定位 HEAD、获取、推送、拉取。
    const ALL_ICONS: [HistoryTarget; 4] = [
        HistoryTarget::LocateHead,
        HistoryTarget::Fetch,
        HistoryTarget::Pull,
        HistoryTarget::Push,
    ];
    let step = ACTION + HISTORY_TOOL_GAP;
    let all_icons_w =
        ALL_ICONS.len() as f32 * ACTION + (ALL_ICONS.len() - 1) as f32 * HISTORY_TOOL_GAP;

    let raw_label = history_scope_label(app);
    let scope_room = avail - HISTORY_TOOL_GAP - all_icons_w;
    let max_label_w = SCOPE_TEXT_MAX.min((scope_room - SCOPE_TEXT_X - SCOPE_TEXT_PAD).floor());
    let (show_scope_text, shown_label, scope_full_w, icons): (
        bool,
        Cow<'_, str>,
        f32,
        Vec<HistoryTarget>,
    ) = if max_label_w >= 20.0 {
        let shown = fit(frame, &raw_label, size, max_label_w, false);
        let label_w = frame.measure(Font::ui(size), &shown);
        let full_w = (SCOPE_TEXT_X + label_w + SCOPE_TEXT_PAD).ceil();
        if full_w <= scope_room {
            (true, shown, full_w, ALL_ICONS.to_vec())
        } else {
            (false, Cow::Borrowed(""), ACTION, ALL_ICONS.to_vec())
        }
    } else if scope_room >= ACTION {
        (false, Cow::Borrowed(""), ACTION, ALL_ICONS.to_vec())
    } else {
        // 降级顺序保留核心项：优先保留 Pull、Push、Fetch、LocateHead。
        let drop_order = [
            HistoryTarget::LocateHead,
            HistoryTarget::Fetch,
            HistoryTarget::Push,
            HistoryTarget::Pull,
        ];
        let mut kept: Vec<HistoryTarget> = ALL_ICONS.to_vec();
        for drop in drop_order {
            let needed = ACTION + kept.len() as f32 * step;
            if needed <= avail {
                break;
            }
            kept.retain(|t| *t != drop);
        }
        (false, Cow::Borrowed(""), ACTION, kept)
    };

    let y = head.y + (head.h - ACTION) / 2.0;
    let mut cursor = right_edge;
    let status = app.git.status.as_ref();
    let ahead = status.map_or(0, |s| s.ahead);
    let behind = status.map_or(0, |s| s.behind);
    let unpublished = app.on_branch() && !app.git.remotes.is_empty() && !app.has_upstream();

    // 从右往左排布各个图标按钮，最右端与改动列表行尾按钮列对齐。
    for &target in icons.iter().rev() {
        let rect = Rect::new(cursor - ACTION, y, ACTION, ACTION);
        cursor = rect.x - HISTORY_TOOL_GAP;
        let hit = rect.intersect(clip);
        let commit_target = CommitTarget::History(target);
        let spinning = history_op_running(app, target);
        let enabled = match target {
            HistoryTarget::LocateHead => app.history_head_index().is_some(),
            HistoryTarget::Fetch => app.picker_action_enabled(PickerPart::Fetch),
            HistoryTarget::Pull => app.picker_action_enabled(PickerPart::Pull),
            HistoryTarget::Push => app.picker_action_enabled(PickerPart::Push),
            _ => false,
        };
        let accent = match target {
            HistoryTarget::Pull => enabled && behind > 0,
            HistoryTarget::Push => enabled && (ahead > 0 || unpublished),
            _ => false,
        };
        let hovered = enabled && app.pointer.hover == Hover::Commit(commit_target);
        draw_button(frame, p, rect, clip, hovered, false);
        let color = if spinning {
            p.text_muted
        } else if accent {
            p.accent
        } else if !enabled {
            p.text_dim
        } else if hovered {
            p.text
        } else {
            p.text_muted
        };
        let c = center(rect);
        match target {
            HistoryTarget::LocateHead => icons::locate(frame, c, color, clip),
            HistoryTarget::Fetch if spinning => {
                icons::spinner(frame, c, 5.0, icons::spin_turn(), color, clip);
            }
            HistoryTarget::Fetch => icons::git_fetch(frame, c, color, clip),
            HistoryTarget::Pull if spinning => {
                icons::spinner(frame, c, 5.0, icons::spin_turn(), color, clip);
            }
            HistoryTarget::Pull => icons::git_pull(frame, c, color, clip),
            HistoryTarget::Push if spinning => {
                icons::spinner(frame, c, 5.0, icons::spin_turn(), color, clip);
            }
            HistoryTarget::Push => icons::git_push(frame, c, color, clip),
            _ => {}
        }
        // 不可用时也记下命中区，以便悬停提示写明原因，点击由 press_history 忽略。
        if hit.w > 0.0 && hit.h > 0.0 {
            hits.push((hit, commit_target));
        }
    }

    // 最左端绘制分支范围筛选按钮（`⑂ 自动` 或纯图标 `⑂`）。
    let scope_w = if show_scope_text {
        scope_full_w
    } else {
        ACTION
    };
    if cursor - scope_w >= left_limit - 0.5 {
        let rect = Rect::new(cursor - scope_w, y, scope_w, ACTION);
        let hit = rect.intersect(clip);
        let target = CommitTarget::History(HistoryTarget::Scope);
        let open = app.picker_filters_history();
        let hovered = app.pointer.hover == Hover::Commit(target);
        let filtered = app.git.commit.history.scope != RecentScope::Auto;
        draw_button(frame, p, rect, clip, hovered, open);
        let color = if open || hovered {
            p.text
        } else if filtered {
            p.accent
        } else {
            p.text_muted
        };
        let cy = rect.y + rect.h / 2.0;
        if show_scope_text {
            icons::branch_small(frame, (rect.x + SCOPE_ICON_X, cy), color, clip);
            ui_text_small(
                frame,
                app,
                rect.x + SCOPE_TEXT_X,
                rect,
                &shown_label,
                color,
                clip,
            );
        } else {
            icons::branch_small(frame, center(rect), color, clip);
        }
        if hit.w > 0.0 && hit.h > 0.0 {
            hits.push((hit, target));
        }
    }
}

/// 组内的行上下有内容未露出时，在 `rows` 的上沿、下沿画渐隐，表明可以滚动。
fn draw_history_fades(app: &App, frame: &mut Frame<'_>, rows: Rect) {
    use crate::view::workspace::top_bar::TAB_FADE;
    let height = TAB_FADE.min(rows.h / 2.0);
    if height <= 0.0 {
        return;
    }
    let scroll = app.git.commit.history.scroll;
    let below = app.history_max_scroll() - scroll;
    let color = app.palette.sidebar_bg;
    frame.within(rows, |frame| {
        let top = Rect::new(rows.x, rows.y, rows.w, height);
        let strength = (scroll / TAB_FADE).min(1.0);
        if strength > 0.0 {
            frame.with_opacity(strength, |frame| fade_down(frame, top, color));
        }
        let bottom = Rect::new(rows.x, rows.bottom() - height, rows.w, height);
        let strength = (below / TAB_FADE).min(1.0);
        if strength > 0.0 {
            frame.with_opacity(strength, |frame| fade_up(frame, bottom, color));
        }
    });
}

/// 绘制一个提交的一行：提交图、说明和引用徽章，右端是时间和推送、拉取标记。
///
/// `cells` 是提交图的左边、说明的左边、是否为标记留出一列，以及现在的 Unix 秒；`fill` 是行的
/// 底色（选中、悬停时），提交图中淡化的线与它混色。
fn draw_commit_row(
    app: &App,
    frame: &mut Frame<'_>,
    (row, (graph_x, text_x, marks, now)): (Rect, (f32, f32, bool, i64)),
    (recent, i): (&Recent, usize),
    (style, fill): (GraphStyle, Option<Color>),
    clip: Rect,
) {
    let p = &*app.palette;
    let commit = &recent.commits[i];
    let side = recent.sides.get(i).copied().unwrap_or(Side::Both);
    if let Some(graph) = recent.graph.get(i) {
        let mut ignored = Vec::new();
        let at = (style, graph_x, row.y, fill);
        draw_graph_row(
            app,
            frame,
            (graph, None, &[]),
            (commit, i),
            at,
            clip,
            &mut ignored,
        );
    }
    let mut right = row.right() - END_PAD;
    if marks {
        let cx = right - 2.0 - MARK_ICON / 2.0;
        let cy = row.y + row.h / 2.0;
        match side {
            Side::Outgoing => icons::push_small(frame, (cx, cy), p.accent, clip),
            Side::Incoming => icons::pull_small(frame, (cx, cy), p.text_muted, clip),
            Side::Both => {}
        }
        right -= MARK_ROOM;
    }
    let size = app.fonts.ui_small;
    if right - text_x >= TIME_MIN_ROOM {
        let time = display_local(&commit.local, commit.time, now);
        let w = frame.measure(Font::ui(size), &time);
        ui_text_small(frame, app, right - w, row, &time, p.text_dim, clip);
        right -= w + TIME_GAP;
    }
    let room = (right - text_x).max(0.0);
    let fitted = fit_badges(app, frame, &badges(p, commit), room * HISTORY_BADGE_SHARE);
    let badges_w = badges_width(app, frame, &fitted);
    let gap = if fitted.is_empty() { 0.0 } else { BADGE_GAP };
    let subject_room = (room - badges_w - gap).max(0.0);
    let subject = fit(frame, &commit.subject, app.fonts.ui, subject_room, false);
    // 尚未拉取的提交还不在工作区中，合并提交只是汇合：两者的说明都用次要色。
    let quiet = side == Side::Incoming || commit.parents.len() > 1;
    let color = if quiet { p.text_muted } else { p.text };
    let area = clip.intersect(Rect::new(text_x, row.y, subject_room, row.h));
    let end = label(
        frame,
        app,
        app.fonts.ui,
        (text_x, row),
        &subject,
        color,
        area,
    );
    if !fitted.is_empty() {
        draw_badges(app, frame, (end + gap, row), &fitted, clip);
    }
}

/// 详情卡片的宽度（逻辑像素）。取自调参：一行约 28 个汉字，说明的段落不至于折得过碎。
const CARD_W: f32 = 380.0;
/// 详情卡片的内边距（逻辑像素）。取自调参：与悬停提示的留白相近，卡片显得紧凑。
const CARD_PAD: f32 = 10.0;
/// 详情卡片中一行文字的高度（逻辑像素），与悬停提示相同。
const CARD_LINE: f32 = 18.0;
/// 详情卡片中首行与说明之间、分隔线上下的留白（逻辑像素）。
const CARD_GAP: f32 = 6.0;
/// 详情卡片与侧栏边缘的距离（逻辑像素）。
const CARD_OFFSET: f32 = 6.0;
/// 说明最多显示的行数（行），更长时截断；完整的说明在日志中查看。取自调参：常见的说明不截断，
/// 卡片不超过侧栏高度的一半。
const CARD_MESSAGE_LINES: usize = 12;

/// 绘制鼠标停在第 `i` 个提交上时的详情卡片：首行是作者、时间和短提交号，之后是完整的说明，
/// 分隔线下是改动的统计。
///
/// 卡片放在侧栏旁（右侧放不下时在左侧），首行与该行对齐，不超出窗口；宽度随内容、不超过
/// [`CARD_W`]。说明的首段用正文色，其余段落用次要色。说明和统计尚未读取完时先写说明的首行。
pub(in crate::view) fn draw_history_card(app: &App, frame: &mut Frame<'_>, i: usize, opacity: f32) {
    let Some((commit, _)) = app.git.commit.history.commit(i) else {
        return;
    };
    let target = CommitTarget::History(HistoryTarget::Commit(i));
    let Some(&(row, _)) = app.hits.commit.iter().find(|(_, t)| *t == target) else {
        return;
    };
    let p = &*app.palette;
    let size = app.fonts.ui_small;
    let window = app.layout.window;
    let room = CARD_W.min(window.w - 8.0) - 2.0 * CARD_PAD;
    let state = app.history_card(i);
    let card = match state {
        Some(crate::app::CardState::Ready(card)) => Some(card),
        _ => None,
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    // 作者，相对时间（本机时间）；较早的提交只写本机时间。
    let relative = display_local(&commit.local, commit.time, now);
    let time = match relative == commit.local {
        true => relative,
        false => t!(
            "git-history-card-time",
            relative = relative,
            absolute = commit.local.as_str()
        ),
    };
    let byline = t!("git-history-card-byline", time = time);
    let message = card.map_or(commit.subject.as_str(), |c| c.message.trim_end());
    let lines = card_lines(frame, size, message, room);
    let stats = card_stats(app, state);
    let short = crate::app::git::log::short(&commit.oid);
    let mut measure = |text: &str| frame.measure(Font::ui(size), text);
    let short_w = measure(short);
    let header = measure(&commit.author) + measure(&byline) + 2.0 * CARD_GAP + short_w;
    let stats_w = stats.iter().map(|(text, _)| measure(text)).sum::<f32>()
        + STATS_GAP * stats.len().saturating_sub(1) as f32;
    let mut content = header.max(stats_w);
    for line in &lines {
        content = content.max(measure(line));
    }
    let width = content.min(room) + 2.0 * CARD_PAD;
    // 段落之间的空行只占半行。
    let line_h = |text: &str| {
        if text.is_empty() {
            CARD_LINE / 2.0
        } else {
            CARD_LINE
        }
    };
    let message_h: f32 = lines.iter().map(|line| line_h(line)).sum();
    let height = 2.0 * CARD_PAD + 2.0 * CARD_LINE + message_h + 3.0 * CARD_GAP + 1.0;
    let sidebar = app.layout.sidebar;
    let x = match sidebar.right() + CARD_OFFSET + width <= window.right() - 4.0 {
        true => sidebar.right() + CARD_OFFSET,
        false => sidebar.x - CARD_OFFSET - width,
    };
    // 换到另一个提交时从原来的行滑过来。
    let slide =
        (app.git.commit.history.card_slide).map_or(0.0, crate::app::animation::Spring::value);
    let y = row.y + row.h / 2.0 - CARD_PAD - CARD_LINE / 2.0 + slide;
    let bottom = (window.bottom() - height - 4.0).max(4.0);
    let rect = Rect::new(x.max(4.0), y.clamp(4.0, bottom), width, height);
    frame.with_opacity(opacity, |frame| {
        crate::view::draw_card(frame, p, rect, RADIUS_POPUP, p.popup_bg);
        let left = rect.x + CARD_PAD;
        let inner = width - 2.0 * CARD_PAD;
        let mut y = rect.y + CARD_PAD;
        let line = |y: f32, h: f32| Rect::new(rect.x, y, rect.w, h);
        let x = ui_text_small(
            frame,
            app,
            left,
            line(y, CARD_LINE),
            &commit.author,
            p.text,
            rect,
        );
        ui_text_small(
            frame,
            app,
            x,
            line(y, CARD_LINE),
            &byline,
            p.text_muted,
            rect,
        );
        let at = rect.right() - CARD_PAD - short_w;
        ui_text_small(
            frame,
            app,
            at,
            line(y, CARD_LINE),
            short,
            p.text_muted,
            rect,
        );
        y += CARD_LINE + CARD_GAP;
        // 首段（说明的标题）用正文色，空行之后的段落用次要色。
        let mut color = p.text;
        for text in &lines {
            if text.is_empty() {
                color = p.text_muted;
            }
            let h = line_h(text);
            ui_text_small(frame, app, left, line(y, h), text, color, rect);
            y += h;
        }
        y += CARD_GAP;
        frame.rect_clipped(Rect::new(left, y, inner, 1.0), 0.0, p.separator, rect);
        y += 1.0 + CARD_GAP;
        let mut x = left;
        for (text, color) in &stats {
            x = ui_text_small(frame, app, x, line(y, CARD_LINE), text, *color, rect) + STATS_GAP;
        }
    });
}

/// 详情卡片中改动统计各项之间的距离（逻辑像素）。
const STATS_GAP: f32 = 8.0;

/// 把说明 `message` 按宽度 `room`（逻辑像素）折行；超过 [`CARD_MESSAGE_LINES`] 行时截断，
/// 最后一行末尾加省略号。空行保留，分开段落。
fn card_lines<'a>(
    frame: &mut Frame<'_>,
    size: f32,
    message: &'a str,
    room: f32,
) -> Vec<Cow<'a, str>> {
    let mut lines: Vec<Cow<'a, str>> = Vec::new();
    for paragraph in message.lines() {
        let measure = |text: &str| frame.measure(Font::ui(size), text);
        let wrapped = crate::layout::wrap_text(paragraph, room, measure);
        match wrapped.is_empty() {
            true => lines.push(Cow::Borrowed("")),
            false => lines.extend(wrapped.into_iter().map(Cow::Borrowed)),
        }
    }
    if lines.len() > CARD_MESSAGE_LINES {
        lines.truncate(CARD_MESSAGE_LINES);
        let last = lines.pop().unwrap_or_default();
        lines.push(Cow::Owned(format!("{last}…")));
    }
    lines
}

/// 返回详情卡片中改动统计的各段文字和颜色：文件数，之后是增加和删除的行数，后两项用差异的
/// 颜色；尚未读取完时是「正在读取」，读取失败时写明。
fn card_stats(app: &App, state: Option<&crate::app::CardState>) -> Vec<(String, Color)> {
    use crate::app::CardState;
    let p = &*app.palette;
    let card = match state {
        Some(CardState::Ready(card)) => card,
        Some(CardState::Failed) => {
            return vec![(t!("git-history-card-failed").to_owned(), p.text_muted)];
        }
        _ => {
            let text = t!("git-log-details-loading-files").to_owned();
            return vec![(text, p.text_muted)];
        }
    };
    vec![
        (
            t!("git-history-card-files", count = card.files),
            p.text_muted,
        ),
        (
            t!("git-history-card-added", count = card.added),
            p.git_added,
        ),
        (
            t!("git-history-card-removed", count = card.removed),
            p.git_deleted,
        ),
    ]
}
