//! 图片与 SVG 预览的测试：缩放、拖动和分栏预览。

use super::*;

#[test]
fn split_sides_scroll_together() {
    // 文档足够长，两侧都能滚动。
    let dir = sample_folder("md-sync");
    let path = dir.join("LONG.md");
    let text: String = (0..60)
        .map(|i| format!("## 第 {i} 节\n\n第 {i} 节的正文。\n\n"))
        .collect();
    std::fs::write(&path, text).unwrap();
    let mut app = app_with(&path, false);
    paint(&mut app);
    app.set_preview_mode(PreviewMode::Split);
    settle(&mut app);
    let heading_y = |app: &App, i: usize| {
        crate::app::preview::markdown::laid::anchor_top(app, &format!("第-{i}-节")).unwrap()
    };

    // 左侧滚到第 20 节的标题（第 80 行）：右侧的第 20 节也到达顶部。
    app.editor.active_mut().unwrap().scroll_line = 80.0;
    paint(&mut app);
    // 差值来自预览顶部的留白。
    let pad = app.preview.markdown.scroll() - heading_y(&app, 20);
    assert!((19.0..=33.0).contains(&pad), "{pad}");

    // 右侧滚到第 22 节：左侧同步到第 88 行。
    let target = heading_y(&app, 22) + pad;
    app.scroll_markdown(app.preview.markdown.scroll() - target);
    paint(&mut app);
    let line = app.editor.active().unwrap().scroll_line;
    assert!((line - 88.0).abs() < 0.5, "{line}");
    // 左侧没有再次滚动，右侧也不会被恢复到对齐位置。
    assert!((app.preview.markdown.scroll() - target).abs() < 1.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remote_images_need_explicit_permission_even_when_cached() {
    use crate::app::preview::markdown::{ImageSlot, image_path};
    use crate::layout::Setting;

    // 一个不会联网的地址：先将已下载的文件放入缓存，预览直接读取缓存。
    let url = format!("https://example.invalid/{}/badge", std::process::id());
    let cached = image_path(None, &url, true).unwrap();
    assert_eq!(image_path(None, &url, false), None);
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, LOGO).unwrap();

    let dir = sample_folder("md-remote");
    let path = dir.join("README.md");
    std::fs::write(&path, format!("![徽章]({url})\n")).unwrap();
    let mut app = app_with(&path, false);
    paint(&mut app);
    app.set_preview_mode(PreviewMode::Preview);
    settle(&mut app);
    assert_eq!(app.config.markdown_remote_images, None);
    assert!(app.preview.markdown.images.is_empty());
    let laid = app.preview.markdown.layout.as_ref().unwrap();
    assert_eq!(laid.text(0, laid.chars()), "徽章\n");

    app.settings_toggle(Setting::RemoteImages);
    assert_eq!(app.config.markdown_remote_images, Some(true));
    settle(&mut app);
    assert!(matches!(
        app.preview.markdown.images.get(&cached),
        Some(ImageSlot::Ready { pixels, .. }) if !pixels.is_empty()
    ));
    assert_eq!(app.preview.markdown.layout.as_ref().unwrap().chars(), 0);

    // 关闭联网：显示替代文字。
    app.settings_toggle(Setting::RemoteImages);
    assert_eq!(app.config.markdown_remote_images, Some(false));
    settle(&mut app);
    assert!(app.preview.markdown.images.is_empty());
    let laid = app.preview.markdown.layout.as_ref().unwrap();
    assert_eq!(laid.text(0, laid.chars()), "徽章\n");

    let _ = std::fs::remove_file(&cached);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_image_cache_drops_old_and_partial_files() {
    use crate::app::preview::markdown::{CACHE_AGE, clean_cache};
    use std::time::{Duration, SystemTime};

    let dir = sample_folder("md-cache");
    std::fs::write(dir.join("used.png"), b"x").unwrap();
    std::fs::write(dir.join("old.png"), b"x").unwrap();
    std::fs::write(dir.join("half.part123"), b"x").unwrap();
    // 将时间推后 2 小时：未下载完的临时文件视为过期，图片仍保留。
    let later = SystemTime::now() + Duration::from_secs(2 * 3600);
    clean_cache(&dir, later);
    assert!(!dir.join("half.part123").exists());
    assert!(dir.join("old.png").exists());
    // 刚用过的文件更新过修改时间，保留；超过 30 天未用的删除。
    let file = std::fs::File::options()
        .write(true)
        .open(dir.join("used.png"))
        .unwrap();
    file.set_modified(later + CACHE_AGE).unwrap();
    clean_cache(&dir, later + CACHE_AGE + Duration::from_secs(60));
    assert!(dir.join("used.png").exists());
    assert!(!dir.join("old.png").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn markdown_keeps_only_the_images_on_screen() {
    use crate::app::preview::markdown::ImageSlot;

    // 24 张 800 × 600 的图，每张解码后 1.9 MB；图与图之间有文字，一屏放不下几张。
    const COUNT: usize = 24;
    let dir = sample_folder("md-many-images");
    let rgba = vec![200u8; 800 * 600 * 4];
    let png = inlay_editor::paste::encode_png(800, 600, &rgba).unwrap();
    let mut text = String::new();
    for i in 0..COUNT {
        std::fs::write(dir.join(format!("p{i}.png")), &png).unwrap();
        text.push_str(&format!(
            "第 {i} 张图之前的一段文字。\n\n![图 {i}](p{i}.png)\n\n"
        ));
    }
    let path = dir.join("IMAGES.md");
    std::fs::write(&path, text).unwrap();
    let mut app = app_with(&path, false);
    paint(&mut app);
    app.set_preview_mode(PreviewMode::Preview);
    settle(&mut app);

    // 返回（已知宽高的图片数，留有像素的图片，留有解码后图片的张数）。
    let held = |app: &App| {
        let (mut ready, mut drawn, mut decoded) = (0, Vec::new(), 0);
        for (path, slot) in &app.preview.markdown.images {
            if let ImageSlot::Ready {
                picture, pixels, ..
            } = slot
            {
                ready += 1;
                if !pixels.is_empty() {
                    drawn.push(path.file_name().unwrap().to_string_lossy().into_owned());
                }
                decoded += usize::from(picture.is_some());
            }
        }
        drawn.sort();
        (ready, drawn, decoded)
    };

    // 每张图的宽高都已知（排版需要），只有屏幕上的几张留有像素，解码后的图片全部释放。
    let (ready, top, decoded) = held(&app);
    assert_eq!(ready, COUNT);
    assert!(!top.is_empty() && top.len() < COUNT / 2, "{top:?}");
    assert!(top.contains(&"p0.png".to_owned()), "{top:?}");
    assert_eq!(decoded, 0);

    // 滚动到末尾：换成末尾的几张，开头的像素已经释放。
    let end = app.preview.markdown.height;
    app.preview.markdown.scroll_to(end);
    settle(&mut app);
    let (_, bottom, decoded) = held(&app);
    assert!(!bottom.is_empty() && bottom.len() < COUNT / 2, "{bottom:?}");
    assert!(
        bottom.contains(&format!("p{}.png", COUNT - 1)),
        "{bottom:?}"
    );
    assert!(!bottom.contains(&"p0.png".to_owned()), "{bottom:?}");
    assert_eq!(decoded, 0);

    // 滚回开头：已经释放的图片重新读取并绘制。
    app.preview.markdown.scroll_to(0.0);
    settle(&mut app);
    assert_eq!(held(&app).1, top);
}

/// Markdown 预览图片悬停时右上角提供只读放大入口，点击打开复用 Mermaid 查看层的图片查看器；
/// 小图不强制放大，双击切换缩放，Esc 关闭后不改变文档内容、撤销栈、光标或阅读位置。
#[test]
fn markdown_image_opens_readonly_lightbox_without_editing() {
    use crate::app::preview::markdown::{ViewerContent, laid::IMAGE_EXPAND};

    let dir = sample_folder("md-image-lightbox");
    let rgba = vec![120u8; 200 * 120 * 4];
    let png = inlay_editor::paste::encode_png(200, 120, &rgba).unwrap();
    let img_path = dir.join("shot.png");
    std::fs::write(&img_path, &png).unwrap();
    let md_path = dir.join("README.md");
    let content = "# 截图\n\n![示例](shot.png)\n\n正文段落。\n";
    std::fs::write(&md_path, content).unwrap();

    let mut app = app_with(&md_path, false);
    paint(&mut app);
    app.set_preview_mode(PreviewMode::Split);
    settle(&mut app);

    let before_scroll = app.preview.markdown.scroll();
    let before_sel = app.editor.active().unwrap().selection;

    // 悬停图片主体，右上角应出现只读放大按钮。
    let img_rect = app
        .hits
        .markdown_pictures
        .iter()
        .find(|(_, p)| p.ends_with("shot.png"))
        .map(|(r, _)| *r)
        .expect("图片应出现在预览命中列表中");
    app.on_mouse_move(img_rect.x + img_rect.w / 2.0, img_rect.y + img_rect.h / 2.0);
    paint(&mut app);
    let btn = app
        .hits
        .markdown_links
        .iter()
        .find(|(_, url, _)| url == IMAGE_EXPAND)
        .map(|(r, ..)| *r)
        .expect("悬停图片时应绘制右上角放大按钮");

    // 点击放大按钮打开只读查看层，覆盖分栏两侧且小图 fit <= 1.0。
    click(&mut app, (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0));
    paint(&mut app);
    let view = app
        .preview
        .markdown
        .diagram
        .as_ref()
        .expect("点击放大按钮应打开查看层");
    assert!(matches!(view.content, ViewerContent::Image(_)));
    assert!(view.fit <= 1.0, "小图默认不应被强制放大：{}", view.fit);
    assert!(view.area.w >= app.layout.editor.w + app.layout.split.w);

    // 双击画布切换缩放倍率，Esc 关闭查看层。
    let cx = view.area.x + view.area.w / 2.0;
    let cy = view.area.y + view.area.h / 2.0;
    double_click(&mut app, (cx, cy));
    assert!(
        app.preview
            .markdown
            .diagram
            .as_ref()
            .unwrap()
            .zoom
            .is_some()
    );
    assert!(app.diagram_view_key(
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape),
        "",
        false,
    ));
    assert!(app.preview.markdown.diagram.is_none());

    // 查看前后文档内容、脏标记、光标和滚动位置均未发生任何变化。
    let doc = app.editor.active().unwrap();
    assert!(!doc.is_dirty());
    assert_eq!(doc.selection, before_sel);
    assert_eq!(doc.text().substring(0, doc.text().end_pos()), content);
    assert_eq!(app.preview.markdown.scroll(), before_scroll);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 超大图片在只读查看层中适应窗口时不受 Mermaid 25% 最小缩放限制，完整适应可用区域且可继续平滑缩放。
#[test]
fn oversized_image_fits_viewport_below_mermaid_min_zoom() {
    use crate::app::preview::markdown::{ImageSlot, MIN_ZOOM, ViewerContent, laid::IMAGE_EXPAND};

    let dir = sample_folder("md-oversized-image-fit");
    let img_path = dir.join("huge.png");
    let rgba = vec![160u8; 4000 * 2000 * 4];
    let png = inlay_editor::paste::encode_png(4000, 2000, &rgba).unwrap();
    std::fs::write(&img_path, &png).unwrap();
    let md_path = dir.join("README.md");
    std::fs::write(&md_path, "![超大图](huge.png)\n").unwrap();

    let mut app = app_with(&md_path, false);
    paint(&mut app);
    app.set_preview_mode(PreviewMode::Preview);
    settle(&mut app);

    let img_rect = app
        .hits
        .markdown_pictures
        .iter()
        .find(|(_, p)| p.ends_with("huge.png"))
        .map(|(r, _)| *r)
        .expect("超大图片应出现在预览命中列表中");
    app.on_mouse_move(img_rect.x + img_rect.w / 2.0, img_rect.y + img_rect.h / 2.0);
    paint(&mut app);
    let btn = app
        .hits
        .markdown_links
        .iter()
        .find(|(_, url, _)| url == IMAGE_EXPAND)
        .map(|(r, ..)| *r)
        .expect("悬停超大图片应出现放大按钮");
    click(&mut app, (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0));
    paint(&mut app);

    let view = app
        .preview
        .markdown
        .diagram
        .as_ref()
        .expect("查看层应已打开");
    let ViewerContent::Image(path) = &view.content else {
        panic!("应打开图片查看层");
    };
    let Some(ImageSlot::Ready {
        width,
        height,
        density,
        ..
    }) = app.preview.markdown.images.get(path)
    else {
        panic!("图片应处于就绪缓存状态");
    };
    let nat_w = *width as f32 / (*density).max(1) as f32;
    let nat_h = *height as f32 / (*density).max(1) as f32;

    assert!(
        view.fit < MIN_ZOOM,
        "4000x2000 图片在常规窗口中的适应比例应低于 Mermaid 的 25% 下限，实际为 {}",
        view.fit
    );
    assert!(nat_w * view.scale() <= view.area.w);
    assert!(nat_h * view.scale() <= view.area.h);

    // 缩小操作不得把缩放比例反向弹回 25%。
    let fit = view.fit;
    app.zoom_diagram(0.8, None);
    let after_out = app.preview.markdown.diagram.as_ref().unwrap().scale();
    assert!(
        (after_out - fit).abs() < 1e-4,
        "缩小应停在适应比例 {fit} 而非回弹到 25%，实际 {after_out}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 点击图片放大按钮并关闭查看器（Esc 或工具栏关闭按钮）后，保留原预览焦点、文字选区和阅读位置。
#[test]
fn markdown_image_lightbox_preserves_preview_focus_selection_and_scroll() {
    use crate::app::preview::markdown::{DiagramTool, laid::IMAGE_EXPAND};

    let dir = sample_folder("md-image-preserve-preview");
    let rgba = vec![140u8; 240 * 140 * 4];
    let png = inlay_editor::paste::encode_png(240, 140, &rgba).unwrap();
    std::fs::write(dir.join("pic.png"), &png).unwrap();
    let mut content = String::from("# 文档顶部\n\n");
    for i in 0..18 {
        content.push_str(&format!(
            "第 {i} 段前置正文，用于产生可滚动的阅读位置。\n\n"
        ));
    }
    content.push_str("这里有一段用来建立选区的预览文字。\n\n![插图](pic.png)\n\n结尾段落。\n");
    let md_path = dir.join("README.md");
    std::fs::write(&md_path, &content).unwrap();

    let mut app = app_with(&md_path, false);
    paint(&mut app);
    app.set_preview_mode(PreviewMode::Split);
    settle(&mut app);

    // 滚动到图片附近，使预览获得焦点并建立非空文字选区。
    let max_scroll = (app.preview.markdown.height - app.preview.markdown.area.h).max(0.0);
    assert!(max_scroll > 40.0);
    app.preview.markdown.scroll_to(max_scroll);
    paint(&mut app);
    let saved_scroll = app.preview.markdown.scroll();
    app.preview.markdown.focused = true;
    app.preview.markdown.selection = Some((10, 26));
    paint(&mut app);

    let img_rect = app
        .hits
        .markdown_pictures
        .iter()
        .find(|(_, p)| p.ends_with("pic.png"))
        .map(|(r, _)| *r)
        .expect("滚动后图片应可见");
    let open_lightbox = |app: &mut App| {
        app.on_mouse_move(img_rect.x + img_rect.w / 2.0, img_rect.y + img_rect.h / 2.0);
        paint(app);
        let btn = app
            .hits
            .markdown_links
            .iter()
            .find(|(_, url, _)| url == IMAGE_EXPAND)
            .map(|(r, ..)| *r)
            .expect("悬停图片应显示放大按钮");
        click(app, (btn.x + btn.w / 2.0, btn.y + btn.h / 2.0));
        paint(app);
        assert!(app.preview.markdown.diagram.is_some());
    };

    // 路径 1：点击放大按钮打开，Esc 关闭。
    open_lightbox(&mut app);
    assert!(app.diagram_view_key(
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape),
        "",
        false,
    ));
    paint(&mut app);
    assert!(app.preview.markdown.diagram.is_none());
    assert!(app.markdown_focused(), "Esc 关闭查看器后应保留预览焦点");
    assert_eq!(app.preview.markdown.selection, Some((10, 26)));
    assert!((app.preview.markdown.scroll() - saved_scroll).abs() < 0.5);

    // 路径 2：再次打开，点击右上角关闭按钮关闭。
    open_lightbox(&mut app);
    let close_rect = app
        .preview
        .markdown
        .diagram
        .as_ref()
        .unwrap()
        .buttons
        .iter()
        .find(|(_, t)| *t == DiagramTool::Close)
        .map(|(r, _)| *r)
        .expect("工具栏应有关闭按钮");
    click(
        &mut app,
        (
            close_rect.x + close_rect.w / 2.0,
            close_rect.y + close_rect.h / 2.0,
        ),
    );
    paint(&mut app);
    assert!(app.preview.markdown.diagram.is_none());
    assert!(app.markdown_focused(), "点击关闭按钮后应保留预览焦点");
    assert_eq!(app.preview.markdown.selection, Some((10, 26)));
    assert!((app.preview.markdown.scroll() - saved_scroll).abs() < 0.5);

    let _ = std::fs::remove_dir_all(&dir);
}
