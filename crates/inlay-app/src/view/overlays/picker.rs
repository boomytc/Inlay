//! 快速打开与命令面板的分组标题与单行上下文底栏绘制。

use inlay_i18n::t;

use super::*;
use crate::app::animation::{LayoutKey, SpringPreset};
use crate::app::{PICKER_ROW, PICKER_TEXT_X};
use crate::layout::PickerParts;

/// 绘制托管账号、远程仓库、GitHub 仓库选择与无远程引导列表：标题与右侧淡色说明。
pub(super) fn draw_forge_rows(app: &App, frame: &mut Frame<'_>, parts: &PickerParts) {
    let p = &*app.palette;
    let list = parts.list;
    let Some(shown) = app.overlays.picker.git_forge.as_ref() else {
        return;
    };
    let rows = &shown.rows;
    if app.overlays.picker.hits.is_empty() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        let message = shown.empty_message();
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            message,
            p.text_dim,
            list,
        );
        return;
    }
    let scroll = crate::layout::drawn_scroll(app.overlays.picker.scroll);
    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let Some(item) = rows.get(app.overlays.picker.hits[i]) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        super::draw_pick_row(app, frame, row, i, clip);
        let title_color = if matches!(
            item.action,
            crate::app::git::forge::picker::ForgeRowAction::None
        ) {
            p.text_dim
        } else {
            p.text
        };
        let x = ui_text(
            frame,
            app,
            row.x + PICKER_TEXT_X,
            row,
            &item.title,
            title_color,
            clip,
        );
        let room = (row.right() - 14.0 - x - 12.0).max(0.0);
        if room > 20.0 && !item.detail.is_empty() {
            let text = ellipsize(frame, &item.detail, app.fonts.ui_small, room);
            ui_text_small(frame, app, x + 12.0, row, &text, p.text_dim, clip);
        }
    }
}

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
    if app.focus == Focus::Picker && app.show_focus_ring() {
        draw_focus_ring(frame, &app.palette, pill, RADIUS_ROW, parts.list);
    }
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

/// 返回当前选择面板模式下按 `↩` 对应的动作动词，供底栏提示精确展示。
pub(crate) fn picker_accept_label(app: &App) -> &'static str {
    let picker = &app.overlays.picker;
    if app.picker_lists_commands() {
        t!("workspace-picker-hint-run")
    } else if app.picker_lists_symbols()
        || app.picker_lists_workspace_symbols()
        || super::picker_goes_to_line(app)
    {
        t!("workspace-picker-hint-goto")
    } else if picker.languages {
        t!("workspace-picker-hint-switch")
    } else if picker.python.is_some() {
        t!("workspace-picker-hint-apply")
    } else if picker.notices {
        let has_action = picker
            .hits
            .get(picker.selected)
            .and_then(|&i| app.notices.history().get(i))
            .is_some_and(|logged| logged.action.is_some());
        if has_action {
            t!("workspace-picker-hint-run")
        } else {
            t!("workspace-picker-hint-copy")
        }
    } else if picker.git_forge.is_some() {
        t!("workspace-picker-hint-run")
    } else if let Some(list) = &picker.vim_list {
        match list.kind {
            inlay_vim::Listing::Registers => t!("workspace-picker-hint-paste"),
            inlay_vim::Listing::Marks => t!("workspace-picker-hint-goto"),
            inlay_vim::Listing::Buffers => t!("workspace-picker-hint-switch"),
        }
    } else if picker.remote.is_some() {
        if app.remote_picker_host().is_none() {
            t!("workspace-picker-hint-connect")
        } else {
            t!("workspace-picker-hint-open")
        }
    } else if picker.compare_file.is_some() {
        t!("workspace-picker-hint-compare")
    } else {
        t!("workspace-picker-hint-open")
    }
}

/// 绘制快速打开与命令面板底部的单行上下文操作提示栏（带 `<Kbd>` 胶囊）。
///
/// - 左侧按当前模式精准显示动作提示；最近目录模式包含 `⌥↩` / `Alt+↩` 新窗口打开。
/// - 快速打开文本模式下，右侧展示可点击的轻提示：`>` 命令 · `@` 符号 · `:` 行号，点击直接切换前缀。
pub(super) fn draw_picker_footer(app: &mut App, frame: &mut Frame<'_>, footer: Rect, clip: Rect) {
    app.hits.picker_mode_hints.clear();
    if footer.h < 12.0 {
        return;
    }
    let clip = footer.intersect(clip);
    if clip.h <= 0.0 || clip.w <= 0.0 {
        return;
    }
    let small = app.fonts.ui_small;
    frame.rect_clipped(
        Rect::new(footer.x + 1.0, footer.y, (footer.w - 2.0).max(0.0), 1.0),
        0.0,
        app.palette.border,
        clip,
    );

    let accept_label = picker_accept_label(app);
    let mut items: Vec<(String, &'static str)> = vec![
        ("↑↓".to_owned(), t!("workspace-picker-hint-select")),
        ("↩".to_owned(), accept_label),
    ];
    if app.overlays.picker.folders {
        use crate::keymap::{KeyCode, Mods, Os, Stroke};
        let key = Stroke {
            key: KeyCode::Enter,
            mods: Mods::ALT,
        }
        .label(Os::CURRENT);
        items.push((key, t!("workspace-picker-hint-new-window")));
    }
    items.push(("Esc".to_owned(), t!("workspace-picker-hint-close")));

    let mut x = footer.x + 14.0;
    for (kbd, label) in &items {
        let kbd_end = crate::view::draw_kbd(app, frame, x, footer, kbd, clip);
        let text_x = kbd_end + 5.0;
        let lw = frame.measure(Font::ui(small), label);
        if text_x + lw > footer.right() - 10.0 {
            break;
        }
        ui_text_small(
            frame,
            app,
            text_x,
            footer,
            label,
            app.palette.text_dim,
            clip,
        );
        x = text_x + lw + 14.0;
    }

    if !app.picker_in_text_mode() {
        return;
    }
    if app.picker_lists_workspace_symbols() {
        if let Some(item) = app.selected_workspace_symbol() {
            let code = ellipsize(
                frame,
                &item.preview,
                small,
                (footer.right() - x - 12.0).max(0.0),
            );
            ui_text_small(frame, app, x, footer, &code, app.palette.text_muted, clip);
        }
        return;
    }

    // 右侧轻提示：`>` 命令 · `@` 符号 · `:` 行号，点击直接切换前缀模式。
    let active_prefix = if app.picker_lists_commands() {
        Some('>')
    } else if app.picker_lists_symbols() {
        Some('@')
    } else if super::picker_goes_to_line(app) {
        Some(':')
    } else {
        None
    };
    let modes = [
        ('>', t!("workspace-picker-mode-commands")),
        ('@', t!("workspace-picker-mode-symbols")),
        (':', t!("workspace-picker-mode-line")),
        ('#', t!("workspace-picker-mode-workspace-symbols")),
    ];
    let sep = "·";
    let sep_w = frame.measure(Font::ui(small), sep);
    let pad_x = 4.0;
    let inner_gap = 3.0;
    let sep_gap = 4.0;
    let measured: Vec<(char, &'static str, f32, f32, f32)> = modes
        .into_iter()
        .map(|(prefix, label)| {
            let mut buf = [0u8; 4];
            let ps = prefix.encode_utf8(&mut buf);
            let pw = frame.measure(Font::ui(small), ps);
            let lw = frame.measure(Font::ui(small), label);
            let chip_w = pad_x * 2.0 + pw + inner_gap + lw;
            (prefix, label, pw, lw, chip_w)
        })
        .collect();
    let total_w: f32 = measured.iter().map(|m| m.4).sum::<f32>()
        + (measured.len().saturating_sub(1) as f32) * (sep_w + sep_gap * 2.0);
    let right_start = (footer.right() - 12.0 - total_w).round();
    if right_start < x {
        return;
    }

    let chip_h = 18.0_f32.min((footer.h - 4.0).max(14.0));
    let chip_y = (footer.y + (footer.h - chip_h) / 2.0).round();
    let mut cx = right_start;
    let p = &*app.palette;
    let mut hits = Vec::with_capacity(measured.len());
    for (idx, (prefix, label, pw, _, chip_w)) in measured.into_iter().enumerate() {
        if idx > 0 {
            ui_text_small(frame, app, cx + sep_gap, footer, sep, p.text_dim, clip);
            cx += sep_w + sep_gap * 2.0;
        }
        let chip = Rect::new(cx, chip_y, chip_w, chip_h);
        let active = active_prefix == Some(prefix);
        let hovered = app.pointer.hover == Hover::PickerModeHint(prefix);
        if active {
            frame.rect_clipped(chip, 4.0, p.selected_inactive, clip);
        } else if hovered {
            frame.rect_clipped(chip, 4.0, p.hover, clip);
        }
        let (prefix_color, label_color) = if active || hovered {
            (p.text, p.text)
        } else {
            (p.text_muted, p.text_dim)
        };
        let mut buf = [0u8; 4];
        let ps = prefix.encode_utf8(&mut buf);
        ui_text_small(frame, app, chip.x + pad_x, chip, ps, prefix_color, clip);
        ui_text_small(
            frame,
            app,
            chip.x + pad_x + pw + inner_gap,
            chip,
            label,
            label_color,
            clip,
        );
        hits.push((chip, prefix));
        cx += chip_w;
    }
    app.hits.picker_mode_hints = hits;
}

/// 将裁剪矩形 `clip` 的右边界收紧到 `right`，防止左侧主/副标题撞上右侧快捷键或标注。
pub(super) fn clip_right(clip: Rect, right: f32) -> Rect {
    Rect::new(clip.x, clip.y, (right - clip.x).max(0.0), clip.h).intersect(clip)
}

/// 去掉文本末尾的省略号（`…` 或 `...`）及尾随空白，供命令面板比较主标题与英文名。
fn trim_trailing_ellipsis(text: &str) -> &str {
    let mut s = text.trim_end();
    loop {
        if let Some(rest) = s.strip_suffix('…') {
            s = rest.trim_end();
        } else if let Some(rest) = s.strip_suffix("...") {
            s = rest.trim_end();
        } else {
            break;
        }
    }
    s
}

/// 在指定界面语言 `locale` 下，命令面板是否应绘制英文副标题。
///
/// 英文界面下主标题本身即为英文，不再重复绘制；其他语言下主标题与英文名忽略末尾 `…`/`...`
/// 后相同时同样跳过，避免重影。
pub(crate) fn palette_shows_subtitle_for(
    locale: inlay_i18n::Locale,
    title: &str,
    english: &str,
) -> bool {
    if locale == inlay_i18n::Locale::EnUs {
        return false;
    }
    !trim_trailing_ellipsis(title).eq_ignore_ascii_case(trim_trailing_ellipsis(english))
}

/// 当前界面语言下，命令面板是否应绘制英文副标题。
pub(super) fn palette_shows_subtitle(title: &str, english: &str) -> bool {
    palette_shows_subtitle_for(inlay_i18n::locale(), title, english)
}
