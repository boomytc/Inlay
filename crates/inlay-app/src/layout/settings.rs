//! 设置卡片的几何：分类、各项设置的行和控件、快捷键一页。

use super::*;

use std::borrow::Cow;

use inlay_config::AutoPair;
use inlay_i18n::t;

mod about;
mod choices;
mod controls;
mod keys;
mod nav;
mod pages;

pub use about::*;
pub use choices::*;
pub use controls::*;
pub use keys::*;
pub use pages::*;

/// 设置页中随状态列出的行：格式化页的各语言，Vim 分组下与快捷键冲突的键。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listed {
    /// 已安装的声明式扩展数量，含停用项。
    pub extensions: usize,
    pub vim: bool,
    pub remote: bool,
    /// 「格式化工具」一组列出的语言 id。
    pub format: Vec<&'static str>,
    /// Some 表示有待导入的主题，值表示已有同名用户主题。
    pub theme_import: Option<bool>,
    /// 「修复工具」一组列出的语言 id。
    pub fix: Vec<&'static str>,
    /// 「服务器」一组列出的各行：（语言 id，该语言的第几个服务器）。语言包括配置了命令的、内置
    /// 服务器已安装的，以及在设置中加入的。
    pub lsp: Vec<(&'static str, usize)>,
    /// 「快捷键冲突」一组列出的键：与 `Ctrl` 组合、Vim 有命令、编辑区也有快捷键的字符；Vim 模式
    /// 关闭时为空，不列出这一组。
    pub vim_keys: Vec<char>,
}

/// 一页中的一组设置项，共用一块底色，可以带标题。
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// 组标题；为 `None` 时不显示标题。
    pub title: Option<&'static str>,
    /// 组内的设置项，从上到下排列。
    pub items: Vec<Setting>,
    /// 所属已关闭模块的开关设置项；为 `Some` 时表示该分组来自已关闭模块（搜索时灰显并附一键启用）。
    pub disabled_module: Option<Setting>,
}

/// 统一声明 [`Setting`] 单元变体及其配置键、名称与说明文字，消除四处重复的百项 `match` 表。
macro_rules! define_settings {
    (
        unit: {
            $(
                $(#[$meta:meta])*
                $name:ident => ($key:tt, $label:expr, $desc:tt)
            ),+ $(,)?
        }
        tuple: {
            $(
                $(#[$tmeta:meta])*
                $tname:ident($($tty:ty),+)
            ),+ $(,)?
        }
    ) => {
        /// 一个设置项。
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub enum Setting {
            $(
                $(#[$meta])*
                $name,
            )+
            $(
                $(#[$tmeta])*
                $tname($($tty),+),
            )+
        }

        impl Setting {
            fn unit_key(self) -> Option<&'static str> {
                match self {
                    $(Self::$name => define_settings!(@opt $key),)+
                    _ => None,
                }
            }

            fn unit_label(self) -> Option<&'static str> {
                match self {
                    $(Self::$name => Some($label),)+
                    _ => None,
                }
            }

            fn unit_description(self) -> Option<&'static str> {
                match self {
                    $(Self::$name => define_settings!(@opt $desc),)+
                    _ => None,
                }
            }
        }
    };
    (@opt _) => { None };
    (@opt $val:expr) => { Some($val) };
}

define_settings! {
    unit: {
        /// 主题。
        Theme => ("theme", t!("settings-theme"), _),
        /// 浅色外观时用的主题。
        LightTheme => ("lightTheme", t!("settings-light-theme"), _),
        /// 深色外观时用的主题。
        DarkTheme => ("darkTheme", t!("settings-dark-theme"), _),
        /// 界面语言。
        #[default]
        Language => ("language", t!("settings-language"), _),
        /// 编辑区字体。
        EditorFont => ("editor.font", t!("settings-editor-font"), _),
        /// 编辑区字号。
        EditorSize => ("editor.size", t!("settings-editor-size"), _),
        /// 编辑区行高与字号之比（`editor.lineHeight`）。
        EditorLineHeight => ("editor.lineHeight", t!("settings-editor-line-height"), _),
        /// 编辑区字重（`editor.fontWeight`）。
        EditorFontWeight => ("editor.fontWeight", t!("settings-editor-font-weight"), _),
        /// 编辑区的连字（`editor.fontLigatures`）。
        EditorLigatures => ("editor.fontLigatures", t!("settings-editor-ligatures"), (t!("settings-editor-ligatures-desc"))),
        /// 代码注释使用斜体（`editor.italicComments`）。
        ItalicComments => ("editor.italicComments", t!("settings-italic-comments"), (t!("settings-italic-comments-desc"))),
        /// Tab 宽度。
        TabWidth => ("editor.tabWidth", t!("settings-tab-width"), _),
        /// 自动保存。
        AutoSave => ("editor.autoSave", t!("settings-auto-save"), (t!("settings-auto-save-desc"))),
        /// 热退出：退出时不逐个询问是否保存，下次打开时恢复未保存的修改。
        HotExit => ("editor.hotExit", t!("settings-hot-exit"), (t!("settings-hot-exit-desc"))),
        /// 关闭窗口或退出前先确认。
        ConfirmClose => ("editor.confirmClose", t!("settings-confirm-close"), (t!("settings-confirm-close-desc"))),
        /// macOS 上关闭最后一个窗口时退出应用（`editor.quitOnLastWindowClose`）。
        QuitOnLastWindowClose => ("editor.quitOnLastWindowClose", t!("settings-quit-on-last-window-close"), (t!("settings-quit-on-last-window-close-desc"))),
        /// 没有打开目录的窗口关闭最后一个标签后随之关闭（`editor.closeWhenEmpty`）。
        CloseWhenEmpty => ("editor.closeWhenEmpty", t!("settings-close-when-empty"), (t!("settings-close-when-empty-desc"))),
        /// 启动时打开上次退出时打开的目录和标签。
        RestoreFolder => ("editor.restoreFolder", t!("settings-restore-folder"), (t!("settings-restore-folder-desc"))),
        /// 启动时没有可恢复的内容时新建文件（`editor.newFileOnStartup`）。
        NewFileOnStartup => ("editor.newFileOnStartup", t!("settings-new-file-on-startup"), (t!("settings-new-file-on-startup-desc"))),
        /// 新建文件的默认语言（`editor.defaultLanguage`）。
        DefaultLanguage => ("editor.defaultLanguage", t!("settings-default-language"), (t!("settings-default-language-desc"))),
        /// 粘贴时按内容识别语言（`editor.detectLanguageOnPaste`）。
        DetectLanguageOnPaste => ("editor.detectLanguageOnPaste", t!("settings-detect-language-on-paste"), (t!("settings-detect-language-on-paste-desc"))),
        /// 拖动选中的文字来移动或复制（`editor.dragAndDrop`）。
        DragAndDrop => ("editor.dragAndDrop", t!("settings-drag-and-drop"), (t!("settings-drag-and-drop-desc"))),
        /// 粘滞滚动：滚动时在编辑区顶部钉住当前所在的函数、类和标题。
        StickyScroll => ("editor.stickyScroll", t!("settings-sticky-scroll"), (t!("settings-sticky-scroll-desc"))),
        /// 编辑区光标的形状（`editor.cursorStyle`）。
        CursorStyle => ("editor.cursorStyle", t!("settings-cursor-style"), (t!("settings-cursor-style-desc"))),
        /// 光标是否闪烁（`editor.cursorBlinking`）。
        CursorBlinking => ("editor.cursorBlinking", t!("settings-cursor-blinking"), (t!("settings-cursor-blinking-desc"))),
        /// 光标移动时滑到新位置的方式。
        SmoothCaret => ("editor.smoothCaretMovement", t!("settings-smooth-caret"), (t!("settings-smooth-caret-desc"))),
        /// Vim 模式。
        VimMode => ("vim.enabled", t!("settings-vim-mode"), (t!("settings-vim-mode-desc"))),
        /// Vim 模式下无名寄存器与系统剪贴板的同步方式。
        VimClipboard => ("vim.clipboard", t!("settings-vim-clipboard"), (t!("settings-vim-clipboard-desc"))),
        /// Vim 模式下的相对行号。
        VimRelativeNumber => ("vim.relativeNumber", t!("settings-vim-relative-number"), (t!("settings-vim-relative-number-desc"))),
        /// Vim 模式下复制之后高亮被复制的范围。
        VimYankHighlight => ("vim.yankHighlight", t!("settings-vim-yank-highlight"), (t!("settings-vim-yank-highlight-desc"))),
        /// 自动换行。
        WordWrap => ("editor.wordWrap", t!("settings-word-wrap"), (t!("settings-word-wrap-desc"))),
        /// 长行参考线所在的列（`editor.rulers`）。
        EditorRulers => ("editor.rulers", t!("settings-editor-rulers"), (t!("settings-editor-rulers-desc"))),
        /// 在行尾标出换行符（`editor.renderLineEndings`）。
        RenderLineEndings => ("editor.renderLineEndings", t!("settings-render-line-endings"), (t!("settings-render-line-endings-desc"))),
        /// CSV、TSV 按列对齐显示。
        AlignColumns => ("editor.alignColumns", t!("settings-align-columns"), (t!("settings-align-columns-desc"))),
        /// 超长行显示全部内容（`wholeLines`）。
        WholeLines => ("editor.wholeLines", t!("settings-whole-lines"), (t!("settings-whole-lines-desc"))),
        /// 编辑区右侧的缩略图。
        Minimap => ("editor.minimap", t!("settings-minimap"), (t!("settings-minimap-desc"))),
        /// 在行号栏标出未保存的修改（`editor.markUnsavedChanges`）。
        UnsavedChanges => ("editor.markUnsavedChanges", t!("settings-unsaved-changes"), (t!("settings-unsaved-changes-desc"))),
        /// 大纲：当前文件的符号列表。
        Outline => ("editor.outline", t!("settings-outline"), (t!("settings-outline-desc"))),
        /// 大纲的位置：侧栏文件视图的底部，或编辑区右侧（`editor.outlinePosition`）。
        OutlinePosition => ("editor.outlinePosition", t!("settings-outline-position"), (t!("settings-outline-position-desc"))),
        /// 显示行号。
        LineNumbers => ("editor.lineNumbers", t!("settings-line-numbers"), (t!("settings-line-numbers-desc"))),
        /// 差异单栏显示。
        DiffInline => ("editor.diffInline", t!("settings-diff-inline"), (t!("settings-diff-inline-desc"))),
        /// 差异中折叠较长的未更改内容。
        DiffCollapse => ("editor.diffCollapseUnchanged", t!("settings-diff-collapse"), (t!("settings-diff-collapse-desc"))),
        /// 何时显示空格和制表符。
        RenderWhitespace => ("editor.renderWhitespace", t!("settings-render-whitespace"), (t!("settings-render-whitespace-desc"))),
        /// 竖向括号对引导线（`editor.bracketPairGuides`）。
        BracketGuides => ("editor.bracketPairGuides", t!("settings-bracket-guides"), (t!("settings-bracket-guides-desc"))),
        /// 横向括号对引导线（`editor.bracketPairGuidesHorizontal`）。
        BracketGuidesHorizontal => ("editor.bracketPairGuidesHorizontal", t!("settings-bracket-guides-horizontal"), (t!("settings-bracket-guides-horizontal-desc"))),
        /// 用激活色高亮光标所在的括号对（`editor.highlightActiveBracketPair`）。
        HighlightActiveBracketPair => ("editor.highlightActiveBracketPair", t!("settings-highlight-active-bracket-pair"), (t!("settings-highlight-active-bracket-pair-desc"))),
        /// 显示状态栏。
        StatusBar => ("editor.statusBar", t!("settings-status-bar"), (t!("settings-status-bar-desc"))),
        /// 在编辑区顶部显示路径导航栏（`editor.breadcrumbs`）。
        Breadcrumbs => ("editor.breadcrumbs", t!("settings-breadcrumbs"), (t!("settings-breadcrumbs-desc"))),
        /// 编辑器的标签按文件名加宽，不截短文件名。
        FullTabNames => ("editor.fullTabNames", t!("settings-full-tab-names"), (t!("settings-full-tab-names-desc"))),
        /// 双击编辑器的标签时关闭该标签（`editor.closeTabOnDoubleClick`）。
        CloseTabOnDoubleClick => ("editor.closeTabOnDoubleClick", t!("settings-close-tab-on-double-click"), (t!("settings-close-tab-on-double-click-desc"))),
        /// 双击标签栏的空白处新建未命名文件（`editor.newFileOnDoubleClick`）。
        NewFileOnDoubleClick => ("editor.newFileOnDoubleClick", t!("settings-new-file-on-double-click"), (t!("settings-new-file-on-double-click-desc"))),
        /// 记住窗口大小和位置。
        RestoreWindow => ("editor.restoreWindow", t!("settings-restore-window"), (t!("settings-restore-window-desc"))),
        /// 播放界面的过渡动画。
        Animations => ("ui.animations", t!("settings-animations"), (t!("settings-animations-desc"))),
        /// 鼠标滚轮平滑滚动（`editor.smoothScrolling`）。
        SmoothScrolling => ("editor.smoothScrolling", t!("settings-smooth-scrolling"), (t!("settings-smooth-scrolling-desc"))),
        /// 文件树把连续的单子目录合并显示为一行。
        CompactFolders => ("tree.compactFolders", t!("settings-compact-folders"), (t!("settings-compact-folders-desc"))),
        /// 文件树的排序方式（`tree.sortOrder`）。
        TreeSortOrder => ("tree.sortOrder", t!("settings-tree-sort-order"), (t!("settings-tree-sort-order-desc"))),
        /// 鼠标停在文件树的文件上时显示大小和修改时间（`tree.showDetails`）。
        TreeDetails => ("tree.showDetails", t!("settings-tree-details"), (t!("settings-tree-details-desc"))),
        /// 文件树、快速打开和全局搜索排除的条目（`files.exclude`）。
        FilesExclude => ("files.exclude", t!("settings-files-exclude"), (t!("settings-files-exclude-desc"))),
        /// 切换、打开文件时在文件树中定位该文件。
        AutoReveal => ("tree.autoReveal", t!("settings-auto-reveal"), (t!("settings-auto-reveal-desc"))),
        /// 预览标签：在文件树中单击文件时在预览标签中打开。
        PreviewOnClick => ("tree.previewOnClick", t!("settings-preview-on-click"), (t!("settings-preview-on-click-desc"))),
        /// Markdown 预览联网加载网址的图片。
        RemoteImages => ("markdown.remoteImages", t!("settings-remote-images"), (t!("settings-remote-images-desc"))),
        /// Markdown 预览正文的最大宽度（`markdown.textWidth`）。
        TextWidth => ("markdown.textWidth", t!("settings-text-width"), (t!("settings-text-width-desc"))),
        /// 分栏模式下预览所在的一侧。
        SplitPreviewPosition => ("markdown.splitPreviewPosition", t!("settings-split-preview-position"), (t!("settings-split-preview-position-desc"))),
        /// Markdown 预览正文的字体（`markdown.font`）。
        MarkdownFont => ("markdown.font", t!("settings-markdown-font"), _),
        /// Markdown 预览正文的字号（`markdown.size`）。
        MarkdownSize => ("markdown.size", t!("settings-markdown-size"), _),
        /// Markdown 预览显示行号（`markdown.lineNumbers`）。
        MarkdownLineNumbers => ("markdown.lineNumbers", t!("settings-markdown-line-numbers"), (t!("settings-markdown-line-numbers-desc"))),
        /// Markdown 预览中段落里的单个换行按空格连接（`markdown.strictLineBreaks`）。
        MarkdownStrictBreaks => ("markdown.strictLineBreaks", t!("settings-markdown-strict-breaks"), (t!("settings-markdown-strict-breaks-desc"))),
        /// Markdown 预览左侧显示标题目录（`markdown.outline`）。
        MarkdownOutline => ("markdown.outline", t!("settings-markdown-outline"), (t!("settings-markdown-outline-desc"))),
        /// Markdown 预览显示块把手：拖动排序、在上下插入新块（`markdown.drag`）。
        MarkdownDrag => ("markdown.drag", t!("settings-markdown-drag"), (t!("settings-markdown-drag-desc"))),
        /// Markdown 文件的源代码也使用写作快捷键（`markdown.shortcuts`）。
        MarkdownShortcuts => ("markdown.shortcuts", t!("settings-markdown-shortcuts"), (t!("settings-markdown-shortcuts-desc"))),
        /// 编辑 Markdown 时淡化光标所在段落以外的文字（`markdown.focusMode`）。
        MarkdownFocus => ("markdown.focusMode", t!("settings-markdown-focus"), (t!("settings-markdown-focus-desc"))),
        /// 编辑 Markdown 时光标所在的行停在中间（`markdown.typewriterMode`）。
        MarkdownTypewriter => ("markdown.typewriterMode", t!("settings-markdown-typewriter"), (t!("settings-markdown-typewriter-desc"))),
        /// 选中文字后显示格式工具栏（`markdown.selectionToolbar`）。
        MarkdownSelectionToolbar => ("markdown.selectionToolbar", t!("settings-markdown-selection-toolbar"), (t!("settings-markdown-selection-toolbar-desc"))),
        /// 粘贴的图片保存到的目录，相对于 Markdown 文件（`markdown.imageFolder`）。
        MarkdownImageFolder => ("markdown.imageFolder", t!("settings-markdown-image-folder"), (t!("settings-markdown-image-folder-desc"))),
        /// 粘贴的图片的文件名（`markdown.imageName`）。
        MarkdownImageName => ("markdown.imageName", t!("settings-markdown-image-name"), (t!("settings-markdown-image-name-desc"))),
        /// 编译 LaTeX 的程序（`latex.path`）。
        LatexPath => ("latex.path", t!("settings-latex-path"), (t!("settings-latex-path-desc"))),
        /// 编辑 LaTeX 时淡化光标所在段落以外的文字（`latex.focusMode`）。
        LatexFocus => ("latex.focusMode", t!("settings-markdown-focus"), (t!("settings-latex-focus-desc"))),
        /// 定时检查更新。
        CheckUpdates => ("update.autoCheck", t!("settings-check-updates"), (t!("settings-check-updates-desc"))),
        /// 联网命令的代理方式和地址（`network.systemProxy`、`network.proxy`）。
        Proxy => ("network.proxy", t!("settings-proxy"), (t!("settings-proxy-desc"))),
        /// 「关于」页的版本号，只读。
        Version => (_, t!("settings-version"), _),
        /// 「关于」页的更新状态和「检查更新」按钮。
        Updates => (_, t!("settings-updates"), (t!("settings-updates-off"))),
        /// 「关于」页的「更新日志」：在阅读标签中打开，列出各版的更改。
        ReleaseNotes => (_, t!("settings-release-notes"), _),
        /// 「关于」页的官网链接。
        Website => (_, t!("settings-website"), _),
        /// 「关于」页的源代码仓库链接。
        Repository => (_, t!("settings-repository"), _),
        /// 「关于」页的开源许可：许可证名称，链接到许可证全文。
        License => (_, t!("settings-license"), _),
        /// 界面字体。
        UiFont => ("ui.font", t!("settings-ui-font"), _),
        /// 界面字号。
        UiSize => ("ui.size", t!("settings-ui-size"), _),
        /// 全部文字的字重。
        FontWeight => ("ui.fontWeight", t!("settings-font-weight"), _),
        /// 界面缩放（`ui.zoom`）：整个窗口按同一比例放大或缩小。
        Zoom => ("ui.zoom", t!("settings-ui-zoom"), (t!("settings-ui-zoom-desc"))),
        /// 用系统的标题栏和边框，而不是由应用在顶栏中绘制窗口按钮（macOS 以外的平台）。
        SystemTitleBar => ("ui.titleBarStyle", t!("settings-system-title-bar"), (t!("settings-system-title-bar-desc"))),
        /// 保存时删除行尾空白（`files.trimTrailingWhitespace`）。
        TrimTrailingWhitespace => ("files.trimTrailingWhitespace", t!("settings-trim-trailing-whitespace"), (t!("settings-trim-trailing-whitespace-desc"))),
        /// 保存时在文件末尾补换行（`files.insertFinalNewline`）。
        InsertFinalNewline => ("files.insertFinalNewline", t!("settings-insert-final-newline"), (t!("settings-insert-final-newline-desc"))),
        /// 保存时格式化。
        FormatOnSave => ("format.onSave", t!("settings-format-on-save"), (t!("settings-format-on-save-desc"))),
        /// 保存时修复问题。
        FixOnSave => ("format.fixOnSave", t!("settings-fix-on-save"), (t!("settings-fix-on-save-desc"))),
        /// 保存时跳过的语言。
        SkipOnSave => ("format.onSaveExclude", t!("settings-skip-on-save"), (t!("settings-skip-on-save-desc"))),
        /// 为所有项目直接启动语言服务器，不再询问。
        LspAutoStart => ("lsp.autoStart", t!("settings-lsp-auto-start"), (t!("settings-lsp-auto-start-desc"))),
        /// 显示语言服务器的内联提示。
        LspInlayHints => ("lsp.inlayHints", t!("settings-lsp-inlay-hints"), (t!("settings-lsp-inlay-hints-desc"))),
        /// 语言服务器一组下面的「添加语言…」。
        AddLspLanguage => (_, t!("settings-add-language"), _),
        /// 格式化工具一组下面的「添加语言…」。
        AddLanguage => (_, t!("settings-add-language"), _),
        /// 修复工具一组下面的「添加语言…」。
        AddFixLanguage => (_, t!("settings-add-language"), _),
        /// 选择 VS Code 配色来源。
        ImportTheme => (_, t!("theme-import"), _),
        /// 待导入主题的代码示例。
        ThemePreview => (_, t!("theme-import-preview"), _),
        /// 保存为新的主题（同名时另存）。
        SaveTheme => (_, t!("theme-import-save"), _),
        /// 替换预览中已有的同名主题。
        ReplaceTheme => (_, t!("theme-import-replace"), _),
        /// 放弃预览。
        CancelTheme => (_, t!("common-cancel"), _),
        /// 新建终端时运行的 shell（`terminal.shell`）。
        TerminalShell => ("terminal.shell", t!("settings-terminal-shell"), (t!("settings-terminal-shell-desc"))),
        /// 终端面板的位置：编辑区下方或右侧。
        TerminalPosition => ("terminal.position", t!("settings-terminal-position"), _),
        /// 终端标签的位置：顶部或右侧。
        TerminalTabPosition => ("terminal.verticalTabs", t!("settings-terminal-tab-position"), _),
        /// 终端字体。
        TerminalFont => ("terminal.font", t!("settings-terminal-font"), _),
        /// 终端字号。
        TerminalSize => ("terminal.size", t!("settings-terminal-size"), _),
        /// 终端字重（`terminal.fontWeight`）。
        TerminalFontWeight => ("terminal.fontWeight", t!("settings-terminal-font-weight"), _),
        /// 终端默认光标形状（`terminal.cursorStyle`）。
        TerminalCursorStyle => ("terminal.cursorStyle", t!("settings-cursor-style"), (t!("settings-terminal-cursor-style-desc"))),
        /// 终端默认光标是否闪烁（`terminal.cursorBlinking`）。
        TerminalCursorBlinking => ("terminal.cursorBlinking", t!("settings-terminal-cursor-blinking"), (t!("settings-terminal-cursor-blinking-desc"))),
        /// 终端中选中文字时自动复制。
        TerminalCopyOnSelect => ("terminal.copyOnSelect", t!("settings-terminal-copy-on-select"), (t!("settings-terminal-copy-on-select-desc"))),
        /// 在终端里右键单击的作用（`terminal.rightClick`）。
        TerminalRightClick => ("terminal.rightClick", t!("settings-terminal-right-click"), (t!("settings-terminal-right-click-desc"))),
        /// 关闭仍有程序运行的终端标签前确认。
        TerminalConfirmClose => ("terminal.confirmClose", t!("settings-terminal-confirm-close"), (t!("settings-terminal-confirm-close-desc"))),
        /// 重新打开目录时终端先显示上次的输出（`terminal.restoreOutput`）。
        TerminalRestoreOutput => ("terminal.restoreOutput", t!("settings-terminal-restore-output"), (t!("settings-terminal-restore-output-desc"))),
        /// 用户未设置提示符时使用 inlay 的提示符。
        TerminalPrompt => ("terminal.prompt", t!("settings-terminal-prompt"), (t!("settings-terminal-prompt-desc"))),
        /// 注入 shell 集成，按命令分块。
        TerminalShellIntegration => ("terminal.shellIntegration", t!("settings-terminal-shell-integration"), (t!("settings-terminal-shell-integration-desc"))),
        /// 暂停内容增强的快捷键，保留终端管理和复制、粘贴。
        TerminalApplicationPriority => ("terminal.applicationPriority", t!("settings-terminal-application-priority"), (t!("settings-terminal-application-priority-desc"))),
        /// 终端中用作 Meta 键的 ⌥（只在 macOS 上列出）。
        TerminalOptionAsMeta => ("terminal.optionAsMeta", t!("settings-terminal-option-as-meta"), (t!("settings-terminal-option-as-meta-desc"))),
        /// Git 模块的开关。
        GitModule => ("git.enabled", "Git", (t!("settings-git-module-desc"))),
        /// 发布、推送或同步分支前确认（`git.confirmPush`）。
        GitConfirmPush => ("git.confirmPush", t!("settings-git-confirm-push"), (t!("settings-git-confirm-push-desc"))),
        /// 允许记住 HTTP(S) 密码（`git.rememberCredentials`）。
        GitRememberCredentials => ("git.rememberCredentials", t!("settings-git-remember-credentials"), (t!("settings-git-remember-credentials-desc"))),
        /// 克隆与发布默认使用的连接协议（`git.protocol`）。
        GitProtocol => ("git.protocol", t!("settings-git-protocol"), (t!("settings-git-protocol-desc"))),
        /// GitHub / GHE 设备授权流 OAuth Client ID（`git.githubClientId`）。
        GitGithubClientId => ("git.githubClientId", t!("settings-git-github-client-id"), (t!("settings-git-github-client-id-desc"))),
        /// 托管平台账号与已保存凭据管理入口。
        GitAccounts => (_, t!("settings-git-accounts"), (t!("settings-git-accounts-desc"))),
        /// 信任所有仓库的配置（`git.trustAllRepositories`）。
        GitTrustAllRepositories => ("git.trustAllRepositories", t!("settings-git-trust-all"), (t!("settings-git-trust-all-desc"))),
        /// 光标所在行末尾的追溯提示（`git.inlineBlame`）。
        GitInlineBlame => ("git.inlineBlame", t!("settings-git-inline-blame"), (t!("settings-git-inline-blame-desc"))),
        /// 提交视图中的提交历史（`git.commitHistory`）。
        GitCommitHistory => ("git.commitHistory", t!("settings-git-commit-history"), (t!("settings-git-commit-history-desc"))),
        /// 提交视图中的增删行数（`git.lineCounts`）。
        GitLineCounts => ("git.lineCounts", t!("settings-git-line-counts"), (t!("settings-git-line-counts-desc"))),
        /// 定时在后台获取（`git.autoFetch`）。
        GitAutoFetch => ("git.autoFetch", t!("settings-git-auto-fetch"), (t!("settings-git-auto-fetch-desc"))),
        /// 提交视图的更改列表按目录排成树；记在状态文件里，与「⋯」菜单中的是同一个开关。
        GitTree => (_, t!("settings-git-tree"), (t!("settings-git-tree-desc"))),
        /// 点击提交视图中的文件时在「未提交的更改」标签中查看（`git.combinedDiff`）；与差异标题栏
        /// 和「未提交的更改」工具栏上的按钮是同一个开关。
        GitCombinedDiff => ("git.combinedDiff", t!("settings-git-combined-diff"), (t!("settings-git-combined-diff-desc"))),
        /// 点击工作树时在哪个窗口打开它（`git.openWorktree`）。
        GitOpenWorktree => ("git.openWorktree", t!("settings-git-open-worktree"), (t!("settings-git-open-worktree-desc"))),
        /// 日志和文件历史显示在 Git 面板中还是编辑区的标签中（`git.logPlacement`）。
        GitLogPlacement => ("git.logPlacement", t!("settings-git-log-placement"), (t!("settings-git-log-placement-desc"))),
        /// 在打开的目录下查找仓库的层数（`git.repositoryScanDepth`）。
        GitScanDepth => ("git.repositoryScanDepth", t!("settings-git-scan-depth"), (t!("settings-git-scan-depth-desc"))),
        /// 拉取、同步时合并还是变基（`git.pull`）。
        GitPullMode => ("git.pull", t!("settings-git-pull"), (t!("settings-git-pull-desc"))),
        /// 把目录拖进已打开目录的窗口时怎样处理（`dropFolder`）。
        DropFolder => ("editor.dropFolder", t!("settings-drop-folder"), (t!("settings-drop-folder-desc"))),
        /// 「在文件中查找」打开在侧栏还是对话框中。
        FindInFiles => ("editor.findInFiles", t!("settings-find-in-files"), (t!("settings-find-in-files-desc"))),
        /// `git` 程序的路径（`git.path`）；未设置时在 `PATH` 里查找。
        GitPath => ("git.path", t!("settings-git-path"), (t!("settings-git-path-desc"))),
        /// 终端模块的开关。
        TerminalModule => ("terminal.enabled", t!("settings-terminal-module"), _),
        /// 远程模块的开关。
        RemoteModule => ("remote.enabled", t!("settings-remote-module"), (t!("settings-remote-module-desc"))),
        /// 语言服务器模块的开关（`lsp.enabled`）。
        LspModule => ("lsp.enabled", t!("settings-lsp-module"), (t!("settings-lsp-module-desc"))),
        /// 允许记住远程连接的 SSH 登录密码（`remote.rememberPasswords`）。
        RemoteRememberPasswords => ("remote.rememberPasswords", t!("settings-remote-remember-passwords"), (t!("settings-remote-remember-passwords-desc"))),
        /// 资源管理器的右键菜单（Windows），记在注册表里。
        ExplorerMenu => (_, t!("settings-explorer-menu"), (t!("settings-explorer-menu-desc"))),
        /// 把 Inlay 列为各文件类型的候选程序（Windows 上由安装程序装在当前用户之下时）。
        FileAssociations => (_, t!("settings-file-associations"), (t!("settings-file-associations-desc"))),
        /// 把配置文件导出为一个文件。
        ExportSettings => (_, t!("settings-export"), (t!("settings-export-desc"))),
        /// 从用户选择的本地文件夹安装声明资源。
        InstallExtension => (_, t!("settings-extensions-install"), (t!("settings-extensions-hint"))),
        /// 用导出的文件替换当前的配置。
        ImportSettings => (_, t!("settings-import"), (t!("settings-import-desc"))),
        /// 重新运行快速设置引导。
        QuickSetup => (_, t!("settings-quick-setup"), (t!("settings-quick-setup-desc"))),
        /// 键位方案；只在搜索结果中作为一行列出，「快捷键」页顶部另有一份。
        Keymap => (_, t!("settings-keys-keymap"), (t!("settings-keys-keymap-description"))),
        /// 搜索结果中名称或按键与搜索内容相符的命令：点击后在「快捷键」页中查看。
        KeyMatches => (_, t!("settings-key-matches"), (t!("settings-key-matches-desc"))),
        /// 「快捷键」页顶部的搜索框。
        ///
        /// 该页没有设置项，选中这一项即表示停留在该页。
        KeySearch => (_, t!("settings-key-search"), _),
    }
    tuple: {
        /// 某组括号或引号的自动配对开关。
        AutoPair(AutoPair),
        /// 「快捷键冲突」一组中的一行：`Ctrl` 与这个字符的组合交给 Vim 还是编辑器
        /// （`vim.handleKeys`）。
        VimKey(char),
        /// 索引快照中的一项。
        Extension(usize),
        /// 某种语言（语言 id）的格式化命令。
        FormatCommand(&'static str),
        /// 某种语言（语言 id）的第几个语言服务器（从 0 起，0 为主服务器）的命令。
        LspCommand(&'static str, usize),
        /// 某种语言（语言 id）的修复命令。
        FixCommand(&'static str),
        /// 深色（`true`）或浅色主题列表下面的「新建主题」。
        NewTheme(bool),
    }
}

impl Setting {
    /// 名称、配置键或说明中是否含有 `query`；比较时不区分大小写。
    pub fn matches(self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        let query = query.as_str();
        let has = |text: &str| text.to_lowercase().contains(query);
        // 语言服务器的一行同样按内置服务器的名称查找。
        let server = match self {
            Setting::LspCommand(id, _) => inlay_lsp::servers_for(id).any(|server| has(server.name)),
            _ => false,
        };
        server
            || has(self.label())
            || self.key().is_some_and(has)
            || self.description().is_some_and(|text| has(&text))
    }

    /// 返回搜索 `query` 时列出的可交互设置项（不含已关闭模块的灰显分组），顺序与搜索结果中
    /// 从上到下的顺序相同（见 [`search_sections`]）；键盘上下移动按此顺序进行。
    pub fn found(query: &str, listed: &Listed, modules: Modules) -> Vec<Setting> {
        (search_sections(query, listed, modules).into_iter())
            .filter(|section| section.disabled_module.is_none())
            .flat_map(|section| section.items)
            .collect()
    }

    /// 返回列出的各页（见 [`SettingsPage::listed`]）的全部设置项，顺序为从第一页到最后一页、
    /// 每页从上到下。
    ///
    /// 键盘上下移动按此顺序进行，越过一页的首尾时切换到相邻页。
    pub fn all(listed: &Listed, modules: Modules) -> Vec<Setting> {
        SettingsPage::listed(modules)
            .flat_map(|page| match page {
                // 「快捷键」页没有设置项，移动到该页即选中该页的搜索框。
                SettingsPage::Keys => vec![Setting::KeySearch],
                page => page
                    .sections(listed)
                    .into_iter()
                    .flat_map(|section| section.items)
                    .collect(),
            })
            .collect()
    }

    /// 返回该设置项在配置文件中的名字（节名加键名，如 `editor.size`）；不是配置文件中单独
    /// 一项的（各语言的工具命令、记在状态文件里的、按钮和链接）为 `None`。
    pub fn key(self) -> Option<&'static str> {
        match self {
            Setting::AutoPair(pair) => Some(pair.key()),
            other => other.unit_key(),
        }
    }

    /// 返回设置项左侧显示的名称。
    pub fn label(self) -> &'static str {
        match self {
            Setting::AutoPair(pair) => auto_pair_label(pair),
            Setting::FormatCommand(id) | Setting::FixCommand(id) | Setting::LspCommand(id, _) => {
                inlay_syntax::find(id).map_or(id, |l| l.name)
            }
            Setting::VimKey(c) => ctrl_label(c),
            Setting::Extension(_) => t!("settings-extensions"),
            Setting::NewTheme(_) => t!("settings-theme-new"),
            other => other.unit_label().expect("已覆盖全部单元变体"),
        }
    }

    /// 返回名称下方的说明文字；没有说明时返回 `None`。
    ///
    /// 格式化命令的说明随状态变化，不在此处给出。终端模块的说明含开关终端的快捷键，按当前系统和
    /// 键位表给出。
    pub fn description(self) -> Option<Cow<'static, str>> {
        if self == Setting::TerminalModule {
            let text = match crate::keymap::shortcut(crate::keymap::Action::ToggleTerminal) {
                Some(key) => Cow::Owned(t!("settings-terminal-module-desc-key", key = key)),
                None => Cow::Borrowed(t!("settings-terminal-module-desc")),
            };
            return Some(text);
        }
        // 冲突的键：说明它在编辑区对应的命令。
        if let Setting::VimKey(c) = self {
            let stroke = keymap::Stroke {
                key: keymap::KeyCode::Char(c),
                mods: keymap::Mods::CTRL,
            };
            let binding = keymap::editor_binding(stroke)?;
            let action = binding.action.title();
            return Some(Cow::Owned(t!("settings-vim-key-desc", action = action)));
        }
        let text = match self {
            Setting::AutoPair(pair) => Some(auto_pair_desc(pair)),
            other => other.unit_description(),
        };
        text.map(Cow::Borrowed)
    }
}

/// 设置浮层的滚动条轨道：贴着滚动区域 `area` 的右边，宽 4，上下各让出 4。
pub fn settings_track(area: Rect) -> Rect {
    Rect::new(area.right() - 7.0, area.y + 4.0, 4.0, area.h - 8.0)
}

/// 设置页滚动条的滑块：`area` 为滚动区域，`scroll`、`max` 为滚动量和最大滚动量；内容放得下时
/// 返回 `None`。
///
/// 绘制、点击和拖动都用这份几何。滑块的长度和位置按轨道折算，滚到底时滑块到达轨道末端。
pub fn settings_thumb(area: Rect, scroll: f32, max: f32) -> Option<Rect> {
    if max <= 0.0 {
        return None;
    }
    let track = settings_track(area);
    let thumb = scrollbar_thumb(track, scroll, max + track.h)?;
    Some(Rect::new(track.x, thumb.y, track.w, thumb.h))
}

/// 设置浮层中可以单独悬停和点击的部件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPart {
    /// 右上角的关闭按钮。
    Close,
    /// 分类栏顶部的搜索框。
    SearchField,
    /// 搜索框下方的「已修改 (N)」筛选切换按钮。
    ModifiedFilter,
    /// 搜索框下方的「打开配置文件」按钮。
    OpenConfig,
    /// 搜索命中已关闭模块分组时，标题右侧的「启用」按钮。
    EnableModule(Setting),
    /// 分类栏中的一项。
    Page(SettingsPage),
    /// 名称后面的「恢复默认」，改过的项才有：点击后恢复默认。
    Reset(Setting),
    /// 字体名、格式化命令的输入框。
    Field(Setting),
    /// 字体输入框右端的下拉按钮。
    FontMenu(Setting),
    /// 开关。
    Switch(Setting),
    /// 整行是按钮的一行，或点击后弹出菜单的值。
    Action(Setting),
    /// 某种语言名称下方的「安装方法…」，参数是所在的设置行。
    Install(Setting),
    /// 点击后复制到剪贴板的值（版本号）。
    Copy(Setting),
    /// 「关于」页的应用内链接或外链。
    Link(Setting),
    /// 「快捷键」页的搜索框。
    KeySearch,
    /// 搜索框右端的「录制按键」。
    Record,
    /// 「快捷键」页「键位方案」一行的值：点击后弹出方案和导入的菜单。
    Keymap,
    /// 「快捷键」页列表中的一行，参数是该行的命令：点击后修改该命令的快捷键。
    KeyRow(keymap::Action),
    /// 悬停在一行上时出现的「编辑」。
    KeyEdit(keymap::Action),
    /// 悬停在改过的一行上时出现的「恢复默认」。
    KeyReset(keymap::Action),
    /// 悬停在被 Vim 占用的一行上时出现的「查看冲突」：打开设置中这个 `Ctrl` 键的归属。
    KeyVim(keymap::Action, char),
    /// 修改快捷键时第几个已有的键上的 ×。
    KeyRemove(usize),
    /// 修改快捷键时的「保存」。
    KeySave,
    /// 修改快捷键时的「取消」。
    KeyCancel,
    /// 数值的减号。
    Decrease(Setting),
    /// 数值的加号。
    Increase(Setting),
    /// 一张主题缩略图（连同下方的名称）。
    Theme(ThemeChoice),
    /// 深色（`true`）或浅色主题列表里的一张缩略图（连同下方的名称）。
    NamedTheme(bool, usize),
}

/// 计算设置浮层布局所需的界面状态。
#[derive(Debug, Clone, Copy)]
pub struct SettingsView<'a> {
    /// 当前页。
    pub page: SettingsPage,
    /// 分类栏顶部搜索框中的文字；不为空白时正文换成搜索结果。
    pub query: &'a str,
    /// 是否仅显示已修改（非默认值）的设置项。
    pub modified_only: bool,
    /// 当前取值与默认不同的设置项列表。
    pub changed: &'a [Setting],
    /// 随状态列出的行（格式化页的语言、Vim 的冲突键）。
    pub listed: &'a Listed,
    /// 各可选功能的实际启用状态（用于搜索与「已修改」视图的灰显分组判定，与导航栏收放动画解耦）。
    pub modules: Modules,
    /// 分类栏中「终端」一项的显示比例（0 到 1，开关终端模块时渐变，见
    /// [`SettingsPage::listed`]）。
    pub terminal: f32,
    /// 分类栏中「Git」一项的显示比例，同 [`Self::terminal`]。
    pub git: f32,
    /// 分类栏中「语言服务器」一项的显示比例，同 [`Self::terminal`]。
    pub lsp: f32,
    /// 正在输入的设置项：输入格式化命令时换成更宽的输入框。
    pub editing: Option<Setting>,
    /// 分类列表的滚动量（像素）。
    pub nav_scroll: f32,
    /// 正文的滚动量（像素）。
    pub scroll: f32,
    /// 卡片相对窗口中央的偏移（逻辑像素），见 [`settings_card`]。
    pub offset: (f32, f32),
}

/// 返回设置卡片在窗口 `window` 中的位置：从中央移动 `offset`，四周至少留出 `SETTINGS_MARGIN`。
pub fn settings_card(window: Rect, (dx, dy): (f32, f32)) -> Rect {
    let w = SETTINGS_W.min(window.w - SETTINGS_MARGIN * 2.0).max(0.0);
    let h = SETTINGS_H.min(window.h - SETTINGS_MARGIN * 2.0).max(0.0);
    // 窗口过小时上下限颠倒，以下限为准，不用 `clamp`。
    let place = |start: f32, span: f32, size: f32, d: f32| {
        let centered = start + (span - size) / 2.0 + d;
        centered
            .min(start + span - SETTINGS_MARGIN - size)
            .max(start + SETTINGS_MARGIN)
            .round()
    };
    Rect::new(
        place(window.x, window.w, w, dx),
        place(window.y, window.h, h, dy),
        w,
        h,
    )
}

/// 返回搜索 `query` 时正文列出的各组：每页中名称、配置键或说明含有 `query` 的设置项
/// （[`Setting::matches`]）合为一组，以页名为标题；页名或组标题含有 `query` 时是该页或该组的
/// 全部设置项。
///
/// 各组按页的顺序排列，组内按页内的顺序；组下方的文字按钮不参与搜索。「快捷键」页列出键位方案
/// （[`Setting::Keymap`]），以及有命令的名称或按键与 `query` 相符时的 [`Setting::KeyMatches`]。
/// 已关闭模块下命中的设置项不再静默丢弃，而是附在末尾作为 `disabled_module: Some(...)` 的
/// 灰显分组，便于用户发现并一键启用。
pub fn search_sections(query: &str, listed: &Listed, modules: Modules) -> Vec<Section> {
    let query = query.trim().to_lowercase();
    let query = query.as_str();
    let named = move |title: &str| title.to_lowercase().contains(query);
    let collect_page = |page: SettingsPage, disabled_module: Option<Setting>| {
        let whole = named(page.title());
        let items: Vec<Setting> = if page == SettingsPage::Keys {
            let keymap = (whole || Setting::Keymap.matches(query)).then_some(Setting::Keymap);
            let commands = (crate::keymap::count_matches(query) > 0).then_some(Setting::KeyMatches);
            keymap.into_iter().chain(commands).collect()
        } else {
            let items = page.sections(listed).into_iter().flat_map(|section| {
                let whole = whole || section.title.is_some_and(named);
                (section.items.into_iter())
                    .filter(|s| s.control() != SettingControl::Action)
                    .filter(move |s| whole || s.matches(query))
            });
            items.collect()
        };
        Section {
            title: Some(page.title()),
            items,
            disabled_module,
        }
    };
    let mut found: Vec<Section> = SettingsPage::listed(modules)
        .map(|page| collect_page(page, None))
        .filter(|s| !s.items.is_empty())
        .collect();

    // 已关闭模块对应的设置页：命中的项单独归为灰显分组并附带一键启用开关。
    let disabled_pages = [
        (
            !modules.lsp,
            SettingsPage::LanguageServices,
            Setting::LspModule,
        ),
        (!modules.git, SettingsPage::Git, Setting::GitModule),
        (
            !modules.terminal,
            SettingsPage::Terminal,
            Setting::TerminalModule,
        ),
    ];
    for (disabled, page, module_setting) in disabled_pages {
        if !disabled {
            continue;
        }
        let section = collect_page(page, Some(module_setting));
        if !section.items.is_empty() {
            found.push(section);
        }
    }
    if !modules.remote {
        let remote_title = t!("settings-remote-module");
        let sign_in = t!("settings-group-sign-in");
        if named(remote_title) || named(sign_in) || Setting::RemoteRememberPasswords.matches(query)
        {
            found.push(Section {
                title: Some(remote_title),
                items: vec![Setting::RemoteRememberPasswords],
                disabled_module: Some(Setting::RemoteModule),
            });
        }
    }
    found
}

/// 返回「已修改」筛选下的分组：`query` 非空时在搜索结果中进一步按 `changed` 过滤；
/// `query` 为空时按页顺序汇总全部取值非默认的设置项。
pub fn modified_sections(
    query: &str,
    listed: &Listed,
    modules: Modules,
    changed: &[Setting],
) -> Vec<Section> {
    if !query.trim().is_empty() {
        return search_sections(query, listed, modules)
            .into_iter()
            .filter_map(|mut section| {
                section.items.retain(|s| changed.contains(s));
                (!section.items.is_empty()).then_some(section)
            })
            .collect();
    }
    let collect_page = |page: SettingsPage, disabled_module: Option<Setting>| {
        let items: Vec<Setting> = page
            .sections(listed)
            .into_iter()
            .flat_map(|section| section.items)
            .filter(|s| s.control() != SettingControl::Action && changed.contains(s))
            .collect();
        Section {
            title: Some(page.title()),
            items,
            disabled_module,
        }
    };
    let mut found: Vec<Section> = SettingsPage::listed(modules)
        .map(|page| collect_page(page, None))
        .filter(|s| !s.items.is_empty())
        .collect();
    let disabled_pages = [
        (
            !modules.lsp,
            SettingsPage::LanguageServices,
            Setting::LspModule,
        ),
        (!modules.git, SettingsPage::Git, Setting::GitModule),
        (
            !modules.terminal,
            SettingsPage::Terminal,
            Setting::TerminalModule,
        ),
    ];
    for (disabled, page, module_setting) in disabled_pages {
        if !disabled {
            continue;
        }
        let section = collect_page(page, Some(module_setting));
        if !section.items.is_empty() {
            found.push(section);
        }
    }
    if !modules.remote && changed.contains(&Setting::RemoteRememberPasswords) {
        found.push(Section {
            title: Some(t!("settings-remote-module")),
            items: vec![Setting::RemoteRememberPasswords],
            disabled_module: Some(Setting::RemoteModule),
        });
    }
    found
}

/// 设置浮层的整套几何。
///
/// 绘制、悬停和点击都从这里取位置，保证三者一致。
///
/// 卡片在整个窗口中居中（它覆盖侧栏和编辑区），大小固定，换页时不变化；窗口放不下时缩小到窗口以内。
/// 左侧是分类栏，右侧上方是标题和关闭按钮，下方是这一页的各组设置项，放不下时滚动。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SettingsLayout {
    /// 设置卡片。
    pub card: Rect,
    /// 左侧的分类栏。
    pub nav: Rect,
    /// 分类栏顶部的搜索框。
    pub search: Rect,
    /// 搜索框下方的「已修改 (N)」筛选切换按钮。
    pub modified_filter: Rect,
    /// 搜索框下方的「打开配置文件」直达按钮。
    pub open_config: Rect,
    /// 分类列表可滚动的区域，搜索框与快捷工具行固定在上方。
    pub nav_body: Rect,
    /// 分类列表限制到有效范围内的滚动量。
    pub nav_scroll: f32,
    /// 分类列表的最大滚动量。
    pub nav_max_scroll: f32,
    /// 分类栏中的每一项及其位置。
    pub pages: Vec<(SettingsPage, Rect)>,
    /// 正在显示的页。
    pub page: SettingsPage,
    /// 是否在显示搜索结果（搜索框不为空白）：此时正文是 [`search_sections`] 的各组，分类栏中
    /// 不标出当前页。
    pub searching: bool,
    /// 是否开启了「已修改」筛选。
    pub modified_only: bool,
    /// 右侧顶部：「设置 › 外观」和关闭按钮。
    pub header: Rect,
    /// 关闭按钮。
    pub close: Rect,
    /// 标题下方可以滚动的区域。
    pub body: Rect,
    /// 每组的底色区域。
    pub groups: Vec<Rect>,
    /// 组上方的标题：标题所在行的位置和标题文字。
    pub headings: Vec<(Rect, &'static str)>,
    /// 搜索命中已关闭模块时，标题行右端的一键启用按钮位置与对应模块开关设置项。
    pub enable_buttons: Vec<(Rect, Setting)>,
    /// 组内行与行之间的细线。
    pub separators: Vec<Rect>,
    /// 各设置行。
    pub rows: Vec<SettingRow>,
    /// 「关于」页最下方版权与许可声明所在的行；其他页和搜索时为 `None`。
    pub footer: Option<Rect>,
    /// 内容的总高度（像素），用于计算最大滚动量。
    pub content_h: f32,
}

/// 一行设置：名称在左，控件靠右。
///
/// `row` 是整行，选中时的圆角底色铺满整行。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SettingRow {
    /// 这一行对应的设置项。
    pub setting: Setting,
    /// 整行的矩形。
    pub row: Rect,
    /// 控件的矩形。
    pub control: Rect,
    /// 所属模块当前是否关闭（搜索结果中的灰显只读项）。
    pub disabled: bool,
}

impl SettingsLayout {
    /// 计算设置浮层的几何。
    ///
    /// `measure` 按文字的种类返回其宽度（逻辑像素）：说明放不下一行时折行，该行随之加高；
    /// 文字按钮随标签加宽。
    pub fn compute(
        window: Rect,
        view: &SettingsView<'_>,
        themes: &Themes,
        measure: &mut dyn FnMut(&str, SettingsText) -> f32,
    ) -> Self {
        let &SettingsView {
            page,
            query,
            modified_only,
            changed,
            listed,
            modules,
            terminal,
            git,
            lsp,
            editing,
            nav_scroll,
            scroll,
            offset,
        } = view;
        let searching = !query.trim().is_empty();
        let filtered = searching || modified_only;
        let card = settings_card(window, offset);

        let nav = Rect::new(card.x, card.y, SETTINGS_NAV_W.min(card.w), card.h);
        // 「语言服务器」「Git」「终端」三项的高度按显示比例收放，下方各项随之滑动。
        let config_w = measure(t!("settings-open-config-short"), SettingsText::Description);
        let nav::NavParts {
            search,
            modified_filter,
            open_config,
            list: nav_body,
            scroll: nav_scroll,
            max_scroll: nav_max_scroll,
            pages,
        } = nav::NavParts::compute(nav, nav_scroll, config_w, |page| match page {
            SettingsPage::Terminal => terminal,
            SettingsPage::Git => git,
            SettingsPage::LanguageServices => lsp,
            _ => 1.0,
        });

        let right = Rect::new(nav.right(), card.y, (card.w - nav.w).max(0.0), card.h);
        let header = Rect::new(right.x, right.y, right.w, SETTINGS_HEADER.min(right.h));
        let close = Rect::new(
            header.right() - 12.0 - BUTTON,
            header.y + (header.h - BUTTON) / 2.0,
            BUTTON,
            BUTTON,
        );
        let body = Rect::new(
            right.x,
            header.bottom(),
            right.w,
            (right.bottom() - header.bottom()).max(0.0),
        );

        let (x, group_w) = (
            body.x + SETTINGS_PAD,
            (body.w - SETTINGS_PAD * 2.0).max(0.0),
        );
        let mut y = body.y - super::drawn_scroll(scroll);
        let mut groups = Vec::new();
        let mut headings = Vec::new();
        let mut enable_buttons = Vec::new();
        let mut separators = Vec::new();
        let mut rows = Vec::new();

        let sections = if modified_only {
            modified_sections(query, listed, modules, changed)
        } else if searching {
            search_sections(query, listed, modules)
        } else {
            page.sections(listed)
        };
        let enable_label = t!("settings-enable-module");
        let enable_w = (measure(enable_label, SettingsText::Description) + 16.0).max(52.0);
        for (i, section) in sections.into_iter().enumerate() {
            if i > 0 {
                y += SETTINGS_GROUP_GAP;
            }
            let disabled = section.disabled_module.is_some();
            if let Some(title) = section.title {
                // 与组的底色左对齐；已关闭模块的分组在标题右端摆放一键启用按钮。
                let line = Rect::new(x, y, group_w, SETTINGS_TITLE);
                headings.push((line, title));
                if let Some(module_setting) = section.disabled_module {
                    let bh = 20.0_f32.min(SETTINGS_TITLE);
                    let bw = enable_w.min(group_w);
                    let btn = Rect::new(line.right() - bw, line.y + (line.h - bh) / 2.0, bw, bh);
                    enable_buttons.push((btn, module_setting));
                }
                y += SETTINGS_TITLE;
            }
            let (in_group, below): (Vec<Setting>, Vec<Setting>) = section
                .items
                .into_iter()
                .partition(|&s| s.control() != SettingControl::Action);

            // 常规页内一组各项都有说明时才写说明以保持等高；搜索与「已修改」视图跨组汇总，
            // 改为按行判断，避免混入单个无说明项时抹除整组说明。
            let group_described = in_group.iter().all(|s| s.description().is_some());
            let top = y;
            for (n, setting) in in_group.into_iter().enumerate() {
                if n > 0 {
                    let inner = group_w - SETTINGS_INSET * 2.0;
                    separators.push(Rect::new(x + SETTINGS_INSET, y, inner.max(0.0), 1.0));
                }
                let editing = !disabled && editing == Some(setting);
                let described = if filtered {
                    setting.description().is_some()
                } else {
                    group_described
                };
                let place = (Rect::new(x, y, group_w, 0.0), editing, described);
                let h = row_height(setting, place, themes, measure);
                let row = Rect::new(x, y, group_w, h);
                let control = control_rect(setting, row, editing, measure);
                rows.push(SettingRow {
                    setting,
                    row,
                    control,
                    disabled,
                });
                y += h;
            }
            if y > top {
                groups.push(Rect::new(x, top, group_w, y - top));
            }

            // 组下方的文字按钮：左边与组对齐，悬停底色只覆盖按钮自身的大小。
            for setting in below {
                y += 8.0;
                let action = ActionButton::new(setting, listed);
                let w = action.width(measure(action.label, SettingsText::Label), group_w);
                let row = Rect::new(x, y, w, SETTINGS_LINK_H);
                rows.push(SettingRow {
                    setting,
                    row,
                    control: row,
                    disabled,
                });
                y += SETTINGS_LINK_H;
            }
        }

        // 「关于」页最下方：版权与许可声明，不可点击。
        let footer = (page == SettingsPage::About && !filtered).then(|| {
            y += SETTINGS_FOOTER_GAP;
            let line = Rect::new(x, y, group_w, SETTINGS_DESC_LINE);
            y += SETTINGS_DESC_LINE;
            line
        });

        SettingsLayout {
            card,
            nav,
            search,
            modified_filter,
            open_config,
            nav_body,
            nav_scroll,
            nav_max_scroll,
            pages,
            page,
            searching,
            modified_only,
            header,
            close,
            body,
            groups,
            headings,
            enable_buttons,
            separators,
            rows,
            footer,
            content_h: y + scroll - body.y + SETTINGS_BOTTOM,
        }
    }

    /// 返回 `setting` 所在的行；没有时返回 `None`。
    pub fn row(&self, setting: Setting) -> Option<&SettingRow> {
        self.rows.iter().find(|r| r.setting == setting)
    }

    /// 返回右侧顶部标题（位于「设置 › 」之后）；同时开启「已修改」与搜索时显示联合状态。
    pub fn header_title(&self) -> &'static str {
        match (self.modified_only, self.searching) {
            (true, true) => t!("settings-modified-search-results"),
            (false, true) => t!("settings-search-results"),
            (true, false) => t!("settings-modified-title"),
            (false, false) => self.page.title(),
        }
    }

    /// 返回正文的最大滚动量（像素）。
    pub fn max_scroll(&self) -> f32 {
        (self.content_h - self.body.h).max(0.0)
    }

    /// 卡片顶部与标题行同高的一条，横跨两栏：其中没有部件的地方可以拖动卡片。
    pub fn title_strip(&self) -> Rect {
        Rect::new(self.card.x, self.card.y, self.card.w, self.header.h)
    }

    /// 返回 `(x, y)` 处可点击的部件；落在控件之外时返回 `None`。
    pub fn part_at(&self, x: f32, y: f32, themes: &Themes) -> Option<SettingsPart> {
        if self.close.contains(x, y) {
            return Some(SettingsPart::Close);
        }
        if self.search.contains(x, y) {
            return Some(SettingsPart::SearchField);
        }
        if self.modified_filter.contains(x, y) {
            return Some(SettingsPart::ModifiedFilter);
        }
        if self.open_config.contains(x, y) {
            return Some(SettingsPart::OpenConfig);
        }

        if self.nav_body.contains(x, y)
            && let Some(&(page, _)) = self.pages.iter().find(|(_, r)| r.contains(x, y))
        {
            return Some(SettingsPart::Page(page));
        }

        if !self.body.contains(x, y) {
            return None;
        }

        if let Some(&(_, module)) = self
            .enable_buttons
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
        {
            return Some(SettingsPart::EnableModule(module));
        }

        let row = self
            .rows
            .iter()
            .find(|r| !r.disabled && r.control.contains(x, y))?;

        match row.setting.control() {
            SettingControl::Font if font_menu_button(row.control).contains(x, y) => {
                Some(SettingsPart::FontMenu(row.setting))
            }
            SettingControl::Font | SettingControl::Command => {
                Some(SettingsPart::Field(row.setting))
            }
            SettingControl::Switch => Some(SettingsPart::Switch(row.setting)),
            SettingControl::Action | SettingControl::Choice | SettingControl::Button => {
                Some(SettingsPart::Action(row.setting))
            }
            SettingControl::Stepper => {
                let parts = StepperParts::new(row.control);
                if parts.minus.contains(x, y) {
                    Some(SettingsPart::Decrease(row.setting))
                } else if parts.plus.contains(x, y) {
                    Some(SettingsPart::Increase(row.setting))
                } else {
                    None
                }
            }
            SettingControl::Themes => (0..THEME_CHOICES.len())
                .find(|&i| theme_segment(row.control, i).contains(x, y))
                .map(|i| SettingsPart::Theme(THEME_CHOICES[i].0)),
            SettingControl::ThemeList => theme_part(row, themes, x, y),
            SettingControl::Product => Some(SettingsPart::Copy(row.setting)),
            SettingControl::Link if about_link(row.setting).is_some() => {
                Some(SettingsPart::Link(row.setting))
            }
            SettingControl::Link => None,
            SettingControl::Search | SettingControl::Preview => None,
        }
    }
}

/// 返回一行的高度。
///
/// 格式化命令行在名称下方显示所用的命令，因此总是两行高；写说明的行按说明折成的行数加高
/// （见 [`description_lines`]）；主题一行是几排缩略图，高度按主题个数和组宽算。
///
/// `row` 给出该行的横向位置和宽度，`editing` 为该行是否正在输入，`described` 为所在的组是否写
/// 说明，`measure` 量说明文字的宽度。
fn row_height(
    setting: Setting,
    (row, editing, described): (Rect, bool, bool),
    themes: &Themes,
    measure: &mut dyn FnMut(&str, SettingsText) -> f32,
) -> f32 {
    match setting.control() {
        SettingControl::ThemeList => {
            let count = themes.list(setting == Setting::DarkTheme).len();
            theme_grid_height(count, (row.w - SETTINGS_INSET * 2.0).max(0.0))
        }
        SettingControl::Command
            if setting != Setting::TerminalShell && !setting.is_text_field() =>
        {
            SETTINGS_ROW_TALL
        }
        SettingControl::Preview => 104.0,
        SettingControl::Product => SETTINGS_PRODUCT_H,
        _ => match setting.description().filter(|_| described) {
            Some(text) => {
                let room = description_room(row, control_rect(setting, row, editing, measure));
                let lines = description_lines(setting, &text, room, &mut |text| {
                    measure(text, SettingsText::Description)
                })
                .len();
                SETTINGS_ROW_TALL + lines.saturating_sub(1) as f32 * SETTINGS_DESC_LINE
            }
            None => SETTINGS_ROW,
        },
    }
}
