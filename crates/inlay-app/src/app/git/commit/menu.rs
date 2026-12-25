//! 提交视图的菜单：「提交」按钮旁的菜单、「⋯」菜单和文件行的菜单，以及各项对应的命令。

use super::*;
use crate::app::PickerPart;
use crate::keymap::Action;

impl App {
    /// 提交视图标题行「⋯」的菜单，自上而下：进行中的操作的继续、跳过和中止；拉取、推送、获取；储藏
    /// 更改、远程仓库（见 [`branch_menu`]），提交、更改、分支、标签、工作树、仓库几个子菜单（更改一
    /// 项的内容随视图不同）；以树形显示（排成树时打勾）、显示暂存区、显示全部仓库（有多个仓库时
    /// 才有）、全部展开、全部折叠（已经是那样的灰显）；显示 Git 日志、显示 Git 输出。
    pub(in crate::app) fn commit_more_menu(
        &self,
    ) -> Vec<crate::app::input::context_menu::MenuEntry> {
        use crate::app::input::context_menu::MenuEntry;
        // 没有文件的组不显示，不算在内。
        let shown = || {
            let status = self.git.status.as_ref();
            CommitGroup::ALL.into_iter().filter(move |group| {
                status.is_some_and(|s| s.entries.iter().any(|e| group.holds(e)))
            })
        };
        let others_collapsed = !self.commit_shows_others()
            || self
                .git
                .repositories
                .iter()
                .all(|repo| self.git.commit.other_folds.contains(&(repo.clone(), None)));
        let all_collapsed =
            shown().all(|group| self.git.commit.group_collapsed(group)) && others_collapsed;
        let all_expanded = shown().all(|group| !self.git.commit.group_collapsed(group))
            && self.git.commit.collapsed_dirs.iter().all(HashSet::is_empty)
            && self.git.commit.other_folds.is_empty()
            && self.git.commit.other_collapsed_dirs.is_empty();
        let busy = self.git.branch.running.is_some();
        // 拉取自…、推送到…在远程仓库子菜单里，在分支上、有远程时可用。
        let transfer = self.picker_action_enabled(PickerPart::Push);
        let mut entries = branch_menu(
            &self.git.remote_list,
            self.git.status.as_ref().and_then(|s| s.operation),
            busy,
            transfer,
            self.git.root.is_some(),
        );
        // 与远程交换提交的三项排在最前（进行中的操作之后）：不用先展开分支选择面板。
        let at = (entries.iter())
            .position(|entry| *entry == MenuEntry::Item(MenuCommand::GitStash, !busy))
            .unwrap_or(0);
        let quick = self.remote_actions();
        entries.splice(at..at, quick.into_iter().chain([MenuEntry::Separator]));
        // 分支、工作树、仓库各一个子菜单，里面是命令面板中已有的命令。
        let item = |action: Action| MenuEntry::Item(MenuCommand::GitAction(action), true);
        let branches = vec![
            item(Action::GitSwitchBranch),
            item(Action::GitNewBranch),
            item(Action::GitGoToRevision),
        ];
        let mut worktrees = vec![item(Action::GitNewWorktree)];
        if self.git_has_worktrees() {
            worktrees.insert(0, item(Action::GitSwitchWorktree));
        }
        let mut repositories = vec![item(Action::GitAddRepository), item(Action::GitClone)];
        if self.git.repositories.len() >= 2 {
            repositories.insert(0, item(Action::GitSwitchRepository));
        }
        // 提交：提交和提交并推送，修改与撤销上次提交，签署和跳过钩子，两种视图都有。
        let status = self.git.status.as_ref();
        let ready = status.is_some_and(|s| self.commit_blocker(s).is_none());
        let mut commits = vec![MenuEntry::Item(MenuCommand::CommitRun, ready && !busy)];
        commits.extend(self.commit_button_menu());
        commits.extend([
            MenuEntry::Separator,
            MenuEntry::Item(MenuCommand::CommitUndo, self.commit_undoable().is_some()),
        ]);
        let tracked = status.is_some_and(|s| s.entries.iter().any(|e| !e.untracked()));
        let mut changes = { vec![item(Action::GitStageAll), item(Action::GitUnstageAll)] };
        changes.push(MenuEntry::Item(
            MenuCommand::GitAction(Action::GitCopyPendingChangesAsPrompt),
            !busy && !self.git.commit.pending(),
        ));
        changes.push(MenuEntry::Separator);
        changes.push(MenuEntry::Item(
            MenuCommand::CommitDiscardAll,
            tracked && !busy,
        ));
        let head = status.is_some_and(|s| s.oid.is_some());
        let tags = vec![MenuEntry::Item(MenuCommand::LogNewTag, head && !busy)];
        entries.extend([
            MenuEntry::Submenu(t!("menu-commit-commits").to_owned(), commits),
            MenuEntry::Submenu(t!("menu-commit-changes").to_owned(), changes),
            MenuEntry::Submenu(t!("menu-git-branches").to_owned(), branches),
            MenuEntry::Submenu(t!("menu-git-tags").to_owned(), tags),
            MenuEntry::Submenu(t!("menu-git-worktrees").to_owned(), worktrees),
            MenuEntry::Submenu(t!("menu-git-repositories").to_owned(), repositories),
        ]);
        let mut view = vec![
            MenuEntry::Item(MenuCommand::CommitList, true),
            MenuEntry::Item(MenuCommand::CommitTree, true),
            MenuEntry::Separator,
        ];
        let sorts = CommitSort::ALL.map(MenuCommand::CommitSortBy);
        view.extend(sorts.map(|command| MenuEntry::Item(command, true)));
        view.push(MenuEntry::Separator);
        // 打开的目录中有多个仓库时才有：只有一个仓库时没有可以列出的其他仓库。
        if self.git.repositories.len() >= 2 {
            let all = MenuCommand::CommitAllRepositories;
            view.push(MenuEntry::Item(all, true));
        }
        view.extend([
            MenuEntry::Item(MenuCommand::CommitExpandAll, !all_expanded),
            MenuEntry::Item(MenuCommand::CommitCollapseAll, !all_collapsed),
        ]);
        entries.extend([
            MenuEntry::Separator,
            MenuEntry::Submenu(t!("menu-commit-view").to_owned(), view),
            MenuEntry::Separator,
            item(Action::GitShowLog),
            MenuEntry::Item(MenuCommand::GitShowOutput, true),
        ]);
        entries
    }

    fn remote_actions(&self) -> Vec<crate::app::input::context_menu::MenuEntry> {
        use crate::app::input::context_menu::MenuEntry;
        let pull = self.picker_action_enabled(PickerPart::Pull);
        vec![
            MenuEntry::Item(MenuCommand::GitPull, pull),
            MenuEntry::Alternate(self.picker_action_command_with_alt(PickerPart::Pull), pull),
            MenuEntry::Item(
                MenuCommand::GitPush,
                self.picker_action_enabled(PickerPart::Push),
            ),
            MenuEntry::Item(
                MenuCommand::GitFetch,
                self.picker_action_enabled(PickerPart::Fetch),
            ),
        ]
    }

    pub(in crate::app) fn primary_action_menu(
        &self,
    ) -> Vec<crate::app::input::context_menu::MenuEntry> {
        use crate::app::input::context_menu::MenuEntry;
        if matches!(self.commit_primary(), CommitTarget::NextStep(_)) {
            let mut items = self.remote_actions();
            items.extend([
                MenuEntry::Separator,
                MenuEntry::Item(MenuCommand::CommitAmend, self.commit_amendable()),
            ]);
            items
        } else {
            self.commit_button_menu()
        }
    }

    /// 「提交 ⌄」拆分按钮右边箭头的菜单：提交并推送、提交并同步、修改上次提交、签署、
    /// 本次跳过钩子以及提交前检查和历史信息/共同作者。
    pub(in crate::app) fn commit_button_menu(
        &self,
    ) -> Vec<crate::app::input::context_menu::MenuEntry> {
        use crate::app::input::context_menu::{MenuCommand, MenuEntry};
        let status = self.git.status.as_ref();
        let idle = !self.git.commit.busy && status.is_none_or(|s| s.operation.is_none());
        let clean = status.is_some_and(|s| s.entries.is_empty());
        let mut entries = Vec::new();
        let enabled = idle && (!clean || self.git.commit.amend || self.other_staged_count() > 0);
        // 并入历史提交时提交以后要变基，不再推送、同步。
        let pushes = enabled && self.git.commit.into.is_none();
        entries.extend([
            MenuEntry::Item(MenuCommand::CommitPush, pushes),
            MenuEntry::Item(MenuCommand::CommitSync, pushes),
            MenuEntry::Separator,
        ]);
        entries.extend([
            MenuEntry::Item(
                MenuCommand::CommitAmend,
                !self.git.commit.busy && self.commit_amendable(),
            ),
            MenuEntry::Item(MenuCommand::CommitSignOff, true),
            MenuEntry::Item(MenuCommand::CommitNoVerify, idle),
        ]);
        entries.extend(self.compose_menu_entries());
        entries
    }

    /// 当前仓库提交时是否附加签署行（在提交按钮的菜单中打开，按仓库记在状态文件里）。
    pub(in crate::app) fn commit_signs_off(&self) -> bool {
        (self.git.root.as_ref()).is_some_and(|root| self.state.sign_off_repos.contains(root))
    }

    /// 打开或关闭当前仓库提交时的签署行。
    pub(super) fn toggle_sign_off(&mut self) {
        let Some(root) = self.git.root.clone() else {
            return;
        };
        self.update_state(move |state| {
            let repos = &mut state.sign_off_repos;
            match repos.iter().position(|repo| *repo == root) {
                Some(at) => drop(repos.remove(at)),
                None => repos.push(root),
            }
        });
    }

    /// 「提交 ⌄」的菜单选了 `command`。
    pub(in crate::app) fn run_commit_button_command(&mut self, command: MenuCommand) {
        match command {
            MenuCommand::GitPull
            | MenuCommand::GitPullMerge
            | MenuCommand::GitPullRebase
            | MenuCommand::GitFetch
            | MenuCommand::GitPush => self.run_branch_command(command),
            MenuCommand::CommitPush => self.confirm_commit_and_push(),
            MenuCommand::CommitSync => self.confirm_commit_and_sync(),
            MenuCommand::CommitAmend => self.toggle_amend(),
            MenuCommand::CommitSignOff => self.toggle_sign_off(),
            MenuCommand::CommitCheckTodo => self.toggle_check_todo(),
            MenuCommand::CommitReformat => self.toggle_reformat(),
            MenuCommand::CommitFix => self.toggle_commit_fix(),
            MenuCommand::CommitMessage(i) => self.use_commit_message(i),
            MenuCommand::CommitCoAuthor(i) => self.add_co_author(i),
            MenuCommand::CommitNoVerify => self.git.commit.no_verify = !self.git.commit.no_verify,
            _ => {}
        }
        self.request_redraw();
    }

    /// 在按目录排成树和平铺之间切换更改列表。
    ///
    /// 记进状态文件：以后打开的窗口、下次启动都用同一种显示方式。
    pub(in crate::app) fn toggle_commit_layout(&mut self) {
        let flat = !self.git.commit.flat();
        self.git.commit.set_flat(flat);
        // 展开、收起动画保存着旧模式的行，切换后立即按新模式绘制。
        self.git.commit.motion = None;
        self.git.commit.fold_motion = None;
        self.git.commit.shift = None;
        self.git.commit.overflow = None;
        self.update_state(move |state| state.commit_tree = !flat);
        self.git.commit.scroll = self.git.commit.scroll.min(self.commit_max_scroll());
        self.reveal_commit_selection();
        self.request_redraw();
    }

    /// 提交视图标题行「⋯」的菜单选了 `command`。
    pub(in crate::app) fn run_commit_more_command(&mut self, command: MenuCommand) {
        match command {
            MenuCommand::CommitTree | MenuCommand::CommitList => {
                if self.git.commit.flat() != (command == MenuCommand::CommitList) {
                    self.toggle_commit_layout();
                }
            }
            MenuCommand::CommitAllRepositories => self.toggle_all_repositories(),
            // 中止和跳过都会丢弃内容：从菜单里选也先确认，与说明条上的「中止」按钮相同。
            MenuCommand::GitAbort => self.confirm_abort(),
            MenuCommand::GitSkip => self.confirm_skip(),
            MenuCommand::CommitRun => self.git_commit(),
            MenuCommand::CommitPush
            | MenuCommand::CommitSync
            | MenuCommand::CommitAmend
            | MenuCommand::CommitSignOff
            | MenuCommand::CommitNoVerify => self.run_commit_button_command(command),
            MenuCommand::CommitUndo => self.run_last_commit_command(command),
            MenuCommand::CommitDiscardAll => {
                let entries = self.git.status.iter().flat_map(|s| &s.entries);
                let tracked = entries.filter(|e| !e.untracked() && !e.conflicted());
                let paths: Vec<PathBuf> = tracked.map(|e| e.path.clone()).collect();
                if !paths.is_empty() {
                    self.confirm_commit_rollback(paths);
                }
            }
            MenuCommand::LogNewTag => {
                let oid = self.git.status.as_ref().and_then(|s| s.oid.clone());
                if let Some(oid) = oid {
                    self.open_tag_prompt(oid);
                }
            }
            MenuCommand::CommitSortBy(sort) => {
                self.git.commit.set_sort(sort);
                self.update_state(move |state| state.commit_sort = sort.key().to_owned());
                self.reveal_commit_selection();
            }
            MenuCommand::GitShowOutput => self.show_git_output(),
            MenuCommand::GitAction(action) => {
                self.run_action(action);
            }
            MenuCommand::CommitExpandAll | MenuCommand::CommitCollapseAll => {
                // 「全部展开」连收起的目录与仓库一起展开，「全部折叠」折叠所有展开的仓库、
                // 分组和目录。
                self.set_all_commit_collapsed(command == MenuCommand::CommitCollapseAll);
            }
            _ => self.run_branch_command(command),
        }
        self.request_redraw();
    }

    /// 全部折叠或全部展开提交视图中的仓库、分组与目录。
    pub(super) fn set_all_commit_collapsed(&mut self, collapse: bool) {
        if !collapse {
            self.git.commit.collapse_all(false);
            self.git.commit.other_folds.clear();
            self.git.commit.motion = None;
            self.git.commit.fold_motion = None;
            self.git.commit.scroll = self.git.commit.scroll.min(self.commit_max_scroll());
            return;
        }
        // 先在展开状态下扫描当前仓库的所有目录，连同分组一并记为折叠。
        if let (Some(status), Some(root)) = (self.git.status.as_ref(), self.git.root.as_deref()) {
            let saved_groups = self.git.commit.collapsed;
            let saved_dirs = std::mem::take(&mut self.git.commit.collapsed_dirs);
            self.git.commit.collapsed = [false; CommitGroup::COUNT];
            let all = self.git.commit.build_rows(status, root);
            self.git.commit.collapsed = saved_groups;
            self.git.commit.collapsed_dirs = saved_dirs;
            for row in all.iter() {
                if let CommitRow::Dir { group, dir, .. } = row {
                    self.git.commit.collapsed_dirs[group.index()].insert(dir.clone());
                }
            }
        }
        if self.commit_shows_others() {
            // 扫描其他仓库中的所有目录，以便之后单独展开仓库时其子目录仍保持折叠。
            let saved_folds = std::mem::take(&mut self.git.commit.other_folds);
            let saved_dirs = std::mem::take(&mut self.git.commit.other_collapsed_dirs);
            let all = self.build_other_rows();
            self.git.commit.other_folds = saved_folds;
            self.git.commit.other_collapsed_dirs = saved_dirs;
            for row in all {
                if let OtherRow::Dir(repo, group, dir, ..) = row
                    && let Some(root) = self.git.repositories.get(repo).cloned()
                {
                    self.git
                        .commit
                        .other_collapsed_dirs
                        .insert((root, group, dir));
                }
            }
            let repos: Vec<PathBuf> = self
                .git
                .repositories
                .iter()
                .cloned()
                .chain(self.git.root.clone())
                .collect();
            for repo in repos {
                self.git.commit.other_folds.insert((repo.clone(), None));
                for group in [OtherGroup::Staged, OtherGroup::Changes] {
                    self.git
                        .commit
                        .other_folds
                        .insert((repo.clone(), Some(group)));
                }
            }
            self.git.commit.quiet_open = Some(false);
        }
        self.git.commit.collapse_all(true);
        self.git.commit.motion = None;
        self.git.commit.fold_motion = None;
        self.git.commit.scroll = self.git.commit.scroll.min(self.commit_max_scroll());
    }

    /// 提交视图里一个文件的右键菜单选了 `command`。
    pub(in crate::app) fn run_commit_file_command(
        &mut self,
        command: crate::app::input::context_menu::MenuCommand,
        path: PathBuf,
    ) {
        use crate::app::input::context_menu::MenuCommand;
        // 选中了多个文件时（菜单只有这几项）作用于选中的各个文件。
        if self.commit_multi_selected() {
            let paths = self.commit_selection();
            match command {
                MenuCommand::GitOpenFile => {
                    for path in &paths {
                        if self.may_be_file(path) {
                            self.open_path(path);
                        }
                    }
                    self.focus = Focus::Editor;
                }
                MenuCommand::GitRollbackFile => self.confirm_commit_rollback(paths),
                MenuCommand::GitStashFiles => self.ask_stash_files(paths),
                MenuCommand::CommitCheck(on) => self.stage_paths(&paths, on),
                MenuCommand::CopyPath => self.copy_paths(&paths, false),
                MenuCommand::CopyRelativePath => self.copy_paths(&paths, true),
                MenuCommand::CopyFileName => self.copy_file_names(&paths),
                _ => {}
            }
            return;
        }
        match command {
            MenuCommand::GitShowDiff => self.select_commit_file(path),
            MenuCommand::GitOpenFile => {
                if self.may_be_file(&path) {
                    self.open_path(&path);
                    self.focus = Focus::Editor;
                }
            }
            MenuCommand::GitRollbackFile => self.confirm_commit_rollback(vec![path]),
            MenuCommand::GitStashFiles => self.ask_stash_files(vec![path]),
            MenuCommand::CommitCheck(on) => self.stage_paths(&[path], on),
            MenuCommand::GitIgnore(file, kind) => self.git_ignore(&path, file, kind),
            MenuCommand::CopyPath | MenuCommand::CopyRelativePath => {
                self.copy_path(&path, command == MenuCommand::CopyRelativePath);
            }
            MenuCommand::CopyFileName => self.copy_file_names(&[path]),
            MenuCommand::Reveal if self.local_entry_type(&path).is_some() => {
                self.reveal_in_file_manager(&path);
            }
            MenuCommand::RevealInTree => {
                self.show_files();
                self.reveal_path(&path);
            }
            _ => {}
        }
        self.request_redraw();
    }
}
