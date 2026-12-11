//! 更新日志：从发布站点读取，按版本取舍后整理成阅读标签显示的 Markdown。
//!
//! 更新日志每种语言一份，各版以「`## 版本号 · 日期`」一行开头，从新到旧排列。只在用户打开更新
//! 说明时请求。内容来自网络：长度有上限，格式不符时不显示，显示前使其中的图片和 HTML 失效
//! （见 [`inert`]）。

use inlay_config::compare_versions;
use inlay_i18n::Locale;

#[cfg(test)]
mod tests;

/// 默认更新日志所在的地址，其后接语言对应的文件名。
const NOTES: &str = "https://dl.amazingboom.app/inlay/notes/";

/// 请求更新日志的等待上限（秒），与请求 appcast 的上限相同：两者是同一站点上大小相近的文件。
const TIMEOUT: u64 = 15;

/// 更新日志的长度上限（字节），1 MiB。
///
/// 站点只保留最近若干版，正常的日志为数十 KB；超过上限的应答不是更新日志，不显示。
const MAX_LENGTH: usize = 1 << 20;

/// 要显示的版本范围。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Scope {
    /// 日志中的全部版本。
    #[default]
    All,
    /// 更新之后：比上次运行的版本新、且不比当前版本新的各版；上次运行的版本没有记录时只有
    /// 当前版本。
    Since(Option<String>),
}

/// 返回语言 `locale` 的更新日志默认/主地址。
#[cfg(test)]
pub(crate) fn url(locale: Locale) -> String {
    urls(locale)
        .into_iter()
        .next()
        .unwrap_or_else(|| format!("{NOTES}{}", locale_file(locale)))
}

/// 返回语言 `locale` 的更新日志候选地址（按配置顺序去重）。
pub(crate) fn urls(locale: Locale) -> Vec<String> {
    notes_urls(
        locale,
        option_env!("INLAY_RELEASE_NOTES_URLS"),
        option_env!("INLAY_UPDATE_CHANNELS").unwrap_or_default(),
    )
}

fn locale_file(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "zh-cn.md",
        Locale::EnUs => "en.md",
    }
}

/// 按显式 `INLAY_RELEASE_NOTES_URLS`、更新通道 `INLAY_UPDATE_CHANNELS`、默认地址顺序解析
/// 更新日志候选地址。
fn notes_urls(locale: Locale, explicit: Option<&str>, channels: &str) -> Vec<String> {
    let file = locale_file(locale);
    let mut out = Vec::new();
    let push = |out: &mut Vec<String>, url: String| {
        if !out.contains(&url) {
            out.push(url);
        }
    };
    if let Some(explicit) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        for base in explicit.split_whitespace() {
            let base = base.trim_end_matches('/');
            if !base.is_empty() {
                push(&mut out, format!("{base}/{file}"));
            }
        }
    }
    if out.is_empty() {
        for pair in channels.split_whitespace() {
            let Some((_, base)) = pair.split_once('=') else {
                continue;
            };
            let base = base.trim_end_matches('/');
            let root = base
                .strip_suffix("/stable")
                .or_else(|| base.strip_suffix("/beta"))
                .unwrap_or(base)
                .trim_end_matches('/');
            if !root.is_empty() {
                push(&mut out, format!("{root}/notes/{file}"));
            }
        }
    }
    if out.is_empty() {
        push(&mut out, format!("{NOTES}{file}"));
    }
    out
}

/// 返回语言 `locale` 的下载页地址：不由应用自己更新的安装从这里取得新版本。
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn downloads(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "https://amazingboom.app/inlay/?lang=zh-cn#downloads",
        Locale::EnUs => "https://amazingboom.app/inlay/?lang=en#downloads",
    }
}

/// 返回语言 `locale` 的、在浏览器中查看完整更新日志的页面地址。
pub(crate) fn page(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "https://amazingboom.app/inlay/?lang=zh-cn#changelog",
        Locale::EnUs => "https://amazingboom.app/inlay/?lang=en#changelog",
    }
}

/// 取回语言 `locale` 的更新日志，按候选地址顺序回退，返回其中 `scope` 范围内各版的
/// Markdown；`missing` 见 [`select`]。
///
/// 等待网络应答，在后台线程调用。所有地址都失败、应答超过 [`MAX_LENGTH`] 或内容不是更新日志时
/// 返回 `None`。
pub(crate) fn load(locale: Locale, scope: &Scope, missing: &str) -> Option<String> {
    load_from(&urls(locale), scope, inlay_version::VERSION, missing)
}

fn load_from(urls: &[String], scope: &Scope, current: &str, missing: &str) -> Option<String> {
    for url in urls {
        let Ok(bytes) = crate::web::fetch(url, TIMEOUT, Some(MAX_LENGTH as u64)) else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if let Some(selected) = select(text, scope, current, missing) {
            return Some(selected);
        }
    }
    None
}

/// 返回更新日志 `text` 中 `scope` 范围内各版的 Markdown，`current` 是当前版本。
///
/// 范围内没有任何一版时（日志尚未包含当前版本）返回全部版本，并在最前面加一段 `missing`
/// 说明这一点。`text` 超过 [`MAX_LENGTH`]、第一个非空行不是版本标题，或没有任何一版时返回
/// `None`。
pub(crate) fn select(text: &str, scope: &Scope, current: &str, missing: &str) -> Option<String> {
    if text.len() > MAX_LENGTH {
        return None;
    }
    let releases = releases(text)?;
    let wanted = |version: &str| match scope {
        Scope::All => true,
        Scope::Since(Some(previous)) => {
            compare_versions(version, previous).is_gt()
                && compare_versions(version, current).is_le()
        }
        Scope::Since(None) => compare_versions(version, current).is_eq(),
    };
    let chosen: Vec<&str> = releases
        .iter()
        .filter(|(version, _)| wanted(version))
        .map(|(_, body)| *body)
        .collect();
    if chosen.is_empty() {
        let all: String = releases.iter().map(|(_, body)| *body).collect();
        return Some(format!("{missing}\n\n{}", inert(&all)));
    }
    Some(inert(&chosen.concat()))
}

/// 把更新日志 `text` 分成各版，返回每一版的（版本号，包括标题行在内的文字），顺序不变。
///
/// 第一个非空行不是版本标题，或没有任何一版时返回 `None`。
fn releases(text: &str) -> Option<Vec<(&str, &str)>> {
    let mut found: Vec<(&str, usize)> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        match version_of(line) {
            Some(version) => found.push((version, at)),
            None if found.is_empty() && !line.trim().is_empty() => return None,
            None => {}
        }
        at += line.len();
    }
    let ends = found
        .iter()
        .skip(1)
        .map(|&(_, start)| start)
        .chain([text.len()]);
    let releases: Vec<_> = found
        .iter()
        .zip(ends)
        .map(|(&(version, start), end)| (version, &text[start..end]))
        .collect();
    (!releases.is_empty()).then_some(releases)
}

/// 返回版本标题行 `line`（`## 版本号 · 日期`）中的版本号；不是版本标题时返回 `None`。
///
/// 版本号只含 ASCII 字母、数字、`.`、`-` 和 `+`，且以数字开头。
fn version_of(line: &str) -> Option<&str> {
    let version = line.strip_prefix("## ")?.split_whitespace().next()?;
    let valid = version.starts_with(|c: char| c.is_ascii_digit())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'));
    valid.then_some(version)
}

/// 使 Markdown 文本 `text` 中的图片和 HTML 失效，其余内容不变。
///
/// 更新日志只使用标题、列表、行内代码、链接和加粗。内容来自网络，图片会使预览向任意地址发出
/// 请求，因此把代码之外的 `<` 写成字符引用，把 `![` 中的 `!` 转义；围栏代码块和行内代码中的
/// 内容原样保留。
fn inert(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            fenced = !fenced;
            out.push_str(line);
        } else if fenced {
            out.push_str(line);
        } else {
            inert_line(line, &mut out);
        }
    }
    out
}

/// 把一行 `line` 追加到 `out`，使其中行内代码之外的图片和 HTML 失效（见 [`inert`]）。
fn inert_line(line: &str, out: &mut String) {
    let mut rest = line;
    while let Some(at) = rest.find(['`', '<', '!']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with('<') {
            out.push_str("&lt;");
            rest = &rest[1..];
        } else if rest.starts_with("![") {
            out.push_str("\\!");
            rest = &rest[1..];
        } else if rest.starts_with('!') {
            out.push('!');
            rest = &rest[1..];
        } else {
            // 行内代码以一串反引号开始，到下一串同样长度的反引号结束；没有结束时这串反引号是
            // 普通文字。
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            let span = closing(&rest[ticks..], ticks).map_or(ticks, |end| ticks + end);
            out.push_str(&rest[..span]);
            rest = &rest[span..];
        }
    }
    out.push_str(rest);
}

/// 返回 `text` 中第一串恰好 `ticks` 个反引号结束的位置（字节偏移）；没有时返回 `None`。
fn closing(text: &str, ticks: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(found) = text[at..].find('`') {
        let start = at + found;
        let run = text[start..].len() - text[start..].trim_start_matches('`').len();
        if run == ticks {
            return Some(start + run);
        }
        at = start + run;
    }
    None
}
