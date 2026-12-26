//! 批量审阅在同一标签内切换文件。复选框只管理范围，文件名只切换差异。
use super::*;
use crate::app::workspace::batch::{BatchAction, ROW_HEIGHT};

pub(super) fn draw(app: &App, frame: &mut Frame<'_>, hits: &mut Vec<(Rect, DiffTarget)>) {
    let (Some(review), Some(panel)) = (app.batch_review(), app.batch_panel()) else {
        return;
    };
    let p = &*app.palette;
    let area = panel.area;
    let list = panel.list;
    frame.surface(area, p.sidebar_bg);
    let hover = |a| app.pointer.hover == Hover::Diff(DiffTarget::Batch(a));
    let count = review.rows.iter().filter(|r| r.checked).count();
    let total = review.rows.len();
    let check = Rect::new(area.x + 2., area.y + 5., 30., 26.);
    let exit = Rect::new(area.right() - 30., check.y, 26., check.h);
    let action = review.apply_label();
    let enabled = review.apply_enabled();
    let width = frame.measure(Font::ui(app.fonts.ui_small), &action) + 18.;
    let apply = Rect::new(
        (exit.x - width - 3.).max(check.right()),
        check.y,
        width.min((exit.x - check.right() - 3.).max(0.)),
        check.h,
    );
    draw_button(frame, p, exit, area, hover(BatchAction::Cancel), false);
    icons::close(frame, center(exit), 7., p.text_dim, area);
    hits.push((exit, DiffTarget::Batch(BatchAction::Cancel)));
    if review.checkable() {
        draw_button(frame, p, check, area, hover(BatchAction::All), false);
        icons::checkbox(
            frame,
            center(check),
            (count > 0).then_some(count == total),
            p.accent,
            p.text_muted,
            p.popup_bg,
            area,
        );
        hits.push((check, DiffTarget::Batch(BatchAction::All)));
    }
    let label = format!("{}/{}", review.selected + 1, total);
    let clip = Rect::new(
        check.right(),
        check.y,
        (apply.x - check.right() - 2.).max(0.),
        check.h,
    );
    if frame.measure(Font::ui(app.fonts.ui_small), &label) <= clip.w {
        ui_text_small(frame, app, clip.x, clip, &label, p.text_dim, clip);
    }
    if enabled {
        frame.rect_clipped(
            apply,
            RADIUS_ROW,
            p.accent
                .alpha(if hover(BatchAction::Apply) { 0.2 } else { 0.11 }),
            area,
        );
        hits.push((apply, DiffTarget::Batch(BatchAction::Apply)));
    }
    ui_text_small(
        frame,
        app,
        apply.x + 9.,
        apply,
        &action,
        if enabled { p.accent } else { p.text_muted },
        apply,
    );
    frame.rect(Rect::new(area.x, list.y - 1., area.w, 1.), p.separator);
    let first = (panel.scroll / ROW_HEIGHT) as usize;
    for (i, row) in review.rows.iter().enumerate().skip(first) {
        let r = Rect::new(
            list.x + 2.,
            list.y + i as f32 * ROW_HEIGHT - panel.scroll,
            (list.w - 6.).max(0.),
            ROW_HEIGHT,
        );
        if r.y >= list.bottom() {
            break;
        }
        let toggle = BatchAction::Toggle(i);
        let select = BatchAction::Select(i);
        let active = i == review.selected;
        draw_button(
            frame,
            p,
            r.inset(1., 1.),
            list,
            hover(toggle) || hover(select),
            active,
        );
        let box_area = Rect::new(r.x, r.y, 30., r.h);
        let name_area = Rect::new(box_area.right(), r.y, (r.w - 30.).max(0.), r.h);
        if review.checkable() {
            icons::checkbox(
                frame,
                center(box_area),
                row.checked.then_some(true),
                p.accent,
                p.text_muted,
                p.popup_bg,
                list,
            );
        }
        let name = row.name.rsplit(['/', '\\']).next().unwrap_or(&row.name);
        let x = draw_file_icon(frame, p, (name_area.x + 2., center(r).1), name, list) + 6.;
        let shown = ellipsize(frame, &row.name, app.fonts.ui, (r.right() - x - 6.).max(0.));
        ui_text(
            frame,
            app,
            x,
            r,
            &shown,
            if !review.checkable() || row.checked {
                p.text
            } else {
                p.text_dim
            },
            list,
        );
        hits.push((
            box_area.intersect(list),
            DiffTarget::Batch(if review.checkable() { toggle } else { select }),
        ));
        hits.push((name_area.intersect(list), DiffTarget::Batch(select)));
    }
    if let Some(thumb) = scrollbar_thumb(list, panel.scroll, total as f32 * ROW_HEIGHT) {
        frame.rounded(thumb, 3., p.scrollbar);
    }
    frame.rect(
        Rect::new(area.right() - 1., area.y, 1., area.h),
        p.separator,
    );
    frame.rect(
        Rect::new(area.x, area.bottom() - 1., area.w, 1.),
        p.separator,
    );
}
