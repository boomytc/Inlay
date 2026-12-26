//! 鼠标悬停的目标，用于绘制悬停效果；以及哪些目标悬停片刻后显示提示。

use super::*;

/// 鼠标悬停的目标，用于绘制悬停效果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hover {
    None,
    /// 文件视图底部大纲里的一处（符号行、行首箭头、标题行及其右端的按钮）。
    Outline(OutlineTarget),
    /// 编辑区右侧的缩略图。
    Minimap,
    /// 应用绘制的标题栏上的窗口按钮。
    WindowControl(WindowControl),
    /// 可以拖动改变窗口大小的边缘，参数是方向。
    ResizeEdge(winit::window::ResizeDirection),
    /// 解决合并冲突的按钮。
    Merge(git::merge::MergeTarget),
    /// 快速打开面板或位置浮窗中的一行，参数为结果的序号（从 0 起）。
    PickerRow(usize),
    /// 在文件中查找的对话框中的部位。
    SearchDialog(workspace::search_dialog::DialogPart),
    /// 辅助栏的「搜索」标签中的部位。
    SearchDock(workspace::search_dialog::DialogPart),
    /// 选择面板里的一个按钮。
    PickerPart(PickerPart),
    /// 快速打开底栏右侧可点击的前缀模式提示（`>` / `@` / `:`）。
    PickerModeHint(char),
    /// 通用搜索框右侧内嵌的清除/关闭按钮。
    SearchFieldClear(Focus),
    ProjectName,
    SidebarButton,
    NewTab,
    /// 标签栏无法容纳全部标签时显示在最右端的「⌄」，用于列出全部标签。
    TabList,
    /// 标签栏右端「源代码 / 分栏 / 预览」三段切换中的一段。
    Preview(inlay_editor::PreviewMode),
    /// 标签栏右端「在浏览器中打开」。
    Browser,
    /// 标签栏右端「运行当前文件」。
    RunFile,
    /// Markdown 预览里的链接（`MarkdownPreview::links` 的序号）。
    MarkdownLink(usize),
    /// 链接地址补全列表的第几行。
    Suggest(usize),
    /// 格式工具栏中的按钮。
    SelectionTool(crate::app::preview::markdown::toolbar::Tool),
    /// 可编辑的 Markdown 预览中鼠标下的链接（单击放置光标，`⌘` 单击才打开）。
    MarkdownLinkText(usize),
    /// 可编辑的 Markdown 预览中图片的把手。
    ImageHandle,
    /// Markdown 预览中拖动把手上方或下方的插入块按钮。
    MarkdownInsert(
        preview::markdown::drag::Element,
        preview::markdown::drag::InsertSide,
    ),
    /// Markdown 预览左侧的标题指示条或展开的标题列表。
    MarkdownToc(crate::app::preview::markdown::TocTarget),
    /// PDF 预览右下角工具栏上的按钮。
    PdfTool(crate::app::preview::pdf::PdfTool),
    /// LaTeX 预览右上角的编译状态（有错误时）。
    LatexStatus,
    /// 行号栏里 LaTeX 编译出错的红点，参数是行（从 0 起）。
    LatexProblem(usize),
    /// 行号栏中当前测试的运行按钮。
    RunTest(usize),
    /// 悬停在诊断的波浪线或行号标记上。
    LspDiagnostic(usize),
    /// 悬停在内联提示的一部分上。
    Inlay(crate::app::hits::InlaySpot),
    Search(SearchButton),
    TreeRow(usize),
    /// 标签序号，以及是否悬停在该标签的关闭按钮上。
    Tab(usize, bool),
    Splitter,
    /// 编辑区和终端面板之间的间距（拖动可调整面板大小）。
    TerminalDivider(terminal::Dock),
    /// Git 面板中可点击的位置：标题行的标签和按钮、上沿的间距。
    GitPanel(git::panel::PanelHit),
    /// 提交视图中提交历史标题行的上沿（上下拖动可调整提交历史的高度）。
    HistoryDivider,
    /// 分栏预览中间的分隔线（左右拖动可调整两侧的宽度）。
    SplitDivider,
    /// 编辑区窗格之间的第几道分隔线（拖动可调整两侧的大小）。
    PaneDivider(usize),
    /// 拆分的终端标签中第几条分隔线（见 `App::terminal_split_at`）。
    TerminalSplit(usize),
    /// 「未提交的更改」标签上的段头、按钮。
    Combined(git::combined::CombinedHit),
    /// 终端面板标签栏上的标签、关闭按钮、「+」和位置按钮。
    TerminalHeader(terminal::HeaderHit),
    /// 终端中命令块的色带与吸顶的命令行。
    TerminalBlock(terminal::BlockHit),
    Placeholder(PlaceholderAction),
    /// 开始页上的一个可点击项。
    Start(StartAction),
    /// 文件树工具栏上的按钮。
    TreeTool(TreeTool),
    /// 文件树工具栏收起后的「⋯」按钮。
    TreeMore,
    /// 侧栏顶部的「文件」「搜索」切换按钮。
    ViewTab(SidebarView),
    /// 搜索面板中的按钮。
    Panel(PanelButton),
    /// 搜索结果的行序号。
    Result(usize),
    /// 悬停某一行搜索结果时出现的按钮，参数依次为行序号和按钮。
    RowAction(usize, RowAction),
    /// 顶部路径导航栏中的一段（路径段或代码符号段）。
    Crumb(BreadcrumbTarget),
    /// 状态栏右侧可点击的一项（缩进、行尾）。
    Status(StatusItem),
    /// 状态栏中被截短的消息。
    StatusMessage,
    /// 编辑区顶部钉住的一层，参数是层级。
    Sticky(usize),
    /// 编辑区行号栏：显示可折叠行的箭头。
    Gutter,
    /// 已折叠行末尾的 `⋯`，参数是行号（从 0 起）。
    Folded(usize),
    /// 超长行截断说明中的「显示整行」，参数是行号（从 0 起）。
    LongLine(usize),
    /// 滚动条的可点击区域。
    Scrollbar(Scrollbar),
    /// 提示条，参数是提示的编号。
    Notice(u64),
    /// 提示条上的按钮，参数是提示的编号。
    NoticeButton(u64),
    /// 提示条上的关闭按钮，参数是提示的编号。
    NoticeClose(u64),
    /// 冲突卡片上的按钮。
    ConflictButton(ConflictAction),
    /// 差异标签中的可点击目标。
    Diff(DiffTarget),
    /// 提交视图中的可点击目标。
    Commit(CommitTarget),
    /// 行号栏改动卡片上的按钮。
    Change(ChangeTarget),
    /// 行号栏的改动标记，参数为改动的序号。
    ChangeMark(usize),
    /// 滚动条（概览标尺）上的改动标记，参数为改动的序号。
    RulerChange(usize),
    /// 日志标签中的可点击目标。
    Log(git::log::LogTarget),
    /// 逐行追溯栏中的一行，参数为行序号（从 0 起）。
    Blame(usize),
    /// 行尾当前行追溯标注，参数为行序号（从 0 起）。
    InlineBlame(usize),
}

impl Hover {
    /// 是否为悬停足够久后会显示提示文字的按钮。
    pub fn has_tooltip(self) -> bool {
        matches!(
            self,
            Hover::TreeTool(_)
                | Hover::SearchFieldClear(_)
                | Hover::TerminalHeader(
                    terminal::HeaderHit::Position
                        | terminal::HeaderHit::SearchDialog
                        | terminal::HeaderHit::Maximize
                        | terminal::HeaderHit::Editor
                        | terminal::HeaderHit::Panel
                        | terminal::HeaderHit::Split
                        | terminal::HeaderHit::ShellMenu
                        | terminal::HeaderHit::Find(_)
                        | terminal::HeaderHit::Hide
                        | terminal::HeaderHit::Run(_),
                )
                | Hover::Status(
                    StatusItem::CursorOffscreen
                        | StatusItem::Position
                        | StatusItem::LineEnding
                        | StatusItem::Encoding
                        | StatusItem::Indent
                        | StatusItem::Language
                        | StatusItem::Branch
                        | StatusItem::Worktree
                        | StatusItem::GitSync
                        | StatusItem::Outline
                        | StatusItem::Terminal
                        | StatusItem::OtherTerminal
                        | StatusItem::GitPanel
                        | StatusItem::Remote
                        | StatusItem::Notices
                        | StatusItem::Lsp
                        | StatusItem::Settings
                )
                | Hover::StatusMessage
                | Hover::Start(StartAction::Recent(_) | StartAction::RecentFile(_))
                | Hover::TreeMore
                | Hover::GitPanel(
                    git::panel::PanelHit::ToEditor
                        | git::panel::PanelHit::ToPanel
                        | git::panel::PanelHit::Maximize
                        | git::panel::PanelHit::Hide
                )
                | Hover::SidebarButton
                | Hover::Tab(..)
                | Hover::TabList
                | Hover::Preview(_)
                | Hover::Browser
                | Hover::RunFile
                | Hover::ViewTab(_)
                | Hover::MarkdownToc(preview::markdown::TocTarget::Pin)
                | Hover::MarkdownInsert(..)
                | Hover::MarkdownLink(_)
                | Hover::MarkdownLinkText(_)
                | Hover::Search(_)
                | Hover::Panel(
                    PanelButton::OpenFolder
                        | PanelButton::Tool(_)
                        | PanelButton::Details
                        | PanelButton::ScopeWarning
                        | PanelButton::Expand
                        | PanelButton::Case
                        | PanelButton::Word
                        | PanelButton::Regex
                        | PanelButton::Ignored
                        | PanelButton::OpenOnly
                        | PanelButton::ReplaceAll
                )
                | Hover::RowAction(..)
                | Hover::SearchDialog(
                    workspace::search_dialog::DialogPart::Option(_)
                        | workspace::search_dialog::DialogPart::MaskToggle
                        | workspace::search_dialog::DialogPart::ScopeWarning
                        | workspace::search_dialog::DialogPart::Dock
                        | workspace::search_dialog::DialogPart::Replace
                        | workspace::search_dialog::DialogPart::Close
                        | workspace::search_dialog::DialogPart::Scope(1)
                )
                | Hover::SearchDock(
                    workspace::search_dialog::DialogPart::Option(_)
                        | workspace::search_dialog::DialogPart::ScopeWarning
                )
                | Hover::Change(_)
                | Hover::RulerChange(_)
                | Hover::Log(
                    git::log::LogTarget::CopyOid
                        | git::log::LogTarget::CompareTarget
                        | git::log::LogTarget::CompareSwap
                        | git::log::LogTarget::BranchReview(_)
                        | git::log::LogTarget::Filters
                        | git::log::LogTarget::ClearFilters
                        | git::log::LogTarget::Worktrees
                        | git::log::LogTarget::Remote(_)
                        | git::log::LogTarget::Refresh
                        | git::log::LogTarget::DetailsToggle
                        | git::log::LogTarget::FilesFoldAll
                        | git::log::LogTarget::Avatar(_)
                        | git::log::LogTarget::Row(_)
                        | git::log::LogTarget::File(_)
                        | git::log::LogTarget::Line(..)
                        | git::log::LogTarget::BranchRow(_)
                )
                | Hover::Blame(_)
                | Hover::InlineBlame(_)
                | Hover::PickerPart(
                    PickerPart::Pull
                        | PickerPart::Push
                        | PickerPart::Fetch
                        | PickerPart::DockPlaces
                )
                | Hover::Combined(
                    git::combined::CombinedHit::Scope
                        | git::combined::CombinedHit::More
                        | git::combined::CombinedHit::Review(_)
                        | git::combined::CombinedHit::Note(_)
                        | git::combined::CombinedHit::Notes
                        | git::combined::CombinedHit::NextUnread
                        | git::combined::CombinedHit::OpenFile(_)
                        | git::combined::CombinedHit::OpenDiff(_)
                        | git::combined::CombinedHit::ToggleVisual(_)
                        | git::combined::CombinedHit::Previous
                        | git::combined::CombinedHit::Next
                        | git::combined::CombinedHit::Collapse
                        | git::combined::CombinedHit::Layout
                        | git::combined::CombinedHit::View
                )
                | Hover::Commit(
                    CommitTarget::ToggleLayout
                        | CommitTarget::ReviewBranch
                        | CommitTarget::Log
                        | CommitTarget::History(
                            HistoryTarget::Scope
                                | HistoryTarget::Remote(_)
                                | HistoryTarget::LocateHead
                                | HistoryTarget::Commit(_),
                        )
                        | CommitTarget::StashDropAll
                        | CommitTarget::WorktreeNew
                        | CommitTarget::WorktreeMenu(_)
                        | CommitTarget::NextStep(_)
                        | CommitTarget::StageAndCommit
                        | CommitTarget::Refresh
                        | CommitTarget::CollapseAll
                        | CommitTarget::More
                        | CommitTarget::Commit
                        | CommitTarget::CommitMenu
                        | CommitTarget::Amend
                        | CommitTarget::SignOff
                        | CommitTarget::NoVerify
                        | CommitTarget::MultiRepo
                        | CommitTarget::OpenFile(_)
                        | CommitTarget::RevertFile(_)
                        | CommitTarget::GroupRevert(_)
                        | CommitTarget::StageFile(..)
                        | CommitTarget::GroupStage(_)
                        | CommitTarget::DirStage(..)
                        | CommitTarget::DirRevert(_)
                        | CommitTarget::OtherOpen(..)
                        | CommitTarget::OtherRevert(..)
                        | CommitTarget::OtherStage(..)
                        | CommitTarget::OtherGroupStage(..)
                        | CommitTarget::OtherGroupRevert(..)
                        | CommitTarget::OtherDirRevert(_)
                        | CommitTarget::OtherDirStage(..)
                )
                | Hover::Diff(
                    DiffTarget::Batch(_)
                        | DiffTarget::Combined
                        | DiffTarget::Previous
                        | DiffTarget::Next
                        | DiffTarget::PreviousFile
                        | DiffTarget::NextFile
                        | DiffTarget::OpenFile
                        | DiffTarget::Blame(..)
                        | DiffTarget::Layout
                        | DiffTarget::Collapse
                        | DiffTarget::FilesToggle
                        | DiffTarget::FilesLayout
                        | DiffTarget::FilesFoldAll
                        | DiffTarget::File(_)
                        | DiffTarget::Revert(_)
                        | DiffTarget::Include(_)
                        | DiffTarget::IncludeLine(..)
                        | DiffTarget::MediaVisualToggle
                        | DiffTarget::ImageMode(_)
                        | DiffTarget::ImageZoomReset
                )
                | Hover::Merge(
                    git::merge::MergeTarget::Previous
                        | git::merge::MergeTarget::Next
                        | git::merge::MergeTarget::BlameCell(..)
                )
                | Hover::LatexStatus
                | Hover::LatexProblem(_)
                | Hover::RunTest(_)
                | Hover::LspDiagnostic(_)
        )
    }
}
