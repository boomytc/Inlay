//! 匹配器：纯文本、正则和跨行的查找，替换模板的展开，以及按字节判断整词。
//!
//! [`Matcher`] 编译一次查询后供多次查找使用，文件内查找、全局搜索和远端主机上的搜索共用同一套
//! 规则：[`Pattern`] 在 `regex` 与 `fancy-regex` 之间选择实现，回溯过多时返回 [`GaveUp`]。

use std::borrow::Cow;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use inlay_core::Lines;
use memchr::memmem::Finder;
use regex::{Regex, RegexBuilder};

/// 查找选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// 是否区分大小写。
    pub case_sensitive: bool,
    /// 是否全字匹配。
    pub whole_word: bool,
    /// 是否按正则匹配。
    pub regex: bool,
}

/// 已处理字符转义的正则替换模板及其中反斜杠分组引用的位置。
pub struct Replacement {
    /// 处理过 `\n`、`\t`、`\\` 转义的文字；反斜杠分组引用（如 `\1`）按原文保留。
    text: String,
    /// 反斜杠分组引用：（在 `text` 中的字节偏移，组号 0 到 9），按偏移升序。
    groups: Vec<(usize, usize)>,
}

impl Replacement {
    /// 解析替换文字。`\n` 换成 `line_ending`，`\t` 换成制表符，`\\` 换成单个反斜杠。
    /// 未被转义的反斜杠加一位数字记为分组引用。
    pub fn new(template: &str, line_ending: &str) -> Self {
        let mut text = String::with_capacity(template.len());
        let mut groups = Vec::new();
        let mut chars = template.chars();

        while let Some(c) = chars.next() {
            match (c, chars.clone().next()) {
                ('\\', Some('n')) => text.push_str(line_ending),
                ('\\', Some('t')) => text.push('\t'),
                ('\\', Some('\\')) => text.push('\\'),
                ('\\', Some(digit @ '0'..='9')) => {
                    groups.push((text.len(), usize::from(digit as u8 - b'0')));
                    text.push('\\');
                    text.push(digit);
                }
                _ => {
                    text.push(c);
                    continue;
                }
            }
            chars.next();
        }

        Self { text, groups }
    }

    /// 返回已处理字符转义且保留分组引用的文字。
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// 按一次匹配展开模板。
    ///
    /// `group_count` 为模式的分组数（含整个匹配），`group` 取某一组匹配到的文字（该组未参与
    /// 匹配时为 `None`），`expand_dollars` 展开一段文字中的 `$` 引用并追加到输出。
    fn expand<'a>(
        &self,
        group_count: usize,
        group: impl Fn(usize) -> Option<&'a str>,
        expand_dollars: impl Fn(&str, &mut String),
    ) -> String {
        let mut out = String::new();
        let mut start = 0;
        // 分开处理两种分组引用，避免反斜杠引用与相邻的美元符号合并。
        for &(offset, index) in &self.groups {
            expand_dollars(&self.text[start..offset], &mut out);
            start = offset + 2;
            if index >= group_count {
                out.push_str(&self.text[offset..start]);
            } else if let Some(value) = group(index) {
                out.push_str(value);
            }
        }
        expand_dollars(&self.text[start..], &mut out);
        out
    }
}

/// 已编译的查询，文件内查找与全局搜索共用同一套匹配规则。
#[derive(Debug, Clone)]
pub struct Matcher {
    kind: Kind,
    whole_word: bool,
    /// 是否为正则模式。为 `true` 时展开替换文字中的分组引用和转义。
    ///
    /// 不区分大小写的纯文本虽然也编译为正则，但其替换文字按字面处理。
    regex: bool,
    /// 是否保留正则的空匹配。
    include_empty: bool,
    /// 是否跨行查找（见 `is_multiline`）：在整篇文本上匹配，不逐行匹配。
    multiline: bool,
    /// 在多行文本块上预先查找候选位置的预筛器（见 [`Self::block_find`]）。
    ///
    /// `^`、`$` 按行首、行尾匹配，换行识别 `\n`、`\r\n`、`\r`。查询含 `\A`、`\z`（无法放宽），
    /// 或使用 `Kind::Literal`、`Kind::AsciiCaseless`、跨行查找时为 `None`。查询用到环视、反向引用
    /// 时，这里是 `relaxed` 放宽后的版本；调用方给出必含的文字时（见 [`Self::requiring`]），这里只找
    /// 这段文字。
    block: Option<Block>,
    /// 同一次查询的工作线程和增量刷新共用；开始下一次查询时重新创建。
    limits: Arc<Limits>,
}

#[derive(Debug, Default)]
struct Limits {
    gave_up: AtomicBool,
    large_line_only: AtomicBool,
    large_files: Mutex<LargeFiles>,
    remote_unverified: AtomicBool,
}

/// 一个查询最多展示三条大文件路径，遍历继续时只累加数量。
pub(crate) const LARGE_EXAMPLES: usize = 3;

#[derive(Debug, Default)]
struct LargeFiles {
    count: usize,
    examples: Vec<PathBuf>,
}

/// 整块预筛器：优先使用纯字节 SIMD（零 UTF-8 校验与正则状态机开销），复杂正则退回 `regex::Regex`。
#[derive(Debug, Clone)]
enum Block {
    /// 不区分大小写的纯 ASCII 预筛器（即使含 `'s'`/`'k'` 也保证对 `ſ`/`K` 无漏检）。
    AsciiCaseless(AsciiCaseless),
    /// 通用多行正则预筛器。
    Regex(Regex),
}

impl Block {
    fn is_match(&self, text: &str) -> bool {
        match self {
            Block::AsciiCaseless(finder) => finder.find(text.as_bytes(), 0).is_some(),
            Block::Regex(regex) => regex.is_match(text),
        }
    }
}

/// 不区分大小写的纯 ASCII 字面量 SIMD 查找器（基于最稀有字节的 `memchr2` 锚点）。
///
/// Unicode 简单大小写折叠表里仅有 `U+017F (ſ) -> s` 与 `U+212A (K) -> k` 两个非 ASCII 码点会折叠到
/// ASCII 字母：
/// - `has_sk == false` 时：与 `regex` Unicode `(?i)` 逐比特完全等价，可直接作为精确匹配器；
/// - `has_sk == true` 时：锚点取非 `s`/`k` 字节，匹配到锚点且邻近出现非 ASCII 字节时保守放行给精确
///   正则，保证整块预筛零漏检。
#[derive(Debug, Clone)]
struct AsciiCaseless {
    needle: Arc<[u8]>,
    anchor: usize,
    lo: u8,
    hi: u8,
    has_sk: bool,
}

impl AsciiCaseless {
    /// 构造精确匹配器：要求非空、纯 ASCII 且不含 `'s'`/`'S'`/`'k'`/`'K'`。
    fn exact(query: &str) -> Option<Self> {
        let finder = Self::prefilter(query)?;
        (!finder.has_sk).then_some(finder)
    }

    /// 构造整块预筛器：要求非空、纯 ASCII 且至少包含一个非 `'s'`/`'S'`/`'k'`/`'K'` 的锚点字节。
    fn prefilter(query: &str) -> Option<Self> {
        if query.is_empty() || !query.is_ascii() {
            return None;
        }
        let bytes = query.as_bytes();
        let has_sk = bytes
            .iter()
            .any(|b| matches!(b.to_ascii_lowercase(), b's' | b'k'));
        let anchor = bytes
            .iter()
            .enumerate()
            .filter(|&(_, b)| !matches!(b.to_ascii_lowercase(), b's' | b'k'))
            .min_by_key(|&(_, &b)| ascii_rarity(b))
            .map(|(i, _)| i)?;
        let b = bytes[anchor];
        Some(Self {
            needle: Arc::from(bytes),
            anchor,
            lo: b.to_ascii_lowercase(),
            hi: b.to_ascii_uppercase(),
            has_sk,
        })
    }

    /// 在 `bytes[from..]` 中查找第一个匹配（或 `has_sk == true` 时的候选字节偏移）。
    fn find(&self, bytes: &[u8], from: usize) -> Option<usize> {
        let n = self.needle.len();
        if !self.has_sk {
            if from + n > bytes.len() {
                return None;
            }
            let mut search = from + self.anchor;
            let tail = n - 1 - self.anchor;
            let limit = bytes.len() - tail;
            while search < limit {
                let rel = if self.lo == self.hi {
                    memchr::memchr(self.lo, &bytes[search..limit])?
                } else {
                    memchr::memchr2(self.lo, self.hi, &bytes[search..limit])?
                };
                let hit = search + rel;
                let start = hit - self.anchor;
                if bytes[start..start + n].eq_ignore_ascii_case(&self.needle) {
                    return Some(start);
                }
                search = hit + 1;
            }
            return None;
        }
        // 含 `s`/`k` 的预筛模式：`ſ`(2 字节)/`K`(3 字节) 可能比 ASCII 多占字节，因此只在整段范围内搜锚点。
        let mut search = from;
        let tail = n - 1 - self.anchor;
        while search < bytes.len() {
            let rel = if self.lo == self.hi {
                memchr::memchr(self.lo, &bytes[search..])?
            } else {
                memchr::memchr2(self.lo, self.hi, &bytes[search..])?
            };
            let hit = search + rel;
            if hit >= self.anchor && hit + 1 + tail <= bytes.len() {
                let start = hit - self.anchor;
                if start >= from && bytes[start..start + n].eq_ignore_ascii_case(&self.needle) {
                    return Some(start);
                }
            }
            // 若锚点邻域（每字节最多膨胀为 3 字节 UTF-8）内出现非 ASCII 字节，保守视为候选行。
            let win_lo = hit.saturating_sub(self.anchor * 3).max(from);
            let win_hi = (hit + 1 + tail * 3).min(bytes.len());
            if bytes[win_lo..win_hi].iter().any(|&b| b >= 0x80) {
                return Some(hit);
            }
            search = hit + 1;
        }
        None
    }
}

/// 估算 ASCII 字节在源码与英文文本中的常见度（值越小越稀有，越适合作为 SIMD 锚点）。
fn ascii_rarity(b: u8) -> u8 {
    match b.to_ascii_lowercase() {
        b'z' | b'q' => 1,
        b'x' | b'j' => 2,
        b'v' | b'w' | b'y' => 3,
        b'b' | b'g' | b'f' | b'p' => 4,
        b'm' | b'u' | b'c' | b'd' => 5,
        b'l' | b'h' | b'r' | b'n' => 6,
        b'i' | b'o' | b'a' | b't' => 7,
        b'e' => 8,
        b' ' => 12,
        b'0'..=b'9' => 3,
        _ => 2,
    }
}

/// 查询的匹配方式。
#[derive(Debug, Clone)]
enum Kind {
    /// 区分大小写的纯文本，按字节直接查找。
    ///
    /// 放在堆上：`x86_64` 上的查找器包含几种 SIMD 实现，有近 300 字节，比正则大得多。
    Literal(Box<Finder<'static>>),
    /// 不区分大小写且不含 `s`/`k` 的纯 ASCII 文本，按字节 SIMD 精确查找。
    AsciiCaseless(AsciiCaseless),
    /// 正则，以及其余不区分大小写的纯文本（转义后编译为正则）。
    ///
    /// 大小写按 Unicode 简单大小写折叠处理：Σ、σ、ς 视为同一字母，开尔文符号（U+212A）视为 `k`。
    /// 纯文本与正则的折叠规则相同。
    Regex(Pattern),
}

/// 正则匹配因回溯过多而放弃，见 [`Pattern::find_at`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GaveUp;

/// 一处匹配中各分组的字节范围：第 0 项是整个匹配，没有参与匹配的分组为 `None`。
pub type Groups = Vec<Option<(usize, usize)>>;

/// 用户查询对应的正则，按语法选择实现。
///
/// `regex` 不支持的写法使用 `fancy-regex` 编译（支持回溯），包括环视（`(?=…)`、`(?<=…)`、`(?!…)`、
/// `(?<!…)`）、反向引用（`\1`）和原子组；其余写法使用 `regex`，其匹配时间与输入长度成线性关系。
#[derive(Debug, Clone)]
pub enum Pattern {
    /// 由 `regex` 编译的正则。
    Plain(Regex),
    /// 由 `fancy-regex` 编译的正则。
    Fancy(fancy_regex::Regex),
}

impl Pattern {
    /// 编译 `pattern`，优先使用 `regex`，其不支持时回退到 `fancy-regex`。
    ///
    /// # Errors
    ///
    /// 两种实现都无法编译时返回错误说明。
    pub fn new(pattern: &str, case_insensitive: bool, multi_line: bool) -> Result<Pattern, String> {
        let error = match RegexBuilder::new(pattern)
            .case_insensitive(case_insensitive)
            .multi_line(multi_line)
            .build()
        {
            Ok(regex) => return Ok(Pattern::Plain(regex)),
            Err(error) => error.to_string(),
        };
        match fancy_regex::RegexBuilder::new(pattern)
            .case_insensitive(case_insensitive)
            .multi_line(multi_line)
            .build()
        {
            Ok(regex) => Ok(Pattern::Fancy(regex)),
            // 两种实现都编译失败。`regex` 仅因写法不受支持而失败时，报告 `fancy-regex` 的错误
            // （`fancy-regex` 支持环视和反向引用）；否则属于语法错误，报告 `regex` 的错误，
            // 其位置更准确。
            Err(fancy) if error.contains("not supported") => Err(fancy.to_string()),
            Err(_) => Err(error),
        }
    }

    /// 返回从字节偏移 `from` 起的第一个匹配（字节范围）；`from` 之前的文字仍参与环视判断。
    ///
    /// # Errors
    ///
    /// 回溯超过 `fancy-regex` 的上限（默认 100 万次）或回溯栈溢出时返回 [`GaveUp`]：放弃这一处，
    /// 不继续回溯，避免模式导致长时间阻塞。调用方据此告知用户结果不完整。
    pub fn find_at(&self, text: &str, from: usize) -> Result<Option<(usize, usize)>, GaveUp> {
        match self {
            Pattern::Plain(regex) => Ok(regex.find_at(text, from).map(|m| (m.start(), m.end()))),
            Pattern::Fancy(regex) => match regex.find_from_pos(text, from) {
                Ok(found) => Ok(found.map(|m| (m.start(), m.end()))),
                Err(_) => Err(GaveUp),
            },
        }
    }

    /// 返回从字节偏移 `from` 起的第一个匹配及其各分组的字节范围；第 0 项是整个匹配，没有
    /// 参与匹配的分组为 `None`。
    ///
    /// # Errors
    ///
    /// 回溯超过上限时返回 [`GaveUp`]，同 [`Pattern::find_at`]。
    pub fn captures_at(&self, text: &str, from: usize) -> Result<Option<Groups>, GaveUp> {
        match self {
            Pattern::Plain(regex) => Ok(regex.captures_at(text, from).map(|captures| {
                (captures.iter())
                    .map(|group| group.map(|m| (m.start(), m.end())))
                    .collect()
            })),
            Pattern::Fancy(regex) => match regex.captures_from_pos(text, from) {
                Ok(found) => Ok(found.map(|captures| {
                    (captures.iter())
                        .map(|group| group.map(|m| (m.start(), m.end())))
                        .collect()
                })),
                Err(_) => Err(GaveUp),
            },
        }
    }

    /// 返回恰好位于 `range`（字节范围）的匹配按 `template` 展开分组引用后的文字。
    ///
    /// 该位置已不是匹配时返回 `None`。
    pub fn expand_at(
        &self,
        text: &str,
        range: (usize, usize),
        template: &Replacement,
    ) -> Option<String> {
        match self {
            Pattern::Plain(regex) => {
                let captures = regex.captures_at(text, range.0)?;
                let whole = captures.get(0)?;
                ((whole.start(), whole.end()) == range).then(|| {
                    template.expand(
                        regex.captures_len(),
                        |index| captures.get(index).map(|m| m.as_str()),
                        |part, out| captures.expand(part, out),
                    )
                })
            }
            Pattern::Fancy(regex) => {
                let captures = regex.captures_from_pos(text, range.0).ok()??;
                let whole = captures.get(0)?;
                ((whole.start(), whole.end()) == range).then(|| {
                    template.expand(
                        regex.captures_len(),
                        |index| captures.get(index).map(|m| m.as_str()),
                        |part, out| captures.expand(part, out),
                    )
                })
            }
        }
    }

    /// 返回 `text` 中第一处匹配按 `template` 展开后的文字，用于结果列表显示「替换后」。
    /// 没有匹配时返回 `None`。
    pub fn expand_first(&self, text: &str, template: &Replacement) -> Option<String> {
        let range = self.find_at(text, 0).ok()??;
        self.expand_at(text, range, template)
    }
}

/// 跨行查找中的一处匹配。
#[derive(Debug, Clone, Copy)]
pub struct JoinedMatch {
    /// 匹配起点所在的行号（从 0 起）。
    pub line: usize,
    /// 匹配终点所在的行号（从 0 起，含）；终点恰好在换行之后时不计入下一行。
    pub last: usize,
    /// 第 `line` 行在连接文本中的起始字节偏移。
    pub line_byte: usize,
    /// 匹配在连接文本中的字节范围。
    pub bytes: (usize, usize),
    /// 匹配在文档中的位置范围（字符偏移；换行按文档中的实际写法计算）。
    pub range: (usize, usize),
}

/// 匹配器的字节断点，保留判定相邻空匹配所需的位置。
#[derive(Debug, Default, Clone, Copy)]
pub struct MatchCursor {
    /// 下次查找的起点（字节偏移）。
    from: usize,
    /// 上一处匹配的终点（字节偏移）：紧挨该终点的空匹配不算；尚无匹配时为 `None`。
    previous_end: Option<usize>,
}

impl Matcher {
    /// 编译查询。
    ///
    /// # Errors
    ///
    /// 正则语法错误或写法不被支持时返回错误说明。
    pub fn new(query: &str, options: Options) -> Result<Self, String> {
        Self::requiring(query, options, "")
    }

    /// 编译查询，`required` 是每处匹配都含有的一段文字，大小写规则与查询相同；为空时没有这项信息。
    ///
    /// 由多种写法合并成的长正则没有可供预筛选的公共前缀，在整块文本上只能逐字节运行状态机。有
    /// 必含的文字时，只有含这段文字的行才逐行匹配，其余内容按纯文字跳过。
    ///
    /// # Errors
    ///
    /// 正则语法错误或写法不被支持时返回错误说明。
    pub fn requiring(query: &str, options: Options, required: &str) -> Result<Self, String> {
        let multiline = is_multiline(query, options.regex);
        let mut block = None;
        let kind = if options.case_sensitive && !options.regex && !multiline {
            Kind::Literal(Box::new(Finder::new(query.as_bytes()).into_owned()))
        } else if !options.case_sensitive
            && !options.regex
            && !multiline
            && let Some(caseless) = AsciiCaseless::exact(query)
        {
            Kind::AsciiCaseless(caseless)
        } else {
            let escaped;
            let pattern = if options.regex {
                query
            } else {
                escaped = regex::escape(query);
                &escaped
            };
            // 跨行查找时 `^`、`$` 仍按行首、行尾匹配（`multi_line` 标志）。
            let regex = Pattern::new(pattern, !options.case_sensitive, multiline)?;
            let plain = match regex {
                _ if !required.is_empty() => Some(Cow::Owned(regex::escape(required))),
                Pattern::Plain(_) if block_safe_pattern(pattern) => Some(Cow::Borrowed(pattern)),
                Pattern::Plain(_) => None,
                Pattern::Fancy(_) => relaxed(pattern).map(Cow::Owned),
            };
            if !multiline {
                if !options.case_sensitive
                    && !options.regex
                    && let Some(caseless) = AsciiCaseless::prefilter(query)
                {
                    block = Some(Block::AsciiCaseless(caseless));
                } else if !options.case_sensitive
                    && !required.is_empty()
                    && let Some(caseless) = AsciiCaseless::prefilter(required)
                {
                    block = Some(Block::AsciiCaseless(caseless));
                } else if let Some(plain) = plain {
                    block = RegexBuilder::new(&plain)
                        .case_insensitive(!options.case_sensitive)
                        .multi_line(true)
                        .crlf(true)
                        .build()
                        .ok()
                        .map(Block::Regex);
                }
            }
            Kind::Regex(regex)
        };

        Ok(Self {
            kind,
            whole_word: options.whole_word,
            regex: options.regex,
            include_empty: false,
            multiline,
            block,
            limits: Arc::default(),
        })
    }

    /// 在正则模式下保留空匹配。默认忽略空匹配。
    pub fn with_empty_matches(mut self) -> Self {
        self.include_empty = self.regex;
        self
    }

    /// 是否可以用 [`Self::block_find`] 在整块文本上预先查找候选位置。
    pub fn has_block(&self) -> bool {
        matches!(self.kind, Kind::Literal(_) | Kind::AsciiCaseless(_)) || self.block.is_some()
    }

    /// 是否支持直接在原始字节切片上用 [`Self::block_find_bytes`] 进行 SIMD 预筛（无需整块 UTF-8 校验）。
    pub fn has_byte_block(&self) -> bool {
        matches!(self.kind, Kind::Literal(_) | Kind::AsciiCaseless(_))
            || matches!(self.block, Some(Block::AsciiCaseless(_)))
    }

    /// 在由多行连接成的 `text` 中，返回从字节偏移 `from` 起第一个候选匹配的字节偏移。
    ///
    /// 单行内的匹配在整块文本的同一行上也有候选（`^`、`$` 按行匹配，`.` 不跨换行；用到环视、
    /// 反向引用时使用放宽后的正则，有必含的文字时找这段文字），因此第一个候选之前的行一定没有
    /// 匹配；候选所在的行则不一定有匹配。没有候选，或 [`Self::has_block`] 为 `false` 时返回
    /// `None`。
    pub fn block_find(&self, text: &str, from: usize) -> Option<usize> {
        match (&self.kind, &self.block) {
            (Kind::Literal(finder), _) => finder.find(&text.as_bytes()[from..]).map(|at| from + at),
            (Kind::AsciiCaseless(finder), _) => finder.find(text.as_bytes(), from),
            (Kind::Regex(_), Some(Block::AsciiCaseless(finder))) => {
                finder.find(text.as_bytes(), from)
            }
            (Kind::Regex(_), Some(Block::Regex(block))) => {
                block.find_at(text, from).map(|m| m.start())
            }
            (Kind::Regex(_), None) => None,
        }
    }

    /// 在合法 UTF-8 字节块 `bytes` 中，返回从字节偏移 `from` 起第一个候选匹配的字节偏移。
    ///
    /// 仅在 [`Self::has_byte_block`] 为 `true` 时有效；需要正则预筛时返回 `None`。
    pub fn block_find_bytes(&self, bytes: &[u8], from: usize) -> Option<usize> {
        match (&self.kind, &self.block) {
            (Kind::Literal(finder), _) => finder.find(&bytes[from..]).map(|at| from + at),
            (Kind::AsciiCaseless(finder), _) => finder.find(bytes, from),
            (Kind::Regex(_), Some(Block::AsciiCaseless(finder))) => finder.find(bytes, from),
            _ => None,
        }
    }

    /// 是否有匹配因回溯过多而放弃（自上次 [`Self::take_gave_up`] 以来），不清除标记。
    pub fn gave_up(&self) -> bool {
        self.limits.gave_up.load(Ordering::Relaxed)
    }

    /// 记下有匹配在别处（远端主机上的搜索）因回溯过多而放弃。
    pub fn mark_gave_up(&self) {
        self.limits.gave_up.store(true, Ordering::Relaxed);
    }

    /// 返回上次调用以来是否有匹配因回溯过多而放弃，并清除该标记。
    pub fn take_gave_up(&self) -> bool {
        self.limits.gave_up.swap(false, Ordering::Relaxed)
    }

    /// 跨行查询是否遇到了只能逐行查找的大文件。零命中也不代表查全。
    pub fn large_line_only(&self) -> bool {
        self.limits.large_line_only.load(Ordering::Relaxed)
    }

    /// 逐行搜索的大文件总数及有限的路径示例。仅在需要展示详情或发送远端范围时复制。
    pub fn large_files(&self) -> (usize, Vec<PathBuf>) {
        let files = self
            .limits
            .large_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        (files.count, files.examples.clone())
    }

    pub(crate) fn mark_large_line_only(&self, path: &Path) {
        self.add_large_files(1, [path]);
    }

    pub(crate) fn add_large_files<'a>(
        &self,
        count: usize,
        paths: impl IntoIterator<Item = &'a Path>,
    ) {
        let mut files = self
            .limits
            .large_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut added = count;
        for path in paths {
            if files.examples.iter().any(|p| p == path) {
                added = added.saturating_sub(1);
            } else if files.examples.len() < LARGE_EXAMPLES {
                files.examples.push(path.to_owned());
            }
        }
        files.count = files.count.saturating_add(added);
        self.limits.large_line_only.store(true, Ordering::Relaxed);
    }

    /// 旧版远端未报告跨行查询的大文件覆盖范围。
    pub fn remote_unverified(&self) -> bool {
        self.limits.remote_unverified.load(Ordering::Relaxed)
    }

    pub(crate) fn mark_remote_unverified(&self) {
        self.limits.remote_unverified.store(true, Ordering::Relaxed);
    }

    /// 是否跨行查找。
    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    /// 返回正则模式下的 [`Pattern`]，替换时用该正则展开分组引用；非正则模式返回 `None`。
    pub fn template_regex(&self) -> Option<&Pattern> {
        match &self.kind {
            Kind::Regex(regex) if self.regex => Some(regex),
            _ => None,
        }
    }

    /// 在一行里依次查找所有不重叠的匹配，把每处匹配在 `line` 中的字节范围交给 `f`；`f` 返回
    /// `Break` 时停止并返回 `Break`。
    ///
    /// 不满足全字条件的匹配不算。启用空匹配后，跳过紧挨上一处匹配末尾的空匹配。
    pub fn find_all(
        &self,
        line: &str,
        mut f: impl FnMut(usize, usize) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        self.find_all_from(line, &mut MatchCursor::default(), |s, e, _| f(s, e))
    }

    /// 从 `cursor` 继续查找。回调收到当前匹配之前的断点，返回 `Break` 时断点保存在当前匹配之后。
    pub fn find_all_from(
        &self,
        line: &str,
        cursor: &mut MatchCursor,
        mut f: impl FnMut(usize, usize, MatchCursor) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        // 用到环视、反向引用时先用放宽后的正则判断：该正则不匹配时该行一定没有匹配，可以跳过回溯。
        if let (Kind::Regex(Pattern::Fancy(_)), Some(block)) = (&self.kind, &self.block)
            && cursor.from == 0
            && !block.is_match(line)
        {
            return ControlFlow::Continue(());
        }

        let bytes = line.as_bytes();
        while cursor.from <= bytes.len() {
            let before = *cursor;
            let Some((s, e)) = self.find(line, cursor.from) else {
                break;
            };

            if s == e {
                cursor.from = s + char_width(bytes, s);
                if !self.include_empty || cursor.previous_end == Some(s) {
                    continue;
                }
            } else {
                cursor.from = e;
            }
            // 整词条件不满足时从匹配起点的下一个字符继续，以免跳过与之重叠的候选。
            if self.whole_word && !is_whole_word(bytes, s, e) {
                cursor.from = s + char_width(bytes, s);
                continue;
            }

            cursor.previous_end = Some(e);
            f(s, e, before)?;
        }

        ControlFlow::Continue(())
    }

    /// 跨行查找：在 `joined`（见 [`joined`]）中依次查找，每处匹配交给 `f`，`f` 返回 `Break`
    /// 时停止。
    ///
    /// `starts[i]` 是第 `i` 行行首在文档中的位置（字符偏移）。
    pub fn scan_joined(
        &self,
        joined: &str,
        starts: &[usize],
        mut f: impl FnMut(JoinedMatch) -> ControlFlow<()>,
    ) {
        let mut cursor = JoinedCursor::default();
        let _ = self.find_all(joined, |s, e| f(cursor.match_at(joined, starts, s, e)));
    }

    /// 返回从字节偏移 `from` 起的第一个匹配的字节范围。
    fn find(&self, text: &str, from: usize) -> Option<(usize, usize)> {
        match &self.kind {
            Kind::Literal(finder) => finder
                .find(&text.as_bytes()[from..])
                .map(|at| (from + at, from + at + finder.needle().len())),
            Kind::AsciiCaseless(finder) => finder
                .find(text.as_bytes(), from)
                .map(|at| (at, at + finder.needle.len())),
            Kind::Regex(regex) => regex.find_at(text, from).unwrap_or_else(|GaveUp| {
                self.mark_gave_up();
                None
            }),
        }
    }
}

/// 把用到环视、反向引用的正则放宽为 `regex` 能编译的版本，供整块文本预先查找候选使用
/// （见 [`Matcher::block_find`]）。
///
/// 放宽后的正则只会多匹配、不会少匹配：环视和 `\b` 等断言被移除（少一个条件只会多匹配），
/// 反向引用换成当前行剩余的任意字符，原子组按普通组处理。条件分支、子程序调用无法放宽，
/// 此时返回 `None`，只能逐行查找。
pub fn relaxed(pattern: &str) -> Option<String> {
    use fancy_regex::{Assertion, AstNode, Expr};

    fn write(expr: &Expr, out: &mut String) -> Option<()> {
        match expr {
            Expr::Empty
            | Expr::LookAround(..)
            | Expr::KeepOut
            | Expr::ContinueFromPreviousMatchEnd => out.push_str("(?:)"),
            // 保留行首、行尾断言（`\A`、`^` 都写成 `^`，`\z`、`$` 都写成 `$`；整块文本按行匹配，
            // 语义恰好对应），其余断言移除。
            Expr::Assertion(Assertion::StartText | Assertion::StartLine { .. }) => {
                out.push_str("(?:^)");
            }
            Expr::Assertion(Assertion::EndText | Assertion::EndLine { .. }) => {
                out.push_str("(?:$)");
            }
            Expr::Literal { .. } | Expr::Any { .. } => {
                out.push_str("(?:");
                expr.to_str(out, 0);
                out.push(')');
            }
            Expr::Delegate { inner, .. } => {
                if !block_safe_pattern(inner) {
                    return None;
                }
                out.push_str("(?:");
                expr.to_str(out, 0);
                out.push(')');
            }
            Expr::Assertion(_) => out.push_str("(?:)"),
            Expr::Backref { .. }
            | Expr::BackrefWithRelativeRecursionLevel { .. }
            | Expr::AstNode(AstNode::Backref { .. }, _) => out.push_str("[^\n]*"),
            Expr::Concat(children) => {
                out.push_str("(?:");
                for child in children {
                    write(child, out)?;
                }
                out.push(')');
            }
            Expr::Alt(children) => {
                out.push_str("(?:");
                for (i, child) in children.iter().enumerate() {
                    if i > 0 {
                        out.push('|');
                    }
                    write(child, out)?;
                }
                out.push(')');
            }
            Expr::Group(child) => write(child, out)?,
            Expr::AtomicGroup(child) | Expr::AstNode(AstNode::AstGroup { inner: child, .. }, _) => {
                write(child, out)?
            }
            Expr::Repeat { child, lo, hi, .. } => {
                out.push_str("(?:");
                write(child, out)?;
                out.push(')');
                match *hi {
                    usize::MAX => out.push_str(&format!("{{{lo},}}")),
                    hi => out.push_str(&format!("{{{lo},{hi}}}")),
                }
            }
            _ => return None,
        }
        Some(())
    }

    let tree = Expr::parse_tree(pattern).ok()?;
    let mut out = String::new();
    write(&tree.expr, &mut out)?;
    Some(out)
}

/// 正则 `pattern` 是否可以安全地用于开启了 `multi_line` 与 `crlf` 的整块预筛选。
///
/// 含 `\A`、`\z` 或在内部关闭 `m` / `R` 标志（如 `(?-m)`、`(?-R)`）时，整块匹配会比逐行匹配少
/// 命中，不能用于预筛选。
fn block_safe_pattern(pattern: &str) -> bool {
    if pattern.contains("\\A") || pattern.contains("\\z") {
        return false;
    }
    let bytes = pattern.as_bytes();
    let mut i = 0;
    let mut in_class = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'[' if !in_class => in_class = true,
            b']' if in_class => in_class = false,
            b'(' if !in_class && bytes.get(i + 1) == Some(&b'?') => {
                let mut j = i + 2;
                let mut neg = false;
                while let Some(&b) = bytes.get(j) {
                    match b {
                        b'-' => neg = true,
                        b'm' | b'R' if neg => return false,
                        b'i' | b'm' | b's' | b'R' | b'U' | b'u' | b'x' => {}
                        _ => break,
                    }
                    j += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    true
}

/// 是否需要跨行查找：查询含换行符，或正则模式下含 `\n`、`\r`、`\W`（`\W` 也能匹配换行符）。
pub fn is_multiline(query: &str, regex: bool) -> bool {
    if query.contains('\n') {
        return true;
    }
    let mut chars = query.chars();
    while let Some(c) = chars.next() {
        if regex && c == '\\' && matches!(chars.next(), Some('n' | 'r' | 'W')) {
            return true;
        }
    }
    false
}

/// 把整篇文本的各行用 `\n` 连接，返回连接结果和每行行首的位置（字符偏移）。
///
/// 文档中的 `\r\n`、`\r` 在连接结果里都是 `\n`，使查询中的 `\n` 能匹配任意一种换行；
/// 匹配结果再按行首位置换算回文档位置。供跨行查找使用。
pub fn joined(text: &impl Lines) -> (String, Vec<usize>) {
    let (mut joined, mut starts) = (String::new(), Vec::new());
    text.visit_lines(0, usize::MAX, |_, start, line| {
        if !starts.is_empty() {
            joined.push('\n');
        }
        joined.push_str(line);
        starts.push(start);
        ControlFlow::Continue(())
    });
    (joined, starts)
}

/// 在连接文本中自前向后移动，同时统计当前行号和行内的字符数（列号）。
#[derive(Debug, Default, Clone, Copy)]
pub struct JoinedCursor {
    byte: usize,
    line: usize,
    line_byte: usize,
    col: usize,
}

impl JoinedCursor {
    /// 在已知行号与列的位置恢复偏移换算。
    pub fn at(byte: usize, line: usize, line_byte: usize, col: usize) -> Self {
        Self {
            byte,
            line,
            line_byte,
            col,
        }
    }

    /// 返回指定字节偏移所在的行、行首字节偏移及文档字符偏移。
    pub fn position(
        &mut self,
        joined: &str,
        starts: &[usize],
        byte: usize,
    ) -> (usize, usize, usize) {
        let (line, line_byte, col) = self.seek(joined.as_bytes(), byte);
        (line, line_byte, starts[line] + col)
    }

    /// 将向前取得的匹配从字节范围换算为行号及文档字符范围。
    pub fn match_at(&mut self, joined: &str, starts: &[usize], s: usize, e: usize) -> JoinedMatch {
        let bytes = joined.as_bytes();
        let (line, line_byte, col) = self.seek(bytes, s);
        let (end_line, _, end_col) = self.seek(bytes, e);
        // 匹配终点恰好在换行之后时，不计入下一行。
        let last = if end_col == 0 && end_line > line {
            end_line - 1
        } else {
            end_line
        };
        JoinedMatch {
            line,
            last,
            line_byte,
            bytes: (s, e),
            range: (starts[line] + col, starts[end_line] + end_col),
        }
    }

    /// 向后移动到字节偏移 `to`，返回所在行的行号、该行起始字节偏移和列号。
    ///
    /// 行号与列号从 0 起，列号按字符计。
    fn seek(&mut self, bytes: &[u8], to: usize) -> (usize, usize, usize) {
        while let Some(at) = memchr::memchr(b'\n', &bytes[self.byte..to]) {
            self.byte += at + 1;
            self.line += 1;
            self.line_byte = self.byte;
            self.col = 0;
        }
        self.col += count_chars(&bytes[self.byte..to]);
        self.byte = to;
        (self.line, self.line_byte, self.col)
    }
}

/// 返回 UTF-8 字节串中的字符数（个）。
pub fn count_chars(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| (b as i8) >= -0x40).count()
}

/// 按首字节判断位置 `i` 处 UTF-8 字符的字节数（字节）。
///
/// `i` 位于末尾或之后时返回 1，使调用方的循环能越过末尾而终止。
fn char_width(bytes: &[u8], i: usize) -> usize {
    match bytes.get(i) {
        Some(0xF0..) => 4,
        Some(0xE0..) => 3,
        Some(0xC0..) => 2,
        _ => 1,
    }
}

fn char_after(bytes: &[u8], i: usize) -> Option<char> {
    let end = (i + char_width(bytes, i)).min(bytes.len());
    std::str::from_utf8(bytes.get(i..end)?).ok()?.chars().next()
}

fn char_before(bytes: &[u8], i: usize) -> Option<char> {
    let start = bytes[..i].iter().rposition(|&b| (b as i8) >= -0x40)?;
    std::str::from_utf8(&bytes[start..i]).ok()?.chars().next()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 是否位置范围 `s` 到 `e`（字节偏移，左闭右开）构成一个整词。
///
/// 匹配的某一端本身不是单词字符时（例如查询「->」），该端不检查。
fn is_whole_word(bytes: &[u8], s: usize, e: usize) -> bool {
    let separated = |outside: Option<char>, inside: Option<char>| {
        !outside.is_some_and(is_word_char) || !inside.is_some_and(is_word_char)
    };

    separated(char_before(bytes, s), char_after(bytes, s))
        && separated(char_after(bytes, e), char_before(bytes, e))
}

#[cfg(test)]
mod tests;
