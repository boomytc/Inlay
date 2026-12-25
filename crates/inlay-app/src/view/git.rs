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

use crate::app::{PickerPart, SyncState};
use crate::view::{App, Frame, Rect, center, draw_button, icons};
use inlay_i18n::t;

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

/// 状态栏与提交侧栏共用同步提示，包含操作进度或上游分支。
pub(super) fn sync_tooltip(app: &App) -> String {
    let upstream = (app.git.branches.iter())
        .find(|b| b.current)
        .and_then(|b| b.upstream.as_deref())
        .unwrap_or_default();
    match (app.git.branch.running.as_deref(), app.git_sync_state()) {
        (Some(task), _) => t!("workspace-status-branch-running", task = task),
        (None, SyncState::Publish) => t!("git-tip-publish").to_owned(),
        (None, SyncState::InSync) => t!("git-tip-in-sync", upstream = upstream),
        (None, SyncState::Push(count)) => {
            t!("git-tip-push", count = count, upstream = upstream)
        }
        (None, SyncState::Pull(count)) => {
            t!("git-tip-pull", count = count, upstream = upstream)
        }
        (None, SyncState::Both { ahead, behind }) => t!(
            "git-tip-both",
            ahead = ahead,
            behind = behind,
            upstream = upstream
        ),
        (None, SyncState::NoRemote) => t!("git-auth-configure-remote").to_owned(),
        (None, SyncState::Hidden) => t!("git-tip-fetch").to_owned(),
    }
}
