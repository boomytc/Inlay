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

impl App {
    /// 注册在用户选定目录内经过校验的数据贡献。两个窗口复用同一代实例。
    pub(crate) fn bind_extensions(&mut self) {
        use inlay_modules::{Capability::*, ModuleSpec};
        let host = &self.link.shared.modules;
        let specs: Vec<_> = self
            .enabled_extensions()
            .filter_map(|(id, version, flags, digest)| {
                let caps = [Theme, Icon, Language, Keymap]
                    .into_iter()
                    .zip(flags)
                    .filter_map(|(c, on)| on.then_some(c))
                    .collect();
                Some((
                    ModuleSpec::extension(id, caps)?,
                    version.to_owned(),
                    digest.to_owned(),
                ))
            })
            .collect();
        let ids: Vec<_> = specs.iter().map(|(s, ..)| s.id.clone()).collect();
        if host.installations(specs).is_ok() {
            self.extension_leases = ids
                .iter()
                .filter_map(|id| {
                    let (owner, _) = host.extension(id).ok()?;
                    owner.ready();
                    Some(owner)
                })
                .collect();
        }
    }
}
