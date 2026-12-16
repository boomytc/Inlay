//! 能力声明和身份。只包含值类型，应用持有业务实现与授权。
use std::borrow::Cow;

/// 内置名称借用静态字符串，扩展名称来自本机清单。
#[derive(Debug, Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct ModuleId(Cow<'static, str>);

impl ModuleId {
    /// 检查外部名称。拒绝内置命名空间和空段。
    pub fn extension(s: &str) -> Option<Self> {
        let slug = |part: &str| {
            part.starts_with(|c: char| c.is_ascii_lowercase())
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        let (publisher, name) = s.split_once('.')?;
        (publisher != "inlay" && slug(publisher) && slug(name)).then(|| Self(Cow::Owned(s.into())))
    }
    /// 持久化的稳定名称。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 描述一组可穷举的类别。
macro_rules! categories {
    ($doc:literal,$name:ident,$($v:ident),+) => {
        #[doc=$doc]
        #[derive(Clone,Copy,Debug,Eq,PartialEq,Hash)]
        pub enum $name { $(#[doc=stringify!($v)] $v,)+ }
    }
}
categories!("模块来源。", Origin, Builtin, Official, User, Extension);
categories!(
    "实现运行的位置。",
    Execution,
    Native,
    LocalProcess,
    RemoteProcess,
    Data
);
categories!(
    "交付方式，与执行位置无关。",
    Distribution,
    Bundled,
    OnDemand,
    Environment,
    Folder
);
categories!(
    "模块可以提供的能力。",
    Capability,
    Preview,
    Language,
    Command,
    Tool,
    Service,
    Theme,
    Icon,
    Keymap,
    Panel,
    Document
);
categories!(
    "首次使用的触发方式。",
    Activation,
    Startup,
    Visible,
    Language,
    Command,
    Workspace,
    Enabled
);
categories!(
    "可以向宿主申请的操作上限，不代替运行时的项目授权。",
    Permission,
    Resource,
    Snapshot,
    File,
    Network,
    Process,
    Terminal,
    Edit
);
categories!("能独立开关的模块。", Module, Git, Terminal, Remote, Lsp);

/// 当前生效的用户级开关，各来源使用相同的缺省状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modules {
    /// Git 仓库操作。
    pub git: bool,
    /// 集成终端。
    pub terminal: bool,
    /// 远端工作区。
    pub remote: bool,
    /// 语言服务。
    pub lsp: bool,
}
impl Modules {
    /// 是否允许激活可选模块。
    pub fn enabled(self, key: Module) -> bool {
        match key {
            Module::Git => self.git,
            Module::Terminal => self.terminal,
            Module::Remote => self.remote,
            Module::Lsp => self.lsp,
        }
    }
    /// 按声明顺序只发出实际变化的开关。
    pub fn changes(self, next: Self) -> impl Iterator<Item = (Module, bool)> {
        Module::ALL
            .into_iter()
            .filter(move |&m| self.enabled(m) != next.enabled(m))
            .map(move |m| (m, next.enabled(m)))
    }
}
impl Module {
    /// 菜单状态和启停顺序。
    pub const ALL: [Self; 4] = [Self::Git, Self::Terminal, Self::Remote, Self::Lsp];
    /// 功能开关对应的模块。
    pub const fn builtin(self) -> Builtin {
        match self {
            Self::Git => Builtin::Git,
            Self::Terminal => Builtin::Terminal,
            Self::Remote => Builtin::Remote,
            Self::Lsp => Builtin::Lsp,
        }
    }
}

/// 同一应用中的实例键，文档号仅在所属窗口内唯一。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Scope {
    /// 应用及所有窗口。
    Application,
    /// 窗口。
    Window(u64),
    /// 工作区使用者。
    Workspace(u64),
    /// 窗口、文档。
    Document(u64, u64),
    /// 一次性任务。
    Task(u64),
}

/// 静态描述和已验证的扩展清单共用的能力上限。
#[derive(Debug, Clone)]
pub struct ModuleSpec {
    /// 身份。
    pub id: ModuleId,
    /// 实现来源。
    pub origin: Origin,
    /// 执行位置。
    pub execution: Execution,
    /// 安装来源。
    pub distribution: Distribution,
    /// 首次使用。
    pub activation: Activation,
    /// 对外能力。
    pub capabilities: Cow<'static, [Capability]>,
    /// 权限上限。
    pub permissions: &'static [Permission],
    /// 必需的内置能力。
    pub requires: &'static [Builtin],
    /// 用户开关。其余能力随使用者激活。
    pub switch: Option<Module>,
}

impl ModuleSpec {
    /// 声明式扩展的权限由宿主固定。
    pub fn extension(id: &str, capabilities: Vec<Capability>) -> Option<Self> {
        use Capability::*;
        if capabilities
            .iter()
            .any(|c| !matches!(c, Theme | Icon | Language | Keymap))
        {
            return None;
        }
        Some(Self {
            id: ModuleId::extension(id)?,
            origin: Origin::Extension,
            execution: Execution::Data,
            distribution: Distribution::Folder,
            activation: Activation::Enabled,
            capabilities: capabilities.into(),
            permissions: &[Permission::Resource],
            requires: &[],
            switch: None,
        })
    }
}

macro_rules! catalog {
    ($($name:ident $id:literal $source:ident $loc:ident $d:ident $a:ident [$($cap:ident),*] [$($perm:ident),*] [$($dep:ident),*] $gate:expr;)+)=>{
        /// 内置模块索引，不落盘。
        #[derive(Clone,Copy,Debug,Eq,PartialEq,Hash)]
        pub enum Builtin { $(#[doc=$id] $name,)+ }
        impl Builtin {
            /// 静态注册表，索引顺序与枚举一致。
            pub const ALL:&'static [Self]=&[$(Self::$name,)+];
            /// 常量时间查找描述。
            pub fn spec(self)->&'static ModuleSpec{
                static SPECS:&[ModuleSpec]=&[$(ModuleSpec{
                    id:ModuleId(Cow::Borrowed(concat!("inlay.",$id))),
                    origin:Origin::$source,execution:Execution::$loc,distribution:Distribution::$d,
                    activation:Activation::$a,capabilities:Cow::Borrowed(&[$(Capability::$cap),*]),
                    permissions:&[$(Permission::$perm),*],requires:&[$(Builtin::$dep),*],switch:$gate,
                },)+];
                &SPECS[self as usize]
            }
        }
    }
}
catalog! {
    Editor "editor" Builtin Native Bundled Startup [Command,Document] [File,Edit] [] None;
    Workspace "workspace" Builtin Native Bundled Startup [Document,Panel] [File] [Editor] None;
    Search "search" Builtin Native Bundled Command [Command,Panel] [File,Snapshot] [Workspace] None;
    Theme "theme" Builtin Data Bundled Startup [Theme,Icon,Keymap] [Resource] [] None;
    Syntax "syntax" Builtin Native Bundled Language [Language] [Resource,Snapshot] [] None;
    Vim "vim" Builtin Native Bundled Enabled [Command] [Snapshot,Edit] [Editor] None;
    Markdown "preview.markdown" Builtin Native Bundled Visible [Preview] [Snapshot,File,Network,Edit] [Editor] None;
    Notebook "preview.notebook" Builtin Native Bundled Visible [Preview] [Snapshot] [Editor] None;
    Docx "preview.docx" Builtin Native Bundled Visible [Preview] [Snapshot] [Editor] None;
    Epub "preview.epub" Builtin Native Bundled Visible [Preview] [Snapshot] [Editor] None;
    Pdf "preview.pdf" Builtin Native Bundled Visible [Preview] [Snapshot] [Editor] None;
    Image "preview.image" Builtin Native Bundled Visible [Preview] [Snapshot] [Editor] None;
    Svg "preview.svg" Builtin Native Bundled Visible [Preview] [Snapshot,File] [Editor] None;
    Table "preview.table" Builtin Native Bundled Visible [Preview] [Snapshot] [Editor] None;
    Latex "preview.latex" Builtin Native Bundled Visible [Preview] [Snapshot] [Editor] None;
    Mermaid "preview.mermaid" Builtin Native Bundled Visible [Preview] [Snapshot] [Editor] None;
    Git "git" Builtin Native Bundled Workspace [Command,Panel,Document] [File,Process,Network] [Workspace] Some(Module::Git);
    GitTool "tool.git" User LocalProcess Environment Command [Tool] [Process,File,Network] [Git] Some(Module::Git);
    Terminal "terminal" Official LocalProcess Bundled Command [Panel,Service,Command] [Terminal,Process] [Workspace] Some(Module::Terminal);
    TerminalShells "terminal.shells" Builtin Native Bundled Command [Service] [File,Process] [Terminal] Some(Module::Terminal);
    Remote "remote" Official RemoteProcess OnDemand Command [Service,Command] [Network,Process,File] [Workspace] Some(Module::Remote);
    Lsp "lsp" User LocalProcess Environment Language [Service,Command] [Process,Snapshot,Edit] [Editor] Some(Module::Lsp);
    Format "tool.format" User LocalProcess Environment Command [Tool] [Snapshot,Process] [Editor] None;
    Tex "tool.tex" User LocalProcess Environment Command [Tool] [File,Process] [Latex] None;
}

/// 抽象同类型的请求和结果。输入可以借用快照，返回类型由具体实现决定。
macro_rules! providers {
    ($($name:ident: $cap:ident),+) => {$(
        #[doc=concat!(stringify!($cap)," 领域的能力入口。")]
        pub trait $name<Request>{
            /// 有界的领域结果，错误由领域类型表达。
            type Output;
            /// 响应调用方提供的请求。
            fn provide(&self,request:Request)->Self::Output;
        }
    )+}
}
providers!(PreviewProvider:Preview, LanguageProvider:Language, CommandProvider:Command, ToolProvider:Tool,ServiceProvider:Service,ThemeProvider:Theme,IconProvider:Icon,KeymapProvider:Keymap,PanelProvider:Panel,DocumentProvider:Document);

/// 可在标签之间移动的模块行视图，宿主不需要知道其内部结构。
pub trait PanelModel: std::any::Any + Send {
    /// 供通用滚动计算使用的行数。
    fn row_count(&self) -> usize;
    /// 模型在同一个标签更新时接管可复用状态，默认不继承。
    fn replaced(&mut self, _previous: &dyn PanelModel) {}
}

/// 业务任务存活期间持有的注册。任务结束时析构即退订，具体资源由宿主管理。
pub trait TaskLease {}
/// 向宿主登记可中断任务。工作线程无需依赖宿主或窗口类型。
pub trait TaskScope {
    /// 被撤销的作用域拒绝登记，调用方不得派发任务。
    fn begin(&self, cancel: Box<dyn FnOnce()>) -> Option<Box<dyn TaskLease>>;
}
