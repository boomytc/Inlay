//! 分支选择器的行操作与切换逻辑：选中确认、切换提示、目录折叠与右键菜单。

use inlay_git::recent::RecentScope;
use inlay_git::{Branch, BranchScope};
use inlay_i18n::t;

use super::super::{TagOp, local_name};
use super::{BranchRow, locals_key, tracked_changes};
use crate::app::input::context_menu::MenuTarget;
use crate::app::{AlertButton, App, UserEvent};

impl App {
    /// 返回向下（`down`）或向上移动一步后选中的行，跳过分组标题；到达两端后不动。
    pub(in crate::app) fn branch_picker_step(&self, down: bool) -> usize {
        let rows = self
            .overlays
            .picker
            .branch_rows
            .as_deref()
            .unwrap_or_default();
        let at = self.overlays.picker.selected;
        let next = if down {
            (at + 1 < rows.len()).then_some(at + 1)
        } else {
            at.checked_sub(1)
        };
        next.unwrap_or(at)
    }

    /// 确认选中的行。
    pub(in crate::app) fn branch_picker_accept(&mut self) {
        let row = (self.overlays.picker.branch_rows.as_ref())
            .and_then(|rows| rows.get(self.overlays.picker.selected))
            .cloned();
        if self.picker_chooses_form_base() {
            let chosen = match &row {
                Some(BranchRow::CurrentHead(_)) => Some(None),
                Some(BranchRow::Branch { index, .. }) => self
                    .git
                    .branches
                    .get(*index)
                    .map(|branch| (!branch.current).then(|| branch.name.clone())),
                _ => None,
            };
            if let Some(base) = chosen {
                self.close_picker();
                self.choose_form_base(base);
                return;
            }
        }
        // 比较：选分支或标签后与目标文件或当前分支比较，分组和目录仍然展开或收起。读取时写出
        // 完整的引用名：短名称在标签、本地分支、远程分支同名时按 Git 的顺序解析，可能指向别处。
        if self.picker_compares_branch() {
            let chosen = match &row {
                Some(BranchRow::Branch { index, .. }) => self.git.branches.get(*index).map(|b| {
                    let kind = if b.remote { "remotes" } else { "heads" };
                    (format!("refs/{kind}/{}", b.name), b.name.clone())
                }),
                Some(BranchRow::Tag(index)) => self
                    .git
                    .tags
                    .get(*index)
                    .map(|tag| (format!("refs/tags/{tag}"), tag.clone())),
                _ => None,
            };
            if let Some((rev, label)) = chosen {
                let review = self.branch_picker_from(super::GitAnchor::ReviewBranch);
                let target = self.overlays.picker.compare_file.take();
                self.close_picker();
                match target {
                    Some((root, path)) => self.compare_file_with_branch(root, path, rev, label),
                    None if review => self.git_compare_branch(rev, label, false),
                    None => self.change_compare_target(rev, label),
                }
                return;
            }
            if matches!(
                row,
                Some(
                    BranchRow::Create(_)
                        | BranchRow::Auto
                        | BranchRow::All
                        | BranchRow::LocalAll
                        | BranchRow::RemoteAll
                )
            ) {
                return;
            }
        }
        // 提交历史的分支范围筛选：选范围行或分支/标签后更新提交历史筛选，分组、目录仍展开或收起。
        // 传入完整引用路径（refs/heads、refs/remotes、refs/tags），避免分支与标签同名时解析歧义。
        if self.picker_filters_history() {
            let chosen = match &row {
                Some(BranchRow::Auto) => Some(RecentScope::Auto),
                Some(BranchRow::All) => Some(RecentScope::All),
                Some(BranchRow::LocalAll) => Some(RecentScope::Local),
                Some(BranchRow::RemoteAll) => Some(RecentScope::Remote),
                Some(BranchRow::Branch { index, .. }) => self.git.branches.get(*index).map(|b| {
                    let kind = if b.remote { "remotes" } else { "heads" };
                    RecentScope::Ref {
                        rev: format!("refs/{kind}/{}", b.name),
                        label: b.name.clone(),
                    }
                }),
                Some(BranchRow::Tag(index)) => {
                    self.git.tags.get(*index).map(|tag| RecentScope::Ref {
                        rev: format!("refs/tags/{tag}"),
                        label: tag.clone(),
                    })
                }
                _ => None,
            };
            if let Some(scope) = chosen {
                self.close_picker();
                self.set_history_scope(scope);
                return;
            }
            if matches!(row, Some(BranchRow::Create(_))) {
                return;
            }
        }
        // 日志的分支筛选：选分支、标签只看它的提交，选范围行按全部、仅本地或仅远程筛选，
        // 组、目录仍然展开或收起。
        if self.picker_filters_log() {
            let scope = match &row {
                Some(BranchRow::All) => Some(BranchScope::All),
                Some(BranchRow::LocalAll) => Some(BranchScope::Local),
                Some(BranchRow::RemoteAll) => Some(BranchScope::Remote),
                _ => None,
            };
            if let Some(scope) = scope {
                self.close_picker();
                self.change_log_query(|q| {
                    q.branches.clear();
                    q.branch_scope = scope;
                });
                return;
            }
            let chosen = match &row {
                Some(BranchRow::Branch { index, .. }) => {
                    self.git.branches.get(*index).map(|b| b.name.clone())
                }
                Some(BranchRow::Tag(index)) => self.git.tags.get(*index).cloned(),
                _ => None,
            };
            if let Some(branch) = chosen {
                self.close_picker();
                self.change_log_query(|q| {
                    q.branch_scope = BranchScope::All;
                    q.branches = vec![branch];
                });
                return;
            }
            if matches!(row, Some(BranchRow::Create(_))) {
                return;
            }
        }
        match row {
            Some(BranchRow::Locals { recent, .. }) => {
                let (remote, path) = locals_key(recent);
                self.toggle_branch_folder(remote, path);
            }
            Some(BranchRow::Remotes { .. }) => self.toggle_branch_folder(true, String::new()),
            Some(BranchRow::Tags { .. }) => self.toggle_branch_folder(false, String::new()),
            Some(BranchRow::Tag(index)) => self.run_picker_tag(None, index),
            Some(BranchRow::Folder { remote, path, .. }) => self.toggle_branch_folder(remote, path),
            Some(BranchRow::Branch { index, .. }) => self.pick_branch(index),
            Some(BranchRow::Create(name)) => self.create_branch_from_picker(name, None),
            Some(
                BranchRow::Auto
                | BranchRow::All
                | BranchRow::LocalAll
                | BranchRow::RemoteAll
                | BranchRow::CurrentHead(_),
            )
            | None => {}
        }
    }

    /// 选了第 `index` 个分支：当前分支只关闭选择器；被别的工作树占着时切到那个工作树；不能签出
    /// 的（工作树目录已不在）打开操作菜单，灰掉的菜单项说明原因；有未提交的更改时先询问。
    pub(in crate::app) fn pick_branch(&mut self, index: usize) {
        let Some(branch) = self.git.branches.get(index).cloned() else {
            return;
        };
        let local = local_name(&branch);
        if branch.current {
            self.close_picker();
            return;
        }
        if self.git.stale_branches().contains(&local) {
            self.open_branch_row_menu(MenuTarget::BranchOps(index));
            return;
        }
        if let Some(i) = self.git.worktree_holding(local) {
            self.close_picker();
            self.open_worktree_asking(i);
            return;
        }
        let changes = self.git.status.as_ref().map_or(0, tracked_changes);
        self.close_picker();
        // 未跟踪的文件不计入：它们同样可能使 git 拒绝切换，由 `switch_branch` 处理。
        if changes == 0 {
            self.switch_branch(branch, false);
            return;
        }
        let head = (self.git.branches.iter())
            .find(|b| b.current)
            .map_or("HEAD", |b| b.name.as_str());
        let message = t!("git-switch-dirty", branch = local);
        let detail = t!("git-switch-dirty-detail", current = head, count = changes);
        let buttons = vec![
            AlertButton::new(t!("git-switch-carry")),
            AlertButton::new(t!("git-switch-stash")),
            AlertButton::cancel(t!("common-cancel")),
        ];
        self.show_alert(&message, &detail, buttons, None, move |choice, _| {
            (choice < 2).then(|| UserEvent::GitSwitchBranch(branch.clone(), choice == 1))
        });
    }

    /// 切换到 `branch`；`stash` 时先储藏未提交的更改，否则更改留在工作区。
    pub(in crate::app) fn switch_branch(&mut self, branch: Branch, stash: bool) {
        if stash {
            self.stash_then_checkout(branch);
        } else {
            self.carry_then_checkout(branch);
        }
    }

    fn toggle_branch_folder(&mut self, remote: bool, path: String) {
        let before = self.picker_fold_before();
        let key = (remote, path);
        let folders = if self.overlays.picker.anchor.uses_own_folders() {
            &mut self.overlays.picker.form_branch_folders
        } else {
            &mut self.git.branch_folders
        };
        if !folders.remove(&key) {
            folders.insert(key);
        }
        let branches = self.git.branches.clone();
        self.keep_branch_selection(&branches);
        self.start_picker_fold(before);
    }

    /// 处理没有查询时的左右键：右键展开目录、打开分支的操作菜单，左键收起目录、回到上一级目录。
    /// 返回是否已处理；有查询时左右键移动输入框的光标。
    pub(in crate::app) fn branch_picker_side(&mut self, right: bool) -> bool {
        if !self.picker_lists_branches() || !self.overlays.picker.input.text().is_empty() {
            return false;
        }
        let Some(row) = (self.overlays.picker.branch_rows.as_ref())
            .and_then(|rows| rows.get(self.overlays.picker.selected))
            .cloned()
        else {
            return false;
        };
        match (row, right) {
            (BranchRow::Locals { recent, open, .. }, _) if open != right => {
                let (remote, path) = locals_key(recent);
                self.toggle_branch_folder(remote, path);
            }
            (BranchRow::Remotes { open, .. }, _) if open != right => {
                self.toggle_branch_folder(true, String::new());
            }
            (BranchRow::Tags { open, .. }, _) if open != right => {
                self.toggle_branch_folder(false, String::new());
            }
            (BranchRow::Tag(index), true) if self.picker_has_branch_menus() => {
                self.open_branch_row_menu(MenuTarget::TagOps(index));
            }
            (
                BranchRow::Folder {
                    remote, path, open, ..
                },
                _,
            ) if open != right => self.toggle_branch_folder(remote, path),
            (BranchRow::Branch { index, .. }, true) if self.picker_has_branch_menus() => {
                self.open_branch_row_menu(MenuTarget::BranchOps(index));
            }
            (
                BranchRow::Folder { .. }
                | BranchRow::Locals { .. }
                | BranchRow::Remotes { .. }
                | BranchRow::Tags { .. },
                true,
            ) => {
                self.overlays.picker.selected = self.branch_picker_step(true);
                self.overlays.picker.default = None;
                self.picker_reveal();
                self.request_redraw();
            }
            (_, false) => self.select_parent_branch_folder(),
            _ => {}
        }
        true
    }

    /// 选中当前行所在的目录；已经在最外层时不动。
    fn select_parent_branch_folder(&mut self) {
        let rows = self
            .overlays
            .picker
            .branch_rows
            .as_deref()
            .unwrap_or_default();
        let depth_of = |row: &BranchRow| match row {
            BranchRow::Folder { depth, .. } | BranchRow::Branch { depth, .. } => Some(*depth),
            _ => None,
        };
        let Some(depth) = rows.get(self.overlays.picker.selected).and_then(depth_of) else {
            return;
        };
        // 远程分支一组没有层数，`None` 比任何层数都小：最外层的远程分支回到这一组。
        let parent = (0..self.overlays.picker.selected).rev().find(|&i| {
            matches!(
                rows[i],
                BranchRow::Folder { .. } | BranchRow::Remotes { .. } | BranchRow::Locals { .. }
            ) && depth_of(&rows[i]) < Some(depth)
        });
        if let Some(parent) = parent {
            self.overlays.picker.selected = parent;
            self.overlays.picker.default = None;
            self.picker_reveal();
            self.request_redraw();
        }
    }

    /// 对第 `index` 个标签执行 `op`：`None` 是签出它指向的提交（先确认），其余见 [`TagOp`]。
    pub(in crate::app) fn run_picker_tag(&mut self, op: Option<TagOp>, index: usize) {
        let Some(name) = self.git.tags.get(index).cloned() else {
            return;
        };
        self.close_picker();
        match op {
            Some(op) => self.run_tag_op(op, name),
            None => self.confirm_log(crate::app::git::log::LogConfirmed::CheckoutTag(name)),
        }
    }

    /// 在选中行的右端弹出菜单 `target`。
    pub(in crate::app) fn open_branch_row_menu(&mut self, target: MenuTarget) {
        let parts = crate::app::workspace::picker::picker_parts(self, self.layout.picker);
        let row = parts.row(self.overlays.picker.selected, self.overlays.picker.scroll);
        self.open_context_menu(target, (row.right() - 14.0, row.bottom()));
    }

    /// 关闭选择器，从 `from`（`None` 是当前分支）新建分支 `name` 并切换过去。
    fn create_branch_from_picker(&mut self, name: String, from: Option<String>) {
        self.close_picker();
        self.git_new_branch(name, from, true);
    }
}
