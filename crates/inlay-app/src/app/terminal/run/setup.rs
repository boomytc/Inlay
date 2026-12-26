//! 只在新工作树打开后读取该目录的命令。每次运行前展示完整命令并确认，不保存临时组合授权。
use super::*;
use crate::app::input::context_menu::MenuLabel;
use std::sync::Arc;

fn task_label(entry: &RunEntry, action: &str) -> (MenuLabel, Option<bool>) {
    let title = format!("{action} · {}", entry.config.name);
    let desc = entry.summary();
    (
        MenuLabel {
            title,
            subtitle: Some(desc.clone()),
            tooltip: Some(desc),
        },
        None,
    )
}

impl App {
    pub(crate) fn setup_worktree(&mut self, automatic: bool) {
        if !self.terminal_enabled() {
            return;
        }
        let Some(root) = self.editor.root().map(Path::to_owned) else {
            return;
        };
        let mut scope = self.run_scope();
        if scope.subdir.is_some() {
            // 工具栏允许子项目配置遮蔽根目录，初始化只读取根目录且不改变工具栏。
            scope.subdir = None;
            scope.folders = vec![root.clone()];
            self.prepare(
                move || scope.load().0,
                move |app, list| app.choose_setup(root, automatic, &list),
            );
        } else {
            self.reload_run_configs_then(move |app| {
                let entries = app.run.list.clone();
                app.choose_setup(root, automatic, &entries)
            });
        }
    }

    fn choose_setup(&mut self, root: PathBuf, automatic: bool, list: &[RunEntry]) {
        if self.editor.root() != Some(root.as_path()) || !self.terminal_enabled() {
            return;
        }
        let entries: Vec<_> = list
            .iter()
            .filter(|e| e.folder == root && e.connected())
            .cloned()
            .collect();
        if entries.is_empty() {
            if !automatic {
                self.flash(t!("terminal-worktree-empty"))
            }
            return;
        }
        if automatic
            && (self.overlays.form_dialog.is_some()
                || self.overlays.picker.open
                || self.overlays.context_menu.is_some())
        {
            return;
        }
        let mut labels = vec![
            (MenuLabel::plain(t!("terminal-worktree-skip")), None),
            (MenuLabel::plain(t!("terminal-worktree-next")), None),
        ];
        labels.extend(
            entries
                .iter()
                .map(|e| task_label(e, t!("terminal-worktree-init"))),
        );
        self.show_choices(labels, move |app, i| {
            if i == 0 || app.editor.root() != Some(root.as_path()) {
                return;
            }
            let setup = i.checked_sub(2).and_then(|k| entries.get(k)).cloned();
            let rest = entries
                .iter()
                .filter(|e| setup.as_ref() != Some(e))
                .cloned()
                .collect::<Vec<_>>();
            app.choose_startup(setup, rest);
        });
    }

    fn choose_startup(&mut self, setup: Option<RunEntry>, rest: Vec<RunEntry>) {
        if rest.is_empty() {
            if let Some(task) = setup {
                self.confirm_setup(vec![task]);
            }
            return;
        }
        let mut labels = vec![(
            MenuLabel::plain(if setup.is_some() {
                t!("terminal-worktree-finish")
            } else {
                t!("common-cancel")
            }),
            None,
        )];
        labels.extend(
            rest.iter()
                .map(|e| task_label(e, t!("terminal-worktree-launch"))),
        );
        self.show_choices(labels, move |app, i| {
            let mut tasks: Vec<_> = setup.iter().cloned().collect();
            if let Some(entry) = i.checked_sub(1).and_then(|k| rest.get(k)) {
                tasks.push(entry.clone())
            }
            app.confirm_setup(tasks);
        });
    }

    fn confirm_setup(&mut self, tasks: Vec<RunEntry>) {
        let Some(mut group) = tasks.first().cloned() else {
            return;
        };
        if tasks
            .iter()
            .any(|task| !task.connected() || self.editor.root() != Some(task.folder.as_path()))
        {
            return;
        }
        let mut names = Vec::new();
        let mut steps = Vec::new();
        for task in tasks {
            names.push(task.config.name.clone());
            group.detected |= task.detected;
            if task.config.steps.is_empty() {
                steps.push(vec![Arc::new(task.config)])
            } else {
                steps.extend(task.config.steps)
            }
        }
        let mut ports = std::collections::HashSet::new();
        if steps
            .iter()
            .flatten()
            .filter_map(|s| s.ready)
            .any(|(port, _)| !ports.insert(port))
        {
            self.flash(t!("terminal-worktree-overlap"));
            return;
        }
        group.config = RunConfig {
            name: format!("{} · {}", t!("cmd-worktree-setup"), names.join(" → ")),
            steps,
            ready: None,
            command: String::new(),
            env: Vec::new(),
            cwd: None,
            args: Vec::new(),
        };
        group.setup = true;
        self.confirm_config(group);
    }
}
