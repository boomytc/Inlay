工具链由 `rust-toolchain.toml` 选择。

```bash
# 构建并启动 release 版 Inlay，恢复上次的编辑现场。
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
# 构建 release 版并测量启动时间、内存占用和界面响应，核对性能预算。
cargo xtask bench
# 根据语言定义重新生成语法元数据。
cargo xtask syntax
# 只检查语法元数据是否需要重新生成，不修改文件。
cargo xtask syntax --check
# 在 macOS 上清理 target/debug/deps 中未被可执行文件引用的 .rcgu.o 文件。
cargo xtask tidy
```

`cargo xtask test` 只在 macOS 和 Linux 上可用。Windows 上测整个工作区：

```powershell
# 按 Cargo.lock 测试整个工作区，某个测试目标失败后仍继续运行其余目标。
cargo test --workspace --locked --no-fail-fast
```
