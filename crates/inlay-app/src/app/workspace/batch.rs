//! 全局替换与语言服务共用的批量修改。先校验全部目标，再逐文档提交一个撤销单元。
mod checkpoints;
mod plan;
mod references;
mod three_way;
use plan::Plan;

const MAX_PREVIEW_LINES: usize = 100_000;

use super::*;
use cpui_render::Rect;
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
    moves: Vec<(PathBuf, PathBuf)>,
    move_scan: Option<std::sync::Arc<()>>,
    undo: Vec<Checkpoint>,
    pub(in crate::app) scroll: f32,
}

impl Batches {
    pub(super) fn leave_workspace(&mut self) {
        // 恢复正在后台备份时 review 已被取走。即使切回同一路径，也不能接收旧工作区的写操作。
        self.ticket += 1;
        self.move_scan = None;
        self.undo.clear();
        if !self.moves.is_empty() || self.review.as_ref().is_some_and(|r| r.plan.is_some()) {
            self.moves.clear();
            self.review = None;
        }
    }

    pub(in crate::app) fn busy(&self) -> bool {
        self.applying
    }
}

pub(crate) struct Review {
    tab: Option<DocumentId>,
    origin: Option<DocumentId>,
    pub(crate) selected: usize,
    pending: Option<usize>,
    edit: Prepared,
    plan: Option<Plan>,
    search: Option<Confirmation>,
    root: Option<PathBuf>,
    pub(crate) rows: Vec<Row>,
}

pub(crate) struct Row {
    id: DocumentId,
    pub(crate) name: String,
    before: Rope,
    pub(crate) checked: bool,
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
        self.dismiss_batch();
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

    pub(in crate::app) fn begin_review(&mut self, edit: Prepared, search: Option<Confirmation>) {
        self.start_review(edit, search, Vec::new());
    }

    fn start_review(
        &mut self,
        mut edit: Prepared,
        search: Option<Confirmation>,
        moves: Vec<(PathBuf, PathBuf)>,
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
        self.dismiss_batch();
        self.panels.batch.moves = moves;
        self.panels.batch.scroll = 0.0;
        self.panels.batch.review = Some(Review {
            tab: None,
            origin: self.editor.active().map(|doc| doc.id),
            selected: 0,
            pending: None,
            edit,
            plan: None,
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
        if review.root.as_deref() != self.editor.root() {
            self.panels.batch.review = None;
            self.flash(t!("batch-changed"));
            return;
        }
        if let Some(index) = review.tab.and_then(|id| self.editor.index_of(id)) {
            self.activate_tab(index);
            return;
        }
        self.review_diff(review.selected, false);
    }

    pub(crate) fn batch_review(&self) -> Option<&Review> {
        let review = self.panels.batch.review.as_ref()?;
        (review.tab == Some(self.editor.active()?.id)).then_some(review)
    }

    fn dismiss_batch(&mut self) {
        self.panels.batch.move_scan = None;
        self.panels.batch.moves.clear();
        let Some(review) = self.panels.batch.review.take() else {
            return;
        };
        self.close_review_tab(&review);
    }

    fn close_review_tab(&mut self, review: &Review) {
        if let Some(tab) = review.tab {
            let active = self.editor.active().is_some_and(|d| d.id == tab);
            self.close_documents(&[tab]);
            if active && let Some(index) = review.origin.and_then(|id| self.editor.index_of(id)) {
                self.activate_tab(index);
            }
        }
    }

    pub(in crate::app) fn press_batch(&mut self, action: BatchAction) {
        if self.batch_review().is_none() {
            return;
        }
        let Some(review) = self.panels.batch.review.as_mut() else {
            return;
        };
        if review.plan.is_some() {
            self.press_plan(action);
            self.request_redraw();
            return;
        }
        match action {
            BatchAction::Select(i) => self.review_diff(i, false),
            BatchAction::Toggle(i) => {
                if let Some(row) = review.rows.get_mut(i) {
                    row.checked = !row.checked;
                }
            }
            BatchAction::All => {
                let check = review.rows.iter().any(|r| !r.checked);
                for row in &mut review.rows {
                    row.checked = check;
                }
            }
            BatchAction::Apply if review.rows.iter().any(|r| r.checked) => self.apply_review(),
            BatchAction::Cancel => self.dismiss_batch(),
            BatchAction::Apply => {}
        }
        self.request_redraw();
    }

    pub(in crate::app) fn review_diff(&mut self, index: usize, last: bool) {
        let ticket = self.panels.batch.ticket;
        let Some(review) = self.panels.batch.review.as_mut() else {
            return;
        };
        let Some(row) = review.rows.get(index) else {
            return;
        };
        review.pending = Some(index);
        let from = self.editor.active().map(|d| d.id);
        let before = row.before.clone();
        let custom = review.plan.as_ref().map(|p| p.sides(index));
        let changes = if custom.is_some() {
            Vec::new()
        } else if index < review.edit.open.len() {
            review.edit.open[index].changes.clone()
        } else {
            review.edit.loaded[index - review.edit.open.len()]
                .changes
                .clone()
        };
        let name = row.name.clone();
        self.prepare(
            move || {
                let language = inlay_syntax::detect(&name);
                if let Some((left, right, after)) = custom {
                    return DiffView::new_exact(
                        DiffSide::new(&left, &before.to_string(), None, language),
                        DiffSide::new(&right, &after.to_string(), None, language),
                    );
                }
                let mut after = before.clone();
                for change in changes {
                    change.apply(&mut after);
                }
                DiffView::new(
                    DiffSide::new(t!("batch-before"), &before.to_string(), None, language),
                    DiffSide::new(t!("batch-after"), &after.to_string(), None, language),
                )
            },
            move |app, view| {
                let batch = &mut app.panels.batch;
                let Some(review) = batch.review.as_mut() else {
                    return;
                };
                if batch.ticket != ticket || review.pending != Some(index) {
                    return;
                }
                review.pending = None;
                if app.editor.active().map(|d| d.id) != from
                    || app.editor.root() != review.root.as_deref()
                {
                    return;
                }
                review.selected = index;
                let hunk = review.plan.as_ref().and_then(|p| p.hunk(index));
                let title = if let Some(plan) = &review.plan {
                    plan.title()
                } else if batch.moves.is_empty() {
                    t!("cmd-review-batch")
                } else {
                    t!("writing-move-review")
                };
                let tab = app.show_compare(title, view);
                let id = app.editor.documents[tab].id;
                if let Some(review) = app.panels.batch.review.as_mut() {
                    review.tab = Some(id);
                }
                app.relayout();
                if let Some(panel) = app.batch_panel() {
                    let top = index as f32 * ROW_HEIGHT;
                    let bottom = top + ROW_HEIGHT;
                    app.panels.batch.scroll = panel
                        .scroll
                        .min(top)
                        .max(bottom - panel.list.h)
                        .min(panel.max);
                }
                if let Some(hunk) = hunk.filter(|_| !last) {
                    app.go_to_hunk(hunk);
                } else if last {
                    app.go_to_hunk(
                        app.editor.documents[tab]
                            .diff_view()
                            .unwrap()
                            .hunks
                            .len()
                            .saturating_sub(1),
                    );
                }
                app.request_redraw();
            },
        );
    }

    fn apply_review(&mut self) {
        if !self.can_replace_results() {
            return;
        }
        let Some(review) = self.panels.batch.review.take() else {
            return;
        };
        self.panels.batch.moves.clear();
        self.close_review_tab(&review);
        let Review {
            mut edit,
            rows,
            search,
            root,
            ..
        } = review;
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

/// 文件名导航与勾选分开，点击文件绝不改变应用范围。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BatchAction {
    Select(usize),
    Toggle(usize),
    All,
    Apply,
    Cancel,
}

impl Review {
    pub(in crate::app) fn adjacent(&self, forward: bool) -> Option<usize> {
        let i = self.pending.unwrap_or(self.selected);
        if forward {
            (i + 1 < self.rows.len()).then_some(i + 1)
        } else {
            i.checked_sub(1)
        }
    }

    pub(crate) fn tip(&self, action: BatchAction) -> Option<String> {
        Some(match action {
            BatchAction::Select(i) | BatchAction::Toggle(i) => {
                let name = &self.rows.get(i)?.name;
                if name.chars().count() <= 16 {
                    return None;
                }
                name.clone()
            }
            BatchAction::Cancel => t!("batch-skip").into(),
            BatchAction::All => t!("batch-toggle").into(),
            BatchAction::Apply if self.plan.is_some() => self.apply_label(),
            BatchAction::Apply => t!(
                "batch-apply",
                count = self.rows.iter().filter(|r| r.checked).count()
            ),
        })
    }
}

pub(crate) const ROW_HEIGHT: f32 = 28.0;

pub(crate) struct BatchPanel {
    pub(crate) area: Rect,
    pub(crate) list: Rect,
    pub(crate) diff: Rect,
    pub(crate) scroll: f32,
    pub(crate) max: f32,
}

impl App {
    /// 窄窗时把文件列表放到正文上面，保留完整的比较宽度。
    pub(crate) fn batch_panel(&self) -> Option<BatchPanel> {
        let review = self.batch_review()?;
        let r = self.layout.editor;
        let height = review.rows.len() as f32 * ROW_HEIGHT;
        let (area, diff) = if r.w >= 720.0 {
            let w = (r.w * 0.26).clamp(218., 320.).round();
            (
                Rect::new(r.x, r.y, w, r.h),
                Rect::new(r.x + w, r.y, r.w - w, r.h),
            )
        } else {
            let h = (38. + height.min(3. * ROW_HEIGHT))
                .min((r.h * 0.42).max(66.))
                .min(r.h);
            (
                Rect::new(r.x, r.y, r.w, h),
                Rect::new(r.x, r.y + h, r.w, r.h - h),
            )
        };
        let list = Rect::new(area.x, area.y + 37., area.w, (area.h - 38.).max(0.));
        let max = (height - list.h).max(0.);
        Some(BatchPanel {
            area,
            list,
            diff,
            scroll: self.panels.batch.scroll.min(max),
            max,
        })
    }
}
