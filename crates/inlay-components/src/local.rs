//! 随应用安装的组件。在进程启动前核对应用内置的公钥及安装包中的签名。
//! 签名覆盖组件标识、版本、系统、长度和摘要，见 `release/common/components.mjs`。

use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use ed25519_dalek::{Signature, VerifyingKey};

use crate::{Artifact, Component, Delivery, Process, Protocol, protocol};

/// 官方发布任务从更新公钥生成。未配置时为开发构建，仍检查握手协议。
const PUBLIC_KEY: Option<&str> = option_env!("INLAY_COMPONENT_KEY_HEX");

/// 由宿主定位的本机安装目录和平台。
pub struct Bundled {
    bin: PathBuf,
    resources: PathBuf,
    system: String,
}

impl Bundled {
    /// 从当前可执行文件确定平台与安装位置。
    ///
    /// # Errors
    ///
    /// 无法确定安装位置时返回系统错误。
    pub fn current() -> io::Result<Self> {
        let exe = std::env::current_exe()?;
        let bin = exe.parent().ok_or(io::ErrorKind::NotFound)?.to_owned();
        let resources = if cfg!(target_os = "macos") {
            bin.parent()
                .ok_or(io::ErrorKind::NotFound)?
                .join("Resources")
        } else if cfg!(unix) {
            bin.parent()
                .ok_or(io::ErrorKind::NotFound)?
                .join("lib/inlay")
        } else {
            bin.clone()
        };
        let system = system(std::env::consts::OS, std::env::consts::ARCH);
        Ok(Self {
            bin,
            resources,
            system,
        })
    }
}

impl inlay_modules::ServiceProvider<Component> for Bundled {
    type Output = io::Result<Process>;
    fn provide(&self, component: Component) -> Self::Output {
        let path = self.resolve(
            component,
            PUBLIC_KEY,
            std::env::var_os("INLAY_PTY").map(PathBuf::from),
        )?;
        let mut command = Command::new(path);
        if matches!(component.protocol, Protocol::Pty(_)) {
            Process::spawn_with_stderr(&mut command, Stdio::inherit())
        } else {
            Process::spawn(&mut command)
        }
    }
}

impl Bundled {
    /// 为使用通用协议的内置官方组件执行签名校验、启动和能力握手。
    /// 宿主在后台执行，由返回的会话持有进程。
    ///
    /// # Errors
    ///
    /// 组件并非通用协议、无法验证或启动、握手失败时返回错误。
    pub fn connect(
        &self,
        component: Component,
        timeout: std::time::Duration,
    ) -> Result<protocol::Session, protocol::Error> {
        let Protocol::Framed(required) = component.protocol else {
            return Err(protocol::Error::Incompatible);
        };
        protocol::Session::connect(
            inlay_modules::ServiceProvider::provide(self, component)?,
            required,
            timeout,
        )
    }

    fn resolve(
        &self,
        component: Component,
        key: Option<&str>,
        dev_pty: Option<PathBuf>,
    ) -> io::Result<PathBuf> {
        if component.delivery != Delivery::Bundled {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = self.bin.join(format!(
            "{}{}",
            component.name,
            std::env::consts::EXE_SUFFIX
        ));
        let Some(key) = key else {
            let file = if matches!(component.protocol, Protocol::Pty(_)) {
                dev_pty.unwrap_or(file)
            } else {
                file
            };
            return std::path::absolute(file);
        };
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        let (artifact, _) =
            Artifact::from_file(component, &self.system, &file).ok_or_else(invalid)?;
        let mut signature = [0u8; 64];
        let sidecar = self.resources.join(format!("{}.sig", component.name));
        if !std::fs::symlink_metadata(&sidecar)?.is_file() {
            return Err(invalid());
        }
        let mut detached = std::fs::File::open(sidecar)?;
        if detached.metadata()?.len() != signature.len() as u64 {
            return Err(invalid());
        }
        detached.read_exact(&mut signature)?;
        artifact.check_signature(key, &signature)?;
        Ok(file)
    }
}

impl Artifact {
    /// 对独立分发的制品清单逐项验签。签名覆盖完整目标元数据，核对文件本身仍用 [`Self::matches`]。
    /// 宿主构建时已经固定 SHA-256 的远端制品无需此步骤。
    ///
    /// # Errors
    ///
    /// 开发构建未固定发布公钥、公钥不合法或签名不匹配时拒绝使用该项。
    pub fn verify_signature(&self, signature: &[u8; 64]) -> io::Result<()> {
        self.check_signature(
            PUBLIC_KEY.ok_or(io::ErrorKind::PermissionDenied)?,
            signature,
        )
    }

    fn check_signature(&self, hex: &str, signature: &[u8; 64]) -> io::Result<()> {
        let key = public_key(hex).ok_or(io::ErrorKind::InvalidData)?;
        key.verify_strict(&message(self), &Signature::from_bytes(signature))
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }
}

fn system(os: &str, arch: &str) -> String {
    match (os, arch) {
        ("macos", "aarch64") => "Darwin-arm64".into(),
        ("macos", _) => format!("Darwin-{arch}"),
        ("windows", _) => format!("Windows-{arch}"),
        ("linux", _) => format!("Linux-{arch}"),
        _ => format!("{os}-{arch}"),
    }
}

fn public_key(hex: &str) -> Option<VerifyingKey> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    VerifyingKey::from_bytes(&bytes).ok()
}

fn message(artifact: &Artifact) -> Vec<u8> {
    format!(
        "inlay-component-v1\n{}\n{}\n{}\n{}\n{}\n",
        artifact.component.name,
        artifact.component.version,
        artifact.system(),
        artifact.size(),
        artifact.sha256()
    )
    .into_bytes()
}

#[cfg(test)]
mod tests;
