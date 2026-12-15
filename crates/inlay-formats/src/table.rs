//! 表格视图、单元格索引与增量构建。这里不读取文件或解释工作簿格式。
/// 每张工作表最多读的行数（行）：xlsx 格式规定的行数上限，csv、tsv 取同一个值。
pub const MAX_ROWS: usize = 1_048_576;
/// 每行最多读的列数（列）：xlsx 格式规定的列数上限，csv、tsv 取同一个值。
pub const MAX_COLUMNS: usize = 16_384;
/// 一张工作表最多保存的单元格数（个，含行内的空单元格）。
///
/// 每个单元格记一个 4 字节的结束位置，取 2²⁸ 个，结束位置共占 1 GiB，与 [`MAX_TEXT`] 相同；
/// 行数、列数上限以内的表格（例如 100 万行、200 列）都在其内。
pub const MAX_CELLS: usize = 1 << 28;
/// 一张工作表的文字总量的上限（字节，1 GiB）。
///
/// 共享字符串在每个引用它的单元格里各存一份，文字总量可以远超文件的大小；结束位置以 `u32`
/// 保存，该上限同时保证位置不溢出。
pub const MAX_TEXT: usize = 1 << 30;

/// 单元格区域，用于合并的单元格和选中的单元格。
///
/// 由上、左、下、右四边的行号和列号围成（都从 0 起，包含两端）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    /// 第一行。
    pub top: usize,
    /// 第一列。
    pub left: usize,
    /// 最后一行。
    pub bottom: usize,
    /// 最后一列。
    pub right: usize,
}

impl Area {
    /// 创建以 `a`、`b` 两格为对角的区域；两格用（行号，列号）表示。
    pub fn spanning(a: (usize, usize), b: (usize, usize)) -> Self {
        Self {
            top: a.0.min(b.0),
            left: a.1.min(b.1),
            bottom: a.0.max(b.0),
            right: a.1.max(b.1),
        }
    }

    /// 是否包含第 `row` 行第 `column` 列。
    pub fn contains(&self, row: usize, column: usize) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&column)
    }

    /// 是否与 `other` 有重叠的单元格。
    pub fn overlaps(&self, other: &Area) -> bool {
        self.top <= other.bottom
            && other.top <= self.bottom
            && self.left <= other.right
            && other.left <= self.right
    }
}

/// 一张工作表。
///
/// 单元格的文字连续存放在一个缓冲区中，每个单元格另占 4 字节的偏移：单元格很多时不逐个分配。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sheet {
    /// 工作表的名称；csv、tsv 为空。
    pub name: String,
    /// 全部单元格的文字，按行、行内按列依次相接。
    text: String,
    /// 各单元格在 `text` 中的结束位置（字节偏移），按行、行内按列排列；行内不含末尾的空单元格。
    ends: Vec<u32>,
    /// 各行在 `ends` 中的结束位置；空行与上一行的值相同。
    row_ends: Vec<u32>,
    /// 最长一行的单元格数（合并区域伸到更右边时按合并区域算）。
    pub columns: usize,
    /// 合并的单元格区域，按第一行、第一列排序；显示的是区域左上角那一格的文字。
    merges: Vec<Area>,
    /// 与 `merges` 等长：到这一项为止各区域最后一行的最大值，查找时据此知道前面不必再看。
    reach: Vec<usize>,
    /// 是否因超过 [`MAX_ROWS`]、[`MAX_COLUMNS`] 或文字总量的上限没有读完。
    pub truncated: bool,
    /// 从分隔符文本读出时分列的字符；工作簿中的表为 `None`。
    pub delimiter: Option<char>,
    /// 数据行与源文本行号之差变化的地方：（数据行，该行起的行号之差），按数据行排序。
    ///
    /// 引号内的字段跨行时，其后各行数据的起始行号比数据行号大；没有跨行的字段时为空。见
    /// [`Sheet::source_line`]。
    shifts: Vec<(u32, u32)>,
}

/// 逐格、逐行建立工作表。
#[derive(Default)]
pub struct Rows {
    sheet: Sheet,
    /// 是否已到上限：之后的单元格一律不收，不让靠后的单元格填进被丢弃的单元格的位置。
    full: bool,
}

impl Rows {
    /// 当前行已加入的单元格数。
    pub fn cells(&self) -> usize {
        self.sheet.ends.len() - self.sheet.row_ends.last().map_or(0, |&end| end as usize)
    }

    /// 是否没有结束过任何一行。
    pub fn is_empty(&self) -> bool {
        self.sheet.row_ends.is_empty()
    }

    /// 是否已达到单元格或文本容量。
    pub fn is_full(&self) -> bool {
        self.full
    }

    /// 已结束的行数。
    pub fn len(&self) -> usize {
        self.sheet.row_ends.len()
    }

    /// 在当前行末尾加入一个单元格；单元格数达到 [`MAX_CELLS`] 或文字总量超过 [`MAX_TEXT`] 时
    /// 丢弃并记下截断。
    pub fn push(&mut self, cell: &str) {
        let end = self.sheet.text.len() + cell.len();
        self.full |= self.sheet.ends.len() >= MAX_CELLS || end > MAX_TEXT;
        if self.full {
            self.sheet.truncated = true;
            return;
        }
        self.sheet.text.push_str(cell);
        self.sheet.ends.push(end as u32);
    }

    /// 记下下一行数据从源文本的第 `line` 行开始；与按行号顺推的不同时才记。
    pub fn starts_at(&mut self, line: u32) {
        let row = self.sheet.row_ends.len() as u32;
        let shift = line.saturating_sub(row);
        if self.sheet.shifts.last().map_or(0, |&(_, s)| s) != shift {
            self.sheet.shifts.push((row, shift));
        }
    }

    /// 结束当前行，去掉行末的空单元格。
    pub fn end_row(&mut self) {
        let sheet = &mut self.sheet;
        let start = sheet.row_ends.last().map_or(0, |&end| end as usize);
        let before = |ends: &[u32]| ends.len().checked_sub(2).map_or(0, |i| ends[i]);
        while sheet.ends.len() > start && sheet.ends.last().copied() == Some(before(&sheet.ends)) {
            sheet.ends.pop();
        }
        sheet.columns = sheet.columns.max(sheet.ends.len() - start);
        sheet.row_ends.push(sheet.ends.len() as u32);
    }

    /// 返回建好的工作表，去掉末尾的空行；`truncated` 表示来源没有读完。
    pub fn finish(mut self, name: String, truncated: bool) -> Sheet {
        let sheet = &mut self.sheet;
        while let Some(&end) = sheet.row_ends.last() {
            let above = sheet.row_ends.len().checked_sub(2);
            if end != above.map_or(0, |i| sheet.row_ends[i]) {
                break;
            }
            sheet.row_ends.pop();
        }
        sheet.text.shrink_to_fit();
        sheet.ends.shrink_to_fit();
        sheet.row_ends.shrink_to_fit();
        sheet.name = name;
        sheet.truncated |= truncated;
        self.sheet
    }
}

impl Sheet {
    /// 返回第 `row` 行数据（从 0 起）在源文本中开始的行号（从 0 起）。
    ///
    /// 引号内的字段跨行时，其后各行数据的起始行号大于数据行号；工作簿中的表与数据行号相同。
    pub fn source_line(&self, row: usize) -> usize {
        let at = self.shifts.partition_point(|&(r, _)| r as usize <= row);
        let shift = at.checked_sub(1).map_or(0, |i| self.shifts[i].1);
        row + shift as usize
    }

    /// 返回源文本第 `line` 行（从 0 起）所在的数据行，不超过最后一行：一行数据跨几行文字时，
    /// 其中各行都对应这一行数据。
    pub fn row_at_line(&self, line: usize) -> usize {
        let at = (self.shifts).partition_point(|&(r, s)| (r + s) as usize <= line);
        let shift = at.checked_sub(1).map_or(0, |i| self.shifts[i].1 as usize);
        let next = self.shifts.get(at).map_or(usize::MAX, |&(r, _)| r as usize);
        let last = self.row_count().saturating_sub(1);
        line.saturating_sub(shift)
            .min(next.saturating_sub(1))
            .min(last)
    }

    /// 返回行数。
    pub fn row_count(&self) -> usize {
        self.row_ends.len()
    }

    /// 返回第 `row` 行（从 0 起）各单元格的文字，不含行末的空单元格；没有这一行时为空。
    pub fn row(&self, row: usize) -> impl Iterator<Item = &str> {
        self.span(row).map(|i| self.text_at(i))
    }

    /// 返回把 `rows` 中各行（键为行号）换成给出的内容后的工作表；合并区域不保留。
    pub fn with_rows(&self, rows: &std::collections::BTreeMap<usize, Vec<String>>) -> Sheet {
        let last = rows.keys().next_back().map_or(0, |&row| row + 1);
        let mut out = Rows::default();
        for row in 0..self.row_count().max(last) {
            match rows.get(&row) {
                Some(cells) => cells.iter().for_each(|cell| out.push(cell)),
                None => self.row(row).for_each(|cell| out.push(cell)),
            }
            out.end_row();
        }
        out.finish(self.name.clone(), self.truncated)
    }

    /// 返回第 `row` 行的单元格在 `ends` 中的范围；没有这一行时为空。
    fn span(&self, row: usize) -> std::ops::Range<usize> {
        let end = self.row_ends.get(row).map_or(0, |&end| end as usize);
        let start = match row.checked_sub(1) {
            Some(above) => self.row_ends.get(above).map_or(end, |&end| end as usize),
            None => 0,
        };
        start..end
    }

    /// 返回 `ends` 中第 `i` 个单元格的文字。
    fn text_at(&self, i: usize) -> &str {
        let start = i.checked_sub(1).map_or(0, |i| self.ends[i] as usize);
        &self.text[start..self.ends[i] as usize]
    }

    /// 合并的单元格区域，按第一行、第一列排序。
    pub fn merges(&self) -> &[Area] {
        &self.merges
    }

    /// 设置合并的单元格区域。
    pub fn set_merges(&mut self, mut merges: Vec<Area>) {
        merges.sort_by_key(|m| (m.top, m.left));
        let mut lowest = 0;
        self.reach = (merges.iter())
            .map(|m| {
                lowest = lowest.max(m.bottom);
                lowest
            })
            .collect();
        self.merges = merges;
    }

    /// 可能与第 `top` 行到第 `bottom` 行有交集的合并区域：第一行不在 `bottom` 之后，且往前
    /// 直到再没有区域伸到 `top`。
    ///
    /// 区域按第一行排序，通常只有几行高：要看的只是这几行附近的那些，不是全部。
    fn merges_near(&self, top: usize, bottom: usize) -> &[Area] {
        let end = self.merges.partition_point(|m| m.top <= bottom);
        let start = self.reach[..end].partition_point(|&lowest| lowest < top);
        &self.merges[start..end]
    }

    /// 包含第 `row` 行第 `column` 列的合并区域。
    pub fn merge_at(&self, row: usize, column: usize) -> Option<Area> {
        let near = self.merges_near(row, row);
        near.iter().find(|m| m.contains(row, column)).copied()
    }

    /// 把 `area` 扩大到完整包含与它重叠的合并区域（选中合并区域的一部分即选中整个区域）。
    pub fn cover_merges(&self, mut area: Area) -> Area {
        loop {
            let grown = self
                .merges_near(area.top, area.bottom)
                .iter()
                .filter(|m| m.overlaps(&area))
                .fold(area, |a, m| Area {
                    top: a.top.min(m.top),
                    left: a.left.min(m.left),
                    bottom: a.bottom.max(m.bottom),
                    right: a.right.max(m.right),
                });
            if grown == area {
                return area;
            }
            area = grown;
        }
    }

    /// 复制 `area` 得到的文字：一行一行，格与格之间用制表符分开，粘贴到表格软件中仍是这些格。
    ///
    /// 只有一格、或者正好是一个合并区域时就是该格的文字。多格时，含制表符、换行或双引号的格用
    /// 双引号括起，其中的双引号写两遍；合并区域中左上角以外的格为空。
    pub fn copy_text(&self, area: Area) -> String {
        let single = area.top == area.bottom && area.left == area.right;
        if single || self.merges.contains(&area) {
            return self.cell(area.top, area.left).to_owned();
        }
        let mut out = String::new();
        for row in area.top..=area.bottom {
            for column in area.left..=area.right {
                if column > area.left {
                    out.push('\t');
                }
                let text = self.cell(row, column);
                if text.contains(['\t', '\n', '\r', '"']) {
                    out.push('"');
                    out.push_str(&text.replace('"', "\"\""));
                    out.push('"');
                } else {
                    out.push_str(text);
                }
            }
            out.push('\n');
        }
        out
    }

    /// 第 `row` 行第 `column` 列（都从 0 起）的文字；没有时为空。
    pub fn cell(&self, row: usize, column: usize) -> &str {
        let span = self.span(row);
        let cell = span.start.checked_add(column).filter(|i| *i < span.end);
        cell.map_or("", |i| self.text_at(i))
    }
}

/// 一个表格文件中的各张工作表；csv、tsv 只有一张。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    /// 各张工作表，顺序与文件中的一致。
    pub sheets: Vec<Sheet>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_builder_preserves_cell_ranges_and_source_positions() {
        let mut rows = Rows::default();
        assert!(rows.is_empty());
        rows.push("第一\n行");
        rows.push("");
        rows.end_row();
        rows.starts_at(2);
        rows.push("second");
        rows.push("3");
        rows.end_row();
        assert_eq!(rows.len(), 2);
        assert!(!rows.is_full());
        let sheet = rows.finish(String::new(), false);
        assert_eq!(sheet.source_line(1), 2);
        assert_eq!(sheet.row_at_line(1), 0);
        assert!(sheet.row(0).eq(["第一\n行"]));
        assert_eq!(
            sheet.copy_text(Area::spanning((1, 0), (1, 1))),
            "second\t3\n"
        );
    }
}
