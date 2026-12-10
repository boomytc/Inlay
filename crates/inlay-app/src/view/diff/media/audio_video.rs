//! 音视频差异的绘制（独立双播放器与合并差异静态首帧/单活播放器）。

use std::sync::Arc;

use cpui_render::{Color, Font, Frame, Rect, Stroke};
use inlay_editor::diff_view::{DiffView, LEFT, MediaDiff, MediaSideState, RIGHT};
use inlay_editor::size_text;
use inlay_i18n::t;
use inlay_preview::image::Pixels;
use inlay_preview::media::{MediaInfo, MediaKind};

use super::{
    draw_centered_message, draw_divider, draw_side_badge, draw_side_status_card,
    draw_status_with_action, split_panes,
};
use crate::app::diff::media::av_side_meta;
use crate::app::preview::media::{MediaControl, format_duration, format_speed};
use crate::app::{App, DiffTarget, Hover};
use crate::icons;
use crate::theme::RADIUS_POPUP;
use crate::view::preview::media::fit_rect;
use crate::view::{center, draw_button, ellipsize, ui_text, ui_text_small};

/// 独立音视频差异底部控制栏的高度（逻辑像素）。
const AV_BAR_H: f32 = 44.0;
/// 合并差异内嵌单活音视频控制栏的高度（逻辑像素）。
const COMBINED_AV_BAR_H: f32 = 36.0;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_av_body(
    app: &mut App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    media: &MediaDiff,
    area: Rect,
    clip: Rect,
    combined_section: Option<u32>,
    hits: &mut Vec<(Rect, DiffTarget)>,
) -> bool {
    let mut active_visible = false;
    if let Some(side) = media.single_side() {
        active_visible |= draw_av_side(
            app,
            frame,
            view,
            media,
            side,
            area,
            area.intersect(clip),
            combined_section,
            hits,
        );
        return active_visible;
    }

    let (left_pane, right_pane) = split_panes(area);
    draw_divider(app, frame, left_pane.right(), area, clip);
    for (side, pane) in [(LEFT, left_pane), (RIGHT, right_pane)] {
        let pane_clip = pane.intersect(clip);
        active_visible |= draw_av_side(
            app,
            frame,
            view,
            media,
            side,
            pane,
            pane_clip,
            combined_section,
            hits,
        );
    }
    active_visible
}

#[allow(clippy::too_many_arguments)]
fn draw_av_side(
    app: &mut App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    media: &MediaDiff,
    side: usize,
    pane: Rect,
    clip: Rect,
    combined_section: Option<u32>,
    hits: &mut Vec<(Rect, DiffTarget)>,
) -> bool {
    if clip.w <= 0.0 || clip.h <= 0.0 {
        return false;
    }
    let MediaSideState::AudioVideo {
        size,
        kind,
        format,
        thumb,
        ..
    } = &media.sides[side]
    else {
        draw_side_status_card(app, frame, view, side, &media.sides[side], pane, clip, hits);
        return false;
    };

    let size = *size;
    let kind = *kind;
    let format = *format;
    let thumb = thumb.clone();
    let title = view.side(side).title.clone();

    if let Some(section_id) = combined_section {
        return draw_combined_av_side(
            app, frame, section_id, side, &title, kind, format, size, thumb, pane, clip, hits,
        );
    }

    // 独立差异标签：仅在前台窗格且绑定文档一致时使用双播放器会话，后台窗格展示静态首帧/音频卡片。
    let player_bound = !app.is_background_pane()
        && app
            .editor
            .active()
            .is_some_and(|d| app.diff.media.players.matches(d.id, view));
    if !player_bound {
        draw_static_av_side(
            app, frame, side, &title, kind, format, size, &thumb, pane, clip, false, hits,
        );
        return false;
    }

    let Some(snapshot) = app.diff.media.players.sides[side]
        .as_ref()
        .map(|p| ActiveAvSnapshot {
            loading: p.loading,
            transcoding: p.transcoding,
            failed: p.failed.clone(),
            offer_ffmpeg: p.offer_ffmpeg,
            info: p.session.info,
            live_frame: p.session.frame.clone(),
            playing: p.session.snapshot.playing,
            position_secs: p.session.display_position(),
            volume: p.volume,
            muted: p.muted,
            rate: p.session.rate,
            looping: p.session.looping,
        })
    else {
        draw_centered_message(app, frame, pane, clip, t!("git-diff-media-loading"));
        return false;
    };

    draw_active_av_player(
        app, frame, side, &title, kind, format, size, &thumb, snapshot, pane, clip, false, hits,
    );
    false
}

/// 绘制合并差异内嵌音视频的一侧：未激活时为静态首帧/音频卡片（点击激活单活播放），激活后显示实时画面与控制栏。
#[allow(clippy::too_many_arguments)]
fn draw_combined_av_side(
    app: &mut App,
    frame: &mut Frame<'_>,
    section_id: u32,
    side: usize,
    title: &str,
    kind: MediaKind,
    format: &'static str,
    size: u64,
    thumb: Option<(MediaInfo, Option<Arc<Pixels>>)>,
    pane: Rect,
    clip: Rect,
    hits: &mut Vec<(Rect, DiffTarget)>,
) -> bool {
    let active_state = app
        .diff
        .media
        .combined_player
        .as_ref()
        .filter(|cp| cp.section_id == section_id && cp.side == side)
        .map(|cp| ActiveAvSnapshot {
            loading: cp.loading,
            transcoding: cp.transcoding,
            failed: cp.failed.clone(),
            offer_ffmpeg: cp.offer_ffmpeg,
            info: cp.session.info,
            live_frame: cp.session.frame.clone(),
            playing: cp.session.snapshot.playing,
            position_secs: cp.session.display_position(),
            volume: app.media_volume(),
            muted: cp.muted,
            rate: cp.session.rate,
            looping: cp.session.looping,
        });

    if let Some(snapshot) = active_state {
        draw_active_av_player(
            app, frame, side, title, kind, format, size, &thumb, snapshot, pane, clip, true, hits,
        );
        return true;
    }

    draw_static_av_side(
        app, frame, side, title, kind, format, size, &thumb, pane, clip, true, hits,
    );
    false
}

struct ActiveAvSnapshot {
    loading: bool,
    transcoding: bool,
    failed: Option<String>,
    offer_ffmpeg: bool,
    info: Option<MediaInfo>,
    live_frame: Option<Arc<Pixels>>,
    playing: bool,
    position_secs: f64,
    volume: f32,
    muted: bool,
    rate: f32,
    looping: bool,
}

/// 静态音视频预览（合并差异未激活项与分屏后台窗格共用）：视频展示首帧与元数据徽标，音频展示卡片。
#[allow(clippy::too_many_arguments)]
fn draw_static_av_side(
    app: &mut App,
    frame: &mut Frame<'_>,
    side: usize,
    title: &str,
    kind: MediaKind,
    format: &'static str,
    size: u64,
    thumb: &Option<(MediaInfo, Option<Arc<Pixels>>)>,
    pane: Rect,
    clip: Rect,
    compact: bool,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let (info, frame_px) = match thumb {
        Some((info, frame)) => (Some(*info), frame.as_deref()),
        None => (None, None),
    };
    if info.is_some_and(|i| i.has_video) || kind == MediaKind::Video {
        draw_video_stage_pane(
            app, frame, side, pane, clip, info, frame_px, false, compact, hits,
        );
        let meta = av_side_meta(format, size, info);
        draw_side_badge(app, frame, pane, clip, title, Some(&meta), compact);
    } else {
        draw_audio_card_pane(
            app,
            frame,
            side,
            pane,
            clip,
            title,
            format,
            size,
            info.map_or(0.0, |i| i.duration_secs),
            false,
            compact,
            hits,
        );
    }
}

/// 独立音视频与合并差异激活播放器共用的舞台 + `FFmpeg` 回退 + 控制栏绘制。
#[allow(clippy::too_many_arguments)]
fn draw_active_av_player(
    app: &mut App,
    frame: &mut Frame<'_>,
    side: usize,
    title: &str,
    kind: MediaKind,
    format: &'static str,
    size: u64,
    thumb: &Option<(MediaInfo, Option<Arc<Pixels>>)>,
    st: ActiveAvSnapshot,
    pane: Rect,
    clip: Rect,
    compact: bool,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    // 正在按需安装内置 FFmpeg 且本侧等待 FFmpeg 回退：展示下载进度与取消按钮。
    if st.failed.is_some()
        && st.offer_ffmpeg
        && let Some(install) = &app.diff.media.ffmpeg_install
    {
        let msg = t!(
            "preview-media-installing-ffmpeg",
            done = size_text(install.downloaded)
        );
        draw_status_with_action(
            app,
            frame,
            pane,
            clip,
            &msg,
            app.palette.text_muted,
            &[(
                DiffTarget::MediaCancelInstallFfmpeg,
                t!("git-diff-media-cancel"),
                false,
            )],
            hits,
        );
        return;
    }

    if let Some(err) = st.failed {
        let msg = t!("editor-preview-failed", reason = err);
        let retry_target = DiffTarget::MediaRetryPlayer(side);
        if st.offer_ffmpeg {
            draw_status_with_action(
                app,
                frame,
                pane,
                clip,
                &msg,
                app.palette.error,
                &[
                    (
                        DiffTarget::MediaInstallFfmpeg,
                        t!("preview-media-install-ffmpeg"),
                        true,
                    ),
                    (retry_target, t!("editor-retry"), false),
                ],
                hits,
            );
        } else {
            draw_status_with_action(
                app,
                frame,
                pane,
                clip,
                &msg,
                app.palette.error,
                &[(retry_target, t!("editor-retry"), false)],
                hits,
            );
        }
        return;
    }

    let bar_h = if compact {
        COMBINED_AV_BAR_H.min(pane.h * 0.4)
    } else {
        AV_BAR_H.min(pane.h * 0.35)
    };
    let stage = Rect::new(pane.x, pane.y, pane.w, (pane.h - bar_h).max(0.0));
    let bar = Rect::new(pane.x, stage.bottom(), pane.w, bar_h);
    let eff_info = st.info.or_else(|| thumb.as_ref().map(|(i, _)| *i));
    let eff_frame = st
        .live_frame
        .or_else(|| thumb.as_ref().and_then(|(_, f)| f.clone()));

    if st.transcoding {
        let msg = t!("preview-media-transcoding", name = title);
        draw_status_with_action(
            app,
            frame,
            stage,
            clip,
            &msg,
            app.palette.text_muted,
            &[(
                DiffTarget::MediaCancelTranscode(side),
                t!("git-diff-media-cancel"),
                false,
            )],
            hits,
        );
    } else if st.loading {
        draw_centered_message(app, frame, stage, clip, t!("git-diff-media-loading"));
    } else if eff_info.is_some_and(|i| i.has_video) || kind == MediaKind::Video {
        draw_video_stage_pane(
            app,
            frame,
            side,
            stage,
            clip,
            eff_info,
            eff_frame.as_deref(),
            st.playing,
            compact,
            hits,
        );
        let meta = av_side_meta(format, size, eff_info);
        draw_side_badge(
            app,
            frame,
            stage,
            stage.intersect(clip),
            title,
            Some(&meta),
            compact,
        );
    } else {
        draw_audio_card_pane(
            app,
            frame,
            side,
            stage,
            clip,
            title,
            format,
            size,
            eff_info.map_or(0.0, |i| i.duration_secs),
            st.playing,
            compact,
            hits,
        );
    }

    draw_diff_control_bar(
        app,
        frame,
        side,
        bar,
        clip,
        DiffBarState {
            playing: st.playing,
            position_secs: st.position_secs,
            duration_secs: eff_info.map_or(0.0, |i| i.duration_secs),
            volume: st.volume,
            muted: st.muted,
            rate: st.rate,
            looping: st.looping,
            interactive: !st.loading && !st.transcoding,
            compact,
        },
        hits,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_video_stage_pane(
    app: &mut App,
    frame: &mut Frame<'_>,
    side: usize,
    stage: Rect,
    clip: Rect,
    info: Option<MediaInfo>,
    pixels: Option<&Pixels>,
    playing: bool,
    compact: bool,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let stage_clip = stage.intersect(clip);
    if stage_clip.w <= 4.0 || stage_clip.h <= 4.0 {
        return;
    }
    let pad = if compact { 8.0 } else { 12.0 };
    let avail = stage.inset(pad, pad);
    let (vw, vh) = info
        .filter(|i| i.width > 0 && i.height > 0)
        .map(|i| (i.width, i.height))
        .or_else(|| pixels.map(|p| (p.width, p.height)))
        .unwrap_or((16, 9));
    let video_rect = fit_rect(avail, vw, vh);
    let scale = frame.scale();
    app.set_diff_media_target_size(side, video_rect.w * scale, video_rect.h * scale);

    let p = &*app.palette;
    frame.rect_clipped(video_rect, 4.0, Color::hex(0x000000), stage_clip);
    if let Some(px) = pixels {
        frame.pixels_scaled(video_rect, px.width, px.height, &px.rgba, stage_clip);
    } else {
        icons::play_square(frame, center(video_rect), 28.0, p.text_dim, stage_clip);
    }

    let target = DiffTarget::MediaControl(side, MediaControl::StageToggle);
    hits.push((stage_clip, target));

    if !playing {
        let btn = (if compact { 38.0f32 } else { 46.0f32 })
            .min(video_rect.w * 0.45)
            .min(video_rect.h * 0.45);
        if btn >= 18.0 {
            let (cx, cy) = center(video_rect);
            let pill = Rect::new(cx - btn / 2.0, cy - btn / 2.0, btn, btn);
            let hovered = app.pointer.hover == Hover::Diff(target);
            frame.rect_clipped(
                pill,
                btn / 2.0,
                if hovered { p.accent } else { p.scrim_strong },
                stage_clip,
            );
            icons::media_play(
                frame,
                (cx + 1.5, cy),
                btn * 0.44,
                p.text_on_accent,
                stage_clip,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_audio_card_pane(
    app: &App,
    frame: &mut Frame<'_>,
    side: usize,
    stage: Rect,
    clip: Rect,
    title: &str,
    format: &'static str,
    size: u64,
    duration_secs: f64,
    playing: bool,
    compact: bool,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let stage_clip = stage.intersect(clip);
    if stage_clip.w <= 4.0 || stage_clip.h <= 4.0 {
        return;
    }
    let p = &*app.palette;
    let w = (stage.w - 32.0).clamp(150.0, 360.0).min(stage.w.max(1.0));
    let h = (stage.h - 20.0).clamp(84.0, if compact { 124.0 } else { 164.0 });
    let card = Rect::new(
        (stage.x + (stage.w - w) * 0.5).round(),
        (stage.y + (stage.h - h) * 0.5).round(),
        w.round(),
        h.round(),
    );
    let card_clip = card.intersect(stage_clip);
    if card_clip.w <= 0.0 || card_clip.h <= 0.0 {
        return;
    }
    frame.rect_clipped(card, RADIUS_POPUP, p.group_bg, stage_clip);
    let outline = Stroke::rounded_rect(card.inset(0.5, 0.5), RADIUS_POPUP);
    frame.stroke(outline.as_slice(), 1.0, p.border, stage_clip);

    let target = DiffTarget::MediaControl(side, MediaControl::TogglePlay);
    let hovered = app.pointer.hover == Hover::Diff(target);
    let cx = card.x + card.w * 0.5;
    let tight = card.h < 110.0;
    let badge_r = if tight { 14.0 } else { 20.0 };
    let icon_y = card.y + if tight { 22.0 } else { 40.0 };
    let badge = Rect::new(cx - badge_r, icon_y - badge_r, badge_r * 2.0, badge_r * 2.0);
    frame.rect_clipped(
        badge,
        badge_r,
        if hovered {
            p.accent
        } else {
            p.accent.alpha(p.accent.a * 0.16)
        },
        card_clip,
    );
    let icon_color = if hovered { p.text_on_accent } else { p.accent };
    let icon_sz = if tight { 12.0 } else { 16.0 };
    if compact && !playing {
        icons::media_play(frame, (cx + 1.0, icon_y), icon_sz, icon_color, card_clip);
    } else if playing {
        icons::pause(frame, (cx, icon_y), icon_sz, icon_color, card_clip);
    } else {
        icons::music_note(
            frame,
            (cx, icon_y),
            if tight { 14.0 } else { 18.0 },
            icon_color,
            card_clip,
        );
    }
    hits.push((card_clip, target));

    let max = (card.w - 24.0).max(20.0);
    let title_text = ellipsize(frame, title, app.fonts.ui, max);
    let tw = frame.measure(Font::ui(app.fonts.ui), &title_text);
    let title_row = Rect::new(
        card.x + 12.0,
        icon_y + badge_r + if tight { 4.0 } else { 6.0 },
        max,
        if tight { 18.0 } else { 20.0 },
    );
    ui_text(
        frame,
        app,
        (cx - tw * 0.5).round(),
        title_row,
        &title_text,
        p.text,
        card_clip,
    );

    let meta = if duration_secs > 0.0 {
        format!(
            "{format} · {} · {}",
            format_duration(duration_secs),
            size_text(size)
        )
    } else {
        format!("{format} · {}", size_text(size))
    };
    let meta = ellipsize(frame, &meta, app.fonts.ui_small, max);
    let mw = frame.measure(Font::ui(app.fonts.ui_small), &meta);
    let meta_row = Rect::new(
        card.x + 12.0,
        title_row.bottom() + if tight { 1.0 } else { 2.0 },
        max,
        if tight { 16.0 } else { 18.0 },
    );
    ui_text_small(
        frame,
        app,
        (cx - mw * 0.5).round(),
        meta_row,
        &meta,
        p.text_muted,
        card_clip,
    );
}

struct DiffBarState {
    playing: bool,
    position_secs: f64,
    duration_secs: f64,
    volume: f32,
    muted: bool,
    rate: f32,
    looping: bool,
    interactive: bool,
    compact: bool,
}

/// 绘制单侧音视频控制栏，所有交互目标注册为 `DiffTarget::MediaControl(side, control)`。
fn draw_diff_control_bar(
    app: &App,
    frame: &mut Frame<'_>,
    side: usize,
    bar: Rect,
    clip: Rect,
    st: DiffBarState,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let bar_clip = bar.intersect(clip);
    if bar_clip.w <= 20.0 || bar_clip.h <= 12.0 {
        return;
    }
    let p = &*app.palette;
    frame.rect_clipped(bar, 0.0, p.group_bg, bar_clip);
    frame.rect_clipped(Rect::new(bar.x, bar.y, bar.w, 1.0), 0.0, p.border, bar_clip);

    let pad_x = if st.compact { 8.0 } else { 10.0 };
    let gap = 6.0;
    let cy = bar.y + bar.h * 0.5;
    let btn_sz = 24.0f32.min(bar.h - 6.0);
    let btn_y = (cy - btn_sz * 0.5).round();

    let mut left = bar.x + pad_x;
    let mut right = bar.right() - pad_x;

    // 左端：播放/暂停
    let play_rect = Rect::new(left, btn_y, btn_sz, btn_sz);
    let play_target = DiffTarget::MediaControl(side, MediaControl::TogglePlay);
    let play_hover = st.interactive && app.pointer.hover == Hover::Diff(play_target);
    draw_button(frame, p, play_rect, bar_clip, play_hover, false);
    let ink = if play_hover { p.text } else { p.text_muted };
    if st.playing {
        icons::pause(frame, center(play_rect), 11.0, ink, bar_clip);
    } else {
        icons::media_play(
            frame,
            (play_rect.x + btn_sz * 0.5 + 1.0, cy),
            11.0,
            ink,
            bar_clip,
        );
    }
    if st.interactive {
        hits.push((play_rect.intersect(bar_clip), play_target));
    }
    left = play_rect.right() + gap;

    // 右端（从右往左）：循环（宽栏）、倍速（非紧凑）、音量条（宽栏）、静音
    if !st.compact && bar.w >= 320.0 {
        let loop_rect = Rect::new(right - btn_sz, btn_y, btn_sz, btn_sz);
        let target = DiffTarget::MediaControl(side, MediaControl::Loop);
        let hover = st.interactive && app.pointer.hover == Hover::Diff(target);
        draw_button(frame, p, loop_rect, bar_clip, hover, st.looping);
        let ink = if st.looping {
            p.accent
        } else if hover {
            p.text
        } else {
            p.text_muted
        };
        icons::repeat(frame, center(loop_rect), 12.0, ink, bar_clip);
        if st.interactive {
            hits.push((loop_rect.intersect(bar_clip), target));
        }
        right = loop_rect.x - 4.0;
    }

    if !st.compact && bar.w >= 260.0 {
        let spd_text = format_speed(st.rate);
        let spd_w = (frame.measure(Font::ui(app.fonts.ui_small), &spd_text) + 12.0).max(32.0);
        let spd_rect = Rect::new(right - spd_w, btn_y, spd_w, btn_sz);
        let target = DiffTarget::MediaControl(side, MediaControl::Speed);
        let hover = st.interactive && app.pointer.hover == Hover::Diff(target);
        draw_button(
            frame,
            p,
            spd_rect,
            bar_clip,
            hover,
            (st.rate - 1.0).abs() > 0.01,
        );
        let ink = if (st.rate - 1.0).abs() > 0.01 {
            p.accent
        } else if hover {
            p.text
        } else {
            p.text_muted
        };
        ui_text_small(
            frame,
            app,
            spd_rect.x + 6.0,
            spd_rect,
            &spd_text,
            ink,
            bar_clip,
        );
        if st.interactive {
            hits.push((spd_rect.intersect(bar_clip), target));
        }
        right = spd_rect.x - 4.0;
    }

    if !st.compact && bar.w >= 370.0 {
        let vol_w = 54.0;
        let vol_hit = Rect::new(right - vol_w, btn_y, vol_w, btn_sz);
        let track = Rect::new(vol_hit.x, cy - 2.0, vol_w, 4.0);
        frame.rect_clipped(track, 2.0, p.selected_inactive, bar_clip);
        let frac = if st.muted {
            0.0
        } else {
            st.volume.clamp(0.0, 1.0)
        };
        let fill_w = (vol_w * frac).round();
        if fill_w > 0.0 {
            frame.rect_clipped(
                Rect::new(track.x, track.y, fill_w, 4.0),
                2.0,
                p.accent,
                bar_clip,
            );
        }
        if st.interactive {
            hits.push((
                vol_hit.intersect(bar_clip),
                DiffTarget::MediaControl(side, MediaControl::VolumeTrack),
            ));
        }
        right = vol_hit.x - 4.0;
    }

    // 静音按钮（窄栏宽度不足以容下播放+静音时跳过，避免两按钮重叠）
    if right - btn_sz >= left {
        let mute_rect = Rect::new(right - btn_sz, btn_y, btn_sz, btn_sz);
        let mute_target = DiffTarget::MediaControl(side, MediaControl::Mute);
        let mute_hover = st.interactive && app.pointer.hover == Hover::Diff(mute_target);
        draw_button(frame, p, mute_rect, bar_clip, mute_hover, st.muted);
        let mute_ink = if st.muted {
            p.text_dim
        } else if mute_hover {
            p.text
        } else {
            p.text_muted
        };
        if st.muted || st.volume <= 0.01 {
            icons::volume_off(frame, center(mute_rect), 12.0, mute_ink, bar_clip);
        } else {
            icons::volume(
                frame,
                center(mute_rect),
                12.0,
                st.volume > 0.5,
                mute_ink,
                bar_clip,
            );
        }
        if st.interactive {
            hits.push((mute_rect.intersect(bar_clip), mute_target));
        }
        right = mute_rect.x - gap;
    }

    // 时间文本
    let time_str = format!(
        "{} / {}",
        format_duration(st.position_secs),
        format_duration(st.duration_secs)
    );
    let time_w = frame.measure(Font::mono(app.fonts.ui_small), &time_str);
    if right - left > time_w + 48.0 {
        let time_x = right - time_w;
        let baseline = crate::view::ui_baseline(app, bar, app.fonts.ui_small);
        frame.text(
            Font::mono(app.fonts.ui_small),
            (time_x, baseline),
            &time_str,
            p.text_muted,
            bar_clip,
        );
        right = time_x - gap;
    }

    // 中间：进度条轨道
    let track_w = (right - left).max(0.0);
    if track_w >= 24.0 {
        let hit_rect = Rect::new(left, btn_y, track_w, btn_sz);
        let track = Rect::new(left, cy - 2.0, track_w, 4.0);
        frame.rect_clipped(track, 2.0, p.selected_inactive, bar_clip);
        let frac = if st.duration_secs > 0.0 {
            (st.position_secs / st.duration_secs).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let fill_w = (track_w * frac).round();
        if fill_w > 0.0 {
            frame.rect_clipped(
                Rect::new(track.x, track.y, fill_w, 4.0),
                2.0,
                p.accent,
                bar_clip,
            );
        }
        let thumb = Rect::new(track.x + fill_w - 4.5, cy - 4.5, 9.0, 9.0);
        frame.rect_clipped(thumb, 4.5, p.accent, bar_clip);
        if st.interactive {
            hits.push((
                hit_rect.intersect(bar_clip),
                DiffTarget::MediaControl(side, MediaControl::SeekTrack),
            ));
        }
    }
}
