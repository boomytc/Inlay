//! 文件树工具栏的收起动画：侧栏变窄时按钮滑进「⋯」并淡出，变宽时从「⋯」里滑出来。
//!
//! 按钮的位置和点击判断始终按终点布局（`TreeState::tools`、`TreeState::more`），
//! 这里用 [`SpringPreset::Layout`] 弹簧记录每个按钮显示出来的程度，绘制时据此排布
//! （见 [`crate::layout::folding_tools`]）。拖动分隔条时宽度连续变化，目标会在动画途中反复
//! 改变，经 [`Spring::retarget`] 继承当前位置与速度，途中改向不会跳变。

use super::*;
use crate::app::animation::{Spring, SpringPreset};

/// 文件树工具栏的按钮数（按 [`TreeTool::ALL`] 的长度，不含「⋯」按钮）。
const TOOLS: usize = TreeTool::ALL.len();

/// 工具栏各按钮显示出来的程度：0 表示收起，1 表示完全显示。
#[derive(Debug, Clone, Default)]
pub struct ToolFold {
    /// 各工具（按 [`TreeTool::ALL`] 的顺序）当前的静止值，最后一项是「⋯」按钮。
    shown: [f32; TOOLS + 1],
    /// 各按钮要到达的目标，与 `shown` 相同。
    target: [f32; TOOLS + 1],
    /// 正在过渡的弹簧；已收敛时为 `None`。
    springs: [Option<Spring>; TOOLS + 1],
    /// 是否已经摆好过；第一次（打开目录、启动）直接到位，不从「⋯」中展开。
    placed: bool,
}

impl ToolFold {
    /// 是否正在动。
    pub fn moving(&self) -> bool {
        self.springs.iter().any(|s| s.is_some_and(|sp| !sp.done()))
    }

    /// 直接到达目标，停下动画。
    pub fn settle(&mut self) {
        self.shown = self.target;
        self.springs = [None; TOOLS + 1];
    }

    /// 各工具和「⋯」按钮绘制用的程度（0 到 1）。
    pub fn eased(&self) -> ([f32; TOOLS], f32) {
        let val = |i: usize| {
            self.springs[i]
                .map_or(self.shown[i], Spring::value)
                .clamp(0.0, 1.0)
        };
        let tools = std::array::from_fn(val);
        (tools, val(TOOLS))
    }
}

impl App {
    /// 按这一帧的终点布局（`TreeState::tools`、`TreeState::more`）推进工具栏的收起动画；
    /// 没有打开目录时清空，下次打开时直接到位。
    pub(crate) fn step_tool_fold(&mut self) {
        if self.editor.workspace.is_none() {
            self.motion.tool_fold = ToolFold::default();
            return;
        }

        let kept = self.hits.tree_tools.len();
        let mut target = [0.0; TOOLS + 1];
        target[..kept].fill(1.0);
        target[TOOLS] = if self.hits.tree_more.is_some() {
            1.0
        } else {
            0.0
        };

        let animate = self.animate_ready();
        let fold = &mut self.motion.tool_fold;
        for i in 0..=TOOLS {
            if let Some(spring) = fold.springs[i]
                && spring.done()
            {
                fold.shown[i] = spring.target();
                fold.springs[i] = None;
            }
        }
        fold.target = target;
        if !fold.placed || !animate {
            fold.shown = target;
            fold.springs = [None; TOOLS + 1];
            fold.placed = true;
            return;
        }

        for (i, &tgt) in target.iter().enumerate() {
            let cur = fold.springs[i].map_or(fold.shown[i], Spring::value);
            let prev_target = fold.springs[i].map_or(fold.shown[i], Spring::target);
            if (tgt - prev_target).abs() > 0.001 {
                fold.springs[i] = Some(match fold.springs[i] {
                    Some(prev) => prev.retarget(tgt),
                    None => Spring::unit(cur, tgt, SpringPreset::Layout),
                });
                fold.shown[i] = tgt;
            }
        }
    }
}
