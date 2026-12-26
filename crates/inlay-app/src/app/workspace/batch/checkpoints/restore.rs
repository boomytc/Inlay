//! 复核审阅时的每一份快照后先保存自动检查点。普通修改只进入编辑器，路径变化另行确认。
use super::*;
use inlay_backend::fs;
use store::Result;

struct Job {
    file: File,
    id: DocumentId,
    revision: Option<u64>,
}

fn stale() -> &'static str {
    t!("batch-changed")
}

impl Comparison {
    fn selected(self, rows: &[Row], app: &mut App) -> Result<Vec<Job>> {
        let mut jobs = Vec::new();
        for mut file in self.files.into_iter().filter(|f| rows[f.start].checked) {
            if jobs.len() >= 256 {
                return Err(t!("checkpoint-select-limit"));
            }
            let mut open = None;
            for path in file.from.iter().chain(file.to.iter()) {
                if app.link.shared.opened_elsewhere(path, app.link.key) {
                    return Err(stale());
                }
                if let Some(d) = app
                    .editor
                    .documents
                    .iter()
                    .find(|d| d.path.as_ref() == Some(path))
                {
                    if file.from != file.to {
                        return Err(t!("checkpoint-close-path"));
                    }
                    if d.readonly_reason().is_some()
                        || d.in_provisional()
                        || d.in_conflict()
                        || app.saving(d.id)
                        || d.text()
                            .rope()
                            .is_none_or(|r| r != editor_text(&file.before))
                    {
                        return Err(stale());
                    }
                    open = Some((d.id, d.revision));
                }
            }
            let (id, revision) =
                open.map_or_else(|| (app.editor.allocate_id(), None), |(id, r)| (id, Some(r)));
            if file.end > file.start + 1 {
                let mut i = file.end;
                file.changes.retain(|_| {
                    i -= 1;
                    rows[i].checked
                });
            }
            jobs.push(Job { file, id, revision });
        }
        Ok(jobs)
    }
}

struct Ready {
    edit: Prepared,
    structure: Vec<File>,
    expected: Vec<(DocumentId, PathBuf, DiskVersion)>,
}

impl Store {
    fn backup(&self, jobs: Vec<Job>, overlays: Overlays) -> Result<Ready> {
        let snapshot = self.capture(overlays)?;
        let mut ready = Ready {
            edit: Prepared {
                open: vec![],
                loaded: vec![],
            },
            structure: vec![],
            expected: vec![],
        };
        for job in jobs {
            let file = job.file;
            if let Some(path) = &file.from
                && (snapshot.files.get(path) != Some(&file.before)
                    || snapshot.versions.get(path).copied() != file.version)
            {
                return Err(stale());
            }
            if file.from != file.to {
                if let Some(path) = &file.to
                    && self.inspect(path)?.is_some()
                {
                    return Err(stale());
                }
                ready.structure.push(file);
                continue;
            }
            let path = file.from.unwrap();
            ready
                .expected
                .push((job.id, path.clone(), file.version.ok_or_else(stale)?));
            if let Some(revision) = job.revision {
                ready.edit.open.push(OpenEdit {
                    id: job.id,
                    revision,
                    changes: file.changes,
                });
            } else {
                let opened = Document::read_any(&path);
                if opened
                    .editable_rope()
                    .is_none_or(|r| r != editor_text(&file.before))
                {
                    return Err(stale());
                }
                ready.edit.loaded.push(LoadedEdit {
                    id: job.id,
                    path,
                    opened,
                    changes: file.changes,
                });
            }
        }
        self.write(t!("checkpoint-backup"), &snapshot)?;
        Ok(ready)
    }

    fn verify_structure(&self, file: &File) -> Result<()> {
        if let Some(path) = &file.from
            && (self.bytes(path)? != file.before.as_bytes()
                || Some(self.version(path)?) != file.version)
        {
            return Err(stale());
        }
        if let Some(path) = &file.to
            && self.inspect(path)?.is_some()
        {
            return Err(stale());
        }
        Ok(())
    }
    fn restore_structure(&self, files: &[File]) -> Result<()> {
        // 目标一律独占新建，失败时不删除任何原件。确认创建后才移走已核对的原件。
        for file in files {
            self.verify_structure(file)?;
            if let Some(path) = &file.to {
                fs::create_dir_all(path.parent().ok_or_else(stale)?).map_err(|_| stale())?;
                self.verify_structure(file)?;
                self.create(path, file.after.as_bytes(), file.mode)?;
            }
        }
        for file in files {
            if let Some(path) = &file.from {
                if self.bytes(path)? != file.before.as_bytes()
                    || Some(self.version(path)?) != file.version
                {
                    return Err(stale());
                }
                if let Some(target) = &file.to
                    && self.bytes(target)? != file.after.as_bytes()
                {
                    return Err(stale());
                }
                crate::system::move_to_trash(path).map_err(|_| stale())?;
            }
        }
        Ok(())
    }
}

impl App {
    pub(in crate::app::workspace::batch) fn confirm_checkpoint_restore(&mut self) {
        let Some(r) = self.batch_review() else { return };
        let Some(Plan::Snapshot(p)) = &r.plan else {
            return;
        };
        if !p.restoring() {
            return;
        }
        let selected: Vec<_> = r.rows.iter().map(|row| row.checked).collect();
        let count = p.count(&r.rows);
        let paths = p
            .files
            .iter()
            .filter(|f| r.rows[f.start].checked && f.from != f.to)
            .count();
        let ticket = self.panels.batch.ticket;
        let title = if paths > 0 {
            t!("checkpoint-confirm-files", count = count, paths = paths)
        } else {
            t!("checkpoint-confirm", count = count)
        };
        self.choose_titles(vec![title, t!("common-cancel").into()], move |app, i| {
            if i != 0
                || app.panels.batch.ticket != ticket
                || app.batch_review().is_none_or(|r| {
                    !r.apply_enabled()
                        || r.rows
                            .iter()
                            .map(|row| row.checked)
                            .ne(selected.iter().copied())
                })
            {
                return;
            }
            if let Err(reason) = app.restore_checkpoint() {
                app.flash(reason);
            }
        });
    }

    fn restore_checkpoint(&mut self) -> Result<()> {
        if self.editor.all_locked() || self.panels.batch.applying {
            return Err(stale());
        }
        let review = self.panels.batch.review.take().ok_or_else(stale)?;
        self.close_review_tab(&review);
        let Some(Plan::Snapshot(p)) = review.plan else {
            return Err(stale());
        };
        let store = self
            .checkpoint_store()
            .filter(|s| *s == p.store)
            .ok_or_else(stale)?;
        let jobs = p.selected(&review.rows, self)?;
        let count = jobs.len();
        let overlays = self.unsaved_texts();
        let duplicate = store.clone();
        let ticket = self.panels.batch.ticket;
        self.panels.batch.applying = true;
        self.prepare(
            move || store.backup(jobs, overlays),
            move |app, result| {
                app.panels.batch.applying = false;
                if ticket != app.panels.batch.ticket {
                    return;
                }
                match result.and_then(|ready| app.accept_restore(&duplicate, ready)) {
                    Ok(()) => {
                        app.notify(NoticeKind::Info, t!("checkpoint-restored", count = count))
                    }
                    Err(e) => app.notify(NoticeKind::Warning, e.to_owned()),
                }
            },
        );
        Ok(())
    }

    fn accept_restore(&mut self, store: &Store, ready: Ready) -> Result<()> {
        if self.checkpoint_store().as_ref() != Some(store) || self.editor.all_locked() {
            return Err(stale());
        }
        for file in &ready.structure {
            for path in file.from.iter().chain(&file.to) {
                if self
                    .editor
                    .documents
                    .iter()
                    .any(|d| d.path.as_ref() == Some(path))
                    || self.link.shared.opened_elsewhere(path, self.link.key)
                {
                    return Err(stale());
                }
            }
            store.verify_structure(file)?;
        }
        for (id, path, version) in &ready.expected {
            if store.inspect(path)?.is_none() || store.version(path)? != *version {
                return Err(stale());
            }
            if let Some(doc) = self.editor.document_mut(*id)
                && (doc.path.as_ref() != Some(path) || doc.check_overwrite())
            {
                return Err(stale());
            }
        }
        for job in &ready.edit.loaded {
            let bytes = store.bytes(&job.path)?;
            let text = std::str::from_utf8(&bytes).map_err(|_| stale())?;
            if job
                .opened
                .editable_rope()
                .is_none_or(|r| r != editor_text(text))
            {
                return Err(stale());
            }
        }
        let ids = ready.expected.iter().map(|e| e.0);
        if !self.commit_workspace(ready.edit) {
            return Err(stale());
        }
        self.panels.batch.undo = ids
            .filter_map(|id| {
                let d = self.editor.document(id)?;
                Some(Checkpoint {
                    id,
                    revision: d.revision,
                    version: d.history.version(),
                })
            })
            .collect();
        if !ready.structure.is_empty() {
            let result = store.restore_structure(&ready.structure);
            self.check_disk();
            if result.is_err() {
                return Err(t!("checkpoint-partial"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_checkpoint_cannot_remove_an_identical_replacement() {
        let home = tempfile::tempdir().unwrap();
        let root = inlay_config::files::canonicalize(home.path()).unwrap();
        let store = Store::new(
            &root.join("backups"),
            vec![root.clone()],
            Default::default(),
        )
        .unwrap();
        let path = root.join("a.txt");
        std::fs::write(&path, "same").unwrap();
        let current = store.capture(BTreeMap::new()).unwrap();
        let (plan, _) = Comparison::new(
            store.clone(),
            "current".into(),
            "old".into(),
            current,
            Snapshot::default(),
            true,
        )
        .unwrap();
        assert!(store.verify_structure(&plan.files[0]).is_ok());
        std::fs::rename(&path, root.join("elsewhere")).unwrap();
        std::fs::write(&path, "same").unwrap();
        assert!(store.verify_structure(&plan.files[0]).is_err());
    }
}
