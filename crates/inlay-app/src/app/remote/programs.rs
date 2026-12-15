//! 远端服务适配：向部署协议提供各平台的大小和远端目录摘要。
//! 远端明确请求上传时，才由组件管理器取得符合清单的字节。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use inlay_backend::remote::{PROTOCOL_VERSION, Program};
use inlay_components::{Artifact, Cache, Component, FetchError, is_system, parse_manifest};
use inlay_i18n::t;

const SERVER: Component = Component::server(PROTOCOL_VERSION);
const SERVER_DIR: &str = "INLAY_SERVER_DIR";
const DOWNLOAD_TIMEOUT: u64 = 300;

/// 返回可能放有服务进程的目录，按查找的顺序。
///
/// 环境变量 [`SERVER_DIR`] 指定时只看它。否则是本程序所在的目录（Windows 的安装目录和便携版、
/// 开发时的构建目录），以及各系统安装包中放置数据文件的位置：macOS 应用包的 `Resources`，
/// Linux 上与 `bin` 并列的 `lib/inlay`。
fn server_dirs() -> Vec<PathBuf> {
    if let Some(dir) = std::env::var_os(SERVER_DIR) {
        return vec![PathBuf::from(dir)];
    }
    let program = std::env::current_exe().ok();
    let Some(beside) = program.as_deref().and_then(Path::parent) else {
        return Vec::new();
    };
    let mut dirs = vec![beside.to_path_buf()];
    if let Some(prefix) = beside.parent() {
        if cfg!(target_os = "macos") {
            dirs.push(prefix.join("Resources"));
        } else if cfg!(unix) {
            dirs.push(prefix.join("lib/inlay"));
        }
    }
    dirs
}

/// 返回可用的组件。开发构建未提供发布清单时允许本地制品，清单无效时禁用部署。
pub(super) fn programs() -> Vec<Program> {
    catalog(
        option_env!("INLAY_REMOTE_SERVERS"),
        option_env!("INLAY_COMPONENT_KEY_HEX").is_some(),
        &server_dirs(),
        inlay_config::files::cache_dir().as_deref(),
        option_env!("INLAY_UPDATE_CHANNELS").unwrap_or_default(),
    )
}

fn catalog(
    manifest: Option<&str>,
    release: bool,
    installed: &[PathBuf],
    root: Option<&Path>,
    channels: &str,
) -> Vec<Program> {
    let Some(text) = manifest else {
        return if release {
            Vec::new()
        } else {
            installed_programs(installed)
        };
    };
    parse_manifest(SERVER, text)
        .unwrap_or_default()
        .into_iter()
        .map(|item| {
            let urls = item.urls(channels);
            let dirs = installed.to_vec();
            let cache = Cache::new(root.map(Path::to_owned));
            Program {
                system: item.system().to_owned(),
                digest: item.digest().to_owned(),
                size: item.size(),
                fetch: Arc::new(move || acquire(&cache, &item, &dirs, &urls)),
            }
        })
        .collect()
}

/// 仅开发构建读取安装位置中的程序。发布版始终从已验证的清单解析目标。
#[allow(clippy::disallowed_methods, reason = "只访问本机安装位置")]
fn installed_programs(dirs: &[PathBuf]) -> Vec<Program> {
    let entries = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .flatten();
    let mut programs = Vec::new();
    let prefix = format!("{}-", SERVER.name());
    for entry in entries {
        let name = entry.file_name();
        let Some(system) = name
            .to_str()
            .and_then(|n| n.strip_prefix(&prefix))
            .filter(|s| is_system(s))
        else {
            continue;
        };
        if programs
            .iter()
            .any(|known: &Program| known.system == system)
        {
            continue;
        }
        if let Some((item, content)) = Artifact::from_file(SERVER, system, &entry.path()) {
            programs.push(Program::with_content(
                system.to_owned(),
                item.digest().to_owned(),
                content,
            ));
        }
    }
    programs
}

fn acquire(
    cache: &Cache,
    item: &Artifact,
    dirs: &[PathBuf],
    urls: &[String],
) -> Result<Vec<u8>, String> {
    cache
        .acquire(item, dirs, urls, |url, size| {
            crate::web::fetch(url, DOWNLOAD_TIMEOUT, Some(size))
        })
        .map_err(|failure| match failure {
            FetchError::Unavailable => t!("workspace-remote-no-server").to_owned(),
            FetchError::Invalid => crate::web::Failure::Invalid.message(),
            FetchError::Download(error) => error.message(),
        })
}

#[cfg(test)]
mod tests;
