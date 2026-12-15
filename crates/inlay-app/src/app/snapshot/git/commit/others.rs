//! 「显示全部仓库」的测试：其他仓库的更改列在当前仓库之后，点击即切换过去。

use super::*;
use crate::app::OtherRow;
use crate::app::input::context_menu::{MenuCommand, MenuEntry};
use inlay_git::log::LogView;

/// 建一个放着两个仓库 `a`、`b` 的目录并打开，各有一个改过的文件和一个未跟踪的文件。
pub(super) fn two_repositories(name: &str, dark: bool) -> Option<(App, PathBuf, PathBuf)> {
    let dir = search_folder(name);
    for repo in ["a", "b"] {
        let repo = dir.join(repo);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/main.rs"), "fn main() { }\n").unwrap();
        if !make_repo(&repo) {
            return None;
        }
    }
    let mut app = app_with(&dir, dark);
    app.config.repository_scan_depth = Some(1);
    app.settings_toggle(Setting::GitModule);
    if git_unusable(&app) {
        return None;
    }
    let dir = app.editor.root().unwrap().to_path_buf();
    Some((app, dir.join("a"), dir.join("b")))
}

/// 暂存区视图中其他仓库的文件分为已暂存、未暂存两组，行尾的按钮暂存或取消暂存，不切换仓库；
/// 已暂存的内容随当前仓库一起提交，此时当前仓库没有暂存的更改不会被一并提交。
#[test]
fn staged_files_of_other_repositories_are_committed_alongside() {
    let Some((mut app, a, b)) = two_repositories("git-stage-other-repositories", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.run_commit_more_command(MenuCommand::CommitAllRepositories);
    app.poll_git();
    paint(&mut app);
    let git = |repo: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
    };
    use crate::app::OtherGroup::{Changes, Staged};
    let unstaged = [
        OtherRow::Current,
        OtherRow::Repository(1),
        OtherRow::Group(1, Changes),
        OtherRow::File(1, 0),
        OtherRow::File(1, 1),
    ];
    assert_eq!(app.commit_other_rows(), unstaged);
    assert_eq!(app.other_staged_count(), 0);

    // 暂存另一个仓库改过的文件：写入那个仓库的暂存区，当前仓库不变，按钮写明提交 1 个文件。
    let hit = |app: &App, t: CommitTarget| app.hits.commit.iter().find(|(_, h)| *h == t).unwrap().0;
    // 行尾的按钮悬停时才出现，取代状态字母。
    let has = |app: &App, t: CommitTarget| app.hits.commit.iter().any(|(_, h)| *h == t);
    assert!(!has(&app, CommitTarget::OtherStage(1, 0, true)));
    let row = hit(&app, CommitTarget::OtherFile(1, 0));
    app.on_mouse_move(row.x + 60.0, row.y + 4.0);
    paint(&mut app);
    let plus = hit(&app, CommitTarget::OtherStage(1, 0, true));
    click(&mut app, (plus.x + 8.0, plus.y + 8.0));
    app.poll_commit();
    app.poll_git();
    assert_eq!(app.git.root.as_ref(), Some(&a));
    assert_eq!(
        git(&b, &["status", "--porcelain"]),
        "M  src/main.rs\n?? src/new.rs"
    );
    let staged = [
        OtherRow::Current,
        OtherRow::Repository(1),
        OtherRow::Group(1, Staged),
        OtherRow::Staged(1, 0),
        OtherRow::Group(1, Changes),
        OtherRow::File(1, 1),
    ];
    assert_eq!(app.commit_other_rows(), staged);
    assert_eq!(app.commit_scope(), Some(CommitScope::Staged(1)));

    // 分组行的按钮作用于整组：全部取消暂存，再全部暂存，然后把未跟踪的文件移出。
    app.press_commit(CommitTarget::OtherGroupStage(1, false));
    app.poll_commit();
    app.poll_git();
    assert_eq!(app.commit_other_rows(), unstaged);
    app.press_commit(CommitTarget::OtherGroupStage(1, true));
    app.poll_commit();
    app.poll_git();
    assert_eq!(app.other_staged_count(), 2);
    app.press_commit(CommitTarget::OtherStage(1, 1, false));
    app.poll_commit();
    app.poll_git();
    assert_eq!(app.commit_other_rows(), staged);

    // 提交：只有另一个仓库暂存的文件进入提交，当前仓库未暂存的更改原样保留。
    // 仅涉及非当前仓库时，提交卡片显示多仓范围胶囊且普通提交先弹轻量确认框。
    paint(&mut app);
    assert!(app.commit_parts().multi_repo.is_some());
    let status = app.git.status.clone().unwrap();
    assert!(app.commit_blocker(&status).is_some());
    app.git.commit.message.set_text("提交另一个仓库暂存的内容");
    assert_eq!(app.commit_blocker(&status), None);
    app.git_commit();
    let alert = app.overlays.alert.as_ref().expect("跨仓提交应弹出确认框");
    assert!(alert.detail.contains("b"), "{}", alert.detail);
    assert!(!alert.buttons[0].destructive);
    press_alert(&mut app, 0);
    app.poll_commit();
    assert_eq!(
        git(&b, &["log", "-1", "--format=%s"]),
        "提交另一个仓库暂存的内容"
    );
    assert_eq!(git(&b, &["status", "--porcelain"]), "?? src/new.rs");
    assert_eq!(git(&a, &["log", "-1", "--format=%s"]), "first");
    assert_eq!(
        git(&a, &["status", "--porcelain"]),
        " M src/main.rs\n?? src/new.rs"
    );
    let _ = std::fs::remove_dir_all(a.parent().unwrap());
}

/// 打开另一个仓库里的文件（提交视图开着时当前仓库不跟着换）：当前行追溯按文件所在的仓库跑；
/// 未跟踪的文件不跑，也不提示失败。
#[test]
fn inline_blame_follows_the_repository_of_the_file() {
    let Some((mut app, a, b)) = two_repositories("git-blame-other-repository", false) else {
        return;
    };
    app.config.git_inline_blame = Some(true);
    // `b` 的 main.rs 恢复成提交里的样子：各行都有提交可以点。
    git_in(&b, &["checkout", "-q", "--", "src/main.rs"]);
    app.run_action(Action::ShowCommit);
    paint(&mut app);
    app.git_read_summaries();
    app.poll_git();
    let blamed = |app: &mut App, path: &Path| {
        app.open_path(path);
        let id = app.editor.active().unwrap().id;
        app.update_blame(id);
        app.poll_blame();
        app.blame_of(id).is_some_and(|b| !b.lines.is_empty())
    };
    assert!(blamed(&mut app, &b.join("src/main.rs")));
    assert_eq!(app.git.root.as_ref(), Some(&a));

    // 点追溯的一行：切换到文件所在的仓库，在它的日志里选中那个提交。
    let id = app.editor.active().unwrap().id;
    let blame = app.blame_of(id).unwrap();
    let line = (blame.lines.iter())
        .position(|&c| !blame.commits[c as usize].uncommitted)
        .unwrap();
    let oid = blame.commits[blame.lines[line] as usize].oid.clone();
    app.click_blame(line);
    assert_eq!(app.git.root.as_ref(), Some(&b));
    let log = app.editor.active().unwrap().panel_ref::<LogView>().unwrap();
    assert_eq!(
        log.details.as_ref().map(|d| d.oid.as_str()),
        Some(oid.as_str())
    );
    app.git_switch_repository(0);
    assert!(!blamed(&mut app, &b.join("src/new.rs")));
    assert!(app.status.message.is_none());
    let _ = std::fs::remove_dir_all(a.parent().unwrap());
}

/// 右键「提交」面板里的仓库行：菜单同文件树中目录的四项，都作用于点中的那个仓库的根目录，不切换
/// 当前仓库；当前仓库、有更改的其他仓库和「没有更改的仓库」下的各行都有这个菜单。仓库就是打开的
/// 目录时没有相对路径，同文件树的根目录。
#[test]
fn repository_rows_offer_the_folder_menu_for_their_own_root() {
    use crate::app::input::context_menu::repository_menu;

    let Some((mut app, a, b)) = two_repositories("git-repository-menu", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.run_commit_more_command(MenuCommand::CommitAllRepositories);
    app.poll_git();
    paint(&mut app);
    assert_eq!(app.git.root.as_ref(), Some(&a));
    let hit = |app: &App, t: CommitTarget| app.hits.commit.iter().find(|(_, h)| *h == t).unwrap().0;
    let all = vec![
        (MenuCommand::Reveal, true),
        (MenuCommand::OpenInTerminal, true),
        (MenuCommand::CopyPath, true),
        (MenuCommand::CopyRelativePath, true),
    ];

    let current = hit(&app, CommitTarget::CurrentRepository);
    right_click(&mut app, (current.x + 60.0, current.y + 4.0));
    assert_eq!(menu_commands(&app), all);
    app.run_menu_command(MenuCommand::CopyRelativePath);
    assert_eq!(app.clipboard.copied.as_deref(), Some("a"));

    // 另一个仓库：终端从它的根目录打开，当前仓库不变。
    let header = hit(&app, CommitTarget::OtherRepository(1));
    right_click(&mut app, (header.x + 60.0, header.y + 4.0));
    assert_eq!(menu_commands(&app), all);
    app.run_menu_command(MenuCommand::OpenInTerminal);
    assert_eq!(app.opened_terminal.as_deref(), Some(b.as_path()));
    assert_eq!(app.git.root.as_ref(), Some(&a));

    // 没有更改的仓库收在「没有更改的仓库」一组里，展开后右键其中的一行。
    git_in(&b, &["checkout", "-q", "--", "."]);
    std::fs::remove_file(b.join("src/new.rs")).unwrap();
    app.git_refresh();
    app.poll_git();
    app.git_read_summaries();
    app.poll_git();
    app.press_commit(CommitTarget::QuietRepositories);
    app.git.commit.fold_motion = None;
    assert_eq!(app.commit_other_rows().last(), Some(&OtherRow::Quiet(1)));
    paint(&mut app);
    let quiet = hit(&app, CommitTarget::OtherRepository(1));
    right_click(&mut app, (quiet.x + 60.0, quiet.y + 4.0));
    assert_eq!(menu_commands(&app), all);
    app.run_menu_command(MenuCommand::CopyPath);
    assert_eq!(app.clipboard.copied.as_deref(), b.to_str());
    assert_eq!(app.git.root.as_ref(), Some(&a));

    let root = repository_menu(false);
    assert!(!root.contains(&MenuEntry::Item(MenuCommand::CopyRelativePath, true)));
    let _ = std::fs::remove_dir_all(a.parent().unwrap());
}

#[test]
fn space_on_a_partially_staged_other_repository_uses_the_selected_side() {
    let Some((mut app, a, b)) = two_repositories("git-other-staged-side", false) else {
        return;
    };
    let main = b.join("src/main.rs");
    git_in(&b, &["add", "src/main.rs"]);
    std::fs::write(&main, "only in work tree\n").unwrap();
    app.run_action(Action::ShowCommit);
    app.run_commit_more_command(MenuCommand::CommitAllRepositories);
    app.git_read_summaries();
    app.poll_git();
    paint(&mut app);
    app.press_commit(CommitTarget::OtherStagedFile(1, 0));
    app.commit_list_key(&winit::keyboard::Key::Named(
        winit::keyboard::NamedKey::Space,
    ));
    app.poll_commit();
    app.poll_git();
    let out = Command::new("git")
        .arg("-C")
        .arg(&b)
        .args(["diff", "--cached", "--quiet"])
        .status()
        .unwrap();
    assert!(out.success());
    assert_eq!(
        std::fs::read_to_string(&main).unwrap(),
        "only in work tree\n"
    );
    assert_eq!(app.git.root.as_ref(), Some(&a));
    let _ = std::fs::remove_dir_all(a.parent().unwrap());
}

/// 多仓库跨仓提交显性防误提：展示多仓范围胶囊（点击关闭「显示全部仓库」）、提交按钮文案体现
/// 仓库数，普通跨仓提交先弹轻量确认框列出仓库清单，取消不落盘、确认后再提交。
#[test]
fn multi_repo_commit_pill_button_label_and_confirm_guard() {
    let Some((mut app, a, b)) = two_repositories("git-multi-repo-safety", false) else {
        return;
    };
    app.run_action(Action::ShowCommit);
    app.run_commit_more_command(MenuCommand::CommitAllRepositories);
    app.poll_git();

    // 在当前仓库 a 暂存 2 个文件，在另一仓库 b 暂存 1 个文件。
    app.stage_paths(&[a.join("src/main.rs"), a.join("src/new.rs")], true);
    app.poll_commit();
    app.poll_git();
    app.press_commit(CommitTarget::OtherStage(1, 0, true));
    app.poll_commit();
    app.poll_git();
    paint(&mut app);

    // 1. 多仓范围胶囊显现并登记命中区与悬停提示，按钮文案同步体现文件数与仓库数。
    let parts = app.commit_parts();
    assert!(parts.multi_repo.is_some());
    assert!(
        app.hits
            .commit
            .iter()
            .any(|(_, t)| *t == CommitTarget::MultiRepo)
    );
    assert!(Hover::Commit(CommitTarget::MultiRepo).has_tooltip());
    let pill = crate::view::git::commit::multi_repo_text(&app).expect("应生成多仓范围胶囊文案");
    assert!(
        pill.contains('2') && pill.contains('a') && pill.contains('b'),
        "{pill}"
    );
    let button = crate::view::git::commit::commit_button_label(&app);
    assert!(
        button.contains('3') && button.contains('2'),
        "提交按钮文案应体现 3 个文件与 2 仓库：{button}"
    );

    // 2. 普通跨仓提交先弹轻量确认框：列出仓库清单，取消不落盘。
    app.git.commit.message.set_text("跨仓提交测试");
    app.git_commit();
    let alert = app.overlays.alert.as_ref().expect("跨仓提交应先确认");
    assert!(!alert.buttons[0].destructive);
    assert!(
        alert.detail.contains('a') && alert.detail.contains('b'),
        "{}",
        alert.detail
    );
    press_alert(&mut app, 1);
    app.poll_commit();
    let last = |repo: &Path| {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["log", "-1", "--format=%s"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    assert_eq!(last(&a), "first");
    assert_eq!(last(&b), "first");

    // 3. 点击多仓范围胶囊可一键关闭「显示全部仓库」回到仅当前仓库。
    app.press_commit(CommitTarget::MultiRepo);
    paint(&mut app);
    assert!(!app.commit_all_repositories());
    assert!(app.commit_parts().multi_repo.is_none());
    let single_button = crate::view::git::commit::commit_button_label(&app);
    assert!(
        single_button.contains('2') && !single_button.contains("仓库"),
        "{single_button}"
    );

    // 4. 重新开启「显示全部仓库」并确认跨仓提交：两个仓库均落盘。
    app.run_commit_more_command(MenuCommand::CommitAllRepositories);
    app.poll_git();
    app.git_commit();
    assert!(app.overlays.alert.is_some());
    press_alert(&mut app, 0);
    app.poll_commit();
    assert_eq!(last(&a), "跨仓提交测试");
    assert_eq!(last(&b), "跨仓提交测试");

    let _ = std::fs::remove_dir_all(a.parent().unwrap());
}
