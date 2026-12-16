//! 配置提案在结束终端任务前由所有窗口一起审查。用户同意之前，开关、各项配置、
//! 导入备份和终端会话都不改变。已保存的外部文件由其作者掌控，取消时只放弃重载。

use super::*;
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
    label: String,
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

    fn collect_running_programs(&self, programs: &mut Vec<Program>) {
        if !self.terminal_enabled() || self.config.terminal_confirm_close == Some(false) {
            return;
        }
        let window = self.module_window();
        for tab in self.terminal.all_tabs().flat_map(|tab| tab.panes()) {
            if let Some(label) = tab.busy() {
                programs.push(Program {
                    window,
                    tab: tab.id,
                    command: tab.blocks.last().map(|b| b.id),
                    label: label.to_owned(),
                });
            }
        }
    }

    /// 仅收到停用请求或用户答复时执行。其他窗口在对话框打开期间仍能启动新任务。
    pub(crate) fn review_terminal_change<'a>(&mut self, peers: impl Iterator<Item = &'a App>) {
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
        self.collect_running_programs(&mut busy);
        for peer in peers {
            peer.collect_running_programs(&mut busy);
        }
        if busy.iter().all(|program| plan.offered.contains(program)) {
            self.commit_change(plan.change);
            return;
        }
        let message = t!("terminal-disable-confirm", count = busy.len());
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
