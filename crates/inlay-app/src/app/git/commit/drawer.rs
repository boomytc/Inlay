//! 提交视图底部可收起的一组行（储藏、工作树）共用的状态：是否展开，以及高度的弹簧过渡。
//!
//! 展开、收起及高度变化使用 [`SpringPreset::Layout`] 弹簧，途中改向时继承位置与速度。

use super::*;
use crate::app::animation::{Spring, SpringPreset};

/// 一组的标题行离一组上沿的距离（逻辑像素）：上沿 1 像素的分隔线之下再留 [`STASH_GAP`]。
pub(crate) const DRAWER_TOP: f32 = 1.0 + STASH_GAP;
/// 一组收起时的高度（逻辑像素）：分隔线和标题一行，标题上下各留 [`STASH_GAP`]。
pub(crate) const DRAWER_CLOSED: f32 = DRAWER_TOP + COMMIT_ROW + STASH_GAP;

/// 一组的展开状态和高度的弹簧过渡。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Drawer {
    /// 是否展开。
    pub(crate) open: bool,
    /// 高度的弹簧过渡；不在过渡中时为 `None`。
    pub(crate) motion: Option<Spring>,
    /// 上一帧的终点高度（逻辑像素），见 [`Drawer::track`]。
    pub(crate) settled: f32,
}

impl Drawer {
    pub(crate) fn new(open: bool) -> Drawer {
        Drawer {
            open,
            motion: None,
            settled: 0.0,
        }
    }

    /// 返回终点高度为 `settled` 时当前的高度（逻辑像素），过渡中按弹簧插值。
    pub(crate) fn height(&self, settled: f32) -> f32 {
        self.motion.map_or(settled, Spring::value)
    }

    /// 返回标题上箭头的角度比例：0 朝右（收起），1 朝下（展开），随当前高度变化。
    ///
    /// `span` 是展开时标题下面各行的总高度（逻辑像素）。
    pub(crate) fn chevron(&self, settled: f32, span: f32) -> f32 {
        if span <= 0.0 {
            return 0.0;
        }
        ((self.height(settled) - DRAWER_CLOSED) / span).clamp(0.0, 1.0)
    }

    /// 终点高度变为 `settled` 时从当前高度和速度开始过渡；`animate` 为假时直接到位。
    pub(crate) fn track(&mut self, settled: f32, animate: bool) {
        let old = std::mem::replace(&mut self.settled, settled);
        if (settled - old).abs() < 0.5 {
            return;
        }
        if animate {
            let from = self.motion.map_or(old, Spring::value);
            self.motion = Some(match self.motion {
                Some(prev) => prev.retarget(settled),
                None => Spring::new(from, settled, 0.0, SpringPreset::Layout),
            });
        } else {
            self.motion = None;
        }
    }

    /// 收起或展开，从高度 `from` 开始向新终点 `settled` 过渡。
    pub(crate) fn toggle(&mut self, from: f32, settled: f32, animate: bool) {
        self.open = !self.open;
        self.settled = settled;
        self.motion = if animate {
            Some(match self.motion {
                Some(prev) => prev.retarget(settled),
                None => Spring::new(from, settled, 0.0, SpringPreset::Layout),
            })
        } else {
            None
        };
    }
}
