//! 位置换算测试，覆盖不同编码下的多代码单元字符与行尾位置。

use super::*;

/// 验证两种编码的往返换算、换行符边界和代理对内部的位置校验。
#[test]
fn encodings_round_trip_line_ends_and_unicode() {
    let text = Rope::from_str("中🙂a\r\n🦀b\r末\n");
    for encoding in [PositionEncoding::Utf32, PositionEncoding::Utf16] {
        for offset in [0, 1, 2, 3, 5, 6, 7, 8, 9, 10] {
            let pos = encoding.position(&text, offset).unwrap();
            assert_eq!(encoding.offset(&text, pos), Some(offset));
        }
        assert_eq!(encoding.position(&text, 4), None);
        assert_eq!(
            encoding.offset(
                &text,
                Position {
                    line: 0,
                    character: 100
                }
            ),
            Some(3)
        );
        assert_eq!(
            encoding.offset(
                &text,
                Position {
                    line: 5,
                    character: 0
                }
            ),
            Some(10)
        );
    }
    assert_eq!(
        PositionEncoding::Utf16.position(&text, 2),
        Some(Position {
            line: 0,
            character: 3
        })
    );
    assert_eq!(
        PositionEncoding::Utf16.offset(
            &text,
            Position {
                line: 0,
                character: 2
            }
        ),
        None
    );
    assert_eq!(
        PositionEncoding::Utf32.position(&text, 2),
        Some(Position {
            line: 0,
            character: 2
        })
    );
}

/// 行号不小于总行数的位置都表示全文末尾，常见于替换全文的编辑，列不影响结果。
#[test]
fn lines_at_or_past_the_line_count_map_to_the_end_of_the_text() {
    for (text, lines) in [("ab\ncd", 2), ("ab\ncd\n", 3), ("", 1)] {
        let rope = Rope::from_str(text);
        let end = rope.len_chars();
        for encoding in [PositionEncoding::Utf32, PositionEncoding::Utf16] {
            let at = |line, character| encoding.offset(&rope, Position { line, character });
            assert_eq!(at(lines, 0), Some(end), "{text:?}");
            assert_eq!(at(lines, 1), Some(end), "{text:?}");
            assert_eq!(at(lines + 1, 0), Some(end), "{text:?}");
            assert_eq!(at(usize::MAX, usize::MAX), Some(end), "{text:?}");
            let whole = Range {
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: lines,
                    character: 0,
                },
            };
            assert_eq!(encoding.char_range(&rope, whole), Some(0..end), "{text:?}");
        }
    }
}

/// 属性测试：UTF-16/UTF-32 位置双射性、代理对与 CRLF 中点拒绝，以及 `convert` 同编码一致性校验。
#[test]
fn prop_position_encoding_bijection_and_convert_validation() {
    let mut seed = 0x7777_8888_9999_aaaa_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let pieces = ["a", "Z", "中", "🙂", "🦀", "\n", "\r\n", "\r"];
    for _ in 0..120 {
        let n = (next() as usize) % 16;
        let mut s = String::new();
        for _ in 0..n {
            s.push_str(pieces[(next() as usize) % pieces.len()]);
        }
        let rope = Rope::from_str(&s);
        for offset in 0..=rope.len_chars() {
            let in_crlf = offset > 0
                && rope.get_char(offset) == Some('\n')
                && rope.get_char(offset - 1) == Some('\r');
            for enc in [PositionEncoding::Utf16, PositionEncoding::Utf32] {
                let pos = enc.position(&rope, offset);
                if in_crlf {
                    assert_eq!(pos, None);
                } else {
                    let pos = pos.unwrap();
                    assert_eq!(enc.offset(&rope, pos), Some(offset));
                }
            }
        }
        // 显式回归：非法范围（start > end）在同编码 `convert` 时也必须返回 `None`。
        let reversed = Range {
            start: Position {
                line: 0,
                character: 2,
            },
            end: Position {
                line: 0,
                character: 1,
            },
        };
        for enc in [PositionEncoding::Utf16, PositionEncoding::Utf32] {
            assert_eq!(enc.convert(&rope, reversed, enc), None);
        }
        // 代理对中点在同编码 `convert` 时也必须返回 `None`。
        let emoji = Rope::from_str("🙂");
        let mid = Range {
            start: Position {
                line: 0,
                character: 1,
            },
            end: Position {
                line: 0,
                character: 1,
            },
        };
        assert_eq!(
            PositionEncoding::Utf16.convert(&emoji, mid, PositionEncoding::Utf16),
            None
        );
    }
}
