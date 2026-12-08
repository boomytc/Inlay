//! 匹配器的测试：哪些正则跨行查找、放宽后的正则、整块查找候选位置。

use super::*;

#[test]
fn replacement_expands_backslash_and_dollar_groups() {
    for pattern in [r"(?<word>Test)\s(\d)", r"(?=Test)(?<word>Test)\s(\d)"] {
        let regex = Pattern::new(pattern, false, false).unwrap();
        for (template, expected) in [
            (r"\1 5", "Test 5"),
            (r"\2 \1", "2 Test"),
            (r"\0 \10 \1x", "Test 2 Test0 Testx"),
            (r"\\1 \\\1 \9 \90", r"\1 \Test \9 \90"),
            (r"$2 ${word} <$9> $$\1 $\1", "2 Test <> $Test $Test"),
            (r"甲\n\1\t\q\", "甲\r\nTest\t\\q\\"),
        ] {
            let template = Replacement::new(template, "\r\n");
            assert_eq!(
                regex.expand_first("Test 2", &template).as_deref(),
                Some(expected)
            );
        }
    }

    let regex = Pattern::new("(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)", false, false).unwrap();
    let template = Replacement::new(r"\10 \9 $10", "\n");
    assert_eq!(
        regex.expand_first("abcdefghij", &template).as_deref(),
        Some("a0 i j")
    );
}

#[test]
fn replacement_distinguishes_missing_and_unmatched_groups() {
    for pattern in [r"(a)?b", r"(?=b)(a)?b"] {
        let regex = Pattern::new(pattern, false, false).unwrap();
        let template = Replacement::new(r"<\1><\2><$2>", "\n");
        assert_eq!(
            regex.expand_first("b", &template).as_deref(),
            Some(r"<><\2><>")
        );
    }
}

#[test]
fn newlines_and_non_word_classes_make_a_regex_multiline() {
    assert!(is_multiline("a\\nb", true) && is_multiline("a\\Wb", true));
    assert!(!is_multiline("a\\nb", false) && !is_multiline("a\\sb", true));
}

#[test]
fn relaxed_patterns_compile_and_never_panic() {
    // 放宽后的正则必须能被 `regex` 编译；无法放宽的写法返回 `None`。任何写法都不能 panic，
    // release 构建中 panic 会使进程中止。
    for (pattern, relaxable) in [
        (r"(?<=\$)\d+", true),
        (r"\b(\w+)\s+\1\b", true),
        (r"(?i)(?<!foo)Bar(?=baz|qux)", true),
        (r"(?>a+)b\Kc\G", true),
        (r"\<word\>\B", true),
        (r"^(?:x|(?<name>y)\k<name>)+$", true),
        (r"[^\n](?=\p{L})", true),
        (r"a{2,}?(?!b)", true),
        (r"(a)(?(1)b|c)", false),
        (r"(a)\g<1>", false),
        (r"a(*FAIL)|b", false),
    ] {
        let relaxed = relaxed(pattern);
        assert_eq!(relaxed.is_some(), relaxable, "{pattern}: {relaxed:?}");
        if let Some(relaxed) = relaxed {
            assert!(Regex::new(&relaxed).is_ok(), "{pattern} → {relaxed}");
        }
    }
    // 放宽只会多匹配：原正则能匹配的位置，放宽后的正则也匹配。
    let relaxed = Regex::new(&relaxed(r"(?<=\$)(\d+)\.\1").unwrap()).unwrap();
    assert!(relaxed.is_match("$12.12") && relaxed.is_match("12.13"));
}

/// 给出必含的文字时，整块查找只找这段文字，不运行查询本身的正则；不区分大小写时同样如此。
#[test]
fn block_search_looks_for_the_required_text() {
    let options = Options {
        case_sensitive: true,
        whole_word: false,
        regex: true,
    };
    let text = "fn other\nlet name\nfn name\n";
    let query = r"fn\s+name\b";

    let full = Matcher::new(query, options).unwrap();
    assert_eq!(full.block_find(text, 0), text.find("fn name"));

    let literal = Matcher::requiring(query, options, "name").unwrap();
    assert_eq!(literal.block_find(text, 0), text.find("name"));
    assert_eq!(literal.block_find("fn other\n", 0), None);

    let options = Options {
        case_sensitive: false,
        ..options
    };
    let literal = Matcher::requiring(query, options, "name").unwrap();
    assert_eq!(literal.block_find("let NAME\n", 0), Some(4));
}

#[test]
fn lookaround_falls_back_to_fancy_regex_with_a_relaxed_block() {
    // 不含环视的正则由 `regex` 编译；含环视的交给 `fancy-regex`，可放宽时也有整块预查的 `block`。
    let kind = |q: &str| {
        let options = Options {
            case_sensitive: false,
            whole_word: false,
            regex: true,
        };
        let matcher = Matcher::new(q, options).unwrap();
        (
            matches!(matcher.kind, Kind::Regex(Pattern::Fancy(_))),
            matcher.block.is_some(),
        )
    };
    assert_eq!(kind(r"\d+"), (false, true));
    // 用到环视的正则同样有整块预查，使用放宽后的版本；无法放宽的写法没有 `block`。
    assert_eq!(kind(r"(?<!\s)\d+"), (true, true));
    assert_eq!(kind(r"(a)(?(1)b|c)"), (true, false));
}

#[test]
fn empty_matches_follow_regex_iteration() {
    let options = Options {
        case_sensitive: true,
        whole_word: false,
        regex: true,
    };
    let find = |pattern, text| {
        let matcher = Matcher::new(pattern, options).unwrap().with_empty_matches();
        let mut actual = Vec::new();
        let _ = matcher.find_all(text, |start, end| {
            actual.push((start, end));
            ControlFlow::Continue(())
        });
        actual
    };
    for (pattern, text) in [
        ("a*", "aa中a🙂b"),
        ("a*?", "🙂aa中"),
        (r"\b", "éx 中"),
        ("^$", ""),
    ] {
        let regex = Regex::new(pattern).unwrap();
        let expected: Vec<_> = regex
            .find_iter(text)
            .map(|m| (m.start(), m.end()))
            .collect();
        assert_eq!(find(pattern, text), expected, "{pattern}");
    }
    assert_eq!(find("a|(?=x)", "ax中x"), [(0, 1), (5, 5)]);
}

#[test]
fn joined_empty_matches_use_document_offsets_without_duplicates() {
    let options = Options {
        case_sensitive: true,
        whole_word: false,
        regex: true,
    };
    let (text, starts) = crate::lines::joined_text("中a\r\n\r\nx\n");
    let matcher = Matcher::new(r"a\n|^|$", options)
        .unwrap()
        .with_empty_matches();
    let mut actual = Vec::new();
    matcher.scan_joined(&text, &starts, |m| {
        actual.push((m.line, m.last, m.range));
        ControlFlow::Continue(())
    });
    assert_eq!(
        actual,
        [
            (0, 0, (0, 0)),
            (0, 0, (1, 4)),
            (2, 2, (6, 6)),
            (2, 2, (7, 7)),
            (3, 3, (8, 8))
        ]
    );
}

/// 属性测试：整块预筛选（`block_find`）绝不漏掉单行匹配，涵盖环视锚点与内联标志重置。
#[test]
fn prop_block_find_never_misses_line_matches() {
    let patterns = [
        r"^(?=a)a",
        r"a$(?<!b)",
        r"^(?=foo)foo$",
        r"(?-m)^foo",
        r"(?-R)foo$",
        r"(?i-m)^bar",
        r"(?<=x)(?-m:^y)",
        r"(?i)(?<!x)foo(?=y)",
        r"^(\w+)\1$",
    ];
    let mut seed = 0xdead_beef_1234_5678_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let tokens = ["a", "ba", "foo", "bar", "fooy", "xfooy", "aa", "中", "xy"];
    let eols = ["\n", "\r\n", "\r"];

    for pattern in patterns {
        let options = Options {
            case_sensitive: true,
            whole_word: false,
            regex: true,
        };
        let matcher = Matcher::new(pattern, options).unwrap();
        for _ in 0..40 {
            let line_count = 2 + (next() as usize % 8);
            let mut text = String::new();
            let mut lines = Vec::with_capacity(line_count);
            for i in 0..line_count {
                let line = tokens[(next() as usize) % tokens.len()];
                lines.push(line);
                text.push_str(line);
                if i + 1 < line_count {
                    text.push_str(eols[(next() as usize) % eols.len()]);
                }
            }
            if !matcher.has_block() {
                continue;
            }
            // 只要某一行有单行匹配，整块预筛选就必须在该行或之前报告候选。
            let mut expected_lines = Vec::new();
            for (idx, line) in lines.iter().enumerate() {
                let mut found = false;
                let _ = matcher.find_all(line, |_, _| {
                    found = true;
                    ControlFlow::Break(())
                });
                if found {
                    expected_lines.push(idx);
                }
            }
            let mut block_hits = Vec::new();
            let bytes = text.as_bytes();
            let mut pos = 0;
            let mut line_no = 0;
            while let Some(mut at) = matcher.block_find(&text, pos) {
                if at > pos && bytes.get(at) == Some(&b'\n') && bytes[at - 1] == b'\r' {
                    at -= 1;
                }
                let start =
                    memchr::memrchr2(b'\n', b'\r', &bytes[pos..at]).map_or(pos, |i| pos + i + 1);
                let end = memchr::memchr2(b'\n', b'\r', &bytes[start..])
                    .map_or(bytes.len(), |i| start + i);
                let crlf = bytes[end..].starts_with(b"\r\n");
                // 计算 `pos..start` 之间的换行数。
                let mut breaks = 0;
                let mut k = pos;
                while k < start {
                    match bytes[k] {
                        b'\n' => {
                            breaks += 1;
                            k += 1;
                        }
                        b'\r' => {
                            breaks += 1;
                            k += 1 + usize::from(k + 1 < start && bytes[k + 1] == b'\n');
                        }
                        _ => k += 1,
                    }
                }
                line_no += breaks;
                let mut matched = false;
                let _ = matcher.find_all(&text[start..end], |_, _| {
                    matched = true;
                    ControlFlow::Break(())
                });
                if matched {
                    block_hits.push(line_no);
                }
                line_no += 1;
                let next_pos = end + 1 + usize::from(crlf);
                if next_pos > bytes.len() {
                    break;
                }
                pos = next_pos;
            }
            assert_eq!(
                block_hits, expected_lines,
                "整块预筛选漏匹配: pattern={pattern:?}, text={text:?}"
            );
        }
    }
}

/// 属性测试：`visible_len` 在任意截断上限与 CRLF 边界下均保证合法 UTF-8 边界且不遗留行尾 `\r`。
#[test]
fn prop_visible_len_utf8_and_crlf_boundary() {
    use crate::file::visible_len;

    // 显式回归：行内容加 `\r` 恰好等于 `cap` 且以 `\n` 结尾时，必须剥离 `\r`。
    assert_eq!(visible_len(b"abc\r", true, 4), 3);
    assert_eq!(
        visible_len("新行\u{957f}".as_bytes()[..7].as_ref(), false, 7),
        6
    );

    let mut seed = 0xfeed_face_0102_0304_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let units = ["a", "é", "中", "😀", "\r"];
    for _ in 0..300 {
        let n = 1 + (next() as usize % 8);
        let mut s = String::new();
        for _ in 0..n {
            s.push_str(units[(next() as usize) % units.len()]);
        }
        let ended = next() % 2 == 0;
        let cap = (next() as usize) % (s.len() + 3);
        let bytes = s.as_bytes();
        let vis = visible_len(bytes, ended, cap);
        assert!(
            vis <= cap.min(bytes.len()),
            "s={s:?} ended={ended} cap={cap}"
        );
        assert!(
            s.is_char_boundary(vis),
            "切开 UTF-8 字符: s={s:?} vis={vis}"
        );
        if ended && bytes.last() == Some(&b'\r') && bytes.len() <= cap {
            assert_eq!(vis, bytes.len() - 1, "未剥离 CRLF 行尾 \\r");
        }
    }
}

/// 属性测试：ASCII 大小写无关 SIMD 匹配器与正则 `(?i)`（含 `ſ`/`K` Unicode 折叠）完全一致。
#[test]
fn prop_ascii_caseless_matches_unicode_regex_equivalently() {
    let queries = ["zqxjwv", "let", "Fn", "struct", "Key", "s", "k", "a_1"];
    let haystacks = [
        "hello LET world\nfn main() {}\nStruct S\nkey=1\n",
        "prefix \u{017f}truct middle \u{212a}ey end\n",
        "中文 Let 混合 ZQXJWV 结尾\r\n\u{017f} \u{212a}\n",
        "short",
    ];
    for q in queries {
        let fast = Matcher::new(
            q,
            Options {
                case_sensitive: false,
                whole_word: false,
                regex: false,
            },
        )
        .unwrap();
        let oracle = Matcher::new(
            &regex::escape(q),
            Options {
                case_sensitive: false,
                whole_word: false,
                regex: true,
            },
        )
        .unwrap();
        for text in haystacks {
            for line in text.lines() {
                let mut a = Vec::new();
                let mut b = Vec::new();
                let _ = fast.find_all(line, |s, e| {
                    a.push((s, e));
                    ControlFlow::Continue(())
                });
                let _ = oracle.find_all(line, |s, e| {
                    b.push((s, e));
                    ControlFlow::Continue(())
                });
                assert_eq!(a, b, "q={q:?}, line={line:?}");
            }
            if fast.has_byte_block() {
                let any_line = text.lines().any(|l| {
                    let mut hit = false;
                    let _ = oracle.find_all(l, |_, _| {
                        hit = true;
                        ControlFlow::Break(())
                    });
                    hit
                });
                if any_line {
                    assert!(
                        fast.block_find_bytes(text.as_bytes(), 0).is_some(),
                        "字节块预筛漏检: q={q:?}, text={text:?}"
                    );
                }
            }
        }
    }
}
