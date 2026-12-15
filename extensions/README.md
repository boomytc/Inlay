# 本地声明式扩展 API v1

Inlay 在「设置 → 模块 → 扩展管理」提供离线安装。选择包含 `manifest.json` 的本地文件夹，先查看来源、标识、版本、贡献项及冲突，再选择安装并启用、安装后停用或取消。更新时选择相同标识的新目录。「管理」里可以启停、回退和卸载。安装及回退不会修改原始文件夹。

## 快速试用

四份示例可以分别安装。可在仓库根目录运行 `cargo xtask extension check extensions/examples/orchid-theme` 做离线预检。该命令使用与桌面端相同的资源、语法和命令校验器，无须打开应用。它不写入安装记录。构建开发工具所需的 Rust 依赖仍须事先准备好。

| 示例 | 试用方法 |
|---|---|
| [Orchid Paper](examples/orchid-theme) | 在外观设置中选择浅色主题 Orchid Paper |
| [Orchid Files](examples/orchid-icons) | 查看文件树中的 `.orchid` 和 `.orchiddata` 文件 |
| [Orchid Syntax](examples/orchid-syntax) | 打开 `demo.orchid` 或 `Orchidfile`，输入 `show 42 # note` |
| [Reading Keys](examples/reading-keys) | 在编辑器按 Ctrl+Alt+Shift+W 切换自动换行 |

## 清单

[JSON Schema](manifest.schema.json) 给出 v1 清单结构。将任何一个示例复制为新目录，修改清单和所声明的资源，再对新目录运行检查命令。一个扩展可以同时声明多种资源。

| 字段 | 规则 |
|---|---|
| `schemaVersion`、`apiVersion` | 分别表示清单格式和贡献 API 的主版本，当前均为数字 1 |
| `id`、`publisher` | `id` 形如 `example.orchid`。第一段必须等于 `publisher`，每段以小写英文字母开头，可含小写英文字母、数字和连字符。保留 `inlay` 命名空间 |
| `name` | 设置页中的显示名，不能为空或含控制字符 |
| `version` | 三段数字组成的字符串，例如 `1.0.0`。同一 ID 再安装时保留上一份不同内容的快照 |
| `contributes` | 至少声明一个资源。每类值都是路径数组，仅可放在对应的一级子目录 |

所有 JSON 都使用无注释、无重复键的 UTF-8。标识、显示名和版本各不超过 128 个 UTF-8 字节。资源文件名去掉后缀后与标识的一段共用写法，最多 80 个字符，禁止 Windows 保留设备名。路径只能使用斜杠，不允许绝对路径、越界路径、链接及重复文件。清单和每个资源分别限 64 KiB，单包上限为 64 个资源、总计 1 MiB。安装记录最多 64 条。

### 配色

`themes/*.json` 使用 Inlay 的用户主题格式。可以设置 `name`、`base`、`dark`、`tintedTab` 和 `colors`。推荐在设置中以已有主题新建用户主题，再把 JSON 复制到扩展。每份配色注册为「扩展 ID.文件名」，例如 `example.orchid-theme.paper`。扩展主题只读，可以新建个人副本。启用后由用户在外观设置中选择。当前主题不可用时使用该外观的默认主题。

### 文件图标

`icons/*.json` 顶层键为小写扩展名，不含点。每个图标提供 `dark` 和 `light` 两个 `#RRGGBB` 颜色值，并选择一种形状。

- `glyph` 支持 `code`、`config`、`data`、`text`、`image`、`archive`、`shell`、`markdown`、`json`、`table`、`database` 或 `package`。
- `points` 是 2 到 16 个 `[x, y]` 点组成的单条折线。原点在左上角，坐标为 0 到 15 的整数。图标不会访问外部地址。

每包最多 256 个图标映射。一个文件扩展名在同一包内只可出现一次。

### 语言与语法

`languages/*.syntax` 是独立语法文件。使用 `language` 指定未被内置语言占用的 ID，使用 `name` 指定名称，通过 `extensions` 或 `files` 匹配文件。支持现有词法模式、关键字和着色规则。v1 暂不接受外部继承、解释器和文件名前缀选择器。安装前试编译，首次显示对应文件时再构建运行时缓存。所有启用的包可同时提供最多 64 种语言。

语法只影响词法着色及状态栏显示。缩进、运行、格式化和 LSP 继续按文档的内置语言元数据处理。用户手工选择语言或在 `editor.extensionLanguages` 中已有的关联优先。

### 快捷键

`keymaps/*.json` 使用 `keyboard.shortcuts` 的命令名到键数组映射，例如 `{"toggleWordWrap":["ctrl+alt+shift+w"]}`。每个命令允许 1 到 8 个键，每包最多 256 个命令。只接受 Inlay 已有命令及有效键名。安装不会写入用户快捷键配置，也不会替用户授予项目或工具执行权限。

## 冲突和故障恢复

个人设置优先。同一图标、文件关联、命令或按键在不同扩展中重叠时，最近明确启用的扩展优先。停用或卸载会重新计算当前生效的配置。只想保留文件时可选「安装后停用」。工作区配置和导入的设置文件不能触发安装。扩展不能自带脚本、执行入口或网络服务。

安装索引位于用户配置目录的 `extensions/index.json`，Windows 便携版使用 `data/extensions`。清单及声明文件保存在同目录的摘要快照中，启动时只解析已启用的包。校验失败或不兼容的包不生效，保留文件供恢复。安装前后的索引若已变化，重新在扩展管理中查看当前状态再操作。相同 ID 的新版本可恢复损坏的快照。卸载会移除该扩展保留的两个版本，其他扩展和个人配置保持原状。

内容校验用于发现文件损坏，发布者名称由清单作者自行填写。只安装来源可信的本地数据。新增兼容字段会保留 v1 的既有语义，破坏性变更使用新主版本。
