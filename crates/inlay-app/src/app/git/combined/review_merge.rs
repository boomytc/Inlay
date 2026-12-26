//! 只有审阅另一分支时才提供此入口。两次核对引用，合并始终使用审过的提交号。
use super::*;
use crate::app::git::log::short;
use crate::app::input::context_menu::MenuLabel;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReviewedTarget {
    source: String,
    label: String,
    reviewed: String,
    current: String,
    head: String,
}

impl ReviewedTarget {
    pub(super) fn for_comparison(compare: &inlay_git::log::Compare) -> Option<Self> {
        let sides = compare.branches.as_ref()?;
        (sides.reversed && sides.current != "HEAD" && sides.other.starts_with("refs/heads/")).then(
            || Self {
                source: sides.other.clone(),
                label: sides.label.clone(),
                current: sides.current.clone(),
                head: sides.head_oid.clone(),
                reviewed: compare.to.clone(),
            },
        )
    }

    fn inspect(&self, git: &Git, root: &Path) -> Result<(String, bool), String> {
        let cancel = Cancel::default();
        let source = git.resolve_revision(root, &self.source, &cancel)?;
        let source_matches =
            source == self.reviewed || git.is_ancestor(root, &self.reviewed, &source, &cancel);
        // 工作树检查尽量紧邻 merge，目标分支和未提交改动以这次读取为准。
        let status = git.status(root, &cancel)?;
        let target_matches = status.head == Some(inlay_git::Head::Branch(self.current.clone()))
            && status.oid.as_ref() == Some(&self.head);
        if status.operation.is_some() {
            return Err(t!("git-op-busy").to_owned());
        }
        if target_matches && (!status.entries.is_empty() || status.truncated) {
            return Err(t!("git-review-merge-dirty").to_owned());
        }
        let can_merge = target_matches && source_matches;
        Ok((source, can_merge))
    }

    fn apply(&self, git: &Git, root: &Path, expected: &str) -> Result<String, String> {
        // 三方合并可能覆盖被忽略的文件。按目标 HEAD 到已阅提交的完整范围核对，
        // 不能只查增量标签中显示的文件，也不能依赖状态里有数量上限的忽略列表。
        let incoming =
            git.commit_files(root, Some(&self.head), &self.reviewed, &Cancel::default())?;
        for file in incoming {
            if matches!(file.change, Change::Added | Change::Renamed)
                && exists_without_links(root, &file.path) != Some(false)
            {
                let path = file.path.strip_prefix(root).unwrap_or(&file.path);
                return Err(format!(
                    "{} · {}",
                    t!("git-review-merge-dirty"),
                    path.display()
                ));
            }
        }
        let (source, ok) = self.inspect(git, root)?;
        if !ok || source != expected {
            return Err(t!("git-review-merge-stale").to_owned());
        }
        git.operate(
            root,
            &[
                "merge",
                "--no-edit",
                "--no-overwrite-ignore",
                "--end-of-options",
                &self.reviewed,
            ],
        )
    }
}

impl CombinedTab {
    fn reviewed_target(&self) -> Option<&ReviewedTarget> {
        let branch = self.branch.as_ref()?;
        let target = branch.merge.as_ref()?;
        (branch.checkpoint.as_ref() == Some(&target.reviewed)
            && !self.sections.is_empty()
            && branch.compared == self.sections.len()
            && self.review_counts().0 == self.sections.len())
        .then_some(target)
    }

    pub(crate) fn can_merge_reviewed(&self) -> bool {
        self.reviewed_target().is_some()
    }
}

impl App {
    fn reviewing_target(&self, root: &Path, review_id: usize, target: &ReviewedTarget) -> bool {
        self.combined_active()
            && self.git.root.as_deref() == Some(root)
            && self
                .combined_tab()
                .is_some_and(|t| t.review_id == review_id && t.reviewed_target() == Some(target))
    }

    pub(super) fn confirm_reviewed_merge(&mut self) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let Some(target) = tab.reviewed_target().cloned() else {
            return;
        };
        let review_id = tab.review_id;
        let root = tab.review.root.clone();
        let Some(git) = self.git.tool.get() else {
            return;
        };
        let (path, check) = (root.clone(), target.clone());
        self.prepare(
            move || check.inspect(&git, &path),
            move |app, result| {
                if !app.reviewing_target(&root, review_id, &target) {
                    return;
                }
                if app.overlays.context_menu.is_some() || app.overlays.picker.open {
                    return;
                }
                let (source, ok) = match result {
                    Err(error) => {
                        app.notify(NoticeKind::Error, error);
                        return;
                    }
                    Ok(x) => x,
                };
                let changed = source != target.reviewed;
                let mut options = vec![];
                if ok {
                    let title = t!(
                        "git-review-merge-confirm",
                        from = target.label.as_str(),
                        oid = short(&target.reviewed),
                        into = target.current.as_str(),
                        head = short(&target.head)
                    );
                    let detail = if changed {
                        t!("git-review-merge-newer", oid = short(&source))
                    } else {
                        t!("git-review-merge-clean").to_owned()
                    };
                    options.push((
                        MenuLabel {
                            title,
                            subtitle: Some(detail.clone()),
                            tooltip: Some(detail),
                        },
                        None,
                    ));
                }
                if !ok || changed {
                    options.push((
                        MenuLabel::plain(if ok {
                            t!("git-review-merge-refresh")
                        } else {
                            t!("git-review-merge-stale")
                        }),
                        None,
                    ));
                }
                options.push((MenuLabel::plain(t!("common-cancel")), None));
                let cancel = options.len() - 1;
                app.show_choices(options, move |app, i| {
                    if i == cancel || !app.reviewing_target(&root, review_id, &target) {
                        return;
                    }
                    if !ok || i != 0 {
                        app.git_compare_branch(target.source.clone(), target.label.clone(), true);
                        return;
                    }
                    if app.git.commit.busy || app.git.branch.running.is_some() {
                        app.flash(t!("git-op-busy"));
                        return;
                    }
                    if app.editor.documents.iter().any(|d| {
                        d.is_dirty() && d.path.as_ref().is_some_and(|p| p.starts_with(&root))
                    }) {
                        app.flash(t!("git-review-merge-dirty"));
                        return;
                    }
                    let (target, source) = (target.clone(), source.clone());
                    app.git_operate(t!("git-review-merge").to_owned(), move |git, root| {
                        target.apply(git, root, &source)
                    });
                });
            },
        );
    }
}
