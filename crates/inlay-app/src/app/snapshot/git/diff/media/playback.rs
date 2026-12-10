//! 音视频差异独立双播放器、单活互斥、同步播放与回退测试。

use super::*;

#[test]
fn audio_diff_supports_single_active_mutex_and_sync_playback() {
    let dir = sample_folder("media-diff-audio");
    init_repo(&dir);
    let sound = dir.join("beep.wav");
    std::fs::write(&sound, make_wav(1.5)).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "add wav"]);
    std::fs::write(&sound, make_wav(2.5)).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.fetch_changes(&sound, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some()
    }));
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .is_some_and(|p| !p.loading)
            && app.diff.media.players.sides[RIGHT]
                .as_ref()
                .is_some_and(|p| !p.loading)
    }));
    paint(&mut app);

    // 1. 默认单活互斥：播放左侧后，再播放右侧会自动暂停左侧。
    app.press_diff(DiffTarget::MediaControl(LEFT, MediaControl::TogglePlay));
    assert!(
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert!(
        !app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );

    app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    assert!(
        !app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert!(
        app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );

    // 2. 开启同步播放：默认左侧静音防叠音、右侧出声，且两边同步播放。
    app.press_diff(DiffTarget::MediaSyncToggle);
    assert!(
        app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .media
            .as_ref()
            .unwrap()
            .sync_playback
    );
    assert!(app.diff.media.players.sides[LEFT].as_ref().unwrap().muted);
    assert!(!app.diff.media.players.sides[RIGHT].as_ref().unwrap().muted);
    assert!(
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert!(
        app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );

    // 同步暂停两侧。
    app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    assert!(
        !app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert!(
        !app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );

    // 同步拖拽进度，两侧同步更新。
    app.seek_diff_media_fraction(RIGHT, 0.4, true);
    let lp = app.diff.media.players.sides[LEFT]
        .as_ref()
        .unwrap()
        .session
        .snapshot
        .position_secs;
    let rp = app.diff.media.players.sides[RIGHT]
        .as_ref()
        .unwrap()
        .session
        .snapshot
        .position_secs;
    assert!(lp > 0.5 && rp > 0.5);

    // 切离标签后自动释放双播放器。
    app.press_new_tab();
    app.advance_diff_media();
    assert!(app.diff.media.players.key.is_none());
    assert!(app.diff.media.players.sides[LEFT].is_none());
    assert!(app.diff.media.players.sides[RIGHT].is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tab_compare_allows_image_and_audio_tabs() {
    let dir = sample_folder("media-diff-tabs");
    let p1 = dir.join("one.png");
    let p2 = dir.join("two.png");
    let w1 = dir.join("one.wav");
    let w2 = dir.join("two.wav");
    std::fs::write(&p1, make_png(16, 16, [255, 0, 0, 255])).unwrap();
    std::fs::write(&p2, make_png(32, 16, [0, 255, 0, 255])).unwrap();
    std::fs::write(&w1, make_wav(1.0)).unwrap();
    std::fs::write(&w2, make_wav(2.0)).unwrap();

    let mut app = app_with(&p1, false);
    app.open_path(&p2);
    app.open_path(&w1);
    app.open_path(&w2);

    let id_p1 = app
        .editor
        .documents
        .iter()
        .find(|d| d.path.as_deref() == Some(p1.as_path()))
        .unwrap()
        .id;
    let id_p2 = app
        .editor
        .documents
        .iter()
        .find(|d| d.path.as_deref() == Some(p2.as_path()))
        .unwrap()
        .id;
    let id_w1 = app
        .editor
        .documents
        .iter()
        .find(|d| d.path.as_deref() == Some(w1.as_path()))
        .unwrap()
        .id;
    let id_w2 = app
        .editor
        .documents
        .iter()
        .find(|d| d.path.as_deref() == Some(w2.as_path()))
        .unwrap()
        .id;

    // 激活 p1 时，p2 的标签菜单应包含「与当前标签比较」，而音频标签不应与图片混比。
    let p1_idx = app
        .editor
        .documents
        .iter()
        .position(|d| d.id == id_p1)
        .unwrap();
    app.activate_tab(p1_idx);
    assert!(!app.compare_tab_entries(id_p2).is_empty());
    assert!(!crate::app::editor::compare::tabs_comparable(
        app.editor.document(id_p1).unwrap(),
        app.editor.document(id_w1).unwrap()
    ));
    assert!(crate::app::editor::compare::tabs_comparable(
        app.editor.document(id_w1).unwrap(),
        app.editor.document(id_w2).unwrap()
    ));

    // 通过标签比较打开两个 PNG 的视觉差异。
    app.compare_with_active(id_p2);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_file_compares();
        app.editor
            .active()
            .is_some_and(|d| d.title.as_deref() == Some("one.png ↔ two.png"))
    }));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn poll_images_drives_diff_media_and_sync_off_after_tab_switch_restores_state() {
    let dir = sample_folder("media-diff-sync-tab-switch");
    init_repo(&dir);
    let sound = dir.join("track.wav");
    std::fs::write(&sound, make_wav(1.0)).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "v1"]);
    std::fs::write(&sound, make_wav(2.5)).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.fetch_changes(&sound, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some()
    }));
    let diff_idx = app.editor.active.unwrap();
    app.advance_diff_media();

    // 仅通过 UserEvent::ImageReady 对应的 app.poll_images()（不手工调 poll_diff_media）驱动打开完成。
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_images();
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .is_some_and(|p| !p.loading)
            && app.diff.media.players.sides[RIGHT]
                .as_ref()
                .is_some_and(|p| !p.loading)
    }));

    // 开启同步播放，然后切到新标签再切回来（会重建播放器并清空 pre_sync_muted）。
    app.press_diff(DiffTarget::MediaSyncToggle);
    assert!(app.diff.media.players.sides[LEFT].as_ref().unwrap().muted);
    app.press_new_tab();
    app.advance_diff_media();
    assert!(app.diff.media.players.key.is_none());

    app.activate_tab(diff_idx);
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_images();
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .is_some_and(|p| !p.loading)
            && app.diff.media.players.sides[RIGHT]
                .as_ref()
                .is_some_and(|p| !p.loading)
    }));
    assert!(app.diff.media.players.sides[LEFT].as_ref().unwrap().muted);

    // 同步状态下两侧同时播放；若较短一侧先到 EOF，点该侧播放按钮应暂停仍在播的另一侧而非重置。
    app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    assert!(
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert!(
        app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    {
        let left = app.diff.media.players.sides[LEFT].as_mut().unwrap();
        left.session.snapshot.playing = false;
        left.session.snapshot.ended = true;
    }
    app.press_diff(DiffTarget::MediaControl(LEFT, MediaControl::TogglePlay));
    assert!(
        !app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );

    // 两侧都到 EOF 后往回 Seek 应清除 ended 标记。
    for side in [LEFT, RIGHT] {
        let p = app.diff.media.players.sides[side].as_mut().unwrap();
        p.session.snapshot.ended = true;
    }
    app.seek_diff_media_fraction(RIGHT, 0.2, true);
    assert!(
        !app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .ended
    );
    assert!(
        !app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .ended
    );

    // 重新同步播放后关闭同步：即使切过标签导致 pre_sync_muted 为空，也必须恢复左栏非静音且回到单活。
    app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    app.press_diff(DiffTarget::MediaSyncToggle);
    assert!(!app.diff.media.players.sides[LEFT].as_ref().unwrap().muted);
    let left_playing = app.diff.media.players.sides[LEFT]
        .as_ref()
        .unwrap()
        .session
        .snapshot
        .playing;
    let right_playing = app.diff.media.players.sides[RIGHT]
        .as_ref()
        .unwrap()
        .session
        .snapshot
        .playing;
    assert!(!(left_playing && right_playing));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn video_diff_metadata_stage_and_ffmpeg_fallback_ui_work() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use inlay_editor::diff_view::{DiffSide, DiffView, MediaDiff, TempMedia};
    use inlay_preview::image::Pixels;
    use inlay_preview::media::{MediaInfo, MediaKind};

    use crate::app::diff::media::{
        DiffFfmpegInstall, av_side_meta, media_combined_summary, media_size_delta,
    };

    let dir = sample_folder("media-diff-video-ffmpeg");
    let left_file = dir.join("old.mp4");
    let right_file = dir.join("new.mp4");
    std::fs::write(&left_file, b"synthetic-mp4-left").unwrap();
    std::fs::write(&right_file, b"synthetic-mp4-right-larger").unwrap();

    let info_l = MediaInfo {
        kind: MediaKind::Video,
        duration_secs: 10.0,
        width: 1280,
        height: 720,
        has_video: true,
        has_audio: true,
    };
    let info_r = MediaInfo {
        kind: MediaKind::Video,
        duration_secs: 12.5,
        width: 1920,
        height: 1080,
        has_video: true,
        has_audio: true,
    };
    let frame_px = Arc::new(Pixels {
        width: 4,
        height: 4,
        rgba: vec![80; 4 * 4 * 4],
    });
    let sides = [
        MediaSideState::AudioVideo {
            media: TempMedia::local(left_file.clone()),
            size: 100_000,
            kind: MediaKind::Video,
            format: "MP4",
            thumb: Some((info_l, Some(Arc::clone(&frame_px)))),
        },
        MediaSideState::AudioVideo {
            media: TempMedia::local(right_file.clone()),
            size: 150_000,
            kind: MediaKind::Video,
            format: "MP4",
            thumb: Some((info_r, Some(frame_px))),
        },
    ];
    let media = MediaDiff::audio_video(MediaKind::Video, sides, false);
    assert_eq!(
        av_side_meta("MP4", 100_000, Some(info_l)),
        "MP4 · 1280×720 · 00:10 · 100.0 KB"
    );
    let (delta_str, delta_bytes) = media_size_delta(&media).unwrap();
    assert_eq!(delta_bytes, 50_000);
    assert!(delta_str.starts_with('+'), "got {delta_str}");
    let summary = media_combined_summary(&media).unwrap();
    assert!(summary.contains("1280×720") && summary.contains("1920×1080"));

    let lang = inlay_syntax::detect("");
    let mut view = DiffView::with_media_only(
        DiffSide::new("HEAD", "", None, lang),
        DiffSide::new("Working Tree", "", None, lang),
        media,
    );
    view.snapshot_path = Some(right_file.clone());

    let mut app = blank_app(false);
    app.editor.show_diff_in(None, "new.mp4", view, None);
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .is_some_and(|p| !p.loading)
            && app.diff.media.players.sides[RIGHT]
                .as_ref()
                .is_some_and(|p| !p.loading)
    }));

    // 1. 原生解码失败且可提供内置 FFmpeg 时，绘制应注册安装 FFmpeg 与重试按钮。
    if let Some(p) = &mut app.diff.media.players.sides[LEFT] {
        p.loading = false;
        p.transcoding = false;
        p.failed = Some("unsupported codec".to_owned());
        p.offer_ffmpeg = true;
    }
    paint(&mut app);
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::MediaInstallFfmpeg)
    );
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::MediaRetryPlayer(LEFT))
    );

    // 2. 正在安装 FFmpeg 时应显示取消安装按钮，点击后取消并清理状态。
    app.diff.media.ffmpeg_install = Some(DiffFfmpegInstall {
        downloaded: 2048,
        cancel: Arc::new(AtomicBool::new(false)),
    });
    paint(&mut app);
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::MediaCancelInstallFfmpeg)
    );
    app.press_diff(DiffTarget::MediaCancelInstallFfmpeg);
    assert!(app.diff.media.ffmpeg_install.is_none());

    // 3. 转码进行中时应注册取消转码按钮，点击后置位取消标志并进入可重试失败态。
    if let Some(p) = &mut app.diff.media.players.sides[RIGHT] {
        p.loading = true;
        p.transcoding = true;
        p.failed = None;
        p.offer_ffmpeg = false;
    }
    paint(&mut app);
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::MediaCancelTranscode(RIGHT))
    );
    app.press_diff(DiffTarget::MediaCancelTranscode(RIGHT));
    let right_p = app.diff.media.players.sides[RIGHT].as_ref().unwrap();
    assert!(!right_p.transcoding);
    assert!(right_p.failed.is_some());
    paint(&mut app);
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::MediaRetryPlayer(RIGHT))
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn synced_seek_across_shorter_side_eof_syncs_play_and_pause_state() {
    let dir = sample_folder("media-diff-sync-seek-eof");
    init_repo(&dir);
    let sound = dir.join("clip.wav");
    // 左侧（HEAD）1.5s 较短，右侧（工作区）3.0s 较长。
    std::fs::write(&sound, make_wav(1.5)).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "short wav"]);
    std::fs::write(&sound, make_wav(3.0)).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.fetch_changes(&sound, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some()
    }));
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .is_some_and(|p| p.is_ready() && p.session.info.is_some())
            && app.diff.media.players.sides[RIGHT]
                .as_ref()
                .is_some_and(|p| p.is_ready() && p.session.info.is_some())
    }));

    // 开启同步播放并启动播放：双侧均进入播放态。
    app.press_diff(DiffTarget::MediaSyncToggle);
    app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    assert!(
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert!(
        app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );

    // 1. 播放中向右拖过较短左侧的末尾（右侧 3.0s * 0.8 = 2.4s >= 1.5s）：
    //    左侧应自动暂停并标记 ended，右侧保持播放；轮询后台播放线程回传事件后状态仍保持同步。
    app.seek_diff_media_fraction(RIGHT, 0.8, true);
    {
        let lp = &app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot;
        let rp = &app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot;
        assert!(!lp.playing, "shorter side past EOF must pause");
        assert!(lp.ended, "shorter side past EOF must be ended");
        assert!(rp.playing, "longer side before EOF must keep playing");
        assert!(!rp.ended);
    }
    assert!(wait_until(Duration::from_secs(2), || {
        app.poll_diff_media();
        let lp = &app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot;
        let rp = &app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot;
        !lp.playing && rp.playing && (rp.position_secs - 2.4).abs() < 0.4
    }));

    // 2. 右侧仍在播放时往回拖入左侧有效区间（右侧 3.0s * 0.2 = 0.6s < 1.5s）：
    //    较短左侧应自动恢复播放并与右侧位置对齐；轮询后台播放线程回传事件后双侧仍保持播放。
    app.seek_diff_media_fraction(RIGHT, 0.2, true);
    {
        let lp = &app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot;
        let rp = &app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot;
        assert!(
            lp.playing,
            "shorter side sought back before EOF must resume"
        );
        assert!(!lp.ended);
        assert!(rp.playing);
        assert!((lp.position_secs - 0.6).abs() < 0.1);
        assert!((rp.position_secs - 0.6).abs() < 0.1);
    }
    assert!(wait_until(Duration::from_secs(2), || {
        app.poll_diff_media();
        let lp = &app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot;
        let rp = &app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot;
        lp.playing
            && rp.playing
            && (lp.position_secs - 0.6).abs() < 0.4
            && (rp.position_secs - 0.6).abs() < 0.4
    }));

    // 3. 两侧均暂停时拖回前面，不得意外触发自动播放。
    app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    assert!(
        !app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert!(
        !app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    app.seek_diff_media_fraction(RIGHT, 0.1, true);
    assert!(
        !app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert!(
        !app.diff.media.players.sides[RIGHT]
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );

    let _ = std::fs::remove_dir_all(&dir);
}
