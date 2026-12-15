//! 本地及远程工作区公用的路径、环境和文件操作。
#![cfg_attr(any(test, feature = "test-support"), allow(clippy::disallowed_methods))]

use std::borrow::Cow;
use std::path::{Path, PathBuf};
pub mod background;
pub mod copying;
pub mod environment;
pub mod host;
pub mod remote_env;
#[cfg(any(test, feature = "test-support"))]
pub mod test_util;
pub mod wsl;

/// 返回路径的最后一段（文件名或目录名），远端路径按远端的写法；没有最后一段（如根目录）时
/// 返回 `None`。
pub fn file_name(path: &Path) -> Option<Cow<'_, str>> {
    if let Some(remote) = inlay_backend::locate(path) {
        let name = remote.name();
        return (!name.is_empty()).then(|| String::from_utf8_lossy(name).into_owned().into());
    }
    path.file_name().map(|name| name.to_string_lossy())
}

/// 返回用于显示的名称：路径的最后一段（见 [`file_name`]）；没有最后一段时返回整个路径，
/// 远端的根目录显示为 `目标:/`。
pub fn display_name(path: &Path) -> Cow<'_, str> {
    file_name(path).unwrap_or_else(|| match inlay_backend::locate(path) {
        Some(_) => inlay_backend::display(path).unwrap_or_default().into(),
        None => path.to_string_lossy(),
    })
}

/// 把真实路径 `path` 换成目录 `given`（真实路径为 `real`）的写法；换不了时返回 `None`。
///
/// `path` 在 `real` 下时直接换前缀。否则取 `given` 与 `real` 末尾相同的各段之前的部分作为链接
/// 两端（`/var/x` 与 `/private/var/x` 是 `/var` 与 `/private/var`），换前缀后解开符号链接仍是
/// `path` 才采用：链接也可能只指向 `real` 本身，不涉及它的上级。
pub fn respell(path: &Path, given: &Path, real: &Path) -> Option<PathBuf> {
    let join = |base: &Path, rest: &Path| match rest.as_os_str().is_empty() {
        true => base.to_path_buf(),
        false => base.join(rest),
    };
    if let Ok(rest) = path.strip_prefix(real) {
        return Some(join(given, rest));
    }
    let (mut link, mut target) = (given, real);
    while link.file_name().is_some() && link.file_name() == target.file_name() {
        (link, target) = (link.parent()?, target.parent()?);
    }
    let candidate = join(link, path.strip_prefix(target).ok()?);
    let same = inlay_config::files::canonicalize(&candidate).is_ok_and(|c| c == path);
    same.then_some(candidate)
}
