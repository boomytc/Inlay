//! 两个构建入口共用的目录和子进程操作。

use std::path::{Path, PathBuf};
use std::process::Command;

/// 返回 workspace 根目录。
pub(crate) fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask 在 workspace 根目录下")
        .to_path_buf()
}

/// 执行命令并等待进程结束。
///
/// # Errors
///
/// 命令无法启动或退出状态非零时返回错误描述。
pub(crate) fn run(command: &mut Command) -> Result<(), String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .map_err(|e| format!("无法运行 {name}：{e}"))?;
    if !status.success() {
        return Err(format!("{name} 失败（{status}）"));
    }
    Ok(())
}
