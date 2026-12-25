//! 磁盘版本按实际读写的原始字节记录，不能从可能已编辑、解码或去掉 BOM 的文本反推。
use super::*;
use sha2::{Digest, Sha256};

pub(super) type Checksum = [u8; 32];

/// 文件身份和时间用于快速筛选，覆盖保护依据读取时的完整原始内容。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskVersion {
    pub(in crate::document) modified: Option<Stamp>,
    pub(in crate::document) len: u64,
    pub(super) identity: Option<(u64, u64)>,
    pub(super) changed: Option<Stamp>,
    pub(super) digest: Option<Checksum>,
}

impl From<Metadata> for DiskVersion {
    fn from(meta: Metadata) -> Self {
        Self {
            modified: meta.modified,
            len: meta.len,
            identity: meta.identity(),
            changed: meta.changed,
            digest: None,
        }
    }
}

impl DiskVersion {
    pub(super) fn with_digest(mut self, digest: Checksum) -> Self {
        self.digest = Some(digest);
        self
    }

    pub(super) fn same_file(self, other: Self) -> bool {
        self.identity == other.identity
    }

    pub(super) fn same_base(self, other: Self) -> bool {
        self.same_file(other) && self.len == other.len && self.modified == other.modified
    }

    /// 仅用于无事件的例行轮询。属性变更也会更新 ctime，需进一步验证。
    pub(super) fn fast_match(self, other: Self) -> bool {
        self.same_base(other) && self.changed.is_some() && self.changed == other.changed
    }

    pub(in crate::document) fn matches_content(self, other: Self) -> bool {
        self.same_base(other) && self.digest.is_some() && self.digest == other.digest
    }

    /// 在文件所在主机上读摘要。读取失败时保留未知状态，不允许旧确认覆盖未知内容。
    pub(super) fn verified(self, path: &Path) -> Self {
        Self {
            digest: inlay_backend::fs::digest(path, None).ok(),
            ..self
        }
    }

    /// 返回与当前版本不符的磁盘版本。正常路径只查元数据，保存最终落盘时再核对原始内容。
    pub(super) fn mismatch(self, path: &Path, metadata: Metadata) -> Option<Self> {
        let current = Self::from(metadata);
        if self.fast_match(current) {
            return None;
        }
        let found = current.verified(path);
        (!self.matches_content(found)).then_some(found)
    }

    /// 备份保留设备号、文件编号和字节长度的完整精度。ctime 只用于进程内优化。
    pub(crate) fn backup_key(self) -> Option<String> {
        use std::fmt::Write as _;
        let (device, file) = self.identity?;
        let mut key = format!("{}:{device}:{file}:", self.len);
        for byte in self.digest? {
            write!(key, "{byte:02x}").ok()?;
        }
        Some(key)
    }

    pub(crate) fn from_backup(modified: Stamp, key: &str) -> Option<Self> {
        let (len, rest) = key.split_once(':')?;
        let (device, rest) = rest.split_once(':')?;
        let (file, hex) = rest.split_once(':')?;
        if hex.len() != 64 || !hex.is_ascii() {
            return None;
        }
        let mut digest = [0; 32];
        for (i, byte) in digest.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Self {
            modified: Some(modified),
            len: len.parse().ok()?,
            identity: Some((device.parse().ok()?, file.parse().ok()?)),
            changed: None,
            digest: Some(digest),
        })
    }
}

/// 在原有流上顺便计算摘要，不再打开路径，也不保留第二份正文。
pub(super) struct Hashing<'a, T>(pub T, pub &'a mut Sha256);

impl<R: Read> Read for Hashing<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.update(&buf[..n]);
        Ok(n)
    }
}

impl<W: Write> Write for Hashing<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.0.write(buf)?;
        self.1.update(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[derive(Debug)]
pub(super) struct ContentChanged;

impl std::fmt::Display for ContentChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(t!("editor-original-changed"))
    }
}

impl std::error::Error for ContentChanged {}

pub(super) fn write_conflict(error: &io::Error, target: &Path) -> Option<DiskVersion> {
    error.get_ref()?.downcast_ref::<ContentChanged>()?;
    Some(
        inlay_backend::fs::metadata(target)
            .map(|meta| DiskVersion::from(meta).verified(target))
            .unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests;
