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
            '+' => &[&[(0.0, 3.0), (2.5, 3.0)], &[(1.25, 1.75), (1.25, 4.25)]],
            _ => &[],
        };
        let width = if ch == '+' { 2.5 } else { 4.0 };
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

fn meta_of(stem: &str) -> Meta {
    match stem {
        "inline-math" => Meta {
            title: "行内公式 InlineMath",
            group: "9 组语义重绘",
            reason: "原 |×| 易被误认为绝对值/行列式；改为直观的带角标公式 x²",
            before: Some(IconName::InlineMath),
            legacy_text: None,
        },
        "highlight" => Meta {
            title: "高亮文本 Highlight",
            group: "9 组语义重绘",
            reason: "原带底线 A 易与「字体颜色」混淆；改为斜握荧光笔与底色带",
            before: Some(IconName::Highlight),
            legacy_text: None,
        },
        "code-block" => Meta {
            title: "代码块 CodeBlock",
            group: "9 组语义重绘",
            reason: "原与行内代码共用 </> 无法区分；改为带微填充圆角框内的 </>",
            before: Some(IconName::Code),
            legacy_text: None,
        },
        "worktree" => Meta {
            title: "工作树 Worktree",
            group: "9 组语义重绘",
            reason: "原双框连线与流程图 Diagram 撞脸；改为带标签的目录分叉隐喻",
            before: Some(IconName::Worktree),
            legacy_text: None,
        },
        "folders" => Meta {
            title: "多目录/项目 Folders",
            group: "9 组语义重绘",
            reason: "原丢掉了目录标签与折叠卡片雷同；改为清晰双层带 tab 叠放目录",
            before: Some(IconName::Folders),
            legacy_text: None,
        },
        "compare" => Meta {
            title: "并排比较 Compare",
            group: "9 组语义重绘",
            reason: "原两栏极短横线缩小时近乎杂点；改为左 -（微填充）右 + 的 Diff 分栏",
            before: Some(IconName::Compare),
            legacy_text: None,
        },
        "callout" => Meta {
            title: "提示块 Callout",
            group: "9 组语义重绘",
            reason: "原大圆角方框里的 i 与 Info 难分；改为左侧粗竖条 + 内容卡，呼应实际排版",
            before: Some(IconName::Callout),
            legacy_text: None,
        },
        "table-of-contents" => Meta {
            title: "文章目录 TOC",
            group: "9 组语义重绘",
            reason: "原四道缩进线与 Format 几乎双胞胎；改为层级实心圆点 + 缩进大纲",
            before: Some(IconName::TableOfContents),
            legacy_text: None,
        },
        "open-files" => Meta {
            title: "仅已打开文件 OpenFiles",
            group: "9 组语义重绘",
            reason: "原复用 FileOpen 折角纸+右上箭头；改为多标签页编辑器轮廓",
            before: Some(IconName::FileOpen),
            legacy_text: None,
        },
        "external-link" => Meta {
            title: "外部打开 External",
            group: "9 组语义重绘",
            reason: "原用裸 ArrowUpRight 与 Git 推送箭头同形；改为带框出角箭头",
            before: Some(IconName::ArrowUpRight),
            legacy_text: None,
        },
        "sidebar" => Meta {
            title: "侧栏展开 Sidebar",
            group: "窗框家族",
            reason: "圆角收敛为 r=2.5，左侧栏区域铺 14% 微填充，位置一目了然",
            before: Some(IconName::Sidebar),
            legacy_text: None,
        },
        "sidebar-collapsed" => Meta {
            title: "侧栏收起 SidebarCollapsed",
            group: "窗框家族",
            reason: "同框体 r=2.5，保持空白内腔 + 短收起把手，与展开态形成清晰对比",
            before: Some(IconName::SidebarCollapsed),
            legacy_text: None,
        },
        "panel-bottom" => Meta {
            title: "底部面板 PanelBottom",
            group: "窗框家族",
            reason: "同套窗框与 r=2.5 圆角，底部面板区铺 14% 微填充",
            before: Some(IconName::PanelBottom),
            legacy_text: None,
        },
        "panel-right" => Meta {
            title: "右侧面板 PanelRight",
            group: "窗框家族",
            reason: "同套窗框与 r=2.5 圆角，右侧面板区铺 14% 微填充",
            before: Some(IconName::PanelRight),
            legacy_text: None,
        },
        "panel-bottom-to-editor" => Meta {
            title: "底部面板移至编辑区",
            group: "窗框家族",
            reason: "底部面板微填充 + 居中向上移出箭头（x=12）",
            before: Some(IconName::PanelBottomToEditor),
            legacy_text: None,
        },
        "panel-right-to-editor" => Meta {
            title: "右侧面板移至编辑区",
            group: "窗框家族",
            reason: "右侧面板微填充 + 居中向左移出箭头（y=12）",
            before: Some(IconName::PanelRightToEditor),
            legacy_text: None,
        },
        "split-view" => Meta {
            title: "左右分栏 SplitView",
            group: "窗框家族",
            reason: "中线严格对齐 x=12（消除 11.69 偏移），右侧预览区铺微填充",
            before: Some(IconName::SplitView),
            legacy_text: None,
        },
        "single-column" => Meta {
            title: "上下单栏 SingleColumn",
            group: "窗框家族",
            reason: "中线严格对齐 y=12，下半部分铺微填充",
            before: Some(IconName::SingleColumn),
            legacy_text: None,
        },
        "floating-window" => Meta {
            title: "悬浮对话框 FloatingWindow",
            group: "窗框家族",
            reason: "r=2.5 外框内嵌 r=1.5 居中浮窗卡片并铺 14% 微填充",
            before: Some(IconName::FloatingWindow),
            legacy_text: None,
        },
        "folder" => Meta {
            title: "目录 Folder",
            group: "目录与文件母版",
            reason: "统一 r=2.2 圆角与平滑斜肩标签，主体铺 14% 微填充",
            before: Some(IconName::Folder),
            legacy_text: None,
        },
        "folder-open" => Meta {
            title: "展开目录 FolderOpen",
            group: "目录与文件母版",
            reason: "与 Folder 对齐标签比例与宽幅，前翻盖铺 14% 微填充",
            before: Some(IconName::FolderOpen),
            legacy_text: None,
        },
        "folder-plus" => Meta {
            title: "新建目录 FolderPlus",
            group: "目录与文件母版",
            reason: "与 Folder 共用完全一致的外形与标签比例（消除原有大小跳变）",
            before: Some(IconName::FolderPlus),
            legacy_text: None,
        },
        "file" => Meta {
            title: "文件母版 File",
            group: "目录与文件母版",
            reason: "统一 r=2.2 圆角与折角斜线母版，纸面铺 14% 微填充",
            before: Some(IconName::File),
            legacy_text: None,
        },
        "file-plus" => Meta {
            title: "新建文件 FilePlus",
            group: "目录与文件母版",
            reason: "共用 File 母版轮廓与折角线（补齐原缺失折角与圆角对齐）",
            before: Some(IconName::FilePlus),
            legacy_text: None,
        },
        "file-open" => Meta {
            title: "打开文件 FileOpen",
            group: "目录与文件母版",
            reason: "共用 File 母版轮廓与折角线，内嵌出角箭头",
            before: Some(IconName::FileOpen),
            legacy_text: None,
        },
        "file-text" => Meta {
            title: "文本文档 FileText",
            group: "目录与文件母版",
            reason: "共用 File 母版轮廓与折角线，内嵌三道对齐文本行",
            before: Some(IconName::FileText),
            legacy_text: None,
        },
        "file-binary" => Meta {
            title: "二进制文件 FileBinary",
            group: "目录与文件母版",
            reason: "共用 File 母版轮廓与折角线，内嵌 2×3 实心点阵",
            before: Some(IconName::FileBinary),
            legacy_text: None,
        },
        "ignored-files" => Meta {
            title: "被忽略文件 IgnoredFiles",
            group: "目录与文件母版",
            reason: "共用 File 母版轮廓与折角线，斜线贯穿更利落",
            before: Some(IconName::IgnoredFiles),
            legacy_text: None,
        },
        "contrast" => Meta {
            title: "外观主题 Contrast",
            group: "实心替换 Hack",
            reason: "用真正的半圆实心填充取代 5 道同心圆弧排线 hack",
            before: Some(IconName::Contrast),
            legacy_text: None,
        },
        "containers" => Meta {
            title: "容器/Docker Containers",
            group: "实心替换 Hack",
            reason: "用 5 个实心圆角方块取代 15 条横线堆叠 hack",
            before: Some(IconName::Containers),
            legacy_text: None,
        },
        "keyboard" => Meta {
            title: "快捷键 Keyboard",
            group: "实心替换 Hack",
            reason: "用 8 个实心圆角键帽取代 16 条 0.3 格短线 hack，外壳铺微填充",
            before: Some(IconName::Keyboard),
            legacy_text: None,
        },
        "lang-rs" => Meta {
            title: "Rust 语言缩写 RS",
            group: "圆润语言缩写",
            reason: "将 4×6 硬折线重绘为带真实圆弧与 S 曲线的定制矢量字标",
            before: None,
            legacy_text: Some("RS"),
        },
        "lang-ts" => Meta {
            title: "TypeScript 语言缩写 TS",
            group: "圆润语言缩写",
            reason: "将硬折线重绘为平滑 S 曲线，字宽与重心统一",
            before: None,
            legacy_text: Some("TS"),
        },
        "lang-cpp" => Meta {
            title: "C++ 语言缩写 C++",
            group: "圆润语言缩写",
            reason: "将八边形切角 C 重绘为圆润弧线 C 与对齐双加号",
            before: None,
            legacy_text: Some("C++"),
        },
        "git-branch" => Meta {
            title: "Git 分支 GitBranch",
            group: "Git 核心与拓扑",
            reason: "补齐主干顶节点形成均衡三节点拓扑，圆点铺 14% 微填充，与 Worktree/Commit 成套",
            before: Some(IconName::GitBranch),
            legacy_text: None,
        },
        "commit" => Meta {
            title: "Git 提交 Commit",
            group: "Git 核心与拓扑",
            reason: "居中提交节点铺 14% 微填充，与 GitBranch、Fetch/Pull/Push 共享同一节点语言",
            before: Some(IconName::Commit),
            legacy_text: None,
        },
        "cloud" => Meta {
            title: "远程分支 Cloud",
            group: "Git 核心与拓扑",
            reason: "平滑云朵轮廓 + 14% 微填充，在 9px 徽章下更稳重易认",
            before: Some(IconName::Cloud),
            legacy_text: None,
        },
        "tag" => Meta {
            title: "标签 Tag",
            group: "Git 核心与拓扑",
            reason: "圆润左尖端 + 实心挂孔点 + 14% 牌面微填充，小尺寸不糊",
            before: Some(IconName::Tag),
            legacy_text: None,
        },
        "git-fetch" => Meta {
            title: "获取 GitFetch",
            group: "Git 同步三件套",
            reason: "独立点线向下箭头 + 底部提交节点，统一同步栏空闲获取与分支选择器获取操作，不再与 Sync 混用",
            before: Some(IconName::Sync),
            legacy_text: None,
        },
        "git-pull" => Meta {
            title: "拉取 GitPull",
            group: "Git 同步三件套",
            reason: "实线向下箭头落入提交节点，统一同步栏与分支/历史列表的拉取隐喻",
            before: Some(IconName::ArrowDownLeft),
            legacy_text: None,
        },
        "git-push" => Meta {
            title: "推送 GitPush",
            group: "Git 同步三件套",
            reason: "实线向上箭头从提交节点升起，统一推送隐喻且不再与外链箭头撞形",
            before: Some(IconName::ArrowUpRight),
            legacy_text: None,
        },
        "download-line" => Meta {
            title: "下载 DownloadLine",
            group: "通用操作",
            reason: "保留清晰通用下载箭头与底托盘（用于应用更新与引导页下载）",
            before: Some(IconName::DownloadLine),
            legacy_text: None,
        },
        "rollback" => Meta {
            title: "回滚/放弃改动 Rollback",
            group: "Git 操作与同步",
            reason: "用平滑 180° 半圆弧 U 形回折箭头取代原 3 段折线硬切角",
            before: Some(IconName::Rollback),
            legacy_text: None,
        },
        "refresh" => Meta {
            title: "刷新 Refresh",
            group: "Git 操作与同步",
            reason: "同心 r=8 圆弧与利落切向箭头，与 Sync/History 半径完全一致",
            before: Some(IconName::Refresh),
            legacy_text: None,
        },
        "sync" => Meta {
            title: "同步 Sync",
            group: "Git 操作与同步",
            reason: "严格中心对称的双 r=8 圆弧与一致箭头翼展，旋转动画零晃动",
            before: Some(IconName::Sync),
            legacy_text: None,
        },
        "history" => Meta {
            title: "提交历史 History",
            group: "Git 操作与同步",
            reason: "半径由 8.5 统一至 8.0（消除斜折台阶），表盘叠 14% 微填充",
            before: Some(IconName::History),
            legacy_text: None,
        },
        "collapse-all" => Meta {
            title: "全部折叠 CollapseAll",
            group: "Git 列表与工具",
            reason: "与 ExpandAll 严格同宽同圆角（r=2.5 + 14% 微填充），原地切换零跳变",
            before: Some(IconName::CollapseAll),
            legacy_text: None,
        },
        "expand-all" => Meta {
            title: "全部展开 ExpandAll",
            group: "Git 列表与工具",
            reason: "与 CollapseAll 严格同宽同圆角（r=2.5 + 14% 微填充），原地切换零跳变",
            before: Some(IconName::ExpandAll),
            legacy_text: None,
        },
        "sparkle" => Meta {
            title: "AI 生成提交说明 Sparkle",
            group: "Git 列表与工具",
            reason: "大四角星铺 14% 微填充 + 右上实心小星点缀，视觉更有聚焦感",
            before: Some(IconName::Sparkle),
            legacy_text: None,
        },
        "list" => Meta {
            title: "列表视图 List",
            group: "Git 列表与工具",
            reason: "左侧 3 个圆点由空心描边改为实心圆点，与 TOC 风格一致",
            before: Some(IconName::List),
            legacy_text: None,
        },
        "list-tree" => Meta {
            title: "树形视图 ListTree",
            group: "Git 列表与工具",
            reason: "主干底端加入圆角转折，与整体圆润线条气质一致",
            before: Some(IconName::ListTree),
            legacy_text: None,
        },
        "trash" => Meta {
            title: "删除储藏 Trash",
            group: "Git 列表与工具",
            reason: "统一 r=2.2 圆角与桶身 14% 微填充",
            before: Some(IconName::Trash),
            legacy_text: None,
        },
        "arrow-left-right" => Meta {
            title: "交换比较两方 Swap",
            group: "Git 列表与工具",
            reason: "对称双横箭头与统一箭头翼展",
            before: Some(IconName::ArrowLeftRight),
            legacy_text: None,
        },
        "lock" => Meta {
            title: "锁定 Lock",
            group: "锁家族统一",
            reason: "与 LockKeyhole/Unlock 统一锁身宽度与 r=2.2 圆角并铺 14% 微填充",
            before: Some(IconName::Lock),
            legacy_text: None,
        },
        "lock-keyhole" => Meta {
            title: "带锁孔锁定 LockKeyhole",
            group: "锁家族统一",
            reason: "与 Unlock 严格同尺寸同圆角，锁孔顶部实心点更清晰",
            before: Some(IconName::LockKeyhole),
            legacy_text: None,
        },
        "unlock" => Meta {
            title: "解锁 Unlock",
            group: "锁家族统一",
            reason: "与 LockKeyhole 共享完全一致的锁身，仅锁梁开启，切换零抖动",
            before: Some(IconName::Unlock),
            legacy_text: None,
        },
        _ => Meta {
            title: "UI 图标",
            group: "其他",
            reason: "",
            before: None,
            legacy_text: None,
        },
    }
}

/// 生成交互式对比与多尺寸验收 HTML 预览页。
pub(super) fn build_preview_html(icons: &[ParsedIcon], file_icons_dir: &Path) -> String {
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
        <div class="cell"><span class="box s24">{before_svg}</span><small>24px (2×)</small></div>
        <div class="cell"><span class="box s48">{before_svg}</span><small>48px (4×)</small></div>
      </div>
    </div>
    <div class="col after">
      <div class="col-label">改后 After（轻双色 SVG）</div>
      <div class="sizes">
        <div class="cell"><span class="box s12">{after_svg}</span><small>12px</small></div>
        <div class="cell"><span class="box s16">{after_svg}</span><small>16px</small></div>
        <div class="cell"><span class="box s24">{after_svg}</span><small>24px (2×)</small></div>
        <div class="cell"><span class="box s48">{after_svg}</span><small>48px (4×)</small></div>
      </div>
    </div>
  </div>
</article>"#,
            group = meta.group,
            title = meta.title,
            stem = icon.stem,
            reason = meta.reason,
        );
    }

    let mut doc_cards = String::new();
    for (stem, title, desc) in [
        (
            "rust",
            "Rust 文档 (rust.svg / rust-small.svg)",
            "暖米宣纸面 + 深炭墨底带；RS 由 <text> 转为圆润纯 <path>，小图通过 <clipPath> 消除右缝",
        ),
        (
            "config",
            "配置文档 (config.svg / config-small.svg)",
            "隐喻从旧滑块统一为齿轮（对齐软件内 FileGlyph::Config），小图通过 <clipPath> 消除右缝",
        ),
        (
            "project",
            "项目文档 (project.svg / project-small.svg)",
            "隐喻对齐软件内 folders.svg 叠放带标签目录，小图通过 <clipPath> 消除右缝",
        ),
    ] {
        let large =
            std::fs::read_to_string(file_icons_dir.join(format!("{stem}.svg"))).unwrap_or_default();
        let small = std::fs::read_to_string(file_icons_dir.join(format!("{stem}-small.svg")))
            .unwrap_or_default();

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
        );
    }

    let ui_count = icons.len();
    format!(
        r##"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Inlay 图标库验收预览（{ui_count} 个 UI SVG + 3 组系统文档 SVG）</title>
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
    <h1>Inlay 图标库验收预览（{ui_count} 个 UI SVG + 3 组系统文档 SVG）</h1>
    <p>左列为原版（cpui-icons / 折线字母），右列为新版轻双色（Duotone）SVG；下方为暖纸炭墨系统文档图标多尺寸预览</p>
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
  <h2>一、产品内 UI 小图标（{ui_count} 个样板与同族全集）</h2>
  <section class="grid">
    {ui_cards}
  </section>
  <h2>二、系统级文档图标（3 组样板）</h2>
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
    )
}
