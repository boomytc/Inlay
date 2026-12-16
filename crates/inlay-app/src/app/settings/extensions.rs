//! 扩展安装、切换、回退及移除。读文件、摘要和落盘均在后台；选择框只引用已校验的快照。

use super::*;
use crate::extensions::check;
use inlay_extensions::{Candidate, Change, Entry, Index, Package, Store as ExtensionStore};
use std::collections::BTreeSet;

fn callback(done: impl FnOnce(&mut App) + Send + 'static) -> UserEvent {
    UserEvent::Completed(Completion(Box::new(done)))
}

fn resource_list(p: &Package) -> String {
    let r = p.resources();
    let mut names = Vec::new();
    for (kind, items) in [
        (
            t!("settings-extension-themes"),
            r.themes.keys().cloned().collect::<Vec<_>>(),
        ),
        (
            t!("settings-extension-icons"),
            r.icons.keys().map(|name| format!("*.{name}")).collect(),
        ),
        (
            t!("settings-extension-syntax"),
            r.languages.keys().cloned().collect(),
        ),
        (
            t!("settings-extension-keys"),
            r.shortcuts
                .iter()
                .map(|(action, keys)| format!("{} ({})", action, keys.join(", ")))
                .collect(),
        ),
    ] {
        if !items.is_empty() {
            names.push(format!("{} · {}", kind, summarize(items)));
        }
    }
    names.join("\n")
}

fn summarize(items: Vec<String>) -> String {
    let mut text = items
        .iter()
        .take(6)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > 6 {
        text.push_str(&format!(" … (+{})", items.len() - 6));
    }
    text
}

impl App {
    /// 向模块宿主提供已启用、通过校验的扩展身份和贡献，顺序为主题、图标、语法、快捷键。
    pub(crate) fn enabled_extensions(&self) -> impl Iterator<Item = (&str, &str, [bool; 4], &str)> {
        self.themes
            .extensions
            .enabled
            .iter()
            .map(|(id, v, c, hash)| (id.as_str(), v.as_str(), *c, hash.as_str()))
    }

    /// 在提交后由每个窗口切换到同一个已验证的资源快照。
    pub(in crate::app) fn extensions_changed(&mut self) {
        self.bind_extensions();
        let old_count = self.settings.listed.extensions;
        let active = &self.themes.extensions;
        let _ = active.activate(&self.config);
        self.settings.listed.extensions = active.index.entries().len();
        if matches!(self.settings.selected, Setting::Extension(_)) {
            self.settings.selected = Setting::InstallExtension;
        }
        if old_count != self.settings.listed.extensions {
            self.settings.hover = None;
        }
        active.refresh_documents(&mut self.editor);
        self.keymap_changed();
        if self.settings.open {
            self.settings_scroll_into_view();
        }
    }

    fn extension_problem(&mut self, reason: String) {
        self.notify(
            NoticeKind::Error,
            t!("settings-extension-error", reason = reason),
        );
    }

    /// 只在用户主动从本机文件夹安装时读取外部目录。
    pub(in crate::app) fn prepare_extension(&mut self, path: PathBuf) {
        if !self.settings.open {
            return;
        }
        if self.store.config_path.is_none() {
            return self.extension_problem(t!("settings-extension-no-config").to_owned());
        }
        if inlay_backend::is_remote(&path) {
            return self.extension_problem(t!("settings-extension-local").to_owned());
        }
        self.settings.extension_request = self.settings.extension_request.wrapping_add(1);
        let request = self.settings.extension_request;
        let shown = path.display().to_string();
        self.prepare(
            move || {
                let candidate = Candidate::read(&path)?;
                check(candidate.package())?;
                Ok(Arc::new(candidate))
            },
            move |app, result| {
                if !app.settings.open || app.settings.extension_request != request {
                    return;
                }
                match result {
                    Ok(candidate) => {
                        let index = app.themes.extensions.index.clone();
                        let pkg = candidate.package();
                        let mut detail = app.extension_preview(pkg, &shown);
                        let title = format!("{}   {}", pkg.name(), pkg.version());
                        let verb = if index.entries().iter().any(|e| e.id() == pkg.id()) {
                            t!("settings-extension-update")
                        } else {
                            t!("settings-extension-install")
                        };
                        let mut choices = Vec::new();
                        if app.themes.extensions.accepts(pkg) {
                            choices.push(AlertButton::new(verb));
                        } else {
                            detail.push_str("\n\n");
                            detail.push_str(t!("settings-extension-capacity"));
                        }
                        // 安装后保持停用不占用语法注册表的名额。
                        let inactive = choices.len();
                        choices.push(AlertButton::new(t!("settings-extension-inactive-install")));
                        choices.push(AlertButton::cancel(t!("common-cancel")));
                        app.show_alert(&title, &detail, choices, None, move |i, _| {
                            if i > inactive {
                                return None;
                            }
                            let change = Change::Install(candidate.clone(), i < inactive);
                            let index = index.clone();
                            Some(callback(move |app| app.apply_extension(index, change)))
                        });
                    }
                    Err(error) => app.extension_problem(error),
                }
            },
        );
    }

    /// 汇总会覆盖的已安装贡献、内置关联和用户快捷键。用户配置始终优先。
    fn extension_preview(&self, package: &Package, source: &str) -> String {
        let catalog = &self.themes.extensions;
        let r = package.resources();
        let mut conflicts = BTreeSet::new();
        for e in catalog.index.entries() {
            if e.id() == package.id() {
                conflicts.insert(format!(
                    "{} {} → {}",
                    e.id(),
                    e.version(),
                    package.version()
                ));
            }
        }
        for (name, lang) in &r.languages {
            for (owner, ids) in &catalog.language_ids {
                if ids.contains(name) {
                    conflicts.insert(format!("{name} · {owner}"));
                }
            }
            for k in lang
                .files
                .iter()
                .cloned()
                .chain(lang.extensions.iter().map(|ext| format!("*.{ext}")))
            {
                if let Some(other) = catalog.languages.get(&k) {
                    conflicts.insert(format!("{k} · {other}"));
                }
                let built = inlay_syntax::detect(&k);
                if built.id != inlay_syntax::detect("").id {
                    conflicts.insert(format!("{k} · {} → {name}", built.name));
                }
            }
        }
        for ext in r.icons.keys() {
            let file = format!("x.{ext}");
            if catalog.icons.as_ref().is_some_and(|v| v.contains_key(ext))
                || crate::theme::file_kind(&file).0 != crate::icons::FileGlyph::Plain
            {
                conflicts.insert(format!("*.{ext} · {}", t!("settings-extension-icons")));
            }
        }
        for (action, specs) in &r.shortcuts {
            if self.config.shortcuts.contains_key(action) || catalog.shortcuts.contains_key(action)
            {
                conflicts.insert(action.clone());
            }
            for spec in specs {
                if let Some(keys) = keymap::parse_spec(spec) {
                    for key in keymap::current()
                        .iter()
                        .filter(|key| keymap::clashes(keys, (key.first, key.second)))
                    {
                        conflicts.insert(format!("{spec} · {}", key.action.title()));
                    }
                }
            }
        }
        let mut lines = vec![
            format!("{}   ·   API v1", package.id()),
            source.to_owned(),
            resource_list(package),
        ];
        if !conflicts.is_empty() {
            lines.push(format!(
                "{} · {}",
                t!("settings-extension-conflicts"),
                summarize(conflicts.into_iter().collect())
            ));
            lines.push(t!("settings-extension-priority").to_owned());
        }
        lines.join("\n")
    }

    pub(super) fn manage_extension(&mut self, i: usize) {
        let index = self.themes.extensions.index.clone();
        let Some(entry) = index.entries().get(i).cloned() else {
            return;
        };
        let title = format!("{}   {}", entry.name(), entry.version());
        let verb = if entry.enabled() {
            t!("settings-extension-disable")
        } else {
            t!("settings-extension-enable")
        };
        let mut choices = vec![AlertButton::new(verb)];
        if entry.previous().is_some() {
            choices.push(AlertButton::new(t!("settings-extension-rollback")));
        }
        let remove = choices.len();
        choices.push(AlertButton::destructive(t!("settings-extension-remove")));
        choices.push(AlertButton::cancel(t!("common-cancel")));
        let mut detail = entry.id().to_owned();
        let catalog = &self.themes.extensions;
        if let Some(issue) = catalog.failed.get(entry.id()) {
            detail.push_str(&format!("\n{} · {issue}", t!("settings-extension-invalid")));
            if let Some(version) = catalog.fallback(entry.id()) {
                detail.push_str(&format!(
                    "\n{} · {version}",
                    t!("settings-extension-fallback")
                ));
            }
        }
        if let Some((_, _, flags, _)) = self.enabled_extensions().find(|(id, ..)| *id == entry.id())
        {
            let kinds = [
                t!("settings-extension-themes"),
                t!("settings-extension-icons"),
                t!("settings-extension-syntax"),
                t!("settings-extension-keys"),
            ];
            detail.push('\n');
            detail.push_str(
                &kinds
                    .into_iter()
                    .zip(flags)
                    .filter_map(|(kind, contributes)| contributes.then_some(kind))
                    .collect::<Vec<_>>()
                    .join(" · "),
            );
        }
        if let Some(v) = entry.previous() {
            detail.push_str(&format!("\n{} · {v}", t!("settings-extension-previous")));
        }
        self.show_alert(&title, &detail, choices, None, move |i, _| {
            if i > remove {
                return None;
            }
            let index = index.clone();
            let entry = entry.clone();
            Some(callback(move |app| {
                let id = entry.id().to_owned();
                if i == remove {
                    app.show_confirm(
                        t!("settings-extension-remove-confirm"),
                        entry.id(),
                        t!("settings-extension-remove"),
                        move |ok| {
                            let index = index.clone();
                            let id = id.clone();
                            ok.then(|| {
                                callback(move |app| {
                                    app.apply_extension(index, Change::Uninstall(id))
                                })
                            })
                        },
                    );
                } else if i == 0 && entry.enabled() {
                    app.apply_extension(index, Change::Enable(id, false));
                } else {
                    app.preview_existing_extension(index, entry, i > 0);
                }
            }))
        });
    }

    fn preview_existing_extension(&mut self, index: Index, entry: Entry, rollback: bool) {
        let Some(path) = self.store.config_path.clone() else {
            return;
        };
        let active_after_change = !rollback || entry.enabled();
        let id = entry.id().to_owned();
        self.prepare(
            move || {
                let pkg = ExtensionStore::beside(&path).package(&entry, rollback)?;
                pkg.validate_syntax()?;
                check(&pkg)?;
                Ok(pkg)
            },
            move |app, result| {
                if !app.settings.open || index != app.themes.extensions.index {
                    return;
                }
                let pkg = match result {
                    Ok(p) => p,
                    Err(reason) => return app.extension_problem(reason),
                };
                if active_after_change && !app.themes.extensions.accepts(&pkg) {
                    return app.extension_problem(t!("settings-extension-capacity").to_owned());
                }
                let detail = app.extension_preview(&pkg, "");
                let title = format!("{}   {}", pkg.name(), pkg.version());
                let verb = if rollback {
                    t!("settings-extension-rollback")
                } else {
                    t!("settings-extension-enable")
                };
                let buttons = vec![
                    AlertButton::new(verb),
                    AlertButton::cancel(t!("common-cancel")),
                ];
                app.show_alert(&title, &detail, buttons, None, move |i, _| {
                    let change = if rollback {
                        Change::Rollback(id.clone())
                    } else {
                        Change::Enable(id.clone(), true)
                    };
                    let index = index.clone();
                    (i == 0).then(|| callback(move |app| app.apply_extension(index, change)))
                });
            },
        );
    }

    fn apply_extension(&mut self, index: Index, change: Change) {
        let Some(config) = self.store.config_path.clone() else {
            return;
        };
        let store = ExtensionStore::beside(&config);
        let proxy = self.link.proxy.clone();
        let previous = Arc::downgrade(&self.themes.extensions);
        self.prepare(
            move || {
                let saved = store.commit(&index, &change);
                let started = Instant::now();
                let loaded = Themes::reload(
                    Some(&config.with_file_name("themes")),
                    previous.upgrade().as_ref(),
                );
                let local = match proxy {
                    Some(proxy) => {
                        // 即使发起安装的窗口关闭，也把已提交的状态广播到其余窗口。
                        let _ =
                            proxy.send_event(UserEvent::ThemesLoaded(started, Box::new(loaded)));
                        None
                    }
                    None => Some(loaded),
                };
                (saved, local)
            },
            |app, (saved, local)| {
                if let Some((themes, warnings)) = local {
                    app.reload_themes(Arc::new(themes));
                    for warning in warnings {
                        app.extension_problem(warning);
                    }
                }
                if let Err(error) = saved {
                    app.extension_problem(error);
                }
            },
        );
    }
}
