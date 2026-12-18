//! Git 托管平台账号元数据与按仓库覆盖的账号绑定。
//!
//! 只保存平台、主机、用户名、显示名、登录来源和默认标记，绝不把密码或访问令牌写入状态文件；
//! 令牌仅保存在操作系统的凭据存储中。

use std::path::Path;

use super::State;
use crate::json::Json;

/// 已连接的 Git 托管平台账号元数据（不含令牌）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitAccount {
    /// 托管平台标识（`github`、`gitlab`、`bitbucket`、`gitea`）。
    pub forge: String,
    /// 主机域名（小写，如 `github.com` 或自建实例域名）。
    pub host: String,
    /// 平台登录名（如 `octocat`）。
    pub username: String,
    /// 显示名（如全名）；未提供时为 `None`。
    pub display_name: Option<String>,
    /// 登录方式：`oauth`、`pat` 或 `gh`。
    pub source: String,
    /// 是否为该主机的默认账号。
    pub default: bool,
}

impl GitAccount {
    /// 规范化主机名为小写并去掉首尾空白。
    #[must_use]
    pub fn normalized_host(host: &str) -> String {
        host.trim().to_ascii_lowercase()
    }
}

impl State {
    /// 添加或更新一个 Git 托管平台账号；同一主机没有默认账号时自动设为默认。
    pub fn upsert_git_account(&mut self, mut account: GitAccount) {
        account.host = GitAccount::normalized_host(&account.host);
        account.forge = account.forge.trim().to_ascii_lowercase();
        if account.host.is_empty() || account.username.is_empty() {
            return;
        }
        let has_default = self
            .git_accounts
            .iter()
            .any(|a| a.host == account.host && a.default && a.username != account.username);
        if account.default {
            for existing in &mut self.git_accounts {
                if existing.host == account.host {
                    existing.default = false;
                }
            }
        } else if !has_default {
            account.default = true;
        }
        if let Some(existing) = self
            .git_accounts
            .iter_mut()
            .find(|a| a.host == account.host && a.username == account.username)
        {
            *existing = account;
        } else {
            self.git_accounts.push(account);
        }
    }

    /// 移除指定主机与用户名的账号；若移除的是默认账号，自动将该主机剩下的第一个账号设为默认；
    /// 同时清理指向该账号的仓库覆盖绑定。
    pub fn remove_git_account(&mut self, host: &str, username: &str) -> bool {
        let host = GitAccount::normalized_host(host);
        let before = self.git_accounts.len();
        let mut removed_default = false;
        self.git_accounts.retain(|a| {
            let matches = a.host == host && a.username == username;
            if matches && a.default {
                removed_default = true;
            }
            !matches
        });
        if removed_default
            && let Some(first) = self.git_accounts.iter_mut().find(|a| a.host == host)
        {
            first.default = true;
        }
        self.git_repo_accounts
            .retain(|(_, h, u)| !(h == &host && u == username));
        self.git_accounts.len() != before
    }

    /// 将指定主机与用户名的账号设为该主机的默认账号。
    pub fn set_default_git_account(&mut self, host: &str, username: &str) -> bool {
        let host = GitAccount::normalized_host(host);
        if !self
            .git_accounts
            .iter()
            .any(|a| a.host == host && a.username == username)
        {
            return false;
        }
        for account in &mut self.git_accounts {
            if account.host == host {
                account.default = account.username == username;
            }
        }
        true
    }

    /// 返回指定仓库（可选）与主机应使用的账号：优先取该仓库显式绑定的账号，其次取该主机的默认账号，
    /// 再其次取该主机的第一个账号。
    pub fn git_account_for(&self, repo: Option<&Path>, host: &str) -> Option<&GitAccount> {
        let host = GitAccount::normalized_host(host);
        if let Some(repo) = repo
            && let Some((_, _, user)) = self
                .git_repo_accounts
                .iter()
                .find(|(path, h, _)| path == repo && h == &host)
            && let Some(found) = self
                .git_accounts
                .iter()
                .find(|a| a.host == host && a.username == *user)
        {
            return Some(found);
        }
        self.git_accounts
            .iter()
            .find(|a| a.host == host && a.default)
            .or_else(|| self.git_accounts.iter().find(|a| a.host == host))
    }

    /// 返回仓库 `repo` 在主机 `host` 上绑定的用户名（没有覆盖绑定时为 `None`）。
    pub fn repo_git_account(&self, repo: &Path, host: &str) -> Option<&str> {
        let host = GitAccount::normalized_host(host);
        self.git_repo_accounts
            .iter()
            .find(|(path, h, _)| path == repo && h == &host)
            .map(|(_, _, user)| user.as_str())
    }

    /// 为仓库 `repo` 在主机 `host` 上绑定指定用户名；`username` 为 `None` 时清除绑定（恢复使用主机默认）。
    pub fn set_repo_git_account(&mut self, repo: &Path, host: &str, username: Option<&str>) {
        let host = GitAccount::normalized_host(host);
        self.git_repo_accounts
            .retain(|(path, h, _)| !(path == repo && h == &host));
        if let Some(user) = username
            && !user.is_empty()
        {
            self.git_repo_accounts
                .push((repo.to_path_buf(), host, user.to_owned()));
        }
    }

    /// 从 `state.json` 顶层对象读入账号和仓库绑定。
    pub(super) fn read_git_accounts(&mut self, root: &std::collections::BTreeMap<String, Json>) {
        if let Some(items) = root.get("gitAccounts").and_then(Json::as_array) {
            for item in items {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let (Some(forge), Some(host), Some(username)) = (
                    obj.get("forge").and_then(Json::as_str),
                    obj.get("host").and_then(Json::as_str),
                    obj.get("username").and_then(Json::as_str),
                ) else {
                    continue;
                };
                if forge.is_empty() || host.is_empty() || username.is_empty() {
                    continue;
                }
                let display_name = obj
                    .get("displayName")
                    .and_then(Json::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let source = obj
                    .get("source")
                    .and_then(Json::as_str)
                    .filter(|s| matches!(*s, "oauth" | "pat" | "gh"))
                    .unwrap_or("pat")
                    .to_owned();
                let default = obj.get("default").and_then(Json::as_bool) == Some(true);
                self.upsert_git_account(GitAccount {
                    forge: forge.to_owned(),
                    host: host.to_owned(),
                    username: username.to_owned(),
                    display_name,
                    source,
                    default,
                });
            }
        }
        if let Some(items) = root.get("gitRepoAccounts").and_then(Json::as_array) {
            for item in items {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let (Some(repo), Some(host), Some(username)) = (
                    obj.get("repo").and_then(Json::as_str),
                    obj.get("host").and_then(Json::as_str),
                    obj.get("username").and_then(Json::as_str),
                ) else {
                    continue;
                };
                if !repo.is_empty() && !host.is_empty() && !username.is_empty() {
                    self.set_repo_git_account(Path::new(repo), host, Some(username));
                }
            }
        }
    }

    /// 把账号和仓库绑定写入 `state.json` 字段列表。
    pub(super) fn write_git_accounts(&self, fields: &mut Vec<(&'static str, Json)>) {
        if !self.git_accounts.is_empty() {
            let list = self.git_accounts.iter().map(|account| {
                let mut pairs = vec![
                    ("forge", Json::String(account.forge.clone())),
                    ("host", Json::String(account.host.clone())),
                    ("username", Json::String(account.username.clone())),
                    ("source", Json::String(account.source.clone())),
                ];
                if let Some(name) = &account.display_name {
                    pairs.push(("displayName", Json::String(name.clone())));
                }
                if account.default {
                    pairs.push(("default", Json::Bool(true)));
                }
                Json::object(pairs)
            });
            fields.push(("gitAccounts", Json::Array(list.collect())));
        }
        if !self.git_repo_accounts.is_empty() {
            let list = self.git_repo_accounts.iter().map(|(repo, host, user)| {
                Json::object(vec![
                    ("repo", Json::String(repo.to_string_lossy().into_owned())),
                    ("host", Json::String(host.clone())),
                    ("username", Json::String(user.clone())),
                ])
            });
            fields.push(("gitRepoAccounts", Json::Array(list.collect())));
        }
    }
}
