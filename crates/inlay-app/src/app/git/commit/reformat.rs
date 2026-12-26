//! 提交前修复和格式化：开着时（提交按钮的菜单），提交前先用修复工具、再用格式化工具整理要提交的
//! 文件，再提交。仅处理与暂存区完全一致的文件，跳过未保存、仅部分暂存和未授权的工具。

use inlay_core::LineEnding;
use inlay_git::Change;
use inlay_tools::format::{Cancel as FormatCancel, Job, Survey, Task};
use ropey::Rope;

use super::*;
use crate::app::NoticeKind;
use crate::app::editor::format::CommitTool;

impl App {
    /// 提交前修复和格式化：开着其中一项、这次还没整理过时在后台整理要提交的文件，返回 `true`，
    /// 提交等整理完再继续（[`App::reformatted`]）。整理过一次后放行这一次提交。
    pub(super) fn reformat_first(&mut self) -> bool {
        let tasks = [
            (self.state.commit_fix, Task::Fix),
            (self.state.commit_reformat, Task::Format),
        ]
        .into_iter()
        .filter_map(|(on, task)| on.then_some(task))
        .collect::<Vec<Task>>();
        if self.git.commit.reformat_passed || tasks.is_empty() {
            return false;
        }
        let Some(status) = self.git.status.as_ref() else {
            return false;
        };
        let whole = |entry: &Entry| {
            let gone = [entry.staged, entry.unstaged].contains(&Some(Change::Deleted));
            !gone && !entry.is_dir && !entry.conflicted()
        };
        let paths: Vec<PathBuf> = {
            let staged = status.entries.iter().filter(|e| e.staged.is_some());
            staged
                .filter(|e| e.unstaged.is_none() && whole(e))
                .map(|e| e.path.clone())
                .collect()
        };
        // 其他仓库里一并提交的文件同样先整理，记下所在的仓库：暂存区视图中整理后要重新暂存。
        let root = self.git.root.clone().unwrap_or_default();
        let mut targets: Vec<(PathBuf, PathBuf)> =
            paths.into_iter().map(|p| (p, root.clone())).collect();
        targets.extend(self.other_reformat_paths());
        {
            // 不保存也不整理有未保存修改的文件：保存后重新暂存会把没有暂存的修改带进提交。
            let dirty: Vec<&Path> = (self.editor.documents.iter())
                .filter(|d| d.is_dirty())
                .filter_map(|d| d.path.as_deref())
                .collect();
            targets.retain(|(p, _)| !dirty.contains(&self.editor.document_path(p).as_path()));
        }
        let mut scopes = std::collections::HashMap::new();
        // 每个文件依次修复、格式化，与保存时的先后相同。
        let tools: Vec<(PathBuf, PathBuf, Vec<CommitTool>)> = (targets.into_iter())
            .map(|(path, repo)| {
                let folder = self.format_root(Some(&self.editor.document_path(&path)));
                let scope = scopes
                    .entry(folder.clone())
                    .or_insert_with(|| self.format_scope(folder));
                let tools: Vec<CommitTool> = (tasks.iter())
                    .filter_map(|&task| self.commit_tool(&path, scope, task))
                    .collect();
                (path, repo, tools)
            })
            .filter(|(_, _, tools)| !tools.is_empty())
            .collect();
        if tools.is_empty() {
            return false;
        }
        let Some(mut plan) = self.git.commit.plan.clone() else {
            return false;
        };
        let formatter = self.format.formatter.clone();
        let sender = self.git.commit.results.sender();
        // 选择工具要逐级检查项目中的文件，与格式化一起在后台进行。
        // 后台核对用户对项目工具的选择时，使用开始整理时状态的副本。
        let state = self.state.clone();
        self.git.commit.busy = true;
        self.run_git_job(move |git, root| {
            let result = git.and_then(|git| {
                plan.verify(git)?;
                let mut edits = Vec::new();
                let mut batch_bytes = 0;
                let mut done = 0;
                let mut failed = 0;
                // 各文件共用一次查询：同一级目录中的同一个文件只检查一次。
                let mut survey = Survey::default();
                for (path, repo, tools) in tools {
                    // 状态可能已经过时：磁盘上的内容此刻与暂存区不同的文件照原样提交。
                    if !git.matches_index(&repo, &path) {
                        continue;
                    }
                    let Ok(bytes) = inlay_backend::fs::read(&path) else {
                        continue;
                    };
                    let Ok(text) = String::from_utf8(bytes) else {
                        continue;
                    };
                    let mut rope = Rope::from_str(&text);
                    let line_ending = LineEnding::detect(&rope);
                    // 某一步没有成功：这个文件照原样提交，不写下其余几步的结果。
                    let (mut touched, mut broke) = (false, false);
                    for tool in tools {
                        let Some((plan, timeout)) = tool.plan(&mut survey, &path, &state) else {
                            continue;
                        };
                        let job = Job {
                            plan,
                            text: rope.clone(),
                            line_ending,
                            timeout,
                        };
                        let Ok(result) = formatter.run(job, &FormatCancel::default()) else {
                            broke = true;
                            break;
                        };
                        for change in &result.changes {
                            change.apply(&mut rope);
                        }
                        touched |= !result.changes.is_empty();
                    }
                    failed += usize::from(broke);
                    if broke || !touched {
                        continue;
                    }
                    let formatted = rope.to_string();
                    batch_bytes += text.len() + formatted.len();
                    edits.push(Formatted {
                        repo,
                        path,
                        text,
                        formatted,
                    });
                    // 分批写回，避免一次常驻整个项目整理前后的两份正文。
                    if batch_bytes >= 64 << 20 {
                        let applied = apply_formatted(&mut plan, git, &mut edits)?;
                        done += applied.0;
                        failed += applied.1;
                        batch_bytes = 0;
                    }
                }
                let applied = apply_formatted(&mut plan, git, &mut edits)?;
                done += applied.0;
                failed += applied.1;
                Ok((plan, done, failed))
            });
            let outcome = Outcome::Reformatted(result, tasks, root.to_path_buf());
            let _ = sender.send(outcome);
        });
        true
    }

    /// 整理成功时用锁内读出的新索引继续提交，核对失败则保留草稿；
    /// `tasks` 是做了的几步（修复、格式化），说明中写明。
    pub(super) fn reformatted(
        &mut self,
        result: Result<(CommitPlan, usize, usize), String>,
        tasks: &[Task],
        root: &Path,
    ) {
        self.git.commit.busy = false;
        if self.git.root.as_deref() != Some(root) {
            self.git.commit.drop_plan();
            return;
        }
        let (plan, count, failed) = match result {
            Ok(value) => value,
            Err(error) => {
                self.git.commit.drop_plan();
                self.notify(NoticeKind::Error, t!("git-commit-failed", error = error));
                self.git_refresh();
                return;
            }
        };
        // 文件通知可能晚于提交。立即使整理过的仓库中的测试失效。
        if count > 0 && self.checks.suite.has_runs() {
            let affected = plan
                .targets
                .iter()
                .filter(|r| {
                    self.git
                        .commit
                        .plan
                        .as_ref()
                        .and_then(|old| old.indexes.get(&r.root))
                        != plan.indexes.get(&r.root)
                })
                .flat_map(|r| r.files.iter().cloned())
                .collect::<Vec<_>>();
            self.test_sources_changed(false, &affected);
        }
        self.git.commit.plan = Some(plan);
        // 用提示而不是状态栏：状态栏随后会换成提交完成的消息。
        let (fix, format) = (tasks.contains(&Task::Fix), tasks.contains(&Task::Format));
        if failed > 0 {
            let message = match (fix, format) {
                (true, true) => t!("git-commit-fix-reformat-failed", count = failed),
                (true, false) => t!("git-commit-fix-failed", count = failed),
                _ => t!("git-commit-reformat-failed", count = failed),
            };
            self.notify(NoticeKind::Warning, message);
        } else if count > 0 {
            let message = match (fix, format) {
                (true, true) => t!("git-commit-fixed-reformatted", count = count),
                (true, false) => t!("git-commit-fixed", count = count),
                _ => t!("git-commit-reformatted", count = count),
            };
            self.notify(NoticeKind::Done, message);
        }
        self.git.commit.reformat_passed = true;
        self.git_commit_resumed();
    }

    /// 打开或关闭提交前格式化（提交按钮的菜单）。
    pub(super) fn toggle_reformat(&mut self) {
        self.update_state(move |state| state.commit_reformat = !state.commit_reformat);
    }

    /// 打开或关闭提交前修复（提交按钮的菜单）。
    pub(super) fn toggle_commit_fix(&mut self) {
        self.update_state(move |state| state.commit_fix = !state.commit_fix);
    }
}

struct Formatted {
    repo: PathBuf,
    path: PathBuf,
    text: String,
    formatted: String,
}

/// 不在运行外部工具期间锁仓库。写回前先核对全部索引，只接纳这次整理产生的版本。
fn apply_formatted(
    plan: &mut CommitPlan,
    git: &Git,
    edits: &mut Vec<Formatted>,
) -> Result<(usize, usize), String> {
    if edits.is_empty() {
        return Ok((0, 0));
    }
    let locks = plan.lock_indexes(git)?;
    let mut done = 0;
    let count = edits.len();
    for edit in edits.drain(..) {
        let Formatted {
            repo,
            path,
            text,
            formatted,
        } = edit;
        let Some(i) = plan.targets.iter().position(|target| target.root == repo) else {
            return Err(t!("git-commit-scope-changed").to_owned());
        };
        if git.matches_index(&repo, &path)
            && inlay_backend::fs::read(&path).is_ok_and(|bytes| bytes == text.as_bytes())
            && inlay_backend::fs::write(&path, formatted.as_bytes()).is_ok()
            && locks[i]
                .stage_content(&path, formatted.into_bytes())
                .is_ok()
        {
            done += 1;
        }
    }
    for (target, lock) in plan.targets.iter().zip(locks) {
        let index = lock
            .status()?
            .index
            .ok_or_else(|| t!("git-status-unreadable").to_owned())?;
        plan.indexes.insert(target.root.clone(), index);
        lock.publish()?;
    }
    Ok((done, count - done))
}
