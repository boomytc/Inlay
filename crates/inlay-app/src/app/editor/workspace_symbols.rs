//! 快速打开的 # 模式。工作线程按需扫描文件表快照，面板只持有一页结果。
//! 关闭面板就断开查询通道，工作线程随即释放索引。旧会话的应答不能覆盖新查询。

use super::*;
use inlay_backend::fs;
use inlay_editor::PICKER_MAX_RESULTS as PAGE;
use inlay_editor::symbols::{Symbol, symbols_with_limits};
use inlay_i18n::t;
use ropey::Rope;
use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// 文件数随项目变化，限制单个文件、名称和索引的规模以避开巨大的生成文件。
const MAX_SYMBOLS: usize = 200_000;
const MAX_BYTES: u32 = 1 << 20;

fn declaration(text: &Rope, line: usize) -> String {
    text.line(line)
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| !matches!(c, '\r' | '\n'))
        .take(160)
        .collect()
}

#[derive(Clone)]
pub(crate) struct Hit {
    pub(crate) symbol: Symbol,
    pub(crate) preview: String,
    path: Arc<Path>,
    relative: Arc<str>,
}

impl Hit {
    pub(crate) fn location_label(&self) -> String {
        let line = self.symbol.line + 1;
        match &self.symbol.container {
            Some(owner) => format!("{owner} · {}:{line}", self.relative),
            None => format!("{}:{line}", self.relative),
        }
    }

    fn score(&self, tokens: &[Vec<char>]) -> Option<u32> {
        use input::palette::rate;
        let mut name = false;
        let mut total = 0_u32;
        for token in tokens {
            if let Some(score) = rate(token, &self.symbol.name) {
                name = true;
                let exact = token.len() == self.symbol.name.chars().count();
                total = total.saturating_add(score + u32::from(!exact));
            } else if tokens.len() > 1 {
                let score = self
                    .symbol
                    .container
                    .as_ref()
                    .and_then(|s| rate(token, s))
                    .or_else(|| rate(token, &self.relative))?;
                total = total.saturating_add(score + 1000);
            } else {
                return None;
            }
        }
        (tokens.is_empty() || name).then_some(total)
    }
}

#[derive(Default)]
struct Index {
    items: Vec<Hit>,
    limited: bool,
}

impl Index {
    fn add(&mut self, (relative, path): (String, PathBuf), dirty: &mut HashMap<PathBuf, Rope>) {
        let language = inlay_syntax::detect(&inlay_editor::display_name(&path));
        if language.id == "text" {
            return;
        }
        let text = if let Some(rope) = dirty.remove(&path) {
            rope
        } else {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                return;
            };
            if !meta.is_file() {
                return;
            }
            if meta.len > u64::from(MAX_BYTES) {
                self.limited = true;
                return;
            }
            let Ok((bytes, end)) = fs::read_range(&path, 0, MAX_BYTES) else {
                return;
            };
            if !end {
                self.limited = true;
                return;
            }
            let Ok(raw) = std::str::from_utf8(&bytes) else {
                return;
            };
            if raw.contains('\0') {
                return;
            }
            Rope::from_str(raw.strip_prefix('\u{feff}').unwrap_or(raw))
        };
        if text.len_bytes() > MAX_BYTES as usize {
            self.limited = true;
            return;
        }
        let path: Arc<Path> = path.into();
        let relative: Arc<str> = relative.into();
        let (symbols, limited) =
            symbols_with_limits(&text, language, 1024, MAX_SYMBOLS - self.items.len());
        self.limited |= limited;
        for symbol in symbols {
            let preview = declaration(&text, symbol.line);
            self.items.push(Hit {
                symbol,
                path: path.clone(),
                relative: relative.clone(),
                preview,
            });
        }
    }
}

/// 同一查询只对追加的符号打分。每次保留之前的最优结果和本批候选，避免全量反复排序。
#[derive(Default)]
struct Ranking {
    query: String,
    scanned: usize,
    total: usize,
    best: Vec<(u32, usize)>,
}

impl Ranking {
    fn update(&mut self, index: &Index, query: &str) -> Vec<Hit> {
        if self.query != query {
            *self = Self {
                query: query.to_owned(),
                ..Self::default()
            };
        }
        let tokens = query
            .split_whitespace()
            .map(input::palette::needle)
            .collect::<Vec<_>>();
        let previous = self.best.len();
        self.best.extend(
            index.items[self.scanned..]
                .iter()
                .enumerate()
                .filter_map(|(i, hit)| Some((hit.score(&tokens)?, self.scanned + i))),
        );
        self.total += self.best.len() - previous;
        self.scanned = index.items.len();
        if self.best.len() > PAGE {
            self.best.select_nth_unstable(PAGE);
            self.best.truncate(PAGE);
        }
        self.best.sort_unstable();
        self.best
            .iter()
            .map(|&(_, i)| index.items[i].clone())
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Session {
    token: Arc<()>,
    send: Option<mpsc::Sender<String>>,
    pub(crate) hits: Vec<Hit>,
    pub(crate) total: usize,
    pub(crate) done: bool,
    pub(crate) limited: bool,
}

impl App {
    pub(crate) fn picker_lists_workspace_symbols(&self) -> bool {
        self.picker_in_text_mode() && self.overlays.picker.input.text().starts_with('#')
    }

    pub(in crate::app) fn open_workspace_symbols(&mut self) {
        if self.editor.root().is_none() {
            return self.flash(t!("editor-open-folder-first"));
        }
        if !self.overlays.picker.open || !self.picker_in_text_mode() {
            self.open_picker();
        }
        self.switch_picker_prefix('#');
    }

    pub(in crate::app) fn workspace_symbols_refresh(&mut self) {
        self.overlays.picker.hits.clear();
        if self.editor.root().is_none() {
            return;
        }
        self.prepare_index();
        let picker = &mut self.overlays.picker;
        let mut query = picker.input.text()[1..].to_owned();
        if let Some(session) = &mut picker.workspace_symbols {
            session.done = false;
            if let Some(send) = &session.send
                && send.send(query.clone()).is_ok()
            {
                return;
            }
        }
        // 持续编译时文件表可能一批接一批地更新。已有快照就先检索，首次建表才等待。
        if !picker.index.is_ready() && picker.index.is_empty() {
            return;
        }
        let mut paths = picker.index.indexed_paths();
        let failed = picker.index.failed();
        let mut dirty = self.dirty_ropes().into_iter().collect();
        let mut index = Index {
            limited: failed,
            ..Index::default()
        };
        let mut ranking = Ranking::default();
        let mut session = Session::default();
        let Some(proxy) = self.link.proxy.clone() else {
            for entry in paths {
                index.add(entry, &mut dirty);
                if index.items.len() >= MAX_SYMBOLS {
                    index.limited = true;
                    break;
                }
            }
            session.hits = ranking.update(&index, &query);
            session.total = ranking.total;
            session.done = true;
            session.limited = index.limited;
            self.overlays.picker.hits = (0..session.hits.len()).collect();
            self.overlays.picker.workspace_symbols = Some(session);
            return;
        };
        let (tx, rx) = mpsc::channel::<String>();
        let token = session.token.clone();
        session.send = Some(tx);
        self.overlays.picker.workspace_symbols = Some(session);
        inlay_editor::background::spawn_blocking(move || {
            let mut done = false;
            loop {
                // 成批加入文件，在索引完整之前就能查到已解析的符号。
                let start = Instant::now();
                while !done && start.elapsed() < Duration::from_millis(150) {
                    match rx.try_recv() {
                        Err(mpsc::TryRecvError::Disconnected) => return,
                        Ok(new) => {
                            query = new;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                    let Some(entry) = paths.next() else {
                        done = true;
                        break;
                    };
                    index.add(entry, &mut dirty);
                    if index.items.len() >= MAX_SYMBOLS {
                        index.limited = true;
                        done = true;
                    }
                }
                if let Some(new) = rx.try_iter().last() {
                    query = new;
                }
                let hits = ranking.update(&index, &query);
                let total = ranking.total;
                let (token, needle, limited) = (token.clone(), query.clone(), index.limited);
                let event = UserEvent::Completed(Completion(Box::new(move |app| {
                    let picker = &mut app.overlays.picker;
                    let Some(session) = &mut picker.workspace_symbols else {
                        return;
                    };
                    if !Arc::ptr_eq(&session.token, &token)
                        || picker.input.text().strip_prefix('#') != Some(needle.as_str())
                    {
                        return;
                    }
                    if picker.selected != 0
                        && let Some(old) = picker
                            .hits
                            .get(picker.selected)
                            .and_then(|&i| session.hits.get(i))
                    {
                        picker.selected = hits
                            .iter()
                            .position(|v| {
                                v.path == old.path
                                    && v.symbol.line == old.symbol.line
                                    && v.symbol.col == old.symbol.col
                            })
                            .unwrap_or(0);
                    } else {
                        picker.selected = 0;
                    }
                    session.hits = hits;
                    session.total = total;
                    session.done = done;
                    session.limited = limited;
                    picker.hits = (0..session.hits.len()).collect();
                    app.relayout();
                    app.picker_reveal();
                    app.request_redraw();
                })));
                if proxy.send_event(event).is_err() {
                    return;
                }
                if done {
                    dirty.clear();
                    let Ok(new) = rx.recv() else {
                        return;
                    };
                    query = new;
                }
            }
        });
    }

    pub(crate) fn selected_workspace_symbol(&self) -> Option<&Hit> {
        let picker = &self.overlays.picker;
        picker
            .workspace_symbols
            .as_ref()?
            .hits
            .get(*picker.hits.get(picker.selected)?)
    }

    pub(in crate::app) fn accept_workspace_symbol(&mut self) {
        let Some(hit) = self.selected_workspace_symbol().cloned() else {
            return;
        };
        self.close_picker();
        if self.is_folder(&hit.path) {
            return self.flash(t!("editor-navigation-empty"));
        }
        self.open_path_then(&hit.path, move |app| {
            let Some(doc) = app.editor.active() else {
                return;
            };
            let symbol = &hit.symbol;
            let Some(rope) = doc.text().rope() else {
                return;
            };
            if symbol.line >= rope.len_lines()
                || declaration(rope, symbol.line) != hit.preview
                || !rope
                    .line(symbol.line)
                    .chars()
                    .skip(symbol.col)
                    .take(symbol.name.chars().count())
                    .eq(symbol.name.chars())
            {
                return app.flash(t!("editor-navigation-empty"));
            }
            app.jump_to(symbol.line, symbol.col, symbol.name.chars().count());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking_keeps_the_best_hits_across_batches_and_resets_for_each_query() {
        let mut index = Index::default();
        let mut ranking = Ranking::default();
        let add = |index: &mut Index, name: &str, text: &str| {
            let file = PathBuf::from(name);
            let mut dirty = HashMap::from([(file.clone(), Rope::from_str(text))]);
            index.add((name.to_owned(), file), &mut dirty);
        };
        let many: String = (0..PAGE + 4)
            .map(|n| format!("fn sample{n}() {{}}\n"))
            .collect();
        add(&mut index, "a.rs", &many);
        assert_eq!(ranking.update(&index, "sample").len(), PAGE);
        assert_eq!(ranking.total, PAGE + 4);
        add(&mut index, "z.rs", "fn sample() {}\n");
        assert_eq!(ranking.update(&index, "sample")[0].symbol.name, "sample");
        assert_eq!(ranking.total, PAGE + 5);
        assert_eq!(ranking.update(&index, "sample z.rs").len(), 1);
        assert_eq!(ranking.total, 1);
        assert!(ranking.update(&index, "no_such_name").is_empty());
        assert_eq!(ranking.total, 0);
    }
}
