//! 辅助栏中的大纲面板：当前文档的符号树，标签即标题，列表铺满面板。
//!
//! 行的样式与文件树相同：每深一层缩进 `TREE_INDENT` 并画一条参考线，有下级的符号行首是箭头，
//! 后面是表示种类的线条图标和符号名；下级展开、收起的动画也与文件树相同。光标所在（或键盘
//! 选中）的符号铺选中的底色。可点击的位置在绘制时记入 `OutlineState::hits`。

use std::f32::consts::FRAC_PI_2;

use inlay_i18n::t;

use super::*;
use crate::app::{Focus, OutlineEmpty, OutlineTarget, outline_has_children};
use crate::layout::tree_row_slot;
use crate::theme::TREE_INDENT;

/// 第一级缩进起点离列表左边的距离（逻辑像素），与文件树相同：箭头在其右 4，图标在其右 14。
const INDENT: f32 = 14.0;
/// 第一级符号名离列表左边的距离（逻辑像素），与文件树的名字同一列。
const LABEL: f32 = 48.0;

/// 绘制辅助栏中大纲标签的内容；大纲未实际显示时不绘制。
pub(in crate::view) fn draw_outline(app: &mut App, frame: &mut Frame<'_>) {
    let list = app.outline_list();
    if list.h <= 0.0 || list.w <= 0.0 {
        app.hits.outline.clear();
        return;
    }
    app.sync_outline(std::time::Instant::now());
    app.reveal_outline_current();
    let mut hits = Vec::new();
    if let Some(empty) = app.panels.outline.empty {
        let title = match empty {
            OutlineEmpty::NoFile => t!("workspace-outline-no-file"),
            OutlineEmpty::NotText => t!("workspace-outline-unsupported"),
            OutlineEmpty::TooLarge => t!("workspace-outline-too-large"),
            OutlineEmpty::NoSymbols => t!("workspace-outline-no-symbols"),
            OutlineEmpty::Reading => t!("workspace-outline-reading"),
            OutlineEmpty::NoBookmarks => t!("workspace-outline-no-bookmarks"),
            OutlineEmpty::NoContents => t!("workspace-outline-no-contents"),
        };
        draw_empty_state(app, frame, (list, list), title, None);
    } else {
        draw_rows(app, frame, list, &mut hits);
    }
    app.hits.outline = hits;
}

/// 辅助栏标签栏上「全部展开」「全部折叠」按钮的图标：有展开着的符号时是「全部折叠」。
pub(in crate::view) fn draw_fold_icon(app: &App, frame: &mut Frame<'_>, button: Rect, clip: Rect) {
    let color = app.palette.text_muted;
    if app.outline_any_expanded() {
        icons::collapse_all(frame, center(button), color, clip);
    } else {
        icons::expand_all(frame, center(button), color, clip);
    }
}

/// 绘制列表中露出的各行，并记下每行和行首箭头的位置。
///
/// 每行的几何与文件树相同（缩进、参考线、箭头、图标和名字各列对齐，见 `draw_tree_entry`）；
/// 下级正在展开或收起时按 [`tree_row_slot`] 排布：那一段只露出一部分，下面的行随之移动。
fn draw_rows(
    app: &mut App,
    frame: &mut Frame<'_>,
    list: Rect,
    hits: &mut Vec<(Rect, OutlineTarget)>,
) {
    let p = &*app.palette;
    let layout = app.outline_layout();
    let rows = &layout.rows;
    let content = (rows.len() + 1) as f32 * TREE_ROW - layout.hidden;
    let scroll = app
        .panels
        .outline
        .scroll
        .clamp(0.0, (content - list.h).max(0.0));
    app.panels.outline.scroll = scroll;
    let scroll = drawn_scroll(scroll);
    let highlight = app.outline_highlight(&app.outline_rows());
    let focused = app.focus == Focus::Outline && app.window.focused;
    let items = &app.panels.outline.items;
    let pages = matches!(app.panels.outline.kind, crate::app::OutlineKind::Pages(_));
    let first = (scroll / TREE_ROW).floor().max(0.0) as usize;
    let shown =
        (list.h / TREE_ROW).ceil() as usize + 1 + (layout.hidden / TREE_ROW).ceil() as usize;
    for (v, &i) in rows.iter().enumerate().skip(first).take(shown) {
        let (row, clip) = tree_row_slot(list, scroll, v, layout.block, layout.hidden);
        if row.bottom() <= clip.y || row.y >= clip.bottom() {
            continue;
        }
        let symbol = &items[i];
        let hovered = matches!(
            app.pointer.hover,
            Hover::Outline(OutlineTarget::Row(h) | OutlineTarget::Arrow(h)) if h == i
        );
        let pill = Rect::new(
            row.x + 8.0,
            row.y + 1.0,
            (row.w - 16.0).max(0.0),
            row.h - 2.0,
        );
        if let Some(color) = row_color(p, highlight == Some(i), focused, hovered) {
            frame.rect_clipped(pill, RADIUS_ROW, color, clip);
        }
        if highlight == Some(i) && focused && app.show_focus_ring() {
            draw_focus_ring(frame, p, pill, RADIUS_ROW, clip);
        }

        let indent = row.x + INDENT;
        let cy = icon_center_y(app, row, app.fonts.ui);
        // 缩进参考线：每级一条，位于上级箭头的正下方，相邻行的参考线连成竖线。
        for level in 0..symbol.depth {
            let x = (indent + level as f32 * TREE_INDENT + 4.0).round();
            frame.rect_clipped(Rect::new(x, row.y, 1.0, row.h), 0.0, p.indent_guide, clip);
        }
        let x = indent + symbol.depth as f32 * TREE_INDENT;
        // 箭头在行内，先于整行记下：命中时按记下的先后取第一个。
        let band = pill.intersect(clip);
        if outline_has_children(items, i) {
            let open = match layout.turning {
                Some((turning, share)) if turning == i => share,
                _ if app.outline_collapsed(i) => 0.0,
                _ => 1.0,
            };
            let arrow_hovered = app.pointer.hover == Hover::Outline(OutlineTarget::Arrow(i));
            let color = if arrow_hovered { p.text } else { p.text_muted };
            icons::chevron_turned(frame, (x + 4.0, cy), 6.0, open * FRAC_PI_2, color, clip);
            let arrow = Rect::new(x - 4.0, band.y, 16.0, band.h).intersect(band);
            hits.push((arrow, OutlineTarget::Arrow(i)));
        }
        let (glyph, color) = p.symbol_icon(symbol.kind);
        icons::symbol(frame, (x + 14.0 + 1.5, cy - 7.5), glyph, color, clip);

        let label_x = row.x + LABEL + symbol.depth as f32 * TREE_INDENT;
        let mut right = row.right() - 12.0;
        // PDF 的书签在行尾用小一号的次要色写出页码（从 1 起），名字让出这一段。
        if pages && symbol.line != usize::MAX {
            let number = (symbol.line + 1).to_string();
            let size = app.fonts.ui_small;
            let x = right - frame.measure(Font::ui(size), &number);
            label(frame, app, size, (x, row), &number, p.text_muted, clip);
            right = x - 8.0;
        }
        let room = (right - label_x).max(0.0);
        // Markdown 标题照原文写出 `#`，一眼看出级别。
        let label = crate::app::symbol_display_name(symbol);
        let name = ellipsize(frame, &label, app.fonts.ui, room);
        ui_text(frame, app, label_x, row, &name, p.text, clip);
        hits.push((band, OutlineTarget::Row(i)));
    }
    let scroll = app.panels.outline.scroll;
    draw_scrollbar(app, frame, ScrollArea::Outline, 0, list, scroll, content);
}
