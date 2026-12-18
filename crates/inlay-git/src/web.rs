//! 远程仓库的网页：由远程地址得出仓库的网址，再拼出提交、分支的网页链接。

/// 托管远程仓库的平台，决定网页链接的写法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forge {
    /// `github.com` 与自建的 GitHub Enterprise。
    GitHub,
    /// `gitlab.com` 与自建的 GitLab。
    GitLab,
    /// `bitbucket.org`。
    Bitbucket,
    /// Gitea、Forgejo（`codeberg.org`）。
    Gitea,
}

impl Forge {
    /// 设置中写的平台名（`github`、`gitlab`、`bitbucket`、`gitea`，不区分大小写）。
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "github" => Some(Self::GitHub),
            "gitlab" => Some(Self::GitLab),
            "bitbucket" => Some(Self::Bitbucket),
            "gitea" | "forgejo" => Some(Self::Gitea),
            _ => None,
        }
    }

    /// 平台的配置标识（小写）。
    pub fn id(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GitLab => "gitlab",
            Self::Bitbucket => "bitbucket",
            Self::Gitea => "gitea",
        }
    }

    /// 平台的显示名称。
    pub fn display_name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Bitbucket => "Bitbucket",
            Self::Gitea => "Gitea",
        }
    }

    /// 按主机名判断所属托管平台；`forges` 给出自建域名映射，无法识别时返回 `None`。
    pub fn of_host(host: &str, forges: impl Fn(&str) -> Option<Forge>) -> Option<Self> {
        let name = strip_port(host.trim()).to_ascii_lowercase();
        if name.is_empty() {
            return None;
        }
        forges(&name).or_else(|| match name.as_str() {
            "github.com" => Some(Self::GitHub),
            "gitlab.com" => Some(Self::GitLab),
            "bitbucket.org" => Some(Self::Bitbucket),
            "codeberg.org" => Some(Self::Gitea),
            _ if name.contains("github") => Some(Self::GitHub),
            _ if name.contains("gitlab") => Some(Self::GitLab),
            _ if name.contains("gitea") || name.contains("forgejo") => Some(Self::Gitea),
            _ if name.contains("bitbucket") => Some(Self::Bitbucket),
            _ => None,
        })
    }

    /// 返回该平台创建个人访问令牌（Personal Access Token）的网页地址。
    pub fn token_settings_url(self, host: &str) -> String {
        let host = host.trim().trim_end_matches('/');
        match self {
            Self::GitHub => {
                format!("https://{host}/settings/tokens/new?scopes=repo&description=Inlay")
            }
            Self::GitLab => format!("https://{host}/-/user_settings/personal_access_tokens"),
            Self::Bitbucket => format!("https://{host}/account/settings/app-passwords/"),
            Self::Gitea => format!("https://{host}/user/settings/applications"),
        }
    }
}

/// 去掉主机部分末尾的 `:port`，保留 IPv6 方括号地址（如 `[::1]:2222` → `[::1]`）。
fn strip_port(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return match rest.find(']') {
            Some(end) => &host[..=end + 1],
            None => host,
        };
    }
    host.split(':').next().unwrap_or(host)
}

/// 解析 SCP 风格远程地址（`[user@]host:path` 或 `[user@][ipv6]:path`），排除 Windows 盘符路径。
fn split_scp(url: &str) -> Option<(&str, &str)> {
    let start = url.find('@').map_or(0, |at| at + 1);
    let tail = &url[start..];
    let colon = if let Some(rest) = tail.strip_prefix('[') {
        let end = rest.find(']')?;
        let after = &rest[end + 1..];
        after.starts_with(':').then_some(start + 1 + end + 1)?
    } else {
        start + tail.find(':')?
    };
    let authority = &url[..colon];
    let path = &url[colon + 1..];
    // 排除 Windows 盘符路径（如 `C:\repo`、`C:/repo`）。
    if !authority.contains('@')
        && authority.len() == 1
        && authority.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return None;
    }
    let host = authority.rsplit('@').next()?;
    if host.is_empty() || host.contains(['/', '\\']) || path.is_empty() {
        return None;
    }
    Some((host, path))
}

/// 从 Git 远程地址提取规范化的小写主机名（不含用户名和 SSH 端口）；本地路径返回 `None`。
pub fn remote_host(url: &str) -> Option<String> {
    let url = url.trim();
    let host = match url.split_once("://") {
        Some((scheme, rest)) => {
            let scheme = scheme.to_ascii_lowercase();
            if !matches!(
                scheme.as_str(),
                "https" | "http" | "ssh" | "git" | "git+ssh"
            ) {
                return None;
            }
            let authority = rest.split('/').next()?;
            let host = authority.rsplit('@').next()?;
            match scheme.as_str() {
                "https" | "http" => host,
                _ => strip_port(host),
            }
        }
        None => split_scp(url)?.0,
    };
    let host = host.trim().to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// 远程仓库的网页：平台和仓库首页的网址（`https://host/owner/repo`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebRepo {
    /// 托管仓库的平台。
    pub forge: Forge,
    /// 仓库首页的网址，末尾不带 `/`。
    pub base: String,
}

impl WebRepo {
    /// 由远程地址 `url` 得出仓库的网页；`forges` 给出自建平台的域名对应哪种平台，其余按域名
    /// 判断，认不出的按 GitHub 的写法。
    ///
    /// 支持 `https://[user@]host[:port]/owner/repo[.git]`、`ssh://[user@]host[:port]/owner/repo`
    /// 和 `user@host:owner/repo`；本地路径、`file://` 地址没有网页，返回 `None`。
    pub fn of(url: &str, forges: impl Fn(&str) -> Option<Forge>) -> Option<Self> {
        let url = url.trim();
        let (web, host, path) = match url.split_once("://") {
            Some((scheme, rest)) => {
                let scheme = scheme.to_ascii_lowercase();
                if !matches!(
                    scheme.as_str(),
                    "https" | "http" | "ssh" | "git" | "git+ssh"
                ) {
                    return None;
                }
                let (authority, path) = rest.split_once('/')?;
                let host = authority.rsplit('@').next()?;
                // 网页不在 SSH 的端口上：只有 http(s) 保留端口。
                let host = match scheme.as_str() {
                    "https" | "http" => host,
                    _ => strip_port(host),
                };
                // 网页的协议：http 的远程沿用 http，其余（https、SSH）都是 https。
                let web = if scheme == "http" { "http" } else { "https" };
                (web, host, path)
            }
            None => {
                let (host, path) = split_scp(url)?;
                ("https", host, path)
            }
        };
        let path = path.trim_end_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path).trim_matches('/');
        if host.is_empty() || !path.contains('/') {
            return None;
        }
        let forge = Forge::of_host(host, forges).unwrap_or(Forge::GitHub);
        Some(Self {
            forge,
            base: format!("{web}://{host}/{path}"),
        })
    }

    /// 提交 `oid` 的网页。
    pub fn commit(&self, oid: &str) -> String {
        let at = match self.forge {
            Forge::GitHub | Forge::Gitea => "commit",
            Forge::GitLab => "-/commit",
            Forge::Bitbucket => "commits",
        };
        format!("{}/{at}/{}", self.base, encode(oid))
    }

    /// 远程分支 `branch`（不带远程名）的网页。
    pub fn branch(&self, branch: &str) -> String {
        let at = match self.forge {
            Forge::GitHub => "tree",
            Forge::GitLab => "-/tree",
            Forge::Bitbucket => "src",
            Forge::Gitea => "src/branch",
        };
        format!("{}/{at}/{}", self.base, encode(branch))
    }
}

/// 把分支名、提交号写进网址的路径：保留 `/`，其余不是字母、数字和 `-._~` 的字节按百分号编码。
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests;
