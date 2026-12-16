//! 本机 Shell 探测由设置页和终端共同使用，不能占用 PTY 首次激活的句柄。

use super::{App, ShellChoice, detect};
use crate::app::UserEvent;
use crate::layout::SettingsPage;
use inlay_host::{Cleanup, Completion, ModuleError, ResourceLease, Ticket};
use inlay_modules::{Builtin, Capability, Permission, Scope};
use inlay_tools::shell::Cancel;

#[derive(Default)]
pub(crate) enum LocalShells {
    #[default]
    Idle,
    /// 旧版检查正在回收子进程，收到完成通知后再尝试。
    Waiting,
    Loading(Cleanup),
    Ready(ResourceLease<Vec<ShellChoice>>),
}

impl std::ops::Deref for LocalShells {
    type Target = [ShellChoice];
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Ready(shells) => shells,
            _ => &[],
        }
    }
}

#[derive(Debug)]
pub(crate) struct Detected {
    ticket: Ticket,
    choices: Vec<ShellChoice>,
}

struct Probe {
    ticket: Ticket,
    cancel: Cancel,
    completion: Completion,
}

impl Probe {
    fn run(self, detect: impl FnOnce(&Cancel) -> Vec<ShellChoice>) -> Detected {
        let choices = if self.cancel.is_cancelled() {
            Vec::new()
        } else {
            detect(&self.cancel)
        };
        drop(self.completion);
        Detected {
            ticket: self.ticket,
            choices,
        }
    }
}

impl App {
    #[cfg(test)]
    pub(in crate::app) fn shells_requested(&self) -> bool {
        !matches!(self.terminal.shells, LocalShells::Idle)
    }

    /// 用户离开设置页且没有活动终端时，结束本窗口的探测并释放候选。
    pub(in crate::app) fn release_unused_shells(&mut self) {
        let shown = self.settings.open && self.settings.selected.page() == SettingsPage::Terminal;
        if !shown && self.terminal.client.is_none() {
            self.terminal.shells = LocalShells::Idle;
        }
    }

    fn begin_shell_detection(&mut self) -> Option<Probe> {
        if !matches!(self.terminal.shells, LocalShells::Idle) {
            return None;
        }
        let owner = match self.link.shared.modules.acquire(
            self.settings_modules(),
            Builtin::TerminalShells,
            Scope::Window(self.module_window()),
            Capability::Service,
            if cfg!(windows) {
                Permission::Process
            } else {
                Permission::File
            },
        ) {
            Ok((owner, _)) => owner,
            Err(ModuleError::Releasing) => {
                self.terminal.shells = LocalShells::Waiting;
                return None;
            }
            Err(_) => return None,
        };
        let completion = owner.background().ok()?;
        let cancel = Cancel::default();
        let signal = cancel.clone();
        self.terminal.shells =
            LocalShells::Loading(owner.on_release(move || signal.cancel()).ok()?);
        Some(Probe {
            ticket: owner.ticket(0),
            cancel,
            completion,
        })
    }

    /// 启动终端或进入终端设置时按需检测，不额外创建专属线程。
    pub(in crate::app) fn detect_terminal_shells(&mut self) {
        let Some(proxy) = self.link.proxy.clone() else {
            return;
        };
        let Some(probe) = self.begin_shell_detection() else {
            return;
        };
        inlay_editor::background::spawn_blocking(move || {
            let _ = proxy.send_event(UserEvent::TerminalShells(probe.run(detect)));
        });
    }

    pub(in crate::app) fn accept_terminal_shells(&mut self, found: Detected) {
        if !self.terminal_enabled() {
            self.terminal.shells = LocalShells::Idle;
            return;
        }
        match &self.terminal.shells {
            LocalShells::Waiting => {
                self.terminal.shells = LocalShells::Idle;
                self.detect_terminal_shells();
            }
            LocalShells::Loading(job) if job.owner().accepts(&found.ticket, 0) => {
                job.owner().ready();
                if let Ok(items) = job.owner().try_own(found.choices, Vec::clear) {
                    self.terminal.shells = LocalShells::Ready(items);
                    self.request_redraw();
                }
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn set_shells_for_test(&mut self, shells: Vec<ShellChoice>) {
        self.terminal.shells = LocalShells::Idle;
        let probe = self.begin_shell_detection().unwrap();
        self.accept_terminal_shells(probe.run(|_| shells));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(name: &str) -> Vec<ShellChoice> {
        vec![ShellChoice {
            name: name.into(),
            command: name.into(),
        }]
    }

    #[test]
    fn discovery_does_not_claim_the_pty_and_releases_results_when_disabled() {
        let mut app = App::for_test(Default::default(), Default::default());
        app.config.terminal_enabled = Some(false);
        assert!(app.begin_shell_detection().is_none());
        app.config.terminal_enabled = Some(true);
        let probe = app.begin_shell_detection().unwrap();
        assert!(app.begin_shell_detection().is_none());
        let found = probe.run(|_| choices("old"));
        let old = found.ticket.clone();
        app.accept_terminal_shells(found);
        let host = app.link.shared.modules.clone();
        let diagnostics = host.diagnostics("test");
        assert!(
            diagnostics
                .iter()
                .any(|d| d.id == Builtin::TerminalShells.spec().id && d.resources == 1)
        );
        assert!(
            !diagnostics
                .iter()
                .any(|d| d.id == Builtin::Terminal.spec().id)
        );
        app.config.terminal_enabled = Some(false);
        app.stop_terminal();
        assert!(old.cancelled() && app.terminal.shells.is_empty());
        assert!(
            !host
                .diagnostics("test")
                .iter()
                .any(|d| d.id == Builtin::TerminalShells.spec().id)
        );
    }

    #[test]
    fn queued_discovery_is_cancelled_and_cannot_overwrite_a_later_retry() {
        let mut app = App::for_test(Default::default(), Default::default());
        app.config.terminal_enabled = Some(true);
        let old = app.begin_shell_detection().unwrap();
        app.stop_terminal();
        assert!(old.cancel.is_cancelled());
        assert!(app.begin_shell_detection().is_none());
        assert!(matches!(app.terminal.shells, LocalShells::Waiting));
        let stale = old.run(|_| panic!("cancelled work must not run"));
        app.accept_terminal_shells(Detected {
            ticket: stale.ticket.clone(),
            choices: Vec::new(),
        });
        let fresh = app.begin_shell_detection().unwrap();
        app.accept_terminal_shells(stale);
        app.accept_terminal_shells(fresh.run(|_| choices("new")));
        assert_eq!(app.terminal.shells[0].name, "new");
        app.release_unused_shells();
        assert!(app.terminal.shells.is_empty());
        let busy = app.begin_shell_detection().unwrap();
        app.link.shared.modules.close_window(app.module_window());
        assert!(busy.ticket.cancelled() && busy.cancel.is_cancelled());
    }
}
