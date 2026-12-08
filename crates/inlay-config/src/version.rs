//! 更新版本的比较：按 `SemVer` 的预发布优先级规则排序，并兼容原有的纯数字分段版本。

use std::cmp::Ordering;

/// 比较两个版本号字符串，返回 `a` 相对 `b` 的先后。
///
/// 按 `SemVer` 的规则：先比较核心版本，正式版大于同一核心版本的预发布，忽略构建元数据；
/// 任意段数的数字版本均按数值比较，缺少的尾部核心字段按 `0` 处理（`1.0 == 1.0.0 == 1.0.0.0`）。
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn split_parts(value: &str) -> (&str, Option<&str>) {
        let value = value.split('+').next().unwrap_or(value);
        value
            .split_once('-')
            .map_or((value, None), |(c, p)| (c, Some(p)))
    }
    fn numeric_key(segment: &str) -> &str {
        let s = segment.trim();
        if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) {
            s.trim_start_matches('0')
        } else {
            ""
        }
    }
    fn cmp_digits(a: &str, b: &str) -> Ordering {
        a.len().cmp(&b.len()).then_with(|| a.cmp(b))
    }

    let (ac, ap) = split_parts(a);
    let (bc, bp) = split_parts(b);
    let mut ai = ac.split('.');
    let mut bi = bc.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => break,
            (sa, sb) => {
                let ka = sa.map_or("", numeric_key);
                let kb = sb.map_or("", numeric_key);
                let order = cmp_digits(ka, kb);
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }

    match (ap, bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => {
            let mut aa = a.split('.');
            let mut bb = b.split('.');
            loop {
                let (a, b) = match (aa.next(), bb.next()) {
                    (None, None) => return Ordering::Equal,
                    (None, _) => return Ordering::Less,
                    (_, None) => return Ordering::Greater,
                    (Some(a), Some(b)) => (a, b),
                };
                let numeric = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
                let order = match (numeric(a), numeric(b)) {
                    (true, true) => {
                        cmp_digits(a.trim_start_matches('0'), b.trim_start_matches('0'))
                    }
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    _ => a.cmp(b),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
