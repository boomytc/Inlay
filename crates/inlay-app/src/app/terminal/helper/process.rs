//! 同一窗口在前一代辅助进程真正退出后才可重新启动。只有用户操作可以重试已失败的服务。

use super::*;
use inlay_host::{ModuleError, ModuleHandle, ResourceLease};
use inlay_modules::{Builtin, Permission, Scope};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::app::terminal) enum Start {
    User,
    Restore,
}

impl App {
    pub(in crate::app::terminal) fn start_terminal(&mut self) {
        self.launch_terminal(Start::User);
    }

    pub(in crate::app::terminal) fn restore_terminal_helper(&mut self) {
        self.launch_terminal(Start::Restore);
    }

    pub(super) fn resume_terminal_start(&mut self) {
        if let Some(start) = self.terminal.deferred.take() {
            self.launch_terminal(start);
        }
    }

    fn launch_terminal(&mut self, start: Start) {
        if !self.terminal_enabled() || self.terminal.client.is_some() {
            return;
        }
        let result = self.link.shared.modules.activate(
            self.settings_modules(),
            Builtin::Terminal,
            Scope::Window(self.module_window()),
            inlay_modules::Capability::Service,
            Permission::Process,
            start == Start::User,
        );
        let owner = match result {
            Ok((owner, true)) => owner,
            Ok((_, false)) => return,
            Err(ModuleError::Releasing) => {
                // 有新请求时才在回收通知后继续，不设置计时器或创建重试线程。
                if start == Start::User || self.terminal.deferred.is_none() {
                    self.terminal.deferred = Some(start);
                }
                return;
            }
            Err(_) => {
                self.terminal.discard_pending_commands();
                return;
            }
        };
        self.terminal.deferred = None;
        self.detect_terminal_shells();
        #[cfg(windows)]
        if !crate::windows::has_conpty() {
            self.start_failed(&owner, t!("terminal-needs-conpty").to_owned());
            return;
        }
        let process = Bundled::current().and_then(|bundle| {
            // 测试程序由 Rust 测试框架接管入口，不能作为辅助进程重启。
            #[cfg(all(debug_assertions, not(test), any(unix, windows)))]
            let bundle = bundle.with_dev_pty(crate::DEV_PTY_ARG);
            inlay_modules::ServiceProvider::provide(&bundle, TERMINAL)
        });
        let proxy = self.link.proxy.clone();
        let wake = move || {
            if let Some(proxy) = &proxy {
                let _ = proxy.send_event(UserEvent::Terminal);
            }
        };
        match process.and_then(|child| Client::attach(child, wake)) {
            Ok(client) => {
                let Ok(client) = self.bind_terminal_client(&owner, client) else {
                    self.terminal.discard_pending_commands();
                    return;
                };
                self.terminal.client = Some(client);
                self.terminal.ready = false;
                self.terminal.error = None;
            }
            Err(error) => {
                let message = match error.kind() {
                    std::io::ErrorKind::NotFound => t!("terminal-helper-missing").to_owned(),
                    std::io::ErrorKind::InvalidData => {
                        t!("terminal-helper-verification-failed").to_owned()
                    }
                    _ => t!("terminal-helper-start-failed", error = error.to_string()),
                };
                self.start_failed(&owner, message);
            }
        }
    }

    fn start_failed(&mut self, owner: &ModuleHandle, message: String) {
        owner.fail(message.clone());
        self.terminal.discard_pending_commands();
        self.terminal.error = Some(message);
        self.release_unused_shells();
    }

    pub(super) fn bind_terminal_client(
        &self,
        owner: &ModuleHandle,
        mut client: Client,
    ) -> Result<ResourceLease<Client>, ModuleError> {
        let reaping = owner.background()?;
        let proxy = self.link.proxy.clone();
        client.on_reaped(move || {
            drop(reaping);
            if let Some(proxy) = proxy {
                let _ = proxy.send_event(UserEvent::Terminal);
            }
        });
        owner.try_own(client, |_| {})
    }
}

impl TerminalPanel {
    /// 进程失败或工作区改变后，重开终端不应替上次操作运行命令。
    pub(in crate::app::terminal) fn discard_pending_commands(&mut self) {
        self.pending_input = None;
        self.want_runs.clear();
        self.run_queue.clear();
        self.workflows.clear();
        self.deferred = None;
    }
}

#[cfg(test)]
impl App {
    /// 离屏用例让前一代服务处于回收中，验证等待启动时的命令队列，不依赖真实辅助进程的位置。
    pub(in crate::app) fn hold_terminal_reap(&self) -> inlay_host::Completion {
        if let Some(client) = &self.terminal.client {
            return client.owner().background().unwrap();
        }
        let (owner, first) = self
            .link
            .shared
            .modules
            .activate(
                self.settings_modules(),
                Builtin::Terminal,
                Scope::Window(self.module_window()),
                inlay_modules::Capability::Service,
                Permission::Process,
                true,
            )
            .unwrap();
        assert!(first);
        owner.background().unwrap()
    }
}
