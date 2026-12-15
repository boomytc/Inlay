//! 仅由应用将窗口身份、配置映射到宿主作用域。没有事件循环的离屏窗口使用编号 0。
use super::App;
use inlay_modules::{Module, Permission, Scope};

impl App {
    pub(super) fn module_window(&self) -> u64 {
        self.link.key.map_or(0, crate::inlay::WindowKey::scope_id)
    }

    pub(super) fn module_process(&self, module: Module) -> Option<inlay_host::ModuleHandle> {
        let scope = match module {
            Module::Git => Scope::Workspace(self.module_window()),
            _ => Scope::Window(self.module_window()),
        };
        let (handle, _) = self
            .link
            .shared
            .modules
            .activate(
                self.settings_modules(),
                module.builtin(),
                scope,
                Permission::Process,
                true,
            )
            .ok()?;
        handle.ready();
        Some(handle)
    }
}
