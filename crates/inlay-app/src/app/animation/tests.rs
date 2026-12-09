//! 动画测试所用的固定时钟。

use super::*;

impl Clock {
    /// 创建已用时间固定为 `at` 的时钟，仅用于测试。
    pub(in crate::app) fn frozen(at: Duration, duration: Duration) -> Clock {
        Clock {
            frozen: Some(at),
            ..Clock::new(duration)
        }
    }
}

#[test]
fn tooltip_warmup_skips_delay_within_window_and_resets_after_expiry() {
    use crate::app::Hover;
    use inlay_config::Config;
    use inlay_editor::Editor;

    let mut app = App::for_test(Editor::default(), Config::default());

    // 首次冷悬停工具栏按钮：需等待 TOOLTIP_DELAY，不立即显示。
    app.set_hover(Hover::SidebarButton);
    assert!(!app.overlays.tooltip.shown);
    assert!(!app.overlays.tooltip.warm_active);

    // 模拟该提示已显示出画面，随后移到另一个工具栏按钮（预热窗口内）：立即显示。
    app.overlays.tooltip.shown = true;
    *app.overlays.tooltip.last.borrow_mut() = Some((
        Rect::new(0.0, 0.0, 24.0, 24.0),
        "Sidebar".to_owned(),
        TipPlace::Below,
    ));
    app.set_hover(Hover::TabList);
    assert!(app.overlays.tooltip.shown);
    assert!(app.overlays.tooltip.warm_active);
    assert_eq!(app.tooltip_opacity(), 1.0);

    // 超过 300ms 预热期后移到下一按钮：恢复冷等待。
    app.overlays.tooltip.warm_until =
        Some(Instant::now() - TOOLTIP_WARMUP - Duration::from_millis(1));
    app.set_hover(Hover::Browser);
    assert!(!app.overlays.tooltip.shown);
    assert!(!app.overlays.tooltip.warm_active);
}

#[test]
fn tooltip_warmup_strictly_excludes_lsp_diagnostic() {
    use crate::app::Hover;
    use inlay_config::Config;
    use inlay_editor::Editor;

    let mut app = App::for_test(Editor::default(), Config::default());
    app.overlays.tooltip.warm_until = Some(Instant::now() + TOOLTIP_WARMUP);

    // 即使处于 UI 按钮预热窗口内，LspDiagnostic 也绝不能跳过 500ms 延迟。
    app.set_hover(Hover::LspDiagnostic(0));
    assert!(!app.overlays.tooltip.shown);
    assert!(!app.overlays.tooltip.warm_active);

    // 离开已显示的 LspDiagnostic 也不触发预热窗口。
    app.overlays.tooltip.warm_until = None;
    app.overlays.tooltip.shown = true;
    *app.overlays.tooltip.last.borrow_mut() = Some((
        Rect::new(0.0, 0.0, 24.0, 24.0),
        "Diag".to_owned(),
        TipPlace::Below,
    ));
    app.set_hover(Hover::SidebarButton);
    assert!(app.overlays.tooltip.warm_until.is_none());
    assert!(!app.overlays.tooltip.shown);
    assert!(!app.overlays.tooltip.warm_active);
}
