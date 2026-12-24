//! 编辑区的说明页：正在读取或打不开的文件、没有打开文件时的欢迎页。

use inlay_i18n::t;

use super::*;
use crate::app::StartAction;

/// 绘制编辑区不显示文本时的说明页：正中是描边的文档图标、一句原因和可用的操作按钮。
///
/// 第一个按钮是主要操作，可以没有按钮；编辑区高度不足 200 逻辑像素时不绘制图标。
pub(in crate::view) fn draw_placeholder(
    app: &mut App,
    frame: &mut Frame<'_>,
    message: String,
    actions: &[(PlaceholderAction, &str)],
) {
    let area = app.layout.editor;
    draw_page(app, frame, area, (&message, &message), actions, None);
}

/// 在 `area` 里绘制等待中的说明页：图标和一句 `message`，没有按钮。
pub(in crate::view) fn draw_waiting(
    app: &mut App,
    frame: &mut Frame<'_>,
    area: Rect,
    message: &str,
) {
    draw_page(app, frame, area, (message, message), &[], None);
}

/// 绘制正在读取的说明页：文件名 `name`、读了百分之几，下面是读了 `fraction`（0 到 1）的进度条。
pub(super) fn draw_reading(app: &mut App, frame: &mut Frame<'_>, name: &str, fraction: f32) {
    let percent = (fraction * 100.0) as u32;
    let message = t!("editor-reading-progress", name = name, percent = percent);
    // 按 100% 时的宽度居中，百分数变化时文字不左右移动。
    let widest = t!("editor-reading-progress", name = name, percent = 100);
    let area = app.layout.editor;
    draw_page(app, frame, area, (&message, &widest), &[], Some(fraction));
}

/// 说明页在区域 `editor` 里的布局：`anchor` 是决定原因居中位置的文字，`bar` 是进度条读了多少。
fn draw_page(
    app: &mut App,
    frame: &mut Frame<'_>,
    editor: Rect,
    (message, anchor): (&str, &str),
    actions: &[(PlaceholderAction, &str)],
    bar: Option<f32>,
) {
    // 远端主机上的文件不提供交给本机程序的操作，除非它所在的目录挂载在本机
    // （`remote.localFolders`）：此时这些操作作用于本机上的那一份。
    let remote = (app.editor.active())
        .and_then(|doc| doc.path.as_deref())
        .is_some_and(|path| inlay_backend::is_remote(path) && app.local_folder(path).is_none());
    let local_only = |action: PlaceholderAction| {
        matches!(
            action,
            PlaceholderAction::OpenWithDefaultApp | PlaceholderAction::Reveal
        )
    };
    let kept: Vec<(PlaceholderAction, &str)> = (actions.iter().copied())
        .filter(|&(action, _)| !(remote && local_only(action)))
        .collect();
    let actions = kept.as_slice();

    // 图标、原因与按钮的尺寸及间距（逻辑像素）。
    const ICON: (f32, f32) = (30.0, 38.0);
    const MESSAGE_H: f32 = 20.0;
    const BUTTON_H: f32 = 28.0;
    const GAP: f32 = 8.0;
    const BAR: (f32, f32) = (200.0, 4.0);

    let p = &*app.palette;
    let icon_h = if editor.h >= 200.0 {
        ICON.1 + 18.0
    } else {
        0.0
    };
    let buttons_h = match (actions.is_empty(), bar) {
        (false, _) => 18.0 + BUTTON_H,
        (true, Some(_)) => 18.0 + BAR.1,
        (true, None) => 0.0,
    };
    let total = icon_h + MESSAGE_H + buttons_h;
    let cx = editor.x + editor.w / 2.0;
    let mut y = (editor.y + (editor.h - total) / 2.0).round();

    if icon_h > 0.0 {
        let x = (cx - ICON.0 / 2.0).round();
        icons::document(frame, (x, y), ICON, p.text_dim, editor);
        y += icon_h;
    }

    let max = editor.w - 48.0;
    let message = ellipsize(frame, message, app.fonts.ui, max);
    let anchor = ellipsize(frame, anchor, app.fonts.ui, max);
    let w = frame.measure(Font::ui(app.fonts.ui), &anchor);
    let row = Rect::new(editor.x, y, editor.w, MESSAGE_H);
    ui_text(
        frame,
        app,
        (cx - w / 2.0).round(),
        row,
        &message,
        p.text_muted,
        editor,
    );
    y = row.bottom() + 18.0;

    if let Some(fraction) = bar {
        let w = BAR.0.min(max);
        let track = Rect::new((cx - w / 2.0).round(), y, w.round(), BAR.1);
        let radius = BAR.1 / 2.0;
        frame.rect_clipped(track, radius, p.accent.alpha(p.accent.a * 0.3), editor);
        let filled = Rect::new(
            track.x,
            y,
            (track.w * fraction.clamp(0.0, 1.0)).round(),
            BAR.1,
        );
        if filled.w > 0.0 {
            frame.rect_clipped(filled, radius, p.accent, editor);
        }
    }

    let widths: Vec<f32> = actions
        .iter()
        .map(|(_, label)| frame.measure(Font::ui(app.fonts.ui_small), label) + 24.0)
        .collect();
    let row_w = widths.iter().sum::<f32>() + GAP * widths.len().saturating_sub(1) as f32;
    let mut x = (cx - row_w / 2.0).round();
    let mut hits = Vec::with_capacity(actions.len());

    for (i, (&(action, label), w)) in actions.iter().zip(widths).enumerate() {
        let rect = Rect::new(x, y, w.round(), BUTTON_H);
        let (background, color) = if i == 0 {
            (p.accent_fill, p.text_on_accent)
        } else {
            (p.selected_inactive, p.text)
        };
        frame.rect_clipped(rect, RADIUS_ROW, background, editor);

        if app.pointer.hover == Hover::Placeholder(action) {
            frame.rect_clipped(rect, RADIUS_ROW, p.hover, editor);
        }

        ui_text_small(frame, app, rect.x + 12.0, rect, label, color, editor);
        hits.push((rect, action));
        x = rect.right() + GAP;
    }

    app.hits.placeholder = hits;
}

/// 绘制打开了目录但没有标签时的欢迎页：几条常用操作，前面是图标，快捷键放在圆角键帽里；
/// 点击一项执行该命令，悬停时铺底色并提亮图标与标题文字。
pub(super) fn draw_welcome(app: &mut App, frame: &mut Frame<'_>) {
    #[derive(Clone, Copy)]
    enum Icon {
        Open,
        OpenFile,
        New,
        Find,
        Quick,
        Commands,
        Recent,
    }

    // 只有 macOS 的选择器能同时选文件和目录，其他平台上打开文件和打开目录是两项。
    let mut items = if cfg!(target_os = "macos") {
        vec![(Icon::Open, t!("editor-welcome-open"), Action::OpenFile)]
    } else {
        vec![
            (
                Icon::OpenFile,
                t!("editor-welcome-open-file"),
                Action::OpenFile,
            ),
            (
                Icon::Open,
                t!("editor-welcome-open-folder"),
                Action::OpenFolder,
            ),
        ]
    };
    items.extend([
        (Icon::New, t!("editor-welcome-new-file"), Action::NewFile),
        (
            Icon::Quick,
            t!("editor-welcome-go-to-file"),
            Action::QuickOpen,
        ),
        (
            Icon::Find,
            t!("editor-welcome-find-in-files"),
            Action::FindInFiles,
        ),
        (
            Icon::Commands,
            t!("editor-welcome-command-palette"),
            Action::ShowCommands,
        ),
        (
            Icon::Recent,
            t!("editor-welcome-recent-files"),
            Action::OpenRecentFile,
        ),
    ]);
    // 一行的高度与整列的基准宽度（逻辑像素）。
    const ROW: f32 = 36.0;
    const WIDTH: f32 = 280.0;

    let p = &*app.palette;
    let editor = app.layout.editor;
    let width = WIDTH.min((editor.w - 32.0).max(0.0));
    if width <= 0.0 {
        app.hits.start = Vec::new();
        return;
    }
    let left = (editor.x + (editor.w - width) / 2.0).round();
    const OFFER: f32 = 58.0;
    let rows = items.len() as f32 * ROW;
    let offer = app.offer_git() && width >= 135.0 && editor.h >= rows + OFFER;
    let count = items.len() + usize::from(offer);
    let height = rows + if offer { OFFER } else { 0.0 };
    let mut top = (editor.y + (editor.h - height) / 2.0).round();
    let mut hits = Vec::with_capacity(count + usize::from(offer));
    if offer {
        let row = Rect::new(left, top, width, OFFER);
        draw_git_offer(app, frame, row, &mut hits);
        top += OFFER;
    }
    for (i, (icon, action, key)) in items.into_iter().enumerate() {
        let row = Rect::new(left, top + i as f32 * ROW, width, ROW);
        let (cx, cy) = (row.x + 10.0, icon_center_y(app, row, app.fonts.ui));
        // 悬停底色左右各多出 8，使图标与底色边缘留出间距；上下各收进 4，相邻两行的底色之间
        // 留出空隙。点击范围与底色相同并裁剪到编辑区内。
        let target = StartAction::Command(key);
        let pill = row.inset(-8.0, 4.0);
        let hovered = app.pointer.hover == Hover::Start(target);
        if hovered {
            frame.rect_clipped(pill, RADIUS_ROW, p.hover, editor);
        }
        let hit = pill.intersect(editor);
        if hit.w > 0.0 && hit.h > 0.0 {
            hits.push((hit, target));
        }
        let color = if hovered { p.text } else { p.text_muted };

        match icon {
            Icon::Open => icons::folder(frame, (cx - 7.5, cy - 6.0), true, color, editor),
            Icon::OpenFile => icons::files(frame, (cx, cy), 1.0, color, editor),
            Icon::New => icons::new_file(frame, (cx - 6.0, cy - 7.5), color, editor),
            Icon::Find => icons::search(frame, (cx, cy), 1.0, color, editor),
            Icon::Quick => icons::files(frame, (cx, cy), 1.0, color, editor),
            Icon::Commands => icons::list_view(frame, (cx, cy), color, editor),
            Icon::Recent => icons::history(frame, (cx, cy), color, editor),
        }

        let shortcut = keymap::shortcut(key);
        let key_w = shortcut
            .as_deref()
            .map_or(0.0, |k| measure_kbd(frame, app.fonts.ui_small, k) + 12.0);
        let show_key = shortcut.is_some() && (row.w - 32.0 - key_w) >= 40.0;
        let text_room = if show_key {
            (row.w - 32.0 - key_w).max(0.0)
        } else {
            (row.w - 32.0).max(0.0)
        };
        if text_room > 0.0 {
            let shown = ellipsize(frame, action, app.fonts.ui, text_room);
            let text_clip = Rect::new(row.x + 32.0, row.y, text_room, row.h).intersect(editor);
            ui_text(frame, app, row.x + 32.0, row, &shown, color, text_clip);
        }
        if show_key && let Some(key) = shortcut {
            draw_keycap(app, frame, row, &key, editor);
        }
    }
    app.hits.start = hits;
}

/// 空编辑区保留一次性入口，左侧查看改动和右侧关闭分别命中。
fn draw_git_offer(
    app: &App,
    frame: &mut Frame<'_>,
    row: Rect,
    hits: &mut Vec<(Rect, StartAction)>,
) {
    let p = &*app.palette;
    let dismiss = t!("editor-welcome-dismiss-git");
    let full = frame.measure(Font::ui(app.fonts.ui_small), dismiss) + 16.0;
    let title = t!("editor-welcome-enable-git");
    let title_w = frame.measure(Font::ui(app.fonts.ui), title);
    let compact = row.w < full + title_w + 34.0;
    let w = if compact { 28.0 } else { full };
    let button = row.inset(-8.0, 4.0);
    let close = Rect::new(button.right() - w, button.y, w, button.h);
    let enable = Rect::new(button.x, button.y, button.w - w - 4.0, button.h);
    for (rect, action) in [
        (enable, StartAction::EnableGit),
        (close, StartAction::DismissGit),
    ] {
        if app.pointer.hover == Hover::Start(action) {
            frame.rect_clipped(rect, RADIUS_ROW, p.hover, rect);
        }
        hits.push((rect, action));
    }
    let heading = Rect::new(row.x, row.y + 7.0, row.w, 24.0);
    let detail = Rect::new(row.x, heading.bottom(), row.w, 18.0);
    let scope = t!("editor-welcome-git-scope");
    let x = if frame.measure(Font::ui(app.fonts.ui_small), scope) <= enable.w - 46.0 {
        let cy = icon_center_y(app, heading, app.fonts.ui);
        icons::git(frame, (row.x + 10.0, cy), 1.0, p.accent, enable);
        row.x + 32.0
    } else {
        row.x
    };
    let label = if title_w <= enable.right() - x - 6.0 {
        title
    } else {
        t!("editor-welcome-enable-git-short")
    };
    ui_text(frame, app, x, heading, label, p.accent, enable);
    ui_text_small(frame, app, x, detail, scope, p.text_muted, enable);
    if compact {
        icons::close(
            frame,
            (close.x + w / 2.0, close.y + close.h / 2.0),
            6.0,
            p.text_muted,
            close,
        );
    } else {
        ui_text_small(frame, app, close.x + 8.0, row, dismiss, p.text_muted, close);
    }
}
