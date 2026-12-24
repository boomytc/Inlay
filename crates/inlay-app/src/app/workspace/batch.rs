//! 全局替换与语言服务共用的批量修改。先校验全部目标，再逐文档提交一个撤销单元。
use super::*;
use crate::app::input::context_menu::MenuLabel;
use inlay_core::{EditKind, Selection, Transaction};
use inlay_editor::diff_view::{DiffSide, DiffView};
use inlay_editor::{Document, DocumentId};
use inlay_i18n::t;
use ropey::Rope;
use std::path::PathBuf;

/// 一份编辑前已打开的文档及其版本和改动。
pub(in crate::app) struct OpenEdit {
    /// 文档标识。
    pub(in crate::app) id: DocumentId,
    /// 准备工作开始时的编辑版本。
    pub(in crate::app) revision: u64,
    /// 根据准备时的快照换算的修改。
    pub(in crate::app) changes: Vec<inlay_core::Change>,
}

/// 一次验证通过的工作区编辑。
pub(in crate::app) struct Prepared {
    /// 已打开的文档及其编辑。
    pub(in crate::app) open: Vec<OpenEdit>,
    /// 尚未打开且已在后台读取的文档。
    pub(in crate::app) loaded: Vec<LoadedEdit>,
}

/// 在后台读好的文档及在其快照上验证过的修改。
pub(in crate::app) struct LoadedEdit {
    /// 预留给标签的文档标识。
    pub(in crate::app) id: DocumentId,
    /// 文档路径。
    pub(in crate::app) path: PathBuf,
    /// 已加载的内容和编码。
    pub(in crate::app) opened: inlay_editor::Opened,
    /// 待应用的修改。
    pub(in crate::app) changes: Vec<inlay_core::Change>,
}

impl App {
    /// 所有已打开文档仍保持原版本时，每个文档只提交一个撤销单元。
    pub(in crate::app) fn commit_workspace(&mut self, edit: Prepared) -> bool {
        if self.editor.all_locked()
            || !edit.open.iter().all(|job| {
                self.editor.document(job.id).is_some_and(|doc| {
                    doc.revision == job.revision
                        && !self.saving(job.id)
                        && !doc.in_conflict()
                        && doc
                            .path
                            .as_ref()
                            .is_none_or(|p| !self.link.shared.opened_elsewhere(p, self.link.key))
                        && doc.readonly_reason().is_none()
                        && !doc.in_provisional()
                })
            })
            || edit.loaded.iter().any(|new| {
                self.link.shared.opened_elsewhere(&new.path, self.link.key)
                    || (self.editor.documents.iter())
                        .any(|doc| doc.path.as_ref() == Some(&new.path))
            })
        {
            return false;
        }
        let active = self.editor.active().map(|doc| doc.id);
        for job in edit.open {
            if let Some(doc) = self.editor.document_mut(job.id) {
                apply(doc, job.changes);
            }
        }
        for job in edit.loaded {
            let mut doc = Document::from_opened(job.id, job.path, job.opened);
            apply(&mut doc, job.changes);
            self.editor.insert_document(doc);
        }
        if let Some(index) = active.and_then(|id| self.editor.index_of(id)) {
            self.editor.active = Some(index);
        }
        self.lsp_documents_changed();
        self.relayout();
        self.request_redraw();
        true
    }
}

/// 应用以字符为单位的修改，让选区随原文本移动。
fn apply(doc: &mut Document, changes: Vec<inlay_core::Change>) {
    if !changes.is_empty() {
        let before = doc.selection;
        let mapped = inlay_core::diff::map_positions(&changes, &[before.anchor, before.head]);
        let after = Selection::new(mapped[0], mapped[1]);
        doc.apply(Transaction::new(changes, before, after, EditKind::Other));
    }
}

#[derive(Default)]
pub(in crate::app) struct Batches {
    review: Option<Review>,
    ticket: u64,
    applying: bool,
    undo: Vec<Checkpoint>,
}

impl Batches {
    pub(in crate::app) fn busy(&self) -> bool {
        self.applying
    }
}

struct Review {
    edit: Prepared,
    search: Option<Confirmation>,
    root: Option<PathBuf>,
    rows: Vec<Row>,
}

struct Row {
    id: DocumentId,
    name: String,
    before: Rope,
    checked: bool,
}
struct Checkpoint {
    id: DocumentId,
    revision: u64,
    version: u64,
}

const MAX_REVIEW: usize = 64 << 20;

impl App {
    /// 逐文件生成修改，只读后台快照。实际写入前再次检查结果版本、磁盘及各编辑器版本。
    pub(in crate::app) fn review_replacements(&mut self, plan: Confirmation) {
        if !self.can_replace_results() {
            return;
        }
        if !self.confirmation_current(&plan) {
            self.flash(t!("batch-changed"));
            return;
        }
        let Some(query) = self.panels.global.engine.query().cloned() else {
            return;
        };
        let replacement = self.panels.global.replace.text().to_owned();
        let mut targets = vec![];
        let files: Vec<_> = self
            .panels
            .global
            .engine
            .results
            .iter()
            .filter(|file| plan.includes(&file.path))
            .cloned()
            .collect();
        for file in files {
            if let Some(reason) = self.replacement_blocked(&file.path) {
                self.notify(NoticeKind::Error, reason);
                return;
            }
            let open = if let Some(doc) = self.result_document(&file.path) {
                if let Some(reason) = doc.readonly_reason() {
                    self.flash(reason);
                    return;
                }
                let Some(text) = doc.text().rope() else {
                    self.flash(t!("batch-limit"));
                    return;
                };
                Some((doc.id, doc.revision, text.clone(), doc.line_ending))
            } else {
                None
            };
            let id = open
                .as_ref()
                .map_or_else(|| self.editor.allocate_id(), |o| o.0);
            targets.push((file, id, open));
        }
        self.panels.batch.ticket += 1;
        self.panels.batch.review = None;
        let ticket = self.panels.batch.ticket;
        self.prepare(
            move || {
                let mut result = Prepared {
                    open: vec![],
                    loaded: vec![],
                };
                let mut remaining = MAX_REVIEW;
                for (file, id, open) in targets {
                    let path = file.path;
                    let mut changes = |text: &Rope, ending| {
                        remaining = remaining
                            .checked_sub(text.len_bytes())
                            .ok_or(t!("batch-limit"))?;
                        let edits = inlay_editor::replacement_changes(
                            text.clone(),
                            ending,
                            &query,
                            &replacement,
                            &file.matches,
                        )?;
                        if edits.len() != file.matches.len() {
                            return Err(t!("batch-changed"));
                        }
                        for edit in &edits {
                            remaining = remaining
                                .checked_sub(edit.inserted.len() + edit.removed.len())
                                .ok_or(t!("batch-limit"))?;
                        }
                        Ok(edits)
                    };
                    if let Some((_, revision, text, ending)) = open {
                        result.open.push(OpenEdit {
                            id,
                            revision,
                            changes: changes(&text, ending)?,
                        });
                    } else {
                        if !inlay_backend::fs::metadata(&path)
                            .is_ok_and(|m| m.len <= MAX_REVIEW as u64)
                        {
                            return Err(t!("batch-limit"));
                        }
                        let opened = Document::read_any(&path);
                        let edits = changes(
                            opened.editable_rope().ok_or(t!("batch-limit"))?,
                            opened.text_ending().ok_or(t!("batch-limit"))?,
                        )?;
                        result.loaded.push(LoadedEdit {
                            id,
                            path,
                            opened,
                            changes: edits,
                        });
                    }
                }
                Ok(result)
            },
            move |app, result| {
                if app.panels.batch.ticket != ticket {
                    return;
                }
                if !app.confirmation_current(&plan) {
                    app.flash(t!("batch-changed"));
                    return;
                }
                match result {
                    Ok(edit) => app.begin_review(edit, Some(plan)),
                    Err(reason) => app.flash(reason),
                }
            },
        );
    }

    pub(in crate::app) fn begin_review(
        &mut self,
        mut edit: Prepared,
        search: Option<Confirmation>,
    ) {
        if self.panels.batch.applying {
            self.flash(t!("workspace-replace-all-busy"));
            return;
        }
        edit.open.retain(|job| !job.changes.is_empty());
        edit.loaded.retain(|job| !job.changes.is_empty());
        let mut rows = vec![];
        for job in &edit.open {
            let Some(doc) = self
                .editor
                .document(job.id)
                .filter(|doc| doc.revision == job.revision)
            else {
                self.flash(t!("batch-changed"));
                return;
            };
            let Some(before) = doc.text().rope().cloned() else {
                self.flash(t!("batch-limit"));
                return;
            };
            let name = doc
                .path
                .as_deref()
                .map(|path| self.review_name(path))
                .unwrap_or_else(|| doc.name().into_owned());
            rows.push(Row {
                id: job.id,
                name,
                before,
                checked: true,
            });
        }
        for job in &edit.loaded {
            let Some(before) = job.opened.editable_rope().cloned() else {
                self.flash(t!("batch-limit"));
                return;
            };
            rows.push(Row {
                id: job.id,
                name: self.review_name(&job.path),
                before,
                checked: true,
            });
        }
        if rows.is_empty() {
            self.flash(t!("batch-empty"));
            return;
        }
        self.panels.batch.ticket += 1;
        self.panels.batch.review = Some(Review {
            edit,
            search,
            rows,
            root: self.editor.root().map(PathBuf::from),
        });
        self.review_batch();
    }

    fn review_name(&self, path: &std::path::Path) -> String {
        self.relative_path(path)
            .unwrap_or_else(|| inlay_editor::display_path(path, None))
    }

    pub(in crate::app) fn review_batch(&mut self) {
        let Some(review) = self.panels.batch.review.as_ref() else {
            if self.panels.global.replace_open && self.panels.global.engine.total() > 0 {
                self.review_replacements(self.replacement_confirmation());
            } else {
                self.flash(t!("batch-empty"));
            }
            return;
        };
        let count = review.rows.iter().filter(|r| r.checked).count();
        let ticket = self.panels.batch.ticket;
        let mut menu = vec![
            (MenuLabel::plain(&t!("batch-apply", count = count)), None),
            (MenuLabel::plain(t!("batch-diff")), None),
            (MenuLabel::plain(t!("batch-toggle")), None),
            (MenuLabel::plain(t!("batch-skip")), None),
        ];
        menu.extend(
            review
                .rows
                .iter()
                .map(|row| (MenuLabel::plain(&row.name), Some(row.checked))),
        );
        self.flash(t!("batch-hint"));
        self.show_choices(menu, move |app, i| {
            if ticket != app.panels.batch.ticket {
                return;
            }
            let Some(review) = &mut app.panels.batch.review else {
                return;
            };
            match i {
                0 if count > 0 => {
                    app.apply_review();
                    return;
                }
                1 => {
                    let names = review.rows.iter().map(|r| r.name.clone()).collect();
                    app.choose_titles(names, move |app, j| app.review_diff(ticket, j));
                    return;
                }
                2 => {
                    let all = count == review.rows.len();
                    for row in &mut review.rows {
                        row.checked = !all;
                    }
                }
                3 => {
                    app.panels.batch.review = None;
                    app.panels.batch.ticket += 1;
                    return;
                }
                n if n >= 4 => {
                    let row = &mut review.rows[n - 4];
                    row.checked = !row.checked;
                }
                _ => {}
            }
            app.review_batch();
        });
    }

    fn review_diff(&mut self, ticket: u64, index: usize) {
        if ticket != self.panels.batch.ticket {
            return;
        }
        let Some(review) = self.panels.batch.review.as_ref() else {
            return;
        };
        let Some(row) = review.rows.get(index) else {
            return;
        };
        let before = row.before.clone();
        let changes = if index < review.edit.open.len() {
            review.edit.open[index].changes.clone()
        } else {
            review.edit.loaded[index - review.edit.open.len()]
                .changes
                .clone()
        };
        let name = row.name.clone();
        self.prepare(
            move || {
                let mut after = before.clone();
                for change in changes {
                    change.apply(&mut after);
                }
                let language = inlay_syntax::detect(&name);
                let view = DiffView::new(
                    DiffSide::new(t!("batch-before"), &before.to_string(), None, language),
                    DiffSide::new(t!("batch-after"), &after.to_string(), None, language),
                );
                (t!("batch-compare", name = name), view)
            },
            move |app, (title, view)| {
                if app.panels.batch.ticket == ticket && app.panels.batch.review.is_some() {
                    app.show_compare(&title, view);
                    app.flash(t!("batch-hint"));
                }
            },
        );
    }

    fn apply_review(&mut self) {
        if !self.can_replace_results() {
            return;
        }
        let Some(Review {
            mut edit,
            rows,
            search,
            root,
        }) = self.panels.batch.review.take()
        else {
            return;
        };
        let ids: std::collections::HashSet<_> =
            rows.iter().filter(|r| r.checked).map(|r| r.id).collect();
        edit.open.retain(|e| ids.contains(&e.id));
        edit.loaded.retain(|e| ids.contains(&e.id));
        self.panels.batch.applying = true;
        self.panels.batch.ticket += 1;
        self.prepare(
            move || {
                // 尚未打开的文件可能在审阅期间被外部工具重写。重新按原打开流程读取并比较文本。
                edit.loaded
                    .iter()
                    .all(|job| {
                        let current = Document::read_any(&job.path);
                        current.editable_rope().is_some()
                            && current.editable_rope() == job.opened.editable_rope()
                    })
                    .then_some(edit)
            },
            move |app, prepared| {
                app.panels.batch.applying = false;
                if root.as_deref() != app.editor.root()
                    || search
                        .as_ref()
                        .is_some_and(|plan| !app.confirmation_current(plan))
                    || !prepared.is_some_and(|edit| app.commit_workspace(edit))
                {
                    app.flash(t!("batch-changed"));
                    return;
                }
                app.panels.batch.undo = ids
                    .into_iter()
                    .filter_map(|id| {
                        let doc = app.editor.document(id)?;
                        Some(Checkpoint {
                            id,
                            revision: doc.revision,
                            version: doc.history.version(),
                        })
                    })
                    .collect();
                if search.is_some() {
                    app.run_global_search();
                }
                app.notify(
                    NoticeKind::Info,
                    t!("batch-applied", count = app.panels.batch.undo.len()),
                );
            },
        );
    }

    pub(in crate::app) fn undo_batch(&mut self) {
        let steps = &self.panels.batch.undo;
        if steps.is_empty() {
            self.flash(t!("batch-no-undo"));
            return;
        }
        // 全部验证后才撤销第一份。撤销栈顶必须仍是同一个版本，不能吃掉后续键入。
        if self.panels.batch.applying
            || self.editor.all_locked()
            || steps.iter().any(|s| {
                self.saving(s.id)
                    || !self.editor.document(s.id).is_some_and(|doc| {
                        doc.revision == s.revision
                            && doc.history.version() == s.version
                            && doc.history.last().is_some()
                            && doc.readonly_reason().is_none()
                            && !doc.in_provisional()
                            && !doc.in_conflict()
                            && doc.path.as_ref().is_none_or(|p| {
                                !self.link.shared.opened_elsewhere(p, self.link.key)
                            })
                    })
            })
        {
            self.flash(t!("batch-changed"));
            return;
        }
        for step in std::mem::take(&mut self.panels.batch.undo) {
            let width = self.editor.tab_width;
            if let Some(doc) = self.editor.document_mut(step.id) {
                doc.execute(inlay_editor::Command::Undo, 1, width);
            }
        }
        self.lsp_documents_changed();
        if self.panels.global.engine.query().is_some() {
            self.run_global_search();
        }
        self.relayout();
        self.request_redraw();
        self.flash(t!("batch-undone"));
    }
}
