//! 差异视图标题栏：版本标题宽度预算、统计信息精简，以及按功能分组的右端工具图标。

use super::*;
use crate::app::{DIFF_TEXT_PAD, DiffParts, DiffTarget, Hover};
use crate::icons::Direction;
use inlay_editor::diff_view::{DiffView, LEFT, RIGHT};
use inlay_i18n::t;

/// 工具栏同组按钮之间的间距（逻辑像素）。
pub(super) const BUTTON_GAP: f32 = 2.0;
/// 工具栏分组细竖线的宽度（逻辑像素）。
pub(super) const GROUP_SEP_W: f32 = 1.0;
/// 工具栏分组细竖线左右各留出的空白（逻辑像素）。
pub(super) const GROUP_SEP_PAD: f32 = 4.0;
/// 工具栏分组细竖线的高度（逻辑像素）。
pub(super) const GROUP_SEP_H: f32 = 14.0;
/// 工具栏分组分隔槽的总宽度（左留白 + 1px 竖线 + 右留白）。
pub(super) const GROUP_SEP_SLOT: f32 = GROUP_SEP_PAD * 2.0 + GROUP_SEP_W;

/// 标题栏里一侧的标题至少要有的宽度（逻辑像素，含锁图标）；更窄时不写这一侧的标题。
pub(in crate::view::diff) const TITLE_MIN: f32 = 64.0;
/// 并排模式下为右栏版本标题预留的保底空间（逻辑像素，含左边距与可选锁图标）。
const RIGHT_TITLE_FLOOR: f32 = 96.0;
/// 单栏模式下为「旧版本 → 新版本」预留的保底空间（逻辑像素）。
const UNIFIED_TITLE_FLOOR: f32 = 180.0;
/// 主标题被截短时，仍保留完整 ` · {rest}` 后缀所需的主标题最小宽度（逻辑像素）。
const MAIN_MIN_WITH_SUFFIX: f32 = 48.0;

/// 标题栏统计区域的展示档位：宽裕时显示全部，较窄时优先精简增删行数，再窄时隐藏统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatsMode {
    Full,
    Compact,
    None,
}

/// 差异标题栏右端各控件的排版计划（按自右向左的绘制顺序组织功能组）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct HeaderPlan {
    /// 4 个功能组（自右向左）：`[折叠/布局/合并]`、`[←→ 文件导航]`、`[↑↓ 块导航]`、`[打开文件]`。
    groups: [Vec<DiffTarget>; 4],
    /// 是否绘制 SVG「视觉对比」胶囊按钮。
    svg_pill: bool,
    /// 统计信息的展示档位。
    stats: StatsMode,
}

/// 规划右端控件所需输入的宽度度量。
#[derive(Debug, Clone, Copy)]
struct HeaderMetrics {
    /// 右端可分配给控件与统计的舒适预算（为版本标题留出完整保底空间）。
    budget: f32,
    /// 保留标题最小可读宽度（`TITLE_MIN`）时的极限预算，用于决定是否保留主导航 `↑↓`。
    min_budget: f32,
    /// 两侧是否完全一致（决定统计显示「相同」还是 `当前 / 总数 +a −r`）。
    identical: bool,
    /// 统计区 `Full` 档位占用的宽度（含左右留白）。
    full_stats_w: f32,
    /// 统计区 `Compact` 档位（仅 `当前 / 总数`）占用的宽度（含左右留白）。
    compact_stats_w: f32,
    /// SVG「视觉对比」胶囊按钮占用的宽度（含右侧 4px 间距）；非 SVG 为 0。
    svg_pill_w: f32,
    /// 是否存在「打开文件」按钮。
    has_open: bool,
    /// 是否存在「上/下一个文件」导航按钮。
    has_files: bool,
    /// 是否存在「合并差异视图」切换按钮。
    has_combined: bool,
    single_sided: bool,
}

impl HeaderPlan {
    /// 按给定可用宽度和度量，逐步精简统计与次级图标，确保为版本标题留出保底显示空间。
    fn build(m: HeaderMetrics) -> Self {
        let mut plan = Self {
            groups: [
                {
                    let mut view_ops = Vec::with_capacity(3);
                    if m.has_combined {
                        view_ops.push(DiffTarget::Combined);
                    }
                    if !m.single_sided {
                        view_ops.push(DiffTarget::Layout);
                    }
                    view_ops.push(DiffTarget::Collapse);
                    view_ops
                },
                if m.has_files {
                    vec![DiffTarget::NextFile, DiffTarget::PreviousFile]
                } else {
                    Vec::new()
                },
                vec![DiffTarget::Next, DiffTarget::Previous],
                if m.has_open {
                    vec![DiffTarget::OpenFile]
                } else {
                    Vec::new()
                },
            ],
            svg_pill: m.svg_pill_w > 0.0,
            stats: StatsMode::Full,
        };

        if plan.width(&m) <= m.budget {
            return plan;
        }
        // 1. 优先精简统计：先隐藏 +added / −removed，保留「当前 / 总数」；一致时直接隐藏统计。
        if !m.identical {
            plan.stats = StatsMode::Compact;
            if plan.width(&m) <= m.budget {
                return plan;
            }
        }
        plan.stats = StatsMode::None;
        if plan.width(&m) <= m.budget {
            return plan;
        }

        // 2. 仍放不下时依次隐去次级图标：合并开关 → 折叠开关 → 打开文件 → 文件导航 → SVG 胶囊 → 布局 → 块导航。
        let drop_order: &[(usize, DiffTarget)] = &[
            (0, DiffTarget::Combined),
            (0, DiffTarget::Collapse),
            (3, DiffTarget::OpenFile),
        ];
        for &(group, target) in drop_order {
            plan.groups[group].retain(|&t| t != target);
            if plan.width(&m) <= m.budget {
                return plan;
            }
        }
        plan.groups[1].clear();
        if plan.width(&m) <= m.budget {
            return plan;
        }
        plan.svg_pill = false;
        if plan.width(&m) <= m.budget {
            return plan;
        }
        plan.groups[0].retain(|&t| t != DiffTarget::Layout);
        if plan.width(&m) <= m.min_budget {
            return plan;
        }
        plan.groups[2].clear();
        plan
    }

    /// 返回当前计划占用的总宽度（逻辑像素）。
    fn width(&self, m: &HeaderMetrics) -> f32 {
        let mut total = 0.0;
        let mut non_empty = 0usize;
        for group in &self.groups {
            if group.is_empty() {
                continue;
            }
            non_empty += 1;
            let count = group.len() as f32;
            total += count * BUTTON + (count - 1.0) * BUTTON_GAP;
        }
        if non_empty > 1 {
            total += (non_empty - 1) as f32 * GROUP_SEP_SLOT;
        }
        if self.svg_pill {
            total += m.svg_pill_w;
        }
        total += match self.stats {
            StatsMode::Full => m.full_stats_w,
            StatsMode::Compact => m.compact_stats_w,
            StatsMode::None => 0.0,
        };
        total
    }
}

/// 在工具栏右端从 `right` 起自右向左画一条 1px 细竖线分隔相邻功能组，返回新的右边界横坐标。
pub(super) fn draw_group_separator(
    frame: &mut Frame<'_>,
    p: &Palette,
    header: Rect,
    right: f32,
) -> f32 {
    let x = (right - GROUP_SEP_PAD - GROUP_SEP_W).round();
    let y = (header.y + (header.h - GROUP_SEP_H) / 2.0).round();
    frame.rect_clipped(
        Rect::new(x, y, GROUP_SEP_W, GROUP_SEP_H),
        0.0,
        p.separator,
        header,
    );
    right - GROUP_SEP_SLOT
}

/// 为「主标题 · 补充说明」（如「工作区 · 未保存」「HEAD · 7ca683c」）联合预算宽度：
/// 返回 `(主标题, 可选的「 · 补充说明」)`，确保总宽不超过 `budget` 且后缀绝不硬切半字。
fn fit_version_title_with<C>(
    ctx: &mut C,
    title: &str,
    budget: f32,
    measure: impl Fn(&mut C, &str) -> f32,
    truncate: impl Fn(&mut C, &str, f32) -> String,
) -> (String, Option<String>) {
    if budget <= 0.0 {
        return (String::new(), None);
    }
    let Some((main, rest)) = title.split_once(" · ") else {
        return (truncate(ctx, title, budget), None);
    };
    let suffix = format!(" · {rest}");
    let main_w = measure(ctx, main);
    let suffix_w = measure(ctx, &suffix);
    if main_w + suffix_w <= budget {
        return (main.to_owned(), Some(suffix));
    }
    if main_w <= budget {
        let sep_w = measure(ctx, " · ");
        let rest_room = budget - main_w - sep_w;
        if rest_room > 0.0 {
            let short = truncate(ctx, rest, rest_room);
            if !short.is_empty() && short != "…" {
                let fitted = format!(" · {short}");
                if main_w + measure(ctx, &fitted) <= budget + 0.5 {
                    return (main.to_owned(), Some(fitted));
                }
            }
        }
        return (main.to_owned(), None);
    }
    if budget - suffix_w >= MAIN_MIN_WITH_SUFFIX {
        let short_main = truncate(ctx, main, budget - suffix_w);
        if !short_main.is_empty() && short_main != "…" {
            return (short_main, Some(suffix));
        }
    }
    (truncate(ctx, main, budget), None)
}

/// 按当前画布与字号 `ui_size` 联合预算版本标题（`main` 与 ` · {rest}`）宽度。
pub(in crate::view::diff) fn fit_version_title(
    frame: &mut Frame<'_>,
    ui_size: f32,
    title: &str,
    budget: f32,
) -> (String, Option<String>) {
    fit_version_title_with(
        frame,
        title,
        budget,
        |frame, s| frame.measure(Font::ui(ui_size), s),
        |frame, s, max| truncate_end(frame, s, ui_size, max).into_owned(),
    )
}

/// 绘制标题栏：两侧版本标题、改动处数与增删行数，右端是按功能分组的导航与视图切换按钮。
pub(super) fn draw_header(
    app: &App,
    frame: &mut Frame<'_>,
    view: &DiffView,
    parts: &DiffParts,
    scroll: f64,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let p = &*app.palette;
    let header = parts.header;
    frame.surface(header, p.editor_bg);
    frame.rect(
        Rect::new(header.x, header.bottom() - 1.0, header.w, 1.0),
        p.separator,
    );

    let y = header.y + (header.h - BUTTON) / 2.0;
    let mut right = header.right() - 10.0;
    let open = view.file_path().map(|_| DiffTarget::OpenFile);
    // 提交视图中文件的差异：最右端是「合并差异视图」开关，打开后换成「未提交的更改」。
    let combined = app.diff_combinable().then_some(DiffTarget::Combined);
    let combined_on = app.config.git_combined_diff == Some(true);

    if view.shows_visual_media() {
        media::header::draw_media_header(
            app,
            frame,
            view,
            header,
            right,
            y,
            combined,
            combined_on,
            open,
            hits,
        );
        return;
    }

    // 预先度量统计项与 SVG 胶囊宽度，为右栏（或单栏双标题）保留保底显示空间。
    let small_font = Font::ui(app.fonts.ui_small);
    let identical = view.is_identical();
    let identical_label = if identical && app.diff_entry(view).is_some_and(|e| e.from.is_some()) {
        t!("git-combined-no-text-change")
    } else {
        t!("editor-diff-identical")
    };
    let (counter_text, added_text, removed_text) = if identical {
        (String::new(), String::new(), String::new())
    } else {
        let (added, removed) = view.stats();
        let at = view.current_hunk(scroll).unwrap_or(0);
        (
            format!("{} / {}", at + 1, view.hunks.len()),
            format!("+{added}"),
            format!("−{removed}"),
        )
    };
    let (full_stats_w, compact_stats_w) = if identical {
        let w = frame.measure(small_font, identical_label);
        (10.0 + w + 8.0, 0.0)
    } else {
        let cw = frame.measure(small_font, &counter_text);
        let aw = frame.measure(small_font, &added_text);
        let rw = frame.measure(small_font, &removed_text);
        (10.0 + rw + 8.0 + aw + 8.0 + cw + 8.0, 10.0 + cw + 8.0)
    };
    let svg_label = t!("git-diff-media-visual");
    let svg_pill_w = if view.is_svg() {
        4.0 + (frame.measure(small_font, svg_label) + 16.0).round()
    } else {
        0.0
    };

    let right_pane = &parts.panes[RIGHT];
    let right_start = match (view.is_unified(), right_pane.blame.w > 0.0) {
        (false, true) => right_pane.blame.x,
        _ => right_pane.text.x,
    };
    let title_floor_end = if view.is_unified() {
        (right_start + UNIFIED_TITLE_FLOOR).min(header.x + header.w * 0.55)
    } else {
        right_start + RIGHT_TITLE_FLOOR
    };
    let min_title_end = right_start + DIFF_TEXT_PAD + TITLE_MIN;
    let budget = (right - title_floor_end - 8.0).max(0.0);
    let min_budget = (right - min_title_end - 8.0).max(budget);
    let plan = HeaderPlan::build(HeaderMetrics {
        budget,
        min_budget,
        identical,
        full_stats_w,
        compact_stats_w,
        svg_pill_w,
        has_open: open.is_some(),
        has_files: app.diff_steps_files(),
        has_combined: combined.is_some(),
        single_sided: view.single_sided_text(),
    });

    // 右端自右向左按功能组绘制：`打开文件 | ↑↓ 块导航 | ←→ 文件导航 | 折叠/布局/合并`。
    let mut drawn_group = false;
    for group in &plan.groups {
        if group.is_empty() {
            continue;
        }
        if drawn_group {
            right = draw_group_separator(frame, p, header, right);
        }
        for (i, &target) in group.iter().enumerate() {
            if i > 0 {
                right -= BUTTON_GAP;
            }
            let rect = Rect::new(right - BUTTON, y, BUTTON, BUTTON);
            right = rect.x;
            draw_button(
                frame,
                p,
                rect,
                header,
                app.pointer.hover == Hover::Diff(target),
                target == DiffTarget::Combined && combined_on,
            );
            let c = center(rect);
            match target {
                DiffTarget::Previous => {
                    icons::chevron(frame, c, 8.0, Direction::Up, p.text_muted, rect)
                }
                DiffTarget::Next => {
                    icons::chevron(frame, c, 8.0, Direction::Down, p.text_muted, rect)
                }
                DiffTarget::PreviousFile => {
                    icons::chevron(frame, c, 8.0, Direction::Left, p.text_muted, rect)
                }
                DiffTarget::NextFile => {
                    icons::chevron(frame, c, 8.0, Direction::Right, p.text_muted, rect)
                }
                // 同提交视图文件行上的「打开文件」。
                DiffTarget::OpenFile => icons::open_file(frame, c, p.text_muted, rect),
                // 图标表示点击后切换到的布局。
                DiffTarget::Layout if view.is_unified() => {
                    icons::split(frame, c, p.text_muted, rect);
                }
                DiffTarget::Layout => icons::diff_inline(frame, c, p.text_muted, rect),
                DiffTarget::Combined if combined_on => icons::files(frame, c, 1.0, p.text, rect),
                DiffTarget::Combined => icons::files(frame, c, 1.0, p.text_muted, rect),
                _ if view.collapses() => icons::expand_all(frame, c, p.text_muted, rect),
                _ => icons::collapse_all(frame, c, p.text_muted, rect),
            }
            hits.push((rect, target));
        }
        drawn_group = true;
    }

    // SVG 源码差异默认保留全部文本操作，并在顶栏提供「视觉对比」切换按钮。
    if plan.svg_pill {
        right -= 4.0;
        right = media::header::draw_header_pill(
            app,
            frame,
            header,
            right,
            y,
            svg_label,
            DiffTarget::MediaVisualToggle,
            false,
            hits,
        );
    }

    // 按钮左侧为增删行数，再往左为当前处序号和总处数。
    match plan.stats {
        StatsMode::Full if identical => {
            right -= 10.0;
            let text = identical_label;
            let w = frame.measure(small_font, text);
            right -= w;
            ui_text_small(frame, app, right, header, text, p.text_muted, header);
        }
        StatsMode::Full => {
            right -= 10.0;
            let items = [
                (removed_text.as_str(), p.git_deleted),
                (added_text.as_str(), p.git_added),
                (counter_text.as_str(), p.text_muted),
            ];
            for (i, (text, color)) in items.into_iter().enumerate() {
                if i > 0 {
                    right -= 8.0;
                }
                let w = frame.measure(small_font, text);
                right -= w;
                ui_text_small(frame, app, right, header, text, color, header);
            }
        }
        StatsMode::Compact => {
            right -= 10.0;
            let w = frame.measure(small_font, &counter_text);
            right -= w;
            ui_text_small(
                frame,
                app,
                right,
                header,
                &counter_text,
                p.text_muted,
                header,
            );
        }
        StatsMode::None => {}
    }
    let stats_left = right - 8.0;

    // 两侧的标题分别从各自文字区的左边开始，右侧标题不遮挡统计；只读一侧的标题前显示锁图标。
    // 单栏只有一个文字区，两个标题依次排列，中间以箭头分隔。
    let mut after = None;
    for (side, pane) in parts.panes.iter().enumerate() {
        let title = if side == LEFT { &view.old } else { &view.new };
        let end = pane.text.right().min(stats_left);
        // 开着逐行追溯时右侧的文字区往右移了：标题从右半边（追溯一栏）的左边开始。
        let start = match (view.is_unified(), side) {
            (false, RIGHT) if pane.blame.w > 0.0 => pane.blame.x,
            _ => pane.text.x,
        };
        let clip = Rect::new(start, header.y, (end - start).max(0.0), header.h);
        let mut x = match after {
            Some(end) => ui_text(frame, app, end + 8.0, header, "→", p.text_dim, clip) + 8.0,
            None => start + DIFF_TEXT_PAD,
        };
        // 差异很窄、标题挤在统计前面写不下几个字时不写，不画出被截掉一半的字。
        if clip.right() - x < TITLE_MIN {
            continue;
        }
        if title.path.is_none() {
            icons::lock(
                frame,
                (x + 4.0, header.y + header.h / 2.0),
                p.text_dim,
                clip,
            );
            x += 15.0;
        }
        // 「HEAD · 7ca683c」「工作区 · 未保存」：前半部分表示版本，用正常字色；
        // 后半部分为补充说明，用淡色，联合预算宽度避免后缀被硬切半字。
        let budget = (clip.right() - x).max(0.0);
        let (main, rest) = fit_version_title(frame, app.fonts.ui, &title.title, budget);
        let mut end = ui_text(frame, app, x, header, &main, p.text, clip);
        if let Some(rest) = rest {
            end = ui_text(frame, app, end, header, &rest, p.text_dim, clip);
        }
        // 并排模式下标签页已展示当前文件名，左栏版本标题不再重复拼接 `repo_path`；
        // 单栏模式下在两个版本标题之后有余宽时再补充相对路径。
        if view.is_unified()
            && side == RIGHT
            && let Some(path) = view.repo_path.as_deref()
        {
            let root = app.git.root.as_deref();
            let relative = root
                .and_then(|root| path.strip_prefix(root).ok())
                .unwrap_or(path)
                .display()
                .to_string();
            let px = end + 12.0;
            if clip.right() - px >= TITLE_MIN {
                let shown = ellipsize(frame, &relative, app.fonts.ui_small, clip.right() - px);
                ui_text_small(frame, app, px, header, &shown, p.text_dim, clip);
            }
        }
        after = view.is_unified().then_some(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 等宽近似测量：每个字符 8px，便于确定性验证宽度预算逻辑。
    fn mono_measure(_: &mut (), s: &str) -> f32 {
        s.chars().count() as f32 * 8.0
    }

    /// 对应 `truncate_end` 的确定性裁剪实现。
    fn mono_truncate(ctx: &mut (), s: &str, max: f32) -> String {
        if mono_measure(ctx, s) <= max {
            return s.to_owned();
        }
        let slots = (max / 8.0).floor() as usize;
        if slots == 0 {
            return String::new();
        }
        if slots == 1 {
            return "…".to_owned();
        }
        let mut out: String = s.chars().take(slots - 1).collect();
        out.push('…');
        out
    }

    #[test]
    fn header_plan_groups_and_sheds_stats_before_primary_icons() {
        let full_m = HeaderMetrics {
            budget: 420.0,
            min_budget: 440.0,
            identical: false,
            full_stats_w: 118.0,
            compact_stats_w: 48.0,
            svg_pill_w: 0.0,
            has_open: true,
            has_files: true,
            has_combined: true,
            single_sided: false,
        };
        let wide = HeaderPlan::build(full_m);
        assert_eq!(wide.stats, StatsMode::Full);
        assert_eq!(
            wide.groups,
            [
                vec![
                    DiffTarget::Combined,
                    DiffTarget::Layout,
                    DiffTarget::Collapse
                ],
                vec![DiffTarget::NextFile, DiffTarget::PreviousFile],
                vec![DiffTarget::Next, DiffTarget::Previous],
                vec![DiffTarget::OpenFile],
            ]
        );

        // 中等宽度：优先精简增删行数统计，保留全部 8 个图标和 `1 / N` 块序号。
        let medium = HeaderPlan::build(HeaderMetrics {
            budget: 280.0,
            min_budget: 300.0,
            ..full_m
        });
        assert_eq!(medium.stats, StatsMode::Compact);
        assert_eq!(medium.groups, wide.groups);
        assert!(medium.width(&full_m) <= 280.0);

        // 窄宽：先隐藏全部统计，再隐去合并/折叠等次级图标，始终保留块导航与标题保底。
        let narrow = HeaderPlan::build(HeaderMetrics {
            budget: 170.0,
            min_budget: 190.0,
            ..full_m
        });
        assert_eq!(narrow.stats, StatsMode::None);
        assert!(!narrow.groups[0].contains(&DiffTarget::Combined));
        assert_eq!(
            narrow.groups[2],
            vec![DiffTarget::Next, DiffTarget::Previous]
        );
        assert!(narrow.width(&full_m) <= 170.0);
    }

    #[test]
    fn version_title_budgets_main_and_suffix_without_half_cut() {
        let mut unit = ();
        // 宽裕时完整保留主标题与后缀。
        let (main, rest) = fit_version_title_with(
            &mut unit,
            "工作区 · 未保存",
            120.0,
            mono_measure,
            mono_truncate,
        );
        assert_eq!(main, "工作区");
        assert_eq!(rest.as_deref(), Some(" · 未保存"));

        // 仅够主标题 + 部分后缀时，后缀干净截断并带省略号，总宽不超预算。
        let (main, rest) = fit_version_title_with(
            &mut unit,
            "工作区 · 未保存",
            64.0,
            mono_measure,
            mono_truncate,
        );
        assert_eq!(main, "工作区");
        assert_eq!(rest.as_deref(), Some(" · 未…"));
        assert!(
            mono_measure(&mut unit, &main) + mono_measure(&mut unit, rest.as_deref().unwrap())
                <= 64.0
        );

        // 余宽连 ` · ` + 1 字都放不下时，干净省略后缀，不留孤立的 ` · ` 或半字。
        let (main, rest) = fit_version_title_with(
            &mut unit,
            "工作区 · 未保存",
            40.0,
            mono_measure,
            mono_truncate,
        );
        assert_eq!(main, "工作区");
        assert_eq!(rest, None);

        // 长分支名 + 短提交号在预算足够时保留短提交号并截短分支名。
        let (main, rest) = fit_version_title_with(
            &mut unit,
            "feature/very-long-branch · 7ca683c",
            160.0,
            mono_measure,
            mono_truncate,
        );
        assert_eq!(rest.as_deref(), Some(" · 7ca683c"));
        assert!(main.ends_with('…'));
        assert!(
            mono_measure(&mut unit, &main) + mono_measure(&mut unit, rest.as_deref().unwrap())
                <= 160.0
        );
    }
}
