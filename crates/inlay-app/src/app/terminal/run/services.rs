//! 服务与端口：只展示当前终端公布的回环地址和已授权的 SSH 转发。
//! 扫描不触网，不用终端输出自动打开网页、启动命令或建立转发。
use super::*;
use crate::app::input::context_menu::MenuLabel;
use crate::app::remote::ports::Loopback;
use crate::app::{PromptKind, TextField};
use crate::system;
use inlay_backend::{Target, remote};
use inlay_pty::protocol::Line;

impl TermTab {
    pub(in crate::app::terminal) fn remember_services(&mut self, first_row: u64) {
        let mut joined = Line::default();
        let mut start = first_row;
        let running = self
            .early_blocks
            .as_ref()
            .unwrap_or(&self.blocks)
            .last()
            .filter(|b| b.running());
        for (i, line) in self.rows.iter().enumerate() {
            if joined.text.is_empty() {
                start = first_row.saturating_add(i as u64);
            }
            if joined.text.len() + line.text.len() > 8192 {
                joined.text.clear();
                continue;
            }
            if !line.wrapped && joined.text.is_empty() && !line.text.contains("http") {
                continue;
            }
            joined.text.push_str(&line.text);
            if line.wrapped {
                continue;
            }
            if joined.text.contains("http") {
                for (_, _, url) in super::super::locate::urls(&joined) {
                    let Some(addr) = Loopback::parse(&url) else {
                        continue;
                    };
                    let origin = addr.origin();
                    let block = running
                        .filter(|b| b.output.is_some_and(|row| row <= start))
                        .map(|b| b.id);
                    if let Some((_, owner)) = self.services.iter_mut().find(|(s, _)| s == &origin) {
                        *owner = block;
                    } else {
                        if self.services.len() >= 16 {
                            self.services.remove(0);
                        }
                        self.services.push((origin, block));
                    }
                }
            }
            joined.text.clear();
        }
    }
}

#[derive(Clone)]
struct Service {
    id: Option<u16>,
    origin: String,
    block: Option<u32>,
    target: Option<Target>,
    generation: Option<u64>,
    mapping: Option<remote::ForwardedPort>,
}
impl Service {
    fn address(&self) -> String {
        let Some(url) = Loopback::parse(&self.origin) else {
            return self.origin.clone();
        };
        if let Some(mapping) = &self.mapping {
            return url.local_url(mapping.local);
        }
        if self.target.is_none() {
            return url.local_url(url.port);
        }
        self.origin.clone()
    }
    fn current(&self, app: &App) -> bool {
        if let Some(host) = &self.target
            && (!app.remote_enabled()
                || self.generation.is_none()
                || self.generation != remote::generation(host))
        {
            return false;
        }
        if let Some(port) = &self.mapping
            && !remote::forwarded_ports().contains(port)
        {
            return false;
        }
        self.id.is_none_or(|id| {
            app.terminal
                .all_tabs()
                .flat_map(TermTab::panes)
                .any(|t| t.id == id && t.remote_target == self.target)
        })
    }
}

enum Row {
    Service(Service),
    Forward(Target, u64),
}
#[derive(Clone, Copy)]
enum Command {
    Open,
    Copy,
    Go,
    Restart,
    Stop,
    Unforward,
}

impl App {
    fn service_terminal(&mut self, id: u16) {
        let Some(group) = self.terminal.group_of(id) else {
            return;
        };
        if self.terminal.editor_at(group).is_none() {
            let dock = self.terminal.group_dock(group);
            self.reveal_terminal_dock(dock);
            self.set_dock_open(dock, true);
            self.hide_aux_tab(dock);
        }
        self.focus_terminal_group(group);
        if let Some(index) = self.terminal.index_of(id) {
            let at = self.terminal.tabs[index]
                .split_order()
                .iter()
                .position(|pane| pane.id == id);
            if let Some(at) = at {
                self.select_terminal_pane(index, at)
            }
        }
    }

    pub(in crate::app) fn show_services(&mut self) {
        let mut entries = Vec::new();
        let mut labels = Vec::new();
        let mut hosts = Vec::new();
        let mut add = |title: String, detail: String, row: Row| {
            labels.push((
                MenuLabel {
                    title,
                    subtitle: Some(detail.clone()),
                    tooltip: Some(detail),
                },
                None,
            ));
            entries.push(row);
        };
        if self.remote_enabled() {
            hosts.extend(
                self.editor
                    .workspace
                    .iter()
                    .flat_map(|ws| ws.folders())
                    .filter_map(|f| inlay_backend::locate(f).map(|at| at.target)),
            );
        }
        let forwards = remote::forwarded_ports();
        let mut shown = Vec::new();
        for tab in self.terminal.all_tabs().flat_map(TermTab::panes) {
            let target = tab.remote_target.clone();
            let generation = tab.remote_generation;
            if let Some(t) = &target {
                if !self.remote_enabled()
                    || generation.is_none()
                    || generation != remote::generation(t)
                {
                    continue;
                }
                if !hosts.contains(t) {
                    hosts.push(t.clone())
                }
            }
            let configured = tab
                .run
                .as_ref()
                .and_then(|e| e.config.ready)
                .map(|(p, _)| format!("http://localhost:{p}"));
            let fallback = configured
                .filter(|s| !tab.services.iter().any(|(url, _)| url == s))
                .map(|s| (s, None));
            for (origin, block) in tab.services.iter().cloned().chain(fallback) {
                let Some(url) = Loopback::parse(&origin) else {
                    continue;
                };
                let mapping = forwards
                    .iter()
                    .find(|m| {
                        Some(&m.target) == target.as_ref()
                            && m.port == url.port
                            && m.host == url.host
                    })
                    .cloned();
                let name = target
                    .as_ref()
                    .map_or(t!("terminal-service-local"), Target::as_str);
                let mut title = format!("{name} · {origin}");
                if let Some(m) = &mapping {
                    title.push_str(&format!(" → localhost:{}", m.local));
                    shown.push(m.clone());
                }
                let status = if tab.ended.is_some() || self.terminal.crashed {
                    t!("terminal-service-ended")
                } else if let Some(state) = self
                    .terminal
                    .workflows
                    .iter()
                    .find_map(|g| g.service_state(tab.id))
                {
                    state
                } else {
                    tab.label()
                };
                let cwd = bytes_path(&tab.cwd);
                let detail = if tab.cwd.is_empty() {
                    status.to_owned()
                } else {
                    format!("{} · {}", status, inlay_backend::native_lossy(&cwd))
                };
                add(
                    title,
                    detail,
                    Row::Service(Service {
                        id: Some(tab.id),
                        origin,
                        block,
                        target: target.clone(),
                        generation,
                        mapping,
                    }),
                );
            }
        }
        for map in forwards {
            if !hosts.contains(&map.target) || shown.contains(&map) {
                continue;
            }
            let title = format!(
                "{} · {}:{} → localhost:{}",
                map.target.as_str(),
                map.host,
                map.port,
                map.local
            );
            let host = if map.host.contains(':') {
                format!("[{}]", map.host)
            } else {
                map.host.clone()
            };
            add(
                title,
                t!("terminal-service-mapping").to_owned(),
                Row::Service(Service {
                    id: None,
                    block: None,
                    origin: format!(
                        "{}://{host}:{}",
                        if map.https { "https" } else { "http" },
                        map.port
                    ),
                    target: Some(map.target.clone()),
                    generation: Some(map.generation),
                    mapping: Some(map),
                }),
            );
        }
        hosts.sort_by(|x, y| x.as_str().cmp(y.as_str()));
        hosts.dedup();
        for host in hosts {
            if let Some(g) = remote::generation(&host) {
                add(
                    t!("terminal-service-forward").to_owned(),
                    host.as_str().to_owned(),
                    Row::Forward(host, g),
                );
            }
        }
        if entries.is_empty() {
            self.flash(t!("terminal-service-empty"));
            return;
        }
        self.show_choices(labels, move |app, i| match &entries[i] {
            Row::Forward(host, g) => app.open_prompt(
                PromptKind::ForwardService(host.clone(), *g),
                TextField::default(),
            ),
            Row::Service(item) => app.service_actions(item.clone()),
        });
    }
    pub(in crate::app) fn forward_service(&mut self, target: Target, generation: u64, input: &str) {
        if !self.remote_enabled() || remote::generation(&target) != Some(generation) {
            self.flash(t!("terminal-service-gone"));
            return;
        }
        let value = input.trim();
        let raw = match value.parse::<u16>() {
            Ok(port) => format!("http://localhost:{port}"),
            Err(_) => value.to_owned(),
        };
        let Some(url) = Loopback::parse(&raw) else {
            self.flash(t!("terminal-service-invalid"));
            return;
        };
        self.forward_service_url(target, &url.origin(), false, Some(generation));
    }

    fn service_actions(&mut self, service: Service) {
        use Command::*;
        let mut items = vec![
            (t!("terminal-service-open"), Open),
            (t!("terminal-service-copy"), Copy),
        ];
        let mut entry = None;
        let mut shell_block = None;
        let workflow = service
            .id
            .is_some_and(|id| self.terminal.workflows.iter().any(|g| g.includes(id)));
        if let Some(tab) = service.id.and_then(|id| self.terminal.pane_by_id(id)) {
            items.push((t!("terminal-service-terminal"), Go));
            let shell = tab.shell_run.as_ref().filter(|r| {
                r.block.is_some()
                    && r.block == service.block
                    && !r.stopped
                    && tab.ended.is_none()
                    && tab.early_blocks.is_none()
                    && tab
                        .blocks
                        .last()
                        .is_some_and(|b| Some(b.id) == r.block && b.running())
            });
            if let Some(run) = tab
                .run
                .as_ref()
                .filter(|r| r.tests.is_none() && (r.step.is_none() || workflow))
                .or_else(|| shell.map(|r| &r.entry))
            {
                shell_block = shell.and_then(|r| r.block);
                entry = Some(run.clone());
                let group = run.step.is_some();
                items.push((
                    if group {
                        t!("terminal-service-restart-group")
                    } else {
                        t!("terminal-restart")
                    },
                    Restart,
                ));
                if tab.ended.is_none() {
                    items.push((
                        if group {
                            t!("terminal-service-stop-group")
                        } else {
                            t!("terminal-service-stop")
                        },
                        Stop,
                    ));
                }
            }
        }
        if service.mapping.is_some() {
            items.push((t!("terminal-service-unforward"), Unforward));
        }
        self.choose_titles(
            items.iter().map(|(s, _)| s.to_string()).collect(),
            move |app, i| {
                if !service.current(app) {
                    app.flash(t!("terminal-service-gone"));
                    return;
                }
                match items[i].1 {
                    Copy => app.set_clipboard(service.address(), false),
                    Open => {
                        if let Some(target) = service.target.clone() {
                            app.forward_service_url(
                                target,
                                &service.origin,
                                true,
                                service.generation,
                            );
                        } else if let Err(e) = system::open_url(&service.address()) {
                            app.notify(
                                NoticeKind::Error,
                                t!("terminal-link-open-failed", error = e.to_string()),
                            );
                        }
                    }
                    Unforward => {
                        let Some(port) = service.mapping.clone() else {
                            return;
                        };
                        app.prepare(
                            move || remote::stop_forwarded_port(&port),
                            |app, result| match result {
                                Ok(()) => app.flash(t!("terminal-service-unforwarded")),
                                Err(e) => app.notify(NoticeKind::Error, e.to_string()),
                            },
                        );
                    }
                    Go => {
                        if let Some(id) = service.id {
                            app.service_terminal(id)
                        }
                    }
                    action @ (Restart | Stop) => {
                        let Some(id) = service.id else { return };
                        if let (Some(block), Some(run)) = (shell_block, entry.as_ref()) {
                            app.service_terminal(id);
                            let valid = app.terminal.tab().is_some_and(|tab| {
                                tab.id == id
                                    && tab.early_blocks.is_none()
                                    && tab
                                        .shell_run
                                        .as_ref()
                                        .is_some_and(|s| s.block == Some(block) && &s.entry == run)
                            }) && app.shell_running(run);
                            if !valid {
                                app.flash(t!("terminal-service-gone"));
                                return;
                            }
                            if matches!(action, Stop) {
                                if let Some(shell) = app
                                    .terminal
                                    .tab_mut()
                                    .and_then(|tab| tab.shell_run.as_mut())
                                {
                                    shell.stopped = true;
                                }
                                app.terminal_input(vec![3])
                            } else {
                                app.run_in_shell(run.clone())
                            }
                            return;
                        }
                        let Some(run) = entry.clone().filter(|r| {
                            app.terminal
                                .pane_by_id(id)
                                .is_some_and(|tab| tab.run.as_ref() == Some(r))
                        }) else {
                            return;
                        };
                        let index = app.terminal.workflows.iter().position(|g| g.includes(id));
                        if let Some(i) = index {
                            if matches!(action, Stop) {
                                app.stop_workflow(i, None)
                            } else {
                                app.restart_run_tab(run)
                            }
                        } else if matches!(action, Stop) {
                            if let Some(group) = app.terminal.group_of(id) {
                                app.stop_run_pane(group, id)
                            }
                        } else if run.step.is_some() {
                            app.flash(t!("terminal-service-gone"));
                        } else {
                            app.restart_run_tab(run)
                        }
                    }
                }
            },
        );
    }
}
