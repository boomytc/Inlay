//! 状态栏、编辑区查找条、分隔条与空编辑区欢迎页在窄窗/窄分屏下的响应式布局与提示测试。

use super::*;

/// 变更等位数的列号时，行号、冒号的实际墨迹与整个热区都不应移动。
#[test]
fn status_position_keeps_the_line_and_colon_still() {
    let dir = sample_folder("status-digit-cells");
    let file = dir.join("line.txt");
    std::fs::write(&file, "x".repeat(100)).unwrap();
    let mut app = app_with(&file, false);
    let mut read = |column: usize| {
        app.editor.active_mut().unwrap().selection = Selection::point(column - 1);
        paint(&mut app);
        let rect = app
            .hits
            .status
            .iter()
            .find(|(_, i)| *i == StatusItem::Position)
            .unwrap()
            .0;
        // 取「1:11」左侧的行号和冒号，不采到两位列号。
        let mut prefix = Vec::new();
        for y in 0..(rect.h * SCALE) as usize {
            for x in 0..(rect.w * SCALE * 0.4) as usize {
                prefix.push(pixel(
                    &app,
                    (rect.x + x as f32 / SCALE, rect.y + y as f32 / SCALE),
                ));
            }
        }
        assert!(prefix.iter().any(|&p| !near(p, app.palette.frame_bg)));
        (rect.x, rect.w, prefix)
    };
    assert_eq!(read(11), read(88));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 状态栏窄窗响应式防溢出：保底左侧消息区、按优先级隐藏低频元数据、截断长分支名并补齐 6 项 Tooltip。
#[test]
fn narrow_status_bar_reserves_left_room_truncates_branch_and_exposes_tooltips() {
    use crate::app::{Hover, StatusItem};

    let dir = sample_folder("status-responsive");
    let file = dir.join("main.rs");
    std::fs::write(&file, "fn main() {\n    println!(\"hello\");\n}\n").unwrap();
    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    app.open_path(&root.join("main.rs"));

    // 模拟超长分支名与多工作树场景，验证截断与完整 Tooltip。
    let long_branch = "feature/very-long-branch-name-for-status-bar-overflow-protection";
    app.git.status = Some(inlay_git::Status {
        head: Some(inlay_git::Head::Branch(long_branch.to_owned())),
        ahead: 2,
        behind: 1,
        ..Default::default()
    });
    app.git.root = Some(root.clone());
    app.git.worktrees = vec![
        inlay_git::Worktree {
            path: root.clone(),
            head: Some(inlay_git::Head::Branch(long_branch.to_owned())),
            oid: None,
            locked: false,
            prunable: false,
        },
        inlay_git::Worktree {
            path: root.join("wt-extra-long-worktree-name"),
            head: Some(inlay_git::Head::Branch("other".to_owned())),
            oid: None,
            locked: false,
            prunable: false,
        },
    ];
    app.flash("已保存当前文件并等待快捷键后续按键");

    // 宽窗口：所有文档元数据、分支、工作树与 6 项 Tooltip 均可用，且分支胶囊不超过最大宽度上限。
    let wide = offscreen(&app, (1280.0, 600.0), SCALE);
    app.frame.renderer = Some(wide);
    app.measure_fonts();
    paint(&mut app);

    let find_hit = |app: &App, item: StatusItem| {
        app.hits
            .status
            .iter()
            .find(|(_, i)| *i == item)
            .map(|(r, _)| *r)
    };
    for item in [
        StatusItem::LineEnding,
        StatusItem::Encoding,
        StatusItem::Indent,
        StatusItem::Language,
        StatusItem::Position,
        StatusItem::Branch,
        StatusItem::Worktree,
        StatusItem::Settings,
    ] {
        assert!(find_hit(&app, item).is_some(), "宽窗下应显示 {item:?}");
    }
    let branch_rect = find_hit(&app, StatusItem::Branch).unwrap();
    let language = find_hit(&app, StatusItem::Language).unwrap();
    let indent = find_hit(&app, StatusItem::Indent).unwrap();
    let lock = find_hit(&app, StatusItem::ReadOnly).unwrap();
    assert!(lock.x - language.right() > language.x - indent.right());
    assert!(
        branch_rect.w <= 172.0,
        "分支项胶囊应受 160px 内容上限约束：{branch_rect:?}"
    );
    let wt_rect = find_hit(&app, StatusItem::Worktree).unwrap();
    assert!(
        wt_rect.w <= 172.0,
        "工作树项胶囊应受 160px 内容上限约束：{wt_rect:?}"
    );

    // 验证 6 个可点击状态项的双语 Tooltip，分支与工作树包含完整名称。
    for item in [
        StatusItem::LineEnding,
        StatusItem::Encoding,
        StatusItem::Indent,
        StatusItem::Language,
        StatusItem::Branch,
        StatusItem::Worktree,
    ] {
        assert!(
            Hover::Status(item).has_tooltip(),
            "{item:?} 应在 Hover::has_tooltip 中启用悬停提示"
        );
        app.pointer.hover = Hover::Status(item);
        app.overlays.tooltip.since = Some(
            std::time::Instant::now()
                - crate::theme::TOOLTIP_DELAY
                - crate::app::animation::TOOLTIP_FADE,
        );
        app.overlays.tooltip.last.borrow_mut().take();
        paint(&mut app);
        let tip = app
            .overlays
            .tooltip
            .last
            .borrow()
            .clone()
            .unwrap_or_else(|| panic!("{item:?} 缺少悬停提示"));
        assert!(!tip.1.is_empty());
        if item == StatusItem::Branch {
            assert!(
                tip.1.contains(long_branch),
                "分支提示应包含完整分支名：{}",
                tip.1
            );
        }
        if item == StatusItem::Worktree {
            assert!(
                tip.1.contains(&app.git_location_label().0),
                "工作树提示应包含完整位置名：{}",
                tip.1
            );
        }
    }
    app.pointer.hover = Hover::None;
    app.overlays.tooltip.since = None;

    // 较窄窗口：按优先级隐藏低频元数据，同时保底左侧消息区、光标位置、语言、分支与工具图标，严禁越界。
    let narrow = offscreen(&app, (540.0, 500.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.measure_fonts();
    paint(&mut app);
    let bar = app.layout.status;
    assert!(
        find_hit(&app, StatusItem::LineEnding).is_none(),
        "窄窗下应优先隐藏行尾序列"
    );
    assert!(find_hit(&app, StatusItem::Position).is_some());
    assert!(find_hit(&app, StatusItem::Language).is_some());
    assert!(find_hit(&app, StatusItem::Branch).is_some());
    assert!(find_hit(&app, StatusItem::Settings).is_some());
    let leftmost = app
        .hits
        .status
        .iter()
        .map(|(r, _)| r.x)
        .fold(f32::INFINITY, f32::min);
    assert!(
        leftmost >= bar.x + 150.0,
        "窄窗下应为左侧消息区预留保底空间：leftmost={leftmost}, bar={bar:?}"
    );
    for (rect, _) in &app.hits.status {
        assert!(rect.x >= bar.x && rect.right() <= bar.right());
    }
    for pair in app.hits.status.windows(2) {
        assert!(pair[1].0.right() <= pair[0].0.x, "状态项重叠：{pair:?}");
    }

    // 极窄窗口：所有命中矩形均不得越界到窗外。
    let tiny = offscreen(&app, (240.0, 420.0), SCALE);
    app.frame.renderer = Some(tiny);
    app.measure_fonts();
    paint(&mut app);
    let bar = app.layout.status;
    for (rect, _) in &app.hits.status {
        assert!(
            rect.x >= bar.x && rect.right() <= bar.right(),
            "极窄窗口命中框越界：{rect:?} not in {bar:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// 编辑区查找条窄分屏适配：宽度 < 340px 时切换紧凑两行，计数夹紧且输入框保底 >= 90px，替换行点击落点准确。
#[test]
fn narrow_find_bar_uses_compact_layout_clamps_count_and_routes_replace_clicks() {
    use crate::app::Focus;
    use crate::layout::{SEARCH_COMPACT_WIDTH, SEARCH_FIELD_MIN, SearchParts};
    use crate::theme::BAR_HEIGHT;

    let dir = sample_folder("find-bar-compact");
    let file = dir.join("code.rs");
    std::fs::write(&file, "let alpha = 1;\nlet beta = 2;\n").unwrap();
    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();
    app.open_path(&root.join("code.rs"));
    app.panels.sidebar.visible = false;

    let narrow = offscreen(&app, (340.0, 500.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.measure_fonts();
    app.open_search(false);
    app.bars.find.input.set_text("no_such_match_text");
    app.bars.search.query = "no_such_match_text".to_owned();
    app.bars.search.regex = true;
    app.bars.search.query = "[unclosed".to_owned();
    app.search_changed();
    paint(&mut app);

    let bar = app.layout.search;
    assert!(
        bar.w < SEARCH_COMPACT_WIDTH,
        "窄窗口查找条应进入紧凑模式：{bar:?}"
    );
    assert_eq!(bar.h, 2.0 * BAR_HEIGHT);
    let parts = SearchParts::new(bar);
    assert!(parts.compact);
    assert!(parts.field.w >= SEARCH_FIELD_MIN);
    assert!(
        app.bars.find.input.view.area.w >= SEARCH_FIELD_MIN - 0.5,
        "无结果/正则无效时输入框可用宽度仍应 >= 90px：{:?}",
        app.bars.find.input.view.area
    );

    // 紧凑两行下点第二行空白不会误落到替换框。
    click(&mut app, (bar.x + bar.w / 2.0, bar.y + BAR_HEIGHT + 4.0));
    assert_eq!(app.focus, Focus::Search);

    // 展开替换后查找条为三行，点第三行聚焦替换输入框。
    click(
        &mut app,
        (
            parts.expand.x + parts.expand.w / 2.0,
            parts.expand.y + parts.expand.h / 2.0,
        ),
    );
    paint(&mut app);
    assert_eq!(app.layout.search.h, 3.0 * BAR_HEIGHT);
    let rparts = SearchParts::new(app.layout.search);
    click(
        &mut app,
        (
            rparts.replace_field.x + 12.0,
            rparts.replace_field.y + BAR_HEIGHT / 2.0,
        ),
    );
    assert_eq!(app.focus, Focus::Replace);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 分隔条悬停反馈、双击恢复默认尺寸，以及空编辑区欢迎页窄分屏适配与新命令项。
#[test]
fn dividers_reset_on_double_click_and_empty_welcome_is_responsive() {
    use crate::app::{Hover, StartAction, terminal};
    use crate::keymap::Action;

    let dir = sample_folder("dividers-and-welcome");
    let file = dir.join("lib.rs");
    std::fs::write(&file, "pub fn one() {}\npub fn two() {}\n").unwrap();
    let mut app = app_with(&dir, false);
    let root = app.editor.workspace.as_ref().unwrap().root.clone();

    // 1. 空编辑区欢迎页：展示「命令面板」与「最近打开的文件」，去掉重复的「切换侧栏」「设置」。
    paint(&mut app);
    let commands: Vec<Action> = app
        .hits
        .start
        .iter()
        .filter_map(|(_, action)| match action {
            StartAction::Command(cmd) => Some(*cmd),
            _ => None,
        })
        .collect();
    assert!(commands.contains(&Action::ShowCommands));
    assert!(commands.contains(&Action::OpenRecentFile));
    assert!(!commands.contains(&Action::ToggleSidebar));
    assert!(!commands.contains(&Action::Settings));

    // 窄分屏下欢迎页响应收窄并截断，命中区域完全留在编辑区内，悬停不崩溃。
    let narrow = offscreen(&app, (420.0, 500.0), SCALE);
    app.frame.renderer = Some(narrow);
    app.measure_fonts();
    paint(&mut app);
    let editor = app.layout.editor;
    assert!(editor.w < 280.0);
    assert!(!app.hits.start.is_empty());
    for (rect, _) in &app.hits.start {
        assert!(
            rect.x >= editor.x && rect.right() <= editor.right(),
            "窄分屏欢迎页命中区越界：{rect:?} not in {editor:?}"
        );
    }
    app.pointer.hover = Hover::Start(StartAction::Command(Action::ShowCommands));
    paint(&mut app);

    // 2. 双击终端分隔条恢复默认尺寸，悬停态激活指示线。
    let wide = offscreen(&app, SIZE, SCALE);
    app.frame.renderer = Some(wide);
    app.measure_fonts();
    app.open_path(&root.join("lib.rs"));
    app.config.terminal_enabled = Some(true);
    app.config.terminal_right = Some(false);
    app.terminal.height = 420.0;
    app.set_terminal_open(true);
    app.relayout();
    paint(&mut app);

    // 悬停各分隔条时对应高亮指示线激活。
    app.pointer.hover = Hover::Splitter;
    assert!(app.splitter_active());
    app.pointer.hover = Hover::TerminalDivider(terminal::Dock::Primary);
    assert!(app.terminal_divider_active(terminal::Dock::Primary));
    paint(&mut app);

    // 双击底部终端分隔条恢复默认高度。
    let td = app.layout.terminal_divider;
    let td_pt = (td.x + td.w / 2.0, td.y + td.h / 2.0);
    click(&mut app, td_pt);
    click(&mut app, td_pt);
    assert_eq!(app.terminal.height, terminal::DEFAULT_HEIGHT);

    // 切换右侧终端，双击右侧终端分隔条恢复默认宽度。
    app.config.terminal_right = Some(true);
    app.terminal.width = 480.0;
    app.relayout();
    let td = app.layout.terminal_divider;
    let td_pt = (td.x + td.w / 2.0, td.y + td.h / 2.0);
    click(&mut app, td_pt);
    click(&mut app, td_pt);
    assert_eq!(app.terminal.width, terminal::DEFAULT_WIDTH);

    let _ = std::fs::remove_dir_all(&dir);
}

/// 光标离屏时状态栏在行列号左侧显示独立方向箭头热区，点击滚回光标、点击行列号仍打开转到行。
#[test]
fn status_bar_shows_offscreen_cursor_indicator_and_returns_to_caret() {
    let dir = sample_folder("status-offscreen-cursor");
    let path = dir.join("long.toml");
    let body: String = (1..=220).map(|i| format!("key_{i} = {i}\n")).collect();
    std::fs::write(&path, &body).unwrap();
    let mut app = app_with(&path, false);
    paint(&mut app);

    // 光标在第 180 行，视口留在顶部：应提示光标在下方，并绘制独立热区位于行列号左侧。
    {
        let doc = app.editor.active_mut().unwrap();
        let pos = doc.text().line_start(179);
        doc.selection = Selection::point(pos);
        doc.scroll_line = 0.0;
    }
    paint(&mut app);
    assert_eq!(app.caret_offscreen(), Some((false, 180)));

    let arrow = app
        .hits
        .status
        .iter()
        .find(|(_, i)| *i == StatusItem::CursorOffscreen)
        .map(|(r, _)| *r)
        .expect("光标离屏时应显示方向箭头热区");
    let pos_rect = app
        .hits
        .status
        .iter()
        .find(|(_, i)| *i == StatusItem::Position)
        .map(|(r, _)| *r)
        .unwrap();
    assert!(arrow.right() <= pos_rect.x);

    // 悬停提示包含第 180 行。
    app.pointer.hover = Hover::Status(StatusItem::CursorOffscreen);
    let tip = crate::view::tooltip::current_tooltip(&app).expect("离屏箭头应有悬停提示");
    assert!(tip.1.contains("180"), "{}", tip.1);

    // 点击行列号本体仍打开转到行，不改变视口。
    click(
        &mut app,
        (pos_rect.x + pos_rect.w / 2.0, pos_rect.y + pos_rect.h / 2.0),
    );
    assert_eq!(app.focus, Focus::Prompt);
    app.focus = Focus::Editor;
    app.close_prompt();

    // 点击方向箭头滚回光标，保留光标位置、不修改文档，且离屏箭头自动隐藏。
    click(&mut app, (arrow.x + arrow.w / 2.0, arrow.y + arrow.h / 2.0));
    paint(&mut app);
    assert_eq!(app.caret_offscreen(), None);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text().pos_to_line_col(doc.selection.head).0, 179);
    assert!(!doc.is_dirty());

    // 光标回到第 5 行并把视口滚到下方：应提示光标在上方。
    {
        let doc = app.editor.active_mut().unwrap();
        let pos = doc.text().line_start(4);
        doc.selection = Selection::point(pos);
        doc.scroll_line = 120.0;
    }
    paint(&mut app);
    assert_eq!(app.caret_offscreen(), Some((true, 5)));

    let _ = std::fs::remove_dir_all(&dir);
}
