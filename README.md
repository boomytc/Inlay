工具链由 `rust-toolchain.toml` 选择。

```bash
# 构建内置终端所需的辅助进程 inlay-pty（直接用 cargo run 启动且需要内置终端时先运行）。
cargo build --release -p inlay-pty
# 日常开发启动 dev 版 Inlay（依赖包默认开启优化，编译快且保留溢出检查与行号回溯）。
cargo run
# 临时关闭 fat LTO 与单单元代码生成来启动 release 版 Inlay（运行接近正式版且编译更快）。
CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 cargo run --release
# 构建并启动完整 release 版 Inlay，恢复上次的编辑现场（含 fat LTO 与 codegen-units = 1，编译较慢）。
cargo run --release
# 启动 release 版 Inlay，打开指定的文件或目录。
cargo run --release -- <路径>

# 格式化工作区中的 Rust 代码。
cargo fmt --all
# 只检查工作区中的 Rust 代码是否符合格式要求，不修改文件。
cargo fmt --all --check
# 用 Clippy 检查工作区的所有构建目标，并将警告视为错误。
cargo clippy --workspace --all-targets --locked -- -D warnings
# 生成工作区的 API 文档，跳过依赖的文档，并将文档警告视为错误。
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked

# 根据相对 HEAD 的改动，只测试受影响的 crate。
cargo xtask test
# 测试工作区的所有 crate。
cargo xtask test --all
# 在受影响的 crate 中按测试名筛选并运行测试。
cargo xtask test -- <测试名>
# 生成测试与性能基准所需的大文件等样本到 target/samples/。
cargo xtask samples
# 构建 release 版并测量启动时间、内存占用和界面响应，核对性能预算。
cargo xtask bench
# 在 macOS 上构建 release 版并打包为临时签名的 target/release/bundle/inlay.app。
cargo xtask app
# 在 macOS 上构建 release 版并打包为 inlay.app 与安装用 .dmg。
cargo xtask dmg
# 构建各架构的远端服务进程到 target/remote-server/（本地打包测试远程连接前运行）。
cargo xtask server
# 根据语言定义重新生成语法元数据。
cargo xtask syntax
# 只检查语法元数据是否需要重新生成，不修改文件。
cargo xtask syntax --check
# 重新生成语法元数据，并同步重写高亮测试快照。
cargo xtask syntax --bless
# 从 UI 图标 SVG 重新生成静态矢量路径。
cargo xtask ui-icons
# 只检查 UI 图标生成文件是否需要重新生成，不修改文件。
cargo xtask ui-icons --check
# 生成图标验收页，在 1×、2× 深浅主题下渲染常用图标状态和全部 UI SVG（默认输出到 target/ui-icons-preview.html）。
# 截图保存在预览页同名的 .assets 目录中。
cargo xtask ui-icons --preview
# 使用本机 Vim 9.1 录制 Vim 兼容对照用例。
cargo xtask vim-fixtures
# 使用本机 Vim 9.1 校验已录制的 Vim 兼容对照用例，不写入文件。
cargo xtask vim-fixtures --check
# 在 macOS 上清理 target/debug/deps 中未被可执行文件引用的 .rcgu.o 文件。
cargo xtask tidy
```

`cargo xtask test` 只在 macOS 和 Linux 上可用。Windows 上测整个工作区：

```powershell
# 按 Cargo.lock 测试整个工作区，某个测试目标失败后仍继续运行其余目标。
cargo test --workspace --locked --no-fail-fast
```
