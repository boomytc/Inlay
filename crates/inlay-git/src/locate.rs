//! 查找本机的 `git` 程序：在 `PATH` 里找，或使用设置的程序（`git.path`）。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use super::{CREDENTIAL_HELPER_ARG, Git, PROBE_TIMEOUT, Unavailable};
use inlay_process::command::{self as process, Cancel};
use inlay_tools::shell::Shell;

impl Git {
    /// 在用户 shell 的 `PATH` 里找 `git`，确认它能用。
    ///
    /// 第一次调用要等取到环境。
    ///
    /// # Errors
    ///
    /// 找不到，或者 macOS 上找到的是没装开发者工具时的占位程序，返回 [`Unavailable`]。
    pub fn find(shell: &Shell) -> Result<Git, Unavailable> {
        Git::find_with(shell, None)
    }

    /// 同 [`Git::find`]，`program` 是设置的 `git` 程序（`git.path`）：完整路径，或在 `PATH` 里
    /// 查找的程序名；为 `None` 或空白时在 `PATH` 里找 `git`。
    ///
    /// 设置的程序只用于本机的仓库：发行版、远端主机上的仓库使用各自系统中的 `git`。
    ///
    /// # Errors
    ///
    /// 同 [`Git::find`]；设置的程序不存在或不能运行时返回 [`Unavailable::NotFound`]。
    pub fn find_with(shell: &Shell, program: Option<&str>) -> Result<Git, Unavailable> {
        let custom = program.map(str::trim).filter(|text| !text.is_empty());
        let found = match custom {
            Some(text) => {
                let found = locate_program(shell, text);
                Some(found.ok_or_else(|| Unavailable::NotFound(text.to_owned()))?)
            }
            None => shell.find("git"),
        };
        let local = found.is_some();
        // 仅在 WSL 中安装了 `git` 时仍然可用：发行版中的仓库使用发行版内的 `git`（`Git::at`）。
        let mut program = found
            .or_else(|| crate::wsl::available().then(|| PathBuf::from("git.exe")))
            .ok_or(Unavailable::NotInstalled)?;
        if cfg!(target_os = "macos") && program == Path::new("/usr/bin/git") {
            program = developer_tools_git().ok_or(Unavailable::NoDeveloperTools)?;
        }
        let msys = cfg!(windows) && super::msys::linked(&program);
        Ok(Git {
            index_file: None,
            program,
            msys,
            local,
            shell: shell.clone(),
            trust: Arc::default(),
            askpass: None,
            cancel: Cancel::default(),
        })
    }
}

/// 查找设置的 `git` 程序 `text`：含路径分隔符时是文件的路径（开头的 `~/` 指用户的主目录），
/// 否则是在 `PATH` 里查找的程序名。文件不存在时返回 `None`。
fn locate_program(shell: &Shell, text: &str) -> Option<PathBuf> {
    if !text.contains(['/', '\\']) {
        return shell.find(text);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let path = match (text.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(text),
    };
    inlay_backend::fs::is_file(&path).then_some(path)
}

/// macOS 上已安装命令行开发者工具时返回其中的 `git` 路径，否则返回 `None`。
///
/// 直接调用开发者工具目录内的程序，跳过 `/usr/bin/git` 占位入口每次启动时的转发开销。
fn developer_tools_git() -> Option<PathBuf> {
    static CACHED: Mutex<Option<PathBuf>> = Mutex::new(None);
    if let Some(path) = CACHED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return Some(path);
    }
    let mut command = Command::new("/usr/bin/xcode-select");
    command.arg("-p").stderr(Stdio::null());
    let output = process::run(&mut command, Vec::new(), PROBE_TIMEOUT, &Cancel::default()).ok()?;
    if !output.status.success() {
        return None;
    }
    let dir = String::from_utf8_lossy(&output.stdout);
    let direct = Path::new(dir.trim()).join("usr/bin/git");
    let resolved = if inlay_backend::fs::is_file(&direct) {
        direct
    } else {
        PathBuf::from("/usr/bin/git")
    };
    *CACHED.lock().unwrap_or_else(PoisonError::into_inner) = Some(resolved.clone());
    Some(resolved)
}

/// 仓库 `root` 的 `git` 是否在本机运行：远端主机和 WSL 发行版中的仓库使用各自系统中的 `git`。
pub fn runs_here(root: &Path) -> bool {
    !inlay_backend::is_remote(root) && crate::wsl::locate_here(root).is_none()
}

/// 仓库 `root` 是否可以复用本机凭据存储：本机与 WSL 发行版均在本机运行，可以安全复用；
/// 远端 SSH 主机不自动下发本机凭据。
pub fn shares_local_credentials(root: &Path) -> bool {
    !inlay_backend::is_remote(root)
}

/// WSL 场景下用于向发行版内的 shell 传递凭据助手程序路径的环境变量。
pub(super) const WSL_HELPER_ENV: &str = "INLAY_CREDENTIAL_HELPER";

/// 把 `program` 配置为 `command` 的凭据助手：
/// - 通用项排在用户配置的助手之后，不影响未纳管主机；
/// - `priority_origins` 中的主机（已在 Inlay 中显式登录或绑定账号）先清空该主机继承的助手再挂上
///   `program`，实现按主机精准接管。
///
/// 通过 `git -c` 参数注入而非 `GIT_CONFIG_*` 环境变量：Windows `wsl.exe` 不会向 Linux 传播空值
/// 环境变量（会导致 `missing config value`），且 `-c` 会由 `git` 经 `GIT_CONFIG_PARAMETERS`
/// 自动传递给子进程。
pub(super) fn add_credential_helper(
    command: &mut Command,
    program: &Path,
    priority_origins: &[String],
    wsl: bool,
) {
    let helper = if wsl {
        command.env(WSL_HELPER_ENV, program);
        format!(r#"!"${WSL_HELPER_ENV}" {CREDENTIAL_HELPER_ARG}"#)
    } else {
        credential_helper_value(&program.to_string_lossy())
    };
    command.arg("-c").arg(format!("credential.helper={helper}"));
    for origin in priority_origins {
        let origin = origin.trim().trim_end_matches('/');
        if origin.is_empty() || origin.contains(['\r', '\n', '=']) {
            continue;
        }
        let key = format!("credential.{origin}.helper");
        command.arg("-c").arg(format!("{key}="));
        command.arg("-c").arg(format!("{key}={helper}"));
    }
}

/// 返回 `credential.helper` 的取值：以 `!` 开头，`git` 交给 shell 执行并在末尾追加动作。
///
/// 路径放在单引号中，其中的单引号写作 `'\''`；反斜杠换成斜杠，Git for Windows 的 shell 两种
/// 写法都接受。
pub(super) fn credential_helper_value(program: &str) -> String {
    let program = program.replace('\\', "/").replace('\'', r"'\''");
    format!("!'{program}' {CREDENTIAL_HELPER_ARG}")
}
