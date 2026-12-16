//! 按需获取的组件。每个候选来源都重新核验，发布清单解析失败时不回退到无清单模式。

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::{Component, Delivery, Protocol};

/// 当前远端程序为数 MiB。限制本地损坏文件和清单引起的一次性分配。
pub(crate) const MAX_BINARY: u64 = 128 << 20;

/// 某个目标平台上的官方组件制品。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact<'a> {
    pub(crate) component: Component<'a>,
    system: String,
    size: u64,
    sha256: String,
}

impl<'a> Artifact<'a> {
    pub(crate) fn from_manifest(
        component: Component<'a>,
        system: &str,
        size: &str,
        digest: &str,
    ) -> Option<Self> {
        let size = size.parse::<u64>().ok()?;
        if !is_system(system)
            || !(1..=MAX_BINARY).contains(&size)
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return None;
        }
        Some(Self {
            component,
            system: system.into(),
            size,
            sha256: digest.into(),
        })
    }

    /// 构造明确安装在本机的组件描述。无清单的开发构建使用，不能替代发布版校验。
    pub fn from_file(
        component: Component<'a>,
        system: &str,
        path: &Path,
    ) -> Option<(Self, Vec<u8>)> {
        if !is_system(system) {
            return None;
        }
        let bytes = read_file(path, None)?;
        let entry = Self {
            component,
            system: system.into(),
            size: bytes.len() as u64,
            sha256: sha256(&bytes),
        };
        Some((entry, bytes))
    }

    /// 产生该制品的组件及其版本和协议约定。
    pub fn component(&self) -> Component<'a> {
        self.component
    }

    /// 目标系统和体系架构，如 `Linux-x86_64`。
    pub fn system(&self) -> &str {
        &self.system
    }

    /// 文件的预期字节数。
    pub fn size(&self) -> u64 {
        self.size
    }

    /// 远端上传目录沿用摘要的前 16 位，完整性校验总是使用完整的 SHA-256。
    pub fn digest(&self) -> &str {
        &self.sha256[..16]
    }

    /// 完整的小写 SHA-256。
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// 检查字节数和完整摘要。
    pub fn matches(&self, content: &[u8]) -> bool {
        content.len() as u64 == self.size && sha256(content) == self.sha256
    }

    /// 安装在本机供上传使用的文件名。
    pub fn installed_name(&self) -> String {
        format!("{}-{}", self.component.name, self.system)
    }

    /// 由应用构建时内置的更新通道得到候选地址，依次去重。
    pub fn urls(&self, channels: &str) -> Vec<String> {
        let mut urls = Vec::new();
        for pair in channels.split_whitespace() {
            if let Some((_, base)) = pair.split_once('=') {
                let base = base.trim_end_matches('/');
                if base.is_empty() {
                    continue;
                }
                let url = format!(
                    "{base}/{}-{}-{}",
                    self.component.name, self.component.version, self.system
                );
                if !urls.contains(&url) {
                    urls.push(url);
                }
            }
        }
        urls
    }

    fn read(&self, path: &Path) -> Option<Vec<u8>> {
        let bytes = read_file(path, Some(self.size))?;
        self.matches(&bytes).then_some(bytes)
    }
}

/// 仅接受系统名和架构构成的安全单路径段。
pub fn is_system(name: &str) -> bool {
    let word = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
    name.len() <= 80
        && name
            .split_once('-')
            .is_some_and(|(a, b)| word(a) && word(b))
}

/// 解析宿主构建时内置的清单。每一项是 `系统:字节数:sha256`，以空白分隔。
/// 空清单、重复平台、非法大小或摘要导致整份清单失效。
pub fn parse_manifest<'a>(component: Component<'a>, text: &str) -> Option<Vec<Artifact<'a>>> {
    if !matches!(component.protocol, Protocol::Remote(_)) {
        return None;
    }
    let mut entries = Vec::new();
    for word in text.split_whitespace() {
        let mut fields = word.split(':');
        let system = fields.next()?;
        let item = Artifact::from_manifest(component, system, fields.next()?, fields.next()?)?;
        if fields.next().is_some() || entries.iter().any(|e: &Artifact| e.system == system) {
            return None;
        }
        entries.push(item);
    }
    (!entries.is_empty()).then_some(entries)
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read_file(path: &Path, expected: Option<u64>) -> Option<Vec<u8>> {
    // 避免在未打开的命名管道上阻塞。打开后仍核对实际句柄。
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let info = file.metadata().ok()?;
    let len = info.len();
    if !info.is_file()
        || !(1..=MAX_BINARY).contains(&len)
        || expected.is_some_and(|size| size != len)
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(len + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == len).then_some(bytes)
}

/// 所有候选来源均失败。
#[derive(Debug, PartialEq, Eq)]
pub enum FetchError<E> {
    /// 没有离线副本或下载地址。
    Unavailable,
    /// 与清单内容不匹配。
    Invalid,
    /// 宿主下载失败。
    Download(E),
}

/// 组件缓存。每个组件和平台独立保留当前版本以及一个旧版本供宿主回退。
#[derive(Debug, Default)]
pub struct Cache {
    root: Option<PathBuf>,
}

impl Cache {
    /// `root` 为应用缓存根目录。无可用缓存目录时仍可用离线副本和下载内容。
    pub fn new(root: Option<PathBuf>) -> Self {
        Self { root }
    }

    pub(crate) fn path(&self, item: &Artifact) -> Option<PathBuf> {
        let mut dir = self.root.clone()?;
        for part in ["components", item.component.name, item.system()] {
            dir.push(part);
            // 对缓存内部的目录不跟随链接，避免写入、清理缓存时误及其他目录。
            match fs::symlink_metadata(&dir) {
                Ok(info) if info.is_dir() => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => return None,
            }
        }
        Some(dir.join(format!("{}-{}.bin", item.component.version, item.sha256)))
    }

    /// 先查安装位置、本机缓存和旧版远端服务缓存，再按顺序请求候选下载地址。
    /// 每次读取都检查内容，缓存写入失败时仍可使用核验通过的内存副本。
    ///
    /// # Errors
    ///
    /// 无可用制品时返回首次下载失败的原因或 `Unavailable`。
    pub fn acquire<E>(
        &self,
        item: &Artifact,
        installed: &[PathBuf],
        urls: &[String],
        fetch: impl FnMut(&str, u64) -> Result<Vec<u8>, E>,
    ) -> Result<Vec<u8>, FetchError<E>> {
        if !matches!(item.component.protocol, Protocol::Remote(_)) {
            return Err(FetchError::Invalid);
        }
        let (content, source) = self.obtain(item, installed, urls, fetch)?;
        // SSH 握手沿用原协议。通用进程则在握手成功后才允许替换回退缓存。
        if source == Source::Downloaded
            && let Some(path) = self.path(item)
        {
            let _ = store(&path, &content);
        }
        Ok(content)
    }

    pub(crate) fn obtain<E>(
        &self,
        item: &Artifact,
        installed: &[PathBuf],
        urls: &[String],
        mut fetch: impl FnMut(&str, u64) -> Result<Vec<u8>, E>,
    ) -> Result<(Vec<u8>, Source), FetchError<E>> {
        if item.component.delivery == Delivery::Bundled {
            let name = format!("{}{}", item.component.name, std::env::consts::EXE_SUFFIX);
            return installed
                .iter()
                .find_map(|dir| item.read(&dir.join(&name)))
                .map(|bytes| (bytes, Source::Installed))
                .ok_or(FetchError::Unavailable);
        }
        let name = item.installed_name();
        let versioned = matches!(item.component.protocol, Protocol::Framed(_)).then(|| {
            format!(
                "{}-{}-{}{}",
                item.component.name,
                item.component.version,
                item.system(),
                std::env::consts::EXE_SUFFIX
            )
        });
        let legacy = self
            .root
            .as_ref()
            .filter(|_| item.component.name == "inlay-server")
            .map(|root| root.join("servers").join(item.digest()).join(&name));
        for dir in installed {
            for filename in versioned.iter().chain(std::iter::once(&name)) {
                if let Some(content) = item.read(&dir.join(filename)) {
                    return Ok((content, Source::Installed));
                }
            }
        }
        for path in self.path(item).into_iter().chain(legacy) {
            if let Some(content) = item.read(&path) {
                return Ok((content, Source::Cache));
            }
        }
        let mut first = None;
        for url in urls {
            let error = match fetch(url, item.size) {
                Ok(content) if item.matches(&content) => return Ok((content, Source::Downloaded)),
                Ok(_) => FetchError::Invalid,
                Err(e) => FetchError::Download(e),
            };
            first.get_or_insert(error);
        }
        Err(first.unwrap_or(FetchError::Unavailable))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Installed,
    Cache,
    Downloaded,
}

/// 只有新制品核验通过且落盘成功后才淘汰历史副本。清理仅处理本组件、本平台的受管普通文件。
pub(crate) fn store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|err| err.error)?;
    let mut past = fs::read_dir(dir)?
        .flatten()
        .filter_map(|entry| {
            let file = entry.path();
            let name = file.file_name()?.to_str()?.strip_suffix(".bin")?;
            let (_, hex) = name.rsplit_once('-')?;
            if file == path
                || !entry.file_type().ok()?.is_file()
                || hex.len() != 64
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            Some((
                entry.metadata().ok()?.modified().ok()?,
                file.clone(),
                hex.to_owned(),
            ))
        })
        .collect::<Vec<_>>();
    past.sort_unstable_by(|a, b| b.cmp(a));
    // 修改时间最新的缓存也可能已经损坏。为宿主回退留下最近一份内容完整的制品。
    let mut retained = false;
    for (_, old, digest) in past {
        if !retained && read_file(&old, None).is_some_and(|data| sha256(&data) == digest) {
            retained = true;
        } else {
            let _ = fs::remove_file(old);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
