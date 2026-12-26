//! 项目配置归属的主机决定执行位置。ssh 进程只继承本机环境，配置中的变量在对端设置。

use super::*;
use inlay_backend::remote::{self, Host, Shell};

pub(super) fn generation(folder: &Path) -> Option<u64> {
    remote::generation(&inlay_backend::locate(folder)?.target)
}

impl RunEntry {
    /// 入队、从确认框返回、启动下一阶段和实际创建 PTY 时都需连接仍是读取配置的那一代。
    pub(in crate::app::terminal) fn connected(&self) -> bool {
        if inlay_backend::is_remote(&self.folder) {
            self.generation.is_some() && self.generation == generation(&self.folder)
        } else {
            self.generation.is_none()
        }
    }
}

pub(super) fn directory(folder: &Path, cwd: &str) -> Option<PathBuf> {
    let at = inlay_backend::locate(folder)?;
    if remote::host(&at.target).is_some_and(Host::is_windows) {
        let path = inlay_backend::host_path::from_windows_text(cwd)
            .and_then(|s| String::from_utf8(s).ok())
            .unwrap_or_else(|| cwd.replace('\\', "/"));
        inlay_backend::resolve(folder, &path)
    } else {
        inlay_backend::resolve(folder, cwd)
    }
}

fn powershell(host: Host) -> bool {
    matches!(host, Host::Windows(Shell::Cmd | Shell::PowerShell))
}

pub(super) fn kind(folder: &Path) -> ShellKind {
    let host = inlay_backend::locate(folder).and_then(|at| remote::host(&at.target));
    if host.is_some_and(powershell) {
        ShellKind::PowerShell
    } else {
        ShellKind::Posix
    }
}

/// 已验证的目录仅用来构造对端命令，绝不作为本机 ssh 的工作目录。
pub(super) fn launch(config: &RunConfig, dir: &Path, env: Env) -> Option<(Launch, Env, Vec<u8>)> {
    let at = inlay_backend::locate(dir)?;
    let host = remote::host(&at.target)?;
    let path = if host.is_windows() {
        inlay_backend::host_path::windows_text(&at.path)?
    } else {
        String::from_utf8(at.path.clone()).ok()?
    };
    let (line, command) = remote_command(config, &path, host);
    let mut args = super::super::helper::terminal_ssh_args(&at);
    args.push(command);
    let launch = Launch {
        program: Some(b"ssh".to_vec()),
        args: args.into_iter().map(String::into_bytes).collect(),
        login: false,
        cwd: Vec::new(),
    };
    let header = banner(&line, Path::new(&format!("{}:{path}", at.target.as_str())));
    Some((launch, env, header))
}

fn remote_command(config: &RunConfig, path: &str, host: Host) -> (String, String) {
    if powershell(host) {
        let line = command_line(config, ShellKind::PowerShell);
        let literal = |s: &str| format!("'{}'", s.replace('\'', "''"));
        let mut script = format!(
            "Set-Location -LiteralPath {} -ErrorAction Stop\n",
            literal(path)
        );
        for (k, v) in &config.env {
            script.push_str(&format!(
                "[Environment]::SetEnvironmentVariable({}, {})\n",
                literal(k),
                literal(v)
            ));
        }
        script.push_str(&line);
        script.push_str("\nif (!$?) { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }");
        let encoded = remote::encoded_powershell(&script);
        (
            line,
            format!("powershell -NoLogo -NoProfile -EncodedCommand {encoded}"),
        )
    } else {
        let line = command_line(config, ShellKind::Posix);
        let literal = inlay_pty::scripts::single_quoted;
        let mut cmd = format!("cd {} && exec env --", literal(path));
        for (k, v) in &config.env {
            cmd.push(' ');
            cmd.push_str(&literal(&format!("{k}={v}")));
        }
        cmd.push_str(" \"$SHELL\" -c ");
        cmd.push_str(&literal(&line));
        // 登录脚本可能切换目录或重设 PATH。先完成登录，再设置任务的目录和环境。
        (line, format!("exec \"$SHELL\" -lc {}", literal(&cmd)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_posix_task_preserves_literal_arguments_and_aborts_on_invalid_cwd() {
        let mut config = super::super::tests::config();
        config.command = "printf '%s|%s|%s|%s' \"$PATH\" \"$FOO\"".into();
        config.env = vec![
            ("FOO".to_owned(), "it's $HOME".to_owned()),
            ("PATH".to_owned(), "/task-only".to_owned()),
        ];
        config.args = vec!["it's".to_owned(), "$(whoami)".to_owned()];
        let run = |cwd| {
            let (_, cmd) = remote_command(&config, cwd, Host::Unix);
            std::process::Command::new("/bin/sh")
                .args(["-c", &cmd])
                .env("SHELL", "/bin/sh")
                .output()
                .unwrap()
        };
        let success = run("/");
        assert!(success.status.success(), "{success:?}");
        assert_eq!(
            String::from_utf8_lossy(&success.stdout),
            "/task-only|it's $HOME|it's|$(whoami)"
        );
        let missing = run("/inlay-missing-subdir/it's $HOME");
        assert!(!missing.status.success());
        assert!(missing.stdout.is_empty());
    }

    #[test]
    fn windows_login_shells_get_a_single_encoded_script() {
        let config = super::super::tests::config();
        let (_, cmd) = remote_command(&config, "C:/work & files", Host::Windows(Shell::Cmd));
        let (_, ps) = remote_command(&config, "C:/work & files", Host::Windows(Shell::PowerShell));
        assert_eq!(cmd, ps);
        let data = cmd
            .strip_prefix("powershell -NoLogo -NoProfile -EncodedCommand ")
            .unwrap();
        assert!(data.len() > 40 && !data.contains([' ', '&', '"']));
    }
}
