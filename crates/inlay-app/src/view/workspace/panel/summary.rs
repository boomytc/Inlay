//! 全局搜索结果统计与范围受限提示。
use super::*;

/// 绘制结果统计行：显示「3 个文件中有 12 个结果」等统计，或搜索中、没有结果、出错的状态。
///
/// 没有内容时这一行不占空间（`parts.summary` 高度为 0），不绘制。
pub(super) fn draw_summary(app: &App, frame: &mut Frame<'_>, parts: &PanelParts) {
    if parts.summary.h <= 0.0 {
        return;
    }
    let p = &*app.palette;
    let g = &app.panels.global;
    let engine = &g.engine;
    let row = parts.summary;
    let files = engine.results.len();
    let total = engine.total();
    let searching = engine.is_running() || g.due.is_some();

    let (text, color) = if let Some(error) = engine.error().filter(|_| g.due.is_none()) {
        (error.to_owned(), p.error)
    } else if g.query.text().is_empty() {
        (String::new(), p.text_dim)
    } else if searching && total == 0 {
        (t!("workspace-search-searching").to_owned(), p.text_muted)
    } else if !searching && let Some(reason) = engine.scope_warning() {
        (format!("ⓘ {reason} · {total}"), p.error)
    } else {
        // 截断了、有行因正则回溯过多而放弃查找，或远端没能搜完：计数是下限。
        let more = if engine.is_truncated() || engine.gave_up() || engine.remote_failed() {
            "+"
        } else {
            ""
        };
        let text = if searching {
            t!(
                "workspace-search-summary-searching",
                files = files,
                total = total,
                more = more
            )
        } else {
            t!(
                "workspace-search-summary",
                files = files,
                total = total,
                more = more
            )
        };
        (text, p.text_muted)
    };

    // 文本与输入框里的文字对齐。
    let x = row.x + PANEL_LEFT;
    let max = (parts.query.right() - x).max(0.0);
    let text = ellipsize(frame, &text, app.fonts.ui_small, max);
    ui_text_small(frame, app, x, row, &text, color, row);
}
