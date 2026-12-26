//! 工作树间按共同基线对齐已提交的变更。原文只从 Git 对象读取，后续查看固定在同一版本。
use super::*;
use crate::app::git::worktree::worktree_name;
use crate::app::input::context_menu::MenuLabel;
use inlay_git::{VersionContent, Worktree};
use std::collections::BTreeMap;
use std::ops::Range;

const MAX_PATHS: usize = 2_000;
const MAX_TREES: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Level {
    SameLines,
    Unknown,
    Separate,
    Single,
}
impl Level {
    fn label(self) -> &'static str {
        match self {
            Self::SameLines => t!("git-overlap-line"),
            Self::Unknown => t!("git-overlap-unknown"),
            Self::Separate => t!("git-overlap-file"),
            Self::Single => t!("git-overlap-solo"),
        }
    }
}

struct Tip {
    name: String,
    oid: String,
}

struct Row {
    path: PathBuf,
    files: Vec<(usize, CommitFile)>,
    level: Level,
}

struct Report {
    root: PathBuf,
    base: String,
    tips: Vec<Tip>,
    rows: Vec<Row>,
}

fn intersects(a: &Range<usize>, b: &Range<usize>) -> bool {
    // 同一行缝的两次插入也要提示；恰好在改动段之前或之后的插入不覆盖原段。
    if a.is_empty() && b.is_empty() {
        a.start == b.start
    } else if a.is_empty() {
        b.start < a.start && a.start < b.end
    } else if b.is_empty() {
        a.start < b.start && b.start < a.end
    } else {
        a.start < b.end && b.start < a.end
    }
}

fn lines_overlap(left: &[Range<usize>], right: &[Range<usize>]) -> bool {
    let (mut i, mut j) = (0, 0);
    while let (Some(a), Some(b)) = (left.get(i), right.get(j)) {
        if intersects(a, b) {
            return true;
        }
        if a.end <= b.start {
            i += 1;
        } else {
            j += 1;
        }
    }
    false
}

fn text(content: &VersionContent) -> Option<&str> {
    match content {
        VersionContent::Bytes(bytes) if !bytes.contains(&0) => std::str::from_utf8(bytes).ok(),
        VersionContent::Absent => Some(""),
        _ => None,
    }
}

fn classify(contents: &[VersionContent]) -> Level {
    let Some(base) = text(&contents[0]) else {
        return Level::Unknown;
    };
    let mut hunks = Vec::<Vec<Range<usize>>>::new();
    let mut level = Level::Separate;
    for v in &contents[1..] {
        let Some(changes) =
            text(v).and_then(|next| inlay_core::diff::try_line_hunks_exact(base, next))
        else {
            level = Level::Unknown;
            continue;
        };
        let lines = changes.into_iter().map(|h| h.old).collect::<Vec<_>>();
        if lines.is_empty() {
            level = Level::Unknown;
            continue;
        }
        if hunks.iter().any(|other| lines_overlap(other, &lines)) {
            return Level::SameLines;
        }
        hunks.push(lines);
    }
    level
}

fn analyze(git: &Git, root: PathBuf, selected: &[Worktree]) -> Result<Report, String> {
    let cancel = Cancel::default();
    let trees = git.worktrees(&root, &cancel)?;
    let mut tips = Vec::new();
    for chosen in selected {
        let Some(tree) = trees.iter().find(|w| {
            w.path == chosen.path && w.head == chosen.head && w.oid == chosen.oid && !w.prunable
        }) else {
            return Err(t!("git-overlap-stale").into());
        };
        let Some(oid) = tree.oid.clone() else {
            return Err(t!("git-overlap-stale").into());
        };
        tips.push(Tip {
            name: tree
                .branch()
                .map_or_else(|| worktree_name(tree), str::to_owned),
            oid,
        });
    }
    if !(2..=MAX_TREES).contains(&tips.len()) {
        return Err(t!("git-overlap-help").into());
    }
    let oids: Vec<_> = tips.iter().map(|tip| tip.oid.as_str()).collect();
    let base = git.common_base(&root, &oids, &cancel)?;
    let mut paths = BTreeMap::<PathBuf, Vec<(usize, CommitFile)>>::new();
    for (i, tip) in tips.iter().enumerate() {
        for file in git.commit_files(&root, Some(&base), &tip.oid, &cancel)? {
            if let Some(from) = file.from.clone() {
                paths.entry(from).or_default().push((i, file.clone()));
            }
            paths.entry(file.path.clone()).or_default().push((i, file));
            if paths.len() > MAX_PATHS {
                return Err(t!("git-overlap-limit").to_owned());
            }
        }
    }
    let mut rows = Vec::new();
    for (path, files) in paths {
        let shared = files.iter().any(|f| f.0 != files[0].0);
        if !shared && files.iter().all(|f| f.1.path != path) {
            continue;
        }
        let level = if shared {
            Level::Unknown
        } else {
            Level::Single
        };
        rows.push(Row { path, files, level });
    }
    // 同一文件才需要读内容。分批限量读取，二进制、改名、超限或无法定位的条目仍可手动查看。
    let mut budget = 64usize << 20;
    let mut common = rows.iter_mut().filter(|r| {
        r.level == Level::Unknown
            && r.files
                .iter()
                .all(|(_, f)| f.from.is_none() && f.lines.is_some())
    });
    while budget > 0 {
        let batch: Vec<_> = common.by_ref().take(8).collect();
        if batch.is_empty() {
            break;
        }
        let mut wanted = Vec::new();
        for r in &batch {
            wanted.push((base.as_str(), r.path.as_path()));
            for (i, _) in &r.files {
                wanted.push((tips[*i].oid.as_str(), r.path.as_path()));
            }
        }
        let contents = git.contents_at(&root, &wanted, 512 << 10, &cancel)?;
        let mut rest = contents.as_slice();
        for row in batch {
            let (group, tail) = rest.split_at(1 + row.files.len());
            rest = tail;
            for content in group {
                if let VersionContent::Bytes(bytes) = content {
                    budget = budget.saturating_sub(bytes.len());
                }
            }
            if budget > 0 {
                row.level = classify(group);
            }
        }
    }
    rows.sort_by_key(|r| r.level);
    Ok(Report {
        root,
        base,
        tips,
        rows,
    })
}

impl App {
    pub(in crate::app::git) fn choose_overlap_trees(&mut self, other: PathBuf) {
        let Some(root) = self.git.root.clone() else {
            return;
        };
        let trees: Vec<_> = self
            .git
            .worktrees
            .iter()
            .filter(|w| w.oid.is_some() && !w.prunable)
            .cloned()
            .collect();
        let selected = trees
            .iter()
            .map(|w| w.path == root || w.path == other)
            .collect();
        self.overlap_picker(root, trees, selected);
    }

    fn overlap_picker(&mut self, root: PathBuf, trees: Vec<Worktree>, selected: Vec<bool>) {
        let count = selected.iter().filter(|x| **x).count();
        let mut choices = vec![(
            MenuLabel {
                title: t!("git-overlap-start", count = count),
                subtitle: Some(t!("git-overlap-help").into()),
                tooltip: None,
            },
            None,
        )];
        choices.extend(trees.iter().zip(&selected).map(|(tree, &yes)| {
            let title = tree
                .branch()
                .map_or_else(|| worktree_name(tree), str::to_owned);
            (
                MenuLabel {
                    title,
                    subtitle: Some(tree.path.display().to_string()),
                    tooltip: None,
                },
                Some(yes),
            )
        }));
        self.show_choices(choices, move |app, i| {
            if app.git.root.as_ref() != Some(&root) {
                return;
            }
            if i > 0 {
                let mut selection = selected.clone();
                selection[i - 1] = !selection[i - 1];
                app.overlap_picker(root.clone(), trees.clone(), selection);
                return;
            }
            if !(2..=MAX_TREES).contains(&count) {
                app.flash(t!("git-overlap-help"));
                app.overlap_picker(root.clone(), trees.clone(), selected.clone());
                return;
            }
            let Some(git) = app.git.tool.get() else {
                return;
            };
            let chosen: Vec<_> = trees
                .iter()
                .zip(&selected)
                .filter(|(_, yes)| **yes)
                .map(|(t, _)| t.clone())
                .collect();
            let (repo, expected) = (root.clone(), root.clone());
            let doc = app.editor.active().map(|d| d.id);
            app.flash(t!("git-overlap-working"));
            app.prepare(
                move || analyze(&git, repo, &chosen),
                move |app, result| {
                    if app.git.root.as_ref() != Some(&expected)
                        || app.editor.active().map(|d| d.id) != doc
                        || app.overlays.context_menu.is_some()
                        || app.overlays.picker.open
                    {
                        return;
                    }
                    match result {
                        Err(error) => app.notify(crate::app::NoticeKind::Error, error),
                        Ok(report) if report.rows.is_empty() => app.flash(t!("git-overlap-empty")),
                        Ok(report) => app.show_overlap(Rc::new(report)),
                    }
                },
            );
        });
    }

    fn show_overlap(&mut self, report: Rc<Report>) {
        let mut choices = vec![(
            MenuLabel {
                title: t!("git-overlap-base", oid = short(&report.base)),
                subtitle: Some(t!("git-overlap-help").into()),
                tooltip: None,
            },
            None,
        )];
        for row in &report.rows {
            let label = row.path.strip_prefix(&report.root).unwrap_or(&row.path);
            let title = format!("[{}] {}", row.level.label(), label.display());
            let subtitle = row
                .files
                .iter()
                .map(|(i, file)| format!("{} {}", report.tips[*i].name, file.change.letter()))
                .collect::<Vec<_>>()
                .join(" · ");
            choices.push((
                MenuLabel {
                    title,
                    subtitle: Some(subtitle),
                    tooltip: None,
                },
                None,
            ));
        }
        self.show_choices(choices, move |app, i| {
            if app.git.root.as_ref() != Some(&report.root) || i == 0 {
                return;
            }
            app.overlap_file(report.clone(), i - 1);
        });
    }

    fn overlap_file(&mut self, report: Rc<Report>, index: usize) {
        let row = &report.rows[index];
        let mut choices = vec![t!("git-overlap-back").to_owned()];
        for (tip, file) in &row.files {
            let tip = &report.tips[*tip];
            let path = file.path.strip_prefix(&report.root).unwrap_or(&file.path);
            choices.push(format!(
                "{} · {}…{} · {}",
                t!("git-overlap-open", name = tip.name.as_str()),
                short(&report.base),
                short(&tip.oid),
                path.display()
            ));
        }
        self.choose_titles(choices, move |app, i| {
            if app.git.root.as_ref() != Some(&report.root) {
                return;
            }
            if i == 0 {
                return app.show_overlap(report.clone());
            }
            let (at, file) = &report.rows[index].files[i - 1];
            let tip = &report.tips[*at];
            app.git_show_log();
            if app.active_log_root() != Some(&report.root) {
                return;
            }
            app.diff.land = None;
            app.load_log_diff(
                Arc::new(LogDiffSource {
                    root: report.root.clone(),
                    old: Some(report.base.clone()),
                    new: tip.oid.clone(),
                    merge: false,
                    version: format!("{}…{}", short(&report.base), short(&tip.oid)),
                    subject: tip.name.clone(),
                    detail: String::new(),
                    files: vec![file.clone()],
                }),
                0,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_distinguishes_adjacent_insertions_and_changes() {
        let bytes = |s: &str| VersionContent::Bytes(s.as_bytes().to_vec());
        let base = "a\nb\nc\n";
        let level = |a, b| classify(&[bytes(base), bytes(a), bytes(b)]);
        let insert = "a\nnew\nb\nc\n";
        assert_eq!(level(insert, "a\nB\nc\n"), Level::Separate);
        assert_eq!(level("a\nB\nc\n", insert), Level::Separate);
        assert_eq!(level(insert, "A\nb\nc\n"), Level::Separate);
        assert_eq!(level(insert, "a\nother\nb\nc\n"), Level::SameLines);
        assert_eq!(level(insert, "A\nB\nc\n"), Level::SameLines);
        assert_eq!(level("a\r\nb\nc\n", "A\nb\nc\n"), Level::SameLines);
        assert_eq!(level("a\r\nb\nc\n", "a\nB\nc\n"), Level::Separate);
    }

    #[test]
    fn overlap_does_not_infer_shared_lines_from_a_coarse_replacement() {
        let file = |edge: &str, center: &str| {
            let side = edge.repeat(600);
            VersionContent::Bytes(format!("{side}{center}{side}").into_bytes())
        };
        assert_eq!(
            classify(&[file("a\n", "b\n"), file("x\n", "b\n"), file("a\n", "y\n")]),
            Level::Unknown
        );
    }
}
