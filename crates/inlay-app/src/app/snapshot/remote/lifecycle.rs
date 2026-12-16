//! 在回环服务上同时核对宿主资源和真实连接表。无需网络、外部账号或 Python。

use super::*;
use crate::app::remote::{shell_pending, shell_ready, shell_setup, shells};
use crate::inlay::Inlay;

fn enabled() -> App {
    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app
}

fn count(host: &inlay_host::Host) -> usize {
    host.diagnostics("test")
        .iter()
        .filter(|r| r.id == inlay_modules::Builtin::Remote.spec().id)
        .map(|r| r.resources)
        .sum()
}

#[test]
fn remote_session_belongs_to_both_windows_until_last_close() {
    let _exclusive = exclusive_connections();
    let dir = sample_folder("remote-session-two-windows")
        .canonicalize()
        .unwrap();
    let target = loopback("app-session-shared");
    let root = inlay_backend::virtual_path(&target, dir.as_os_str().as_bytes());
    let mut ui = Inlay::new(None, None);
    let a = ui.add_detached(enabled());
    let b = ui.add_detached(enabled());
    let _anchor = ui.add_detached(enabled());
    let host = ui.app(a).link.shared.modules.clone();
    assert!(ui.app(a).reopen_remote(&root));
    assert!(ui.app(b).reopen_remote(&root.join("src")));
    ui.settle_for_test();
    assert_eq!(count(&host), 2);
    ui.app(a).request_close_window();
    ui.settle_for_test();
    assert_eq!(count(&host), 1);
    assert!(remote::allow_blocking(|| inlay_backend::fs::is_dir(&root)));
    ui.app(b).request_close_window();
    ui.settle_for_test();
    assert_eq!(count(&host), 0);
    assert!(!remote::is_connected(&target));
    assert!(!remote::allow_blocking(|| inlay_backend::fs::is_dir(&root)));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn remote_window_close_cancels_pending_connection_before_another_can_start() {
    let _exclusive = exclusive_connections();
    let mut app = enabled();
    let host = app.link.shared.modules.clone();
    let abort = app.begin_connection_for_test();
    assert_eq!(count(&host), 1);
    app.request_close_window();
    drop(app);
    assert!(abort.is_aborted());
    assert_eq!(count(&host), 0);
    let mut app = enabled();
    let abort = app.begin_connection_for_test();
    app.link.shared.modules.close_window(app.module_window());
    assert!(abort.is_aborted());
    assert_eq!(count(&app.link.shared.modules), 0);
}

#[test]
fn remote_picker_keeps_a_connection_until_cancel_or_handoff_to_window() {
    let _exclusive = exclusive_connections();
    let dir = sample_folder("remote-session-picker")
        .canonicalize()
        .unwrap();
    let target = loopback("app-session-picker");
    let mut app = enabled();
    let host = app.link.shared.modules.clone();
    app.browse_remote_folder(target.clone(), "/".into(), dir.display().to_string());
    assert_eq!(count(&host), 1);
    app.close_picker();
    assert!(!remote::is_connected(&target));
    assert_eq!(count(&host), 0);
    let target = loopback("app-session-picker");
    app.browse_remote_folder(target.clone(), "/".into(), dir.display().to_string());
    app.picker_accept();
    assert_eq!(count(&host), 1);
    assert!(remote::is_connected(&target));
    app.close_folder();
    assert_eq!(count(&host), 0);
    assert!(!remote::is_connected(&target));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn remote_shells_are_lazy_shared_and_cancelled_with_the_last_user() {
    let _exclusive = exclusive_connections();
    let dir = sample_folder("remote-session-shells")
        .canonicalize()
        .unwrap();
    let target = loopback("app-session-shells");
    let root = inlay_backend::virtual_path(&target, dir.as_os_str().as_bytes());
    let mut app = enabled();
    assert!(app.reopen_remote(&root));
    assert!(!shell_pending(&target) && !shell_ready(&target) && shells(&target).is_empty());
    let before = remote::requests(&target);
    app.prepare_remote_shells(&target);
    assert_eq!(before, remote::requests(&target));
    let first = shell_setup::join(remote::acquire(&target).unwrap(), false);
    let second = shell_setup::join(remote::acquire(&target).unwrap(), false);
    assert!(shell_pending(&target));
    assert!(second.1.is_none());
    drop(first.0);
    assert!(shell_pending(&target));
    drop(second.0);
    assert!(!shell_pending(&target));
    remote::allow_blocking(|| first.1.unwrap().run(false));
    assert_eq!(before, remote::requests(&target));
    let (_guard, probe) = shell_setup::join(remote::acquire(&target).unwrap(), false);
    remote::allow_blocking(|| probe.unwrap().run(false));
    assert_eq!(
        before + 1,
        remote::requests(&target),
        "关闭集成时只查询 shell"
    );
    assert!(!shell_ready(&target));
    app.close_folder();
    assert!(!remote::is_connected(&target));
    std::fs::remove_dir_all(dir).unwrap();
}
