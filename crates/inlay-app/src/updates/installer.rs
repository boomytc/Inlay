//! Windows：按安装包留下的标记区分 NSIS 安装与未安装副本，只有 NSIS 安装版支持应用内自动更新。
//!
//! 更新包通过签名核对后交给独立的 PowerShell 进程；它等应用退出后运行 NSIS 静默安装命令，
//! 要求过重新启动时再启动新版本。
//!
//! 核对和安装之间更新包一直放在临时目录里：核对时记下内容的摘要，更新进程安装前以不允许
//! 写入和删除的方式打开它、再比对一次，安装结束才放开。安装后主程序没有变化（静默安装会
//! 跳过被占用的文件）算作失败。

#![allow(
    clippy::disallowed_methods,
    reason = "只访问本机：更新包和安装标记在本机"
)]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};

use ed25519_dalek::VerifyingKey;
use inlay_i18n::t;
use sha2::{Digest, Sha256};

use super::{Item, cannot_write, download, verify};

/// appcast 中本平台更新包的系统名称。
pub const OS: &str = "windows";
/// Windows 的更新清单（仅包含主流 NSIS 安装包）。
pub const FEED_FILE: &str = "appcast-windows.xml";

/// 通过了签名核对的更新包和它内容的 SHA-256（小写十六进制）；只记在内存里。
static VERIFIED: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

/// 返回 `bytes` 的 SHA-256，小写十六进制。
fn digest(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 读取主程序旁的标记，判断是否为 NSIS 安装包安装的版本。
fn installed_at(exe: &Path) -> bool {
    let Some(dir) = exe.parent() else {
        return false;
    };
    std::fs::read_to_string(dir.join("inlay-installation"))
        .is_ok_and(|marker| marker.trim() == "nsis")
}

/// 当前运行程序是否由 NSIS 安装包安装。
pub(super) fn is_installed() -> bool {
    std::env::current_exe()
        .ok()
        .is_some_and(|exe| installed_at(&exe))
}

/// 正在运行的已安装程序；非 NSIS 安装副本返回 `None`。
pub fn locate() -> Option<PathBuf> {
    std::env::current_exe().ok().filter(|exe| installed_at(exe))
}

/// 下载并核对安装包，下载期间把已下载的百分比交给 `progress`；失败时删除整个临时目录。
///
/// # Errors
/// 安装类型不明、下载或签名核对失败时返回原因。
pub fn prepare(
    item: &Item,
    exe: &Path,
    key: &VerifyingKey,
    progress: &dyn Fn(u8),
) -> Result<PathBuf, String> {
    if !installed_at(exe) {
        return Err(t!("settings-updates-error-location").to_owned());
    }
    let dir = std::env::temp_dir().join("inlay-update");
    prepare_in(&dir, item, key, progress)
}

/// [`prepare`]，显式指定输出目录，供隔离测试使用。
fn prepare_in(
    dir: &Path,
    item: &Item,
    key: &VerifyingKey,
    progress: &dyn Fn(u8),
) -> Result<PathBuf, String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| cannot_write(dir, &e))?;
    let setup = dir.join("inlay-setup.exe");
    let result = download(&item.url, &setup, item.length, progress).and_then(|()| {
        let bytes = std::fs::read(&setup).map_err(|e| e.to_string())?;
        verify(item, &bytes, key)?;
        Ok(digest(&bytes))
    });
    match result {
        Ok(digest) => {
            let mut verified = VERIFIED.lock().unwrap_or_else(PoisonError::into_inner);
            *verified = Some((setup.clone(), digest));
            Ok(setup)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(dir);
            Err(e)
        }
    }
}

/// 启动独立的更新进程，由它等待本进程退出后安装，并按 `relaunch` 决定是否重启。
///
/// 脚本以 `-Command` 传入，参数经环境变量传递：执行策略只限制脚本文件，不限制命令行输入，
/// 因此不需要 `-ExecutionPolicy Bypass`。安全软件的行为规则会拦截由图形界面程序发起、带
/// `-ExecutionPolicy Bypass` 的 PowerShell 进程。
pub fn after_exit(setup: &Path, relaunch: bool) {
    let result = (|| -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        if !installed_at(&exe) {
            return Err(t!("settings-updates-error-location").to_owned());
        }
        // 只安装这次运行中核对过的那一个：摘要交给更新进程，它在安装前再比对一次。
        let verified = VERIFIED.lock().unwrap_or_else(PoisonError::into_inner);
        let digest = (verified.as_ref())
            .filter(|(path, _)| path == setup)
            .map(|(_, digest)| digest.clone())
            .ok_or_else(|| t!("settings-updates-error-signature").to_owned())?;
        drop(verified);
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(include_str!("installer/update.ps1"))
            .env("INLAY_UPDATE_PARENT", std::process::id().to_string())
            .env("INLAY_UPDATE_SETUP", setup)
            .env("INLAY_UPDATE_SHA256", digest)
            .env("INLAY_UPDATE_EXE", exe)
            .env("INLAY_UPDATE_RELAUNCH", if relaunch { "1" } else { "0" })
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("inlay: 无法运行安装包：{e}");
    }
}

#[cfg(test)]
mod tests;
