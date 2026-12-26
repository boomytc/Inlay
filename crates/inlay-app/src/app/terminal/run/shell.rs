//! 工具栏运行普通命令时复用交互式 shell。中断请求绑定到具体终端和命令块，
//! 只有原命令结束并收到新提示符后才发送下一条命令。

use std::time::{Duration, Instant};

use inlay_pty::protocol::Block;

use super::*;
use crate::app::terminal::{TabEnd, blocks::rerun_bytes};

#[derive(Debug, Clone, Copy)]
pub(crate) enum RunChoice {
    New(u16),
    Interrupt { tab: u16, block: u32 },
}

pub(in crate::app::terminal) struct Interrupted {
    tab: u16,
    block: u32,
    entry: RunEntry,
    until: Instant,
}

pub(in crate::app::terminal) struct ShellRun {
    pub entry: RunEntry,
    pub block: Option<u32>,
    pub stopped: bool,
}

impl ShellRun {
    pub(in crate::app::terminal) fn new(entry: RunEntry, block: Option<u32>) -> Self {
        Self {
            entry,
            block,
            stopped: false,
        }
    }

    pub(in crate::app::terminal) fn input(&self) -> Vec<u8> {
        let mut bytes = shell_line(&self.entry).into_bytes();
        bytes.push(b'\r');
        bytes
    }

    pub(in crate::app::terminal) fn observe(&mut self, blocks: &[Block]) {
        // 新建的 shell 在启动时尚未报告第一个提示符。
        if self.block.is_none() {
            self.block = blocks.first().map(|b| b.id);
        }
    }
}

fn shell_line(entry: &RunEntry) -> String {
    let kind = if cfg!(windows) {
        ShellKind::PowerShell
    } else {
        ShellKind::Posix
    };
    command_line(&entry.config, kind)
}

impl TermTab {
    pub(crate) fn shell_result(&self, block: &Block) -> Option<bool> {
        let run = self.shell_run.as_ref()?;
        (run.block == Some(block.id) && block.exit.is_some()).then_some(run.stopped)
    }
}

impl App {
    pub(in crate::app) fn rerun_in_tab(&mut self, id: u16) {
        let Some(tab) = self
            .terminal
            .tab()
            .filter(|tab| tab.id == id && !self.terminal.crashed)
        else {
            return;
        };
        if self.terminal.exited_run().is_some() {
            self.request_terminal_restart();
        } else if let Some(run) = &tab.shell_run {
            self.run_in_shell(run.entry.clone());
        }
    }

    pub(super) fn shell_running(&self, entry: &RunEntry) -> bool {
        let Some(tab) = self.terminal.tab() else {
            return false;
        };
        let Some(run) = &tab.shell_run else {
            return false;
        };
        !self.terminal.crashed
            && tab.ended.is_none()
            && run.entry.same(&entry.folder, &entry.config.name)
            && tab
                .blocks
                .last()
                .is_some_and(|b| run.block == Some(b.id) && b.running())
    }

    fn shell_directory_matches(&self, tab: &TermTab, entry: &RunEntry) -> bool {
        let cwd = bytes_path(&tab.cwd);
        let cwd = self
            .editor
            .workspace
            .as_ref()
            .and_then(|ws| ws.links().logical(&cwd))
            .unwrap_or(cwd);
        cwd == run_directory(&entry.config, &entry.folder)
    }

    pub(in crate::app) fn run_in_shell(&mut self, entry: RunEntry) {
        self.run.interrupted = None;
        // 带独立环境的命令不能泄漏到 shell 或历史，控制字符也不能作为按键输入。
        if !entry.config.steps.is_empty() {
            self.start_workflow(entry);
            return;
        }
        if inlay_backend::is_remote(&entry.folder)
            || entry.config.ready.is_some()
            || !entry.config.env.is_empty()
            || shell_line(&entry).chars().any(char::is_control)
        {
            self.start_run(entry);
            return;
        }
        let Some(tab) = self.terminal.tab() else {
            self.open_run_shell(entry, false);
            return;
        };
        if self.terminal.crashed || tab.run.is_some() || tab.ended.is_some() {
            let restart = !self.terminal.crashed
                && tab.run.is_none()
                && matches!(tab.ended, Some(TabEnd::Exited(_)))
                && bytes_path(&tab.cwd) == run_directory(&entry.config, &entry.folder);
            self.open_run_shell(entry, restart);
            return;
        }
        if !self.shell_directory_matches(tab, &entry) {
            self.open_run_shell(entry, false);
            return;
        }
        if self.terminal_at_prompt() && tab.early_blocks.is_none() {
            // 发送后 shell 尚未回报执行时，连续点击不能把下一条命令发给刚启动的进程。
            if tab
                .shell_run
                .as_ref()
                .is_some_and(|run| run.block == tab.blocks.last().map(|b| b.id))
            {
                return;
            }
            self.send_shell_run(entry);
            return;
        }
        let id = tab.id;
        let blocks = tab.early_blocks.as_ref().unwrap_or(&tab.blocks);
        let Some(block) = blocks.last().filter(|b| b.running()) else {
            // 没有命令边界时无法判断中断是否成功，不向现有进程注入按键。
            if tab.busy().is_some() || tab.modes.has(inlay_pty::protocol::Modes::ALT_SCREEN) {
                self.show_alert(
                    t!("terminal-run-unknown"),
                    &shell_line(&entry),
                    vec![
                        AlertButton::new(t!("terminal-run-new")),
                        AlertButton::cancel(t!("common-cancel")),
                    ],
                    None,
                    move |index, _| {
                        (index == 0).then(|| {
                            UserEvent::RunChoice(Box::new(entry.clone()), RunChoice::New(id))
                        })
                    },
                );
            } else {
                self.open_run_shell(entry, false);
            }
            return;
        };
        let choice = RunChoice::Interrupt {
            tab: tab.id,
            block: block.id,
        };
        let message = t!("terminal-run-busy");
        let detail = t!("terminal-run-busy-detail", command = shell_line(&entry));
        let buttons = vec![
            AlertButton::new(t!("terminal-run-new")),
            AlertButton::destructive(t!("terminal-run-interrupt")),
            AlertButton::cancel(t!("common-cancel")),
        ];
        self.show_alert(message, &detail, buttons, None, move |index, _| {
            let action = match index {
                0 => RunChoice::New(id),
                1 => choice,
                _ => return None,
            };
            Some(UserEvent::RunChoice(Box::new(entry.clone()), action))
        });
    }

    fn open_run_shell(&mut self, entry: RunEntry, restart: bool) {
        let dir = run_directory(&entry.config, &entry.folder);
        let focus = self.focus;
        if self.terminal.crashed {
            self.restart_terminal_tab();
        }
        let t = &mut self.terminal;
        t.want_runs.resize(t.want.len(), None);
        t.want_runs.push(Some(entry));
        if restart {
            self.restart_terminal_tab();
        } else {
            self.new_terminal_tab_in(os_bytes(dir.as_os_str()));
        }
        self.focus = focus;
    }

    fn send_shell_run(&mut self, entry: RunEntry) {
        let Some(tab) = self.terminal.tab() else {
            return;
        };
        let Some(prompt) = tab.blocks.last().map(|b| b.id) else {
            return;
        };
        let bytes = rerun_bytes(&shell_line(&entry), tab.modes);
        if let Some(tab) = self.terminal.tab_mut() {
            tab.shell_run = Some(ShellRun::new(entry, Some(prompt)));
        }
        self.terminal_input(bytes);
        if !self.terminal_in_editor() {
            let dock = self.terminal.group_dock(self.terminal.group_at);
            self.reveal_terminal_dock(dock);
            self.set_dock_open(dock, true);
            self.hide_aux_tab(dock);
        }
        self.relayout();
    }

    pub(in crate::app) fn apply_run_choice(&mut self, entry: RunEntry, choice: RunChoice) {
        let (id, block) = match choice {
            RunChoice::New(id) => {
                if self.terminal.tab().is_some_and(|tab| tab.id == id) {
                    self.open_run_shell(entry, false);
                }
                return;
            }
            RunChoice::Interrupt { tab, block } => (tab, block),
        };
        let Some(tab) = self
            .terminal
            .tab()
            .filter(|t| t.id == id && t.ended.is_none())
        else {
            return;
        };
        if self.terminal.crashed
            || tab.early_blocks.is_some()
            || !self.shell_directory_matches(tab, &entry)
        {
            return;
        }
        if self.terminal_at_prompt() {
            self.send_shell_run(entry);
            return;
        }
        if !tab
            .blocks
            .last()
            .is_some_and(|b| b.id == block && b.running())
        {
            return;
        }
        if let Some(tab) = self.terminal.tab_mut()
            && let Some(run) = &mut tab.shell_run
            && run.block == Some(block)
        {
            run.stopped = true;
        }
        self.terminal_input(vec![3]);
        self.run.interrupted = Some(Interrupted {
            tab: id,
            block,
            entry,
            until: Instant::now() + Duration::from_secs(10),
        });
    }

    pub(super) fn check_interrupt_target(&mut self) {
        if !self.terminal.borrowed
            && self
                .run
                .interrupted
                .as_ref()
                .is_some_and(|pending| self.terminal.tab().is_none_or(|tab| tab.id != pending.tab))
        {
            self.run.interrupted = None;
        }
    }

    pub(in crate::app) fn interrupt_run_tick(&mut self, now: Instant) -> Option<Instant> {
        let until = self.run.interrupted.as_ref()?.until;
        if now < until {
            return Some(until);
        }
        self.run.interrupted = None;
        self.flash(t!("terminal-run-expired"));
        None
    }

    pub(in crate::app::terminal) fn resume_interrupted_run(&mut self, id: u16) {
        let Some(pending) = &self.run.interrupted else {
            return;
        };
        if pending.tab != id {
            return;
        }
        let Some(tab) = self
            .terminal
            .tab()
            .filter(|t| t.id == id && !self.terminal.borrowed)
        else {
            self.run.interrupted = None;
            return;
        };
        if Instant::now() >= pending.until {
            self.interrupt_run_tick(Instant::now());
            return;
        }
        let Some(last) = tab.blocks.last() else {
            return;
        };
        if tab.early_blocks.is_some() || last.id == pending.block {
            return;
        }
        if last.running() || !self.shell_directory_matches(tab, &pending.entry) {
            self.run.interrupted = None;
        } else if self.terminal_at_prompt()
            && let Some(pending) = self.run.interrupted.take()
        {
            self.send_shell_run(pending.entry);
        }
    }
}
