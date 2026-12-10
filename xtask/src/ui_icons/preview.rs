//! `cargo xtask ui-icons --preview`：生成包含全部已迁移 UI 图标与桌面文档图标的交互式预览页。

use std::fmt::Write as _;
use std::path::Path;

use cpui_icons::IconName;

use super::fmt_f32;
use super::svg::ParsedIcon;

/// 旧版手写折线语言缩写（与原 `monogram` 一致），用于预览页的改前对比。
fn legacy_monogram_svg(text: &str) -> String {
    fn glyph(ch: char) -> (&'static [&'static [(f32, f32)]], f32) {
        let paths: &'static [&'static [(f32, f32)]] = match ch {
            'T' => &[&[(0.0, 0.0), (4.0, 0.0)], &[(2.0, 0.0), (2.0, 6.0)]],
            'S' => &[&[
                (4.0, 0.9),
                (3.1, 0.0),
                (0.9, 0.0),
                (0.0, 0.9),
                (0.0, 2.1),
                (0.9, 3.0),
                (3.1, 3.0),
                (4.0, 3.9),
                (4.0, 5.1),
                (3.1, 6.0),
                (0.9, 6.0),
                (0.0, 5.1),
            ]],
            'J' => &[&[(4.0, 0.0), (4.0, 4.8), (2.8, 6.0), (1.2, 6.0), (0.0, 4.8)]],
            'P' => &[&[
                (0.0, 6.0),
                (0.0, 0.0),
                (3.0, 0.0),
                (4.0, 1.0),
                (4.0, 2.0),
                (3.0, 3.0),
                (0.0, 3.0),
            ]],
            'Y' => &[
                &[(0.0, 0.0), (2.0, 3.0), (4.0, 0.0)],
                &[(2.0, 3.0), (2.0, 6.0)],
            ],
            'G' => &[&[
                (4.0, 1.0),
                (3.0, 0.0),
                (1.0, 0.0),
                (0.0, 1.0),
                (0.0, 5.0),
                (1.0, 6.0),
                (3.0, 6.0),
                (4.0, 5.0),
                (4.0, 3.0),
                (2.25, 3.0),
            ]],
            'O' => &[&[
                (1.0, 0.0),
                (3.0, 0.0),
                (4.0, 1.0),
                (4.0, 5.0),
                (3.0, 6.0),
                (1.0, 6.0),
                (0.0, 5.0),
                (0.0, 1.0),
                (1.0, 0.0),
            ]],
            'R' => &[
                &[
                    (0.0, 6.0),
                    (0.0, 0.0),
                    (3.0, 0.0),
                    (4.0, 1.0),
                    (4.0, 2.0),
                    (3.0, 3.0),
                    (0.0, 3.0),
                ],
                &[(2.0, 3.0), (4.0, 6.0)],
            ],
            'C' => &[&[
                (4.0, 1.0),
                (3.0, 0.0),
                (1.0, 0.0),
                (0.0, 1.0),
                (0.0, 5.0),
                (1.0, 6.0),
                (3.0, 6.0),
                (4.0, 5.0),
            ]],
            'K' => &[
                &[(0.0, 0.0), (0.0, 6.0)],
                &[(4.0, 0.0), (0.0, 4.0)],
                &[(1.5, 2.5), (4.0, 6.0)],
            ],
            'B' => &[
                &[
                    (0.0, 3.0),
                    (0.0, 0.0),
                    (2.8, 0.0),
                    (3.7, 0.9),
                    (3.7, 2.1),
                    (2.8, 3.0),
                    (0.0, 3.0),
                ],
                &[
                    (0.0, 3.0),
                    (0.0, 6.0),
                    (3.1, 6.0),
                    (4.0, 5.1),
                    (4.0, 3.9),
                    (3.1, 3.0),
                ],
            ],
            'W' => &[&[(0.0, 0.0), (1.0, 6.0), (2.0, 2.5), (3.0, 6.0), (4.0, 0.0)]],
            'E' => &[
                &[(4.0, 0.0), (0.0, 0.0), (0.0, 6.0), (4.0, 6.0)],
                &[(0.0, 3.0), (3.0, 3.0)],
            ],
            'X' => &[&[(0.0, 0.0), (4.0, 6.0)], &[(4.0, 0.0), (0.0, 6.0)]],
            '+' => &[&[(0.0, 3.0), (2.5, 3.0)], &[(1.25, 1.75), (1.25, 4.25)]],
            '#' => &[
                &[(1.0, 1.25), (0.6, 5.25)],
                &[(2.4, 1.25), (2.0, 5.25)],
                &[(0.0, 2.5), (3.0, 2.5)],
                &[(0.0, 4.0), (3.0, 4.0)],
            ],
            _ => &[],
        };
        let width = match ch {
            '+' => 2.5,
            '#' => 3.0,
            _ => 4.0,
        };
        (paths, width)
    }

    const GAP: f32 = 1.5;
    let count = text.chars().count();
    let width: f32 =
        text.chars().map(|c| glyph(c).1).sum::<f32>() + GAP * count.saturating_sub(1) as f32;
    let scale = (11.0 / width).min(1.3) * 1.7;
    let (left, top) = (12.0 - width * scale / 2.0, 12.0 - 3.0 * scale);
    let mut x = 0.0;
    let mut d = String::new();
    for (paths, w) in text.chars().map(glyph) {
        for path in paths {
            for (i, &(px, py)) in path.iter().enumerate() {
                let cmd = if i == 0 { 'M' } else { 'L' };
                let _ = write!(
                    d,
                    "{cmd}{} {}",
                    fmt_f32(left + (x + px) * scale),
                    fmt_f32(top + py * scale)
                );
            }
        }
        x += w + GAP;
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="{d}"/></svg>"#
    )
}

struct Meta {
    title: &'static str,
    group: &'static str,
    reason: &'static str,
    before: Option<IconName>,
    legacy_text: Option<&'static str>,
}

fn html_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

const fn cpui_meta(
    title: &'static str,
    group: &'static str,
    reason: &'static str,
    before: IconName,
) -> Meta {
    Meta {
        title,
        group,
        reason,
        before: Some(before),
        legacy_text: None,
    }
}

const fn lang_meta(title: &'static str, reason: &'static str, legacy: &'static str) -> Meta {
    Meta {
        title,
        group: "圆润语言缩写",
        reason,
        before: None,
        legacy_text: Some(legacy),
    }
}

#[rustfmt::skip]
fn meta_of(stem: &str) -> Meta {
    use IconName as I;
    match stem {
        "inline-math" => cpui_meta("行内公式 InlineMath", "语义重绘", "原 |×| 易被误认为绝对值/行列式；改为直观的带角标公式 x²", I::InlineMath),
        "highlight" => cpui_meta("高亮文本 Highlight", "语义重绘", "原带底线 A 易与「字体颜色」混淆；改为斜握荧光笔与底色带", I::Highlight),
        "code-block" => cpui_meta("代码块 CodeBlock", "语义重绘", "原与行内代码共用 </> 无法区分；改为带微填充圆角框内的 </>", I::Code),
        "worktree" => cpui_meta("工作树 Worktree", "语义重绘", "原双框连线与流程图 Diagram 撞脸；改为带标签的目录分叉隐喻", I::Worktree),
        "folders" => cpui_meta("多目录/项目 Folders", "语义重绘", "原丢掉了目录标签与折叠卡片雷同；改为清晰双层带 tab 叠放目录", I::Folders),
        "compare" => cpui_meta("并排比较 Compare", "语义重绘", "原两栏极短横线缩小时近乎杂点；改为左 -（微填充）右 + 的 Diff 分栏", I::Compare),
        "callout" => cpui_meta("提示块 Callout", "语义重绘", "原大圆角方框里的 i 与 Info 难分；改为左侧粗竖条 + 内容卡，呼应实际排版", I::Callout),
        "table-of-contents" => cpui_meta("文章目录 TOC", "语义重绘", "原四道缩进线与 Format 几乎双胞胎；改为层级实心圆点 + 缩进大纲", I::TableOfContents),
        "open-files" => cpui_meta("仅已打开文件 OpenFiles", "语义重绘", "原复用 FileOpen 折角纸+右上箭头；改为多标签页编辑器轮廓", I::FileOpen),
        "external-link" => cpui_meta("外部打开 External", "语义重绘", "原用裸 ArrowUpRight 与 Git 推送箭头同形；改为带框出角箭头", I::ArrowUpRight),
        "sidebar" => cpui_meta("侧栏展开 Sidebar", "窗框家族", "圆角收敛为 r=2.5，左侧栏区域铺 14% 微填充，位置一目了然", I::Sidebar),
        "sidebar-collapsed" => cpui_meta("侧栏收起 SidebarCollapsed", "窗框家族", "同框体 r=2.5，保持空白内腔 + 短收起把手，与展开态形成清晰对比", I::SidebarCollapsed),
        "panel-bottom" => cpui_meta("底部面板 PanelBottom", "窗框家族", "窗框内靠下的实心短条标出停靠位置", I::PanelBottom),
        "panel-right" => cpui_meta("右侧面板 PanelRight", "窗框家族", "窗框内靠右的实心短条标出停靠位置", I::PanelRight),
        "panel-bottom-to-editor" => cpui_meta("底部面板移至编辑区", "窗框家族", "底部面板微填充 + 居中向上移出箭头（x=12）", I::PanelBottomToEditor),
        "panel-right-to-editor" => cpui_meta("右侧面板移至编辑区", "窗框家族", "右侧面板微填充 + 居中向左移出箭头（y=12）", I::PanelRightToEditor),
        "split-view" => cpui_meta("左右分栏 SplitView", "窗框家族", "中线严格对齐 x=12（消除 11.69 偏移），右侧预览区铺微填充", I::SplitView),
        "split-rows" => cpui_meta("上下分栏 SplitRows", "窗框家族", "横线分成上下两个窗格，下半部分铺微填充", I::SingleColumn),
        "diff-inline" => cpui_meta("行内差异 InlineDiff", "窗框家族", "单窗格内连续排列文本行", I::SingleColumn),
        "bookmark" => cpui_meta("行号栏书签 Bookmark", "编辑与预览", "实心缎带和 V 形缺口保留在 7×11 逻辑像素内", I::Bookmark),
        "pin" => cpui_meta("目录未固定 Pin", "编辑与预览", "倾斜的图钉轮廓", I::Pin),
        "pin-filled" => cpui_meta("目录已固定 PinFilled", "编辑与预览", "直立实心图钉", I::Pin),
        "floating-window" => cpui_meta("悬浮对话框 FloatingWindow", "窗框家族", "r=2.5 外框内嵌 r=1.5 居中浮窗卡片并铺 14% 微填充", I::FloatingWindow),
        "folder" => cpui_meta("目录 Folder", "目录与文件母版", "统一 r=2.2 圆角与平滑斜肩标签，主体铺 14% 微填充", I::Folder),
        "folder-open" => cpui_meta("展开目录 FolderOpen", "目录与文件母版", "与 Folder 对齐标签比例与宽幅，前翻盖铺 14% 微填充", I::FolderOpen),
        "folder-plus" => cpui_meta("新建目录 FolderPlus", "目录与文件母版", "与 Folder 共用完全一致的外形与标签比例（消除原有大小跳变）", I::FolderPlus),
        "file" => cpui_meta("文件母版 File", "目录与文件母版", "统一 r=2.2 圆角与折角斜线母版，纸面铺 14% 微填充", I::File),
        "file-plus" => cpui_meta("新建文件 FilePlus", "目录与文件母版", "共用 File 母版轮廓与折角线（补齐原缺失折角与圆角对齐）", I::FilePlus),
        "file-open" => cpui_meta("打开文件 FileOpen", "目录与文件母版", "共用 File 母版轮廓与折角线，内嵌出角箭头", I::FileOpen),
        "file-text" => cpui_meta("文本文档 FileText", "目录与文件母版", "共用 File 母版轮廓与折角线，内嵌三道对齐文本行", I::FileText),
        "file-binary" => cpui_meta("二进制文件 FileBinary", "目录与文件母版", "共用 File 母版轮廓与折角线，内嵌 2×3 实心点阵", I::FileBinary),
        "ignored-files" => cpui_meta("被忽略文件 IgnoredFiles", "目录与文件母版", "共用 File 母版轮廓与折角线，斜线贯穿更利落", I::IgnoredFiles),
        "contrast" => cpui_meta("外观主题 Contrast", "实心替换 Hack", "用真正的半圆实心填充取代 5 道同心圆弧排线 hack", I::Contrast),
        "containers" => cpui_meta("容器/Docker Containers", "实心替换 Hack", "用 5 个实心圆角方块取代 15 条横线堆叠 hack", I::Containers),
        "keyboard" => cpui_meta("快捷键 Keyboard", "实心替换 Hack", "用 8 个实心圆角键帽取代 16 条 0.3 格短线 hack，外壳铺微填充", I::Keyboard),
        "lang-rs" => lang_meta("Rust 语言缩写 RS", "将 4×6 硬折线重绘为带真实圆弧与 S 曲线的定制矢量字标", "RS"),
        "lang-ts" => lang_meta("TypeScript 语言缩写 TS", "将硬折线重绘为平滑 S 曲线，字宽与重心统一", "TS"),
        "lang-cpp" => lang_meta("C++ 语言缩写 C++", "实心十字在整数和半像素位置保留横臂与留白", "C++"),
        "git-branch" => cpui_meta("Git 分支 GitBranch", "Git 核心与拓扑", "补齐主干顶节点形成均衡三节点拓扑，圆点铺 14% 微填充，与 Worktree/Commit 成套", I::GitBranch),
        "commit" => cpui_meta("Git 提交 Commit", "Git 核心与拓扑", "居中提交节点铺 14% 微填充，与 GitBranch、Fetch/Pull/Push 共享同一节点语言", I::Commit),
        "cloud" => cpui_meta("远程分支 Cloud", "Git 核心与拓扑", "平滑云朵轮廓 + 14% 微填充，在 9px 徽章下更稳重易认", I::Cloud),
        "tag" => cpui_meta("标签 Tag", "Git 核心与拓扑", "圆润左尖端 + 实心挂孔点 + 14% 牌面微填充，小尺寸不糊", I::Tag),
        "git-fetch" => cpui_meta("获取 GitFetch", "Git 同步三件套", "云朵表示远端引用，底部沿用提交节点", I::Sync),
        "git-pull" => cpui_meta("拉取 GitPull", "Git 同步三件套", "实线向下箭头落入提交节点，统一同步栏与分支/历史列表的拉取隐喻", I::ArrowDownLeft),
        "git-push" => cpui_meta("推送 GitPush", "Git 同步三件套", "实线向上箭头从提交节点升起，统一推送隐喻且不再与外链箭头撞形", I::ArrowUpRight),
        "download-line" => cpui_meta("下载 DownloadLine", "通用操作", "保留清晰通用下载箭头与底托盘（用于应用更新与引导页下载）", I::DownloadLine),
        "rollback" => cpui_meta("回滚/放弃改动 Rollback", "Git 操作与同步", "用平滑 180° 半圆弧 U 形回折箭头取代原 3 段折线硬切角", I::Rollback),
        "refresh" => cpui_meta("刷新 Refresh", "Git 操作与同步", "同心 r=8 圆弧与利落切向箭头，与 Sync/History 半径完全一致", I::Refresh),
        "sync" => cpui_meta("同步 Sync", "Git 操作与同步", "严格中心对称的双 r=8 圆弧与一致箭头翼展，旋转动画零晃动", I::Sync),
        "history" => cpui_meta("提交历史 History", "Git 操作与同步", "半径由 8.5 统一至 8.0（消除斜折台阶），表盘叠 14% 微填充", I::History),
        "collapse-all" => cpui_meta("全部折叠 CollapseAll", "Git 列表与工具", "与 ExpandAll 严格同宽同圆角（r=2.5 + 14% 微填充），原地切换零跳变", I::CollapseAll),
        "expand-all" => cpui_meta("全部展开 ExpandAll", "Git 列表与工具", "与 CollapseAll 严格同宽同圆角（r=2.5 + 14% 微填充），原地切换零跳变", I::ExpandAll),
        "sparkle" => cpui_meta("AI 生成提交说明 Sparkle", "Git 列表与工具", "大四角星铺 14% 微填充 + 右上实心小星点缀，视觉更有聚焦感", I::Sparkle),
        "list" => cpui_meta("列表视图 List", "Git 列表与工具", "左侧 3 个圆点由空心描边改为实心圆点，与 TOC 风格一致", I::List),
        "list-tree" => cpui_meta("树形视图 ListTree", "Git 列表与工具", "主干底端加入圆角转折，与整体圆润线条气质一致", I::ListTree),
        "trash" => cpui_meta("删除储藏 Trash", "Git 列表与工具", "统一 r=2.2 圆角与桶身 14% 微填充", I::Trash),
        "arrow-left-right" => cpui_meta("交换比较两方 Swap", "Git 列表与工具", "对称双横箭头与统一箭头翼展", I::ArrowLeftRight),
        "lock" => cpui_meta("锁定 Lock", "锁家族统一", "与 LockKeyhole/Unlock 统一锁身宽度与 r=2.2 圆角并铺 14% 微填充", I::Lock),
        "lock-keyhole" => cpui_meta("带锁孔锁定 LockKeyhole", "锁家族统一", "与 Unlock 严格同尺寸同圆角，锁孔顶部实心点更清晰", I::LockKeyhole),
        "unlock" => cpui_meta("解锁 Unlock", "锁家族统一", "与 LockKeyhole 共享完全一致的锁身，仅锁梁开启，切换零抖动", I::Unlock),
        // Batch 3: 核心导航、搜索、设置、状态四件套、Markdown 写作栏
        "files" => cpui_meta("文件视图 Files", "核心导航与工具栏", "前页铺 14% 微填充与 r=2.2 圆角，与侧栏 GitBranch/Sidebar 风格统一", I::Files),
        "search" => cpui_meta("搜索 Search", "核心导航与工具栏", "镜片铺 14% 微填充，保持 15.5 格跨度与原缩放比例一致", I::Search),
        "terminal" => cpui_meta("终端 Terminal", "核心导航与工具栏", "对齐窗框家族 18×15 r=2.5 外框并铺 14% 微填充，内嵌 >_ 提示符", I::Terminal),
        "server" => cpui_meta("远端主机 Server", "核心导航与工具栏", "与终端同宽同高双机箱 + 14% 微填充 + 实心状态指示点", I::Server),
        "gear" => cpui_meta("设置/配置齿轮 Gear", "核心导航与工具栏", "精确 8 齿 r=9.0 外径与中空轴孔环形 14% 微填充，兼顾文件树与设置入口", I::Gear),
        "eye" => cpui_meta("预览 Eye", "核心导航与工具栏", "平滑眼眶铺 14% 微填充 + 虹膜圆环与实心瞳孔点", I::Eye),
        "globe" => cpui_meta("浏览器打开 Globe", "核心导航与工具栏", "球体铺 14% 微填充，内嵌平滑椭圆经线与赤道线", I::Globe),
        "copy" => cpui_meta("复制 Copy", "核心导航与工具栏", "前景圆角卡 r=2.2 铺 14% 微填充，与 Files 叠层语言一致", I::Copy),
        "locate" => cpui_meta("定位当前文件 Locate", "核心导航与工具栏", "同心 r=8 圆环铺 14% 微填充 + 四向内缩刻度与实心靶心", I::Locate),
        "filter" => cpui_meta("筛选 Filter", "搜索与替换工具栏", "漏斗主体铺 14% 微填充，圆角收口更利落", I::Filter),
        "clear-results" => cpui_meta("清除结果 ClearResults", "搜索与替换工具栏", "三道阶梯结果线与右下清除叉号，保持纯线条清晰度", I::ClearResults),
        "replace" => cpui_meta("替换 Replace", "搜索与替换工具栏", "目标圆角框铺 14% 微填充，弧形引入箭头过渡更自然", I::Replace),
        "replace-all" => cpui_meta("全部替换 ReplaceAll", "搜索与替换工具栏", "侧向箭头和两个分开的目标框", I::ReplaceAll),
        "settings" => cpui_meta("通用设置 Settings", "设置栏与状态提示", "双滑轨精确断开于圆滑块处，滑块圆环铺 14% 微填充", I::Settings),
        "code" => cpui_meta("代码 Code", "设置栏与状态提示", "纯线条 </> 与带框 CodeBlock 明确区分行内与代码块", I::Code),
        "markdown" => cpui_meta("Markdown 设置", "设置栏与状态提示", "对齐 Keyboard 的 18×13 r=2.5 外框并铺 14% 微填充", I::Markdown),
        "format" => cpui_meta("格式化 Format", "设置栏与状态提示", "四道错落缩进排版线，纯线条并与带点 TOC 明确区分", I::Format),
        "cpu" => cpui_meta("语言服务器 Cpu", "设置栏与状态提示", "芯片主体铺 14% 微填充 + 内核小框 + 八向对称引脚", I::Cpu),
        "modules" => cpui_meta("模块 Modules", "设置栏与状态提示", "2×2 对称圆角模块方块统一铺 14% 微填充", I::Modules),
        "info" => cpui_meta("信息 Info", "设置栏与状态提示", "r=9 外圆铺 14% 微填充 + 实心顶圆点与立柱", I::Info),
        "success" => cpui_meta("成功 Success", "设置栏与状态提示", "r=9 外圆铺 14% 微填充 + 清晰居中对勾", I::Success),
        "warning" => cpui_meta("警告 Warning", "设置栏与状态提示", "圆润等边警告三角铺 14% 微填充 + 实心底点感叹号", I::Warning),
        "alert" => cpui_meta("错误 Alert", "设置栏与状态提示", "r=9 外圆铺 14% 微填充 + 实心底点感叹号", I::Alert),
        "play" => cpui_meta("运行/播放 Play", "设置栏与状态提示", "光学居中的圆润三角形并铺 14% 微填充", I::Play),
        "stop" => cpui_meta("停止 Stop", "设置栏与状态提示", "r=2.5 圆角正方形并铺 14% 微填充", I::Stop),
        "image" => cpui_meta("图片 Image", "Markdown 写作栏", "相框铺 14% 微填充 + 实心太阳圆点与平滑山脊", I::Image),
        "table" => cpui_meta("表格 Table", "Markdown 写作栏", "r=2.2 表格框仅表头行铺 14% 微填充，清晰区分表头与数据格", I::Table),
        "link" => cpui_meta("链接 Link", "Markdown 写作栏", "严格 G1 相切的 45° 双环链条，小尺寸保留清晰内隙", I::Link),
        "quote" => cpui_meta("引用 Quote", "Markdown 写作栏", "圆润双引号块铺 14% 微填充 + 平滑弯尾", I::Quote),
        "list-ordered" => cpui_meta("有序列表 ListOrdered", "Markdown 写作栏", "左侧大字号 1/2 编号配三道对齐横线，12px 下依旧清晰可辨", I::ListOrdered),
        "square-check" => cpui_meta("任务列表 SquareCheck", "Markdown 写作栏", "圆角方框铺 14% 微填充 + 居中对勾", I::SquareCheck),
        "details" => cpui_meta("折叠详情 Details", "Markdown 写作栏", "展开三角铺 14% 微填充 + 摘要与缩进详情行", I::Details),
        "diagram" => cpui_meta("流程图 Diagram", "Markdown 写作栏", "三个圆角节点铺 14% 微填充 + 圆角正交分叉连线", I::Diagram),
        "calendar" => cpui_meta("日期 Calendar", "Markdown 写作栏", "顶部标题栏铺 14% 微填充 + 双装订环 + 实心日期点阵", I::Calendar),
        // Batch 4: 剩余 10 个圆润语言缩写 + 文件树/大纲/媒体 + 35 个纯线条微符号
        "lang-c" => lang_meta("C 语言缩写 C", "单字母圆弧 C 居中重绘，告别八边形折线", "C"),
        "lang-csharp" => lang_meta("C# 语言缩写 C#", "拉开 C 和井号，放大井号内部留白", "C#"),
        "lang-js" => lang_meta("JavaScript 语言缩写 JS", "圆润 J 弯钩 + 平滑 S 曲线，字宽与 RS/TS 统一", "JS"),
        "lang-py" => lang_meta("Python 语言缩写 PY", "真实圆弧 P 肚与对称 Y 分叉", "PY"),
        "lang-go" => lang_meta("Go 语言缩写 GO", "圆弧 G 与平滑椭圆 O，彻底替代八边形切角", "GO"),
        "lang-kt" => lang_meta("Kotlin 语言缩写 KT", "居中对齐的 K 与 T 矢量字标", "KT"),
        "lang-rb" => lang_meta("Ruby 语言缩写 RB", "真实圆弧 R 与双圆肚 B，告别 18 笔折线", "RB"),
        "lang-sw" => lang_meta("Swift 语言缩写 SW", "平滑 S 曲线配均衡折翼 W", "SW"),
        "lang-ets" => lang_meta("ArkTS 语言缩写 ETS", "三字母独立排布，应用内略细的笔画保留留白", "ETS"),
        "lang-tex" => lang_meta("TeX 语言缩写 TEX", "三字母独立排布，应用内略细的笔画保留留白", "TEX"),
        "award" => cpui_meta("许可证 Award", "文件树类型与大纲", "圆章铺 14% 微填充 + 清晰双飘带", I::Award),
        "coffee" => cpui_meta("Java 咖啡 Coffee", "文件树类型与大纲", "杯身铺 14% 微填充 + 圆润手柄与热气曲线", I::Coffee),
        "cube" => cpui_meta("包/模块 Cube", "文件树类型与大纲", "等轴立方体轮廓铺 14% 微填充，清晰区分包与普通文件", I::Cube),
        "database" => cpui_meta("数据库 Database", "文件树类型与大纲", "顶部椭圆铺 14% 微填充 + 柱体分层弧线", I::Database),
        "font" => cpui_meta("字体 Font", "文件树类型与大纲", "均衡比例的大写 A 纯线条字形", I::Font),
        "key" => cpui_meta("密钥/环境变量 Key", "文件树类型与大纲", "钥匙环铺 14% 微填充 + 45° 清晰齿廓", I::Key),
        "key-value" => cpui_meta("键值配置 KeyValue", "文件树类型与大纲", "左侧圆角键块铺 14% 微填充 + 右侧值行", I::KeyValue),
        "music-note" => cpui_meta("音频 MusicNote", "文件树类型与大纲", "双圆音符头铺 14% 微填充 + 斜连梁", I::MusicNote),
        "play-square" => cpui_meta("视频 PlaySquare", "文件树类型与大纲", "圆角屏幕铺 14% 微填充 + 居中实心播放三角", I::PlaySquare),
        "zipper" => cpui_meta("压缩包 Zipper", "文件树类型与大纲", "包体铺 14% 微填充 + 居中齿链与拉头", I::Zipper),
        "card" => cpui_meta("卡片符号 Card", "文件树类型与大纲", "对齐类型卡片语义：顶部表头带铺 14% 微填充 + 完整表头分隔线", I::Card),
        "lightbulb" => cpui_meta("快速修复 Lightbulb", "文件树类型与大纲", "圆润灯泡轮廓铺 14% 微填充 + 简洁灯座", I::Lightbulb),
        "symbol-field" => cpui_meta("字段符号 SymbolField", "文件树类型与大纲", "对齐常量/变量语义：居中圆环铺 14% 微填充 + 中心实心圆点", I::SymbolField),
        "pause" => cpui_meta("暂停 Pause", "媒体控件", "双圆角竖条铺 14% 微填充，与 Play/Stop 成套", I::Pause),
        "repeat" => cpui_meta("循环播放 Repeat", "媒体控件", "对称圆角循环箭头，纯线条保持轻盈", I::Repeat),
        "volume" => cpui_meta("音量 Volume", "媒体控件", "扬声器主体铺 14% 微填充 + 单道声波弧", I::Volume),
        "volume-high" => cpui_meta("高音量 VolumeHigh", "媒体控件", "扬声器主体铺 14% 微填充 + 双道同心声波弧", I::VolumeHigh),
        "volume-off" => cpui_meta("静音 VolumeOff", "媒体控件", "扬声器主体铺 14% 微填充 + 右侧静音叉号", I::VolumeOff),
        "volume-zero" => cpui_meta("零音量 VolumeZero", "媒体控件", "只有扬声器主体，零音量仍可切换静音", I::Volume),
        "chevron-right" => cpui_meta("右箭头 ChevronRight", "纯线条微符号", "12 格精确跨度纯描边箭头，自有 SVG 唯一真源", I::ChevronRight),
        "chevron-up-down" => cpui_meta("上下下拉 ChevronUpDown", "纯线条微符号", "12×16 精确比例上下对尖（渲染 6×8），纯描边", I::ChevronUpDown),
        "chevrons-left" => cpui_meta("向左采用 ChevronsLeft", "纯线条微符号", "对称双左尖，与 ChevronsRight 严格镜像", I::ChevronsLeft),
        "chevrons-right" => cpui_meta("向右采用 ChevronsRight", "纯线条微符号", "对称双右尖，与 ChevronsLeft 严格镜像", I::ChevronsRight),
        "collapse-up" => cpui_meta("向上收起 CollapseUp", "纯线条微符号", "12 格精确跨度纯描边收起箭头", I::CollapseUp),
        "collapse-down" => cpui_meta("向下收起 CollapseDown", "纯线条微符号", "12 格精确跨度纯描边收起箭头", I::CollapseDown),
        "collapse-left" => cpui_meta("向左收起 CollapseLeft", "纯线条微符号", "12 格精确跨度纯描边收起箭头", I::CollapseLeft),
        "collapse-right" => cpui_meta("向右收起 CollapseRight", "纯线条微符号", "12 格精确跨度纯描边收起箭头", I::CollapseRight),
        "close" => cpui_meta("关闭 Close", "纯线条微符号", "12 格精确跨度正交叉号，纯描边", I::Close),
        "window-maximize" => cpui_meta("窗口最大化 WindowMaximize", "纯线条微符号", "16 格精确跨度圆角窗框，纯描边", I::WindowMaximize),
        "window-restore" => cpui_meta("窗口还原 WindowRestore", "纯线条微符号", "16 格精确跨度错叠双框，纯描边", I::WindowRestore),
        "plus" => cpui_meta("加号 Plus", "纯线条微符号", "14 格精确跨度正交加号，纯描边", I::Plus),
        "minus" => cpui_meta("减号/最小化 Minus", "纯线条微符号", "14 格精确跨度横线，与 Plus 等宽", I::Minus),
        "check" => cpui_meta("对勾 Check", "纯线条微符号", "14 格精确跨度圆头对勾，纯描边", I::Check),
        "more" => cpui_meta("更多 More", "纯线条微符号", "14 格跨度三实心圆点，不依赖零长线帽", I::More),
        "return-key" => cpui_meta("回车 ReturnKey", "纯线条微符号", "14 格跨度圆角折返箭头，纯描边", I::ReturnKey),
        "expand" => cpui_meta("全屏 Expand", "纯线条微符号", "15 格跨度对角外扩双箭头，纯描边", I::Expand),
        "shrink" => cpui_meta("退出全屏 Shrink", "纯线条微符号", "15 格跨度对角内收双箭头，与 Expand 成对", I::Shrink),
        "symlink" => cpui_meta("符号链接 Symlink", "纯线条微符号", "14 格跨度右上小箭头，用于目录角标", I::Symlink),
        "angle-brackets" => cpui_meta("源码尖括号 AngleBrackets", "纯线条微符号", "纯描边 <> 代码文件记号", I::AngleBrackets),
        "braces" => cpui_meta("花括号 Braces", "纯线条微符号", "平滑圆角弧线 {} 记号，纯描边", I::Braces),
        "brackets" => cpui_meta("方括号 Brackets", "纯线条微符号", "圆角 [] 记号，纯描边", I::Brackets),
        "hash" => cpui_meta("Markdown 井号 Hash", "纯线条微符号", "16 格跨度微倾 # 记号，纯描边", I::Hash),
        "info-letter" => cpui_meta("README 字母 i", "纯线条微符号", "实心顶圆点 + 衬线立柱，纯描边", I::InfoLetter),
        "prompt" => cpui_meta("脚本提示符 Prompt", "纯线条微符号", "清晰 >_ 提示符记号，纯描边", I::Prompt),
        "text" => cpui_meta("文本符号 Text", "纯线条微符号", "对齐大纲文本/标题语义：三道横线且末行收短，纯描边", I::Text),
        "regex" => cpui_meta("正则表达式 Regex", "纯线条微符号", "实心左下圆点 + 六向星号 .*", I::Regex),
        "bold" => cpui_meta("加粗 Bold", "纯线条微符号", "圆润双肚大写 B，纯描边", I::Bold),
        "italic" => cpui_meta("斜体 Italic", "纯线条微符号", "均衡倾斜衬线 I，纯描边", I::Italic),
        "strikethrough" => cpui_meta("删除线 Strikethrough", "纯线条微符号", "平滑 S 曲线配贯穿横线，纯描边", I::Strikethrough),
        "heading-1" => cpui_meta("一级标题 Heading1", "纯线条微符号", "统一 H1 字高与比例，纯描边", I::Heading1),
        "heading-2" => cpui_meta("二级标题 Heading2", "纯线条微符号", "统一 H2 圆弧曲线，纯描边", I::Heading2),
        "heading-3" => cpui_meta("三级标题 Heading3", "纯线条微符号", "统一 H3 圆弧曲线，纯描边", I::Heading3),
        "sigma" => cpui_meta("数学公式块 Sigma", "纯线条微符号", "利落求和符号 Σ，纯描边", I::Sigma),
        "divider" => cpui_meta("分隔线 Divider", "纯线条微符号", "长中线配上下短参考线，纯描边", I::Divider),
        _ => Meta { title: "UI 图标", group: "其他", reason: "", before: None, legacy_text: None },
    }
}

/// 生成交互式对比与多尺寸验收 HTML 预览页。
pub(super) fn build_preview_html(
    icons: &[ParsedIcon],
    file_icons_dir: &Path,
    assets_url: &str,
) -> Result<String, String> {
    let capture_figures = |prefix: &str, description: &str| {
        let mut figures = String::new();
        for (file, label) in super::captures(prefix) {
            let _ = writeln!(
                figures,
                r#"<figure><figcaption>{label}</figcaption><a href="{assets_url}/{file}"><img loading="lazy" src="{assets_url}/{file}" alt="{description} · {label}"></a></figure>"#
            );
        }
        figures
    };
    let captures = capture_figures(super::STATE_CAPTURE, "常用图标与状态");
    let catalogue_captures = capture_figures(super::CATALOGUE_CAPTURE, "全部 UI SVG 的应用渲染");
    let mut ui_cards = String::new();
    for icon in icons {
        let meta = meta_of(&icon.stem);
        let before_svg = if let Some(cpui) = meta.before {
            cpui.to_svg()
        } else if let Some(txt) = meta.legacy_text {
            legacy_monogram_svg(txt)
        } else {
            String::new()
        };
        let after_svg = &icon.svg_source;
        let _ = writeln!(
            ui_cards,
            r#"<article class="card" data-group="{group}">
  <div class="card-head">
    <span class="badge">{group}</span>
    <h3>{title}</h3>
    <code>{stem}.svg</code>
  </div>
  <p class="reason">{reason}</p>
  <div class="compare-grid">
    <div class="col">
      <div class="col-label">改前 Before</div>
      <div class="sizes">
        <div class="cell"><span class="box s12">{before_svg}</span><small>12px</small></div>
        <div class="cell"><span class="box s16">{before_svg}</span><small>16px</small></div>
        <div class="cell"><span class="box s24">{before_svg}</span><small>24px</small></div>
        <div class="cell"><span class="box s48">{before_svg}</span><small>48px</small></div>
      </div>
    </div>
    <div class="col after">
      <div class="col-label">当前 SVG 源稿</div>
      <div class="sizes">
        <div class="cell"><span class="box s12">{after_svg}</span><small>12px</small></div>
        <div class="cell"><span class="box s16">{after_svg}</span><small>16px</small></div>
        <div class="cell"><span class="box s24">{after_svg}</span><small>24px</small></div>
        <div class="cell"><span class="box s48">{after_svg}</span><small>48px</small></div>
      </div>
    </div>
  </div>
</article>"#,
            group = meta.group,
            title = meta.title,
            stem = icon.stem,
            reason = html_text(meta.reason),
        );
    }

    let docs = [
        (
            "c",
            "C/C++ 文档 (c.svg / c-small.svg)",
            "暖纸炭墨底带 + 纯 <path> 圆弧 C 字标 + <clipPath> 消除小图右缝",
        ),
        (
            "code",
            "源代码文档 (code.svg / code-small.svg)",
            "暖纸炭墨底带 + 居中 <> 尖括号徽标，对齐软件内 AngleBrackets",
        ),
        (
            "config",
            "配置文档 (config.svg / config-small.svg)",
            "暖纸炭墨底带 + 齿轮徽标，对齐软件内 FileGlyph::Config",
        ),
        (
            "file",
            "通用文件 (file.svg / file-small.svg)",
            "暖米宣纸面 + 深炭墨底带，纯白纸留白隐喻",
        ),
        (
            "go",
            "Go 文档 (go.svg / go-small.svg)",
            "暖纸炭墨底带 + 纯 <path> 圆弧 GO 字标，消除字体依赖",
        ),
        (
            "javascript",
            "JavaScript 文档 (javascript.svg / javascript-small.svg)",
            "暖纸炭墨底带 + 纯 <path> 圆润 JS 字标，保留暖金语义色",
        ),
        (
            "json",
            "JSON 文档 (json.svg / json-small.svg)",
            "暖纸炭墨底带 + 平滑圆弧 {} 花括号徽标",
        ),
        (
            "markdown",
            "Markdown 文档 (markdown.svg / markdown-small.svg)",
            "暖纸炭墨底带 + 微倾 # 井号徽标，对齐软件内 Hash",
        ),
        (
            "markup",
            "标记语言文档 (markup.svg / markup-small.svg)",
            "暖纸炭墨底带 + </> 徽标，保留陶土橙语义色",
        ),
        (
            "project",
            "项目文档 (project.svg / project-small.svg)",
            "暖纸炭墨底带 + 双层带标签目录，对齐软件内 folders.svg",
        ),
        (
            "python",
            "Python 文档 (python.svg / python-small.svg)",
            "暖纸炭墨底带 + 纯 <path> 圆弧 PY 字标，消除字体依赖",
        ),
        (
            "rust",
            "Rust 文档 (rust.svg / rust-small.svg)",
            "暖纸炭墨底带 + 纯 <path> 圆润 RS 字标，保留陶土橙语义色",
        ),
        (
            "script",
            "脚本文档 (script.svg / script-small.svg)",
            "暖纸炭墨底带 + >_ 终端提示符徽标，对齐软件内 Prompt",
        ),
        (
            "style",
            "样式表文档 (style.svg / style-small.svg)",
            "暖纸炭墨底带 + 纯 <path> 圆润 CSS 字标，消除字体依赖",
        ),
        (
            "table",
            "表格文档 (table.svg / table-small.svg)",
            "暖纸炭墨底带 + 表头微填充格网徽标，对齐软件内 table.svg",
        ),
        (
            "text",
            "纯文本文档 (text.svg / text-small.svg)",
            "暖纸炭墨底带 + 三道对齐文本行徽标，对齐软件内 file-text.svg",
        ),
        (
            "typescript",
            "TypeScript 文档 (typescript.svg / typescript-small.svg)",
            "暖纸炭墨底带 + 纯 <path> 圆润 TS 字标，消除字体依赖",
        ),
    ];
    let doc_count = docs.len();
    let mut doc_cards = String::new();
    for (stem, title, desc) in docs {
        let read = |name: String| {
            let path = file_icons_dir.join(name);
            std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))
        };
        let large = read(format!("{stem}.svg"))?;
        let small = read(format!("{stem}-small.svg"))?;

        let _ = writeln!(
            doc_cards,
            r#"<article class="card doc-card">
  <div class="card-head">
    <span class="badge">系统文档 SVG</span>
    <h3>{title}</h3>
  </div>
  <p class="reason">{desc}</p>
  <div class="compare-grid">
    <div class="col after">
      <div class="col-label">小尺寸款（≤40px，small.svg）</div>
      <div class="doc-sizes">
        <div class="cell"><span class="docbox d16">{small}</span><small>16px</small></div>
        <div class="cell"><span class="docbox d32">{small}</span><small>32px</small></div>
      </div>
    </div>
    <div class="col after">
      <div class="col-label">大尺寸款（>40px，large.svg）</div>
      <div class="doc-sizes">
        <div class="cell"><span class="docbox d64">{large}</span><small>64px</small></div>
        <div class="cell"><span class="docbox d128">{large}</span><small>128px</small></div>
      </div>
    </div>
  </div>
</article>"#,
            desc = html_text(desc),
        );
    }

    let ui_count = icons.len();
    Ok(format!(
        r##"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Inlay 图标库验收预览（{ui_count} 个 UI SVG + {doc_count} 组系统文档 SVG）</title>
<style>
  :root {{
    --bg: #f6f3ee;
    --surface: #ffffff;
    --surface-2: #efebe4;
    --border: #dfd8cd;
    --text: #1f1c18;
    --muted: #6c655c;
    --ink: #2c2722;
    --accent: #1769fc;
  }}
  [data-theme="dark"] {{
    --bg: #171614;
    --surface: #211f1c;
    --surface-2: #2b2824;
    --border: #36322c;
    --text: #eee9e2;
    --muted: #a1998e;
    --ink: #d9d3ca;
    --accent: #6fa3ff;
  }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", sans-serif;
    background: var(--bg);
    color: var(--text);
    line-height: 1.5;
  }}
  header {{
    position: sticky;
    top: 0;
    z-index: 10;
    display: flex;
    flex-wrap: wrap;
    gap: 12px 20px;
    align-items: center;
    justify-content: space-between;
    padding: 14px 24px;
    background: color-mix(in srgb, var(--surface) 88%, transparent);
    backdrop-filter: blur(12px);
    border-bottom: 1px solid var(--border);
  }}
  .title-wrap h1 {{ margin: 0; font-size: 17px; font-weight: 650; }}
  .title-wrap p {{ margin: 2px 0 0; font-size: 12.5px; color: var(--muted); }}
  .controls {{ display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }}
  button, select {{
    font: inherit;
    font-size: 12.5px;
    padding: 6px 12px;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--surface);
    color: var(--text);
    cursor: pointer;
  }}
  main {{ max-width: 1320px; margin: 0 auto; padding: 24px; }}
  h2 {{
    font-size: 15px;
    font-weight: 650;
    margin: 28px 0 14px;
    padding-bottom: 6px;
    border-bottom: 1px solid var(--border);
  }}
  .grid {{
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(430px, 1fr));
    gap: 16px;
  }}
  .captures {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 480px), 1fr)); gap: 16px; }}
  .captures figure {{ margin: 0; }}
  .captures figcaption {{ margin-bottom: 6px; color: var(--muted); font-size: 12px; }}
  .captures img {{ display: block; width: 100%; max-width: 560px; height: auto; border-radius: 9px; }}
  .catalogue-captures {{ grid-template-columns: 1fr; }}
  .catalogue-captures img {{ max-width: 1068px; }}
  .card {{
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 14px 16px;
  }}
  .card-head {{
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }}
  .card-head h3 {{ margin: 0; font-size: 14px; font-weight: 600; }}
  .card-head code {{
    margin-left: auto;
    font-size: 11.5px;
    color: var(--muted);
    background: var(--surface-2);
    padding: 2px 7px;
    border-radius: 5px;
  }}
  .badge {{
    font-size: 11px;
    font-weight: 600;
    padding: 2px 7px;
    border-radius: 999px;
    background: var(--surface-2);
    color: var(--muted);
  }}
  .reason {{ margin: 6px 0 12px; font-size: 12.5px; color: var(--muted); }}
  .compare-grid {{ display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }}
  .col {{ background: var(--surface-2); border-radius: 9px; padding: 10px; }}
  .col.after {{ outline: 1px solid color-mix(in srgb, var(--accent) 28%, transparent); }}
  .col-label {{ font-size: 11px; font-weight: 600; color: var(--muted); margin-bottom: 8px; }}
  .sizes {{ display: flex; align-items: flex-end; justify-content: space-between; gap: 6px; }}
  .doc-sizes {{ display: flex; align-items: flex-end; justify-content: space-around; gap: 10px; padding: 6px 0; }}
  .cell {{ display: flex; flex-direction: column; align-items: center; gap: 4px; }}
  .cell small {{ font-size: 10.5px; color: var(--muted); }}
  .box {{ display: inline-flex; align-items: center; justify-content: center; color: var(--ink); }}
  .box svg, .docbox svg {{ display: block; width: 100%; height: 100%; }}
  .s12 {{ width: 12px; height: 12px; }}
  .s16 {{ width: 16px; height: 16px; }}
  .s24 {{ width: 24px; height: 24px; }}
  .s48 {{ width: 48px; height: 48px; }}
  .docbox {{ display: inline-flex; align-items: center; justify-content: center; }}
  .d16 {{ width: 16px; height: 16px; }}
  .d32 {{ width: 32px; height: 32px; }}
  .d64 {{ width: 64px; height: 64px; }}
  .d128 {{ width: 128px; height: 128px; }}
</style>
</head>
<body data-theme="light">
<header>
  <div class="title-wrap">
    <h1>Inlay 图标库验收预览（{ui_count} 个 UI SVG + {doc_count} 组系统文档 SVG）</h1>
    <p>应用渲染截图、UI SVG 源稿和系统文档图标</p>
  </div>
  <div class="controls">
    <button id="themeBtn" onclick="toggleTheme()">切换深色主题</button>
    <label>图标前景色：
      <select id="inkSelect" onchange="setInk(this.value)">
        <option value="">默认中性墨色</option>
        <option value="#1769fc">Inlay 强调蓝 (#1769fc)</option>
        <option value="#b4551e">Rust 陶土橙 (#b4551e)</option>
        <option value="#2e8540">表格/脚本绿 (#2e8540)</option>
        <option value="#c4442e">Git 朱砂红 (#c4442e)</option>
      </select>
    </label>
  </div>
</header>
<main>
  <h2>应用渲染验收</h2>
  <p>截图使用 Inlay 默认主题和界面图标的逻辑尺寸。点击图片查看原始像素。</p>
  <section class="captures">
    {captures}
  </section>
  <h2>全部 UI SVG 的应用渲染</h2>
  <p>使用应用渲染器将每个 SVG 按统一尺寸绘制。</p>
  <section class="captures catalogue-captures">
    {catalogue_captures}
  </section>
  <h2>UI SVG 源稿（{ui_count} 个）</h2>
  <section class="grid">
    {ui_cards}
  </section>
  <h2>系统文档图标（{doc_count} 组）</h2>
  <section class="grid">
    {doc_cards}
  </section>
</main>
<script>
  function toggleTheme() {{
    const body = document.body;
    const dark = body.getAttribute('data-theme') === 'dark';
    body.setAttribute('data-theme', dark ? 'light' : 'dark');
    document.getElementById('themeBtn').textContent = dark ? '切换深色主题' : '切换浅色主题';
  }}
  function setInk(color) {{
    document.querySelectorAll('.box').forEach(el => {{
      el.style.color = color || '';
    }});
  }}
</script>
</body>
</html>
"##
    ))
}
