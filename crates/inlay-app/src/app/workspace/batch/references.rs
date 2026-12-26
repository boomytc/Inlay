//! 文件树操作成功之后，按移动前后的路径推导引用改动；只提交给批量审阅，不写盘。
use super::*;
use crate::app::preview::markdown::percent_decode;
use inlay_backend::fs;
use inlay_core::Change;
use inlay_editor::FileIndex;
use inlay_syntax::{Highlighter, TokenKind};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Component, Path};
use std::sync::{Arc, Weak};

type Move = (PathBuf, PathBuf);
type Buffers = HashMap<PathBuf, (DocumentId, u64, Rope)>;

fn relocated(path: &Path, moves: &[Move], backwards: bool) -> PathBuf {
    let mut at = path.to_owned();
    for i in 0..moves.len() {
        let (from, to) = if backwards {
            let (to, from) = &moves[moves.len() - i - 1];
            (from, to)
        } else {
            (&moves[i].0, &moves[i].1)
        };
        if let Ok(rest) = at.strip_prefix(from) {
            at = if rest.as_os_str().is_empty() {
                to.clone()
            } else {
                to.join(rest)
            };
        }
    }
    at
}

/// 不使用 canonicalize，旧位置下的文件已不在磁盘。
fn resolve(dir: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['\\', ':', '\0']) {
        return None;
    }
    let mut path = dir.to_owned();
    for component in Path::new(name).components() {
        match component {
            Component::Normal(s) => path.push(s),
            Component::CurDir => {}
            Component::ParentDir => {
                if !path.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(path)
}

fn relative(dir: &Path, path: &Path, prefix: bool) -> Option<String> {
    let common = dir.ancestors().find(|p| path.starts_with(p))?;
    if common.as_os_str().is_empty() {
        return None;
    }
    let up = dir.strip_prefix(common).ok()?.components().count();
    let mut result = "../".repeat(up);
    if up == 0 && prefix {
        result.push_str("./");
    }
    let down = path.strip_prefix(common).ok()?.to_str()?;
    if down.contains('\\') && !cfg!(windows) {
        return None;
    }
    result.push_str(&down.replace('\\', "/"));
    Some(if result.is_empty() {
        ".".into()
    } else {
        result
    })
}

fn escape_url(path: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for c in path.chars() {
        if c.is_ascii() && !c.is_ascii_alphanumeric() && !"-._~/".contains(c) {
            let _ = write!(encoded, "%{:02X}", c as u8);
        } else {
            encoded.push(c);
        }
    }
    encoded
}

const SCRIPTS: &[&str] = &["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts"];

fn script(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| SCRIPTS.contains(&s))
}

/// 静态相对导入。只接受词法分析确认的字符串和 import/export 语句，跳过注释、模板和动态表达式。
fn imports(path: &Path, text: &Rope) -> Vec<Range<usize>> {
    let mut syntax = Highlighter::new(inlay_syntax::detect(&inlay_editor::display_name(path)));
    let mut tokens = Vec::new();
    let mut ranges = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut chars = line.chars().skip_while(|c| c.is_whitespace());
        if !matches!(chars.next(), Some('i' | 'e'))
            || line.len_chars() > inlay_syntax::MAX_LINE_CHARS
        {
            continue;
        }
        let buf = line.to_string();
        let stmt = buf.trim_start();
        if !matches!(stmt.split_whitespace().next(), Some("import" | "export")) {
            continue;
        }
        let Some(quote) = stmt.find(['\'', '"']) else {
            continue;
        };
        let before = stmt[..quote].trim_end();
        if before != "import" && !before.ends_with(" from") {
            continue;
        }
        let start = buf.len() - stmt.len() + quote;
        let after = &buf[start + 1..];
        let Some(end) = after.find(buf.as_bytes()[start] as char) else {
            continue;
        };
        let value = &after[..end];
        if !(value.starts_with("./") || value.starts_with("../")) || value.contains('\\') {
            continue;
        }
        syntax.code_tokens(text, n, &mut tokens);
        let col = buf[..start].chars().count();
        let first = buf.len() - stmt.len();
        let first = buf[..first].chars().count();
        if !tokens
            .iter()
            .any(|t| t.kind == TokenKind::Keyword && t.start == first)
            || !tokens.iter().any(|t| {
                t.kind == TokenKind::String
                    && t.start == col
                    && t.end == col + value.chars().count() + 2
            })
        {
            continue;
        }
        let begin = text.line_to_byte(n) + start + 1;
        ranges.push(begin..begin + end);
    }
    ranges
}

struct Locations<'a> {
    moves: &'a [Move],
    files: HashSet<PathBuf>,
}

impl Locations<'_> {
    /// 无后缀的相对导入仅在移动前后都能唯一解析时改写。
    fn target(&self, path: &Path, before: bool, code: bool) -> Option<PathBuf> {
        let exists = |p: &Path| {
            if before {
                let new = relocated(p, self.moves, false);
                self.files.contains(&new) && relocated(&new, self.moves, true) == p
            } else {
                self.files.contains(p)
            }
        };
        if exists(path) {
            return Some(path.to_owned());
        }
        if !code || path.extension().is_some() {
            return None;
        }
        let mut candidates = SCRIPTS
            .iter()
            .map(|ext| path.with_extension(ext))
            .filter(|p| exists(p));
        let target = candidates.next()?;
        candidates.next().is_none().then_some(target)
    }

    fn rewrite(&self, url: &str, old_dir: &Path, dir: &Path, code: bool) -> Option<String> {
        let address = url.split(['#', '?']).next()?;
        let name = if code {
            address.to_owned()
        } else {
            percent_decode(address)
        };
        let path = resolve(old_dir, &name)?;
        let old = self.target(&path, true, code)?;
        let new = relocated(&old, self.moves, false);
        if old == new && old_dir == dir {
            return None;
        }
        if self.target(&resolve(dir, &name)?, false, code).as_ref() == Some(&new) {
            return None;
        }
        let shown = if code && path != old && new.extension() == old.extension() {
            let short = new.with_extension("");
            if self.target(&short, false, true).as_ref() == Some(&new) {
                short
            } else {
                new
            }
        } else {
            new
        };
        let rel = relative(dir, &shown, code || name.starts_with("./"))?;
        let mut out = if code {
            if rel.contains(['\'', '"', '\r', '\n', '#', '?']) {
                return None;
            }
            rel
        } else {
            escape_url(&rel)
        };
        out.push_str(&url[address.len()..]);
        (out != url).then_some(out)
    }

    fn changes(
        &self,
        path: &Path,
        text: &Rope,
        code: bool,
        remaining: &mut usize,
    ) -> Option<Vec<Change>> {
        *remaining = remaining.checked_sub(text.len_bytes())?;
        let before = relocated(path, self.moves, true);
        let (Some(old_dir), Some(dir)) = (before.parent(), path.parent()) else {
            return Some(Vec::new());
        };
        let source = text.to_string();
        let ranges = if code {
            if !source.contains("./") {
                return Some(Vec::new());
            }
            imports(path, text)
        } else {
            inlay_preview::markdown::destination_ranges(&source)
        };
        let mut edits = Vec::new();
        for range in ranges.into_iter().rev() {
            let removed = source.get(range.clone())?;
            let Some(inserted) = self.rewrite(removed, old_dir, dir, code) else {
                continue;
            };
            // 同一短链接可能出现很多次，移入深目录后在分配整批替换文本前就要检查预算。
            *remaining = remaining.checked_sub(removed.len() + inserted.len())?;
            edits.push(Change {
                start: text.byte_to_char(range.start),
                removed: removed.to_owned(),
                inserted,
            });
        }
        Some(edits)
    }
}

#[derive(Default)]
struct Proposal {
    open: Vec<OpenEdit>,
    loaded: Vec<(PathBuf, inlay_editor::Opened, Vec<Change>)>,
    skipped: bool,
}

fn scan(
    root: &Path,
    extra: &[PathBuf],
    moves: &[Move],
    buffers: Buffers,
    live: Weak<()>,
) -> Proposal {
    let mut result = Proposal::default();
    if live.strong_count() == 0 {
        return result;
    }
    let index = FileIndex::collect_now_with(root, extra);
    result.skipped = index.failed();
    let locations = Locations {
        moves,
        files: (0..index.len()).filter_map(|i| index.absolute(i)).collect(),
    };
    let code_moves = moves
        .iter()
        .any(|(old, new)| script(old) || script(new) || fs::is_dir(new));
    // 静态导入还可引用 CSS、JSON 等资源。非脚本移动时先检查 Markdown，保留其预算优先级。
    let mut docs = locations
        .files
        .iter()
        .filter_map(|path| {
            let code = script(path);
            (code || inlay_syntax::detect(&inlay_editor::display_name(path)).id == "markdown")
                .then_some((code && !code_moves, path))
        })
        .collect::<Vec<_>>();
    docs.sort_unstable();
    let mut remaining = MAX_REVIEW;
    for (_, path) in docs {
        if live.strong_count() == 0 {
            break;
        }
        let open = buffers.get(path);
        let loaded = if open.is_none() {
            if !fs::symlink_metadata(path)
                .is_ok_and(|m| m.is_file() && m.len <= inlay_editor::LARGE_FILE)
            {
                result.skipped = true;
                continue;
            }
            Some(Document::read_any(path))
        } else {
            None
        };
        let Some(text) = open
            .map(|o| &o.2)
            .or_else(|| loaded.as_ref()?.editable_rope())
        else {
            result.skipped = true;
            continue;
        };
        let Some(changes) = locations.changes(path, text, script(path), &mut remaining) else {
            result.skipped = true;
            break;
        };
        if changes.is_empty() {
            continue;
        }
        if let Some((id, revision, _)) = open {
            result.open.push(OpenEdit {
                id: *id,
                revision: *revision,
                changes,
            });
        } else if let Some(opened) = loaded {
            result.loaded.push((path.clone(), opened, changes));
        }
    }
    result
}

impl App {
    pub(in crate::app) fn review_moved_references(
        &mut self,
        mut moves: Vec<Move>,
        mut server: Option<Prepared>,
    ) {
        let Some(workspace) = self.editor.workspace.as_ref() else {
            return;
        };
        moves.retain(|(old, new)| {
            old != new && workspace.folder_of(old).is_some() && workspace.folder_of(new).is_some()
        });
        if moves.is_empty() || self.editor.all_locked() || self.panels.batch.applying {
            return;
        }
        let Some(root) = self
            .editor
            .root()
            .filter(|p| !inlay_backend::is_remote(p))
            .map(PathBuf::from)
        else {
            return;
        };
        if self.panels.batch.review.is_some() {
            if self.panels.batch.moves.is_empty() {
                self.flash(t!("writing-move-busy"));
                return;
            }
            let prior = std::mem::take(&mut self.panels.batch.moves);
            self.dismiss_batch();
            self.panels.batch.moves = prior;
        }
        if let Some(edits) = &mut server {
            edits.open.retain(|e| !e.changes.is_empty());
            edits.loaded.retain(|e| !e.changes.is_empty());
            // 本地移动前已经校验过版本。同步的 moved_to 按新路径重选语言，
            // 即使正文相同也会更新 revision；以此时的版本校验后续后台扫描。
            for file in &mut edits.open {
                if let Some(doc) = self.editor.document(file.id)
                    && doc
                        .path
                        .as_ref()
                        .is_some_and(|path| moves.iter().any(|(_, new)| path.starts_with(new)))
                {
                    file.revision = doc.revision;
                }
            }
            for file in &mut edits.loaded {
                file.path = relocated(&file.path, &moves, false);
            }
        }
        let extra = self.extra_folders();
        let batch = &mut self.panels.batch;
        batch.moves.extend(moves);
        let moves = batch.moves.clone();
        batch.ticket += 1;
        let ticket = batch.ticket;
        let live = Arc::downgrade(batch.move_scan.insert(Arc::new(())));
        let buffers = self
            .editor
            .documents
            .iter()
            .filter_map(|doc| {
                Some((
                    doc.path.clone()?,
                    (doc.id, doc.revision, doc.text().rope()?.clone()),
                ))
            })
            .collect();
        let (folder, folders) = (root.clone(), extra.clone());
        self.prepare(
            move || scan(&folder, &folders, &moves, buffers, live),
            move |app, mut proposal| {
                if app.panels.batch.ticket != ticket {
                    return;
                }
                app.panels.batch.move_scan = None;
                let pending = std::mem::take(&mut app.panels.batch.moves);
                if app.editor.root() != Some(&root) || app.extra_folders() != extra {
                    return;
                }
                if proposal.skipped {
                    app.notify(NoticeKind::Warning, t!("writing-move-partial").to_owned());
                }
                let mut loaded = Vec::new();
                if let Some(edits) = server {
                    // 同一文件仅采用一份编辑，避免静态相对导入与服务器重复改写原位置。
                    if edits.open.iter().any(|e| {
                        app.editor
                            .document(e.id)
                            .is_none_or(|d| d.revision != e.revision || d.is_dirty())
                    }) || edits.loaded.iter().any(|e| {
                        app.result_document(&e.path).is_some()
                            || app.replacement_blocked(&e.path).is_some()
                    }) {
                        app.flash(t!("batch-changed"));
                        return;
                    }
                    proposal
                        .open
                        .retain(|local| !edits.open.iter().any(|e| e.id == local.id));
                    proposal
                        .loaded
                        .retain(|(path, _, _)| !edits.loaded.iter().any(|e| e.path == *path));
                    proposal.open.extend(edits.open);
                    loaded = edits.loaded;
                }
                if proposal.open.is_empty() && proposal.loaded.is_empty() && loaded.is_empty() {
                    return;
                }
                for (path, opened, changes) in proposal.loaded {
                    if app.replacement_blocked(&path).is_some()
                        || app.result_document(&path).is_some()
                    {
                        app.flash(t!("batch-changed"));
                        return;
                    }
                    loaded.push(LoadedEdit {
                        id: app.editor.allocate_id(),
                        path,
                        opened,
                        changes,
                    });
                }
                let changes = Prepared {
                    open: proposal.open,
                    loaded,
                };
                app.start_review(changes, None, pending);
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_references_preserve_anchors_ignore_ambiguous_and_avoid_spurious_changes() {
        let root = std::env::temp_dir().join("references");
        let dir = root.join("docs");
        let old = root.join("guide");
        let moves = vec![(old.clone(), dir.clone())];
        let locations = Locations {
            moves: &moves,
            files: ["docs/a b.md", "docs/lib.js", "docs/lib.ts", "index.md"]
                .iter()
                .map(|p| root.join(p))
                .collect(),
        };
        let edits = |url: &str| locations.rewrite(url, &root, &root, false);
        assert_eq!(
            edits("./guide/a%20b.md?q#A"),
            Some("./docs/a%20b.md?q#A".into())
        );
        for url in [
            "#A",
            "/guide/a%20b.md",
            "https://host/guide/a%20b.md",
            "//host/x",
            "data:image/png;base64,xxx",
            "guide/missing.md",
        ] {
            assert!(edits(url).is_none(), "{url}");
        }
        assert_eq!(locations.rewrite("a%20b.md", &old, &dir, false), None);
        assert_eq!(locations.rewrite("./guide/lib", &root, &root, true), None);
        let source = Rope::from_str("[a](guide/a%20b.md) [b](guide/a%20b.md)");
        let mut budget = source.len_bytes() + "guide/a%20b.md".len() + "docs/a%20b.md".len();
        assert!(
            locations
                .changes(&root.join("index.md"), &source, false, &mut budget)
                .is_none()
        );
        assert_eq!(budget, 0);
        assert_eq!(
            locations
                .rewrite("./guide/lib.ts", &root, &root, true)
                .as_deref(),
            Some("./docs/lib.ts")
        );
    }
}
