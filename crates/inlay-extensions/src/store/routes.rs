//! 安装时单独写一份按内容校验的贡献目录。语法只留语言关联和编辑指令，
//! 主题只留紧凑配色声明。完整快照始终用于导入预检、修复、升级、回退和首次编译。
use super::*;

impl Entry {
    pub(super) fn snapshot(&self, previous: bool) -> Result<&Version, String> {
        if previous {
            self.previous
                .as_ref()
                .ok_or_else(|| "no previous version".into())
        } else {
            Ok(&self.current)
        }
    }
}

fn declarations(files: &str) -> Result<String, String> {
    let Json::Object(mut resources) = json(files)? else {
        return Err("invalid package".into());
    };
    for (name, value) in &mut resources {
        let Json::String(source) = value else {
            return Err("invalid resource".into());
        };
        let projected = if name.ends_with(".syntax") {
            source
                .lines()
                .filter(|line| {
                    !line.starts_with([' ', '\t'])
                        && matches!(
                            line.split_whitespace().next(),
                            Some(
                                "language"
                                    | "name"
                                    | "files"
                                    | "extensions"
                                    | "comment"
                                    | "indent-unit"
                                    | "indent-after"
                                    | "tag-indent"
                            )
                        )
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            json(source)?.compact()
        };
        if projected.len() <= source.len() {
            *source = projected;
        }
    }
    Ok(Json::Object(resources).compact())
}

impl Store {
    fn routes_path(&self, hash: &str) -> PathBuf {
        self.0.join(format!("routes-{hash}.map"))
    }

    pub(super) fn remove_snapshot(&self, hash: &str) {
        let _ = std::fs::remove_file(self.path(hash));
        let _ = std::fs::remove_file(self.routes_path(hash));
    }

    fn identity(&self, hash: &str) -> Option<String> {
        let meta = std::fs::symlink_metadata(self.path(hash)).ok()?;
        if !meta.is_file() {
            return None;
        }
        let modified = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some(format!("1 {hash} {} {modified}", meta.len()))
    }

    pub(super) fn write_routes(&self, hash: &str, snapshot: &str) -> Result<String, String> {
        let data = declarations(snapshot)?;
        let stamp = self.identity(hash).ok_or("missing snapshot")?;
        atomic(&self.routes_path(hash), &format!("{stamp}\n{data}"))?;
        Ok(digest(&data))
    }

    /// 兼容第一版索引。首次升级只为启用中的旧条目重建目录；只读环境继续使用原快照。
    ///
    /// # Errors
    /// 原始索引无法安全读取时停止装配。
    pub fn startup_index(&self) -> Result<Index, String> {
        let mut index = self.index()?;
        let needs = |e: &Entry| e.enabled && e.current.routes.is_none();
        if !index.0.iter().any(needs) {
            return Ok(index);
        }
        let Ok(_lock) = self.write_lock() else {
            return Ok(index);
        };
        index = self.index()?;
        let mut changed = false;
        for entry in &mut index.0 {
            if needs(entry)
                && let Ok(text) = self.snapshot_text(&entry.current.hash)
                && Self::decode(entry, &entry.current, &text).is_ok()
                && let Ok(routes) = self.write_routes(&entry.current.hash, &text)
            {
                entry.current.routes = Some(routes);
                changed = true;
            }
        }
        if changed && atomic(&self.0.join(INDEX), &index.encoded()).is_err() {
            return self.index();
        }
        Ok(index)
    }

    fn cached_routes(&self, entry: &Entry, version: &Version) -> Option<Package> {
        let expected = version.routes.as_ref()?;
        let bytes = read_file(&self.routes_path(&version.hash), MAX_SNAPSHOT + 256).ok()?;
        let (stamp, data) = bytes.split_once('\n')?;
        if self.identity(&version.hash)? != stamp || digest(data) != *expected {
            return None;
        }
        let mut pkg = Self::decode(entry, version, data).ok()?;
        for def in pkg.resources.languages.values_mut() {
            let store = self.clone();
            let hash = version.hash.clone();
            let path = def.file.clone();
            let key = path.to_str()?.to_owned();
            def.load_on_use(move || {
                let snapshot = store.snapshot_text(&hash)?;
                let files = json(&snapshot)?;
                let source = files
                    .get(&key)
                    .and_then(Json::as_str)
                    .ok_or("missing language")?;
                Language::parse(&path, source)
            });
        }
        Some(pkg)
    }

    /// 启动使用的已验证声明。目录丢失、损坏或快照变化时完整复核快照，损坏的包交给宿主回退。
    ///
    /// # Errors
    /// 未启用或包内容、身份不匹配。
    pub fn declarations(&self, entry: &Entry, previous: bool) -> Result<Package, String> {
        if !entry.enabled || previous && !entry.can_fallback() {
            return Err("extension disabled".into());
        }
        let version = entry.snapshot(previous)?;
        if let Some(pkg) = self.cached_routes(entry, version) {
            return Ok(pkg);
        }
        self.package(entry, previous)
    }
}
