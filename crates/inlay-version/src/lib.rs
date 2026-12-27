//! 产品版本号。
//!
//! 版本号写在仓库根目录的 `VERSION` 文件里，编译时嵌入；发布脚本读的是同一个文件
//! （`release/common/version.mjs`）。各 crate 的包版本（`CARGO_PKG_VERSION`）不随发布变化：
//! 包版本参与编译产物的散列，一变所有 crate 都要从头重新编译，旧产物留在 `target` 里。

#[cfg(test)]
mod tests;

/// 产品版本号 `YY.MMDD.R`，例如北京时间 2026 年 12 月 27 日的第一版 `26.1227.1`。
pub const VERSION: &str = include_str!("../../../VERSION").trim_ascii();

/// 北京时间的发布日期与当天的发布序号，按数值排序。
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Release {
    year: u8,
    month: u8,
    day: u8,
    revision: u16,
}

impl Release {
    /// 只接受 2000 至 2099 年的有效日期。序号从 1 开始，不补零。
    pub const fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() < 9
            || bytes.len() > 13
            || bytes[2] != b'.'
            || bytes[7] != b'.'
            || bytes[8] == b'0'
        {
            return None;
        }
        let mut i = 0;
        let mut revision = 0_u32;
        while i < bytes.len() {
            if i != 2 && i != 7 && !bytes[i].is_ascii_digit() {
                return None;
            }
            if i >= 8 {
                revision = revision * 10 + (bytes[i] - b'0') as u32;
            }
            i += 1;
        }
        const fn pair(bytes: &[u8], i: usize) -> u8 {
            (bytes[i] - b'0') * 10 + bytes[i + 1] - b'0'
        }
        let year = pair(bytes, 0);
        let month = pair(bytes, 3);
        let day = pair(bytes, 5);
        let last = match month {
            2 if year.is_multiple_of(4) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return None,
        };
        if day == 0 || day > last || revision > u16::MAX as u32 {
            return None;
        }
        Some(Self {
            year,
            month,
            day,
            revision: revision as u16,
        })
    }
}

/// 编译时校验根目录的版本文件。各平台用同一个值比较更新。
pub const CURRENT: Release = match Release::parse(VERSION) {
    Some(version) => version,
    None => panic!("VERSION must be a valid YY.MMDD.R release"),
};
