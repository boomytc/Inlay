//! 顺序执行阶段，阶段内并行。只根据实际 PTY 的退出消息推进，终端输出不能伪造成功。
//! 一个任务组持有确认时的完整配置，项目文件变化不会改变已批准的命令。

use super::super::TerminalPanel;
use super::*;

pub(in crate::app::terminal) struct Workflow {
    entry: RunEntry,
    stage: usize,
    tabs: Vec<u16>,
    stopping: bool,
    restart: Option<RunEntry>,
}

impl Workflow {
    fn owns(&self, entry: &RunEntry) -> bool {
        entry.step.as_ref().is_some_and(|(name, stage)| {
            self.stage == *stage && self.entry.same(&entry.folder, name)
        })
    }
}

impl TerminalPanel {
    /// 辅助进程准备好后才分配终端编号。已经取消的组合不再建标签。
    pub(in crate::app::terminal) fn register_workflow_tab(
        &mut self,
        entry: &RunEntry,
        id: u16,
    ) -> bool {
        if entry.step.is_none() {
            return true;
        }
        let Some(group) = self
            .workflows
            .iter_mut()
            .find(|g| !g.stopping && g.owns(entry))
        else {
            return false;
        };
        group.tabs.push(id);
        true
    }
}

impl App {
    /// 组内命令仍在运行时复用组合的确认和重跑流程，已结束的组可独立重跑单项。
    pub(in crate::app::terminal) fn restart_run_tab(&mut self, mut config: RunEntry) {
        if let Some(batch) = &config.tests {
            return self.rerun_test_batch(batch);
        }
        if let Some((name, _)) = config.step.take()
            && let Some(group) = self
                .terminal
                .workflows
                .iter()
                .find(|g| g.entry.same(&config.folder, &name))
        {
            self.confirm_config(group.entry.clone());
        } else if inlay_backend::is_remote(&config.folder) {
            self.confirm_config(config);
        } else {
            self.start_run(config);
        }
    }

    pub(super) fn workflow_index(&self, entry: &RunEntry) -> Option<usize> {
        self.terminal
            .workflows
            .iter()
            .position(|g| g.entry.same(&entry.folder, &entry.config.name))
    }

    pub(super) fn start_workflow(&mut self, entry: RunEntry) {
        if let Some(index) = self.workflow_index(&entry) {
            self.stop_workflow(index, Some(entry));
            return;
        }
        if self.terminal.crashed {
            self.restart_terminal_tab();
        }
        let group = Workflow {
            entry,
            stage: 0,
            tabs: Vec::new(),
            stopping: false,
            restart: None,
        };
        self.launch_stage(group);
    }

    fn launch_stage(&mut self, group: Workflow) {
        let entry = &group.entry;
        let Some(stage) = entry.config.steps.get(group.stage) else {
            self.flash(t!(
                "terminal-run-workflow-done",
                name = entry.config.name.as_str()
            ));
            self.request_redraw();
            return;
        };
        let mut queue = Vec::new();
        for command in stage {
            let child = RunEntry {
                folder: entry.folder.clone(),
                config: command.as_ref().clone(),
                generation: entry.generation,
                tests: None,
                step: Some((entry.config.name.clone(), group.stage)),
                detected: false,
            };
            let replaces = self.terminal.run_pane(&child, false).map(|(_, id)| id);
            let Some(start) = self.prepare_run(child, replaces) else {
                return;
            };
            queue.push(start);
        }
        self.terminal.workflows.push(group);
        self.terminal.run_queue.extend(queue);
        self.reveal_run_panel();
    }

    /// 用户关闭终端时不会再收到退出码，取消等待中的重跑，不能把关闭当成旧进程已退出。
    pub(in crate::app::terminal) fn workflow_closed(&mut self, id: u16) {
        if let Some(group) = self
            .terminal
            .workflows
            .iter_mut()
            .find(|g| g.tabs.contains(&id))
        {
            group.restart = None;
            self.workflow_exit(id, false);
        }
    }

    /// 关闭子终端、启动失败、异常中断都与非零退出相同。重跑时等旧进程全部退出。
    pub(in crate::app::terminal) fn workflow_exit(&mut self, id: u16, success: bool) {
        let Some(i) = self
            .terminal
            .workflows
            .iter()
            .position(|g| g.tabs.contains(&id))
        else {
            return;
        };
        let group = &mut self.terminal.workflows[i];
        group.tabs.retain(|tab| *tab != id);
        if !success && !group.stopping {
            self.stop_workflow(i, None);
        } else if group.tabs.is_empty() {
            let mut group = self.terminal.workflows.remove(i);
            if let Some(again) = group.restart {
                self.start_workflow(again);
            } else if !group.stopping {
                group.stage += 1;
                self.launch_stage(group);
            }
        }
    }

    pub(in crate::app::terminal) fn stop_workflow(&mut self, i: usize, restart: Option<RunEntry>) {
        let t = &mut self.terminal;
        let group = &mut t.workflows[i];
        group.stopping = true;
        group.restart = restart;
        t.run_queue.retain(|item| !group.owns(&item.entry));
        if group.tabs.is_empty() {
            let group = t.workflows.remove(i);
            if let Some(entry) = group.restart {
                self.start_workflow(entry);
            }
        } else {
            let ids = group.tabs.clone();
            for id in ids {
                if let Some(at) = self.terminal.group_of(id) {
                    self.stop_run_pane(at, id);
                }
            }
        }
        self.request_redraw();
    }

    /// 连接换代会清除任务队列，停止已独立登录的 SSH 进程，不向新连接重放命令。
    pub(in crate::app) fn cancel_disconnected_runs(&mut self) {
        let enabled = self.remote_enabled();
        let valid = |entry: &RunEntry| entry.connected() && (entry.generation.is_none() || enabled);
        self.terminal.run_queue.retain(|start| valid(&start.entry));
        for i in (0..self.terminal.workflows.len()).rev() {
            if !valid(&self.terminal.workflows[i].entry) {
                self.stop_workflow(i, None);
            }
        }
        let stale: Vec<_> =
            self.terminal
                .all_tabs()
                .flat_map(TermTab::panes)
                .filter(|tab| {
                    (!tab.stopped || tab.rerun)
                        && !matches!(tab.ended, Some(TabEnd::Exited(_)))
                        && tab.run.as_ref().is_some_and(|r| {
                            r.generation.is_some() && r.step.is_none() && !valid(r)
                        })
                })
                .map(|tab| tab.id)
                .collect();
        for id in stale {
            if let Some(at) = self.terminal.group_of(id) {
                self.stop_run_pane(at, id);
            }
        }
    }
}
