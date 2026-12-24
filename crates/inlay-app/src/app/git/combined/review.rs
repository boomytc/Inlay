//! 审阅只改变本地现场。路径定位段，两侧的内容共同决定之前的已阅标记是否仍然适用。
use super::*;
use inlay_config::GitReview;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// 和比较一起在工作线程完成；不把代码正文写入现场。
pub(super) fn version(view: &DiffView) -> Option<String> {
    let mut digest = Sha256::new();
    for i in [LEFT, RIGHT] {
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
    Some(format!("{:x}", digest.finalize()))
}

impl Section {
    fn key(&self) -> String {
        let kind = match self.kind {
            DiffKind::Whole => "all",
            DiffKind::Staged => "index",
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
    pub(crate) fn reviewed(&self, s: &Section) -> bool {
        s.version
            .as_ref()
            .is_some_and(|v| self.review.reviewed.get(&s.key()) == Some(v))
    }

    pub(crate) fn needs_review(&self, s: &Section) -> bool {
        s.reviewable() && !self.reviewed(s) && self.review.reviewed.contains_key(&s.key())
    }

    pub(crate) fn file_count(&self) -> usize {
        self.progress().2
    }

    /// 部分暂存的文件只有两段都审阅后才计为已阅。
    pub(crate) fn review_counts(&self) -> (usize, usize) {
        let (done, available, _) = self.progress();
        (done, available)
    }

    // 只统计能核对版本的内容，不能比较的文件仍计入文件总数。
    fn progress(&self) -> (usize, usize, usize) {
        *self.counts.get_or_init(|| {
            let mut all = HashSet::new();
            let mut available = HashSet::new();
            let mut unread = HashSet::new();
            for section in &self.sections {
                all.insert(&section.path);
                if section.reviewable() {
                    available.insert(&section.path);
                    if !self.reviewed(section) {
                        unread.insert(&section.path);
                    }
                }
            }
            (available.len() - unread.len(), available.len(), all.len())
        })
    }
}

impl App {
    pub(super) fn saved_review(&self) -> GitReview {
        let root = self.git.root.clone().unwrap_or_default();
        self.current_session()
            .and_then(|s| s.review.as_ref())
            .filter(|r| r.root == root)
            .cloned()
            .unwrap_or_else(|| GitReview {
                root,
                ..Default::default()
            })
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
            .position(|s| s.key() == tab.review.anchor)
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
        let key = s.key();
        if tab.reviewed(s) {
            tab.review.reviewed.remove(&key);
        } else {
            tab.review.reviewed.insert(key, version);
        }
        tab.resume = false;
        tab.counts.take();
        tab.select_section(i);
        if tab.source == Source::Changes {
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
            self.flash(t!("git-review-complete"));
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
