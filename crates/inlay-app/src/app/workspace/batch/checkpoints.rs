//! 手动工作区检查点。只在用户打开命令或确认恢复时扫描本地文件。
mod restore;
mod store;

use super::*;
use crate::app::PromptKind;
use crate::field::TextField;
use inlay_core::diff;
use inlay_editor::DiskVersion;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use store::{Point, Snapshot, Store};

struct File {
    from: Option<PathBuf>,
    to: Option<PathBuf>,
    before: String,
    after: String,
    mode: u32,
    version: Option<DiskVersion>,
    changes: Vec<inlay_core::Change>,
    start: usize,
    end: usize,
    rendered: Rope,
}

// 磁盘上的 BOM 属于编码，CRLF 和 CR 则是 Rope 正文和修改坐标的一部分。
fn editor_text(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

type Overlays = BTreeMap<PathBuf, Option<(Rope, bool)>>;

pub(super) struct Comparison {
    store: Store,
    left: String,
    right: String,
    restore: bool,
    files: Vec<File>,
    indices: Vec<usize>,
}

impl Comparison {
    pub(super) fn restoring(&self) -> bool {
        self.restore
    }
    pub(super) fn sides(&self, index: usize) -> (String, String, Rope) {
        (
            self.left.clone(),
            self.right.clone(),
            self.files[self.indices[index]].rendered.clone(),
        )
    }
    pub(super) fn hunk(&self, index: usize) -> Option<usize> {
        index.checked_sub(self.files[self.indices[index]].start + 1)
    }
    pub(super) fn count(&self, rows: &[Row]) -> usize {
        self.files.iter().filter(|f| rows[f.start].checked).count()
    }
    pub(super) fn toggle(&self, i: usize, rows: &mut [Row]) {
        let Some(index) = self.indices.get(i) else {
            return;
        };
        let f = &self.files[*index];
        if f.start == i {
            let checked = !rows[i].checked;
            for row in &mut rows[f.start..f.end] {
                row.checked = checked;
            }
        } else {
            rows[i].checked = !rows[i].checked;
            rows[f.start].checked = rows[f.start + 1..f.end].iter().any(|row| row.checked);
        }
    }

    fn new(
        store: Store,
        left: String,
        right: String,
        source: Snapshot,
        target: Snapshot,
        restore: bool,
    ) -> store::Result<(Self, Vec<Row>)> {
        let mut result = Self {
            store,
            left,
            right,
            restore,
            files: vec![],
            indices: vec![],
        };
        let mut rows = vec![];
        let blocked = |path: &Path| {
            path.ancestors()
                .any(|p| source.skipped.contains(p) || target.skipped.contains(p))
        };
        let mut diffs = Vec::new();
        let mut old = source.files;
        let mut new = target.files;
        old.retain(|p, _| !blocked(p));
        new.retain(|p, _| !blocked(p));
        for p in old
            .keys()
            .filter(|p| new.contains_key(*p))
            .cloned()
            .collect::<Vec<_>>()
        {
            let a = old.remove(&p).unwrap();
            let b = new.remove(&p).unwrap();
            if editor_text(&a) != editor_text(&b) {
                diffs.push((Some(p.clone()), Some(p), a, b));
            }
        }
        // 仅一对一的精确内容匹配视为移动。重复文本保留独立增删，避免把副本当重命名。
        let mut paired = Vec::new();
        {
            let unique = |texts: &store::Texts| {
                use sha2::{Digest, Sha256};
                let mut map = BTreeMap::new();
                for (path, text) in texts {
                    map.entry(Sha256::digest(text.as_bytes()))
                        .and_modify(|v| *v = None)
                        .or_insert_with(|| Some(path.clone()));
                }
                map
            };
            let old_names = unique(&old);
            for (hash, b) in unique(&new) {
                if let (Some(Some(a)), Some(b)) = (old_names.get(&hash), b)
                    && old[a] == new[&b]
                {
                    paired.push((a.clone(), b));
                }
            }
        }
        for (a, b) in paired {
            let left = old.remove(&a).unwrap();
            let right = new.remove(&b).unwrap();
            diffs.push((Some(a), Some(b), left, right));
        }
        diffs.extend(
            old.into_iter()
                .map(|(p, t)| (Some(p), None, t, String::new())),
        );
        diffs.extend(
            new.into_iter()
                .map(|(p, t)| (None, Some(p), String::new(), t)),
        );
        let relative = |path: &Path| {
            let (_, root) = result.store.root(path).unwrap();
            let from = if result.store.roots.len() == 1 {
                root
            } else if result
                .store
                .roots
                .iter()
                .any(|p| p != root && p.file_name() == root.file_name())
            {
                return path.display().to_string();
            } else {
                root.parent().unwrap_or(root)
            };
            path.strip_prefix(from)
                .unwrap_or(path)
                .display()
                .to_string()
        };
        for (from, to, before, after) in diffs {
            let label = match (&from, &to) {
                (Some(a), Some(b)) if a == b => format!("M  {}", relative(a)),
                (Some(a), Some(b)) => format!("R  {} → {}", relative(a), relative(b)),
                (Some(a), None) => format!("−  {}", relative(a)),
                (None, Some(b)) => format!("+  {}", relative(b)),
                _ => unreachable!(),
            };
            let (first, last) = (editor_text(&before), editor_text(&after));
            let left = Rope::from_str(first);
            let rendered = Rope::from_str(last);
            if left.len_lines().max(rendered.len_lines()) > MAX_PREVIEW_LINES {
                return Err(t!("batch-preview-limit"));
            }
            let changes = if restore && from == to {
                diff::line_changes(first, last)
            } else {
                vec![]
            };
            let start = rows.len();
            rows.push(Row::preview(label, left.clone()));
            if restore && changes.len() > 1 {
                // 直接使用将要恢复的改动生成列表，避免二次差分或与应用时的分段不一致。
                for change in changes.iter().rev() {
                    let name = format!(
                        "   ↳ L{}   −{}  +{}",
                        left.char_to_line(change.start) + 1,
                        diff::lines(&change.removed).len(),
                        diff::lines(&change.inserted).len()
                    );
                    rows.push(Row::preview(name, left.clone()));
                }
            }
            let end = rows.len();
            if end > MAX_PREVIEW_LINES {
                return Err(t!("batch-preview-limit"));
            }
            result.indices.resize(end, result.files.len());
            result.files.push(File {
                version: from.as_ref().and_then(|p| source.versions.get(p).copied()),
                mode: to
                    .as_ref()
                    .and_then(|p| target.modes.get(p).copied())
                    .unwrap_or(0o600),
                from,
                to,
                before,
                after,
                changes,
                start,
                end,
                rendered,
            });
        }
        Ok((result, rows))
    }
}

impl App {
    fn checkpoint_store(&self) -> Option<Store> {
        let folders = self
            .editor
            .workspace
            .as_ref()?
            .folders()
            .filter(|p| !inlay_backend::is_remote(p))
            .map(Path::to_owned)
            .collect();
        Store::new(
            self.backup.root.as_deref()?,
            folders,
            self.editor.folder_links(),
        )
    }

    fn unsaved_texts(&self) -> Overlays {
        use inlay_editor::Encoding;
        self.editor
            .documents
            .iter()
            .filter(|d| d.is_dirty() && d.holds_file_text())
            .filter_map(|d| {
                let text = match d.encoding {
                    Encoding::Utf8 | Encoding::Utf8Bom if !d.in_provisional() => d
                        .text()
                        .rope()
                        .map(|r| (r.clone(), d.encoding == Encoding::Utf8Bom)),
                    _ => None,
                };
                Some((d.path.clone()?, text))
            })
            .collect()
    }

    pub(in crate::app) fn workspace_checkpoints(&mut self) {
        let Some(store) = self.checkpoint_store() else {
            self.flash(t!("checkpoint-unavailable"));
            return;
        };
        let current = store.clone();
        self.prepare(
            move || current.list(),
            move |app, points| {
                if app.checkpoint_store().as_ref() != Some(&store) {
                    return;
                }
                let points = match points {
                    Ok(v) => v,
                    Err(e) => {
                        app.flash(e);
                        return;
                    }
                };
                let mut titles = vec![t!("checkpoint-create").into()];
                titles.extend(points.iter().map(Point::label));
                app.choose_titles(titles, move |app, i| {
                    if app.checkpoint_store().as_ref() != Some(&store) {
                        return;
                    }
                    if i == 0 {
                        app.open_prompt(
                            PromptKind::Checkpoint(store.roots.clone()),
                            TextField::default(),
                        );
                    } else {
                        let target = points[i - 1].clone();
                        let others = points
                            .iter()
                            .filter(|p| p.path != target.path)
                            .cloned()
                            .collect::<Vec<_>>();
                        let mut opts = vec![t!("checkpoint-compare-current").into()];
                        if !others.is_empty() {
                            opts.push(t!("checkpoint-pair").into());
                        }
                        let store = store.clone();
                        app.choose_titles(opts, move |app, i| {
                            if i == 0 {
                                app.compare_checkpoints(store.clone(), None, target.clone());
                            } else {
                                let (store, target, others) =
                                    (store.clone(), target.clone(), others.clone());
                                app.choose_titles(
                                    others.iter().map(Point::label).collect(),
                                    move |app, i| {
                                        app.compare_checkpoints(
                                            store.clone(),
                                            Some(target.clone()),
                                            others[i].clone(),
                                        );
                                    },
                                );
                            }
                        });
                    }
                });
            },
        );
    }

    pub(in crate::app) fn name_checkpoint(&mut self, roots: Vec<PathBuf>, name: String) {
        let Some(store) = self.checkpoint_store().filter(|s| s.roots == roots) else {
            self.flash(t!("batch-changed"));
            return;
        };
        let name = name.trim().chars().take(100).collect::<String>();
        if name.is_empty() {
            self.flash(t!("checkpoint-placeholder"));
            return;
        }
        let overlays = self.unsaved_texts();
        self.prepare(
            move || {
                let snapshot = store.capture(overlays)?;
                store.write(&name, &snapshot)?;
                Ok::<_, &'static str>((snapshot.files.len(), snapshot.skipped.len()))
            },
            move |app, outcome| match outcome {
                Ok((count, skipped)) => app.notify(
                    NoticeKind::Info,
                    t!("checkpoint-created", count = count, skipped = skipped),
                ),
                Err(e) => app.flash(e),
            },
        );
    }

    fn compare_checkpoints(&mut self, store: Store, left: Option<Point>, right: Point) {
        let overlays = self.unsaved_texts();
        if self.panels.batch.applying || self.checkpoint_store().as_ref() != Some(&store) {
            return;
        }
        self.panels.batch.ticket += 1;
        let ticket = self.panels.batch.ticket;
        let from = self.editor.active().map(|d| d.id);
        self.prepare(
            move || {
                let (label, source) = if let Some(p) = &left {
                    (p.name.clone(), store.read(p)?)
                } else {
                    (t!("checkpoint-current").into(), store.capture(overlays)?)
                };
                let target = store.read(&right)?;
                Comparison::new(store, label, right.name, source, target, left.is_none())
            },
            move |app, outcome| {
                if app.panels.batch.ticket != ticket || from != app.editor.active().map(|d| d.id) {
                    return;
                }
                match outcome {
                    Ok((comparison, rows))
                        if app.checkpoint_store().as_ref() == Some(&comparison.store) =>
                    {
                        app.preview_plan(Plan::Snapshot(Box::new(comparison)), rows)
                    }
                    Ok(_) => app.flash(t!("batch-changed")),
                    Err(e) => app.flash(e),
                }
            },
        );
    }
}
