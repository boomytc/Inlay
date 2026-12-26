//! 本地审阅意见。写进现场的只有相对路径、位置、版本和用户输入，复制时不读取工作区文件。
use super::*;
use crate::app::input::context_menu::MenuLabel;
use inlay_config::{ReviewComment, ReviewState};

const STATES: [ReviewState; 4] = [
    ReviewState::Fix,
    ReviewState::Question,
    ReviewState::Suggestion,
    ReviewState::Resolved,
];

fn label(state: ReviewState) -> &'static str {
    match state {
        ReviewState::Fix => t!("git-note-fix"),
        ReviewState::Question => t!("git-note-question"),
        ReviewState::Suggestion => t!("git-note-suggestion"),
        ReviewState::Resolved => t!("git-note-resolved"),
    }
}

fn side_path(section: &Section, old: bool) -> &Path {
    if old {
        section.from.as_deref().unwrap_or(&section.path)
    } else {
        &section.path
    }
}

pub(crate) fn comment_location(note: &ReviewComment) -> String {
    let mut text = note
        .path
        .display()
        .to_string()
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    if note.first != 0 {
        text.push_str(&format!(" · L{}", note.first));
        if note.last > note.first {
            text.push_str(&format!("–{}", note.last));
        }
        if note.old {
            text.push_str(&format!(" · {}", t!("git-find-old")));
        }
    }
    if note.unstaged {
        text.push_str(&format!(" · {}", t!("git-note-unstaged")));
    }
    text
}

impl CombinedTab {
    pub(crate) fn branch_notes(&self) -> Option<&[ReviewComment]> {
        (!self.review.root.as_os_str().is_empty()).then_some(&self.review.comments)
    }

    pub(crate) fn note_button(&self, section: &Section) -> String {
        if let Body::Ready(view) = &section.body
            && view.read_selection.is_some()
        {
            return t!("git-note-add").to_owned();
        }
        let count = self
            .review
            .comments
            .iter()
            .filter(|n| self.concerns(n, section))
            .count();
        if count == 0 {
            t!("git-review-note").to_owned()
        } else {
            format!("{} {count}", t!("git-review-note"))
        }
    }

    fn concerns(&self, n: &ReviewComment, s: &Section) -> bool {
        side_path(s, n.old).strip_prefix(&self.review.root).ok() == Some(&n.path)
            && n.unstaged == (s.kind == DiffKind::Unstaged)
    }

    pub(crate) fn review_note(&self, section: &Section) -> Option<&str> {
        self.branch_notes()?
            .iter()
            .find(|n| self.concerns(n, section))
            .map(|n| n.text.as_str())
    }

    fn comment_version(&self, section: &Section, old: bool) -> String {
        if old
            && self.branch.is_some()
            && let Some(c) = self.source.commit()
        {
            return c.parent.clone().unwrap_or_default();
        }
        section.version.clone().unwrap_or_default()
    }

    fn anchor(&self, i: usize) -> Option<ReviewComment> {
        let s = self.sections.get(i)?;
        let mut draft = ReviewComment {
            unstaged: s.kind == DiffKind::Unstaged,
            commit: self
                .source
                .commit()
                .map(|c| c.oid.clone())
                .or_else(|| self.oid.clone())
                .unwrap_or_default(),
            ..Default::default()
        };
        if let Body::Ready(view) = &s.body
            && let Some(selection) = view.read_selection
        {
            let (a, b) = selection.range;
            let text = &view.side(selection.side).text;
            if a.max(b) > text.len_chars() {
                return None;
            }
            draft.old = selection.side == LEFT;
            if draft.old
                && let Some(parent) = self.source.commit().and_then(|c| c.parent.as_ref())
            {
                draft.commit.clone_from(parent);
            }
            draft.first = text.char_to_line(a.min(b)) + 1;
            draft.last = text.char_to_line(a.max(b).saturating_sub(1).max(a.min(b))) + 1;
        }
        let path = side_path(s, draft.old)
            .strip_prefix(&self.review.root)
            .ok()?;
        path.to_str()?;
        draft.path = path.to_owned();
        draft.version = self.comment_version(s, draft.old);
        Some(draft)
    }

    fn locate(&self, note: &ReviewComment) -> Option<(usize, bool)> {
        let (i, s) = self
            .sections
            .iter()
            .enumerate()
            .find(|(_, s)| self.concerns(note, s))?;
        let exact = !s.stale
            && !s.running
            && s.reviewable()
            && !note.version.is_empty()
            && self.comment_version(s, note.old) == note.version;
        Some((i, exact))
    }

    fn description(&self, note: &ReviewComment) -> String {
        let mut text = comment_location(note);
        match self.locate(note) {
            Some((_, true)) => (),
            Some(_) => text.push_str(&format!(" · {}", t!("git-note-stale"))),
            None => text.push_str(&format!(" · {}", t!("git-note-outside"))),
        }
        text
    }

    fn feedback(&self, selected: &[bool]) -> Option<String> {
        use std::fmt::Write;
        let mut text = format!("## {}\n", t!("git-note-feedback"));
        for (note, yes) in self.review.comments.iter().zip(selected) {
            if !yes {
                continue;
            }
            let title = self.description(note);
            // 路径可能含 Markdown 链接、HTML 或反引号，按原文输出。
            let fence = "`".repeat(title.split(|c| c != '`').map(str::len).max().unwrap_or(0) + 1);
            let _ = writeln!(
                text,
                "\n### [{}] {fence} {title} {fence}\n",
                label(note.state)
            );
            if !note.commit.is_empty() {
                let _ = writeln!(text, "`{}`\n", note.commit);
            }
            let _ = writeln!(text, "{}", note.text);
            if text.len() > 1 << 20 {
                return None;
            }
        }
        Some(text)
    }
}

impl App {
    pub(super) fn open_review_note(&mut self, i: usize) {
        let Some(tab) = self.combined_tab().filter(|t| t.branch_notes().is_some()) else {
            return;
        };
        let Some(mut note) = tab.anchor(i) else {
            return;
        };
        // 未选择行时再次点击文件批注仍可直接编辑。选择行始终追加，允许在同一行提出多个问题。
        let mut index = None;
        if note.first == 0
            && let Some((at, existing)) =
                tab.review.comments.iter().enumerate().find(|(_, c)| {
                    c.first == 0 && c.path == note.path && c.unstaged == note.unstaged
                })
        {
            index = Some(at);
            note = existing.clone();
        }
        self.edit_review_note(index, note);
    }

    fn edit_review_note(&mut self, index: Option<usize>, draft: ReviewComment) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        if index.is_none() && tab.review.comments.len() >= ReviewComment::LIMIT {
            self.flash(t!("git-note-limit"));
            return;
        }
        let mut field = crate::app::TextField::default();
        field.set_text(&draft.text);
        self.open_prompt(
            crate::app::PromptKind::ReviewNote {
                review_id: tab.review_id,
                index,
                draft: Box::new(draft),
            },
            field,
        );
    }

    pub(in crate::app) fn save_review_note(
        &mut self,
        review_id: usize,
        index: Option<usize>,
        mut draft: ReviewComment,
        input: &str,
    ) {
        let Some(tab) = self
            .git
            .combined
            .as_mut()
            .filter(|t| t.review_id == review_id)
        else {
            return;
        };
        let text = input.trim();
        let notes = &mut tab.review.comments;
        match index {
            Some(i) if notes.get(i) != Some(&draft) => return,
            Some(i) if text.is_empty() => {
                notes.remove(i);
            }
            Some(i) => notes[i].text = text.to_owned(),
            None if text.is_empty() => return,
            None => {
                draft.text = text.to_owned();
                notes.push(draft);
            }
        }
        self.remember_session();
        self.request_redraw();
    }

    fn reveal_review_note(&mut self, note: &ReviewComment) {
        self.finish_combined_fold(true);
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let Some((i, exact)) = tab.locate(note) else {
            self.flash(t!("git-note-outside"));
            return;
        };
        if exact
            && note.first > 0
            && let Body::Ready(v) = &tab.sections[i].body
        {
            let side = if note.old { LEFT } else { RIGHT };
            let text = &v.side(side).text;
            if note.last <= text.len_lines() {
                let range = (
                    text.line_to_char(note.first - 1),
                    text.line_to_char(note.last),
                );
                self.reveal_combined_selection(i, side, range);
                return;
            }
        }
        self.set_combined_scroll(self.combined_heads()[i]);
        if !exact {
            self.flash(t!("git-note-stale"));
        }
    }

    pub(super) fn review_notes(&mut self) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let review_id = tab.review_id;
        let mut names = vec![t!("git-note-copy").to_owned()];
        let notes = tab.review.comments.clone();
        names.extend(
            notes
                .iter()
                .map(|n| format!("[{}] {} · {}", label(n.state), tab.description(n), n.text)),
        );
        self.choose_titles(names, move |app, i| {
            let Some(_) = app
                .combined_tab()
                .filter(|t| t.review_id == review_id && t.review.comments == notes)
            else {
                return;
            };
            if i == 0 {
                app.select_feedback(
                    notes
                        .iter()
                        .map(|n| n.state != ReviewState::Resolved)
                        .collect(),
                );
            } else {
                app.review_note_menu(i - 1, notes[i - 1].clone());
            }
        });
    }

    fn review_note_menu(&mut self, i: usize, note: ReviewComment) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let review_id = tab.review_id;
        let mut choices = vec![
            (MenuLabel::plain(t!("git-note-jump")), None),
            (MenuLabel::plain(t!("git-note-edit")), None),
        ];
        choices.extend(
            STATES
                .iter()
                .map(|s| (MenuLabel::plain(label(*s)), Some(*s == note.state))),
        );
        self.show_choices(choices, move |app, k| {
            let Some(tab) =
                app.git.combined.as_mut().filter(|t| {
                    t.review_id == review_id && t.review.comments.get(i) == Some(&note)
                })
            else {
                return;
            };
            match k {
                0 => app.reveal_review_note(&note),
                1 => app.edit_review_note(Some(i), note.clone()),
                _ => {
                    tab.review.comments[i].state = STATES[k - 2];
                    app.remember_session();
                    app.review_notes();
                }
            }
        });
    }

    fn select_feedback(&mut self, selected: Vec<bool>) {
        let Some(tab) = self.combined_tab() else {
            return;
        };
        let notes = tab.review.comments.clone();
        let review_id = tab.review_id;
        let preview = tab.feedback(&selected);
        let mut choices = vec![(
            MenuLabel {
                title: t!(
                    "git-note-copy-selected",
                    count = selected.iter().filter(|x| **x).count()
                ),
                subtitle: None,
                tooltip: preview.clone(),
            },
            None,
        )];
        choices.extend(notes.iter().zip(&selected).map(|(note, &yes)| {
            let title = format!("{} · {}", tab.description(note), note.text);
            (MenuLabel::plain(&title), Some(yes))
        }));
        self.show_choices(choices, move |app, i| {
            let Some(tab) = app
                .combined_tab()
                .filter(|t| t.review_id == review_id && t.review.comments == notes)
            else {
                return;
            };
            if i > 0 {
                let mut updated = selected.clone();
                updated[i - 1] = !updated[i - 1];
                app.select_feedback(updated);
            } else if !selected.contains(&true) {
                app.flash(t!("git-note-select-first"));
            } else if let Some(text) = tab.feedback(&selected) {
                app.set_clipboard(text, false);
                app.flash(t!("git-note-copied"));
            } else {
                app.flash(t!("git-note-too-large"));
            }
        });
    }
}
