//! 工作区 Markdown 引用检查。只使用文件后端，无网络探测或外部应用调用。
use super::*;
use crate::app::NoticeKind;
use crate::app::input::context_menu::MenuLabel;
use inlay_backend::fs;
use inlay_editor::{Document, FileIndex};
use inlay_preview::markdown::syntax::WIKI;
use links::Broken;
use ropey::Rope;

const MAX_ISSUES: usize = 500;

struct Issue {
    doc: PathBuf,
    line: usize,
    col: usize,
    snippet: String,
    url: String,
    reason: Broken,
}

#[derive(Default)]
struct Report {
    files: usize,
    skipped: usize,
    partial: bool,
    issues: Vec<Issue>,
}

fn is_markdown(path: &Path) -> bool {
    inlay_syntax::detect(&inlay_editor::display_name(path)).id == "markdown"
}

fn normalized(path: &Path) -> PathBuf {
    inlay_config::files::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

fn inspect(root: &Path, extra: &[PathBuf], dirty: Vec<(PathBuf, Rope)>) -> Report {
    let index = FileIndex::collect_now_with(root, extra);
    let dirty: HashMap<_, _> = dirty
        .into_iter()
        .map(|(p, text)| (normalized(&p), text))
        .collect();
    let mut report = Report {
        partial: index.failed(),
        ..Default::default()
    };
    let mut headings = HashMap::<PathBuf, HashSet<String>>::new();
    let mut references = Vec::new();
    // 跨文档检查要保留引用和标题直至第二遍。按源文件总量与引用数双重限流。
    let mut remaining = 256_usize << 20;
    // 先收集标题，再检查跨文档锚点。索引范围外的文件只判断是否存在。
    for path in (0..index.len())
        .filter_map(|i| index.absolute(i))
        .filter(|p| is_markdown(p))
    {
        let key = normalized(&path);
        let text = dirty.get(&key).cloned().or_else(|| {
            if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len <= inlay_editor::LARGE_FILE)
            {
                return None;
            }
            Document::read_any(&path).editable_rope().cloned()
        });
        let Some(text) = text else {
            report.skipped += 1;
            continue;
        };
        let Some(left) = remaining.checked_sub(text.len_bytes()) else {
            report.partial = true;
            break;
        };
        remaining = left;
        let source = text.to_string();
        let parsed = markdown::parse(&source);
        headings.insert(key, parsed.heading_keys().into_iter().flatten().collect());
        report.files += 1;
        for (span, url) in markdown::source_links(&source) {
            if url.is_empty()
                || url.starts_with("//")
                || url.starts_with("data:")
                || url.starts_with("mailto:")
                || (url.contains("://") && !url.starts_with("file://"))
            {
                continue;
            }
            if !url.starts_with(WIKI)
                && !url.starts_with("file://")
                && url.split_once(':').is_some_and(|(scheme, _)| {
                    scheme.len() > 1
                        && scheme
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
                })
            {
                continue;
            }
            if references.len() >= inlay_editor::MAX_RESULTS {
                report.partial = true;
                break;
            }
            let start = text.byte_to_char(span.start);
            let line = text.char_to_line(start);
            let col = start - text.line_to_char(line);
            let snippet = source[span]
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(128)
                .collect::<String>();
            references.push((path.clone(), line, col, snippet, url));
        }
    }
    let mut known = HashMap::new();
    for (doc, line, col, snippet, url) in references {
        let wiki = url.strip_prefix(WIKI);
        let address = wiki.unwrap_or(&url);
        let anchor = address
            .split_once('#')
            .map(|(_, s)| percent_decode(s).to_lowercase());
        let target = if let Some(name) = wiki {
            links::resolve_wiki(&index, Some(&doc), name, |path| fs::is_file(path))
        } else if address.starts_with('#') {
            Some(doc.clone())
        } else {
            local_target(&doc, address)
        };
        let reason = match target {
            None if wiki.is_none() => continue,
            None => Broken::File,
            Some(path) => {
                let key = known
                    .entry(path.clone())
                    .or_insert_with(|| fs::exists(&path).then(|| normalized(&path)));
                match key {
                    None => Broken::File,
                    Some(key)
                        if anchor.as_ref().is_some_and(|a| {
                            !a.is_empty()
                                && !a.starts_with("fn-")
                                && !a.starts_with("fnref-")
                                && headings.get(key).is_some_and(|keys| !keys.contains(a))
                        }) =>
                    {
                        Broken::Heading
                    }
                    _ => continue,
                }
            }
        };
        if report.issues.len() == MAX_ISSUES {
            report.partial = true;
            break;
        }
        report.issues.push(Issue {
            doc,
            line,
            col,
            snippet,
            url: address.chars().take(180).collect(),
            reason,
        });
    }
    report
}

impl App {
    pub(in crate::app) fn audit_links(&mut self) {
        let Some(root) = self.editor.root().map(Path::to_owned) else {
            self.flash(t!("writing-check-root"));
            return;
        };
        self.preview.markdown.audit_ticket += 1;
        let ticket = self.preview.markdown.audit_ticket;
        let extra = self.extra_folders();
        let (folder, folders) = (root.clone(), extra.clone());
        let dirty = self.dirty_ropes();
        self.flash(t!("writing-scan"));
        self.prepare(
            move || inspect(&folder, &folders, dirty),
            move |app, report| {
                if ticket != app.preview.markdown.audit_ticket
                    || app.editor.root() != Some(&root)
                    || extra != app.extra_folders()
                {
                    return;
                }
                app.checks.markdown = report
                    .issues
                    .iter()
                    .map(|i| {
                        crate::app::checks::issue(
                            i.doc.clone(),
                            i.line,
                            i.col,
                            format!("{} · {}", i.reason.reason(), i.url),
                            inlay_lsp::Severity::Warning,
                        )
                    })
                    .collect();
                app.checks.dirty = true;
                let summary = t!(
                    "writing-check-done",
                    files = report.files,
                    count = report.issues.len(),
                    skipped = report.skipped
                );
                if report.partial {
                    app.notify(
                        NoticeKind::Warning,
                        format!("{} {}", summary, t!("writing-check-partial")),
                    );
                } else {
                    app.flash(summary);
                }
                let rows = report
                    .issues
                    .iter()
                    .map(|issue| {
                        let title = app
                            .relative_path(&issue.doc)
                            .unwrap_or_else(|| inlay_editor::display_path(&issue.doc, None));
                        let label = MenuLabel {
                            title: format!("{title}  ·  {}:{}", issue.line + 1, issue.col + 1),
                            subtitle: Some(format!("{}  ·  {}", issue.reason.reason(), issue.url)),
                            tooltip: Some(issue.snippet.clone()),
                        };
                        (label, None)
                    })
                    .collect();
                app.show_choices(rows, move |app, i| {
                    let item = &report.issues[i];
                    let (line, col, snippet) = (item.line, item.col, item.snippet.clone());
                    app.open_path_then(&item.doc, move |app| {
                        let Some(text) = app.editor.active().and_then(|d| d.text().rope()) else {
                            return;
                        };
                        let len = snippet.chars().count();
                        if line >= text.len_lines()
                            || !text
                                .line(line)
                                .chars()
                                .skip(col)
                                .take(len)
                                .eq(snippet.chars())
                        {
                            app.flash(t!("writing-changed"));
                            return;
                        }
                        if app.markdown_live() {
                            app.set_preview_mode(PreviewMode::Source);
                        }
                        app.jump_to(line, col, len);
                    });
                });
            },
        );
    }
}
