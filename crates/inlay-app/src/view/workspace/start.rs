//! 开始页：没有打开目录时，编辑区内显示的应用名称、开始操作和最近目录。选择快速设置时
//! 只显示「快速设置」：语言、外观、主题和可选模块，点击后立即生效，点击「完成」后换回开始操作
//! 和最近目录。

use std::borrow::Cow;
use std::sync::Arc;

use cpui_render::{Font, Frame, Rect};
use inlay_i18n::t;

use super::*;
use crate::app::{Recent, StartAction};

/// 快速设置内容列的宽度（逻辑像素）。
const WIDTH: f32 = 420.0;
/// 开始页内容列的宽度（逻辑像素）。
const START_WIDTH: f32 = 520.0;
/// 顶部品牌栏的高度（逻辑像素）。
const HEADER_H: f32 = 36.0;
/// 顶部品牌栏中应用图标的边长（逻辑像素）。
const HEADER_LOGO: f32 = 32.0;
/// 开始页操作卡片的高度（逻辑像素）。
const CARD_H: f32 = 74.0;
/// 开始页操作卡片之间的间距（逻辑像素）。
const CARD_GAP: f32 = 10.0;
/// 开始页操作卡片内的水平留白（逻辑像素）。
const CARD_PAD_X: f32 = 14.0;
/// 开始页操作卡片内的垂直留白（逻辑像素）。
const CARD_PAD_Y: f32 = 12.0;
/// 小标题的高度（逻辑像素）。
const SECTION_TITLE: f32 = 28.0;
/// 两段之间的空隙（逻辑像素）。
const GAP: f32 = 20.0;
/// 开始页操作卡片与「最近」区块之间的空隙（逻辑像素）。
const RECENT_GAP: f32 = 28.0;
/// 「最近」小标题与第一行之间的空隙（逻辑像素）。
const RECENT_HEAD_GAP: f32 = 4.0;
/// 「最近」一行的高度（逻辑像素）。
const RECENT_ROW: f32 = 30.0;
/// 「快速设置」的基础行数（外观、主题、语言）。
const SETUP_BASIC_ROWS: f32 = 3.0;
/// 「快速设置」的模块行数（Git、终端、远程、语言服务器）。
const SETUP_MODULE_ROWS: f32 = 4.0;
/// 「快速设置」中基础一行的高度（逻辑像素）：比开始操作的行高，容纳分段控件。
const SETUP_ROW: f32 = 38.0;
/// 「快速设置」中带一行简洁功能说明的模块行高度（逻辑像素）。
const SETUP_MODULE_ROW: f32 = 48.0;
/// 分段控件的高度（逻辑像素），与设置中「模式」的分段控件相同。
const SEGMENTS_H: f32 = 28.0;
/// 分段控件中一段的文字两侧各留的空白（逻辑像素）。
const SEGMENT_PAD: f32 = 14.0;
/// 下拉值的高度（逻辑像素）。
const DROPDOWN_H: f32 = 26.0;
/// 「完成」按钮的高度（逻辑像素）。
const SETUP_BUTTON_H: f32 = 28.0;
/// 最近列表最多显示的行数。
const MAX_SHOWN: usize = 5;
/// 结束快速设置的过渡中，开始页淡入时自下而上移动的距离（逻辑像素）。
const OUTRO_RISE: f32 = 10.0;

/// 返回开始页操作卡片列表，包括已开启的可选模块所提供的入口。
///
/// 只有 macOS 的选择器能同时选文件和目录，其他平台上打开目录和打开文件是两张卡片。
fn card_actions(app: &App) -> Vec<(StartAction, Action)> {
    let mut actions = if cfg!(target_os = "macos") {
        vec![(StartAction::Open, Action::OpenFile)]
    } else {
        vec![
            (StartAction::OpenFolder, Action::OpenFolder),
            (StartAction::Open, Action::OpenFile),
        ]
    };
    if app.git_enabled() {
        actions.push((StartAction::CloneRepository, Action::GitClone));
    }
    if app.remote_enabled() {
        actions.push((StartAction::Remote, Action::RemoteConnect));
    }
    actions.push((StartAction::NewFile, Action::NewFile));
    actions
}

/// 返回「开始」一段中操作 `action` 所在行或卡片上的文字。
fn action_label(action: StartAction) -> &'static str {
    match action {
        StartAction::Settings => t!("workspace-start-settings"),
        StartAction::NewFile => t!("workspace-start-new-file"),
        StartAction::OpenFolder => t!("workspace-start-open-folder"),
        StartAction::CloneRepository => t!("workspace-start-clone"),
        StartAction::Remote => t!("workspace-start-remote"),
        _ if cfg!(target_os = "macos") => t!("workspace-start-open"),
        _ => t!("workspace-start-open-file"),
    }
}

/// 绘制开始页，并登记各行的点击区域（`start_hits`）。
///
/// 选择快速设置时只显示「快速设置」；在它的两页之间切换，以及刚点击「完成」时，原来的一页
/// 淡出，新的一页随后自下而上淡入，过渡期间淡出的一页不响应点击。
pub(in crate::view) fn draw(app: &mut App, frame: &mut Frame<'_>) {
    if app.setup_shown() {
        let keys = app.setup.shown;
        let Some(t) = app
            .motion
            .animator
            .tween(crate::app::animation::AnimKey::SetupPage)
            .map(|clock| clock.linear())
        else {
            draw_setup_page(app, frame, keys, 0.0);
            return;
        };
        let (leaving, entering) = crate::app::setup::outro_opacity(t);
        if leaving > 0.0 {
            frame.with_opacity(leaving, |frame| draw_setup_page(app, frame, !keys, 0.0));
        }
        app.hits.start.clear();
        let rise = (1.0 - entering) * OUTRO_RISE;
        frame.with_opacity(entering, |frame| draw_setup_page(app, frame, keys, rise));
        return;
    }
    let Some(t) = app
        .motion
        .animator
        .tween(crate::app::animation::AnimKey::SetupOutro)
        .map(|clock| clock.linear())
    else {
        draw_start(app, frame, 0.0);
        return;
    };
    let (leaving, entering) = crate::app::setup::outro_opacity(t);
    if leaving > 0.0 {
        let keys = app.setup.leaving;
        frame.with_opacity(leaving, |frame| draw_setup_page(app, frame, keys, 0.0));
    }
    app.hits.start.clear();
    let rise = (1.0 - entering) * OUTRO_RISE;
    frame.with_opacity(entering, |frame| draw_start(app, frame, rise));
}

/// 绘制开始页的品牌栏、操作卡片和最近目录，整体下移 `rise`（逻辑像素），并登记各点击区域。
fn draw_start(app: &mut App, frame: &mut Frame<'_>, rise: f32) {
    let palette = Arc::clone(&app.palette);
    let p = &*palette;
    let editor = app.layout.editor;

    let w = START_WIDTH.min(editor.w - 48.0).max(0.0);
    let x = (editor.x + (editor.w - w) / 2.0).round();

    let cards = card_actions(app);
    let max_cols = ((w + CARD_GAP) / 140.0).floor().max(1.0) as usize;
    let preferred = if cards.len() == 4 {
        2
    } else {
        cards.len().min(3)
    };
    let cols = preferred.min(max_cols).max(1);
    let card_rows = cards.len().div_ceil(cols);
    let cards_h = card_rows as f32 * CARD_H + card_rows.saturating_sub(1) as f32 * CARD_GAP;

    let visible_files = (app.state.recent_files.iter())
        .filter(|path| !app.state.file_in_workspace(path))
        .count();
    let total_recent = app.state.recent.len() + visible_files;
    let available =
        (editor.h - 16.0 - HEADER_H - GAP - cards_h - RECENT_GAP - SECTION_TITLE - RECENT_HEAD_GAP)
            / RECENT_ROW;
    let limit = (available.max(0.0) as usize).min(MAX_SHOWN);
    let more = limit > 0 && total_recent > limit;
    let rows_len = total_recent.min(limit);
    let recent_h = if rows_len > 0 {
        RECENT_GAP + SECTION_TITLE + RECENT_HEAD_GAP + rows_len as f32 * RECENT_ROW
    } else {
        0.0
    };

    let total = HEADER_H + GAP + cards_h + recent_h;
    let mut y = (editor.y + ((editor.h - total) / 2.0 - 24.0).max(16.0) + rise).round();

    // 顶部品牌栏：应用图标、粗体应用名、淡色版本号，以及右对齐的设置入口。
    let header = Rect::new(x, y, w, HEADER_H);
    let logo = Rect::new(
        x,
        (y + (HEADER_H - HEADER_LOGO) / 2.0).round(),
        HEADER_LOGO,
        HEADER_LOGO,
    );
    crate::view::draw_product_logo(app, frame, logo, editor, 1.0, 1.0);

    let title_size = app.fonts.ui + 11.0;
    let title_x = logo.right() + 10.0;
    let title_baseline = ui_baseline(app, header, title_size);
    let title_end = frame.text(
        Font::ui(title_size).bold(),
        (title_x, title_baseline),
        crate::layout::PRODUCT_NAME,
        p.text,
        editor,
    );

    let settings_action = StartAction::Settings;
    let settings_label = action_label(settings_action);
    let settings_label_w = frame.measure(Font::ui(app.fonts.ui_small), settings_label);
    let settings_h = 26.0;
    let settings_y = (y + (HEADER_H - settings_h) / 2.0).round();
    let full_x = x + w - settings_label_w - 26.0;
    let settings_hovered = app.pointer.hover == Hover::Start(settings_action);
    let settings_color = if settings_hovered {
        p.text
    } else {
        p.text_muted
    };
    let settings_rect = if full_x >= title_end + 8.0 {
        let rect = Rect::new(full_x, settings_y, settings_label_w + 32.0, settings_h);
        draw_button(frame, p, rect, editor, settings_hovered, false);
        let gear_cy = icon_center_y(app, rect, app.fonts.ui_small);
        icons::gear(frame, (rect.x + 13.0, gear_cy), settings_color, editor);
        ui_text_small(
            frame,
            app,
            x + w - settings_label_w,
            rect,
            settings_label,
            settings_color,
            editor,
        );
        rect
    } else {
        let rect = Rect::new(x + w - settings_h, settings_y, settings_h, settings_h);
        draw_button(frame, p, rect, editor, settings_hovered, false);
        icons::gear(frame, center(rect), settings_color, editor);
        rect
    };
    app.hits
        .start
        .push((settings_rect.intersect(editor), settings_action));

    let quick = StartAction::QuickSetup;
    let label = t!("workspace-quick-setup");
    let width = frame.measure(Font::ui(app.fonts.ui_small), label) + 16.0;
    let rect = Rect::new(settings_rect.x - 8.0 - width, settings_y, width, settings_h);
    let version_limit = if rect.x >= title_end + 4.0 {
        let hovered = app.pointer.hover == Hover::Start(quick);
        draw_button(frame, p, rect, editor, hovered, false);
        ui_text_small(
            frame,
            app,
            rect.x + 8.0,
            rect,
            label,
            if hovered { p.text } else { p.text_muted },
            editor,
        );
        app.hits.start.push((rect.intersect(editor), quick));
        rect.x
    } else {
        settings_rect.x
    };
    let version_text = t!("workspace-start-version", version = inlay_version::VERSION);
    let version_w = frame.measure(Font::ui(app.fonts.ui_small), &version_text);
    let version_x = title_end + 10.0;
    if version_x + version_w + 12.0 <= version_limit {
        frame.text(
            Font::ui(app.fonts.ui_small),
            (version_x, title_baseline),
            &version_text,
            p.text_dim,
            editor,
        );
    }

    y += HEADER_H + GAP;

    // 操作卡片区：按列数均分整行宽度。
    for chunk in cards.chunks(cols) {
        let n = chunk.len();
        let card_w = (w - (n - 1) as f32 * CARD_GAP) / n as f32;
        for (col_idx, &(action, key)) in chunk.iter().enumerate() {
            let cx = (x + col_idx as f32 * (card_w + CARD_GAP)).round();
            let cw = if col_idx + 1 == n {
                (x + w - cx).max(0.0)
            } else {
                (card_w).round().max(0.0)
            };
            let card = Rect::new(cx, y, cw, CARD_H);
            let hovered = app.pointer.hover == Hover::Start(action);
            let border = if hovered { p.tab_edge } else { p.border };
            frame.rect_clipped(card, RADIUS_TAB, border, editor);
            frame.rect_clipped(card.inset(1.0, 1.0), RADIUS_TAB - 1.0, p.group_bg, editor);
            if hovered {
                frame.rect_clipped(card.inset(1.0, 1.0), RADIUS_TAB - 1.0, p.hover, editor);
            }

            let icon_color = if hovered { p.text } else { p.text_muted };
            let icon_center = (card.x + CARD_PAD_X + 7.5, card.y + CARD_PAD_Y + 9.0);
            card_icon(frame, action, icon_center, icon_color, editor);

            if card.w >= 130.0
                && let Some(shortcut) = keymap::shortcut(key)
            {
                let sw = frame.measure(Font::ui(app.fonts.ui_small), &shortcut);
                let sy = Rect::new(card.x, card.y + CARD_PAD_Y, card.w, 18.0);
                let sx = (card.right() - CARD_PAD_X - sw).max(card.x + CARD_PAD_X + 24.0);
                ui_text_small(frame, app, sx, sy, &shortcut, p.text_dim, editor);
            }

            let label_rect = Rect::new(
                card.x + CARD_PAD_X,
                card.bottom() - CARD_PAD_Y - 20.0,
                (card.w - 2.0 * CARD_PAD_X).max(0.0),
                20.0,
            );
            let label = ellipsize(frame, action_label(action), app.fonts.ui, label_rect.w);
            ui_text(frame, app, label_rect.x, label_rect, &label, p.text, editor);

            app.hits.start.push((card, action));
        }
        y += CARD_H + CARD_GAP;
    }
    if !cards.is_empty() {
        y -= CARD_GAP;
    }

    let rows = recent_rows(&app.state, limit);
    if rows.is_empty() {
        return;
    }

    // 「最近」区块：左标题，右为「清空」和「查看全部 (N)」。
    y += RECENT_GAP;
    let heading_rect = Rect::new(x, y, w, SECTION_TITLE);
    let heading_end = ui_text_small(
        frame,
        app,
        x,
        heading_rect,
        t!("workspace-start-section-recent"),
        p.text_dim,
        editor,
    );

    let mut right = x + w;
    if more {
        let view_all = t!("workspace-recent-view-all", count = total_recent);
        let text_w = frame.measure(Font::ui(app.fonts.ui_small), &view_all);
        let action = StartAction::MoreRecent;
        let hovered = app.pointer.hover == Hover::Start(action);
        let draw_rect = Rect::new(right - text_w - 6.0, y, text_w + 12.0, SECTION_TITLE);
        if draw_rect.x >= heading_end + 8.0 {
            draw_button(frame, p, draw_rect, editor, hovered, false);
            ui_text_small(
                frame,
                app,
                right - text_w,
                heading_rect,
                &view_all,
                if hovered { p.text } else { p.text_muted },
                editor,
            );
            app.hits.start.push((draw_rect.intersect(editor), action));
            right = right - text_w - 14.0;
        }
    }

    let clear = t!("workspace-recent-clear");
    let clear_w = frame.measure(Font::ui(app.fonts.ui_small), clear);
    let clear_action = StartAction::ClearRecent;
    let clear_hovered = app.pointer.hover == Hover::Start(clear_action);
    let clear_rect = Rect::new(right - clear_w - 6.0, y, clear_w + 12.0, SECTION_TITLE);
    if clear_rect.x >= heading_end + 8.0 {
        draw_button(frame, p, clear_rect, editor, clear_hovered, false);
        ui_text_small(
            frame,
            app,
            right - clear_w,
            heading_rect,
            clear,
            if clear_hovered { p.text } else { p.text_muted },
            editor,
        );
        app.hits
            .start
            .push((clear_rect.intersect(editor), clear_action));
    }

    y += SECTION_TITLE + RECENT_HEAD_GAP;

    let parents = app.recent_folder_parents();
    let file_parents = app.recent_file_parents();
    for (entry, index) in rows {
        let row = Rect::new(x, y, w, RECENT_ROW);
        let band = Rect::new(
            (x - 8.0).max(editor.x),
            y,
            (w + 16.0).min(editor.w),
            RECENT_ROW,
        );
        let (open, forget, parent) = match entry {
            Recent::Folder(_) => (
                StartAction::Recent(index),
                StartAction::Forget(index),
                &parents[index],
            ),
            Recent::File(_) => (
                StartAction::RecentFile(index),
                StartAction::ForgetFile(index),
                &file_parents[index],
            ),
        };
        let hovered = matches!(app.pointer.hover, Hover::Start(a) if a == open || a == forget);
        if hovered {
            frame.rounded(band, RADIUS_ROW, p.hover);
        }

        let (name, tag) = match entry {
            Recent::Folder(folder) => (app.recent_title(folder), app.recent_tag(folder)),
            Recent::File(file) => (inlay_editor::display_name(file).into_owned(), None),
        };

        let close = Rect::new(
            x + w - BUTTON_SMALL,
            y + (RECENT_ROW - BUTTON_SMALL) / 2.0,
            BUTTON_SMALL,
            BUTTON_SMALL,
        );
        let path_right = if hovered { close.x - 6.0 } else { x + w };
        let avail = (path_right - x).max(0.0);
        let tag_w = tag.map_or(0.0, |tag| 6.0 + frame.measure(Font::ui(app.fonts.ui), tag));
        let name_full_w = frame.measure(Font::ui(app.fonts.ui), &name);

        let (shown_name, shown_parent) = if parent.text.is_empty() {
            (
                ellipsize(frame, &name, app.fonts.ui, (avail - tag_w).max(0.0)),
                None,
            )
        } else {
            let min_gap = 16.0;
            let full_parent_w = frame.measure(Font::ui(app.fonts.ui_small), &parent.text);
            if name_full_w + tag_w + min_gap + full_parent_w <= avail {
                (
                    Cow::Borrowed(name.as_str()),
                    Some((Cow::Borrowed(parent.text.as_str()), full_parent_w)),
                )
            } else {
                let min_name = (avail * 0.35).min(name_full_w) + tag_w;
                let max_parent = (avail - min_name - min_gap).max(0.0);
                let distinct = recent_parent_space(frame, parent, app.fonts.ui_small, avail);
                let parent_budget = max_parent
                    .max(distinct)
                    .min((avail - tag_w - min_gap).max(0.0));
                if parent_budget > 40.0 {
                    let fitted = fit_parent(frame, parent, app.fonts.ui_small, parent_budget);
                    let fitted_w = frame.measure(Font::ui(app.fonts.ui_small), &fitted);
                    let name_room = (avail - tag_w - min_gap - fitted_w).max(0.0);
                    let shown_name = ellipsize(frame, &name, app.fonts.ui, name_room);
                    (shown_name, Some((fitted, fitted_w)))
                } else {
                    (
                        ellipsize(frame, &name, app.fonts.ui, (avail - tag_w).max(0.0)),
                        None,
                    )
                }
            }
        };

        let end = ui_text(frame, app, x, row, &shown_name, p.text, editor);
        if let Some(tag) = tag {
            ui_text(frame, app, end + 6.0, row, tag, p.text_muted, editor);
        }
        if let Some((parent_text, parent_w)) = shown_parent {
            ui_text_small(
                frame,
                app,
                path_right - parent_w,
                row,
                &parent_text,
                p.text_dim,
                editor,
            );
        }

        if hovered {
            draw_button(
                frame,
                p,
                close,
                editor,
                app.pointer.hover == Hover::Start(forget),
                false,
            );
            icons::close(frame, center(close), 6.5, p.text_muted, editor);
        }

        // ✕ 的命中区域排在整行之前：二者都包含鼠标时，先匹配到的是 ✕。
        app.hits.start.push((close, forget));
        app.hits.start.push((band, open));
        y += RECENT_ROW;
    }
}

/// 按打开时间选择最近的行，过滤掉已打开工作区内的文件。两类均有记录且能显示两行时，各保留
/// 至少一行。未记录时间的条目排在末尾，目录在文件之前。
fn recent_rows(state: &inlay_config::State, limit: usize) -> Vec<(Recent<'_>, usize)> {
    if limit == 0 {
        return Vec::new();
    }
    let folders = state.recent.iter().map(|p| Recent::Folder(p)).enumerate();
    let files = state
        .recent_files
        .iter()
        .enumerate()
        .filter(|(_, path)| !state.file_in_workspace(path))
        .map(|(i, p)| (i, Recent::File(p)));
    let mut rows: Vec<_> = folders.chain(files).map(|(i, entry)| (entry, i)).collect();
    rows.sort_by_key(|(entry, _)| {
        let time = match entry {
            Recent::Folder(path) => state.recent_opened(path, true),
            Recent::File(path) => state.recent_opened(path, false),
        };
        std::cmp::Reverse(time)
    });
    if limit >= 2 && rows.len() > limit {
        let folder = matches!(rows[0].0, Recent::Folder(_));
        let same_kind =
            |(entry, _): &(Recent<'_>, usize)| matches!(entry, Recent::Folder(_)) == folder;
        if rows[..limit].iter().all(same_kind)
            && let Some(other) = rows[limit..].iter().find(|row| !same_kind(row)).copied()
        {
            rows[limit - 1] = other;
        }
    }
    rows.truncate(limit);
    rows
}

/// 返回最近列表悬停行的位置和完整路径。
pub(super) fn recent_tooltip(app: &App) -> Option<(Rect, String)> {
    match app.pointer.hover {
        Hover::Start(
            action @ (crate::app::StartAction::Recent(_) | crate::app::StartAction::RecentFile(_)),
        ) => {
            let path = match action {
                crate::app::StartAction::Recent(i) => app.state.recent.get(i)?,
                crate::app::StartAction::RecentFile(i) => app.state.recent_files.get(i)?,
                _ => return None,
            };
            let rect = app.hits.start.iter().find(|(_, hit)| *hit == action)?.0;
            Some((rect, inlay_editor::display_path(path, None)))
        }
        Hover::PickerRow(row) if app.overlays.picker.folders => {
            let index = *app.overlays.picker.hits.get(row)?;
            let path = match app.recent_entry(index)? {
                crate::app::Recent::Folder(path) | crate::app::Recent::File(path) => path,
            };
            let parts = crate::app::workspace::picker::picker_parts(app, app.layout.picker);
            let rect = parts
                .row(row, crate::layout::drawn_scroll(app.overlays.picker.scroll))
                .intersect(parts.list);
            Some((rect, inlay_editor::display_path(path, None)))
        }
        _ => None,
    }
}

/// 绘制「快速设置」的第一页或快捷键一页（`keys`），整体下移 `rise`（逻辑像素）。
fn draw_setup_page(app: &mut App, frame: &mut Frame<'_>, keys: bool, rise: f32) {
    if keys {
        draw_setup_keys(app, frame, rise);
    } else {
        draw_setup(app, frame, rise);
    }
}

/// 绘制只有「快速设置」的开始页，整体下移 `rise`，并登记各控件的点击区域。
///
/// 自上而下是应用名称、一句说明、七行设置（外观、主题、语言和四个模块）和右对齐的「完成」按钮。
/// 每行左边是图标和名称，右边是一个控件，各控件的右端对齐：外观是分段控件，
fn draw_setup(app: &mut App, frame: &mut Frame<'_>, rise: f32) {
    use crate::keymap::Module;
    use inlay_config::ThemeChoice;

    let palette = std::sync::Arc::clone(&app.palette);

    let p = &*palette;
    let clip = app.layout.editor;
    // 标题块的高度（逻辑像素）：应用名 34、说明 20，再留 2 的间隔。
    let title_h = 56.0;
    let rows = SETUP_BASIC_ROWS * SETUP_ROW + SETUP_MODULE_ROWS * SETUP_MODULE_ROW;
    let total = title_h + GAP + rows + GAP + SETUP_BUTTON_H;
    let w = WIDTH.min(clip.w - 48.0).max(0.0);
    let x = (clip.x + (clip.w - w) / 2.0).round();
    let top = (clip.y + ((clip.h - total) / 2.0 - 24.0).max(16.0) + rise).round();
    let mut y = top;
    let title = Rect::new(x + 10.0, y, w, 34.0);
    {
        let size = app.fonts.ui + 13.0;
        let name = crate::layout::PRODUCT_NAME;
        crate::view::label(frame, app, size, (title.x, title), name, p.text, clip);
    }
    let about = Rect::new(x + 10.0, y + 34.0, w, 20.0);
    {
        let text = t!("workspace-start-setup-intro");
        ui_text_small(frame, app, about.x, about, text, p.text_dim, clip);
    }
    y += title_h + GAP;

    // 第 `index` 行基础项的区域和图标的中心。
    let line = |app: &App, index: usize| {
        let row = Rect::new(x, y + index as f32 * SETUP_ROW, w, SETUP_ROW);
        let icon = (row.x + 18.0, icon_center_y(app, row, app.fonts.ui));
        (row, icon)
    };
    let named = |app: &App, frame: &mut Frame<'_>, row: Rect, name: &str| {
        ui_text(frame, app, row.x + 36.0, row, name, p.text, clip)
    };

    let (row, icon) = line(app, 0);
    {
        named(app, frame, row, t!("settings-page-appearance"));
        icons::appearance(frame, icon, p.text_muted, clip);
        let choices = [
            (t!("settings-theme-auto"), ThemeChoice::Auto),
            (t!("settings-theme-light"), ThemeChoice::Light),
            (t!("settings-theme-dark"), ThemeChoice::Dark),
        ];
        // 换了外观时，凸起的那一段从原来的位置滑过来。
        let slide = app.settings.mode_slide.and_then(|(from, spring)| {
            let from = choices.iter().position(|(_, choice)| *choice == from)?;
            Some((from, spring))
        });
        let options = choices.map(|(label, choice)| {
            let action = StartAction::Appearance(choice);
            (label, choice == app.theme_choice, action)
        });
        draw_segments(app, frame, row, &options, slide);
    }

    let (row, icon) = line(app, 1);
    {
        let label_end = named(app, frame, row, t!("workspace-start-theme"));
        icons::sidebar(frame, icon, true, p.text_muted, clip);
        let themes = Arc::clone(&app.themes);
        let theme = themes.list(p.dark)[app.theme_slot(p.dark)].name();
        draw_dropdown(app, frame, row, label_end, theme, StartAction::Theme);
    }

    let (row, icon) = line(app, 2);
    {
        let label_end = named(app, frame, row, t!("settings-language"));
        icons::globe(frame, icon, 1.0, p.text_muted, clip);
        let language = crate::layout::locale_label(app.config.language.unwrap_or_default());
        draw_dropdown(app, frame, row, label_end, language, StartAction::Language);
    }

    // 四个可选模块：名称下方附一行简洁说明，开关与上方控件右对齐。
    let modules_y = y + SETUP_BASIC_ROWS * SETUP_ROW;
    let module_row = |index: usize| {
        Rect::new(
            x,
            modules_y + index as f32 * SETUP_MODULE_ROW,
            w,
            SETUP_MODULE_ROW,
        )
    };
    let desc_room = (w - 36.0 - crate::theme::SETTINGS_SWITCH_W - 22.0).max(0.0);
    let draw_module_text =
        |app: &App, frame: &mut Frame<'_>, row: Rect, title: &str, desc: &str| {
            let top = Rect::new(row.x + 36.0, row.y + 6.0, desc_room, 19.0);
            let bottom = Rect::new(row.x + 36.0, row.y + 25.0, desc_room, 17.0);
            ui_text(frame, app, top.x, top, title, p.text, clip);
            let desc = ellipsize(frame, desc, app.fonts.ui_small, desc_room);
            ui_text_small(frame, app, bottom.x, bottom, &desc, p.text_dim, clip);
        };

    let row = module_row(0);
    {
        let icon = (row.x + 18.0, row.y + row.h / 2.0);
        draw_module_text(
            app,
            frame,
            row,
            "Git",
            t!("workspace-start-module-git-desc"),
        );
        icons::git(frame, icon, 1.0, p.text_muted, clip);
        draw_switch(app, frame, row, app.git_enabled(), Module::Git);
    }

    let row = module_row(1);
    {
        let icon = (row.x + 18.0, row.y + row.h / 2.0);
        draw_module_text(
            app,
            frame,
            row,
            t!("settings-terminal-module"),
            t!("workspace-start-module-terminal-desc"),
        );
        icons::terminal(frame, icon, p.text_muted, clip);
        draw_switch(app, frame, row, app.terminal_enabled(), Module::Terminal);
    }

    let row = module_row(2);
    {
        let icon = (row.x + 18.0, row.y + row.h / 2.0);
        draw_module_text(
            app,
            frame,
            row,
            t!("workspace-start-module-remote"),
            t!("workspace-start-module-remote-desc"),
        );
        icons::server(frame, icon, p.text_muted, clip);
        draw_switch(app, frame, row, app.remote_enabled(), Module::Remote);
    }

    let row = module_row(3);
    {
        let icon = (row.x + 18.0, row.y + row.h / 2.0);
        draw_module_text(
            app,
            frame,
            row,
            t!("settings-lsp-module"),
            t!("workspace-start-module-lsp-desc"),
        );
        icons::language_server(frame, icon, p.text_muted, clip);
        draw_switch(app, frame, row, app.lsp_enabled(), Module::Lsp);
    }

    draw_setup_buttons(app, frame, x + w - 6.0, y + rows + GAP, false);
}

/// 绘制「快速设置」的快捷键一页：标题、一句说明、各键位方案、小标题下从本机找到的编辑器，以及
/// 右对齐的「返回」「完成」按钮，整体下移 `rise`。选中的一项右端有对勾，默认方案的名称后注明
/// 「默认」。
fn draw_setup_keys(app: &mut App, frame: &mut Frame<'_>, rise: f32) {
    use crate::keymap::Preset;

    let p = &*app.palette;
    let clip = app.layout.editor;
    let sources: Vec<String> = (app.setup.sources.iter()).map(|s| s.name.clone()).collect();
    let title_h = 56.0;
    let heading_h = if sources.is_empty() { 0.0 } else { 32.0 };
    let count = Preset::ALL.len() + sources.len();
    let rows = count as f32 * SETUP_ROW + heading_h;
    let total = title_h + GAP + rows + GAP + SETUP_BUTTON_H;
    let w = WIDTH.min(clip.w - 48.0).max(0.0);
    let x = (clip.x + (clip.w - w) / 2.0).round();
    let mut y = (clip.y + ((clip.h - total) / 2.0 - 24.0).max(16.0) + rise).round();

    let title = Rect::new(x + 10.0, y, w, 34.0);
    let size = app.fonts.ui + 13.0;
    let heading = t!("workspace-start-keymap-title");
    crate::view::label(frame, app, size, (title.x, title), heading, p.text, clip);
    let about = Rect::new(x + 10.0, y + 34.0, w, 20.0);
    let text = t!("workspace-start-keymap-intro");
    ui_text_small(frame, app, about.x, about, text, p.text_dim, clip);
    y += title_h + GAP;
    let list = y;

    // 先是各方案，其后在小标题下列出本机找到的编辑器。
    for i in 0..count {
        let imported = i >= Preset::ALL.len();
        if i == Preset::ALL.len() {
            let line = Rect::new(x + 10.0, y + 8.0, w, heading_h - 8.0);
            let text = t!("workspace-start-keymap-import");
            ui_text_small(frame, app, line.x, line, text, p.text_dim, clip);
            y += heading_h;
        }
        let row = Rect::new(x, y, w, SETUP_ROW);
        y += SETUP_ROW;
        let action = StartAction::SetupKeymap(i);
        draw_row_bg(app, frame, row, action);
        let cy = icon_center_y(app, row, app.fonts.ui);
        if imported {
            icons::download(frame, (row.x + 18.0, cy), p.text_muted, clip);
        } else {
            icons::keyboard(frame, (row.x + 18.0, cy), p.text_muted, clip);
        }
        let name = match Preset::ALL.get(i) {
            Some(preset) => preset.title(),
            None => sources[i - Preset::ALL.len()].as_str(),
        };
        let end = ui_text(frame, app, row.x + 36.0, row, name, p.text, clip);
        if Preset::ALL.get(i) == Some(&Preset::default()) {
            let note = t!("workspace-start-keymap-default");
            ui_text_small(frame, app, end + 8.0, row, note, p.text_dim, clip);
        }
        if app.setup.choice == i {
            icons::check(frame, (row.right() - 18.0, cy), 10.0, p.accent, clip);
        }
        app.hits.start.push((row, action));
    }
    let y = list;

    draw_setup_buttons(app, frame, x + w - 6.0, y + rows + GAP, true);
}

fn draw_setup_buttons(app: &mut App, frame: &mut Frame<'_>, mut right: f32, top: f32, keys: bool) {
    for (label, role, action) in [
        (
            if keys {
                t!("workspace-start-setup-done")
            } else {
                t!("workspace-start-setup-next")
            },
            ButtonRole::Primary,
            if keys {
                StartAction::FinishSetup
            } else {
                StartAction::SetupNext
            },
        ),
        (
            if keys {
                t!("workspace-start-setup-back")
            } else {
                // 第一页改动已立即生效，次按钮明确表达完成并跳过快捷键页，避免「跳过」带来的误解。
                t!("workspace-start-setup-done")
            },
            ButtonRole::Normal,
            if keys {
                StartAction::SetupBack
            } else {
                StartAction::FinishSetup
            },
        ),
    ] {
        let width = (frame.measure(Font::ui(app.fonts.ui), label) + 32.0).round();
        let button = Rect::new(right - width, top, width, SETUP_BUTTON_H);
        let hovered = app.pointer.hover == Hover::Start(action);
        draw_action_button(app, frame, button, label, role, true, hovered);
        app.hits.start.push((button, action));
        right = button.x - 8.0;
    }
}

/// 在 `row` 的右端绘制点击后弹出菜单的值并登记点击区域，样式与设置中弹出菜单的值相同：右
/// 对齐的文字后跟一对上下小箭头，悬停时铺悬停底色。
///
/// 箭头的右端与其他行的控件对齐，悬停底色因此比其他控件向右多出一段。
fn draw_dropdown(
    app: &mut App,
    frame: &mut Frame<'_>,
    row: Rect,
    label_end: f32,
    text: &str,
    action: StartAction,
) {
    use crate::theme::SETTINGS_GLYPH_PAD;
    let clip = app.layout.editor;
    let right = row.right() - 6.0 + SETTINGS_GLYPH_PAD - 1.0;
    // 文字左边留 10，文字之后的 16 是箭头和间隔，再加右边的边距。
    let padding = 10.0 + 16.0 + SETTINGS_GLYPH_PAD;
    let room = (right - label_end - 8.0 - padding).max(0.0);
    let text = truncate_end(frame, text, app.fonts.ui, room);
    let width = (padding + frame.measure(Font::ui(app.fonts.ui), &text)).round();
    let control = Rect::new(
        right - width,
        (row.y + (row.h - DROPDOWN_H) / 2.0).round(),
        width,
        DROPDOWN_H,
    );
    let hovered = app.pointer.hover == Hover::Start(action);
    crate::view::controls::popup_value(app, frame, control, &text, false, hovered, clip);
    app.hits.start.push((control, action));
}

/// 在 `row` 的右端绘制一个分段控件并登记各段的点击区域：一条底槽，选中的那一段凸起，悬停的
/// 那一段铺浅色，样式与设置中「模式」的分段控件相同。各段等宽，按最宽的文字定。
///
/// `slide` 是选中项刚换过时原来那一段的序号和过渡的弹簧：凸起的那一段从原来的位置滑过来。
fn draw_segments(
    app: &mut App,
    frame: &mut Frame<'_>,
    row: Rect,
    options: &[(&str, bool, StartAction)],
    slide: Option<(usize, crate::app::animation::Spring)>,
) {
    let p = &*app.palette;
    let clip = app.layout.editor;
    let size = app.fonts.ui_small;
    let widest = (options.iter())
        .map(|(label, ..)| frame.measure(Font::ui(size), label))
        .fold(0.0, f32::max);
    let segment_w = (widest + SEGMENT_PAD * 2.0).round();
    let width = segment_w * options.len() as f32 + 4.0;
    let track = Rect::new(
        row.right() - 6.0 - width,
        (row.y + (row.h - SEGMENTS_H) / 2.0).round(),
        width,
        SEGMENTS_H,
    );
    let segment = |index: usize| {
        Rect::new(
            track.x + 2.0 + index as f32 * segment_w,
            track.y + 2.0,
            segment_w,
            track.h - 4.0,
        )
    };
    let selected = options.iter().position(|(_, selected, _)| *selected);
    let slot = selected.map(segment).map(|to| match slide {
        Some((from, spring)) => Rect::new(spring.between(segment(from).x, to.x), to.y, to.w, to.h),
        None => to,
    });
    crate::view::controls::segment_track(frame, p, track, p.editor_bg, slot, clip);
    for (index, &(label, selected, action)) in options.iter().enumerate() {
        let segment = segment(index);
        let hovered = app.pointer.hover == Hover::Start(action);
        if hovered && !selected {
            frame.rect_clipped(segment, RADIUS_ROW, p.hover, clip);
        }
        let color = if selected || hovered {
            p.text
        } else {
            p.text_muted
        };
        let text_w = frame.measure(Font::ui(size), label);
        let at = (segment.x + (segment.w - text_w) / 2.0).round();
        ui_text_small(frame, app, at, segment, label, color, clip);
        app.hits.start.push((segment, action));
    }
}

/// 在 `row` 的右端绘制模块 `module` 的开关并登记点击区域，样式与设置中的开关相同；刚切换时
/// 圆钮滑到另一侧，强调色随之淡入或淡出。
fn draw_switch(
    app: &mut App,
    frame: &mut Frame<'_>,
    row: Rect,
    on: bool,
    module: crate::keymap::Module,
) {
    use crate::keymap::Module;
    use crate::layout::Setting;
    use crate::theme::{SETTINGS_SWITCH_H, SETTINGS_SWITCH_W};
    let clip = app.layout.editor;
    let track = Rect::new(
        row.right() - 6.0 - SETTINGS_SWITCH_W,
        (row.y + (row.h - SETTINGS_SWITCH_H) / 2.0).round(),
        SETTINGS_SWITCH_W,
        SETTINGS_SWITCH_H,
    );
    let setting = match module {
        Module::Git => Setting::GitModule,
        Module::Terminal => Setting::TerminalModule,
        Module::Remote => Setting::RemoteModule,
        Module::Lsp => Setting::LspModule,
    };
    // 开启程度：0 为关闭，1 为开启，切换途中从原状态过渡到新状态。
    let end = if on { 1.0 } else { 0.0 };
    let t = match app.settings.switch_slide {
        Some((sliding, spring)) if sliding == setting => spring.between(1.0 - end, end),
        _ => end,
    };
    crate::view::controls::switch(frame, &app.palette, track, t, clip);
    // 点击区域比开关大一圈，便于点中。
    app.hits
        .start
        .push((track.inset(-6.0, -6.0), StartAction::Module(module)));
}

/// 绘制悬停时的圆角底色，样式与文件树的行相同。
fn draw_row_bg(app: &App, frame: &mut Frame<'_>, row: Rect, action: StartAction) {
    if app.pointer.hover == Hover::Start(action) {
        frame.rounded(row, RADIUS_ROW, app.palette.hover);
    }
}

/// 绘制操作卡片左上角的图标，中心位于 `(cx, cy)`。
fn card_icon(
    frame: &mut Frame<'_>,
    action: StartAction,
    (cx, cy): (f32, f32),
    color: Color,
    clip: Rect,
) {
    match action {
        StartAction::NewFile => icons::new_file(frame, (cx - 6.0, cy - 7.5), color, clip),
        StartAction::Open if !cfg!(target_os = "macos") => {
            icons::files(frame, (cx, cy), 1.0, color, clip);
        }
        StartAction::Open | StartAction::OpenFolder => {
            icons::folder(frame, (cx - 7.5, cy - 6.0), true, color, clip);
        }
        StartAction::CloneRepository => icons::git(frame, (cx, cy), 1.0, color, clip),
        StartAction::Remote => icons::server(frame, (cx, cy), color, clip),
        StartAction::QuickSetup
        | StartAction::EnableGit
        | StartAction::DismissGit
        | StartAction::Settings
        | StartAction::Recent(_)
        | StartAction::Forget(_)
        | StartAction::RecentFile(_)
        | StartAction::ForgetFile(_)
        | StartAction::ClearRecent
        | StartAction::MoreRecent
        | StartAction::Language
        | StartAction::Appearance(_)
        | StartAction::Theme
        | StartAction::Module(_)
        | StartAction::SetupNext
        | StartAction::SetupBack
        | StartAction::SetupKeymap(_)
        | StartAction::FinishSetup
        | StartAction::Command(_) => {}
    }
}
