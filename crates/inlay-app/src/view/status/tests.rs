//! 状态栏的测试：内置主题的读数对比度、分支名与提交数的拆分。

use super::*;

#[test]
fn branch_text_splits_into_name_counts_and_the_rest() {
    let split = |text| {
        let (name, counts, rest) = branch_parts(text);
        let counts: Vec<_> = counts.into_iter().map(|c| (c.text, c.side)).collect();
        (name, counts, rest)
    };
    use git::track::Side::{Ahead, Behind};
    assert_eq!(
        split("main ↓2 ↑3 · fetching"),
        (
            "main",
            vec![("↓2".into(), Behind), ("↑3".into(), Ahead)],
            " · fetching"
        )
    );
    assert_eq!(
        split("(abc1234) ↑1"),
        ("(abc1234)", vec![("↑1".into(), Ahead)], "")
    );
    assert_eq!(split("main · rebasing"), ("main", vec![], " · rebasing"));
}

#[test]
fn status_text_is_readable_on_the_window_frame() {
    use crate::theme::{Themes, contrast};

    let themes = Themes::built_in();
    for theme in themes.list(false).iter().chain(themes.list(true)) {
        let p = theme.palette();
        let muted = contrast(status_muted(p), p.frame_bg);
        let primary = contrast(p.text, p.frame_bg);
        assert!(
            muted >= 4.5 && primary > muted,
            "{}: {muted}, {primary}",
            theme.id
        );
    }
}
