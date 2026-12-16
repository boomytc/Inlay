//! 资源格式和声明位置。主题令牌与快捷键命令还需要宿主的内置表校验。
use super::manifest::Kind;
use super::*;

/// 声明式贡献。每个键在同一个扩展中只允许声明一次。
#[derive(Default, Debug)]
pub struct Contributions {
    /// 主题文件名（无扩展名）及配色 JSON。
    pub themes: BTreeMap<String, String>,
    /// 文件扩展名与文件图标。
    pub icons: BTreeMap<String, Icon>,
    /// 语言标识与规则。
    pub languages: BTreeMap<String, Language>,
    /// 已有命令的快捷键写法，与用户设置相同。
    pub shortcuts: BTreeMap<String, Vec<String>>,
}

/// 一个文件图标，仅允许内置图元或 16×16 范围内的折线。
#[derive(Debug, Clone)]
pub struct Icon {
    /// 内置图标名称；折线时为 None。
    pub glyph: Option<String>,
    /// 自绘折线的像素点。
    pub points: Vec<(u8, u8)>,
    /// 明暗两套 RGB 颜色（深色主题在前）。
    pub colors: [u32; 2],
}

pub use inlay_syntax::runtime::SyntaxDefinition as Language;

fn extension(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'+')
        })
}

fn color(entry: &Json, key: &str) -> Result<u32, String> {
    entry
        .get(key)
        .and_then(Json::as_str)
        .and_then(|s| s.strip_prefix('#'))
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u32::from_str_radix(s, 16).ok())
        .ok_or_else(|| format!("expected #RRGGBB for {key}"))
}

fn icon(entry: &Json) -> Result<Icon, String> {
    strict(entry, &["glyph", "points", "dark", "light"])?;
    let colors = [color(entry, "dark")?, color(entry, "light")?];
    let mut points = Vec::new();
    let glyph = match (entry.get("glyph"), entry.get("points")) {
        (Some(value), None) => Some(value.as_str().ok_or("expected glyph name")?.to_owned()),
        (None, Some(value)) => {
            let values = value
                .as_array()
                .filter(|p| (2..=16).contains(&p.len()))
                .ok_or("expected 2–16 points")?;
            for point in values {
                let pair = point
                    .as_array()
                    .filter(|p| p.len() == 2)
                    .ok_or("expected [x,y]")?;
                let pixel = |v: &Json| {
                    v.as_number()
                        .filter(|n| (0.0..=15.0).contains(n) && n.fract() == 0.0)
                        .map(|n| n as u8)
                        .ok_or("expected a coordinate in 0..=15")
                };
                points.push((pixel(&pair[0])?, pixel(&pair[1])?));
            }
            None
        }
        _ => return Err("require exactly one of glyph or points".into()),
    };
    Ok(Icon {
        glyph,
        points,
        colors,
    })
}

impl Contributions {
    pub(super) fn add(&mut self, kind: Kind, path: &str, text: String) -> Result<(), String> {
        if matches!(kind, Kind::Syntax) {
            let file = PathBuf::from(path);
            let def = Language::parse(&file, &text)?;
            let id = def.id.clone();
            if inlay_syntax::find(&id).is_some() || self.languages.contains_key(&id) {
                return Err(format!("reserved or duplicate language id {id}"));
            }
            if def.name.is_empty()
                || def.name.len() > 128
                || def.name.chars().any(char::is_control)
                || def.extensions.is_empty() && def.files.is_empty()
                || def.extensions.iter().any(|s| !extension(s))
                || def.files.iter().any(|s| {
                    s.is_empty() || s.contains(['/', '\\']) || s.chars().any(char::is_control)
                })
                || !def.interpreters.is_empty()
                || !def.prefixes.is_empty()
                || def.extends.is_some()
            {
                return Err(
                    "expected a self-contained syntax definition with name and extensions or files"
                        .into(),
                );
            }
            let invalid =
                |s: &str| s.trim().is_empty() || s.len() > 64 || s.chars().any(char::is_control);
            if def.line_comments.iter().any(|s| invalid(s))
                || def
                    .block_comments
                    .iter()
                    .any(|(a, b)| invalid(a) || invalid(b))
                || def.editing.indent_unit.as_deref().is_some_and(|unit| {
                    unit != "\t"
                        && (!(1..=8).contains(&unit.len()) || !unit.bytes().all(|b| b == b' '))
                })
                || def
                    .editing
                    .indent_after
                    .as_ref()
                    .is_some_and(|s| s.chars().count() > 32 || s.chars().any(char::is_control))
            {
                return Err("invalid comment or indentation rule".into());
            }
            self.languages.insert(id, def);
            return Ok(());
        }
        let value = json(&text)?;
        let fields = value
            .as_object()
            .filter(|f| !f.is_empty())
            .ok_or("expected non-empty object")?;
        match kind {
            Kind::Theme => {
                let id = Path::new(path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or("missing theme id")?;
                self.themes.insert(id.into(), text);
            }
            Kind::Icon => {
                for (name, desc) in fields {
                    if !extension(name)
                        || self.icons.len() >= 256
                        || self.icons.insert(name.clone(), icon(desc)?).is_some()
                    {
                        return Err(format!("invalid, excessive or duplicate icon · {name}"));
                    }
                }
            }
            Kind::Keymap => {
                for (command, keys) in fields {
                    let keys = keys
                        .as_array()
                        .filter(|v| (1..=8).contains(&v.len()))
                        .ok_or("expected shortcut array")?;
                    let keys = keys
                        .iter()
                        .map(|s| {
                            s.as_str()
                                .filter(|s| s.len() <= 80)
                                .map(str::to_owned)
                                .ok_or("invalid key")
                        })
                        .collect::<Result<_, _>>()?;
                    if self.shortcuts.len() >= 256
                        || self.shortcuts.insert(command.clone(), keys).is_some()
                    {
                        return Err(format!("excessive or duplicate command {command}"));
                    }
                }
            }
            Kind::Syntax => unreachable!(),
        }
        Ok(())
    }
}
