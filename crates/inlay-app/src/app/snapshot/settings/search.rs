//! 设置分类栏顶部搜索框的测试：找出各页中名称或说明含有关键字的设置项，键盘和点击进出搜索结果。

use super::*;

/// 把焦点移到搜索框，把其中的文字换成 `query`。
fn search(app: &mut App, query: &str) {
    app.focus_settings_search();
    app.edit_field(|f| {
        f.set_text(query);
        true
    });
}

/// 返回当前列出的设置项和各组标题，不含「快捷键」组（见
/// [`search_reaches_the_keymap_and_command_shortcuts`]）。
fn listed(app: &App) -> (Vec<Setting>, Vec<String>) {
    let layout = app.settings_layout();
    let keys = |s: &Setting| s.page() == SettingsPage::Keys;
    let rows = (layout.rows.iter()).map(|r| r.setting).filter(|s| !keys(s));
    let titles = (layout.headings.iter())
        .map(|(_, title)| title.to_string())
        .filter(|title| title != SettingsPage::Keys.title());
    (rows.collect(), titles.collect())
}

#[test]
fn search_finds_settings_on_every_page() {
    let dir = search_folder("settings-search");
    let mut app = app_with(&dir, false);
    app.config.terminal_enabled = Some(true);
    app.open_settings();

    // 名称含「字号」的设置项分布在外观、编辑器、Markdown、终端四页：每页一组，以页名为标题，
    // 选中第一条。
    search(&mut app, "字号");
    assert!(app.settings_layout().searching);
    let (rows, titles) = listed(&app);
    let sizes = [
        Setting::UiSize,
        Setting::EditorSize,
        Setting::MarkdownSize,
        Setting::TerminalSize,
    ];
    assert_eq!(rows, sizes);
    assert_eq!(titles, ["外观", "编辑器", "Markdown", "终端"]);
    assert_eq!(app.settings.selected, Setting::UiSize);

    // 说明与配置键均参与匹配，不区分大小写：「lint」出现在「保存时修复问题」的说明中，
    // 以及 `terminal.shellIntegration` 配置键中。
    search(&mut app, "LINT");
    assert!(listed(&app).0.contains(&Setting::FixOnSave));

    // 主题位于「外观」，「模块」页另有声明式扩展安装入口。
    search(&mut app, "主题");
    let (rows, titles) = listed(&app);
    assert!(rows.contains(&Setting::LightTheme) && rows.contains(&Setting::DarkTheme));
    assert!(rows.contains(&Setting::InstallExtension));
    assert_eq!(titles, ["外观", "模块"]);

    // 组标题也参与匹配：按「Vim」一次搜到这一组的全部设置项，以及说明中提到 Vim 的光标样式。
    search(&mut app, "vim");
    let (rows, titles) = listed(&app);
    assert_eq!(rows, [Setting::VimMode, Setting::CursorStyle]);
    assert_eq!(titles, ["编辑器", "高级编辑"]);
    app.settings_toggle(Setting::VimMode);
    assert!(listed(&app).0.contains(&Setting::VimClipboard));
    app.settings_toggle(Setting::VimMode);

    search(&mut app, "光标与编辑");
    assert_eq!(
        listed(&app).0,
        [
            Setting::CursorStyle,
            Setting::CursorBlinking,
            Setting::SmoothCaret,
            Setting::DragAndDrop,
        ]
    );

    // 页名也参与匹配：搜到该页的全部设置项，以及名称中含有页名的其他设置项。
    search(&mut app, "markdown");
    let (rows, titles) = listed(&app);
    let page = SettingsPage::Markdown.sections(&Default::default());
    let all = page.into_iter().flat_map(|section| section.items);
    let cjk = Setting::AutoPair(inlay_config::AutoPair::Cjk);
    // 说明中提到 Markdown 的设置项也列出（保存时删除行尾空白，Markdown 文件除外）。
    let trim = Setting::TrimTrailingWhitespace;
    let expected = std::iter::once(cjk).chain(all).chain([trim]);
    assert_eq!(rows, expected.collect::<Vec<_>>());
    assert_eq!(titles, ["高级编辑", "Markdown", "格式化"]);

    // 没有匹配时正文为空，键盘移动不做任何事。
    search(&mut app, "没有这一项");
    assert!(listed(&app).0.is_empty());
    app.settings_move(true);

    // 「光标」：终端页的光标样式和光标闪烁都在其中。
    search(&mut app, "光标");
    let (rows, titles) = listed(&app);
    let terminal: Vec<_> = (rows.into_iter())
        .filter(|row| row.page() == SettingsPage::Terminal)
        .collect();
    let cursor = [
        Setting::TerminalCursorStyle,
        Setting::TerminalCursorBlinking,
    ];
    assert_eq!(terminal, cursor);
    assert!(titles.iter().any(|t| t == SettingsPage::Terminal.title()));

    // 「自动配对」：各种括号与引号的开关都在其中。
    search(&mut app, "自动配对");
    let pairs = inlay_config::AutoPair::ALL.map(Setting::AutoPair);
    assert_eq!(listed(&app).0, pairs);

    // 终端模块关闭时仍以灰显分组呈现命中的终端设置项，并提供一键启用入口。
    app.config.terminal_enabled = Some(false);
    search(&mut app, "字号");
    let layout = app.settings_layout();
    let enabled: Vec<_> = layout
        .rows
        .iter()
        .filter(|r| !r.disabled && r.setting.page() != SettingsPage::Keys)
        .map(|r| r.setting)
        .collect();
    let disabled: Vec<_> = layout
        .rows
        .iter()
        .filter(|r| r.disabled)
        .map(|r| r.setting)
        .collect();
    assert_eq!(
        enabled,
        [Setting::UiSize, Setting::EditorSize, Setting::MarkdownSize]
    );
    assert_eq!(disabled, [Setting::TerminalSize]);
    assert!(
        layout
            .enable_buttons
            .iter()
            .any(|(_, m)| *m == Setting::TerminalModule)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn keyboard_and_clicks_move_in_and_out_of_search() {
    let dir = search_folder("settings-search-keys");
    let mut app = app_with(&dir, false);
    app.config.terminal_enabled = Some(true);
    app.open_settings();

    // 回归：只是输入关键字预览结果，清空搜索框后回到原来的页；搜索框为空时按 `↓` 留在当前页，
    // 不跳到第一页的第一项。
    app.settings_show_page(SettingsPage::Editor);
    let start = app.settings.selected;
    search(&mut app, "字号");
    assert_eq!(app.settings.selected, Setting::UiSize);
    search(&mut app, "");
    assert_eq!(app.settings.selected, start);
    assert_eq!(app.settings_layout().page, SettingsPage::Editor);
    app.focus_settings_search();
    app.settings_enter_results();
    assert_eq!(app.settings_layout().page, SettingsPage::Editor);
    assert_eq!(app.focus, Focus::Settings);

    // 点击搜索框：焦点移到搜索框。
    click_part(&mut app, SettingsPart::SearchField);
    assert_eq!(app.focus, Focus::SettingsSearch);

    // ↓ 进入结果：焦点回到浮层，选中第一条，上下在结果之间移动，到头后不再移动。
    search(&mut app, "字号");
    app.settings_enter_results();
    assert_eq!(app.focus, Focus::Settings);
    assert!(app.settings.keyboard);
    for _ in 0..5 {
        app.settings_move(true);
    }
    assert_eq!(app.settings.selected, Setting::KeyMatches);
    app.settings_move(false);
    assert_eq!(app.settings.selected, Setting::TerminalSize);
    // 结果就是该设置项本身，可以直接调整。
    app.settings_step(true);
    assert_eq!(
        app.config.terminal_size,
        Some(crate::theme::TERMINAL_FONT_DEFAULT + 1.0)
    );

    // 清空搜索框：回到选中项所在的页，仍选中它。
    app.settings_move(false);
    app.settings_move(false);
    search(&mut app, "");
    let layout = app.settings_layout();
    assert!(!layout.searching);
    assert_eq!(layout.page, SettingsPage::Editor);
    assert_eq!(app.settings.selected, Setting::EditorSize);

    // 搜索时点击分类栏中的一页：离开搜索结果，显示该页。在快捷键页搜索时正文同样是结果。
    app.settings_show_page(SettingsPage::Keys);
    search(&mut app, "字号");
    assert!(app.settings_layout().searching);
    click_part(&mut app, SettingsPart::Page(SettingsPage::Format));
    let layout = app.settings_layout();
    assert!(!layout.searching);
    assert_eq!(layout.page, SettingsPage::Format);
    assert!(app.settings.search.text().is_empty());

    // 重新打开设置时搜索框为空。
    search(&mut app, "字号");
    app.close_settings();
    app.open_settings();
    assert!(!app.settings_layout().searching);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 取值与默认不同的项在名称后面有「恢复默认」，点击后去掉配置文件中的这一项；写了值但与默认
/// 相同的项没有。
#[test]
fn changed_settings_can_be_reset() {
    let dir = search_folder("settings-reset");
    let mut app = app_with(&dir, false);
    app.config.editor_size = Some(17.0);
    app.config.minimap = Some(false);
    app.open_settings();
    app.settings_show_page(SettingsPage::Editor);
    assert_eq!(app.settings.changed, [Setting::EditorSize]);
    app.settings_toggle(Setting::WordWrap);
    assert_eq!(
        app.settings.changed,
        [Setting::EditorSize, Setting::WordWrap]
    );
    // 「自动换行」不一定在测试窗口的可见范围内：先滚到它所在的一行。
    let layout = app.settings_layout();
    let row = layout.row(Setting::WordWrap).unwrap().row;
    let top = row.y - layout.body.y + app.settings.scroll;
    app.settings.scroll = top.clamp(0.0, layout.max_scroll());
    paint(&mut app);
    click_part(&mut app, SettingsPart::Reset(Setting::WordWrap));
    assert!(!app.switch_on(Setting::WordWrap) && app.config.word_wrap.is_none());
    // 其余各项不变。
    assert_eq!(app.config.editor_size, Some(17.0));
    assert_eq!(app.settings.changed, [Setting::EditorSize]);
    app.settings.scroll = 0.0;
    paint(&mut app);
    assert_eq!(app.hits.reset_links.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：搜索设置不列出快捷键。搜「快捷键」列出键位方案，搜命令名列出相符的命令，点击后在
/// 「快捷键」页中查看，该页的搜索框换成同一段文字。
#[test]
fn search_reaches_the_keymap_and_command_shortcuts() {
    crate::keymap::install(
        crate::keymap::Preset::Idea,
        &crate::keymap::Custom::default(),
    );
    let mut app = blank_app(false);
    app.open_settings();

    let rows = |app: &App| -> Vec<Setting> {
        let layout = app.settings_layout();
        layout.rows.iter().map(|r| r.setting).collect()
    };
    search(&mut app, "快捷键");
    assert!(rows(&app).contains(&Setting::Keymap), "{:?}", rows(&app));
    let layout = app.settings_layout();
    assert!(layout.headings.iter().any(|(_, t)| *t == "快捷键"));

    search(&mut app, "转到行");
    assert_eq!(rows(&app), [Setting::KeyMatches]);
    assert!(crate::keymap::count_matches("转到行") > 0);
    app.settings_open_menu(Setting::KeyMatches);
    assert!(!app.settings_searching());
    assert_eq!(app.settings_layout().page, SettingsPage::Keys);
    assert_eq!(app.settings.keys_query.text(), "转到行");
    assert_eq!(app.focus, Focus::KeySearch);
}

/// 配置键匹配（`wordWrap`、`confirmPush`、`commitHistory`）与已关闭模块灰显分组一键启用。
#[test]
fn search_matches_config_keys_and_enables_disabled_modules() {
    let dir = search_folder("settings-search-keys-disabled");
    let mut app = app_with(&dir, false);
    app.config.git_enabled = Some(false);
    app.open_settings();

    search(&mut app, "wordWrap");
    assert!(listed(&app).0.contains(&Setting::WordWrap));

    search(&mut app, "confirmPush");
    let layout = app.settings_layout();
    assert!(
        layout
            .rows
            .iter()
            .any(|r| r.setting == Setting::GitConfirmPush && r.disabled)
    );
    assert!(
        layout
            .enable_buttons
            .iter()
            .any(|(_, m)| *m == Setting::GitModule)
    );

    search(&mut app, "commitHistory");
    let layout = app.settings_layout();
    let row = layout.row(Setting::GitCommitHistory).unwrap();
    assert!(row.disabled);
    // 灰显行不可直接交互。
    let row_center = (
        row.control.x + row.control.w / 2.0,
        row.control.y + row.control.h / 2.0,
    );
    assert_eq!(app.settings_part_at(row_center.0, row_center.1), None);

    // 点击「启用模块」按钮后 Git 模块立即开启，该设置项转为可交互状态。
    click_part(&mut app, SettingsPart::EnableModule(Setting::GitModule));
    assert!(app.git_enabled());
    let layout = app.settings_layout();
    let row = layout.row(Setting::GitCommitHistory).unwrap();
    assert!(!row.disabled);
    assert!(layout.enable_buttons.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

/// 窗口会话内记住上次打开的设置页与滚动位置；「已修改 (N)」筛选、打开配置文件和重新运行快速设置。
#[test]
fn settings_remembers_context_filters_modified_opens_config_and_reruns_setup() {
    let dir = search_folder("settings-ux-enhancements");
    let config_path = dir.join("config.json");
    let mut app = app_with(&dir.join("src/main.rs"), false);
    app.store.config_path = Some(config_path.clone());
    app.config.editor_size = Some(17.0);
    app.config.word_wrap = Some(true);
    app.open_settings();

    // 切换到编辑器页并滚动，关闭后重开延续上下文。
    app.settings_show_page(SettingsPage::Editor);
    let max = app.settings_layout().max_scroll();
    assert!(max > 20.0);
    app.settings.scroll = 40.0_f32.min(max);
    let saved_scroll = app.settings.scroll;
    app.close_settings();
    app.open_settings();
    assert_eq!(app.settings_layout().page, SettingsPage::Editor);
    assert!((app.settings.scroll - saved_scroll).abs() < 1.0);

    // 「已修改 (N)」筛选仅列出非默认设置项。
    click_part(&mut app, SettingsPart::ModifiedFilter);
    let layout = app.settings_layout();
    assert!(layout.modified_only);
    let shown: Vec<_> = layout.rows.iter().map(|r| r.setting).collect();
    assert_eq!(shown, [Setting::EditorSize, Setting::WordWrap]);
    // 再次点击退出筛选。
    click_part(&mut app, SettingsPart::ModifiedFilter);
    assert!(!app.settings_layout().modified_only);

    // 「打开配置文件」关闭设置并在编辑区打开 config.json。
    click_part(&mut app, SettingsPart::OpenConfig);
    assert!(!app.settings.open);
    assert!(config_path.exists());
    assert_eq!(
        app.editor.active().and_then(|d| d.path.as_deref()),
        Some(config_path.as_path())
    );

    // 在已打开工作区和文件的窗口中，从设置页点击「重新运行快速设置」以覆盖层展示并可完成退出。
    app.open_settings();
    app.settings_show_page(SettingsPage::General);
    app.settings_scroll_into_view();
    let row = app.settings_layout().row(Setting::QuickSetup).unwrap().row;
    let layout = app.settings_layout();
    let top = row.y - layout.body.y + app.settings.scroll;
    app.settings.scroll = top.clamp(0.0, layout.max_scroll());
    click_part(&mut app, SettingsPart::Action(Setting::QuickSetup));
    assert!(!app.settings.open);
    assert!(app.setup_shown() && app.setup.overlay);
    paint(&mut app);
    let (done_rect, _) = *app
        .hits
        .start
        .iter()
        .find(|(_, a)| *a == StartAction::FinishSetup)
        .unwrap();
    click(
        &mut app,
        (
            done_rect.x + done_rect.w / 2.0,
            done_rect.y + done_rect.h / 2.0,
        ),
    );
    assert!(!app.setup_shown() && !app.setup.overlay);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 回归：已关闭模块的灰显设置行不得登记「恢复默认」/「安装方法…」链接命中；
/// 开启动效时，启用模块后首帧布局立即反映真实 `settings_modules()` 而非导航弹簧比例。
#[test]
fn disabled_module_rows_hide_reset_and_install_links_and_enable_immediately_with_animation() {
    let dir = search_folder("settings-disabled-links-and-anim");
    let mut app = app_with(&dir, false);
    app.config.ui_animations = Some(true);
    app.config.git_enabled = Some(false);
    app.config.git_confirm_push = Some(false);
    app.config.lsp_enabled = Some(false);
    app.open_settings();

    // 1. 「已修改」视图里已关闭的 Git 模块行灰显，不登记 reset_links 命中。
    click_part(&mut app, SettingsPart::ModifiedFilter);
    paint(&mut app);
    let layout = app.settings_layout();
    assert!(
        layout
            .rows
            .iter()
            .any(|r| r.setting == Setting::GitConfirmPush && r.disabled)
    );
    assert!(
        !app.hits
            .reset_links
            .iter()
            .any(|(s, _)| *s == Setting::GitConfirmPush),
        "已关闭模块的灰显行不应登记恢复默认链接命中：{:?}",
        app.hits.reset_links
    );

    // 2. 搜索已关闭 LSP 模块的工具行时，不登记 install_links 命中。
    let lsp_setting = Setting::LspCommand("rust", 0);
    app.settings.listed.lsp = vec![("rust", 0)];
    app.settings.tool_rows.push((
        lsp_setting,
        crate::app::settings::FormatRow {
            tool: "rust-analyzer".to_owned(),
            unset: false,
            detail: "auto".to_owned(),
            auto: None,
            project: None,
            warning: Some("missing".to_owned()),
            install: vec!["rustup component add rust-analyzer".to_owned()],
            removable: false,
        },
    ));
    click_part(&mut app, SettingsPart::ModifiedFilter);
    search(&mut app, "rust-analyzer");
    let layout = app.settings_layout();
    assert!(
        layout
            .rows
            .iter()
            .any(|r| r.setting == lsp_setting && r.disabled)
    );
    paint(&mut app);
    assert!(
        !app.hits
            .install_links
            .iter()
            .any(|(s, _)| *s == lsp_setting),
        "已关闭模块的灰显行不应登记安装方法链接命中：{:?}",
        app.hits.install_links
    );

    // 3. 开启动效时启用 Git 模块：即便导航动画首帧 share 仍为 0，布局仍立即退出灰显态。
    search(&mut app, "confirmPush");
    assert!(
        app.settings_layout()
            .row(Setting::GitConfirmPush)
            .unwrap()
            .disabled
    );
    click_part(&mut app, SettingsPart::EnableModule(Setting::GitModule));
    assert!(app.git_enabled());
    assert!(
        !app.settings_layout()
            .row(Setting::GitConfirmPush)
            .unwrap()
            .disabled,
        "启用模块后首帧布局应立即按真实模块状态解除灰显"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 搜索与「已修改」视图按行判断说明文字；「恢复默认」严格裁剪在控件左侧；
/// 同时开启「已修改」与搜索时顶部标题显示联合状态。
#[test]
fn settings_search_and_modified_keep_per_row_descriptions_clip_reset_and_show_combined_title() {
    let dir = search_folder("settings-clarity-and-reset-clip");
    let mut app = app_with(&dir, false);
    app.config.editor_size = Some(17.0);
    app.config.word_wrap = Some(true);
    app.open_settings();

    // 常规页标题。
    app.settings_show_page(SettingsPage::Editor);
    let layout = app.settings_layout();
    assert_eq!(layout.header_title(), SettingsPage::Editor.title());

    // 仅「已修改」视图：同属编辑器组的 EditorSize（无说明）与 WordWrap（有说明）共存时，
    // 按行判断行高，不再因混入无说明项而抹除 WordWrap 的说明。
    click_part(&mut app, SettingsPart::ModifiedFilter);
    let layout = app.settings_layout();
    assert_eq!(
        layout.header_title(),
        inlay_i18n::t!("settings-modified-title")
    );
    let size_row = layout.row(Setting::EditorSize).unwrap();
    let wrap_row = layout.row(Setting::WordWrap).unwrap();
    assert!(size_row.row.h < crate::theme::SETTINGS_ROW_TALL);
    assert!(
        wrap_row.row.h >= crate::theme::SETTINGS_ROW_TALL,
        "已修改视图中带说明的设置项应保留说明行高"
    );

    // 窄窗绘制时，「恢复默认」命中区与文本严格落在 `row.control.x - 10.0` 左侧。
    app.frame.renderer = Some(offscreen(&app, (480.0, 540.0), SCALE));
    app.relayout();
    paint(&mut app);
    let narrow_layout = app.settings_layout();
    assert!(!app.hits.reset_links.is_empty());
    for &(setting, hit) in &app.hits.reset_links {
        let control = narrow_layout.row(setting).unwrap().control;
        assert!(
            hit.right() <= control.x - 10.0 + 0.01,
            "{setting:?}: reset hit.right()={} 超过 control.x - 10 = {}",
            hit.right(),
            control.x - 10.0
        );
    }

    // 同时开启「已修改」与搜索：标题清晰展示联合状态，且按行保留说明。
    search(&mut app, "editor");
    let combined_layout = app.settings_layout();
    assert!(combined_layout.modified_only && combined_layout.searching);
    assert_eq!(
        combined_layout.header_title(),
        inlay_i18n::t!("settings-modified-search-results")
    );
    assert!(
        combined_layout.row(Setting::WordWrap).unwrap().row.h >= crate::theme::SETTINGS_ROW_TALL
    );

    // 关闭「已修改」仅保留搜索：标题切回普通搜索结果，且跨组仍按行保留说明。
    click_part(&mut app, SettingsPart::ModifiedFilter);
    let search_layout = app.settings_layout();
    assert!(!search_layout.modified_only && search_layout.searching);
    assert_eq!(
        search_layout.header_title(),
        inlay_i18n::t!("settings-search-results")
    );
    assert!(
        search_layout.row(Setting::EditorSize).unwrap().row.h < crate::theme::SETTINGS_ROW_TALL
    );
    assert!(search_layout.row(Setting::WordWrap).unwrap().row.h >= crate::theme::SETTINGS_ROW_TALL);

    let _ = std::fs::remove_dir_all(&dir);
}
