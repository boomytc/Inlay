//! 标题导航、同级章节交换、写作统计。章节按预览解析的顶层标题划分，代码块中的井号不算标题。
use super::*;
use crate::app::AlertButton;
use inlay_core::{Change, EditKind, Selection, Transaction};
use ropey::Rope;

struct Heading {
    line: usize,
    level: u8,
    title: String,
    anchor: String,
}

fn headings(text: &Rope) -> Vec<Heading> {
    let parsed = markdown::parse(&text.to_string());
    parsed
        .blocks
        .iter()
        .zip(parsed.heading_keys())
        .zip(parsed.lines)
        .filter_map(|((block, key), line)| {
            let markdown::Block::Heading(level, title) = block else {
                return None;
            };
            Some(Heading {
                line,
                level: *level,
                title: title.text.trim().to_owned(),
                anchor: key?,
            })
        })
        .collect()
}

fn current(items: &[Heading], line: usize) -> Option<usize> {
    items.partition_point(|h| h.line <= line).checked_sub(1)
}

/// 交换一个标题及其全部下级内容和相邻同级章节。分隔空行与文末换行保留在原位置。
fn swap(text: &Rope, items: &[Heading], line: usize, down: bool) -> Option<(Change, usize)> {
    let i = current(items, line)?;
    let level = items[i].level;
    let previous = |i: usize| (0..i).rev().find(|&n| items[n].level <= level);
    let next = |i: usize| (i + 1..items.len()).find(|&n| items[n].level <= level);
    let (a, b) = if down {
        (i, next(i)?)
    } else {
        (previous(i)?, i)
    };
    if items[a].level != items[b].level {
        return None;
    }
    let start = text.line_to_char(items[a].line);
    let mid = text.line_to_char(items[b].line);
    let end = next(b).map_or(text.len_chars(), |n| text.line_to_char(items[n].line));
    let first = text.slice(start..mid).to_string();
    let second = text.slice(mid..end).to_string();
    let x = first.trim_end_matches(['\r', '\n']);
    let y = second.trim_end_matches(['\r', '\n']);
    let sep = &first[x.len()..];
    let tail = &second[y.len()..];
    let inserted = format!("{y}{sep}{x}{tail}");
    let caret = if down {
        start + y.chars().count() + sep.chars().count()
    } else {
        start
    };
    Some((
        Change {
            start,
            removed: first + &second,
            inserted,
        },
        caret,
    ))
}

pub(crate) fn reading_time(words: usize) -> String {
    t!("writing-time", minutes = words.div_ceil(250))
}

impl App {
    pub(in crate::app) fn heading_nav(&mut self) {
        let Some(doc) = self.editor.active() else {
            return;
        };
        let Some(text) = doc.text().rope().cloned() else {
            return;
        };
        let (id, revision) = (doc.id, doc.revision);
        self.prepare(
            move || headings(&text),
            move |app, items| {
                let Some(doc) = app
                    .editor
                    .active()
                    .filter(|d| d.id == id && d.revision == revision)
                else {
                    return;
                };
                if items.is_empty() {
                    app.flash(t!("writing-empty"));
                    return;
                }
                let selected = current(&items, doc.text().line_of(doc.selection.head));
                let rows = items
                    .iter()
                    .enumerate()
                    .map(|(i, h)| {
                        let title = format!(
                            "{}H{}  {}  ·  {}",
                            "　".repeat(usize::from(h.level - 1)),
                            h.level,
                            h.title,
                            h.line + 1
                        );
                        (
                            crate::app::input::context_menu::MenuLabel::plain(&title),
                            Some(Some(i) == selected),
                        )
                    })
                    .collect();
                app.show_choices(rows, move |app, i| {
                    if !app
                        .editor
                        .active()
                        .is_some_and(|d| d.id == id && d.revision == revision)
                    {
                        app.flash(t!("writing-changed"));
                        return;
                    }
                    let h = &items[i];
                    app.jump_to(h.line, 0, 0);
                    if app.markdown_live() && !h.anchor.is_empty() {
                        app.open_link(&format!("#{}", h.anchor));
                    }
                });
            },
        );
    }

    pub(in crate::app) fn section_up(&mut self) {
        self.move_chapter(false);
    }
    pub(in crate::app) fn section_down(&mut self) {
        self.move_chapter(true);
    }
    fn move_chapter(&mut self, down: bool) {
        let Some(doc) = self.editor.active() else {
            return;
        };
        let Some(text) = doc.text().rope().cloned() else {
            return;
        };
        let (id, revision, selection) = (doc.id, doc.revision, doc.selection);
        let line = text.char_to_line(selection.head);
        self.prepare(
            move || swap(&text, &headings(&text), line, down),
            move |app, result| {
                let Some(doc) = app.editor.active_mut().filter(|d| {
                    d.id == id
                        && d.revision == revision
                        && d.selection == selection
                        && !d.in_provisional()
                }) else {
                    app.flash(t!("writing-changed"));
                    return;
                };
                if let Some(reason) = doc.readonly_reason() {
                    app.flash(reason);
                    return;
                }
                let Some((change, caret)) = result else {
                    app.flash(t!("writing-no-peer"));
                    return;
                };
                doc.apply(Transaction::new(
                    vec![change],
                    selection,
                    Selection::point(caret),
                    EditKind::Other,
                ));
                let line = doc.text().line_of(caret);
                app.lsp_documents_changed();
                app.jump_to(line, 0, 0);
                app.relayout();
                app.request_redraw();
            },
        );
    }

    pub(in crate::app) fn writing_stats(&mut self) {
        let Some(doc) = self.editor.active() else {
            return;
        };
        let Some(text) = doc.text().rope().cloned() else {
            return;
        };
        let (id, revision, selection) = (doc.id, doc.revision, doc.selection);
        self.prepare(
            move || {
                let words = markdown::words::count(text.chunks());
                let mut detail = format!(
                    "{}\n{}",
                    t!(
                        "writing-stats",
                        words = words,
                        chars = text.len_chars(),
                        lines = text.len_lines(),
                        headings = headings(&text).len()
                    ),
                    reading_time(words)
                );
                if !selection.is_empty() {
                    let selected = text.slice(selection.from()..selection.to());
                    let words = markdown::words::count(selected.chunks());
                    detail.push_str(&format!(
                        "\n\n{}\n{}",
                        t!(
                            "writing-selected",
                            words = words,
                            chars = selected.len_chars()
                        ),
                        reading_time(words)
                    ));
                }
                detail.push_str(&format!("\n\n{}", t!("writing-rate")));
                detail
            },
            move |app, detail| {
                if app.editor.active().is_some_and(|d| {
                    d.id == id && d.revision == revision && d.selection == selection
                }) {
                    app.show_alert(
                        t!("cmd-writing-stats"),
                        &detail,
                        vec![AlertButton::cancel(t!("common-close"))],
                        None,
                        |_, _| None,
                    );
                }
            },
        );
    }
}
