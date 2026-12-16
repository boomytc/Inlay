//! 一次 SSH 命令独占的控制套接字。尚未登记的连接不能被其他窗口或终端复用。
//! 即使部署期间强制结束 OpenSSH，也由命令本身回收自己的套接字。

use std::ffi::OsStr;
use std::process::Command;

/// SSH 登录命令及其私有控制路径。由连接接管，不能把控制路径登记到其他请求。
#[derive(Debug)]
pub struct SshCommand {
    pub(super) command: Command,
    pub(super) control: Option<ControlSocket>,
}

impl From<Command> for SshCommand {
    fn from(command: Command) -> Self {
        Self {
            command,
            control: None,
        }
    }
}

impl std::ops::Deref for SshCommand {
    type Target = Command;
    fn deref(&self) -> &Self::Target {
        &self.command
    }
}

impl SshCommand {
    /// 设定登录助手所需的环境变量。
    pub fn env(&mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> &mut Self {
        self.command.env(key, value);
        self
    }

    pub(super) fn new(mut command: Command, share: bool) -> Self {
        let control = if share { ControlSocket::new() } else { None };
        if let Some(socket) = &control {
            command.args(["-o", "ControlMaster=auto", "-o", "ControlPersist=no", "-o"]);
            command.arg(&socket.option);
        }
        Self { command, control }
    }
}

#[derive(Debug)]
pub(super) struct ControlSocket {
    pub(super) option: String,
    #[cfg(unix)]
    dir: std::path::PathBuf,
    #[cfg(unix)]
    identity: (u64, u64),
}

impl ControlSocket {
    #[cfg(not(unix))]
    fn new() -> Option<Self> {
        None
    }

    #[cfg(unix)]
    fn new() -> Option<Self> {
        let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
        Self::reserve(&home.join(".ssh"))
    }

    #[cfg(unix)]
    fn reserve(parent: &std::path::Path) -> Option<Self> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        use std::sync::atomic::{AtomicU64, Ordering};
        static SERIAL: AtomicU64 = AtomicU64::new(1);
        // 用户自己配置的 ControlPath 不走这里。只认本次排他创建的目录，
        // 不复用同名主机的旧套接字，避免重连或更换身份时继承旧登录。
        let pid = std::process::id();
        for _ in 0..8 {
            let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
            let dir = parent.join(format!("inlay-{pid:x}-{serial:x}"));
            let path = dir.join("c");
            let text = path.to_str()?;
            // 取 macOS 和 Linux 中较小的 sun_path 上限，另留 OpenSSH 临时后缀。
            if !path.is_absolute()
                || text.len() + 17 >= 104
                || text
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, '$' | '"' | '\\'))
            {
                return None;
            }
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
                Ok(()) => {}
            }
            let meta = std::fs::symlink_metadata(&dir)
                .ok()
                .filter(|m| m.is_dir())?;
            return Some(Self {
                option: format!("ControlPath={}", text.replace('%', "%%")),
                dir,
                identity: (meta.dev(), meta.ino()),
            });
        }
        None
    }
}

#[cfg(unix)]
impl Drop for ControlSocket {
    fn drop(&mut self) {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        // 只清理同一私有目录内本次使用的 socket 和 OpenSSH 的临时 socket。
        // 目录已被替换、文件类型不匹配或出现其他内容时，保留原状。
        let Ok(meta) = std::fs::symlink_metadata(&self.dir) else {
            return;
        };
        if !meta.is_dir() || (meta.dev(), meta.ino()) != self.identity {
            return;
        }
        if let Ok(items) = std::fs::read_dir(&self.dir) {
            for entry in items.flatten() {
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|s| s == "c" || s.starts_with("c."))
                    && entry.file_type().is_ok_and(|t| t.is_socket())
                {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        let _ = std::fs::remove_dir(&self.dir);
    }
}

#[cfg(all(unix, test))]
mod tests {
    use super::*;
    use crate::remote::{Abort, ConnectError, Connection, Deploy, Stage};
    use std::os::unix::net::UnixListener;

    #[test]
    fn cancelling_startup_reclaims_only_this_attempts_control_socket() {
        let parent = std::env::temp_dir();
        let socket = ControlSocket::reserve(&parent).unwrap();
        let next = ControlSocket::reserve(&parent).unwrap();
        let lost = socket.dir.clone();
        let survivor = next.dir.clone();
        assert_ne!(socket.option, next.option);
        let listener = UnixListener::bind(lost.join("c")).unwrap();
        let temporary = UnixListener::bind(lost.join("c.temporary")).unwrap();
        let other = UnixListener::bind(survivor.join("c")).unwrap();
        // 重现引导已就绪、登记前取消。子进程被强制结束，不会自行清理套接字。
        let mut command = Command::new("sh");
        command.args(["-c", "echo inlay:ready; exec sleep 10"]);
        let ssh = SshCommand {
            command,
            control: Some(socket),
        };
        let abort = Abort::default();
        let result = Connection::deploy_reporting(ssh, &Deploy::default(), &abort, &|stage| {
            assert_eq!(stage, Stage::Starting);
            abort.abort();
        });
        assert!(matches!(result, Err(ConnectError::Aborted)));
        assert!(!lost.exists());
        assert!(survivor.join("c").exists());
        drop((listener, temporary, other, next));
        assert!(!survivor.exists());
    }

    #[test]
    fn replaced_control_directory_and_foreign_files_are_never_deleted() {
        let socket = ControlSocket::reserve(&std::env::temp_dir()).unwrap();
        let original = socket.dir.clone();
        let moved = original.with_extension("moved");
        std::fs::rename(&original, &moved).unwrap();
        std::fs::create_dir(&original).unwrap();
        let listener = UnixListener::bind(original.join("c")).unwrap();
        drop(socket);
        assert!(original.join("c").exists());
        drop(listener);
        std::fs::remove_file(original.join("c")).unwrap();
        std::fs::remove_dir(original).unwrap();
        std::fs::remove_dir(moved).unwrap();

        let socket = ControlSocket::reserve(&std::env::temp_dir()).unwrap();
        let dir = socket.dir.clone();
        std::fs::write(dir.join("c"), b"foreign").unwrap();
        drop(socket);
        assert_eq!(std::fs::read(dir.join("c")).unwrap(), b"foreign");
        std::fs::remove_file(dir.join("c")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
