//! 仅宿主能声明所需能力、组件和版本范围。外部清单整份验签后才允许选择可执行制品。
//! 产品版本、组件版本和 IPC 协议版本分别比较，避免按字典序比较 1.10 与 1.9。

use std::cmp::Reverse;
use std::collections::BTreeSet;

use ed25519_dalek::{Signature, VerifyingKey};

use crate::local::{PUBLIC_KEY, current_system, public_key};
use crate::protocol::Offer;
use crate::{Artifact, Component, Delivery, official_name};

const HEADER: &str = "inlay-component-catalog-v1";
const MAX_MANIFEST: usize = 64 * 1024;
const MAX_RECORDS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version([u32; 3]);

fn number<T: std::str::FromStr>(text: &str) -> Option<T> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

impl Version {
    fn parse(text: &str) -> Option<Self> {
        if text.len() > 32 {
            return None;
        }
        let mut fields = text.split('.');
        let values = [
            number(fields.next()?)?,
            number(fields.next()?)?,
            number(fields.next()?)?,
        ];
        fields.next().is_none().then_some(Self(values))
    }
}

#[derive(Debug, Clone, Copy)]
struct Range {
    first: Version,
    last: Version,
}

impl Range {
    fn new(first: &str, last: &str) -> Option<Self> {
        let (first, last) = (Version::parse(first)?, Version::parse(last)?);
        (first <= last).then_some(Self { first, last })
    }

    fn contains(self, v: Version) -> bool {
        self.first <= v && v <= self.last
    }
}

/// 由应用静态声明的独立组件需求，名称和最高权限不能由扩展或工作区指定。
#[derive(Debug, Clone, Copy)]
pub struct Requirement {
    name: &'static str,
    versions: Range,
    protocol: Offer,
    delivery: Delivery,
}

impl Requirement {
    /// 允许的组件版本为闭区间。保留已有 PTY 和 SSH 服务的专用协议与版本策略。
    pub fn framed(name: &'static str, first: &str, last: &str, protocol: Offer) -> Option<Self> {
        if !official_name(name) {
            return None;
        }
        Some(Self {
            name,
            versions: Range::new(first, last)?,
            protocol,
            delivery: Delivery::OnDemand,
        })
    }

    /// 仅允许随应用交付的制品。不会从缓存或网络查找其他版本。
    #[must_use]
    pub fn bundled(mut self) -> Self {
        self.delivery = Delivery::Bundled;
        self
    }
}

/// 清单在发出下载请求或启动进程之前被拒绝。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogError {
    /// 无受信公钥、签名无效或清单属于其他组件。
    Untrusted,
    /// 格式、范围、摘要、大小或标识重复等错误。
    Invalid,
    /// 当前平台、宿主版本、指定组件版本、协议或所需能力没有兼容的组合。
    Incompatible,
}

#[derive(Debug)]
pub(crate) struct Release<'a> {
    pub(crate) item: Artifact<'a>,
    number: Version,
    pub(crate) required: Offer,
}

/// 已验证并筛选到本机的官方组件版本。清单本身不提供下载地址、程序路径或启动参数。
#[derive(Debug)]
pub struct Catalog<'a> {
    pub(crate) releases: Vec<Release<'a>>,
}

impl Catalog<'static> {
    /// 使用应用构建时固定的完整清单，不能传入来自用户目录的内容。
    ///
    /// # Errors
    /// 名称不符、清单无效或没有兼容版本。
    pub fn embedded(requirement: Requirement, text: &'static str) -> Result<Self, CatalogError> {
        Self::parse(requirement, text)
    }
}

impl<'a> Catalog<'a> {
    /// 验证独立发布清单，信任根固定为构建时内置的官方公钥。
    ///
    /// # Errors
    /// 没有受信公钥、签名无效、清单结构错误或没有兼容版本。
    pub fn signed(
        requirement: Requirement,
        text: &'a str,
        signature: &[u8; 64],
    ) -> Result<Self, CatalogError> {
        let key = PUBLIC_KEY
            .and_then(public_key)
            .ok_or(CatalogError::Untrusted)?;
        Self::verify(requirement, text, signature, &key)
    }

    fn verify(
        requirement: Requirement,
        text: &'a str,
        signature: &[u8; 64],
        key: &VerifyingKey,
    ) -> Result<Self, CatalogError> {
        if text.len() > MAX_MANIFEST {
            return Err(CatalogError::Invalid);
        }
        key.verify_strict(text.as_bytes(), &Signature::from_bytes(signature))
            .map_err(|_| CatalogError::Untrusted)?;
        Self::parse(requirement, text)
    }

    fn parse(requirement: Requirement, text: &'a str) -> Result<Self, CatalogError> {
        use CatalogError::{Incompatible, Invalid, Untrusted};
        if text.len() > MAX_MANIFEST || !text.is_ascii() {
            return Err(Invalid);
        }
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err(Invalid);
        }
        if lines.next() != Some(requirement.name) {
            return Err(Untrusted);
        }
        let host = Version::parse(inlay_version::VERSION).ok_or(Invalid)?;
        let system = current_system();
        let mut releases = Vec::new();
        let mut seen = BTreeSet::new();
        for line in lines {
            if seen.len() >= MAX_RECORDS || line.bytes().any(|b| b.is_ascii_whitespace()) {
                return Err(Invalid);
            }
            let mut fields = line.split(':');
            let platform = fields.next().ok_or(Invalid)?;
            let release = fields.next().ok_or(Invalid)?;
            let version = Version::parse(release).ok_or(Invalid)?;
            let hosts = Range::new(fields.next().ok_or(Invalid)?, fields.next().ok_or(Invalid)?)
                .ok_or(Invalid)?;
            let offer = Offer::new(
                fields.next().and_then(number).ok_or(Invalid)?,
                fields.next().and_then(number).ok_or(Invalid)?,
                fields.next().and_then(number).ok_or(Invalid)?,
            )
            .ok_or(Invalid)?;
            let size = fields.next().ok_or(Invalid)?;
            let digest = fields.next().ok_or(Invalid)?;
            if fields.next().is_some()
                || !size.bytes().all(|b| b.is_ascii_digit())
                || !seen.insert((platform, version))
            {
                return Err(Invalid);
            }
            let spec = Component::framed(requirement.name, release, requirement.delivery, offer)
                .ok_or(Invalid)?;
            let item = Artifact::from_manifest(spec, platform, size, digest).ok_or(Invalid)?;
            if platform == system
                && hosts.contains(host)
                && requirement.versions.contains(version)
                && let Some(required) = requirement.protocol.intersection(offer)
            {
                releases.push(Release {
                    item,
                    number: version,
                    required,
                });
            }
        }
        if seen.is_empty() {
            return Err(Invalid);
        }
        if releases.is_empty() {
            return Err(Incompatible);
        }
        releases.sort_unstable_by_key(|r| Reverse(r.number));
        Ok(Self { releases })
    }

    /// 按从新到旧列出通过约束的本机制品，不访问磁盘或网络。
    pub fn compatible(&self) -> impl Iterator<Item = &Artifact<'a>> {
        self.releases.iter().map(|r| &r.item)
    }

    /// 用户明确回退至一个仍在清单和宿主范围内的版本。之后只尝试该版本。
    ///
    /// # Errors
    /// 版本格式错误或已不允许使用这个版本。
    pub fn pin(mut self, version: &str) -> Result<Self, CatalogError> {
        let wanted = Version::parse(version).ok_or(CatalogError::Invalid)?;
        self.releases.retain(|e| e.number == wanted);
        if self.releases.is_empty() {
            return Err(CatalogError::Incompatible);
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests;
