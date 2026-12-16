//! 将窗口的实际使用者接到模块宿主。内容变化和重绘复用已经获得的句柄。
use super::App;
use inlay_host::ModuleHandle;
use inlay_modules::{Builtin, Capability, Permission, Scope};

#[derive(Default)]
pub(super) struct WindowModules {
    core: Option<(ModuleHandle, ModuleHandle)>,
    workspace: Option<ModuleHandle>,
    syntax: Option<(u64, ModuleHandle)>,
}

impl App {
    pub(super) fn native(
        &self,
        module: Builtin,
        scope: Scope,
        cap: Capability,
        permission: Permission,
    ) -> Option<ModuleHandle> {
        let (owner, _) = self
            .link
            .shared
            .modules
            .acquire(self.settings_modules(), module, scope, cap, permission)
            .ok()?;
        owner.ready();
        Some(owner)
    }

    /// 在窗口拿到真实编号和共享宿主后再登记，窗口之间交接时不可沿用旧宿主的句柄。
    pub(crate) fn bind_native(&mut self) {
        let scope = Scope::Window(self.module_window());
        self.link.native = WindowModules::default();
        self.link.native.core = self
            .native(
                Builtin::Editor,
                scope,
                Capability::Document,
                Permission::Edit,
            )
            .zip(self.native(
                Builtin::Theme,
                Scope::Application,
                Capability::Theme,
                Permission::Resource,
            ));
        self.bind_workspace();
        self.sync_language_owner();
        if self.vim.is_some() {
            self.bind_vim();
        }
    }

    pub(super) fn bind_workspace(&mut self) {
        self.link.native.workspace = self.editor.root().and_then(|_| {
            self.native(
                Builtin::Workspace,
                Scope::Workspace(self.module_window()),
                Capability::Document,
                Permission::File,
            )
        });
    }

    /// 文档号不变且仍需高亮时不访问注册表。
    pub(super) fn sync_language_owner(&mut self) {
        let Some(doc) = self.editor.active().filter(|d| {
            d.shows_text()
                && (d.highlighter.language().id != "text" || d.highlighter.syntax_name().is_some())
        }) else {
            self.link.native.syntax = None;
            return;
        };
        let id = doc.id.0;
        if self
            .link
            .native
            .syntax
            .as_ref()
            .is_some_and(|(current, _)| *current == id)
        {
            return;
        }
        self.link.native.syntax = self
            .native(
                Builtin::Syntax,
                Scope::Document(self.module_window(), id),
                Capability::Language,
                Permission::Snapshot,
            )
            .map(|owner| (id, owner));
    }

    pub(super) fn search_module(&self) -> Option<ModuleHandle> {
        self.native(
            Builtin::Search,
            Scope::Workspace(self.module_window()),
            Capability::Command,
            Permission::File,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inlay_modules::Module;
    #[test]
    fn dormant_modules_never_open_task_channels_on_plain_text_frames() {
        let opened = super::super::mailbox::created();
        let mut app = App::for_test(Default::default(), Default::default());
        app.bind_native();
        app.new_file();
        for _ in 0..100 {
            app.advance_previews();
            app.relayout();
        }
        assert_eq!(opened, super::super::mailbox::created());
        let host = app.link.shared.modules.clone();
        let diagnostics = host.diagnostics("test");
        for id in [Builtin::Editor, Builtin::Theme] {
            assert!(diagnostics.iter().any(|d| d.id == id.spec().id));
        }
        for module in Module::ALL {
            assert!(
                !diagnostics
                    .iter()
                    .any(|d| d.id == module.builtin().spec().id)
            );
        }
        assert!(
            !diagnostics
                .iter()
                .any(|d| d.reason == inlay_modules::Activation::Visible)
        );
        let active = |builtin: Builtin| {
            host.diagnostics("test")
                .iter()
                .any(|d| d.id == builtin.spec().id)
        };
        app.config.vim_enabled = Some(true);
        app.vim_apply_config();
        assert!(active(Builtin::Vim));
        app.config.vim_enabled = Some(false);
        app.vim_apply_config();
        assert!(!active(Builtin::Vim));
        app.open_search(false);
        assert!(active(Builtin::Search));
        app.close_search();
        assert!(!active(Builtin::Search));
        drop(app);
        assert!(host.diagnostics("test").is_empty());
    }
}
