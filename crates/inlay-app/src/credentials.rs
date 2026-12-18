//! Git 的 HTTP(S) 凭据和远程连接的 SSH 登录密码的保存位置：操作系统的凭据存储，不写入文件。
//!
//! macOS 为钥匙串，Windows 为凭据管理器，其他 Unix 平台为 Secret Service（D-Bus）。两类条目分属
//! 两个服务名（[`GIT`]、[`SSH`]），内容都是用户名、换行符和密码。Git 条目的名称是 `协议://主机`
//! 或 `协议://用户名@主机`，SSH 条目的名称是连接目标。测试中使用进程内的表，不访问系统的凭据存储。

#[cfg(all(target_os = "macos", not(test)))]
#[path = "credentials/macos.rs"]
mod imp;
#[cfg(all(windows, not(test)))]
#[path = "credentials/windows.rs"]
mod imp;
#[cfg(all(unix, not(target_os = "macos"), not(test)))]
#[path = "credentials/secret_service.rs"]
mod imp;
#[cfg(any(test, not(any(unix, windows))))]
mod imp {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, PoisonError};

    /// 各条目，键是（服务名，条目名）。
    static ENTRIES: Mutex<BTreeMap<(String, String), String>> = Mutex::new(BTreeMap::new());

    fn entries() -> std::sync::MutexGuard<'static, BTreeMap<(String, String), String>> {
        ENTRIES.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn key(service: &str, name: &str) -> (String, String) {
        (service.to_owned(), name.to_owned())
    }

    pub(super) fn available() -> bool {
        cfg!(test)
    }

    pub(super) fn get(service: &str, name: &str) -> Option<String> {
        entries().get(&key(service, name)).cloned()
    }

    pub(super) fn set(service: &str, name: &str, secret: &str) -> bool {
        entries().insert(key(service, name), secret.to_owned());
        true
    }

    pub(super) fn delete(service: &str, name: &str) {
        entries().remove(&key(service, name));
    }

    pub(super) fn names(service: &str) -> Vec<String> {
        let entries = entries();
        let found = entries.keys().filter(|(owner, _)| owner == service);
        found.map(|(_, name)| name.clone()).collect()
    }
}

/// Git 的 HTTP(S) 凭据在系统凭据存储中所属的服务名，用户在系统的钥匙串工具中按此名称查找。
const GIT: &str = "Inlay Git";
/// 已在 Inlay 中显式登录的托管平台账号令牌所属的服务名，与普通记住密码（[`GIT`]）隔离：
/// 关闭 `git.rememberCredentials` 时只清除 [`GIT`]，绝不误删托管账号令牌。
const GIT_ACCOUNT: &str = "Inlay Git Account";
/// 远程连接的 SSH 登录密码所属的服务名，与 [`GIT`] 分开：关闭其中一类时只清除这一类。
const SSH: &str = "Inlay SSH";

/// 一份已保存的凭据。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Credential {
    /// 用户名。
    pub username: String,
    /// 密码或访问令牌。
    pub password: String,
}

/// 是否有可用的系统凭据存储。
pub(crate) fn available() -> bool {
    imp::available()
}

/// 校验用户名或密码不含回车/换行符，防止破坏存储格式或向 `git-credential` 协议注入额外行。
fn valid_secret_part(text: &str) -> bool {
    !text.contains(['\r', '\n'])
}

/// 规范化 `scheme://host` 为小写并去掉末尾斜杠；含非法字符时返回 `None`。
fn normalize_origin(origin: &str) -> Option<String> {
    let origin = origin.trim().trim_end_matches('/');
    let (scheme, host) = origin.split_once("://")?;
    let scheme = scheme.trim().to_ascii_lowercase();
    let host = host.trim().to_ascii_lowercase();
    if scheme.is_empty()
        || host.is_empty()
        || !valid_secret_part(&scheme)
        || !valid_secret_part(&host)
        || host.contains('/')
    {
        return None;
    }
    Some(format!("{scheme}://{host}"))
}

/// 返回 `scheme://host` 的条目名；`username` 不为空时是该用户名专用的条目。
fn entry(origin: &str, username: Option<&str>) -> Option<String> {
    let origin = normalize_origin(origin)?;
    let (scheme, host) = origin.split_once("://")?;
    Some(match username {
        Some(user) => {
            if !valid_secret_part(user) {
                return None;
            }
            format!("{scheme}://{user}@{host}")
        }
        None => origin,
    })
}

/// 读取服务 `service` 的条目 `name`。
fn read(service: &str, name: &str) -> Option<Credential> {
    let secret = imp::get(service, name)?;
    let (username, password) = secret.split_once('\n')?;
    if !valid_secret_part(username) || !valid_secret_part(password) {
        return None;
    }
    Some(Credential {
        username: username.to_owned(),
        password: password.to_owned(),
    })
}

/// 返回为 `origin`（`scheme://host`）保存的普通凭据；`username` 不为空时只返回该用户名的凭据。
pub(crate) fn find(origin: &str, username: Option<&str>) -> Option<Credential> {
    let found = read(GIT, &entry(origin, username)?)?;
    username
        .is_none_or(|user| user == found.username)
        .then_some(found)
}

/// 保存 `origin` 的普通凭据，返回是否成功。
///
/// 写入两个条目：该用户名专用的条目，以及地址不含用户名时使用的条目。
pub(crate) fn save(origin: &str, credential: &Credential) -> bool {
    if !valid_secret_part(&credential.username) || !valid_secret_part(&credential.password) {
        return false;
    }
    let (Some(own), Some(shared)) = (
        entry(origin, Some(&credential.username)),
        entry(origin, None),
    ) else {
        return false;
    };
    let secret = format!("{}\n{}", credential.username, credential.password);
    let own = imp::set(GIT, &own, &secret);
    imp::set(GIT, &shared, &secret) && own
}

/// 删除 `origin` 的普通凭据；`username` 不为空时只删除该用户名的凭据。
pub(crate) fn forget(origin: &str, username: Option<&str>) {
    let Some(shared) = entry(origin, None) else {
        return;
    };
    if let Some(user) = username {
        if let Some(name) = entry(origin, Some(user)) {
            imp::delete(GIT, &name);
        }
        if read(GIT, &shared).is_some_and(|found| found.username != user) {
            return;
        }
    }
    imp::delete(GIT, &shared);
}

/// 删除普通凭据存储中属于 `origin`（`scheme://host`，不区分大小写）的全部条目
/// （包括共享条目 `scheme://host` 与各 `scheme://user@host` 专用条目）。
pub(crate) fn forget_origin(origin: &str) {
    let Some(target) = normalize_origin(origin) else {
        return;
    };
    for name in imp::names(GIT) {
        if entry_origin(&name).as_deref() == Some(target.as_str()) {
            imp::delete(GIT, &name);
        }
    }
}

/// 从条目名（`scheme://host` 或 `scheme://user@host`）提取规范化的小写来源 `scheme://host`。
fn entry_origin(name: &str) -> Option<String> {
    let (scheme, rest) = name.split_once("://")?;
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    let scheme = scheme.trim().to_ascii_lowercase();
    let host = host.trim().trim_end_matches('/').to_ascii_lowercase();
    (!scheme.is_empty() && !host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// 保存托管账号在 `origin` 下指定用户 `username` 的专用凭据（不覆盖同一主机的共享默认条目）。
pub(crate) fn save_account(origin: &str, username: &str, password: &str) -> bool {
    if username.is_empty() || !valid_secret_part(username) || !valid_secret_part(password) {
        return false;
    }
    let Some(own) = entry(origin, Some(username)) else {
        return false;
    };
    let secret = format!("{username}\n{password}");
    imp::set(GIT_ACCOUNT, &own, &secret)
}

/// 保存托管账号在 `origin` 下的专用凭据并同步为该主机的共享默认条目。
pub(crate) fn save_account_default(origin: &str, username: &str, password: &str) -> bool {
    if username.is_empty() || !valid_secret_part(username) || !valid_secret_part(password) {
        return false;
    }
    let (Some(own), Some(shared)) = (entry(origin, Some(username)), entry(origin, None)) else {
        return false;
    };
    let secret = format!("{username}\n{password}");
    let own_ok = imp::set(GIT_ACCOUNT, &own, &secret);
    imp::set(GIT_ACCOUNT, &shared, &secret) && own_ok
}

/// 读取托管账号在 `origin` 下指定用户 `username` 的专用凭据。
pub(crate) fn find_account(origin: &str, username: &str) -> Option<Credential> {
    if username.is_empty() || !valid_secret_part(username) {
        return None;
    }
    let found = read(GIT_ACCOUNT, &entry(origin, Some(username))?)?;
    (found.username == username).then_some(found)
}

/// 删除托管账号在 `origin` 下指定用户 `username` 的凭据；如果共享条目也是该用户则一并删除。
pub(crate) fn forget_account(origin: &str, username: &str) {
    let Some(shared) = entry(origin, None) else {
        return;
    };
    if let Some(name) = entry(origin, Some(username)) {
        imp::delete(GIT_ACCOUNT, &name);
    }
    if read(GIT_ACCOUNT, &shared).is_some_and(|found| found.username == username) {
        imp::delete(GIT_ACCOUNT, &shared);
    }
}

/// 将 `origin` 下托管账号的共享默认条目同步为 `next_default`；为 `None` 或找不到对应令牌时清除共享条目。
pub(crate) fn sync_default_account(origin: &str, next_default: Option<&str>) {
    let Some(shared) = entry(origin, None) else {
        return;
    };
    if let Some(user) = next_default
        && let Some(cred) = find_account(origin, user)
    {
        let secret = format!("{}\n{}", cred.username, cred.password);
        let _ = imp::set(GIT_ACCOUNT, &shared, &secret);
    } else {
        imp::delete(GIT_ACCOUNT, &shared);
    }
}

/// 返回系统凭据存储中已保存普通 Git 凭据涉及的规范化来源（`scheme://host`），按字典序去重。
pub(crate) fn list_git_origins() -> Vec<String> {
    let mut origins: Vec<String> = imp::names(GIT)
        .into_iter()
        .filter_map(|name| entry_origin(&name))
        .collect();
    origins.sort();
    origins.dedup();
    origins
}

/// 删除全部已保存的普通 Git 凭据（不影响已显式登录的托管账号令牌），返回涉及的地址数（个）。
pub(crate) fn forget_all() -> usize {
    let names = imp::names(GIT);
    for name in &names {
        imp::delete(GIT, name);
    }
    hosts(&names)
}

/// 返回为连接目标 `target` 保存的 SSH 登录密码；`username` 是保存时 `ssh` 提示中的
/// `用户@主机`，由调用方核对它与这次的提示相同。
///
/// 访问系统的凭据存储，可能等待用户解锁钥匙串：应在后台线程调用。
pub(crate) fn find_ssh(target: &str) -> Option<Credential> {
    read(SSH, target)
}

/// 保存连接目标 `target` 的 SSH 登录密码，返回是否成功；`login` 是 `ssh` 提示中的
/// `用户@主机`，含换行符时不保存。应在后台线程调用（见 [`find_ssh`]）。
pub(crate) fn save_ssh(target: &str, login: &str, password: &str) -> bool {
    !login.contains('\n') && imp::set(SSH, target, &format!("{login}\n{password}"))
}

/// 删除连接目标 `target` 的 SSH 登录密码。应在后台线程调用（见 [`find_ssh`]）。
pub(crate) fn forget_ssh(target: &str) {
    imp::delete(SSH, target);
}

/// 删除全部已保存的 SSH 登录密码，返回删除的条数。应在后台线程调用（见 [`find_ssh`]）。
pub(crate) fn forget_all_ssh() -> usize {
    let names = imp::names(SSH);
    for name in &names {
        imp::delete(SSH, name);
    }
    names.len()
}

/// 返回条目 `names` 涉及的地址数：同一地址的两个条目只计一次。
fn hosts(names: &[String]) -> usize {
    let mut hosts: Vec<&str> = names
        .iter()
        .map(|name| {
            name.rsplit_once('@')
                .map_or(name.as_str(), |(_, host)| host)
        })
        .map(|name| name.rsplit_once("://").map_or(name, |(_, host)| host))
        .collect();
    hosts.sort_unstable();
    hosts.dedup();
    hosts.len()
}

#[cfg(test)]
mod tests;
