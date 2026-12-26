//! 合并差异标签显示一个提交的更改：各文件依次排在一个标签里，比较第一个父提交与该提交，只读。
//!
//! 与「未提交的更改」共用预览标签和全部绘制、折叠、查找：改动的文件在后台读取，各段按批比较，
//! 不随工作区和 Git 状态的变化刷新。

use inlay_git::CommitFile;

use super::*;

/// 一批比较的文件数（16 个，取自调参）。
///
/// 一批的各版本由两个 `git` 读出（见 [`crate::app::git::log::commit_diffs`]），每个文件各启动
/// `git` 时进程的开销远大于读取本身；一批越大启动的进程越少，第一批差异到达得越晚。同时比较
/// [`RUNNING`] 批。
const COMMIT_BATCH: usize = 16;

/// 合并差异标签显示的内容。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Source {
    /// 提交视图列出的未提交的更改。
    #[default]
    Changes,
    /// 一个提交的更改。
    Commit(CommitSource),
}

/// 合并差异标签显示的提交。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommitSource {
    /// 提交所在的仓库：之后换了仓库，该标签仍在此仓库中读取和比较。
    pub(crate) root: PathBuf,
    /// 其他工作树的只读快照，不可使用当前仓库的暂存和编辑命令。
    pub(crate) external: bool,
    /// 提交号。
    pub(crate) oid: String,
    /// 比较的父提交；根提交为 `None`。
    pub(super) parent: Option<String>,
    /// 标签的标题：短提交号和说明的首行。
    title: String,
    /// 是否正在读取改动的文件。
    pub(crate) loading: bool,
    /// 增删的行数：Git 列出改动的文件时给出的各文件之和（同 Git 日志的文件列表），读到文件
    /// 列表即为最终的数字；二进制文件不计。
    pub(crate) lines: (usize, usize),
    /// 正在比较的批数。
    batches: usize,
}

/// 后台交回合并差异标签的结果。
pub(super) enum Arrival {
    /// 比较完的一段。
    Compared(Compared),
    External(Result<Box<Status>, String>),
    /// 读到了提交（提交号）改动的文件，或者失败的原因。
    Files(String, Result<Vec<CommitFile>, String>),
    /// 准备好了要在单独的差异标签中打开的一个文件（标签的标题），或者失败的原因。
    Opened(String, Result<DiffView, String>),
    /// 提交（提交号）的一批比较完了，各段已经由 [`Arrival::Compared`] 交回。
    Batched(String),
}

impl CommitSource {
    pub(super) fn comment_scope(&self) -> String {
        if self.external {
            "external".into()
        } else {
            format!(
                "commit\0{}\0{}",
                self.parent.as_deref().unwrap_or_default(),
                self.oid
            )
        }
    }
}

impl Source {
    /// 显示的是提交时返回该提交。
    pub(crate) fn commit(&self) -> Option<&CommitSource> {
        match self {
            Source::Commit(commit) => Some(commit),
            Source::Changes => None,
        }
    }
}

impl App {
    /// 合并差异标签正在显示的提交；没有打开、或者显示的是未提交的更改时为 `None`。
    pub(crate) fn combined_commit(&self) -> Option<&CommitSource> {
        self.combined_index()?;
        self.combined_tab()?.source.commit()
    }

    /// 在预览标签中依次显示提交 `oid`（说明的首行为 `subject`）相对第一个父提交 `parent` 的
    /// 全部更改；已经在显示该提交时切换过去。
    pub(in crate::app) fn open_commit_changes(
        &mut self,
        oid: &str,
        parent: Option<&str>,
        subject: &str,
    ) {
        let Some(root) = self.git.root.clone() else {
            return;
        };
        self.open_range_changes(root, oid, parent, subject, None);
    }

    pub(super) fn open_range_changes(
        &mut self,
        root: PathBuf,
        oid: &str,
        parent: Option<&str>,
        subject: &str,
        branch: Option<(review::Branch, inlay_config::GitReview)>,
    ) {
        if branch.is_none()
            && self.combined_tab().is_some_and(|t| t.branch.is_none())
            && self.combined_commit().is_some_and(|c| {
                !c.external && c.oid == oid && c.root == root && c.parent.as_deref() == parent
            })
        {
            if let Some(index) = self.combined_index() {
                self.activate_tab(index);
            }
            return;
        }
        self.start_readonly_combined(subject);
        let source = CommitSource {
            root: root.clone(),
            external: false,
            oid: oid.to_owned(),
            parent: parent.map(str::to_owned),
            title: if branch.is_some() {
                subject.to_owned()
            } else {
                format!("{} - {subject}", crate::app::git::log::short(oid))
            },
            loading: true,
            lines: (0, 0),
            batches: 0,
        };
        let saved = branch
            .is_none()
            .then(|| self.saved_comments(&root, &source.comment_scope()).cloned())
            .flatten();
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        tab.review = saved.unwrap_or_default();
        tab.review.root.clone_from(&root);
        if let Some((scope, mut progress)) = branch {
            progress.root.clone_from(&root);
            tab.resume = !progress.anchor.is_empty();
            tab.review = progress;
            tab.branch = Some(scope);
        }
        tab.source = Source::Commit(source);
        let sender = tab.results.0.clone();
        let (oid, parent) = (oid.to_owned(), parent.map(str::to_owned));
        self.spawn_git(UserEvent::GitCombined, move |tool| {
            let cancel = inlay_tools::format::Cancel::default();
            let files = match &tool {
                Ok(git) => git.commit_files(&root, parent.as_deref(), &oid, &cancel),
                Err(e) => Err(unusable(e)),
            };
            let _ = sender.send(Arrival::Files(oid, files));
        });
        self.sync_combined_title();
        self.relayout();
        self.request_redraw();
    }

    /// 处理后台交回的提交改动的文件和要单独打开的文件；比较完的段由 `poll_combined` 处理。
    pub(super) fn commit_arrived(&mut self, arrivals: Vec<Arrival>) {
        for arrival in arrivals {
            match arrival {
                Arrival::External(status) => self.external_files_arrived(status),
                Arrival::Files(oid, files) => self.commit_files_arrived(&oid, files),
                Arrival::Opened(title, view) => self.commit_section_opened(&title, view),
                Arrival::Batched(oid) => self.commit_batch_done(&oid),
                Arrival::Compared(_) => {}
            }
        }
    }

    /// 收到提交 `oid` 改动的文件：每个文件列为一段，由后台比较。期间换了内容时丢弃。
    fn commit_files_arrived(&mut self, oid: &str, files: Result<Vec<CommitFile>, String>) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Source::Commit(source) = &mut tab.source else {
            return;
        };
        if source.oid != oid {
            return;
        }
        source.loading = false;
        tab.counts.take();
        let files = match files {
            Ok(files) => files,
            Err(e) => {
                self.flash(e);
                return;
            }
        };
        source.lines = (files.iter())
            .filter_map(|file| file.lines)
            .fold((0, 0), |(a, r), (x, y)| (a + x, r + y));
        for file in files {
            tab.next_id += 1;
            tab.sections.push(Section {
                object: file.object,
                id: tab.next_id,
                path: file.path,
                from: file.from,
                kind: DiffKind::Whole,
                change: file.change,
                body: Body::Waiting,
                version: None,
                folded: false,
                stale: true,
                running: false,
                revision: None,
                stamp: None,
            });
        }
        tab.generation += 1;
        self.pump_combined();
        self.request_redraw();
    }

    /// 是否已有 [`RUNNING`] 批提交的段在比较：这时不再开始新的一批。
    pub(super) fn commit_batches_full(&self) -> bool {
        let source = self.combined_tab().and_then(|tab| tab.source.commit());
        source.is_some_and(|source| source.batches >= RUNNING)
    }

    /// 在后台比较提交的一批段：第 `first` 段和其后等待比较的段，至多 [`COMMIT_BATCH`] 段，
    /// 各文件在第一个父提交与该提交中的内容。每段比较完即交回，整批完成后开始下一批。
    pub(super) fn compare_commit_batch(&mut self, first: usize) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let count = tab.sections.len();
        let waiting = |s: &Section| s.stale && !s.running;
        let batch: Vec<usize> = (first..count)
            .chain(0..first)
            .filter(|&i| waiting(&tab.sections[i]))
            .take(COMMIT_BATCH)
            .collect();
        let Source::Commit(source) = &mut tab.source else {
            return;
        };
        let branch = tab.branch.is_some();
        source.batches += 1;
        let source = source.clone();
        let mut files = Vec::with_capacity(batch.len());
        for i in batch {
            let section = &mut tab.sections[i];
            section.stale = false;
            section.running = true;
            files.push(CommitFile {
                object: section.object.clone(),
                path: section.path.clone(),
                from: section.from.clone(),
                change: section.change,
                lines: None,
            });
        }
        let sender = tab.results.0.clone();
        self.spawn_git(UserEvent::GitCombined, move |tool| {
            let root = source.root.clone();
            let send = |file: &CommitFile, view: Result<DiffView, String>| {
                let _ = sender.send(Arrival::Compared(Compared {
                    root: root.clone(),
                    path: file.path.clone(),
                    kind: DiffKind::Whole,
                    revision: None,
                    stamp: None,
                    version: view.as_ref().ok().and_then(|v| {
                        if branch {
                            review::branch_version(v, file)
                        } else {
                            review::version(v)
                        }
                    }),
                    view,
                }));
            };
            match &tool {
                Ok(git) => {
                    let revs = (source.parent.as_deref(), source.oid.as_str());
                    let cancel = inlay_tools::format::Cancel::default();
                    crate::app::git::log::commit_diffs(git, &root, revs, &files, &cancel, send);
                }
                Err(e) => files.iter().for_each(|f| send(f, Err(unusable(e)))),
            }
            let _ = sender.send(Arrival::Batched(source.oid));
        });
    }

    /// 提交 `oid` 的一批比较完了：开始下一批。期间换了内容时不处理。
    fn commit_batch_done(&mut self, oid: &str) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Source::Commit(source) = &mut tab.source else {
            return;
        };
        if source.oid == oid {
            source.batches = source.batches.saturating_sub(1);
            self.pump_combined();
        }
    }

    /// 在单独的差异标签中打开提交的第 `i` 段（段头上的按钮）：在后台准备，到达后新开标签。
    pub(super) fn open_commit_section(&mut self, i: usize) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let (Some(source), Some(section)) = (tab.source.commit(), tab.sections.get(i)) else {
            return;
        };
        let root = source.root.clone();
        let name = inlay_editor::display_name(&section.path).into_owned();
        let title = format!("{name} · {}", crate::app::git::log::short(&source.oid));
        let file = CommitFile {
            object: section.object.clone(),
            path: section.path.clone(),
            from: section.from.clone(),
            change: section.change,
            lines: None,
        };
        let (oid, parent) = (source.oid.clone(), source.parent.clone());
        let sender = tab.results.0.clone();
        self.spawn_git(UserEvent::GitCombined, move |tool| {
            let view = match &tool {
                Ok(git) => {
                    crate::app::git::log::commit_diff(git, &root, parent.as_deref(), &oid, &file)
                }
                Err(e) => Err(unusable(e)),
            };
            let _ = sender.send(Arrival::Opened(title, view));
        });
    }

    /// 收到要单独打开的一个文件的差异：新开差异标签。
    fn commit_section_opened(&mut self, title: &str, view: Result<DiffView, String>) {
        match view {
            Ok(view) => {
                self.editor.show_diff_in(None, title, view, None);
                self.relayout();
                self.request_redraw();
            }
            Err(e) => self.flash(e),
        }
    }

    /// 合并差异标签的标题：显示提交时是短提交号和说明的首行。
    pub(super) fn commit_title(&self) -> Option<String> {
        Some(self.combined_tab()?.source.commit()?.title.clone())
    }
}

impl App {
    fn start_readonly_combined(&mut self, subject: &str) {
        let index = match self.combined_index() {
            Some(index) => index,
            None => {
                let preview = (self.git.commit.preview)
                    .and_then(|id| self.editor.documents.iter().position(|d| d.id == id));
                preview.unwrap_or_else(|| self.editor.show_output(subject, ""))
            }
        };
        self.activate_tab(index);
        self.start_combined_in(index);
    }

    pub(in crate::app::git) fn open_external_changes(&mut self, root: PathBuf, title: String) {
        self.make_room_for_editor();
        self.start_readonly_combined(&title);
        let saved = self.saved_comments(&root, "external").cloned();
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        tab.review = saved.unwrap_or_default();
        tab.review.root.clone_from(&root);
        tab.source = Source::Commit(CommitSource {
            root: root.clone(),
            oid: String::new(),
            parent: None,
            title,
            external: true,
            loading: true,
            lines: (0, 0),
            batches: 0,
        });
        let sender = tab.results.0.clone();
        self.spawn_git(UserEvent::GitCombined, move |tool| {
            let status = match tool {
                Ok(git) => git.status(&root, &Cancel::default()).map(Box::new),
                Err(e) => Err(unusable(&e)),
            };
            let _ = sender.send(Arrival::External(status));
        });
        self.focus = Focus::Editor;
        self.sync_combined_title();
        self.relayout();
        self.request_redraw();
    }

    fn external_files_arrived(&mut self, result: Result<Box<Status>, String>) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Source::Commit(source) = &mut tab.source else {
            return;
        };
        if !source.external {
            return;
        }
        source.loading = false;
        let status = match result {
            Ok(s) => s,
            Err(e) => {
                self.flash(e);
                return;
            }
        };
        source.oid = status.oid.clone().unwrap_or_default();
        tab.oid = status.oid;
        tab.counts.take();
        if status.entries.is_empty() {
            self.flash(t!("git-combined-empty"));
            return;
        }
        for entry in status.entries {
            for (group, exists) in [
                (CommitGroup::Conflicts, entry.conflicted()),
                (
                    CommitGroup::Staged,
                    !entry.conflicted() && entry.staged.is_some(),
                ),
                (
                    CommitGroup::Changes,
                    !entry.conflicted() && entry.unstaged.is_some(),
                ),
            ] {
                if !exists {
                    continue;
                }
                let kind = group_kind(&entry, group);
                tab.next_id += 1;
                tab.sections.push(Section {
                    object: String::new(),
                    id: tab.next_id,
                    path: entry.path.clone(),
                    from: kind.renamed_from(&entry),
                    kind,
                    change: group_change(&entry, group),
                    body: Body::Waiting,
                    version: None,
                    folded: false,
                    stale: true,
                    running: false,
                    revision: None,
                    stamp: None,
                });
            }
        }
        tab.generation += 1;
        if status.truncated {
            self.flash(t!("git-status-truncated", count = inlay_git::STATUS_LIMIT));
        }
        self.pump_combined();
        self.request_redraw();
    }
}
