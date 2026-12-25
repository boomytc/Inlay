//! Git 日志的日期、路径筛选，详情里的所在分支、按目录分组的文件，以及左侧的分支面板。

use super::*;
use crate::app::git::log::{BranchRow, LogTarget};
use crate::app::input::context_menu::{MenuCommand, MenuTarget};
use inlay_git::log::LogView;

/// 在仓库 `root` 里数 `git log --all` 加上 `args` 列出的提交。
fn count(root: &Path, args: &[&str]) -> usize {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "--all", "--exclude=refs/stash", "--oneline"])
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).lines().count()
}

#[test]
fn log_filters_by_date_and_path_and_lists_the_containing_branches() {
    let Some((mut app, root)) = history_app("git-log-more-filters", 10, false) else {
        return;
    };
    show_all_log(&mut app);
    paint(&mut app);
    let listed = |app: &App| {
        app.editor
            .active()
            .unwrap()
            .panel_ref::<LogView>()
            .unwrap()
            .commits
            .len()
    };
    let all = listed(&app);
    assert_eq!(all, count(&root, &[]));

    // 日期：最近 7 天，与 `git log --since` 一致；改回全部日期。测试仓库每天一个提交，正好有
    // 一个在「7 天前」的分界上，筛选前后各数一次，和其中之一相同即可。
    let before = count(&root, &["--since=7.days.ago"]);
    app.press_log(LogTarget::Filters);
    app.run_menu_command(MenuCommand::LogSince(7));
    let after = count(&root, &["--since=7.days.ago"]);
    assert!(after > 0 && before < all);
    assert!([before, after].contains(&listed(&app)));
    app.open_context_menu(MenuTarget::LogDate, (0.0, 0.0));
    app.run_menu_command(MenuCommand::LogSince(0));
    assert_eq!(listed(&app), all);

    // 路径：菜单里列出仓库根目录下的目录；输入的路径也算上，再选一次去掉。
    paint(&mut app);
    app.press_log(LogTarget::Filters);
    assert!(app.git.log.paths.iter().any(|p| p == "src"));
    app.overlays.context_menu = None;
    app.toggle_log_path("src/login.rs".into());
    assert_eq!(listed(&app), count(&root, &["--", "src/login.rs"]));
    assert!(listed(&app) < all);
    app.toggle_log_path("src/login.rs".into());
    assert_eq!(listed(&app), all);

    // 所在分支：选中 `HEAD` 以后停一会儿才查（连续移动时不查），查到的含当前分支 `main`。
    let head = app
        .editor
        .active()
        .unwrap()
        .panel_ref::<LogView>()
        .unwrap()
        .head_row();
    app.select_log_row(head.unwrap());
    let branches = |app: &App| {
        let view = app.editor.active().unwrap().panel_ref::<LogView>().unwrap();
        view.details.as_ref().and_then(|d| d.branches.clone())
    };
    assert!(branches(&app).is_none());
    app.log_tick(std::time::Instant::now() + std::time::Duration::from_secs(1));
    app.poll_log();
    assert!(branches(&app).is_some_and(|b| b.iter().any(|n| n == "main")));
}

/// 分支面板里名为 `name` 的分支在第几行；它所在的组、目录保存时依次展开。
fn panel_row(app: &mut App, name: &str) -> usize {
    loop {
        let rows = app.log_branch_rows();
        let found = rows.iter().position(|r| {
            matches!(r, BranchRow::Branch { index, .. } if app.git.branches[*index].name == name)
        });
        if let Some(i) = found {
            return i;
        }
        let closed = rows.iter().position(|r| {
            matches!(
                r,
                BranchRow::Remotes { open: false, .. } | BranchRow::Folder { open: false, .. }
            )
        });
        app.press_log(LogTarget::BranchRow(closed.expect(name)));
    }
}

#[test]
fn log_menus_filter_by_me_copy_a_patch_and_compare_a_file_with_local() {
    let Some((mut app, root)) = history_app("git-log-more-menus", 10, false) else {
        return;
    };
    git_in(&root, &["config", "user.email", "alice@example.com"]);
    app.git_refresh();
    show_all_log(&mut app);
    paint(&mut app);
    let view = |app: &App| {
        app.editor
            .active()
            .unwrap()
            .panel_ref::<LogView>()
            .unwrap()
            .commits
            .clone()
    };

    // 作者菜单里「我」按仓库配置的邮箱筛选。
    assert_eq!(app.git.my_email, "alice@example.com");
    app.press_log(LogTarget::Filters);
    app.run_menu_command(MenuCommand::LogAuthorMe);
    let mine = view(&app);
    assert!(!mine.is_empty() && mine.iter().all(|c| c.email == "alice@example.com"));
    app.press_log(LogTarget::ClearFilters);

    // 复制为补丁：`git format-patch` 的格式，以该提交号开头（中文说明在邮件头里会编码）。
    let commit = view(&app)[0].clone();
    app.open_context_menu(MenuTarget::LogCommit(commit.oid.clone()), (0.0, 0.0));
    app.run_menu_command(MenuCommand::LogCopyPatch);
    app.poll_log();
    let patch = app.clipboard.copied.clone().unwrap_or_default();
    assert!(
        patch.starts_with(&format!("From {} ", commit.oid)),
        "{patch}"
    );

    // 合并提交没有补丁：不复制空的内容，剪贴板里还是上一个补丁。
    let merge = view(&app)
        .into_iter()
        .find(|c| c.parents.len() > 1)
        .unwrap();
    app.open_context_menu(MenuTarget::LogCommit(merge.oid.clone()), (0.0, 0.0));
    app.run_menu_command(MenuCommand::LogCopyPatch);
    app.poll_log();
    assert_eq!(app.clipboard.copied.as_deref(), Some(patch.as_str()));

    // 与本地版本比较：左边是该提交里的版本，右边是工作区里的。
    let path = root.join("src/login.rs");
    std::fs::write(&path, "local edit\n").unwrap();
    let row = view(&app)
        .iter()
        .position(|c| c.subject == "登录：失败三次后锁定")
        .unwrap();
    app.select_log_row(row);
    app.open_context_menu(MenuTarget::LogFile(0, path.clone()), (0.0, 0.0));
    app.run_menu_command(MenuCommand::LogCompareWithLocal);
    app.poll_log();
    let doc = app.editor.active().unwrap();
    assert!(
        doc.title
            .as_deref()
            .is_some_and(|t| t.starts_with("login.rs"))
    );
    let diff = doc.diff_view().unwrap();
    assert_eq!(diff.new.text.to_string(), "local edit\n");
}

#[test]
fn log_filters_pick_several_branches_and_authors() {
    let Some((mut app, root)) = history_app("git-log-multi-filters", 10, false) else {
        return;
    };
    show_all_log(&mut app);
    app.layout.editor.w = app.layout.editor.w.max(1200.0);
    paint(&mut app);
    let query = |app: &App| {
        app.editor
            .active()
            .unwrap()
            .panel_ref::<LogView>()
            .unwrap()
            .query
            .clone()
    };
    let listed = |app: &App| {
        app.editor
            .active()
            .unwrap()
            .panel_ref::<LogView>()
            .unwrap()
            .commits
            .len()
    };
    let at = |app: &mut App, name: &str| panel_row(app, name);

    // 分支面板里按住 ⌘ 点：在已选的分支里加上，两个分支的提交都列出；再按住 ⌘ 点去掉。
    let row = at(&mut app, "dev");
    app.press_log(LogTarget::BranchRow(row));
    app.pointer.modifiers = command_modifiers();
    let row = at(&mut app, "feature/login");
    app.press_log(LogTarget::BranchRow(row));
    assert_eq!(query(&app).branches, ["dev", "feature/login"]);
    let out = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["rev-list", "--count", "dev", "feature/login"])
        .output()
        .unwrap();
    let both: usize = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    assert_eq!(listed(&app), both);
    assert!(!query(&app).graphless());
    let row = at(&mut app, "feature/login");
    app.press_log(LogTarget::BranchRow(row));
    assert_eq!(query(&app).branches, ["dev"]);
    app.pointer.modifiers = winit::keyboard::ModifiersState::empty();
    app.press_log(LogTarget::BranchRow(0));
    assert!(query(&app).branches.is_empty());

    // 作者菜单里选两位：两位的提交都列出；「全部作者」清空。
    paint(&mut app);
    app.press_log(LogTarget::Filters);
    let authors = app.git.log.authors.clone();
    assert!(authors.len() >= 2);
    app.run_menu_command(MenuCommand::LogAuthor(1));
    app.press_log(LogTarget::Filters);
    app.run_menu_command(MenuCommand::LogAuthor(2));
    assert_eq!(query(&app).authors, authors[..2]);
    let view = app.editor.active().unwrap().panel_ref::<LogView>().unwrap();
    assert!(
        view.commits
            .iter()
            .all(|c| authors[..2].contains(&c.author))
    );
    app.press_log(LogTarget::Filters);
    app.run_menu_command(MenuCommand::LogAuthor(0));
    assert!(query(&app).authors.is_empty());
}

#[test]
fn a_path_filtered_log_keeps_its_graph_and_real_parents() {
    let Some((mut app, root)) = history_app("git-log-path-graph", 10, false) else {
        return;
    };
    show_all_log(&mut app);
    app.toggle_log_path("src/login.rs".into());
    paint(&mut app);
    let view = app.editor.active().unwrap().panel_ref::<LogView>().unwrap();
    // 按路径筛选仍然画提交图：父提交改写成往下最近一个也改过这个文件的提交，都在列表里。
    assert!(!view.query.graphless());
    let oids: Vec<String> = view.commits.iter().map(|c| c.oid.clone()).collect();
    let newest = view.commits[0].clone();
    assert!(newest.parents.iter().all(|p| oids.contains(p)));

    // 详情里的文件和真正的第一个父提交比，只是这个提交自己的改动。
    app.select_log_row(0);
    let out = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["rev-parse", &format!("{}^1", newest.oid)])
        .output()
        .unwrap();
    let real = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let view = app.editor.active().unwrap().panel_ref::<LogView>().unwrap();
    let details = view.details.as_ref().unwrap();
    assert_eq!(details.base.as_deref(), Some(real.as_str()));
    let files = details.files.as_ref().unwrap();
    assert!(files.iter().any(|f| f.path.ends_with("src/login.rs")));
}

/// 回归：拆分后两个窗格各有一个日志标签，一个是文件历史（没有「路径」下拉），一个是普通日志。
/// 两者共用标题栏下拉的过渡状态时，每帧轮流改写目标，下拉和其后的「文件」不停左右抽动。
#[test]
fn log_tabs_in_two_panes_keep_their_own_filter_bars() {
    let Some((mut app, root)) = history_app("git-log-panes", 10, false) else {
        return;
    };
    app.run_action(Action::GitShowLog);
    paint(&mut app);
    app.run_action(Action::SplitRight);
    app.focus = Focus::Editor;
    app.git_file_history(&root.join("src/main.rs"));
    paint(&mut app);
    assert!(app.editor.panes.is_split());
    assert!(
        app.editor
            .active()
            .unwrap()
            .panel_ref::<LogView>()
            .unwrap()
            .query
            .path
            .is_some()
    );

    app.status.motion.animate_without_window = true;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1000);
    while std::time::Instant::now() < deadline {
        paint(&mut app);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    paint(&mut app);
    assert!(!app.git.log.pills.moving(), "标题栏的下拉一直在过渡");
    let _ = std::fs::remove_dir_all(&root);
}

/// 日志的分支筛选支持全部分支、仅本地分支与仅远程分支三种模式，分支面板与标题栏分支选择器同步生效。
#[test]
fn log_branch_filter_supports_local_remote_and_all_modes() {
    use inlay_git::BranchScope;

    let Some((mut app, root)) = git_app("git-log-branch-scope", false) else {
        return;
    };
    git_in(&root, &["add", "."]);
    git_in(&root, &["commit", "-q", "-m", "shared base"]);
    git_in(&root, &["switch", "-c", "local-only"]);
    git_in(
        &root,
        &["commit", "-q", "--allow-empty", "-m", "local commit"],
    );
    git_in(&root, &["switch", "main"]);
    git_in(&root, &["checkout", "--detach", "-q", "main"]);
    git_in(
        &root,
        &["commit", "-q", "--allow-empty", "-m", "remote commit"],
    );
    git_in(
        &root,
        &["update-ref", "refs/remotes/origin/remote-only", "HEAD"],
    );
    git_in(&root, &["switch", "main"]);
    app.git_refresh();
    show_all_log(&mut app);
    paint(&mut app);

    let subjects = |app: &App| -> Vec<String> {
        app.log_view()
            .unwrap()
            .commits
            .iter()
            .map(|c| c.subject.clone())
            .collect()
    };

    // 全部分支包含本地与远程的提交。
    let all = subjects(&app);
    assert!(all.iter().any(|s| s == "local commit"), "{all:?}");
    assert!(all.iter().any(|s| s == "remote commit"), "{all:?}");
    assert_eq!(app.log_branch_scope(), Some(BranchScope::All));

    // 通过分支面板选择「本地分支」。
    let local_row = app
        .log_branch_rows()
        .iter()
        .position(|r| *r == BranchRow::LocalAll)
        .unwrap();
    app.press_log(LogTarget::BranchRow(local_row));
    let locals = subjects(&app);
    assert_eq!(app.log_branch_scope(), Some(BranchScope::Local));
    assert!(locals.iter().any(|s| s == "local commit"), "{locals:?}");
    assert!(!locals.iter().any(|s| s == "remote commit"), "{locals:?}");

    // 通过分支选择器切换到「远程分支」。
    app.press_log(LogTarget::Branch);
    assert_eq!(
        app.overlays.picker.branch_rows.as_ref().unwrap()[app.overlays.picker.selected],
        BranchRow::LocalAll
    );
    let remote_row = app
        .overlays
        .picker
        .branch_rows
        .as_ref()
        .unwrap()
        .iter()
        .position(|r| *r == BranchRow::RemoteAll)
        .unwrap();
    app.overlays.picker.selected = remote_row;
    app.picker_accept();
    let remotes = subjects(&app);
    assert_eq!(app.log_branch_scope(), Some(BranchScope::Remote));
    assert!(!remotes.iter().any(|s| s == "local commit"), "{remotes:?}");
    assert!(remotes.iter().any(|s| s == "remote commit"), "{remotes:?}");

    // 清除筛选后恢复全部分支。
    app.press_log(LogTarget::ClearFilters);
    assert_eq!(app.log_branch_scope(), Some(BranchScope::All));
    let all = subjects(&app);
    assert!(all.iter().any(|s| s == "local commit"), "{all:?}");
    assert!(all.iter().any(|s| s == "remote commit"), "{all:?}");
    let _ = std::fs::remove_dir_all(&root);
}

/// 窄标题栏下已激活的筛选下拉保留值文本，且「清除筛选」按钮优先保留、不被右侧提交计数挤掉。
#[test]
fn log_header_keeps_active_filter_value_and_clear_button_when_narrow() {
    let Some((mut app, root)) = history_app("git-log-narrow-filters", 10, false) else {
        return;
    };
    show_all_log(&mut app);
    app.change_log_query(|q| {
        q.branches = vec!["feature/login".into()];
    });
    // 故意收窄编辑区，模拟并排详情或窄分屏下标题栏空间紧张的场景。
    app.layout.editor.w = 660.0;
    paint(&mut app);

    let has = |target: LogTarget| app.hits.log.iter().any(|(_, t)| *t == target);
    assert!(has(LogTarget::Branch), "窄栏下已激活的分支筛选应保持可见");
    assert!(
        has(LogTarget::ClearFilters),
        "已筛选时应优先保留「清除筛选」按钮，不被右侧提交计数挤掉"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 窄宽注水截断与文件历史 + 已激活筛选边界下，「清除筛选」保持完整按钮宽度，且与右侧 `header_limit`、
/// 左侧下拉均无重叠。
#[test]
fn log_header_clear_button_stays_full_width_and_non_overlapping_at_tight_boundaries() {
    let Some((mut app, root)) = history_app("git-log-clear-boundary", 10, false) else {
        return;
    };
    show_all_log(&mut app);
    app.change_log_query(|q| {
        q.branches = vec!["feature/very-long-branch-name-for-waterfill".into()];
        q.authors = vec!["alice@example.com".into()];
    });

    // 场景一：多激活筛选窄宽注水截断，扫过关键宽度边界。
    for width in [560.0_f32, 580.0, 600.0, 620.0, 640.0, 660.0] {
        app.layout.editor.w = width;
        paint(&mut app);
        let limit = app.log_parts().header_limit();
        let search = app
            .hits
            .log
            .iter()
            .find(|(_, t)| *t == LogTarget::Search)
            .map(|(r, _)| *r)
            .unwrap();
        let clear = app
            .hits
            .log
            .iter()
            .find(|(_, t)| *t == LogTarget::ClearFilters)
            .map(|(r, _)| *r)
            .unwrap_or_else(|| panic!("width={width} 时应保留「清除筛选」按钮"));
        assert!(
            clear.w > search.h,
            "width={width} 时「清除筛选」不应被提前降级为图标按钮：clear={clear:?}, pill_h={}",
            search.h
        );
        assert!(
            clear.right() <= limit,
            "width={width} 时「清除筛选」右缘不应超过 header_limit：clear={clear:?}, limit={limit}"
        );
        for (rect, target) in &app.hits.log {
            if matches!(
                target,
                LogTarget::Branch | LogTarget::Author | LogTarget::Date | LogTarget::Path
            ) {
                assert!(
                    rect.right() < clear.x,
                    "width={width} 时筛选下拉 {target:?} ({rect:?}) 不应与「清除筛选」({clear:?}) 重叠"
                );
            }
        }
    }

    // 场景二：文件历史 + 已激活筛选，确认 `file_chip` 预留口径一致，不把「清除筛选」挤过 `limit`。
    app.change_log_query(|q| {
        q.path = Some(root.join("src/login.rs"));
        q.branches = vec!["feature/very-long-branch-name-for-waterfill".into()];
        q.authors.clear();
    });
    for width in [620.0_f32, 650.0, 680.0, 710.0] {
        app.layout.editor.w = width;
        paint(&mut app);
        let limit = app.log_parts().header_limit();
        let search = app
            .hits
            .log
            .iter()
            .find(|(_, t)| *t == LogTarget::Search)
            .map(|(r, _)| *r)
            .unwrap();
        let clear = app
            .hits
            .log
            .iter()
            .find(|(_, t)| *t == LogTarget::ClearFilters)
            .map(|(r, _)| *r)
            .unwrap_or_else(|| panic!("文件历史 width={width} 时应保留「清除筛选」按钮"));
        assert!(
            clear.w > search.h,
            "文件历史 width={width} 时「清除筛选」应保持完整按钮宽度：clear={clear:?}, pill_h={}",
            search.h
        );
        assert!(
            clear.right() <= limit,
            "文件历史 width={width} 时「清除筛选」右缘不应超过 header_limit：clear={clear:?}, limit={limit}"
        );
        for (rect, target) in &app.hits.log {
            if matches!(
                target,
                LogTarget::Branch | LogTarget::Author | LogTarget::Date | LogTarget::Path
            ) {
                assert!(
                    rect.right() < clear.x,
                    "文件历史 width={width} 时下拉 {target:?} ({rect:?}) 不应与「清除筛选」({clear:?}) 重叠"
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn log_filters_menu_exposes_active_pills_and_handles_compact_and_file_views() {
    let Some((mut app, root)) = history_app("git-log-filters-menu", 10, false) else {
        return;
    };
    show_all_log(&mut app);
    let rect = |app: &App, target| {
        app.hits
            .log
            .iter()
            .find(|(_, t)| *t == target)
            .map(|(r, _)| *r)
    };
    let open = |app: &mut App| {
        let r = rect(app, LogTarget::Filters).expect("filters button");
        click(app, (r.x + r.w * 0.5, r.y + r.h * 0.5));
        assert_eq!(
            app.overlays.context_menu.as_ref().unwrap().target,
            MenuTarget::LogFilters
        );
    };
    app.frame.renderer = Some(offscreen(&app, (1440.0, SIZE.1), SCALE));
    paint(&mut app);
    assert!(rect(&app, LogTarget::Branch).is_some());
    for target in [
        LogTarget::Date,
        LogTarget::Author,
        LogTarget::Path,
        LogTarget::ClearFilters,
    ] {
        assert!(rect(&app, target).is_none(), "{target:?}");
    }
    open(&mut app);
    shoot_if_asked(&mut app, "log-filters-open");
    app.run_menu_command(MenuCommand::LogSince(7));
    shoot_if_asked(&mut app, "log-filters-active");
    assert!(rect(&app, LogTarget::Date).is_some());
    assert!(rect(&app, LogTarget::ClearFilters).is_some());
    app.press_log(LogTarget::Date);
    assert_eq!(
        app.overlays.context_menu.as_ref().unwrap().target,
        MenuTarget::LogDate
    );
    app.overlays.context_menu = None;
    let width = crate::app::lifecycle::placement::MIN_WIDTH as f32;
    app.frame.renderer = Some(offscreen(&app, (width, SIZE.1), SCALE));
    paint(&mut app);
    let filters =
        rect(&app, LogTarget::Filters).unwrap_or_else(|| panic!("parts={:?}", app.log_parts()));
    assert_eq!(filters.w, filters.h);
    assert!(filters.right() <= app.log_parts().header_limit());
    assert!(filters.x >= rect(&app, LogTarget::Search).unwrap().right());
    open(&mut app);
    shoot_if_asked(&mut app, "log-filters-compact");
    app.run_menu_command(MenuCommand::LogFilterBranch);
    paint(&mut app);
    assert!(app.picker_filters_log());
    assert!(app.layout.picker.w > 0.0);
    app.close_picker();
    paint(&mut app);
    open(&mut app);
    app.run_menu_command(MenuCommand::LogClearFilters);
    assert!(!app.log_view().unwrap().query.filtered());
    app.change_log_query(|q| q.path = Some(root.join("src/login.rs")));
    paint(&mut app);
    open(&mut app);
    app.run_menu_command(MenuCommand::LogPathOther);
    assert!(app.overlays.form_dialog.is_none());
    let _ = std::fs::remove_dir_all(&root);
}
