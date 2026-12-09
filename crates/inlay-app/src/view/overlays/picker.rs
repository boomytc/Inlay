//! 快速打开与命令面板的分组标题与单行上下文底栏绘制。

use inlay_i18n::t;

use super::*;
use crate::app::animation::{LayoutKey, SpringPreset};
use crate::app::{PICKER_ROW, PICKER_TEXT_X};
use crate::layout::PickerParts;

/// 绘制快速打开与命令面板当前选中行的共享弹簧胶囊底色。
///
/// 在列表内容坐标系中追踪位置，绘制时减去滚动量，从而在鼠标滚轮滚动时保持零延迟紧贴文字，
/// 在键盘上下移动时平滑滑向目标行；大跨度跳转或重新过滤时直接吸附。
pub(super) fn draw_picker_selected_pill(app: &mut App, frame: &mut Frame<'_>, parts: &PickerParts) {
    let selected = app.overlays.picker.selected;
    if app.overlays.picker.hits.is_empty() || selected >= app.overlays.picker.hits.len() {
        app.motion
            .animator
            .remove_layout(LayoutKey::PickerSelectedPill);
        return;
    }

    let target = parts.row(selected, 0.0).inset(6.0, 1.0);
    let animate = app.animate_ready();
    let prev = app
        .motion
        .animator
        .layout_rect(LayoutKey::PickerSelectedPill, target);
    let big_jump = (prev.y - target.y).abs() > 4.0 * PICKER_ROW;

    let tracked = if app.overlays.picker.pill_snap || big_jump || !animate {
        app.overlays.picker.pill_snap = false;
        app.motion
            .animator
            .snap_rect(LayoutKey::PickerSelectedPill, target);
        target
    } else {
        let urgency = app.overlays.picker.select_urgency.clamp(0.28, 1.0);
        let speed = (1.0 / urgency).clamp(1.0, 4.0);
        app.motion.animator.track_rect_with_speed(
            LayoutKey::PickerSelectedPill,
            target,
            SpringPreset::Snappy,
            speed,
            true,
        )
    };

    let scroll = crate::layout::drawn_scroll(app.overlays.picker.scroll);
    let pill = Rect::new(tracked.x, tracked.y - scroll, tracked.w, tracked.h);
    let fill = app.palette.selected_inactive;
    frame.rect_clipped(pill, RADIUS_ROW, fill, parts.list);
}

/// 绘制「最近 / 全部」自然分组标题（无选区底色、不可点击，超出 `parts.list` 的部分裁剪）。
pub(super) fn draw_picker_group_headers(
    app: &App,
    frame: &mut Frame<'_>,
    parts: &PickerParts,
    scroll: f32,
) {
    if parts.group_split.is_none() {
        return;
    }
    let p = &*app.palette;
    let list = parts.list;
    for (group, title) in [
        (0usize, t!("workspace-picker-group-recent")),
        (1usize, t!("workspace-picker-group-all")),
    ] {
        let Some(rect) = parts.header_rect(group, scroll) else {
            continue;
        };
        let clip = rect.intersect(list);
        if clip.h <= 0.0 {
            continue;
        }
        if group == 1 && rect.y > list.y + 1.0 {
            let line = Rect::new(list.x + 12.0, rect.y, (list.w - 24.0).max(0.0), 1.0);
            frame.rect_clipped(line, 0.0, p.separator, list);
        }
        ui_text_small(
            frame,
            app,
            rect.x + PICKER_TEXT_X,
            rect,
            title,
            p.text_dim,
            clip,
        );
    }
}

/// 绘制快速打开与命令面板底部的单行上下文操作提示栏（带 `<Kbd>` 胶囊）。
pub(super) fn draw_picker_footer(app: &App, frame: &mut Frame<'_>, footer: Rect, clip: Rect) {
    if footer.h < 12.0 {
        return;
    }
    let clip = footer.intersect(clip);
    if clip.h <= 0.0 || clip.w <= 0.0 {
        return;
    }
    let p = &*app.palette;
    let small = app.fonts.ui_small;
    frame.rect_clipped(
        Rect::new(footer.x + 1.0, footer.y, (footer.w - 2.0).max(0.0), 1.0),
        0.0,
        p.border,
        clip,
    );

    let accept_label = if app.picker_lists_commands() {
        t!("workspace-picker-hint-run")
    } else {
        t!("workspace-picker-hint-open")
    };
    let items = [
        ("↑↓", t!("workspace-picker-hint-select")),
        ("↩", accept_label),
        ("Esc", t!("workspace-picker-hint-close")),
    ];
    let mut x = footer.x + 14.0;
    for (kbd, label) in items {
        let kbd_end = crate::view::draw_kbd(app, frame, x, footer, kbd, clip);
        let text_x = kbd_end + 5.0;
        let lw = frame.measure(Font::ui(small), label);
        if text_x + lw > footer.right() - 10.0 {
            break;
        }
        ui_text_small(frame, app, text_x, footer, label, p.text_dim, clip);
        x = text_x + lw + 14.0;
    }
}
