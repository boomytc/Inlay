//! 音视频预览与 Markdown 内嵌媒体的测试：本地音频标签打开/控制/切走释放、远端占位不自动
//! 下载、Markdown 内嵌本地播放器激活与滚出视口自动释放。

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::*;
use crate::app::Hover;
use crate::app::PlaceholderAction;
use crate::app::input::keyboard::EditorKey;
use crate::app::preview::media::{MediaControl, MediaControlHit, MediaPhase, VolumeState};
#[cfg(unix)]
use crate::app::snapshot::remote::{loopback, remote_test};
use crate::keymap::Action;

fn sample_wav(secs: f32) -> Vec<u8> {
    let sample_rate: u32 = 8000;
    let num_samples = (sample_rate as f32 * secs).round().max(160.0) as u32;
    let data_bytes = num_samples * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav.resize(44 + data_bytes as usize, 0);
    wav
}

fn wait_media_ready(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        app.poll_media();
        if matches!(
            app.preview.media.phase,
            MediaPhase::Ready | MediaPhase::Failed { .. }
        ) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn standalone_local_audio_plays_persists_volume_and_releases_on_tab_switch() {
    let dir = sample_folder("media-local-audio");
    let wav = dir.join("clip.wav");
    let note = dir.join("note.txt");
    let avi = dir.join("legacy.avi");
    std::fs::write(&wav, sample_wav(2.0)).unwrap();
    std::fs::write(&note, "hello").unwrap();
    std::fs::write(&avi, b"RIFF0000AVI ").unwrap();

    let mut app = app_with(&wav, false);
    app.advance_media();
    paint(&mut app);
    wait_media_ready(&mut app);
    paint(&mut app);
    if cfg!(windows) && matches!(app.preview.media.phase, MediaPhase::Failed { .. }) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }

    let doc = app.editor.active().unwrap();
    assert!(matches!(
        doc.unsupported,
        Some(inlay_editor::Unsupported::Media(_))
    ));
    assert!(doc.readonly);
    assert!(matches!(app.preview.media.phase, MediaPhase::Ready));
    assert!(
        app.hits
            .media_controls
            .iter()
            .any(|(_, h)| !h.embedded && h.control == MediaControl::TogglePlay)
    );
    #[cfg(unix)]
    {
        let (rect, hit) = app
            .hits
            .media_controls
            .iter()
            .copied()
            .find(|(_, h)| !h.embedded && h.control == MediaControl::Loop)
            .unwrap();
        check_media_loop_button(&mut app, rect, Hover::MediaControl(hit), "loop-standalone");
    }

    app.frame.renderer = Some(offscreen(&app, (520.0, SIZE.1), SCALE));
    app.relayout();
    paint(&mut app);
    let loop_rect = app
        .hits
        .media_controls
        .iter()
        .find(|(_, h)| !h.embedded && h.control == MediaControl::Loop)
        .unwrap()
        .0;
    app.focus = Focus::Tree;
    click(
        &mut app,
        (
            loop_rect.x + loop_rect.w * 0.5,
            loop_rect.y + loop_rect.h * 0.5,
        ),
    );
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.preview.media.session.looping);
    assert!(app.media_key(&Key::Character("l".into())));
    assert!(!app.preview.media.session.looping);
    app.frame.renderer = Some(offscreen(&app, SIZE, SCALE));
    app.relayout();

    // 快捷键播放/暂停与音量持久化，以及暂停态 Seek 不回跳。
    assert!(!app.preview.media.session.snapshot.playing);
    app.seek_media_fraction(false, 0.5, true);
    let seek_deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < seek_deadline {
        app.poll_media();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        app.preview.media.session.snapshot.position_secs > 0.2,
        "paused seek snapped back: {}",
        app.preview.media.session.snapshot.position_secs
    );
    assert!(app.media_key(&Key::Named(NamedKey::Space)));
    assert!(app.preview.media.session.snapshot.playing);
    assert!(app.media_key(&Key::Named(NamedKey::ArrowDown)));
    assert!((app.media_volume() - 0.95).abs() < 0.01);
    assert!(app.media_key(&Key::Character("m".into())));
    assert!(app.media_muted());

    app.set_media_volume(0.0);
    for (state, muted) in [
        (VolumeState::Zero, false),
        (VolumeState::Muted, true),
        (VolumeState::Zero, false),
    ] {
        paint(&mut app);
        let (button, _) = app
            .hits
            .media_controls
            .iter()
            .find(|(_, hit)| hit.control == MediaControl::Mute(state) && !hit.embedded)
            .expect("音量按钮应显示当前静音状态");
        let at = (button.x + button.w / 2.0, button.y + button.h / 2.0);
        app.on_mouse_move(at.0, at.1);
        #[cfg(unix)]
        assert_eq!(
            crate::view::tests::tooltip(&app).unwrap().1,
            if muted { "取消静音" } else { "静音" },
        );
        assert_eq!(app.media_muted(), muted);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_up(MouseButton::Left);
        assert_eq!(app.media_volume(), 0.0);
        assert_ne!(app.media_muted(), muted);
    }

    // `.avi` 扩展名按音视频文件打开而非文本或普通二进制提示。
    app.open_path(&avi);
    app.advance_media();
    assert!(matches!(
        app.editor.active().and_then(|d| d.unsupported.clone()),
        Some(inlay_editor::Unsupported::Media(_))
    ));

    // 切到文本标签后自动停止并释放播放会话。
    app.open_path(&note);
    app.advance_media();
    paint(&mut app);
    assert!(matches!(app.preview.media.phase, MediaPhase::Idle));
    assert!(app.preview.media.doc.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn remote_media_shows_prompt_without_auto_downloading() {
    let _connections = remote_test();
    let dir = sample_folder("media-remote-prompt").canonicalize().unwrap();
    let local_mp4 = dir.join("demo.mp4");
    std::fs::write(&local_mp4, b"12345678").unwrap();
    let target = loopback("app-remote-media");
    let remote_root = inlay_backend::virtual_path(&target, dir.as_os_str().as_encoded_bytes());
    let remote_mp4 = remote_root.join("demo.mp4");

    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app.open_folder(&remote_root);
    app.open_path(&remote_mp4);
    app.advance_media();
    paint(&mut app);

    assert!(matches!(
        app.preview.media.phase,
        MediaPhase::RemotePrompt { size: 8 }
    ));
    assert!(
        app.hits
            .media_controls
            .iter()
            .any(|(_, h)| !h.embedded && h.control == MediaControl::Download)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn markdown_embedded_media_activates_and_releases_when_scrolled_out() {
    let dir = sample_folder("media-markdown-embed");
    let wav = dir.join("voice.wav");
    std::fs::write(&wav, sample_wav(2.0)).unwrap();
    let filler = "占位行\n\n".repeat(40);
    let md_text = format!(
        "<audio src=\"voice.wav\"></audio>\n\n![net](https://example.com/movie.mp4)\n\n{filler}"
    );
    let md_path = dir.join("README.md");
    std::fs::write(&md_path, &md_text).unwrap();

    let mut app = app_with(&md_path, false);
    paint(&mut app);
    app.set_preview_mode(PreviewMode::Preview);
    settle(&mut app);

    // HTTP 远程视频显示为外链卡片；本地音频注册为可点击激活的内嵌媒体。
    assert!(
        app.hits
            .markdown_links
            .iter()
            .any(|(_, url, _)| url == "https://example.com/movie.mp4")
    );
    let (media_rect, _) = app
        .hits
        .markdown_media
        .first()
        .cloned()
        .expect("expected markdown_media hit");

    // 点击激活本地内嵌音频。
    click(&mut app, (media_rect.x + 12.0, media_rect.y + 12.0));
    assert!(app.preview.media.embedded.is_some());
    let emb_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < emb_deadline {
        app.poll_media();
        if app
            .preview
            .media
            .embedded
            .as_ref()
            .is_some_and(|e| !e.loading)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    paint(&mut app);
    if cfg!(windows)
        && app
            .preview
            .media
            .embedded
            .as_ref()
            .is_some_and(|e| e.failed.is_some())
    {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    assert!(app.preview.media.embedded.is_some());
    assert!(app.preview.markdown.focused);
    #[cfg(unix)]
    {
        let (rect, hit) = app
            .hits
            .media_controls
            .iter()
            .copied()
            .find(|(_, h)| h.embedded && h.control == MediaControl::Loop)
            .unwrap();
        check_media_loop_button(&mut app, rect, Hover::MediaControl(hit), "loop-markdown");
    }

    app.frame.renderer = Some(offscreen(&app, (520.0, SIZE.1), SCALE));
    app.relayout();
    paint(&mut app);
    let loop_rect = app
        .hits
        .media_controls
        .iter()
        .find(|(_, h)| h.embedded && h.control == MediaControl::Loop)
        .unwrap()
        .0;
    let at = (
        loop_rect.x + loop_rect.w * 0.5,
        loop_rect.y + loop_rect.h * 0.5,
    );
    click(&mut app, at);
    let looping = |app: &App| app.preview.media.embedded.as_ref().unwrap().session.looping;
    assert!(looping(&app));
    click(&mut app, at);
    assert!(!looping(&app));
    app.frame.renderer = Some(offscreen(&app, SIZE, SCALE));
    app.relayout();

    app.set_media_volume(0.0);
    paint(&mut app);
    let zero = MediaControlHit {
        embedded: true,
        control: MediaControl::Mute(VolumeState::Zero),
    };
    let (button, _) = app
        .hits
        .media_controls
        .iter()
        .find(|(_, hit)| *hit == zero)
        .unwrap();
    let at = (button.x + button.w / 2.0, button.y + button.h / 2.0);
    click(&mut app, at);
    paint(&mut app);
    assert!(
        app.hits.media_controls.iter().any(|(_, hit)| hit.embedded
            && matches!(hit.control, MediaControl::Mute(VolumeState::Muted)))
    );
    click(&mut app, at);
    assert!(!app.preview.media.embedded.as_ref().unwrap().muted);

    // 可编辑实时预览下不抢占输入键，只读预览下按空格优先控制内嵌媒体而不翻页滚动。
    assert!(!app.media_key(&Key::Named(NamedKey::Space)));
    app.editor.active_mut().unwrap().readonly = true;
    app.on_key_editor(
        &EditorKey {
            key: &Key::Named(NamedKey::Space),
            text: Some(" "),
            repeat: false,
        },
        false,
    );
    assert!(
        !app.preview
            .media
            .embedded
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    assert_eq!(app.preview.markdown.scroll(), 0.0);

    // 切到分栏且焦点不在右侧预览时，空格不抢占左侧编辑区输入；点中右侧预览时可控制。
    app.editor.active_mut().unwrap().readonly = false;
    app.set_preview_mode(PreviewMode::Split);
    paint(&mut app);
    app.preview.markdown.focused = false;
    assert!(!app.media_key(&Key::Named(NamedKey::Space)));
    app.preview.markdown.focused = true;
    assert!(app.media_key(&Key::Named(NamedKey::Space)));
    app.set_preview_mode(PreviewMode::Preview);
    paint(&mut app);

    // 向下滚出视口后自动暂停并释放。
    app.preview.markdown.set_scroll(2000.0);
    paint(&mut app);
    assert!(app.preview.media.embedded.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_pane_preserves_foreground_media_until_focused_away() {
    let dir = sample_folder("media-split-panes");
    let wav = dir.join("clip.wav");
    let note = dir.join("note.txt");
    std::fs::write(&wav, sample_wav(0.5)).unwrap();
    std::fs::write(&note, "hello").unwrap();

    let mut app = app_with(&wav, false);
    app.run_action(Action::SplitRight);
    paint(&mut app);
    let [left, right] = app.panes.rects[..] else {
        panic!("expected two panes: {:?}", app.panes.rects);
    };
    assert_eq!(app.editor.panes.focused, right.id);

    app.advance_media();
    wait_media_ready(&mut app);
    if cfg!(windows) && matches!(app.preview.media.phase, MediaPhase::Failed { .. }) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    assert!(app.media_key(&Key::Named(NamedKey::Space)));
    assert!(app.preview.media.session.snapshot.playing);

    // 重绘时后台窗格不会清空前台正在播放的媒体会话。
    paint(&mut app);
    assert!(matches!(app.preview.media.phase, MediaPhase::Ready));
    assert!(app.preview.media.session.snapshot.playing);

    // 区分画面点击热区与底栏播放按钮的悬停提示，并支持 Shift+M 静音切换。
    assert!(
        !Hover::MediaControl(MediaControlHit {
            embedded: false,
            control: MediaControl::StageToggle,
        })
        .has_tooltip()
    );
    assert!(
        Hover::MediaControl(MediaControlHit {
            embedded: false,
            control: MediaControl::TogglePlay,
        })
        .has_tooltip()
    );
    app.pointer.modifiers = ModifiersState::SHIFT;
    assert!(app.media_key(&Key::Character("M".into())));
    assert!(app.media_muted());
    app.pointer.modifiers = ModifiersState::empty();

    // 在左侧窗格打开文本并切到该窗格时，独立媒体会话释放。
    app.focus_pane(left.id);
    app.open_path(&note);
    app.advance_media();
    paint(&mut app);
    assert!(matches!(app.preview.media.phase, MediaPhase::Idle));
    assert!(app.preview.media.doc.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failed_media_placeholder_offers_install_ffmpeg_and_cancel_hits() {
    let dir = sample_folder("media-ffmpeg-ui");
    let avi = dir.join("clip.avi");
    std::fs::write(&avi, b"RIFF0000AVI ").unwrap();

    let mut app = app_with(&avi, false);
    app.advance_media();

    // 当底层提示可安装 FFmpeg 时，渲染「下载内置 FFmpeg」与重试按钮。
    app.preview.media.phase = MediaPhase::Failed {
        reason: "unsupported".into(),
        offer_ffmpeg: true,
    };
    paint(&mut app);
    assert!(
        app.hits
            .placeholder
            .iter()
            .any(|(_, action)| *action == PlaceholderAction::InstallFfmpeg)
    );
    assert!(
        app.hits
            .placeholder
            .iter()
            .any(|(_, action)| *action == PlaceholderAction::Retry)
    );

    // 不再提示安装 FFmpeg 时不显示下载按钮。
    app.preview.media.phase = MediaPhase::Failed {
        reason: "unsupported".into(),
        offer_ffmpeg: false,
    };
    paint(&mut app);
    assert!(
        !app.hits
            .placeholder
            .iter()
            .any(|(_, action)| *action == PlaceholderAction::InstallFfmpeg)
    );

    // 转码中与下载内置 FFmpeg 阶段均提供取消热区，并校验取消后状态与标记位。
    let transcode_cancel = Arc::new(AtomicBool::new(false));
    app.preview.media.phase = MediaPhase::Transcoding {
        cancel: Arc::clone(&transcode_cancel),
    };
    paint(&mut app);
    assert!(
        app.hits
            .media_controls
            .iter()
            .any(|(_, h)| !h.embedded && h.control == MediaControl::CancelDownload)
    );
    app.cancel_media_download();
    assert!(transcode_cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(matches!(
        app.preview.media.phase,
        MediaPhase::Failed {
            offer_ffmpeg: false,
            ..
        }
    ));

    let install_cancel = Arc::new(AtomicBool::new(false));
    app.preview.media.phase = MediaPhase::InstallingFfmpeg {
        downloaded: 1024,
        cancel: Arc::clone(&install_cancel),
    };
    paint(&mut app);
    assert!(
        app.hits
            .media_controls
            .iter()
            .any(|(_, h)| !h.embedded && h.control == MediaControl::CancelDownload)
    );
    app.cancel_media_download();
    assert!(install_cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(matches!(app.preview.media.phase, MediaPhase::Failed { .. }));

    let _ = std::fs::remove_dir_all(&dir);
}
