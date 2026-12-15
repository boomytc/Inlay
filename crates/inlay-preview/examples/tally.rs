//! 内置只读预览器开发示例。输入为每行一个无符号整数的 UTF-8 快照。
//! 仅演示能力接口，不向正式应用注册文件关联。
use inlay_modules::PreviewProvider;
use inlay_preview::{markdown, reading::PreviewResult};

struct Tally;

impl PreviewProvider<&[u8]> for Tally {
    type Output = Result<PreviewResult, &'static str>;

    fn provide(&self, snapshot: &[u8]) -> Self::Output {
        if snapshot.len() > 64 * 1024 {
            return Err("snapshot too large");
        }
        let text = std::str::from_utf8(snapshot).map_err(|_| "expected UTF-8")?;
        let mut rows = 0;
        let mut sum = 0_u64;
        for line in text.lines() {
            let number = line
                .trim()
                .parse::<u64>()
                .map_err(|_| "expected an integer")?;
            sum = sum.checked_add(number).ok_or("sum overflow")?;
            rows += 1;
        }
        // 仅排版已验证的数字。原文不能向视图注入链接或控制操作。
        Ok(PreviewResult {
            parsed: markdown::parse(&format!("# Tally\n\n{rows} rows\n\nTotal **{sum}**")),
            contents: None,
            media: Vec::new(),
        })
    }
}

fn main() {
    let sample = b"11\n31\n";
    let rendered = Tally.provide(sample).expect("valid sample");
    assert_eq!(rendered.parsed.blocks.len(), 3);
    assert!(
        matches!(rendered.parsed.blocks.last(), Some(markdown::Block::Paragraph(value)) if value.text == "Total 42")
    );
    assert!(rendered.media.is_empty() && rendered.contents.is_none());
    assert!(Tally.provide(b"![image](https://example.invalid)").is_err());
    assert!(Tally.provide(b"18446744073709551615\n1").is_err());
    assert!(Tally.provide(&[b'0'; 65_537]).is_err());
}

#[test]
fn tally_is_a_bounded_readonly_preview() {
    main();
}
