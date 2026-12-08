//! 改尺寸时重排主屏：按软换行把行连成逻辑行，再按新的宽度重新折开。
//!
//! 屏幕变矮时顶上的行进回滚缓冲，变高时从回滚缓冲拉回；光标跟着所在的字走。没有折行、
//! 也比新宽度短的行原样留下，只有需要重新折行的逻辑行才逐格处理。

use std::collections::VecDeque;

use super::history::History;
use super::row::{Cell, Extra, Row, SPACER, WIDE, line_cells};
use crate::protocol::{Attrs, Color, Line, Marks};

/// 重排的结果。
pub(super) struct Reflowed {
    /// 重排后放进回滚缓冲的行。
    pub history: Vec<Line>,
    /// 正好 `rows` 行。
    pub rows: Vec<Row>,
    /// 光标在新屏幕里的行号和列号，均从 0 起。
    ///
    /// 列等于 `cols` 表示光标停在写满的行尾、等着折行（见 [`reflow`] 的 `pending`）。
    pub cursor: (usize, usize),
    /// `history` 中开头有多少行属于清屏前的内容（见 [`reflow`] 的 `cleared`）。
    pub cleared: usize,
}

/// 重排中的一项：原样留下的回滚行，或一行格子。
enum Item {
    /// 回滚缓冲里原样留下的行。
    Line(Line),
    /// 屏幕上的行（重排前或折行后的）。
    Row(Row),
}

/// 重排期间复用的临时缓冲：避免对数十万条回滚行反复分配、释放行格子数组。
struct Scratch {
    /// 拼合逻辑行用的临时格缓冲。
    cells: Vec<(Cell, Option<Extra>)>,
    /// 仅输出为 `Item::Line`（纯回滚行）时复用的输出行。
    out_row: Row,
    /// 从 `Line` 解码到 `group` 时复用的输入行池。
    pool: Vec<Row>,
    /// 可打印 ASCII 回滚逻辑行直接重切用的拼合文本与样式段缓冲。
    plain_buf: String,
    plain_runs: Vec<(usize, crate::protocol::Style)>,
}

impl Scratch {
    fn new(cols: usize) -> Self {
        Self {
            cells: Vec::new(),
            out_row: Row::new(cols, Color::Default),
            pool: Vec::new(),
            plain_buf: String::new(),
            plain_runs: Vec::new(),
        }
    }
}

/// 一行是否为无占位空格、无背景色、无额外属性槽且纯可打印 ASCII 文字，可直接按字节宽度重切。
///
/// 满足该条件时：每个字节占恰好 1 格（无宽字符/组合字符），无 `FILLER` 占位格，且空白格是否可
/// 裁切（[`Cell::is_empty`]）仅取决于 `style.attrs.0 == 0`。
fn is_direct_ascii(line: &Line) -> bool {
    line.runs.iter().all(|r| {
        !r.style.attrs.has(Attrs::FILLER)
            && r.style.bg == Color::Default
            && r.style.underline_color == Color::Default
            && r.style.link == 0
    }) && line
        .text
        .as_bytes()
        .iter()
        .all(|&b| (0x20..0x7f).contains(&b))
}

/// 返回协议样式段 `runs` 在第 `col` 列生效的样式（与 [`Row::fill_from_line`] 一致）。
fn run_style_at(runs: &[crate::protocol::Run], col: usize) -> crate::protocol::Style {
    if runs.is_empty() {
        return crate::protocol::Style::default();
    }
    let idx = runs
        .partition_point(|r| usize::from(r.start) <= col)
        .saturating_sub(1);
    runs[idx].style
}

/// 把可打印 ASCII 的回滚逻辑行 `plain`（含 ANSI 样式段）直接按 `cols` 重切为 `Item::Line`，
/// 跳过全部 `Row`/`Cell` 往返转换。
fn flush_plain(
    plain: &mut Vec<(Line, usize)>,
    cols: usize,
    items: &mut Vec<Item>,
    continues: bool,
    buf: &mut String,
    runs: &mut Vec<(usize, crate::protocol::Style)>,
) {
    if plain.is_empty() {
        return;
    }
    let mut marks = plain[0].0.marks;
    for (line, _) in &plain[1..] {
        marks.flags |= line.marks.flags;
        if line.marks.flags & Marks::DONE != 0 {
            marks.exit = line.marks.exit;
        }
        if line.marks.flags & Marks::PROMPT != 0 && marks.block == 0 {
            marks.block = line.marks.block;
        }
    }

    buf.clear();
    runs.clear();
    let default_style = crate::protocol::Style::default();
    let push_run = |runs: &mut Vec<(usize, crate::protocol::Style)>,
                    start: usize,
                    style: crate::protocol::Style| {
        if runs.last().is_some_and(|&(s, _)| s == start) {
            runs.pop();
        }
        if runs
            .last()
            .map_or(style != default_style, |&(_, prev)| prev != style)
        {
            runs.push((start, style));
        }
    };

    let last = plain.len() - 1;
    for (i, (line, width)) in plain.drain(..).enumerate() {
        let base = buf.len();
        let wraps = i != last || continues;
        let text = &line.text[..line.text.len().min(width)];
        let eff_len = if wraps {
            buf.push_str(text);
            if text.len() < width {
                buf.extend(std::iter::repeat_n(' ', width - text.len()));
            }
            width
        } else {
            let mut end = text.len();
            let bytes = text.as_bytes();
            while end > 0
                && bytes[end - 1] == b' '
                && run_style_at(&line.runs, end - 1).attrs.0 == 0
            {
                end -= 1;
            }
            buf.push_str(&text[..end]);
            end
        };
        if eff_len == 0 {
            continue;
        }
        let limit = text.len().min(eff_len);
        if limit > 0 {
            if let Some(first_run) = line.runs.first() {
                push_run(runs, base, first_run.style);
                for r in &line.runs[1..] {
                    let rel = usize::from(r.start);
                    if rel >= limit {
                        break;
                    }
                    push_run(runs, base + rel, r.style);
                }
            } else {
                push_run(runs, base, default_style);
            }
        }
        if wraps && text.len() < width {
            // 补齐的空格为默认样式。
            push_run(runs, base + text.len(), default_style);
        }
    }

    if buf.is_empty() {
        items.push(Item::Line(Line {
            text: String::new(),
            runs: Vec::new(),
            wrapped: continues,
            marks,
        }));
        return;
    }

    let total_chunks = buf.len().div_ceil(cols);
    let mut run_idx = 0usize;
    let mut active_style = default_style;
    for (k, chunk) in buf.as_bytes().chunks(cols).enumerate() {
        let c_start = k * cols;
        let c_end = c_start + chunk.len();
        while run_idx < runs.len() && runs[run_idx].0 <= c_start {
            active_style = runs[run_idx].1;
            run_idx += 1;
        }
        let mut out_runs = Vec::new();
        if active_style != default_style {
            out_runs.push(crate::protocol::Run {
                start: 0,
                style: active_style,
            });
        }
        while run_idx < runs.len() && runs[run_idx].0 < c_end {
            let (pos, style) = runs[run_idx];
            if out_runs.is_empty() && pos > c_start && active_style == default_style {
                out_runs.push(crate::protocol::Run {
                    start: 0,
                    style: default_style,
                });
            }
            out_runs.push(crate::protocol::Run {
                start: (pos - c_start) as u16,
                style,
            });
            active_style = style;
            run_idx += 1;
        }
        let wrapped = k + 1 < total_chunks || continues;
        let chunk = if wrapped {
            chunk
        } else {
            let mut end = chunk.len();
            while end > 0 && chunk[end - 1] == b' ' && run_style_at(&out_runs, end - 1).attrs.0 == 0
            {
                end -= 1;
            }
            while out_runs.last().is_some_and(|r| usize::from(r.start) >= end) {
                out_runs.pop();
            }
            if out_runs.len() == 1 && out_runs[0].style == default_style {
                out_runs.clear();
            }
            &chunk[..end]
        };
        let s = std::str::from_utf8(chunk).expect("纯 ASCII 切片必为合法 UTF-8");
        items.push(Item::Line(Line {
            text: s.to_owned(),
            runs: out_runs,
            wrapped,
            marks: if k == 0 { marks } else { Marks::default() },
        }));
    }
}

/// 将尚未刷出的纯 ASCII 回滚段提升为 `Row` 放进 `group`（用于遇上带样式行或跨入屏幕时）。
fn promote_plain(plain: &mut Vec<(Line, usize)>, group: &mut Vec<Row>, scratch: &mut Scratch) {
    for (line, width) in plain.drain(..) {
        let mut row = scratch
            .pool
            .pop()
            .unwrap_or_else(|| Row::new(width, Color::Default));
        row.fill_from_line(&line, width);
        group.push(row);
    }
}

/// 按新宽度重排主屏，返回新的回滚缓冲、屏幕和光标。
///
/// `screen` 是屏幕上从第一行到最后一个有内容的行（光标所在行更靠下时到光标所在行），`cursor`
/// 是光标在其中的行号和列号；返回的屏幕正好 `rows` 行。`pending` 为真时光标停在写满的行尾
/// 等待折行，重排后该字仍在行尾时保持等待。`history` 开头的 `cleared` 行属于清屏之前的内容，
/// 不拉回屏幕。`keep_history` 为真时，屏幕与回滚缓冲各自重排，已有的回滚行也不拉回屏幕。
/// 从 `prompt` 开始的屏幕行只调整宽度，保留行数供 shell 重画。
#[allow(clippy::too_many_arguments)]
pub(super) fn reflow(
    history: VecDeque<Line>,
    screen: Vec<Row>,
    cursor: (usize, usize),
    pending: bool,
    cleared: usize,
    old_cols: usize,
    cols: usize,
    rows: usize,
    prompt: Option<usize>,
    keep_history: bool,
) -> Reflowed {
    let mut items: Vec<Item> = Vec::with_capacity(history.len() + screen.len());
    let history_len = history.len();
    let mut screen_start = 0;
    let mut group: Vec<Row> = Vec::new();
    let mut plain: Vec<(Line, usize)> = Vec::new();
    let mut group_cursor = None;
    let mut cursor_at = None;
    let mut scratch = Scratch::new(cols);
    // 清屏前的内容重排后占 `items` 开头的多少项；跨过分界的逻辑行算在分界之后。
    let mut floor = 0;

    let sources = history.into_iter().map(Source::Line).chain(
        screen
            .into_iter()
            .enumerate()
            .map(|(i, row)| Source::Row(i, row)),
    );

    for (index, source) in sources.enumerate() {
        let in_history = index < history_len;
        if keep_history && index == history_len {
            // 屏幕从这里开始：伪终端只重画屏幕，分界之前的文字留在回滚缓冲，跨过分界的逻辑行
            // 从这里断开。
            if !plain.is_empty() {
                flush_plain(
                    &mut plain,
                    cols,
                    &mut items,
                    true,
                    &mut scratch.plain_buf,
                    &mut scratch.plain_runs,
                );
            } else {
                flush(
                    &mut group,
                    &mut group_cursor,
                    pending,
                    cols,
                    &mut items,
                    &mut cursor_at,
                    true,
                    true,
                    &mut scratch,
                );
            }
            screen_start = items.len();
        }
        if index == cleared {
            floor = items.len();
        }
        let row = match source {
            Source::Line(line) => {
                // 不变量：任意 UTF-8 字符占用的显示列数不超过其 UTF-8 字节数（ASCII 1<=1、
                // 2/3/4 字节字符宽 <=2<=len_utf8），因此 `text.len() <= cols` 足以推出
                // `line_cells(&line) <= cols`，可在 O(1) 内跳过绝大多数未折行的回滚行。
                if group.is_empty()
                    && plain.is_empty()
                    && !line.wrapped
                    && (line.text.len() <= cols || line_cells(&line) <= cols)
                {
                    items.push(Item::Line(line));
                    continue;
                }
                let width = if keep_history && line.wrapped {
                    line_cells(&line).min(old_cols)
                } else {
                    old_cols
                };
                if group.is_empty() && is_direct_ascii(&line) {
                    let wrapped = line.wrapped;
                    plain.push((line, width));
                    if !wrapped {
                        flush_plain(
                            &mut plain,
                            cols,
                            &mut items,
                            false,
                            &mut scratch.plain_buf,
                            &mut scratch.plain_runs,
                        );
                    }
                    continue;
                }
                if !plain.is_empty() {
                    promote_plain(&mut plain, &mut group, &mut scratch);
                }
                let mut row = scratch
                    .pool
                    .pop()
                    .unwrap_or_else(|| Row::new(width, Color::Default));
                row.fill_from_line(&line, width);
                row
            }
            Source::Row(index, mut row) => {
                if !plain.is_empty() {
                    promote_plain(&mut plain, &mut group, &mut scratch);
                }
                if prompt.is_some_and(|start| index >= start) {
                    // 提示符保留原有内容和行距，shell 可从光标所在行退回提示符首行重画。
                    flush(
                        &mut group,
                        &mut group_cursor,
                        pending,
                        cols,
                        &mut items,
                        &mut cursor_at,
                        false,
                        false,
                        &mut scratch,
                    );
                    if index == cursor.0 {
                        cursor_at = Some((items.len(), cursor.1.min(cols - 1)));
                    }
                    row.resize(cols);
                    items.push(Item::Row(row));
                    continue;
                }
                if index == cursor.0 {
                    group_cursor = Some((group.len(), cursor.1));
                }
                row
            }
        };
        let wrapped = row.wrapped;
        group.push(row);
        if !wrapped {
            flush(
                &mut group,
                &mut group_cursor,
                pending,
                cols,
                &mut items,
                &mut cursor_at,
                false,
                in_history,
                &mut scratch,
            );
        }
    }
    if !plain.is_empty() {
        flush_plain(
            &mut plain,
            cols,
            &mut items,
            false,
            &mut scratch.plain_buf,
            &mut scratch.plain_runs,
        );
    }
    flush(
        &mut group,
        &mut group_cursor,
        pending,
        cols,
        &mut items,
        &mut cursor_at,
        false,
        false,
        &mut scratch,
    );

    // 屏幕放最后 `rows` 行，光标必须在里面。
    let total = items.len();
    let (cursor_item, cursor_col) = cursor_at.unwrap_or((total.saturating_sub(1), 0));
    let floor = floor.min(cursor_item);
    let mut start = total
        .saturating_sub(rows)
        .min(cursor_item)
        .max(floor.max(screen_start));
    if cursor_item >= start + rows {
        start = cursor_item + 1 - rows;
    }

    let mut items = items.into_iter();
    let history = items
        .by_ref()
        .take(start)
        .map(|item| match item {
            Item::Line(line) => line,
            Item::Row(row) => row.to_line(),
        })
        .collect();
    let mut screen: Vec<Row> = items
        .take(rows)
        .map(|item| match item {
            Item::Line(line) => Row::from_line(&line, cols),
            Item::Row(row) => row,
        })
        .collect();
    screen.resize_with(rows, || Row::new(cols, Color::Default));

    Reflowed {
        history,
        rows: screen,
        cursor: (cursor_item - start, cursor_col.min(cols)),
        cleared: floor,
    }
}

/// 宽度不变、只改行数时，按 [`reflow`] 的规则在屏幕和回滚缓冲之间移动行。
///
/// 回滚缓冲里其余的行不动，面板拖动时每次调整都走这条路径，不必把整份回滚缓冲重新过一遍。
/// 返回正好 `rows` 行的屏幕和光标，光标列等于 `cols` 表示等着折行。
///
/// 绝对行号小于 `cleared` 的行属于清屏前的内容，不拉回屏幕。
/// `keep_history` 为真时，原有的回滚行也不拉回屏幕。
pub(super) fn resize_rows(
    history: &mut History,
    mut screen: Vec<Row>,
    cursor: (usize, usize),
    cleared: u64,
    cols: usize,
    rows: usize,
    keep_history: bool,
) -> (Vec<Row>, (usize, usize)) {
    let (first, last) = history.range();
    let kept = (last - first) as usize;
    let cursor_item = kept + cursor.0;
    let floor = if keep_history {
        kept
    } else {
        (cleared.clamp(first, last) - first) as usize
    };
    let start = (kept + screen.len())
        .saturating_sub(rows)
        .min(cursor_item)
        .max(floor);
    if start < kept {
        let mut pulled: Vec<Row> = (start..kept)
            .map_while(|_| history.pop())
            .map(|line| Row::from_line(&line, cols))
            .collect();
        pulled.reverse();
        pulled.append(&mut screen);
        screen = pulled;
    } else {
        for row in screen.drain(..start - kept) {
            history.push_row(&row);
        }
    }
    screen.truncate(rows);
    screen.resize_with(rows, || Row::new(cols, Color::Default));
    (screen, (cursor_item - start, cursor.1.min(cols)))
}

/// 重排的输入项：回滚缓冲里的一行，或屏幕上的一行。
enum Source {
    /// 回滚缓冲里的一行。
    Line(Line),
    /// 屏幕上的行，带行号（从 0 起）。
    Row(usize, Row),
}

/// 把一个逻辑行 `group` 按 `cols` 重新折开，放进 `items`。
///
/// 逻辑行的标记合到折开后的第一行上。光标在逻辑行末尾且 `pending` 为真时停在最后一行的行尾
/// （列等于 `cols`），不另起一行。`continues` 表示逻辑行跨过回滚缓冲与屏幕的分界。`emit_lines`
/// 为真时复用临时 `Row` 直接写出 `Item::Line`，省去回滚行的整行堆分配。
#[allow(clippy::too_many_arguments)]
fn flush(
    group: &mut Vec<Row>,
    group_cursor: &mut Option<(usize, usize)>,
    pending: bool,
    cols: usize,
    items: &mut Vec<Item>,
    cursor_at: &mut Option<(usize, usize)>,
    continues: bool,
    emit_lines: bool,
    scratch: &mut Scratch,
) {
    if group.is_empty() {
        return;
    }
    // 长命令折了行时，`B`、`C` 等标记可能记在后面的行上，因此标记先全部合到一起，再统一放到
    // 折开后的第一行。
    let mut marks = group[0].marks;
    for row in &group[1..] {
        marks.flags |= row.marks.flags;
        if row.marks.flags & Marks::DONE != 0 {
            marks.exit = row.marks.exit;
        }
        if row.marks.flags & Marks::PROMPT != 0 && marks.block == 0 {
            marks.block = row.marks.block;
        }
    }
    let cursor = group_cursor.take();

    // 逐格拼起来：去掉换行时留下的占位空格，最后一行去掉行尾的空白（光标停在空白里时留到光标）。
    let cells = &mut scratch.cells;
    cells.clear();
    let mut cursor_offset = None;
    let last = group.len() - 1;
    for (i, row) in group.iter_mut().enumerate() {
        let cursor_col = cursor.filter(|&(r, _)| r == i).map(|(_, c)| c);
        let wraps = i != last || continues;
        let mut end = if wraps {
            row.cells.len()
        } else {
            row.content_len()
        };
        if let Some(col) = cursor_col {
            end = end.max(col.min(row.cells.len()));
        }
        for col in 0..end {
            if cursor_col == Some(col) {
                cursor_offset = Some(cells.len());
            }
            let mut cell = row.cells[col];
            if cell.attrs.has(Attrs::FILLER) && wraps {
                continue;
            }
            let extra = (cell.extra != 0)
                .then(|| std::mem::take(&mut row.extras[usize::from(cell.extra) - 1]));
            cell.extra = 0;
            cells.push((cell, extra));
        }
        if cursor_col.is_some_and(|c| c >= end) {
            cursor_offset = Some(cells.len());
        }
    }
    // 回收输入行到对象池（上限 16 行，防止超长逻辑行长期占内存）。
    for row in group.drain(..) {
        if scratch.pool.len() < 16 {
            scratch.pool.push(row);
        }
    }

    let first = items.len();
    let use_scratch = emit_lines && cursor_offset.is_none();
    let mut owned_row;
    let row: &mut Row = if use_scratch {
        scratch.out_row.reset(cols, Color::Default);
        &mut scratch.out_row
    } else {
        owned_row = Row::new(cols, Color::Default);
        &mut owned_row
    };
    let mut col: usize = 0;
    let mut out_cursor = None;

    for (k, (cell, extra)) in cells.drain(..).enumerate() {
        if cell.attrs.has(SPACER) {
            if cursor_offset == Some(k) {
                out_cursor = Some((items.len() - first, col.saturating_sub(1)));
            }
            continue;
        }
        let width = if cell.attrs.has(WIDE) { 2 } else { 1 };
        if width > cols {
            if cursor_offset == Some(k) {
                out_cursor = Some((items.len() - first, col.min(cols)));
            }
            continue;
        }
        if col + width > cols {
            if col < cols {
                row.cells[col] = Cell {
                    attrs: Attrs(Attrs::FILLER),
                    ..Cell::blank(Color::Default)
                };
            }
            row.wrapped = true;
            if use_scratch {
                items.push(Item::Line(row.to_line()));
                row.reset(cols, Color::Default);
            } else {
                items.push(Item::Row(std::mem::replace(
                    row,
                    Row::new(cols, Color::Default),
                )));
            }
            col = 0;
        }
        if cursor_offset == Some(k) {
            out_cursor = Some((items.len() - first, col));
        }
        let mut cell = cell;
        if let Some(extra) = extra {
            row.extras.push(extra);
            cell.extra = row.extras.len() as u16;
        }
        row.cells[col] = cell;
        if width == 2 {
            row.cells[col + 1] = Cell {
                ch: ' ',
                attrs: Attrs((cell.attrs.0 & !WIDE) | SPACER),
                extra: 0,
                ..cell
            };
        }
        col += width;
    }
    if cursor_offset.is_some() && out_cursor.is_none() {
        // 光标在逻辑行的末尾。
        if col >= cols && !pending {
            row.wrapped = true;
            items.push(Item::Row(std::mem::replace(
                row,
                Row::new(cols, Color::Default),
            )));
            col = 0;
        }
        out_cursor = Some((items.len() - first, col.min(cols)));
    }
    if continues {
        row.wrapped = true;
        // 此行只放回回滚缓冲，保留实际内容，复制时可与下一行直接拼接。
        row.cells.truncate(col);
    }
    if use_scratch {
        items.push(Item::Line(row.to_line()));
    } else {
        items.push(Item::Row(std::mem::replace(
            row,
            Row::new(0, Color::Default),
        )));
    }

    match items.get_mut(first) {
        Some(Item::Row(head)) => head.marks = marks,
        Some(Item::Line(head)) => head.marks = marks,
        None => {}
    }
    if let Some((r, c)) = out_cursor {
        *cursor_at = Some((first + r, c));
    }
}

#[cfg(test)]
pub(super) fn compare_plain_and_row(
    lines: Vec<(Line, usize)>,
    cols: usize,
    continues: bool,
) -> (Vec<Line>, Vec<Line>) {
    let mut fast_items = Vec::new();
    let mut plain = lines.clone();
    let mut buf = String::new();
    let mut runs = Vec::new();
    flush_plain(
        &mut plain,
        cols,
        &mut fast_items,
        continues,
        &mut buf,
        &mut runs,
    );
    let fast: Vec<Line> = fast_items
        .into_iter()
        .map(|item| match item {
            Item::Line(l) => l,
            Item::Row(r) => r.to_line(),
        })
        .collect();

    let mut slow_items = Vec::new();
    let mut group: Vec<Row> = lines
        .into_iter()
        .map(|(l, w)| Row::from_line(&l, w))
        .collect();
    let mut gc = None;
    let mut ca = None;
    let mut scratch = Scratch::new(cols);
    flush(
        &mut group,
        &mut gc,
        false,
        cols,
        &mut slow_items,
        &mut ca,
        continues,
        true,
        &mut scratch,
    );
    let slow: Vec<Line> = slow_items
        .into_iter()
        .map(|item| match item {
            Item::Line(l) => l,
            Item::Row(r) => r.to_line(),
        })
        .collect();
    (fast, slow)
}
