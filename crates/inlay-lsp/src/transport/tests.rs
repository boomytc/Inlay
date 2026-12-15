//! 消息帧的测试，覆盖连续读写、错误的报头和截断的正文。

use super::*;

/// 验证连续两帧按 UTF-8 字节数分隔，读完后报告文件结束。
#[test]
fn sequential_frames_use_utf8_byte_length() {
    let mut frames = Vec::new();
    write(&mut frames, "\"文🙂\"").unwrap();
    write(&mut frames, "{}").unwrap();
    assert!(frames.starts_with(b"Content-Length: 9\r\n\r\n"));
    let mut reader = frames.as_slice();
    let mut body = Vec::new();
    assert!(matches!(
        read(&mut reader, &mut body).unwrap(),
        Frame::Message
    ));
    assert_eq!(body, "\"文🙂\"".as_bytes());
    assert!(matches!(
        read(&mut reader, &mut body).unwrap(),
        Frame::Message
    ));
    assert_eq!(body, b"{}");
    assert!(matches!(read(&mut reader, &mut body).unwrap(), Frame::End));
}

/// 验证缺少或重复长度、超出上限和正文截断均返回错误。
#[test]
fn invalid_and_truncated_frames_are_rejected() {
    for frame in [
        "Content-Length: 2\n\n{}",
        "Content-Type: application/vscode-jsonrpc\r\n\r\n{}",
        "Content-Length: +2\r\n\r\n{}",
        "Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}",
        "Content-Length: 67108865\r\n\r\n",
        "Content-Length: 5\r\n\r\n{}",
    ] {
        assert!(
            read(&mut frame.as_bytes(), &mut Vec::new()).is_err(),
            "{frame:?}"
        );
    }
    let header = format!("X: {}\r\nContent-Length: 2\r\n\r\n{{}}", "x".repeat(8192));
    assert!(read(&mut header.as_bytes(), &mut Vec::new()).is_err());
}

/// 正文超过上限的帧被读完并丢弃，之后的帧仍可读取；超限的帧不完整时返回错误。
#[test]
fn oversized_frames_are_skipped_and_the_next_frame_is_read() {
    let mut frames = b"Content-Length: 5\r\n\r\nhello".to_vec();
    write(&mut frames, "{}").unwrap();
    let mut reader = frames.as_slice();
    let mut body = Vec::new();
    assert!(matches!(
        read_limited(&mut reader, &mut body, 4).unwrap(),
        Frame::Skipped(5)
    ));
    assert!(matches!(
        read_limited(&mut reader, &mut body, 4).unwrap(),
        Frame::Message
    ));
    assert_eq!(body, b"{}");
    let truncated = b"Content-Length: 5\r\n\r\nhell";
    assert!(read_limited(&mut truncated.as_slice(), &mut body, 4).is_err());
}

/// 缓冲区按实际到达的字节增长，不按声明的长度预先分配；读过大消息后，下一帧前释放多余容量。
#[test]
fn body_capacity_follows_the_bytes_that_arrived() {
    let mut body = Vec::new();
    let truncated = b"Content-Length: 50000000\r\n\r\n{}";
    assert!(read(&mut truncated.as_slice(), &mut body).is_err());
    assert!(body.capacity() < 1 << 20, "{}", body.capacity());

    let mut frames = Vec::new();
    write(
        &mut frames,
        &format!("\"{}\"", "x".repeat(4 * RETAINED_BODY)),
    )
    .unwrap();
    write(&mut frames, "{}").unwrap();
    let mut reader = frames.as_slice();
    assert!(matches!(
        read(&mut reader, &mut body).unwrap(),
        Frame::Message
    ));
    assert!(body.capacity() > RETAINED_BODY);
    assert!(matches!(
        read(&mut reader, &mut body).unwrap(),
        Frame::Message
    ));
    assert_eq!(body, b"{}");
    assert!(body.capacity() <= RETAINED_BODY, "{}", body.capacity());
}
