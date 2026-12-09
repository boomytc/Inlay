//! 窗格增减时的过渡：变化之前先画一帧并存下编辑区卡片，新布局画好以后它在上面淡出。新窗格随之
//! 淡入，关掉的窗格随之淡出；内容一开始就在最终的位置，不移动，也不重新断行。

use super::*;
use crate::app::animation::{Spring, SpringPreset};
use cpui_render::Capture;

/// 窗格增减后的过渡：变化之前的编辑区卡片和弹簧。
#[derive(Debug)]
pub(crate) struct PaneMotion {
    before: Capture,
    spring: Spring,
}

impl PaneMotion {
    /// 过渡是否已结束。
    pub(crate) fn done(&self) -> bool {
        self.spring.done()
    }
}

impl App {
    /// 窗格增减之前调用：动态效果开着时把现在的画面画一遍，存下编辑区卡片，开始过渡。
    pub(in crate::app) fn capture_panes(&mut self) {
        let Some(spring) = self.pane_spring() else {
            return;
        };
        self.relayout();
        let card = self.editor_card();
        let Some(mut renderer) = self.frame.renderer.take() else {
            return;
        };
        self.declare_base(&mut renderer);
        let scrolled = self.begin_scroll_frame();
        let mut before = None;
        renderer.draw(|frame| {
            crate::view::draw(self, frame);
            before = Some(frame.capture(card));
        });
        self.end_scroll_frame(scrolled);
        self.frame.renderer = Some(renderer);
        self.panes.motion = before.map(|before| PaneMotion { before, spring });
        self.request_redraw();
    }

    /// 在已画好的新布局上叠加过渡中的旧画面。
    pub(crate) fn draw_pane_motion(&self, frame: &mut cpui_render::Frame<'_>) {
        if let Some(motion) = self.panes.motion.as_ref().filter(|m| !m.done()) {
            let opacity = 1.0 - motion.spring.value();
            frame.blend(&motion.before, 0.0, opacity, 1.0);
        }
    }

    /// 窗格过渡的弹簧；动态效果关闭或没有窗口时为 `None`。
    fn pane_spring(&mut self) -> Option<Spring> {
        #[cfg(test)]
        if self.panes.animate_without_window {
            return Some(Spring::unit(0.0, 1.0, SpringPreset::Layout));
        }
        self.unit_spring(0.0, 1.0, SpringPreset::Layout)
    }
}
