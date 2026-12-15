# Inlay 模块与运行成本

## 决策记录

基线为 0.0.056（1cae9b5）。模块身份、激活条件、进程位置和安装方式独立变化。例如终端辅助进程随包提供，在第一次使用时启动。远程服务从安装目录、已验证缓存或发布渠道获取，运行位置取决于目标主机。两者保留独立的通信协议。用户安装的扩展只能贡献数据。

应用负责窗口、输入、系统交互和原生绘制。编辑器拥有原文、事务、撤销和光标。派生结果的有效期取决于使用者及文档版本，阅读器不得以转换后的内容替换源文件。共享服务的一个窗口退出时，只释放该窗口的使用权。

## 从基线迁移的行为清单

| 功能和入口 | 状态和作用域 | 资源与释放条件 | 兼容性检查 |
|---|---|---|---|
| 文件、工作区、编辑与搜索 | 每窗口编辑器、标签、搜索上下文 | 后台读取和搜索任务，切换时丢弃旧结果 | 命令行、未保存备份、最近项目、行号、撤销 |
| 配色、图标、按键、语法 | 用户配置和窗口外观，按语言缓存 | 主题目录通知、首次分词时编译 | 用户覆盖优先、旧主题和快捷键 ID |
| Vim | 用户启用，光标和模式属于文档 | 输入时使用 | 恢复普通输入，标记与历史不丢失 |
| Markdown、公式、Mermaid、DOCX、EPUB | 每个可见窗格的阅读内容 | 后台解析、图片解码、排版，离开释放 | 编辑、目录、分栏、书签与阅读位置 |
| 图片、SVG、表格、PDF | 文档与窗格 | 像素、行列、分页缓存 | 缩放、页码、离屏回收 |
| 格式化、运行配置、TeX | 工作区授权、单个任务 | 外部命令，超时或取消释放 | 工具身份、保存失败、编译定位 |
| Git | 目录与仓库信任指纹 | 扫描、Git 子进程、日志页 | 仓库换根、暂存、提交、变基、凭据 |
| 终端 | 每窗口面板与多个会话 | PTY 进程、子进程、回滚缓存 | 停用、断开和确认退出 |
| 远程 | 连接目标、窗口与会话 | SSH 连接、远端服务、下载缓存 | 断线、取消、重连、本机与远端路径隔离 |
| LSP | 根目录、程序、参数和窗口使用者 | 共享服务、文档同步与诊断 | 拒绝启动、换语言、关闭最后使用者 |
| Notebook | 文档快照和显示偏好 | 单元格索引、可见内容与嵌入图片 | 离线阅读、返回 JSON、编辑和恢复 |

具体命令由命令表统一列举。四个可选模块沿用 git、terminal、remote、lsp 各自的 enabled 字段，缺省关闭。项目授权与用户配置隔离。新增能力必须标明激活原因、资源持有者和最终退出事件。

## 模块依赖和职责

下图只列关键依赖，精确的边由 Cargo 元数据和 [xtask 分层表](../xtask/src/dev.rs) 校验。可以用 `cargo tree -p inlay-editor --edges normal` 检查编辑器的完整依赖树。

```text
inlay
└── inlay-app  原生 UI、用户操作、授权与资源装配
    ├── inlay-host ───────────────────────────── inlay-modules
    ├── inlay-extensions ── inlay-config / inlay-syntax / inlay-modules
    ├── inlay-editor ────── inlay-core / inlay-formats / inlay-language
    ├── inlay-preview ───── inlay-formats / inlay-json / inlay-backend
    ├── inlay-typeset ───── inlay-preview / inlay-syntax
    ├── inlay-git ───────── inlay-tools / inlay-platform / inlay-process
    ├── inlay-lsp ───────── inlay-language / inlay-json / inlay-process
    ├── inlay-pty ───────── inlay-process
    └── inlay-components ── inlay-process / inlay-modules / inlay-version
```

模块的稳定名称、能力上限、开关及依赖见 [catalog](../crates/inlay-modules/src/lib.rs)。身份与位置独立。`inlay.remote` 使用官方的按需制品，`inlay.lsp` 连接用户环境中的程序。两者使用不同的信任流程。安装主题或启用语法不会授予工作区执行权限。

### 新模块模板

1. 从使用者可观察的结果定义请求和返回类型，选择已有领域的 Provider。例如 [Tally](../crates/inlay-preview/examples/tally.rs) 接收有界字节切片，返回可排版的阅读结果。模块内部只处理快照，系统操作留给宿主。
2. 为内置能力在 `catalog!` 注册唯一 ID。填写来源、运行位置、分发途径、激活时机、能力、权限上限、依赖和可选开关。执行 `cargo xtask module check`。扩展 ID 由安装器校验，`inlay` 命名空间保留。
3. 在组装层根据使用者申请实例。UI 线程串行登记，同一宿主、ID 和作用域共用实例。只有首次加入者发起一次性初始化。实际文件、工具运行和网络访问仍需各自的宿主授权。
4. 实例负责释放时，持有 `ModuleHandle`。有实际句柄或取消操作时，把它交给 `owner.own(resource, cleanup)`，将返回值放在控制器内。例如 [终端](../crates/inlay-app/src/app/terminal/helper.rs) 持有客户端，[格式化](../crates/inlay-tools) 由后台任务完成。任务只传票据、输入和结果通道。不要把窗口或持有者传到工作线程。
5. 收到结果时检验当前文档、票据和版本。关闭或替换模块时先停止接收结果，再放弃使用权。并发等待者最后一个退出后取消本代票据。失败调用 `owner.fail(message)`，持有失败记录的能力在明确重试时重新申请。`Host::diagnostics` 按需返回身份、激活条件、作用域、版本、资源数和错误。
6. 为首开、重复激活、失效回调、取消、失败恢复和最后一个使用者离开编写测试。运行 `cargo xtask module test`。纯 Rust 模块增加 `LAYERS` 中必要的最小依赖，禁止通过中间 crate 把可选业务实现带回编辑器。

以下代码展示一个文档使用者及其异步任务的有效期。实际流程见 [预览会话](../crates/inlay-app/src/app/preview.rs) 和 [Notebook 返回路径](../crates/inlay-app/src/app/preview/markdown/notebook.rs)。

```rust
use inlay_host::{Host, ModuleError};
use inlay_modules::{Builtin, Modules, Permission, Scope};

fn check_lifetime(host: &Host, window: u64, doc: u64, revision: u64)
    -> Result<(), ModuleError>
{
    let (owner, first) = host.activate(
        Modules::default(), Builtin::Notebook,
        Scope::Document(window, doc), Permission::Snapshot, false,
    )?;
    if first {
        owner.ready();
    }
    let ticket = owner.ticket(revision);
    assert!(owner.accepts(&ticket, revision));
    assert!(!owner.accepts(&ticket, revision.wrapping_add(1)));
    Ok(())
}
```

### 增加只读预览格式

执行 `cargo run --locked -p inlay-preview --example tally`。示例仅在开发时运行，正式应用没有新增文件关联。将类似的阅读格式接入产品时，在 `inlay-formats` 的文件声明中登记 `ReadingKind` 与持有模块，向 `inlay-preview::reading::Reader` 增加对应转换器。这样可以复用文档身份、阅读布局、文本选择和查找。需要文本模式时使用 `PreviewKind` 的模式声明和偏好键。为操作系统关联、错误回退、远端快照、中文与英文提示各加回归。

笔记本使用当前缓冲区。默认每个文本部分最多展示 200 行或 64 KiB。继续展开会追加相同额度。单个文档最多索引 16,384 个输入与输出，按 2 MiB 内容预算分批展示，超过 256 KiB 的单个 Markdown 单元格按分页原文处理。查找仅覆盖已加载且展开的内容。超过 16 MiB 的文件走大文件源码路径。全应用共享 32 MiB 展示像素及待绘制配额，文件快照、预览布局和临时解码内存单独计算。

### 分发与恢复

- [声明式扩展 v1](../extensions/README.md) 含 JSON Schema、四份样例和离线故障恢复步骤。冷启动装配已启用包，热重载核对索引和资源状态。语法编译延迟到实际使用。
- [官方组件](../crates/inlay-components/README.md) 说明本机助手签名、远端目标、缓存校验和通用握手。组件进程用于回收与故障隔离。外部可执行插件仍需独立的平台隔离设计。
- 配置导入只影响既有配置值。扩展目录、索引和授权独立于导出的配置文件。禁用远端功能会断开应用进程中的所有远端连接。
- 发布前运行 `cargo fmt --all --check`、`cargo xtask test --all`、严格 Clippy、rustdoc、`cargo xtask module check`、`cargo xtask bench 20`、`cargo xtask trend 300 --desktop`。CI 覆盖三种桌面系统，发布验收需额外核对原生安装、升级、便携模式、签名制品和实际目标主机。

## 对照方法

参见[0.0.072 的实测数据、体积评审与待验证平台](module-validation.md)。

1. 使用同一目标、Rust 工具链、发布参数和机器分别构建基线与待测版本。在两个检出目录运行 `cargo xtask bench 20`。保留完整结果，注明显示缩放、机器负载和配置。
   在 macOS 上执行 `cargo xtask module idle <基线检出根目录>`，用同一个普通文件按基线、当前、当前、基线各启动一次。2.5 秒时取线程、直接子进程及网络套接字快照。连续两次超过对照线程数上限、有子进程或网络套接字时返回失败。短暂的网络请求无法靠快照排除，还需审查启动路径与能力权限。
2. 在待测目录运行 `cargo xtask module size <基线检出根目录>`，逐个比较同名发布制品。超过 100 KiB 或 1% 时重新测量并记录原因。跨功能的总差异不能归给单个预览器。
3. 执行 `cargo xtask samples` 生成 log.ipynb、short.ipynb 和 images.ipynb。长输出样本包含 12,000 行日志。对同一文件比较源码和预览的物理内存，另测切换 100 次后是否仍有模块持有资源。物理内存与逻辑资源计数分别记录。
4. 在基准桌面运行 `cargo xtask trend 300 --desktop`。保留环境和时长匹配的统计。其他机器只比较同机历史。现有启动、空载内存、输入和滚动预算由 bench 判定。
5. 修改依赖后检查 `cargo xtask module check`。合入前跑三平台 CI，单列真实 SSH、便携版、升级和离线验证结果。任何未执行的环境都应明确标注。
