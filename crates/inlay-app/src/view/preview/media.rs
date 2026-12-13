//! Markdown 中的音视频只渲染链接卡片，复用普通链接的打开路径。
use crate::app::App;
use crate::icons;
use crate::theme::RADIUS_ROW;
use crate::view::{ellipsize, ui_text, ui_text_small};
use cpui_render::{Frame, Rect, Stroke};
use inlay_i18n::t;
use inlay_preview::media::MediaKind;

pub(super) fn draw_links(
    app: &mut App,
    frame: &mut Frame<'_>,
    area: Rect,
    items: Vec<(Rect, std::sync::Arc<str>, MediaKind)>,
) {
    let background = app.panes.drawing_background;
    for (r, url, kind) in items {
        draw_link(app, frame, r, area, &url, kind, background);
    }
}

fn draw_link(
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
