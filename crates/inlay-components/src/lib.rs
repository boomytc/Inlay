//! 官方独立组件。宿主在激活时提供组件目录和下载方法，库本身不创建全局监听或定时器。
//!
//! 发布版的信任起点是随应用编译的公钥和构建清单。声明式扩展不参与组件发现。

mod artifact;
mod catalog;
mod launch;
mod local;
pub mod protocol;

pub use artifact::{Artifact, Cache, FetchError, is_system, parse_manifest};
pub use catalog::{Catalog, CatalogError, Requirement};
pub use inlay_process::{Control, Process};
pub use launch::{Activation, Connected, LaunchError};
pub use local::{Bundled, current_system};

/// 官方组件的分发方式。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Delivery {
    /// 随桌面应用安装。
    Bundled,
    /// 由宿主按需取得，允许使用已核验的离线副本。
    OnDemand,
}

/// 通信协议。终端和远端服务保留已有的二进制协议。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protocol {
    /// 终端，严格匹配版本。
    Pty(u32),
    /// 远程工作区，严格匹配版本。
    Remote(u32),
    /// 通用组件，握手协商版本及能力。
    Framed(protocol::Offer),
}

/// 官方组件的描述。标识由宿主提供，版本可以借用已验证清单中的文本。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Component<'a> {
    name: &'static str,
    version: &'a str,
    delivery: Delivery,
    protocol: Protocol,
}

impl<'a> Component<'a> {
    /// 随当前版本安装的本机终端进程。
    pub const fn terminal(protocol: u32) -> Self {
        Self {
            name: "inlay-pty",
            version: inlay_version::VERSION,
            delivery: Delivery::Bundled,
            protocol: Protocol::Pty(protocol),
        }
    }

    /// 与当前版本配套的远端服务进程。
    pub const fn server(protocol: u32) -> Self {
        Self {
            name: "inlay-server",
            version: inlay_version::VERSION,
            delivery: Delivery::OnDemand,
            protocol: Protocol::Remote(protocol),
        }
    }

    /// 使用通用协议的其他官方组件。名称和版本只允许单个安全路径段。
    fn framed(
        name: &'static str,
        version: &'a str,
        delivery: Delivery,
        offer: protocol::Offer,
    ) -> Option<Self> {
        let valid = |s: &str| {
            !s.is_empty()
                && s.len() <= 96
                && s.as_bytes()[0].is_ascii_alphanumeric()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._+".contains(&b))
                && !s.ends_with('.')
        };
        (official_name(name) && valid(version)).then_some(Self {
            name,
            version,
            delivery,
            protocol: Protocol::Framed(offer),
        })
    }

    /// 固定标识，同时是安装位置中的文件名（不含系统后缀）。
    pub const fn name(self) -> &'static str {
        self.name
    }

    /// 组件版本。
    pub const fn version(self) -> &'a str {
        self.version
    }

    /// 当前组件的交付位置。
    pub const fn delivery(self) -> Delivery {
        self.delivery
    }

    /// 组件使用的协议。
    pub const fn protocol(self) -> Protocol {
        self.protocol
    }

    /// 专属协议的握手版本是否匹配。
    pub fn accepts(self, protocol: Protocol) -> bool {
        match (self.protocol, protocol) {
            (Protocol::Pty(v), Protocol::Pty(w)) | (Protocol::Remote(v), Protocol::Remote(w)) => {
                v == w
            }
            (Protocol::Framed(a), Protocol::Framed(b)) => a.negotiate(b).is_some(),
            _ => false,
        }
    }
}

fn official_name(name: &str) -> bool {
    let Some(tail) = name.strip_prefix("inlay-") else {
        return false;
    };
    !tail.is_empty()
        && name.len() <= 96
        && !matches!(tail, "pty" | "server")
        && tail.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
        })
        && !name.ends_with('.')
}
