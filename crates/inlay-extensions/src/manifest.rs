//! 扩展 API v1 的清单。所有可识别的贡献种类都列在这里。
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Theme,
    Icon,
    Syntax,
    Keymap,
}

pub(super) struct Manifest {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) version: String,
    pub(super) files: Vec<(Kind, String)>,
}

fn slug(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(super) fn valid_id(id: &str) -> bool {
    inlay_modules::ModuleId::extension(id).is_some()
}

pub(super) fn version(value: &Json) -> Result<String, String> {
    let value = label(value, "version")?;
    if value.split('.').count() == 3
        && value
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        Ok(value)
    } else {
        Err("expected version x.y.z".into())
    }
}

/// 限制在各类贡献专有的一级目录。分隔符、盘符和 Windows 设备名都不能改变寻址方式。
fn resource_name(path: &str, kind: &str) -> bool {
    let suffix = if kind == "languages" {
        ".syntax"
    } else {
        ".json"
    };
    let Some(stem) = path
        .strip_prefix(kind)
        .and_then(|p| p.strip_prefix('/'))
        .and_then(|p| p.strip_suffix(suffix))
    else {
        return false;
    };
    if !slug(stem) || stem.len() > 80 {
        return false;
    }
    !matches!(stem, "aux" | "nul" | "prn" | "con")
        && !(stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.ends_with(|c: char| c.is_ascii_digit()))
}

pub(super) fn parse(source: &str) -> Result<Manifest, String> {
    let root = json(source)?;
    strict(
        &root,
        &[
            "schemaVersion",
            "apiVersion",
            "id",
            "name",
            "publisher",
            "version",
            "contributes",
        ],
    )?;
    for k in ["schemaVersion", "apiVersion"] {
        if root.get(k).and_then(Json::as_number) != Some(1.0) {
            return Err(format!("unsupported {k}"));
        }
    }
    let id = label(&root, "id")?;
    if !valid_id(&id)
        || id.split_once('.').map(|p| p.0) != Some(label(&root, "publisher")?.as_str())
    {
        return Err("expected publisher.name outside the inlay namespace".into());
    }
    let fields = root
        .get("contributes")
        .ok_or("missing contributes")?
        .as_object()
        .ok_or("expected contributes object")?;
    let mut files = Vec::new();
    let mut seen = BTreeSet::new();
    for (kind, entries) in fields {
        let class = match kind.as_str() {
            "themes" => Kind::Theme,
            "icons" => Kind::Icon,
            "languages" => Kind::Syntax,
            "keymaps" => Kind::Keymap,
            _ => return Err(format!("unsupported contribution {kind}")),
        };
        for entry in entries.as_array().ok_or("expected file list")? {
            let path = entry.as_str().ok_or("expected relative path")?;
            if files.len() >= MAX_RESOURCES || !resource_name(path, kind) || !seen.insert(path) {
                return Err(format!(
                    "invalid path, duplicate or too many files · {path}"
                ));
            }
            files.push((class, path.to_string()));
        }
    }
    if files.is_empty() {
        return Err("missing extension resources".into());
    }
    Ok(Manifest {
        id,
        name: label(&root, "name")?,
        version: version(&root)?,
        files,
    })
}
