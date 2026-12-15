//! 标准输入输出的帧格式与服务器进程的管道。
//!
//! 服务器可以是本机的子进程（[`Process`]），也可以是调用方启动的其他进程，例如经连接在远端
//! 运行的命令（[`Spawned`]）；两者都经 [`Control`] 检查退出和终止。

use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;
use std::process::Command;

pub use inlay_process::{Control, Exit, Process};

/// 接收的单帧消息头上限（8 KiB）。
///
/// 常见报头只包含长度和类型。留出附加字段的空间，同时限制缺失结束空行时读取的数据量。
const MAX_HEADER: u64 = 8 << 10;
/// 接收的单帧正文上限（64 MiB）。
///
/// 诊断与补全可能一次返回许多条目。限制缓冲区的开销，同时允许接收较大的正常响应。
const MAX_MESSAGE: u64 = 64 << 20;
/// 两帧之间保留的正文缓冲区容量（64 KiB）。
///
/// 读过更大的消息后，在等待下一帧之前释放多余容量，使一次大响应不在空闲时持续占用内存。
/// 取值与每台服务器保留的标准错误上限相同，使空闲时的两块缓冲区处于同一量级。
const RETAINED_BODY: usize = 64 << 10;

/// 读取一帧的结果。
pub(crate) enum Frame {
    /// `body` 中是一条完整的正文。
    Message,
    /// 正文超过上限，已读出并丢弃。值为声明的正文长度（字节）。
    Skipped(u64),
    /// 帧前遇到文件结束。
    End,
}

/// 读取一帧，在 `body` 中写入按 `Content-Length` 定界的正文。
///
/// 正文超过上限时读出并丢弃该帧，连接仍可继续使用。
///
/// # Errors
///
/// 读取失败、报头无效或帧未读完时返回错误。
pub(crate) fn read(reader: &mut impl BufRead, body: &mut Vec<u8>) -> io::Result<Frame> {
    read_limited(reader, body, MAX_MESSAGE)
}

/// 按指定的正文上限（字节）读取一帧，供测试使用较小的上限。
fn read_limited(reader: &mut impl BufRead, body: &mut Vec<u8>, max: u64) -> io::Result<Frame> {
    body.clear();
    body.shrink_to(RETAINED_BODY);
    let mut header = Vec::new();
    let mut reader = reader.take(MAX_HEADER);
    let mut length = None;
    loop {
        header.clear();
        if reader.read_until(b'\n', &mut header)? == 0 {
            if reader.limit() == MAX_HEADER {
                return Ok(Frame::End);
            }
            return Err(invalid("Incomplete language server header"));
        }
        if header == b"\r\n" {
            break;
        }
        let header = std::str::from_utf8(&header)
            .ok()
            .filter(|line| line.is_ascii())
            .and_then(|line| line.strip_suffix("\r\n"))
            .and_then(|line| line.split_once(':'))
            .ok_or_else(|| invalid("Invalid language server header"))?;
        if header.0.eq_ignore_ascii_case("Content-Length") {
            let number = header.1.trim();
            if length.is_some() || !number.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid("Invalid Content-Length"));
            }
            length = Some(
                number
                    .parse::<u64>()
                    .map_err(|_| invalid("Invalid Content-Length"))?,
            );
        }
    }
    let length = length.ok_or_else(|| invalid("Missing Content-Length"))?;
    let mut rest = reader.into_inner().take(length);
    // 声明的长度来自服务器，不据此预先分配：缓冲区只随实际到达的字节增长。
    let frame = if length > max {
        io::copy(&mut rest, &mut io::sink())?;
        Frame::Skipped(length)
    } else {
        rest.read_to_end(body)?;
        Frame::Message
    };
    if rest.limit() > 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Incomplete language server message",
        ));
    }
    Ok(frame)
}

/// 构造报头数据无效时的读取错误。
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// 按 UTF-8 字节数写入帧头和正文，然后刷新写入缓冲区。
///
/// # Errors
///
/// 写入或刷新失败时返回管道错误。
pub(crate) fn write(writer: &mut impl Write, body: &str) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(body.as_bytes())?;
    writer.flush()
}

/// 客户端连接服务器所需的设置。
#[derive(Debug, Clone)]
pub struct Setup {
    /// 项目根目录：本机命令的工作目录，以及客户端监视文件的起点。
    pub root: PathBuf,
    /// 发给服务器的根目录 URI。
    pub uri: String,
    /// 初始化请求中 `initializationOptions` 的 JSON 原文，调用方保证其为合法的 JSON。
    pub options: Option<String>,
    /// 服务器查询的设置（`workspace/configuration`）的 JSON 原文，为对象；调用方保证其为合法的
    /// JSON。运行中可以改用 [`crate::Client::configure`] 更新。
    pub settings: Option<String>,
    /// 是否由客户端监视服务器登记的文件模式。服务器与文件不在同一台主机上时为假：客户端不声明
    /// 这项能力，由服务器自己监视。
    pub watch: bool,
}

impl Setup {
    /// 创建本机项目 `root`（绝对路径）的设置，由客户端监视文件；路径不能表示为 URI 时返回 `None`。
    pub fn local(root: PathBuf, options: Option<String>) -> Option<Self> {
        let uri = crate::file_uri(&root)?;
        Some(Self {
            root,
            uri,
            options,
            settings: None,
            watch: true,
        })
    }
}

/// 启动服务器的方式。
pub enum Launch {
    /// 以项目根目录为工作目录启动的本机命令。
    Command(Command),
    /// 调用方已启动的进程。
    Spawned(Spawned),
}

/// 调用方已启动的服务器：三个管道与进程的控制。
pub struct Spawned {
    /// 服务器的标准输入。
    pub stdin: Box<dyn Write + Send>,
    /// 服务器的标准输出。
    pub stdout: Box<dyn Read + Send>,
    /// 服务器的标准错误。
    pub stderr: Box<dyn Read + Send>,
    /// 检查退出与终止。
    pub control: Box<dyn Control>,
}

#[cfg(test)]
mod tests;
