//! 顶部路径导航栏（面包屑）：文件路径、配置键路径和代码符号路径，以及对应的目录/符号下拉菜单。

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use cpui_render::{Color, Snapshot};
use inlay_editor::panes::PaneId;
use inlay_editor::symbols::{self, Symbol};
use inlay_editor::{EntryKind, keypath, list_dir};
use inlay_i18n::t;

use crate::icons;

use super::*;

/// 目录菜单最多列出的项数（项，取自调参）。
///
/// 目录内的项过多（例如 `node_modules`）时，菜单难以浏览，构建开销也随之增大；超出的部分
/// 以一条说明文字代替。
const FOLDER_MENU_MAX: usize = 300;

/// 菜单项文字起点到菜单项左边缘的距离（逻辑像素，取自调参）。
///
/// 菜单项左侧是打勾标记所在的列。弹出菜单时，位置向左偏移此距离，使打勾项的文字大致对准
/// 被点击的路径段。
pub(in crate::app) const MENU_TITLE_INSET: f32 = 21.0;

/// 目录菜单里图标的大小（逻辑像素）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const FOLDER_ICON: f32 = 16.0;

/// 目录菜单里的图标：和文件树、改动列表同一套（目录、各类文件的记号），不用系统的
/// 文件图标，菜单和侧栏看起来是一个应用。
///
/// 子菜单在菜单跟踪期间才读，那时拿不到渲染器，所以弹出菜单前把每种记号用白色画一张，读子菜单
/// 时按文件类型的颜色染色。图标只有一种颜色加不同的透明度，染色与直接用那个颜色画效果相同。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct FolderIcons {
    /// 深色配色：文件类型的颜色按它取。
    dark: bool,
    /// 目录图标的颜色。
    folder_color: Color,
    folder: Snapshot,
    files: Vec<(icons::FileGlyph, Snapshot)>,
}

thread_local! {
    /// 弹出目录菜单前画好的图标，菜单关闭后清掉。
    static FOLDER_ICONS: RefCell<Option<FolderIcons>> = const { RefCell::new(None) };
}

/// 把白色画的 `image`（预乘的 ARGB）染成 `color`。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn tint(image: &Snapshot, color: Color) -> Snapshot {
    let channel = |c: f32, a: u32| ((c.clamp(0.0, 1.0) * a as f32).round() as u32).min(a);
    let pixels = image
        .pixels
        .iter()
        .map(|&px| {
            let a = px >> 24;
            (a << 24) | channel(color.r, a) << 16 | channel(color.g, a) << 8 | channel(color.b, a)
        })
        .collect();
    Snapshot {
        pixels,
        width: image.width,
        height: image.height,
    }
}

/// 目录菜单里 `name` 这一项的图标；菜单没有画好图标时为 `None`。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn folder_icon(name: &str, is_dir: bool) -> Option<Snapshot> {
    FOLDER_ICONS.with_borrow(|icons| {
        let icons = icons.as_ref()?;
        if is_dir {
            return Some(tint(&icons.folder, icons.folder_color));
        }
        let (glyph, [dark, light]) = crate::theme::file_kind(name);
        let image = &icons.files.iter().find(|(g, _)| *g == glyph)?.1;
        Some(tint(
            image,
            Color::hex(if icons.dark { dark } else { light }),
        ))
    })
}

/// 顶部路径导航栏中可点击的一段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreadcrumbTarget {
    /// 文件路径中的第几段（[`App::crumbs`] 的下标）。
    Path(usize),
    /// 代码符号路径中的符号（当前文档符号列表中的下标）。
    Symbol(usize),
}

/// 路径段底色在内容左右各超出的宽度（逻辑像素）。
pub(crate) const CRUMB_PAD: f32 = 5.0;

/// 文件名前文件类型小图标所占的宽度（逻辑像素）：12 宽的图标加 5 像素间距。
pub(crate) const FILE_ICON_SLOT: f32 = icons::FILE_WIDTH + 5.0;

/// 代码符号前符号种类小图标所占的宽度（逻辑像素）：12 宽的图标加 4 像素间距。
pub(crate) const SYMBOL_ICON_SLOT: f32 = icons::FILE_WIDTH + 4.0;

/// 路径导航栏中的一段路径。
pub struct Crumb {
    /// 这一段显示的名称。
    pub name: String,
    /// 这一段对应的目录或文件。
    ///
    /// 未命名的文件为 `None`，不可点击。
    pub path: Option<PathBuf>,
}

impl Crumb {
    /// 这一段路径是否存在可列出的上级目录（未命名文件或本机/远端根目录不可点击）。
    pub(crate) fn clickable(&self) -> bool {
        self.path
            .as_deref()
            .is_some_and(|p| crumb_folder(p).is_some())
    }
}

/// 缓存的一份文档词法符号。
struct CachedSymbols {
    revision: u64,
    language: &'static str,
    generation: u64,
    items: Vec<Symbol>,
}

/// 后台线程提取完成的符号消息：（文档编号、版本号、语言标识、符号列表）。
type ParsedSymbols = (DocumentId, u64, &'static str, Vec<Symbol>);

/// 单个文档词法符号同步的结果，供顶部路径导航栏与侧栏大纲共用。
pub(in crate::app) enum SymbolSync {
    /// 缓存已包含当前 `(revision, language)` 的符号结果。
    Ready,
    /// 正在防抖等待或后台线程计算中，附带可选下次防抖唤醒时刻。
    Pending(Option<Instant>),
    /// 当前文档没有可读的文本内容。
    Unavailable,
}

/// 按文档共享的后台词法符号缓存：顶部路径导航栏与侧栏大纲共用，避免重复提取与双份缓存。
pub(in crate::app) struct BreadcrumbSymbols {
    cache: HashMap<DocumentId, CachedSymbols>,
    seen: HashMap<DocumentId, (u64, &'static str)>,
    due: HashMap<DocumentId, Instant>,
    computing: HashMap<DocumentId, (u64, &'static str)>,
    next_generation: u64,
    results: (Sender<ParsedSymbols>, Receiver<ParsedSymbols>),
}

impl Default for BreadcrumbSymbols {
    fn default() -> Self {
        Self {
            cache: HashMap::new(),
            seen: HashMap::new(),
            due: HashMap::new(),
            computing: HashMap::new(),
            next_generation: 0,
            results: channel(),
        }
    }
}

/// 返回光标在第 `line` 行（从 0 起）时在符号树 `items` 中的祖先链（从最外层到当前符号的下标）。
pub fn symbol_path(items: &[Symbol], line: usize) -> Vec<usize> {
    let Some(at) = items.iter().rposition(|s| s.line <= line) else {
        return Vec::new();
    };
    let mut chain = vec![at];
    let mut depth = items[at].depth;
    let mut i = at;
    while depth > 0 && i > 0 {
        i -= 1;
        if items[i].depth < depth {
            chain.push(i);
            depth = items[i].depth;
        }
    }
    chain.reverse();
    chain
}

/// 返回符号 `index` 的直接上级符号下标；顶层符号返回 `None`。
fn direct_parent(items: &[Symbol], index: usize) -> Option<usize> {
    let depth = items.get(index)?.depth;
    if depth == 0 {
        return None;
    }
    items[..index].iter().rposition(|s| s.depth < depth)
}

/// 返回符号 `target`（`items` 的下标）的同级符号列表（含自身，按文档中出现的顺序）。
pub fn sibling_symbols(items: &[Symbol], target: usize) -> Vec<usize> {
    if target >= items.len() {
        return Vec::new();
    }
    let parent = direct_parent(items, target);
    match parent {
        None => (0..items.len())
            .filter(|&i| direct_parent(items, i).is_none())
            .collect(),
        Some(parent_idx) => {
            let parent_depth = items[parent_idx].depth;
            let mut siblings = Vec::new();
            for (i, item) in items.iter().enumerate().skip(parent_idx + 1) {
                if item.depth <= parent_depth {
                    break;
                }
                if direct_parent(items, i) == Some(parent_idx) {
                    siblings.push(i);
                }
            }
            siblings
        }
    }
}

/// 返回符号在路径导航栏和下拉菜单中的显示名称（Markdown 标题带 `#` 前缀，与大纲一致）。
pub(crate) fn symbol_display_name(symbol: &Symbol) -> Cow<'_, str> {
    if symbol.heading == 0 {
        Cow::Borrowed(symbol.name.as_str())
    } else {
        Cow::Owned(format!(
            "{} {}",
            "#".repeat(usize::from(symbol.heading)),
            symbol.name
        ))
    }
}

/// 目录菜单中的一项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderEntry {
    /// 一个文件或子目录。
    Item {
        /// 显示名。
        name: String,
        /// 完整路径。
        path: PathBuf,
        /// 是文件还是目录。
        kind: EntryKind,
        /// 是否为当前文件，或当前文件的某一级上层目录。
        checked: bool,
    },
    /// 目录与文件之间的分隔线。
    Separator,
    /// 灰色的说明文字：空目录、读取失败，或项数过多未全部列出。
    Note(String),
}

/// 后台为目录菜单读好的目录及其菜单项，等界面线程取走。
pub(in crate::app) type Listed = std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, Vec<FolderEntry>)>>>;

/// 返回目录 `dir` 在目录菜单中的菜单项。
///
/// 隐藏规则和排序与文件树相同，目录与文件之间加一条分隔线。读取失败、空目录，
/// 以及项数超过 [`FOLDER_MENU_MAX`] 时，以 [`FolderEntry::Note`] 说明。`current` 为当前文件的路径，
/// 用于标记打勾的项。
pub fn folder_entries(dir: &Path, current: &Path) -> Vec<FolderEntry> {
    let children = match list_dir(dir) {
        Ok(children) => children,
        Err(e) => {
            let note = t!("workspace-breadcrumb-read-failed", error = e.to_string());
            return vec![FolderEntry::Note(note)];
        }
    };
    if children.is_empty() {
        return vec![FolderEntry::Note(
            t!("workspace-breadcrumb-empty").to_owned(),
        )];
    }

    let shown = &children[..children.len().min(FOLDER_MENU_MAX)];
    let mut entries = Vec::with_capacity(shown.len() + 3);
    for (i, child) in shown.iter().enumerate() {
        if i > 0 && child.kind == EntryKind::File && shown[i - 1].kind == EntryKind::Dir {
            entries.push(FolderEntry::Separator);
        }
        entries.push(FolderEntry::Item {
            name: child.name.clone(),
            path: child.path.clone(),
            kind: child.kind,
            checked: current.starts_with(&child.path),
        });
    }
    if children.len() > shown.len() {
        entries.push(FolderEntry::Separator);
        let rest = children.len() - shown.len();
        entries.push(FolderEntry::Note(t!(
            "workspace-breadcrumb-more",
            count = rest
        )));
    }
    entries
}

/// 返回点击路径中 `crumb` 一段时应列出的目录：始终列出该段的父目录（同级目录与文件），
/// 没有上级目录（或远端路径已到远端根目录）时返回 `None`。
fn crumb_folder(crumb: &Path) -> Option<&Path> {
    let parent = crumb.parent()?;
    if inlay_backend::is_remote(crumb) && !inlay_backend::is_remote(parent) {
        return None;
    }
    Some(parent)
}

/// 等目录读好后要弹出的系统目录菜单：所属窗格、路径段下标、目录、当前文件和弹出位置。
#[cfg(target_os = "macos")]
pub(in crate::app) struct PendingMenu {
    pane: PaneId,
    index: usize,
    dir: PathBuf,
    current: PathBuf,
    at: (f64, f64),
}

/// 系统目录菜单显示期间后台预先读好的目录及其菜单项，展开子菜单时取用；菜单关闭后清空。
#[cfg(target_os = "macos")]
static PREFETCHED: std::sync::Mutex<Vec<(PathBuf, Vec<FolderEntry>)>> =
    std::sync::Mutex::new(Vec::new());

/// 第几次弹出系统目录菜单：菜单关闭后加 1，上一次菜单留下的预读随之停止。
#[cfg(target_os = "macos")]
static MENU_SESSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 在后台预先读出 `entries` 里各个子目录的菜单项：系统菜单展开子菜单时在主线程上要内容，
/// 无法等后台。
#[cfg(target_os = "macos")]
fn prefetch(entries: &[FolderEntry], current: &Path) {
    use std::sync::atomic::Ordering::Relaxed;

    let dirs: Vec<PathBuf> = (entries.iter())
        .filter_map(|entry| match entry {
            FolderEntry::Item { path, kind, .. } if *kind == EntryKind::Dir => Some(path.clone()),
            _ => None,
        })
        .collect();
    if dirs.is_empty() {
        return;
    }
    let (session, current) = (MENU_SESSION.load(Relaxed), current.to_path_buf());
    inlay_editor::background::spawn_blocking(move || {
        for dir in dirs {
            let entries = folder_entries(&dir, &current);
            let mut read = PREFETCHED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if MENU_SESSION.load(Relaxed) != session {
                return;
            }
            read.push((dir, entries));
        }
    });
}

/// 返回 macOS 目录菜单中目录 `dir` 的菜单项，`None` 表示分隔线。
///
/// 弹出菜单和展开子菜单时在主线程上调用：内容取自后台预先读好的（[`prefetch`]），还没读到时
/// 才当场读；同时预读它的各个子目录。
#[cfg(target_os = "macos")]
pub(in crate::app) fn macos_folder_items(
    dir: &Path,
    current: &Path,
) -> Vec<Option<crate::macos::FolderItem>> {
    use crate::macos::FolderItem;

    let read = {
        let mut read = PREFETCHED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let at = read.iter().position(|(path, _)| path == dir);
        at.map(|at| read.swap_remove(at).1)
    };
    let entries = read.unwrap_or_else(|| folder_entries(dir, current));
    prefetch(&entries, current);
    entries
        .into_iter()
        .map(|entry| match entry {
            FolderEntry::Item {
                name,
                path,
                kind,
                checked,
            } => Some(FolderItem {
                icon: folder_icon(&name, kind == EntryKind::Dir),
                title: name,
                path: Some(path),
                is_dir: kind == EntryKind::Dir,
                checked,
            }),
            FolderEntry::Separator => None,
            FolderEntry::Note(text) => Some(FolderItem {
                icon: None,
                title: text,
                path: None,
                is_dir: false,
                checked: false,
            }),
        })
        .collect()
}

impl App {
    /// 返回路径导航栏对应的文件路径。
    fn crumb_path(&self) -> Option<&Path> {
        self.editor.active()?.path.as_deref()
    }

    /// 返回当前文件在路径导航栏上显示的路径段；没有活动文档时返回空列表。
    ///
    /// 文件在已打开的工作区主目录内时省略工作区根目录名，直接从其下的第一级目录或文件名开始；
    /// 文件在附加目录内时以该附加目录名开头并逐段展开；不在工作区任何目录内时为单独一段（主目录
    /// 显示为 `~`）；未命名的文件只有名字一段。
    pub(crate) fn crumbs(&self) -> Vec<Crumb> {
        let Some(doc) = self.editor.active() else {
            return Vec::new();
        };

        let path = self.crumb_path();
        if let (Some(path), Some(ws)) = (path, &self.editor.workspace)
            && let Some(folder) = ws.folder_of(path)
        {
            let mut crumbs = Vec::new();
            let is_extra = folder != ws.root.as_path();
            if is_extra {
                let name = folder
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .or_else(|| inlay_backend::display(folder))
                    .unwrap_or_else(|| folder.to_string_lossy().into_owned());
                crumbs.push(Crumb {
                    name,
                    path: Some(folder.to_path_buf()),
                });
            }
            if inlay_backend::is_remote(path) {
                let mut at = folder.to_path_buf();
                if let Some(rel) = inlay_backend::relative_lossy(path, folder) {
                    for part in rel.split('/').filter(|s| !s.is_empty()) {
                        at = inlay_backend::join(&at, part);
                        crumbs.push(Crumb {
                            name: part.to_owned(),
                            path: Some(at.clone()),
                        });
                    }
                }
            } else {
                let mut at = folder.to_path_buf();
                for part in path.strip_prefix(folder).into_iter().flat_map(Path::iter) {
                    at.push(part);
                    crumbs.push(Crumb {
                        name: part.to_string_lossy().into_owned(),
                        path: Some(at.clone()),
                    });
                }
            }
            if crumbs.is_empty() {
                crumbs.push(Crumb {
                    name: ws.name.clone(),
                    path: Some(ws.root.clone()),
                });
            }
            return crumbs;
        }

        match path {
            Some(path) => vec![Crumb {
                name: inlay_editor::display_path(path, None),
                path: Some(path.to_path_buf()),
            }],
            None => vec![Crumb {
                name: doc.name().into_owned(),
                path: None,
            }],
        }
    }

    /// 清理已关闭文档和已关闭窗格残留的符号与键路径缓存（即使路径导航栏关闭也保持回收）。
    pub(in crate::app) fn prune_document_caches(&mut self) {
        let alive: HashSet<DocumentId> = self.editor.documents.iter().map(|d| d.id).collect();
        let panes = self.editor.panes.tree.panes();
        let state = &mut self.status.symbols;
        state.cache.retain(|id, _| alive.contains(id));
        state.seen.retain(|id, _| alive.contains(id));
        state.due.retain(|id, _| alive.contains(id));
        state.computing.retain(|id, _| alive.contains(id));
        self.key_path
            .cache
            .retain(|&(pane, doc), _| panes.contains(&pane) && alive.contains(&doc));
        self.key_path.scans.retain(|id, _| alive.contains(id));
    }

    /// 同步单个文档 `id` 的后台词法符号缓存（供顶部路径导航栏与侧栏大纲共用）。
    ///
    /// 首次观察该文档或切换语言时立即提取；同语言下的连续编辑按 `OUTLINE_DELAY` 防抖合并，
    /// 且同语言后台计算尚未结束时不重复派发新线程。
    pub(in crate::app) fn sync_document_symbols(
        &mut self,
        id: DocumentId,
        now: Instant,
    ) -> SymbolSync {
        let Some(doc) = self.editor.document(id) else {
            return SymbolSync::Unavailable;
        };
        let language = doc.highlighter.language();
        let key = (doc.revision, language.id);
        let up_to_date = self
            .status
            .symbols
            .cache
            .get(&id)
            .is_some_and(|c| c.revision == key.0 && c.language == key.1);
        if up_to_date {
            self.status.symbols.due.remove(&id);
            self.status.symbols.seen.insert(id, key);
            return SymbolSync::Ready;
        }
        if self.status.symbols.computing.get(&id) == Some(&key) {
            self.status.symbols.due.remove(&id);
            self.status.symbols.seen.insert(id, key);
            return SymbolSync::Pending(None);
        }
        let same_language_seen = self
            .status
            .symbols
            .seen
            .get(&id)
            .is_some_and(|&(_, lang)| lang == key.1);
        if same_language_seen {
            if self.status.symbols.seen.get(&id) != Some(&key) {
                self.status.symbols.seen.insert(id, key);
                self.status
                    .symbols
                    .due
                    .insert(id, now + crate::app::workspace::outline::OUTLINE_DELAY);
            }
            if let Some(&due) = self.status.symbols.due.get(&id)
                && now < due
            {
                return SymbolSync::Pending(Some(due));
            }
        }
        // 同语言的前一次后台解析仍在执行中时不再重复派生线程，等其完成后由事件唤醒继续解析最新版本。
        if self
            .status
            .symbols
            .computing
            .get(&id)
            .is_some_and(|&(_, lang)| lang == key.1)
        {
            self.status.symbols.due.remove(&id);
            self.status.symbols.seen.insert(id, key);
            return SymbolSync::Pending(None);
        }
        let Some(rope) = doc.text().rope().cloned() else {
            return SymbolSync::Unavailable;
        };
        self.status.symbols.due.remove(&id);
        self.status.symbols.seen.insert(id, key);
        if let Some(proxy) = self.link.proxy.clone() {
            self.status.symbols.computing.insert(id, key);
            let sender = self.status.symbols.results.0.clone();
            std::thread::spawn(move || {
                let items = symbols::symbols(&rope, language);
                let _ = sender.send((id, key.0, key.1, items));
                let _ = proxy.send_event(UserEvent::Outline);
            });
            SymbolSync::Pending(None)
        } else {
            let items = symbols::symbols(&rope, language);
            self.status.symbols.next_generation += 1;
            let generation = self.status.symbols.next_generation;
            self.status.symbols.cache.insert(
                id,
                CachedSymbols {
                    revision: key.0,
                    language: key.1,
                    generation,
                    items,
                },
            );
            SymbolSync::Ready
        }
    }

    /// 记录文档 `id` 在 `(revision, language)` 上已有可用的 LSP 符号，避免随后编辑时绕过防抖。
    pub(in crate::app) fn note_lsp_symbols(
        &mut self,
        id: DocumentId,
        revision: u64,
        language: &'static str,
    ) {
        self.status.symbols.seen.insert(id, (revision, language));
        self.status.symbols.due.remove(&id);
    }

    /// 返回文档 `id` 在共享词法缓存中对应 `(revision, language)` 的符号切片（若存在）。
    pub(in crate::app) fn cached_document_symbols(
        &self,
        id: DocumentId,
        revision: u64,
        language: &'static str,
    ) -> Option<&[Symbol]> {
        self.status
            .symbols
            .cache
            .get(&id)
            .filter(|c| c.revision == revision && c.language == language)
            .map(|c| c.items.as_slice())
    }

    /// 同步所有可见窗格（当前窗格与后台分屏窗格）活动文档的符号缓存，返回下次防抖检查时刻。
    ///
    /// 后台线程提取符号，与侧栏大纲共用缓存与防抖；测试环境无事件循环代理时同步提取。
    pub(crate) fn sync_breadcrumb_symbols(&mut self, now: Instant) -> Option<Instant> {
        self.prune_document_caches();
        if !self.breadcrumbs_enabled() {
            return None;
        }

        let mut visible = Vec::new();
        if let Some(doc) = self.editor.active() {
            visible.push(doc.id);
        }
        for pane in &self.editor.panes.others {
            if let Some(id) = pane.active
                && !visible.contains(&id)
            {
                visible.push(id);
            }
        }

        let mut wake: Option<Instant> = None;
        for id in visible {
            let Some(doc) = self.editor.document(id) else {
                continue;
            };
            if !self.doc_shows_breadcrumbs(doc)
                || doc.is_pending()
                || !doc.edits_text()
                || doc.is_large()
            {
                continue;
            }
            let language = doc.highlighter.language().id;
            if matches!(language, "json" | "yaml" | "toml") {
                continue;
            }
            if self.lsp_symbols(doc).is_some() {
                let revision = doc.revision;
                self.note_lsp_symbols(id, revision, language);
                continue;
            }
            if let SymbolSync::Pending(Some(due)) = self.sync_document_symbols(id, now) {
                wake = Some(wake.map_or(due, |prev| prev.min(due)));
            }
        }
        wake
    }

    /// 接收后台提取完成的文档词法符号，同时刷新顶部路径导航栏与侧栏大纲。
    pub(in crate::app) fn poll_document_symbols(&mut self) {
        let mut changed = false;
        let mut needs_resync = false;
        while let Ok((id, revision, language, items)) = self.status.symbols.results.1.try_recv() {
            let finished_current =
                self.status.symbols.computing.get(&id) == Some(&(revision, language));
            if finished_current {
                self.status.symbols.computing.remove(&id);
            }
            let Some(doc) = self.editor.document(id) else {
                continue;
            };
            let current = (doc.revision, doc.highlighter.language().id);
            let stale = self
                .status
                .symbols
                .cache
                .get(&id)
                .is_some_and(|c| c.revision > revision && c.language == current.1);
            if !stale && language == current.1 {
                self.status.symbols.next_generation += 1;
                let generation = self.status.symbols.next_generation;
                self.status.symbols.cache.insert(
                    id,
                    CachedSymbols {
                        revision,
                        language,
                        generation,
                        items,
                    },
                );
                changed = true;
            }
            if finished_current && current != (revision, language) {
                needs_resync = true;
            }
        }
        if changed && self.outline_shown() {
            self.sync_outline(Instant::now());
        }
        if changed || needs_resync {
            self.request_redraw();
        }
    }

    /// 返回当前活动文档用于路径导航栏的符号列表及其版本号；不适用或尚未提取时为 `None`。
    pub(crate) fn breadcrumb_symbols_with_gen(&self) -> Option<(&[Symbol], u64)> {
        let doc = self.editor.active()?;
        if !doc.edits_text() || doc.is_large() || doc.is_pending() {
            return None;
        }
        let language = doc.highlighter.language().id;
        if matches!(language, "json" | "yaml" | "toml") {
            return None;
        }
        if let Some(lsp) = self.lsp_symbols_with_gen(doc) {
            return Some(lsp);
        }
        self.status
            .symbols
            .cache
            .get(&doc.id)
            .filter(|c| c.language == language)
            .map(|c| (c.items.as_slice(), c.generation * 2))
    }

    /// 返回当前活动文档用于路径导航栏的符号列表；不适用或尚未提取时为 `None`。
    pub(crate) fn breadcrumb_symbols(&self) -> Option<&[Symbol]> {
        self.breadcrumb_symbols_with_gen().map(|(items, _)| items)
    }

    /// 返回当前活动文档光标处的代码符号路径（各符号在 [`Self::breadcrumb_symbols`] 中的下标）。
    pub(crate) fn breadcrumb_symbol_path(&self) -> Vec<usize> {
        let Some(doc) = self.editor.active() else {
            return Vec::new();
        };
        let Some(items) = self.breadcrumb_symbols() else {
            return Vec::new();
        };
        let line = doc.text().pos_to_line_col(doc.selection.head).0;
        symbol_path(items, line)
    }

    /// 返回配置文件（JSON、YAML、TOML）中光标所在的键路径，显示在顶部路径导航栏路径之后。
    ///
    /// 不是这三种语言、文件超过 `KEY_PATH_MAX` 字节，或光标不在键内时返回 `None`。结果按
    /// （窗格、文档、版本号、光标位置）缓存，避免分屏同文件不同光标相互驱逐；JSON 沿用上一次的
    /// 扫描记录继续扫描（`KeyPathScan`）。
    pub(crate) fn key_path(&mut self) -> Option<String> {
        let pane = self.editor.panes.focused;
        let doc = self.editor.active()?;
        if !doc.shows_text() || doc.is_pending() {
            return None;
        }
        let language = doc.highlighter.language().id;
        if !matches!(language, "json" | "yaml" | "toml") {
            return None;
        }
        let rope = doc.text().rope()?;
        if rope.len_bytes() > keypath::KEY_PATH_MAX {
            return None;
        }
        let cache_key = (pane, doc.id);
        let key = (doc.revision, doc.selection.head);
        if let Some((cached, path)) = self.key_path.cache.get(&cache_key)
            && *cached == key
        {
            return path.clone();
        }
        let pos = doc.selection.head;
        let segments = if language == "json" {
            let scan = self.key_path.scans.entry(doc.id).or_default();
            scan.json(rope, pos)
        } else {
            keypath::key_path(rope, language, pos)
        };
        let path = keypath::format(&segments);
        let path = (!path.is_empty()).then_some(path);
        self.key_path.cache.insert(cache_key, (key, path.clone()));
        path
    }

    /// 把光标所在的键路径复制到剪贴板（命令面板中的命令）；光标不在键内时给出提示。
    pub(in crate::app) fn copy_key_path(&mut self) {
        match self.key_path() {
            Some(path) => {
                self.set_clipboard(path.clone(), false);
                self.flash(t!("workspace-key-path-copied", path = path));
            }
            None => self.flash(t!("workspace-key-path-none")),
        }
    }

    /// 用白色画好目录菜单要的图标（见 [`FolderIcons`]）；没有渲染器时为 `None`，菜单没有图标。
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn folder_icons(&mut self) -> Option<FolderIcons> {
        let (dark, folder_color) = (self.palette.dark, self.palette.folder);
        let renderer = self.frame.renderer.as_mut()?;
        let s = FOLDER_ICON;
        let clip = Rect::new(0.0, 0.0, s, s);
        let white = Color::hex(0xFFFFFF);
        // 目录图标 15 × 12、文件图标 12 × 15，都放在 16 见方的正中。
        let folder = renderer.draw_transparent(s, s, |frame| {
            icons::folder(frame, (0.5, 2.0), false, white, clip);
        });
        let files = icons::FileGlyph::ALL
            .into_iter()
            .map(|glyph| {
                let image = renderer.draw_transparent(s, s, |frame| {
                    icons::file(frame, (2.0, 0.5), glyph, white, clip);
                });
                (glyph, image)
            })
            .collect();
        Some(FolderIcons {
            dark,
            folder_color,
            folder,
            files,
        })
    }

    /// 处理对顶部路径导航栏中 `target` 一段的点击：路径段弹出同级目录/文件菜单，符号段弹出
    /// 同级符号下拉菜单。
    pub(in crate::app) fn open_breadcrumb_menu(&mut self, target: BreadcrumbTarget) {
        match target {
            BreadcrumbTarget::Path(index) => self.open_crumb_menu(index),
            BreadcrumbTarget::Symbol(symbol_index) => self.open_symbol_crumb_menu(symbol_index),
        }
    }

    /// 处理对路径第 `index` 段（从 0 起）的点击：向下弹出该段的同级目录/文件菜单并勾选当前段。
    ///
    /// 当前文件及其上层目录项打勾；子目录展开时才读内容。菜单从路径导航栏下方展开，在菜单中选中
    /// 文件时打开它：系统菜单经事件循环回到 [`UserEvent::FolderItem`]，没有系统菜单时（macOS 以外
    /// 的平台、远端的目录，以及没有窗口的测试中）在窗口中画出同样的菜单（`PopupRow::Entry`）。
    pub(in crate::app) fn open_crumb_menu(&mut self, index: usize) {
        let Some(current) = self.crumb_path().map(Path::to_path_buf) else {
            return;
        };
        let crumbs = self.crumbs();
        let is_file = index + 1 == crumbs.len();
        let Some(path) = crumbs.into_iter().nth(index).and_then(|c| c.path) else {
            return;
        };
        let Some(dir) = crumb_folder(&path) else {
            return;
        };
        let target = BreadcrumbTarget::Path(index);
        let Some(&(rect, _)) = self.hits.crumbs.iter().find(|&&(_, t)| t == target) else {
            return;
        };
        let bar = self.layout.breadcrumb;

        // 远端的目录在后台读取，系统菜单打开期间无法换上内容：在窗口中画出菜单。
        let own = inlay_backend::is_remote(dir) || self.window.handle.is_none();
        if !cfg!(target_os = "macos") || own {
            self.motion.animator.stop_popup_enters(0);
            let mut popup = PopupMenu::new(Vec::new(), (rect.x, bar.bottom()), false);
            popup.levels[0] = folder_level(dir);
            popup.current = Some(current);
            self.overlays.context_menu = Some(ContextMenu {
                target: crate::app::input::context_menu::MenuTarget::Folder,
                entries: Vec::new(),
                branches: Vec::new(),
                stashes: Vec::new(),
                recent: Vec::new(),
                popup: Some(popup),
            });
            self.overlays.menu_button = Some(MenuButton::Crumb(target));
            // 菜单附在路径导航栏下方，不遮挡路径导航栏；文字与被点击段的文字左对齐（文件段计入图标宽度）。
            let text_x = rect.x + CRUMB_PAD + if is_file { FILE_ICON_SLOT } else { 0.0 };
            self.align_popup(text_x, Some((bar.y, bar.bottom())));
            self.load_folder_levels();
            self.set_hover(Hover::None);
            self.update_cursor_icon();
            self.request_redraw();
            #[cfg(target_os = "macos")]
            return;
        }

        // 系统菜单弹出后在主线程上跟踪事件，等不了后台：先在后台读好这一级，读好后再弹出
        // （[`App::show_crumb_menu`]），期间这一段显示为按下状态。
        #[cfg(target_os = "macos")]
        {
            self.overlays.menu_button = Some(MenuButton::Crumb(target));
            let (_, y) = crate::app::input::context_menu::menu_below(rect);
            let zoom = f64::from(self.zoom());
            let at = (
                f64::from(rect.x + CRUMB_PAD - MENU_TITLE_INSET) * zoom,
                f64::from(y) * zoom,
            );
            let (dir, listed) = (dir.to_path_buf(), Arc::clone(&self.status.folders));
            self.status.crumb = Some(PendingMenu {
                pane: self.editor.panes.focused,
                index,
                dir: dir.clone(),
                current: current.clone(),
                at,
            });
            self.spawn_blocking_then(UserEvent::FolderListed, move || {
                let entries = folder_entries(&dir, &current);
                let mut listed = listed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                listed.push((dir, entries));
            });
            self.request_redraw();
        }
    }

    /// 若当前打开着顶部路径导航栏的自绘下拉菜单，按本帧重排后的路径段位置重新对齐菜单锚点
    /// （例如「展开前台窗格」模式下点击后台窗格后松手展开导致路径栏移位）。
    pub(crate) fn sync_breadcrumb_popup_anchor(&mut self) {
        let Some(MenuButton::Crumb(target)) = self.overlays.menu_button else {
            return;
        };
        if self.popup().is_none() {
            return;
        }
        let bar = self.layout.breadcrumb;
        let hit = self
            .hits
            .crumbs
            .iter()
            .find(|&&(_, t)| t == target)
            .map(|&(rect, _)| rect);
        let icon_w = match target {
            BreadcrumbTarget::Path(index) => {
                if index + 1 == self.crumbs().len() {
                    FILE_ICON_SLOT
                } else {
                    0.0
                }
            }
            BreadcrumbTarget::Symbol(_) => SYMBOL_ICON_SLOT,
        };
        if let Some(popup) = self
            .overlays
            .context_menu
            .as_mut()
            .and_then(|menu| menu.popup.as_mut())
        {
            popup.line = Some((bar.y, bar.bottom()));
            if let Some(rect) = hit {
                popup.at = (rect.x, bar.bottom());
                popup.text_x = Some(rect.x + CRUMB_PAD + icon_w);
            } else {
                popup.at.1 = bar.bottom();
            }
        }
    }

    /// 处理对代码符号段 `symbol_index` 的点击：向下弹出同级符号下拉菜单（当前符号打勾），
    /// 选中任意符号后跳转到该符号；若点击前符号列表已被异步替换则忽略旧下标。
    pub(in crate::app) fn open_symbol_crumb_menu(&mut self, symbol_index: usize) {
        let Some(doc_id) = self.editor.active().map(|d| d.id) else {
            return;
        };
        let target = BreadcrumbTarget::Symbol(symbol_index);
        let Some(&(rect, _)) = self.hits.crumbs.iter().find(|&&(_, t)| t == target) else {
            return;
        };
        let Some((symbols, generation)) = self.breadcrumb_symbols_with_gen() else {
            return;
        };
        if self.hits.crumb_symbols != Some((doc_id, generation)) {
            return;
        }
        let siblings = sibling_symbols(symbols, symbol_index);
        let Some(current) = siblings.iter().position(|&i| i == symbol_index) else {
            return;
        };
        let items: Vec<Symbol> = siblings.into_iter().map(|i| symbols[i].clone()).collect();
        let bar = self.layout.breadcrumb;
        let (_, y) = crate::app::input::context_menu::menu_below(rect);
        let at = (rect.x + CRUMB_PAD - MENU_TITLE_INSET, y);
        self.open_button_menu(
            MenuButton::Crumb(target),
            crate::app::input::context_menu::MenuTarget::BreadcrumbSymbols {
                doc: doc_id,
                current,
                items,
            },
            at,
        );
        self.align_popup(
            rect.x + CRUMB_PAD + SYMBOL_ICON_SLOT,
            Some((bar.y, bar.bottom())),
        );
    }

    /// 执行顶部路径导航栏符号下拉菜单的跳转命令；若文档已切换则忽略。
    pub(in crate::app) fn run_breadcrumb_symbol_command(
        &mut self,
        doc: DocumentId,
        items: &[Symbol],
        command: MenuCommand,
    ) {
        if let MenuCommand::JumpToBreadcrumbSymbol(i) = command
            && self.editor.active().is_some_and(|d| d.id == doc)
            && let Some(symbol) = items.get(i)
        {
            self.jump_to(symbol.line, symbol.col, symbol.name.chars().count());
        }
    }

    /// 后台读好了目录 `listed`：其中有等着弹出的系统目录菜单的那一级时弹出它，菜单关闭后才
    /// 返回；返回其余的目录。期间换了当前文件或活动窗格时不弹出。
    #[cfg(target_os = "macos")]
    pub(in crate::app) fn show_crumb_menu(
        &mut self,
        mut listed: Vec<(PathBuf, Vec<FolderEntry>)>,
    ) -> Vec<(PathBuf, Vec<FolderEntry>)> {
        use std::sync::atomic::Ordering::Relaxed;

        let wanted = |pending: &PendingMenu| listed.iter().position(|(dir, _)| *dir == pending.dir);
        let Some(at) = self.status.crumb.as_ref().and_then(wanted) else {
            return listed;
        };
        let (top, Some(pending)) = (listed.swap_remove(at), self.status.crumb.take()) else {
            return listed;
        };
        let same_pane = self.editor.panes.focused == pending.pane;
        let current = self.crumb_path();
        let window = self.window.handle.clone();
        if let Some(window) =
            window.filter(|_| same_pane && current == Some(pending.current.as_path()))
        {
            let target = BreadcrumbTarget::Path(pending.index);
            // 菜单弹出期间窗口不会重绘，因此先同步绘制一次，把这一段显示为按下状态，
            // 并据最新排版重算弹出位置（防止展开前台窗格后坐标过期）。
            self.overlays.menu_button = Some(MenuButton::Crumb(target));
            self.paint_now();
            let at = self
                .hits
                .crumbs
                .iter()
                .find(|&&(_, t)| t == target)
                .map(|&(rect, _)| {
                    let (_, y) = crate::app::input::context_menu::menu_below(rect);
                    let zoom = f64::from(self.zoom());
                    (
                        f64::from(rect.x + CRUMB_PAD - MENU_TITLE_INSET) * zoom,
                        f64::from(y) * zoom,
                    )
                })
                .unwrap_or(pending.at);
            let icons = self.folder_icons();
            FOLDER_ICONS.set(icons);
            (PREFETCHED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner))
            .push(top);
            crate::macos::popup_folder_menu(&window, &pending.dir, &pending.current, at);
            self.end_pane_hold_after_press();
            FOLDER_ICONS.set(None);
            MENU_SESSION.fetch_add(1, Relaxed);
            (PREFETCHED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner))
            .clear();
        }
        self.overlays.menu_button = None;
        self.request_redraw();
        listed
    }
}

#[cfg(test)]
pub(in crate::app) mod tests;

/// 单条键路径缓存记录：（（文档版本号，光标位置），格式化后的键路径）。
type CachedKeyPath = ((u64, usize), Option<String>);

/// 路径导航栏键路径的按窗格与文档缓存及 JSON 扫描记录（支持多窗格同时显示同文件不同光标位置）。
#[derive(Default)]
pub struct KeyPath {
    /// 各窗格与文档的键路径缓存，值为（（版本号，光标位置），键路径）。
    pub(in crate::app) cache: HashMap<(PaneId, DocumentId), CachedKeyPath>,
    /// 各 JSON 文档的增量扫描记录。
    pub(in crate::app) scans: HashMap<DocumentId, inlay_editor::keypath::KeyPathScan>,
}
