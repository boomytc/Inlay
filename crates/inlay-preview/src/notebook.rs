//! Jupyter v4 的只读文档。校验整个缓冲区后只记录单元格、输出和附件的字节范围。
//! 每个 Markdown 单元格独立解析，代码和输出直接构造文字块，不能产生可执行的标记。
use crate::markdown::{self, Block, Image, Inline, Markdown, Run, Style};
use inlay_i18n::t;
use inlay_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

mod window;
pub use window::{Geometry, TextIndex};

/// 单次展开的文本行数上限。
pub const PAGE_LINES: usize = 200;
/// 单次展开的文本字节上限。
pub const PAGE_BYTES: usize = 64 * 1024;
/// 视图只索引有限数量的内容块，以限制极小单元格与空输出放大内存的倍数。
const MAX_PARTS: usize = 16_384;
/// 读取 Markdown 标记的最大字节数，超出时作为分页原文显示。
const MAX_MARKUP: usize = 256 * 1024;
/// 单批渲染的总字节预算。用户可以继续加载。
const BATCH_BYTES: usize = 2 * 1024 * 1024;
/// 只由阅读器生成。笔记本原有超链接先按允许的协议过滤。
pub const CONTROL: &str = "\u{1}notebook:";

/// 原始输入或保存结果的语义类型，不依赖绘制方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// 排版后的正文。
    Markdown,
    /// 源代码输入。
    Code,
    /// 原文输入。
    Raw,
    /// 文本结果或日志。
    Text,
    /// 错误输出。
    Error,
    /// 内嵌的栅格结果。
    Image,
    /// 缺少安全的替代内容。
    Unsupported,
}

/// 文件中的静态输出与输入代码的关系。阅读器不执行单元格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputState {
    /// 来自文件，执行时的实际输入未知。
    Saved,
    /// 预览过相同的输出，但本次预览时输入已经改变。
    PossiblyStale,
}

/// 每个有输出的单元格只保留两枚指纹，不持有 JSON、图片或上一次的渲染结果。
#[derive(Default, Debug)]
pub struct OutputHistory(HashMap<u64, u64>);

fn fingerprint(value: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// 本批阅读块与单元格的对应关系。控件独立于可选取的正文和代码。
#[derive(Debug)]
pub struct Cell {
    /// 属于本单元格的顶层块范围，收起时有一个空块。
    pub blocks: Range<usize>,
    /// 对应的折叠操作编号。
    pub toggle: usize,
    /// 输入或结果类型。
    pub kind: Kind,
    /// 文件中已保存的执行编号。
    pub count: Option<u64>,
    /// 仅有输出的代码输入块携带此标识，供宿主在代码下方绘制。
    pub outputs: Option<OutputState>,
    /// 仅展开状态影响排版，无须从显示内容中反推状态。
    pub folded: bool,
}

#[derive(Debug)]
struct Part {
    kind: Kind,
    outputs: Option<OutputState>,
    count: Option<u64>,
    range: Range<usize>,
    value: Range<usize>,
    attachments: BTreeMap<String, Range<usize>>,
}

/// 不持有 Python、文件或网络对象的只读索引。
#[derive(Debug)]
pub struct Notebook {
    text: Arc<String>,
    language: String,
    parts: Vec<Part>,
    history: Arc<OutputHistory>,
}

/// 只应用到当前预览的变更。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// 切换单个输入、Markdown、原文或输出。
    Toggle(usize),
    /// 继续显示某个长文本。
    More(usize),
    /// 继续显示后续单元格。
    Continue,
}

/// 从视图重建阅读块所需的最小状态。
#[derive(Debug, Default, Clone)]
pub struct View {
    folded: HashSet<usize>,
    pages: HashMap<usize, usize>,
    extra: usize,
}

impl View {
    /// 响应宿主传来的操作。
    pub fn apply(&mut self, action: Action) {
        match action {
            Action::Toggle(i) => {
                if !self.folded.remove(&i) {
                    self.folded.insert(i);
                }
            }
            Action::More(i) => {
                *self.pages.entry(i).or_default() += 1;
            }
            Action::Continue => self.extra = self.extra.saturating_add(BATCH_BYTES),
        }
    }
}

/// 正文中引用的内嵌图片。取得引用时不解码图片。
#[derive(Debug, Clone)]
pub struct Attachment {
    /// 文件头中的排版尺寸，不解码像素。
    pub dimensions: Option<(u32, u32)>,
    text: Arc<String>,
    value: Range<usize>,
}

impl Attachment {
    fn new(text: Arc<String>, value: Range<usize>) -> Self {
        let mut asset = Self {
            text,
            value,
            dimensions: None,
        };
        // PNG 的尺寸位于前 24 个字节，JPEG 的尺寸通常也在前几 KiB。
        let input = asset.text[asset.value.clone()].strip_prefix('"');
        let prefix = input
            .and_then(|raw| raw.get(..raw.len().min(4096)))
            .map(|raw| raw.strip_suffix('"').unwrap_or(raw))
            .and_then(crate::base64::base64);
        asset.dimensions = prefix
            .as_deref()
            .and_then(crate::image::attachment_size)
            .or_else(|| crate::image::attachment_size(&asset.bytes()?));
        asset
    }

    /// 获得内嵌的 PNG、JPEG 内容，非法内容不回退到外部读取。
    pub fn bytes(&self) -> Option<Vec<u8>> {
        let encoded = multiline(
            Value(self.text.get(self.value.clone())?),
            usize::MAX,
            usize::MAX,
            false,
        )
        .0;
        let bytes = crate::base64::base64(&encoded)?;
        (bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xff, 0xd8, 0xff]))
            .then_some(bytes)
    }
}

/// 排版输入和宿主操作。交互来自单独的操作索引，不能从文档正文构造。
#[derive(Debug, Default)]
pub struct Rendered {
    /// 结构化文档块。
    pub parsed: Markdown,
    /// 资源标识只在当前文档内有效。
    pub images: HashMap<String, Attachment>,
    /// 控件序号到预览操作。
    pub actions: Vec<Action>,
    /// 按首块排序，只为实际请求的范围生成。
    pub cells: Vec<Cell>,
}

/// 已校验的 JSON 值原文在快照中的位置。
fn span(text: &str, value: Value<'_>) -> Range<usize> {
    let at = value.0.as_ptr() as usize - text.as_ptr() as usize;
    at..at + value.0.len()
}

fn picture<'a>(data: Value<'a>) -> Option<Value<'a>> {
    data.field("image/png").or_else(|| data.field("image/jpeg"))
}

fn output(text: &str, raw: Value<'_>) -> Part {
    let count = raw.field("execution_count").and_then(Value::number);
    let content = match raw.field("output_type").and_then(Value::string).as_deref() {
        Some("stream") => raw.field("text").map(|v| (Kind::Text, v)),
        Some("error") => raw
            .field("traceback")
            .map(|v| (Kind::Error, v))
            .or_else(|| raw.field("evalue").map(|v| (Kind::Error, v))),
        Some("display_data" | "execute_result") => raw.field("data").and_then(|data| {
            picture(data)
                .map(|v| (Kind::Image, v))
                .or_else(|| data.field("text/plain").map(|v| (Kind::Text, v)))
        }),
        _ => None,
    };
    let (kind, value) = content.unwrap_or((Kind::Unsupported, raw));
    Part {
        kind,
        outputs: None,
        count,
        range: span(text, raw),
        value: span(text, value),
        attachments: BTreeMap::new(),
    }
}

impl Notebook {
    /// 解析并索引笔记本文本，只有根对象的结构错误会导致整个预览失败。
    ///
    /// # Errors
    ///
    /// 无效 JSON、未知版本、缺少必要字段或超过结构预算。
    pub fn parse(text: String) -> Result<Self, String> {
        Self::parse_until(text, &|| false)
    }

    /// 在校验顶层结构、遍历单元格、附件和输出时响应宿主取消。
    ///
    /// # Errors
    /// 输入无效、达到资源上限或宿主已取消。取消时调用方丢弃结果。
    pub fn parse_until(text: String, cancelled: &impl Fn() -> bool) -> Result<Self, String> {
        Self::parse_with_history(text, None, cancelled)
    }

    /// 用于同一文档再次预览时对照输出和代码。
    pub fn output_history(&self) -> Arc<OutputHistory> {
        Arc::clone(&self.history)
    }

    /// 维持输出首次出现时的代码基线，直到输出或执行编号变化。撤销代码修改后提示自然消失。
    ///
    /// # Errors
    /// 解析错误同 [`Self::parse_until`]。
    pub fn parse_with_history(
        text: String,
        previous: Option<&OutputHistory>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        let invalid = || t!("preview-notebook-invalid").to_owned();
        let full = || t!("preview-notebook-limit").to_owned();
        let (mut version, mut metadata, mut cells) = (None, None, None);
        Value::scan(
            text.trim_start_matches('\u{feff}'),
            |key, value| match key.string().as_deref() {
                Some("nbformat") if version.is_none() => version = Some(value),
                Some("metadata") if metadata.is_none() => metadata = Some(value),
                Some("cells") if cells.is_none() => cells = Some(value),
                _ => {}
            },
            cancelled,
        )
        .ok_or_else(invalid)?;
        match version.and_then(Value::number::<u32>) {
            Some(4) => {}
            Some(_) => return Err(t!("preview-notebook-version").to_owned()),
            None => return Err(invalid()),
        }
        let language = metadata
            .and_then(|m| {
                m.field("language_info")
                    .and_then(|l| l.field("name"))
                    .or_else(|| m.field("kernelspec")?.field("language"))
            })
            .and_then(Value::string)
            .filter(|s| {
                s.len() < 40
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-+#_".contains(&b))
            })
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| s != "mermaid")
            .unwrap_or_default();
        let mut parts = Vec::new();
        let mut history = OutputHistory::default();
        let mut entries = 0usize;
        for (ordinal, cell) in cells
            .and_then(Value::array)
            .ok_or_else(invalid)?
            .enumerate()
        {
            if cancelled() {
                return Err(String::new());
            }
            if parts.len() >= MAX_PARTS {
                return Err(full());
            }
            let kind = match cell.field("cell_type").and_then(Value::string).as_deref() {
                Some("markdown") => Kind::Markdown,
                Some("code") => Kind::Code,
                Some(_) => Kind::Raw,
                None => return Err(invalid()),
            };
            let source = cell.field("source").ok_or_else(invalid)?;
            if !source.0.starts_with(['"', '[']) {
                return Err(invalid());
            }
            let mut attachments = BTreeMap::new();
            if kind == Kind::Markdown
                && let Some(items) = cell.field("attachments").and_then(Value::object)
            {
                for (name, data) in items {
                    if cancelled() {
                        return Err(String::new());
                    }
                    entries += 1;
                    if entries > MAX_PARTS {
                        return Err(full());
                    }
                    if let (Some(name), Some(image)) = (name.text(), picture(data)) {
                        attachments.insert(name, span(&text, image));
                    }
                }
            }
            let count = cell.field("execution_count").and_then(Value::number);
            let input = parts.len();
            parts.push(Part {
                kind,
                outputs: None,
                count,
                range: span(&text, cell),
                value: span(&text, source),
                attachments,
            });
            if kind == Kind::Code
                && let Some(raw) = cell.field("outputs")
                && let Some(outputs) = raw.array()
            {
                for out in outputs {
                    if cancelled() {
                        return Err(String::new());
                    }
                    if parts.len() >= MAX_PARTS {
                        return Err(full());
                    }
                    parts.push(output(&text, out));
                }
                if parts.len() > input + 1 {
                    let id = cell.field("id").and_then(Value::string);
                    let key = fingerprint((&id, id.is_none().then_some(ordinal), count, raw.0));
                    let code = fingerprint(source.0);
                    let baseline = previous
                        .and_then(|p| p.0.get(&key))
                        .copied()
                        .unwrap_or(code);
                    history.0.insert(key, baseline);
                    parts[input].outputs = Some(if code == baseline {
                        OutputState::Saved
                    } else {
                        OutputState::PossiblyStale
                    });
                }
            }
        }
        Ok(Self {
            text: Arc::new(text),
            language,
            parts,
            history: Arc::new(history),
        })
    }

    /// 用阅读块对应的原文位置定位其所属部分。
    pub fn part_at(&self, start: usize) -> Option<usize> {
        self.parts
            .binary_search_by_key(&start, |part| part.range.start)
            .ok()
    }

    /// 复制时才解出整个单元格或输出，保留结尾换行。Markdown 内的围栏按独立代码块复制，
    /// 不用 Markdown 单元格的全部文字替换它。
    pub fn copy_block(&self, start: usize, visible: &str) -> Option<String> {
        let i = self.part_at(start)?;
        let part = &self.parts[i];
        if part.kind == Kind::Markdown && part.value.len() <= MAX_MARKUP {
            return Some(visible.to_owned());
        }
        if matches!(part.kind, Kind::Image | Kind::Unsupported) {
            return None;
        }
        let value = Value(&self.text[part.value.clone()]);
        let text = multiline(value, usize::MAX, usize::MAX, part.kind == Kind::Error).0;
        Some(if part.kind == Kind::Error {
            strip_color(&text)
        } else {
            text
        })
    }

    /// 按当前折叠状态产生阅读块。重排共用原有索引，输出只读到本次展开的范围。
    pub fn render(&self, view: &View) -> Rendered {
        self.render_range(view, 0..self.parts.len(), &|| false)
            .unwrap_or_default()
    }

    /// 仅构建视口覆盖的输入、输出和控件。取消时不交付部分视图。
    pub fn render_range(
        &self,
        view: &View,
        parts: Range<usize>,
        cancelled: &impl Fn() -> bool,
    ) -> Option<Rendered> {
        let mut result = Rendered::default();
        result.parsed.len = self.text.len();
        let mut used = 0usize;
        if self.parts.is_empty() {
            result.add(
                Block::Paragraph(label(t!("preview-notebook-empty").to_owned(), false)),
                0..0,
            );
        }
        for i in parts {
            if cancelled() {
                return None;
            }
            let part = self.parts.get(i)?;
            let range = part.range.clone();
            if used >= BATCH_BYTES.saturating_add(view.extra) {
                result.button(
                    t!("preview-notebook-continue").to_owned(),
                    Action::Continue,
                    range,
                );
                break;
            }
            let folded = view.folded.contains(&i);
            let first = result.parsed.blocks.len();
            let toggle = result.actions.len();
            result.actions.push(Action::Toggle(i));
            if !folded {
                let value = Value(&self.text[part.value.clone()]);
                let mut more = false;
                match part.kind {
                    Kind::Markdown if value.0.len() <= MAX_MARKUP => {
                        let source = multiline(value, usize::MAX, usize::MAX, false).0;
                        used += source.len();
                        let mut blocks = markdown::parse(&source).blocks;
                        restrict(&mut blocks, &mut |url| {
                            let name = url.strip_prefix("attachment:")?;
                            let img = part.attachments.get(name)?;
                            Some(result.attach(self, img.clone()))
                        });
                        for block in blocks {
                            result.add(block, range.clone());
                        }
                    }
                    Kind::Image => {
                        let url = result.attach(self, part.value.clone());
                        let mut inline = label(markdown::IMAGE_MARK.to_string(), false);
                        inline.images.push(Image {
                            url,
                            alt: t!("preview-notebook-image").to_owned(),
                            ..Default::default()
                        });
                        result.add(Block::Paragraph(inline), range);
                    }
                    Kind::Unsupported => {
                        result.add(
                            Block::Paragraph(label(
                                t!("preview-notebook-unsupported").to_owned(),
                                false,
                            )),
                            range,
                        );
                    }
                    _ => {
                        let (text, truncated) = window::body(value, part.kind, i, view);
                        more = truncated;
                        used += text.len();
                        let lang = if part.kind == Kind::Code {
                            self.language.clone()
                        } else {
                            String::new()
                        };
                        result.add(
                            Block::Code {
                                lang,
                                text,
                                map: Default::default(),
                            },
                            range,
                        );
                    }
                }
                if more {
                    result.button(
                        t!("preview-notebook-more").to_owned(),
                        Action::More(i),
                        part.range.clone(),
                    );
                }
            }
            if first == result.parsed.blocks.len() {
                result.add(Block::Paragraph(Inline::default()), part.range.clone());
            }
            let blocks = first..result.parsed.blocks.len();
            // 同样的文字可能既是输入又是输出，缓存必须区分排版角色。
            for hash in &mut result.parsed.hashes[blocks.clone()] {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (*hash, part.kind, folded).hash(&mut h);
                *hash = h.finish();
            }
            result.cells.push(Cell {
                blocks,
                toggle,
                kind: part.kind,
                outputs: part.outputs,
                count: part.count,
                folded,
            });
        }
        (!cancelled()).then_some(result)
    }

    /// 代码单元格原始语言标识，缺省为空。
    pub fn language(&self) -> &str {
        &self.language
    }
}

impl Rendered {
    fn add(&mut self, block: Block, range: Range<usize>) {
        self.parsed.hashes.push(markdown::block_hash(&block, None));
        self.parsed.lines.push(self.parsed.lines.len());
        self.parsed.ranges.push(range);
        self.parsed.blocks.push(block);
    }
    fn attach(&mut self, book: &Notebook, value: Range<usize>) -> String {
        let url = format!("embedded-{}.img", value.start);
        self.images
            .entry(url.clone())
            .or_insert_with(|| Attachment::new(book.text.clone(), value));
        url
    }
    fn button(&mut self, title: String, action: Action, range: Range<usize>) {
        let mut inline = label(title, true);
        inline
            .links
            .push(format!("{CONTROL}{}", self.actions.len()));
        self.actions.push(action);
        self.add(Block::Paragraph(inline), range);
    }
}

fn label(text: String, link: bool) -> Inline {
    Inline {
        runs: vec![Run {
            end: text.len(),
            style: Style {
                flags: if link {
                    Style::SMALL | Style::STRONG
                } else {
                    0
                },
                link: u16::from(link),
            },
        }],
        text,
        ..Default::default()
    }
}

/// 允许文档内跳转和用户主动打开的网址。其余链接不交给文件系统或控件分发。
pub fn allowed_link(url: &str) -> bool {
    !url.chars().any(char::is_control)
        && (url.starts_with('#') || url.starts_with("https://") || url.starts_with("http://"))
}

fn restrict(blocks: &mut [Block], attach: &mut impl FnMut(&str) -> Option<String>) {
    fn clean(inline: &mut Inline, attach: &mut impl FnMut(&str) -> Option<String>) {
        for link in &mut inline.links {
            if !allowed_link(link) {
                link.clear();
            }
        }
        for run in &mut inline.runs {
            if run.style.link > 0
                && !inline
                    .links
                    .get(run.style.link as usize - 1)
                    .is_some_and(|s| !s.is_empty())
            {
                run.style.link = 0;
            }
        }
        for image in &mut inline.images {
            image.url = attach(&image.url).unwrap_or_default();
            image.dark = None;
            image.width = None;
            image.height = None;
            image.zoom = None;
        }
    }
    for block in blocks {
        match block {
            Block::Paragraph(i) | Block::Heading(_, i) => clean(i, attach),
            Block::Details {
                summary, blocks, ..
            } => {
                clean(summary, attach);
                restrict(blocks, attach);
            }
            Block::Quote(_, nested) | Block::Footnote(_, nested) => restrict(nested, attach),
            Block::List(_, items) => {
                for item in items {
                    restrict(&mut item.blocks, attach);
                }
            }
            Block::Table(_, rows, _) => {
                for item in rows.iter_mut().flatten() {
                    clean(item, attach);
                }
            }
            Block::Media { .. } => {
                *block =
                    Block::Paragraph(label(t!("preview-notebook-unsupported").to_owned(), false))
            }
            Block::Code { .. } | Block::Math(..) | Block::Rule(_) => {}
        }
    }
}

/// 字符串数组按原样拼接，错误栈帧之间加换行。截断点必须是字符边界。
fn multiline(value: Value<'_>, max_lines: usize, max_bytes: usize, frames: bool) -> (String, bool) {
    let mut out = String::new();
    let mut lines = 0;
    let mut append = |ch: char| {
        if lines == max_lines || out.len() + ch.len_utf8() > max_bytes {
            return false;
        }
        lines += usize::from(ch == '\n');
        out.push(ch);
        true
    };
    let mut truncated = |s: Value<'_>, separator| {
        (separator && !append('\n'))
            || s.string_chars()
                .is_some_and(|mut chars| chars.any(|ch| !append(ch)))
    };
    let truncated = if let Some(items) = value.array() {
        items
            .enumerate()
            .any(|(i, item)| truncated(item, frames && i != 0))
    } else {
        truncated(value, false)
    };
    (out, truncated)
}

fn strip_color(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.next_if_eq(&'[').is_some() {
            chars.find(|c| ('@'..='~').contains(c));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests;
