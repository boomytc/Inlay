//! 工作区文本修改的校验、后台读取和事务应用。

use std::collections::HashSet;
use std::path::Path;

use crate::app::workspace::batch::{LoadedEdit, OpenEdit, Prepared};
use inlay_lsp::{PositionEncoding, ServerCommand, TextEdit, WorkspaceEdit};

use super::*;

/// 一组编辑完成后要执行的操作。
pub(super) enum AfterEdit {
    /// 重命名修改本身就是全部操作。
    Rename,
    /// 暂存文件移动前的建议，移动成功后进入批量审阅。
    FileMove(inlay_lsp::RequestId, move_files::Targets),
    /// 修改完成后可执行一个服务器命令。
    Action(Option<ServerCommand>),
    /// 将成功或失败发回服务器，附带中心分配的编辑请求编号。
    Reply(u64),
}

/// 在后台读取后才可以准备的文档。
struct Unopened {
    /// 预留给后台读取的文档标识。
    id: DocumentId,
    /// 规范化的文件路径。
    path: PathBuf,
    /// 尚未换算的文本修改。
    edits: Vec<TextEdit>,
}

/// 后台读取的结果及处理后要执行的操作。
pub(crate) struct WorkspaceResult {
    /// 原服务器的运行标识。
    wake: u64,
    /// 完成后要执行的操作。
    after: AfterEdit,
    /// 文档和事务。任何一处无法准备时舍弃整组编辑。
    edit: Option<Prepared>,
}

impl std::fmt::Debug for WorkspaceResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceResult")
            .field("wake", &self.wake)
            .field("prepared", &self.edit.is_some())
            .finish_non_exhaustive()
    }
}

impl App {
    /// 校验文档版本，已有内容直接使用，尚未打开的文件交给后台读取。
    pub(super) fn apply_lsp_workspace(&mut self, wake: u64, edit: WorkspaceEdit, after: AfterEdit) {
        let prepared = self.prepare_workspace(wake, edit);
        let Some((encoding, open, unopened)) = prepared else {
            self.finish_lsp_workspace(WorkspaceResult {
                wake,
                after,
                edit: None,
            });
            return;
        };
        if unopened.is_empty() {
            self.finish_lsp_workspace(WorkspaceResult {
                wake,
                after,
                edit: Some(Prepared {
                    open,
                    loaded: Vec::new(),
                }),
            });
            return;
        }
        let work = move || {
            let loaded = unopened
                .into_iter()
                .map(|item| {
                    let opened = match &after {
                        AfterEdit::FileMove(_, targets) => targets.read(&item.path)?,
                        _ => Document::read_any(&item.path),
                    };
                    let changes = edits::changes(opened.editable_rope()?, encoding, item.edits)?;
                    Some(LoadedEdit {
                        id: item.id,
                        path: item.path,
                        opened,
                        changes,
                    })
                })
                .collect::<Option<Vec<_>>>();
            WorkspaceResult {
                wake,
                after,
                edit: loaded.map(|loaded| Prepared { open, loaded }),
            }
        };
        if let Some(proxy) = self.link.proxy.clone() {
            inlay_editor::background::spawn(move || {
                let _ =
                    proxy.send_event(UserEvent::LspTask(Box::new(Background::Workspace(work()))));
            });
        } else {
            self.finish_lsp_workspace(work());
        }
    }

    /// 检查所有目标，并把编辑分成已打开和尚未打开的两组。
    ///
    /// 任一目标已在另一个窗口中打开时舍弃整组编辑，无论该文档是否与服务器关联。
    fn prepare_workspace(
        &mut self,
        wake: u64,
        edit: WorkspaceEdit,
    ) -> Option<(PositionEncoding, Vec<OpenEdit>, Vec<Unopened>)> {
        if edit.resource_operations || self.editor.all_locked() {
            return None;
        }
        let hub = self.lsp_hub();
        let hub = hub.borrow();
        let (key, server) = hub.find(wake)?;
        let encoding = server.caps.as_ref()?.encoding;
        let session = self.lsp.sessions.get(key);
        let mut open = Vec::new();
        let mut unopened = Vec::new();
        let mut seen = HashSet::new();
        let owner = self.lsp_owner();
        let elsewhere = |uri: &str| hub.owner(key, uri).is_some_and(|(o, _)| o != owner);
        for item in edit.documents {
            let given = inlay_tools::shell::lsp_path(&key.root, &item.uri)?;
            let path = self.editor.document_path(&given);
            // 另一个窗口中打开的文件可能有未保存的修改，在本窗口中修改会产生两份不同的副本。
            if elsewhere(&item.uri)
                || self.open_in_other_window(&path)
                || self.open_in_other_window(&given)
            {
                return None;
            }
            if !seen.insert(path.clone()) {
                return None;
            }
            if let Some(doc) = self
                .editor
                .documents
                .iter()
                .find(|doc| doc.path.as_ref() == Some(&path))
            {
                // 处于临时编辑中（就地重命名）的文档在结束时撤回全部修改，不接受其他编辑。
                if doc.readonly_reason().is_some() || doc.in_provisional() {
                    return None;
                }
                let sent = session.and_then(|session| session.documents.get(&doc.id));
                if let Some(version) = item.version
                    && sent?.version != version
                {
                    return None;
                }
                // 服务器跟踪的文档还有未发送的修改时，编辑依据的是旧文本；不带版本的编辑同样拒绝。
                if sent.is_some_and(|sent| sent.revision != doc.revision) {
                    return None;
                }
                open.push(OpenEdit {
                    id: doc.id,
                    revision: doc.revision,
                    changes: edits::changes(doc.text().rope()?, encoding, item.edits)?,
                });
            } else {
                if item.version.is_some() {
                    return None;
                }
                unopened.push((path, item.edits));
            }
        }
        let unopened = unopened
            .into_iter()
            .map(|(path, edits)| Unopened {
                id: self.editor.allocate_id(),
                path,
                edits,
            })
            .collect();
        Some((encoding, open, unopened))
    }

    /// 确认从发起读取到现在目标未变，再按文档提交事务。
    pub(super) fn finish_lsp_workspace(&mut self, result: WorkspaceResult) {
        let WorkspaceResult { wake, after, edit } = result;
        if let AfterEdit::FileMove(id, _) = after {
            return self.finish_reference_move(wake, id, edit);
        }
        let hub = self.lsp_hub();
        let Some(key) = hub.borrow().find(wake).map(|(key, _)| key.clone()) else {
            return;
        };
        if matches!(after, AfterEdit::Rename)
            && edit
                .as_ref()
                .is_some_and(|e| e.open.len() + e.loaded.len() > 1)
        {
            if let Some(edit) = edit {
                self.begin_review(edit, None);
            }
            return;
        }
        let applied = edit.is_some_and(|edit| self.commit_workspace(edit));
        if let AfterEdit::Reply(ticket) = after {
            let outcome = if applied {
                Ok(())
            } else {
                Err(t!("lsp-edit-failed").to_owned())
            };
            hub.borrow_mut().reply_edit(&key, ticket, outcome);
        } else if !applied {
            self.hint_at_name(t!("lsp-edit-failed"));
        } else if let AfterEdit::Action(Some(command)) = after {
            self.execute_lsp_action(wake, command);
        }
    }
}

impl App {
    /// 是否有其他窗口打开了 `path`。
    fn open_in_other_window(&self, path: &Path) -> bool {
        self.link.shared.opened_elsewhere(path, self.link.key)
    }
}
