//! Git 模块的绘制：提交视图、日志标签、行号栏改动的卡片、文件里的合并冲突。
//!
//! 提交视图在侧栏，日志标签占一个编辑器标签页，改动卡片浮在编辑区上，合并冲突画在文件内容里。
//! 要画的数据（状态、日志、选中的提交、冲突位置）都在 `crate::app::git` 的字段里，这里只读取
//! 和绘制，并把可点击的范围写回 `App`。

pub(super) mod changes;
pub(crate) mod commit;
pub(super) mod log;
pub(super) mod merge;
pub(super) mod panel;
pub(super) mod picker;
pub(super) mod track;

use crate::app::PickerPart;
use crate::view::{App, Frame, Rect, center, draw_button, icons};

const REMOTE_TOOLS: [PickerPart; 3] = [PickerPart::Fetch, PickerPart::Pull, PickerPart::Push];

/// 提交历史和仓库日志共用图标、可用状态和悬停反馈。
fn draw_remote_tool(
    app: &App,
    frame: &mut Frame<'_>,
    part: PickerPart,
    rect: Rect,
    clip: Rect,
    hovered: bool,
) {
    let p = &*app.palette;
    let enabled = app.picker_action_enabled(part);
    draw_button(frame, p, rect, clip, enabled && hovered, false);
    let color = if !enabled {
        p.text_dim
    } else if hovered {
        p.text
    } else {
        p.text_muted
    };
    match part {
        PickerPart::Push => icons::push_small(frame, center(rect), color, clip),
        PickerPart::Pull => icons::pull_small(frame, center(rect), color, clip),
        PickerPart::Fetch => icons::fetch_small(frame, center(rect), color, clip),
        _ => unreachable!(),
    }
}
