//! 用户明确启用的语言扩展只替换词法着色。编辑、运行与格式化仍使用内置语言的元数据。
//! 一份绑定表供同一事件线程的所有窗口使用，替换时旧表随最后一个文档释放。

use super::{Highlighter, Language, LanguageRegistry};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 按完整文件名和扩展名索引的声明式语法。
#[derive(Debug, Default)]
pub struct Associations {
    registry: LanguageRegistry,
    files: BTreeMap<String, (String, Arc<str>)>,
    extensions: BTreeMap<String, (String, Arc<str>)>,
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
        let entry = (id, Arc::from(def.name.as_str()));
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
            .is_some_and(|r| r.title.is_some() && r.registry.same_as(&self.registry))
    }

    /// 该文件是否有可用的声明语法。
    pub fn matches(&self, name: &str) -> bool {
        self.lookup(name).is_some()
    }

    fn lookup(&self, name: &str) -> Option<&(String, Arc<str>)> {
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
            let (id, title) = table.lookup(name)?;
            let mut h = Self::with_runtime(language, table.registry.clone(), id);
            h.runtime.as_mut()?.title = Some(title.clone());
            Some(h)
        })
    }

    /// 用户扩展提供的高亮规则名称。手工选择内置语言时为 None。
    pub fn syntax_name(&self) -> Option<&str> {
        self.runtime.as_ref()?.title.as_deref()
    }
}
