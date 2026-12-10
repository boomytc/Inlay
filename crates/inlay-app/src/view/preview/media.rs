//! 音视频预览与共用播放控制栏绘制。

use std::path::PathBuf;
use std::sync::Arc;

use cpui_render::{Color, Font, Frame, Rect, Stroke};
use inlay_editor::{DocumentId, size_text};
use inlay_i18n::t;
use inlay_preview::image::Pixels;
use inlay_preview::media::{MediaInfo, MediaKind};

use crate::app::preview::media::{
    MarkdownMediaHit, MediaControl, MediaControlHit, MediaPhase, MediaThumbSlot, VolumeState,
    downloading_label, format_duration, format_speed,
};
use crate::app::{App, Hover, PlaceholderAction};
use crate::icons;
use crate::theme::{RADIUS_POPUP, RADIUS_ROW};
use crate::view::editor::draw_waiting;
use crate::view::{draw_loop_button, ellipsize, ui_text, ui_text_small};

/// 独立标签页底部控制栏高度（逻辑像素）。
const CONTROL_BAR_H: f32 = 52.0;

/// 传递给 [`draw_control_bar`] 的播放器实时状态。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ControlBarState {
    pub(crate) playing: bool,
    pub(crate) position_secs: f64,
    pub(crate) duration_secs: f64,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    pub(crate) rate: f32,
    pub(crate) looping: bool,
    pub(crate) interactive: bool,
}

/// 在 `area`（窗口坐标）内绘制当前独立音视频标签页。
pub(in crate::view) fn draw(app: &mut App, frame: &mut Frame<'_>, area: Rect) {
    if area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    let palette = std::sync::Arc::clone(&app.palette);
    let p = &*palette;
    frame.surface(area, p.editor_bg);

    let name = app
        .editor
        .active()
        .map(|d| d.name().into_owned())
        .unwrap_or_default();
    let path = app.preview.media.path.clone();

    if app.panes.drawing_background {
        let active_path = app.editor.active().and_then(|d| d.path.clone());
        let active_size = app.editor.active().and_then(|d| match d.unsupported {
            Some(inlay_editor::Unsupported::Media(bytes)) if bytes > 0 => Some(bytes),
            _ => None,
        });
        draw_background_placeholder(app, frame, area, &name, active_path.as_deref(), active_size);
        return;
    }

    app.preview.media.area = area;

    match app.preview.media.phase.clone() {
        MediaPhase::Idle => {}
        MediaPhase::Loading => {
            draw_waiting(app, frame, area, &t!("editor-reading", name = name));
        }
        MediaPhase::RemotePrompt { size } => {
            draw_remote_prompt(app, frame, area, &name, path.as_deref(), size);
        }
        MediaPhase::Downloading {
            downloaded, total, ..
        } => {
            draw_downloading(app, frame, area, &name, downloaded, total);
        }
        MediaPhase::Transcoding { .. } => {
            draw_status_with_cancel(
                app,
                frame,
                area,
                &t!("preview-media-transcoding", name = name),
            );
        }
        MediaPhase::InstallingFfmpeg { downloaded, .. } => {
            let msg = t!(
                "preview-media-installing-ffmpeg",
                done = size_text(downloaded)
            );
            draw_status_with_cancel(app, frame, area, &msg);
        }
        MediaPhase::Failed {
            reason,
            offer_ffmpeg,
        } => {
            use PlaceholderAction::*;
            let message = t!("editor-preview-failed", reason = reason);
            if offer_ffmpeg {
                let actions = [
                    (InstallFfmpeg, t!("preview-media-install-ffmpeg")),
                    (Retry, t!("editor-retry")),
                    (OpenWithDefaultApp, t!("common-open-with-default-app")),
                    (Reveal, crate::system::reveal_label()),
                ];
                crate::view::editor::draw_placeholder(app, frame, message, &actions);
            } else {
                let actions = [
                    (Retry, t!("editor-retry")),
                    (OpenWithDefaultApp, t!("common-open-with-default-app")),
                    (Reveal, crate::system::reveal_label()),
                ];
                crate::view::editor::draw_placeholder(app, frame, message, &actions);
            }
        }
        MediaPhase::Ready => {
            let Some(info) = app.preview.media.session.info else {
                return;
            };
            let bar_h = CONTROL_BAR_H.min(area.h);
            let stage = Rect::new(area.x, area.y, area.w, (area.h - bar_h).max(0.0));
            let bar = Rect::new(area.x, stage.bottom(), area.w, bar_h);

            if info.has_video && stage.h > 8.0 && stage.w > 8.0 {
                draw_video_stage(app, frame, stage, &info);
            } else if stage.h > 8.0 && stage.w > 8.0 {
                draw_audio_stage(app, frame, stage, &name, path.as_deref(), &info);
            }

            let state = ControlBarState {
                playing: app.preview.media.session.snapshot.playing,
                position_secs: app.preview.media.session.display_position(),
                duration_secs: info.duration_secs,
                volume: app.media_volume(),
                muted: app.media_muted(),
                rate: app.preview.media.session.rate,
                looping: app.preview.media.session.looping,
                interactive: true,
            };
            draw_control_bar(app, frame, bar, area, state, false);
        }
    }
}

fn draw_video_stage(app: &mut App, frame: &mut Frame<'_>, stage: Rect, info: &MediaInfo) {
    let pad = if stage.w > 80.0 && stage.h > 80.0 {
        12.0
    } else {
        2.0
    };
    let avail = stage.inset(pad, pad);
    let video_rect = fit_rect(avail, info.width, info.height);
    let scale = frame.scale();
    app.set_media_target_size(false, video_rect.w * scale, video_rect.h * scale);

    let toggle_hit = MediaControlHit {
        embedded: false,
        control: MediaControl::StageToggle,
    };
    push_control_hit(app, stage, stage, toggle_hit);

    let p = &*app.palette;
    frame.rect_clipped(video_rect, 2.0, Color::hex(0x000000), stage);
    if let Some(px) = &app.preview.media.session.frame {
        frame.pixels_scaled(video_rect, px.width, px.height, &px.rgba, stage);
    }

    let hovered = stage.contains(app.mouse().0, app.mouse().1);
    if !app.preview.media.session.snapshot.playing
        && (hovered || app.preview.media.session.frame.is_none())
    {
        let btn = 48.0f32.min(video_rect.w * 0.5).min(video_rect.h * 0.5);
        if btn >= 20.0 {
            let cx = video_rect.x + video_rect.w / 2.0;
            let cy = video_rect.y + video_rect.h / 2.0;
            let pill = Rect::new(cx - btn / 2.0, cy - btn / 2.0, btn, btn);
            frame.rect_clipped(pill, btn / 2.0, p.scrim_strong, stage);
            icons::media_play(frame, (cx + 1.5, cy), btn * 0.44, p.text_on_accent, stage);
        }
    }
}

fn draw_audio_stage(
    app: &mut App,
    frame: &mut Frame<'_>,
    stage: Rect,
    name: &str,
    path: Option<&std::path::Path>,
    info: &MediaInfo,
) {
    let p = &*app.palette;
    let w = (stage.w - 48.0).clamp(160.0, 380.0);
    let h = (stage.h - 24.0).clamp(100.0, 176.0);
    let card = Rect::new(
        (stage.x + (stage.w - w) / 2.0).round(),
        (stage.y + (stage.h - h) / 2.0).round(),
        w.round(),
        h.round(),
    );
    frame.rect_clipped(card, RADIUS_POPUP, p.group_bg, stage);
    let outline = Stroke::rounded_rect(card.inset(0.5, 0.5), RADIUS_POPUP);
    frame.stroke(outline.as_slice(), 1.0, p.border, stage);

    let cx = card.x + card.w / 2.0;
    let icon_y = card.y + 44.0;
    let badge = Rect::new(cx - 22.0, icon_y - 22.0, 44.0, 44.0);
    frame.rect_clipped(badge, 22.0, p.accent.alpha(p.accent.a * 0.16), stage);
    icons::music_note(frame, (cx, icon_y), 20.0, p.accent, stage);

    let title_max = (card.w - 32.0).max(20.0);
    let title = ellipsize(frame, name, app.fonts.ui, title_max);
    let title_w = frame.measure(Font::ui(app.fonts.ui), &title);
    let title_row = Rect::new(card.x + 16.0, icon_y + 34.0, title_max, 22.0);
    ui_text(
        frame,
        app,
        (cx - title_w / 2.0).round(),
        title_row,
        &title,
        p.text,
        stage,
    );

    let fmt = path
        .and_then(inlay_preview::media::format_label)
        .unwrap_or("AUDIO");
    let dur = format_duration(info.duration_secs);
    let size_part = app
        .editor
        .active()
        .and_then(|d| match d.unsupported {
            Some(inlay_editor::Unsupported::Media(bytes)) if bytes > 0 => {
                Some(format!(" · {}", size_text(bytes)))
            }
            _ => None,
        })
        .unwrap_or_default();
    let meta = format!("{fmt} · {dur}{size_part}");
    let meta = ellipsize(frame, &meta, app.fonts.ui_small, title_max);
    let meta_w = frame.measure(Font::ui(app.fonts.ui_small), &meta);
    let meta_row = Rect::new(card.x + 16.0, title_row.bottom() + 4.0, title_max, 18.0);
    ui_text_small(
        frame,
        app,
        (cx - meta_w / 2.0).round(),
        meta_row,
        &meta,
        p.text_muted,
        stage,
    );
}

fn draw_remote_prompt(
    app: &mut App,
    frame: &mut Frame<'_>,
    area: Rect,
    name: &str,
    path: Option<&std::path::Path>,
    size: u64,
) {
    let p = &*app.palette;
    let kind = path
        .and_then(inlay_preview::media::kind_of)
        .unwrap_or(MediaKind::Video);
    let cx = area.x + area.w / 2.0;
    let total_h = 148.0;
    let mut y = (area.y + (area.h - total_h) / 2.0).round();

    if area.h >= 200.0 {
        let icon_center = (cx, y + 18.0);
        match kind {
            MediaKind::Video => icons::play_square(frame, icon_center, 30.0, p.text_dim, area),
            MediaKind::Audio => icons::music_note(frame, icon_center, 30.0, p.text_dim, area),
        }
        y += 50.0;
    }

    let max = (area.w - 48.0).max(20.0);
    let title_text = format!(
        "{name} · {}",
        t!("preview-media-remote-title", size = size_text(size))
    );
    let title = ellipsize(frame, &title_text, app.fonts.ui, max);
    let tw = frame.measure(Font::ui(app.fonts.ui), &title);
    let title_row = Rect::new(area.x + 24.0, y, max, 20.0);
    ui_text(
        frame,
        app,
        (cx - tw / 2.0).round(),
        title_row,
        &title,
        p.text,
        area,
    );
    y = title_row.bottom() + 6.0;

    let detail = ellipsize(
        frame,
        t!("preview-media-remote-detail"),
        app.fonts.ui_small,
        max,
    );
    let dw = frame.measure(Font::ui(app.fonts.ui_small), &detail);
    let detail_row = Rect::new(area.x + 24.0, y, max, 18.0);
    ui_text_small(
        frame,
        app,
        (cx - dw / 2.0).round(),
        detail_row,
        &detail,
        p.text_muted,
        area,
    );
    y = detail_row.bottom() + 18.0;

    let label = t!("preview-media-download");
    let bw = (frame.measure(Font::ui(app.fonts.ui_small), label) + 28.0).round();
    let btn = Rect::new((cx - bw / 2.0).round(), y, bw, 28.0);
    let hit = MediaControlHit {
        embedded: false,
        control: MediaControl::Download,
    };
    frame.rect_clipped(btn, RADIUS_ROW, p.accent_fill, area);
    if app.pointer.hover == Hover::MediaControl(hit) {
        frame.rect_clipped(btn, RADIUS_ROW, p.hover, area);
    }
    ui_text_small(frame, app, btn.x + 14.0, btn, label, p.text_on_accent, area);
    push_control_hit(app, btn, area, hit);
}

fn draw_background_placeholder(
    app: &App,
    frame: &mut Frame<'_>,
    area: Rect,
    name: &str,
    path: Option<&std::path::Path>,
    size: Option<u64>,
) {
    let p = &*app.palette;
    let kind = path
        .and_then(inlay_preview::media::kind_of)
        .unwrap_or(MediaKind::Video);
    let cx = area.x + area.w / 2.0;
    let mut y = (area.y + (area.h - 92.0) / 2.0).round();
    if area.h >= 140.0 {
        let icon_center = (cx, y + 18.0);
        match kind {
            MediaKind::Video => icons::play_square(frame, icon_center, 28.0, p.text_dim, area),
            MediaKind::Audio => icons::music_note(frame, icon_center, 28.0, p.text_dim, area),
        }
        y += 46.0;
    }
    let max = (area.w - 48.0).max(20.0);
    let title = ellipsize(frame, name, app.fonts.ui, max);
    let tw = frame.measure(Font::ui(app.fonts.ui), &title);
    let row = Rect::new(area.x + 24.0, y, max, 20.0);
    ui_text(
        frame,
        app,
        (cx - tw / 2.0).round(),
        row,
        &title,
        p.text_muted,
        area,
    );

    let fmt = path
        .and_then(inlay_preview::media::format_label)
        .unwrap_or("MEDIA");
    let detail_text = match size {
        Some(bytes) => format!("{fmt} · {}", size_text(bytes)),
        None => fmt.to_owned(),
    };
    let detail = ellipsize(frame, &detail_text, app.fonts.ui_small, max);
    let dw = frame.measure(Font::ui(app.fonts.ui_small), &detail);
    let detail_row = Rect::new(area.x + 24.0, row.bottom() + 4.0, max, 18.0);
    ui_text_small(
        frame,
        app,
        (cx - dw / 2.0).round(),
        detail_row,
        &detail,
        p.text_dim,
        area,
    );
}

fn draw_downloading(
    app: &mut App,
    frame: &mut Frame<'_>,
    area: Rect,
    name: &str,
    downloaded: u64,
    total: u64,
) {
    let p = &*app.palette;
    let cx = area.x + area.w / 2.0;
    let mut y = (area.y + (area.h - 96.0) / 2.0).round();
    let max = (area.w - 48.0).max(20.0);
    let msg = downloading_label(name, downloaded, total);
    let msg = ellipsize(frame, &msg, app.fonts.ui, max);
    let mw = frame.measure(Font::ui(app.fonts.ui), &msg);
    let row = Rect::new(area.x + 24.0, y, max, 20.0);
    ui_text(
        frame,
        app,
        (cx - mw / 2.0).round(),
        row,
        &msg,
        p.text_muted,
        area,
    );
    y = row.bottom() + 14.0;

    let bar_w = 220.0f32.min(max);
    let track = Rect::new((cx - bar_w / 2.0).round(), y, bar_w.round(), 4.0);
    frame.rect_clipped(track, 2.0, p.accent.alpha(p.accent.a * 0.3), area);
    let frac = if total > 0 {
        (downloaded as f32 / total as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fill = Rect::new(track.x, track.y, (track.w * frac).round(), 4.0);
    if fill.w > 0.0 {
        frame.rect_clipped(fill, 2.0, p.accent, area);
    }
    y = track.bottom() + 16.0;

    let cancel_label = t!("preview-media-cancel");
    let bw = (frame.measure(Font::ui(app.fonts.ui_small), cancel_label) + 24.0).round();
    let btn = Rect::new((cx - bw / 2.0).round(), y, bw, 28.0);
    let hit = MediaControlHit {
        embedded: false,
        control: MediaControl::CancelDownload,
    };
    frame.rect_clipped(btn, RADIUS_ROW, p.selected_inactive, area);
    if app.pointer.hover == Hover::MediaControl(hit) {
        frame.rect_clipped(btn, RADIUS_ROW, p.hover, area);
    }
    ui_text_small(frame, app, btn.x + 12.0, btn, cancel_label, p.text, area);
    push_control_hit(app, btn, area, hit);
}

fn draw_status_with_cancel(app: &mut App, frame: &mut Frame<'_>, area: Rect, msg: &str) {
    let p = &*app.palette;
    let cx = area.x + area.w / 2.0;
    let y = (area.y + (area.h - 72.0) / 2.0).round();
    let max = (area.w - 48.0).max(20.0);
    let text = ellipsize(frame, msg, app.fonts.ui, max);
    let mw = frame.measure(Font::ui(app.fonts.ui), &text);
    let row = Rect::new(area.x + 24.0, y, max, 20.0);
    ui_text(
        frame,
        app,
        (cx - mw / 2.0).round(),
        row,
        &text,
        p.text_muted,
        area,
    );

    let cancel_label = t!("preview-media-cancel");
    let bw = (frame.measure(Font::ui(app.fonts.ui_small), cancel_label) + 24.0).round();
    let btn = Rect::new((cx - bw / 2.0).round(), row.bottom() + 16.0, bw, 28.0);
    let hit = MediaControlHit {
        embedded: false,
        control: MediaControl::CancelDownload,
    };
    frame.rect_clipped(btn, RADIUS_ROW, p.selected_inactive, area);
    if app.pointer.hover == Hover::MediaControl(hit) {
        frame.rect_clipped(btn, RADIUS_ROW, p.hover, area);
    }
    ui_text_small(frame, app, btn.x + 12.0, btn, cancel_label, p.text, area);
    push_control_hit(app, btn, area, hit);
}

/// 在 `bar` 中绘制共用播放控制栏（独立标签页与 Markdown 内嵌播放器共用）。
pub(in crate::view) fn draw_control_bar(
    app: &mut App,
    frame: &mut Frame<'_>,
    bar: Rect,
    clip: Rect,
    state: ControlBarState,
    embedded: bool,
) {
    if bar.w <= 20.0 || bar.h <= 12.0 {
        return;
    }
    let (border, bg_group, text_muted) = {
        let p = &*app.palette;
        (p.border, p.group_bg, p.text_muted)
    };
    frame.rect_clipped(bar, 0.0, bg_group, clip);
    frame.rect_clipped(Rect::new(bar.x, bar.y, bar.w, 1.0), 0.0, border, clip);

    let pad_x = if embedded { 8.0 } else { 14.0 };
    let gap = 8.0;
    let cy = bar.y + bar.h / 2.0;
    let btn_size = 26.0f32.min(bar.h - 8.0);
    let btn_y = (cy - btn_size / 2.0).round();

    let mut left = bar.x + pad_x;
    let mut right = bar.right() - pad_x;

    // 1. 左侧：播放 / 暂停按钮
    let play_rect = Rect::new(left, btn_y, btn_size, btn_size);
    let play_hit = MediaControlHit {
        embedded,
        control: MediaControl::TogglePlay,
    };
    draw_icon_button(
        app,
        frame,
        play_rect,
        clip,
        play_hit,
        state.interactive,
        |frame, color| {
            if state.playing {
                icons::pause(frame, (play_rect.x + btn_size / 2.0, cy), 12.0, color, clip);
            } else {
                icons::media_play(
                    frame,
                    (play_rect.x + btn_size / 2.0 + 1.0, cy),
                    12.0,
                    color,
                    clip,
                );
            }
        },
    );
    left = play_rect.right() + gap;

    // 2. 左侧：当前时间 / 总时长
    let time_text = format!(
        "{} / {}",
        format_duration(state.position_secs),
        format_duration(state.duration_secs)
    );
    let time_w = frame.measure(Font::ui(app.fonts.ui_small), &time_text);
    let controls_room = 2.0 * (btn_size + gap) + 16.0;
    if right - left > time_w + gap + 2.0 + controls_room {
        let time_rect = Rect::new(left, btn_y, time_w, btn_size);
        ui_text_small(
            frame,
            app,
            time_rect.x,
            time_rect,
            &time_text,
            text_muted,
            clip,
        );
        left = time_rect.right() + gap + 2.0;
    }

    // 3. 右侧先保留循环，倍速和音量条仅在还有空间时显示。
    if right - left >= btn_size {
        let loop_rect = Rect::new(right - btn_size, btn_y, btn_size, btn_size);
        let loop_hit = MediaControlHit {
            embedded,
            control: MediaControl::Loop,
        };
        draw_loop_button(
            frame,
            &app.palette,
            loop_rect,
            clip,
            state.looping,
            state.interactive && app.pointer.hover == Hover::MediaControl(loop_hit),
        );
        if state.interactive {
            push_control_hit(app, loop_rect, clip, loop_hit);
        }
        right = loop_rect.x - gap;
    }

    if right - left >= 165.0 {
        let speed_text = format_speed(state.rate);
        let speed_w = (frame.measure(Font::ui(app.fonts.ui_small), &speed_text) + 12.0).max(36.0);
        let speed_rect = Rect::new(right - speed_w, btn_y, speed_w, btn_size);
        let speed_hit = MediaControlHit {
            embedded,
            control: MediaControl::Speed,
        };
        if state.interactive && app.pointer.hover == Hover::MediaControl(speed_hit) {
            let hover_color = app.palette.hover;
            frame.rect_clipped(speed_rect, RADIUS_ROW, hover_color, clip);
        }
        let tw = frame.measure(Font::ui(app.fonts.ui_small), &speed_text);
        ui_text_small(
            frame,
            app,
            speed_rect.x + (speed_w - tw) / 2.0,
            speed_rect,
            &speed_text,
            text_muted,
            clip,
        );
        if state.interactive {
            push_control_hit(app, speed_rect, clip, speed_hit);
        }
        right = speed_rect.x - gap;
    }

    if right - left >= 115.0 {
        let vol_w = 56.0;
        let vol_rect = Rect::new(right - vol_w, btn_y, vol_w, btn_size);
        let vol_hit = MediaControlHit {
            embedded,
            control: MediaControl::VolumeTrack,
        };
        let eff_vol = if state.muted { 0.0 } else { state.volume };
        let vol_hovered = state.interactive
            && (app.pointer.hover == Hover::MediaControl(vol_hit)
                || app.is_dragging_media_volume(embedded));
        draw_slider(frame, app, vol_rect, clip, eff_vol, vol_hovered);
        if state.interactive {
            push_control_hit(app, vol_rect, clip, vol_hit);
        }
        right = vol_rect.x - 4.0;
    }

    if right - left >= btn_size {
        let mute_rect = Rect::new(right - btn_size, btn_y, btn_size, btn_size);
        let volume = VolumeState::new(state.volume, state.muted);
        let mute_hit = MediaControlHit {
            embedded,
            control: MediaControl::Mute(volume),
        };
        let hovered = state.interactive && app.pointer.hover == Hover::MediaControl(mute_hit);
        draw_volume_button(frame, &app.palette, mute_rect, clip, 13.0, volume, hovered);
        if state.interactive {
            push_control_hit(app, mute_rect, clip, mute_hit);
        }
        right = mute_rect.x - gap;
    }

    // 4. 中间弹性进度条轨道
    let track_w = right - left;
    if track_w >= 16.0 {
        let seek_rect = Rect::new(left, btn_y, track_w, btn_size);
        let seek_hit = MediaControlHit {
            embedded,
            control: MediaControl::SeekTrack,
        };
        let frac = if state.duration_secs > 0.0 {
            (state.position_secs / state.duration_secs).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let seek_hovered = state.interactive
            && (app.pointer.hover == Hover::MediaControl(seek_hit)
                || app.is_dragging_media_seek(embedded));
        draw_slider(frame, app, seek_rect, clip, frac, seek_hovered);
        if state.interactive {
            push_control_hit(app, seek_rect, clip, seek_hit);
        }
    }
}

fn push_control_hit(app: &mut App, rect: Rect, clip: Rect, hit: MediaControlHit) {
    let clamped = rect.intersect(clip);
    if clamped.w > 0.0 && clamped.h > 0.0 {
        app.hits.media_controls.push((clamped, hit));
    }
}

/// 独立、内嵌与差异播放器沿用同一套静音按钮外观。
pub(in crate::view) fn draw_volume_button(
    frame: &mut Frame<'_>,
    p: &crate::theme::Palette,
    rect: Rect,
    clip: Rect,
    size: f32,
    volume: VolumeState,
    hovered: bool,
) {
    let muted = volume == VolumeState::Muted;
    super::super::draw_button(frame, p, rect, clip, hovered, muted);
    let color = if muted {
        p.accent
    } else if hovered {
        p.text
    } else {
        p.text_muted
    };
    icons::volume(frame, super::super::center(rect), size, volume, color, clip);
}

fn draw_icon_button(
    app: &mut App,
    frame: &mut Frame<'_>,
    rect: Rect,
    clip: Rect,
    hit: MediaControlHit,
    interactive: bool,
    draw_icon: impl FnOnce(&mut Frame<'_>, Color),
) {
    let p = &*app.palette;
    let hovered = interactive && app.pointer.hover == Hover::MediaControl(hit);
    if hovered {
        frame.rect_clipped(rect, RADIUS_ROW, p.hover, clip);
    }
    let color = if hovered { p.text } else { p.text_muted };
    draw_icon(frame, color);
    if interactive {
        push_control_hit(app, rect, clip, hit);
    }
}

fn draw_slider(
    frame: &mut Frame<'_>,
    app: &App,
    hit_rect: Rect,
    clip: Rect,
    fraction: f32,
    active: bool,
) {
    let p = &*app.palette;
    let track_h = if active { 5.0 } else { 4.0 };
    let cy = hit_rect.y + hit_rect.h / 2.0;
    let track = Rect::new(
        hit_rect.x,
        (cy - track_h / 2.0).round(),
        hit_rect.w,
        track_h,
    );
    let radius = track_h / 2.0;
    frame.rect_clipped(track, radius, p.border, clip);
    let filled_w = (track.w * fraction.clamp(0.0, 1.0)).round();
    if filled_w > 0.0 {
        let filled = Rect::new(track.x, track.y, filled_w, track_h);
        frame.rect_clipped(filled, radius, p.accent, clip);
    }
    if active {
        let knob = 10.0;
        let kx = (track.x + filled_w - knob / 2.0).clamp(track.x, track.right() - knob);
        let knob_rect = Rect::new(kx, (cy - knob / 2.0).round(), knob, knob);
        frame.rect_clipped(knob_rect, knob / 2.0, p.accent, clip);
    }
}

/// 待绘制的一个 Markdown 内嵌媒体块。
pub(in crate::view) struct MarkdownMediaDraw {
    pub(in crate::view) rect: Rect,
    pub(in crate::view) path: Option<PathBuf>,
    pub(in crate::view) url: Arc<str>,
    pub(in crate::view) kind: MediaKind,
    pub(in crate::view) poster: Option<Arc<Pixels>>,
    pub(in crate::view) looping: bool,
    pub(in crate::view) muted: bool,
    pub(in crate::view) source: u32,
}

/// 在 Markdown 预览中批量绘制可见的内嵌音视频块，并在激活块滚出视口时停止释放它。
pub(in crate::view) fn draw_markdown_media_items(
    app: &mut App,
    frame: &mut Frame<'_>,
    area: Rect,
    doc_id: DocumentId,
    items: Vec<MarkdownMediaDraw>,
) {
    let background = app.panes.drawing_background;
    if !background && let Some(emb) = &mut app.preview.media.embedded {
        emb.visible = false;
    }
    let scale = frame.scale();
    for item in items {
        let r = item.rect;
        if r.bottom() < area.y || r.y > area.bottom() {
            continue;
        }
        let Some(path) = item.path.clone() else {
            draw_markdown_remote_url_card(app, frame, r, area, &item.url, item.kind, background);
            continue;
        };

        let is_active = !background
            && app
                .preview
                .media
                .embedded
                .as_ref()
                .is_some_and(|e| e.doc == doc_id && e.source == item.source && e.path == path);
        if is_active {
            draw_markdown_active(
                app,
                frame,
                r,
                area,
                doc_id,
                item.kind,
                item.source,
                item.looping,
                item.muted,
            );
            continue;
        }

        draw_markdown_inactive(
            app,
            frame,
            r,
            area,
            scale,
            doc_id,
            &path,
            item.kind,
            item.poster,
            item.looping,
            item.muted,
            item.source,
            background,
        );
    }

    if !background {
        let should_stop = app
            .preview
            .media
            .embedded
            .as_ref()
            .is_some_and(|e| !e.visible || e.doc != doc_id);
        if should_stop {
            app.preview.media.stop_embedded();
        }
    }
}

fn draw_markdown_remote_url_card(
    app: &mut App,
    frame: &mut Frame<'_>,
    r: Rect,
    clip: Rect,
    url: &str,
    kind: MediaKind,
    background: bool,
) {
    let p = &*app.palette;
    frame.rect_clipped(r, RADIUS_ROW, p.group_bg, clip);
    let outline = Stroke::rounded_rect(r.inset(0.5, 0.5), RADIUS_ROW);
    frame.stroke(outline.as_slice(), 1.0, p.border, clip);

    let icon_center = (r.x + 26.0, r.y + r.h / 2.0);
    match kind {
        MediaKind::Video => icons::play_square(frame, icon_center, 18.0, p.accent, clip),
        MediaKind::Audio => icons::music_note(frame, icon_center, 18.0, p.accent, clip),
    }

    let text_x = r.x + 48.0;
    let max_w = (r.right() - text_x - 36.0).max(20.0);
    let name = url
        .split(['?', '#'])
        .next()
        .and_then(|s| s.rsplit('/').next())
        .filter(|s| !s.is_empty())
        .unwrap_or(url);
    let title = ellipsize(frame, name, app.fonts.ui, max_w);
    let title_row = Rect::new(text_x, r.y + 12.0, max_w, 20.0);
    ui_text(frame, app, text_x, title_row, &title, p.text, clip);

    let sub_text = match kind {
        MediaKind::Video => t!("preview-media-remote-url-video"),
        MediaKind::Audio => t!("preview-media-remote-url-audio"),
    };
    let sub = ellipsize(frame, sub_text, app.fonts.ui_small, max_w);
    let sub_row = Rect::new(text_x, r.y + 34.0, max_w, 18.0);
    ui_text_small(frame, app, text_x, sub_row, &sub, p.text_muted, clip);

    icons::external(
        frame,
        (r.right() - 20.0, r.y + r.h / 2.0),
        p.text_muted,
        clip,
    );
    if !background {
        let hit = r.intersect(clip);
        if hit.w > 0.0 && hit.h > 0.0 {
            app.hits.markdown_links.push((hit, url.to_owned(), None));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_markdown_active(
    app: &mut App,
    frame: &mut Frame<'_>,
    r: Rect,
    clip: Rect,
    doc_id: DocumentId,
    kind: MediaKind,
    source: u32,
    looping_attr: bool,
    muted_attr: bool,
) {
    let scale = frame.scale();
    let (
        downloading,
        loading,
        transcoding,
        failed,
        path,
        info,
        snap,
        frame_px,
        rate,
        looping,
        eff_muted,
    ) = {
        let Some(emb) = &mut app.preview.media.embedded else {
            return;
        };
        emb.visible = true;
        (
            emb.downloading.as_ref().map(|(d, t, _)| (*d, *t)),
            emb.loading,
            emb.transcoding,
            emb.failed.clone(),
            emb.path.clone(),
            emb.session.info,
            emb.session.snapshot,
            emb.session.frame.clone(),
            emb.session.rate,
            emb.session.looping,
            emb.muted,
        )
    };
    let bar_h = 40.0f32.min(r.h);
    let stage = Rect::new(r.x, r.y, r.w, (r.h - bar_h).max(0.0));
    let bar = Rect::new(r.x, stage.bottom(), r.w, bar_h);

    let (bg_group, border, text_col, text_muted, error_col, scrim, on_accent, accent, hover_col) = {
        let p = &*app.palette;
        (
            p.group_bg,
            p.border,
            p.text,
            p.text_muted,
            p.error,
            p.scrim_strong,
            p.text_on_accent,
            p.accent,
            p.hover,
        )
    };
    frame.rect_clipped(r, RADIUS_ROW, bg_group, clip);
    let outline = Stroke::rounded_rect(r.inset(0.5, 0.5), RADIUS_ROW);
    frame.stroke(outline.as_slice(), 1.0, border, clip);

    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();

    if let Some((done, total)) = downloading {
        let msg = downloading_label(name, done, total);
        let cancel_label = t!("preview-media-cancel");
        let bw = frame.measure(Font::ui(app.fonts.ui_small), cancel_label) + 16.0;
        let max_w = (r.w - bw - 36.0).max(20.0);
        let text = ellipsize(frame, &msg, app.fonts.ui_small, max_w);
        let row = Rect::new(r.x + 12.0, r.y + 12.0, max_w, 20.0);
        ui_text_small(frame, app, row.x, row, &text, text_muted, clip);
        let track = Rect::new(r.x + 12.0, row.bottom() + 6.0, max_w, 4.0);
        frame.rect_clipped(track, 2.0, accent.alpha(accent.a * 0.3), clip);
        let frac = if total > 0 {
            (done as f32 / total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill_w = (track.w * frac).round();
        if fill_w > 0.0 {
            frame.rect_clipped(Rect::new(track.x, track.y, fill_w, 4.0), 2.0, accent, clip);
        }
        let btn = Rect::new(r.right() - bw - 12.0, r.y + 10.0, bw, 24.0);
        let hit = MediaControlHit {
            embedded: true,
            control: MediaControl::CancelDownload,
        };
        frame.rect_clipped(btn, RADIUS_ROW, border, clip);
        if app.pointer.hover == Hover::MediaControl(hit) {
            frame.rect_clipped(btn, RADIUS_ROW, hover_col, clip);
        }
        ui_text_small(frame, app, btn.x + 8.0, btn, cancel_label, text_col, clip);
        push_control_hit(app, btn, clip, hit);
        return;
    }

    if let Some(reason) = failed {
        let raw = t!("editor-preview-failed", reason = reason);
        let msg = ellipsize(frame, &raw, app.fonts.ui_small, (r.w - 24.0).max(20.0));
        let row = Rect::new(r.x + 12.0, r.y + (r.h - 20.0) / 2.0, r.w - 24.0, 20.0);
        ui_text_small(frame, app, row.x, row, &msg, error_col, clip);
        let hit_rect = r.intersect(clip);
        if hit_rect.w > 0.0 && hit_rect.h > 0.0 {
            app.hits.markdown_media.push((
                hit_rect,
                MarkdownMediaHit {
                    doc: doc_id,
                    source,
                    path,
                    looping: looping_attr,
                    muted: muted_attr,
                },
            ));
        }
        return;
    }

    if loading && frame_px.is_none() {
        let raw = if transcoding {
            t!("preview-media-transcoding", name = name)
        } else {
            t!("editor-reading", name = name)
        };
        let msg = ellipsize(frame, &raw, app.fonts.ui_small, (r.w - 24.0).max(20.0));
        let row = Rect::new(
            r.x + 12.0,
            stage.y + (stage.h - 20.0) / 2.0,
            r.w - 24.0,
            20.0,
        );
        ui_text_small(frame, app, row.x, row, &msg, text_muted, clip);
    } else if kind == MediaKind::Video && stage.h > 8.0 {
        let (vw, vh) = info
            .filter(|i| i.width > 0 && i.height > 0)
            .map(|i| (i.width, i.height))
            .unwrap_or((16, 9));
        let vrect = fit_rect(stage.inset(1.0, 1.0), vw, vh);
        app.set_media_target_size(true, vrect.w * scale, vrect.h * scale);
        frame.rect_clipped(stage, 0.0, Color::hex(0x000000), clip);
        if let Some(px) = &frame_px {
            frame.pixels_scaled(vrect, px.width, px.height, &px.rgba, clip);
        }
        let hit = MediaControlHit {
            embedded: true,
            control: MediaControl::StageToggle,
        };
        push_control_hit(app, stage, clip, hit);
        if !snap.playing && stage.contains(app.mouse().0, app.mouse().1) {
            let btn = 40.0f32.min(vrect.w * 0.5).min(vrect.h * 0.5);
            if btn >= 20.0 {
                let cx = vrect.x + vrect.w / 2.0;
                let cy = vrect.y + vrect.h / 2.0;
                frame.rect_clipped(
                    Rect::new(cx - btn / 2.0, cy - btn / 2.0, btn, btn),
                    btn / 2.0,
                    scrim,
                    clip,
                );
                icons::media_play(frame, (cx + 1.5, cy), btn * 0.44, on_accent, clip);
            }
        }
    } else if stage.h > 8.0 {
        icons::music_note(
            frame,
            (stage.x + 22.0, stage.y + stage.h / 2.0),
            16.0,
            accent,
            clip,
        );
        let fmt = inlay_preview::media::format_label(&path).unwrap_or("AUDIO");
        let label = format!("{name} · {fmt}");
        let max_w = (stage.w - 52.0).max(20.0);
        let title = ellipsize(frame, &label, app.fonts.ui_small, max_w);
        let row = Rect::new(
            stage.x + 40.0,
            stage.y + (stage.h - 20.0) / 2.0,
            max_w,
            20.0,
        );
        ui_text_small(frame, app, row.x, row, &title, text_col, clip);
    }

    let state = ControlBarState {
        playing: snap.playing,
        position_secs: app
            .preview
            .media
            .embedded
            .as_ref()
            .map_or(0.0, |e| e.session.display_position()),
        duration_secs: info.map_or(0.0, |i| i.duration_secs),
        volume: app.media_volume(),
        muted: app.media_muted() || eff_muted,
        rate,
        looping,
        interactive: true,
    };
    draw_control_bar(app, frame, bar, clip, state, true);
}

#[allow(clippy::too_many_arguments)]
fn draw_markdown_inactive(
    app: &mut App,
    frame: &mut Frame<'_>,
    r: Rect,
    clip: Rect,
    scale: f32,
    doc_id: DocumentId,
    path: &std::path::Path,
    kind: MediaKind,
    poster: Option<Arc<Pixels>>,
    looping: bool,
    muted: bool,
    source: u32,
    background: bool,
) {
    let remote = inlay_backend::is_remote(path);
    let bar_h = 40.0f32.min(r.h);
    let stage = Rect::new(r.x, r.y, r.w, (r.h - bar_h).max(0.0));
    let bar = Rect::new(r.x, stage.bottom(), r.w, bar_h);

    if !background && !remote && kind == MediaKind::Video && stage.w > 1.0 && stage.h > 1.0 {
        app.request_markdown_media_thumb(
            path,
            (stage.w * scale).round().max(1.0) as u32,
            (stage.h * scale).round().max(1.0) as u32,
        );
    }

    let thumb_info = match app.preview.media.thumbs.get(path) {
        Some(MediaThumbSlot::Ready { info, frame }) => Some((*info, frame.clone())),
        _ => None,
    };

    let (bg_group, border, text_col, scrim, on_accent, accent) = {
        let p = &*app.palette;
        (
            p.group_bg,
            p.border,
            p.text,
            p.scrim_strong,
            p.text_on_accent,
            p.accent,
        )
    };

    frame.rect_clipped(r, RADIUS_ROW, bg_group, clip);
    let outline = Stroke::rounded_rect(r.inset(0.5, 0.5), RADIUS_ROW);
    frame.stroke(outline.as_slice(), 1.0, border, clip);

    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();

    if kind == MediaKind::Video && stage.h > 8.0 {
        frame.rect_clipped(stage, 0.0, Color::hex(0x000000), clip);
        let preview_px = poster.or_else(|| thumb_info.as_ref().and_then(|(_, f)| f.clone()));
        if let Some(px) = preview_px {
            let vrect = fit_rect(stage.inset(1.0, 1.0), px.width, px.height);
            frame.pixels_scaled(vrect, px.width, px.height, &px.rgba, clip);
        }
        let btn = 42.0f32.min(stage.w * 0.5).min(stage.h * 0.5);
        if btn >= 20.0 {
            let cx = stage.x + stage.w / 2.0;
            let cy = stage.y + stage.h / 2.0;
            frame.rect_clipped(
                Rect::new(cx - btn / 2.0, cy - btn / 2.0, btn, btn),
                btn / 2.0,
                scrim,
                clip,
            );
            icons::media_play(frame, (cx + 1.5, cy), btn * 0.44, on_accent, clip);
        }
        if remote {
            let hint = t!("preview-media-download");
            let hw = frame.measure(Font::ui(app.fonts.ui_small), hint) + 16.0;
            let pill = Rect::new(stage.x + 10.0, stage.y + 10.0, hw, 22.0);
            frame.rect_clipped(pill, RADIUS_ROW, scrim, clip);
            ui_text_small(frame, app, pill.x + 8.0, pill, hint, on_accent, clip);
        }
    } else if stage.h > 8.0 {
        icons::music_note(
            frame,
            (stage.x + 22.0, stage.y + stage.h / 2.0),
            16.0,
            accent,
            clip,
        );
        let fmt = inlay_preview::media::format_label(path).unwrap_or("AUDIO");
        let label = if remote {
            format!("{name} · {}", t!("preview-media-download"))
        } else {
            format!("{name} · {fmt}")
        };
        let max_w = (stage.w - 52.0).max(20.0);
        let title = ellipsize(frame, &label, app.fonts.ui_small, max_w);
        let row = Rect::new(
            stage.x + 40.0,
            stage.y + (stage.h - 20.0) / 2.0,
            max_w,
            20.0,
        );
        ui_text_small(frame, app, row.x, row, &title, text_col, clip);
    }

    let state = ControlBarState {
        playing: false,
        position_secs: 0.0,
        duration_secs: thumb_info.map_or(0.0, |(i, _)| i.duration_secs),
        volume: app.media_volume(),
        muted: app.media_muted() || muted,
        rate: 1.0,
        looping,
        interactive: false,
    };
    draw_control_bar(app, frame, bar, clip, state, true);

    if !background {
        let hit_rect = r.intersect(clip);
        if hit_rect.w > 0.0 && hit_rect.h > 0.0 {
            app.hits.markdown_media.push((
                hit_rect,
                MarkdownMediaHit {
                    doc: doc_id,
                    source,
                    path: path.to_path_buf(),
                    looping,
                    muted,
                },
            ));
        }
    }
}

/// 在 `avail` 内保持 `src_w × src_h` 宽高比居中适配。
pub(in crate::view) fn fit_rect(avail: Rect, src_w: u32, src_h: u32) -> Rect {
    if avail.w <= 0.0 || avail.h <= 0.0 || src_w == 0 || src_h == 0 {
        return avail;
    }
    let aspect = src_w as f32 / src_h as f32;
    let (w, h) = if avail.w / avail.h > aspect {
        (avail.h * aspect, avail.h)
    } else {
        (avail.w, avail.w / aspect)
    };
    Rect::new(
        (avail.x + (avail.w - w) / 2.0).round(),
        (avail.y + (avail.h - h) / 2.0).round(),
        w.round().max(1.0),
        h.round().max(1.0),
    )
}
