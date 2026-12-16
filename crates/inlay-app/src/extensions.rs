//! 在资源加载线程校验所有声明，随后在同一个 UI 事件内切换贡献表。
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use inlay_extensions::{Candidate, Entry, Icon, Index, Language, Package, Store};
use inlay_syntax::Associations;

use crate::icons::FileGlyph;
use crate::keymap;
use crate::theme::{ThemeEntry, Themes};

type IconMap = BTreeMap<String, (FileGlyph, [u32; 2])>;
type Shortcuts = BTreeMap<String, Vec<String>>;

thread_local! {
    static ICONS: std::cell::RefCell<Option<Arc<IconMap>>> = const { std::cell::RefCell::new(None) };
}

/// 在事件线程上按扩展名查表，无扩展时不分配。
pub(crate) fn file_icon(name: &str) -> Option<(FileGlyph, [u32; 2])> {
    ICONS.with_borrow(|active| {
        let entries = active.as_ref()?;
        let (_, ext) = name.rsplit_once('.')?;
        entries.get(ext).copied().or_else(|| {
            ext.bytes()
                .any(|b| b.is_ascii_uppercase())
                .then(|| entries.get(&ext.to_ascii_lowercase()).copied())
                .flatten()
        })
    })
}

fn glyph(icon: &Icon) -> Result<FileGlyph, String> {
    use FileGlyph::*;
    if let Some(name) = icon.glyph.as_deref() {
        return match name {
            "code" => Ok(Code),
            "config" => Ok(Config),
            "data" => Ok(Data),
            "text" => Ok(Text),
            "image" => Ok(Image),
            "archive" => Ok(Archive),
            "shell" => Ok(Shell),
            "markdown" => Ok(Markdown),
            "json" => Ok(Json),
            "table" => Ok(Table),
            "database" => Ok(Database),
            "package" => Ok(Package),
            _ => Err(format!("unknown icon glyph {name}")),
        };
    }
    let mut points = [0_u8; 16];
    let mut last = 0;
    for (i, &(x, y)) in icon.points.iter().enumerate() {
        let Some(point) = points.get_mut(i) else {
            return Err("expected at most 16 points".into());
        };
        if x > 15 || y > 15 {
            return Err("expected coordinates in 0..=15".into());
        }
        *point = (x << 4) | y;
        last = *point;
    }
    points[icon.points.len()..].fill(last);
    Ok(Polyline(points))
}

/// 供安装预览与最终装配共用的解析结果。
#[derive(Debug)]
pub(crate) struct Checked {
    version: String,
    languages: BTreeMap<String, Language>,
    pub(crate) themes: Vec<ThemeEntry>,
    pub(crate) icons: IconMap,
    pub(crate) keys: keymap::Custom,
}

/// 每类贡献单独转换为原生模型，安装预检和启动共用这些实现。
struct Resources<'a>(&'a Package);

impl inlay_modules::ThemeProvider<()> for Resources<'_> {
    type Output = Result<Vec<ThemeEntry>, String>;
    fn provide(&self, (): ()) -> Self::Output {
        self.0
            .resources()
            .themes
            .iter()
            .map(|(id, text)| ThemeEntry::from_extension(&format!("{}.{id}", self.0.id()), text))
            .collect()
    }
}

impl inlay_modules::IconProvider<()> for Resources<'_> {
    type Output = Result<IconMap, String>;
    fn provide(&self, (): ()) -> Self::Output {
        self.0
            .resources()
            .icons
            .iter()
            .map(|(ext, icon)| Ok((ext.clone(), (glyph(icon)?, icon.colors))))
            .collect()
    }
}

impl inlay_modules::KeymapProvider<()> for Resources<'_> {
    type Output = Result<keymap::Custom, String>;
    fn provide(&self, (): ()) -> Self::Output {
        let resources = self.0.resources();
        let (keys, issues) = keymap::Custom::from_config(&resources.shortcuts);
        if !issues.is_empty() {
            return Err(issues.join("\n"));
        }
        let mut bindings = Vec::new();
        for specs in resources.shortcuts.values() {
            for spec in specs {
                let key = keymap::parse_spec(spec).ok_or("invalid key")?;
                if bindings.iter().any(|&other| keymap::clashes(other, key)) {
                    return Err(format!("duplicate shortcut · {spec}"));
                }
                bindings.push(key);
            }
        }
        Ok(keys)
    }
}

impl inlay_modules::LanguageProvider<&mut Associations> for Checked {
    type Output = Result<(), String>;
    fn provide(&self, syntax: &mut Associations) -> Self::Output {
        for language in self.languages.values() {
            syntax.register(language)?;
        }
        Ok(())
    }
}

pub(crate) fn check(package: &Package) -> Result<Checked, String> {
    use inlay_modules::{IconProvider, KeymapProvider, ThemeProvider};
    let input = Resources(package);
    Ok(Checked {
        version: package.version().to_owned(),
        languages: package.resources().languages.clone(),
        themes: ThemeProvider::provide(&input, ())?,
        icons: IconProvider::provide(&input, ())?,
        keys: KeymapProvider::provide(&input, ())?,
    })
}

/// 扩展开发工具从头到尾复用安装前的检查，无须创建窗口。
///
/// # Errors
///
/// 清单、资源或宿主命令无效时附带原因。
pub fn check_folder(path: &Path) -> Result<String, String> {
    let bundle = Candidate::read(path)?;
    let pkg = bundle.package();
    let checked = check(pkg)?;
    Ok(format!(
        "{} {} · {} themes · {} icons · {} languages · {} shortcuts",
        pkg.id(),
        pkg.version(),
        checked.themes.len(),
        checked.icons.len(),
        pkg.resources().languages.len(),
        pkg.resources().shortcuts.len()
    ))
}

/// 与主题列表同时发布的安装状态。索引保留停用或损坏的包，贡献表只含有效且启用的包。
#[derive(Debug, Default)]
pub(crate) struct Catalog {
    pub(crate) index: Index,
    pub(crate) failed: BTreeMap<String, String>,
    // 只保留当前启用的已校验数据。更新一个包时，其他包不重读、不重解析。
    prepared: BTreeMap<String, Arc<Checked>>,
    stamps: BTreeMap<String, (u64, std::time::SystemTime)>,
    pub(crate) enabled: Vec<(String, String, [bool; 4], String)>,
    pub(crate) languages: BTreeMap<String, String>,
    pub(crate) language_ids: BTreeMap<String, BTreeSet<String>>,
    pub(crate) syntax: Option<Arc<Associations>>,
    pub(crate) icons: Option<Arc<IconMap>>,
    pub(crate) shortcuts: Shortcuts,
}

impl PartialEq for Catalog {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && self.failed == other.failed && self.enabled == other.enabled
    }
}

impl Catalog {
    /// 更新时排除被替代的包。启用之前和装配时共用容量判断。
    pub(crate) fn accepts(&self, pkg: &Package) -> bool {
        self.fits(pkg.id(), &pkg.resources().languages)
    }

    fn fits(&self, owner_id: &str, languages: &BTreeMap<String, Language>) -> bool {
        let mut ids: BTreeSet<_> = self
            .language_ids
            .iter()
            .filter(|(owner, _)| owner.as_str() != owner_id)
            .flat_map(|(_, ids)| ids.iter())
            .collect();
        ids.extend(languages.keys());
        ids.len() <= inlay_syntax::runtime::MAX_LANGUAGES
    }

    /// 只重新识别原来或现在有扩展规则的文档，保留手工语言和无关文档的 revision。
    pub(crate) fn refresh_documents(&self, editor: &mut inlay_editor::Editor) {
        for doc in &mut editor.documents {
            if doc.chosen_language().is_some() {
                continue;
            }
            let custom = doc.highlighter.syntax_name().is_some();
            let Some(name) = doc
                .path
                .as_deref()
                .filter(|_| !doc.is_pending())
                .and_then(inlay_editor::file_name)
            else {
                // 占位标签打开时曾按文件名设置语法，实际加载后会再识别。
                // 避免这些不可见文档把已卸载的整个注册表留在内存中。
                if custom {
                    doc.highlighter = inlay_syntax::Highlighter::new(doc.highlighter.language());
                }
                continue;
            };
            if self
                .syntax
                .as_ref()
                .is_some_and(|s| s.owns(&doc.highlighter))
            {
                continue;
            }
            if custom || self.syntax.as_ref().is_some_and(|s| s.matches(&name)) {
                let name = name.into_owned();
                doc.set_language(&name);
            }
        }
    }

    /// 从同一配置目录复用已验证的不可变快照，主题热重载只需重新核对安装索引。
    pub(crate) fn load(
        path: &Path,
        previous: Option<&Arc<Self>>,
        themes: &mut Themes,
        problems: &mut Vec<String>,
    ) -> Arc<Self> {
        let store = Store::beside(path);
        let catalog = store
            .startup_index()
            .and_then(|index| {
                let stamps = index
                    .entries()
                    .iter()
                    .filter(|e| e.enabled())
                    .filter_map(|e| store.stamp(e).map(|s| (e.id().to_owned(), s)))
                    .collect();
                if let Some(cache) = previous
                    && cache.index == index
                    && cache.stamps == stamps
                    && cache.failed.is_empty()
                {
                    return Ok(cache.clone());
                }
                let mut catalog = Self {
                    stamps,
                    ..Self::default()
                };
                catalog.assemble(&store, index, previous.map(Arc::as_ref))?;
                Ok(Arc::new(catalog))
            })
            .unwrap_or_else(|e| {
                problems.push(e);
                previous.cloned().unwrap_or_default()
            });
        for (id, message) in &catalog.failed {
            problems.push(format!("{id} · {message}"));
        }
        for package in catalog.prepared.values() {
            for theme in &package.themes {
                themes.contribute(theme.clone());
            }
        }
        catalog
    }

    pub(crate) fn fallback(&self, id: &str) -> Option<&str> {
        if !self.failed.contains_key(id) {
            return None;
        }
        self.prepared.get(id).map(|c| c.version.as_str())
    }

    fn assemble(
        &mut self,
        store: &Store,
        index: Index,
        previous: Option<&Self>,
    ) -> Result<(), String> {
        let mut icons = IconMap::new();
        for entry in index.entries().iter().filter(|e| e.enabled()) {
            let id = entry.id();
            let cached = previous
                .filter(|c| {
                    c.index.entries().contains(entry)
                        && !c.failed.contains_key(id)
                        && self
                            .stamps
                            .get(id)
                            .is_some_and(|s| c.stamps.get(id) == Some(s))
                })
                .and_then(|c| c.prepared.get(id))
                .cloned();
            let loaded = match cached {
                Some(cached) => Ok(cached),
                None => self.resolve(store, entry),
            };
            let package = match loaded {
                Ok(item) => item,
                Err(error) => {
                    self.failed.insert(id.to_owned(), error);
                    continue;
                }
            };
            if !self.fits(id, &package.languages) {
                self.failed
                    .insert(id.to_owned(), "too many language definitions".into());
                continue;
            }
            for (language_id, language) in &package.languages {
                self.language_ids
                    .entry(id.to_owned())
                    .or_default()
                    .insert(language_id.clone());
                for name in language
                    .files
                    .iter()
                    .cloned()
                    .chain(language.extensions.iter().map(|s| format!("*.{s}")))
                {
                    self.languages.insert(name, id.to_owned());
                }
            }
            icons.extend(package.icons.clone());
            // 后启用的扩展覆盖同一命令或键，禁用后重新装配可恢复被覆盖的定义。
            let bindings = package.keys.to_config(keymap::Os::CURRENT);
            let has_keys = !bindings.is_empty();
            merge_shortcuts(&mut self.shortcuts, bindings);
            self.enabled.push((
                id.to_owned(),
                package.version.clone(),
                [
                    !package.themes.is_empty(),
                    !package.icons.is_empty(),
                    !package.languages.is_empty(),
                    has_keys,
                ],
                entry
                    .fingerprint(self.failed.contains_key(id))
                    .ok_or("missing extension snapshot")?
                    .to_owned(),
            ));
            self.prepared.insert(id.to_owned(), package);
        }
        self.index = index;
        self.icons = (!icons.is_empty()).then(|| Arc::new(icons));
        if !self.language_ids.is_empty() {
            if let Some(cached) = previous.filter(|p| self.same_syntax(p)) {
                self.syntax = cached.syntax.clone();
            } else {
                let mut syntax = Associations::default();
                for package in self.syntax_packages() {
                    inlay_modules::LanguageProvider::provide(package.as_ref(), &mut syntax)?;
                }
                self.syntax = Some(Arc::new(syntax));
            }
        }
        Ok(())
    }

    fn resolve(&mut self, store: &Store, entry: &Entry) -> Result<Arc<Checked>, String> {
        let read = |previous| {
            store
                .declarations(entry, previous)
                .and_then(|pkg| check(&pkg))
                .map(Arc::new)
        };
        match read(false) {
            Err(message) if entry.can_fallback() => {
                let old = read(true).map_err(|e| format!("{message} · {e}"))?;
                self.failed.insert(entry.id().to_owned(), message);
                Ok(old)
            }
            result => result,
        }
    }

    fn syntax_packages(&self) -> impl Iterator<Item = &Arc<Checked>> {
        self.enabled
            .iter()
            .filter(|(_, _, c, _)| c[2])
            .filter_map(|(id, ..)| self.prepared.get(id))
    }

    fn same_syntax(&self, other: &Self) -> bool {
        let mut earlier = other.syntax_packages();
        self.syntax_packages()
            .all(|item| earlier.next().is_some_and(|old| Arc::ptr_eq(item, old)))
            && earlier.next().is_none()
    }

    /// 只有选择变化才显式刷新，不在绘制期间调用。
    pub(crate) fn activate(&self, config: &inlay_config::Config) -> Vec<String> {
        ICONS.with_borrow_mut(|slot| *slot = self.icons.clone());
        Associations::install(self.syntax.clone());
        self.install_keys(config)
    }

    pub(crate) fn install_keys(&self, config: &inlay_config::Config) -> Vec<String> {
        if self.shortcuts.is_empty() {
            return keymap::install_from(config);
        }
        let mut effective = self.shortcuts.clone();
        merge_shortcuts(&mut effective, config.shortcuts.clone());
        keymap::install_bindings(config, &effective)
    }
}

fn merge_shortcuts(dest: &mut Shortcuts, src: Shortcuts) {
    let keys: Vec<_> = src
        .values()
        .flatten()
        .filter_map(|s| keymap::parse_spec(s))
        .collect();
    dest.retain(|_, specs| {
        specs.retain(|s| {
            keymap::parse_spec(s)
                .is_some_and(|s| !keys.iter().any(|&other| keymap::clashes(s, other)))
        });
        !specs.is_empty()
    });
    dest.extend(src);
}
