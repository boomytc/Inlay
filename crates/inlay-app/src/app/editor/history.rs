//! 保存时的本地文本历史。只记录小型本机文件，恢复始终进入可撤销的编辑缓冲区。
#![allow(
    clippy::disallowed_methods,
    reason = "历史库只读写本机状态目录，过滤远端目标"
)]

use super::*;
use inlay_editor::diff_view::{DiffSide, DiffView};
use inlay_editor::{Document, DocumentId, display_name, size_text};
use inlay_i18n::t;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_FILE: usize = 2 << 20;
const MAX_TOTAL: u64 = 128 << 20;
const MAX_VERSIONS: usize = 30;
const MAX_AGE: u64 = 30 * 86400;

fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[derive(Clone)]
struct Store {
    root: PathBuf,
    key: String,
}

#[derive(Clone)]
struct Version {
    file: PathBuf,
    nanos: u128,
    size: u64,
}
impl Version {
    fn label(&self) -> String {
        let (y, m, d, h, min, s) =
            crate::system::local_time_at((self.nanos / 1_000_000_000) as i64);
        format!(
            "{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}.{:03}  ·  {}",
            self.nanos / 1_000_000 % 1000,
            size_text(self.size)
        )
    }
    fn read(&self) -> io::Result<String> {
        let text = fs::read_to_string(&self.file)?;
        if text.len() > MAX_FILE
            || !self
                .file
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|name| {
                    name.ends_with(&format!("{:x}", Sha256::digest(text.as_bytes())))
                })
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(text)
    }
}

impl Store {
    fn for_path(backup: Option<&Path>, path: &Path) -> Option<Self> {
        if inlay_backend::is_remote(path)
            || (!cfg!(test) && std::env::var_os("INLAY_DISABLE_LOCAL_HISTORY").is_some())
        {
            return None;
        }
        let root = backup?.parent()?.join("history");
        let target = inlay_config::files::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        if target.starts_with(&root) {
            return None;
        }
        let key = format!(
            "{:x}",
            Sha256::digest(target.as_os_str().as_encoded_bytes())
        );
        Some(Self { root, key })
    }

    fn put(&self, text: &str) -> io::Result<()> {
        if text.len() > MAX_FILE {
            return Ok(());
        }
        fs::create_dir_all(&self.root)?;
        // 某些文件系统的时钟精度低于一次保存的耗时，两份快照仍须严格有序。
        static LAST: std::sync::Mutex<u128> = std::sync::Mutex::new(0);
        let timestamp = {
            let mut last = LAST
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *last = now().max(*last + 1);
            *last
        };
        let name = format!(
            "{}-{:020}-{:x}.txt",
            self.key,
            timestamp,
            Sha256::digest(text.as_bytes())
        );
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        file.write_all(text.as_bytes())?;
        file.persist_noclobber(self.root.join(name))
            .map_err(|e| e.error)?;
        Ok(())
    }

    // 只清理本模块生成的文件。按时间倒序去掉连续相同的版本，同时执行全库与单文件配额。
    fn versions(&self) -> io::Result<Vec<Version>> {
        use std::collections::HashMap;
        use std::sync::Mutex;
        static PRUNING: Mutex<()> = Mutex::new(());
        let _guard = PRUNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut entries = Vec::new();
        let dir = match fs::read_dir(&self.root) {
            Ok(dir) => dir,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(err) => return Err(err),
        };
        for item in dir.flatten() {
            let path = item.path();
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".txt"))
            else {
                continue;
            };
            let Some((key, rest)) = name.split_once('-') else {
                continue;
            };
            let Some((stamp, digest)) = rest.split_once('-') else {
                continue;
            };
            if key.len() != 64
                || digest.len() != 64
                || !key
                    .bytes()
                    .chain(digest.bytes())
                    .all(|b| b.is_ascii_hexdigit())
            {
                continue;
            }
            let Ok(nanos) = stamp.parse::<u128>() else {
                continue;
            };
            let Ok(meta) = item.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            entries.push((
                key.to_owned(),
                digest.to_owned(),
                Version {
                    file: path,
                    nanos,
                    size: meta.len(),
                },
            ));
        }
        entries.sort_unstable_by_key(|e| std::cmp::Reverse(e.2.nanos));
        let mut seen = HashMap::<String, (String, usize)>::new();
        let mut total = 0;
        let mut result = Vec::new();
        let mut kept = 0;
        let cutoff = now().saturating_sub(u128::from(MAX_AGE) * 1_000_000_000);
        for (key, digest, entry) in entries {
            let mine = key == self.key;
            let (last, count) = seen.entry(key).or_default();
            if entry.nanos < cutoff
                || *count >= MAX_VERSIONS
                || *last == digest
                || entry.size > MAX_FILE as u64
                || kept >= 4096
                || total + entry.size > MAX_TOTAL
            {
                let _ = fs::remove_file(entry.file);
                continue;
            }
            *last = digest;
            *count += 1;
            total += entry.size;
            kept += 1;
            if mine {
                result.push(entry);
            }
        }
        Ok(result)
    }
}

pub(in crate::app) struct Capture {
    store: Store,
    previous: Option<String>,
}
impl Capture {
    pub(in crate::app) fn before(
        backup: Option<&Path>,
        doc: &Document,
        to: Option<&Path>,
    ) -> Option<Self> {
        let path = to.or(doc.path.as_deref())?;
        if doc.text().rope()?.len_bytes() > MAX_FILE || !doc.holds_file_text() {
            return None;
        }
        let store = Store::for_path(backup, path)?;
        let previous = inlay_backend::fs::metadata(path)
            .ok()
            .filter(|m| m.len <= MAX_FILE as u64)
            .and_then(|_| inlay_editor::saved_text(path, doc.encoding).ok());
        Some(Self { store, previous })
    }
    pub(in crate::app) fn record(self, doc: &Document) -> io::Result<()> {
        let Some(rope) = doc.text().rope() else {
            return Ok(());
        };
        let text = rope.to_string();
        if let Some(old) = self.previous
            && old != text
        {
            self.store.put(&old)?;
        }
        self.store.put(&text)?;
        inlay_editor::background::spawn(move || {
            let _ = self.store.versions();
        });
        Ok(())
    }
}

impl App {
    pub(in crate::app) fn local_history(&mut self) {
        let Some((id, path, store)) = self.editor.active().and_then(|d| {
            let path = d.path.clone()?;
            let store = Store::for_path(self.backup.root.as_deref(), &path)?;
            (super::compare::comparable(d) && d.text().rope().is_some())
                .then_some((d.id, path, store))
        }) else {
            self.flash(t!("history-empty"));
            return;
        };
        self.prepare(
            move || store.versions(),
            move |app, versions| {
                if !app.history_target(id, &path) {
                    return;
                }
                let Ok(versions) = versions else {
                    app.flash(t!("history-unavailable"));
                    return;
                };
                if versions.is_empty() {
                    app.flash(t!("history-empty"));
                    return;
                }
                app.choose_titles(
                    versions.iter().map(Version::label).collect(),
                    move |app, i| {
                        if !app.history_target(id, &path) {
                            return;
                        }
                        let version = versions[i].clone();
                        let path = path.clone();
                        let others: Vec<_> = versions
                            .iter()
                            .filter(|v| v.file != version.file)
                            .cloned()
                            .collect();
                        let mut items = vec![
                            t!("history-compare").to_owned(),
                            t!("history-restore").to_owned(),
                        ];
                        if !others.is_empty() {
                            items.push(t!("history-pair").to_owned());
                        }
                        app.choose_titles(items, move |app, choice| {
                            if !app.history_target(id, &path) {
                                return;
                            }
                            if choice == 2 {
                                let first = version.clone();
                                let path = path.clone();
                                let others = others.clone();
                                app.choose_titles(
                                    others.iter().map(Version::label).collect(),
                                    move |app, j| {
                                        app.history_open(
                                            id,
                                            path.clone(),
                                            first.clone(),
                                            Some(others[j].clone()),
                                            false,
                                        );
                                    },
                                );
                            } else {
                                app.history_open(
                                    id,
                                    path.clone(),
                                    version.clone(),
                                    None,
                                    choice == 1,
                                );
                            }
                        });
                    },
                );
            },
        );
    }

    fn history_target(&self, id: DocumentId, path: &Path) -> bool {
        self.editor
            .active()
            .is_some_and(|d| d.id == id && d.path.as_deref() == Some(path))
    }

    fn history_open(
        &mut self,
        id: DocumentId,
        path: PathBuf,
        left: Version,
        right: Option<Version>,
        restore: bool,
    ) {
        if !self.history_target(id, &path) {
            return;
        }
        let doc = self.editor.document(id).unwrap();
        let Some(text) = doc.text().rope().cloned() else {
            return;
        };
        let revision = doc.revision;
        let language = doc.highlighter.language();
        let name = display_name(&path).into_owned();
        let source = path.clone();
        self.prepare(
            move || -> io::Result<_> {
                let old = left.read()?;
                if restore {
                    return Ok(HistoryResult::Restore(inlay_core::diff::line_changes(
                        &text.to_string(),
                        &old,
                    )));
                }
                let previous = DiffSide::new(left.label(), &old, None, language);
                let current = match &right {
                    Some(v) => DiffSide::new(v.label(), &v.read()?, None, language),
                    None => DiffSide::new(&name, &text.to_string(), Some(source), language),
                };
                let mut view = DiffView::new(previous, current);
                if right.is_none() {
                    view.source = Some(revision);
                }
                let title = format!(
                    "{} · {} ↔ {}",
                    t!("cmd-local-history"),
                    left.label(),
                    view.new.title
                );
                Ok(HistoryResult::Compare(title, Box::new(view)))
            },
            move |app, result| {
                if !app.history_target(id, &path) {
                    return;
                }
                let doc = app.editor.document_mut(id).unwrap();
                if doc.revision != revision || doc.in_provisional() {
                    app.flash(t!("history-changed"));
                    return;
                }
                match result {
                    Err(_) => app.flash(t!("history-unavailable")),
                    Ok(HistoryResult::Compare(title, view)) => {
                        app.show_compare(&title, *view);
                    }
                    Ok(HistoryResult::Restore(changes)) => {
                        if let Some(reason) = doc.readonly_reason() {
                            app.flash(reason);
                            return;
                        }
                        let Some(text) = doc.text().rope().cloned() else {
                            return;
                        };
                        doc.apply_formatted(&text, changes, 0);
                        app.lsp_documents_changed();
                        app.relayout();
                        app.clamp_scroll();
                        app.request_redraw();
                    }
                }
            },
        );
    }
}
enum HistoryResult {
    Compare(String, Box<DiffView>),
    Restore(Vec<inlay_core::Change>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_history_is_bounded_private_and_checks_content() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::for_path(
            Some(&home.path().join("backups")),
            &home.path().join("a.txt"),
        )
        .unwrap();
        store.put(&"x".repeat(MAX_FILE + 1)).unwrap();
        assert!(store.versions().unwrap().is_empty());
        for i in 0..35 {
            store.put(&i.to_string()).unwrap();
        }
        store.put("34").unwrap();
        let versions = store.versions().unwrap();
        assert_eq!(versions.len(), MAX_VERSIONS);
        assert_eq!(versions[0].read().unwrap(), "34");
        assert_eq!(versions.last().unwrap().read().unwrap(), "5");
        let old = store
            .root
            .join(format!("{}-1-{}.txt", store.key, "0".repeat(64)));
        fs::write(&old, "gone").unwrap();
        let other = store.root.join("untouched.txt");
        fs::write(&other, "user file").unwrap();
        store.versions().unwrap();
        assert!(!old.exists());
        assert!(other.exists());
        fs::write(&versions[0].file, "corrupt").unwrap();
        assert!(versions[0].read().is_err());
    }
}
