//! 文件名和声明判断由行号栏与测试发现共用。绘制只读可见行，不访问文件系统。

use super::*;
use inlay_editor::{Document, DocumentId};
use std::path::Path;

#[derive(Clone, Copy)]
pub(crate) struct TestHit {
    pub(crate) doc: DocumentId,
    pub(crate) revision: u64,
    pub(crate) rect: Rect,
    pub(crate) line: usize,
}

pub(in crate::app) fn test_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.ends_with(".rs")
                || name.ends_with("_test.go")
                || name.ends_with("_test.py")
                || (name.starts_with("test") && name.ends_with(".py"))
        })
}

/// 消费一行开头的 Rust 属性，保留同行的函数声明。
pub(in crate::app) fn rust_attributes(text: &str) -> (bool, &str) {
    let mut rest = text.trim_start();
    let mut test = false;
    while let Some((attribute, body)) = rest.strip_prefix("#[").and_then(|s| s.split_once(']')) {
        let name = attribute.split('(').next().unwrap_or_default().trim();
        test |= name == "test" || name.ends_with("::test");
        rest = body.trim_start();
    }
    (test, rest)
}

/// 返回此行声明的测试名称，不包含容器路径。
pub(in crate::app) fn test_declaration<'a>(
    path: &Path,
    text: &'a str,
    rust_test_attr_on_previous: bool,
) -> Option<&'a str> {
    let file = path.file_name()?.to_str()?;
    let s = text.trim_start();
    let name = |s: &'a str| {
        s.split(|c: char| c != '_' && !c.is_alphanumeric())
            .next()
            .filter(|s| !s.is_empty())
    };
    if file.ends_with(".rs") {
        let (test, rest) = rust_attributes(s);
        if !test && !rust_test_attr_on_previous {
            return None;
        }
        let rest = rest
            .strip_prefix("pub ")
            .or_else(|| rest.strip_prefix("pub(")?.split_once(')').map(|(_, s)| s))
            .unwrap_or(rest)
            .trim_start();
        let rest = rest.strip_prefix("async ").unwrap_or(rest).trim_start();
        rest.strip_prefix("fn ")
            .and_then(|rest| name(rest.trim_start()))
    } else if file.ends_with("_test.go") {
        s.strip_prefix("func ")
            .and_then(|rest| name(rest.trim_start()))
            .filter(|n| {
                n.starts_with("Test")
                    && *n != "TestMain"
                    && !n.chars().nth(4).is_some_and(char::is_lowercase)
            })
    } else if file.ends_with("_test.py") || (file.starts_with("test") && file.ends_with(".py")) {
        s.strip_prefix("async ")
            .unwrap_or(s)
            .strip_prefix("def ")
            .and_then(|rest| name(rest.trim_start()))
            .filter(|n| n.starts_with("test"))
    } else {
        None
    }
}

pub(crate) fn is_test(doc: &Document, line: usize, text: &str) -> bool {
    let Some(path) = doc.path.as_deref() else {
        return false;
    };
    if test_declaration(path, text, false).is_some() {
        return true;
    }
    if path.extension().is_none_or(|ext| ext != "rs")
        || test_declaration(path, text, true).is_none()
    {
        return false;
    }
    // 仅在候选 fn 行回看相邻属性和注释，不遍历整份文档。
    for at in (line.saturating_sub(16)..line).rev() {
        let source = doc.text().line_prefix(at, 1024);
        let raw = source.slice().to_string();
        let (test, rest) = rust_attributes(&raw);
        if test {
            return rest.is_empty() || rest.starts_with("//");
        }
        if !rest.is_empty() && !rest.starts_with("//") {
            break;
        }
    }
    false
}

impl App {
    pub(crate) fn gutter_marks(&self, doc: Option<&Document>) -> GutterMarks {
        let mut marks = GutterMarks::new(doc);
        if self.terminal_enabled()
            && let Some(path) = doc
                .filter(|doc| !doc.is_large())
                .and_then(|doc| doc.path.as_deref())
            && !inlay_backend::is_remote(path)
            && test_file(path)
            && self
                .editor
                .workspace
                .as_ref()
                .is_some_and(|workspace| workspace.folder_of(path).is_some())
        {
            marks.test_x = Some(marks.width);
            marks.width += GutterMarks::MARK_WIDTH;
        }
        marks
    }

    pub(crate) fn test_button_at(&self, x: f32, y: f32) -> Option<TestHit> {
        let doc = self.editor.active()?;
        if !self.line_numbers_shown() || !self.terminal_enabled() {
            return None;
        }
        self.hits.tests.iter().copied().find(|hit| {
            hit.doc == doc.id && hit.revision == doc.revision && hit.rect.contains(x, y)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declaration_names_and_attributes_are_not_command_strings() {
        assert_eq!(
            test_declaration(Path::new("src/lib.rs"), "#[test] fn ok() {}", false),
            Some("ok")
        );
        assert_eq!(
            test_declaration(
                Path::new("src/lib.rs"),
                "#[tokio::test(flavor=\"current_thread\")] async fn load() {}",
                false
            ),
            Some("load")
        );
        assert_eq!(
            test_declaration(Path::new("src/lib.rs"), "fn ok() {}", false),
            None
        );
        assert_eq!(
            test_declaration(Path::new("src/lib.rs"), "// fn wrong()", true),
            None
        );
        assert_eq!(
            test_declaration(
                Path::new("x_test.go"),
                "func TestRead(t *testing.T) {}",
                false
            ),
            Some("TestRead")
        );
        assert_eq!(
            test_declaration(
                Path::new("x_test.go"),
                "func TestMain(m *testing.M) {}",
                false
            ),
            None
        );
        assert_eq!(
            test_declaration(Path::new("x_test.go"), "func Testify() {}", false),
            None
        );
        assert_eq!(
            test_declaration(Path::new("test_load.py"), "async def test_read():", false),
            Some("test_read")
        );
        assert_eq!(
            test_declaration(Path::new("load_test.py"), "def test_read():", false),
            Some("test_read")
        );
        assert_eq!(
            test_declaration(Path::new("load.py"), "def test_read():", false),
            None
        );
    }
}
