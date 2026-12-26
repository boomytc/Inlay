//! 已连接的服务器可以在文件树改名之前提出编辑。协议查询、后台准备和磁盘操作
//! 只持有一个续接点；仅在原目录、文件身份仍然匹配时消费一次。
use super::*;
use crate::app::workspace::batch::Prepared;
use inlay_backend::fs;
use inlay_editor::DiskVersion;
use inlay_lsp::{InteractiveResponse, Request, RequestId, Response, WorkspaceEdit};
use std::path::Path;
use std::time::SystemTime;

type Continue = Box<dyn FnOnce(&mut App, Option<Prepared>)>;

pub(super) struct Pending {
    pub(super) key: ServerKey,
    pub(super) wake: u64,
    pub(super) id: RequestId,
    sources: Vec<(PathBuf, DiskVersion)>,
    destinations: HashMap<PathBuf, (u64, u64)>,
    revisions: HashMap<PathBuf, (DocumentId, u64)>,
    started: fs::Stamp,
    then: Continue,
}

/// 服务器答复时确认的文件身份。后台开始读取时，原路径可能已指向另一份文本。
pub(super) struct Targets(HashMap<PathBuf, DiskVersion>);

impl Targets {
    pub(super) fn read(&self, path: &Path) -> Option<inlay_editor::Opened> {
        let expected = self.0.get(path)?;
        let current = || fs::symlink_metadata(path).ok().map(DiskVersion::from);
        if current().as_ref() != Some(expected) {
            return None;
        }
        let opened = Document::read_any(path);
        (current().as_ref() == Some(expected)).then_some(opened)
    }
}

impl Pending {
    fn targets(&self, app: &App, edits: &WorkspaceEdit) -> Option<Targets> {
        if edits.resource_operations || edits.documents.len() > 256 {
            return None;
        }
        let mut targets = HashMap::new();
        let mut budget = 64u64 << 20;
        for item in &edits.documents {
            let given = inlay_tools::shell::lsp_path(&self.key.root, &item.uri)?;
            if !given.starts_with(&self.key.root)
                || given
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
            {
                return None;
            }
            let path = app.editor.document_path(&given);
            let relative = path.strip_prefix(&self.key.root).ok()?;
            if app
                .editor
                .workspace
                .as_ref()
                .and_then(|w| w.folder_of(&path))
                .is_none()
                || relative
                    .iter()
                    .any(|part| part.eq_ignore_ascii_case(std::ffi::OsStr::new(".git")))
            {
                return None;
            }
            let meta = fs::symlink_metadata(&given).ok()?;
            if !meta.is_file()
                || meta.len > inlay_editor::LARGE_FILE
                || meta.modified.is_some_and(|v| v > self.started)
                || meta.changed.is_some_and(|v| v > self.started)
            {
                return None;
            }
            budget = budget.checked_sub(meta.len)?;
            let doc = app
                .editor
                .documents
                .iter()
                .find(|doc| doc.path.as_ref() == Some(&path));
            if doc.is_some_and(|d| d.is_dirty() || d.in_conflict() || app.saving(d.id))
                || doc.map(|d| (d.id, d.revision)) != self.revisions.get(&path).copied()
            {
                return None;
            }
            if doc.is_none() {
                targets.insert(path, DiskVersion::from(meta));
            }
        }
        Some(Targets(targets))
    }
}

impl App {
    /// 不启动服务器；只询问本窗口已经使用、且明确注册了匹配路径的服务器。
    pub(in crate::app) fn before_reference_move(
        &mut self,
        pairs: &[(PathBuf, PathBuf)],
        then: impl FnOnce(&mut App, Option<Prepared>) + 'static,
    ) {
        if self.lsp.file_move.is_some() {
            self.flash(t!("workspace-replace-all-busy"));
            return;
        }
        if pairs.is_empty()
            || !self.lsp_enabled()
            || !self.lsp_running()
            || pairs.iter().any(|(p, q)| {
                p == q
                    || inlay_backend::is_remote(p)
                    || inlay_backend::is_remote(q)
                    || self
                        .editor
                        .workspace
                        .as_ref()
                        .is_none_or(|w| w.folder_of(p).is_none() || w.folder_of(q).is_none())
            })
        {
            return then(self, None);
        }
        let hub = self.lsp_hub();
        let owner = self.lsp_owner();
        let mut candidates: Vec<_> = hub
            .borrow()
            .servers()
            .filter_map(|(key, s)| {
                let caps = s.caps.as_ref()?;
                (s.live()
                    && !caps.will_rename.is_empty()
                    && self.lsp.sessions.contains_key(key)
                    && pairs
                        .iter()
                        .all(|(p, q)| p.starts_with(&key.root) && q.starts_with(&key.root)))
                .then(|| (key.clone(), s.wake, Rc::clone(caps)))
            })
            .collect();
        if candidates.is_empty() {
            return then(self, None);
        }
        candidates.sort_by(|a, b| {
            b.0.root
                .components()
                .count()
                .cmp(&a.0.root.components().count())
                .then(a.1.cmp(&b.1))
        });
        let mut sources = Vec::new();
        let mut destinations = HashMap::new();
        let mut folders = Vec::new();
        for (p, q) in pairs {
            let Some(dir) = q.parent() else {
                return then(self, None);
            };
            if !destinations.contains_key(dir) {
                let Some(identity) = fs::metadata(dir).ok().and_then(|m| m.identity()) else {
                    return then(self, None);
                };
                destinations.insert(dir.to_owned(), identity);
            }
            let Ok(meta) = fs::symlink_metadata(p) else {
                return then(self, None);
            };
            if !(meta.is_file() || meta.is_dir()) {
                return then(self, None);
            }
            folders.push(meta.is_dir());
            sources.push((p.clone(), DiskVersion::from(meta)));
        }
        self.sync_lsp_documents();
        for (key, wake, caps) in candidates {
            if !hub.borrow().uses(&key, owner) {
                continue;
            }
            let covered = |path: &Path, folder: bool| {
                caps.will_rename.iter().any(|filter| {
                    filter.matches(path, folder)
                        || path
                            .strip_prefix(&key.root)
                            .is_ok_and(|relative| filter.matches(relative, folder))
                })
            };
            let files: Vec<_> = pairs
                .iter()
                .zip(folders.iter().copied())
                .filter(|((p, _), folder)| covered(p, *folder))
                .filter_map(|((p, q), _)| {
                    Some((
                        inlay_tools::shell::lsp_uri(p)?,
                        inlay_tools::shell::lsp_uri(q)?,
                    ))
                })
                .collect();
            if files.is_empty() {
                continue;
            }
            let started = SystemTime::now().into();
            let Some(id) =
                hub.borrow_mut()
                    .request(&key, owner, String::new(), 0, Request::WillRename(files))
            else {
                continue;
            };
            let revisions = self
                .editor
                .documents
                .iter()
                .filter_map(|d| Some((d.path.clone()?, (d.id, d.revision))))
                .collect();
            self.lsp.file_move = Some(Box::new(Pending {
                key,
                wake,
                id,
                sources,
                destinations,
                revisions,
                started,
                then: Box::new(then),
            }));
            return;
        }
        then(self, None);
    }

    pub(super) fn move_answered(
        &mut self,
        wake: u64,
        id: RequestId,
        result: Result<Response, RequestError>,
    ) {
        if let Ok(Response::Interactive(InteractiveResponse::Rename(Some(edit)))) = result
            && let Some(targets) = self
                .lsp
                .file_move
                .as_ref()
                .and_then(|p| p.targets(self, &edit))
        {
            self.apply_lsp_workspace(wake, edit, workspace::AfterEdit::FileMove(id, targets));
        } else {
            self.finish_reference_move(wake, id, None);
        }
    }

    pub(super) fn finish_reference_move(
        &mut self,
        wake: u64,
        id: RequestId,
        edit: Option<Prepared>,
    ) {
        if !self
            .lsp
            .file_move
            .as_ref()
            .is_some_and(|p| p.wake == wake && p.id == id)
        {
            return;
        }
        let Some(pending) = self.lsp.file_move.take() else {
            return;
        };
        self.wait_for_saves();
        if self.panels.name_input.is_some()
            // 等待服务器期间目录可能已被替换，甚至被改成指向工作区外的符号链接。
            || pending.destinations.iter().any(|(dir, identity)| {
                self.editor.workspace.as_ref().and_then(|w| w.folder_of(dir)).is_none()
                    || fs::metadata(dir).ok().and_then(|m| m.identity()) != Some(*identity)
            })
            || pending.sources.iter().any(|(path, version)| {
                self.editor
                    .workspace
                    .as_ref()
                    .and_then(|w| w.folder_of(path))
                    .is_none()
                    || fs::symlink_metadata(path)
                        .ok()
                        .map(DiskVersion::from)
                        .as_ref()
                        != Some(version)
            })
        {
            self.flash(t!("batch-changed"));
            return;
        }
        let still_live = self
            .lsp_hub()
            .borrow()
            .get(&pending.key)
            .is_some_and(|s| s.live() && s.wake == wake);
        let edit = edit.filter(|edit| {
            still_live
                && edit.open.iter().all(|e| {
                    self.editor.document(e.id).is_some_and(|d| {
                        d.revision == e.revision
                            && !d.is_dirty()
                            && !d.in_conflict()
                            && !self.saving(d.id)
                    })
                })
        });
        (pending.then)(self, edit);
    }

    pub(in crate::app) fn abandon_reference_move(&mut self) {
        if let Some(p) = self.lsp.file_move.take() {
            self.lsp_hub().borrow_mut().cancel(&p.key, p.id);
        }
    }
}

#[test]
fn will_rename_files_rejects_target_replaced_before_background_read() {
    let dir = std::env::temp_dir().join(format!("inlay-move-target-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("consumer.ts");
    std::fs::write(&path, "first").unwrap();
    let version = DiskVersion::from(fs::symlink_metadata(&path).unwrap());
    let targets = Targets(HashMap::from([(path.clone(), version)]));
    assert!(targets.read(&path).is_some());
    std::fs::rename(&path, dir.join("old.ts")).unwrap();
    std::fs::write(&path, "other").unwrap();
    assert!(targets.read(&path).is_none());
    let _ = std::fs::remove_dir_all(dir);
}
