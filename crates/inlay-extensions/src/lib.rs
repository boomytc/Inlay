//! 本地声明式扩展。安装只读取清单列出的数据文件，确认后发布已校验的同一份字节。
//! 只按私有索引打开内容寻址的快照，用户配置、工作区和命令行不提供可执行入口。

mod manifest;
mod resources;
mod store;

use inlay_config::Json;
pub use resources::{Contributions, Icon, Language};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
pub use store::{Change, Entry, Index, Store};

/// 单个清单或数据文件上限。与运行时语言定义的容量一致。
const MAX_FILE: usize = inlay_syntax::runtime::MAX_DEFINITION_BYTES;
/// 限制一份包在等待确认时占用的空间（UTF-8 字节）。
const MAX_TOTAL: usize = 16 * MAX_FILE;
const MAX_RESOURCES: usize = 64;
const MAX_SNAPSHOT: usize = 7 * MAX_TOTAL;
const MANIFEST: &str = "manifest.json";

/// 经过格式和路径校验的扩展。只公开声明资源的只读视图。
#[derive(Debug)]
pub struct Package {
    id: String,
    version: String,
    name: String,
    resources: Contributions,
}

impl Package {
    /// 小写的 publisher.name。
    pub fn id(&self) -> &str {
        &self.id
    }
    /// 人类可读的标题。
    pub fn name(&self) -> &str {
        &self.name
    }
    /// 三段版本号。
    pub fn version(&self) -> &str {
        &self.version
    }
    /// 在安装、回退和重新启用之前检查完整语法，不修改当前注册表。
    ///
    /// # Errors
    ///
    /// 语法规则编译失败时返回对应位置。
    pub fn validate_syntax(&self) -> Result<(), String> {
        for language in self.resources.languages.values() {
            inlay_syntax::LanguageRegistry::validate_definition(&language.file, &language.text)?;
        }
        Ok(())
    }

    /// 已校验的四类声明。
    pub fn resources(&self) -> &Contributions {
        &self.resources
    }
}

/// 已读入的待安装扩展。预览与提交期间不再依赖原目录。
#[derive(Debug)]
pub struct Candidate {
    package: Package,
    bytes: String,
}

impl Candidate {
    /// 从用户明确指定的本地文件夹中导入扩展。
    ///
    /// # Errors
    ///
    /// 拒绝不受支持的清单和越界路径，读取出错时提供受影响文件名。
    pub fn read(folder: &Path) -> Result<Self, String> {
        let root = inlay_config::files::canonicalize(folder).map_err(|e| e.to_string())?;
        let mut files = BTreeMap::new();
        let package = Package::parse(|relative| {
            let path = checked_path(&root, relative)?;
            let text = read_file(&path, MAX_FILE)?;
            files.insert(relative.to_owned(), Json::String(text.clone()));
            Ok(text)
        })?;
        package.validate_syntax()?;
        Ok(Self {
            package,
            bytes: Json::Object(files).compact(),
        })
    }

    /// 用于安装预览和应用层校验。
    pub fn package(&self) -> &Package {
        &self.package
    }
}

impl Package {
    fn parse(mut load: impl FnMut(&str) -> Result<String, String>) -> Result<Self, String> {
        let source = load(MANIFEST)?;
        let mut remaining = MAX_TOTAL - source.len();
        let manifest = manifest::parse(&source)?;
        let mut resources = Contributions::default();
        let mut registry = inlay_syntax::LanguageRegistry::new();
        for (kind, file) in manifest.files {
            let text = load(&file)?;
            remaining = remaining
                .checked_sub(text.len())
                .ok_or("extension exceeds 1 MiB")?;
            resources
                .add(kind, &file, text, &mut registry)
                .map_err(|message| format!("{file} · {message}"))?;
        }
        Ok(Self {
            id: manifest.id,
            version: manifest.version,
            name: manifest.name,
            resources,
        })
    }
}

fn digest(bytes: &str) -> String {
    format!("{:x}", Sha256::digest(bytes.as_bytes()))
}

fn json(text: &str) -> Result<Json, String> {
    Json::parse_unique(text).ok_or_else(|| "expected valid JSON without duplicate keys".into())
}

fn checked_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let mut path = root.to_owned();
    for part in relative.split('/') {
        path.push(part);
        let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("{relative} · {e}"))?;
        if meta.is_symlink() {
            return Err(format!("symbolic link · {relative}"));
        }
    }
    // Windows 的目录联接不一定是符号链接，解析后再次检查是否在源目录内。
    let path = inlay_config::files::canonicalize(&path).map_err(|e| format!("{relative} · {e}"))?;
    if !path.starts_with(root) {
        return Err(format!("path outside extension · {relative}"));
    }
    Ok(path)
}

fn read_file(path: &Path, limit: usize) -> Result<String, String> {
    let read = || {
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.len() > limit as u64 {
            return Err(std::io::Error::other(
                "expected a regular file within size limit",
            ));
        }
        let mut text = String::new();
        std::fs::File::open(path)?
            .take(limit as u64 + 1)
            .read_to_string(&mut text)?;
        if text.len() > limit {
            return Err(std::io::Error::other("file exceeds size limit"));
        }
        Ok(text)
    };
    read().map_err(|e| format!("{} · {e}", path.display()))
}

fn strict<'a>(value: &'a Json, keys: &[&str]) -> Result<&'a BTreeMap<String, Json>, String> {
    let fields = value.as_object().ok_or("expected an object")?;
    if let Some(unexpected) = fields.keys().find(|k| !keys.contains(&k.as_str())) {
        return Err(format!("unsupported field {unexpected}"));
    }
    Ok(fields)
}

fn label(value: &Json, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Json::as_str)
        .filter(|s| s.len() <= 128 && !s.trim().is_empty() && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| format!("invalid {key}"))
}

#[cfg(test)]
mod tests;
