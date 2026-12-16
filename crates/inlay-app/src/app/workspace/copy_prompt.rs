//! 文件树的「复制为提示词」：在后台收集选中的文件及目录内容，整理成 Markdown 并写入剪贴板。

use crate::app::terminal::TerminalTab;
use inlay_git::log::LogView;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use inlay_backend::fs;
use inlay_editor::{MAX_PROMPT_FILES, Prompt, PromptFile, prompt_folder_paths};
use inlay_i18n::t;

use super::{App, NoticeKind, UserEvent};
use crate::app::Focus;

/// 收集待复制的文件时未能完成的原因。
#[derive(Debug, Clone, Copy)]
pub(crate) enum PromptCopyError {
    /// 选中文件和目录中收录的文件合计超过上限。
    TooManyFiles,
    /// 远端目录没有返回文件列表。
    FolderListing,
}

impl App {
    /// 把文件树选中的文件和目录在后台整理成提示词，完成后写入剪贴板。
    ///
    /// 遍历目录时遵守工作区的忽略规则；直接选中的文件不受这些规则限制。名字相对于所在的
    /// 工作区目录，不在打开的目录中的文件跳过；未保存的文件用编辑器中的内容。超过
    /// [`MAX_PROMPT_FILES`] 个时停止，原剪贴板不变。
    pub(in crate::app) fn copy_as_prompt(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let Some(workspace) = &self.editor.workspace else {
            return;
        };
        let targets: Vec<_> = paths
            .into_iter()
            .filter_map(|path| {
                let folder = workspace.folder_of(&path)?.to_path_buf();
                Some((path, folder))
            })
            .collect();
        let remote = targets
            .iter()
            .any(|(path, _)| inlay_backend::is_remote(path));
        let unsaved = self.dirty_ropes().into_iter().collect();
        let at = self.clipboard.reserve_write();
        let read = move || collect_prompt(targets, unsaved);
        let Some(proxy) = self.link.proxy.clone() else {
            let result = inlay_backend::remote::allow_blocking(read);
            self.prompt_copied(at, result);
            return;
        };
        let task = move || {
            let _ = proxy.send_event(UserEvent::PromptCopied(at, read()));
        };
        if remote {
            inlay_editor::background::spawn_blocking(task);
        } else {
            inlay_editor::background::spawn(task);
        }
    }

    /// 只在成功整理出非空提示词时替换剪贴板。
    pub(in crate::app) fn prompt_copied(
        &mut self,
        at: u64,
        result: Result<Prompt, PromptCopyError>,
    ) {
        if !self.clipboard.is_current(at) {
            return;
        }
        let prompt = match result {
            Ok(prompt) => prompt,
            Err(error) => {
                let message = match error {
                    PromptCopyError::TooManyFiles => {
                        t!("menu-copy-as-prompt-too-many", limit = MAX_PROMPT_FILES)
                    }
                    PromptCopyError::FolderListing => {
                        t!("menu-copy-as-prompt-list-failed").to_owned()
                    }
                };
                self.notify(NoticeKind::Warning, message);
                return;
            }
        };
        if prompt.text.is_empty() {
            self.notify(NoticeKind::Warning, t!("menu-copy-as-prompt-empty"));
            return;
        }
        if !self.write_prompt(prompt.text) {
            return;
        }
        self.flash(match prompt.skipped {
            0 => t!("menu-copied-as-prompt").to_owned(),
            count => t!("menu-copied-as-prompt-skipped", count = count),
        });
    }
}

/// 收集 `targets`（选中的路径及其所在的工作区目录）中的文件并整理成提示词；应在后台调用。
///
/// 目录按工作区的忽略规则递归收集，直接选中的文件照常收录；同一文件只收一次。合计超过
/// [`MAX_PROMPT_FILES`] 个或远端目录无法列出时返回错误。
fn collect_prompt(
    targets: Vec<(PathBuf, PathBuf)>,
    mut unsaved: HashMap<PathBuf, ropey::Rope>,
) -> Result<Prompt, PromptCopyError> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    let mut skipped = 0;
    for (target, root) in targets {
        let metadata = fs::symlink_metadata(&target);
        let paths = match metadata {
            Ok(meta) if meta.is_dir() || target == root && fs::is_dir(&target) => {
                let mut paths = prompt_folder_paths(&target, MAX_PROMPT_FILES + 1)
                    .map_err(|_| PromptCopyError::FolderListing)?;
                paths.sort_unstable();
                paths
            }
            // 直接选中的文件不经过目录过滤，指向普通文件的符号链接也照常复制。
            Ok(meta) if meta.is_file() || meta.is_symlink() && fs::is_file(&target) => vec![target],
            Err(_) if unsaved.contains_key(&target) => vec![target],
            _ => {
                skipped += 1;
                continue;
            }
        };
        for path in paths {
            if !seen.insert(path.clone()) {
                continue;
            }
            let Some(name) = inlay_backend::relative_lossy(&path, &root) else {
                skipped += 1;
                continue;
            };
            if files.len() == MAX_PROMPT_FILES {
                return Err(PromptCopyError::TooManyFiles);
            }
            let name = if cfg!(windows) && !inlay_backend::is_remote(&path) {
                name.replace('\\', "/")
            } else {
                name
            };
            let unsaved = unsaved.remove(&path);
            files.push(PromptFile {
                path,
                name,
                unsaved,
            });
        }
    }
    let mut prompt = inlay_editor::prompt(files);
    prompt.skipped += skipped;
    Ok(prompt)
}

impl App {
    pub(in crate::app) fn can_copy_selection_as_prompt(&self) -> bool {
        matches!(self.focus, Focus::Editor | Focus::Picker)
            && !self.markdown_focused()
            && !self.table_focused()
            && !self.combined_active()
            && self.editor.active().is_some_and(|doc| {
                (!doc.selection.is_empty() || doc.extra_selected_chars() > 0)
                    && doc.diff_view().is_none()
                    && doc.panel_ref::<LogView>().is_none()
                    && doc.hex.is_none()
                    && doc.reading_view().is_none()
                    && doc.presentation.picture().is_none()
                    && !doc.displays::<TerminalTab>()
                    && self.review_panes(doc.id).is_none()
            })
    }

    pub(in crate::app) fn copy_selection_as_prompt(&mut self) {
        if !self.can_copy_selection_as_prompt() {
            return;
        }
        let Some(doc) = self.editor.active() else {
            return;
        };
        let relative = doc.path.as_deref().and_then(|path| {
            let root = self.editor.workspace.as_ref()?.folder_of(path)?;
            let name = inlay_backend::relative_lossy(path, root)?;
            Some(if cfg!(windows) && !inlay_backend::is_remote(path) {
                name.replace('\\', "/")
            } else {
                name
            })
        });
        let name = relative.unwrap_or_else(|| doc.name().into_owned());
        let Some(text) = doc.selection_prompt(&name) else {
            self.notify(NoticeKind::Warning, t!("menu-selection-prompt-limit"));
            return;
        };
        if !text.is_empty() && self.write_prompt(text) {
            self.flash(t!("menu-copied-as-prompt"));
        }
    }

    pub(in crate::app) fn write_prompt(&mut self, text: String) -> bool {
        if self.clipboard.set_text(text, false) {
            self.forget_remote_copy();
            true
        } else {
            self.notify(
                NoticeKind::Warning,
                t!("editor-paste-clipboard-unavailable"),
            );
            false
        }
    }
}
