//! 文件识别、预览能力、持久化键和显示数据。与解析实现和编辑器均无关。
use inlay_modules::{Builtin, DocumentProvider};
use std::path::Path;
pub mod image;
pub mod media;
pub mod presentation;
pub mod table;

/// `path` 是否是以分隔符分列的文本（csv、tsv）。
///
/// 这类文件按文本打开，可以切换到表格预览。
pub fn is_delimited(path: &Path) -> bool {
    extension(path).is_some_and(|e| matches!(e.as_str(), "csv" | "tsv" | "tab"))
}

/// 是否按扩展名识别为可直接预览的图片。
///
/// SVG 是文本，仍按文本打开，见 [`is_svg`]。
pub fn is_image(path: &Path) -> bool {
    format_of(path).is_some()
}

/// 是否为 SVG 文件（按扩展名判断）；SVG 按文本打开，可切换到预览。
pub fn is_svg(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

/// 按文件名识别图片格式。
pub fn format_of(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" | "apng" => "PNG",
        "jpg" | "jpeg" | "jpe" | "jfif" => "JPEG",
        "gif" => "GIF",
        "webp" => "WebP",
        "bmp" | "dib" => "BMP",
        "ico" => "ICO",
        "cur" => "CUR",
        _ => return None,
    })
}

/// 当前平台能否预览 PDF：macOS 与 Windows 能，其他平台不能。
pub fn pdf_supported() -> bool {
    cfg!(any(target_os = "macos", windows))
}

/// `path` 是否是 PDF 文件（按扩展名判断）。
pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// `path` 是否是 docx 文字文档（按扩展名判断，含启用宏的 docm 和模板 dotx、dotm）。
pub fn is_docx(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["docx", "docm", "dotx", "dotm"]
            .iter()
            .any(|known| e.eq_ignore_ascii_case(known))
    })
}

/// `path` 是否是 EPUB 电子书（按扩展名判断）。
pub fn is_epub(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("epub"))
}

/// `path` 是否是 xlsx 工作簿（按扩展名，不区分大小写）。
///
/// 这类文件以表格打开。
pub fn is_workbook(path: &Path) -> bool {
    extension(path).is_some_and(|e| matches!(e.as_str(), "xlsx" | "xlsm"))
}

/// 小写的扩展名。
pub fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

/// 与文本源文件关联的预览器。顺序对应每种格式独立的首选模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreviewKind {
    /// SVG 的矢量图。
    Svg,
    /// 可编辑的原生 Markdown 预览。
    Markdown,
    /// CSV 和 TSV。
    Table,
    /// LaTeX。
    Latex,
    /// Mermaid 图。
    Mermaid,
    /// Jupyter 笔记本。
    Notebook,
}

/// 文本文件的显示方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewMode {
    /// 原文。
    Source,
    /// 分栏。
    Split,
    /// 预览。
    Preview,
}

/// 预览能从何处取得资源。内嵌模式从不把引用解析为磁盘路径或网址。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourcePolicy {
    /// 仅使用本次解析产生的资源。
    Embedded,
    /// 允许相对路径，网络由用户设置决定。
    Document,
}

/// 一种原生预览格式的静态声明，适用于文本和只有阅读视图的文件。
#[derive(Debug)]
pub struct PreviewDescriptor {
    /// 持有派生数据的模块。
    pub module: Builtin,
    /// 视图可直接编辑原文。
    pub editable: bool,
    /// 能从磁盘分批读取，无需完整的内存快照。
    pub streaming: bool,
    /// 读取未保存备份时先回到源视图，使可恢复的原文可见。
    pub restore_source: bool,
    /// 持久化首选模式的键。
    pub key: &'static str,
    /// 不指定偏好时采用的显示方式。
    pub default_mode: PreviewMode,
    /// 支持的模式，按选择控件中的次序。
    pub modes: &'static [PreviewMode],
    /// 是否使用文档排版。
    pub typeset: bool,
    /// 图片和链接的访问策略。
    pub resources: ResourcePolicy,
}

const TEXT: PreviewDescriptor = PreviewDescriptor {
    module: Builtin::Markdown,
    editable: false,
    streaming: false,
    restore_source: false,
    key: "",
    default_mode: PreviewMode::Source,
    modes: &[
        PreviewMode::Source,
        PreviewMode::Split,
        PreviewMode::Preview,
    ],
    typeset: false,
    resources: ResourcePolicy::Document,
};

const READ_ONLY: PreviewDescriptor = PreviewDescriptor {
    default_mode: PreviewMode::Preview,
    modes: &[PreviewMode::Preview],
    resources: ResourcePolicy::Embedded,
    ..TEXT
};

impl PreviewKind {
    /// 全部可切换模式的格式。
    pub const ALL: [Self; 6] = [
        Self::Svg,
        Self::Markdown,
        Self::Table,
        Self::Latex,
        Self::Mermaid,
        Self::Notebook,
    ];

    /// 各类文件的显示与资源策略。
    pub const fn descriptor(self) -> &'static PreviewDescriptor {
        match self {
            Self::Svg => &PreviewDescriptor {
                module: Builtin::Svg,
                key: "svg",
                ..TEXT
            },
            Self::Markdown => &PreviewDescriptor {
                module: Builtin::Markdown,
                editable: true,
                key: "markdown",
                typeset: true,
                ..TEXT
            },
            Self::Table => &PreviewDescriptor {
                module: Builtin::Table,
                streaming: true,
                key: "table",
                ..TEXT
            },
            Self::Latex => &PreviewDescriptor {
                module: Builtin::Latex,
                key: "latex",
                typeset: true,
                ..TEXT
            },
            Self::Mermaid => &PreviewDescriptor {
                module: Builtin::Mermaid,
                key: "mermaid",
                typeset: true,
                ..TEXT
            },
            Self::Notebook => &PreviewDescriptor {
                module: Builtin::Notebook,
                editable: false,
                streaming: false,
                key: "notebook",
                restore_source: true,
                typeset: true,
                default_mode: PreviewMode::Preview,
                modes: &[PreviewMode::Source, PreviewMode::Preview],
                resources: ResourcePolicy::Embedded,
            },
        }
    }

    /// 是否交由原生文档排版引擎处理。
    pub const fn typeset(self) -> bool {
        self.descriptor().typeset
    }

    /// 由语言和文件名确定。普通 JSON 没有预览，只有 .ipynb 才使用笔记本阅读器。
    pub fn of(language: &str, path: Option<&Path>) -> Option<Self> {
        match language {
            "svg" => Some(Self::Svg),
            "markdown" => Some(Self::Markdown),
            "csv" | "tsv" => Some(Self::Table),
            "latex" => Some(Self::Latex),
            "mermaid" => Some(Self::Mermaid),
            "json"
                if path
                    .and_then(Path::extension)
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("ipynb")) =>
            {
                Some(Self::Notebook)
            }
            _ => None,
        }
    }
}

/// 必须由专用预览器打开的文件，没有文本源代码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePreview {
    /// 位图。
    Image,
    /// 电子表格。
    Workbook,
    /// 文档阅读器。
    Reading(ReadingKind),
    /// PDF 逐页渲染。
    Pdf,
}

/// 交给文档排版引擎的非文本格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingKind {
    /// Word 文档。
    Docx,
    /// EPUB 电子书。
    Epub,
}

impl FilePreview {
    /// 专用阅读视图的声明。关联、激活身份和错误占位标题从这里取得。
    pub const ALL: [Self; 5] = [
        Self::Image,
        Self::Workbook,
        Self::Reading(ReadingKind::Docx),
        Self::Reading(ReadingKind::Epub),
        Self::Pdf,
    ];

    /// 对应的模块和显示策略。
    pub const fn descriptor(self) -> &'static PreviewDescriptor {
        match self {
            Self::Image => &PreviewDescriptor {
                module: Builtin::Image,
                key: "image",
                ..READ_ONLY
            },
            Self::Workbook => &PreviewDescriptor {
                module: Builtin::Table,
                key: "workbook",
                ..READ_ONLY
            },
            Self::Reading(ReadingKind::Docx) => &PreviewDescriptor {
                module: Builtin::Docx,
                key: "docx",
                typeset: true,
                ..READ_ONLY
            },
            Self::Reading(ReadingKind::Epub) => &PreviewDescriptor {
                module: Builtin::Epub,
                key: "epub",
                typeset: true,
                ..READ_ONLY
            },
            Self::Pdf => &PreviewDescriptor {
                module: Builtin::Pdf,
                key: "pdf",
                ..READ_ONLY
            },
        }
    }

    /// 返回当前语言的格式名称。
    pub fn title(self) -> &'static str {
        use inlay_i18n::t;
        match self {
            Self::Image => t!("editor-unsupported-image"),
            Self::Workbook => t!("editor-unsupported-workbook"),
            Self::Reading(ReadingKind::Docx) => t!("editor-unsupported-docx"),
            Self::Reading(ReadingKind::Epub) => t!("editor-unsupported-epub"),
            Self::Pdf => t!("editor-unsupported-pdf"),
        }
    }

    fn matches(self, path: &Path) -> bool {
        match self {
            Self::Image => is_image(path),
            Self::Workbook => is_workbook(path),
            Self::Reading(ReadingKind::Docx) => is_docx(path),
            Self::Reading(ReadingKind::Epub) => is_epub(path),
            Self::Pdf => pdf_supported() && is_pdf(path),
        }
    }
}

/// 选择当前平台支持的专用文档视图，不读取文件。
pub struct FileTypes;

impl DocumentProvider<&Path> for FileTypes {
    type Output = Option<FilePreview>;
    fn provide(&self, path: &Path) -> Self::Output {
        FilePreview::ALL.into_iter().find(|kind| kind.matches(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_preview_has_one_key_and_valid_defaults() {
        let mut keys = std::collections::HashSet::new();
        for (index, kind) in PreviewKind::ALL.into_iter().enumerate() {
            let desc = kind.descriptor();
            assert_eq!(index, kind as usize);
            assert!(keys.insert(desc.key));
            let spec = desc.module.spec();
            assert!(
                spec.capabilities
                    .contains(&inlay_modules::Capability::Preview)
            );
            assert!(
                spec.permissions
                    .contains(&inlay_modules::Permission::Snapshot)
            );
            assert!(desc.modes.contains(&desc.default_mode));
            assert!(desc.modes.contains(&PreviewMode::Source));
        }
        for kind in FilePreview::ALL {
            let desc = kind.descriptor();
            assert!(keys.insert(desc.key));
            assert_eq!(desc.modes, [PreviewMode::Preview]);
            assert_eq!(desc.resources, ResourcePolicy::Embedded);
            assert!(
                desc.module
                    .spec()
                    .capabilities
                    .contains(&inlay_modules::Capability::Preview)
            );
            assert!(
                desc.module
                    .spec()
                    .permissions
                    .contains(&inlay_modules::Permission::Snapshot)
            );
        }
        assert_eq!(
            PreviewKind::of("json", Some(Path::new("x.IPYNB"))),
            Some(PreviewKind::Notebook)
        );
        assert_eq!(PreviewKind::of("json", Some(Path::new("x.json"))), None);
    }
}
