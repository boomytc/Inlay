//! 采用配置文件中的新配置：按变化的项更新本窗口。

use super::*;

impl App {
    /// 改用配置文件中刚写好的配置 `config`，按变化的项更新本窗口。
    ///
    /// `config` 由另一个窗口写入，或者是本窗口写回时文件中带有手动修改的项。更新的内容包括字体和
    /// 字号、Tab 宽度、主题和各开关，效果与在本窗口的设置页中修改相同，只是不再写文件。
    pub(super) fn apply_config(&mut self, config: Config) {
        let modules = self.settings_modules();
        let old_outline_open = self.outline_open();
        let old_outline_right = self.aux_tab_right(crate::app::AuxTab::Outline);
        let old_outline_dock = self.aux_tab_dock(crate::app::AuxTab::Outline);
        let old_outline_shown = self.outline_tab_shown();
        let old_outline_focused = self.focus == Focus::Outline;
        let terminal_snapshot = self.terminal_position_snapshot();
        let old = std::mem::replace(&mut self.config, config);
        let new = &self.config;
        if old.keymap != new.keymap || old.shortcuts != new.shortcuts {
            for problem in self.themes.extensions.install_keys(new) {
                eprintln!("inlay: {problem}");
            }
            self.keymap_changed();
        }
        let new = &self.config;
        let zoom = old.ui_zoom != new.ui_zoom;
        let fonts = (old.editor_font != new.editor_font || old.ui_font != new.ui_font)
            || (old.editor_size != new.editor_size || old.ui_size != new.ui_size)
            || (old.terminal_font != new.terminal_font || old.terminal_size != new.terminal_size)
            || (old.markdown_font != new.markdown_font || old.markdown_size != new.markdown_size)
            || (old.ui_font_weight != new.ui_font_weight
                || old.editor_font_weight != new.editor_font_weight
                || old.terminal_font_weight != new.terminal_font_weight);
        let theme = (old.theme != new.theme || old.dark_theme != new.dark_theme)
            || old.light_theme != new.light_theme;
        let tab_width = (old.tab_width != new.tab_width)
            .then_some(new.tab_width)
            .flatten();
        let terminal = old.terminal_minimum_contrast != new.terminal_minimum_contrast
            || old.terminal_bold_is_bright != new.terminal_bold_is_bright;
        let (wrap, sticky) = (
            old.word_wrap != new.word_wrap,
            old.sticky_scroll != new.sticky_scroll,
        );
        let align = (old.align_columns != new.align_columns).then_some(new.align_columns);
        let images = old.markdown_network_allowed() != new.markdown_network_allowed();
        let minimap = old.minimap != new.minimap
            || old.line_numbers != new.line_numbers
            || old.status_bar != new.status_bar
            || old.breadcrumbs != new.breadcrumbs;
        let breadcrumbs_enabled = old.breadcrumbs != new.breadcrumbs && self.breadcrumbs_enabled();
        let compact = old.compact_folders != new.compact_folders;
        let tree_sort_order = old.tree_sort_order != new.tree_sort_order;
        let tree_details = old.tree_show_details != new.tree_show_details;
        let exclude = old.files_exclude != new.files_exclude;
        let diff_layout = old.diff_inline != new.diff_inline;
        let diff_collapse = old.diff_collapse_unchanged != new.diff_collapse_unchanged;
        let combined_view = old.git_combined_diff != new.git_combined_diff;
        let language = old.language != new.language;
        // 窗口字体同步。
        let glyph_language =
            language && crate::set_locale(new.language.unwrap_or_default().resolve());
        let git_program = old.git_path != new.git_path;
        let scan_depth = old.repository_scan_depth != new.repository_scan_depth;
        let trust_all = old.git_trust_all_repositories != new.git_trust_all_repositories;
        let forget_credentials = old.git_remember_credentials != Some(false)
            && new.git_remember_credentials == Some(false);
        let forget_passwords = old.remote_remember_passwords == Some(true)
            && new.remote_remember_passwords != Some(true);
        let title_bar = old.ui_native_title_bar != new.ui_native_title_bar;
        let stop_outputs =
            old.saves_terminal_output(&self.state) && !new.saves_terminal_output(&self.state);
        let inlays = old.lsp_inlay_hints != new.lsp_inlay_hints;
        let lsp_servers = old.lsp_servers != new.lsp_servers;
        let extension_languages = old.extension_languages != new.extension_languages;
        let terminal_position = old.terminal_right != new.terminal_right;
        let outline_disabled = old.outline != new.outline && new.outline == Some(false);
        let outline_position_changed = old.outline_position != new.outline_position;

        if fonts || glyph_language {
            // 别的窗口已经用上了这些字体，这里也用得上；万一用不上，留着原来的字体。
            let _ = self.apply_fonts();
        } else if old.editor_line_height != new.editor_line_height {
            // 行高只影响度量和排版，不必重新加载字体。
            self.apply_font_sizes();
        }
        if zoom {
            self.apply_zoom();
        }
        if let Some(width) = tab_width {
            self.editor.tab_width = width;
            self.ensure_caret_visible();
        }
        if theme {
            self.apply_theme(self.config.theme.unwrap_or(ThemeChoice::Auto));
        } else if terminal {
            self.terminal_theme_changed();
        }
        if sticky {
            self.caches.sticky_cache = None;
        }
        if extension_languages {
            self.extension_languages_changed();
        }
        if wrap {
            self.word_wrap_changed();
        }
        if let Some(align) = align {
            self.editor.set_align_columns(align != Some(false));
        }
        if minimap {
            self.relayout();
        }
        if breadcrumbs_enabled {
            self.sync_breadcrumb_symbols(std::time::Instant::now());
        }
        if compact {
            self.apply_compact_folders();
        }
        if tree_sort_order {
            self.apply_tree_sort_order();
        }
        if tree_details {
            self.apply_tree_details();
        }
        if exclude {
            self.refresh_exclude();
        }
        if diff_collapse {
            self.apply_diff_collapse();
        }
        if diff_layout {
            self.apply_diff_layout();
        }
        if combined_view {
            self.apply_combined_view();
        }
        if old.git_log_placement != self.config.git_log_placement {
            self.apply_log_placement(false);
        }
        if old.git_commit_history != self.config.git_commit_history {
            self.sync_history_visibility();
        }
        if old.system_proxy != self.config.system_proxy
            || old.network_proxy != self.config.network_proxy
        {
            inlay_tools::proxy::configure(&self.config);
        }
        if images {
            self.refresh_markdown_images();
        }
        self.apply_module_changes(modules);
        if modules.git == self.git_enabled() && self.git_enabled() {
            if git_program {
                self.git_program_changed();
            } else if scan_depth {
                self.git_scan_repositories();
            } else if trust_all {
                self.git_trust_all_changed();
            }
        }
        if forget_credentials {
            crate::app::git::question::forget_credentials();
        }
        if forget_passwords {
            crate::app::remote::passwords::forget_all();
        }
        if stop_outputs {
            self.stop_terminal_outputs();
        }
        if inlays {
            self.lsp_inlays_changed();
        }
        if lsp_servers {
            self.lsp_servers_changed();
        }
        if outline_disabled {
            self.close_outline_tab_in(old_outline_dock, false);
        }
        if terminal_position {
            self.apply_terminal_position_change(terminal_snapshot);
        } else if !outline_disabled
            && outline_position_changed
            && old_outline_open
            && old_outline_right != self.aux_tab_right(crate::app::AuxTab::Outline)
        {
            self.relocate_outline_after_dock_change(
                old_outline_dock,
                old_outline_shown,
                old_outline_focused,
            );
        }
        // 模块关闭后它的那一页不再列出：设置停在该页时改到「模块」页。
        let page = self.settings.selected.page();
        if self.settings.open && !SettingsPage::listed(self.settings_modules()).any(|p| p == page) {
            self.settings_show_page(SettingsPage::Modules);
        }
        if modules.terminal == self.terminal_enabled() {
            self.reload_run_configs();
        }
        if title_bar {
            self.sync_title_bar();
        }
        self.vim_apply_config();
        if language {
            self.settings_locale_changed();
        }
        if self.settings.open {
            self.refresh_changed_settings();
        }
        self.relayout();
        self.request_redraw();
    }

    /// 界面语言改变后更新设置浮层中预先写好的文字：格式化页和语言服务器页的各行、出错提示，
    /// 以及含有旧文字的快照。
    pub(in crate::app) fn settings_locale_changed(&mut self) {
        if !self.settings.open {
            return;
        }
        self.relocalize_format_rows();
        self.relocalize_lsp_rows();
        // 与换页时相同：输入框的出错提示在下次提交时重新写出，无法使用的字体立即按新语言说明。
        self.settings.error = self.broken_font(self.settings.selected.page());
        self.settings.cache = None;
        self.settings.scroll_base = None;
    }
}
