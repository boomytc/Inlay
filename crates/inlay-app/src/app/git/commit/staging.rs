//! 暂存与取消暂存：勾选框读写暂存区。
//!
//! 界面先按操作的结果更新，命令在后台按顺序逐个执行；全部写完后重新读取状态。

use inlay_core::diff::{LineHunk, StageLine, drop_hunk, line_hunks, stage, take_hunk, unstage};
use inlay_git::Change;
use inlay_tools::format::Cancel;

use super::*;
use crate::app::NoticeKind;
use crate::app::git::DiffKind;
use crate::app::input::context_menu::MenuEntry;

/// 确认期间路径不一定变化，另存磁盘版本；符号链接按链接自身核对。
#[derive(Debug, Clone)]
pub(crate) struct StageConfirmation {
    root: PathBuf,
    status: Status,
    message: String,
    versions: Vec<Option<inlay_editor::DiskVersion>>,
}

impl StageConfirmation {
    fn versions(status: &Status) -> Result<Vec<Option<inlay_editor::DiskVersion>>, String> {
        status
            .entries
            .iter()
            .map(|e| match inlay_backend::fs::symlink_metadata(&e.path) {
                Ok(meta) => Ok(Some(meta.into())),
                Err(err)
                    if err.kind() == std::io::ErrorKind::NotFound
                        && e.unstaged == Some(Change::Deleted) =>
                {
                    Ok(None)
                }
                Err(err) => Err(format!("{}: {err}", e.path.display())),
            })
            .collect()
    }

    fn current(&self, app: &App) -> bool {
        app.can_stage_and_commit()
            && app.git.root.as_ref() == Some(&self.root)
            && app.git.commit.message.text() == self.message
            && app
                .git
                .status
                .as_ref()
                .is_some_and(|s| same_changes(s, &self.status))
    }
}

/// 写入暂存区的一步操作。
pub(super) enum StageJob {
    /// 把这些文件的当前状态加入暂存区。
    Add(Vec<PathBuf>),
    /// 把这些文件移出暂存区。
    Remove(Vec<PathBuf>),
    /// 只写入用户选择的结果。队列执行时检查参与计算的各份文本，绝不在新内容上重放旧行号。
    Part {
        path: PathBuf,
        head: Option<String>,
        index: String,
        work: Option<String>,
        next: String,
    },
}

impl App {
    /// 暂存（`on` 为真）或取消暂存 `paths` 中的文件：勾选框立即变化，命令在后台执行。
    ///
    /// 已经处于该状态的文件跳过；仍有冲突标记的文件不暂存，否则 `git` 将其视为已解决。
    pub(in crate::app) fn stage_paths(&mut self, paths: &[PathBuf], on: bool) {
        let Some(status) = self.git.status.as_mut() else {
            return;
        };
        let mut touched = Vec::new();
        let mut unresolved = 0;
        // 暂存整个目录、全部暂存时路径成千上万：按集合查找，不逐条比较。
        let wanted: HashSet<&PathBuf> = paths.iter().collect();
        for entry in (status.entries.iter_mut()).filter(|e| wanted.contains(&e.path)) {
            let pending = on && entry.unstaged.is_some();
            if pending && entry.conflicted() && status.unresolved.contains(&entry.path) {
                unresolved += 1;
                continue;
            }
            flip_staged(entry, on, &mut touched);
        }
        if unresolved > 0 {
            self.flash(t!("git-commit-unresolved-conflicts", count = unresolved));
        }
        if touched.is_empty() {
            return;
        }
        for path in &touched {
            self.git.commit.index.remove(path);
        }
        let job = if on {
            StageJob::Add(touched)
        } else {
            StageJob::Remove(touched)
        };
        self.push_staging(job);
    }

    /// 暂存（`on` 为真）或取消暂存文件 `entry` 的一段改动 `hunk`，或者其中的一行 `line`。
    ///
    /// `texts` 是上次提交、暂存区、工作区三份文本，界面据此先行更新；后台核对原始内容。
    pub(in crate::app) fn stage_part(
        &mut self,
        entry: &Entry,
        texts: [&str; 3],
        (hunk, line): (LineHunk, Option<StageLine>),
        on: bool,
    ) {
        let [head, index, work] = texts;
        let next = if on {
            stage(head, index, work, &hunk, line)
        } else {
            unstage(head, index, work, &hunk, line)
        };
        if next == index {
            return;
        }
        let Some(status) = self.git.status.as_mut() else {
            return;
        };
        let Some(shown) = status.entries.iter_mut().find(|e| e.path == entry.path) else {
            return;
        };
        // `HEAD` 中没有的文件：暂存区中有内容时是新增，全部取消暂存后恢复为未跟踪。
        let fresh = entry.untracked() || entry.staged == Some(Change::Added);
        let staged = !line_hunks(head, &next).is_empty();
        let unstaged = !line_hunks(&next, work).is_empty();
        shown.staged = match (staged, fresh) {
            (false, _) => None,
            (true, true) => Some(Change::Added),
            (true, false) => Some(Change::Modified),
        };
        shown.unstaged = match (unstaged, fresh && !staged) {
            (_, true) => Some(Change::Untracked),
            (true, false) => Some(Change::Modified),
            (false, false) => None,
        };
        self.git
            .commit
            .set_index_text(entry.path.clone(), Some(next.clone()));
        let path = entry.path.clone();
        self.push_staging(StageJob::Part {
            path,
            head: Some(head.to_owned()),
            index: index.to_owned(),
            work: Some(work.to_owned()),
            next,
        });
    }

    /// 分开显示时，在「更改」中暂存、在「暂存的更改」中取消暂存当前差异的一处改动 `hunk`（`line`
    /// 不为 `None` 时只操作其中这一行）。
    ///
    /// 差异随即按新的暂存区重新比较，这一处移到另一种差异中；暂存区在后台写入。
    pub(in crate::app) fn toggle_split_part(
        &mut self,
        entry: &Entry,
        (hunk, line): (LineHunk, Option<StageLine>),
        kind: DiffKind,
    ) {
        let Some(index) = self.editor.active else {
            return;
        };
        let Some(view) = self.editor.documents[index].diff_view_mut() else {
            return;
        };
        let (old, new) = (view.old.text.to_string(), view.new.text.to_string());
        let staging = kind == DiffKind::Unstaged;
        let next = if staging {
            take_hunk(&old, &new, &hunk, line)
        } else {
            drop_hunk(&old, &new, &hunk, line)
        };
        // 暂存区是「更改」的左侧、「暂存的更改」的右侧。
        let current = if staging { &old } else { &new };
        if next == *current {
            return;
        }
        let rope = ropey::Rope::from_str(&next);
        if staging {
            view.set_old_text(rope);
        } else {
            view.set_new_text(rope);
        }
        self.stage_split_part(entry, [&old, &new], next, kind);
        self.clamp_scroll();
        self.request_redraw();
    }

    /// 分开显示时暂存（`kind` 为「更改」）或取消暂存（「暂存的更改」）一段改动 `hunk` 或其中的
    /// 一行 `line`；`texts` 是差异左右两侧的文本，`next` 是之后暂存区的内容。
    ///
    /// 列表中文件所在的组先按结果更新，暂存区在后台核对原始内容后写入。
    fn stage_split_part(
        &mut self,
        entry: &Entry,
        [old, new]: [&str; 2],
        next: String,
        kind: DiffKind,
    ) {
        let on = kind == DiffKind::Unstaged;
        let Some(status) = self.git.status.as_mut() else {
            return;
        };
        let Some(shown) = status.entries.iter_mut().find(|e| e.path == entry.path) else {
            return;
        };
        // 「更改」的右侧是工作区，「暂存的更改」的左侧是上次提交。
        let fresh = entry.untracked() || entry.staged == Some(Change::Added);
        let added = if fresh {
            Change::Added
        } else {
            Change::Modified
        };
        if on {
            shown.staged = Some(added);
            shown.unstaged = (!line_hunks(&next, new).is_empty()).then_some(Change::Modified);
        } else {
            let staged = !line_hunks(old, &next).is_empty();
            shown.staged = staged.then_some(added);
            let untracked = fresh && !staged;
            shown.unstaged = Some(if untracked {
                Change::Untracked
            } else {
                Change::Modified
            });
        }
        self.git
            .commit
            .set_index_text(entry.path.clone(), Some(next.clone()));
        let path = entry.path.clone();
        self.push_staging(StageJob::Part {
            path,
            head: (!on).then(|| old.to_owned()),
            index: if on { old } else { new }.to_owned(),
            work: on.then(|| new.to_owned()),
            next,
        });
    }

    pub(super) fn confirm_stage_and_commit(&mut self) {
        if !self.can_stage_and_commit() || self.missing_commit_message() {
            return;
        }
        let (Some(root), Some(status)) = (self.git.root.clone(), self.git.status.as_ref()) else {
            return;
        };
        let message = self.git.commit.message.text().to_owned();
        let status = status.clone();
        self.git.commit.preparing_stage = true;
        self.prepare(
            move || {
                StageConfirmation::versions(&status).map(|versions| {
                    Box::new(StageConfirmation {
                        root,
                        status,
                        message,
                        versions,
                    })
                })
            },
            |app, result| {
                app.git.commit.preparing_stage = false;
                match result {
                    Ok(request) if request.current(app) => app.ask_stage_all(request),
                    Ok(_) => app.notify(NoticeKind::Warning, t!("git-commit-scope-changed")),
                    Err(error) => {
                        app.notify(NoticeKind::Error, t!("git-stage-failed", error = error))
                    }
                }
                app.request_redraw();
            },
        );
    }

    fn ask_stage_all(&mut self, request: Box<StageConfirmation>) {
        let status = &request.status;
        let title = t!(
            "git-stage-commit-confirm",
            repo = self.git_current_repository_name(),
            count = status.entries.len()
        );
        let mut files = status
            .entries
            .iter()
            .take(6)
            .map(|e| {
                e.path
                    .strip_prefix(&request.root)
                    .unwrap_or(&e.path)
                    .display()
                    .to_string()
            })
            .collect::<Vec<_>>();
        if status.entries.len() > files.len() {
            files.push("…".into());
        }
        let detail = format!("{}\n{}", t!("git-stage-commit-detail"), files.join("\n"));
        let buttons = vec![
            AlertButton::new(t!("git-stage-commit")),
            AlertButton::cancel(t!("common-cancel")),
        ];
        self.show_alert(&title, &detail, buttons, None, move |choice, _| {
            (choice == 0).then(|| UserEvent::GitStageAndCommit(request.clone()))
        });
    }

    /// 在锁内核对用户确认的仓库和文件，随后沿用现有提交队列、格式化与 TODO 检查。
    pub(in crate::app) fn stage_and_commit_confirmed(&mut self, request: Box<StageConfirmation>) {
        if !request.current(self) {
            self.notify(NoticeKind::Warning, t!("git-commit-scope-changed"));
            return;
        }
        let mut paths = Vec::new();
        if let Some(status) = self.git.status.as_mut() {
            for entry in &mut status.entries {
                flip_staged(entry, true, &mut paths);
            }
            status.index = None;
        }
        self.git.commit.index_changed();
        self.git.commit.status_outdated = self.git.running.is_some();
        self.git.generation += 1;
        self.git.commit.staging_running = true;
        let mut plan = self
            .commit_plan(AfterCommit::Local)
            .expect("confirmed repository");
        self.git.commit.commit_queued = Some(plan.clone());
        let sender = self.git.commit.results.sender();
        self.run_git_job(move |git, root| {
            let result = git.and_then(|git| {
                let lock = git.lock_index(root)?;
                if !same_changes(&lock.status()?, &request.status)
                    || StageConfirmation::versions(&request.status)? != request.versions
                {
                    return Err(t!("git-commit-scope-changed").to_owned());
                }
                lock.stage_paths(&paths)?;
                let staged = lock.status()?;
                if StageConfirmation::versions(&request.status)? != request.versions {
                    return Err(t!("git-commit-scope-changed").to_owned());
                }
                plan.record_stage_all(&paths, &staged)?;
                lock.publish()?;
                Ok(plan)
            });
            let _ = sender.send(Outcome::StagedForCommit(result, root.to_path_buf()));
        });
    }

    /// 暂存（`on` 为真）或取消暂存全部更改。
    ///
    pub(in crate::app) fn stage_all(&mut self, on: bool) {
        let entries = self.git.status.iter().flat_map(|s| &s.entries);
        let paths: Vec<PathBuf> = entries
            .filter(|e| {
                if on {
                    CommitGroup::Changes.holds(e)
                } else {
                    e.staged.is_some()
                }
            })
            .map(|e| e.path.clone())
            .collect();
        self.stage_paths(&paths, on);
    }

    /// 暂存当前标签中的文件（差异标签取其对应的文件）；该文件没有更改时在状态栏说明。
    pub(in crate::app) fn stage_current_file(&mut self) {
        let path = self.editor.active().and_then(|doc| {
            let diff = doc.diff_view().and_then(|view| view.repo_path.clone());
            diff.or_else(|| doc.path.clone())
        });
        let changed = |path: &PathBuf| {
            let mut entries = self.git.status.iter().flat_map(|s| &s.entries);
            entries.any(|e| e.path == *path && e.unstaged.is_some())
        };
        match path.filter(changed) {
            Some(path) => self.stage_paths(&[path], true),
            None => self.flash(t!("git-stage-nothing")),
        }
    }

    /// 返回文件树、标签的右键菜单中针对文件 `path` 的更改的几项：回滚，暂存区视图中另有暂存、
    /// 取消暂存。
    ///
    /// 该文件没有更改时为空；没有暂存内容的文件没有「取消暂存」，已全部暂存的文件没有「暂存」，
    /// 暂存区视图中也没有「回滚」（只放弃未暂存的更改）。
    pub(in crate::app) fn git_change_items(&self, path: &Path) -> Vec<MenuEntry> {
        let mut entries = self.git.status.iter().flat_map(|s| &s.entries);
        let Some(entry) = entries.find(|e| e.path == path) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        if entry.unstaged.is_some() {
            items.push(MenuEntry::Item(MenuCommand::CommitCheck(true), true));
        }
        if self.git.commit.checked(entry) {
            items.push(MenuEntry::Item(MenuCommand::CommitCheck(false), true));
        }
        if entry.unstaged.is_some() {
            items.push(MenuEntry::Item(MenuCommand::GitRollbackFile, true));
        }
        items
    }

    /// 把 `job` 排到写入暂存区的队列末尾并开始执行；相邻的同类文件操作合并为一步。
    fn push_staging(&mut self, job: StageJob) {
        if let Some(status) = self.git.status.as_mut() {
            status.index = None;
        }
        self.git.commit.index_changed();
        self.git.commit.status_outdated = self.git.running.is_some();
        // 文件所在的组可能变化（未跟踪的文件暂存后是新增的文件），各行需要重新排列。
        self.git.generation += 1;
        let queue = &mut self.git.commit.staging_queue;
        match (queue.back_mut(), job) {
            (Some(StageJob::Add(last)), StageJob::Add(more))
            | (Some(StageJob::Remove(last)), StageJob::Remove(more)) => last.extend(more),
            (_, job) => queue.push_back(job),
        }
        self.pump_staging();
        self.request_redraw();
    }

    /// 队列中有等待的操作、且没有操作正在执行时，在后台执行下一步。
    fn pump_staging(&mut self) {
        if self.git.commit.staging_running || self.git.root.is_none() {
            return;
        }
        let Some(job) = self.git.commit.staging_queue.pop_front() else {
            return;
        };
        self.git.commit.staging_running = true;
        let sender = self.git.commit.results.sender();
        self.run_git_job(move |git, root| {
            let result = git.and_then(|git| match job {
                StageJob::Add(paths) => git.stage(root, &paths).map(drop),
                StageJob::Remove(paths) => git.unstage(root, &paths),
                StageJob::Part {
                    path,
                    head,
                    index,
                    work,
                    next,
                } => write_part(
                    git,
                    root,
                    &path,
                    head.as_deref(),
                    &index,
                    work.as_deref(),
                    next,
                ),
            });
            let _ = sender.send(Outcome::Staged(result, root.to_path_buf()));
        });
    }

    /// 写入暂存区的一步操作结束：继续下一步；全部完成后重新读取状态，并执行等待中的提交。
    pub(super) fn staging_finished(&mut self, result: Result<(), String>, root: &Path) {
        if self.git.root.as_deref() != Some(root) {
            return;
        }
        self.git.commit.staging_running = false;
        if let Err(e) = result {
            // 界面已按成功的结果显示：放弃其余的操作，按仓库的实际状态重新显示。
            self.git.commit.staging_queue.clear();
            self.git.commit.commit_queued = None;
            self.git.commit.drop_plan();
            self.git.commit.index.clear();
            let message = t!("git-stage-failed", error = e);
            match self.git_trust_action(Some(root)) {
                Some(action) => self.notify_with(NoticeKind::Error, message, action),
                None => self.notify(NoticeKind::Error, message),
            }
        }
        if !self.git.commit.staging_queue.is_empty() {
            self.pump_staging();
            return;
        }
        self.git_refresh();
        self.resume_queued_commit();
    }

    /// 读取打开着差异、且暂存区中有内容的文件在暂存区中的内容；其余文件的记录释放。
    ///
    /// 差异标签据此显示各段改动的暂存状态。暂存的操作尚未写完时不读取，写完后会再次调用。
    pub(in crate::app) fn sync_index_texts(&mut self) {
        if self.git.commit.staging_active() {
            return;
        }
        let staged = |path: &Path| {
            let mut entries = self.git.status.iter().flat_map(|s| &s.entries);
            entries.any(|e| e.path == path && e.staged.is_some() && stages_by_hunk(e))
        };
        let wanted: Vec<PathBuf> = (self.editor.documents.iter())
            .filter_map(|d| d.diff_view()?.repo_path.clone())
            .filter(|path| staged(path))
            .collect();
        self.git
            .commit
            .index
            .retain(|path, _| wanted.contains(path));
        if wanted.is_empty() {
            return;
        }
        let version = self.git.commit.index_version;
        let sender = self.git.commit.results.sender();
        self.run_git_job(move |git, root| {
            let Ok(git) = git else {
                return;
            };
            for path in wanted {
                let content = git.index_content(root, &path, &Cancel::default());
                let text = (content.ok().flatten()).and_then(|bytes| String::from_utf8(bytes).ok());
                let _ = sender.send(Outcome::IndexText(root.to_path_buf(), path, version, text));
            }
        });
    }

    /// 收下后台读到的暂存区内容；读取之后界面又改动过暂存区时不采用。
    pub(super) fn index_text_arrived(
        &mut self,
        root: &Path,
        path: PathBuf,
        version: u64,
        text: Option<String>,
    ) {
        let current = self.git.root.as_deref() == Some(root)
            && version == self.git.commit.index_version
            && !self.git.commit.staging_active();
        if current {
            self.git.commit.set_index_text(path, text);
        }
    }
}

fn same_changes(s: &Status, expected: &Status) -> bool {
    !s.truncated
        && s.operation.is_none()
        && s.head == expected.head
        && s.oid == expected.oid
        && s.index == expected.index
        && s.entries == expected.entries
}

/// 把 `entry` 改写为暂存（`on` 为真）或取消暂存之后的状态，要写入暂存区的路径加到 `touched`。
///
/// 已经处于该状态的文件不动；冲突中的文件不能取消暂存。
pub(super) fn flip_staged(entry: &mut Entry, on: bool, touched: &mut Vec<PathBuf>) {
    if on {
        if entry.unstaged.is_none() {
            return;
        }
        touched.extend(entry.unstaged_from().cloned());
        entry.staged = Some(match (entry.staged, entry.unstaged) {
            (Some(Change::Added), _) | (_, Some(Change::Untracked)) => Change::Added,
            (_, Some(Change::Deleted)) => Change::Deleted,
            (Some(Change::Renamed), _) | (_, Some(Change::Renamed)) => Change::Renamed,
            _ => Change::Modified,
        });
        entry.unstaged = None;
        touched.push(entry.path.clone());
    } else {
        let Some(staged) = entry.staged.filter(|_| !entry.conflicted()) else {
            return;
        };
        entry.unstaged = Some(match (staged, entry.unstaged) {
            (Change::Added, _) => Change::Untracked,
            (Change::Deleted, _) | (_, Some(Change::Deleted)) => Change::Deleted,
            _ => Change::Modified,
        });
        entry.staged = None;
        touched.push(entry.path.clone());
        // 改名的文件，原来的路径一并移出暂存区。
        touched.extend(entry.from.clone());
    }
}

/// 核对差异来源后写入暂存区。新文件全部取消暂存后恢复为未跟踪。
fn write_part(
    git: &Git,
    root: &Path,
    path: &Path,
    expected_head: Option<&str>,
    expected_index: &str,
    expected_work: Option<&str>,
    next: String,
) -> Result<(), String> {
    let cancel = Cancel::default();
    let head = git.head_content(root, path, &cancel)?;
    if let Some(work) = expected_work {
        let disk = inlay_backend::fs::read(path).map_err(|e| {
            t!(
                "git-read-file-failed",
                name = inlay_editor::display_name(path).into_owned(),
                error = e.to_string()
            )
        })?;
        if disk != work.as_bytes() {
            return Err(t!("git-diff-outdated").to_owned());
        }
    }
    if expected_head.is_some_and(|text| head.as_deref().unwrap_or_default() != text.as_bytes()) {
        return Err(t!("git-diff-outdated").to_owned());
    }
    let index = git.index_content(root, path, &cancel)?;
    if index.as_deref().unwrap_or_default() != expected_index.as_bytes() {
        return Err(t!("git-stage-outdated").to_owned());
    }
    if head.is_none() && next.is_empty() {
        return git.unstage(root, &[path.to_path_buf()]);
    }
    git.stage_content(root, path, next.into_bytes())
}
