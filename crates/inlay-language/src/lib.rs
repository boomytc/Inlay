//! 文档增量、坐标转换、诊断和显示提示。与服务器通信、进程和文件系统无关。
use ropey::Rope;
mod position;
pub use position::{Change, Position, PositionEncoding, Range};
/// 一次文档变更要传给服务器的内容。
#[derive(Debug)]
pub enum DocumentChanges {
    /// 按实际编辑顺序排列的增量修改。
    Incremental(Vec<Change>),
    /// 当前版本的全文，由后台线程编码。
    Full(Rope),
}

/// 服务器报告的一条诊断。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// 协议范围。
    pub range: Range,
    /// 服务器给出的级别。
    pub severity: Option<Severity>,
    /// 诊断说明。
    pub message: String,
    /// 诊断来源。
    pub source: Option<String>,
    /// 诊断编号的显示文本。
    pub code: Option<String>,
    /// 服务器附加的标记。
    pub tags: DiagnosticTags,
}

impl Diagnostic {
    /// 客户端用于呈现和统计的级别，服务器未标明级别时按警告处理。
    pub fn effective_severity(&self) -> Severity {
        self.severity.unwrap_or(Severity::Warning)
    }
}

/// 诊断的附加标记，对应协议的 `DiagnosticTag`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiagnosticTags {
    /// 范围内的代码未被使用（协议值 1）。
    pub unnecessary: bool,
    /// 范围内的代码已弃用（协议值 2）。
    pub deprecated: bool,
}

/// 定义或引用所在的位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// 目标文档 URI。
    pub uri: String,
    /// 目标范围。
    pub range: Range,
    /// 跳转后应选中的范围。
    pub selection: Range,
    /// 定义链接的来源范围。
    pub origin: Option<Range>,
}

/// 响应中的普通文本或带标记的文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Markup {
    /// 文本格式。
    pub kind: MarkupKind,
    /// 原文。
    pub value: String,
}

/// 替换一个协议范围的修改。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    /// 要替换的范围。
    pub range: Range,
    /// 替换文字。
    pub new_text: String,
}

/// 诊断级别，从重到轻排序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// 错误。
    Error,
    /// 警告。
    Warning,
    /// 信息。
    Information,
    /// 提示。
    Hint,
}

/// 文本格式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkupKind {
    /// 纯文本。
    PlainText,
    /// Markdown。
    Markdown,
    /// 指定语言的源码。
    Code(String),
}

/// 服务器允许的文档变更通知。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncKind {
    /// 不发送变更通知。
    None,
    /// 每次发送全文。
    Full,
    /// 按顺序发送编辑范围。
    Incremental,
}

/// 内联提示的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlayKind {
    /// 类型，例如变量名之后的 `: i32`。
    Type,
    /// 参数名，例如实参之前的 `count:`。
    Parameter,
}

/// 显示在代码中某个位置的一段提示，不属于文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    /// 提示所在的位置：提示显示在该位置的字符之前。
    pub position: Position,
    /// 依次显示的各部分；服务器给出字符串时只有一部分。
    pub label: Vec<InlayLabel>,
    /// 类别；服务器未给出时为 `None`。
    pub kind: Option<InlayKind>,
    /// 是否在提示之前留出间隔。
    pub padding_left: bool,
    /// 是否在提示之后留出间隔。
    pub padding_right: bool,
    /// 悬停时显示的说明。
    pub tooltip: Option<Markup>,
    /// 接受提示时插入文本的修改，例如把类型写进代码；为空时不能接受。
    pub text_edits: Vec<TextEdit>,
    /// 供 `inlayHint/resolve` 原样发回的提示原文；服务器未附带 `data` 时为 `None`，无需获取详情。
    pub original: Option<String>,
}

/// 内联提示的一部分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayLabel {
    /// 显示的文字。
    pub value: String,
    /// 悬停在这一部分上时显示的说明。
    pub tooltip: Option<Markup>,
    /// 这一部分所指的位置，例如类型的定义。
    pub location: Option<Location>,
}

impl InlayHint {
    /// 创建位于 `position`、只有文字 `label` 的提示，没有类别、间隔、说明和修改。
    pub fn new(position: Position, label: String) -> Self {
        Self {
            position,
            label: vec![InlayLabel {
                value: label,
                tooltip: None,
                location: None,
            }],
            kind: None,
            padding_left: false,
            padding_right: false,
            tooltip: None,
            text_edits: Vec::new(),
            original: None,
        }
    }

    /// 返回提示的完整文字。
    pub fn text(&self) -> String {
        self.label.iter().map(|part| part.value.as_str()).collect()
    }

    /// 是否可以向服务器获取说明或位置等详情。
    pub fn resolvable(&self) -> bool {
        self.original.is_some()
    }
}
