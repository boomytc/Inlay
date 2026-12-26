//! 命令：显示名、英文名、分组、所属模块、能否在差异和终端里执行，以及是否在命令面板中列出。

use inlay_i18n::t;

use super::*;

mod list;

pub use list::ACTIONS;

/// 统一声明 [`Action`] 及其分组、当前语言标题、英文名和所属可选模块，避免在多处重复枚举全部命令。
macro_rules! define_actions {
    ($(
        $(#[doc = $doc:literal])*
        $name:ident => ($group:expr, $title:expr, $english:literal $(, $module:expr)?)
    ),+ $(,)?) => {
        /// 可以用快捷键或命令面板执行的命令。
        ///
        /// 变体按所属分组（[`Group`]）依次排列；各命令的显示名见 [`Action::title`] 和 [`Action::english`]。
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Action {
            $(
                $(#[doc = $doc])*
                $name,
            )+
        }

        impl Action {
            /// 返回变体在源码中的名称，供 [`Action::from_id`] 零分配比对。
            const fn variant_name(self) -> &'static str {
                match self {
                    $(Self::$name => stringify!($name),)+
                }
            }

            /// 返回命令所属的分组。
            pub fn group(self) -> Group {
                match self {
                    $(Self::$name => $group,)+
                }
            }

            /// 返回命令在当前界面语言中的名称，命令面板、「快捷键」页和菜单都使用它。
            pub fn title(self) -> &'static str {
                match self {
                    $(Self::$name => $title,)+
                }
            }

            /// 返回命令的英文名；在命令面板中输入英文也能搜到该命令。
            pub fn english(self) -> &'static str {
                match self {
                    $(Self::$name => $english,)+
                }
            }

            /// 命令属于哪个可选模块；不属于任何模块的命令总是可用。
            pub fn module(self) -> Option<Module> {
                match self {
                    $($(Self::$name => Some($module),)?)+
                    _ => None,
                }
            }
        }
    };
}

define_actions! {
    ShowCommands => (Group::General, t!("cmd-show-commands"), "Show All Commands"),
    QuickOpen => (Group::General, t!("cmd-quick-open"), "Go to File"),
    GoToSymbol => (Group::General, t!("cmd-go-to-symbol"), "Go to Symbol in Editor"),
    GoToLine => (Group::General, t!("cmd-go-to-line"), "Go to Line"),
    GoToDefinition => (Group::General, t!("cmd-go-to-definition"), "Go to Definition"),
    WorkspaceSymbols => (Group::General, t!("cmd-workspace-symbols"), "Go to Symbol in Workspace"),
    PeekDefinition => (Group::General, t!("cmd-peek-definition"), "Peek Definition"),
    PeekReferences => (Group::General, t!("cmd-peek-references"), "Peek References"),
    GoToImplementation => (Group::General, t!("cmd-go-to-implementation"), "Go to Implementation", Module::Lsp),
    GoToTypeDefinition => (Group::General, t!("cmd-go-to-type-definition"), "Go to Type Definition", Module::Lsp),
    ShowCallers => (Group::General, t!("cmd-show-callers"), "Show Incoming Calls", Module::Lsp),
    ShowCallees => (Group::General, t!("cmd-show-callees"), "Show Outgoing Calls", Module::Lsp),
    ShowSupertypes => (Group::General, t!("cmd-show-supertypes"), "Show Supertypes", Module::Lsp),
    ShowSubtypes => (Group::General, t!("cmd-show-subtypes"), "Show Subtypes", Module::Lsp),
    OpenLink => (Group::General, t!("cmd-open-link"), "Open Link"),
    FindReferences => (Group::General, t!("cmd-find-references"), "Find All References"),
    GoBack => (Group::General, t!("cmd-go-back"), "Go Back"),
    GoForward => (Group::General, t!("cmd-go-forward"), "Go Forward"),
    Settings => (Group::General, t!("cmd-settings"), "Settings"),
    ExportSettings => (Group::General, t!("cmd-export-settings"), "Export Settings"),
    ImportSettings => (Group::General, t!("cmd-import-settings"), "Import Settings"),
    ReleaseNotes => (Group::General, t!("cmd-release-notes"), "Release Notes"),
    RecentNotices => (Group::General, t!("cmd-recent-notices"), "Recent Notices"),
    KeyboardShortcuts => (Group::General, t!("cmd-keyboard-shortcuts"), "Keyboard Shortcuts"),
    RecordKeys => (Group::General, t!("cmd-record-keys"), "Record Keys"),
    NewFile => (Group::File, t!("cmd-new-file"), "New File"),
    NewWindow => (Group::File, t!("cmd-new-window"), "New Window"),
    /// 从磁盘重新加载：重新扫描打开的目录，按磁盘核对已打开的文档，重启中断的监视。
    ReloadFromDisk => (Group::File, t!("cmd-reload-from-disk"), "Reload All from Disk"),
    OpenFile => (Group::File, t!("cmd-open-file"), "Open"),
    OpenFolder => (Group::File, t!("cmd-open-folder"), "Open Folder"),
    /// 把一个目录加为窗口的附加目录。
    AddFolder => (Group::File, t!("cmd-add-folder"), "Add Folder to Project"),
    /// 把窗口中的目录另存为项目文件。
    SaveProjectAs => (Group::File, t!("cmd-save-project-as"), "Save Project As…"),
    /// 选择项目文件并打开。
    OpenProject => (Group::File, t!("cmd-open-project"), "Open Project…"),
    RemoteConnect => (Group::File, t!("cmd-remote-connect"), "Remote: Connect to SSH Host…", Module::Remote),
    RemoteDisconnect => (Group::File, t!("cmd-remote-disconnect"), "Remote: Disconnect", Module::Remote),
    OpenRecent => (Group::File, t!("cmd-open-recent"), "Open Recent"),
    /// 清空最近列表。
    ClearRecent => (Group::File, t!("cmd-clear-recent"), "Clear Recent"),
    /// 列出本窗口在当前目录中最近打开过的文件。
    OpenRecentFile => (Group::File, t!("cmd-open-recent-file"), "Open Recent File"),
    Save => (Group::File, t!("cmd-save"), "Save"),
    /// 保存当前文档，这一次不做保存时的格式化、修复和整理。
    SaveWithoutFormatting => (Group::File, t!("cmd-save-without-formatting"), "Save Without Formatting"),
    SaveAs => (Group::File, t!("cmd-save-as"), "Save As"),
    /// 依次保存所有有未保存修改的文档，未命名的逐个选择保存位置。
    SaveAll => (Group::File, t!("cmd-save-all"), "Save All"),
    CloseTab => (Group::File, t!("cmd-close-tab"), "Close Editor"),
    CloseOtherTabs => (Group::File, t!("cmd-close-other-tabs"), "Close Other Editors"),
    CloseAllTabs => (Group::File, t!("cmd-close-all-tabs"), "Close All Editors"),
    ReopenClosed => (Group::File, t!("cmd-reopen-closed"), "Reopen Closed Editor"),
    NextTab => (Group::File, t!("cmd-next-tab"), "Open Next Editor"),
    PreviousTab => (Group::File, t!("cmd-previous-tab"), "Open Previous Editor"),
    FocusTab1 => (Group::File, t!("cmd-tab-1"), "Open Editor at Index 1"),
    FocusTab2 => (Group::File, t!("cmd-tab-2"), "Open Editor at Index 2"),
    FocusTab3 => (Group::File, t!("cmd-tab-3"), "Open Editor at Index 3"),
    FocusTab4 => (Group::File, t!("cmd-tab-4"), "Open Editor at Index 4"),
    FocusTab5 => (Group::File, t!("cmd-tab-5"), "Open Editor at Index 5"),
    FocusTab6 => (Group::File, t!("cmd-tab-6"), "Open Editor at Index 6"),
    FocusTab7 => (Group::File, t!("cmd-tab-7"), "Open Editor at Index 7"),
    FocusTab8 => (Group::File, t!("cmd-tab-8"), "Open Editor at Index 8"),
    FocusTab9 => (Group::File, t!("cmd-tab-9"), "Open Editor at Index 9"),
    /// 按最近使用的顺序切换标签页（见 `App::switch_tab`）。
    SwitchTab => (Group::File, t!("cmd-switch-tab"), "Quick Open Previous Recently Used Editor in Group"),
    /// 按最近使用的顺序反向切换标签页。
    SwitchTabBack => (Group::File, t!("cmd-switch-tab-back"), "Quick Open Least Recently Used Editor in Group"),
    SplitRight => (Group::View, t!("cmd-split-right"), "Split Editor Right"),
    SplitDown => (Group::View, t!("cmd-split-down"), "Split Editor Down"),
    MoveToSplitRight => (Group::View, t!("cmd-move-to-split-right"), "Move Editor into Right Split"),
    MoveToSplitDown => (Group::View, t!("cmd-move-to-split-down"), "Move Editor into Split Below"),
    /// 把当前标签（多选时为选中的各个）连同未保存的修改移到新窗口。
    MoveToNewWindow => (Group::View, t!("cmd-move-to-new-window"), "Move Editor into New Window"),
    Unsplit => (Group::View, t!("cmd-unsplit"), "Join All Splits"),
    NextPane => (Group::View, t!("cmd-next-pane"), "Focus Next Split"),
    PreviousPane => (Group::View, t!("cmd-previous-pane"), "Focus Previous Split"),
    /// 切换是否展开前台窗格（见 `App::toggle_expanded_pane`）。
    ToggleExpandedPane => (Group::View, t!("cmd-toggle-expanded-pane"), "Toggle Expanded Split"),
    CloseFolder => (Group::File, t!("cmd-close-folder"), "Close Folder"),
    CloseWindow => (Group::File, t!("cmd-close-window"), "Close Window"),
    CopyPath => (Group::File, t!("cmd-copy-path"), "Copy Path"),
    CopyRelativePath => (Group::File, t!("cmd-copy-relative-path"), "Copy Relative Path"),
    /// 复制当前文件（焦点在文件树、搜索结果时为选中的那一项）的文件名。
    CopyFileName => (Group::File, t!("cmd-copy-file-name"), "Copy File Name"),
    CopySelectionAsPrompt => (Group::Edit, t!("menu-copy-selection-prompt"), "Copy Selection as Prompt"),
    /// 将文件树中选中的文件或目录复制为提示词。
    CopyAsPrompt => (Group::File, t!("menu-copy-as-prompt"), "Copy as Prompt"),
    CopyReference => (Group::File, t!("cmd-copy-reference"), "Copy Reference"),
    CopyAbsoluteReference => (Group::File, t!("cmd-copy-absolute-reference"), "Copy Absolute Reference"),
    RevealInFinder => (Group::File, crate::system::reveal_label(), "Reveal in File Explorer"),
    CopyActivePath => (Group::File, t!("cmd-copy-active-path"), "Copy Path of Active File"),
    CopyKeyPath => (Group::File, t!("cmd-copy-key-path"), "Copy Key Path"),
    RevealActiveFile => (
        Group::File,
        if cfg!(target_os = "macos") {
            t!("cmd-reveal-active-file-in-finder")
        } else {
            t!("cmd-reveal-active-file-in-folder")
        },
        "Reveal Active File"
    ),
    RevealActiveInTree => (Group::File, t!("cmd-reveal-active-file-in-tree"), "Reveal Active File in File Tree"),
    OpenInTerminal => (Group::File, t!("cmd-open-in-terminal"), "Open in External Terminal"),
    /// 退出后再次启动，恢复上次的目录、标签和未保存的内容。
    Restart => (Group::File, t!("cmd-restart"), "Restart"),
    Quit => (Group::File, t!("cmd-quit"), "Quit"),
    Undo => (Group::Edit, t!("cmd-undo"), "Undo"),
    Redo => (Group::Edit, t!("cmd-redo"), "Redo"),
    Cut => (Group::Edit, t!("cmd-cut"), "Cut"),
    Copy => (Group::Edit, t!("cmd-copy"), "Copy"),
    Paste => (Group::Edit, t!("cmd-paste"), "Paste"),
    SelectAll => (Group::Edit, t!("cmd-select-all"), "Select All"),
    ToggleComment => (Group::Edit, t!("cmd-toggle-comment"), "Toggle Line Comment"),
    /// Markdown 中切换粗体（`**`）。
    MarkdownBold => (Group::Edit, t!("cmd-markdown-bold"), "Markdown: Toggle Bold"),
    /// Markdown 中切换斜体（`*`）。
    MarkdownItalic => (Group::Edit, t!("cmd-markdown-italic"), "Markdown: Toggle Italic"),
    /// Markdown 中切换行内代码（`` ` ``）。
    MarkdownCode => (Group::Edit, t!("cmd-markdown-code"), "Markdown: Toggle Inline Code"),
    /// Markdown 中切换删除线（`~~`）。
    MarkdownStrikethrough => (Group::Edit, t!("cmd-markdown-strikethrough"), "Markdown: Toggle Strikethrough"),
    /// Markdown 中切换高亮（`==`）。
    MarkdownHighlight => (Group::Edit, t!("cmd-markdown-highlight"), "Markdown: Toggle Highlight"),
    /// Markdown 中设为一级标题；已经是时改回正文。
    MarkdownHeading1 => (Group::Edit, t!("cmd-markdown-heading-1"), "Markdown: Heading 1"),
    /// Markdown 中设为二级标题。
    MarkdownHeading2 => (Group::Edit, t!("cmd-markdown-heading-2"), "Markdown: Heading 2"),
    /// Markdown 中设为三级标题。
    MarkdownHeading3 => (Group::Edit, t!("cmd-markdown-heading-3"), "Markdown: Heading 3"),
    /// Markdown 中设为四级标题。
    MarkdownHeading4 => (Group::Edit, t!("cmd-markdown-heading-4"), "Markdown: Heading 4"),
    /// Markdown 中设为五级标题。
    MarkdownHeading5 => (Group::Edit, t!("cmd-markdown-heading-5"), "Markdown: Heading 5"),
    /// Markdown 中设为六级标题。
    MarkdownHeading6 => (Group::Edit, t!("cmd-markdown-heading-6"), "Markdown: Heading 6"),
    /// Markdown 中标题改回正文。
    MarkdownParagraph => (Group::Edit, t!("cmd-markdown-paragraph"), "Markdown: Paragraph"),
    /// Markdown 中选中的各行加上或去掉一层引用。
    MarkdownQuote => (Group::Edit, t!("cmd-markdown-quote"), "Markdown: Toggle Quote"),
    /// Markdown 中选中的各行改为有序列表，或去掉列表记号。
    MarkdownOrderedList => (Group::Edit, t!("cmd-markdown-ordered-list"), "Markdown: Toggle Ordered List"),
    /// Markdown 中选中的各行改为无序列表，或去掉列表记号。
    MarkdownBulletList => (Group::Edit, t!("cmd-markdown-bullet-list"), "Markdown: Toggle Bulleted List"),
    /// Markdown 中切换当前行或选中各行的任务勾选框，没有勾选框的行加上未勾选的勾选框。
    MarkdownToggleTask => (Group::Edit, t!("cmd-markdown-toggle-task"), "Markdown: Toggle Task Checkbox"),
    /// Markdown 中把选中的各行放进代码块，或插入一个空的代码块。
    MarkdownCodeBlock => (Group::Edit, t!("cmd-markdown-code-block"), "Markdown: Code Block"),
    /// Markdown 中把选中的各行放进公式块，或插入一个空的公式块。
    MarkdownMathBlock => (Group::Edit, t!("cmd-markdown-math-block"), "Markdown: Math Block"),
    /// Markdown 中插入两列的表格。
    MarkdownTable => (Group::Edit, t!("cmd-markdown-table"), "Markdown: Insert Table"),
    /// Markdown 中把选中的文字做成链接；剪贴板里是网址时作为地址。
    MarkdownLink => (Group::Edit, t!("cmd-markdown-link"), "Markdown: Insert Link"),
    /// Markdown 中插入图片；选中的文字作为替代文字。
    MarkdownImage => (Group::Edit, t!("cmd-markdown-image"), "Markdown: Insert Image"),
    /// Markdown 中切换专注模式。
    MarkdownFocusMode => (Group::Edit, t!("cmd-markdown-focus-mode"), "Markdown: Toggle Focus Mode"),
    /// LaTeX 中切换专注模式。
    LatexFocusMode => (Group::Edit, t!("cmd-latex-focus-mode"), "LaTeX: Toggle Focus Mode"),
    /// Markdown 中切换打字机模式。
    MarkdownTypewriterMode => (Group::Edit, t!("cmd-markdown-typewriter-mode"), "Markdown: Toggle Typewriter Mode"),
    /// Markdown 中粘贴为纯文本。
    MarkdownPastePlain => (Group::Edit, t!("cmd-markdown-paste-plain"), "Markdown: Paste as Plain Text"),
    DeleteLine => (Group::Edit, t!("cmd-delete-line"), "Delete Line"),
    DeleteAllLeft => (Group::Edit, t!("cmd-delete-all-left"), "Delete All Left"),
    /// 与方向键、`Home` `End`、`⌫` `⌦` 相同的命令：macOS 上两套方案按各自编辑器的默认键位绑定
    /// `⌃` 字母键（见 [`App::press_editor_key`](crate::app::App)）。
    CursorLeft => (Group::Edit, t!("cmd-cursor-left"), "Cursor Left"),
    CursorRight => (Group::Edit, t!("cmd-cursor-right"), "Cursor Right"),
    CursorUp => (Group::Edit, t!("cmd-cursor-up"), "Cursor Up"),
    CursorDown => (Group::Edit, t!("cmd-cursor-down"), "Cursor Down"),
    CursorHome => (Group::Edit, t!("cmd-cursor-home"), "Cursor Home"),
    CursorEnd => (Group::Edit, t!("cmd-cursor-end"), "Cursor End"),
    /// 光标移到这一行的第 0 列、末尾：不按折行分段，也不停在首个非空白字符处。
    CursorLineStart => (Group::Edit, t!("cmd-cursor-line-start"), "Cursor Line Start"),
    CursorLineEnd => (Group::Edit, t!("cmd-cursor-line-end"), "Cursor Line End"),
    DeleteLeft => (Group::Edit, t!("cmd-delete-left"), "Delete Left"),
    DeleteRight => (Group::Edit, t!("cmd-delete-right"), "Delete Right"),
    DeleteAllRight => (Group::Edit, t!("cmd-delete-all-right"), "Delete All Right"),
    /// 剪切光标到行尾的文字；光标在行尾时剪切换行符。
    CutToLineEnd => (Group::Edit, t!("cmd-cut-to-line-end"), "Cut to Line End"),
    TransposeLetters => (Group::Edit, t!("cmd-transpose-letters"), "Transpose Letters"),
    /// 在光标处换行，光标留在原处。
    InsertLineBreak => (Group::Edit, t!("cmd-insert-line-break"), "Insert Line Break"),
    InsertLineBelow => (Group::Edit, t!("cmd-insert-line-below"), "Insert Line Below"),
    InsertLineAbove => (Group::Edit, t!("cmd-insert-line-above"), "Insert Line Above"),
    /// 把光标所在行滚到编辑区中间。
    ScrollToCenter => (Group::Edit, t!("cmd-scroll-to-center"), "Scroll to Center"),
    IndentLines => (Group::Edit, t!("cmd-indent-lines"), "Indent Line"),
    OutdentLines => (Group::Edit, t!("cmd-outdent-lines"), "Outdent Line"),
    MoveLinesUp => (Group::Edit, t!("cmd-move-lines-up"), "Move Line Up"),
    MoveLinesDown => (Group::Edit, t!("cmd-move-lines-down"), "Move Line Down"),
    CopyLinesUp => (Group::Edit, t!("cmd-copy-lines-up"), "Copy Line Up"),
    CopyLinesDown => (Group::Edit, t!("cmd-copy-lines-down"), "Copy Line Down"),
    JoinLines => (Group::Edit, t!("cmd-join-lines"), "Join Lines"),
    ExpandSelection => (Group::Edit, t!("cmd-expand-selection"), "Expand Selection"),
    ShrinkSelection => (Group::Edit, t!("cmd-shrink-selection"), "Shrink Selection"),
    AddCursorAbove => (Group::Edit, t!("cmd-add-cursor-above"), "Add Cursor Above"),
    AddCursorBelow => (Group::Edit, t!("cmd-add-cursor-below"), "Add Cursor Below"),
    AddNextOccurrence => (Group::Edit, t!("cmd-add-next-occurrence"), "Add Selection to Next Find Match"),
    SkipToNextOccurrence => (Group::Edit, t!("cmd-skip-to-next-occurrence"), "Move Last Selection to Next Find Match"),
    SelectAllOccurrences => (Group::Edit, t!("cmd-select-all-occurrences"), "Select All Occurrences of Find Match"),
    RemoveSecondaryCursors => (Group::Edit, t!("cmd-remove-secondary-cursors"), "Remove Secondary Cursors"),
    AddCursorsToLineEnds => (Group::Edit, t!("cmd-add-cursors-to-line-ends"), "Add Cursors to Line Ends"),
    CursorUndo => (Group::Edit, t!("cmd-cursor-undo"), "Cursor Undo"),
    CursorRedo => (Group::Edit, t!("cmd-cursor-redo"), "Cursor Redo"),
    ColumnSelectUp => (Group::Edit, t!("cmd-column-select-up"), "Column Select Up"),
    ColumnSelectDown => (Group::Edit, t!("cmd-column-select-down"), "Column Select Down"),
    ColumnSelectLeft => (Group::Edit, t!("cmd-column-select-left"), "Column Select Left"),
    ColumnSelectRight => (Group::Edit, t!("cmd-column-select-right"), "Column Select Right"),
    JumpToBracket => (Group::Edit, t!("cmd-jump-to-bracket"), "Go to Bracket"),
    TransformToUppercase => (Group::Edit, t!("cmd-transform-to-uppercase"), "Transform to Uppercase"),
    TransformToLowercase => (Group::Edit, t!("cmd-transform-to-lowercase"), "Transform to Lowercase"),
    TransformToTitlecase => (Group::Edit, t!("cmd-transform-to-titlecase"), "Transform to Title Case"),
    SortLinesAscending => (Group::Edit, t!("cmd-sort-lines-ascending"), "Sort Lines Ascending"),
    SortLinesDescending => (Group::Edit, t!("cmd-sort-lines-descending"), "Sort Lines Descending"),
    TrimTrailingWhitespace => (Group::Edit, t!("cmd-trim-trailing-whitespace"), "Trim Trailing Whitespace"),
    /// 把 `\uXXXX` 转义换成字符，或把 ASCII 以外的字符写成转义；没有选区时转换整个文件。
    UnescapeUnicode => (Group::Edit, t!("cmd-unescape-unicode"), "Convert Unicode Escapes to Characters"),
    EscapeUnicode => (Group::Edit, t!("cmd-escape-unicode"), "Convert Characters to Unicode Escapes"),
    /// 美化 JSON：转换选区；没有选区时转换整个文件（文件是一个 JSON 值时），
    /// 或光标所在行中包住光标的 JSON。
    PrettyPrintJson => (Group::Edit, t!("cmd-pretty-print-json"), "Pretty-Print JSON"),
    /// 压缩 JSON，转换的范围同 [`Action::PrettyPrintJson`]。
    MinifyJson => (Group::Edit, t!("cmd-minify-json"), "Minify JSON"),
    IndentUsingSpaces => (Group::Edit, t!("cmd-indent-using-spaces"), "Indent Using Spaces"),
    IndentUsingTabs => (Group::Edit, t!("cmd-indent-using-tabs"), "Indent Using Tabs"),
    ConvertIndentationToSpaces => (Group::Edit, t!("cmd-convert-indentation-to-spaces"), "Convert Indentation to Spaces"),
    ConvertIndentationToTabs => (Group::Edit, t!("cmd-convert-indentation-to-tabs"), "Convert Indentation to Tabs"),
    DetectIndentation => (Group::Edit, t!("cmd-detect-indentation"), "Detect Indentation from Content"),
    ChangeEndOfLine => (Group::Edit, t!("cmd-change-end-of-line"), "Change End of Line Sequence"),
    ChangeLanguageMode => (Group::Edit, t!("cmd-change-language-mode"), "Change Language Mode"),
    Fold => (Group::Edit, t!("cmd-fold"), "Fold"),
    Unfold => (Group::Edit, t!("cmd-unfold"), "Unfold"),
    ToggleFold => (Group::Edit, t!("cmd-toggle-fold"), "Toggle Fold"),
    FoldRecursively => (Group::Edit, t!("cmd-fold-recursively"), "Fold Recursively"),
    UnfoldRecursively => (Group::Edit, t!("cmd-unfold-recursively"), "Unfold Recursively"),
    FoldAll => (Group::Edit, t!("cmd-fold-all"), "Fold All"),
    UnfoldAll => (Group::Edit, t!("cmd-unfold-all"), "Unfold All"),
    FoldLevel1 => (Group::Edit, t!("cmd-fold-level-1"), "Fold Level 1"),
    FoldLevel2 => (Group::Edit, t!("cmd-fold-level-2"), "Fold Level 2"),
    FoldLevel3 => (Group::Edit, t!("cmd-fold-level-3"), "Fold Level 3"),
    FoldLevel4 => (Group::Edit, t!("cmd-fold-level-4"), "Fold Level 4"),
    FoldLevel5 => (Group::Edit, t!("cmd-fold-level-5"), "Fold Level 5"),
    FoldLevel6 => (Group::Edit, t!("cmd-fold-level-6"), "Fold Level 6"),
    FoldLevel7 => (Group::Edit, t!("cmd-fold-level-7"), "Fold Level 7"),
    ToggleBookmark => (Group::Edit, t!("cmd-toggle-bookmark"), "Toggle Bookmark"),
    NextBookmark => (Group::Edit, t!("cmd-next-bookmark"), "Next Bookmark"),
    PreviousBookmark => (Group::Edit, t!("cmd-previous-bookmark"), "Previous Bookmark"),
    ListBookmarks => (Group::Edit, t!("cmd-list-bookmarks"), "List Bookmarks"),
    ClearBookmarks => (Group::Edit, t!("cmd-clear-bookmarks"), "Clear Bookmarks"),
    Format => (Group::Edit, t!("cmd-format"), "Format Document"),
    FormatSelection => (Group::Edit, t!("cmd-format-selection"), "Format Selection"),
    Fix => (Group::Edit, t!("cmd-fix"), "Fix All Problems"),
    /// 把当前文档（有选区时是选中部分）与剪贴板中的文字比较。
    CompareWithClipboard => (Group::Edit, t!("cmd-compare-with-clipboard"), "Compare with Clipboard"),
    /// 把当前文档与磁盘上已保存的版本比较。
    CompareWithSaved => (Group::Edit, t!("cmd-compare-with-saved"), "Compare with Saved Version"),
    MarkdownCheckLinks => (Group::Edit, t!("cmd-check-links"), "Check Workspace Markdown Links"),
    MarkdownNavigate => (Group::Edit, t!("cmd-section-nav"), "Markdown Go to Heading"),
    MarkdownMoveUp => (Group::Edit, t!("cmd-section-up"), "Markdown Move Section Up"),
    MarkdownMoveDown => (Group::Edit, t!("cmd-section-down"), "Markdown Move Section Down"),
    MarkdownStatistics => (Group::Edit, t!("cmd-writing-stats"), "Markdown Writing Statistics and Reading Time"),
    ReviewBatch => (Group::Edit, t!("cmd-review-batch"), "Review Batch Edits"),
    UndoBatch => (Group::Edit, t!("cmd-undo-batch"), "Undo Last Batch Edit"),
    WorkspaceCheckpoints => (Group::Edit, t!("cmd-workspace-checkpoints"), "Workspace Checkpoints"),
    LocalHistory => (Group::Edit, t!("cmd-local-history"), "Local History"),
    Find => (Group::Find, t!("cmd-find"), "Find"),
    Replace => (Group::Find, t!("cmd-replace"), "Replace"),
    FindNext => (Group::Find, t!("cmd-find-next"), "Find Next"),
    FindPrevious => (Group::Find, t!("cmd-find-previous"), "Find Previous"),
    HighlightWord => (Group::Find, t!("cmd-highlight-word"), "Toggle Word Highlight"),
    ClearWordHighlights => (Group::Find, t!("cmd-clear-word-highlights"), "Clear Word Highlights"),
    ReplaceOne => (Group::Find, t!("cmd-replace-one"), "Replace"),
    ReplaceAll => (Group::Find, t!("cmd-replace-all"), "Replace All"),
    SelectAllMatches => (Group::Find, t!("cmd-select-all-matches"), "Select All Matches"),
    ToggleCase => (Group::Find, t!("cmd-toggle-case"), "Toggle Case Sensitive"),
    ToggleWord => (Group::Find, t!("cmd-toggle-word"), "Toggle Whole Word"),
    ToggleRegex => (Group::Find, t!("cmd-toggle-regex"), "Toggle Regex"),
    FilterLines => (Group::Find, t!("cmd-filter-lines"), "Show Only Matching Lines"),
    FindInFiles => (Group::Find, t!("cmd-find-in-files"), "Find in Files"),
    OpenSearchDialog => (Group::Find, t!("cmd-open-search-dialog"), "Find in Files (Dialog)"),
    ReplaceInFiles => (Group::Find, t!("cmd-replace-in-files"), "Replace in Files"),
    ReplaceAllInFiles => (Group::Find, t!("cmd-replace-all-in-files"), "Replace All in Files"),
    NextResult => (Group::Find, t!("cmd-next-result"), "Focus Next Search Result"),
    PreviousResult => (Group::Find, t!("cmd-previous-result"), "Focus Previous Search Result"),
    RenameFile => (Group::Tree, t!("cmd-rename-file"), "Rename"),
    DeleteFile => (Group::Tree, t!("cmd-delete-file"), "Delete"),
    DeleteFilePermanently => (Group::Tree, t!("cmd-delete-file-permanently"), "Delete Permanently"),
    OpenSelected => (Group::Tree, t!("cmd-open-selected"), "Open"),
    PreviewSelected => (Group::Tree, t!("cmd-preview-selected"), "Open and Keep Focus"),
    FindInFolder => (Group::Tree, t!("cmd-find-in-folder"), "Find in Folder"),
    ToggleSidebar => (Group::View, t!("cmd-toggle-sidebar"), "Toggle Sidebar"),
    FocusSidebar => (Group::View, t!("cmd-focus-sidebar"), "Focus Sidebar"),
    ShowFiles => (Group::View, t!("cmd-show-files"), "Show Explorer"),
    ShowOutline => (Group::View, t!("cmd-show-outline"), "Show Outline"),
    IncreaseFontSize => (Group::View, t!("cmd-increase-font-size"), "Increase Font Size"),
    DecreaseFontSize => (Group::View, t!("cmd-decrease-font-size"), "Decrease Font Size"),
    ResetFontSize => (Group::View, t!("cmd-reset-font-size"), "Reset Font Size"),
    ZoomIn => (Group::View, t!("cmd-zoom-in"), "Zoom In"),
    ZoomOut => (Group::View, t!("cmd-zoom-out"), "Zoom Out"),
    ResetZoom => (Group::View, t!("cmd-reset-zoom"), "Reset Zoom"),
    /// 进入或退出窗口全屏。
    ToggleFullScreen => (Group::View, t!("cmd-toggle-full-screen"), "Toggle Full Screen"),
    /// 切换当前窗口是否置顶。
    ToggleAlwaysOnTop => (Group::View, t!("cmd-toggle-always-on-top"), "Toggle Always on Top"),
    ThemeAuto => (Group::View, t!("cmd-theme-auto"), "Theme: Auto"),
    ThemeLight => (Group::View, t!("cmd-theme-light"), "Theme: Light"),
    ThemeDark => (Group::View, t!("cmd-theme-dark"), "Theme: Dark"),
    ToggleStickyScroll => (Group::View, t!("cmd-toggle-sticky-scroll"), "Toggle Editor Sticky Scroll"),
    /// 开启或关闭 Vim 模式。
    ToggleVimMode => (Group::View, t!("cmd-toggle-vim-mode"), "Toggle Vim Mode"),
    ToggleWordWrap => (Group::View, t!("cmd-toggle-word-wrap"), "Toggle Word Wrap"),
    /// 显示或隐藏编辑区右侧的缩略图。
    ToggleMinimap => (Group::View, t!("cmd-toggle-minimap"), "Toggle Minimap"),
    /// 显示或隐藏行号。
    ToggleLineNumbers => (Group::View, t!("cmd-toggle-line-numbers"), "Toggle Line Numbers"),
    /// 显示或隐藏状态栏。
    ToggleStatusBar => (Group::View, t!("cmd-toggle-status-bar"), "Toggle Status Bar"),
    /// 全部显示或不显示空白符。
    ToggleWhitespace => (Group::View, t!("cmd-toggle-whitespace"), "Toggle Render Whitespace"),
    TogglePreview => (Group::View, t!("cmd-toggle-preview"), "Toggle Preview"),
    ShowPreviewSource => (Group::View, t!("cmd-show-preview-source"), "Show Source Only"),
    ShowPreviewSplit => (Group::View, t!("cmd-show-preview-split"), "Show Source and Preview"),
    ShowPreviewOnly => (Group::View, t!("cmd-show-preview-only"), "Show Preview Only"),
    FocusPreviewMode => (Group::View, t!("cmd-focus-preview-mode"), "Focus Preview Mode Switcher"),
    /// 把当前标签设为只读或恢复为可以编辑。
    ToggleReadOnly => (Group::View, t!("cmd-toggle-read-only"), "Toggle Read-Only"),
    /// 把窗口里的全部标签设为只读或恢复。
    ToggleReadOnlyAll => (Group::View, t!("cmd-toggle-read-only-all"), "Toggle Read-Only for All Files"),
    /// 启动当前文档的语言服务器。
    LspStart => (Group::View, t!("cmd-lsp-start"), "Start Language Server", Module::Lsp),
    /// 停止当前文档的语言服务器。
    LspStop => (Group::View, t!("cmd-lsp-stop"), "Stop Language Server", Module::Lsp),
    /// 重启当前文档的语言服务器。
    LspRestart => (Group::View, t!("cmd-lsp-restart"), "Restart Language Server", Module::Lsp),
    /// 显示问题面板。
    ShowProblems => (Group::View, t!("cmd-show-problems"), "Show Problems"),
    /// 下一处工作区问题。
    NextWorkspaceProblem => (Group::View, t!("cmd-next-workspace-problem"), "Next Workspace Problem"),
    /// 上一处工作区问题。
    PreviousWorkspaceProblem => (Group::View, t!("cmd-previous-workspace-problem"), "Previous Workspace Problem"),
    /// 显示测试资源管理器。
    ShowTests => (Group::View, t!("cmd-show-tests"), "Show Test Explorer", Module::Terminal),
    /// 运行光标处的测试。
    RunNearestTest => (Group::View, t!("cmd-run-nearest-test"), "Run Test at Cursor", Module::Terminal),
    /// 运行当前文件的测试。
    RunFileTests => (Group::View, t!("cmd-run-file-tests"), "Run Tests in Current File", Module::Terminal),
    /// 重新运行失败的测试。
    RerunFailedTests => (Group::View, t!("cmd-rerun-failed-tests"), "Rerun Failed Tests", Module::Terminal),
    /// 重新运行上次确认的整组测试。
    RerunLastTests => (Group::View, t!("cmd-rerun-last-tests"), "Rerun Last Test Selection", Module::Terminal),
    /// 预览并复制终端失败信息。
    CopyFailureReport => (Group::View, t!("cmd-copy-failure-report"), "Copy Failure Report", Module::Terminal),
    /// 跳到当前文档的下一处诊断。
    LspNextProblem => (Group::View, t!("cmd-lsp-next-problem"), "Go to Next Problem", Module::Lsp),
    /// 跳到当前文档的上一处诊断。
    LspPreviousProblem => (Group::View, t!("cmd-lsp-previous-problem"), "Go to Previous Problem", Module::Lsp),
    /// 显示光标处的语言服务器说明。
    LspHover => (Group::View, t!("cmd-lsp-hover"), "Show Language Server Hover", Module::Lsp),
    /// 请求语言服务器补全。
    LspComplete => (Group::View, t!("cmd-lsp-complete"), "Trigger Language Server Completion", Module::Lsp),
    /// 显示光标处的代码操作。
    LspCodeActions => (Group::View, t!("cmd-lsp-code-actions"), "Show Code Actions", Module::Lsp),
    /// 重命名光标处的符号。
    LspRename => (Group::View, t!("cmd-lsp-rename"), "Rename Symbol", Module::Lsp),
    NextDifference => (Group::View, t!("cmd-next-difference"), "Go to Next Difference"),
    PreviousDifference => (Group::View, t!("cmd-previous-difference"), "Go to Previous Difference"),
    /// 两个文件的比较中：把光标处的一段改动复制到左侧的文件。
    DiffCopyToLeft => (Group::View, t!("cmd-diff-copy-to-left"), "Copy to Left"),
    /// 两个文件的比较中：把光标处的一段改动复制到右侧的文件。
    DiffCopyToRight => (Group::View, t!("cmd-diff-copy-to-right"), "Copy to Right"),
    /// 差异里的下一个文件。
    NextDiffFile => (Group::View, t!("cmd-next-diff-file"), "Go to Next File in Diff"),
    /// 差异里的上一个文件。
    PreviousDiffFile => (Group::View, t!("cmd-previous-diff-file"), "Go to Previous File in Diff"),
    /// 切换差异的单栏显示和并排显示。
    ToggleDiffLayout => (Group::View, t!("cmd-toggle-diff-layout"), "Toggle Inline Diff"),
    GitShowChanges => (Group::View, t!("cmd-git-show-changes"), "Git: Open Changes", Module::Git),
    /// 打开「未提交的更改」标签：所有未提交的更改按文件依次排在一个标签里。
    GitShowAllChanges => (Group::View, t!("cmd-git-show-all-changes"), "Git: Show Uncommitted Changes", Module::Git),
    /// 点击提交视图中的文件时是否在「未提交的更改」标签中查看（`git.combinedDiff`）。
    GitToggleCombinedDiff => (Group::View, t!("cmd-git-toggle-combined-diff"), "Git: Toggle Combined Diff View", Module::Git),
    /// 更改列表：显示选中文件的差异，焦点移到差异上。
    ChangesShowDiff => (Group::View, t!("cmd-changes-show-diff"), "Git: Show Diff of Selected Change", Module::Git),
    /// 更改列表：在编辑区打开选中的文件。
    ChangesOpenSource => (Group::View, t!("cmd-changes-open-source"), "Git: Open Selected Change", Module::Git),
    /// 更改列表：回滚选中的文件（先确认）。
    ChangesRollback => (Group::View, t!("cmd-changes-rollback"), "Git: Roll Back Selected Changes", Module::Git),
    GitShowLog => (Group::View, t!("cmd-git-show-log"), "Git: Show Log", Module::Git),
    GitGoToRevision => (Group::View, t!("cmd-git-go-to-revision"), "Git: Go to Hash, Branch or Tag", Module::Git),
    /// 日志：编辑选中提交的说明。
    GitRewordCommit => (Group::View, t!("cmd-git-reword-commit"), "Git: Edit Commit Message…", Module::Git),
    /// 日志：转到选中提交的子提交。
    GitGoToChildCommit => (Group::View, t!("cmd-git-go-to-child-commit"), "Git: Go to Child Commit", Module::Git),
    /// 日志：转到选中提交的父提交（合并提交是第一个父提交）。
    GitGoToParentCommit => (Group::View, t!("cmd-git-go-to-parent-commit"), "Git: Go to Parent Commit", Module::Git),
    /// 在只读标签中打开 Git 操作的输出。
    GitShowOutput => (Group::View, t!("cmd-git-show-output"), "Git: Show Output", Module::Git),
    GitCopyPendingChangesAsPrompt => (Group::View, t!("cmd-git-copy-pending-prompt"), "Git: Copy Pending Changes as Prompt", Module::Git),
    /// 克隆仓库。
    GitClone => (Group::View, t!("cmd-git-clone"), "Git: Clone Repository…", Module::Git),
    /// 发布当前目录或仓库到 GitHub。
    GitPublishGitHub => (Group::View, t!("cmd-git-publish-github"), "Git: Publish to GitHub…", Module::Git),
    /// 查看当前提交与拉取请求的检查和发布状态。
    GitHubDelivery => (Group::View, t!("cmd-github-delivery"), "GitHub: Pull Requests, Checks and Releases", Module::Git),
    /// 添加远程仓库。
    GitAddRemote => (Group::View, t!("cmd-git-add-remote"), "Git: Add Remote…", Module::Git),
    /// 管理远程仓库（查看地址、编辑、重命名、移除）。
    GitManageRemotes => (Group::View, t!("cmd-git-manage-remotes"), "Git: Manage Remotes…", Module::Git),
    /// 登录 GitHub 账号。
    GitSignInGitHub => (Group::View, t!("cmd-git-sign-in-github"), "Git: Sign In to GitHub…", Module::Git),
    /// 管理 Git 托管账号与已保存凭据。
    GitManageAccounts => (Group::View, t!("cmd-git-manage-accounts"), "Git: Manage Accounts & Credentials…", Module::Git),
    /// 在当前目录中初始化仓库。
    GitInit => (Group::View, t!("cmd-git-init"), "Git: Initialize Repository", Module::Git),
    /// 打开提交视图并展开位置选择器。
    GitSwitchRepository => (Group::View, t!("cmd-git-switch-repository"), "Git: Switch Repository", Module::Git),
    GitAddRepository => (Group::View, t!("cmd-git-add-repository"), "Git: Add Repository…", Module::Git),
    GitSwitchWorktree => (Group::View, t!("cmd-git-switch-worktree"), "Git: Switch Worktree…", Module::Git),
    GitNewWorktree => (Group::View, t!("cmd-git-new-worktree"), "Git: New Worktree…", Module::Git),
    /// 展开分支选择器（提交视图里从分支行，否则从状态栏）。
    GitSwitchBranch => (Group::View, t!("cmd-git-switch-branch"), "Git: Switch Branch…", Module::Git),
    /// 打开新建分支的对话框（从当前分支）。
    GitNewBranch => (Group::View, t!("cmd-git-new-branch"), "Git: New Branch…", Module::Git),
    /// 获取远程仓库的更新。
    GitFetch => (Group::View, t!("cmd-git-fetch"), "Git: Fetch", Module::Git),
    /// 拉取当前分支的上游。
    GitPull => (Group::View, t!("cmd-git-pull"), "Git: Pull", Module::Git),
    /// 拉取当前分支的上游并变基。
    GitPullRebase => (Group::View, t!("cmd-git-pull-rebase"), "Git: Pull with Rebase", Module::Git),
    /// 打开拉取对话框：选远程和分支拉取到当前分支。
    GitPullFrom => (Group::View, t!("cmd-git-pull-from"), "Git: Pull From…", Module::Git),
    /// 推送当前分支（没有上游时推上去并设为上游）。
    GitPush => (Group::View, t!("cmd-git-push"), "Git: Push", Module::Git),
    /// 打开推送对话框：选远程和目标分支推送。
    GitPushTo => (Group::View, t!("cmd-git-push-to"), "Git: Push To…", Module::Git),
    /// 和上游同步：先拉取再推送。
    GitSync => (Group::View, t!("cmd-git-sync"), "Git: Sync", Module::Git),
    /// 储藏工作区里的更改（输入说明）。
    GitStash => (Group::View, t!("cmd-git-stash"), "Git: Stash Changes…", Module::Git),
    /// 把全部更改加入暂存区，未跟踪的文件除外。
    GitStageAll => (Group::View, t!("cmd-git-stage-all"), "Git: Stage All Changes", Module::Git),
    /// 把暂存区中的全部内容移出暂存区。
    GitUnstageAll => (Group::View, t!("cmd-git-unstage-all"), "Git: Unstage All Changes", Module::Git),
    /// 把当前文件的更改加入暂存区。
    GitStageFile => (Group::View, t!("cmd-git-stage-file"), "Git: Stage Current File", Module::Git),
    GitFileHistory => (Group::View, t!("cmd-git-file-history"), "Git: Show File History", Module::Git),
    /// 将当前文件与指定分支或标签中的版本比较。
    GitCompareWithBranch => (Group::View, t!("cmd-git-compare-with-branch"), "Git: Compare with Branch…", Module::Git),
    /// 当前文件中选中的几行的历史。
    GitSelectionHistory => (Group::View, t!("cmd-git-selection-history"), "Git: Show History for Selection", Module::Git),
    GitBlame => (Group::View, t!("cmd-git-blame"), "Git: Toggle Blame", Module::Git),
    ShowCommit => (Group::View, t!("cmd-show-commit"), "Git: Commit", Module::Git),
    GitRevertChange => (Group::View, t!("cmd-git-revert-change"), "Git: Revert Change", Module::Git),
    ToggleTerminal => (Group::View, t!("cmd-toggle-terminal"), "Toggle Terminal", Module::Terminal),
    /// 显示或隐藏终端面板，与焦点位置无关。
    ToggleTerminalPanel => (Group::View, t!("cmd-toggle-terminal-panel"), "Terminal: Toggle Panel", Module::Terminal),
    /// 启用终端模块；模块关闭时列出，使内置终端可以从命令面板找到。
    EnableTerminal => (Group::View, t!("cmd-enable-terminal"), "Terminal: Enable Built-in Terminal"),
    /// 运行当前选中的配置；运行中时重新运行。
    ShowServices => (Group::View, t!("cmd-show-services"), "Show Services and Ports", Module::Terminal),
    SetupWorktree => (Group::View, t!("cmd-worktree-setup"), "Set Up Worktree Environment", Module::Terminal),
    RunConfiguration => (Group::View, t!("cmd-run-configuration"), "Run Configuration", Module::Terminal),
    /// 在终端中运行当前标签的文件（见 `App::run_active_file`）。
    RunCurrentFile => (Group::View, t!("cmd-run-current-file"), "Run Current File", Module::Terminal),
    /// 选择运行按钮和新建的终端使用的 Python 解释器（见 `App::open_python_picker`）。
    SelectPythonInterpreter => (Group::View, t!("cmd-select-python-interpreter"), "Select Python Interpreter", Module::Terminal),
    /// 停止当前选中的配置。
    StopConfiguration => (Group::View, t!("cmd-stop-configuration"), "Stop Configuration", Module::Terminal),
    /// 打开运行配置文件。
    EditRunConfigurations => (Group::View, t!("cmd-edit-run-configurations"), "Edit Run Configurations", Module::Terminal),
    ClearTerminal => (Group::View, t!("cmd-clear-terminal"), "Terminal: Clear", Module::Terminal),
    /// 复制终端的选区。
    TerminalCopy => (Group::View, t!("cmd-terminal-copy"), "Terminal: Copy", Module::Terminal),
    /// 把剪贴板粘贴到终端（见 `App::terminal_paste`）。
    TerminalPaste => (Group::View, t!("cmd-terminal-paste"), "Terminal: Paste", Module::Terminal),
    NewTerminal => (Group::View, t!("cmd-new-terminal"), "New Terminal", Module::Terminal),
    /// 在当前编辑器窗格新建终端，不打开终端面板（见 `App::new_editor_terminal`）。
    NewEditorTerminal => (Group::View, t!("cmd-new-editor-terminal"), "Terminal: New in Editor Area", Module::Terminal),
    CloseTerminal => (Group::View, t!("cmd-close-terminal"), "Terminal: Close Tab", Module::Terminal),
    NextTerminal => (Group::View, t!("cmd-next-terminal"), "Terminal: Next Tab", Module::Terminal),
    PreviousTerminal => (Group::View, t!("cmd-previous-terminal"), "Terminal: Previous Tab", Module::Terminal),
    SplitTerminal => (Group::View, t!("cmd-split-terminal"), "Terminal: Split", Module::Terminal),
    /// 把当前终端标签移到编辑区，保留运行中的程序。
    MoveTerminalToEditor => (Group::View, t!("cmd-move-terminal-to-editor"), "Terminal: Move to Editor Area", Module::Terminal),
    /// 把编辑区中的终端标签移回终端面板。
    MoveTerminalToPanel => (Group::View, t!("cmd-move-terminal-to-panel"), "Terminal: Move to Panel", Module::Terminal),
    NextTerminalPane => (Group::View, t!("cmd-next-terminal-pane"), "Terminal: Focus Next Pane", Module::Terminal),
    PreviousTerminalPane => (Group::View, t!("cmd-previous-terminal-pane"), "Terminal: Focus Previous Pane", Module::Terminal),
    FocusTerminal1 => (Group::View, t!("cmd-terminal-1"), "Terminal: Focus Tab 1", Module::Terminal),
    FocusTerminal2 => (Group::View, t!("cmd-terminal-2"), "Terminal: Focus Tab 2", Module::Terminal),
    FocusTerminal3 => (Group::View, t!("cmd-terminal-3"), "Terminal: Focus Tab 3", Module::Terminal),
    FocusTerminal4 => (Group::View, t!("cmd-terminal-4"), "Terminal: Focus Tab 4", Module::Terminal),
    FocusTerminal5 => (Group::View, t!("cmd-terminal-5"), "Terminal: Focus Tab 5", Module::Terminal),
    FocusTerminal6 => (Group::View, t!("cmd-terminal-6"), "Terminal: Focus Tab 6", Module::Terminal),
    FocusTerminal7 => (Group::View, t!("cmd-terminal-7"), "Terminal: Focus Tab 7", Module::Terminal),
    FocusTerminal8 => (Group::View, t!("cmd-terminal-8"), "Terminal: Focus Tab 8", Module::Terminal),
    FocusTerminal9 => (Group::View, t!("cmd-terminal-9"), "Terminal: Focus Tab 9", Module::Terminal),
    FindInTerminal => (Group::View, t!("cmd-find-in-terminal"), "Terminal: Find", Module::Terminal),
    MaximizeTerminal => (Group::View, t!("cmd-maximize-terminal"), "Terminal: Maximize Panel", Module::Terminal),
    /// 把终端翻到回滚缓冲的最上面。
    ScrollTerminalTop => (Group::View, t!("cmd-scroll-terminal-top"), "Terminal: Scroll to Top", Module::Terminal),
    /// 把终端翻回最新的输出。
    ScrollTerminalBottom => (Group::View, t!("cmd-scroll-terminal-bottom"), "Terminal: Scroll to Bottom", Module::Terminal),
    ToggleTerminalPosition => (Group::View, t!("cmd-toggle-terminal-position"), "Terminal: Toggle Panel Position", Module::Terminal),
    InstallShellCommand => (Group::General, t!("cmd-install-shell-command"), "Shell Command: Install inlay Command"),
    UninstallShellCommand => (Group::General, t!("cmd-uninstall-shell-command"), "Shell Command: Uninstall inlay Command"),
    RenameTerminal => (Group::View, t!("cmd-rename-terminal"), "Terminal: Rename", Module::Terminal),
    PreviousCommand => (Group::View, t!("cmd-previous-command"), "Terminal: Previous Command", Module::Terminal),
    NextCommand => (Group::View, t!("cmd-next-command"), "Terminal: Next Command", Module::Terminal),
    FoldOutput => (Group::View, t!("cmd-fold-output"), "Terminal: Fold Command Output", Module::Terminal),
    UnfoldOutput => (Group::View, t!("cmd-unfold-output"), "Terminal: Unfold Command Output", Module::Terminal),
    NextError => (Group::View, t!("cmd-next-error"), "Terminal: Next Error", Module::Terminal),
    PreviousError => (Group::View, t!("cmd-previous-error"), "Terminal: Previous Error", Module::Terminal),
    SendToTerminal => (Group::View, t!("cmd-send-to-terminal"), "Terminal: Run Selected Text", Module::Terminal),
}

pub use inlay_modules::Module;

impl Action {
    /// 按显示顺序聚焦第 1 至第 9 个终端的命令，供数字键绑定和编号查询共用。
    pub const TERMINAL_FOCUS: [Self; 9] = [
        Self::FocusTerminal1,
        Self::FocusTerminal2,
        Self::FocusTerminal3,
        Self::FocusTerminal4,
        Self::FocusTerminal5,
        Self::FocusTerminal6,
        Self::FocusTerminal7,
        Self::FocusTerminal8,
        Self::FocusTerminal9,
    ];

    /// 按顺序切到编辑区第 1 至第 9 个标签页的命令，供数字键绑定和编号查询共用。
    pub const TAB_FOCUS: [Self; 9] = [
        Self::FocusTab1,
        Self::FocusTab2,
        Self::FocusTab3,
        Self::FocusTab4,
        Self::FocusTab5,
        Self::FocusTab6,
        Self::FocusTab7,
        Self::FocusTab8,
        Self::FocusTab9,
    ];

    /// 编号命令在面板中的入口。执行、快捷键和最近记录仍使用单独的动作。
    pub fn numbered(self) -> Option<(&'static [Self], &'static str)> {
        match self {
            Self::FocusTab1
            | Self::FocusTab2
            | Self::FocusTab3
            | Self::FocusTab4
            | Self::FocusTab5
            | Self::FocusTab6
            | Self::FocusTab7
            | Self::FocusTab8
            | Self::FocusTab9 => Some((&Self::TAB_FOCUS, t!("cmd-family-tab"))),
            Self::FocusTerminal1
            | Self::FocusTerminal2
            | Self::FocusTerminal3
            | Self::FocusTerminal4
            | Self::FocusTerminal5
            | Self::FocusTerminal6
            | Self::FocusTerminal7
            | Self::FocusTerminal8
            | Self::FocusTerminal9 => Some((&Self::TERMINAL_FOCUS, t!("cmd-family-terminal"))),
            Self::MarkdownHeading1
            | Self::MarkdownHeading2
            | Self::MarkdownHeading3
            | Self::MarkdownHeading4
            | Self::MarkdownHeading5
            | Self::MarkdownHeading6 => Some((
                &[
                    Self::MarkdownHeading1,
                    Self::MarkdownHeading2,
                    Self::MarkdownHeading3,
                    Self::MarkdownHeading4,
                    Self::MarkdownHeading5,
                    Self::MarkdownHeading6,
                ],
                t!("cmd-family-heading"),
            )),
            Self::FoldLevel1
            | Self::FoldLevel2
            | Self::FoldLevel3
            | Self::FoldLevel4
            | Self::FoldLevel5
            | Self::FoldLevel6
            | Self::FoldLevel7 => Some((
                &[
                    Self::FoldLevel1,
                    Self::FoldLevel2,
                    Self::FoldLevel3,
                    Self::FoldLevel4,
                    Self::FoldLevel5,
                    Self::FoldLevel6,
                    Self::FoldLevel7,
                ],
                t!("cmd-family-fold"),
            )),
            _ => None,
        }
    }

    /// 返回切换标签页命令的标签下标（从 0 起），其他命令返回 `None`。
    pub fn tab_index(self) -> Option<usize> {
        Self::TAB_FOCUS.iter().position(|action| *action == self)
    }

    /// 返回终端聚焦命令的标签下标（从 0 起），其他命令返回 `None`。
    pub fn terminal_index(self) -> Option<usize> {
        Self::TERMINAL_FOCUS
            .iter()
            .position(|action| *action == self)
    }

    /// 返回命令在配置文件中的名字：变体名，首字母小写（如 `quickOpen`）。
    pub fn id(self) -> String {
        let name = format!("{self:?}");
        let mut chars = name.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_ascii_lowercase().to_string() + chars.as_str()
        })
    }

    /// 按配置文件中的名字 `id` 返回命令；不认识时返回 `None`。
    pub fn from_id(id: &str) -> Option<Action> {
        let mut bytes = id.bytes();
        let first = bytes.next()?;
        if !first.is_ascii_lowercase() {
            return None;
        }
        let rest = &id[1..];
        ACTIONS.iter().copied().find(|action| {
            let name = action.variant_name();
            name.as_bytes()[0].to_ascii_lowercase() == first && &name[1..] == rest
        })
    }

    /// 返回没有预设快捷键时，自定义绑定的生效范围。
    pub(crate) fn unbound_scope(self) -> super::When {
        match self {
            Self::CopyAsPrompt => super::When::Tree,
            Self::CopySelectionAsPrompt | Self::DiffCopyToLeft | Self::DiffCopyToRight => {
                super::When::Editor
            }
            _ => super::When::Global,
        }
    }

    /// 是否是在差异里导航的命令：跳到改动、切换文件。
    pub fn navigates_diff(self) -> bool {
        use Action::*;
        matches!(
            self,
            NextDifference | PreviousDifference | NextDiffFile | PreviousDiffFile
        )
    }

    /// 是否为只在编辑 Markdown 时可用的命令：行内格式、段落类型、插入块和链接，以及专注、
    /// 打字机模式。
    pub fn markdown_only(self) -> bool {
        use Action::*;
        matches!(
            self,
            MarkdownBold
                | MarkdownNavigate
                | MarkdownMoveUp
                | MarkdownMoveDown
                | MarkdownStatistics
                | MarkdownItalic
                | MarkdownCode
                | MarkdownStrikethrough
                | MarkdownHighlight
                | MarkdownHeading1
                | MarkdownHeading2
                | MarkdownHeading3
                | MarkdownHeading4
                | MarkdownHeading5
                | MarkdownHeading6
                | MarkdownParagraph
                | MarkdownQuote
                | MarkdownOrderedList
                | MarkdownBulletList
                | MarkdownToggleTask
                | MarkdownCodeBlock
                | MarkdownMathBlock
                | MarkdownTable
                | MarkdownLink
                | MarkdownImage
                | MarkdownFocusMode
                | MarkdownTypewriterMode
                | MarkdownPastePlain
        )
    }

    /// 光标在差异标签右侧时，是否把命令交给右侧对应的源文档执行。
    ///
    /// 「编辑」分组的命令默认交给右侧，另加保存和「选中全部匹配」。不交的有：等同于方向键、删除键
    /// 的命令（照真的按键处理），只作用于视图的滚到中间、折叠与书签，改整份文件设置的缩进、换行符
    /// 和语言模式命令，以及另开差异的比较命令。
    pub fn edits_in_diff(self) -> bool {
        use Action::*;
        match self {
            Save | SaveWithoutFormatting | SelectAllMatches => true,
            Fold
            | Unfold
            | ToggleFold
            | FoldRecursively
            | UnfoldRecursively
            | FoldAll
            | UnfoldAll
            | FoldLevel1
            | FoldLevel2
            | FoldLevel3
            | FoldLevel4
            | FoldLevel5
            | FoldLevel6
            | FoldLevel7
            | ToggleBookmark
            | NextBookmark
            | PreviousBookmark
            | ListBookmarks
            | ClearBookmarks
            | IndentUsingSpaces
            | IndentUsingTabs
            | ConvertIndentationToSpaces
            | ConvertIndentationToTabs
            | DetectIndentation
            | ChangeEndOfLine
            | ChangeLanguageMode
            | CopySelectionAsPrompt
            | CompareWithClipboard
            | CompareWithSaved
            | MarkdownCheckLinks
            | MarkdownNavigate
            | MarkdownMoveUp
            | MarkdownMoveDown
            | MarkdownStatistics
            | ReviewBatch
            | UndoBatch
            | WorkspaceCheckpoints
            | LocalHistory
            | CursorLeft
            | CursorRight
            | CursorUp
            | CursorDown
            | CursorHome
            | CursorEnd
            | DeleteLeft
            | DeleteRight
            | ScrollToCenter
            | MarkdownBold
            | MarkdownItalic
            | MarkdownCode
            | MarkdownStrikethrough
            | MarkdownHighlight
            | MarkdownHeading1
            | MarkdownHeading2
            | MarkdownHeading3
            | MarkdownHeading4
            | MarkdownHeading5
            | MarkdownHeading6
            | MarkdownParagraph
            | MarkdownQuote
            | MarkdownOrderedList
            | MarkdownBulletList
            | MarkdownToggleTask
            | MarkdownCodeBlock
            | MarkdownMathBlock
            | MarkdownTable
            | MarkdownLink
            | MarkdownImage
            | MarkdownFocusMode
            | LatexFocusMode
            | MarkdownTypewriterMode
            | MarkdownPastePlain => false,
            _ => self.group() == Group::Edit,
        }
    }

    /// 焦点在终端里时，带 ⌘ 的全局快捷键是否还作用于这个命令。
    ///
    /// 编辑和查找的命令针对编辑区里的文档，在终端里按下不能改到看不见的文档，交给终端
    /// （粘贴由终端自己处理；复制、全选在终端里另有绑定）。按最近使用切换标签页的两个方向都
    /// 交给终端：其默认键单按 `Ctrl`，正向本来就交给终端程序。
    pub fn reaches_terminal(self) -> bool {
        let switch = matches!(self, Action::SwitchTab | Action::SwitchTabBack);
        self == Action::Paste || !switch && !matches!(self.group(), Group::Edit | Group::Find)
    }

    /// 是否在命令面板中列出。
    ///
    /// 不列出的命令：命令面板自身（`ShowCommands`）、`RecordKeys`、剪贴板命令、`Quit`、等同于
    /// 方向键和删除键的命令，以及
    /// 只在特定位置有意义、离开该位置就无法执行的命令（文件树中选中的项、查找条和搜索面板的
    /// 开关与翻页）。
    pub fn in_palette(self) -> bool {
        use Action::*;
        !matches!(
            self,
            ShowCommands
                | RecordKeys
                | Cut
                | Copy
                | Paste
                | TerminalCopy
                | TerminalPaste
                | FindNext
                | FindPrevious
                | ReplaceOne
                | ReplaceAll
                | SelectAllMatches
                | ColumnSelectUp
                | ColumnSelectDown
                | ColumnSelectLeft
                | ColumnSelectRight
                | CursorLeft
                | CursorRight
                | CursorUp
                | CursorDown
                | CursorHome
                | CursorEnd
                | CursorLineStart
                | CursorLineEnd
                | DeleteLeft
                | DeleteRight
                | ToggleCase
                | ToggleWord
                | ToggleRegex
                | ReplaceAllInFiles
                | NextResult
                | PreviousResult
                | CopyAsPrompt
                | RenameFile
                | DeleteFile
                | DeleteFilePermanently
                | OpenSelected
                | PreviewSelected
                | FindInFolder
                | Quit
        )
    }
}
