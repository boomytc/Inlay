//! 在资源加载线程校验所有声明，随后在同一个 UI 事件内切换贡献表。
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use inlay_extensions::{Candidate, Icon, Index, Package, Store};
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
pub(crate) struct Checked {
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

impl inlay_modules::LanguageProvider<&mut Associations> for Resources<'_> {
    type Output = Result<(), String>;
    fn provide(&self, syntax: &mut Associations) -> Self::Output {
        for language in self.0.resources().languages.values() {
            syntax.register(&language.file, &language.text)?;
        }
        Ok(())
    }
}

pub(crate) fn check(package: &Package) -> Result<Checked, String> {
    use inlay_modules::{IconProvider, KeymapProvider, ThemeProvider};
    let input = Resources(package);
    Ok(Checked {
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
    pub(crate) failed: BTreeSet<String>,
    pub(crate) enabled: Vec<(String, String, [bool; 4])>,
    pub(crate) languages: BTreeMap<String, String>,
    pub(crate) language_ids: BTreeMap<String, BTreeSet<String>>,
    pub(crate) syntax: Option<Arc<Associations>>,
    pub(crate) icons: Option<Arc<IconMap>>,
    pub(crate) shortcuts: Shortcuts,
}

impl PartialEq for Catalog {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && self.failed == other.failed
    }
}

impl Catalog {
    /// 更新时排除被替代的包。启用之前和装配时共用容量判断。
    pub(crate) fn accepts(&self, pkg: &Package) -> bool {
        let mut ids: BTreeSet<_> = self
            .language_ids
            .iter()
            .filter(|(owner, _)| owner.as_str() != pkg.id())
            .flat_map(|(_, ids)| ids.iter())
            .collect();
        ids.extend(pkg.resources().languages.keys());
        ids.len() <= inlay_syntax::runtime::MAX_LANGUAGES
    }

    /// 只重新识别原来或现在有扩展规则的文档，保留手工语言和无关文档的 revision。
    pub(crate) fn refresh_documents(&self, editor: &mut inlay_editor::Editor) {
        for doc in &mut editor.documents {
            if doc.chosen_language().is_some() || doc.is_pending() {
                continue;
            }
            let Some(name) = doc.path.as_deref().and_then(inlay_editor::file_name) else {
                continue;
            };
            if doc.highlighter.syntax_name().is_some()
                || self.syntax.as_ref().is_some_and(|s| s.matches(&name))
            {
                let name = name.into_owned();
                doc.set_language(&name);
            }
        }
    }

    pub(crate) fn load(path: &Path, themes: &mut Themes, problems: &mut Vec<String>) -> Self {
        let store = Store::beside(path);
        let index = match store.index() {
            Ok(index) => index,
            Err(e) => {
                problems.push(e);
                return Self::default();
            }
        };
        let mut catalog = Self::default();
        let mut syntax = Associations::default();
        let mut icons = IconMap::new();
        for entry in index.entries().iter().filter(|e| e.enabled()) {
            let result = store.package(entry, false).and_then(|package| {
                let Checked {
                    themes: additional,
                    icons: declared,
                    keys,
                } = check(&package)?;
                let resources = package.resources();
                if !catalog.accepts(&package) {
                    return Err("too many language definitions".into());
                }
                inlay_modules::LanguageProvider::provide(&Resources(&package), &mut syntax)?;
                for (id, language) in &resources.languages {
                    catalog
                        .language_ids
                        .entry(entry.id().to_owned())
                        .or_default()
                        .insert(id.clone());
                    for name in language
                        .files
                        .iter()
                        .cloned()
                        .chain(language.extensions.iter().map(|s| format!("*.{s}")))
                    {
                        catalog.languages.insert(name, entry.id().to_owned());
                    }
                }
                for theme in additional {
                    themes.contribute(theme);
                }
                icons.extend(declared);
                // 后启用的扩展覆盖同一命令或键，禁用后重新装配可恢复被覆盖的定义。
                merge_shortcuts(&mut catalog.shortcuts, keys.to_config(keymap::Os::CURRENT));
                catalog.enabled.push((
                    entry.id().to_owned(),
                    entry.version().to_owned(),
                    [
                        !resources.themes.is_empty(),
                        !resources.icons.is_empty(),
                        !resources.languages.is_empty(),
                        !resources.shortcuts.is_empty(),
                    ],
                ));
                Ok(())
            });
            if let Err(e) = result {
                catalog.failed.insert(entry.id().to_owned());
                problems.push(format!("{} · {e}", entry.id()));
            }
        }
        catalog.index = index;
        catalog.icons = (!icons.is_empty()).then(|| Arc::new(icons));
        catalog.syntax = (!catalog.language_ids.is_empty()).then(|| Arc::new(syntax));
        catalog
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
