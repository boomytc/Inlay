//! 状态栏与顶部路径导航栏（面包屑）：状态栏右侧的可点击项（缩进、行尾、编码、分支、终端开关）
//! 以及顶部路径导航栏的目录/符号菜单与后台符号缓存。

use super::*;

pub(super) mod breadcrumb;
pub(crate) mod language_picker;
pub(super) mod motion;
pub(super) mod status_bar;
pub(super) mod words;

pub use breadcrumb::BreadcrumbTarget;
pub(crate) use status_bar::install_extension_languages;

/// 状态栏与路径导航栏的界面状态：临时消息及其期限、内容切换过渡、后台目录列表和符号缓存。
#[derive(Default)]
pub struct StatusState {
    /// 状态栏上的临时消息。
    pub(crate) message: Option<String>,
    pub(in crate::app) until: Option<Instant>,
    /// 状态栏右侧各项的过渡状态。
    pub(crate) motion: StatusMotion,
    /// Markdown 文档的字数。
    pub(crate) words: words::Words,
    /// 后台为目录菜单读好的目录及其菜单项。
    pub(in crate::app) folders: breadcrumb::Listed,
    /// 等目录读好后要弹出的系统目录菜单。
    #[cfg(target_os = "macos")]
    pub(in crate::app) crumb: Option<breadcrumb::PendingMenu>,
    /// 顶部路径导航栏的后台符号缓存（按文档独立缓存，不依赖侧栏大纲打开）。
    pub(in crate::app) symbols: breadcrumb::BreadcrumbSymbols,
}
