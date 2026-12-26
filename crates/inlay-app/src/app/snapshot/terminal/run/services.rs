use super::*;

#[test]
fn services_list_only_loopback_origins_and_jump_to_original_pane() {
    let root = sample_folder("services-origin");
    let mut app = app_with(&root.join("short.rs"), false);
    show_terminal(
        &mut app,
        "listening on http://localhost:8321/private?q=secret\r\nhttp://example.org:8080\r\n",
    );
    let service = app.terminal.tab().unwrap().id;
    add_tab(&mut app, "other", "next tab");
    assert!(app.run_action(crate::keymap::Action::ShowServices));
    let label = app.menu_label(MenuCommand::Choice(0)).title;
    assert!(label.contains("localhost:8321"));
    assert!(!label.contains("secret"));
    shoot_if_asked(&mut app, "services-list");
    app.run_menu_command(MenuCommand::Choice(0));
    app.run_menu_command(MenuCommand::Choice(1));
    assert_eq!(
        app.clipboard.copied.as_deref(),
        Some("http://localhost:8321")
    );
    app.show_services();
    app.run_menu_command(MenuCommand::Choice(0));
    app.run_menu_command(MenuCommand::Choice(2));
    assert_eq!(app.terminal.tab().unwrap().id, service);
    clean(&root);
}

#[test]
fn setup_worktree_chooses_and_runs_only_the_selected_stages() {
    let (mut app, dir, log) = app_with_configs("services-setup");
    assert!(app.run_action(crate::keymap::Action::SetupWorktree));
    app.run_menu_command(MenuCommand::Choice(0));
    assert!(app.terminal.tabs.is_empty());
    app.setup_worktree(true);
    assert!(app.menu_label(MenuCommand::Choice(2)).title.contains("api"));
    app.run_menu_command(MenuCommand::Choice(2));
    assert!(app.menu_label(MenuCommand::Choice(1)).title.contains("web"));
    assert!(app.terminal.tabs.is_empty());
    app.run_menu_command(MenuCommand::Choice(1));
    app.relayout();
    assert_eq!(spawned(&app.sent_to_helper(&log)), 1);
    let first = app.terminal.tab().unwrap();
    assert_eq!(first.run.as_ref().unwrap().config.name, "api");
    app.terminal_message(FromHelper::Exited {
        tab: first.id,
        code: 0,
    });
    app.relayout();
    assert_eq!(spawned(&app.sent_to_helper(&log)), 2);
    assert_eq!(
        app.terminal
            .tab()
            .unwrap()
            .run
            .as_ref()
            .unwrap()
            .config
            .name,
        "web"
    );
    clean(&dir);
}

fn service_workflow(app: &mut App, dir: &std::path::Path, port: u16, timeout: u32) {
    let json = format!(
        r#"{{"configurations":[{{"name":"verify","steps":["web","check"]}},{{"name":"web","command":"start-web","readyPort":{port},"readyTimeoutMs":{timeout}}},{{"name":"check","command":"check"}}]}}"#
    );
    std::fs::write(dir.join(".inlay/run.json"), json).unwrap();
    app.reload_run_configs();
    run_current(app);
}

fn wait_for_service_event(app: &mut App, done: impl Fn(&App) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(6);
    while !done(app) {
        assert!(
            std::time::Instant::now() < until,
            "readiness notification missing"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.poll_run_configs();
        app.relayout();
    }
}

#[test]
fn services_workflow_waits_for_socket_and_closes_services_after_tests() {
    use std::net::TcpListener;
    let (mut app, dir, log) = app_with_configs("services-ready");
    let local = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap();
    service_workflow(&mut app, &dir, local.port(), 5000);
    assert_eq!(spawned(&app.sent_to_helper(&log)), 1);
    let service = app.terminal.tab().unwrap().id;
    let _listener = TcpListener::bind(local).unwrap();
    wait_for_service_event(&mut app, |a| a.terminal.tabs.len() == 2);
    assert_eq!(spawned(&app.sent_to_helper(&log)), 2);
    let check = app.terminal.tab().unwrap().id;
    app.terminal_message(FromHelper::Exited {
        tab: check,
        code: 0,
    });
    assert!(
        app.sent_to_helper(&log)
            .iter()
            .any(|m| matches!(m,ToHelper::Stop{tab} if *tab==service))
    );
    app.terminal_message(FromHelper::Exited {
        tab: service,
        code: 1,
    });
    assert!(!app.run_config_running());
    clean(&dir);
}

#[test]
fn services_workflow_rejects_busy_ports_early_exit_and_timeout() {
    use std::net::TcpListener;
    for mode in ["busy", "exit", "timeout"] {
        let (mut app, dir, log) = app_with_configs(&format!("services-{mode}"));
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        if mode != "busy" {
            drop(listener)
        }
        service_workflow(&mut app, &dir, port, 100);
        if mode == "busy" {
            assert!(!app.run_config_running());
            assert!(app.terminal.tabs.is_empty())
        } else {
            let service = app.terminal.tab().unwrap().id;
            if mode == "timeout" {
                wait_for_service_event(&mut app, |a| a.terminal.tab().unwrap().stopped);
            }
            app.terminal_message(FromHelper::Exited {
                tab: service,
                code: 0,
            });
            assert_eq!(spawned(&app.sent_to_helper(&log)), 1);
            assert!(!app.run_config_running());
        }
        clean(&dir)
    }
}

#[cfg(unix)]
#[test]
#[ignore = "需要 INLAY_PTY 和 Python 3"]
fn services_workflow_launches_a_real_server_and_closes_it_after_checks() {
    use std::net::{TcpListener, TcpStream};
    let local = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap();
    let port = local.port();
    let root = sample_folder("services-pty");
    std::fs::create_dir_all(root.join(".inlay")).unwrap();
    let json = format!(
        r#"{{"configurations":[
        {{"name":"integration","steps":["serve","check"]}},
        {{"name":"serve","command":"exec python3 -m http.server {port} --bind 127.0.0.1","readyPort":{port},"readyTimeoutMs":15000}},
        {{"name":"check","command":"python3 -c 'import socket; socket.create_connection((\"127.0.0.1\",{port}), 1).close()' && echo ok > verified"}}
    ]}}"#
    );
    std::fs::write(root.join(".inlay/run.json"), json).unwrap();
    let mut app = app_with(&root.join("short.rs"), false);
    app.config.terminal_enabled = Some(true);
    app.config.terminal_shell = Some("/bin/sh".into());
    app.reload_run_configs();
    run_current(&mut app);
    assert!(app.run_config_running());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(25);
    while app.run_config_running() {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.poll_terminal();
        app.poll_run_configs();
        paint(&mut app);
        app.after_terminal_frame();
    }
    assert_eq!(
        std::fs::read_to_string(root.join("verified")).unwrap(),
        "ok\n"
    );
    assert!(TcpStream::connect(local).is_err());
    app.close_all_terminal_tabs();
    clean(&root);
}

#[test]
fn setup_worktree_uses_root_even_with_an_active_subproject() {
    let (mut app, dir, _) = app_with_configs("services-setup-subdir");
    let project = dir.join("child");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("Makefile"), "child:\n\techo ok\n").unwrap();
    app.new_terminal_tab_in(Vec::new());
    app.relayout();
    let id = app.terminal.tab().unwrap().id;
    report_cwd(&mut app, id, &project);
    assert_eq!(app.run.current().unwrap().folder, project);
    app.setup_worktree(false);
    assert!(app.menu_label(MenuCommand::Choice(2)).title.contains("api"));
    assert_eq!(app.run.current().unwrap().folder, project);
    clean(&dir);
}

#[test]
fn services_background_pane_reports_ready_and_can_stop_the_group() {
    use std::net::TcpListener;
    let (mut app, dir, log) = app_with_configs("services-background");
    app.new_terminal_tab_in(Vec::new());
    app.relayout();
    app.move_terminal_to_editor();
    let editor = app.terminal.tab().unwrap().id;
    let local = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap();
    service_workflow(&mut app, &dir, local.port(), 5000);
    assert_eq!(app.terminal.tab().unwrap().id, editor);
    let _listener = TcpListener::bind(local).unwrap();
    wait_for_service_event(&mut app, |a| a.terminal.tab_count() == 3);
    app.show_services();
    app.run_menu_command(MenuCommand::Choice(0));
    assert_eq!(app.overlays.context_menu.as_ref().unwrap().entries.len(), 5);
    app.run_menu_command(MenuCommand::Choice(4));
    assert_eq!(
        app.sent_to_helper(&log)
            .iter()
            .filter(|m| matches!(m, ToHelper::Stop { .. }))
            .count(),
        2
    );
    clean(&dir);
}

#[test]
fn services_parallel_workflows_cannot_claim_one_starting_port() {
    let (mut app, dir, log) = app_with_configs("services-same-port");
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let json = format!(
        r#"{{"configurations":[
        {{"name":"first","steps":["web"]}},
        {{"name":"second","steps":["web"]}},
        {{"name":"web","command":"serve","readyPort":{port}}}
    ]}}"#
    );
    std::fs::write(dir.join(".inlay/run.json"), json).unwrap();
    app.reload_run_configs();
    run_current(&mut app);
    app.select_run_config(1);
    run_current(&mut app);
    assert!(!app.run_config_running());
    assert_eq!(spawned(&app.sent_to_helper(&log)), 1);
    app.select_run_config(0);
    assert!(app.run_config_running());
    let first = app.terminal.tab().unwrap().id;
    run_current(&mut app);
    app.terminal_message(FromHelper::Exited {
        tab: first,
        code: 1,
    });
    app.relayout();
    let next = app.terminal.tab().unwrap().id;
    assert_ne!(first, next, "重启必须先释放原端口");
    app.stop_current_config();
    let (mut peer, other, _) = app_with_configs("services-other-window");
    service_workflow(&mut peer, &other, port, 5000);
    assert!(!peer.run_config_running(), "旧进程尚未退出");
    app.terminal_message(FromHelper::Exited { tab: next, code: 1 });
    run_current(&mut peer);
    assert!(peer.run_config_running());
    peer.stop_current_config();
    clean(&other);
    clean(&dir);
}

#[test]
fn services_from_old_output_cannot_stop_a_new_shell_command() {
    let (mut app, dir, _) = app_with_configs("services-shell-owner");
    std::fs::write(
        dir.join(".inlay/run.json"),
        r#"{"configurations":[{"name":"x","command":"sleep 60"}]}"#,
    )
    .unwrap();
    app.reload_run_configs();
    app.new_terminal_tab_in(Vec::new());
    app.relayout();
    let tab = app.terminal.tab().unwrap();
    let (id, size) = (tab.id, tab.size);
    let mut term = inlay_pty::Terminal::new(size.cols.into(), size.rows.into(), 1000);
    term.feed(b"http://localhost:9001\r\n");
    app.terminal_message(FromHelper::Frame {
        tab: id,
        frame: term.take_frame().unwrap(),
    });
    shell_block(&mut app, id, 7, false);
    run_current(&mut app);
    shell_block(&mut app, id, 7, true);
    assert!(app.run_config_running());
    term.feed(b"http://localhost:9002\r\n");
    app.terminal_message(FromHelper::Frame {
        tab: id,
        frame: term.take_frame().unwrap(),
    });
    for (i, count) in [(0, 3), (1, 5)] {
        app.show_services();
        app.run_menu_command(MenuCommand::Choice(i));
        assert_eq!(
            app.overlays.context_menu.as_ref().unwrap().entries.len(),
            count
        );
        app.dismiss_popup();
    }
    clean(&dir);
}

#[cfg(unix)]
#[test]
fn services_remote_reconnect_drops_the_previous_terminals_origins() {
    use crate::app::snapshot::remote::{loopback, remote_test};
    use inlay_backend::remote;
    let _lock = remote_test();
    let dir = sample_folder("services-ssh").canonicalize().unwrap();
    std::fs::create_dir_all(dir.join(".inlay")).unwrap();
    std::fs::write(
        dir.join(".inlay/run.json"),
        r#"{"configurations":[{"name":"web","command":"serve","readyPort":7103}]}"#,
    )
    .unwrap();
    let target = loopback("app-services-generation");
    let root = inlay_backend::virtual_path(&target, dir.as_os_str().as_encoded_bytes());
    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app.config.terminal_enabled = Some(true);
    app.open_folder(&root);
    let log = app.attach_recording_helper(&dir);
    app.reload_run_configs();
    run_current(&mut app);
    assert_eq!(spawned(&app.sent_to_helper(&log)), 1);
    app.show_services();
    assert!(
        app.menu_label(MenuCommand::Choice(0))
            .title
            .contains("7103")
    );
    app.run_menu_command(MenuCommand::Choice(0));
    remote::disconnect(&target);
    let target = loopback("app-services-generation");
    app.run_menu_command(MenuCommand::Choice(1));
    assert!(app.clipboard.copied.is_none());
    app.show_services();
    assert!(
        !app.menu_label(MenuCommand::Choice(0))
            .title
            .contains("7103")
    );
    remote::disconnect(&target);
    clean(&dir);
}
