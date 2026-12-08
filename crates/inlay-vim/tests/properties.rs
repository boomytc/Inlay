//! 属性测试与边界回归：覆盖所有已修复的 Vim 边界缺陷、不变量与性能退化场景。

mod common;

use inlay_core::Lines;
use inlay_vim::{Shared, Vim, notation};

use common::{TestHost, feed};

fn run(initial: &str, keys: &str) -> (String, (usize, usize), TestHost) {
    let mut host = TestHost::new(initial);
    let mut vim = Vim::default();
    let mut shared = Shared::default();
    feed(&mut vim, &mut shared, &mut host, keys);
    let text = host.text();
    let caret = host.rope.pos_to_line_col(vim.caret(&host));
    (text, caret, host)
}

/// 回归：`:j` 极大计数不得整数溢出，且在大行数下线性完成。
#[test]
fn join_large_count_never_overflows() {
    let (text, _, _) = run("a\nb\nc\n", ":j 18446744073709551615<CR>");
    assert_eq!(text, "a b c\n");

    let lines = "x\n".repeat(400);
    let (joined, _, _) = run(&lines, ":%j<CR>");
    assert_eq!(joined.matches('x').count(), 400);
}

/// 回归：通过 `:normal @a` 或 `@:` 间接递归调用宏必须被调用深度上限截断，不得栈溢出。
#[test]
fn recursive_macro_via_normal_is_bounded() {
    let (_, _, _) = run("abc\n", "qa:normal @a<CR>q@a");
    let (_, _, _) = run("abc\n", ":normal @:<CR>@:");
}

/// 回归：`/\%d<超大整数>` 与 `/[\d<超大整数>]` 不得在解析阶段整数溢出或 panic。
#[test]
fn pattern_huge_decimal_escapes_never_overflow() {
    let (_, _, _) = run("abc\n", "/\\%d99999999999999999999<CR>");
    let (_, _, _) = run("abc\n", "/[\\%d99999999999999999999]<CR>");
    let (_, _, _) = run("abc\n", "/\\d99999999999999999999<CR>");
}

/// 回归：列块缩进/粘贴与 `:s` 替换中的 `&`/`~` 指数级膨胀受输出上限约束，不得耗尽内存。
#[test]
fn block_ops_and_substitute_cap_output_growth() {
    // 连续用 `&` 把替换串反复翻倍（若无上限 25 次即超过 32MB）。
    let mut host = TestHost::new("aaaaaaaaaa\n");
    let mut vim = Vim::default();
    let mut shared = Shared::default();
    feed(&mut vim, &mut shared, &mut host, ":s/a/&&&&&&&&&&/g<CR>");
    for _ in 0..8 {
        feed(&mut vim, &mut shared, &mut host, ":s/a/~~~~~~~~~~/g<CR>");
    }
    assert!(host.text().len() < 32 * 1024 * 1024);

    // 极大计数的列块右移应被截断报错而非分配数 GB 空格。
    let (text, _, _) = run("a\nb\n", "<C-v>j9999999>");
    assert!(text.len() < 16 * 1024 * 1024);
}

/// 回归：CRLF 文档中的环绕删除/修改（`dst` / `cst`）保留精确字节内容且撤销可逆。
#[test]
fn surround_preserves_crlf_and_undoes_cleanly() {
    let original = "<div>\r\nhello\r\n</div>\r\n";
    let mut host = TestHost::new(original);
    let mut vim = Vim::default();
    let mut shared = Shared::default();
    feed(&mut vim, &mut shared, &mut host, "j");
    feed(&mut vim, &mut shared, &mut host, "dst");
    assert_eq!(host.text(), "\r\nhello\r\n\r\n");
    feed(&mut vim, &mut shared, &mut host, "u");
    assert_eq!(
        host.text(),
        original,
        "CRLF 环境下撤销 dst 必须精确还原原文"
    );
}

/// 回归：`:sort x` 正确识别带负号的十六进制数（如 `-0x10` < `-0x2` < `0x1` < `0x10`）。
#[test]
fn sort_hex_handles_negative_values() {
    let input = "0x10\n-0x2\n0x1\n-0x10\n-0x0\n";
    let (text, _, _) = run(input, ":%sort x<CR>");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["-0x10", "-0x2", "-0x0", "0x1", "0x10"]);
}

/// 回归：可视模式 `r{c}` 按 Unicode 扩展字素簇替换，不撕裂 ZWJ 表情、肤色修饰或国旗。
#[test]
fn visual_replace_preserves_grapheme_clusters() {
    let cases = [
        ("👨‍👩‍👧‍👦\n", "v$rx", "x\n"),
        ("a👋🏽b\n", "v$r*", "***\n"),
        ("🇨🇳🇺🇸\n", "v$r-", "--\n"),
        ("e\u{0301}x\n", "v$r!", "!!\n"),
    ];
    for (input, keys, expected) in cases {
        let (text, _, _) = run(input, keys);
        assert_eq!(text, expected, "输入={input:?}");
    }
}

/// 回归：二进制/十六进制前缀后的非法位严格遵循 Vim 9.1（`0b10a` 不篡改前缀，`0b10a1` 递增尾数）。
#[test]
fn increment_on_non_binary_digit_after_0b_matches_vim() {
    assert_eq!(run("0b10a\n", "4l<C-a>").0, "0b10a\n");
    assert_eq!(run("0b10f\n", "4l<C-a>").0, "0b10f\n");
    assert_eq!(run("0b10a1\n", "4l<C-a>").0, "0b10a2\n");
    assert_eq!(run("0b109\n", "4l<C-a>").0, "0b119\n");
    assert_eq!(run("0x10g\n", "4l<C-a>").0, "0x10g\n");
}

/// 回归：文档末尾执行 yank（含空文件、无尾换行）时，范围严格不越过文本末尾。
#[test]
fn yanked_range_is_clamped_at_eof() {
    let (t1, _, _) = run("abc", "$yl");
    assert_eq!(t1, "abc");
    let (t2, _, _) = run("", "yl");
    assert_eq!(t2, "");
}

/// 属性测试：含 `<` / `>` / 特殊键名的宏记法解析与反写保持一致，且在长输入下线性完成。
#[test]
fn prop_macro_notation_roundtrip_and_linear_on_brackets() {
    let mut seed = 0x1234_5678_9abc_def0_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let pieces = [
        "a", "z", "<", ">", "<lt>", "<Esc>", "<CR>", "<C-a>", "<Space>", "中", "<foo",
    ];
    for _ in 0..100 {
        let mut s = String::new();
        for _ in 0..24 {
            s.push_str(pieces[(next() as usize) % pieces.len()]);
        }
        let parsed = notation::parse(&s);
        let written = notation::write(&parsed);
        let reparsed = notation::parse(&written);
        assert_eq!(
            parsed, reparsed,
            "记法往返不一致: raw={s:?}, written={written:?}"
        );
    }

    // 病态长 `<` 串（旧实现为 O(N^2)）：5,000 个 `<` 必须在毫秒级完成。
    let pathological = "<".repeat(5_000);
    let keys = notation::parse(&pathological);
    let written = notation::write(&keys);
    assert_eq!(notation::parse(&written), keys);
}

/// 属性测试：大计数句子移动/文本对象与闭合标签文本对象在病态输入下迅速收敛且不越界。
#[test]
fn prop_sentence_and_tag_motions_converge_quickly() {
    let (text, caret, _) = run("a. b.\n", "999999)");
    assert_eq!(text, "a. b.\n");
    assert_eq!(caret.0, 0);

    // 计数超出句子总数时 `(` 按 Vim 语义不移动，且立即终止。
    let (text, caret, _) = run("a. b.\n", "$999999(");
    assert_eq!(text, "a. b.\n");
    assert_eq!(caret, (0, 4));
    let (_, caret2, _) = run("a. b.\n", "$2(");
    assert_eq!(caret2, (0, 0));

    // 大计数 `as` / `is` 句子文本对象必须快速收敛而不循环百万次。
    let (d1, _, _) = run("a. b.\n", "d999999as");
    assert_eq!(d1, "\n");
    let (d2, _, _) = run("a. b.\n", "$v999999isd");
    assert!(!d2.contains("b."));

    // 大量未闭合的 `<a>` 标签：文本对象 `dat` 受共享预算约束，不得二次爆炸。
    let tags = "<a>".repeat(2_000);
    let (res, _, _) = run(&format!("{tags}\n"), "dat");
    assert!(!res.is_empty());
}
