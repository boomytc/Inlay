//! 右上角提示栈（Sonner 风格叠放、悬停展开、右滑关闭、同来源就地变形）的绘制。

use super::*;
use crate::app::animation::{AnimKey, LayoutKey, SpringPreset};
use crate::app::{Hover, Notice, NoticeAction, NoticeHit};

/// 提示条出现时滑动的距离（逻辑像素）：从角上往下滑出来。
const NOTICE_SLIDE: f32 = 6.0;
/// 折叠态底层垫片相对顶卡向下和向内的缩进步长（逻辑像素）。
const PEEK_STEP: f32 = 6.0;

struct MeasuredNotice {
    index: usize,
    id: u64,
    live: bool,
    live_pos: Option<usize>,
    rect: Rect,
    opacity: f32,
    dx: f32,
    dy: f32,
    detail_h: f32,
    button_w: f32,
    close_w: f32,
    message: String,
    detail: Option<String>,
}

/// 绘制右上角的提示栈（进行中或未查看错误置顶，其余多条折叠并在悬停时展开）；
/// 返回正在显示且可交互的各条提示位置。
pub(in crate::view) fn draw_notice_stack(app: &mut App, frame: &mut Frame<'_>) -> Vec<NoticeHit> {
    let cards = app.notices.cards();
    if cards.is_empty() {
        return Vec::new();
    }

    let disk = app.hits.conflict_card.as_ref().map(|(card, _)| *card);
    let base_top = match app.hits.merge_card.or(disk) {
        Some(card) => card.bottom(),
        None => app.overlay_top(),
    } + NOTICE_MARGIN;

    let expand = app.motion.animator.spring_value(
        AnimKey::NoticeExpand,
        f32::from(u8::from(app.notices.expanded)),
    );
    let expanding = app.motion.animator.spring(AnimKey::NoticeExpand).is_some();

    let mut cursor_y = base_top;
    let mut pinned = Vec::new();
    let mut stackable = Vec::new();

    for (index, notice) in cards.iter().enumerate() {
        let is_pinned = notice.busy() || (notice.kind == NoticeKind::Error && notice.unseen_error);
        if is_pinned {
            let item = measure_notice(app, frame, notice, index, cursor_y, None);
            let share = leave_share(notice);
            cursor_y += (item.rect.h + NOTICE_MARGIN) * share;
            pinned.push(item);
        } else {
            stackable.push((index, notice));
        }
    }

    let stack_top = cursor_y;
    let mut stack_items = Vec::with_capacity(stackable.len());
    let mut expanded_y = stack_top;
    let mut live_rank = 0usize;
    for (index, notice) in stackable {
        let live_pos = if notice.live() {
            let pos = live_rank;
            live_rank += 1;
            Some(pos)
        } else {
            None
        };
        let y = match live_pos {
            None | Some(0) => stack_top,
            Some(_) => stack_top + (expanded_y - stack_top) * expand,
        };
        let mut item = measure_notice(app, frame, notice, index, y, live_pos);
        if live_pos.is_some_and(|pos| pos > 0) {
            item.opacity *= expand;
        }
        let share = leave_share(notice);
        expanded_y += (item.rect.h + NOTICE_MARGIN) * share;
        stack_items.push(item);
    }

    let animate = app.animate_ready();
    for item in pinned.iter_mut().chain(stack_items.iter_mut()) {
        let snap_for_expand = expanding && item.live_pos.is_some_and(|pos| pos > 0);
        if !animate || snap_for_expand {
            app.motion
                .animator
                .snap_rect(LayoutKey::NoticeCard(item.id), item.rect);
        } else {
            item.rect = app.motion.animator.track_rect(
                LayoutKey::NoticeCard(item.id),
                item.rect,
                SpringPreset::Layout,
                true,
            );
        }
    }

    let mut hits = Vec::new();
    for item in &pinned {
        if let Some(hit) = render_measured(app, frame, item)
            && item.live
        {
            hits.push(hit);
        }
    }

    let top_live_idx = stack_items.iter().position(|item| item.live_pos == Some(0));
    if let Some(top_idx) = top_live_idx
        && live_rank > 1
        && expand < 0.99
    {
        let top_item = &stack_items[top_idx];
        let peek_count = (live_rank - 1).min(2);
        let collapse = 1.0 - expand;
        for depth in (1..=peek_count).rev() {
            let step = depth as f32 * PEEK_STEP * collapse;
            let peek = Rect::new(
                top_item.rect.x + step + top_item.dx * (1.0 - depth as f32 * 0.25),
                top_item.rect.y + top_item.dy + step,
                (top_item.rect.w - 2.0 * step).max(20.0),
                top_item.rect.h,
            );
            let alpha = top_item.opacity * (1.0 - depth as f32 * 0.14);
            frame.with_opacity(alpha, |frame| {
                draw_card(frame, &app.palette, peek, RADIUS_BAR, app.palette.popup_bg);
            });
        }
    }

    // 底层可堆叠卡片先绘制，顶层活跃卡片最后绘制使其自然遮盖收拢途中的下方卡片。
    for (idx, item) in stack_items.iter().enumerate().rev() {
        if Some(idx) == top_live_idx {
            continue;
        }
        if expand <= 0.01 && item.live {
            continue;
        }
        if let Some(hit) = render_measured(app, frame, item)
            && item.live
            && expand > 0.5
        {
            hits.push(hit);
        }
    }
    if let Some(top_idx) = top_live_idx
        && let Some(hit) = render_measured(app, frame, &stack_items[top_idx])
    {
        hits.push(hit);
    }

    hits
}

fn leave_share(notice: &Notice) -> f32 {
    notice.leaving.map_or(1.0, |clock| 1.0 - clock.progress())
}

fn notice_swipe_dx(app: &App, id: u64) -> f32 {
    if let Some((drag_id, dx)) = app.notices.drag_offset
        && drag_id == id
    {
        return dx;
    }
    app.motion
        .animator
        .spring_value(AnimKey::NoticeDrag(id), 0.0)
}

fn measure_notice(
    app: &App,
    frame: &mut Frame<'_>,
    notice: &Notice,
    index: usize,
    top: f32,
    live_pos: Option<usize>,
) -> MeasuredNotice {
    let area = app.overlay_area();
    let (size, small) = (app.fonts.ui, app.fonts.ui_small);
    let label = notice.action.as_ref().map(NoticeAction::label);
    let button_w = label.map_or(0.0, |label| {
        frame.measure(Font::ui(size), label) + 16.0 + 8.0
    });
    let closable = !notice.busy();
    let close_w = if closable { BUTTON_SMALL + 6.0 } else { 0.0 };
    let pad = NOTICE_TEXT_X + 16.0;
    let room = (area.w - 2.0 * NOTICE_MARGIN - 20.0 - pad - button_w - close_w).max(0.0);
    let message = ellipsize(frame, &notice.text, size, room).into_owned();
    let detail = notice
        .detail
        .as_deref()
        .map(|d| ellipsize(frame, d, small, room).into_owned());
    let text_w = frame.measure(Font::ui(size), &message).max(
        detail
            .as_deref()
            .map_or(0.0, |d| frame.measure(Font::ui(small), d)),
    );
    let width = text_w + pad + button_w + close_w;
    let detail_h = detail
        .as_ref()
        .map_or(0.0, |_| (small * LINE_HEIGHT_RATIO).round());
    let x = area.right() - NOTICE_MARGIN - width;

    let (base_opacity, dy) = match (notice.leaving, notice.entering) {
        (Some(clock), _) => {
            let t = clock.linear();
            (1.0 - t * t, 0.0)
        }
        (None, Some(clock)) => {
            let t = clock.linear();
            let away = (1.0 - t).powi(3);
            (1.0 - (1.0 - t).powi(2), -NOTICE_SLIDE * away)
        }
        (None, None) => (1.0, 0.0),
    };
    let dx = notice_swipe_dx(app, notice.id);
    let swipe_alpha = 1.0 - (dx / 180.0).clamp(0.0, 0.85);
    let rect = Rect::new(x, top.round(), width, NOTICE_H + detail_h);

    MeasuredNotice {
        index,
        id: notice.id,
        live: notice.live(),
        live_pos,
        rect,
        opacity: base_opacity * swipe_alpha,
        dx,
        dy,
        detail_h,
        button_w,
        close_w,
        message,
        detail,
    }
}

fn render_measured(app: &App, frame: &mut Frame<'_>, item: &MeasuredNotice) -> Option<NoticeHit> {
    if item.opacity <= 0.01 {
        return None;
    }
    let notice = app.notices.cards().get(item.index)?;
    let rect = Rect::new(
        (item.rect.x + item.dx).round(),
        (item.rect.y + item.dy).round(),
        item.rect.w,
        item.rect.h,
    );
    let hit = frame.with_opacity(item.opacity, |frame| {
        draw_notice(app, frame, notice, item, rect)
    });
    Some(hit)
}

fn draw_notice(
    app: &App,
    frame: &mut Frame<'_>,
    notice: &Notice,
    item: &MeasuredNotice,
    rect: Rect,
) -> NoticeHit {
    let p = &*app.palette;
    let size = app.fonts.ui;
    let line_h = (size * LINE_HEIGHT_RATIO).round();
    let message_row = Rect::new(rect.x, rect.y + (NOTICE_H - line_h) / 2.0, rect.w, line_h);

    draw_card(frame, p, rect, RADIUS_BAR, p.popup_bg);
    let icon = (
        rect.x + NOTICE_ICON_X,
        text_icon_center_y(app, message_row, size, &item.message),
    );
    if notice.busy() {
        icons::refresh_turned(frame, icon, icons::spin_turn(), p.text_muted, rect);
    } else if let Some(clock) = app.motion.animator.tween(AnimKey::NoticeMorph(notice.id))
        && let Some(prev) = notice.prev_kind
    {
        let t = clock.progress();
        if prev != notice.kind {
            frame.with_opacity(1.0 - t, |frame| {
                draw_kind_icon(app, frame, prev, icon, rect)
            });
        }
        frame.with_opacity(t, |frame| {
            draw_kind_icon(app, frame, notice.kind, icon, rect)
        });
    } else {
        draw_kind_icon(app, frame, notice.kind, icon, rect);
    }

    let text_x = rect.x + NOTICE_TEXT_X;
    ui_text(frame, app, text_x, message_row, &item.message, p.text, rect);
    if let Some(detail) = &item.detail {
        let row = Rect::new(rect.x, message_row.bottom(), rect.w, item.detail_h);
        ui_text_small(frame, app, text_x, row, detail, p.text_muted, rect);
    }

    let y = rect.y + (rect.h - BUTTON_SMALL) / 2.0;
    let close = (!notice.busy()).then(|| {
        let close = Rect::new(
            rect.right() - 6.0 - BUTTON_SMALL,
            y,
            BUTTON_SMALL,
            BUTTON_SMALL,
        );
        let hovered = app.pointer.hover == Hover::NoticeClose(notice.id);
        draw_button(frame, p, close, rect, hovered, false);
        let center = (close.x + close.w / 2.0, close.y + close.h / 2.0);
        icons::close(frame, center, 6.0, p.text_muted, close);
        close
    });
    let label = notice.action.as_ref().map(NoticeAction::label);
    let button = label.map(|label| {
        let w = item.button_w - 8.0;
        let button = Rect::new(rect.right() - item.close_w - 8.0 - w, y, w, BUTTON_SMALL);
        let hovered = app.pointer.hover == Hover::NoticeButton(notice.id);
        draw_button(frame, p, button, rect, hovered, false);
        ui_text(frame, app, button.x + 8.0, button, label, p.accent, rect);
        button
    });
    NoticeHit {
        id: notice.id,
        card: rect,
        button,
        close,
    }
}
