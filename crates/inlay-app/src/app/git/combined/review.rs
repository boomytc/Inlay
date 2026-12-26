//! 审阅只改变本地现场。路径定位段，两侧的内容共同决定之前的已阅标记是否仍然适用。
use super::*;
use inlay_config::GitReview;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// 和比较一起在工作线程完成；不把代码正文写入现场。
pub(super) fn version(view: &DiffView) -> Option<String> {
    let mut digest = Sha256::new();
    digest_sides(view, &[LEFT, RIGHT], &mut digest)?;
    Some(format!("{:x}", digest.finalize()))
}

// 同一分叉点下，全量和增量的左侧不同，按右侧文件版本共享进度。
pub(super) fn branch_version(view: &DiffView) -> Option<String> {
    let mut digest = Sha256::new();
    digest_sides(view, &[RIGHT], &mut digest)?;
    Some(format!("{:x}", digest.finalize()))
}

fn digest_sides(view: &DiffView, sides: &[usize], digest: &mut Sha256) -> Option<()> {
    for &i in sides {
        let side = view.side(i);
        digest.update([u8::from(side.missing)]);
        digest.update((side.text.len_bytes() as u64).to_le_bytes());
        for chunk in side.text.chunks() {
            digest.update(chunk.as_bytes());
        }
        if let Some(media) = &view.media
            && !side.missing
        {
            let sig = media.signatures[i].as_ref()?;
            digest.update((sig.len() as u64).to_le_bytes());
            digest.update(sig.as_bytes());
        }
    }
    Some(())
}

impl Section {
    fn key(&self) -> String {
        let kind = match self.kind {
            // 两者都从 HEAD 开始，整份暂存与撤回沿用段标识。是否已阅仍逐字节核对两侧摘要。
            DiffKind::Whole | DiffKind::Staged => "all",
            DiffKind::Unstaged => "work",
        };
        match &self.from {
            Some(old) => format!("{kind}:{}\0{}", self.path.display(), old.display()),
            None => format!("{kind}:{}", self.path.display()),
        }
    }

    pub(crate) fn reviewable(&self) -> bool {
        self.version.is_some() && !matches!(self.body, Body::Waiting)
    }
}

impl CombinedTab {
    fn review_key(&self, s: &Section) -> String {
        // 同一分叉点的增量和全量比较可能只有一方跨过改名，目标路径才是共同标识。
        if self.branch.is_some() {
            format!("all:{}", s.path.display())
        } else {
            s.key()
        }
    }

    pub(crate) fn reviewed(&self, s: &Section) -> bool {
        s.version
            .as_ref()
            .is_some_and(|v| self.review.reviewed.get(&self.review_key(s)) == Some(v))
    }

    pub(crate) fn needs_review(&self, s: &Section) -> bool {
        s.reviewable()
            && !self.reviewed(s)
            && self.review.reviewed.contains_key(&self.review_key(s))
    }

    pub(crate) fn file_count(&self) -> usize {
        self.progress().files
    }

    /// 一个段对应一个可勾选的审阅标记。部分暂存时，暂存区和工作区各算一段。
    pub(crate) fn review_counts(&self) -> (usize, usize) {
        let counts = self.progress();
        (counts.reviewed, counts.available)
    }

    pub(crate) fn unavailable_count(&self) -> usize {
        self.progress().unavailable
    }

    fn progress(&self) -> &Progress {
        self.counts.get_or_init(|| {
            let mut files = HashSet::new();
            let mut progress = Progress::default();
            for section in &self.sections {
                files.insert(&section.path);
                if section.reviewable() {
                    progress.available += 1;
                    progress.reviewed += usize::from(self.reviewed(section));
                } else if !matches!(section.body, Body::Waiting) {
                    progress.unavailable += 1;
                }
            }
            progress.files = files.len();
            progress
        })
    }
}

#[derive(Default, Debug)]
pub(super) struct Progress {
    files: usize,
    available: usize,
    reviewed: usize,
    unavailable: usize,
}

impl App {
    /// 启用模块时已经发起刷新。测试中结果可能已经到达，桌面端通常稍后才到。
    pub(in crate::app) fn review_from_welcome(&mut self) {
        if !self.panels.sidebar.visible {
            self.set_sidebar(true);
        }
        self.set_sidebar_view(SidebarView::Commit);
        self.focus = Focus::CommitList;
        self.git.welcome_review = self.editor.root().map(Path::to_path_buf);
        if self.git.status.is_some() || self.git.problem.is_some() || self.git.root.is_none() {
            self.finish_welcome_review();
        }
        self.request_redraw();
    }

    pub(in crate::app::git) fn finish_welcome_review(&mut self) {
        let Some(folder) = self.git.welcome_review.take() else {
            return;
        };
        if self.editor.root() != Some(&folder)
            || self.editor.active().is_some()
            || self.focus != Focus::CommitList
            || !self.panels.sidebar.visible
            || self.panels.sidebar.view != SidebarView::Commit
        {
            return;
        }
        let Some(status) = &self.git.status else {
            return;
        };
        if status.entries.is_empty() {
            self.flash(t!("git-combined-empty"));
        } else {
            self.open_combined(None);
            self.focus = Focus::Editor;
        }
    }

    pub(super) fn saved_review(&self) -> GitReview {
        let root = self.git.root.clone().unwrap_or_default();
        let mut saved = self
            .current_session()
            .and_then(|s| s.review.as_ref())
            .filter(|r| r.root == root)
            .cloned()
            .unwrap_or_else(|| GitReview {
                root,
                ..Default::default()
            });
        // 兼容早期版本中按暂存状态分别保存的阅读位置与摘要。
        let normalize = |key: String| match key.strip_prefix("index:") {
            Some(path) => format!("all:{path}"),
            None => key,
        };
        saved.anchor = normalize(saved.anchor);
        saved.reviewed = saved
            .reviewed
            .into_iter()
            .map(|(k, v)| (normalize(k), v))
            .collect();
        saved
    }

    pub(in crate::app) fn review_session(&self) -> Option<GitReview> {
        let tab = self
            .combined_tab()
            .filter(|tab| tab.source == Source::Changes && self.editor.document(tab.doc).is_some());
        let Some(tab) = tab else {
            let mut old = self.current_session()?.review.clone()?;
            old.active = false;
            return Some(old);
        };
        let mut review = tab.review.clone();
        // 文件已提交或移除后不再积累路径。未比较完的文件保留旧摘要，等新结果核对。
        if !tab.sections.is_empty() {
            let present: HashSet<_> = tab.sections.iter().map(Section::key).collect();
            review.reviewed.retain(|key, _| present.contains(key));
        } else if self.git.status.is_some() {
            return None;
        }
        review.active = self.combined_active();
        if !tab.resume
            && let Some((i, offset)) = self.combined_anchor()
        {
            review.anchor = tab.sections[i].key();
            review.offset = offset;
        }
        Some(review)
    }

    pub(in crate::app) fn restore_review(&mut self) {
        if !self.git.reopen_review || self.restoring_tabs() || self.git.status.is_none() {
            return;
        }
        self.git.reopen_review = false;
        if self.git.combined.is_none()
            && self.saved_review().active
            && !self.combined_entries().is_empty()
        {
            self.open_combined(None);
        }
    }

    pub(super) fn resume_review_position(&mut self) {
        let Some(tab) = self.git.combined.as_mut().filter(|t| t.resume) else {
            return;
        };
        let Some(i) = tab
            .sections
            .iter()
            .position(|s| tab.review_key(s) == tab.review.anchor)
        else {
            if !tab.sections.is_empty() {
                tab.resume = false;
            }
            return;
        };
        let offset = tab.review.offset;
        tab.select_section(i);
        // 目标段显示完即可交给用户滚动。后续其他段变高时，普通的视口锚定继续维护位置。
        tab.resume = matches!(tab.sections[i].body, Body::Waiting);
        self.combined_restore((i, offset));
    }

    pub(super) fn toggle_reviewed(&mut self, i: usize) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Some(s) = tab.sections.get(i) else { return };
        let Some(version) = s.version.clone() else {
            return;
        };
        let key = tab.review_key(s);
        if tab.reviewed(s) {
            tab.review.reviewed.remove(&key);
            if let Some(branch) = &mut tab.branch {
                // 在全量中撤销已阅时，这一段可能根本不在增量里，不能再跳过旧进度。
                branch.checkpoint.clone_from(&branch.previous);
            }
        } else {
            tab.review.reviewed.insert(key, version);
        }
        tab.resume = false;
        tab.counts.take();
        tab.select_section(i);
        tab.complete_branch_review();
        if tab.source == Source::Changes || tab.branch.is_some() {
            self.remember_session();
        }
        self.request_redraw();
    }

    pub(super) fn next_unread(&mut self) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let heads = self.combined_heads();
        let scroll = self.combined_scroll();
        let bottom = scroll + f64::from(self.combined_parts().body.h / self.fonts.line_height);
        let current = tab
            .current
            .filter(|&i| heads[i] < bottom && heads.get(i + 1).is_none_or(|&next| scroll < next))
            .or_else(|| self.combined_anchor().map(|a| a.0));
        let first = current.map_or(0, |i| i + 1);
        let Some(i) = (first..heads.len())
            .chain(0..first)
            .find(|&i| tab.sections[i].reviewable() && !tab.reviewed(&tab.sections[i]))
        else {
            if tab
                .sections
                .iter()
                .any(|s| s.running || s.stale || matches!(s.body, Body::Waiting))
            {
                self.flash(t!("git-combined-comparing"));
            } else if tab.unavailable_count() > 0 {
                self.flash(t!("git-review-incomplete", count = tab.unavailable_count()));
            } else {
                self.flash(t!("git-review-complete"));
            }
            return;
        };
        self.finish_combined_fold(true);
        if let Some(tab) = self.git.combined.as_mut() {
            tab.resume = false;
            tab.select_section(i);
            tab.sections[i].folded = false;
        }
        self.set_combined_scroll(self.combined_heads()[i]);
    }
}

pub(super) struct Branch {
    pub(super) compared: usize,
    scope: String,
    checkpoint: Option<String>,
    previous: Option<String>,
    notes: std::collections::BTreeMap<String, String>,
}

fn branch_scope(compare: &inlay_git::log::Compare) -> Option<String> {
    let b = compare.branches.as_ref()?;
    Some(format!(
        "{}\0{}\0{}\0{}",
        b.current, b.other, b.reversed, compare.from
    ))
}

impl CombinedTab {
    /// 比较结果也可补齐上轮已阅的最后一段，完成时不一定还有用户点击。
    pub(super) fn complete_branch_review(&mut self) -> bool {
        let (Some(branch), Some(commit)) = (&self.branch, self.source.commit()) else {
            return false;
        };
        if self.sections.is_empty()
            || branch.compared != self.sections.len()
            || branch.checkpoint.as_ref() == Some(&commit.oid)
            || self.progress().reviewed != self.sections.len()
        {
            return false;
        }
        if let Some(branch) = &mut self.branch {
            branch.checkpoint = Some(commit.oid.clone());
        }
        true
    }

    pub(crate) fn branch_notes(&self) -> Option<&std::collections::BTreeMap<String, String>> {
        self.branch.as_ref().map(|b| &b.notes)
    }

    pub(crate) fn review_note(&self, section: &Section) -> Option<&str> {
        self.branch_notes()?
            .get(section.path.to_str()?)
            .map(String::as_str)
    }
}

impl App {
    pub(in crate::app) fn branch_review_session(&self) -> Option<inlay_config::BranchReview> {
        let tab = self.combined_tab()?;
        let branch = tab.branch.as_ref()?;
        self.editor.document(tab.doc)?;
        let mut progress = tab.review.clone();
        if !tab.resume
            && self.combined_active()
            && let Some((i, offset)) = self.combined_anchor()
        {
            progress.anchor = tab.review_key(&tab.sections[i]);
            progress.offset = offset;
        }
        Some(inlay_config::BranchReview {
            scope: branch.scope.clone(),
            checkpoint: branch.checkpoint.clone(),
            notes: branch.notes.clone(),
            progress,
        })
    }

    fn saved_branch(
        &self,
        compare: &inlay_git::log::Compare,
    ) -> Option<&inlay_config::BranchReview> {
        let root = self.active_log_root()?;
        let scope = branch_scope(compare)?;
        self.current_session()?
            .branch_reviews
            .iter()
            .find(|r| r.progress.root == root && r.scope == scope)
    }

    pub(crate) fn review_checkpoint(&self, compare: &inlay_git::log::Compare) -> Option<&str> {
        self.saved_branch(compare)?
            .checkpoint
            .as_deref()
            .filter(|oid| *oid != compare.to)
    }

    pub(in crate::app) fn open_branch_review(&mut self, since: bool) {
        let Some(compare) = self.log_view().and_then(|v| v.compare.as_ref()) else {
            return;
        };
        let Some(scope) = branch_scope(compare) else {
            return;
        };
        let Some(root) = self.active_log_root().map(Path::to_owned) else {
            return;
        };
        let record = self.saved_branch(compare).cloned().unwrap_or_default();
        let from = if since {
            let Some(oid) = self.review_checkpoint(compare) else {
                return;
            };
            oid.to_owned()
        } else {
            compare.from.clone()
        };
        let oid = compare.to.clone();
        let subject = format!(
            "{} · {}…{}",
            if since {
                t!("git-branch-since")
            } else {
                t!("git-branch-full")
            },
            crate::app::git::log::short(&from),
            crate::app::git::log::short(&oid)
        );
        let branch = Branch {
            compared: 0,
            scope,
            previous: since.then(|| from.clone()),
            checkpoint: record.checkpoint,
            notes: record.notes,
        };
        self.make_room_for_editor();
        self.open_range_changes(
            root,
            &oid,
            Some(&from),
            &subject,
            Some((branch, record.progress)),
        );
        self.focus = Focus::Editor;
    }

    pub(super) fn open_review_note(&mut self, i: usize) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let Some(section) = tab.sections.get(i) else {
            return;
        };
        self.edit_review_note(section.path.clone());
    }

    fn edit_review_note(&mut self, path: PathBuf) {
        let Some(branch) = self.combined_tab().and_then(|t| t.branch.as_ref()) else {
            return;
        };
        let Some(name) = path.to_str() else { return };
        let mut field = crate::app::TextField::default();
        if let Some(note) = branch.notes.get(name) {
            field.set_text(note);
        }
        self.open_prompt(
            crate::app::PromptKind::ReviewNote {
                scope: branch.scope.clone(),
                path,
            },
            field,
        );
    }

    pub(in crate::app) fn save_review_note(&mut self, scope: &str, path: &Path, text: &str) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Some(branch) = tab.branch.as_mut().filter(|b| b.scope == scope) else {
            return;
        };
        let Some(name) = path.to_str().filter(|_| path.starts_with(&tab.review.root)) else {
            return;
        };
        if text.trim().is_empty() {
            branch.notes.remove(name);
        } else {
            branch.notes.insert(name.to_owned(), text.trim().to_owned());
        }
        self.remember_session();
        self.request_redraw();
    }

    pub(super) fn review_notes(&mut self) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let Some(branch) = &tab.branch else { return };
        let scope = branch.scope.clone();
        let paths: Vec<_> = branch.notes.keys().map(PathBuf::from).collect();
        let names = paths
            .iter()
            .zip(branch.notes.values())
            .map(|(path, note)| {
                format!(
                    "{}  ·  {}",
                    path.strip_prefix(&tab.review.root)
                        .unwrap_or(path)
                        .display(),
                    note
                )
            })
            .collect();
        self.choose_titles(names, move |app, i| {
            let Some(tab) = app
                .combined_tab()
                .filter(|t| t.branch.as_ref().is_some_and(|b| b.scope == scope))
            else {
                return;
            };
            let Some(path) = paths.get(i) else { return };
            if let Some(index) = tab.sections.iter().position(|s| s.path == *path) {
                app.set_combined_scroll(app.combined_heads()[index]);
            }
            app.edit_review_note(path.clone());
        });
    }
}
