//! 按提交选择只读收集差异。后台任务拿到不可变的选择，交付时再核对界面与剪贴板。
use super::*;
use crate::app::NoticeKind;
use inlay_backend::fs;
use inlay_editor::git::{FilePatch, PatchLimits};
use inlay_editor::shell::Cancel;
use std::fmt::Write;
use std::sync::PoisonError;

// 与原有待提交补丁的读取预算一致。额外为仓库名、围栏与省略提示限制总长度。
const FILES: usize = 64;
const PER_FILE: usize = 16 << 10;
const BODY: usize = 64 << 10;
const TOTAL: usize = 96 << 10;

#[derive(Debug, PartialEq, Eq)]
struct Repository {
    root: PathBuf,
    oid: Option<String>,
    files: Vec<(Entry, Vec<Skip>)>,
}

#[derive(Debug, PartialEq, Eq)]
struct Selection {
    staged: bool,
    checks: u64,
    repos: Vec<Repository>,
    truncated: bool,
}

#[derive(Debug)]
pub(super) struct Running {
    at: u64,
    cancel: Cancel,
}

// 新复制取代旧任务或切换仓库、关闭窗口时终止后台 Git 读取。
impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) struct Completed {
    at: u64,
    selection: Selection,
    result: Result<(String, bool), String>,
}

fn stale() -> String {
    t!("git-prompt-stale").to_owned()
}

impl App {
    fn pending_selection(&self) -> Result<Selection, String> {
        let root = self.git.root.as_ref().ok_or_else(stale)?;
        let status = self.git.status.as_ref().ok_or_else(stale)?;
        let commit = &self.git.commit;
        if !self.git_enabled()
            || commit.pending()
            || commit.staging_active()
            || commit.other_staging_active()
            || self.git.branch.running.is_some()
            || status.operation.is_some()
            || status.entries.iter().any(Entry::conflicted)
        {
            return Err(t!("git-prompt-busy").to_owned());
        }
        let staged = commit.staging();
        let mut left = FILES;
        let mut repos = Vec::new();
        let mut truncated = false;
        let dirty: HashSet<_> = self
            .editor
            .documents
            .iter()
            .filter(|d| d.is_dirty())
            .filter_map(|d| d.path.as_ref())
            .collect();
        let mut add = |repo: &PathBuf, status: &Status, own: bool| -> Result<(), String> {
            let mut files = Vec::new();
            for entry in &status.entries {
                let chosen = if staged {
                    others::commits_staged(entry)
                } else if own {
                    commit.picked(entry)
                } else {
                    self.other_checked(&entry.path)
                };
                if !chosen {
                    continue;
                }
                if entry.conflicted() || entry.is_dir {
                    return Err(stale());
                }
                if !staged && dirty.contains(&entry.path) {
                    return Err(t!("git-prompt-dirty").to_owned());
                }
                if left == 0 {
                    truncated = true;
                    continue;
                }
                let skips = if staged {
                    vec![]
                } else if own {
                    commit.picks.skips(&entry.path).to_vec()
                } else {
                    commit
                        .other_skipped
                        .get(&entry.path)
                        .cloned()
                        .unwrap_or_default()
                };
                files.push((entry.clone(), skips));
                left -= 1;
            }
            if !files.is_empty() {
                repos.push(Repository {
                    root: repo.clone(),
                    oid: status.oid.clone(),
                    files,
                });
            }
            Ok(())
        };
        add(root, status, true)?;
        if self.commit_shows_others() && !commit.amend {
            let summaries = self
                .git
                .summaries
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for repo in &self.git.repositories {
                if repo != root
                    && let Some(status) = summaries.get(repo).filter(|s| s.operation.is_none())
                {
                    add(repo, status, false)?;
                }
            }
        }
        if repos.is_empty() {
            return Err(t!("git-prompt-empty").to_owned());
        }
        Ok(Selection {
            staged,
            checks: commit.checks(),
            repos,
            truncated,
        })
    }

    fn begin_pending_copy(&mut self) -> Result<(Selection, u64, Cancel), String> {
        let selection = self.pending_selection()?;
        let at = self.clipboard.reserve_write();
        let cancel = Cancel::default();
        self.git.commit.prompt_copy = Some(Running {
            at,
            cancel: cancel.clone(),
        });
        Ok((selection, at, cancel))
    }

    /// 离屏窗口会同步运行后台任务，单独保留交付步骤以测试执行期间的状态变化。
    #[cfg(all(test, unix))]
    pub(in crate::app) fn delayed_prompt(&mut self) -> impl FnOnce(&mut App) + use<> {
        let (selection, at, _) = self.begin_pending_copy().unwrap();
        move |app| {
            app.finish_pending_copy(Completed {
                at,
                selection,
                result: Ok(("stale".into(), false)),
            })
        }
    }

    pub(in crate::app) fn copy_pending_prompt(&mut self) {
        let (selection, at, cancel) = match self.begin_pending_copy() {
            Ok(s) => s,
            Err(e) => {
                self.notify(NoticeKind::Warning, e);
                return;
            }
        };
        let sender = self.git.commit.results.0.clone();
        self.run_git_job(move |git, _| {
            let result = git.and_then(|git| selection.read(git, &cancel));
            let _ = sender.send(Outcome::Prompt(Box::new(Completed {
                at,
                selection,
                result,
            })));
        });
    }

    pub(super) fn finish_pending_copy(&mut self, copy: Completed) {
        if self
            .git
            .commit
            .prompt_copy
            .as_ref()
            .is_none_or(|r| r.at != copy.at)
        {
            return;
        }
        self.git.commit.prompt_copy = None;
        if !self.clipboard.is_current(copy.at) {
            return;
        }
        if self.pending_selection().as_ref() != Ok(&copy.selection) {
            self.notify(NoticeKind::Warning, stale());
            return;
        }
        match copy.result {
            Err(error) => self.notify(NoticeKind::Warning, error),
            Ok((text, short)) => {
                if self.write_prompt(text) {
                    if short {
                        self.notify(NoticeKind::Warning, t!("git-prompt-short"));
                    } else {
                        self.flash(t!("menu-copied-as-prompt"));
                    }
                }
            }
        }
    }
}

impl Selection {
    fn read(&self, git: &Git, cancel: &Cancel) -> Result<(String, bool), String> {
        let mut groups = Vec::new();
        let mut short = self.truncated;
        for repo in &self.repos {
            let status = git.status(&repo.root, cancel)?;
            if status.oid != repo.oid
                || status.operation.is_some()
                || status.entries.iter().any(Entry::conflicted)
                || repo
                    .files
                    .iter()
                    .any(|(entry, _)| !status.entries.contains(entry))
            {
                return Err(stale());
            }
            let mut work = Vec::new();
            let mut index = Vec::new();
            let mut files = Vec::new();
            for (entry, skips) in &repo.files {
                if cancel.is_cancelled() {
                    return Err(stale());
                }
                let path = &entry.path;
                if self.staged || entry.staged_deletion() {
                    index.push(path.clone());
                    index.extend(entry.from.clone());
                } else if !skips.is_empty() || entry.untracked() {
                    files.push(selected_patch(git, &repo.root, path, skips, cancel)?);
                } else {
                    work.push(path.clone());
                    work.extend(entry.from.clone());
                }
            }
            for (staged, paths) in [(true, index), (false, work)] {
                // 空路径列表对 Git 表示整个仓库。
                if paths.is_empty() {
                    continue;
                }
                let limits = PatchLimits {
                    keep: PER_FILE,
                    max_files: repo.files.len() - files.len(),
                };
                let patch = git.pending_patch(&repo.root, staged, &paths, limits, cancel)?;
                short |= patch.partial;
                files.extend(patch.files);
            }
            if !files.is_empty() {
                groups.push((repo.root.as_path(), files));
            }
        }
        if groups.is_empty() {
            return Err(t!("git-prompt-empty").to_owned());
        }
        render(&groups, short)
    }
}

/// 未跟踪文件和部分勾选的文件不能直接用 git diff HEAD。对后者和实际提交共用重建逻辑。
fn selected_patch(
    git: &Git,
    root: &Path,
    path: &Path,
    skips: &[Skip],
    cancel: &Cancel,
) -> Result<FilePatch, String> {
    let relative = inlay_backend::relative_lossy(path, root).ok_or_else(stale)?;
    let name = relative.replace('\r', "\\r").replace('\n', "\\n");
    let mut text = format!("diff --git a/{name} b/{name}\n");
    let meta = fs::symlink_metadata(path).map_err(|_| stale())?;
    if meta.is_symlink() && skips.is_empty() {
        text.push_str("New symbolic link (target omitted)\n");
        return Ok(FilePatch {
            truncated: false,
            text,
        });
    }
    if !meta.is_file() {
        return Err(stale());
    }
    let mut omitted = false;
    if skips.is_empty() {
        let (bytes, end) = fs::read_range(path, 0, PER_FILE as u32).map_err(|_| stale())?;
        text.push_str("New file\n");
        if inlay_editor::looks_binary(&bytes) {
            text.push_str("Binary file\n");
        } else {
            omitted = !end;
            let body = String::from_utf8_lossy(&bytes);
            for line in body.split_inclusive('\n') {
                if (!end && !line.ends_with('\n')) || text.len() + 1 + line.len() > PER_FILE {
                    omitted = true;
                    break;
                }
                text.push('+');
                text.push_str(line);
            }
        }
    } else {
        use inlay_core::diff::{line_hunks, lines};
        if meta.len > inlay_editor::LARGE_FILE {
            return Err(t!("git-prompt-limit").to_owned());
        }
        let (head, chosen) = picks::partial_content(git, root, path, skips, cancel)?;
        if head == chosen {
            return Err(stale());
        }
        let (a, b) = (lines(&head), lines(&chosen));
        'outer: for h in line_hunks(&head, &chosen) {
            let _ = writeln!(
                text,
                "@@ -{},{} +{},{} @@",
                h.old.start + usize::from(!h.old.is_empty()),
                h.old.len(),
                h.new.start + usize::from(!h.new.is_empty()),
                h.new.len()
            );
            for (sign, rows) in [('-', &a[h.old]), ('+', &b[h.new])] {
                for row in rows {
                    if text.len() + row.len() + 2 > PER_FILE {
                        omitted = true;
                        break 'outer;
                    }
                    text.push(sign);
                    text.push_str(row);
                    if !text.ends_with('\n') {
                        text.push('\n');
                    }
                }
            }
        }
    }
    Ok(FilePatch {
        truncated: omitted,
        text,
    })
}

fn render(groups: &[(&Path, Vec<FilePatch>)], mut short: bool) -> Result<(String, bool), String> {
    // 先分给小文件，剩下的篇幅在大文件之间均分。
    let mut sizes: Vec<_> = groups
        .iter()
        .flat_map(|(_, files)| files)
        .enumerate()
        .map(|(i, f)| (f.text.len(), i))
        .collect();
    sizes.sort_unstable();
    let mut shares = vec![0; sizes.len()];
    let mut left = BODY;
    for (n, &(len, i)) in sizes.iter().enumerate() {
        shares[i] = len.min(PER_FILE).min(left / (sizes.len() - n));
        left -= shares[i];
    }
    let mut shares = shares.into_iter();
    let mut out = String::new();
    for (root, files) in groups {
        let mut body = String::new();
        for file in files {
            let available = shares.next().unwrap_or_default();
            let mut used = 0;
            for line in file.text.split_inclusive('\n') {
                if used + line.len() > available {
                    break;
                }
                used += line.len();
                body.push_str(line);
            }
            if !body.ends_with('\n') {
                body.push('\n');
            }
            if file.truncated || file.text.len() > used {
                short = true;
                body.push_str("[… omitted …]\n");
            }
        }
        let name = inlay_editor::display_name(root).replace(['\n', '\r'], " ");
        let _ = writeln!(
            out,
            "Repository: {name}\n{}",
            inlay_editor::prompt_block("diff", &body)
        );
    }
    if short {
        out.push_str("[Truncated for review. Do not apply as a patch.]\n");
    }
    if out.len() > TOTAL {
        return Err(t!("git-prompt-limit").to_owned());
    }
    Ok((out, short))
}
