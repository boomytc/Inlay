//! 打开的目录与文件的测试：快速打开、全局搜索、侧栏与文件树、拖放、标签栏、现场的保存与
//! 恢复、目录监视。

use super::*;

mod checkpoints;
mod chosen;
mod conflict_version;
pub(super) mod folders;
#[cfg(unix)]
mod links;
pub(super) mod loading;
mod new_files;
pub(super) mod outline;
mod outline_state_machine;
mod panes;
pub(super) mod picker;
mod places;
mod project;
pub(super) mod recent;
mod recent_management;
pub(super) mod search;
mod search_dialog;
mod search_no_folder;
mod search_open;
mod search_tree;
pub(super) mod selection;
pub(super) mod session;
pub(super) mod tab_selection;
pub(super) mod tabs;
pub(super) mod tree;
mod tree_drag;
pub(super) mod watch;

/// 通过真实确认框选择第二项，验证直接写盘不再是默认操作。
fn confirm_direct_replacement(app: &mut App) {
    paint(app);
    let alert = app.overlays.alert.as_ref().expect("批量替换必须先确认");
    assert!(!alert.buttons[0].destructive);
    assert!(alert.buttons[1].destructive);
    let r = alert.parts.buttons[1];
    click(app, (r.x + 4.0, r.y + 4.0));
    finish_search(app);
}
