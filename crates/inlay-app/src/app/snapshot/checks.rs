//! 从命令面板、底部列表和确认菜单验证项目诊断与测试操作。
use super::*;
use crate::app::checks::{Target, issue};
use crate::app::input::context_menu::MenuCommand::Choice;
use crate::keymap::Action;
use inlay_lsp::Severity;

fn click_check(app: &mut App, target: Target) {
    paint(app);
    let hit = app
        .checks
        .hits
        .iter()
        .find(|(_, h)| *h == target)
        .unwrap()
        .0;
    click(app, (hit.x + hit.w / 2., hit.y + hit.h / 2.));
    paint(app);
}

#[test]
fn checks_panel_navigates_and_replaces_only_the_completed_build() {
    let root = sample_folder("project-checks");
    let mut app = app_with(&root.join("short.rs"), false);
    let build = |path: &str, msg: &str| issue(root.join(path), 1, 1, msg.into(), Severity::Error);
    app.checks.build_finished(
        root.clone(),
        "cargo".into(),
        vec![build("src/main.rs", "missing symbol")],
    );
    app.checks.build_finished(
        root.clone(),
        "lint".into(),
        vec![build("short.rs", "unused variable")],
    );
    assert!(app.run_action(Action::ShowProblems));
    shoot_if_asked(&mut app, "project-problems");
    assert_eq!(app.checks.rows.len(), 2);
    assert!(app.layout.editor.bottom() <= app.checks.area.y);
    click_check(&mut app, Target::Next);
    assert_eq!(
        app.editor.active().unwrap().path.as_ref(),
        Some(&root.join("short.rs"))
    );
    click_check(&mut app, Target::Next);
    assert_eq!(
        app.editor.active().unwrap().path.as_ref(),
        Some(&root.join("src/main.rs"))
    );
    click_check(&mut app, Target::Severity);
    app.run_menu_command(Choice(2));
    paint(&mut app);
    assert!(app.checks.rows.is_empty());
    click_check(&mut app, Target::Severity);
    app.run_menu_command(Choice(0));
    app.checks
        .build_finished(root.clone(), "cargo".into(), vec![]);
    paint(&mut app);
    assert_eq!(app.checks.rows.len(), 1);
    assert_eq!(app.checks.rows[0].title, "unused variable");
    click_check(&mut app, Target::Close);
    assert!(!app.checks.open);
    let _ = std::fs::remove_dir_all(root);
}

fn suite(name: &str) -> (App, PathBuf) {
    let root = sample_folder(name);
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='inlay_probe'\nversion='0.0.1'\nedition='2021'\n",
    )
    .unwrap();
    let file = root.join("src/main.rs");
    std::fs::write(&file,"fn main() {}\n#[cfg(test)]\nmod checks {\n    #[test]\n    fn left() {}\n    #[test]\n    fn right() {assert!(false);}\n    #[test]\n    fn extra() {}\n}\n").unwrap();
    let mut app = app_with(&root, false);
    app.open_path(&file);
    app.config.terminal_enabled = Some(true);
    assert!(app.run_action(Action::ShowTests));
    paint(&mut app);
    assert_eq!(app.checks.rows.len(), 3);
    (app, root)
}

#[test]
fn checks_panel_discovers_and_confirms_scoped_test_selection() {
    let (mut app, root) = suite("checks-test-scope");
    click_check(&mut app, Target::Run(1));
    let command = app.menu_label(Choice(0)).subtitle.unwrap();
    assert!(
        command.contains("cargo test --bin inlay_probe -- --exact checks::right"),
        "{command}"
    );
    assert!(!command.contains("checks::left"));
    app.run_menu_command(Choice(1));
    assert!(app.terminal.tabs.is_empty());
    click_check(&mut app, Target::Module);
    assert!(app.menu_label(Choice(0)).title.contains("checks"));
    app.run_menu_command(Choice(0));
    assert!(
        app.menu_label(Choice(0))
            .subtitle
            .unwrap()
            .contains("checks::extra")
    );
    app.run_menu_command(Choice(1));
    app.filter_checks("extra".into());
    click_check(&mut app, Target::All);
    assert!(
        app.menu_label(Choice(0))
            .subtitle
            .unwrap()
            .contains("checks::extra")
    );
    app.run_menu_command(Choice(1));
    assert!(app.terminal.tabs.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
#[ignore = "需要 INLAY_PTY 指向已构建的终端辅助进程和本地 Cargo"]
fn checks_panel_runs_real_tests_and_retries_one_failure() {
    let (mut app, root) = suite("checks-test-real");
    click_check(&mut app, Target::All);
    app.run_menu_command(Choice(0));
    app.relayout();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(40);
    while !app
        .checks
        .rows
        .iter()
        .any(|r| r.severity == Severity::Error)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "{:?} / {:?}",
            app.terminal.error,
            app.terminal.tab().map(|tab| tab
                .rows
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>())
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
        app.poll_terminal();
        paint(&mut app);
        app.after_terminal_frame();
    }
    shoot_if_asked(&mut app, "test-explorer");
    app.set_clipboard("untouched".into(), false);
    assert!(app.run_action(Action::CopyFailureReport));
    assert_eq!(app.clipboard_text().as_deref(), Some("untouched"));
    app.run_menu_command(Choice(1));
    let report = app.clipboard_text().unwrap();
    assert!(
        report.contains("cargo test") && report.contains("101") && report.contains("checks::right"),
        "{report}"
    );
    assert!(app.run_action(Action::RerunLastTests));
    let command = app.menu_label(Choice(0)).subtitle.unwrap();
    assert!(
        command.contains("checks::left")
            && command.contains("checks::extra")
            && command.contains("checks::right")
    );
    app.run_menu_command(Choice(1));
    assert_eq!(
        app.checks
            .rows
            .iter()
            .filter(|r| r.severity == Severity::Information)
            .count(),
        2
    );
    let path = root.join("src/main.rs");
    let fixed = std::fs::read_to_string(&path)
        .unwrap()
        .replace("false", "true");
    std::fs::write(&path, fixed).unwrap();
    click_check(&mut app, Target::Failures);
    let command = app.menu_label(Choice(0)).subtitle.unwrap();
    assert!(command.contains("checks::right"), "{command}");
    assert!(!command.contains("checks::left") && !command.contains("checks::extra"));
    app.run_menu_command(Choice(0));
    app.relayout();
    paint(&mut app);
    while app
        .checks
        .rows
        .iter()
        .any(|r| r.severity != Severity::Information)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "retry did not update the failed case"
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
        app.poll_terminal();
        paint(&mut app);
        app.after_terminal_frame();
    }
    assert!(
        app.terminal
            .tab()
            .unwrap()
            .rows
            .iter()
            .any(|line| line.text.contains("2 filtered out"))
    );
    app.test_sources_changed(false, &[path]);
    paint(&mut app);
    assert!(
        app.checks
            .rows
            .iter()
            .all(|r| r.severity == Severity::Warning && r.title.contains("已过期"))
    );
    shoot_if_asked(&mut app, "tests-outdated");
    assert!(app.run_action(Action::RerunLastTests));
    let command = app.menu_label(Choice(0)).subtitle.unwrap();
    assert!(command.contains("checks::right") && !command.contains("checks::extra"));
    app.run_menu_command(Choice(1));
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
#[ignore = "需要 INLAY_PTY、本地 Go 与 pytest"]
fn checks_panel_batches_go_and_pytest_in_real_terminals() {
    let root = sample_folder("checks-polyglot");
    std::fs::write(root.join("go.mod"), "module local/probe\n\ngo 1.21\n").unwrap();
    std::fs::write(root.join("calc_test.go"),"package probe\nimport \"testing\"\nfunc TestLeft(t *testing.T) {}\nfunc TestRight(t *testing.T) {t.Fatal(\"right\")}\n").unwrap();
    std::fs::write(
        root.join("test_sample.py"),
        "def test_first(): pass\nclass TestGroup:\n    def test_second(self): assert False\n",
    )
    .unwrap();
    let mut app = app_with(&root.join("test_sample.py"), true);
    app.config.terminal_enabled = Some(true);
    assert!(app.run_action(Action::ShowTests));
    paint(&mut app);
    assert_eq!(app.checks.rows.len(), 4);
    click_check(&mut app, Target::All);
    app.run_menu_command(Choice(0));
    app.relayout();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    while app.checks.rows.iter().any(|r| r.severity == Severity::Hint) {
        assert!(
            std::time::Instant::now() < deadline,
            "{:?} / {:?}",
            app.checks.rows.iter().map(|r| &r.title).collect::<Vec<_>>(),
            app.terminal
                .tabs
                .iter()
                .map(|tab| tab.rows.iter().map(|l| l.text.as_str()).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
        std::thread::sleep(std::time::Duration::from_millis(25));
        app.poll_terminal();
        paint(&mut app);
        app.after_terminal_frame();
    }
    assert_eq!(
        app.checks
            .rows
            .iter()
            .filter(|r| r.severity == Severity::Error)
            .count(),
        2
    );
    click_check(&mut app, Target::Failures);
    let command = app.menu_label(Choice(0)).subtitle.unwrap();
    assert!(
        command.contains("TestRight") && command.contains("TestGroup::test_second"),
        "{command}"
    );
    assert!(!command.contains("TestLeft") && !command.contains("test_first"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn checks_panel_rechecks_unsaved_changes_at_confirmation() {
    let (mut app, root) = suite("checks-confirm-dirty");
    click_check(&mut app, Target::Run(0));
    app.run(inlay_editor::Command::Insert("// unsaved\n".into()));
    app.run_menu_command(Choice(0));
    assert!(app.terminal.tabs.is_empty());
    assert_eq!(
        app.status.message.as_deref(),
        Some("运行前请先保存修改过的测试文件")
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "requires network access to the public Inlay repository"]
fn github_delivery_live_public_repository() {
    use crate::app::git::forge::{delivery::Action as Request, picker::ForgeRowAction};
    let root = sample_folder("github-delivery");
    let mut app = app_with(&root, false);
    app.config.git_enabled = Some(true);
    app.git.root = app.editor.root().map(Path::to_path_buf);
    app.git.status = Some(inlay_git::Status {
        oid: Some("6b09cb0e5f3af7c79480058f44aee4c11f8fd1a0".into()),
        ..Default::default()
    });
    app.git.remote_list = vec![inlay_git::Remote {
        name: "origin".into(),
        url: "https://github.com/boomytc/Inlay.git".into(),
    }];
    assert!(app.run_action(Action::GitHubDelivery));
    shoot_if_asked(&mut app, "github-delivery");
    let rows = &app.overlays.picker.git_forge.as_ref().unwrap().rows;
    let check = rows
        .iter()
        .position(|r| matches!(r.action, ForgeRowAction::Delivery(Request::Check { .. })))
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert!(rows.iter().any(|r| r.title.starts_with('v')
        && matches!(r.action, ForgeRowAction::Delivery(Request::Link(_)))));
    assert!(rows.iter().any(|r| r.title.contains("Release")
        && r.title.contains(inlay_i18n::t!("github-status-success"))));
    app.overlays.picker.selected = check;
    app.picker_accept();
    assert!(matches!(
        app.overlays.picker.git_forge.as_ref().unwrap().rows[0].action,
        ForgeRowAction::Delivery(Request::Details { .. })
    ));
    app.picker_accept();
    assert!(app.editor.active().unwrap().name().starts_with("GitHub"));
    let _ = std::fs::remove_dir_all(root);
}
