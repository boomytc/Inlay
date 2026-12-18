//! 输入框：找出有焦点的单行输入框，编辑、复制和剪切其中的文字。

use super::*;

impl App {
    /// 返回 `Focus::Prompt` 对应的输入框：文件树中正在输入名字的那一行，或跳转条；都没有时
    /// 返回 `None`。
    fn prompt_field_mut(&mut self) -> Option<&mut TextField> {
        if let Some(entry) = &mut self.panels.name_input {
            return Some(&mut entry.field);
        }

        self.bars.goto_input.as_mut()
    }

    /// 表单对话框当前的键盘焦点是否落在有效的文本输入框槽位上。
    ///
    /// 焦点落在按钮、勾选框、或不含输入框的对话框（如 `DeviceAuth`、确认型 `Question`）时返回
    /// `false`，避免输入法或键盘输入静默写入隐藏的 `d.name`。
    pub(in crate::app) fn dialog_focus_is_field(&self) -> bool {
        use crate::app::git::form::FormKind;
        let Some(dialog) = &self.overlays.form_dialog else {
            return false;
        };
        let inputs = match &dialog.kind {
            FormKind::DeviceAuth { .. } => 0,
            FormKind::Rebase(form) => usize::from(form.rewording()),
            FormKind::Clone(_) | FormKind::PublishGitHub(_) => 2,
            FormKind::PatAuth | FormKind::Connect => 3,
            kind => match kind.view(&self.config.git_forges) {
                Some(view) => view.inputs.len(),
                None => 1,
            },
        };
        match dialog.focus {
            crate::layout::DialogPart::Branch => inputs >= 1,
            crate::layout::DialogPart::Second => inputs >= 2,
            crate::layout::DialogPart::Third => inputs >= 3,
            _ => false,
        }
    }

    /// 返回当前持有焦点的输入框；焦点不在输入框上时返回 `None`。
    pub(super) fn focused_field(&mut self) -> Option<&mut TextField> {
        match self.focus {
            Focus::Search => Some(&mut self.bars.find.input),
            Focus::Replace => Some(&mut self.bars.find.replace_input),
            Focus::Prompt => self.prompt_field_mut(),
            Focus::GlobalQuery => Some(&mut self.panels.global.query),
            Focus::CommitMessage => Some(&mut self.git.commit.message),
            Focus::GlobalReplace => Some(&mut self.panels.global.replace),
            Focus::GlobalInclude => Some(&mut self.panels.global.include),
            Focus::GlobalExclude => Some(&mut self.panels.global.exclude),
            Focus::Picker => Some(&mut self.overlays.picker.input),
            Focus::SearchDialog => Some(&mut self.search_dialog.query),
            Focus::SearchMask => Some(&mut self.search_dialog.mask),
            Focus::Setting => self.settings.editing.as_mut().map(|(_, field)| field),
            Focus::KeySearch => Some(&mut self.settings.keys_query),
            Focus::SettingsSearch => Some(&mut self.settings.search),
            Focus::LogFilter => Some(&mut self.git.log.filter),
            Focus::TreeFilter => self.panels.tree.filter.as_mut(),
            Focus::LogBranchSearch => Some(&mut self.git.log.branch_filter),
            Focus::Dialog => {
                if !self.dialog_focus_is_field() {
                    return None;
                }
                self.overlays.form_dialog.as_mut().map(|d| match d.focus {
                    crate::layout::DialogPart::Second => &mut d.second,
                    crate::layout::DialogPart::Third => &mut d.third,
                    _ => &mut d.name,
                })
            }
            Focus::TerminalFind => self.terminal.find.as_mut().map(|f| &mut f.field),
            Focus::TerminalRename => self.terminal.rename.as_mut().map(|(_, field)| field),
            Focus::Editor
            | Focus::GitPanel
            | Focus::Tree
            | Focus::Results
            | Focus::SearchDock
            | Focus::Settings
            | Focus::CommitList
            | Focus::Outline
            | Focus::Terminal
            | Focus::PreviewMode => None,
        }
    }

    /// 修改当前输入框；`edit` 返回文字是否发生变化，变化时同步依赖该文字的状态。
    pub(super) fn edit_field(&mut self, edit: impl FnOnce(&mut TextField) -> bool) {
        let Some(field) = self.focused_field() else {
            return;
        };

        if edit(field) {
            match self.focus {
                Focus::Search => {
                    self.bars.search.query = self.bars.find.input.text().to_owned();
                    self.search_changed();
                }
                Focus::Replace => {
                    self.bars.search.replacement = self.bars.find.replace_input.text().to_owned()
                }
                Focus::GlobalQuery | Focus::GlobalInclude | Focus::GlobalExclude => {
                    self.global_changed(false);
                }
                Focus::SearchDialog | Focus::SearchMask => self.search_dialog_changed(false),
                Focus::Picker => self.picker_refresh(),
                Focus::Prompt
                    if self.panels.name_input.is_none()
                        && self.bars.prompt_kind == PromptKind::GoTo =>
                {
                    let input = self.bars.goto_input.as_ref();
                    let target = input.and_then(|f| inlay_editor::goto::parse_position(f.text()));
                    self.preview_goto(target);
                }
                Focus::Setting => self.settings_live_font(),
                Focus::LogFilter => self.log_filter_changed(),
                Focus::TreeFilter => self.tree_filter_changed(),
                Focus::LogBranchSearch => self.log_branch_search_changed(),
                Focus::TerminalFind => self.terminal_find_changed(),
                Focus::SettingsSearch => self.settings_search_changed(),
                Focus::Dialog => {
                    self.refresh_transfer_list();
                    self.refresh_clone_check();
                }
                // 筛选后列表变短，滚动位置回到顶部。
                Focus::KeySearch => {
                    self.settings.scroll = 0.0;
                    self.settings.keys_recorded = false;
                }
                _ => {}
            }
        }

        self.reset_blink();
        self.request_redraw();
    }

    /// 复制输入框中选中的文字；`cut` 为 `true` 时同时删除选中的文字。
    pub(super) fn copy_field(&mut self, cut: bool) {
        let Some(text) = self
            .focused_field()
            .filter(|f| !f.is_masked())
            .map(|f| f.selected_text().to_owned())
            .filter(|t| !t.is_empty())
        else {
            return;
        };

        self.set_clipboard(text, false);

        if cut {
            self.edit_field(|f| f.delete(Unit::Char, false));
        }
    }
}
