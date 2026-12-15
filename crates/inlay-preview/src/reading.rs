//! 后台阅读请求。所有输入由宿主决定，转换器只接收文档快照。
use crate::{docx, epub, markdown};
use inlay_formats::ReadingKind;
use std::sync::Arc;

/// 预览某一版的文件内容，不保留文件句柄。
pub struct PreviewRequest<'a> {
    /// 文件类型。
    pub kind: ReadingKind,
    /// 对应版本的字节。
    pub bytes: &'a [u8],
}

/// 文档阅读器绘制的内容。
pub struct PreviewResult {
    /// 供选择、查找和绘制的结构化块。
    pub parsed: markdown::Markdown,
    /// 已解包的图片。
    pub media: Vec<(String, Arc<[u8]>)>,
    /// 电子书导航。
    pub contents: Option<Arc<[epub::TocEntry]>>,
}

/// 把受限快照转换为原生阅读内容，无文件访问或 UI 依赖。
pub struct Reader;

impl inlay_modules::PreviewProvider<PreviewRequest<'_>> for Reader {
    type Output = Result<PreviewResult, String>;
    fn provide(&self, request: PreviewRequest<'_>) -> Self::Output {
        match request.kind {
            ReadingKind::Docx => docx::convert(request.bytes).map(|doc| PreviewResult {
                parsed: markdown::parse(&doc.markdown),
                media: doc.media,
                contents: None,
            }),
            ReadingKind::Epub => epub::convert(request.bytes).map(|book| PreviewResult {
                parsed: markdown::parse(&book.markdown),
                media: book.media,
                contents: Some(book.contents.into()),
            }),
        }
    }
}

/// 经本地或远端后端读取有大小上限的文档，再交给纯转换入口。
///
/// # Errors
///
/// 读取或转换失败时返回可显示的原因。
pub fn load(kind: ReadingKind, path: &std::path::Path) -> Result<PreviewResult, String> {
    use inlay_backend::fs;
    let check = |len| {
        if len <= crate::table::MAX_FILE {
            Ok(())
        } else {
            Err(match kind {
                ReadingKind::Docx => inlay_i18n::t!("preview-docx-too-large"),
                ReadingKind::Epub => inlay_i18n::t!("preview-epub-too-large"),
            }
            .to_owned())
        }
    };
    check(fs::metadata(path).map_err(|e| e.to_string())?.len)?;
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    check(bytes.len() as u64)?;
    inlay_modules::PreviewProvider::provide(
        &Reader,
        PreviewRequest {
            kind,
            bytes: &bytes,
        },
    )
}
