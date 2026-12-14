//! `layout` 的测试：命中的区域取靠前一条。

use super::*;

#[test]
fn hit_takes_the_first_region_under_the_point() {
    let regions = [
        (Rect::new(0.0, 0.0, 10.0, 10.0), 'a'),
        (Rect::new(5.0, 5.0, 10.0, 10.0), 'b'),
    ];
    assert_eq!(hit(&regions, 7.0, 7.0), Some('a'));
    assert_eq!(hit(&regions, 12.0, 12.0), Some('b'));
    assert_eq!(hit(&regions, 30.0, 30.0), None);
}

#[test]
fn search_parts_switches_to_compact_two_row_layout_below_340px() {
    let wide = Rect::new(0.0, 0.0, 488.0, BAR_HEIGHT);
    let wide_parts = SearchParts::new(wide);
    assert!(!wide_parts.compact);
    assert!(wide_parts.field.w >= SEARCH_FIELD_MIN);
    assert!(wide_parts.case_toggle.y < BAR_HEIGHT);
    assert_eq!(wide_parts.replace_field.w, 0.0);

    // 刚好处于 340px 阈值时仍保持单行且输入框不少于 90px。
    let edge = Rect::new(0.0, 0.0, SEARCH_COMPACT_WIDTH, BAR_HEIGHT);
    let edge_parts = SearchParts::new(edge);
    assert!(!edge_parts.compact);
    assert!(edge_parts.field.w >= SEARCH_FIELD_MIN);

    // 窄于 340px 时自动切换为紧凑两行：上行输入+关闭，下行选项+导航+过滤。
    let narrow = Rect::new(0.0, 0.0, 280.0, search_bar_height(280.0, 0.0));
    assert_eq!(narrow.h, 2.0 * BAR_HEIGHT);
    let parts = SearchParts::new(narrow);
    assert!(parts.compact);
    assert!(parts.field.w >= SEARCH_FIELD_MIN);
    assert!(parts.close.y < BAR_HEIGHT);
    assert!(parts.case_toggle.y >= BAR_HEIGHT);
    assert!(parts.prev.y >= BAR_HEIGHT);
    assert!(parts.filter.y >= BAR_HEIGHT);
    assert_eq!(parts.replace_field.w, 0.0);

    // 紧凑两行下再展开替换行时，替换行位于第三行。
    let narrow_replace = Rect::new(0.0, 0.0, 280.0, search_bar_height(280.0, 1.0));
    assert_eq!(narrow_replace.h, 3.0 * BAR_HEIGHT);
    let rparts = SearchParts::new(narrow_replace);
    assert!(rparts.compact);
    assert_eq!(rparts.replace_field.y, 2.0 * BAR_HEIGHT);
    assert!(rparts.replace_one.y >= 2.0 * BAR_HEIGHT);
    assert!(rparts.replace_all.y >= 2.0 * BAR_HEIGHT);
}

#[test]
fn search_bar_height_interpolates_replace_row_smoothly() {
    assert_eq!(search_bar_height(488.0, 0.0), BAR_HEIGHT);
    assert_eq!(search_bar_height(488.0, 0.5), (1.5 * BAR_HEIGHT).round());
    assert_eq!(search_bar_height(488.0, 1.0), 2.0 * BAR_HEIGHT);

    assert_eq!(search_bar_height(280.0, 0.0), 2.0 * BAR_HEIGHT);
    assert_eq!(search_bar_height(280.0, 0.5), (2.5 * BAR_HEIGHT).round());
    assert_eq!(search_bar_height(280.0, 1.0), 3.0 * BAR_HEIGHT);
}
