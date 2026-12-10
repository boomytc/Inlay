//! 媒体差异顶栏绘制（模式切换胶囊、同步播放开关、体积差、缩放重置与双侧/单侧标题）。

use cpui_render::{Font, Frame, Rect};
use inlay_editor::diff_view::{DiffView, ImageDiffMode, LEFT, MediaDiffKind, RIGHT};
use inlay_i18n::t;

use crate::app::diff::DIFF_TEXT_PAD;
use crate::app::{App, DiffTarget, Hover};
use crate::icons::{self, Direction};
use crate::view::diff::{BUTTON, TITLE_MIN};
use crate::view::{center, draw_button, ellipsize, ui_text, ui_text_small};

/// 绘制媒体差异（图片 / 视觉 SVG / 音视频）的顶栏控件、大小变化与标题。
#[allow(clippy::too_many_arguments)]
pub(in crate::view::diff) fn draw_media_header(
    app: &App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    header: Rect,
    mut right: f32,
    y: f32,
    combined: Option<DiffTarget>,
    combined_on: bool,
    open: Option<DiffTarget>,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let p = &*app.palette;
    let files = [DiffTarget::NextFile, DiffTarget::PreviousFile];
    let files = files.iter().copied().filter(|_| app.diff_steps_files());
    let targets = combined.into_iter().chain(files).chain(open);
    for target in targets {
        let rect = Rect::new(right - BUTTON, y, BUTTON, BUTTON);
        right = rect.x - 2.0;
        draw_button(
            frame,
            p,
            rect,
            header,
            app.pointer.hover == Hover::Diff(target),
            target == DiffTarget::Combined && combined_on,
        );
        let c = center(rect);
        match target {
            DiffTarget::PreviousFile => {
                icons::chevron(frame, c, 8.0, Direction::Left, p.text_muted, rect)
            }
            DiffTarget::NextFile => {
                icons::chevron(frame, c, 8.0, Direction::Right, p.text_muted, rect)
            }
            DiffTarget::OpenFile => icons::open_file(frame, c, p.text_muted, rect),
            DiffTarget::Combined if combined_on => icons::files(frame, c, 1.0, p.text, rect),
            DiffTarget::Combined => icons::files(frame, c, 1.0, p.text_muted, rect),
            _ => {}
        }
        hits.push((rect, target));
    }

    if let Some(media) = view.media.as_ref() {
        // SVG 视觉模式下提供一键切回源码差异。
        if media.kind == MediaDiffKind::Svg {
            right -= 4.0;
            right = draw_header_pill(
                app,
                frame,
                header,
                right,
                y,
                t!("git-diff-media-source"),
                DiffTarget::MediaVisualToggle,
                false,
                hits,
            );
        }
        // 图片/SVG 视觉对比且双侧均已就绪时提供「并排 / 卷帘 / 叠图」切换按钮和缩放还原。
        if media.is_image_visual() && media.both_pictures().is_some() {
            right -= 4.0;
            for (mode, label) in [
                (ImageDiffMode::Overlay, t!("git-diff-image-overlay")),
                (ImageDiffMode::Swipe, t!("git-diff-image-swipe")),
                (ImageDiffMode::SideBySide, t!("git-diff-image-side-by-side")),
            ] {
                right = draw_header_pill(
                    app,
                    frame,
                    header,
                    right,
                    y,
                    label,
                    DiffTarget::ImageMode(mode),
                    media.image_mode == mode,
                    hits,
                );
            }
        }
        let use_viewport = !app.is_background_pane()
            && app
                .editor
                .active()
                .is_some_and(|d| app.diff.media.viewport.matches(d.id, view));
        if media.is_image_visual()
            && use_viewport
            && ((app.diff.media.viewport.zoom - 1.0).abs() > 0.01
                || app.diff.media.viewport.scroll != (0.0, 0.0))
        {
            right -= 4.0;
            let zoom_label = format!("{}%", (app.diff.media.viewport.zoom * 100.0).round() as u32);
            right = draw_header_pill(
                app,
                frame,
                header,
                right,
                y,
                &zoom_label,
                DiffTarget::ImageZoomReset,
                false,
                hits,
            );
        }
        // 音视频双侧均存在时提供「同步播放」开关。
        if media.is_audio_video() && media.has_both_sides() {
            right -= 4.0;
            right = draw_header_pill(
                app,
                frame,
                header,
                right,
                y,
                t!("git-diff-media-sync"),
                DiffTarget::MediaSyncToggle,
                media.sync_playback,
                hits,
            );
        }
    }
    right -= 10.0;
    if view.is_identical() {
        let text = t!("editor-diff-identical");
        let w = frame.measure(Font::ui(app.fonts.ui_small), text);
        right -= w;
        ui_text_small(frame, app, right, header, text, p.text_muted, header);
    } else if let Some(media) = view.media.as_ref()
        && let Some((delta_text, delta)) = crate::app::diff::media::media_size_delta(media)
    {
        let color = match delta.cmp(&0) {
            std::cmp::Ordering::Greater => p.git_added,
            std::cmp::Ordering::Less => p.git_deleted,
            std::cmp::Ordering::Equal => p.text_muted,
        };
        let w = frame.measure(Font::ui(app.fonts.ui_small), &delta_text);
        right -= w;
        ui_text_small(frame, app, right, header, &delta_text, color, header);
    }
    let stats_left = right - 8.0;
    draw_media_header_titles(app, frame, view, header, stats_left);
}

/// 在差异顶栏自右向左绘制一枚文字胶囊按钮，返回新右边界横坐标。
#[allow(clippy::too_many_arguments)]
pub(in crate::view::diff) fn draw_header_pill(
    app: &App,
    frame: &mut Frame<'_>,
    header: Rect,
    right: f32,
    y: f32,
    label: &str,
    target: DiffTarget,
    active: bool,
    hits: &mut Vec<(Rect, DiffTarget)>,
) -> f32 {
    let p = &*app.palette;
    let w = (frame.measure(Font::ui(app.fonts.ui_small), label) + 16.0).round();
    let rect = Rect::new(right - w, y, w, BUTTON);
    if rect.x < header.x + TITLE_MIN {
        return right;
    }
    let hovered = app.pointer.hover == Hover::Diff(target);
    draw_button(frame, p, rect, header, hovered, active);
    let ink = if active {
        p.accent
    } else if hovered {
        p.text
    } else {
        p.text_muted
    };
    ui_text_small(frame, app, rect.x + 8.0, rect, label, ink, header);
    hits.push((rect, target));
    rect.x - 2.0
}

/// 在媒体差异顶栏左侧绘制两侧标题（新增/删除单侧与卷帘/叠图模式以 `→` 连接）。
fn draw_media_header_titles(
    app: &App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    header: Rect,
    stats_left: f32,
) {
    let p = &*app.palette;
    let Some(media) = view.media.as_ref() else {
        return;
    };
    let single = media.single_side();
    let unified_titles = single.is_some()
        || (media.is_image_visual()
            && media.both_pictures().is_some()
            && media.image_mode != ImageDiffMode::SideBySide);
    let clip = Rect::new(
        header.x,
        header.y,
        (stats_left - header.x).max(0.0),
        header.h,
    );
    if clip.w < TITLE_MIN {
        return;
    }
    let rel_path = view.repo_path.as_deref().map(|path| {
        let root = app.git.root.as_deref();
        root.and_then(|r| path.strip_prefix(r).ok())
            .unwrap_or(path)
            .display()
            .to_string()
    });

    if unified_titles {
        let mut x = header.x + DIFF_TEXT_PAD;
        // 新增或删除单侧差异同样显示 `old → new`，让用户明确看到另一侧不存在或已删除。
        let text = format!("{} → {}", view.old.title, view.new.title);
        let label = ellipsize(frame, &text, app.fonts.ui, (clip.right() - x).max(0.0));
        x = ui_text(frame, app, x, header, &label, p.text, clip);
        if let Some(path) = rel_path {
            let px = x + 12.0;
            let path = ellipsize(
                frame,
                &path,
                app.fonts.ui_small,
                (clip.right() - px).max(0.0),
            );
            ui_text_small(frame, app, px, header, &path, p.text_dim, clip);
        }
        return;
    }

    let mid = header.x + header.w * 0.5;
    for (side, start, end) in [
        (LEFT, header.x, mid.min(stats_left)),
        (RIGHT, mid, stats_left),
    ] {
        let pane_clip = Rect::new(start, header.y, (end - start).max(0.0), header.h);
        if pane_clip.w < TITLE_MIN {
            continue;
        }
        let x = start + DIFF_TEXT_PAD;
        let title = &view.side(side).title;
        let label = ellipsize(frame, title, app.fonts.ui, (pane_clip.right() - x).max(0.0));
        let end_x = ui_text(frame, app, x, header, &label, p.text, pane_clip);
        if side == LEFT
            && let Some(path) = &rel_path
        {
            let px = end_x + 12.0;
            let path = ellipsize(
                frame,
                path,
                app.fonts.ui_small,
                (pane_clip.right() - px).max(0.0),
            );
            ui_text_small(frame, app, px, header, &path, p.text_dim, pane_clip);
        }
    }
}
