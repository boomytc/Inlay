<div align="center">

<a href="https://amazingboom.app/inlay">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/icon-dark-256.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/icon-light-256.png">
    <img src="assets/readme/icon-light-256.png" alt="Inlay" width="88" height="88">
  </picture>
</a>

# Inlay

**纸墨之间，代码与文档同席。**

基于 Rust 与自研绘制层（`cpui-render`）构建的跨平台原生桌面工作区，不依赖浏览器运行时。<br>
适用于日常编程、技术写作、多格式文档阅读与 SSH 远程开发。

<p>
  <a href="https://github.com/boomytc/Inlay/releases"><img src="https://img.shields.io/github/v/release/boomytc/Inlay?style=flat-square&color=a4372b&label=Release&labelColor=241d17" alt="Latest Release"></a>
  <a href="https://github.com/boomytc/Inlay/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/boomytc/Inlay/ci.yml?branch=main&style=flat-square&label=CI&labelColor=241d17" alt="CI Status"></a>
  <img src="https://img.shields.io/badge/macOS%20%7C%20Windows%20%7C%20Linux-595046?style=flat-square&label=Platforms&labelColor=241d17" alt="Platforms">
  <a href="LICENSE"><img src="https://img.shields.io/badge/GPL--3.0--or--later-595046?style=flat-square&label=License&labelColor=241d17" alt="GPL-3.0-or-later"></a>
</p>

<p>
  <a href="https://amazingboom.app/inlay">产品官网</a> ·
  <a href="#实机预览">实机预览</a> ·
  <a href="#为什么选择-inlay">产品优势</a> ·
  <a href="#核心能力">核心能力</a> ·
  <a href="#下载安装">下载安装</a> ·
  <a href="https://amazingboom.app/inlay/#changelog">更新日志</a> ·
  <a href="https://github.com/boomytc/Inlay/issues">问题反馈</a> ·
  <a href="README.en.md">English</a>
</p>

</div>

---

## 实机预览

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/shot-markdown-dark.webp">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/shot-markdown-light.webp">
    <img src="assets/readme/shot-markdown-light.webp" alt="Inlay 原生 Markdown 与数学公式排版预览" width="100%">
  </picture>
</p>

<table>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/readme/shot-diff-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="assets/readme/shot-diff-light.webp">
        <img src="assets/readme/shot-diff-light.webp" alt="Inlay 弧线并排差异与分块暂存">
      </picture>
      <br>
      <sub>弧线并排差异对比与分块勾选暂存</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/readme/shot-terminal-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="assets/readme/shot-terminal-light.webp">
        <img src="assets/readme/shot-terminal-light.webp" alt="Inlay 集成命令分块终端">
      </picture>
      <br>
      <sub>集成伪终端（inlay-pty）命令分块与长输出折叠</sub>
    </td>
  </tr>
</table>

---

## 为什么选择 Inlay

- **原生轻快，告别浏览器套壳**：从文本引擎（`ropey`）、词法高亮、TeX/Markdown 排版到自研绘制层（`cpui-render`）全链路以 Rust 构建，无 Electron 或 WebView 运行时负担；安装包约 20 MB，冷启动与大文件滚动始终顺滑。
- **代码、写作与多格式阅读合一**：无需在 IDE、Markdown 写作工具与文档阅读器之间反复切换；同一工作区内同时承接代码编辑、公式图表排版、LaTeX 编译，以及 PDF、EPUB、DOCX、XLSX/CSV 原生阅览。
- **模块化自由裁减**：需要工程能力时全套件随时待命；只想专注写作或阅读时，可在设置中直接关闭 Git、终端、SSH 远程或语言服务，不背负多余的后台进程与视觉干扰。
- **平滑迁移与柔和观感**：支持导入现有 VS Code 配色与快捷键方案，内置 16 套「宣纸 / 晴昼 / 夜航 / 远山」低疲劳浅深主题与中英双语界面，开箱即顺手。
- **开源透明，签名验证分发**：基于 `GPL-3.0-or-later` 开源发布，所有桌面安装包与更新清单均经 Ed25519 密钥验签，不绑定云端账号。

---

## 核心能力

<table>
  <tr>
    <td width="50%" valign="top">
      <strong>原生编辑与语言智能</strong><br><br>
      Rust 文本引擎配合 <code>cpui-render</code> 原生绘制，内置 Vim 键位模式、多光标、正则查找替换与大纲导航；接入本地 LSP 提供诊断、补全、跳转定义、重命名、保存格式化与 Inlay Hints，并支持导入 VS Code 配色与快捷键方案。
    </td>
    <td width="50%" valign="top">
      <strong>Markdown 排版与多格式阅读</strong><br><br>
      分栏实时预览 Markdown（含 TeX 数学公式、Mermaid 图表、<code>/</code> 斜杠命令与专注打字机模式）及 LaTeX 编译预览；内置原生标签页直接翻阅 PDF、EPUB、DOCX、XLSX/CSV、SVG、图片。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>内置 Git 与集成终端</strong><br><br>
      内置暂存区、分支与 Worktree、储藏管理、行末 Blame 及内联/并排差异对比；集成伪终端（<code>inlay-pty</code>）支持底部/右侧停靠、Shell 命令分块耗时记录、Windows ConPTY / WSL 目录与 Python 环境识别。
    </td>
    <td width="50%" valign="top">
      <strong>SSH 远程与模块化裁减</strong><br><br>
      通过 SSH 连接远端主机并按需拉起轻量服务进程（<code>inlay-server</code>）；可在设置中随时关闭 Git、终端、远程或语言服务回归纯写作视图；内置 16 套「宣纸 / 晴昼 / 夜航 / 远山」浅深主题与简体中文 / English 双语界面。
    </td>
  </tr>
</table>

---

### Notebook 与本地扩展

打开 `.ipynb` 默认进入只读预览，点标签栏中的 JSON 可以直接编辑同一份源文件。再次切回预览会读取未保存的修改。个人打开方式会被记住。阅读时只使用内嵌内容，无需 Python。执行代码请用默认应用打开，先保存希望外部应用读取的修改。

进入「设置 → 模块 → 扩展管理」，选择含 `manifest.json` 的本地文件夹，检查贡献和冲突后启用。支持离线管理主题、文件图标、语法和快捷键。[四份可安装示例与规范](extensions/README.md) · [模块开发与验收](docs/modules.md)

### 跨文件导航与问题定位

在快速打开里输入 `#` 搜索工作区符号，例如 `#compare git`。名称、目录或容器名可以用空格分开。上下键预览声明，回车跳转，Esc 取消。`@` 仍只列当前文档。索引沿用文件表和大纲规则，优先读取未保存文本，支持每份不超过 1 MiB 的 UTF-8 文本，最多收录 20 万个符号，每次列出前 200 个匹配。

编辑区右键「代码导航」可预览定义和引用。语言服务器支持时还能转到实现、类型定义，查看直接调用者、被调用函数、父类型和子类型。进入结果后可继续查看下一层。

命令面板的「显示问题面板」汇总语言服务诊断、能识别位置的终端报错、Markdown 链接检查和 LaTeX 编译结果。按路径或关键字、级别、来源筛选，用箭头跨文件定位。重新运行同目录的同一任务会替换它的结果。终端需要命令分块支持，长输出只分析前 2 万行和 2 MiB 以内的内容，原始输出仍可在终端查看。

### 项目设置、运行与测试

本地项目的 `.inlay-project` 可在 `folders` 同级添加 `"settings": {"files": {"insertFinalNewline": true}, "format": {"onSave": false}}`。开关和各语言工具优先使用文件所属目录的 `.inlay/config.json`，其次是项目文件，再沿用用户设置。排除规则合并。保存整理仍遵守文件适用的 EditorConfig 规则。设置页会标注项目覆盖的开关及来源。

启用终端模块后，执行「显示测试资源管理器」查找本地 Rust、Go 和 Python 测试。可从行号旁的三角形运行单例，或按文件、模块、筛选结果运行。失败后选「重跑失败项」。扫描只读文件，运行前先保存测试文件并确认选择。识别依赖常见的 Cargo 模块布局、Go 测试函数和 pytest 命名约定，动态生成或自定义布局的测试可能需要直接运行项目命令。

本机和 SSH 项目都可以从终端的运行菜单选择项目命令。将下面的示例保存为 `.inlay/run.json` 后，运行 `verify` 会先检查格式，再并行运行 lint 与单元测试，最后构建。任一步失败会停止同阶段其他任务并取消后续阶段。步骤只引用同文件中的普通命令。SSH 任务每次运行前核对目标主机、目录和命令，断线后需要手动重新运行。

```json
{
  "configurations": [
    {"name": "verify", "steps": ["format", ["lint", "unit"], "build"]},
    {"name": "format", "command": "cargo fmt --all --check"},
    {"name": "lint", "command": "cargo clippy", "args": ["--workspace"]},
    {"name": "unit", "command": "cargo test", "env": {"RUST_BACKTRACE": "1"}},
    {"name": "build", "command": "cargo build", "cwd": "."}
  ]
}
```

测试列表会保留上次结果。修改同一工作区目录里的源码或常见构建配置后，已有结果会标为「已过期」。命令面板的「重跑上次测试」按上次确认的用例集合重跑，不受当前筛选影响。提交涉及有过期、运行中或失败结果的目录时会提示核对。已跑过测试的目录中，源码只暂存了部分修改，或提交前整理改写了源码时，也会提醒核对。标记依据当前窗口的文件变更通知、保存和未保存文档，不能证明整个项目或暂存区已经通过测试。

用「复制失败报告…」选择近期失败的命令，可先预览再复制 Markdown。报告包括目录、命令、退出码、诊断位置与有限的日志片段。环境配置不会附在报告里。命令和日志仍可能包含敏感信息，请先检查。

### 开发服务和工作树环境

用「显示服务与端口」查看终端里出现的本机和 SSH 回环地址、转发远端端口、复制地址、跳到终端，或停止和重启受管理的服务。列表只保留协议、回环主机和端口，不保留网址中的路径和查询参数。终端里出现过的地址不表示服务仍在运行。工作树创建时可选择使用哪些 `git.worktreeCopy` 规则复制被忽略的文件，选择前请核对密钥和本地配置。打开新工作树后，用「初始化工作树环境」选择项目里的初始化任务和启动任务，确认后执行。

下面的 `.inlay/run.json` 会并行启动前后端，等两个回环 TCP 端口均可连接后才运行集成测试。端口连通只代表已监听。端口预先被占用、任务失败或等待超时会取消后续阶段。普通测试收尾时停止这一组服务。若最后阶段启动了需要常驻的服务，使用服务菜单停止任务组。

```json
{
  "configurations": [
    {"name": "verify-web", "steps": [["api", "web"], "integration"]},
    {"name": "api", "command": "npm run api", "readyPort": 8080},
    {"name": "web", "command": "npm run dev", "readyPort": 5173, "readyTimeoutMs": 60000},
    {"name": "integration", "command": "npm run test:integration"}
  ]
}
```

`readyPort` 用于组合任务，`readyTimeoutMs` 默认 30000，允许 1 到 600000 毫秒。

### 审阅 Git 更改

首次打开本地仓库时，可在空白编辑区选择「启用 Git 并审阅更改」。这个选择适用于所有项目。有改动时直接进入连续差异视图，也可以随时在命令面板执行「Git：显示未提交的更改」。查找默认覆盖新增和删除的行，点击工具栏中的查找范围可切换到修改前、修改后或两侧全文。

点击段头的「标为已阅」，用「下一处未阅」继续。进度按可比较的段统计，无法比较的内容另计。部分暂存的文件需要分别审阅已暂存和未暂存的改动。整份暂存或撤回后，如果比较两侧的内容没变，已阅标记会保留。标记已阅不改变暂存区。退出时若正在查看未提交的更改，重新打开同一工作区后会尝试恢复阅读位置，内容有变化的段会提示「需重看」。改名文件按整项暂存或撤回。

从「审阅当前分支」选好基准后，点「连续审阅」。所有段都标为已阅后，目标分支新增提交时可选「上轮之后」查看增量。分支、提交和工作区的审阅进度与批注共用最近 16 组本地明文记录。文件权限和 Git 对象变化也会影响已阅标记，升级后可能需要重新核对。工作树菜单可以分开审阅其他工作树的提交和未提交更改。

在连续差异里选中代码后添加行批注。同一文件可有多条批注，标记为待修改、疑问、建议或已解决。打开「审阅批注」逐项定位、检查内容是否已变化，或勾选后复制为 Markdown。批注只保存在本机，不会自动发送。

从工作树菜单选「分析工作树改动重叠…」，选择 2 至 6 个工作树，按共同基线查看已提交的独有修改、同文件不同区段和重叠区段。重叠只提示需要核对的位置。审阅另一工作树的本地分支并全部标为已阅后，可单独确认「合入已审阅版本」。源分支前进时可以看增量或只合入旧提交。目标分支变化时请重新比较。合入可能覆盖本地忽略文件时，先移走这些文件再重试。

在 Git 菜单或命令面板打开「GitHub：拉取请求、检查和发布」。只读查询 github.com 上的开放 PR、当前提交的检查和工作流、近期发布。进入 PR 后会按该 PR 的提交显示检查和审阅记录。列表只加载第一页。旧提交、已被取代或无法确认是最新决定的审阅会标为历史记录。选择一项检查查看摘要和注解，或前往 GitHub 阅读完整日志。手动刷新更新结果。私有仓库需先在 Inlay 登录有权限的账号。

### 与外部工具协作

在文件树中选择文件或目录，右键「复制为提示词」即可将内容整理为 Markdown。可直接粘贴到自行选择的工具中，也可在集成终端中运行外部工具。复制不会请求模型。剪贴板内容可能包含敏感信息，粘贴前请检查。

文本编辑区的「复制选区为提示词」只收录非空选区，按文档顺序附上相对路径和行号。包含 Markdown 标头在内最多 1 MiB，超限时保留原剪贴板。

在命令面板执行「Git：复制待提交的更改为提示词」，或在提交视图打开「⋯ → 更改」。提交和复制都以 Git 暂存区为准。点击文件旁的加号或勾选差异中的块、行即可暂存。暂存区为空时，点击「暂存全部并提交」或在提交信息框按 ⌘↩（Windows、Linux 为 Ctrl+Enter），确认后会暂存并提交当前仓库所有已保存的更改，包括未跟踪文件。已有暂存内容时只提交暂存区。默认只处理当前仓库，开启「显示全部仓库」会一并处理其他可提交仓库的暂存内容。「提交并推送」和「提交并同步」仅处理本次提交涉及的仓库，请先核对确认框中的仓库、分支和文件数。合并差异支持审阅与暂存，编辑时打开单个文件的差异。修改上次提交时只复制本次增量。复制不写入 Git 索引，也不更改提交草稿。

输出为供阅读的 Markdown 差异，最多 64 个文件，每个文件最多 16 KiB，正文总计最多 64 KiB。超出时会标明省略，不能直接作为补丁应用。

从 0.0.044 起，Inlay 移除内置模型调用。旧设置在加载时忽略，下次保存设置时移除。导入、导出和便携版迁入都会过滤旧字段，含旧字段或重复键的副本会重新排版并丢弃注释。旧快捷键不会重新分配。

升级后如需清理凭据，请检查 `config.json`、本机原文备份 `config.json.bak` 和过往导出文件。配置目录为 macOS 的 `~/Library/Application Support/inlay/`、Linux 的 `$XDG_CONFIG_HOME/inlay/`（默认 `~/.config/inlay/`）、Windows 的 `%APPDATA%\inlay\` 或便携版程序旁的 `data/`。

### Markdown 写作

Markdown 预览默认显示网络图片的替代文字。在设置中打开「网络图片」（`markdown.remoteImages`）后，才会下载或显示已缓存的网络图片。关闭此项会取消各窗格正在下载的图片。已有的显式设置会保留。Notebook 始终只显示内嵌图片。

在命令面板运行「检查工作区 Markdown 链接」，核对项目中文件、图片、维基链接和标题锚点。选择结果可跳到引用处。检查遵守工作区忽略规则，使用未保存的文档内容，不请求外部网址。只核对索引内文档的锚点，结果不完整时会提示。

「Markdown 跳转到标题」列出各级标题。「Markdown 上移章节」和「Markdown 下移章节」会连同子章节一起移动，可一次撤销。状态栏显示全文阅读时间，「Markdown 写作统计与阅读时间」可查看选区和全文统计。按每分钟 250 字估算，中文按字、英文按词计。

在本地文件树移动或重命名文件后，若发现可更新的引用，可预览并选择应用。支持索引内的 Markdown 相对链接、图片和可确定目标的单行 JavaScript / TypeScript 静态相对导入。当前项目已连接的语言服务器若声明了匹配的文件改名能力，Inlay 会在移动前请求引用修改并在移动成功后提供审阅。引用修改进入编辑缓冲区，保存才写盘。「撤销上次批量修改」撤销引用编辑，文件移动单独处理。

### 批量修改

从搜索结果的目录或文件行执行替换时，先核对范围、匹配数和直接写盘的文件数。替换框留空表示删除匹配内容。

全局替换时选择「审阅并选择」，或跨文件重命名后，在「审阅批量修改」标签页点击文件名切换差异，勾选框决定应用范围。关闭标签后可运行「审阅批量修改」继续。应用时只修改编辑器中的文档，随后可保存或执行「撤销上次批量修改」。文档关闭或另有修改后会拒绝整批撤销。全局替换审阅的文本与改动合计上限为 64 MiB。选择「直接替换」会写入未打开的文件，无法整批撤销。

大于 16 MiB 的文件按行查找。查询可能跨行时，搜索范围提示会注明限制。悬停查看受限文件，点击提示可进入排除框。结果不完整时不能替换，请先缩小搜索范围或调整查询。

### 工作区检查点与外部修改

运行「工作区检查点」，为当前工作区保存带名称的本地文本快照，包含已打开的未保存修改。任选两份检查点只读比较，或与当前工作区比较，按文件和差异块选择恢复。恢复前自动备份。文本修改进入编辑器，可撤销，保存才写盘。新建、移除或改名需要先关闭相关文件，确认后直接更改磁盘路径。恢复不更改 Git 暂存区。单次最多恢复 256 个文件。比较时单文件最多 10 万行，审阅列表最多 10 万项。内容相同且一一对应的路径变化会显示为改名。跨文件的路径操作可能只完成一部分，若中途失败，请核对恢复前的自动备份。

检查点只覆盖本地索引中的 UTF-8 文本，跳过常见敏感路径、符号链接和过大文件。单文件上限 2 MiB，每份最多 20,000 个文件、64 MiB，每个工作区保留最近 12 份，全库上限 512 MiB。检查点以明文存储，无法识别所有秘密。可用下文的本地历史开关停用。

未保存文件同时被外部程序修改时，在冲突卡片点「合并」。有共同基线且每份不超过 2 MiB、10 万行的普通文本可预览自动合并的非重叠改动，逐块选择保留本地、磁盘或两侧内容。应用后可继续编辑再保存。无法可靠合并时仍可比较两份文件。

### 本地历史

通过命令面板的「本地历史」比较两个保存版本，或与当前文档比较并逐块恢复。整篇恢复进入编辑器，可撤销，保存后才写回原文件。

默认在状态文件旁的 `history/` 中以明文保存本机文本快照（单份不超过 2 MiB）。保存或查看历史时清理 30 天前的版本，每个文件最多 30 份，全库最多 128 MiB 或 4096 份。远端文件不记录。处理敏感文档时可在启动前设置环境变量 `INLAY_DISABLE_LOCAL_HISTORY=1` 停用，已有快照可在退出后从该目录删除。

## 下载安装

推荐前往 [Inlay 下载中心（amazingboom.app/inlay）](https://amazingboom.app/inlay/#downloads) 自动匹配当前系统下载，也可直接从 [GitHub Releases](https://github.com/boomytc/Inlay/releases) 获取安装包：

| 平台 | 安装包格式 | 更新方式 | 说明 |
| :--- | :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `Inlay-<version>-macos-arm64.dmg` | 内置 Sparkle 自动更新 | 适用于 M1 / M2 / M3 / M4 |
| **macOS (Intel)** | `Inlay-<version>-macos-x64.dmg` | 内置 Sparkle 自动更新 | 适用于 x86_64 机型 |
| **Windows (x64)** | `Inlay-<version>-windows-x64-setup.exe` | 应用内签名验证自动更新 | 终端需 Windows 10 1809+（ConPTY） |
| **Linux (x86_64)** | `Inlay-<version>-linux-x64.AppImage` | 应用内签名验证自动更新 | 单文件便携运行，支持 Wayland / X11 |
| **Linux (Ubuntu / Debian)** | `Inlay-<version>-linux-x64.deb` | 系统包管理更新 | 原生 Wayland / X11 支持 |

> [!NOTE]
> GitHub Releases 仅镜像桌面安装包。更新清单、签名与按需下载的远程服务由 `dl.amazingboom.app/inlay` 分发。macOS、Windows 和 AppImage 的更新包签名随各自的更新清单提供。

### Debian 安装包验签

从 0.0.042 起，官网 Linux 下载区提供独立的 [.deb 签名](https://dl.amazingboom.app/inlay/stable/Inlay-0.0.042-linux-x64.deb.sig)。将安装包放在可信的源码检出根目录，使用仓库中的 [Ed25519 公钥](release/common/update-public.pem) 和 OpenSSL 3 验签。其他版本请替换文件名。仅在命令成功后安装。

```sh
deb=Inlay-0.0.042-linux-x64.deb
curl -fSLO "https://dl.amazingboom.app/inlay/stable/$deb.sig"
openssl pkeyutl -verify -pubin -inkey release/common/update-public.pem -rawin -in "$deb" -sigfile "$deb.sig"
```

> [!TIP]
> - **macOS**：首次打开如遇访达提示，可在「系统设置 -> 隐私与安全性」中点击「仍要打开」。

---

## 开源协议

本项目基于 [GPL-3.0-or-later](LICENSE) 开源许可发布。

---

<details>
<summary><strong>开发者：仓库结构、源码构建与校验命令</strong></summary>

需要对应 [rust-toolchain.toml](rust-toolchain.toml) 指定的 Rust 工具链；直接安装使用的用户无需执行以下命令。

### 日常运行与验证

```sh
# 运行桌面应用
cargo run

# 工作区测试与文件大小 / 依赖分层检查
cargo xtask test
cargo xtask tidy

# 或分步执行完整校验
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
```

> Windows 上通过 Git Bash / PowerShell 运行完整测试时，项目统一使用 LF 行尾，建议设置 `git config --global core.autocrlf false` 以避免行尾转换干扰。

### 性能趋势

`cargo xtask trend 300` 在离屏窗口建立 5,000 个文件的工程，执行搜索、打开 64 个标签并持续 300 秒切换、编辑、绘制与撤销。Unix 上还通过进程内连接模拟 250 ms 的往返延迟。加 `--desktop` 可在图形会话中运行发布版启动、滚动、输入和内存预算检查。离屏数据使用测试构建，只与相同环境和时长的记录比较。

结果追加到 `target/performance/trend.tsv`，最近一次与前一次的差异在 `summary.md`。GitHub Actions 每周和手动运行固定版本的三平台任务，保留结果附件。托管机器硬件可能变化，建议在同一台电脑复测可疑退化。

### 本地打包与远端服务构建

```sh
# 构建本地桌面应用包
cargo xtask app

# 构建远端 SSH 服务二进制（用于远程目录连接）
cargo xtask server
```

### 仓库核心模块

| 路径 | 职责 |
| :--- | :--- |
| `crates/inlay` / `crates/inlay-app` | 桌面入口、主界面编排、工作流、主题与自动更新 |
| `crates/inlay-modules` / `crates/inlay-host` | 模块契约、开关、权限、资源与任务代号 |
| `crates/inlay-extensions` / `crates/inlay-components` | 本地声明式扩展、官方组件交付与协议 |
| `crates/inlay-platform` / `crates/inlay-process` | 路径、运行环境、后台任务和子进程 |
| `crates/inlay-git` / `crates/inlay-tools` | 仓库操作、日志面板、格式化、编译与外部工具 |
| `crates/inlay-formats` / `crates/inlay-json` / `crates/inlay-language` | 视图模型与文件识别、借用式 JSON、语言数据契约 |
| `crates/inlay-editor` / `crates/inlay-vim` | 文本引擎、编辑操作、多光标与 Vim 键位状态机 |
| `crates/inlay-typeset` / `crates/inlay-preview` | Markdown / TeX 公式排版及 PDF / EPUB / Office 预览 |
| `crates/inlay-syntax` / `crates/inlay-lsp` / `crates/inlay-search` | 词法高亮、语言服务客户端与全局正则搜索 |
| `crates/inlay-pty` / `crates/inlay-server` / `crates/inlay-watch` | 伪终端分块、SSH 远端服务与文件系统监听 |
| `site/` & `release/` | 官网静态站点（`amazingboom.app`）、跨平台打包与 R2 分发脚本 |

</details>
