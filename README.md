# Inlay

[产品官网与下载](https://amazingboom.app/inlay) · [GitHub Releases](https://github.com/boomytc/Inlay/releases) · [问题反馈](https://github.com/boomytc/Inlay/issues) · [English Notes](https://amazingboom.app/inlay/?lang=en)

Inlay 是一款使用 Rust 与原生 GPU 渲染（`cpui-render`）构建的跨平台桌面工作区，适用于日常编程、技术写作、文档阅读与远程开发，支持 **macOS**、**Windows** 与 **Linux**。

## 下载安装

推荐前往 [Inlay 下载中心（amazingboom.app/inlay）](https://amazingboom.app/inlay/#downloads) 获取对应系统的安装包，或从 [GitHub Releases](https://github.com/boomytc/Inlay/releases) 下载：

- **macOS**：`Inlay-<version>-macos-arm64.dmg`（Apple Silicon）、`Inlay-<version>-macos-x64.dmg`（Intel），内置 Sparkle 自动更新。
- **Windows**：`Inlay-<version>-windows-x64-setup.exe` / `.msi` / `-portable.zip`（同时提供 `windows-arm64` 构建）。
- **Linux**：`AppImage`、`.deb`、`.rpm` 与 Arch `.pkg.tar.zst`（支持 `x86_64` 与 `arm64`）。

> 提示：Inlay 安装包与更新清单均附带 Ed25519 签名验证，托管于 `dl.amazingboom.app/inlay`。

## 主要特性

- **原生编辑体验**：Rust 文本引擎配合 GPU 绘制，内置多光标、正则查找替换、大纲导航与 Vim 键位模式。
- **语言服务与配置迁移**：支持本地 LSP（诊断、补全、跳转定义、重命名与 Inlay Hints）、保存时格式化，并支持导入 VS Code 配色与快捷键方案。
- **Markdown 与多格式预览**：支持分栏实时预览 Markdown（含公式、Mermaid 图表、`/` 斜杠命令与专注打字机模式）、LaTeX 编译预览，以及内置查看 PDF、EPUB、DOCX、XLSX/CSV、SVG、常见图片与音视频（Linux 上通过系统 GStreamer 播放，并可按需下载内置 FFmpeg）。
- **Git 工作流与集成终端**：内置暂存区、分支与 Worktree、储藏管理、行末 Blame、内联与并排差异对比；集成伪终端（`inlay-pty`）支持底部/右侧停靠、Shell 集成命令分块及 Windows ConPTY / WSL 目录。
- **SSH 远程与模块化开关**：支持连接 SSH 远程主机打开远端目录；可在设置中按需关闭 Git、终端、远程或语言服务模块；内置 16 套「晴昼 / 宣纸 / 夜航 / 远山」浅深色主题与简体中文 / English 界面。

## 开源协议

本项目基于 [GPL-3.0-or-later](LICENSE) 开源许可发布。

---

<details>
<summary>开发者：从源码构建与常用检查命令</summary>

需要对应 `rust-toolchain.toml` 指定的 Rust 工具链；使用 GitHub Releases 或官网分发的用户无需在本地运行以下打包命令。

### 日常运行与验证

```sh
# 运行桌面应用
cargo run

# 工作区测试与文件大小/依赖分层检查
cargo xtask test
cargo xtask tidy

# 或分步执行工作区校验
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
```

Windows 上通过 Git Shell / PowerShell 跑完整测试时，注意项目文件使用 LF 行尾；如需避免行尾转换干扰对比，可将 `core.autocrlf` 设为 `false`。

### 本地打包与应用构建

```sh
# 构建本地桌面应用包
cargo xtask app

# 构建远端 SSH 服务二进制（用于远程连接功能）
cargo xtask server
```

网页静态站点源码位于 `site/`（发布至 `amazingboom.app`），分发网关与 R2 上传脚本位于 `release/infra/`。

</details>
