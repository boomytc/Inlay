//! 更新日志的测试：按版本取舍、格式不符的内容，以及图片和 HTML 的失效。

use super::*;

/// 三个版本的更新日志，从新到旧。
const NOTES_TEXT: &str = "## 26.0301.1 · 2026-03-01\n\n### 新功能\n\n- 丙\n\n\
## 26.0201.1 · 2026-02-01\n\n- 乙（[#7](https://example.com/7)）\n\n\
## 26.0101.1 · 2026-01-01\n\n- 甲\n";

/// 返回 `text` 中各版本标题里的版本号。
fn versions(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| {
            version_of(line)?;
            line.split_whitespace().nth(1)
        })
        .collect()
}

#[test]
fn releases_are_chosen_by_the_versions_run_before_and_now() {
    let chosen =
        |scope: Scope, current: &str| select(NOTES_TEXT, &scope, current, "（暂缺）").unwrap();
    assert_eq!(
        versions(&chosen(Scope::All, "26.0201.1")),
        ["26.0301.1", "26.0201.1", "26.0101.1"]
    );
    // 从 26.0101.1 更新到 26.0301.1：中间跳过的版本一并列出，上次运行的版本不列出。
    let since = |previous: &str| Scope::Since(Some(previous.to_owned()));
    assert_eq!(
        versions(&chosen(since("26.0101.1"), "26.0301.1")),
        ["26.0301.1", "26.0201.1"]
    );
    // 比当前版本新的不列出。
    assert_eq!(
        versions(&chosen(since("26.0101.1"), "26.0201.1")),
        ["26.0201.1"]
    );
    // 上次运行的版本没有记录：只有当前版本。
    assert_eq!(
        versions(&chosen(Scope::Since(None), "26.0201.1")),
        ["26.0201.1"]
    );
    // 日志尚未包含当前版本：显示全部，最前面说明这一点；其余情况没有这段说明。
    let missing = chosen(since("26.0301.1"), "26.0401.1");
    assert_eq!(versions(&missing).len(), 3);
    assert!(missing.starts_with("（暂缺）\n\n## 26.0301.1"));
    assert!(!chosen(since("26.0101.1"), "26.0301.1").contains("（暂缺）"));
    assert!(!chosen(Scope::All, "26.0401.1").contains("（暂缺）"));
    // 各版的正文原样保留。
    let all = chosen(Scope::All, "26.0301.1");
    assert!(all.contains("### 新功能\n\n- 丙\n") && all.contains("[#7](https://example.com/7)"));
}

#[test]
fn only_calendar_versions_are_recognized() {
    assert!(releases("## 0.0.107 · 2026-12-26").is_none());
    assert!(releases("## 26.1227.1 · 2026-12-27\n## 26.1227.1-beta").is_none());
}

#[test]
fn text_that_is_not_a_changelog_is_refused() {
    let refused = |text: &str| select(text, &Scope::All, "26.0101.1", "").is_none();
    // 登录页、错误页之类的应答。
    assert!(refused("<!doctype html>\n<html></html>\n"));
    assert!(refused("Not Found\n## 26.0101.1 · 2026-01-01\n"));
    assert!(refused(""));
    assert!(refused("## 更新日志\n\n- 甲\n"));
    // 超过长度上限。
    let long = format!(
        "## 26.0101.1 · 2026-01-01\n{}",
        "- 甲\n".repeat(MAX_LENGTH / 4)
    );
    assert!(refused(&long));
    // 标题之前的空行不影响。
    assert!(!refused("\n\n## 26.0101.1 · 2026-01-01\n- 甲\n"));
}

#[test]
fn images_and_html_are_made_inert_outside_code() {
    let made = |text: &str| inert(text);
    assert_eq!(
        made("- ![图](https://a.example/x.png)\n"),
        "- \\![图](https://a.example/x.png)\n"
    );
    assert_eq!(
        made("<img src=\"https://a.example/x\">\n"),
        "&lt;img src=\"https://a.example/x\">\n"
    );
    // 行内代码和围栏代码块中的内容不变。
    assert_eq!(
        made("输入 `- [ ` 和 `<kbd>`！\n"),
        "输入 `- [ ` 和 `<kbd>`！\n"
    );
    assert_eq!(made("``a ` <b>`` <i>\n"), "``a ` <b>`` &lt;i>\n");
    assert_eq!(
        made("```\n<b> ![x](y)\n```\n<b>\n"),
        "```\n<b> ![x](y)\n```\n&lt;b>\n"
    );
    // 没有结束的反引号是普通文字，其后的内容仍然处理。
    assert_eq!(made("a ` <b>\n"), "a ` &lt;b>\n");
    // 链接、加粗和感叹号不受影响。
    let plain = "- **加粗**、[链接](https://inlay.si)，完成！\n";
    assert_eq!(made(plain), plain);
}

#[test]
fn each_language_has_its_own_changelog_and_page() {
    assert_eq!(
        url(Locale::ZhCn),
        "https://dl.amazingboom.app/inlay/notes/zh-cn.md"
    );
    assert_eq!(
        url(Locale::EnUs),
        "https://dl.amazingboom.app/inlay/notes/en.md"
    );
    assert_eq!(
        notes_urls(
            Locale::ZhCn,
            None,
            "stable=https://dl.amazingboom.app/inlay/stable mirror=https://cn.example.com/inlay/stable/"
        ),
        vec![
            "https://dl.amazingboom.app/inlay/notes/zh-cn.md",
            "https://cn.example.com/inlay/notes/zh-cn.md",
        ]
    );
    assert_eq!(
        notes_urls(
            Locale::EnUs,
            Some("https://override.example.com/notes/"),
            "stable=https://dl.amazingboom.app/inlay/stable"
        ),
        vec!["https://override.example.com/notes/en.md"]
    );
    assert!(page(Locale::ZhCn).contains("lang=zh-cn"));
    assert!(!page(Locale::EnUs).contains("lang=zh-cn"));
    // 下载页与更新日志同一页，不带跳到更新日志的锚点。
    assert_eq!(
        downloads(Locale::ZhCn),
        "https://amazingboom.app/inlay/?lang=zh-cn#downloads"
    );
    assert_eq!(
        downloads(Locale::EnUs),
        "https://amazingboom.app/inlay/?lang=en#downloads"
    );
}

#[test]
fn release_notes_load_falls_back_when_primary_returns_invalid_body() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let n = stream.read(&mut req).unwrap();
            let text = String::from_utf8_lossy(&req[..n]);
            let first_line = text.lines().next().unwrap_or_default();
            let body = if first_line.contains("/bad/") {
                "<!doctype html><html>404</html>\n"
            } else {
                NOTES_TEXT
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body.as_bytes());
        }
    });

    let candidates = vec![
        format!("http://{addr}/bad/zh-cn.md"),
        format!("http://{addr}/good/zh-cn.md"),
    ];
    let loaded = load_from(&candidates, &Scope::All, "26.0301.1", "").unwrap();
    assert!(loaded.contains("## 26.0301.1"));
    server.join().unwrap();
}
