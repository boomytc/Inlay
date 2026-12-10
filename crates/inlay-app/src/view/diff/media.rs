//! 图片、视觉 SVG 与音视频差异的正文绘制（独立差异标签与合并差异内嵌段共用）。
//!
//! 图片差异支持三种模式：并排（默认，联动缩放/平移）、卷帘滑块（共同画布居中对齐）、
//! 叠图透明（共同画布居中对齐 + 可调不透明度）；新增或删除时仅展示存在的一侧。
//! 音视频差异在独立标签中提供左右独立控制栏（默认单活互斥 + 顶栏可选同步播放），
//! 在合并差异中以静态首帧/音频卡片展示，点击后单活播放、滚出视口自动暂停。

mod audio_video;
pub(super) mod header;
mod image;

use cpui_render::{Color, Font, Frame, Rect};
use inlay_editor::diff_view::{DiffView, MediaSideState};
use inlay_editor::size_text;
use inlay_i18n::t;

use self::audio_video::draw_av_body;
use self::image::draw_image_body;
use crate::app::{App, DiffTarget, Hover};
use crate::icons;
use crate::theme::RADIUS_ROW;
use crate::view::{ellipsize, ui_text, ui_text_small};

/// 绘制独立差异标签中的媒体正文区域（图片 / 视觉 SVG / 音视频）。
pub(super) fn draw_standalone(
    app: &mut App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    body: Rect,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    if body.w <= 0.0 || body.h <= 0.0 {
        return;
    }
    let Some(media) = view.media.as_ref() else {
        return;
    };
    let bg = app.palette.editor_bg;
    frame.surface(body, bg);
    if media.is_image_visual() {
        draw_image_body(app, frame, view, media, body, body, None, hits);
    } else if media.is_audio_video() {
        draw_av_body(app, frame, view, media, body, body, None, hits);
    }
}

/// 绘制合并差异中某一段的媒体正文区域（按完整 `area` 排版，裁剪到可见视口 `clip`）。
///
/// 返回当前段内激活的合并音视频播放器是否处于可见视口内（用于滚出视口自动暂停）。
pub(super) fn draw_combined_body(
    app: &mut App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    section_id: u32,
    area: Rect,
    clip: Rect,
    hits: &mut Vec<(Rect, DiffTarget)>,
) -> bool {
    let visible = area.intersect(clip);
    if visible.w <= 0.0 || visible.h <= 0.0 {
        return false;
    }
    let Some(media) = view.media.as_ref() else {
        return false;
    };
    let bg = app.palette.editor_bg;
    frame.surface(visible, bg);
    if media.is_image_visual() {
        draw_image_body(
            app,
            frame,
            view,
            media,
            area,
            visible,
            Some(section_id),
            hits,
        );
        false
    } else if media.is_audio_video() {
        draw_av_body(
            app,
            frame,
            view,
            media,
            area,
            visible,
            Some(section_id),
            hits,
        )
    } else {
        false
    }
}

/// 居中绘制一行提示文案及下方 1～2 枚操作按钮（支持 `FFmpeg` 安装、重试与转码取消）。
#[allow(clippy::too_many_arguments)]
fn draw_status_with_action(
    app: &App,
    frame: &mut Frame<'_>,
    area: Rect,
    clip: Rect,
    msg: &str,
    msg_color: Color,
    actions: &[(DiffTarget, &str, bool)],
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let area_clip = area.intersect(clip);
    if area_clip.w <= 4.0 || area_clip.h <= 4.0 {
        return;
    }
    let p = &*app.palette;
    let cx = area.x + area.w * 0.5;
    let max_w = (area.w - 32.0).max(24.0);
    let total_h = 20.0 + 12.0 + 26.0;
    let y = (area.y + (area.h - total_h) * 0.5)
        .max(area.y + 8.0)
        .round();

    let text = ellipsize(frame, msg, app.fonts.ui_small, max_w);
    let mw = frame.measure(Font::ui(app.fonts.ui_small), &text);
    let row = Rect::new(area.x + 16.0, y, max_w, 20.0);
    ui_text_small(
        frame,
        app,
        (cx - mw * 0.5).round(),
        row,
        &text,
        msg_color,
        area_clip,
    );

    if actions.is_empty() {
        return;
    }
    let gap = 8.0;
    let btn_y = row.bottom() + 12.0;
    let per_max =
        ((max_w - gap * (actions.len().saturating_sub(1) as f32)) / actions.len() as f32).max(28.0);
    let measured: Vec<(DiffTarget, String, f32, bool)> = actions
        .iter()
        .map(|&(target, label, primary)| {
            let text = ellipsize(frame, label, app.fonts.ui_small, (per_max - 20.0).max(12.0));
            let w = (frame.measure(Font::ui(app.fonts.ui_small), &text) + 22.0)
                .min(per_max)
                .round();
            (target, text.into_owned(), w, primary)
        })
        .collect();
    let row_w: f32 = measured.iter().map(|(_, _, w, _)| *w).sum::<f32>()
        + gap * (measured.len().saturating_sub(1) as f32);
    let mut x = (cx - row_w * 0.5).round();
    for (target, label, bw, primary) in measured {
        let btn = Rect::new(x, btn_y, bw, 26.0);
        let btn_clip = btn.intersect(area_clip);
        let hovered = app.pointer.hover == Hover::Diff(target);
        let bg = if primary {
            p.accent
        } else {
            p.selected_inactive
        };
        frame.rect_clipped(btn, RADIUS_ROW, bg, area_clip);
        if hovered {
            frame.rect_clipped(btn, RADIUS_ROW, p.hover, area_clip);
        }
        let lw = frame.measure(Font::ui(app.fonts.ui_small), &label);
        let fg = if primary { p.text_on_accent } else { p.text };
        ui_text_small(
            frame,
            app,
            (btn.x + (btn.w - lw) * 0.5).round(),
            btn,
            &label,
            fg,
            btn_clip,
        );
        if btn_clip.w > 0.0 && btn_clip.h > 0.0 {
            hits.push((btn_clip, target));
        }
        x += bw + gap;
    }
}

/// 状态卡（待提取/下载、流式进度、未拉取 LFS 指针、加载中、失败）。
#[allow(clippy::too_many_arguments)]
fn draw_side_status_card(
    app: &App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    side: usize,
    state: &MediaSideState,
    pane: Rect,
    clip: Rect,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let p = &*app.palette;
    let cx = pane.x + pane.w * 0.5;
    let max_w = (pane.w - 36.0).max(40.0);
    let side_title = &view.side(side).title;

    match state {
        MediaSideState::Absent => {}
        MediaSideState::Pending => {
            draw_centered_message(app, frame, pane, clip, t!("git-diff-media-loading"));
        }
        MediaSideState::NeedsFetch { size, remote, .. } => {
            let mut y = (pane.y + (pane.h - 92.0) * 0.5).max(pane.y + 12.0).round();
            let title = format!("{side_title} · {}", size_text(*size));
            let title = ellipsize(frame, &title, app.fonts.ui, max_w);
            let tw = frame.measure(Font::ui(app.fonts.ui), &title);
            let row = Rect::new(pane.x + 18.0, y, max_w, 20.0);
            ui_text(
                frame,
                app,
                (cx - tw * 0.5).round(),
                row,
                &title,
                p.text,
                clip,
            );
            y = row.bottom() + 6.0;

            let hint = if *remote {
                t!("git-diff-media-remote-hint", size = size_text(*size))
            } else {
                t!("git-diff-media-large-hint", size = size_text(*size))
            };
            let hint = ellipsize(frame, &hint, app.fonts.ui_small, max_w);
            let hw = frame.measure(Font::ui(app.fonts.ui_small), &hint);
            let hrow = Rect::new(pane.x + 18.0, y, max_w, 18.0);
            ui_text_small(
                frame,
                app,
                (cx - hw * 0.5).round(),
                hrow,
                &hint,
                p.text_dim,
                clip,
            );
            y = hrow.bottom() + 14.0;

            let raw_label = if *remote {
                t!("git-diff-media-download")
            } else {
                t!("git-diff-media-extract")
            };
            let label = ellipsize(
                frame,
                raw_label,
                app.fonts.ui_small,
                (max_w - 28.0).max(16.0),
            );
            let lw = frame.measure(Font::ui(app.fonts.ui_small), &label);
            let bw = (lw + 28.0).min(max_w);
            let btn = Rect::new((cx - bw * 0.5).round(), y, bw.round(), 28.0);
            let btn_clip = btn.intersect(clip);
            let target = DiffTarget::MediaFetch(side);
            let hovered = app.pointer.hover == Hover::Diff(target);
            frame.rect_clipped(btn, RADIUS_ROW, p.accent, clip);
            if hovered {
                frame.rect_clipped(btn, RADIUS_ROW, p.hover, clip);
            }
            ui_text_small(
                frame,
                app,
                (btn.x + (btn.w - lw) * 0.5).round(),
                btn,
                &label,
                p.text_on_accent,
                btn_clip,
            );
            if btn_clip.w > 0.0 && btn_clip.h > 0.0 {
                hits.push((btn_clip, target));
            }
        }
        MediaSideState::Fetching {
            downloaded,
            total,
            remote,
            ..
        } => {
            let mut y = (pane.y + (pane.h - 86.0) * 0.5).max(pane.y + 12.0).round();
            let done = size_text(*downloaded);
            let tot = if *total > 0 {
                size_text((*total).max(*downloaded))
            } else {
                "?".to_owned()
            };
            let msg = if *remote {
                t!("git-diff-media-downloading", done = done, total = tot)
            } else {
                t!("git-diff-media-extracting", done = done, total = tot)
            };
            let msg = ellipsize(frame, &msg, app.fonts.ui, max_w);
            let mw = frame.measure(Font::ui(app.fonts.ui), &msg);
            let row = Rect::new(pane.x + 18.0, y, max_w, 20.0);
            ui_text(
                frame,
                app,
                (cx - mw * 0.5).round(),
                row,
                &msg,
                p.text_muted,
                clip,
            );
            y = row.bottom() + 12.0;

            let bar_w = 200.0f32.min(max_w);
            let track = Rect::new((cx - bar_w * 0.5).round(), y, bar_w.round(), 4.0);
            frame.rect_clipped(track, 2.0, p.selected_inactive, clip);
            let frac = if *total > 0 {
                (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let fill_w = (track.w * frac).round();
            if fill_w > 0.0 {
                frame.rect_clipped(
                    Rect::new(track.x, track.y, fill_w, 4.0),
                    2.0,
                    p.accent,
                    clip,
                );
            }
            y = track.bottom() + 14.0;

            let label = ellipsize(
                frame,
                t!("git-diff-media-cancel"),
                app.fonts.ui_small,
                (max_w - 24.0).max(16.0),
            );
            let lw = frame.measure(Font::ui(app.fonts.ui_small), &label);
            let bw = (lw + 24.0).min(max_w);
            let btn = Rect::new((cx - bw * 0.5).round(), y, bw.round(), 26.0);
            let btn_clip = btn.intersect(clip);
            let target = DiffTarget::MediaCancelFetch(side);
            let hovered = app.pointer.hover == Hover::Diff(target);
            frame.rect_clipped(btn, RADIUS_ROW, p.selected_inactive, clip);
            if hovered {
                frame.rect_clipped(btn, RADIUS_ROW, p.hover, clip);
            }
            ui_text_small(
                frame,
                app,
                (btn.x + (btn.w - lw) * 0.5).round(),
                btn,
                &label,
                p.text,
                btn_clip,
            );
            if btn_clip.w > 0.0 && btn_clip.h > 0.0 {
                hits.push((btn_clip, target));
            }
        }
        MediaSideState::LfsPointer { size, .. } => {
            let mut y = (pane.y + (pane.h - 68.0) * 0.5).max(pane.y + 12.0).round();
            let icon_space = 20.0;
            let title_max = (max_w - icon_space).max(20.0);
            let title = t!("git-diff-media-lfs-title", size = size_text(*size));
            let title = ellipsize(frame, &title, app.fonts.ui, title_max);
            let tw = frame.measure(Font::ui(app.fonts.ui), &title);
            let total_w = icon_space + tw;
            let start_x = (cx - total_w * 0.5).max(pane.x + 18.0).round();
            let row = Rect::new(pane.x + 18.0, y, max_w, 20.0);
            icons::warning(frame, (start_x + 7.0, row.y + 10.0), p.warning, clip);
            ui_text(frame, app, start_x + icon_space, row, &title, p.text, clip);
            y = row.bottom() + 8.0;

            let detail = ellipsize(
                frame,
                t!("git-diff-media-lfs-detail"),
                app.fonts.ui_small,
                max_w,
            );
            let dw = frame.measure(Font::ui(app.fonts.ui_small), &detail);
            let drow = Rect::new(pane.x + 18.0, y, max_w, 18.0);
            ui_text_small(
                frame,
                app,
                (cx - dw * 0.5).round(),
                drow,
                &detail,
                p.text_dim,
                clip,
            );
        }
        MediaSideState::Failed { reason, retry } => {
            let msg = t!("editor-preview-failed", reason = reason.as_str());
            if retry.is_some() {
                draw_status_with_action(
                    app,
                    frame,
                    pane,
                    clip,
                    &msg,
                    p.error,
                    &[(DiffTarget::MediaFetch(side), t!("editor-retry"), false)],
                    hits,
                );
            } else {
                draw_status_with_action(app, frame, pane, clip, &msg, p.error, &[], hits);
            }
        }
        MediaSideState::Image(_) | MediaSideState::AudioVideo { .. } => {}
    }
}

fn draw_centered_message(app: &App, frame: &mut Frame<'_>, area: Rect, clip: Rect, msg: &str) {
    let p = &*app.palette;
    let max_w = (area.w - 32.0).max(20.0);
    let text = ellipsize(frame, msg, app.fonts.ui_small, max_w);
    let w = frame.measure(Font::ui(app.fonts.ui_small), &text);
    let row = Rect::new(
        area.x + 16.0,
        (area.y + (area.h - 20.0) * 0.5).round(),
        max_w,
        20.0,
    );
    ui_text_small(
        frame,
        app,
        (area.x + (area.w - w) * 0.5).round(),
        row,
        &text,
        p.text_muted,
        clip,
    );
}

fn draw_side_badge(
    app: &App,
    frame: &mut Frame<'_>,
    pane: Rect,
    clip: Rect,
    title: &str,
    meta: Option<&str>,
    include_title: bool,
) {
    let text = match (include_title, meta) {
        (true, Some(m)) => format!("{title} · {m}"),
        (true, None) => title.to_owned(),
        (false, Some(m)) => m.to_owned(),
        (false, None) => return,
    };
    let p = &*app.palette;
    let max_w = (pane.w - 16.0).max(20.0);
    let text = ellipsize(frame, &text, app.fonts.ui_small, (max_w - 14.0).max(8.0));
    let tw = frame.measure(Font::ui(app.fonts.ui_small), &text);
    let pill = Rect::new(
        pane.x + 8.0,
        pane.bottom() - 26.0,
        (tw + 14.0).min(max_w),
        20.0,
    );
    let pill_clip = pill.intersect(clip);
    if pill_clip.w <= 0.0 || pill_clip.h <= 0.0 {
        return;
    }
    frame.rect_clipped(pill, RADIUS_ROW, p.group_bg.alpha(0.88), clip);
    ui_text_small(
        frame,
        app,
        pill.x + 7.0,
        pill,
        &text,
        p.text_muted,
        pill_clip,
    );
}

fn draw_corner_pill(
    app: &App,
    frame: &mut Frame<'_>,
    stage: Rect,
    clip: Rect,
    text: &str,
    left: bool,
) {
    let p = &*app.palette;
    let max_w = (stage.w * 0.44).max(40.0);
    let text = ellipsize(frame, text, app.fonts.ui_small, (max_w - 14.0).max(8.0));
    let tw = frame.measure(Font::ui(app.fonts.ui_small), &text);
    let pw = (tw + 14.0).min(max_w);
    let x = if left {
        stage.x + 8.0
    } else {
        stage.right() - 8.0 - pw
    };
    let pill = Rect::new(x, stage.y + 8.0, pw, 20.0);
    let pill_clip = pill.intersect(clip);
    if pill_clip.w <= 0.0 || pill_clip.h <= 0.0 {
        return;
    }
    frame.rect_clipped(pill, RADIUS_ROW, p.group_bg.alpha(0.88), clip);
    ui_text_small(
        frame,
        app,
        pill.x + 7.0,
        pill,
        &text,
        p.text_muted,
        pill_clip,
    );
}

fn split_panes(area: Rect) -> (Rect, Rect) {
    let half = ((area.w - 1.0) * 0.5).floor().max(1.0);
    let left = Rect::new(area.x, area.y, half, area.h);
    let right = Rect::new(
        left.right() + 1.0,
        area.y,
        (area.right() - left.right() - 1.0).max(1.0),
        area.h,
    );
    (left, right)
}

fn draw_divider(app: &App, frame: &mut Frame<'_>, x: f32, area: Rect, clip: Rect) {
    frame.rect_clipped(
        Rect::new(x, area.y, 1.0, area.h),
        0.0,
        app.palette.separator,
        clip,
    );
}
