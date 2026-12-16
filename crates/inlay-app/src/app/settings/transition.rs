//! 配置提案在结束终端任务前由所有窗口一起审查。用户同意之前，开关、各项配置、
//! 导入备份和终端会话都不改变。已保存的外部文件由其作者掌控，取消时只放弃重载。

use super::*;
use crate::app::terminal::TabEnd;
use inlay_config::PreparedImport;

/// 导入携带读到的同一份内容，避免确认之后再次读取已变化的来源文件。
pub(super) enum Change {
    Save(Config),
    Reload(Config),
    Import(PreparedImport),
}

impl Change {
    fn config(&self) -> &Config {
        match self {
            Self::Save(config) | Self::Reload(config) => config,
            Self::Import(plan) => plan.config(),
        }
    }
}

/// 任务属于一个窗口、一面终端和一次命令。命令切换后须重新征求同意。
#[derive(PartialEq)]
struct Program {
    window: u64,
    tab: u16,
    command: Option<u32>,
    /// ConPTY 无法查询前台进程时为空。之后收到实际命令时需要重新确认。
    label: Option<String>,
}

pub(super) struct Pending {
    before: Config,
    change: Change,
    offered: Vec<Program>,
    asking: Option<Arc<()>>,
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pending")
            .field("programs", &self.offered.len())
            .finish_non_exhaustive()
    }
}

impl App {
    /// 编辑器中保存的配置、写回时合并到的手动修改都经过这里。
    pub(crate) fn adopt_config(&mut self, config: Config) {
        self.submit_change(Change::Reload(config));
    }

    pub(super) fn submit_change(&mut self, change: Change) {
        if !self.terminal_enabled() || change.config().terminal_enabled == Some(true) {
            self.cancel_terminal_change();
            self.commit_change(change);
            return;
        }
        // 同一份重载通知或其他窗口的重复点击不能绕过正在进行的询问。
        if self.settings.terminal_change.is_some()
            || self.link.shared.terminal_review.get().is_some()
        {
            return;
        }
        self.settings.terminal_change = Some(Box::new(Pending {
            before: self.config.clone(),
            change,
            offered: Vec::new(),
            asking: None,
        }));
        self.schedule_terminal_review();
    }

    fn schedule_terminal_review(&mut self) {
        if let Some(key) = self.link.key {
            self.link.shared.terminal_review.set(Some(key));
        } else {
            // 尚未加入 Inlay 的独立窗口没有其他使用者，也不会经过 settle。
            self.review_terminal_change(std::iter::empty());
        }
    }

    fn cancel_terminal_change(&mut self) {
        if self.settings.terminal_change.take().is_some() {
            self.link.shared.terminal_review.set(None);
        }
    }

    fn collect_running_programs(&self, programs: &mut Vec<Program>, conpty: bool) {
        if !self.terminal_enabled() || self.config.terminal_confirm_close == Some(false) {
            return;
        }
        let window = self.module_window();
        for tab in self.terminal.all_tabs().flat_map(|tab| tab.panes()) {
            // Windows 的 cmd 和未注入集成脚本的 shell 可能没有命令块或进程名。
            // 只有停用整个模块时按未知状态保护会话，保留标签忙碌标记和按键的语义。
            let label = tab.busy();
            let unknown = conpty
                && !self.terminal.crashed
                && tab.process.is_empty()
                && !matches!(tab.ended, Some(TabEnd::Exited(_)));
            if label.is_some() || unknown {
                programs.push(Program {
                    window,
                    tab: tab.id,
                    command: tab.blocks.last().map(|b| b.id),
                    label: label.map(str::to_owned),
                });
            }
        }
    }

    /// 仅收到停用请求或用户答复时执行。其他窗口在对话框打开期间仍能启动新任务。
    pub(crate) fn review_terminal_change<'a>(&mut self, peers: impl Iterator<Item = &'a App>) {
        self.review_terminal_sessions(peers, cfg!(windows));
    }

    fn review_terminal_sessions<'a>(&mut self, peers: impl Iterator<Item = &'a App>, conpty: bool) {
        let Some(mut plan) = self.settings.terminal_change.take() else {
            self.link.shared.terminal_review.set(None);
            return;
        };
        if plan.asking.is_some() {
            self.settings.terminal_change = Some(plan);
            return;
        }
        self.link.shared.terminal_review.set(None);
        if plan.before != self.config {
            return;
        }
        let mut busy = Vec::new();
        self.collect_running_programs(&mut busy, conpty);
        for peer in peers {
            peer.collect_running_programs(&mut busy, conpty);
        }
        if busy.iter().all(|program| plan.offered.contains(program)) {
            self.commit_change(plan.change);
            return;
        }
        let message = if busy.iter().any(|program| program.label.is_none()) {
            t!("terminal-disable-unknown").to_owned()
        } else {
            t!("terminal-disable-confirm", count = busy.len())
        };
        let token = Arc::new(());
        plan.offered = busy;
        plan.asking = Some(Arc::clone(&token));
        let shown = self.show_confirm(
            &message,
            t!("terminal-disable-confirm-detail"),
            t!("terminal-disable-confirm-action"),
            move |approved| {
                let token = Arc::clone(&token);
                Some(UserEvent::Completed(Completion(Box::new(move |app| {
                    app.answer_terminal_change(&token, approved);
                }))))
            },
        );
        if shown {
            self.settings.terminal_change = Some(plan);
            self.link.shared.terminal_review.set(self.link.key);
        }
    }

    fn answer_terminal_change(&mut self, token: &Arc<()>, approved: bool) {
        let Some(plan) = self.settings.terminal_change.as_mut() else {
            return;
        };
        if !plan
            .asking
            .as_ref()
            .is_some_and(|held| Arc::ptr_eq(token, held))
        {
            return;
        }
        plan.asking = None;
        if approved {
            self.schedule_terminal_review();
        } else {
            self.cancel_terminal_change();
        }
    }

    fn commit_change(&mut self, change: Change) {
        match change {
            Change::Save(config) => {
                self.apply_config(config);
                self.settings.error = None;
                self.save_config();
            }
            Change::Reload(config) => {
                self.store.saved_config = config.clone();
                if self.config != config {
                    self.store.config_rev += 1;
                    // Vim 的临时选项不写入用户配置。
                    self.vim_swap_options();
                    self.apply_config(config);
                    self.vim_swap_options();
                }
            }
            Change::Import(plan) => self.commit_import(plan),
        }
    }

    /// 仅用已提交的窗口作为来源。它的停用决策已经包括其余窗口中的任务。
    pub(crate) fn receive_published_config(&mut self, source: &App) {
        self.cancel_terminal_change();
        self.store.saved_config = source.store.saved_config.clone();
        self.apply_config(source.config.clone());
    }
}

#[test]
fn unknown_terminal_sessions_are_protected_only_when_needed() {
    use crate::app::terminal::TermTab;
    use crate::inlay::Inlay;
    use winit::keyboard::{Key, NamedKey};

    for (conpty, ended, confirm, expected) in [
        (true, None, None, true),
        (true, Some(TabEnd::Disconnected), Some(true), true),
        (true, Some(TabEnd::Exited(0)), None, false),
        (true, None, Some(false), false),
        (false, None, None, false),
    ] {
        let mut app = App::for_test(Default::default(), Default::default());
        app.config.terminal_enabled = Some(true);
        app.config.terminal_confirm_close = confirm;
        let mut tab = TermTab::new(1, app.terminal_size());
        tab.ended = ended;
        assert_eq!(tab.busy(), None);
        app.terminal.tabs.push(tab);
        let mut windows = Inlay::new(None, None);
        let key = windows.add_detached(app);
        let app = windows.app(key);
        app.settings_toggle(Setting::TerminalModule);
        app.review_terminal_sessions(std::iter::empty(), conpty);
        assert_eq!(app.overlays.alert.is_some(), expected);
        if expected {
            assert!(app.alert_key(&Key::Named(NamedKey::Escape), false));
        }
        assert_eq!(app.terminal_enabled(), expected);
        assert_eq!(app.terminal.tabs.len(), usize::from(expected));
    }
}
