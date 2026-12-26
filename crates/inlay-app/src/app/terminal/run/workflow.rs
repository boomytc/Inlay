//! 阶段内并行。普通任务等待 PTY 退出，常驻任务等待指定回环端口，不依据终端文字。
//! 一个任务组持有确认时的完整配置，项目文件变化不会改变已批准的命令。

use super::super::TerminalPanel;
use super::*;
use inlay_backend::remote;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

pub(super) struct Probe {
    token: Weak<()>,
    id: u16,
    port: u16,
    ok: bool,
}

/// 只检查用户批准的回环端口。远端查询绑定读取任务时的 SSH 连接代次。
fn listening(entry: &RunEntry, port: u16, cancel: &dyn Fn() -> bool) -> Option<bool> {
    if let Some(at) = inlay_backend::locate(&entry.folder) {
        let session = remote::acquire(&at.target)?;
        if Some(session.generation()) != entry.generation {
            return None;
        }
        return remote::loopback_listening(&session, port, cancel).ok();
    }
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream};
    let local = [
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ];
    Some(local.into_iter().any(|addr| {
        !cancel()
            && TcpStream::connect_timeout(&(addr, port).into(), Duration::from_millis(80)).is_ok()
    }))
}

// 窗口共用本机端口和 SSH 连接，同一代次的两个任务组不能同时预检同一空闲端口。
// 直到旧组全部退出或整个终端被回收才释放，取消探测不会提前让下一组使用它。
type Endpoint = (Option<u64>, u16);
static STARTED_PORTS: Mutex<Vec<Endpoint>> = Mutex::new(Vec::new());

#[derive(Default)]
struct PortClaims(Vec<Endpoint>);

impl PortClaims {
    fn reserve(&mut self, generation: Option<u64>, ports: &[u16]) -> Result<(), u16> {
        if ports.is_empty() {
            return Ok(());
        }
        let mut held = STARTED_PORTS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&busy) = ports.iter().find(|&&p| held.contains(&(generation, p))) {
            return Err(busy);
        }
        for &port in ports {
            held.push((generation, port));
            self.0.push((generation, port));
        }
        Ok(())
    }
}

impl Drop for PortClaims {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            STARTED_PORTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|port| !self.0.contains(port));
        }
    }
}

pub(in crate::app::terminal) struct Workflow {
    entry: RunEntry,
    stage: usize,
    tabs: Vec<u16>,
    // 提前进入下一阶段的服务仍属于本组，若提前退出则后续任务也应停止。
    services: Vec<u16>,
    ready: Vec<u16>,
    claims: PortClaims,
    lifetime: Arc<()>,
    stopping: bool,
    restart: Option<RunEntry>,
}

impl Workflow {
    pub(super) fn includes(&self, id: u16) -> bool {
        self.tabs.contains(&id)
    }
    pub(super) fn service_state(&self, id: u16) -> Option<&'static str> {
        if !self.services.contains(&id) {
            return None;
        }
        Some(if self.stopping {
            t!("terminal-service-stopping")
        } else if self.ready.contains(&id) {
            t!("terminal-service-listening")
        } else {
            t!("terminal-service-starting")
        })
    }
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
        if entry.config.ready.is_some() {
            group.services.push(id);
        }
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
            services: Vec::new(),
            ready: Vec::new(),
            claims: PortClaims::default(),
            lifetime: Arc::new(()),
            stopping: false,
            restart: None,
        };
        self.launch_stage(group);
    }

    fn launch_stage(&mut self, mut group: Workflow) {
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
                setup: false,
            };
            let replaces = self.terminal.run_pane(&child, false).map(|(_, id)| id);
            let Some(start) = self.prepare_run(child, replaces) else {
                // 前面已就绪的服务仍受此组管理，构建后续步骤失败也要结束。
                let i = self.terminal.workflows.len();
                self.terminal.workflows.push(group);
                self.stop_workflow(i, None);
                return;
            };
            queue.push(start);
        }
        let ports: Vec<_> = stage.iter().filter_map(|c| c.ready.map(|r| r.0)).collect();
        let reserved = group.claims.reserve(entry.generation, &ports);
        let token = Arc::downgrade(&group.lifetime);
        self.terminal.workflows.push(group);
        if let Err(port) = reserved {
            self.stop_workflow(self.terminal.workflows.len() - 1, None);
            self.notify(
                NoticeKind::Error,
                t!("terminal-service-busy", port = port.to_string()),
            );
            return;
        }
        if ports.is_empty() {
            self.terminal.run_queue.extend(queue);
            self.reveal_run_panel();
            return;
        }
        // 已被其他进程使用的端口不能证明本次启动成功。预检不占用 UI 线程。
        let entry = queue[0].entry.clone();
        let marker = token.clone();
        self.prepare(
            move || {
                let until = Instant::now() + Duration::from_secs(10);
                let cancelled = || marker.strong_count() == 0 || Instant::now() >= until;
                ports
                    .into_iter()
                    .find(|&port| listening(&entry, port, &cancelled) != Some(false) || cancelled())
            },
            move |app, busy| {
                let Some(i) = app.terminal.workflows.iter().position(|w| {
                    !w.stopping && Weak::ptr_eq(&Arc::downgrade(&w.lifetime), &token)
                }) else {
                    return;
                };
                if let Some(port) = busy {
                    app.stop_workflow(i, None);
                    app.notify(
                        NoticeKind::Error,
                        t!("terminal-service-busy", port = port.to_string()),
                    );
                } else if queue.iter().all(|item| app.can_launch_config(&item.entry)) {
                    app.terminal.run_queue.extend(queue);
                    app.reveal_run_panel();
                } else {
                    app.stop_workflow(i, None);
                }
            },
        );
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
        if (!success || group.services.contains(&id)) && !group.stopping {
            self.stop_workflow(i, None);
        } else if group.stopping && group.tabs.is_empty() {
            let restart = self.terminal.workflows.remove(i).restart;
            if let Some(again) = restart {
                self.start_workflow(again);
            }
        } else {
            self.advance_ready_workflow(i);
        }
    }

    fn advance_ready_workflow(&mut self, i: usize) {
        let group = &self.terminal.workflows[i];
        if group.stopping || !group.tabs.iter().all(|id| group.ready.contains(id)) {
            return;
        }
        let last = group.stage + 1 == group.entry.config.steps.len();
        if last && !group.services.is_empty() {
            let name = group.entry.config.name.clone();
            if !group.entry.config.steps[group.stage]
                .iter()
                .any(|c| c.ready.is_some())
            {
                // 例如启动后端与前端再跑测试。最后一个阶段是检查时结束本组启动的服务。
                self.stop_workflow(i, None);
            }
            self.flash(t!("terminal-run-workflow-done", name = name.as_str()));
            self.request_redraw();
            return;
        }
        let mut group = self.terminal.workflows.remove(i);
        group.stage += 1;
        self.launch_stage(group);
    }

    pub(in crate::app::terminal) fn wait_for_service(&mut self, id: u16) {
        let Some(entry) = self.terminal.pane_by_id(id).and_then(|tab| tab.run.clone()) else {
            return;
        };
        let Some((port, timeout)) = entry.config.ready else {
            return;
        };
        let Some(group) = self
            .terminal
            .workflows
            .iter()
            .find(|w| w.tabs.contains(&id))
        else {
            return;
        };
        let token = Arc::downgrade(&group.lifetime);
        let sender = self.run.ready.sender();
        let proxy = self.link.proxy.clone();
        let until = Instant::now() + Duration::from_millis(timeout.into());
        inlay_editor::background::spawn_blocking(move || {
            let cancelled = || token.strong_count() == 0 || Instant::now() >= until;
            let mut ok = false;
            while !cancelled() {
                match listening(&entry, port, &cancelled) {
                    Some(true) => {
                        ok = !cancelled();
                        break;
                    }
                    None => break,
                    Some(false) => std::thread::sleep(
                        until
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(150)),
                    ),
                }
            }
            if token.strong_count() > 0
                && sender
                    .send(Probe {
                        token,
                        id,
                        port,
                        ok,
                    })
                    .is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::RunConfigsLoaded);
            }
        });
    }

    pub(super) fn poll_services(&mut self) {
        while let Ok(probe) = self.run.ready.try_recv() {
            let Some(i) = self.terminal.workflows.iter().position(|w| {
                !w.stopping
                    && Weak::ptr_eq(&Arc::downgrade(&w.lifetime), &probe.token)
                    && w.services.contains(&probe.id)
            }) else {
                continue;
            };
            if !probe.ok || !self.terminal.workflows[i].entry.connected() {
                self.stop_workflow(i, None);
                self.notify(
                    NoticeKind::Error,
                    t!("terminal-service-timeout", port = probe.port.to_string()),
                );
                continue;
            }
            self.terminal.workflows[i].ready.push(probe.id);
            self.advance_ready_workflow(i);
        }
    }

    pub(in crate::app::terminal) fn stop_workflow(&mut self, i: usize, restart: Option<RunEntry>) {
        let t = &mut self.terminal;
        let group = &mut t.workflows[i];
        group.stopping = true;
        group.lifetime = Arc::new(());
        group.restart = restart;
        t.run_queue.retain(|item| !group.owns(&item.entry));
        if group.tabs.is_empty() {
            let restart = t.workflows.remove(i).restart;
            if let Some(entry) = restart {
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
