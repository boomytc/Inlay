//! 排除的条目（`files.exclude`）：按用户配置和各目录的项目配置（`.inlay/config.json`）为打开的
//! 各个目录登记规则（见 [`set_exclude`]），规则变化后重新列出文件树、文件表和搜索结果。

use inlay_config::project_config_path;
use inlay_editor::{DEFAULT_EXCLUDE, rules_for, set_exclude};
use inlay_i18n::t;

use super::*;

impl App {
    /// 为目录 `root` 登记规则：用户配置的规则（没有时为默认的名单），加上 `root` 的项目配置中的
    /// 规则。无法理解的写法在角落提示；返回规则是否与之前不同。
    ///
    /// 读取 `root` 下的一个小文件；远端的目录不读项目配置。
    pub(in crate::app) fn register_exclude(
        &mut self,
        root: &Path,
        shared: Option<&Config>,
    ) -> bool {
        let local = Config::load_project(root).and_then(|(c, _)| c.files_exclude);
        let common = shared
            .and_then(|c| c.files_exclude.as_ref())
            .filter(|_| !inlay_backend::is_remote(root));
        let project = match common {
            Some(patterns) => Some(
                patterns
                    .iter()
                    .cloned()
                    .chain(local.into_iter().flatten())
                    .collect(),
            ),
            None => local,
        };
        let patterns = match (&self.config.files_exclude, project) {
            (None, None) => None,
            (user, project) => {
                let default = || DEFAULT_EXCLUDE.iter().map(|p| (*p).to_owned()).collect();
                let mut all: Vec<String> = user.clone().unwrap_or_else(default);
                all.extend(project.unwrap_or_default());
                Some(all)
            }
        };
        let (at, rules) = rules_for(root);
        let before = (at == root).then(|| rules.patterns()).flatten();
        let changed = before != patterns.as_deref();
        let invalid = set_exclude(root, patterns.as_deref());
        if !invalid.is_empty() {
            let patterns = invalid.join(", ");
            self.notify(
                NoticeKind::Warning,
                t!("workspace-exclude-invalid", patterns = patterns),
            );
        }
        changed
    }

    /// 为打开的各个目录重新登记规则；有变化时重新列出文件树、快速打开的文件表和搜索结果。
    pub(in crate::app) fn refresh_exclude(&mut self) {
        let Some(root) = self.editor.root().map(Path::to_path_buf) else {
            return;
        };
        let shared = self
            .editor
            .workspace
            .as_ref()
            .and_then(|w| w.project())
            .and_then(Config::workspace_settings);
        let mut changed = self.register_exclude(&root, shared.as_ref());
        for folder in self.extra_folders() {
            changed |= self.register_exclude(&folder, shared.as_ref());
        }
        if !changed {
            return;
        }
        self.rescan_tree(|_| {});
        self.picker_invalidate();
        if !self.panels.global.query.text().is_empty() {
            self.global_changed(true);
        }
        if !self.search_dialog.query.text().is_empty() {
            self.search_dialog_changed(true);
        }
    }

    /// 保存了文档 `id` 之后：它是某个打开的目录的项目配置时重新登记规则。
    pub(in crate::app) fn exclude_file_saved(&mut self, id: DocumentId) {
        let Some(path) = self.editor.document(id).and_then(|doc| doc.path.clone()) else {
            return;
        };
        let roots = self.editor.root().map(Path::to_path_buf).into_iter();
        let mut roots = roots.chain(self.extra_folders());
        if self.editor.workspace.as_ref().and_then(|w| w.project()) == Some(path.as_path())
            || roots.any(|root| project_config_path(&root) == path)
        {
            self.refresh_exclude();
        }
    }
}
