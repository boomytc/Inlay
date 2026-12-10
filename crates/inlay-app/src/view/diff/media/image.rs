//! 图片与视觉 SVG 差异的绘制（并排、卷帘、叠图模式及单侧预览）。

use std::sync::Arc;

use cpui_render::{Font, Frame, Rect, Stroke};
use inlay_editor::diff_view::{DiffView, ImageDiffMode, LEFT, MediaDiff, MediaSideState, RIGHT};
use inlay_i18n::t;
use inlay_preview::image::Picture;

use super::{draw_corner_pill, draw_divider, draw_side_badge, draw_side_status_card, split_panes};
use crate::app::diff::media::{
    COMBINED_IMAGE_MARGIN, IMAGE_DIFF_MARGIN, ImageDiffViewport, OVERLAY_STRIP_H, canvas_metrics,
    media_side_meta, media_size_delta, standalone_image_stage,
};
use crate::app::{App, DiffTarget, Hover};
use crate::icons::{self, Direction};
use crate::view::editor::draw_checker;
use crate::view::{draw_button, ui_text_small};

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_image_body(
    app: &mut App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    media: &MediaDiff,
    area: Rect,
    clip: Rect,
    combined_section: Option<u32>,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let standalone = combined_section.is_none();
    let use_viewport = standalone
        && !app.is_background_pane()
        && app
            .editor
            .active()
            .is_some_and(|d| app.diff.media.viewport.matches(d.id, view));
    let both_sides = media.has_both_sides();
    let both_ready = media.both_pictures().is_some();

    // 合并差异中双侧就绪时顶部画一条紧凑的模式切换与透明度栏；独立差异在叠图模式时与
    // `standalone_image_stage` 共享同一 `OVERLAY_STRIP_H` 扣除条件，保证缩放/拖拽锚点完全一致。
    let show_strip = if standalone {
        both_ready && media.image_mode == ImageDiffMode::Overlay
    } else {
        both_ready
    };
    let (strip, stage) = if show_strip && area.h > OVERLAY_STRIP_H + 32.0 {
        let s = Rect::new(area.x, area.y, area.w, OVERLAY_STRIP_H);
        let st = if standalone {
            standalone_image_stage(area, media)
        } else {
            Rect::new(
                area.x,
                area.y + OVERLAY_STRIP_H,
                area.w,
                area.h - OVERLAY_STRIP_H,
            )
        };
        (Some(s), st)
    } else {
        (None, area)
    };

    if let Some(strip) = strip {
        draw_image_strip(app, frame, media, strip, clip, !standalone, hits);
    }

    let stage_clip = stage.intersect(clip);
    if stage_clip.w <= 0.0 || stage_clip.h <= 0.0 {
        return;
    }

    // 仅有一侧存在（新增或删除）：只展示存在的一侧。
    if let Some(side) = media.single_side() {
        if use_viewport {
            app.diff.media.last_panes = [Rect::default(), Rect::default()];
            app.diff.media.last_panes[side] = stage;
            app.diff.media.last_canvas = stage;
        }
        draw_single_image_side(
            app,
            frame,
            view,
            media,
            side,
            stage,
            stage_clip,
            standalone,
            use_viewport,
            hits,
        );
        return;
    }

    // 两侧都存在但尚未同时解码出图片（例如某侧待提取、正在下载、LFS 指针、解析失败）：并排展示各自状态。
    if !both_sides || !both_ready {
        let (left_pane, right_pane) = split_panes(stage);
        if use_viewport {
            app.diff.media.last_panes = [left_pane, right_pane];
            app.diff.media.last_canvas = stage;
        }
        draw_divider(app, frame, left_pane.right(), stage, stage_clip);
        draw_single_image_side(
            app,
            frame,
            view,
            media,
            LEFT,
            left_pane,
            left_pane.intersect(stage_clip),
            standalone,
            use_viewport,
            hits,
        );
        draw_single_image_side(
            app,
            frame,
            view,
            media,
            RIGHT,
            right_pane,
            right_pane.intersect(stage_clip),
            standalone,
            use_viewport,
            hits,
        );
        return;
    }

    let Some((old_pic, new_pic)) = media.both_pictures() else {
        return;
    };
    let old_pic = Arc::clone(old_pic);
    let new_pic = Arc::clone(new_pic);
    let margin = if standalone {
        IMAGE_DIFF_MARGIN
    } else {
        COMBINED_IMAGE_MARGIN
    };
    let static_vp = ImageDiffViewport::default();

    match media.image_mode {
        ImageDiffMode::SideBySide => {
            let (left_pane, right_pane) = split_panes(stage);
            if use_viewport {
                app.diff.media.last_panes = [left_pane, right_pane];
            }
            draw_divider(app, frame, left_pane.right(), stage, stage_clip);
            let Some(metrics) = canvas_metrics(Some(&old_pic), Some(&new_pic), left_pane, margin)
            else {
                return;
            };
            let settled_scale = if use_viewport {
                app.diff.media.viewport.settled_pixel_scale(metrics)
            } else {
                static_vp.settled_pixel_scale(metrics)
            };
            let diff_dims = (old_pic.width, old_pic.height) != (new_pic.width, new_pic.height);
            for (side, pane, pic) in [(LEFT, left_pane, &old_pic), (RIGHT, right_pane, &new_pic)] {
                let pane_clip = pane.intersect(stage_clip);
                if pane_clip.w <= 0.0 || pane_clip.h <= 0.0 {
                    continue;
                }
                let (canvas, px_scale) = if use_viewport {
                    app.diff.media.viewport.canvas_rect(metrics, pane, margin)
                } else {
                    static_vp.canvas_rect(metrics, pane, margin)
                };
                let pic_rect = ImageDiffViewport::place_picture_in_canvas(pic, canvas, px_scale);
                if diff_dims || pic.transparent {
                    let checker_rect = if diff_dims { canvas } else { pic_rect };
                    draw_checker(app, frame, checker_rect, pane_clip);
                }
                if diff_dims {
                    let border = app.palette.border;
                    let stroke = Stroke::rounded_rect(canvas.inset(0.5, 0.5), 0.0);
                    frame.stroke(stroke.as_slice(), 1.0, border, pane_clip);
                }
                blit_picture(app, frame, pic, pic_rect, settled_scale, pane_clip, None);
                draw_side_badge(
                    app,
                    frame,
                    pane,
                    pane_clip,
                    &view.side(side).title,
                    media_side_meta(&media.sides[side]).as_deref(),
                    !standalone,
                );
            }
        }
        ImageDiffMode::Swipe => {
            let Some((canvas, old_rect, new_rect, settled_scale)) = prepare_shared_canvas(
                app,
                frame,
                &old_pic,
                &new_pic,
                stage,
                stage_clip,
                margin,
                use_viewport,
            ) else {
                return;
            };

            let split_x = (canvas.x + media.swipe.clamp(0.0, 1.0) * canvas.w).round();
            let left_clip = stage_clip.intersect(Rect::new(
                stage.x,
                stage.y,
                (split_x - stage.x).max(0.0),
                stage.h,
            ));
            let right_clip = stage_clip.intersect(Rect::new(
                split_x,
                stage.y,
                (stage.right() - split_x).max(0.0),
                stage.h,
            ));
            if left_clip.w > 0.0 {
                blit_picture(
                    app,
                    frame,
                    &old_pic,
                    old_rect,
                    settled_scale,
                    left_clip,
                    None,
                );
            }
            if right_clip.w > 0.0 {
                blit_picture(
                    app,
                    frame,
                    &new_pic,
                    new_rect,
                    settled_scale,
                    right_clip,
                    None,
                );
            }

            // 卷帘竖向分割线与可拖拽把手。
            let p = &*app.palette;
            let active = app.pointer.hover == Hover::Diff(DiffTarget::ImageSwipeHandle);
            let line_color = if active { p.accent } else { p.text_on_accent };
            let line_y0 = canvas.y.max(stage_clip.y);
            let line_y1 = canvas.bottom().min(stage_clip.bottom());
            if line_y1 > line_y0 {
                // 深色阴影边 + 亮色中线，确保在亮图与暗图上都清晰可见。
                frame.rect_clipped(
                    Rect::new(split_x - 1.5, line_y0, 3.0, line_y1 - line_y0),
                    0.0,
                    p.scrim_strong,
                    stage_clip,
                );
                frame.rect_clipped(
                    Rect::new(split_x - 0.5, line_y0, 1.0, line_y1 - line_y0),
                    0.0,
                    line_color,
                    stage_clip,
                );
                let cy = (line_y0 + line_y1) * 0.5;
                // 仅在分割线落入视口附近时绘制并注册把手；同时在边缘处收拢圆钮位置，避免在紧凑留白下被裁切。
                let grab = Rect::new(split_x - 14.0, line_y0, 28.0, line_y1 - line_y0)
                    .intersect(stage_clip);
                if grab.w > 0.0 && grab.h > 0.0 {
                    let pill_cx =
                        split_x.clamp(stage.x + 13.0, (stage.right() - 13.0).max(stage.x + 13.0));
                    let pill = Rect::new(pill_cx - 13.0, cy - 13.0, 26.0, 26.0);
                    frame.rect_clipped(
                        pill,
                        13.0,
                        if active { p.accent } else { p.scrim_strong },
                        stage_clip,
                    );
                    let ring = Stroke::rounded_rect(pill.inset(0.5, 0.5), 12.5);
                    frame.stroke(ring.as_slice(), 1.0, p.text_on_accent, stage_clip);
                    icons::chevron(
                        frame,
                        (pill_cx - 4.5, cy),
                        6.0,
                        Direction::Left,
                        p.text_on_accent,
                        stage_clip,
                    );
                    icons::chevron(
                        frame,
                        (pill_cx + 4.5, cy),
                        6.0,
                        Direction::Right,
                        p.text_on_accent,
                        stage_clip,
                    );
                    hits.push((grab, DiffTarget::ImageSwipeHandle));
                }
            }

            // 角落标签：左侧旧图、右侧新图的格式/尺寸/大小及变化量。
            let old_meta = media_side_meta(&media.sides[LEFT])
                .unwrap_or_else(|| format!("{}×{}", old_pic.width, old_pic.height));
            let new_meta = media_side_meta(&media.sides[RIGHT])
                .unwrap_or_else(|| format!("{}×{}", new_pic.width, new_pic.height));
            let delta = media_size_delta(media)
                .map(|(d, _)| format!(" ({d})"))
                .unwrap_or_default();
            let old_tag = format!("{} · {old_meta}", view.old.title);
            let new_tag = format!("{} · {new_meta}{delta}", view.new.title);
            draw_corner_pill(app, frame, stage, stage_clip, &old_tag, true);
            draw_corner_pill(app, frame, stage, stage_clip, &new_tag, false);
            // 按段编号记录卷帘画布范围，避免多段同时可见时互相覆盖。
            if let Some(sec_id) = combined_section {
                app.diff.media.combined_canvases.insert(sec_id, canvas);
            }
        }
        ImageDiffMode::Overlay => {
            let Some((_canvas, old_rect, new_rect, settled_scale)) = prepare_shared_canvas(
                app,
                frame,
                &old_pic,
                &new_pic,
                stage,
                stage_clip,
                margin,
                use_viewport,
            ) else {
                return;
            };
            blit_picture(
                app,
                frame,
                &old_pic,
                old_rect,
                settled_scale,
                stage_clip,
                None,
            );
            if media.overlay_opacity > 0.004 {
                blit_picture(
                    app,
                    frame,
                    &new_pic,
                    new_rect,
                    settled_scale,
                    stage_clip,
                    Some(media.overlay_opacity),
                );
            }
            let old_meta = media_side_meta(&media.sides[LEFT])
                .unwrap_or_else(|| format!("{}×{}", old_pic.width, old_pic.height));
            let new_meta = media_side_meta(&media.sides[RIGHT])
                .unwrap_or_else(|| format!("{}×{}", new_pic.width, new_pic.height));
            let delta = media_size_delta(media)
                .map(|(d, _)| format!(" ({d})"))
                .unwrap_or_default();
            let info = format!(
                "{} ({old_meta}) → {} ({new_meta}){delta}",
                view.old.title, view.new.title
            );
            draw_corner_pill(app, frame, stage, stage_clip, &info, true);
        }
    }
}

/// 卷帘与叠图模式共享的共同画布计算、棋盘格铺底与视口矩形记录。
#[allow(clippy::too_many_arguments)]
fn prepare_shared_canvas(
    app: &mut App,
    frame: &mut Frame<'_>,
    old_pic: &Picture,
    new_pic: &Picture,
    stage: Rect,
    stage_clip: Rect,
    margin: f32,
    use_viewport: bool,
) -> Option<(Rect, Rect, Rect, f32)> {
    if use_viewport {
        app.diff.media.last_panes = [stage, Rect::default()];
    }
    let metrics = canvas_metrics(Some(old_pic), Some(new_pic), stage, margin)?;
    let static_vp = ImageDiffViewport::default();
    let (canvas, px_scale) = if use_viewport {
        app.diff.media.viewport.canvas_rect(metrics, stage, margin)
    } else {
        static_vp.canvas_rect(metrics, stage, margin)
    };
    let settled_scale = if use_viewport {
        app.diff.media.viewport.settled_pixel_scale(metrics)
    } else {
        static_vp.settled_pixel_scale(metrics)
    };
    if use_viewport {
        app.diff.media.last_canvas = canvas;
    }
    let old_rect = ImageDiffViewport::place_picture_in_canvas(old_pic, canvas, px_scale);
    let new_rect = ImageDiffViewport::place_picture_in_canvas(new_pic, canvas, px_scale);
    let diff_dims = (old_pic.width, old_pic.height) != (new_pic.width, new_pic.height);
    if diff_dims || old_pic.transparent || new_pic.transparent {
        draw_checker(app, frame, canvas, stage_clip);
    }
    Some((canvas, old_rect, new_rect, settled_scale))
}

/// 绘制图片差异的辅助条：合并差异内含「并排 / 卷帘 / 叠图」切换按钮，叠图模式含不透明度滑块。
fn draw_image_strip(
    app: &App,
    frame: &mut Frame<'_>,
    media: &MediaDiff,
    strip: Rect,
    clip: Rect,
    show_modes: bool,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let strip_clip = strip.intersect(clip);
    if strip_clip.w <= 0.0 || strip_clip.h <= 0.0 {
        return;
    }
    let p = &*app.palette;
    frame.rect_clipped(strip, 0.0, p.group_bg, strip_clip);
    frame.rect_clipped(
        Rect::new(strip.x, strip.bottom() - 1.0, strip.w, 1.0),
        0.0,
        p.separator,
        strip_clip,
    );

    let mut x = strip.x + 12.0;
    let btn_h = 22.0;
    let btn_y = strip.y + (strip.h - btn_h) * 0.5;
    if show_modes {
        let modes = [
            (ImageDiffMode::SideBySide, t!("git-diff-image-side-by-side")),
            (ImageDiffMode::Swipe, t!("git-diff-image-swipe")),
            (ImageDiffMode::Overlay, t!("git-diff-image-overlay")),
        ];
        for (mode, label) in modes {
            let target = DiffTarget::ImageMode(mode);
            let w = frame.measure(Font::ui(app.fonts.ui_small), label) + 16.0;
            let rect = Rect::new(x, btn_y, w, btn_h);
            let active = media.image_mode == mode;
            let hovered = app.pointer.hover == Hover::Diff(target);
            draw_button(frame, p, rect, strip_clip, hovered, active);
            let ink = if active || hovered {
                p.text
            } else {
                p.text_muted
            };
            ui_text_small(frame, app, rect.x + 8.0, rect, label, ink, strip_clip);
            hits.push((rect.intersect(strip_clip), target));
            x = rect.right() + 4.0;
        }
        x += 12.0;
    }

    if media.image_mode == ImageDiffMode::Overlay {
        let label = t!("git-diff-image-opacity");
        x = ui_text_small(frame, app, x, strip, label, p.text_muted, strip_clip) + 8.0;
        let track_w = 136.0f32.min((strip.right() - x - 52.0).max(40.0));
        let track_hit = Rect::new(x, strip.y + 4.0, track_w, strip.h - 8.0);
        let cy = strip.y + strip.h * 0.5;
        let bar = Rect::new(x, cy - 2.0, track_w, 4.0);
        frame.rect_clipped(bar, 2.0, p.selected_inactive, strip_clip);
        let fill_w = (track_w * media.overlay_opacity.clamp(0.0, 1.0)).round();
        if fill_w > 0.0 {
            frame.rect_clipped(
                Rect::new(bar.x, bar.y, fill_w, 4.0),
                2.0,
                p.accent,
                strip_clip,
            );
        }
        let thumb_x = bar.x + fill_w;
        let thumb = Rect::new(thumb_x - 5.0, cy - 5.0, 10.0, 10.0);
        frame.rect_clipped(thumb, 5.0, p.accent, strip_clip);
        hits.push((
            track_hit.intersect(strip_clip),
            DiffTarget::ImageOverlaySlider,
        ));

        let pct = format!("{}%", (media.overlay_opacity * 100.0).round() as u32);
        ui_text_small(
            frame,
            app,
            bar.right() + 10.0,
            strip,
            &pct,
            p.text,
            strip_clip,
        );
    }
}

/// 在单个窗格中绘制图片的一侧（已解码图片或提取/下载/LFS/失败状态卡）。
#[allow(clippy::too_many_arguments)]
fn draw_single_image_side(
    app: &mut App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    media: &MediaDiff,
    side: usize,
    pane: Rect,
    clip: Rect,
    standalone: bool,
    use_viewport: bool,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    if clip.w <= 0.0 || clip.h <= 0.0 {
        return;
    }
    match &media.sides[side] {
        MediaSideState::Image(pic) => {
            let pic = Arc::clone(pic);
            let margin = if standalone {
                IMAGE_DIFF_MARGIN
            } else {
                COMBINED_IMAGE_MARGIN
            };
            let Some(metrics) = canvas_metrics(Some(&pic), None, pane, margin) else {
                return;
            };
            let static_vp = ImageDiffViewport::default();
            let (canvas, px_scale) = if use_viewport {
                app.diff.media.viewport.canvas_rect(metrics, pane, margin)
            } else {
                static_vp.canvas_rect(metrics, pane, margin)
            };
            let settled_scale = if use_viewport {
                app.diff.media.viewport.settled_pixel_scale(metrics)
            } else {
                static_vp.settled_pixel_scale(metrics)
            };
            let pic_rect = ImageDiffViewport::place_picture_in_canvas(&pic, canvas, px_scale);
            if pic.transparent {
                draw_checker(app, frame, pic_rect, clip);
            }
            blit_picture(app, frame, &pic, pic_rect, settled_scale, clip, None);
            draw_side_badge(
                app,
                frame,
                pane,
                clip,
                &view.side(side).title,
                media_side_meta(&media.sides[side]).as_deref(),
                !standalone,
            );
        }
        state => {
            draw_side_status_card(app, frame, view, side, state, pane, clip, hits);
        }
    }
}

/// 将 `pic` 渲染到 `rect`（逻辑像素），按稳态缩放 `settled_scale` 决定光栅化分辨率（避免缩放弹簧动画
/// 每帧在 UI 线程重复重采样/SVG 光栅化），支持可选叠图不透明度，复用 [`ImageDiffRenderCache`]。
fn blit_picture(
    app: &mut App,
    frame: &mut Frame<'_>,
    pic: &Arc<Picture>,
    rect: Rect,
    settled_scale: f32,
    clip: Rect,
    opacity: Option<f32>,
) {
    let clipped = rect.intersect(clip);
    if rect.w <= 0.0 || rect.h <= 0.0 || clipped.w <= 0.0 || clipped.h <= 0.0 {
        return;
    }
    let scale = frame.scale();
    let settled_w = (pic.width.max(1) as f32 * settled_scale).max(1.0);
    let settled_h = (pic.height.max(1) as f32 * settled_scale).max(1.0);
    let mut tw = (settled_w * scale).round().max(1.0);
    let mut th = (settled_h * scale).round().max(1.0);
    const MAX_EDGE: f32 = 2560.0;
    if tw > MAX_EDGE || th > MAX_EDGE {
        let k = MAX_EDGE / tw.max(th);
        tw = (tw * k).round().max(1.0);
        th = (th * k).round().max(1.0);
    }
    let target_w = tw as u32;
    let target_h = th as u32;
    let scaled = app.diff.media.cache.scaled_for(pic, target_w, target_h);
    let pixels = match opacity {
        Some(op) if op < 0.999 => app.diff.media.cache.overlay_for(&scaled, op),
        _ => scaled,
    };
    frame.pixels_scaled(rect, pixels.width, pixels.height, &pixels.rgba, clip);
}
