//! 辅助进程交互的测试：接上假的辅助进程、读回发出去的消息。

use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

use inlay_pty::protocol::Decoder;

fn test_client(path: &Path) -> std::io::Result<Client> {
    let child = inlay_components::Process::spawn_with_stderr(
        &mut std::process::Command::new(path),
        std::process::Stdio::inherit(),
    )?;
    Client::attach(child, || {})
}

impl App {
    fn test_client(&self, client: Client) -> inlay_host::ResourceLease<Client> {
        let until = Instant::now() + Duration::from_secs(5);
        let owner = loop {
            let result = self.link.shared.modules.activate(
                inlay_modules::Modules {
                    terminal: true,
                    ..Default::default()
                },
                inlay_modules::Builtin::Terminal,
                inlay_modules::Scope::Window(self.module_window()),
                inlay_modules::Capability::Service,
                inlay_modules::Permission::Process,
                true,
            );
            match result {
                Err(inlay_host::ModuleError::Releasing) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                other => break other.unwrap().0,
            }
        };
        self.bind_terminal_client(&owner, client).unwrap()
    }
    /// 测试用：接上一个什么也不做的「辅助进程」，发出去的消息不处理，标签当作已经可以用了。
    pub(crate) fn attach_idle_helper(&mut self) {
        self.terminal.client = test_client(std::path::Path::new("/usr/bin/true"))
            .ok()
            .map(|c| self.test_client(c));
        if let Some(client) = &self.terminal.client {
            client.owner().ready();
        }
        self.terminal.ready = true;
    }

    /// 测试用：连着辅助进程没有。
    pub(crate) fn terminal_connected(&self) -> bool {
        self.terminal.client.is_some()
    }

    /// 测试用：接上一个把收到的消息原样记进 `dir` 下的文件的「辅助进程」，标签当作已经可以用了。
    ///
    /// 返回记下的文件，交给 [`App::sent_to_helper`] 读。测试直接放进来的标签（`show_terminal`）
    /// 不占编号，这里补上，之后新建的标签不和它们重号。
    pub(crate) fn attach_recording_helper(&mut self, dir: &Path) -> PathBuf {
        let log = dir.join("sent.bin");
        let script = dir.join("record.sh");
        let body = format!("#!/bin/sh\nexec cat > '{}'\n", log.display());
        inlay_backend::testing::write_script(&script, &body);
        let client = test_client(&script);
        self.terminal.client = Some(self.test_client(client.expect("启动记录消息的脚本")));
        // 启动进程不代表脚本已打开记录文件。等第一条记号落盘后才允许测试使用或清理目录。
        assert!(self.sent_to_helper(&log).is_empty());
        if let Some(client) = &self.terminal.client {
            client.owner().ready();
        }
        self.terminal.ready = true;
        let t = &mut self.terminal;
        t.next_id = t.tabs.iter().map(|tab| tab.id).fold(t.next_id, u16::max);
        log
    }

    /// 测试用：到现在为止发给 [`App::attach_recording_helper`] 接上的辅助进程的消息。
    ///
    /// 先发一条记号，等辅助进程记下后再读，此前的消息都已经写进文件了。每次的记号都不一样：
    /// 上一次的记号已经在文件里了，如果按它判断，会读到还没写完的内容。
    pub(crate) fn sent_to_helper(&self, log: &Path) -> Vec<ToHelper> {
        static MARKS: AtomicU16 = AtomicU16::new(u16::MAX);
        let is_mark = |m: &ToHelper| matches!(m, ToHelper::Clear { tab } if *tab > u16::MAX / 2);
        let mark = ToHelper::Clear {
            tab: MARKS.fetch_sub(1, Ordering::Relaxed),
        };
        self.terminal.client.as_ref().unwrap().send(&mark);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut decoder = Decoder::default();
            decoder.push(&std::fs::read(log).unwrap_or_default());
            let mut sent = Vec::new();
            while let Ok(Some(message)) = decoder.next_message::<ToHelper>() {
                sent.push(message);
            }
            if sent.last() == Some(&mark) {
                sent.retain(|m| !is_mark(m));
                return sent;
            }
            assert!(Instant::now() < deadline, "辅助进程没有收到记号");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// 测试用：到现在为止发给标签 `tab` 的输入，拼在一起（见 [`App::sent_to_helper`]）。
    pub(crate) fn input_sent_to(&self, log: &Path, tab: u16) -> Vec<u8> {
        self.sent_to_helper(log)
            .iter()
            .filter_map(|m| match m {
                ToHelper::Input { tab: t, bytes, .. } if *t == tab => Some(bytes.as_slice()),
                _ => None,
            })
            .flatten()
            .copied()
            .collect()
    }
}

/// 以字符串表示的 [`launch`] 结果：（程序，参数，目录）。
fn launched(
    shell: Option<&str>,
    cwd: &str,
    windows: bool,
) -> (Option<String>, Vec<String>, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let launch = launch(shell, cwd.as_bytes().to_vec(), windows, Integration::Off);
    (
        launch.program.as_deref().map(text),
        launch.args.iter().map(|arg| text(arg)).collect(),
        text(&launch.cwd),
    )
}

#[test]
fn opens_ignore_local_tabs_and_warn_for_disconnected_ssh_tabs() {
    let mut app = App::for_test(
        inlay_editor::Editor::default(),
        inlay_config::Config::default(),
    );
    app.terminal.tabs.push(TermTab::new(1, Size::default()));
    let mut ssh = TermTab::new(2, Size::default());
    let target = inlay_backend::Target::new("terminal-open-offline").unwrap();
    ssh.remote_target = Some(target.clone());
    app.terminal.tabs.push(ssh);
    let open = |tab, path: &[u8]| FromHelper::Event {
        tab,
        event: Event::Open {
            path: path.to_vec(),
            directory: false,
            line: 1,
            col: 0,
        },
    };
    let count = app.editor.tab_count();
    for (tab, path) in [
        (1, &b"/local.rs"[..]),
        (3, b"/missing-tab.rs"),
        (2, b"relative.rs"),
        (2, b"/bad/control\n.rs"),
        (2, b"/bad/../traversal.rs"),
    ] {
        app.terminal_message(open(tab, path));
        assert_eq!(app.editor.tab_count(), count);
        assert!(app.notices.is_empty());
    }
    app.terminal_message(open(2, b"/valid/new.rs"));
    assert_eq!(app.editor.tab_count(), count);
    let notice = t!("workspace-remote-lost", host = target.as_str());
    assert_eq!(app.notices.text(), Some(notice.as_str()));
}

#[test]
fn the_terminal_signs_in_with_the_key_file_given_for_the_host() {
    let target = inlay_backend::Target::new("me@keyed-terminal").unwrap();
    let dir = inlay_backend::virtual_path(&target, b"/srv");
    inlay_backend::remote::set_identity(&target, Some("~/.ssh/id_work"));
    let (_, args, _) = launched(None, dir.to_str().unwrap(), false);
    assert_eq!(args[3..6], ["-i", "~/.ssh/id_work", "me@keyed-terminal"]);
    inlay_backend::remote::set_identity(&target, None);
}

#[test]
fn a_remote_shell_gets_the_integration_once_its_scripts_are_there() {
    use inlay_backend::remote::Host;

    let target = inlay_backend::Target::new("me@integrated").unwrap();
    let at = inlay_backend::locate(&inlay_backend::virtual_path(&target, b"/srv/app")).unwrap();
    let command = |integration, ready| {
        let launch = remote_launch(&at, integration, ready, None, Some(Host::Unix));
        String::from_utf8(launch.args.last().unwrap().clone()).unwrap()
    };
    let plain = "cd '/srv/app' && exec $SHELL -l";
    assert_eq!(command(Integration::Off, true), plain);
    // 脚本还没有写到那台主机上：仍然启动登录 shell。
    let on = |prompt, python| Integration::On { prompt, python };
    assert_eq!(command(on(true, true), false), plain);
    let integrated = command(on(false, true), true);
    assert!(
        integrated.starts_with("cd '/srv/app' && exec sh -c '"),
        "{integrated}"
    );
    // 随机数的位置留给辅助进程填，最后一项开启远端打开命令。
    assert!(
        integrated.ends_with("' inlay @INLAY_NONCE@ 0 1 '' 1"),
        "{integrated}"
    );
    // 用户没有允许加载环境时告诉远端的脚本。
    assert!(command(on(true, false), true).ends_with("' inlay @INLAY_NONCE@ 1 0 '' 1"));

    // 选定的 shell：脚本就绪时作为启动脚本的参数，否则直接以登录方式启动它。
    let chosen = |integration, ready| {
        let launch = remote_launch(
            &at,
            integration,
            ready,
            Some("/usr/bin/fish"),
            Some(Host::Unix),
        );
        String::from_utf8(launch.args.last().unwrap().clone()).unwrap()
    };
    assert!(chosen(on(true, true), true).ends_with("' inlay @INLAY_NONCE@ 1 1 '/usr/bin/fish' 1"));
    assert_eq!(
        chosen(Integration::Off, true),
        "cd '/srv/app' && exec '/usr/bin/fish' -l"
    );
    assert_eq!(
        chosen(on(true, true), false),
        "cd '/srv/app' && exec '/usr/bin/fish' -l"
    );
}

#[test]
fn a_windows_git_bash_terminal_keeps_integration_without_the_open_command() {
    use inlay_backend::remote::{Host, Shell};

    let at = inlay_backend::Location {
        target: inlay_backend::Target::new("windows-git-bash").unwrap(),
        path: b"/C:/work".to_vec(),
    };
    let launch = remote_launch(
        &at,
        Integration::On {
            prompt: true,
            python: false,
        },
        true,
        Some("/usr/bin/bash"),
        Some(Host::Windows(Shell::Posix)),
    );
    let command = std::str::from_utf8(launch.args.last().unwrap()).unwrap();
    assert!(
        command.starts_with("cd 'C:/work' && exec sh -c '"),
        "{command}"
    );
    assert!(
        command.ends_with("' inlay @INLAY_NONCE@ 1 0 '/usr/bin/bash' 0"),
        "{command}"
    );
}

#[test]
fn a_folder_on_a_remote_host_opens_ssh_into_it() {
    let target = inlay_backend::Target::new("me@devbox:22022").unwrap();
    let dir = inlay_backend::virtual_path(&target, b"/srv/it's here");
    // 设置中的 shell 是本机的命令，对远端的目录不适用。
    for shell in [None, Some("zsh -l")] {
        let (program, args, cwd) = launched(shell, dir.to_str().unwrap(), false);
        assert_eq!(program.as_deref(), Some("ssh"));
        assert_eq!(
            args,
            [
                "-t",
                "-o",
                "RemoteCommand=none",
                "-p",
                "22022",
                "me@devbox",
                "--",
                r"cd '/srv/it'\''s here' && exec $SHELL -l",
            ]
        );
        assert_eq!(cwd, "");
    }
    // 没有指定端口时不加 `-p`，由用户的配置决定。
    let plain = inlay_backend::Target::new("devbox").unwrap();
    let root = inlay_backend::virtual_path(&plain, b"/");
    let (_, args, _) = launched(None, root.to_str().unwrap(), false);
    assert_eq!(args[3..], ["devbox", "--", "cd '/' && exec $SHELL -l"]);
}

#[test]
fn a_folder_in_wsl_opens_its_distribution() {
    let (program, args, cwd) = launched(None, r"\\wsl.localhost\Ubuntu\home\me", true);
    assert_eq!(program.as_deref(), Some("wsl.exe"));
    assert_eq!(args, ["-d", "Ubuntu", "--cd", "/home/me"]);
    // 并非所有 shell 都接受 UNC 路径作为工作目录，因此目录由 `wsl.exe` 的参数指定。
    assert_eq!(cwd, "");
}

#[test]
fn other_folders_use_the_default_shell() {
    let (program, args, cwd) = launched(None, r"C:\work", true);
    assert_eq!((program, args.len()), (None, 0));
    assert_eq!(cwd, r"C:\work");
    // 其他平台不识别 WSL 路径。
    let (program, _, _) = launched(None, r"\\wsl.localhost\Ubuntu\home", false);
    assert_eq!(program, None);
}

#[test]
fn a_directory_reported_by_a_wsl_shell_is_not_a_windows_working_directory() {
    let (program, _, cwd) = launched(None, "/home/me", true);
    assert_eq!((program, cwd.as_str()), (None, ""));
    let (_, _, cwd) = launched(Some("wsl.exe -d Debian"), "/home/me", true);
    assert_eq!(cwd, "");
    // 其他平台上是普通目录。
    let (_, _, cwd) = launched(None, "/home/me", false);
    assert_eq!(cwd, "/home/me");
}

#[test]
fn working_directories_stay_as_reported_outside_a_distribution() {
    let path = b"/home/me".to_vec();
    assert_eq!(local_cwd(None, path.clone()), Some(path.clone()));
    assert_eq!(
        local_cwd(Some(Path::new("/work")), path.clone()),
        Some(path)
    );
}

#[cfg(windows)]
#[test]
fn working_directories_in_a_distribution_become_windows_paths() {
    let root = Path::new(r"\\wsl.localhost\Ubuntu\work");
    assert_eq!(
        local_cwd(Some(root), b"/home/me".to_vec()),
        Some(br"\\wsl.localhost\Ubuntu\home\me".to_vec())
    );
}

#[test]
fn the_shell_setting_takes_priority() {
    let (program, args, cwd) = launched(Some("wsl.exe -d Debian"), r"C:\work", true);
    assert_eq!(program.as_deref(), Some("wsl.exe"));
    assert_eq!(args, ["-d", "Debian"]);
    assert_eq!(cwd, r"C:\work");
    let (program, _, _) = launched(Some("/bin/zsh"), r"\\wsl.localhost\Ubuntu", true);
    assert_eq!(program.as_deref(), Some("/bin/zsh"));
    // 仅含空白的值视为未设置。
    let (program, _, _) = launched(Some("   "), "/work", false);
    assert_eq!(program, None);
    // 双引号括起的路径不拆开。
    let shell = r#""C:\Program Files\Git\bin\bash.exe" --login -i"#;
    let (program, args, _) = launched(Some(shell), r"C:\work", true);
    assert_eq!(
        program.as_deref(),
        Some(r"C:\Program Files\Git\bin\bash.exe")
    );
    assert_eq!(args, ["--login", "-i"]);
}

#[test]
fn a_remote_folder_starts_the_shell_chosen_for_that_host() {
    use crate::app::terminal::shells::ShellChoice;
    let target = inlay_backend::Target::new("me@shell-host").unwrap();
    let dir = inlay_backend::virtual_path(&target, b"/srv");
    let fish = ShellChoice {
        name: "fish".into(),
        command: "/usr/bin/fish".into(),
    };
    assert!(crate::app::remote::shells(&target).is_empty());
    crate::app::remote::set_shells(&target, vec![fish.clone()]);
    assert_eq!(crate::app::remote::shells(&target), [fish]);

    // 那台主机上的路径传给 `ssh` 的命令；本机的命令名对远端不适用。
    let (_, args, _) = launched(Some("/usr/bin/fish"), dir.to_str().unwrap(), false);
    assert_eq!(args.last().unwrap(), "cd '/srv' && exec '/usr/bin/fish' -l");
    let (_, args, _) = launched(Some("pwsh.exe"), dir.to_str().unwrap(), true);
    assert_eq!(args.last().unwrap(), "cd '/srv' && exec $SHELL -l");
}

#[test]
fn terminal_paths_belong_to_the_host_the_folder_is_on() {
    let target = inlay_backend::Target::new("me@path-host").unwrap();
    let root = inlay_backend::virtual_path(&target, b"/srv/app");
    // 打开的目录在远端主机上：shell 报告的绝对路径是那台主机上的路径，重启标签时回到那里。
    assert_eq!(
        terminal_path(&root, PathBuf::from("/srv/app/src")),
        inlay_backend::virtual_path(&target, b"/srv/app/src")
    );
    assert_eq!(
        local_cwd(Some(&root), b"/srv/app/src".to_vec()),
        Some(os_bytes(root.join("src").as_os_str()))
    );
    // 相对路径由调用方接在目录后面；本机的目录原样返回。
    assert_eq!(
        terminal_path(&root, PathBuf::from("src/a.rs")),
        PathBuf::from("src/a.rs")
    );
    let local = std::path::Path::new("/tmp/project");
    assert_eq!(
        terminal_path(local, PathBuf::from("/tmp/x")),
        PathBuf::from("/tmp/x")
    );
}

#[test]
fn a_virtual_path_in_terminal_output_is_not_adopted() {
    let target = inlay_backend::Target::new("other@elsewhere").unwrap();
    let forged = inlay_backend::virtual_path(&target, b"/tmp");
    let local = Path::new("/tmp/project");
    let remote =
        inlay_backend::virtual_path(&inlay_backend::Target::new("me@own-host").unwrap(), b"/srv");
    // 无论打开的目录在本机还是远端主机上，输出都不能指定另一台主机。
    for root in [None, Some(local), Some(remote.as_path())] {
        assert_eq!(local_cwd(root, os_bytes(forged.as_os_str())), None);
        assert_eq!(reported_path(root, forged.clone()), None);
    }
    assert_eq!(
        reported_path(Some(local), PathBuf::from("/tmp/x")),
        Some(PathBuf::from("/tmp/x"))
    );
}

#[test]
fn a_path_already_on_the_host_is_not_mapped_again() {
    let target = inlay_backend::Target::new("me@again-host").unwrap();
    let root = inlay_backend::virtual_path(&target, b"/srv");
    // 标签记下的目录、恢复的现场都是换算过的：再经过一次仍是同一个路径，随后在那台主机上
    // 启动，而不是本机的 shell。
    let once = terminal_path(&root, PathBuf::from("/srv/app"));
    assert_eq!(terminal_path(&root, once.clone()), once);
    let (program, args, _) = launched(None, once.to_str().unwrap(), true);
    assert_eq!(program.as_deref(), Some("ssh"));
    assert_eq!(args.last().unwrap(), "cd '/srv/app' && exec $SHELL -l");
    // 相对路径和空路径不属于任何主机，原样返回。
    assert_eq!(terminal_path(&root, PathBuf::new()), PathBuf::new());
}

#[test]
fn the_default_shell_stays_on_this_machine() {
    // 设置中的默认 shell 是本机的命令：WSL 发行版中的目录和远端主机上的目录不用。
    let distro = br"\\wsl.localhost\Ubuntu\home\me\project";
    assert!(!default_shell_applies(distro, true));
    let target = inlay_backend::Target::new("me@shell-default").unwrap();
    let remote = inlay_backend::virtual_path(&target, b"/srv");
    assert!(!default_shell_applies(&os_bytes(remote.as_os_str()), true));
    // 本机的目录按设置；其他系统上这种写法不表示发行版中的目录。
    assert!(default_shell_applies(br"C:\code\project", true));
    assert!(default_shell_applies(distro, false));
    assert!(default_shell_applies(b"", true));
}

#[test]
fn a_windows_host_gets_a_command_its_login_shell_understands() {
    use inlay_backend::remote::Shell;

    let target = inlay_backend::Target::new("me@winbox").unwrap();
    let at = inlay_backend::locate(&inlay_backend::virtual_path(
        &target,
        b"/C:/Users/me/My App",
    ))
    .unwrap();
    let command = |login, shell| {
        let launch = windows_launch(&at, login, shell);
        assert_eq!(launch.program.as_deref(), Some(&b"ssh"[..]));
        String::from_utf8(launch.args.last().unwrap().clone()).unwrap()
    };
    // 没有选定 shell 时启动登录 shell 本身。
    assert_eq!(
        command(Shell::Cmd, None),
        r#"cd /d "C:\Users\me\My App" && cmd.exe"#
    );
    assert_eq!(
        command(Shell::PowerShell, None),
        r"Set-Location -LiteralPath 'C:\Users\me\My App'; & 'powershell.exe' '-NoLogo'"
    );
    // 含空格的程序路径：cmd 中加双引号，PowerShell 中加单引号并经调用运算符启动。
    let bash = Some(r#""C:\Program Files\Git\bin\bash.exe" --login -i"#);
    assert_eq!(
        command(Shell::Cmd, bash),
        r#"cd /d "C:\Users\me\My App" && "C:\Program Files\Git\bin\bash.exe" --login -i"#
    );
    assert_eq!(
        command(Shell::PowerShell, bash),
        r"Set-Location -LiteralPath 'C:\Users\me\My App'; & 'C:\Program Files\Git\bin\bash.exe' '--login' '-i'"
    );
}

/// 即使终端已启用，组件第一帧仍须验证。握手成功前禁止发送主题或终端数据。
#[cfg(unix)]
#[test]
fn terminal_startup_checks_the_first_message_and_times_out() {
    use inlay_pty::protocol::Message;
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::for_test(
        inlay_editor::Editor::default(),
        inlay_config::Config::default(),
    );
    let hello = |version| FromHelper::Hello {
        magic: MAGIC,
        version,
        build: TERMINAL.version().into(),
    };
    let fixture = |messages: &[FromHelper]| {
        let mut bytes = Vec::new();
        for message in messages {
            message.encode(&mut bytes);
        }
        let file = dir.path().join("incoming");
        std::fs::write(&file, bytes).unwrap();
        let mut command = std::process::Command::new("/bin/sh");
        command
            .args(["-c", r#"cat "$1"; cat >/dev/null; exit 0"#, "sh"])
            .arg(&file);
        let proc = inlay_components::Process::spawn_with_stderr(
            &mut command,
            std::process::Stdio::inherit(),
        )
        .unwrap();
        Client::attach(proc, || {}).unwrap()
    };
    app.terminal.client = Some(app.test_client(fixture(&[])));
    let host = app.link.shared.modules.clone();
    let phase = || {
        host.diagnostics("test")
            .into_iter()
            .find(|d| d.id.as_str() == "inlay.terminal")
            .map(|d| d.phase)
    };
    let await_failure = || {
        let until = Instant::now() + Duration::from_secs(5);
        while phase() == Some(inlay_host::Phase::Releasing) {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(phase(), Some(inlay_host::Phase::Failed));
    };
    assert_eq!(phase(), Some(inlay_host::Phase::Starting));
    app.terminal.pending_input = Some(b"old command".to_vec());
    let due = app.terminal_resize_tick(Instant::now()).unwrap();
    assert!(!app.terminal.ready);
    assert_eq!(app.terminal_resize_tick(due), None);
    assert!(app.terminal.client.is_none());
    assert!(app.terminal.pending_input.is_none());
    await_failure();
    assert_eq!(
        app.terminal.error.as_deref(),
        Some(inlay_i18n::t!("terminal-helper-timeout"))
    );

    for (messages, ready) in [
        (vec![hello(VERSION + 1)], false),
        (vec![FromHelper::Exited { tab: 1, code: 0 }], false),
        (vec![hello(VERSION), hello(VERSION)], false),
        (vec![hello(VERSION)], true),
    ] {
        app.terminal.client = Some(app.test_client(fixture(&messages)));
        app.terminal.error = None;
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll_terminal();
            if app.terminal.client.is_none() || (ready && app.terminal.ready) {
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            app.terminal.ready, ready,
            "messages {messages:?}, error {:?}",
            app.terminal.error
        );
        assert_eq!(app.terminal.client.is_some(), ready);
        if ready {
            assert_eq!(phase(), Some(inlay_host::Phase::Running));
        } else {
            await_failure();
            app.poll_terminal();
            assert!(app.terminal.client.is_none());
        }
        assert_eq!(app.terminal.error.is_none(), ready);
    }
    app.stop_terminal();
    assert!(!app.terminal.ready && app.terminal.client.is_none());
}

/// 写端关闭后，进程和读管道仍可能存活。复用旧作用域必须等它们都退出。
#[cfg(unix)]
#[test]
fn terminal_reaping_holds_the_scope_and_never_replays_failed_commands() {
    use inlay_host::Phase;
    let dir = tempfile::tempdir().unwrap();
    let release = dir.path().join("release");
    let mut command = std::process::Command::new("/bin/sh");
    command
        .args([
            "-c",
            r#"cat >/dev/null; while test ! -f "$1"; do sleep .01; done"#,
            "sh",
        ])
        .arg(&release);
    let process =
        inlay_components::Process::spawn_with_stderr(&mut command, std::process::Stdio::inherit())
            .unwrap();
    let mut app = App::for_test(
        inlay_editor::Editor::default(),
        inlay_config::Config {
            terminal_enabled: Some(true),
            ..Default::default()
        },
    );
    app.terminal.client = Some(app.test_client(Client::attach(process, || {}).unwrap()));
    app.terminal.pending_input = Some(b"not replayed".to_vec());
    app.terminal_helper_gone();
    let host = app.link.shared.modules.clone();
    let phase = || {
        host.diagnostics("test")
            .into_iter()
            .find(|d| d.id.as_str() == "inlay.terminal")
            .map(|d| d.phase)
    };
    assert_eq!(phase(), Some(Phase::Releasing));
    app.restore_terminal_helper();
    assert!(app.terminal.deferred.is_some() && app.terminal.client.is_none());
    std::fs::write(release, []).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while phase() == Some(Phase::Releasing) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(phase(), Some(Phase::Failed));
    // 重连必须是用户操作。历史场景恢复请求、迟到的进程消息都不能执行旧的输入。
    app.poll_terminal();
    app.poll_terminal();
    assert!(app.terminal.deferred.is_none() && app.terminal.client.is_none());
    assert!(app.terminal.pending_input.is_none());
    assert_eq!(phase(), Some(Phase::Failed));
    app.stop_terminal();
    assert_eq!(phase(), None);
}
