//! 只存文件表内的小型 UTF-8 文本。存储位于状态目录，按根目录集合隔离。
//! 长度受限，文件名含内容摘要。保留未收录的路径，避免把「跳过」误判成「应删除」。
#![allow(
    clippy::disallowed_methods,
    reason = "只访问用户状态目录和经验证的本机工作区"
)]
use super::*;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const MAX_FILE: usize = 2 << 20;
const MAX_BYTES: usize = 64 << 20;
const MAX_FILES: usize = 20_000;
const KEEP: usize = 12;
const MAX_ALL: u64 = 512 << 20;
pub(super) type Result<T> = std::result::Result<T, &'static str>;
pub(super) type Texts = BTreeMap<PathBuf, String>;

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) files: Texts,
    pub(super) modes: BTreeMap<PathBuf, u32>,
    // 仅本轮扫描使用的磁盘凭据，不写入历史。
    pub(super) versions: BTreeMap<PathBuf, DiskVersion>,
    pub(super) skipped: BTreeSet<PathBuf>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Store {
    pub(super) roots: Vec<PathBuf>,
    links: inlay_editor::FolderLinks,
    directory: PathBuf,
    prefix: String,
}
#[derive(Clone)]
pub(super) struct Point {
    pub(super) path: PathBuf,
    pub(super) name: String,
    stamp: u128,
    bytes: u64,
}
impl Point {
    pub(super) fn label(&self) -> String {
        let (y, m, d, h, min, s) =
            crate::system::local_time_at((self.stamp / 1_000_000_000) as i64);
        format!(
            "{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}  ·  {}  ·  {}",
            self.name,
            inlay_editor::size_text(self.bytes)
        )
    }
}

fn unavailable() -> &'static str {
    t!("checkpoint-unavailable")
}
fn limit() -> &'static str {
    t!("checkpoint-limit")
}
fn changed() -> &'static str {
    t!("batch-changed")
}

fn sensitive_folder(lower: &str) -> bool {
    matches!(
        lower,
        ".git" | ".hg" | ".svn" | ".aws" | ".ssh" | ".gnupg" | ".docker" | ".kube" | ".inlay"
    )
}

fn allowed(relative: &Path) -> bool {
    !relative.as_os_str().is_empty()
        && relative.components().all(|part| {
            let Component::Normal(c) = part else {
                return false;
            };
            let Some(name) = c.to_str() else { return false };
            let lower = name.to_ascii_lowercase();
            !(name.chars().any(char::is_control)
                || name.contains(':')
                || sensitive_folder(&lower)
                || matches!(
                    lower.as_str(),
                    ".npmrc" | ".netrc" | ".pypirc" | "node_modules" | "target"
                )
                || lower.starts_with(".env")
                || lower.starts_with("id_rsa")
                || lower.starts_with("id_ed25519")
                || lower.contains("credential")
                || lower.contains("secret")
                || lower.contains("password")
                || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"]
                    .iter()
                    .any(|ext| lower.ends_with(ext)))
        })
}

fn text_allowed(s: &str) -> bool {
    !s.contains('\0') && !s.contains("PRIVATE KEY-----") && !s.contains("BEGIN OPENSSH PRIVATE KEY")
}

impl Store {
    pub(super) fn new(
        backup: &Path,
        mut roots: Vec<PathBuf>,
        links: inlay_editor::FolderLinks,
    ) -> Option<Self> {
        if (!cfg!(test) && std::env::var_os("INLAY_DISABLE_LOCAL_HISTORY").is_some())
            || roots.is_empty()
            || roots
                .iter()
                .any(|p| !p.is_absolute() || inlay_backend::is_remote(p))
        {
            return None;
        }
        // 检查工作区的原路径和打开时记录的真实路径，包括 .ssh 等目录下直接打开的项目。
        let sensitive = |p: &Path| {
            p.iter()
                .filter_map(|name| name.to_str())
                .any(|name| sensitive_folder(&name.to_ascii_lowercase()))
        };
        if roots
            .iter()
            .any(|p| sensitive(p) || links.real_of(p).is_some_and(sensitive))
        {
            return None;
        }
        roots.sort();
        let mut sha = Sha256::new();
        for root in &roots {
            sha.update(root.as_os_str().as_encoded_bytes());
            sha.update([0]);
            if let Some(real) = links.real_of(root) {
                sha.update(real.as_os_str().as_encoded_bytes());
                sha.update([0, 0]);
            }
        }
        Some(Self {
            roots,
            links,
            directory: backup.parent()?.join("checkpoints"),
            prefix: format!("{:x}", sha.finalize()),
        })
    }
    pub(super) fn root(&self, path: &Path) -> Option<(usize, &Path)> {
        if path.starts_with(&self.directory) {
            return None;
        }
        self.roots
            .iter()
            .enumerate()
            .rev()
            .find(|(_, p)| path.strip_prefix(p).is_ok_and(allowed))
            .map(|(i, p)| (i, p.as_path()))
    }
    // 根目录的上级也可能被替换成链接。比对打开工作区时的真实路径，允许系统已有的路径别名。
    fn verify_root(&self, root: &Path) -> Result<()> {
        let expected = self.links.real_of(root).unwrap_or(root);
        if fs::symlink_metadata(root).is_ok_and(|m| m.is_dir())
            && inlay_config::files::canonicalize(root).is_ok_and(|p| p == expected)
        {
            Ok(())
        } else {
            Err(changed())
        }
    }

    /// 父目录和目标都不能是符号链接。允许新建已不存在的目录。
    pub(super) fn inspect(&self, path: &Path) -> Result<Option<fs::Metadata>> {
        let (_, root) = self.root(path).ok_or_else(changed)?;
        let mut dir = root.to_owned();
        self.verify_root(root)?;
        for part in path.strip_prefix(root).map_err(|_| changed())? {
            dir.push(part);
            match fs::symlink_metadata(&dir) {
                Ok(m) if dir == path && m.is_file() => return Ok(Some(m)),
                Ok(m) if dir != path && m.is_dir() => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                _ => return Err(changed()),
            }
        }
        Err(changed())
    }
    pub(super) fn version(&self, path: &Path) -> Result<DiskVersion> {
        inlay_backend::fs::symlink_metadata(path)
            .map(DiskVersion::from)
            .map_err(|_| changed())
    }

    /// 本机有界读，读取上限与远端协议单帧的上限无关。
    pub(super) fn bytes(&self, path: &Path) -> Result<Vec<u8>> {
        if self
            .inspect(path)?
            .is_none_or(|m| m.len() > MAX_FILE as u64)
        {
            return Err(changed());
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .and_then(|f| f.take((MAX_FILE + 1) as u64).read_to_end(&mut bytes))
            .map_err(|_| changed())?;
        if bytes.len() > MAX_FILE {
            return Err(changed());
        }
        Ok(bytes)
    }

    /// 从临时文件独占创建，尽量保持被恢复文本的权限，但不恢复特殊权限位。
    pub(super) fn create(&self, path: &Path, contents: &[u8], mode: u32) -> Result<()> {
        if self.inspect(path)?.is_some() {
            return Err(changed());
        }
        let dir = path.parent().ok_or_else(changed)?;
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| changed())?;
        file.write_all(contents).map_err(|_| changed())?;
        inlay_backend::fs::set_mode(file.path(), mode & 0o777).map_err(|_| changed())?;
        file.as_file().sync_all().map_err(|_| changed())?;
        file.persist_noclobber(path).map_err(|_| changed())?;
        Ok(())
    }

    /// 逐层记录未收录的直接子项。空目录也可能曾经包含要恢复的文件，不能把它当作忽略目录。
    fn record_boundaries(
        &self,
        snapshot: &mut Snapshot,
        root: &Path,
        index: &inlay_editor::FileIndex,
    ) -> Result<()> {
        let mut dirs = vec![root.to_owned()];
        while let Some(dir) = dirs.pop() {
            if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
                return Err(changed());
            }
            for entry in fs::read_dir(&dir).map_err(|_| changed())? {
                let path = entry.map_err(|_| changed())?.path();
                if self.root(&path).is_none() || snapshot.files.contains_key(&path) {
                    continue;
                }
                if index.walked_directory(&path) {
                    dirs.push(path);
                } else {
                    snapshot.skipped.insert(path);
                    if snapshot.files.len() + snapshot.skipped.len() > MAX_FILES {
                        return Err(limit());
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn capture(&self, mut overlays: Overlays) -> Result<Snapshot> {
        let mut snapshot = Snapshot::default();
        let mut bytes = 0;
        for root in &self.roots {
            self.verify_root(root)?;
            let index = inlay_editor::FileIndex::collect_now_with(root, &[]);
            if index.failed() {
                return Err(unavailable());
            }
            for (_, path) in index.indexed_paths() {
                if self.root(&path).is_none() {
                    continue;
                }
                if snapshot.files.len() + snapshot.skipped.len() >= MAX_FILES {
                    return Err(limit());
                }
                bytes += path.as_os_str().len() + 8;
                if bytes > MAX_BYTES {
                    return Err(limit());
                }
                let Ok(Some(m)) = self.inspect(&path) else {
                    snapshot.skipped.insert(path);
                    continue;
                };
                let version = self.version(&path)?;
                let data = if let Some(overlay) = overlays.remove(&path) {
                    overlay.and_then(|(rope, bom)| {
                        let prefix = if bom { "\u{feff}" } else { "" };
                        (rope.len_bytes() + prefix.len() <= MAX_FILE && m.len() <= MAX_FILE as u64)
                            .then(|| format!("{prefix}{rope}"))
                    })
                } else if m.len() <= MAX_FILE as u64 {
                    String::from_utf8(self.bytes(&path)?).ok()
                } else {
                    None
                };
                let Some(text) = data.filter(|s| text_allowed(s)) else {
                    snapshot.skipped.insert(path);
                    continue;
                };
                bytes += text.len();
                if bytes > MAX_BYTES {
                    return Err(limit());
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    snapshot
                        .modes
                        .insert(path.clone(), m.permissions().mode() & 0o777);
                }
                if self.version(&path)? != version {
                    return Err(changed());
                }
                snapshot.versions.insert(path.clone(), version);
                snapshot.files.insert(path, text);
            }
            self.record_boundaries(&mut snapshot, root, &index)?;
            self.verify_root(root)?;
        }
        Ok(snapshot)
    }

    fn list_all(&self) -> Result<Vec<Point>> {
        let mut points = Vec::new();
        if !self.directory.exists() {
            return Ok(points);
        }
        if !fs::symlink_metadata(&self.directory).is_ok_and(|m| m.is_dir()) {
            return Err(unavailable());
        }
        for item in fs::read_dir(&self.directory)
            .map_err(|_| unavailable())?
            .flatten()
        {
            let path = item.path();
            let Some(stem) = path.file_stem().and_then(|p| p.to_str()) else {
                continue;
            };
            let mut fields = stem.split('-');
            let (Some(key), Some(stamp), Some(hash), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if path.extension().is_none_or(|s| s != "inlaycp")
                || key.len() != 64
                || hash.len() != 64
                || !key
                    .bytes()
                    .chain(hash.bytes())
                    .all(|b| b.is_ascii_hexdigit())
            {
                continue;
            }
            let Ok(stamp) = stamp.parse::<u128>() else {
                continue;
            };
            let Ok(m) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !m.is_file() {
                continue;
            }
            let mut name = String::new();
            if key == self.prefix {
                let mut buf = [0; 512];
                let Ok(n) = fs::File::open(&path).and_then(|mut f| f.read(&mut buf)) else {
                    continue;
                };
                let Some(s) = buf[..n]
                    .split(|b| *b == 0)
                    .next()
                    .and_then(|s| std::str::from_utf8(s).ok())
                else {
                    continue;
                };
                name = s.to_owned();
            }
            points.push(Point {
                path,
                name,
                stamp,
                bytes: m.len(),
            });
        }
        points.sort_by_key(|p| std::cmp::Reverse(p.stamp));
        Ok(points)
    }
    pub(super) fn list(&self) -> Result<Vec<Point>> {
        Ok(self
            .list_all()?
            .into_iter()
            .filter(|p| !p.name.is_empty())
            .collect())
    }
    pub(super) fn write(&self, name: &str, snapshot: &Snapshot) -> Result<()> {
        static WRITE: std::sync::Mutex<u128> = std::sync::Mutex::new(0);
        let mut last = WRITE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *last = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .max(*last + 1);
        if name.is_empty() || name.len() > 480 || name.chars().any(char::is_control) {
            return Err(unavailable());
        }
        fs::create_dir_all(&self.directory).map_err(|_| unavailable())?;
        let old = self.list_all()?;
        let mut file =
            tempfile::NamedTempFile::new_in(&self.directory).map_err(|_| unavailable())?;
        let mut sha = Sha256::new();
        let mut size = 0;
        let mut put = |s: &str| -> Result<()> {
            size += s.len() + 1;
            if size > MAX_BYTES {
                return Err(limit());
            }
            for data in [s.as_bytes(), &[0]] {
                sha.update(data);
                file.write_all(data).map_err(|_| unavailable())?;
            }
            Ok(())
        };
        put(name)?;
        for path in snapshot.files.keys().chain(&snapshot.skipped) {
            let (i, root) = self.root(path).ok_or_else(changed)?;
            let relative = path
                .strip_prefix(root)
                .ok()
                .and_then(|p| p.to_str())
                .ok_or_else(changed)?;
            put(&format!("{i}/{relative}"))?;
            if let Some(text) = snapshot.files.get(path) {
                put("+")?;
                put(&snapshot
                    .modes
                    .get(path)
                    .copied()
                    .unwrap_or(0o600)
                    .to_string())?;
                put(text)?;
            } else {
                put("-")?;
            }
        }
        let name = format!("{}-{}-{:x}.inlaycp", self.prefix, *last, sha.finalize());
        file.as_file().sync_all().map_err(|_| unavailable())?;
        file.persist_noclobber(self.directory.join(name))
            .map_err(|_| unavailable())?;
        let mut kept = 1;
        let mut total = size as u64;
        for point in old {
            if (!point.name.is_empty() && kept >= KEEP)
                || total.saturating_add(point.bytes) > MAX_ALL
            {
                let _ = fs::remove_file(point.path);
            } else {
                total += point.bytes;
                kept += usize::from(!point.name.is_empty());
            }
        }
        Ok(())
    }

    pub(super) fn read(&self, point: &Point) -> Result<Snapshot> {
        let file = &point.path;
        if !fs::symlink_metadata(file).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES as u64) {
            return Err(unavailable());
        }
        let mut bytes = String::new();
        fs::File::open(file)
            .and_then(|f| f.take((MAX_BYTES + 1) as u64).read_to_string(&mut bytes))
            .map_err(|_| unavailable())?;
        let expected = format!(
            "{}-{}-{:x}.inlaycp",
            self.prefix,
            point.stamp,
            Sha256::digest(bytes.as_bytes())
        );
        if file.file_name().and_then(|s| s.to_str()) != Some(&expected) {
            return Err(unavailable());
        }
        let mut chunks = bytes.split_terminator('\0');
        if chunks.next() != Some(&point.name) {
            return Err(unavailable());
        }
        let mut snapshot = Snapshot::default();
        for _ in 0..=MAX_FILES {
            let Some(key) = chunks.next() else {
                return Ok(snapshot);
            };
            let (prefix, local) = key.split_once('/').ok_or_else(unavailable)?;
            let i = prefix.parse::<usize>().map_err(|_| unavailable())?;
            let path = self.roots.get(i).ok_or_else(unavailable)?.join(local);
            if !allowed(Path::new(local)) || self.root(&path).map(|p| p.0) != Some(i) {
                return Err(unavailable());
            }
            match chunks.next() {
                Some("+") => {
                    let mode = chunks
                        .next()
                        .and_then(|s| s.parse::<u32>().ok())
                        .filter(|m| *m <= 0o777)
                        .ok_or_else(unavailable)?;
                    snapshot.modes.insert(path.clone(), mode);
                    let text = chunks
                        .next()
                        .filter(|s| s.len() <= MAX_FILE && text_allowed(s))
                        .ok_or_else(unavailable)?;
                    snapshot.files.insert(path, text.to_owned());
                }
                Some("-") => {
                    snapshot.skipped.insert(path);
                }
                _ => return Err(unavailable()),
            }
        }
        Err(limit())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_checkpoint_rejects_sensitive_roots_and_unbounded_previews() {
        let home = tempfile::tempdir().unwrap();
        let root = inlay_config::files::canonicalize(home.path()).unwrap();
        let backup = root.join("backups");
        assert!(Store::new(&backup, vec![root.join(".SSH/keys")], Default::default()).is_none());
        let store = Store::new(&backup, vec![root.clone()], Default::default()).unwrap();
        let mut current = Snapshot::default();
        current
            .files
            .insert(root.join("huge.txt"), "\r".repeat(MAX_PREVIEW_LINES + 1));
        assert!(
            Comparison::new(
                store,
                "current".into(),
                "old".into(),
                current,
                Snapshot::default(),
                true
            )
            .is_err()
        );
    }

    #[test]
    fn workspace_checkpoint_does_not_offer_to_delete_unignored_or_oversize_files() {
        let folder = tempfile::tempdir().unwrap();
        let root = inlay_config::files::canonicalize(folder.path()).unwrap();
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(
            &home.path().join("backup"),
            vec![root.clone()],
            Default::default(),
        )
        .unwrap();
        let script = root.join("app.sh");
        let large = root.join("large.txt");
        fs::write(&large, vec![b'x'; MAX_FILE + 1]).unwrap();
        fs::write(&script, vec![b'x'; MAX_FILE]).unwrap();
        fs::write(root.join(".env.test"), "token").unwrap();
        fs::write(root.join("notes.txt"), "-----BEGIN PRIVATE KEY-----").unwrap();
        fs::write(root.join(".gitignore"), "cache/\nold.txt\n").unwrap();
        fs::create_dir(root.join("cache")).unwrap();
        fs::write(root.join("cache/hidden.txt"), "data").unwrap();
        fs::write(root.join("old.txt"), "previously ignored").unwrap();
        let snapshot = store.capture(BTreeMap::new()).unwrap();
        assert_eq!(snapshot.files.get(&script).unwrap().len(), MAX_FILE);
        for name in [
            ".env.test",
            "notes.txt",
            "large.txt",
            "cache/hidden.txt",
            "old.txt",
        ] {
            assert!(!snapshot.files.contains_key(&root.join(name)), "{name}");
        }
        store.write("start", &snapshot).unwrap();
        let point = store.list().unwrap().remove(0);
        let saved = store.read(&point).unwrap();
        fs::write(root.join(".gitignore"), "").unwrap();
        fs::write(large, "now small").unwrap();
        let after = store.capture(BTreeMap::new()).unwrap();
        assert!(after.files.contains_key(&root.join("cache/hidden.txt")));
        let (_, rows) =
            Comparison::new(store.clone(), "a".into(), "b".into(), after, saved, true).unwrap();
        assert!(
            rows.iter().all(|r| r.name.ends_with(".gitignore")),
            "{:?}",
            rows.iter().map(|r| &r.name).collect::<Vec<_>>()
        );
        fs::write(&point.path, "tampered").unwrap();
        assert!(store.read(&point).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn workspace_checkpoint_rejects_redirected_workspace_ancestors() {
        let home = tempfile::tempdir().unwrap();
        let base = inlay_config::files::canonicalize(home.path()).unwrap();
        let root = base.join("parent/project");
        fs::create_dir_all(&root).unwrap();
        let store = Store::new(
            &base.join("backups"),
            vec![root.clone()],
            Default::default(),
        )
        .unwrap();
        let target = root.join("missing.txt");
        assert!(store.inspect(&target).unwrap().is_none());
        fs::rename(base.join("parent"), base.join("original")).unwrap();
        fs::create_dir_all(base.join("outside/project")).unwrap();
        std::os::unix::fs::symlink(base.join("outside"), base.join("parent")).unwrap();
        assert!(store.capture(BTreeMap::new()).is_err());
        assert!(store.create(&target, b"no", 0o600).is_err());
        assert!(!base.join("outside/project/missing.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn workspace_checkpoint_honours_executable_mode_and_rejects_symlink_parents() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let folder = tempfile::tempdir().unwrap();
        let root = inlay_config::files::canonicalize(folder.path()).unwrap();
        let home = tempfile::tempdir().unwrap();
        let store = Store::new(
            &home.path().join("backup"),
            vec![root.clone()],
            Default::default(),
        )
        .unwrap();
        let path = root.join("script.sh");
        fs::write(&path, "echo").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o751)).unwrap();
        let snapshot = store.capture(BTreeMap::new()).unwrap();
        store.write("checkpoint", &snapshot).unwrap();
        let saved = store.read(&store.list().unwrap().remove(0)).unwrap();
        let mode = saved.modes[&path];
        let target = root.join("copy.sh");
        store
            .create(&target, saved.files[&path].as_bytes(), mode)
            .unwrap();
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o751
        );
        assert!(store.create(&target, b"wrong", mode).is_err());
        symlink(home.path(), root.join("link")).unwrap();
        assert!(
            store
                .create(&root.join("link/file.sh"), b"wrong", mode)
                .is_err()
        );
        assert!(!home.path().join("file.sh").exists());
    }
}
