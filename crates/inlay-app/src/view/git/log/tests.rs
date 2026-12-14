//! 日志中的筛选文字匹配与提交图连线测试。

use super::*;

#[test]
fn filter_matches_ignore_case_and_do_not_overlap() {
    assert_eq!(matches("Fix fix FIX", "fix"), [0..3, 4..7, 8..11]);
    assert_eq!(matches("aaaa", "aa"), [0..2, 2..4]);
    assert_eq!(matches("修复登录：登录失败", "登录"), [6..12, 15..21]);
    assert!(matches("anything", "").is_empty());
    assert!(matches("short", "shorter").is_empty());
}

/// 原来逐行往上下查找的算法，作为对照。
fn long_cuts_by_row(view: &LogView, row: usize, shown: Option<u32>) -> Vec<(usize, Cut)> {
    let Some(graph) = view.graph.get(row) else {
        return Vec::new();
    };
    let through = |r: usize, lane: usize, line: u32| {
        view.graph.get(r).is_some_and(|g| {
            let straight =
                |s: &inlay_core::graph::Segment| s.from == lane && s.to == lane && s.line == line;
            g.lane != lane && g.up.iter().any(straight) && g.down.iter().any(straight)
        })
    };
    let mut cuts = Vec::new();
    for s in (graph.up.iter()).filter(|s| s.from == s.to && s.to != graph.lane) {
        if shown == Some(s.line) || !through(row, s.to, s.line) {
            continue;
        }
        let (lane, line) = (s.to, s.line);
        let above = (1..=LONG_EDGE)
            .take_while(|&d| row >= d && through(row - d, lane, line))
            .count();
        let below = (1..=LONG_EDGE)
            .take_while(|&d| {
                through(row + d, lane, line) || (!view.complete && row + d >= view.graph.len())
            })
            .count();
        if above + below + 1 < LONG_EDGE {
            continue;
        }
        let cut = match (above, below) {
            (a, _) if a == LONG_STUB - 1 => Cut::Down,
            (_, b) if b == LONG_STUB - 1 => Cut::Up,
            (a, b) if a >= LONG_STUB && b >= LONG_STUB => Cut::Hidden,
            _ => continue,
        };
        cuts.push((lane, cut));
    }
    cuts
}

/// 一次算出可见各行的长连线，与逐行查找的结果相同：任意一段可见范围、取完与没取完的日志、
/// 高亮或不高亮一条线。
#[test]
fn long_cuts_for_a_window_match_the_row_by_row_result() {
    // 12 条长期并行的分支，每轮各提交一次，每 7 轮把其中几条合并进主线。
    let mut graph = inlay_core::graph::Graph::new();
    let mut rows = Vec::new();
    let mut tips: Vec<String> = Vec::new();
    let mut n = 0;
    let mut commits: Vec<(String, Vec<String>)> = Vec::new();
    let mut add = |parents: Vec<String>, commits: &mut Vec<(String, Vec<String>)>| {
        n += 1;
        let oid = format!("{n:040}");
        commits.push((oid.clone(), parents));
        oid
    };
    let mut main = add(Vec::new(), &mut commits);
    for _ in 0..12 {
        tips.push(add(vec![main.clone()], &mut commits));
    }
    for round in 0..90 {
        for tip in &mut tips {
            *tip = add(vec![tip.clone()], &mut commits);
        }
        if round % 7 == 6 {
            for tip in tips.iter().step_by(3) {
                main = add(vec![main.clone(), tip.clone()], &mut commits);
            }
        }
    }
    // 日志里新的在前。
    for (oid, parents) in commits.iter().rev() {
        rows.push(graph.push(oid, parents));
    }
    let mut view = LogView::new();
    view.graph = rows;
    let all = long_cuts(&view, 0..view.graph.len(), None);
    assert!(all.iter().flatten().any(|(_, cut)| *cut == Cut::Hidden));
    for complete in [true, false] {
        view.complete = complete;
        for shown in [None, Some(0), Some(3)] {
            for start in (0..view.graph.len()).step_by(37) {
                let range = start..(start + 45).min(view.graph.len());
                let cuts = long_cuts(&view, range.clone(), shown);
                for (i, row) in range.enumerate() {
                    assert_eq!(cuts[i], long_cuts_by_row(&view, row, shown), "row {row}");
                }
            }
        }
    }
}

/// 详情文件列表与差异文件侧栏的增删统计：省略为 0 的一侧，按实际宽度动态计算文件名截断右界，
/// 3–4 位增删数字和二进制文案均不压盖文件名。
#[test]
fn file_stat_layout_omits_zero_sides_and_binds_name_right_dynamically() {
    use super::files::{FileStatLayout, ROW_PAD, STAT_INSET, STAT_NAME_GAP, STAT_PAIR_GAP};

    let palette = &crate::theme::DARK;
    let row = Rect::new(0.0, 0.0, 260.0, 26.0);
    let left = 24.0;
    let measure = |text: &str| text.chars().count() as f32 * 7.0;

    let added_only = FileStatLayout::build(Some((42, 0)), palette, measure);
    assert_eq!(added_only.parts.len(), 1);
    assert_eq!(added_only.parts[0].0, "+42");
    assert_eq!(added_only.width, 21.0);
    assert_eq!(
        added_only.name_right(row, left),
        row.right() - STAT_INSET - 21.0 - STAT_NAME_GAP
    );

    let removed_only = FileStatLayout::build(Some((0, 12)), palette, measure);
    assert_eq!(removed_only.parts.len(), 1);
    assert_eq!(removed_only.parts[0].0, "−12");

    let large = FileStatLayout::build(Some((1234, 5678)), palette, measure);
    assert_eq!(large.parts.len(), 2);
    assert_eq!(large.parts[0].0, "+1234");
    assert_eq!(large.parts[1].0, "−5678");
    let expected_w = 35.0 + STAT_PAIR_GAP + 35.0;
    assert_eq!(large.width, expected_w);
    let stat_left = row.right() - STAT_INSET - large.width;
    assert!(large.name_right(row, left) + STAT_NAME_GAP <= stat_left + 0.01);
    assert!(large.name_right(row, left) < added_only.name_right(row, left));

    let zero = FileStatLayout::build(Some((0, 0)), palette, measure);
    assert!(zero.parts.is_empty());
    assert_eq!(zero.width, 0.0);
    assert_eq!(zero.name_right(row, left), row.right() - ROW_PAD);

    let binary = FileStatLayout::build(None, palette, measure);
    assert_eq!(binary.parts.len(), 1);
    assert_eq!(binary.parts[0].0, t!("git-log-file-binary"));
    assert_eq!(
        binary.name_right(row, left),
        row.right() - STAT_INSET - binary.width - STAT_NAME_GAP
    );
}

/// 顶部筛选栏排版：未激活项省略值文字；空间收紧时优先压缩或让出未激活下拉，保住已激活筛选值。
#[test]
fn fit_pill_specs_compresses_inactive_pills_before_active_values() {
    let all_inactive = [
        PillSpec {
            key: LogPill::Branch,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
        PillSpec {
            key: LogPill::Author,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
        PillSpec {
            key: LogPill::Date,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
        PillSpec {
            key: LogPill::Path,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
    ];
    let normal = fit_pill_specs(&all_inactive, 400.0);
    assert_eq!(normal.len(), 4);
    assert!(normal.iter().all(|p| !p.show_value));

    let one_active = [
        PillSpec {
            key: LogPill::Branch,
            active: true,
            name_w: 24.0,
            value_w: 110.0,
        },
        PillSpec {
            key: LogPill::Author,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
        PillSpec {
            key: LogPill::Date,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
        PillSpec {
            key: LogPill::Path,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
    ];
    // 刚好需要压缩未激活项即可保住已激活项完整值宽度（170 + 3*44 + 16 = 318，普通态 170 + 3*54 + 16 = 348）。
    let mid = fit_pill_specs(&one_active, 325.0);
    assert_eq!(mid.len(), 4);
    assert!(mid[0].show_value);
    assert_eq!(mid[0].width, 10.0 + 24.0 + 6.0 + 110.0 + 20.0);
    assert!(mid[1].width < 10.0 + 24.0 + 20.0);

    // 更窄时优先让出右侧未激活项，保住已激活「分支」及其值不被抹成无值标签。
    let tight = fit_pill_specs(&one_active, 195.0);
    assert!(tight.len() < 4);
    assert_eq!(tight[0].key, LogPill::Branch);
    assert!(tight[0].show_value);
    let total: f32 = tight.iter().map(|p| p.width + 4.0).sum();
    assert!(total <= 195.0, "total={total}");

    // 多个已激活项：短值保留完整宽度，长值按剩余空间截短，两者均保留值且总宽严格不超预算。
    let two_active = [
        PillSpec {
            key: LogPill::Branch,
            active: true,
            name_w: 24.0,
            value_w: 150.0,
        },
        PillSpec {
            key: LogPill::Author,
            active: true,
            name_w: 24.0,
            value_w: 24.0,
        },
        PillSpec {
            key: LogPill::Date,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
        PillSpec {
            key: LogPill::Path,
            active: false,
            name_w: 24.0,
            value_w: 0.0,
        },
    ];
    for room in [180.3, 195.7, 210.0, 233.1, 260.4] {
        let split = fit_pill_specs(&two_active, room);
        let branch = split.iter().find(|p| p.key == LogPill::Branch).unwrap();
        let author = split.iter().find(|p| p.key == LogPill::Author).unwrap();
        assert!(branch.show_value && author.show_value, "room={room}");
        let used: f32 = split.iter().map(|p| p.width + 4.0).sum();
        assert!(used <= room, "room={room}, used={used}");
    }
}
