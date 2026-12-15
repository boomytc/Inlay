//! 外部程序：获取用户 shell 的环境、带超时和取消地运行程序，以及格式化与修复文档。
//!
//! [`shell`] 提供环境与进程运行，[`mod@format`] 在其上实现格式化工具的自动选择、调用与结果应用；
//! [`latex`] 找 TeX 程序并生成编译命令；[`inlay_platform::host`] 为运行在其他主机上的程序换算路径。

#![cfg_attr(test, allow(clippy::disallowed_methods))]
pub mod format;
pub mod latex;
pub mod proxy;
pub mod shell;
#[cfg(test)]
use inlay_platform::test_util;
use inlay_platform::{background, remote_env, wsl};
