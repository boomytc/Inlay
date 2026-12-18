//! 创建仓库和管理远程仓库：初始化当前目录、添加和修改远程仓库，以及标签的推送和删除；克隆见
//! [`super::clone`]。

use std::path::Path;

use inlay_git::{Remote, TagTarget};
use inlay_i18n::t;

use super::branch::{TagOp, Then};
use super::form::{FormKind, FormPlan};
use super::log::LogConfirmed;
use crate::app::editor::find::ref_name_field;
use crate::app::{App, TextField};
use crate::layout::DialogPart;

impl App {
    /// 在当前目录中初始化仓库，完成后重新查找仓库。
    pub(in crate::app) fn git_init(&mut self) {
        let Some(root) = self.editor.root().map(Path::to_path_buf) else {
            return;
        };
        self.git_operate_in(root, t!("git-op-init").into(), |git, dir| {
            let summary = git.init(dir)?;
            // 新仓库顺带生成一份 `.gitignore`（已有时不动）：构建产物不会一上来就全是未跟踪的
            // 文件。写不成不算初始化失败。
            git.write_starter_ignore(dir);
            Ok((summary, Then::Rescan))
        });
    }

    /// 打开添加远程仓库（`remote` 为 `None`）或修改其地址的对话框。
    pub(in crate::app) fn open_remote_dialog(&mut self, remote: Option<Remote>) {
        if self.git.root.is_none() {
            self.flash(t!("git-not-a-repository"));
            return;
        }
        if self.overlays.form_dialog.is_some() {
            return;
        }
        match remote {
            Some(remote) => {
                let mut url = TextField::default();
                url.set_text(&remote.url);
                let kind = FormKind::Remote {
                    editing: Some(remote.name),
                };
                self.show_form_dialog(kind, url, DialogPart::Branch);
            }
            None => {
                let kind = FormKind::Remote { editing: None };
                let mut name = ref_name_field();
                let focus = if !self.git.remote_list.iter().any(|r| r.name == "origin") {
                    name.set_text("origin");
                    name.set_caret("origin".len(), false);
                    DialogPart::Second
                } else {
                    DialogPart::Branch
                };
                self.show_form_dialog(kind, name, focus);
                if let Some(dialog) = &mut self.overlays.form_dialog {
                    dialog.second = TextField::default();
                    // `checkout` 复用作「添加后立即获取远程更新」，默认勾选。
                    dialog.checkout = true;
                }
            }
        }
    }

    /// 按填写的内容，说明添加（`editing` 为 `None`）或修改远程仓库的结果。
    pub(super) fn remote_plan(&self, editing: Option<&str>, first: &str, second: &str) -> FormPlan {
        let (name, url) = match editing {
            Some(name) => (name, first.trim()),
            None => (first.trim(), second.trim()),
        };
        let exists = editing.is_none() && self.git.remote_list.iter().any(|r| r.name == name);
        let problem = if name.starts_with('-') {
            Some(t!("git-form-name-leading-dash"))
        } else if exists {
            Some(t!("git-remote-name-exists"))
        } else if url.starts_with('-') {
            Some(t!("git-remote-url-invalid"))
        } else {
            None
        };
        FormPlan {
            enabled: !name.is_empty() && !url.is_empty() && problem.is_none(),
            problem: problem.map(str::to_owned),
            problem_in: None,
            confirm: if editing.is_some() {
                t!("git-remote-save-button")
            } else {
                t!("git-remote-add-button")
            },
            base: String::new(),
            base_enabled: false,
            dir: None,
        }
    }

    /// 提交远程仓库的对话框。
    pub(super) fn submit_remote(&mut self, editing: Option<String>) {
        let Some(dialog) = &self.overlays.form_dialog else {
            return;
        };
        let first = dialog.name.text().trim().to_owned();
        let second = dialog.second.text().trim().to_owned();
        let fetch_after = dialog.checkout;
        match editing {
            Some(name) => self.git_operate_then(
                t!("git-op-remote-edit", name = name.as_str()),
                move |git, root| {
                    git.remote_set_url(root, &name, &first)
                        .map(|summary| (summary, Then::Refresh))
                },
            ),
            None => self.git_operate_then(
                t!("git-op-remote-add", name = first.as_str()),
                move |git, root| {
                    let mut summary = git.remote_add(root, &first, &second)?;
                    if fetch_after {
                        match git.fetch_remote(root, &first) {
                            Ok(fetched) => {
                                if !fetched.is_empty() {
                                    summary = fetched;
                                }
                            }
                            Err(err) => {
                                let message = t!(
                                    "git-remote-add-fetch-failed",
                                    name = first.as_str(),
                                    error = err.as_str()
                                );
                                return Ok((summary, Then::RemoteFetchFailed(message)));
                            }
                        }
                    }
                    Ok((summary, Then::Refresh))
                },
            ),
        }
    }

    /// 打开重命名远程仓库 `from` 的对话框。
    pub(in crate::app) fn open_remote_rename_dialog(&mut self, from: String) {
        if self.git.root.is_none() {
            self.flash(t!("git-not-a-repository"));
            return;
        }
        if self.overlays.form_dialog.is_some() {
            return;
        }
        let mut field = ref_name_field();
        field.set_text(&from);
        field.set_caret(from.len(), false);
        self.show_form_dialog(FormKind::RemoteRename { from }, field, DialogPart::Branch);
    }

    /// 按填写的新名称校验重命名远程仓库的结果。
    pub(super) fn remote_rename_plan(&self, from: &str, new_name: &str) -> FormPlan {
        let name = new_name.trim();
        let exists = name != from && self.git.remote_list.iter().any(|r| r.name == name);
        let problem = if name.starts_with('-') {
            Some(t!("git-form-name-leading-dash"))
        } else if exists {
            Some(t!("git-remote-name-exists"))
        } else {
            None
        };
        FormPlan {
            enabled: !name.is_empty() && name != from && problem.is_none(),
            problem: problem.map(str::to_owned),
            problem_in: None,
            confirm: t!("git-remote-rename-button"),
            base: String::new(),
            base_enabled: false,
            dir: None,
        }
    }

    /// 提交重命名远程仓库的对话框。
    pub(super) fn submit_remote_rename(&mut self, from: String) {
        let Some(dialog) = &self.overlays.form_dialog else {
            return;
        };
        let to = dialog.name.text().trim().to_owned();
        self.git_operate_then(
            t!("git-op-remote-rename", name = from.as_str()),
            move |git, root| {
                git.remote_rename(root, &from, &to)
                    .map(|summary| (summary, Then::Refresh))
            },
        );
    }

    /// 立即从指定远程仓库 `name` 获取更新。
    pub(in crate::app) fn fetch_remote_by_name(&mut self, name: String) {
        self.git_operate_then(t!("git-op-fetch").into(), move |git, root| {
            git.fetch_remote(root, &name)
                .map(|summary| (summary, Then::Refresh))
        });
    }

    /// 确认后移除远程仓库 `name`。
    pub(in crate::app) fn confirm_remove_remote(&mut self, name: String) {
        self.confirm_log(LogConfirmed::RemoveRemote(name));
    }

    /// 执行已确认的移除远程仓库。
    pub(in crate::app) fn remove_remote(&mut self, name: String) {
        self.git_operate_then(
            t!("git-op-remote-remove", name = name.as_str()),
            move |git, root| {
                git.remote_remove(root, &name)
                    .map(|summary| (summary, Then::Refresh))
            },
        );
    }

    /// 对标签 `name` 执行 `op`；删除前先确认。
    pub(in crate::app) fn run_tag_op(&mut self, op: TagOp, name: String) {
        match op {
            TagOp::NewBranch => self.open_branch_dialog(Some(name), None),
            TagOp::Merge => self.git_operate(
                t!("git-op-merge", name = name.as_str()),
                move |git, root| {
                    git.operate(root, &["merge", "--no-edit", "--end-of-options", &name])
                },
            ),
            TagOp::Push => self.git_operate(
                t!("git-op-tag-push", name = name.as_str()),
                move |git, root| git.push_tag(root, &name),
            ),
            TagOp::CopyName => {
                self.flash(t!("git-tag-copied", name = name.as_str()));
                self.set_clipboard(name, false);
            }
            TagOp::Delete => self.confirm_log(LogConfirmed::DeleteTag(name, TagTarget::Local)),
            TagOp::DeleteRemote => {
                self.confirm_log(LogConfirmed::DeleteTag(name, TagTarget::Remote));
            }
        }
    }

    /// 执行已确认的删除标签。
    pub(in crate::app) fn delete_tag(&mut self, name: String, target: TagTarget) {
        match target {
            TagTarget::Local => self.git_operate(
                t!("git-op-tag-delete", name = name.as_str()),
                move |git, root| git.operate(root, &["tag", "--delete", "--end-of-options", &name]),
            ),
            TagTarget::Remote => self.git_operate(
                t!("git-op-tag-delete-remote", name = name.as_str()),
                move |git, root| git.delete_remote_tag(root, &name),
            ),
        }
    }
}
