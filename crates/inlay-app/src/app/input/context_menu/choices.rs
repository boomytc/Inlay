//! 随菜单保存行和操作，避免选择时按已经更新的列表解释行号。关掉菜单就释放快照。
use super::*;
use std::rc::Rc;

type Accept = dyn Fn(&mut App, usize);

struct List {
    rows: Vec<(MenuLabel, Option<bool>)>,
    accept: Box<Accept>,
}

#[derive(Clone)]
pub(crate) struct Choices(Rc<List>);

impl PartialEq for Choices {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Choices {}
impl std::fmt::Debug for Choices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Choices").field(&self.0.rows.len()).finish()
    }
}

impl Choices {
    pub(super) fn entries(&self) -> Vec<MenuEntry> {
        (0..self.0.rows.len())
            .map(|i| MenuEntry::Item(MenuCommand::Choice(i), true))
            .collect()
    }
    pub(super) fn label(&self, i: usize) -> Option<MenuLabel> {
        Some(self.0.rows.get(i)?.0.clone())
    }
    pub(super) fn checked(&self, i: usize) -> Option<bool> {
        self.0.rows.get(i)?.1
    }
    pub(super) fn accept(&self, app: &mut App, command: MenuCommand) {
        if let MenuCommand::Choice(i) = command
            && i < self.0.rows.len()
        {
            (self.0.accept)(app, i);
        }
    }
}
impl App {
    pub(super) fn choices(&self) -> Option<&Choices> {
        match &self.overlays.context_menu.as_ref()?.target {
            MenuTarget::Choices(c) => Some(c),
            _ => None,
        }
    }
    pub(in crate::app) fn show_choices(
        &mut self,
        rows: Vec<(MenuLabel, Option<bool>)>,
        accept: impl Fn(&mut App, usize) + 'static,
    ) {
        if rows.is_empty() {
            return;
        }
        let area = self.layout.text;
        let at = (area.x + area.w * 0.15, area.y + self.fonts.line_height);
        let menu = Choices(Rc::new(List {
            rows,
            accept: Box::new(accept),
        }));
        self.open_context_menu(MenuTarget::Choices(menu), at);
    }
    pub(in crate::app) fn choose_titles(
        &mut self,
        titles: Vec<String>,
        accept: impl Fn(&mut App, usize) + 'static,
    ) {
        self.show_choices(
            titles.iter().map(|s| (MenuLabel::plain(s), None)).collect(),
            accept,
        );
    }
}
