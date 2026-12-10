//! Git 媒体对象探测、Git LFS 指针解析与流式提取落盘。
//!
//! 媒体文件可能远超 `process::MAX_OUTPUT`（64 MiB）或由 Git LFS 托管：
//! - 先用 `git cat-file --batch-check` 查询对象编号与原始大小，不读取大对象内容；
//! - 对不超过 1 KiB 的小对象识别 Git LFS 指针，并检查 `.git/lfs/objects/` 中是否已拉取实体；
//! - 需要提取大对象或远端对象时，用流式写入把 `git cat-file blob` 直接写到磁盘，支持进度与取消。

use std::io;
use std::sync::atomic::AtomicBool;

use super::contents::{VersionContent, spec_bytes};
use super::*;

/// Git LFS 指针文件的最大字节数（规范允许的最大指针长度远小于此值）。
pub const LFS_POINTER_MAX: u64 = 1024;

/// 解析自 Git LFS 指针文件的对象信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsPointer {
    /// SHA-256 对象散列（64 位小写十六进制字符串）。
    pub oid: String,
    /// 实际媒体文件的字节大小。
    pub size: u64,
}

/// Git 对象库中某个 blob 的元数据（不读取对象字节内容）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobMeta {
    /// 对象的完整散列值（可用于判断两个版本是否指向同一对象）。
    pub oid: String,
    /// 对象库中保存的原始字节大小。
    pub size: u64,
}

/// 尝试将 `bytes` 解析为 Git LFS v1 指针文件；不是合法指针时返回 `None`。
///
/// 规范要求首行为 `version https://git-lfs.github.com/spec/v1`，并包含 `oid sha256:<64 hex>`
/// 与 `size <非负整数>`。兼容 LF 与 CRLF 行尾。
pub fn parse_lfs_pointer(bytes: &[u8]) -> Option<LfsPointer> {
    if bytes.is_empty() || bytes.len() as u64 > LFS_POINTER_MAX {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    if lines.next()?.trim_end_matches('\r') != "version https://git-lfs.github.com/spec/v1" {
        return None;
    }
    let mut oid: Option<String> = None;
    let mut size: Option<u64> = None;
    for raw in lines {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("oid sha256:") {
            if rest.len() == 64 && rest.bytes().all(|b| b.is_ascii_hexdigit()) {
                oid = Some(rest.to_ascii_lowercase());
            } else {
                return None;
            }
        } else if let Some(rest) = line.strip_prefix("size ") {
            size = Some(rest.parse::<u64>().ok()?);
        }
    }
    Some(LfsPointer {
        oid: oid?,
        size: size?,
    })
}

/// 检查仓库 `root` 的共用 Git 目录中是否已拉取对应 `oid` 的 Git LFS 对象文件，存在时返回其路径。
pub fn lfs_object_path(root: &Path, oid: &str) -> Option<PathBuf> {
    let oid = normalize_lfs_oid(oid)?;
    let common = git_common_dir(root)?;
    lfs_object_in(&common.join("lfs"), &oid)
}

fn normalize_lfs_oid(oid: &str) -> Option<String> {
    if oid.len() != 64 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(oid.to_ascii_lowercase())
}

fn lfs_object_in(storage: &Path, oid: &str) -> Option<PathBuf> {
    let path = storage
        .join("objects")
        .join(&oid[..2])
        .join(&oid[2..4])
        .join(oid);
    inlay_backend::fs::is_file(&path).then_some(path)
}

impl Git {
    /// 查找仓库 `root` 中对应 `oid` 的 Git LFS 实体文件：先查默认 `<common_dir>/lfs/objects/`，
    /// 未命中时再读取 `lfs.storage` 配置（支持自定义 LFS 存储目录）。
    pub fn lfs_object_path(&self, root: &Path, oid: &str, cancel: &Cancel) -> Option<PathBuf> {
        let oid = normalize_lfs_oid(oid)?;
        if let Some(common) = git_common_dir(root)
            && let Some(path) = lfs_object_in(&common.join("lfs"), &oid)
        {
            return Some(path);
        }
        let mut command = self.command(root);
        command
            .args(["config", "--get", "lfs.storage"])
            .env("LC_ALL", "C")
            .stderr(Stdio::piped());
        let output = process::run(&mut command, Vec::new(), SHOW_TIMEOUT, cancel).ok()?;
        if !output.status.success() {
            return None;
        }
        let raw = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if raw.is_empty() {
            return None;
        }
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
            let home = if inlay_backend::is_remote(root) {
                crate::tools::remote_env::home_dir(root)
            } else {
                crate::wsl::home_dir(root)
            };
            if let Some(home) = home {
                candidates.push(home.join(rest));
            }
        } else {
            candidates.push(crate::host::resolve(root, &raw));
            if let Some(common) = git_common_dir(root) {
                let via_common = crate::host::resolve(&common, &raw);
                if !candidates.contains(&via_common) {
                    candidates.push(via_common);
                }
            }
        }
        candidates
            .into_iter()
            .find_map(|storage| lfs_object_in(&storage, &oid))
    }

    /// 批量查询多个 `(版本, 文件路径)` 在仓库对象库中的 blob 元数据（散列与大小），不读取内容。
    ///
    /// 该版本不存在该文件或条目不是 blob（例如子模块、目录）时，对应位置为 `None`。
    ///
    /// # Errors
    ///
    /// `git` 运行失败、超时或被取消时返回原因。
    fn blobs_meta(
        &self,
        root: &Path,
        wanted: &[(&str, &Path)],
        cancel: &Cancel,
    ) -> Result<Vec<Option<BlobMeta>>, String> {
        let mut found: Vec<Option<BlobMeta>> = vec![None; wanted.len()];
        let mut lines: Vec<(usize, Vec<u8>)> = Vec::new();
        for (i, &(rev, path)) in wanted.iter().enumerate() {
            let relative = slash_path(root, path)?;
            let spec = spec_bytes(&joined_arg(&[OsStr::new(rev), OsStr::new(":"), &relative]));
            if spec.contains(&b'\n') || spec.contains(&b'\r') {
                found[i] = self.single_blob_meta(root, spec, cancel)?;
            } else {
                lines.push((i, spec));
            }
        }
        if lines.is_empty() {
            return Ok(found);
        }
        let mut input = Vec::new();
        for (_, spec) in &lines {
            input.extend_from_slice(spec);
            input.push(b'\n');
        }
        let checked = self.cat_file(root, &["--batch-check"], input, SHOW_TIMEOUT, cancel)?;
        let parsed = parse_batch_check_meta(&checked, lines.len())?;
        for ((index, _), meta) in lines.into_iter().zip(parsed) {
            found[index] = meta;
        }
        Ok(found)
    }

    /// 查询单个 `(版本, 文件路径)` 的 blob 元数据（散列与大小），不读取内容。
    ///
    /// # Errors
    ///
    /// `git` 运行失败、超时或被取消时返回原因。
    pub fn blob_meta(
        &self,
        root: &Path,
        rev: &str,
        path: &Path,
        cancel: &Cancel,
    ) -> Result<Option<BlobMeta>, String> {
        let mut list = self.blobs_meta(root, &[(rev, path)], cancel)?;
        Ok(list.pop().flatten())
    }

    /// 读取单个 `(版本, 文件路径)` 在对象库中保存的原始字节（不套用过滤器），超过 `limit` 时返回
    /// [`VersionContent::TooLarge`]。
    ///
    /// 直接运行 `git cat-file blob`（不经过 `--batch` 头部封装），避免接近 64 MiB 边界时头部字节
    /// 触发输出上限，并减少多余进程启动。
    ///
    /// # Errors
    ///
    /// `git` 运行失败、超时或被取消时返回原因。
    pub fn blob_bytes(
        &self,
        root: &Path,
        rev: &str,
        path: &Path,
        limit: u64,
        cancel: &Cancel,
    ) -> Result<VersionContent, String> {
        self.read_single_blob(root, rev, path, limit, false, cancel)
    }

    /// 读取单个 `(版本, 文件路径)` 的内容，在受信任仓库中套用非 LFS 的检出过滤器（如 `git-crypt`）；
    /// 显式屏蔽 `filter.lfs.*`，确保不会触发网络拉取。超过 `limit` 时返回 [`VersionContent::TooLarge`]。
    ///
    /// # Errors
    ///
    /// `git` 运行失败、超时或被取消时返回原因。
    pub fn blob_bytes_filtered(
        &self,
        root: &Path,
        rev: &str,
        path: &Path,
        limit: u64,
        cancel: &Cancel,
    ) -> Result<VersionContent, String> {
        let use_filters = self.untrusted(root).is_none();
        self.read_single_blob(root, rev, path, limit, use_filters, cancel)
    }

    fn read_single_blob(
        &self,
        root: &Path,
        rev: &str,
        path: &Path,
        limit: u64,
        filtered: bool,
        cancel: &Cancel,
    ) -> Result<VersionContent, String> {
        let relative = slash_path(root, path)?;
        let spec = joined_arg(&[OsStr::new(rev), OsStr::new(":"), &relative]);
        let mut command = self.command(root);
        if filtered {
            command.args([
                "-c",
                "filter.lfs.smudge=",
                "-c",
                "filter.lfs.process=",
                "-c",
                "filter.lfs.required=false",
                "cat-file",
                "--filters",
                "--end-of-options",
            ]);
        } else {
            command.args(["cat-file", "blob", "--end-of-options"]);
        }
        command.arg(&spec).env("LC_ALL", "C").stderr(Stdio::piped());
        let cap = usize::try_from(limit).unwrap_or(usize::MAX);
        match process::run_capped(&mut command, Vec::new(), cap, SHOW_TIMEOUT, cancel) {
            Ok(output) if output.status.success() => Ok(VersionContent::Bytes(output.stdout)),
            Ok(output) if output.status.code() == Some(128) && absent(&output.stderr, rev) => {
                Ok(VersionContent::Absent)
            }
            Ok(output)
                if output.status.code() == Some(128)
                    && unnamed(&output.stderr, rev)
                    && self.has_version(root, rev, cancel) =>
            {
                Ok(VersionContent::Absent)
            }
            Ok(output) => Err(failure(&output.stderr)),
            Err(RunError::TooLarge) => Ok(VersionContent::TooLarge(limit.saturating_add(1))),
            Err(e) => Err(describe(&e)),
        }
    }

    /// 流式提取 `(版本, 文件路径)` 的 blob 内容并写入 `dest`，突破 64 MiB 输出上限，支持进度回调与取消。
    ///
    /// 受信任仓库中套用非 LFS 的检出过滤器（显式屏蔽 `filter.lfs.*` 避免网络拉取）。
    ///
    /// # Errors
    ///
    /// 启动失败、写入失败、被取消或 `git` 返回非 0 退出码时返回原因。
    pub fn extract_blob_to_writer(
        &self,
        root: &Path,
        rev: &str,
        path: &Path,
        dest: &mut impl io::Write,
        cancel: &AtomicBool,
        on_progress: impl FnMut(u64),
    ) -> Result<u64, String> {
        let relative = slash_path(root, path)?;
        let spec = joined_arg(&[OsStr::new(rev), OsStr::new(":"), &relative]);
        let mut command = self.command(root);
        if self.untrusted(root).is_none() {
            command.args([
                "-c",
                "filter.lfs.smudge=",
                "-c",
                "filter.lfs.process=",
                "-c",
                "filter.lfs.required=false",
                "cat-file",
                "--filters",
                "--end-of-options",
            ]);
        } else {
            command.args(["cat-file", "blob", "--end-of-options"]);
        }
        command.arg(spec).env("LC_ALL", "C");
        match process::stream_to_writer(&mut command, dest, cancel, on_progress) {
            Ok(written) => Ok(written),
            Err(process::StreamWriteError::Cancelled) => {
                Err(inlay_i18n::t!("editor-process-cancelled").to_owned())
            }
            Err(process::StreamWriteError::Spawn(e)) => Err(inlay_i18n::t!(
                "git-run-spawn-failed",
                error = e.to_string()
            )),
            Err(process::StreamWriteError::Write(e)) => Err(e.to_string()),
            Err(process::StreamWriteError::Exited(stderr)) => Err(failure(&stderr)),
        }
    }

    /// 路径含换行符时的单条 blob 元数据查询。
    fn single_blob_meta(
        &self,
        root: &Path,
        spec: Vec<u8>,
        cancel: &Cancel,
    ) -> Result<Option<BlobMeta>, String> {
        #[cfg(unix)]
        let spec: OsString = std::os::unix::ffi::OsStringExt::from_vec(spec);
        #[cfg(not(unix))]
        let spec = OsString::from(String::from_utf8_lossy(&spec).into_owned());
        let run = |args: &[&str]| {
            let mut command = self.command(root);
            command
                .args(args)
                .arg("--end-of-options")
                .arg(&spec)
                .env("LC_ALL", "C")
                .stderr(Stdio::piped());
            match process::run(&mut command, Vec::new(), SHOW_TIMEOUT, cancel) {
                Ok(output) if output.status.success() => Ok(Some(output.stdout)),
                Ok(output) if output.status.code() == Some(128) => Ok(None),
                Ok(output) => Err(failure(&output.stderr)),
                Err(e) => Err(describe(&e)),
            }
        };
        let Some(kind) = run(&["cat-file", "-t"])? else {
            return Ok(None);
        };
        if String::from_utf8_lossy(&kind).trim() != "blob" {
            return Ok(None);
        }
        let Some(size_out) = run(&["cat-file", "-s"])? else {
            return Ok(None);
        };
        let size: u64 = String::from_utf8_lossy(&size_out)
            .trim()
            .parse()
            .map_err(|_| inlay_i18n::t!("git-run-failed").to_owned())?;
        let oid = run(&["rev-parse", "--verify"])?
            .map(|b| String::from_utf8_lossy(&b).trim().to_owned())
            .unwrap_or_default();
        Ok(Some(BlobMeta { oid, size }))
    }
}

/// 解析 `git cat-file --batch-check` 对 `count` 个版本的输出，提取每个 blob 的 `(oid, size)`。
fn parse_batch_check_meta(output: &[u8], count: usize) -> Result<Vec<Option<BlobMeta>>, String> {
    let text = String::from_utf8_lossy(output);
    let metas: Vec<Option<BlobMeta>> = text
        .lines()
        .take(count)
        .map(|line| {
            let mut fields = line.rsplitn(3, ' ');
            let size = fields.next()?;
            let kind = fields.next()?;
            let oid = fields.next()?;
            if kind != "blob" {
                return None;
            }
            Some(BlobMeta {
                oid: oid.to_owned(),
                size: size.parse().ok()?,
            })
        })
        .collect();
    if metas.len() == count {
        Ok(metas)
    } else {
        Err(inlay_i18n::t!("git-run-failed").to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfs_pointer_parses_lf_and_crlf_and_rejects_non_pointers() {
        let oid = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";
        let lf = format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 123456789\n"
        );
        assert_eq!(
            parse_lfs_pointer(lf.as_bytes()),
            Some(LfsPointer {
                oid: oid.to_owned(),
                size: 123_456_789,
            })
        );
        let crlf = format!(
            "version https://git-lfs.github.com/spec/v1\r\noid sha256:{}\r\nsize 42\r\n",
            oid.to_ascii_uppercase()
        );
        assert_eq!(
            parse_lfs_pointer(crlf.as_bytes()),
            Some(LfsPointer {
                oid: oid.to_owned(),
                size: 42,
            })
        );
        // 普通 PNG 头与错误格式均不识别为指针。
        assert_eq!(parse_lfs_pointer(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(parse_lfs_pointer(b""), None);
        assert_eq!(
            parse_lfs_pointer(
                b"version https://git-lfs.github.com/spec/v1\noid sha256:short\nsize 1\n"
            ),
            None
        );
        assert_eq!(
            parse_lfs_pointer(b"version https://git-lfs.github.com/spec/v1\nsize 1\n"),
            None
        );
    }

    #[test]
    fn parse_batch_check_meta_handles_blobs_missing_and_trees() {
        let out = b"abc123 blob 1024\nmissing_ref missing\ndef456 tree 0\n";
        let parsed = parse_batch_check_meta(out, 3).unwrap();
        assert_eq!(
            parsed,
            vec![
                Some(BlobMeta {
                    oid: "abc123".into(),
                    size: 1024,
                }),
                None,
                None,
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn extract_blob_to_writer_streams_reports_progress_and_honors_cancel() {
        let root =
            std::env::temp_dir().join(format!("inlay-git-media-stream-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&root)
                .args(args)
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@e.com")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@e.com")
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
        };
        run(&["init", "-b", "main"]);
        let payload: Vec<u8> = (0..(512 * 1024)).map(|i| (i % 251) as u8).collect();
        let file = root.join("blob.bin");
        std::fs::write(&file, &payload).unwrap();
        run(&["add", "blob.bin"]);
        run(&["commit", "-m", "add blob"]);

        let git = Git::find(&crate::tools::shell::Shell::default()).unwrap();
        let cancel = Cancel::default();
        let meta = git
            .blob_meta(&root, "HEAD", &file, &cancel)
            .unwrap()
            .unwrap();
        assert_eq!(meta.size, payload.len() as u64);

        let mut out = Vec::new();
        let mut progress = Vec::new();
        let stop = AtomicBool::new(false);
        let written = git
            .extract_blob_to_writer(&root, "HEAD", &file, &mut out, &stop, |n| {
                progress.push(n);
            })
            .unwrap();
        assert_eq!(written, payload.len() as u64);
        assert_eq!(out, payload);
        assert!(!progress.is_empty());
        assert_eq!(*progress.last().unwrap(), payload.len() as u64);

        // 预先取消时立即返回取消错误且不写入。
        let mut cancelled_out = Vec::new();
        let already_cancelled = AtomicBool::new(true);
        let err = git
            .extract_blob_to_writer(
                &root,
                "HEAD",
                &file,
                &mut cancelled_out,
                &already_cancelled,
                |_| {},
            )
            .unwrap_err();
        assert!(!err.is_empty());
        assert!(cancelled_out.is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn blob_bytes_direct_cap_and_custom_lfs_storage_work() {
        let root = std::env::temp_dir().join(format!("inlay-git-media-lfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(&root)
                .args(args)
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@e.com")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@e.com")
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
        };
        run(&["init", "-b", "main"]);
        let payload = vec![0xABu8; 4096];
        let file = root.join("data.bin");
        std::fs::write(&file, &payload).unwrap();
        run(&["add", "data.bin"]);
        run(&["commit", "-m", "add data"]);

        let git = Git::find(&crate::tools::shell::Shell::default()).unwrap();
        let cancel = Cancel::default();
        // 精确等于上限时不因 `--batch` 头部超出限制。
        let exact = git
            .blob_bytes(&root, "HEAD", &file, payload.len() as u64, &cancel)
            .unwrap();
        assert_eq!(exact, VersionContent::Bytes(payload.clone()));
        // 超过上限时立即截断并返回 TooLarge。
        let over = git
            .blob_bytes(&root, "HEAD", &file, (payload.len() - 1) as u64, &cancel)
            .unwrap();
        assert!(matches!(over, VersionContent::TooLarge(_)));

        // lfs_object_path 要求合法的 64 位十六进制 OID 并自动小写化。
        assert_eq!(lfs_object_path(&root, "abcd"), None);
        assert_eq!(lfs_object_path(&root, &"z".repeat(64)), None);

        // 自定义 `lfs.storage` 配置可被 `Git::lfs_object_path` 正确发现。
        let custom_storage = root.join("custom-lfs");
        let oid_lower = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";
        let oid_upper = oid_lower.to_ascii_uppercase();
        let obj = custom_storage
            .join("objects")
            .join(&oid_lower[..2])
            .join(&oid_lower[2..4])
            .join(oid_lower);
        std::fs::create_dir_all(obj.parent().unwrap()).unwrap();
        std::fs::write(&obj, b"hydrated-payload").unwrap();
        run(&["config", "lfs.storage", custom_storage.to_str().unwrap()]);
        assert_eq!(lfs_object_path(&root, &oid_upper), None);
        assert_eq!(git.lfs_object_path(&root, &oid_upper, &cancel), Some(obj));

        let _ = std::fs::remove_dir_all(&root);
    }
}
