//! 图片、SVG、LFS、远端加载与鼠标交互的媒体差异测试。

use super::*;

#[test]
fn image_diff_modes_alignment_zoom_and_added_deleted_work_end_to_end() {
    let dir = sample_folder("media-diff-image");
    init_repo(&dir);
    let icon = dir.join("icon.png");
    let removed = dir.join("removed.png");
    let added = dir.join("added.png");

    std::fs::write(&icon, make_png(40, 20, [220, 40, 40, 255])).unwrap();
    std::fs::write(&removed, make_png(30, 30, [40, 200, 40, 255])).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "initial images"]);

    // 修改尺寸和颜色、删除旧图、新增新图。
    std::fs::write(&icon, make_png(80, 60, [40, 80, 220, 200])).unwrap();
    std::fs::remove_file(&removed).unwrap();
    std::fs::write(&added, make_png(50, 50, [200, 180, 40, 255])).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.fetch_changes(&icon, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some()
    }));
    paint(&mut app);

    // 1. 验证默认并排模式与解码尺寸。
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        assert!(view.shows_visual_media());
        assert!(!view.is_identical());
        let media = view.media.as_ref().unwrap();
        assert_eq!(media.kind, MediaDiffKind::Image);
        assert_eq!(media.image_mode, ImageDiffMode::SideBySide);
        let (old_pic, new_pic) = media.both_pictures().unwrap();
        assert_eq!((old_pic.width, old_pic.height), (40, 20));
        assert_eq!((new_pic.width, new_pic.height), (80, 60));

        // 2. 验证尺寸不同时的共同画布同比例居中对齐数学。
        let stage = Rect::new(0.0, 0.0, 440.0, 340.0);
        let metrics =
            canvas_metrics(Some(old_pic), Some(new_pic), stage, IMAGE_DIFF_MARGIN).unwrap();
        let vp = ImageDiffViewport::default();
        let (canvas, px_scale) = vp.canvas_rect(metrics, stage, IMAGE_DIFF_MARGIN);
        let old_rect = ImageDiffViewport::place_picture_in_canvas(old_pic, canvas, px_scale);
        let new_rect = ImageDiffViewport::place_picture_in_canvas(new_pic, canvas, px_scale);
        // 新图是旧图宽度的 2 倍、高度的 3 倍，按相同缩放比例绘制。
        assert!((new_rect.w / old_rect.w - 2.0).abs() < 0.02);
        assert!((new_rect.h / old_rect.h - 3.0).abs() < 0.02);
        // 两者中心完全重合于共同画布中心。
        let old_cx = old_rect.x + old_rect.w * 0.5;
        let new_cx = new_rect.x + new_rect.w * 0.5;
        let old_cy = old_rect.y + old_rect.h * 0.5;
        let new_cy = new_rect.y + new_rect.h * 0.5;
        assert!((old_cx - new_cx).abs() < 0.01);
        assert!((old_cy - new_cy).abs() < 0.01);
    }

    // 3. 顶栏切换至卷帘与叠图模式，并验证句柄与滑块命中区。
    app.press_diff(DiffTarget::ImageMode(ImageDiffMode::Swipe));
    paint(&mut app);
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::ImageSwipeHandle)
    );
    app.set_diff_swipe(0.25);
    assert!(
        (app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .media
            .as_ref()
            .unwrap()
            .swipe
            - 0.25)
            .abs()
            < 0.001
    );

    app.press_diff(DiffTarget::ImageMode(ImageDiffMode::Overlay));
    paint(&mut app);
    assert!(
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::ImageOverlaySlider)
    );
    app.set_diff_overlay_opacity(0.8);
    assert!(
        (app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .media
            .as_ref()
            .unwrap()
            .overlay_opacity
            - 0.8)
            .abs()
            < 0.001
    );

    // 4. 联动缩放与重置。
    assert!(app.zoom_diff_image(Some(true), None));
    assert!(app.diff.media.viewport.zoom > 1.0);
    app.press_diff(DiffTarget::ImageZoomReset);
    assert!((app.diff.media.viewport.zoom - 1.0).abs() < 0.001);

    // 5. 新增图片：仅展示右侧，顶栏不出现卷帘/叠图按钮。
    app.fetch_changes(&added, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.repo_path.as_deref() == Some(added.as_path()))
    }));
    paint(&mut app);
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        let media = view.media.as_ref().unwrap();
        assert_eq!(media.single_side(), Some(RIGHT));
        assert!(
            !app.hits
                .diff
                .iter()
                .any(|(_, t)| matches!(t, DiffTarget::ImageMode(_)))
        );
    }

    // 6. 删除图片：仅展示左侧。
    app.fetch_changes(&removed, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.repo_path.as_deref() == Some(removed.as_path()))
    }));
    paint(&mut app);
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        assert_eq!(view.media.as_ref().unwrap().single_side(), Some(LEFT));
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn svg_defaults_to_source_diff_and_toggles_to_visual_diff() {
    let dir = sample_folder("media-diff-svg");
    init_repo(&dir);
    let logo = dir.join("logo.svg");
    std::fs::write(
        &logo,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\"><rect width=\"64\" height=\"64\" fill=\"red\"/></svg>\n",
    )
    .unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "add svg"]);

    std::fs::write(
        &logo,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"96\" height=\"64\"><circle cx=\"48\" cy=\"32\" r=\"28\" fill=\"blue\"/></svg>\n",
    )
    .unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.fetch_changes(&logo, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some()
    }));
    paint(&mut app);

    // 默认显示源码差异，保留文本 hunk 与右侧可编辑路径，顶栏有切换按钮。
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        assert!(view.is_svg());
        assert!(!view.shows_visual_media());
        assert!(!view.hunks.is_empty());
        assert!(view.new.path.is_some());
        assert!(
            app.hits
                .diff
                .iter()
                .any(|(_, t)| *t == DiffTarget::MediaVisualToggle)
        );
    }

    // 切换到视觉对比，等待后台 SVG 光栅化完成。
    app.press_diff(DiffTarget::MediaVisualToggle);
    assert!(wait_until(Duration::from_secs(3), || {
        app.advance_diff_media();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| m.both_pictures().is_some())
    }));
    paint(&mut app);
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        assert!(view.shows_visual_media());
        let (old_pic, new_pic) = view.media.as_ref().unwrap().both_pictures().unwrap();
        assert_eq!(old_pic.format, "SVG");
        assert_eq!((old_pic.width, old_pic.height), (64, 64));
        assert_eq!((new_pic.width, new_pic.height), (96, 64));
    }

    // 一键切回源码差异。
    app.press_diff(DiffTarget::MediaVisualToggle);
    assert!(
        !app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .shows_visual_media()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lfs_pointer_detection_and_file_compare_and_cli_diff_work() {
    let dir = sample_folder("media-diff-lfs-and-compare");
    init_repo(&dir);

    // 1. 构造未拉取的 Git LFS 指针与已拉取的 LFS 实体。
    let missing_oid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let missing_ptr = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{missing_oid}\nsize 98765432\n"
    );
    let lfs_img = dir.join("lfs_missing.png");
    std::fs::write(&lfs_img, &missing_ptr).unwrap();

    let fetched_oid = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let fetched_ptr =
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{fetched_oid}\nsize 256\n");
    let lfs_ok = dir.join("lfs_ok.png");
    std::fs::write(&lfs_ok, &fetched_ptr).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "lfs pointers"]);

    // 修改工作区版本，触发差异。
    let new_oid = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    std::fs::write(
        &lfs_img,
        format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{new_oid}\nsize 123456789\n"
        ),
    )
    .unwrap();

    // 在 .git/lfs/objects/bb/bb/<fetched_oid> 放入真实 PNG，并修改工作区为另一张真实 PNG。
    let obj_dir = dir.join(".git/lfs/objects/bb/bb");
    std::fs::create_dir_all(&obj_dir).unwrap();
    std::fs::write(
        obj_dir.join(fetched_oid),
        make_png(32, 32, [10, 200, 10, 255]),
    )
    .unwrap();
    std::fs::write(&lfs_ok, make_png(48, 32, [200, 10, 200, 255])).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);

    // 未拉取的 LFS 指针给出明确的 LfsPointer 状态。
    app.fetch_changes(&lfs_img, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some()
    }));
    paint(&mut app);
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        let media = view.media.as_ref().unwrap();
        assert!(matches!(
            media.sides[LEFT],
            MediaSideState::LfsPointer {
                size: 98_765_432,
                ..
            }
        ));
        assert!(matches!(
            media.sides[RIGHT],
            MediaSideState::LfsPointer {
                size: 123_456_789,
                ..
            }
        ));
    }

    // 已拉取的 LFS 实体自动解码为图片。
    app.fetch_changes(&lfs_ok, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.repo_path.as_deref() == Some(lfs_ok.as_path()))
    }));
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        let (old_pic, new_pic) = view.media.as_ref().unwrap().both_pictures().unwrap();
        assert_eq!((old_pic.width, old_pic.height), (32, 32));
        assert_eq!((new_pic.width, new_pic.height), (48, 32));
    }

    // 2. 文件两两比较与命令行 `--diff`：比较两张不同 PNG，以及相同 PNG。
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, make_png(24, 24, [255, 0, 0, 255])).unwrap();
    std::fs::write(&b, make_png(48, 24, [0, 0, 255, 255])).unwrap();

    app.compare_files(&a, &b);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_file_compares();
        app.editor
            .active()
            .is_some_and(|d| d.title.as_deref() == Some("a.png ↔ b.png"))
    }));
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
            .both_pictures()
            .is_some()
    );

    // 命令行 `--diff` 比较相同图片时照常打开并标记 is_identical。
    app.open_diffs(&[Diff {
        left: a.clone(),
        right: a.clone(),
    }]);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_file_compares();
        app.editor
            .active()
            .is_some_and(|d| d.title.as_deref() == Some("a.png ↔ a.png"))
    }));
    assert!(
        app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .is_identical()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remote_image_diff_defers_until_user_clicks_download() {
    let _guard = remote_test();
    let dir = sample_folder("media-diff-remote").canonicalize().unwrap();
    let a = dir.join("left.png");
    let b = dir.join("right.png");
    std::fs::write(&a, make_png(32, 32, [20, 120, 220, 255])).unwrap();
    std::fs::write(&b, make_png(64, 32, [220, 120, 20, 255])).unwrap();

    let target = loopback("media-diff-remote-host");
    let remote_root = inlay_backend::virtual_path(&target, dir.as_os_str().as_encoded_bytes());
    let ra = remote_root.join("left.png");
    let rb = remote_root.join("right.png");

    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app.open_folder(&remote_root);
    app.compare_files(&ra, &rb);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_file_compares();
        app.editor
            .active()
            .is_some_and(|d| d.title.as_deref() == Some("left.png ↔ right.png"))
    }));
    paint(&mut app);

    // 远端图片不自动下载，先展示体积与下载按钮。
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        let media = view.media.as_ref().unwrap();
        assert!(matches!(
            media.sides[LEFT],
            MediaSideState::NeedsFetch { remote: true, .. }
        ));
        assert!(matches!(
            media.sides[RIGHT],
            MediaSideState::NeedsFetch { remote: true, .. }
        ));
    }

    // 点击下载左右两侧后流式落盘并解码。
    app.press_diff(DiffTarget::MediaFetch(LEFT));
    app.press_diff(DiffTarget::MediaFetch(RIGHT));
    assert!(wait_until(Duration::from_secs(4), || {
        app.poll_diff_media();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| m.both_pictures().is_some())
    }));
    let view = app.editor.active().unwrap().diff.as_deref().unwrap();
    let (old_pic, new_pic) = view.media.as_ref().unwrap().both_pictures().unwrap();
    assert_eq!((old_pic.width, old_pic.height), (32, 32));
    assert_eq!((new_pic.width, new_pic.height), (64, 32));

    drop(app);
    inlay_backend::remote::disconnect(&target);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn git_log_commit_diff_handles_images_and_svg_in_same_commit() {
    let dir = sample_folder("media-diff-log");
    init_repo(&dir);
    let png_path = dir.join("banner.png");
    let svg_path = dir.join("badge.svg");
    let txt_path = dir.join("readme.txt");

    std::fs::write(&png_path, make_png(20, 20, [10, 10, 10, 255])).unwrap();
    std::fs::write(
        &svg_path,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"></svg>\n",
    )
    .unwrap();
    std::fs::write(&txt_path, "v1\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "v1"]);
    let c1 = git(&dir, &["rev-parse", "HEAD"]);

    std::fs::write(&png_path, make_png(40, 20, [250, 250, 250, 255])).unwrap();
    std::fs::write(
        &svg_path,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\"/></svg>\n",
    )
    .unwrap();
    std::fs::write(&txt_path, "v2\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "v2"]);
    let c2 = git(&dir, &["rev-parse", "HEAD"]);

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git();
        app.git.tool.get().is_some()
    }));
    let git_tool = app.git.tool.get().unwrap();
    let cancel = inlay_editor::format::Cancel::default();
    let files = git_tool
        .commit_files(&dir, Some(&c1), &c2, &cancel)
        .unwrap();
    let mut results = Vec::new();
    crate::app::git::log::commit_diffs(
        &git_tool,
        &dir,
        (Some(&c1), &c2),
        &files,
        &cancel,
        |file, res| {
            results.push((file.path.clone(), res));
        },
    );
    assert_eq!(results.len(), 3);
    for (path, res) in results {
        let view = res.unwrap();
        if path.ends_with("banner.png") {
            let (old_p, new_p) = view.media.as_ref().unwrap().both_pictures().unwrap();
            assert_eq!((old_p.width, old_p.height), (20, 20));
            assert_eq!((new_p.width, new_p.height), (40, 20));
        } else if path.ends_with("badge.svg") {
            assert!(view.is_svg());
            assert!(!view.shows_visual_media());
            assert!(!view.hunks.is_empty());
        } else {
            assert!(view.media.is_none());
            assert!(!view.hunks.is_empty());
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn malformed_svg_visual_fallback_and_log_local_diff_work() {
    let dir = sample_folder("media-diff-malformed-svg-and-local");
    init_repo(&dir);
    let broken_svg = dir.join("broken.svg");
    let photo = dir.join("photo.png");

    std::fs::write(
        &broken_svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\"><rect width=\"32\" height=\"32\" fill=\"green\"/></svg>\n",
    )
    .unwrap();
    std::fs::write(&photo, make_png(24, 24, [10, 120, 200, 255])).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "v1"]);
    let rev = git(&dir, &["rev-parse", "HEAD"]);

    // 工作区写入损坏的 SVG XML 与修改后的位图。
    std::fs::write(&broken_svg, "<svg><unclosed").unwrap();
    std::fs::write(&photo, make_png(48, 24, [220, 100, 30, 255])).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.fetch_changes(&broken_svg, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some()
    }));

    // 默认仍在源码差异模式且保留文本 hunk。
    assert!(
        !app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .shows_visual_media()
    );

    // 切到视觉对比：左侧正常解码为 SVG 图片，右侧安全落入 Failed 状态不崩溃。
    app.press_diff(DiffTarget::MediaVisualToggle);
    assert!(wait_until(Duration::from_secs(3), || {
        app.advance_diff_media();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| {
                matches!(m.sides[LEFT], MediaSideState::Image(_))
                    && matches!(m.sides[RIGHT], MediaSideState::Failed { .. })
            })
    }));
    paint(&mut app);

    // 切回源码差异仍可继续编辑/查看文本。
    app.press_diff(DiffTarget::MediaVisualToggle);
    assert!(
        !app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .shows_visual_media()
    );

    // Git 日志的「与工作区比较」(local_diff) 同样支持位图视觉差异。
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git();
        app.git.tool.get().is_some()
    }));
    let git_tool = app.git.tool.get().unwrap();
    let local_view = crate::app::git::log::local_diff(&git_tool, &dir, &rev, &photo).unwrap();
    assert!(local_view.shows_visual_media());
    let (old_p, new_p) = local_view.media.as_ref().unwrap().both_pictures().unwrap();
    assert_eq!((old_p.width, old_p.height), (24, 24));
    assert_eq!((new_p.width, new_p.height), (48, 24));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn render_cache_overlay_alpha_and_fetch_cancel_work_cleanly() {
    use std::sync::Arc;

    // 1. 验证叠图透明像素的 alpha 调制精确性及缓存命中。
    let mut cache = crate::app::diff::media::ImageDiffRenderCache::default();
    let pic =
        Arc::new(inlay_preview::image::load_bytes(&make_png(4, 4, [200, 100, 50, 200])).unwrap());
    // 放大位图直接沿用原始分辨率（不产生 2560×2560 的主线程重采样开销）。
    let enlarged = cache.scaled_for(&pic, 128, 128);
    assert_eq!((enlarged.width, enlarged.height), (4, 4));
    let half = cache.overlay_for(&enlarged, 0.5);
    assert_eq!((half.width, half.height), (4, 4));
    // 原始 RGB 不变（非预乘 RGBA），alpha = round(200 * 128 / 255) = 100。
    assert_eq!(&half.rgba[0..4], &[200, 100, 50, 100]);

    // 2. 验证远端提取取消后干净回退到 NeedsFetch，且关闭标签后孤立任务会被清理。
    let _guard = remote_test();
    let dir = sample_folder("media-diff-cancel").canonicalize().unwrap();
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    std::fs::write(&a, make_png(20, 20, [255, 0, 0, 255])).unwrap();
    std::fs::write(&b, make_png(20, 20, [0, 255, 0, 255])).unwrap();
    let target = loopback("media-diff-cancel-host");
    let remote_root = inlay_backend::virtual_path(&target, dir.as_os_str().as_encoded_bytes());
    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app.open_folder(&remote_root);
    app.compare_files(&remote_root.join("a.png"), &remote_root.join("b.png"));
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_file_compares();
        app.editor
            .active()
            .is_some_and(|d| d.title.as_deref() == Some("a.png ↔ b.png"))
    }));
    app.press_diff(DiffTarget::MediaFetch(LEFT));
    app.press_diff(DiffTarget::MediaCancelFetch(LEFT));
    assert!(matches!(
        app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .media
            .as_ref()
            .unwrap()
            .sides[LEFT],
        MediaSideState::NeedsFetch { remote: true, .. }
    ));

    // 再次发起下载后立即关闭标签，advance_diff_media 应清理并取消孤立任务。
    app.press_diff(DiffTarget::MediaFetch(RIGHT));
    let tab_idx = app.editor.active.unwrap();
    app.close_tab(tab_idx);
    app.advance_diff_media();
    drop(app);
    inlay_backend::remote::disconnect(&target);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn standalone_image_mouse_drags_overlay_stage_and_side_by_side_anchor_work() {
    use winit::event::MouseButton;

    let dir = sample_folder("media-diff-standalone-drag");
    init_repo(&dir);
    let pic = dir.join("banner.png");
    std::fs::write(&pic, make_png(80, 60, [200, 40, 40, 255])).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "init"]);
    std::fs::write(&pic, make_png(160, 120, [40, 80, 220, 255])).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.fetch_changes(&pic, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some()
    }));
    paint(&mut app);

    // 1. Side-by-Side 弹簧缩放动画：在右栏锚点缩放时，右栏画布不能被左栏绝对坐标挤压到极限边缘。
    let left_pane = app.diff.media.last_panes[LEFT];
    let right_pane = app.diff.media.last_panes[RIGHT];
    assert!(right_pane.x > left_pane.right());
    let right_anchor = (
        right_pane.x + right_pane.w * 0.5,
        right_pane.y + right_pane.h * 0.5,
    );
    app.zoom_diff_image(Some(true), Some(right_anchor));
    app.zoom_diff_image(Some(true), Some(right_anchor));
    app.zoom_diff_image(Some(true), Some(right_anchor));
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        let media = view.media.as_ref().unwrap();
        let (l_pic, r_pic) = media.both_pictures().unwrap();
        let metrics =
            canvas_metrics(Some(l_pic), Some(r_pic), left_pane, IMAGE_DIFF_MARGIN).unwrap();
        let (l_canvas, _) =
            app.diff
                .media
                .viewport
                .canvas_rect(metrics, left_pane, IMAGE_DIFF_MARGIN);
        let (r_canvas, _) =
            app.diff
                .media
                .viewport
                .canvas_rect(metrics, right_pane, IMAGE_DIFF_MARGIN);
        // 左右两栏画布相对各自栏左上角的偏移必须一致（不能被绝对坐标夹紧）。
        let l_rel_x = l_canvas.x - left_pane.x;
        let r_rel_x = r_canvas.x - right_pane.x;
        assert!(
            (l_rel_x - r_rel_x).abs() < 1.5,
            "left rel_x={l_rel_x} vs right rel_x={r_rel_x}"
        );
    }

    // 2. 放大后走真实鼠标拖拽平移（DiffImagePan）。
    for _ in 0..4 {
        app.zoom_diff_image(Some(true), None);
    }
    paint(&mut app);
    assert!(app.diff_image_pannable());
    let before_scroll = app.diff.media.viewport.scroll;
    let drag_start = (
        left_pane.x + left_pane.w * 0.5,
        left_pane.y + left_pane.h * 0.5,
    );
    app.on_mouse_move(drag_start.0, drag_start.1);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(drag_start.0 - 40.0, drag_start.1 - 30.0);
    app.on_mouse_up(MouseButton::Left);
    assert_ne!(app.diff.media.viewport.scroll, before_scroll);

    // 3. 独立差异卷帘模式真实鼠标拖拽分割线把手。
    app.press_diff(DiffTarget::ImageMode(ImageDiffMode::Swipe));
    paint(&mut app);
    let handle = app
        .hits
        .diff
        .iter()
        .find(|(_, t)| *t == DiffTarget::ImageSwipeHandle)
        .map(|(r, _)| *r)
        .expect("standalone swipe handle");
    let hx = handle.x + handle.w * 0.5;
    let hy = handle.y + handle.h * 0.5;
    app.on_mouse_move(hx, hy);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(hx + 45.0, hy);
    app.on_mouse_up(MouseButton::Left);
    let swipe = app
        .editor
        .active()
        .unwrap()
        .diff
        .as_deref()
        .unwrap()
        .media
        .as_ref()
        .unwrap()
        .swipe;
    assert!(swipe > 0.55, "expected swipe > 0.55, got {swipe}");

    // 4. 独立差异叠图模式：真实鼠标拖拽透明度滑块，且舞台扣除 OVERLAY_STRIP_H 与视图完全一致。
    app.press_diff(DiffTarget::ImageMode(ImageDiffMode::Overlay));
    paint(&mut app);
    {
        let view = app.editor.active().unwrap().diff.as_deref().unwrap();
        let body = app.diff_parts(view).body;
        let stage =
            crate::app::diff::media::standalone_image_stage(body, view.media.as_ref().unwrap());
        assert!(
            (stage.y - (body.y + crate::app::diff::media::OVERLAY_STRIP_H)).abs() < 0.01,
            "overlay stage should subtract OVERLAY_STRIP_H"
        );
    }
    let slider = app
        .hits
        .diff
        .iter()
        .find(|(_, t)| *t == DiffTarget::ImageOverlaySlider)
        .map(|(r, _)| *r)
        .expect("standalone overlay slider");
    let sx = slider.x + slider.w * 0.85;
    let sy = slider.y + slider.h * 0.5;
    app.on_mouse_move(sx, sy);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(slider.x + slider.w * 0.2, sy);
    app.on_mouse_up(MouseButton::Left);
    let opacity = app
        .editor
        .active()
        .unwrap()
        .diff
        .as_deref()
        .unwrap()
        .media
        .as_ref()
        .unwrap()
        .overlay_opacity;
    assert!(opacity < 0.35, "expected opacity < 0.35, got {opacity}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_slot_reset_svg_refresh_inherit_renamed_media_and_split_pane_isolation() {
    use inlay_editor::git::{Change, CommitFile};

    let dir = sample_folder("media-diff-lifecycle-split");
    init_repo(&dir);
    let a = dir.join("a.png");
    let b = dir.join("b.png");
    let svg_file = dir.join("icon.svg");
    let logo_png = dir.join("logo.png");
    let wav = dir.join("tone.wav");

    std::fs::write(&a, make_png(30, 30, [255, 0, 0, 255])).unwrap();
    std::fs::write(&b, make_png(40, 40, [0, 255, 0, 255])).unwrap();
    std::fs::write(
        &svg_file,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\"><rect width=\"32\" height=\"32\" fill=\"red\"/></svg>\n",
    )
    .unwrap();
    std::fs::write(&logo_png, make_png(24, 24, [10, 20, 200, 255])).unwrap();
    std::fs::write(&wav, make_wav(1.5)).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "base"]);

    // 1. 提交重命名 `logo.png -> logo.svg`：必须识别为图片视觉差异而非二进制文本报错。
    let logo_svg = dir.join("logo.svg");
    std::fs::remove_file(&logo_png).unwrap();
    std::fs::write(
        &logo_svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"><circle cx=\"12\" cy=\"12\" r=\"10\" fill=\"green\"/></svg>\n",
    )
    .unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-m", "rename png to svg"]);
    let new_oid = git(&dir, &["rev-parse", "HEAD"]);
    let old_oid = git(&dir, &["rev-parse", "HEAD~1"]);

    let git_tool = inlay_editor::git::Git::find(&inlay_editor::shell::Shell::default()).unwrap();
    let renamed = CommitFile {
        path: logo_svg.clone(),
        from: Some(logo_png.clone()),
        change: Change::Renamed,
        lines: None,
    };
    let renamed_view =
        crate::app::git::log::commit_diff(&git_tool, &dir, Some(&old_oid), &new_oid, &renamed)
            .expect("renamed png->svg commit diff should succeed");
    assert!(renamed_view.shows_visual_media());
    let rm = renamed_view.media.as_ref().unwrap();
    assert_eq!(rm.kind, MediaDiffKind::Image);
    assert!(rm.both_pictures().is_some());

    // 2. 预览槽切换文件（复用同一 DocumentId）：必须重置缩放，不能泄漏到新图片。
    std::fs::write(&a, make_png(60, 60, [255, 80, 0, 255])).unwrap();
    std::fs::write(&b, make_png(80, 80, [0, 80, 255, 255])).unwrap();
    std::fs::write(
        &svg_file,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><circle cx=\"24\" cy=\"24\" r=\"20\" fill=\"blue\"/></svg>\n",
    )
    .unwrap();
    std::fs::write(&wav, make_wav(2.0)).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.git.preview_seq += 1;
    let seq1 = app.git.preview_seq;
    app.fetch_changes(&a, DiffOpenTarget::Preview(seq1));
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.file_path() == Some(a.as_path()))
    }));
    paint(&mut app);
    let preview_doc_id = app.editor.active().unwrap().id;
    app.zoom_diff_image(Some(true), None);
    app.zoom_diff_image(Some(true), None);
    assert!(app.diff.media.viewport.zoom > 1.0);

    app.git.preview_seq += 1;
    let seq2 = app.git.preview_seq;
    app.fetch_changes(&b, DiffOpenTarget::Preview(seq2));
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.file_path() == Some(b.as_path()))
    }));
    assert_eq!(app.editor.active().unwrap().id, preview_doc_id);
    app.advance_diff_media();
    assert!(
        (app.diff.media.viewport.zoom - 1.0).abs() < 0.001,
        "viewport zoom should reset on preview slot file switch"
    );

    // 3. SVG 视觉对比原地刷新（Target::Refresh）：MediaDiff::inherit 必须保留已光栅化的 Image。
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
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.editor
            .document(svg_doc_id)
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| m.visual && m.both_pictures().is_some())
    }));
    app.fetch_changes(&svg_file, DiffOpenTarget::Refresh(svg_doc_id));
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        true
    }));
    // 立即检查：无需再次等待光栅化，inherit 已直接保留视觉模式和两侧图片。
    let svg_media = app
        .editor
        .document(svg_doc_id)
        .unwrap()
        .diff
        .as_deref()
        .unwrap()
        .media
        .as_ref()
        .unwrap();
    assert!(svg_media.visual);
    assert!(svg_media.both_pictures().is_some());

    // 4. 分屏隔离：前台放大图片差异 A 时，后台窗格的图片差异 B 不会显示前台缩放按钮也不会篡改前台视口。
    app.fetch_changes(&a, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.file_path() == Some(a.as_path()))
    }));
    app.run_action(crate::keymap::Action::SplitRight);
    app.fetch_changes(&b, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.file_path() == Some(b.as_path()))
    }));
    paint(&mut app);
    app.zoom_diff_image(Some(true), None);
    let fg_zoom = app.diff.media.viewport.zoom;
    assert!(fg_zoom > 1.0);
    let bg_pane = app.background_panes()[0];
    let bg_has_zoom_reset = app.with_pane(bg_pane, |app| {
        let body = app
            .diff_parts(app.editor.active().unwrap().diff.as_deref().unwrap())
            .body;
        assert!(!app.diff_image_at(body.x + 10.0, body.y + 10.0));
        app.hits
            .diff
            .iter()
            .any(|(_, t)| *t == DiffTarget::ImageZoomReset)
    });
    assert!(!bg_has_zoom_reset);
    assert!((app.diff.media.viewport.zoom - fg_zoom).abs() < 0.001);

    // 5. 同步播放开启时必须同步倍速（rate）与循环（looping）到两侧。
    app.fetch_changes(&wav, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.file_path() == Some(wav.as_path()))
    }));
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .is_some_and(|p| p.is_ready())
            && app.diff.media.players.sides[RIGHT]
                .as_ref()
                .is_some_and(|p| p.is_ready())
    }));
    app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::Speed));
    app.press_diff(DiffTarget::MediaControl(RIGHT, MediaControl::Loop));
    let right_rate = app.diff.media.players.sides[RIGHT]
        .as_ref()
        .unwrap()
        .session
        .rate;
    let right_loop = app.diff.media.players.sides[RIGHT]
        .as_ref()
        .unwrap()
        .session
        .looping;
    assert!(right_rate > 1.0);
    assert!(right_loop);
    app.press_diff(DiffTarget::MediaSyncToggle);
    assert!(
        (app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .rate
            - right_rate)
            .abs()
            < 0.01
    );
    assert_eq!(
        app.diff.media.players.sides[LEFT]
            .as_ref()
            .unwrap()
            .session
            .looping,
        right_loop
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn root_commit_svg_visual_compare_renders_single_side_without_left_error() {
    let dir = sample_folder("media-diff-root-svg");
    init_repo(&dir);
    let svg_path = dir.join("logo.svg");
    std::fs::write(
        &svg_path,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"32\"><rect width=\"48\" height=\"32\" fill=\"#2a6\"/></svg>\n",
    )
    .unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "root svg"]);
    let root_oid = git(&dir, &["rev-parse", "HEAD"]);

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git();
        app.git.tool.get().is_some()
    }));
    let git_tool = app.git.tool.get().unwrap();
    let cancel = inlay_editor::format::Cancel::default();
    let files = git_tool
        .commit_files(&dir, None, &root_oid, &cancel)
        .unwrap();
    let svg_file = files
        .iter()
        .find(|f| f.path.ends_with("logo.svg"))
        .expect("logo.svg in root commit");
    let view = crate::app::git::log::commit_diff(&git_tool, &dir, None, &root_oid, svg_file)
        .expect("root commit svg diff");
    {
        let media = view.media.as_ref().expect("svg media attached");
        assert_eq!(media.kind, MediaDiffKind::Svg);
        assert!(matches!(media.sides[LEFT], MediaSideState::Absent));
        assert_eq!(media.signatures[LEFT].as_deref(), Some("absent"));
        assert_eq!(media.single_side(), Some(RIGHT));
    }

    // 切入视觉对比模式并推进后台 SVG 光栅化：左侧保持 `Absent`（不报解析错误），右侧完成渲染。
    app.press_new_tab();
    app.editor.active_mut().unwrap().diff = Some(Box::new(view));
    app.press_diff(DiffTarget::MediaVisualToggle);
    app.advance_diff_media();
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_diff_media();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| matches!(m.sides[RIGHT], MediaSideState::Image(_)))
    }));
    paint(&mut app);
    let media = app
        .editor
        .active()
        .unwrap()
        .diff
        .as_deref()
        .unwrap()
        .media
        .as_ref()
        .unwrap();
    assert!(matches!(media.sides[LEFT], MediaSideState::Absent));
    assert_eq!(media.single_side(), Some(RIGHT));
    let pic = media.sides[RIGHT].picture().unwrap();
    assert_eq!((pic.width, pic.height), (48, 32));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn target_refresh_detects_identical_when_worktree_image_reverts_to_head() {
    let dir = sample_folder("media-diff-refresh-revert");
    init_repo(&dir);
    let pic = dir.join("avatar.png");
    let head_png = make_png(32, 32, [210, 40, 40, 255]);
    let edited_png = make_png(48, 32, [40, 90, 210, 255]);
    std::fs::write(&pic, &head_png).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "head png"]);
    std::fs::write(&pic, &edited_png).unwrap();

    let mut app = app_with(&dir, false);
    app.settings_toggle(Setting::GitModule);
    app.fetch_changes(&pic, DiffOpenTarget::Open);
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| m.both_pictures().is_some())
    }));
    assert!(
        !app.editor
            .active()
            .unwrap()
            .diff
            .as_deref()
            .unwrap()
            .is_identical()
    );

    // 将工作区图片还原回与 HEAD 完全相同的字节并触发 `Target::Refresh`：
    // 即使 `LEFT` 走了 `ReuseMedia` 复用通道（未重新读 blob 字节），也应准确识别为无差异。
    let doc_id = app.editor.active().unwrap().id;
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&pic, &head_png).unwrap();
    app.fetch_changes(&pic, DiffOpenTarget::Refresh(doc_id));
    assert!(wait_until(Duration::from_secs(3), || {
        app.poll_git_content();
        app.editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .is_some_and(|v| v.is_identical())
    }));

    let _ = std::fs::remove_dir_all(&dir);
}
