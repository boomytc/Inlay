//! 表格的读取：xlsx 工作簿和 csv、tsv 文本读成按行排列的单元格文字，供界面只读显示。
//!
//! xlsx 是 zip 压缩包中的一组 XML（`zip` 读包，`xlsx` 读工作表）。
//!
//! 只取每个单元格显示的文字，不读公式、样式和图表；数字按单元格的格式写成日期、时间或百分比，
//! 其余按常规格式。行数、列数超过 `MAX_ROWS`、`MAX_COLUMNS` 的部分不读，工作表记下被截断。

use std::path::Path;

/// 能读的 xlsx 文件的大小上限（字节，256 MiB）。
///
/// 取自调参：再大的工作簿解压后占用内存过多。
pub(crate) const MAX_FILE: u64 = 256 * 1024 * 1024;

use inlay_formats::table::Rows;
pub use inlay_formats::table::{Area, MAX_COLUMNS, MAX_ROWS, Sheet, Table};
pub use inlay_formats::{is_delimited, is_workbook};

mod source;
mod xlsx;

pub use source::{field_at, field_start};

/// 读 xlsx 工作簿 `path`。
///
/// # Errors
///
/// 文件无法读取、过大、不是 xlsx，或者内容损坏时返回给用户看的原因。
pub fn load_workbook(path: &Path) -> Result<Table, String> {
    let metadata = inlay_backend::fs::metadata(path).map_err(|e| e.to_string())?;
    if metadata.len > MAX_FILE {
        return Err(inlay_i18n::t!("preview-table-too-large").to_owned());
    }
    let bytes = inlay_backend::fs::read(path).map_err(|e| e.to_string())?;
    read_workbook(&bytes)
}

/// 读内存中的 xlsx 工作簿 `bytes`。
///
/// # Errors
///
/// 不是 xlsx，或者内容损坏时返回给用户看的原因。
pub fn read_workbook(bytes: &[u8]) -> Result<Table, String> {
    xlsx::read(bytes)
}

/// 读磁盘上以分隔符分列的文件 `path`，用于原文不在内存中的大文件；`tabs` 的含义同
/// [`read_delimited`]。
///
/// 一段一段地读、边读边解析，到 [`MAX_ROWS`] 行或文字总量的上限就不再往下读：文件再大、
/// 一行再长，读进内存的只有显示得了的部分。无法解码为 UTF-8 的字节替换为 U+FFFD。
///
/// # Errors
///
/// 文件无法读取时返回给用户看的原因。
pub fn load_delimited(path: &Path, tabs: bool) -> Result<Table, String> {
    let mut parser: Option<Delimited> = None;
    let (mut offset, mut carry) = (0u64, Vec::new());
    loop {
        let (chunk, end) =
            inlay_backend::fs::read_range(path, offset, READ_PIECE).map_err(|e| e.to_string())?;
        // 未到末尾却没有数据：再读下去不会结束。
        if chunk.is_empty() && !end {
            return Err(inlay_i18n::t!("preview-table-invalid").to_owned());
        }
        offset += chunk.len() as u64;
        carry.extend_from_slice(&chunk);
        let text = decode(&mut carry, end);
        let parser = parser.get_or_insert_with(|| {
            Delimited::new(if tabs { '\t' } else { sniff_delimiter(&text) })
        });
        if !parser.feed(&text) || end {
            break;
        }
    }
    let sheet = parser.map_or_else(Sheet::default, Delimited::finish);
    Ok(Table {
        sheets: vec![sheet],
    })
}

/// 读分隔符文件时一次读取的字节数（字节，1 MiB）：远端的文件一次请求最多取回该字节数。
const READ_PIECE: u32 = 1 << 20;

/// 取出 `bytes` 中能解码为 UTF-8 的部分并返回；无效的字节换成 U+FFFD。结尾不完整的一个字符
/// 留在 `bytes` 里等下一段接上，`end` 为真（后面没有了）时同样换成 U+FFFD。
fn decode(bytes: &mut Vec<u8>, end: bool) -> String {
    let mut text = String::new();
    let mut rest = bytes.as_slice();
    while !rest.is_empty() {
        let error = match std::str::from_utf8(rest) {
            Ok(valid) => {
                text.push_str(valid);
                rest = &[];
                break;
            }
            Err(error) => error,
        };
        let (valid, after) = rest.split_at(error.valid_up_to());
        text.push_str(&String::from_utf8_lossy(valid));
        match error.error_len() {
            Some(invalid) => {
                text.push('\u{fffd}');
                rest = &after[invalid..];
            }
            None if end => {
                text.push('\u{fffd}');
                rest = &[];
            }
            None => {
                rest = after;
                break;
            }
        }
    }
    *bytes = rest.to_vec();
    text
}

/// 读以分隔符分列的文本 `text`。
///
/// `tabs` 为真（TSV）时分隔符总是制表符，否则取第一行中出现最多的逗号、制表符或分号。
/// 按 RFC 4180 处理引号：双引号括起的字段可以包含分隔符、换行，两个双引号表示一个双引号。
pub fn read_delimited(text: &str, tabs: bool) -> Sheet {
    let mut parser = Delimited::new(if tabs { '\t' } else { sniff_delimiter(text) });
    parser.feed(text);
    parser.finish()
}

/// 一段一段读入分隔符文本的解析器：各段依次交给 [`Delimited::feed`]，最后 [`Delimited::finish`]。
///
/// 同时记下各行数据在源文本中的起始行号（[`Sheet::source_line`]）。行尾与文本编辑区相同：换行、
/// 回车和回车换行各算一个。
struct Delimited {
    rows: Rows,
    delimiter: char,
    /// 正在读的字段。
    field: String,
    /// 是否在双引号括起的字段里。
    quoted: bool,
    /// 引号里刚读到一个双引号：下一个字符也是双引号时是写两遍的引号，否则字段的引号到此结束。
    closing: bool,
    /// 刚读到结束一行的回车：紧跟的换行属于同一个行尾。
    after_cr: bool,
    /// 还没有读过任何字符：文本开头的字节序标记不算内容。
    fresh: bool,
    /// 已经读满 [`MAX_ROWS`] 行：此后只看后面还有没有内容。
    done: bool,
    truncated: bool,
    /// 已读过的行尾数，即当前字符所在的源文本行号（从 0 起）。
    line: u32,
    /// 引号里刚读到回车：紧跟的换行属于同一个行尾，不再计数。
    quoted_cr: bool,
}

impl Delimited {
    fn new(delimiter: char) -> Self {
        Self {
            rows: Rows::default(),
            delimiter,
            field: String::new(),
            quoted: false,
            closing: false,
            after_cr: false,
            fresh: true,
            done: false,
            truncated: false,
            line: 0,
            quoted_cr: false,
        }
    }

    /// 读入下一段 `text`；返回 `false` 时已到行数或文字总量的上限，后面的不必再读。
    fn feed(&mut self, text: &str) -> bool {
        let mut text = text;
        if std::mem::take(&mut self.fresh) {
            text = text.strip_prefix('\u{feff}').unwrap_or(text);
        }
        for c in text.chars() {
            if self.closing {
                self.closing = false;
                if c == '"' {
                    self.field.push('"');
                    continue;
                }
                self.quoted = false;
            }
            if self.quoted {
                let quoted_cr = std::mem::take(&mut self.quoted_cr);
                match c {
                    '"' => self.closing = true,
                    _ => self.field.push(c),
                }
                if c == '\r' || (c == '\n' && !quoted_cr) {
                    self.line += 1;
                    self.quoted_cr = c == '\r';
                }
                continue;
            }
            let after_cr = std::mem::take(&mut self.after_cr);
            if after_cr && c == '\n' {
                continue;
            }
            if self.done {
                self.truncated = true;
                return false;
            }
            match c {
                '"' if self.field.is_empty() => self.quoted = true,
                '\n' | '\r' => {
                    self.after_cr = c == '\r';
                    push_field(&mut self.rows, &mut self.field, &mut self.truncated);
                    self.rows.end_row();
                    self.done = self.rows.len() == MAX_ROWS;
                    self.line += 1;
                    self.rows.starts_at(self.line);
                }
                c if c == self.delimiter => {
                    push_field(&mut self.rows, &mut self.field, &mut self.truncated);
                }
                _ => self.field.push(c),
            }
            // 文字总量到了上限：后面的单元格都收不下，不再读。
            if self.rows.is_full() {
                return false;
            }
        }
        true
    }

    /// 结束读入，返回工作表。
    fn finish(mut self) -> Sheet {
        if !self.done && (!self.field.is_empty() || self.rows.cells() > 0) {
            push_field(&mut self.rows, &mut self.field, &mut self.truncated);
            self.rows.end_row();
        }
        let mut sheet = self.rows.finish(String::new(), self.truncated);
        sheet.delimiter = Some(self.delimiter);
        sheet
    }
}

/// 把 `field` 加到 `rows` 当前行的末尾并清空；超过 [`MAX_COLUMNS`] 时丢弃并记下截断。
fn push_field(rows: &mut Rows, field: &mut String, truncated: &mut bool) {
    if rows.cells() < MAX_COLUMNS {
        rows.push(field);
    } else {
        *truncated = true;
    }
    field.clear();
}

/// 第一行（引号之外）中出现最多的逗号、制表符或分号；都没有时为逗号。
fn sniff_delimiter(text: &str) -> char {
    let mut counts = [(',', 0usize), ('\t', 0), (';', 0)];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' | '\r' if !quoted => break,
            _ if !quoted => {
                if let Some(slot) = counts.iter_mut().find(|(d, _)| *d == c) {
                    slot.1 += 1;
                }
            }
            _ => {}
        }
    }
    // 次数相同时取靠前的：逗号优先。
    counts
        .iter()
        .fold(
            (',', 0),
            |best, &(d, n)| if n > best.1 { (d, n) } else { best },
        )
        .0
}

/// 第 `index` 列（从 0 起）的列名：A、B、…、Z、AA、AB、…。
pub fn column_name(index: usize) -> String {
    let mut name = Vec::new();
    let mut n = index + 1;
    while n > 0 {
        n -= 1;
        name.push(b'A' + (n % 26) as u8);
        n /= 26;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

#[cfg(test)]
mod tests;
