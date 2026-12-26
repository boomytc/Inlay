//! 小型文本的三方合并。两个方向的差异都使用共同基线的行号，连通的重叠改动只问一次。
use super::*;
use inlay_core::diff;
use inlay_editor::DiskVersion;
use std::ops::Range;

#[derive(Clone, Copy)]
enum Pick {
    Mine,
    Disk,
    Both,
}

struct Conflict {
    line: usize,
    mine: String,
    disk: String,
    pick: Option<Pick>,
}

impl Conflict {
    fn label(&self) -> String {
        let action = match self.pick {
            None => t!("disk-choose"),
            Some(Pick::Mine) => t!("disk-mine"),
            Some(Pick::Disk) => t!("disk-other"),
            Some(Pick::Both) => t!("disk-both"),
        };
        format!("L{}  ·  {action}", self.line + 1)
    }
}

struct Edit {
    old: Range<usize>,
    text: String,
    mine: bool,
}

struct Merged {
    // 一段共同文本然后一段待选冲突，末尾总有一段共同文本（可能为空）。
    common: Vec<String>,
    ending: inlay_core::LineEnding,
    conflicts: Vec<Conflict>,
}

impl Merged {
    fn new(base: &str, mine: &str, disk: &str) -> Self {
        let mut edits = Vec::new();
        for (text, mine) in [(mine, true), (disk, false)] {
            let lines = diff::lines(text);
            for h in diff::line_hunks_exact(base, text) {
                edits.push(Edit {
                    old: h.old,
                    text: lines[h.new].concat(),
                    mine,
                });
            }
        }
        // 边界上的插入可以保留。相同位置的两次插入必须共同审阅。
        edits.sort_by_key(|e| (e.old.start, e.old.end));
        let lines = diff::lines(base);
        let mut result = Self {
            common: vec![],
            ending: inlay_core::LineEnding::detect(&Rope::from_str(mine)),
            conflicts: vec![],
        };
        let mut common = String::new();
        let mut next = 0;
        let mut rest = edits.as_slice();
        while let Some(first) = rest.first() {
            let mut span = first.old.clone();
            let mut count = 1;
            for e in &rest[1..] {
                // 一边去掉末行换行，另一边追加文本时，简单拼接会把两行粘在一起。
                let joins_last_line = e.old.start == span.end
                    && span.end == lines.len()
                    && rest[..count]
                        .iter()
                        .any(|part| !part.text.is_empty() && !part.text.ends_with(['\r', '\n']));
                if e.old.start >= span.end && e.old != span && !joins_last_line {
                    break;
                }
                span.end = span.end.max(e.old.end);
                count += 1;
            }
            let (chunk, remaining) = rest.split_at(count);
            rest = remaining;
            common.extend(lines[next..span.start].iter().copied());
            next = span.end;
            if count == 1 {
                common.push_str(&first.text);
                continue;
            }
            let materialize = |mine| {
                let mut cursor = span.start;
                let mut text = String::new();
                for edit in chunk.iter().filter(|e| e.mine == mine) {
                    text.extend(lines[cursor..edit.old.start].iter().copied());
                    text.push_str(&edit.text);
                    cursor = edit.old.end;
                }
                text.extend(lines[cursor..span.end].iter().copied());
                text
            };
            let (mine, disk) = (materialize(true), materialize(false));
            if mine == disk {
                common.push_str(&mine);
            } else {
                result.common.push(std::mem::take(&mut common));
                result.conflicts.push(Conflict {
                    line: span.start,
                    mine,
                    disk,
                    pick: None,
                });
            }
        }
        common.extend(lines[next..].iter().copied());
        result.common.push(common);
        result
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for (i, part) in self.common.iter().enumerate() {
            out.push_str(part);
            if let Some(c) = self.conflicts.get(i) {
                match c.pick.unwrap_or(Pick::Mine) {
                    Pick::Mine => out.push_str(&c.mine),
                    Pick::Disk => out.push_str(&c.disk),
                    Pick::Both => {
                        out.push_str(&c.mine);
                        if !c.mine.is_empty()
                            && !c.disk.is_empty()
                            && !c.mine.ends_with(['\r', '\n'])
                        {
                            out.push_str(self.ending.as_str());
                        }
                        out.push_str(&c.disk);
                    }
                }
            }
        }
        out
    }
}

pub(super) struct Merge {
    id: DocumentId,
    path: PathBuf,
    revision: u64,
    stamp: DiskVersion,
    mine: Rope,
    disk: Rope,
    merged: Merged,
}

impl Merge {
    pub(super) fn resolved(&self) -> bool {
        self.merged.conflicts.iter().all(|c| c.pick.is_some())
    }
    pub(super) fn sides(&self, i: usize) -> (String, String, Rope) {
        if i == 0 {
            (
                t!("disk-mine").into(),
                t!("disk-result").into(),
                Rope::from_str(&self.merged.text()),
            )
        } else {
            let conflict = &self.merged.conflicts[i - 1];
            (
                t!("disk-mine").into(),
                t!("disk-other").into(),
                Rope::from_str(&conflict.disk),
            )
        }
    }
    fn current(&self, app: &App) -> bool {
        !app.editor.all_locked()
            && !app.saving(self.id)
            && app.editor.document(self.id).is_some_and(|d| {
                d.revision == self.revision
                    && d.path.as_ref() == Some(&self.path)
                    && d.disk_stamp() == self.stamp
                    && d.conflict_base().is_some()
            })
    }
}

impl App {
    pub(in crate::app) fn merge_disk_changes(&mut self, id: DocumentId) {
        let Some(doc) = self.editor.document(id) else {
            return;
        };
        let Some(base) = doc.conflict_base().cloned() else {
            self.flash(t!("disk-no-base"));
            return;
        };
        let batch = self.panels.batch.ticket;
        let ticket = self.disk.rereads.reencodes.issue(id);
        self.prepare(doc.prepare_disk_comparison(), move |app, read| {
            if !app.disk.rereads.reencodes.redeem(&id, ticket) || app.panels.batch.ticket != batch {
                return;
            }
            let Some(d) = app.editor.active_mut().filter(|d| d.id == id) else {
                return;
            };
            let (disk, mine) = match read.and_then(|r| d.finish_merge_comparison(r)) {
                Ok(Some(pair)) => pair,
                Ok(None) => {
                    let name = d.name().into_owned();
                    app.flash(t!("git-disk-conflict-identical", name = name));
                    return;
                }
                Err(_) => {
                    app.flash(t!("disk-no-base"));
                    return;
                }
            };
            let path = d.path.clone().unwrap();
            let revision = d.revision;
            let stamp = d.disk_stamp();
            let pending = app.disk.rereads.reencodes.issue(id);
            app.prepare(
                move || {
                    let mine_rope = Rope::from_str(&mine);
                    let disk_rope = Rope::from_str(&disk);
                    if [&base, &mine_rope, &disk_rope]
                        .iter()
                        .any(|r| r.len_lines() > MAX_PREVIEW_LINES)
                    {
                        return None;
                    }
                    let merged = Merged::new(&base.to_string(), &mine, &disk);
                    let mine = mine_rope;
                    let mut rows = vec![Row::preview(t!("disk-result").into(), mine.clone())];
                    rows.extend(
                        merged
                            .conflicts
                            .iter()
                            .map(|c| Row::preview(c.label(), Rope::from_str(&c.mine))),
                    );
                    Some((
                        Merge {
                            id,
                            path,
                            revision,
                            stamp,
                            mine,
                            disk: disk_rope,
                            merged,
                        },
                        rows,
                    ))
                },
                move |app, plan| {
                    if !app.disk.rereads.reencodes.redeem(&id, pending)
                        || app.panels.batch.ticket != batch
                    {
                        return;
                    }
                    let Some((merge, rows)) = plan else {
                        app.flash(t!("batch-preview-limit"));
                        return;
                    };
                    if !merge.current(app) || app.editor.active().is_none_or(|d| d.id != id) {
                        app.flash(t!("batch-changed"));
                        return;
                    }
                    app.preview_plan(Plan::Merge(Box::new(merge)), rows);
                },
            );
        });
    }

    pub(super) fn pick_merge_side(&mut self, i: usize) {
        let ticket = self.panels.batch.ticket;
        self.choose_titles(
            vec![
                t!("disk-mine").into(),
                t!("disk-other").into(),
                t!("disk-both").into(),
                t!("common-cancel").into(),
            ],
            move |app, answer| {
                if ticket != app.panels.batch.ticket || answer > 2 {
                    return;
                }
                let Some(r) = app.panels.batch.review.as_mut() else {
                    return;
                };
                let Some(Plan::Merge(m)) = &mut r.plan else {
                    return;
                };
                let c = &mut m.merged.conflicts[i - 1];
                c.pick = Some([Pick::Mine, Pick::Disk, Pick::Both][answer]);
                r.rows[i].name = c.label();
                let next = m
                    .merged
                    .conflicts
                    .iter()
                    .position(|c| c.pick.is_none())
                    .map_or(0, |p| p + 1);
                app.review_diff(next, false);
            },
        );
    }

    pub(super) fn apply_disk_merge(&mut self) {
        let Some(review) = self.panels.batch.review.take() else {
            return;
        };
        self.close_review_tab(&review);
        let Some(Plan::Merge(m)) = review.plan else {
            return;
        };
        if !m.current(self) || !m.resolved() {
            self.flash(t!("batch-changed"));
            return;
        }
        let verify = self
            .editor
            .document(m.id)
            .unwrap()
            .prepare_keep_mine(m.stamp);
        self.panels.batch.applying = true;
        let id = m.id;
        let ticket = self.panels.batch.ticket;
        self.prepare(
            move || {
                let changes = diff::line_changes(&m.mine.to_string(), &m.merged.text());
                (m.disk, changes, verify())
            },
            move |app, (disk, changes, verified)| {
                app.panels.batch.applying = false;
                if ticket != app.panels.batch.ticket
                    || app.editor.all_locked()
                    || app.saving(id)
                    || !app
                        .editor
                        .document_mut(id)
                        .is_some_and(|d| d.finish_conflict_merge(verified, disk, changes))
                {
                    app.flash(t!("batch-changed"));
                    return;
                }
                app.lsp_documents_changed();
                app.relayout();
                app.request_redraw();
                app.flash(t!("disk-merged"));
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_way_merge_groups_transitive_overlap_and_combines_neighbouring_edits() {
        let auto = Merged::new("a\nb\nc\n", "a\nB\nc\n", "a\nb\nC\n");
        assert!(auto.conflicts.is_empty());
        assert_eq!(auto.text(), "a\nB\nC\n");
        let mut m = Merged::new("a\nb\nc\nd\n", "A\nb\nC\nd\n", "ABCD\n");
        assert_eq!(m.conflicts.len(), 1);
        assert_eq!(m.text(), "A\nb\nC\nd\n");
        m.conflicts[0].pick = Some(Pick::Both);
        assert_eq!(m.text(), "A\nb\nC\nd\nABCD\n");
        m.conflicts[0].pick = Some(Pick::Disk);
        assert_eq!(m.text(), "ABCD\n");
        let eof = Merged::new("a\n", "a", "a\nb\n");
        assert_eq!(eof.conflicts.len(), 1);
        assert_eq!(eof.text(), "a");
        let same = Merged::new("", "same", "same");
        assert!(same.conflicts.is_empty());
        assert_eq!(same.text(), "same");
        let mut crlf = Merged::new("a\r\nb", "a\r\nx", "a\r\ny");
        crlf.conflicts[0].pick = Some(Pick::Both);
        assert_eq!(crlf.text(), "a\r\nx\r\ny");
        let mut distinct = Merged::new("", "A", "B");
        distinct.conflicts[0].pick = Some(Pick::Both);
        assert_eq!(distinct.text(), "A\nB");
    }
}
