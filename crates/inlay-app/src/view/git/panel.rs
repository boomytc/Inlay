//! Git 面板的绘制：卡片、标题行（各个日志的标签，「移至编辑区」、最大化和隐藏），以及其中的
//! 日志。

use crate::app::git::panel::{PANEL_HEADER, PanelHit};
use crate::view::*;

/// 标题行中按钮的边长（逻辑像素），与终端面板标题行的按钮相同。
const BUTTON: f32 = 24.0;
/// 标题行按钮之间、标签之间的间距（逻辑像素）。
const GAP: f32 = 4.0;
/// 标签中文字两侧的留白（逻辑像素）。
const TAB_PAD: f32 = 10.0;
/// 标签上关闭按钮的宽度（逻辑像素）：图标约 7 宽，左右各留约 4。
const TAB_CLOSE: f32 = 16.0;
/// 文字与关闭按钮之间、关闭按钮与标签右边之间的空隙（逻辑像素）。
const TAB_INNER: f32 = 4.0;
/// 一个标签最宽的宽度（逻辑像素）：文件历史的标题较长，放不下时截短。
const TAB_MAX: f32 = 220.0;

/// 绘制 Git 面板；面板模式下面板显示着或在显示、隐藏的过渡中时绘制。
pub(in crate::view) fn draw_git_panel(app: &mut App, frame: &mut Frame<'_>) {
    let panel = &app.git.panel;
    if !panel.docked || panel.docs.is_empty() || app.layout.git_panel.h <= 0.0 {
        return;
    }
    let card = app.layout.git_panel;
    frame.surface(card, app.palette.editor_bg);
    let header = Rect::new(card.x, card.y, card.w, PANEL_HEADER);
    let mut hits = Vec::new();
    let buttons = draw_buttons(app, frame, header, &mut hits);
    draw_tabs(
        app,
        frame,
        Rect::new(header.x, header.y, buttons - header.x, header.h),
        &mut hits,
    );
    frame.rect(
        Rect::new(card.x, header.bottom() - 1.0, card.w, 1.0),
        app.palette.separator,
    );
    // 正在隐藏时画出来的位置不记下：面板正在滑走，点击落到下面的部件上。
    let shown = app.git_panel_shown();
    if shown {
        app.hits.git_panel = hits;
    }
    let kept = (!shown).then(|| std::mem::take(&mut app.hits.log));
    // 最大化的 Git 面板盖住侧栏与编辑区，先清掉下层搜索框的清除按钮命中避免穿透。
    if shown && app.git.panel.full {
        app.hits.search_field_clears.clear();
    }
    let clears_before = app.hits.search_field_clears.len();
    if let Some(id) = app.log_doc().map(|d| d.id) {
        crate::view::git::log::draw_log(app, frame, id);
    }
    for (rect, _) in &mut app.hits.log {
        *rect = rect.intersect(card);
    }
    if shown {
        for (rect, _) in &mut app.hits.search_field_clears[clears_before..] {
            *rect = rect.intersect(card);
        }
    } else {
        app.hits.search_field_clears.truncate(clears_before);
    }
    if let Some(kept) = kept {
        app.hits.log = kept;
    }
}

/// 绘制标题行右端的按钮：「移至编辑区」、最大化或还原、隐藏；返回最左一个按钮左边的横坐标。
fn draw_buttons(
    app: &App,
    frame: &mut Frame<'_>,
    header: Rect,
    hits: &mut Vec<(Rect, PanelHit)>,
) -> f32 {
    let p = &*app.palette;
    let y = header.y + (header.h - BUTTON) / 2.0;
    let slot = |i: usize| {
        let x = header.right() - 8.0 - (i + 1) as f32 * BUTTON - i as f32 * GAP;
        Rect::new(x, y, BUTTON, BUTTON)
    };
    let items = [PanelHit::Hide, PanelHit::Maximize, PanelHit::ToEditor];
    for (i, hit) in items.into_iter().enumerate() {
        let rect = slot(i);
        let on = app.pointer.hover == Hover::GitPanel(hit);
        draw_button(frame, p, rect, header, on, false);
        let color = if on { p.text } else { p.text_muted };
        let c = center(rect);
        match hit {
            PanelHit::Hide => icons::collapse(frame, c, icons::Direction::Down, color, header),
            PanelHit::Maximize if app.git.panel.full => icons::shrink(frame, c, color, header),
            PanelHit::Maximize => icons::expand(frame, c, color, header),
            _ => icons::to_editor(frame, c, false, color, header),
        }
        hits.push((rect, hit));
    }
    slot(items.len() - 1).x - GAP
}

/// 绘制标题行左侧各个日志的标签：显示的那个铺选中的底色，悬停时右端出现关闭按钮。多标签超出
/// 可用宽度时支持横向滚动，切换或增减标签时自动滚入当前标签，被裁掉的一端渐隐。
fn draw_tabs(app: &mut App, frame: &mut Frame<'_>, area: Rect, hits: &mut Vec<(Rect, PanelHit)>) {
    let palette = std::sync::Arc::clone(&app.palette);
    let p = &*palette;
    let size = app.fonts.ui_small;
    let y = area.y + (area.h - BUTTON) / 2.0;
    let chrome = TAB_PAD + 2.0 * TAB_INNER + TAB_CLOSE;
    let labels: Vec<(String, f32)> = (app.git.panel.docs.iter())
        .map(|doc| {
            let title = doc.title.as_deref().unwrap_or_default();
            let text = ellipsize(frame, title, size, TAB_MAX - chrome).into_owned();
            let w = frame.measure(Font::ui(size), &text) + chrome;
            (text, w)
        })
        .collect();
    let shown = app.git.panel.at;
    let room = (area.w - 8.0).max(0.0);
    let tabs_area = Rect::new(area.x + 8.0, area.y, room, area.h);
    let span = |n: usize| {
        let n = n.min(labels.len());
        labels[..n].iter().map(|(_, w)| *w).sum::<f32>() + GAP * n.saturating_sub(1) as f32
    };
    let total = span(labels.len());
    let max_scroll = (total - room).max(0.0);
    let current = app
        .git
        .panel
        .docs
        .get(shown)
        .map(|doc| (doc.id, labels.len(), room));
    let mut scroll = app.git.panel.tab_scroll;
    if app.git.panel.tab_revealed != current {
        app.git.panel.tab_revealed = current;
        let active_w = labels.get(shown).map_or(0.0, |(_, w)| *w);
        let end = span(shown + 1);
        let start = (end - active_w).max(0.0);
        scroll = scroll.min(start).max(end - room);
    }
    let scroll = scroll.clamp(0.0, max_scroll);
    app.git.panel.tab_scroll = scroll;
    app.git.panel.tab_max_scroll = max_scroll;

    let mut x = tabs_area.x - scroll;
    for (i, (text, w)) in labels.iter().enumerate() {
        let tab = Rect::new(x, y, *w, BUTTON);
        x = tab.right() + GAP;
        if tab.right() <= tabs_area.x || tab.x >= tabs_area.right() {
            continue;
        }
        let visible_tab = tab.intersect(tabs_area);
        let close_x = tab.right() - TAB_INNER - TAB_CLOSE;
        let close = Rect::new(close_x, y + 4.0, TAB_CLOSE, BUTTON - 8.0);
        let hovered = matches!(
            app.pointer.hover,
            Hover::GitPanel(PanelHit::Tab(t) | PanelHit::Close(t)) if t == i
        );
        let fill = if i == shown {
            Some(p.selected_inactive)
        } else if hovered {
            Some(p.hover)
        } else {
            None
        };
        if let Some(fill) = fill {
            frame.rect_clipped(tab, RADIUS_ROW, fill, tabs_area);
        }
        let color = if i == shown { p.text } else { p.text_muted };
        ui_text_small(frame, app, tab.x + TAB_PAD, tab, text, color, tabs_area);
        if hovered || i == shown {
            let on = app.pointer.hover == Hover::GitPanel(PanelHit::Close(i));
            if on {
                frame.rect_clipped(close, RADIUS_ROW, p.hover, tabs_area);
            }
            let color = if on { p.text } else { p.text_dim };
            icons::close(frame, center(close), 6.0, color, tabs_area);
            let close_hit = close.intersect(tabs_area);
            if close_hit.w > 0.0 && close_hit.h > 0.0 {
                hits.push((close_hit, PanelHit::Close(i)));
            }
        }
        if visible_tab.w > 0.0 && visible_tab.h > 0.0 {
            hits.push((visible_tab, PanelHit::Tab(i)));
        }
    }
    let edge = workspace::top_bar::TAB_FADE;
    for (hidden, fx, opaque_left) in [
        (scroll, tabs_area.x, true),
        (max_scroll - scroll, tabs_area.right() - edge, false),
    ] {
        if hidden > 0.0 && tabs_area.w > 0.0 {
            let rect = Rect::new(fx, y, edge, BUTTON).intersect(tabs_area);
            if rect.w > 0.0 {
                frame.with_opacity((hidden / edge).min(1.0), |frame| {
                    fade(frame, rect, p.editor_bg, opaque_left);
                });
            }
        }
    }
}
