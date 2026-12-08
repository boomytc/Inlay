//! `inlay` 可执行文件的入口，程序的实现在 `inlay-app` 中。

// 不加时 Windows 每次启动 inlay 都会另开一个控制台窗口。
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    inlay_app::run();
}
