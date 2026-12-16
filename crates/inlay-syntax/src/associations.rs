//! 用户明确启用的语言扩展提供词法着色和有限的编辑规则，运行、格式化与服务授权仍按内置语言。
//! 一份绑定表供同一事件线程的所有窗口使用，替换时旧表随最后一个文档释放。

use super::{Highlighter, Language, LanguageRegistry};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 按完整文件名和扩展名索引的声明式语法。
#[derive(Debug, Default)]
pub struct Associations {
    registry: LanguageRegistry,
    files: BTreeMap<String, (String, Arc<Editing>)>,
    extensions: BTreeMap<String, (String, Arc<Editing>)>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Arc<Associations>>> = const { RefCell::new(None) };
}

impl Associations {
    /// 注册语法并建立文件名索引，后注册的声明优先使用。
    ///
    /// # Errors
    ///
    /// 解析失败、超过注册容量或无效的语言定义。
    pub fn register(&mut self, def: &super::runtime::SyntaxDefinition) -> Result<(), String> {
        let id = self.registry.register_definition(def.clone())?;
        self.files.retain(|_, (registered, _)| *registered != id);
        self.extensions
            .retain(|_, (registered, _)| *registered != id);
        let entry = (id, Arc::new(Editing::new(def)));
        for name in &def.files {
            self.files.insert(name.clone(), entry.clone());
        }
        for ext in &def.extensions {
            self.extensions
                .insert(ext.to_ascii_lowercase(), entry.clone());
        }
        Ok(())
    }

    /// 文档是否仍指向当前这份动态注册表。
    pub fn owns(&self, target: &Highlighter) -> bool {
        target
            .runtime
            .as_ref()
            .is_some_and(|r| r.editing.is_some() && r.registry.same_as(&self.registry))
    }

    /// 该文件是否有可用的声明语法。
    pub fn matches(&self, name: &str) -> bool {
        self.lookup(name).is_some()
    }

    fn lookup(&self, name: &str) -> Option<&(String, Arc<Editing>)> {
        let ext = name.rsplit_once('.').map(|(_, s)| s.to_ascii_lowercase());
        if ext.as_deref().is_some_and(super::lang::has_user_language) {
            return None;
        }
        self.files
            .get(name)
            .or_else(|| self.extensions.get(ext.as_deref()?))
    }

    /// 原子替换当前事件线程的关联表。已打开的文档由宿主重新识别。
    pub fn install(associations: Option<Arc<Self>>) {
        ACTIVE.with_borrow_mut(|slot| *slot = associations);
    }
}

impl Highlighter {
    /// 按文件名挑选扩展语法。用户设置中指定的语言优先于扩展。
    pub fn for_file(name: &str, language: &'static Language) -> Option<Self> {
        ACTIVE.with_borrow(|slot| {
            let table = slot.as_ref()?;
            let (id, editing) = table.lookup(name)?;
            let mut h = Self::with_runtime(language, table.registry.clone(), id);
            h.runtime.as_mut()?.editing = Some(editing.clone());
            Some(h)
        })
    }

    /// 用户扩展提供的高亮规则名称。手工选择内置语言时为 None。
    pub fn syntax_name(&self) -> Option<&str> {
        Some(&self.runtime.as_ref()?.editing.as_ref()?.title)
    }
}

/// 一个映射表中的所有扩展名、完整文件名和已打开文档共用。
#[derive(Debug)]
pub(super) struct Editing {
    title: String,
    indent: Option<String>,
    after: Option<Vec<char>>,
    tag_indent: bool,
    line: Option<String>,
    block: Option<(String, String)>,
}

impl Editing {
    fn new(def: &super::runtime::SyntaxDefinition) -> Self {
        let line = def.line_comments.first().map(|marker| {
            let mut prefix = marker.clone();
            if !marker.ends_with(' ') {
                prefix.push(' ');
            }
            prefix
        });
        Self {
            title: def.name.clone(),
            indent: def.editing.indent_unit.clone(),
            after: def
                .editing
                .indent_after
                .as_deref()
                .map(|s| s.chars().collect()),
            tag_indent: def.editing.tag_indent,
            line,
            block: def.block_comments.first().cloned(),
        }
    }
}

/// 可由语言扩展提供的纯文本编辑规则。命令执行和格式化工具不能通过它获得语言身份。
#[derive(Clone, Copy, Debug)]
pub struct EditingRules<'a> {
    /// 回车时在行尾触发缩进的字符。
    pub indent_after: &'a [char],
    /// 是否在开始标签后增加缩进。
    pub tag_indent: bool,
    /// 单行注释前缀。
    pub line_comment: Option<&'a str>,
    /// 块注释界定符。
    pub block_comment: Option<(&'a str, &'a str)>,
}

impl Highlighter {
    fn editing(&self) -> Option<&Editing> {
        self.runtime.as_ref()?.editing.as_deref()
    }

    /// 语言的默认缩进。文档、项目中的显式设置由调用方优先应用。
    pub fn indent_unit(&self) -> &str {
        self.editing()
            .and_then(|e| e.indent.as_deref())
            .unwrap_or(self.language().indent_unit)
    }

    /// 为当前注释上下文提供编辑参数。没有扩展规则时保留语言及内嵌代码的默认值。
    pub fn editing_rules(&self, code: &'static Language) -> EditingRules<'_> {
        let language = self.language();
        let options = self.editing();
        let (line_comment, block_comment) = match options {
            Some(e) if e.line.is_some() || e.block.is_some() => (
                e.line.as_deref(),
                e.block.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
            ),
            _ => (code.comment_prefix(), code.block_comments.first().copied()),
        };
        EditingRules {
            indent_after: options
                .and_then(|e| e.after.as_deref())
                .unwrap_or(language.indent_after),
            tag_indent: language.tag_indent || options.is_some_and(|e| e.tag_indent),
            line_comment,
            block_comment,
        }
    }
}
