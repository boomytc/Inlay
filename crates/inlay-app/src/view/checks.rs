//! 问题和测试停靠区。工具栏优先保留切换、关闭和筛选。
use super::*;
use crate::app::checks::{HEADER, ROW, Target};
use inlay_lsp::Severity;

pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>) {
    app.checks.hits.clear();
    let area = app.checks.area;
    if area.h <= 0. {
        return;
    }
    app.refresh_checks();
    let panel = &app.checks;
    let p = &app.palette;
    frame.surface(area, p.editor_bg);
    let (mx, my) = app.mouse();
    let mut hits = Vec::new();
    let mut x = area.x + 6.;
    let count = panel.rows.len();
    let mut tab = |title: &str, hit: Target, active: bool| {
        let w = frame.measure(Font::ui(app.fonts.ui_small), title) + 17.;
        let close = hit == Target::Close;
        let right = area.right() - if close { 0. } else { 33. };
        if !close && x + w > right {
            return;
        }
        let r = Rect::new(
            if close { area.right() - 32. } else { x },
            area.y + 4.,
            w,
            HEADER - 8.,
        );
        if active || r.contains(mx, my) {
            frame.rect_clipped(
                r,
                5.,
                if active {
                    p.selected_unfocused
                } else {
                    p.hover
                },
                area,
            );
        }
        ui_text_small(
            frame,
            app,
            r.x + 8.,
            r,
            title,
            if active { p.accent } else { p.text },
            area,
        );
        hits.push((r, hit));
        x += w + 3.;
    };
    let caption = |label: &str, on: bool| {
        if on {
            format!("{label}  {count}")
        } else {
            label.to_owned()
        }
    };
    let tests = panel.tests;
    tab(
        &caption(t!("checks-problems"), !tests),
        Target::Problems,
        !tests,
    );
    if app.terminal_enabled() {
        tab(&caption(t!("checks-tests"), tests), Target::Tests, tests);
    }
    tab(
        t!("checks-filter"),
        Target::Filter,
        !panel.filter().is_empty(),
    );
    if tests {
        tab(t!("checks-run"), Target::All, false);
        tab(t!("checks-module"), Target::Module, false);
        tab(t!("checks-retry"), Target::Failures, false);
        tab(t!("checks-rescan"), Target::Refresh, false);
        tab(t!("checks-last"), Target::RerunLast, false);
    } else {
        tab(
            panel
                .severity
                .map_or(t!("checks-level"), crate::app::lsp::diagnostic_label),
            Target::Severity,
            panel.severity.is_some(),
        );
        tab(
            panel.source.map_or(t!("checks-source"), |s| s.name()),
            Target::Source,
            panel.source.is_some(),
        );
        tab("↑", Target::Prev, false);
        tab("↓", Target::Next, false);
    }
    if panel.has_failure_reports() {
        tab(t!("checks-report"), Target::FailureReport, false);
    }
    tab("×", Target::Close, false);
    if tests && let Some(ms) = panel.suite.last_elapsed {
        let text = t!(
            "checks-elapsed",
            duration = crate::app::terminal::format_duration(ms)
        );
        let pos = area.right() - 45. - frame.measure(Font::ui(app.fonts.ui_small), &text);
        if pos > x {
            ui_text_small(
                frame,
                app,
                pos,
                Rect::new(area.x, area.y, area.w, HEADER),
                &text,
                p.text_muted,
                area,
            );
        }
    }
    frame.rect(
        Rect::new(area.x, area.y + HEADER - 1., area.w, 1.),
        p.separator,
    );
    let body = Rect::new(area.x, area.y + HEADER, area.w, area.h - HEADER);
    if count == 0 {
        let text = if tests {
            app.checks.suite.empty_label()
        } else {
            t!("checks-empty")
        };
        ui_text_small(frame, app, area.x + 14., body, text, p.text_muted, body);
    }
    let from = (panel.scroll / ROW) as usize;
    for (i, row) in panel
        .rows
        .iter()
        .enumerate()
        .skip(from)
        .take((body.h / ROW).ceil() as usize + 1)
    {
        let r = Rect::new(
            body.x + 4.,
            body.y + i as f32 * ROW - panel.scroll,
            (body.w - 8.).max(0.),
            ROW,
        );
        let hovered = r.contains(mx, my);
        if let Some(color) = row_color(p, panel.selected == Some(i), false, hovered) {
            frame.rect_clipped(r, 4., color, body);
        }
        let color = match row.severity {
            Severity::Error => p.error,
            Severity::Warning => p.warning,
            Severity::Information => p.accent,
            Severity::Hint => p.text_muted,
        };
        let first = if let Some(test) = row.test {
            let run = Rect::new(r.x, r.y, 32., r.h);
            hits.push((run.intersect(body), Target::Run(test)));
            if run.contains(mx, my) {
                frame.rect_clipped(run, 4., p.selected, body);
            }
            ui_text_small(frame, app, r.x + 9., r, "▶", p.accent, body);
            36.
        } else {
            let label = crate::app::lsp::diagnostic_label(row.severity);
            ui_text_small(frame, app, r.x + 8., r, label, color, body);
            if r.w >= 465. {
                ui_text_small(
                    frame,
                    app,
                    r.x + 92.,
                    r,
                    row.source.name(),
                    p.text_muted,
                    body,
                );
                170.
            } else {
                90.
            }
        };
        let path_w = (r.w * 0.38).min(450.);
        let title = truncate_end(
            frame,
            &row.title,
            app.fonts.ui_small,
            (r.w - first - path_w - 14.).max(0.),
        );
        ui_text_small(
            frame,
            app,
            r.x + first,
            r,
            &title,
            if tests { color } else { p.text },
            body,
        );
        let path = ellipsize(frame, &row.path, app.fonts.ui_small, (path_w - 10.).max(0.));
        ui_text_small(frame, app, r.right() - path_w, r, &path, p.text_muted, body);
        hits.push((r.intersect(body), Target::Row(i)));
    }
    if panel.limit() > 0. {
        let height = (body.h * body.h / (panel.limit() + body.h)).max(12.);
        let y = body.y + (body.h - height) * panel.scroll / panel.limit();
        frame.rect_clipped(
            Rect::new(body.right() - 5., y, 3., height),
            1.5,
            p.text_dim,
            body,
        );
    }
    app.checks.hits = hits;
}
