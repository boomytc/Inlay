//! 将用户确认的搜索结果应用到文档或磁盘文件。
use super::*;
use std::{collections::HashMap, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Confirmation {
    version: u64,
    replacement: String,
    root: Option<PathBuf>,
    /// 确认时实际包含的文件和已打开文档。收起目录、切换布局不改变范围；文档关闭后不得静默转为写盘。
    targets: Arc<HashMap<PathBuf, Option<inlay_editor::DocumentId>>>,
}

impl Confirmation {
    pub(in crate::app::workspace) fn includes(&self, path: &Path) -> bool {
        self.targets.contains_key(path)
    }
}

impl App {
    /// 弹出确认框，用户确认后执行全部替换。
    ///
    /// 未打开的文件会直接写回磁盘且无法撤销，因此须先确认；确认后经事件循环进入
    /// [`App::replace_all_confirmed`]。搜索未完成、结果被截断或不全、没有结果时不弹出确认框，
    /// 改为在状态栏提示原因。
    pub(in crate::app) fn ask_replace_all(&mut self) {
        self.ask_replacements(None);
    }

    fn ask_replacements(&mut self, scope: Option<ResultRow>) {
        if !self.can_replace_results() {
            return;
        }
        let g = &self.panels.global;
        if g.due.is_some() || g.engine.is_running() {
            self.flash(t!("workspace-replace-all-searching"));
        } else if let Some(reason) = g.engine.scope_warning() {
            self.flash(t!("workspace-replace-limited", reason = reason));
        } else if g.engine.is_truncated() {
            self.flash(t!(
                "workspace-replace-all-too-many",
                max = inlay_editor::MAX_RESULTS
            ));
        } else if g.engine.gave_up() {
            self.flash(t!("editor-replace-all-gave-up"));
        } else if g.engine.remote_failed() {
            self.flash(t!("workspace-replace-all-remote-failed"));
        } else if g.engine.total() == 0 {
            self.flash(t!("workspace-replace-all-nothing"));
        } else {
            self.confirm_replace_all(scope);
        }

        self.request_redraw();
    }

    /// 弹出全部替换的确认框。
    ///
    /// 主文本写明文件数、匹配数和替换文字，说明文本提示操作无法撤销。
    /// 「审阅」为默认按钮（`↩`），「取消」对应 `Esc`。
    fn confirm_replace_all(&mut self, scope: Option<ResultRow>) {
        use crate::app::AlertButton;
        let g = &self.panels.global;
        let confirmation = match scope {
            Some(row) => self.confirmation_for(g.row_files(row)),
            None => self.replacement_confirmation(),
        };
        let files = confirmation.targets.len();
        if files == 0 {
            self.flash(t!("workspace-replace-all-nothing"));
            return;
        }
        let total: usize = g
            .engine
            .results
            .iter()
            .filter(|f| confirmation.includes(&f.path))
            .map(|f| f.matches.len())
            .sum();
        let disk = confirmation
            .targets
            .values()
            .filter(|id| id.is_none())
            .count();
        let replacement = confirmation.replacement.as_str();
        let message = if replacement.is_empty() {
            t!(
                "workspace-replace-all-confirm-delete",
                files = files,
                total = total
            )
        } else {
            t!(
                "workspace-replace-all-confirm",
                files = files,
                total = total,
                replacement = replacement
            )
        };
        let mut detail = match scope {
            Some(ResultRow::File(f)) => format!("{}\n", g.engine.results[f].relative),
            Some(ResultRow::Dir(d)) => g.dir(d).map_or_else(String::new, |dir| {
                let name = self
                    .relative_path(&dir.path)
                    .unwrap_or_else(|| inlay_editor::display_path(&dir.path, None));
                format!("{name}/\n")
            }),
            _ => String::new(),
        };
        if disk == 0 {
            detail.push_str(t!("workspace-replace-open-only"));
        } else {
            detail.push_str(&t!("workspace-replace-all-warning", disk = disk));
        }
        let direct = if replacement.is_empty() {
            t!("batch-direct-delete")
        } else {
            t!("batch-direct")
        };
        let buttons = vec![
            AlertButton::new(t!("batch-review")),
            AlertButton::destructive(direct),
            AlertButton::cancel(t!("common-cancel")),
        ];
        self.show_alert(
            &message,
            &detail,
            buttons,
            None,
            move |index, _| match index {
                0 => Some(UserEvent::ReviewReplacements(confirmation.clone())),
                1 => Some(UserEvent::ReplaceAllConfirmed(confirmation.clone())),
                _ => None,
            },
        );
    }

    pub(in crate::app) fn replacement_confirmation(&self) -> Confirmation {
        self.confirmation_for(0..self.panels.global.engine.results.len())
    }

    fn confirmation_for(&self, indices: impl IntoIterator<Item = usize>) -> Confirmation {
        let g = &self.panels.global;
        let targets = indices
            .into_iter()
            .map(|i| {
                let path = &g.engine.results[i].path;
                (path.clone(), self.result_document(path).map(|d| d.id))
            })
            .collect();
        Confirmation {
            version: g.engine.version(),
            replacement: g.replace.text().to_owned(),
            root: self.editor.root().map(Path::to_owned),
            targets: Arc::new(targets),
        }
    }

    /// 文件监视可能在确认期间刷新匹配位置，即使总数未变也必须重新确认。
    pub(in crate::app) fn replace_all_confirmed(&mut self, confirmation: Confirmation) {
        if !self.confirmation_current(&confirmation) {
            self.flash(t!("workspace-replace-all-changed"));
            return;
        }
        self.replace_all_global(&confirmation);
    }

    pub(in crate::app) fn confirmation_current(&self, confirmation: &Confirmation) -> bool {
        let g = &self.panels.global;
        !(self.global_stale()
            || g.engine.is_running()
            || g.engine.scope_warning().is_some()
            || g.engine.is_truncated()
            || g.engine.remote_failed()
            || g.engine.gave_up()
            || confirmation.version != g.engine.version()
            || confirmation.replacement != g.replace.text()
            || confirmation.root.as_deref() != self.editor.root()
            || confirmation.targets.iter().any(|(path, id)| {
                self.result_document(path).map(|d| d.id) != *id
                    || (id.is_none() && untitled_id(path).is_some())
            }))
    }

    pub(in crate::app) fn can_replace_results(&mut self) -> bool {
        let g = &self.panels.global;
        if self.panels.batch.busy() {
            self.flash(t!("workspace-replace-all-busy"));
        } else if self.editor.all_locked() {
            self.flash(t!("editor-readonly-all"));
        } else if g.replacing.is_some() || !g.row_replacing.is_empty() {
            self.flash(t!("workspace-replace-all-busy"));
        } else {
            return true;
        }
        false
    }

    pub(in crate::app) fn replacement_blocked(&self, path: &Path) -> Option<String> {
        if untitled_id(path).is_some() {
            return None;
        }
        if self.link.shared.opened_elsewhere(path, self.link.key) {
            return Some(
                t!(
                    "workspace-folder-open-elsewhere",
                    name = inlay_editor::display_name(path)
                )
                .to_string(),
            );
        }
        if self.editor.documents.iter().any(|doc| {
            doc.path.as_deref() == Some(path)
                && (doc.is_pending() || doc.in_provisional() || self.saving(doc.id))
        }) {
            return Some(t!("workspace-replace-all-busy").to_owned());
        }
        None
    }

    /// 替换确认范围内的全部匹配，在状态栏提示结果，之后重新搜索。
    ///
    /// 已打开的文件在文档中替换，在界面线程完成；没有打开的文件需要逐个读取、写回磁盘，文件数可达
    /// 数千个，在后台完成，结束后由 [`App::poll_replace_all`] 提示结果。
    fn replace_all_global(&mut self, confirmation: &Confirmation) {
        if !self.can_replace_results() {
            return;
        }
        let Some(query) = self.panels.global.engine.query().cloned() else {
            return;
        };
        // 只替换结果列表中剩余的匹配；用户已从结果中移除的不替换。结果替换完就作废（最后重新
        // 搜索），直接取走，不复制；引擎随即清空，结果行跟着重排，即使之后没能重新搜索也不会
        // 指向已取走的结果。
        let mut expected = 0;
        let files_left = std::mem::take(&mut self.panels.global.engine.results);
        self.panels.global.engine.clear();
        self.panels.global.rebuild_rows();
        let replacement = self.panels.global.replace.text().to_owned();
        self.panels.global.replace.remember();

        let mut tally = ReplaceTally::default();
        let mut closed = Vec::new();
        for file in files_left
            .into_iter()
            .filter(|f| confirmation.includes(&f.path))
        {
            expected += file.matches.len();
            if let Some(reason) = self.replacement_blocked(&file.path) {
                tally.add(&file.path, Err(reason), false);
                continue;
            }
            match self.document_at(&file.path) {
                Some(doc) => {
                    let result = replace_in_document(doc, &query, &replacement, &file.matches)
                        .map_err(str::to_owned);
                    tally.add(&file.path, result, true);
                }
                // 已经关闭的未命名文档没有可以替换的内容。
                None if untitled_id(&file.path).is_some() => {}
                None => closed.push(file),
            }
        }
        if closed.is_empty() {
            self.sync_lsp_documents();
            self.finish_replace_all(tally, expected);
            return;
        }

        let (sender, receiver) = mpsc::channel();
        self.panels.global.replacing = Some((receiver, expected));
        self.spawn_then(UserEvent::Replaced, move || {
            for file in &closed {
                let result = replace_in_file(&file.path, &query, &replacement, &file.matches);
                tally.add(&file.path, result, false);
            }
            let _ = sender.send(tally);
        });
    }

    /// 收取后台完成的替换，提示结果：单个文件的替换（[`App::replace_row`]）和跨文件替换。
    pub(in crate::app) fn poll_replace_all(&mut self) {
        let mut rows = Vec::new();
        self.panels
            .global
            .row_replacing
            .retain(|receiver| match receiver.try_recv() {
                Ok(done) => {
                    rows.push(done);
                    false
                }
                Err(mpsc::TryRecvError::Empty) => true,
                Err(mpsc::TryRecvError::Disconnected) => false,
            });
        for (path, result) in rows {
            self.row_replaced(path, result);
        }

        let Some((receiver, expected)) = &self.panels.global.replacing else {
            return;
        };
        let tally = match receiver.try_recv() {
            Ok(tally) => tally,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.panels.global.replacing = None;
                self.run_global_search();
                self.notify(NoticeKind::Error, t!("workspace-replace-all-changed"));
                return;
            }
        };
        let expected = *expected;
        self.panels.global.replacing = None;
        self.finish_replace_all(tally, expected);
    }

    /// 提示跨文件替换的结果 `tally`，之后重新搜索；`expected` 是替换前结果列表中的总处数。
    fn finish_replace_all(&mut self, tally: ReplaceTally, expected: usize) {
        let ReplaceTally {
            files,
            count,
            opened,
            failed,
        } = tally;
        let mut message = t!("workspace-replace-all-done", files = files, count = count);

        if opened > 0 {
            message.push_str(&t!("workspace-replace-all-unsaved", opened = opened));
        }

        let stale = expected.saturating_sub(count);
        if failed.is_empty() && stale > 0 {
            message.push_str(&t!("workspace-replace-all-stale", stale = stale));
        }

        // 部分文件未能写入时在右上角提示，状态栏的消息容易错过。
        match failed.first() {
            Some(first) => {
                message.push_str(&t!(
                    "workspace-replace-all-failed",
                    count = failed.len(),
                    error = first.as_str()
                ));
                self.notify(NoticeKind::Warning, message);
            }
            None => self.flash(message),
        }
        self.run_global_search();
    }

    /// 替换第 `index` 个结果行：目录行替换其中各个文件剩余的全部匹配，文件行替换该文件中剩余的
    /// 全部匹配，匹配行只替换这一处。
    pub(super) fn replace_row(&mut self, index: usize) {
        if self.global_stale() {
            self.flash(t!("workspace-replace-all-changed"));
            return;
        }
        let Some(&row) = self.panels.global.rows().get(index) else {
            return;
        };
        let (f, m) = match row {
            ResultRow::Dir(_) | ResultRow::File(_) => return self.ask_replacements(Some(row)),
            ResultRow::More(_) => return,
            ResultRow::Match(f, m) => (f, m),
        };
        if !self.can_replace_results() {
            return;
        }
        let engine = &self.panels.global.engine;
        if engine.scope_pending() {
            self.flash(t!("workspace-replace-all-searching"));
            return;
        }
        if let Some(reason) = engine.scope_warning() {
            self.flash(t!("workspace-replace-limited", reason = reason));
            return;
        }
        self.replace_one_match(f, m);
        self.after_results_changed(index);
    }

    /// 只有单处匹配允许直接替换。目录和整份文件共用批量确认、审阅和写入流程。
    fn replace_one_match(&mut self, f: usize, m: usize) {
        let g = &self.panels.global;
        let Some(query) = g.engine.query().cloned() else {
            return;
        };
        let file = &g.engine.results[f];
        let path = file.path.clone();
        let matches = [file.matches[m].clone()];
        let replacement = g.replace.text().to_owned();
        if let Some(reason) = self.replacement_blocked(&path) {
            self.notify(NoticeKind::Error, reason);
            return;
        }
        let Some(doc) = self.document_at(&path) else {
            // 已经关闭的未命名文档：没有可以替换的内容，移出结果。
            if untitled_id(&path).is_some() {
                self.panels.global.engine.remove_file(&path);
                return;
            }
            self.panels.global.engine.remove_match(&path, m);
            let (sender, receiver) = mpsc::channel();
            self.panels.global.row_replacing.push(receiver);
            self.spawn_then(UserEvent::Replaced, move || {
                let result = replace_in_file(&path, &query, &replacement, &matches);
                let _ = sender.send((path, result));
            });
            return;
        };
        let result = replace_in_document(doc, &query, &replacement, &matches).map(|n| n > 0);

        match result {
            Ok(true) => {}
            Ok(false) => self.flash(t!("workspace-replace-stale")),
            Err(e) => self.notify(
                NoticeKind::Error,
                t!("workspace-replace-failed", error = e.to_string()),
            ),
        }

        // 只重新搜索这一个文件，避免结果列表被整个清空再重建。
        let rope = self.result_rope(&path);
        self.panels.global.engine.refresh_file(&path, rope.as_ref());
    }

    /// 后台替换完没有打开的文件 `path`：替换失败或匹配已经过时时提示，之后在后台重新搜索该文件。
    fn row_replaced(&mut self, path: PathBuf, result: Result<usize, String>) {
        match result {
            Ok(0) => self.flash(t!("workspace-replace-stale")),
            Ok(_) => {}
            Err(e) => self.notify(NoticeKind::Error, t!("workspace-replace-failed", error = e)),
        }
        let rope = self.result_rope(&path);
        self.panels.global.engine.refresh_files([(path, rope)]);
        self.request_redraw();
    }
}
