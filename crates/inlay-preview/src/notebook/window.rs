//! 视口之外只保留高度前缀；查找、跨窗口选择才收集文字。位置始终按原始单元格和输出编号。
use super::*;

/// 两端各最多保留这么多输入或输出，足够覆盖数屏和快速滚动的提前量。
const AHEAD: usize = 64;

/// 只在排版窗口变化时修正高度，滚动查找使用二分法。
#[derive(Debug, Clone)]
pub struct Geometry {
    tops: Vec<f32>,
}

impl Geometry {
    /// 建立初始的高度估计。此处不解析 Markdown、不解码图片、不生成文字块。
    pub fn new(book: &Notebook, view: &View, cancelled: &impl Fn() -> bool) -> Option<Self> {
        let mut tops = Vec::with_capacity(book.parts.len() + 1);
        let mut top = 0.0;
        tops.push(top);
        for (i, part) in book.parts.iter().enumerate() {
            if cancelled() {
                return None;
            }
            let body = if view.folded.contains(&i) {
                0.0
            } else if part.kind == Kind::Image {
                220.0
            } else {
                let input = book.text[part.value.clone()].as_bytes();
                let lines = input
                    .windows(2)
                    .filter(|pair| *pair == b"\\n")
                    .take(PAGE_LINES)
                    .count();
                let padding = if part.kind == Kind::Markdown {
                    28.0
                } else {
                    64.0
                };
                padding + lines as f32 * 19.0
            };
            top += 36.0 + body;
            tops.push(top);
        }
        Some(Self { tops })
    }

    /// 全部输入和输出数。
    pub fn count(&self) -> usize {
        self.tops.len() - 1
    }

    /// 此位置之前的内容总高度。
    pub fn top(&self, part: usize) -> f32 {
        self.tops[part.min(self.count())]
    }

    /// 估计纵坐标所在的输入或输出。
    pub fn at(&self, y: f32) -> usize {
        self.tops
            .partition_point(|&top| top <= y)
            .saturating_sub(1)
            .min(self.count().saturating_sub(1))
    }

    /// 只对小文档复用常规阅读视图，省去滑动加载。
    pub fn windowed(&self) -> bool {
        self.count() > 2 * AHEAD
    }

    /// 视口即将离开当前范围才准备下一批，避免每帧重新构建。
    pub fn needs(&self, loaded: &Range<usize>, y: f32, screen: f32) -> bool {
        let ahead = screen.clamp(256.0, 1200.0);
        (loaded.start > 0 && y < self.top(loaded.start) + ahead)
            || (loaded.end < self.count() && y + screen + ahead > self.top(loaded.end))
    }

    /// 由位置确定本批范围。控制可见区域之外的源文本大小，超长单元格仍受该单元格自身的分页约束。
    pub fn window(&self, book: &Notebook, view: &View, y: f32) -> Range<usize> {
        if !self.windowed() {
            return 0..self.count();
        }
        // 已展开的大输出可能比整批还大。先给用户所在位置留足空间，
        // 再按字节数限制前后的预取量，不能让前面的长输出挡住跳转目标。
        let cost = |i: usize| {
            let part = &book.parts[i];
            if view.folded.contains(&i) || matches!(part.kind, Kind::Image | Kind::Unsupported) {
                return 0;
            }
            let cap = if part.kind == Kind::Markdown && part.value.len() <= MAX_MARKUP {
                MAX_MARKUP
            } else {
                PAGE_BYTES.saturating_mul(view.pages.get(&i).copied().unwrap_or_default() + 1)
            };
            part.value.len().min(cap)
        };
        let at = self.at(y);
        let mut start = at;
        let mut end = at + 1;
        let mut remaining = BATCH_BYTES.saturating_sub(cost(at));
        let mut before = remaining / 2;
        while start > at.saturating_sub(AHEAD) {
            let extra = cost(start - 1);
            if before <= extra {
                break;
            }
            before -= extra;
            remaining -= extra;
            start -= 1;
        }
        while end < (at + AHEAD).min(self.count()) {
            let extra = cost(end);
            if remaining <= extra {
                break;
            }
            remaining -= extra;
            end += 1;
        }
        start..end
    }

    /// 用已排版的局部坐标校准本批范围，随后部分整体平移，保留已测过的高度。
    pub fn measure(&mut self, part: usize, measured: &[f32]) {
        if measured.len() < 2 || part + measured.len() > self.tops.len() {
            return;
        }
        let end = part + measured.len() - 1;
        let delta = measured[measured.len() - 1] - self.tops[end];
        self.tops[part..=end].copy_from_slice(measured);
        for y in &mut self.tops[end + 1..] {
            *y += delta;
        }
    }
}

/// 主动查找或跨批次复制时才为所有展开部分建立的纯文字索引。
#[derive(Debug)]
pub struct TextIndex {
    text: String,
    starts: Vec<usize>,
}

impl TextIndex {
    /// 每次仅构造当前部分，索引不保留语法块、附件或解码位图。
    pub fn new(book: &Notebook, view: &View) -> Self {
        let mut text = String::new();
        let mut starts = Vec::with_capacity(book.parts.len() + 1);
        let mut chars = 0;
        starts.push(chars);
        for (i, part) in book.parts.iter().enumerate() {
            let from = text.len();
            text.push_str(&book.title(i, view));
            text.push('\n');
            if !view.folded.contains(&i) {
                let value = Value(&book.text[part.value.clone()]);
                match part.kind {
                    Kind::Image => (),
                    Kind::Unsupported => {
                        text.push_str(t!("preview-notebook-unsupported"));
                        text.push('\n');
                    }
                    Kind::Markdown if part.value.len() <= MAX_MARKUP => {
                        let source = multiline(value, usize::MAX, usize::MAX, false).0;
                        plain(&mut text, &markdown::parse(&source).blocks);
                    }
                    _ => {
                        let (value, more) = body(value, part.kind, i, view);
                        text.extend(value.chars().map(|c| if c == '\t' { ' ' } else { c }));
                        text.push('\n');
                        if more {
                            text.push_str(t!("preview-notebook-more"));
                            text.push('\n');
                        }
                    }
                }
            }
            chars += text[from..].chars().count();
            starts.push(chars);
        }
        Self { text, starts }
    }
    /// 全部可查找的文字。
    pub fn text(&self) -> &str {
        &self.text
    }
    /// 原单元格或输出开头的字符位置。
    pub fn start(&self, i: usize) -> usize {
        self.starts[i.min(self.starts.len() - 1)]
    }
    /// 整份文字的字符数。
    pub fn chars(&self) -> usize {
        self.starts[self.starts.len() - 1]
    }
    /// 字符所在的原单元格或输出。
    pub fn part(&self, at: usize) -> usize {
        self.starts
            .partition_point(|&s| s <= at)
            .saturating_sub(1)
            .min(self.starts.len().saturating_sub(2))
    }
}

fn plain(out: &mut String, blocks: &[Block]) {
    for block in blocks {
        match block {
            Block::Paragraph(i) | Block::Heading(_, i) => out.push_str(&i.text),
            Block::Code { text, .. } | Block::Math(text, _) => out.push_str(text),
            Block::Quote(_, nested) | Block::Footnote(_, nested) => plain(out, nested),
            Block::List(_, items) => {
                for item in items {
                    plain(out, &item.blocks);
                }
            }
            Block::Table(_, rows, _) => {
                for item in rows.iter().flatten() {
                    out.push_str(&item.text);
                    out.push('\n');
                }
            }
            Block::Details {
                summary,
                open,
                blocks,
            } => {
                out.push_str(&summary.text);
                if *open {
                    out.push('\n');
                    plain(out, blocks);
                }
            }
            Block::Media { .. } => out.push_str(t!("preview-notebook-unsupported")),
            Block::Rule(_) => {}
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    }
}

pub(super) fn body(value: Value<'_>, kind: Kind, i: usize, view: &View) -> (String, bool) {
    let pages = view.pages.get(&i).copied().unwrap_or_default() + 1;
    let (mut text, more) = multiline(
        value,
        PAGE_LINES.saturating_mul(pages),
        PAGE_BYTES.saturating_mul(pages),
        kind == Kind::Error,
    );
    if kind == Kind::Error {
        text = strip_color(&text);
    }
    if text.ends_with('\n') {
        text.pop();
    }
    (text, more)
}
