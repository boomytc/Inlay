//! 工具发现属于对应的设置项。通用页与模块列表不读取 shell 环境，也不探测可执行文件。
use super::*;

#[derive(Debug, Default)]
pub(super) struct Discovery {
    pub(super) format: bool,
    fonts: bool,
    tex: bool,
    session: Option<inlay_host::ModuleHandle>,
}
impl App {
    pub(super) fn discovered_settings_reset(&mut self) {
        self.release_unused_shells();
        self.settings.discovered = Discovery::default();
        self.settings.tool_plans = Default::default();
        self.settings.probing = false;
        self.settings
            .tool_rows
            .retain(|(item, _)| matches!(item, Setting::LspCommand(..)));
    }

    /// 仅在打开、切换分类或选择搜索结果时调用。
    pub(super) fn discover_settings_tools(&mut self) {
        if !self.settings.open {
            return;
        }
        let page = self.settings.selected.page();
        self.release_unused_shells();
        if page == SettingsPage::Terminal && self.terminal_enabled() {
            self.detect_terminal_shells();
        }
        if matches!(
            page,
            SettingsPage::Appearance
                | SettingsPage::Editor
                | SettingsPage::Markdown
                | SettingsPage::Terminal
        ) && !self.settings.discovered.fonts
        {
            self.settings.discovered.fonts = true;
            std::thread::spawn(cpui_render::installed_fonts);
        }
        if page == SettingsPage::Markdown
            && (!self.settings_filtered() || self.settings.selected == Setting::LatexPath)
            && !self.settings.discovered.tex
        {
            self.settings.discovered.tex = true;
            self.find_latex_tool();
        }
        if page != SettingsPage::Format || self.settings.discovered.format {
            return;
        }
        let Ok((owner, _)) = self.link.shared.modules.acquire(
            self.settings_modules(),
            inlay_modules::Builtin::Format,
            inlay_modules::Scope::Window(self.module_window()),
            inlay_modules::Capability::Tool,
            inlay_modules::Permission::Process,
        ) else {
            return;
        };
        owner.ready();
        self.settings.discovered.format = true;
        self.format.formatter.forget_tools();
        self.settings.tool_plans.restart(self.format_dir());
        self.refresh_format_rows(true);
        if let Some(proxy) = self.link.proxy.clone() {
            let ticket = owner.ticket(0);
            self.format.formatter.prepare(move || {
                if !ticket.cancelled() {
                    let _ = proxy.send_event(UserEvent::FormatterReady);
                }
            });
        }
        self.settings.discovered.session = Some(owner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unrelated_settings_do_not_discover_commands() {
        let mut app = App::for_test(Default::default(), Default::default());
        app.open_settings();
        for page in [
            SettingsPage::General,
            SettingsPage::Modules,
            SettingsPage::Appearance,
        ] {
            app.settings_show_page(page);
            assert!(!app.settings.discovered.format && !app.settings.discovered.tex);
            assert!(!app.settings.tool_plans.started());
            assert!(!app.shells_requested());
        }
        app.settings_show_page(SettingsPage::Format);
        assert!(app.settings.discovered.format);
        assert!(!app.shells_requested());
        app.close_settings();
        assert!(app.settings.discovered.session.is_none());
    }
}
