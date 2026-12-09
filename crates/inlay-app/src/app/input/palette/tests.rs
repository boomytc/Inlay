//! 命令面板的测试：模糊匹配的打分、匹配字符的标注，以及中英文命令名都能命中。

use super::*;

fn titles(query: &str) -> Vec<&'static str> {
    search_palette(query)
        .into_iter()
        .map(|i| palette()[i].title())
        .collect()
}

#[test]
fn commands_match_chinese_and_english_names() {
    assert_eq!(titles("格式化")[0], "格式化文档");
    assert_eq!(titles("format doc")[0], "格式化文档");
    assert_eq!(titles("FORMAT")[0], "格式化文档");
    // 查询中的空白被忽略；分散出现的字符序列同样匹配（`zoomin`、`fmtsel`）。
    assert_eq!(titles("zoomin")[0], "放大界面");
    assert_eq!(titles("increase font")[0], "放大字号");
    assert_eq!(titles("fmtsel")[0], "格式化所选内容");
    assert!(titles("修复").contains(&"修复问题"));
    assert!(titles("没有这条命令").is_empty());
    assert_eq!(titles("").len(), palette().len());
    // 仅在特定上下文有意义的动作（如查找条的开关）不在面板中列出。
    assert!(titles("区分大小写").is_empty());
    assert!(titles("快捷键").contains(&"快捷键"));
}

#[test]
fn word_boundary_and_multi_token_fuzzy_scoring_aligns_highlights() {
    let camel_hit = rate(&needle("fb"), "fooBar").unwrap();
    let mid_word = rate(&needle("fb"), "xfoobaz").unwrap();
    assert!(camel_hit < mid_word);
    assert_eq!(matched(&needle("fb"), "fooBar"), vec![0, 3]);
    assert_eq!(matched(&needle("foBa"), "fooBar"), vec![0, 1, 3, 4]);

    // 路径分隔符词边界连续命中应优于词中连续命中。
    let path_hit = rate(&needle("ani"), "src/app/animation.rs").unwrap();
    let inside_hit = rate(&needle("ani"), "src/app/panin/mod.rs").unwrap();
    assert!(path_hit < inside_hit);

    // 多词 AND 查询及合并高亮下标顺序准确。
    assert!(rate_query("doc fmt", "Format Document").is_some());
    assert!(rate_query("doc nope", "Format Document").is_none());
    assert_eq!(
        matched_query("doc fmt", "Format Document"),
        vec![0, 3, 5, 7, 8, 9]
    );

    // 存在可连续结尾时，局部连续优于跨越分隔段。
    assert_eq!(matched(&needle("ab"), "a___ab"), vec![4, 5]);
    assert_eq!(matched(&needle("xab"), "xa_____ab"), vec![0, 7, 8]);
}
