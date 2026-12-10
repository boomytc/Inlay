//! 差异视图的连带过渡绘制与概览标尺/滚动条绘制。

use cpui_render::{Frame, Rect};
use inlay_editor::diff_view::DiffView;

use super::hunk_shade;
use crate::app::diff::{DIFF_HSCROLL, DiffHScroll};
use crate::app::{App, DiffParts, ScrollArea};
use crate::layout::{GIT_LANE, Ruler, editor_content_height};
use crate::theme::DiffShade;
use crate::view::{draw_scrollbar, draw_thumb};

/// 在 `area` 内绘制一条带子：左端为 `left` 的上下沿，右端为 `right` 的上下沿，中间按 S 形曲线
/// 过渡。
///
/// 逐列绘制：每列一段底色，上下沿各一段与前一列相连的边线。抗锯齿笔画按像素计算距离，
/// 大块曲线每帧需要一到两毫秒；逐列矩形在滚动时每帧的绘制开销较小。
pub(in crate::view) fn draw_ribbon(
    frame: &mut Frame<'_>,
    area: Rect,
    left: (f32, f32),
    right: (f32, f32),
    shade: DiffShade,
    clip: Rect,
) {
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let at = |t: f32| {
        let s = ease(t);
        (
            left.0 + (right.0 - left.0) * s,
            left.1 + (right.1 - left.1) * s,
        )
    };
    // 每列宽半个逻辑像素：缩放倍数为 2 时恰为一个物理像素，边线不出现可见的台阶。
    const STEP: f32 = 0.5;
    let columns = (area.w / STEP).max(1.0) as usize;
    let mut previous = at(0.0);
    for k in 0..columns {
        let x = area.x + k as f32 * STEP;
        let (top, bottom) = at((k as f32 + 1.0) / columns as f32);
        if bottom > top {
            frame.rect_clipped(Rect::new(x, top, STEP, bottom - top), 0.0, shade.line, clip);
        }
        // 边线：从前一列的位置连接到本列，高度至少 1 逻辑像素。
        for (from, to) in [(previous.0, top), (previous.1, bottom)] {
            let (y0, y1) = (from.min(to), from.max(to));
            let rect = Rect::new(x, y0 - 0.5, STEP, (y1 - y0).max(1.0));
            frame.rect_clipped(rect, 0.0, shade.edge, clip);
        }
        previous = (top, bottom);
    }
}

/// 在编辑区的滚动条上标出每处改动在右侧的位置（概览标尺的 Git 改动一列）。
pub(super) fn draw_overview(
    app: &mut App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    parts: &DiffParts,
    index: usize,
) {
    let p = &*app.palette;
    let doc = &app.editor.documents[index];
    let scroll = (doc.scroll_line * f64::from(app.fonts.line_height)) as f32;
    let owner = doc.id.0;
    let total = view.scroll_rows().max(1);
    // 轨道从正文上沿开始，不含标题栏；绘制时差异已从文档中取出，`App::scroll_track` 无法识别。
    let track = Rect::new(
        app.layout.editor.x,
        parts.body.y,
        app.layout.editor.w,
        parts.body.h,
    );
    let content = editor_content_height(total, track.h, app.fonts.line_height);
    // 使用普通文件概览标尺的同一列和颜色，半透明的滑块绘制在上方。一侧为空（新文件、已删除的
    // 文件）时整个文件是一处改动，贯穿全长的色条不提供位置信息，因此不绘制。
    let ruler = Ruler::new(track, total);
    if !view.one_side_empty() {
        // 按滚动位置标记，与滑块使用相同的换算。
        for (i, hunk) in view.hunks.iter().enumerate() {
            let span = view.hunk_span(i);
            let rows = span.start.floor() as usize..span.end.ceil() as usize;
            ruler.mark(frame, GIT_LANE, rows, hunk_shade(p, hunk).mark);
        }
    }
    draw_scrollbar(
        app,
        frame,
        ScrollArea::Editor,
        owner,
        track,
        scroll,
        content,
    );

    // 两侧各一条水平滚动条，共用一个滚动位置。
    let scroll_x = app.editor.documents[index].scroll_x;
    let tab_width = app.editor.active_tab_width();
    let bars = DiffHScroll::of(parts, view, app.metrics.cell, tab_width);
    for (side, (area, _)) in DIFF_HSCROLL.into_iter().enumerate() {
        let bar = bars.thumb(side, scroll_x);
        let look = app.scrollbar_look(area, owner, scroll_x, bar.map(|(track, _)| track));
        if let Some((_, thumb)) = bar {
            draw_thumb(frame, &app.palette, thumb, look);
        }
    }
}
