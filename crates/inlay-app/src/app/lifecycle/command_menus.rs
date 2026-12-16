//! macOS 菜单栏中的命令菜单的内容：常用命令按「文件」「编辑」「查找」「视图」「帮助」排列，
//! 快捷键取当前键位表中的键；键位、界面语言或模块的开关变化时重建（菜单见
//! `crate::macos::set_command_menus`）。完整的命令列表仍在命令面板中。

use std::cell::Cell;

use inlay_i18n::{Locale, t};

use super::*;
use crate::keymap::{self, Action, Context};
use crate::macos::{CommandItem, CommandMenu, CommandMenuKind};

/// 各命令菜单和其中的命令，`None` 是分隔线；关掉的模块的命令不列出。
const MENUS: [(CommandMenuKind, &[Option<Action>]); 5] = {
    use Action::*;
    [
        (
            CommandMenuKind::Plain,
            &[
                Some(NewFile),
                Some(NewWindow),
                None,
                Some(OpenFile),
                Some(OpenFolder),
                Some(OpenRecent),
                None,
                Some(Save),
                Some(SaveAs),
                Some(SaveAll),
                None,
                Some(CloseTab),
                Some(CloseFolder),
                Some(CloseWindow),
            ],
        ),
        (
            CommandMenuKind::Edit,
            &[
                Some(Undo),
                Some(Redo),
                None,
                Some(Cut),
                Some(Copy),
                Some(Paste),
                Some(SelectAll),
                None,
                Some(ToggleComment),
                Some(Format),
            ],
        ),
        (
            CommandMenuKind::Plain,
            &[
                Some(Find),
                Some(Replace),
                Some(FindNext),
                Some(FindPrevious),
                None,
                Some(FindInFiles),
                Some(ReplaceInFiles),
                None,
                Some(QuickOpen),
                Some(GoToLine),
                Some(GoToSymbol),
                Some(GoToDefinition),
            ],
        ),
        // 全屏在「窗口」菜单中（系统的标准项）。
        (
            CommandMenuKind::Plain,
            &[
                Some(ShowCommands),
                None,
                Some(ToggleSidebar),
                Some(ShowFiles),
                Some(ShowOutline),
                Some(ToggleTerminal),
                Some(GitShowLog),
                None,
                Some(SplitRight),
                Some(SplitDown),
                None,
                Some(ToggleWordWrap),
                Some(ToggleMinimap),
                None,
                Some(ZoomIn),
                Some(ZoomOut),
                Some(ResetZoom),
            ],
        ),
        (
            CommandMenuKind::Help,
            &[Some(KeyboardShortcuts), Some(ReleaseNotes)],
        ),
    ]
};

/// 菜单项编号中菜单的序号所占的倍数：编号为菜单的序号乘以它，加上项的序号。
const TAG_STRIDE: isize = 100;

/// 键位、界面语言及静态菜单中可用的命令。上下文改变时才重建系统菜单。
type Built = (usize, Locale, [u64; MENUS.len()]);
const _: () = {
    let mut index = 0;
    while index < MENUS.len() {
        assert!(MENUS[index].1.len() <= 64);
        index += 1;
    }
};

thread_local! {
    /// 上次建菜单时的状态；还没建过时为 `None`。只在主线程上使用。
    static BUILT: Cell<Option<Built>> = const { Cell::new(None) };
}

impl App {
    /// 使菜单栏的命令菜单与当前的键位、界面语言和模块的开关一致，有变化时重建。没有窗口时
    /// （测试中）不建。
    pub(crate) fn sync_command_menus(&self) {
        if self.window.handle.is_none() {
            return;
        }
        let available = MENUS.map(|(_, items)| {
            items.iter().enumerate().fold(0, |bits, (index, item)| {
                bits | (u64::from(item.is_some_and(|a| self.action_available(a))) << index)
            })
        });
        let table = std::sync::Arc::as_ptr(&keymap::current()).cast::<()>() as usize;
        let state = (table, inlay_i18n::locale(), available);
        if BUILT.get() == Some(state) {
            return;
        }
        BUILT.set(Some(state));
        crate::macos::set_command_menus(&self.command_menus());
    }

    /// 返回各命令菜单的内容；关掉的模块的命令和它们留下的多余分隔线不列出。
    pub(in crate::app) fn command_menus(&self) -> Vec<CommandMenu> {
        let titles = [
            t!("menu-file"),
            t!("menu-edit"),
            t!("menu-find"),
            t!("menu-view"),
            t!("menu-help"),
        ];
        (MENUS.iter().zip(titles).enumerate())
            .map(|(m, (&(kind, actions), title))| {
                let mut items: Vec<Option<CommandItem>> = Vec::new();
                for (i, action) in actions.iter().enumerate() {
                    let Some(action) = action else {
                        if items.last().is_some_and(Option::is_some) {
                            items.push(None);
                        }
                        continue;
                    };
                    if self.action_available(*action) {
                        items.push(Some(CommandItem {
                            title: action.title().to_owned(),
                            tag: m as isize * TAG_STRIDE + i as isize,
                            key: menu_key(*action),
                        }));
                    }
                }
                if items.last().is_some_and(Option::is_none) {
                    items.pop();
                }
                CommandMenu {
                    title: title.to_owned(),
                    kind,
                    items,
                }
            })
            .collect()
    }

    /// 选中了命令菜单中编号为 `tag` 的项：与按下它的快捷键一样执行对应的命令。
    pub(in crate::app) fn run_command_menu(&mut self, tag: isize) {
        let (menu, item) = (tag / TAG_STRIDE, tag % TAG_STRIDE);
        let action = usize::try_from(menu)
            .ok()
            .and_then(|m| MENUS.get(m))
            .and_then(|(_, actions)| actions.get(usize::try_from(item).ok()?).copied()?);
        if let Some(action) = action {
            self.run_action(self.keyboard_action(action));
            self.request_redraw();
        }
    }
}

/// 返回命令 `action` 在菜单中显示的快捷键：编辑区或其他位置生效的第一个单段按键；只能用组合键
/// 或鼠标键执行时不显示（菜单项的快捷键只有一段按键）。
fn menu_key(action: Action) -> Option<(String, usize)> {
    let table = keymap::current();
    let shown = |b: &&keymap::Binding| {
        b.action == action
            && b.second.is_none()
            && !b.first.key.is_mouse()
            && (b.when.covers(Context::Editor) || b.when.covers(Context::Other))
    };
    crate::macos::key_equivalent(table.iter().find(shown)?.first)
}
