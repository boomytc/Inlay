//! 图标验收截图：调用应用绘图函数，沿用真实界面的笔宽、尺寸和默认主题。

use cpui_render::Font;

use super::*;
use crate::app::preview::media::VolumeState;
use crate::icons;

type PaintIcon = fn(&mut Frame<'_>, (f32, f32), Color, Rect);

const CATALOGUE_COLUMNS: usize = 7;
const CATALOGUE_CELL: (u32, u32) = (148, 25);

#[test]
#[ignore = "由 cargo xtask ui-icons --preview 生成验收截图"]
fn snapshot_ui_icons() {
    let clip = Rect::new(0.0, 0.0, 560.0, 636.0);
    for (theme, dark) in [("light", false), ("dark", true)] {
        let app = blank_app(dark);
        for scale in [1.0, 2.0] {
            let mut renderer = offscreen(&app, (clip.w, clip.h), scale);
            renderer.set_background(app.palette.editor_bg);
            assert!(renderer.draw(|frame| draw_icons(frame, &app.palette, clip)));
            save_snapshot(
                renderer.snapshot().unwrap(),
                &format!("ui-icons-{theme}-{scale}x"),
            );
            snapshot_svg_catalogue(&app, theme, scale);
        }
    }
}

fn snapshot_svg_catalogue(app: &App, theme: &str, scale: f32) {
    let catalogue = icons::UiIcon::CATALOGUE;
    let rows = catalogue.len().div_ceil(CATALOGUE_COLUMNS) as u32;
    let (w, h) = CATALOGUE_CELL;
    let clip = Rect::new(
        0.0,
        0.0,
        (w * CATALOGUE_COLUMNS as u32 + 32) as f32,
        (h * rows + 52) as f32,
    );
    let cell = |i: usize| {
        (
            16 + (i % CATALOGUE_COLUMNS) as u32 * w,
            40 + (i / CATALOGUE_COLUMNS) as u32 * h,
        )
    };
    let mut renderer = offscreen(app, (clip.w, clip.h), scale);
    renderer.set_background(app.palette.editor_bg);
    assert!(renderer.draw(|frame| {
        frame.text(
            Font::ui(16.0).bold(),
            (16.0, 27.0),
            &format!("Inlay UI SVGs · {} icons", catalogue.len()),
            app.palette.text,
            clip,
        );
        for (i, &(icon, name)) in catalogue.iter().enumerate() {
            let (x, y) = cell(i);
            icons::draw_catalogue_icon(
                frame,
                icon,
                (x as f32 + 9.0, y as f32 + 9.0),
                app.palette.text_muted,
                clip,
            );
            frame.text(
                Font::ui(10.0),
                (x as f32 + 22.0, y as f32 + 13.0),
                name,
                app.palette.text,
                clip,
            );
        }
    }));
    let snapshot = renderer.snapshot().unwrap();
    let scale_factor = scale as u32;
    let background = snapshot.pixels[0];
    for (i, &(_, name)) in catalogue.iter().enumerate() {
        let (x, y) = cell(i);
        let has_ink = (y * scale_factor..(y + 18) * scale_factor).any(|row| {
            let begin = (row * snapshot.width + x * scale_factor) as usize;
            snapshot.pixels[begin..begin + (18 * scale_factor) as usize]
                .iter()
                .any(|&pixel| pixel != background)
        });
        assert!(has_ink, "{name} has no visible pixels at {theme} {scale}×");
    }
    save_snapshot(snapshot, &format!("ui-icons-catalogue-{theme}-{scale}x"));
}

fn draw_icons(frame: &mut Frame<'_>, p: &crate::theme::Palette, clip: Rect) {
    frame.text(
        Font::ui(16.0).bold(),
        (18.0, 29.0),
        "Inlay UI icons",
        p.text,
        clip,
    );
    let label = Font::ui(12.0);
    for (y, name) in [
        (70.0, "Git history"),
        (114.0, "Layout"),
        (158.0, "Editor & preview"),
        (202.0, "Find & replace"),
        (246.0, "Media volume"),
        (290.0, "File tree · X / Y"),
        (433.0, "Running tasks"),
        (477.0, "Media loop"),
        (521.0, "Diagnostics"),
        (565.0, "Same color"),
        (609.0, "Panel position"),
    ] {
        frame.rect_clipped(
            Rect::new(18.0, y - 21.0, clip.w - 36.0, 1.0),
            0.0,
            p.separator,
            clip,
        );
        frame.text(label.bold(), (18.0, y + 5.0), name, p.text_muted, clip);
    }

    for (x, right, name) in [(153.0, false, "Bottom dock"), (265.0, true, "Right dock")] {
        icons::panel(frame, (x, 609.0), right, p.text_muted, clip);
        frame.text(label, (x + 12.0, 614.0), name, p.text, clip);
    }

    for (x, y, name, draw) in [
        (153.0, 70.0, "Fetch", icons::git_fetch as PaintIcon),
        (251.0, 70.0, "Pull", icons::git_pull),
        (349.0, 70.0, "Push", icons::git_push),
        (153.0, 114.0, "Inline diff", icons::diff_inline),
        (265.0, 114.0, "Side by side", icons::split),
        (393.0, 114.0, "Stacked panes", icons::split_rows),
        (153.0, 202.0, "Replace one", icons::replace_one),
        (265.0, 202.0, "Replace all", icons::replace_all),
    ] {
        draw(frame, (x, y), p.text_muted, clip);
        frame.text(label, (x + 12.0, y + 5.0), name, p.text, clip);
    }

    icons::bookmark(frame, (153.0, 158.0), p.accent, clip);
    icons::pin(frame, (265.0, 158.0), false, p.text_dim, clip);
    icons::pin(frame, (393.0, 158.0), true, p.accent, clip);
    for (x, name) in [(153.0, "Bookmark"), (265.0, "Unpinned"), (393.0, "Pinned")] {
        frame.text(label, (x + 12.0, 163.0), name, p.text, clip);
    }

    for (x, name, volume, muted) in [
        (153.0, "Zero", 0.0, false),
        (238.0, "Low", 0.005, false),
        (323.0, "High", 0.5, false),
        (408.0, "Muted", 0.5, true),
    ] {
        let color = if muted { p.accent } else { p.text_muted };
        icons::volume(
            frame,
            (x, 246.0),
            13.0,
            VolumeState::new(volume, muted),
            color,
            clip,
        );
        frame.text(label, (x + 12.0, 251.0), name, p.text, clip);
    }

    for (row, (dx, dy, phase)) in [
        (0.0, 0.0, "0 / 0"),
        (0.5, 0.0, "½ / 0"),
        (0.0, 0.5, "0 / ½"),
        (0.5, 0.5, "½ / ½"),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 318.0 + row as f32 * 28.0;
        frame.text(label, (30.0, y + 5.0), phase, p.text_muted, clip);
        for (x, name, filename) in [
            (153.0, "C", "main.c"),
            (224.0, "C++", "main.cpp"),
            (295.0, "C#", "main.cs"),
            (366.0, "ETS", "main.ets"),
            (437.0, "TEX", "main.tex"),
        ] {
            let (glyph, color) = p.file_icon(filename);
            icons::file(
                frame,
                (x + dx - icons::FILE_WIDTH / 2.0, y + dy - 7.5),
                glyph,
                color,
                clip,
            );
            frame.text(label, (x + 12.0, y + 5.0), name, p.text, clip);
        }
    }

    let running_y = 433.0;
    icons::cancel_progress(frame, (153.0, running_y), Some(0.1), p.text, clip);
    icons::cancel_progress(frame, (289.0, running_y), None, p.text, clip);
    icons::spinner(frame, (438.0, running_y), 4.75, 0.1, p.text_muted, clip);
    for (x, name) in [
        (153.0, "Stop + progress"),
        (289.0, "Stop · reduced motion"),
        (438.0, "Progress only"),
    ] {
        frame.text(label, (x + 12.0, running_y + 5.0), name, p.text, clip);
    }

    let loop_y = 477.0;
    frame.rect_clipped(
        Rect::new(140.0, loop_y - 15.0, 402.0, 30.0),
        0.0,
        p.group_bg,
        clip,
    );
    for (x, looping, name) in [
        (155.0, false, "Off · Enable loop"),
        (289.0, true, "On · Disable loop"),
    ] {
        let button = Rect::new(x - 13.0, loop_y - 13.0, 26.0, 26.0);
        crate::view::draw_loop_button(frame, p, button, clip, looping, false);
        frame.text(label, (x + 18.0, loop_y + 5.0), name, p.text, clip);
    }

    use inlay_lsp::Severity;
    for (x, name, severity, color) in [
        (153.0, "Error", Severity::Error, p.error),
        (238.0, "Warning", Severity::Warning, p.warning),
        (323.0, "Information", Severity::Information, p.accent),
        (438.0, "Hint", Severity::Hint, p.text_muted),
    ] {
        for (y, color) in [(521.0, color), (565.0, p.text_muted)] {
            icons::diagnostic_mark(frame, (x, y), severity, color, clip);
            frame.text(label, (x + 12.0, y + 5.0), name, p.text, clip);
        }
    }
}
