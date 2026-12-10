//! 合并差异视图中内嵌图片、SVG 与音视频的端到端测试。

use super::*;
use crate::app::input::keyboard::EditorKey;

#[test]
fn combined_diff_inline_media_scroll_single_active_and_auto_pause() {
    let dir = sample_folder("media-diff-combined");
    init_repo(&dir);
    let img = dir.join("01_pic.png");
    let audio = dir.join("02_clip.wav");
    let big_txt = dir.join("03_long.txt");

    std::fs::write(&img, make_png(60, 40, [200, 50, 50, 255])).unwrap();
    std::fs::write(&audio, make_wav(1.5)).unwrap();
    let long_a: String = (0..120).map(|i| format!("old line {i}\n")).collect();
    std::fs::write(&big_txt, &long_a).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base"]);

    std::fs::write(&img, make_png(80, 40, [50, 80, 220, 255])).unwrap();
    std::fs::write(&audio, make_wav(2.2)).unwrap();
    let long_b: String = (0..120).map(|i| format!("new line {i}\n")).collect();
    std::fs::write(&big_txt, &long_b).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git();
        app.git.status.is_some()
    }));
    app.open_combined(None);
    assert!(wait_until(Duration::from_secs(4), || {
        app.poll_combined();
        app.combined_tab().is_some_and(|t| {
            t.sections.len() == 3 && t.sections.iter().all(|s| matches!(s.body, Body::Ready(_)))
        })
    }));
    paint(&mut app);

    // 1. 滚轮停在合并差异的内嵌图片段上时，目标必须是 Editor（滚动列表），不劫持垂直滚动！
    let body = app.combined_parts().body;
    let target = app.scroll_target_at(body.x + 120.0, body.y + 120.0);
    assert!(matches!(target, ScrollTarget::Editor(_)), "{target:?}");
    assert!(!app.diff_image_at(body.x + 120.0, body.y + 120.0));

    // 2. 合并差异内嵌音视频默认不启动播放器线程。
    assert!(app.diff.media.combined_player.is_none());
    let audio_idx = app
        .combined_tab()
        .unwrap()
        .sections
        .iter()
        .position(|s| s.path.ends_with("02_clip.wav"))
        .unwrap();
    app.with_combined_section(audio_idx, |app| {
        app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    });
    assert!(app.diff.media.combined_player.is_some());
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.diff
            .media
            .combined_player
            .as_ref()
            .is_some_and(|cp| !cp.loading && cp.session.snapshot.playing)
    }));
    paint(&mut app);
    let loop_target = DiffTarget::MediaControl(RIGHT, MediaControl::Loop);
    let loop_button = |app: &App| {
        app.combined_tab()
            .unwrap()
            .section_hits
            .iter()
            .find(|(i, _)| *i == audio_idx)
            .and_then(|(_, hits)| hits.iter().find(|(_, hit)| *hit == loop_target))
            .map(|(rect, _)| *rect)
            .unwrap()
    };
    let rect = loop_button(&app);
    check_media_loop_button(
        &mut app,
        rect,
        Hover::Diff(loop_target),
        "loop-combined-diff",
    );

    app.frame.renderer = Some(offscreen(&app, (900.0, SIZE.1), SCALE));
    app.relayout();
    paint(&mut app);
    let rect = loop_button(&app);
    app.focus = Focus::Tree;
    click(&mut app, (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5));
    assert_eq!(app.focus, Focus::Editor);
    let looping = |app: &App| {
        app.diff
            .media
            .combined_player
            .as_ref()
            .unwrap()
            .session
            .looping
    };
    assert_eq!(app.combined_tab().unwrap().current, Some(audio_idx));
    assert!(looping(&app));
    app.overlays.tooltip.warm_active = true;
    shoot_icon_state_if_asked(&mut app, "combined-audio-diff-narrow-loop");
    let loop_key = EditorKey {
        key: &Key::Character("l".into()),
        text: Some("l"),
        repeat: false,
    };
    app.on_key_editor(&loop_key, false);
    assert!(!looping(&app));
    app.on_key_editor(&loop_key, false);
    assert!(looping(&app));

    // 3. 将该音视频段滚出视口后重绘，内嵌单活播放器自动暂停！
    let combined_doc = app.combined_tab().unwrap().doc;
    let idx = app
        .editor
        .documents
        .iter()
        .position(|d| d.id == combined_doc)
        .unwrap();
    app.editor.documents[idx].scroll_line = 200.0;
    paint(&mut app);
    assert!(
        !app.diff
            .media
            .combined_player
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );
    app.on_key_editor(&loop_key, false);
    assert!(looping(&app), "快捷键不能切换已滚出视口的播放器");

    // 4. 从段头一键打开独立图片差异标签。
    let img_idx = app
        .combined_tab()
        .unwrap()
        .sections
        .iter()
        .position(|s| s.path.ends_with("01_pic.png"))
        .unwrap();
    app.press_combined(CombinedHit::OpenDiff(img_idx));
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        !app.combined_active()
            && app
                .editor
                .active()
                .and_then(|d| d.diff.as_deref())
                .is_some_and(|v| v.shows_visual_media())
    }));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn combined_diff_mouse_drags_svg_toggle_and_cancel_fetch_work() {
    use winit::event::MouseButton;

    let dir = sample_folder("media-diff-combined-drag");
    init_repo(&dir);
    let img = dir.join("01_banner.png");
    let svg_file = dir.join("02_icon.svg");
    let wav = dir.join("03_sound.wav");
    std::fs::write(&img, make_png(40, 20, [200, 40, 40, 255])).unwrap();
    std::fs::write(
        &svg_file,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\"><rect width=\"32\" height=\"32\" fill=\"red\"/></svg>\n",
    )
    .unwrap();
    std::fs::write(&wav, make_wav(1.5)).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "init"]);

    std::fs::write(&img, make_png(80, 40, [40, 40, 220, 255])).unwrap();
    std::fs::write(
        &svg_file,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"32\"><circle cx=\"24\" cy=\"16\" r=\"14\" fill=\"blue\"/></svg>\n",
    )
    .unwrap();
    std::fs::write(&wav, make_wav(2.0)).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git();
        app.git.status.is_some()
    }));
    app.open_combined(None);
    assert!(wait_until(Duration::from_secs(4), || {
        app.poll_combined();
        app.combined_tab().is_some_and(|t| {
            t.sections.len() == 3 && t.sections.iter().all(|s| matches!(s.body, Body::Ready(_)))
        })
    }));
    paint(&mut app);

    // 1. 合并差异中图片段切到卷帘并真实走 mouse_down -> mouse_move -> mouse_up 拖动分割线。
    let img_idx = app
        .combined_tab()
        .unwrap()
        .sections
        .iter()
        .position(|s| s.path.ends_with("01_banner.png"))
        .unwrap();
    app.with_combined_section(img_idx, |app| {
        app.press_diff(DiffTarget::ImageMode(ImageDiffMode::Swipe));
    });
    paint(&mut app);
    let swipe_hit = app
        .combined_tab()
        .unwrap()
        .section_hits
        .iter()
        .find(|(at, _)| *at == img_idx)
        .and_then(|(_, hits)| {
            hits.iter()
                .find(|(_, t)| *t == DiffTarget::ImageSwipeHandle)
                .map(|(r, _)| *r)
        })
        .expect("swipe handle hit rect in combined diff");
    let start_x = swipe_hit.x + swipe_hit.w * 0.5;
    let start_y = swipe_hit.y + swipe_hit.h * 0.5;
    app.on_mouse_move(start_x, start_y);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(start_x - 30.0, start_y);
    app.on_mouse_up(MouseButton::Left);
    let swipe_after = match &app.combined_tab().unwrap().sections[img_idx].body {
        Body::Ready(v) => v.media.as_ref().unwrap().swipe,
        _ => panic!("expected ready"),
    };
    assert!(
        swipe_after < 0.45,
        "swipe should move left, got {swipe_after}"
    );

    // 2. 合并差异中 SVG 段头一键切到视觉对比并通过 poll_images 完成光栅化。
    let svg_idx = app
        .combined_tab()
        .unwrap()
        .sections
        .iter()
        .position(|s| s.path.ends_with("02_icon.svg"))
        .unwrap();
    app.press_combined(CombinedHit::ToggleVisual(svg_idx));
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_images();
        match &app.combined_tab().unwrap().sections[svg_idx].body {
            Body::Ready(v) => v
                .media
                .as_ref()
                .is_some_and(|m| m.visual && m.both_pictures().is_some()),
            _ => false,
        }
    }));

    // 3. 合并差异音视频段在加载中就被滚出视口时，打开完成后必须保持暂停而非后台出声。
    let wav_idx = app
        .combined_tab()
        .unwrap()
        .sections
        .iter()
        .position(|s| s.path.ends_with("03_sound.wav"))
        .unwrap();
    app.with_combined_section(wav_idx, |app| {
        app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    });
    app.settle_combined_media_visibility(false);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_images();
        app.diff
            .media
            .combined_player
            .as_ref()
            .is_some_and(|cp| !cp.loading)
    }));
    assert!(
        !app.diff
            .media
            .combined_player
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing
    );

    // 4. 文本文件与 SVG 比较不应误挂载 SVG 视觉对比，两份 SVG 才挂载。
    let txt = dir.join("note.txt");
    let svg2 = dir.join("other.svg");
    std::fs::write(&txt, "hello\n").unwrap();
    std::fs::write(
        &svg2,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"></svg>\n",
    )
    .unwrap();
    app.compare_files(&txt, &svg2);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_file_compares();
        app.editor
            .active()
            .is_some_and(|d| d.title.as_deref() == Some("note.txt ↔ other.svg"))
    }));
    assert!(
        !app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .is_svg()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn local_large_needs_fetch_retry_and_combined_switch_cleanup_work() {
    use inlay_editor::diff_view::{DiffSide, DiffView, MediaDiff, MediaSource};

    let dir = sample_folder("media-diff-local-fetch");
    let png_path = dir.join("huge.png");
    let png_bytes = make_png(32, 24, [10, 140, 220, 255]);
    std::fs::write(&png_path, &png_bytes).unwrap();
    // 确认 make_png 生成的是真正的 PNG（而非 BMP）。
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
    let decoded = inlay_preview::image::load_bytes(&png_bytes).unwrap();
    assert_eq!(decoded.format, "PNG");

    let lang = inlay_syntax::detect("");
    let sides = [
        MediaSideState::NeedsFetch {
            size: 70 << 20,
            remote: false,
            source: MediaSource::File(png_path.clone()),
        },
        MediaSideState::Failed {
            reason: "io error".to_owned(),
            retry: Some((70 << 20, false, MediaSource::File(png_path.clone()))),
        },
    ];
    let mut view = DiffView::with_media_only(
        DiffSide::new("Old", "", None, lang),
        DiffSide::new("New", "", None, lang),
        MediaDiff::image(sides, false),
    );
    view.snapshot_path = Some(png_path.clone());

    let mut app = blank_app(false);
    app.editor.show_diff_in(None, "huge.png", view, None);
    paint(&mut app);
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::MediaFetch(LEFT))
    );
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::MediaFetch(RIGHT))
    );

    // 1. 验证 total == 0 时 Fetching 卡片绘制安全不崩溃。
    if let Some(m) = app
        .editor
        .active_mut()
        .unwrap()
        .diff
        .as_deref_mut()
        .unwrap()
        .media
        .as_mut()
    {
        m.sides[LEFT] = MediaSideState::Fetching {
            downloaded: 4096,
            total: 0,
            remote: false,
            source: MediaSource::File(png_path.clone()),
        };
    }
    paint(&mut app);

    // 2. 点击右侧 Failed 卡片上的 Retry（MediaFetch(RIGHT)）应完成按需加载出真 PNG。
    app.press_diff(DiffTarget::MediaFetch(RIGHT));
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| m.sides[RIGHT].picture().is_some())
    }));
    let pic = app
        .editor
        .active()
        .unwrap()
        .diff
        .as_deref()
        .unwrap()
        .media
        .as_ref()
        .unwrap()
        .sides[RIGHT]
        .picture()
        .unwrap();
    assert_eq!(pic.format, "PNG");
    assert_eq!((pic.width, pic.height), (32, 24));

    // 3. 合并差异在 Fetching 状态下切回独立差异标签时，Fetching 必须回退为 NeedsFetch 而非永久卡死。
    let repo = sample_folder("media-diff-combined-switch-fetch");
    init_repo(&repo);
    let img = repo.join("art.png");
    std::fs::write(&img, make_png(20, 20, [255, 0, 0, 255])).unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "init"]);
    std::fs::write(&img, make_png(24, 24, [0, 255, 0, 255])).unwrap();

    let mut app2 = app_with(&repo, false);
    app2.settings_toggle(Setting::GitModule);
    assert!(wait_until(Duration::from_secs(3), || {
        app2.poll_git();
        app2.git.status.is_some()
    }));
    app2.open_combined(None);
    assert!(wait_until(Duration::from_secs(3), || {
        app2.poll_combined();
        app2.combined_tab()
            .is_some_and(|t| !t.sections.is_empty() && matches!(t.sections[0].body, Body::Ready(_)))
    }));
    if let Some(tab) = app2.git.combined.as_mut()
        && let Body::Ready(v) = &mut tab.sections[0].body
        && let Some(m) = &mut v.media
    {
        m.sides[LEFT] = MediaSideState::Fetching {
            downloaded: 1024,
            total: 4096,
            remote: true,
            source: MediaSource::File(img.clone()),
        };
    }
    app2.config.git_combined_diff = Some(false);
    app2.apply_combined_view();
    let state_after = &app2
        .editor
        .active()
        .unwrap()
        .diff
        .as_deref()
        .unwrap()
        .media
        .as_ref()
        .unwrap()
        .sides[LEFT];
    assert!(
        matches!(
            state_after,
            MediaSideState::NeedsFetch {
                size: 4096,
                remote: true,
                ..
            }
        ),
        "expected NeedsFetch after leaving combined diff, got {state_after:?}"
    );

    // 4. 关闭合并差异标签后，advance_diff_media 应清理 `self.git.combined` 释放所有资源。
    app2.open_combined(None);
    assert!(wait_until(Duration::from_secs(3), || {
        app2.poll_combined();
        app2.combined_tab().is_some()
    }));
    let cidx = app2.editor.active.unwrap();
    app2.close_tab(cidx);
    app2.advance_diff_media();
    assert!(app2.git.combined.is_none());

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&repo);
}

#[test]
fn combined_svg_visual_scroll_hunks_sticky_header_and_background_svg_work() {
    let dir = sample_folder("media-diff-combined-svg-sticky");
    init_repo(&dir);
    let svg_file = dir.join("01_long.svg");
    let wav_file = dir.join("02_audio.wav");
    let txt_file = dir.join("03_tail.txt");

    let mut old_svg =
        String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\">\n");
    let mut new_svg =
        String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\">\n");
    for i in 0..80 {
        old_svg.push_str(&format!(
            "  <rect x=\"{}\" y=\"0\" width=\"1\" height=\"1\" fill=\"red\"/>\n",
            i % 60
        ));
        new_svg.push_str(&format!(
            "  <rect x=\"{}\" y=\"1\" width=\"1\" height=\"1\" fill=\"blue\"/>\n",
            (i + 1) % 60
        ));
    }
    old_svg.push_str("</svg>\n");
    new_svg.push_str("</svg>\n");

    std::fs::write(&svg_file, &old_svg).unwrap();
    std::fs::write(&wav_file, make_wav(2.0)).unwrap();
    let tail_old: String = (0..60).map(|i| format!("line {i}\n")).collect();
    let tail_new: String = (0..60).map(|i| format!("changed {i}\n")).collect();
    std::fs::write(&txt_file, &tail_old).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base"]);

    std::fs::write(&svg_file, &new_svg).unwrap();
    std::fs::write(&wav_file, make_wav(2.5)).unwrap();
    std::fs::write(&txt_file, &tail_new).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git();
        app.git.status.is_some()
    }));
    app.open_combined(None);
    assert!(wait_until(Duration::from_secs(4), || {
        app.poll_combined();
        app.combined_tab().is_some_and(|t| {
            t.sections.len() == 3 && t.sections.iter().all(|s| matches!(s.body, Body::Ready(_)))
        })
    }));
    paint(&mut app);

    let svg_idx = app
        .combined_tab()
        .unwrap()
        .sections
        .iter()
        .position(|s| s.path.ends_with("01_long.svg"))
        .unwrap();
    let wav_idx = app
        .combined_tab()
        .unwrap()
        .sections
        .iter()
        .position(|s| s.path.ends_with("02_audio.wav"))
        .unwrap();

    // 1. 滚到长 SVG 段中间后从吸顶段头切换至视觉对比：必须回滚到段头而非落到视口外。
    app.set_combined_scroll(45.0);
    app.toggle_combined_svg_visual(svg_idx);
    let head = app.combined_heads()[svg_idx];
    assert!(
        app.combined_scroll() <= head + 0.01,
        "scroll {} should snap to head {head}",
        app.combined_scroll()
    );
    paint(&mut app);

    // 2. 视觉模式 SVG 段在合并差异中不参与文本 hunk 导航（跳过至后续文本段），也不在概览标尺溢出。
    app.step_combined_change(true);
    assert_ne!(
        app.combined_tab().and_then(|t| t.current),
        Some(svg_idx),
        "step_combined_change should skip visual SVG section"
    );

    // 3. 激活合并音视频段后，将其滚到仅剩 <= 32px（被吸顶段头遮挡）时必须自动暂停。
    app.with_combined_section(wav_idx, |app| {
        app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::TogglePlay));
    });
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.diff
            .media
            .combined_player
            .as_ref()
            .is_some_and(|cp| !cp.loading)
    }));
    let starts = app.combined_starts();
    let lh = f64::from(app.fonts.line_height);
    // 让音视频段底边仅高于 body.y 约 12px（小于 32px 吸顶段头高度）。
    let almost_covered = (starts[wav_idx + 1] - 12.0 / lh).max(0.0);
    app.set_combined_scroll(almost_covered);
    paint(&mut app);
    assert!(
        !app.diff
            .media
            .combined_player
            .as_ref()
            .unwrap()
            .session
            .snapshot
            .playing,
        "combined AV covered by sticky header must auto-pause"
    );

    // 3b. 合并差异内嵌音视频失败后点击 Retry（经过 with_combined_section 临时换入）：必须重新启动播放而非销毁播放器。
    if let Some(cp) = &mut app.diff.media.combined_player {
        cp.loading = false;
        cp.transcoding = false;
        cp.failed = Some("transient decode error".to_owned());
        cp.offer_ffmpeg = false;
    }
    let wav_head = app.combined_heads()[wav_idx];
    app.set_combined_scroll(wav_head);
    paint(&mut app);
    app.with_combined_section(wav_idx, |app| {
        app.press_diff(DiffTarget::MediaRetryPlayer(RIGHT));
    });
    assert!(
        app.diff
            .media
            .combined_player
            .as_ref()
            .is_some_and(|cp| cp.failed.is_none()),
        "retrying combined AV player inside with_combined_section must not drop combined_player"
    );
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.diff
            .media
            .combined_player
            .as_ref()
            .is_some_and(|cp| !cp.loading && cp.failed.is_none())
    }));

    // 4. 分屏后台窗格中的 SVG 视觉差异仍能通过 advance_diff_media 触发后台光栅化。
    app.fetch_changes(&svg_file, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.file_path() == Some(svg_file.as_path()))
    }));
    let svg_doc_id = app.editor.active().unwrap().id;
    app.press_diff(DiffTarget::MediaVisualToggle);
    // 立即切到新分屏打开文本文件，使 SVG 视觉差异处于后台窗格。
    app.run_action(crate::keymap::Action::SplitRight);
    app.open_path(&txt_file);
    let bg_pane = app.background_panes()[0];
    app.with_pane(bg_pane, |app| app.advance_diff_media());
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.editor
            .document(svg_doc_id)
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| m.both_pictures().is_some())
    }));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn combined_diff_refreshes_after_lfs_pull_and_uses_media_identical_label() {
    let dir = sample_folder("media-diff-combined-lfs-pull");
    init_repo(&dir);
    let hero = dir.join("hero.png");
    let same = dir.join("same.png");
    let oid = "a".repeat(64);
    let pulled_png = make_png(24, 24, [10, 180, 90, 255]);
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {}\n",
        pulled_png.len()
    );
    std::fs::write(&hero, &pointer).unwrap();
    let same_png = make_png(16, 16, [80, 80, 200, 255]);
    std::fs::write(&same, &same_png).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base lfs pointer and image"]);

    // 工作区修改 `hero.png` 为新图片，同时只改 `same.png` 权限使两侧字节完全一致但仍在 git status 中。
    std::fs::write(&hero, make_png(48, 24, [220, 60, 40, 255])).unwrap();
    git(&dir, &["update-index", "--chmod=+x", "same.png"]);

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git();
        app.git.status.is_some()
    }));
    app.open_combined(None);
    assert!(wait_until(Duration::from_secs(4), || {
        app.poll_combined();
        app.combined_tab().is_some_and(|t| {
            t.sections.len() == 2 && t.sections.iter().all(|s| !matches!(s.body, Body::Waiting))
        })
    }));

    // 1. 拉取 LFS 实体前：`hero.png` 左侧为 `LfsPointer`，`same.png` 跳过提示使用通用「无差异」。
    {
        let tab = app.combined_tab().unwrap();
        let hero_sec = tab
            .sections
            .iter()
            .find(|s| s.path.ends_with("hero.png"))
            .unwrap();
        let Body::Ready(view) = &hero_sec.body else {
            panic!("expected hero.png to be Ready");
        };
        let media = view.media.as_ref().unwrap();
        assert!(matches!(
            media.sides[LEFT],
            MediaSideState::LfsPointer { .. }
        ));
        assert!(matches!(media.sides[RIGHT], MediaSideState::Image(_)));

        let same_sec = tab
            .sections
            .iter()
            .find(|s| s.path.ends_with("same.png"))
            .unwrap();
        let Body::Skipped(reason) = &same_sec.body else {
            panic!("expected identical same.png to be Skipped");
        };
        assert_eq!(reason, inlay_i18n::t!("editor-diff-identical"));
    }

    // 2. 模拟 `git lfs pull`：仅将实体写入 `.git/lfs/objects/`（工作区 `hero.png` 保持不动）。
    let lfs_obj = dir
        .join(".git")
        .join("lfs")
        .join("objects")
        .join(&oid[..2])
        .join(&oid[2..4])
        .join(&oid);
    std::fs::create_dir_all(lfs_obj.parent().unwrap()).unwrap();
    std::fs::write(&lfs_obj, &pulled_png).unwrap();

    // 刷新合并差异后，`hero.png` 左侧必须从 `LfsPointer` 更新为已解码 `Image`。
    app.refresh_combined();
    assert!(wait_until(Duration::from_secs(4), || {
        app.poll_combined();
        app.combined_tab().is_some_and(|t| {
            t.sections
                .iter()
                .find(|s| s.path.ends_with("hero.png"))
                .is_some_and(|s| match &s.body {
                    Body::Ready(view) => view
                        .media
                        .as_ref()
                        .is_some_and(|m| m.both_pictures().is_some()),
                    _ => false,
                })
        })
    }));
    let tab = app.combined_tab().unwrap();
    let hero_sec = tab
        .sections
        .iter()
        .find(|s| s.path.ends_with("hero.png"))
        .unwrap();
    let Body::Ready(view) = &hero_sec.body else {
        panic!("expected hero.png Ready after lfs pull");
    };
    let (old_pic, new_pic) = view.media.as_ref().unwrap().both_pictures().unwrap();
    assert_eq!((old_pic.width, old_pic.height), (24, 24));
    assert_eq!((new_pic.width, new_pic.height), (48, 24));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn combined_diff_recovers_from_failed_media_reuses_unchanged_side_and_skips_malformed_svg_retry() {
    use std::sync::Arc;

    let dir = sample_folder("media-diff-combined-failed-reuse");
    init_repo(&dir);
    let pic = dir.join("broken.png");
    let sound = dir.join("clip.wav");
    let svg = dir.join("bad.svg");

    let head_png = make_png(20, 20, [30, 120, 210, 255]);
    let fixed_png = make_png(36, 20, [210, 80, 40, 255]);
    std::fs::write(&pic, &head_png).unwrap();
    std::fs::write(&sound, make_wav(0.4)).unwrap();
    std::fs::write(
        &svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"><rect width=\"24\" height=\"24\" fill=\"#2a6\"/></svg>\n",
    )
    .unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base media"]);

    // 写入与修复后等长的损坏 PNG 字节、修改后的 WAV 与语法错误的 SVG。
    std::fs::write(&pic, vec![b'X'; fixed_png.len()]).unwrap();
    std::fs::write(&sound, make_wav(0.6)).unwrap();
    std::fs::write(&svg, "<svg><broken").unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git();
        app.git.status.is_some()
    }));
    app.open_combined(None);
    assert!(wait_until(Duration::from_secs(4), || {
        app.poll_combined();
        app.combined_tab().is_some_and(|t| {
            t.sections.len() == 3 && t.sections.iter().all(|s| !matches!(s.body, Body::Waiting))
        })
    }));

    // 将损坏的 SVG 切到视觉模式并等其光栅化失败（`MediaSideState::Failed`）。
    let svg_idx = app
        .combined_tab()
        .unwrap()
        .sections
        .iter()
        .position(|s| s.path.ends_with("bad.svg"))
        .unwrap();
    app.press_combined(CombinedHit::ToggleVisual(svg_idx));
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        let tab = app.combined_tab().unwrap();
        matches!(
            &tab.sections[svg_idx].body,
            Body::Ready(v) if v.media.as_ref().is_some_and(|m| matches!(m.sides[RIGHT], MediaSideState::Failed { .. }))
        )
    }));

    // 记录刷新前 `broken.png` 的左侧 `Arc<Picture>` 和 `clip.wav` 的左侧 `TempMedia` 路径。
    let (pic_left_before, wav_left_path_before) = {
        let tab = app.combined_tab().unwrap();
        let pic_sec = tab
            .sections
            .iter()
            .find(|s| s.path.ends_with("broken.png"))
            .unwrap();
        let Body::Ready(pic_view) = &pic_sec.body else {
            panic!("expected broken.png Ready");
        };
        let pic_media = pic_view.media.as_ref().unwrap();
        assert!(matches!(pic_media.sides[LEFT], MediaSideState::Image(_)));
        assert!(matches!(
            pic_media.sides[RIGHT],
            MediaSideState::Failed { .. }
        ));
        let left_arc = Arc::clone(pic_media.sides[LEFT].picture().unwrap());

        let wav_sec = tab
            .sections
            .iter()
            .find(|s| s.path.ends_with("clip.wav"))
            .unwrap();
        let Body::Ready(wav_view) = &wav_sec.body else {
            panic!("expected clip.wav Ready");
        };
        let MediaSideState::AudioVideo { media, .. } =
            &wav_view.media.as_ref().unwrap().sides[LEFT]
        else {
            panic!("expected clip.wav LEFT AudioVideo");
        };
        (left_arc, media.path().to_path_buf())
    };

    // 修复 `broken.png`（同时保持文件长度相同）并更新 `clip.wav` 工作区，触发合并差异刷新。
    let wav_v3 = make_wav(0.8);
    let wav_v3_len = wav_v3.len() as u64;
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&pic, &fixed_png).unwrap();
    std::fs::write(&sound, &wav_v3).unwrap();
    app.refresh_combined();

    // `broken.png` 应从 `Failed` 恢复为 `Image`，且 `clip.wav` 刷新到新版本。
    assert!(wait_until(Duration::from_secs(4), || {
        app.poll_combined();
        app.combined_tab().is_some_and(|t| {
            let pic_ok = t
                .sections
                .iter()
                .find(|s| s.path.ends_with("broken.png"))
                .is_some_and(|s| match &s.body {
                    Body::Ready(v) => v
                        .media
                        .as_ref()
                        .is_some_and(|m| m.both_pictures().is_some()),
                    _ => false,
                });
            let wav_ok = t
                .sections
                .iter()
                .find(|s| s.path.ends_with("clip.wav"))
                .is_some_and(|s| match &s.body {
                    Body::Ready(v) => v
                        .media
                        .as_ref()
                        .is_some_and(|m| m.sides[RIGHT].file_size() == Some(wav_v3_len)),
                    _ => false,
                });
            pic_ok && wav_ok
        })
    }));

    let tab = app.combined_tab().unwrap();
    let pic_sec = tab
        .sections
        .iter()
        .find(|s| s.path.ends_with("broken.png"))
        .unwrap();
    let Body::Ready(pic_view) = &pic_sec.body else {
        panic!("expected broken.png Ready after recovery");
    };
    let (old_pic, new_pic) = pic_view.media.as_ref().unwrap().both_pictures().unwrap();
    assert!(
        Arc::ptr_eq(old_pic, &pic_left_before),
        "unchanged LEFT picture must be reused via ReuseMedia::from_media"
    );
    assert_eq!((new_pic.width, new_pic.height), (36, 20));

    let wav_sec = tab
        .sections
        .iter()
        .find(|s| s.path.ends_with("clip.wav"))
        .unwrap();
    let Body::Ready(wav_view) = &wav_sec.body else {
        panic!("expected clip.wav Ready after refresh");
    };
    let MediaSideState::AudioVideo { media, .. } = &wav_view.media.as_ref().unwrap().sides[LEFT]
    else {
        panic!("expected clip.wav LEFT AudioVideo");
    };
    assert_eq!(
        media.path(),
        wav_left_path_before.as_path(),
        "unchanged LEFT AV TempMedia must be reused instead of re-extracted"
    );

    // 给语法错误的 SVG 写入哨兵标题：若 `refresh_combined` 误判其需要重比，`poll_combined` 会覆盖标题。
    if let Some(tab) = app.git.combined.as_mut()
        && let Body::Ready(svg_view) = &mut tab.sections[svg_idx].body
    {
        svg_view.old.title = "sentinel-no-retry".to_owned();
    }

    // 确认语法错误的 SVG 在再次 `refresh_combined` 时不会被标记为 stale 重新比较。
    app.refresh_combined();
    app.poll_combined();
    let Body::Ready(svg_view) = &app.combined_tab().unwrap().sections[svg_idx].body else {
        panic!("expected bad.svg Ready");
    };
    assert_eq!(
        svg_view.old.title, "sentinel-no-retry",
        "malformed SVG section must not be re-compared on refresh when unchanged"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
