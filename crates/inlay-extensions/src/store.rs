//! 只有索引决定哪些版本可见。包按内容摘要保存，只在索引提交后回收已不再被引用的旧快照。
mod routes;

use super::*;
use inlay_config::files::{create_temporary, replace_file, sync_dir, sync_file};
use std::io::Write;
use std::sync::Arc;

const INDEX: &str = "index.json";
const MAX_PACKAGES: usize = 64;

/// 一份快照的身份，足以启动设置页面而不打开停用扩展的任何资源。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    name: String,
    version: String,
    hash: String,
    routes: Option<String>,
}

impl Version {
    fn parse(v: &Json) -> Result<Self, String> {
        strict(v, &["name", "version", "hash", "routes"])?;
        let checksum = |key| {
            let hash = label(v, key)?;
            if hash.len() != 64
                || !hash
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            {
                return Err("invalid content hash".to_owned());
            }
            Ok(hash)
        };
        Ok(Self {
            name: label(v, "name")?,
            version: manifest::version(v)?,
            hash: checksum("hash")?,
            routes: v.get("routes").map(|_| checksum("routes")).transpose()?,
        })
    }

    fn json(&self) -> Json {
        let mut fields = BTreeMap::from([
            ("name".to_owned(), Json::String(self.name.clone())),
            ("version".to_owned(), Json::String(self.version.clone())),
            ("hash".to_owned(), Json::String(self.hash.clone())),
        ]);
        if let Some(routes) = &self.routes {
            fields.insert("routes".into(), Json::String(routes.clone()));
        }
        Json::Object(fields)
    }
}

/// 安装记录。目录位置由宿主确定，索引中没有外部文件路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    id: String,
    enabled: bool,
    current: Version,
    previous: Option<Version>,
    previous_enabled: bool,
}

impl Entry {
    /// 记录的扩展标识。
    pub fn id(&self) -> &str {
        &self.id
    }
    /// 名称。
    pub fn name(&self) -> &str {
        &self.current.name
    }
    /// 当前版本。
    pub fn version(&self) -> &str {
        &self.current.version
    }
    /// 实际使用版本的内容摘要。同版本重装不同内容时也会改变。
    pub fn fingerprint(&self, previous: bool) -> Option<&str> {
        if previous {
            self.previous.as_ref().map(|v| v.hash.as_str())
        } else {
            Some(&self.current.hash)
        }
    }
    /// 上一版本，可用来回退。
    pub fn previous(&self) -> Option<&str> {
        self.previous.as_ref().map(|v| v.version.as_str())
    }
    /// 仅曾由用户明确启用的旧版本才可在当前数据损坏时自动接替。
    /// 早期索引没有记录这一选择时，需要用户确认回退。
    pub fn can_fallback(&self) -> bool {
        self.enabled && self.previous_enabled && self.previous.is_some()
    }

    /// 用户是否启用此扩展。运行时校验失败时不加载贡献。
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    fn json(&self) -> Json {
        Json::object([
            ("id", Json::String(self.id.clone())),
            ("enabled", Json::Bool(self.enabled)),
            ("current", self.current.json()),
            ("previousEnabled", Json::Bool(self.previous_enabled)),
            (
                "previous",
                self.previous.as_ref().map_or(Json::Null, Version::json),
            ),
        ])
    }

    fn parse(v: &Json) -> Result<Self, String> {
        strict(
            v,
            &["id", "enabled", "current", "previous", "previousEnabled"],
        )?;
        let id = label(v, "id")?;
        if !manifest::valid_id(&id) {
            return Err("invalid extension id".into());
        }
        let enabled = v
            .get("enabled")
            .and_then(Json::as_bool)
            .ok_or("missing enabled")?;
        let current = Version::parse(v.get("current").ok_or("missing current")?)?;
        let previous = match v.get("previous") {
            Some(Json::Null) | None => None,
            Some(value) => Some(Version::parse(value)?),
        };
        let previous_enabled = match v.get("previousEnabled") {
            Some(Json::Bool(yes)) if !yes || previous.is_some() => *yes,
            None => false,
            _ => return Err("invalid previousEnabled".into()),
        };
        Ok(Self {
            id,
            enabled,
            current,
            previous,
            previous_enabled,
        })
    }
}

/// 已安装的扩展，按用户选择顺序记录，最近一次启用的排在最后。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index(Vec<Entry>);

impl Index {
    /// 已安装的记录。
    pub fn entries(&self) -> &[Entry] {
        &self.0
    }

    fn read(source: &str) -> Result<Self, String> {
        let fields = json(source)?;
        strict(&fields, &["schemaVersion", "extensions"])?;
        if fields.get("schemaVersion").and_then(Json::as_number) != Some(1.0) {
            return Err("unsupported extension index".into());
        }
        let entries = fields
            .get("extensions")
            .and_then(Json::as_array)
            .filter(|entries| entries.len() <= MAX_PACKAGES)
            .ok_or("invalid extension index")?;
        let mut ids = BTreeSet::new();
        let mut records = Vec::new();
        for e in entries {
            let entry = Entry::parse(e)?;
            if !ids.insert(entry.id.clone()) {
                return Err("duplicate extension id".into());
            }
            records.push(entry);
        }
        Ok(Self(records))
    }

    fn encoded(&self) -> String {
        Json::object([
            ("schemaVersion", Json::Number(1.0)),
            (
                "extensions",
                Json::Array(self.0.iter().map(Entry::json).collect()),
            ),
        ])
        .compact()
    }

    fn hashes(&self) -> impl Iterator<Item = &str> {
        self.0
            .iter()
            .flat_map(|entry| std::iter::once(&entry.current).chain(entry.previous.as_ref()))
            .map(|v| v.hash.as_str())
    }

    fn take(&mut self, id: &str) -> Result<Entry, String> {
        let pos = self
            .0
            .iter()
            .position(|e| e.id == id)
            .ok_or("extension not installed")?;
        Ok(self.0.remove(pos))
    }
}

/// 一次明确的用户选择。
#[derive(Clone, Debug)]
pub enum Change {
    /// 安装已预览的扩展，第二个值表示是否一并启用。
    Install(Arc<Candidate>, bool),
    /// 设置启用状态。
    Enable(String, bool),
    /// 交换当前版本和上一版本。
    Rollback(String),
    /// 移除当前版本和上一版本。
    Uninstall(String),
}

/// 由宿主指定的本地扩展根目录（便携版位于其 data 目录）。
#[derive(Debug, Clone)]
pub struct Store(PathBuf);

impl Store {
    /// 与用户配置同级。只根据宿主提供的配置文件位置确定根目录。
    pub fn beside(config: &Path) -> Self {
        Self(config.with_file_name("extensions"))
    }

    fn path(&self, hash: &str) -> PathBuf {
        self.0.join(format!("{hash}.json"))
    }

    /// 读安装索引。从未安装时不创建任何文件。
    ///
    /// # Errors
    ///
    /// 结构无效时停止加载，不把错误解释成空索引。
    pub fn index(&self) -> Result<Index, String> {
        let file = self.0.join(INDEX);
        match std::fs::symlink_metadata(&self.0) {
            Ok(meta) if !meta.is_dir() => return Err("invalid extension root".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Index::default()),
            _ => {}
        }
        if matches!(std::fs::symlink_metadata(&file),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Ok(Index::default());
        }
        Index::read(&read_file(&file, MAX_TOTAL)?)
    }

    /// 复用已校验的内容前检查文件状态。该信息只用于决定何时丢掉缓存，
    /// 不替代读取快照时的摘要和身份校验。
    pub fn stamp(&self, entry: &Entry) -> Option<(u64, std::time::SystemTime)> {
        let file = std::fs::symlink_metadata(self.path(&entry.current.hash)).ok()?;
        if !file.is_file() {
            return None;
        }
        Some((file.len(), file.modified().ok()?))
    }

    /// 校验内容摘要再读取当前版本或旧版本。
    ///
    /// # Errors
    ///
    /// 缺失、损坏或不兼容时保留文件，交给宿主显示不可用原因。
    pub fn package(&self, entry: &Entry, previous: bool) -> Result<Package, String> {
        let version = entry.snapshot(previous)?;
        let text = self.snapshot_text(&version.hash)?;
        Self::decode(entry, version, &text)
    }

    fn snapshot_text(&self, hash: &str) -> Result<String, String> {
        let text = read_file(&self.path(hash), MAX_SNAPSHOT)?;
        if digest(&text) != hash {
            return Err("extension checksum mismatch".into());
        }
        Ok(text)
    }

    fn decode(entry: &Entry, version: &Version, text: &str) -> Result<Package, String> {
        let files = json(text)?;
        let package = Package::parse(|file| {
            files
                .get(file)
                .and_then(Json::as_str)
                .filter(|s| s.len() <= MAX_FILE)
                .map(str::to_owned)
                .ok_or_else(|| format!("missing {file}"))
        })?;
        if package.id != entry.id
            || package.version != version.version
            || package.name != version.name
        {
            return Err("extension identity mismatch".into());
        }
        Ok(package)
    }

    fn write_lock(&self) -> Result<std::fs::File, String> {
        std::fs::create_dir_all(&self.0).map_err(|e| e.to_string())?;
        if !std::fs::symlink_metadata(&self.0).is_ok_and(|m| m.is_dir()) {
            return Err("invalid extension root".into());
        }
        let lock_path = self.0.join("index.lock");
        if std::fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file()) {
            return Err("invalid extension lock".into());
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        Ok(lock)
    }

    /// 在锁内再次比较用户确认时的索引，先落盘数据，再原子替换索引。
    ///
    /// # Errors
    ///
    /// 选择已失效、校验或写入失败时不改变现有索引。
    pub fn commit(&self, expected: &Index, change: &Change) -> Result<Index, String> {
        let _lock = self.write_lock()?;
        let mut next = self.index()?;
        if &next != expected {
            return Err("extensions changed; reopen the extension manager".into());
        }
        let mut staged = None;
        match change {
            Change::Install(candidate, enabled) => {
                let package = candidate.package();
                let old = next.take(package.id()).ok();
                if next.0.len() >= MAX_PACKAGES {
                    return Err("too many installed extensions".into());
                }
                let hash = digest(&candidate.bytes);
                let path = self.path(&hash);
                // 重装同一内容或修复损坏版本时，不让坏快照挤掉最后一份可用版本。
                let (previous, previous_enabled) = match old {
                    None => (None, false),
                    Some(e) if e.current.hash == hash || self.package(&e, false).is_err() => {
                        if e.previous.as_ref().is_some_and(|p| p.hash == hash) {
                            (None, false)
                        } else {
                            (e.previous, e.previous_enabled)
                        }
                    }
                    Some(e) => (Some(e.current), e.enabled),
                };
                if !path.try_exists().map_err(|e| e.to_string())? {
                    staged = Some(hash.clone());
                }
                atomic(&path, &candidate.bytes)?;
                let routes = self.write_routes(&hash, &candidate.bytes).ok();
                next.0.push(Entry {
                    id: package.id.clone(),
                    enabled: *enabled,
                    current: Version {
                        name: package.name.clone(),
                        version: package.version.clone(),
                        hash,
                        routes,
                    },
                    previous,
                    previous_enabled,
                });
            }
            Change::Enable(id, enabled) => {
                let mut entry = next.take(id)?;
                if *enabled {
                    self.package(&entry, false)?;
                }
                entry.enabled = *enabled;
                next.0.push(entry);
            }
            Change::Rollback(id) => {
                let mut entry = next.take(id)?;
                self.package(&entry, true)?;
                entry.previous_enabled = entry.enabled;
                std::mem::swap(
                    &mut entry.current,
                    entry.previous.as_mut().ok_or("no previous version")?,
                );
                next.0.push(entry);
            }
            Change::Uninstall(id) => {
                next.take(id)?;
            }
        }
        if let Err(error) = atomic(&self.0.join(INDEX), &next.encoded()) {
            if let Some(hash) = staged {
                self.remove_snapshot(&hash);
            }
            return Err(error);
        }
        for hash in expected
            .hashes()
            .filter(|old| !next.hashes().any(|new| new == *old))
        {
            self.remove_snapshot(hash);
        }
        Ok(next)
    }
}

fn atomic(path: &Path, text: &str) -> Result<(), String> {
    let save = || -> std::io::Result<()> {
        let folder = path
            .parent()
            .ok_or_else(|| std::io::Error::other("missing extension directory"))?;
        let (temp, mut file) = create_temporary(folder, "extension", true)?;
        let result = (|| {
            file.write_all(text.as_bytes())?;
            sync_file(&file)?;
            drop(file);
            replace_file(&temp, path)?;
            sync_dir(folder);
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    };
    save().map_err(|e| format!("{} · {e}", path.display()))
}
