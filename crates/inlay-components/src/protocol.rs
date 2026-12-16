//! 官方本机组件通用协议。每个连接的请求串行执行，耗时的读写和等待由调用方放在后台。
//!
//! 帧为小端 `u32` 长度（不含自身）、种类、`u64` 请求号和负载。服务先发能力和版本范围，
//! 宿主选择版本并确认所需能力。结果可以分块返回，断线、协议错误和超时都不自动重放。

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use crate::Process;

const HEADER: usize = 9;
/// 单个负载最多 8 MiB。更大的响应可拆成多帧，累计上限见 [`MAX_REPLY`]。
pub const MAX_PAYLOAD: usize = 8 << 20;
/// 单个响应在内存中保留的最大字节数，与外部工具输出上限一致。
pub const MAX_REPLY: usize = 64 << 20;
/// 请求期间检查取消的间隔。空闲连接只阻塞等待，无周期唤醒。
const CANCEL_POLL: Duration = Duration::from_millis(20);
/// 允许对端响应取消的时间，之后强制结束该进程组。
const CANCEL_WAIT: Duration = Duration::from_millis(200);
const MAGIC: &[u8; 8] = b"INLAYIPC";

/// 组件的版本和能力声明。宿主的能力位是必需项，组件的能力位是可提供项。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Offer {
    min: u32,
    max: u32,
    capabilities: u64,
}

impl Offer {
    /// 非空版本区间和能力位图，版本从 1 开始。
    pub const fn new(min: u32, max: u32, capabilities: u64) -> Option<Self> {
        if min == 0 || max < min {
            None
        } else {
            Some(Self {
                min,
                max,
                capabilities,
            })
        }
    }

    /// 选择同时支持的最高版本。对端缺少必需能力时拒绝连接。
    pub fn negotiate(self, peer: Self) -> Option<u32> {
        let version = self.max.min(peer.max);
        (version >= self.min.max(peer.min)
            && (peer.capabilities & self.capabilities) == self.capabilities)
            .then_some(version)
    }

    /// 在宿主要求和清单声明的交集中握手，避免运行时协商超出清单的范围。
    pub(crate) fn intersection(self, advertised: Self) -> Option<Self> {
        let max = self.negotiate(advertised)?;
        Self::new(self.min.max(advertised.min), max, self.capabilities)
    }

    /// 提议或确认的能力集合。
    pub fn capabilities(self) -> u64 {
        self.capabilities
    }

    fn bytes(self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(24);
        buf.extend_from_slice(MAGIC);
        buf.extend_from_slice(&self.min.to_le_bytes());
        buf.extend_from_slice(&self.max.to_le_bytes());
        buf.extend_from_slice(&self.capabilities.to_le_bytes());
        buf
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let rest = bytes.strip_prefix(MAGIC)?;
        if rest.len() != 16 {
            return None;
        }
        Self::new(
            u32::from_le_bytes(rest[..4].try_into().ok()?),
            u32::from_le_bytes(rest[4..8].try_into().ok()?),
            u64::from_le_bytes(rest[8..].try_into().ok()?),
        )
    }
}

/// 字节帧和消息类型的映射。握手阶段请求号为 0。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// 服务端主动声明支持的协议与能力。
    Hello(Offer),
    /// 宿主确认的唯一版本和能力。
    Ready(Offer),
    /// 业务请求。
    Request(u64, Vec<u8>),
    /// 取消所指请求。
    Cancel(u64),
    /// 响应分片。
    Chunk(u64, Vec<u8>),
    /// 最后一段响应。
    Done(u64, Vec<u8>),
    /// 单个请求失败，连接可以继续使用。
    Error(u64, Vec<u8>),
}

impl Message {
    /// 从管道中读一帧。长度通过检查后才分配内存。
    ///
    /// # Errors
    ///
    /// 未知种类、无效长度、握手格式错误或管道中断。
    pub fn read(mut input: impl Read) -> io::Result<Self> {
        let mut header = [0u8; 4];
        input.read_exact(&mut header)?;
        let len = u32::from_le_bytes(header) as usize;
        if !(HEADER..=HEADER + MAX_PAYLOAD).contains(&len) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut kind = [0u8; 1];
        let mut id = [0u8; 8];
        input.read_exact(&mut kind)?;
        input.read_exact(&mut id)?;
        let id = u64::from_le_bytes(id);
        let mut body = vec![0u8; len - HEADER];
        input.read_exact(&mut body)?;
        Ok(match (kind[0], id) {
            (1, 0) => Self::Hello(Offer::parse(&body).ok_or(io::ErrorKind::InvalidData)?),
            (2, 0) => Self::Ready(
                Offer::parse(&body)
                    .filter(|o| o.min == o.max)
                    .ok_or(io::ErrorKind::InvalidData)?,
            ),
            (_, 0) => return Err(io::ErrorKind::InvalidData.into()),
            (3, _) => Self::Request(id, body),
            (4, _) if body.is_empty() => Self::Cancel(id),
            (5, _) if !body.is_empty() => Self::Chunk(id, body),
            (6, _) => Self::Done(id, body),
            (7, _) => Self::Error(id, body),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        })
    }

    /// 编码一帧并刷新输出管道。
    ///
    /// # Errors
    ///
    /// 负载超过单帧上限、非法请求号、握手错误或写入失败。
    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        let hello;
        let (kind, id, body): (u8, u64, &[u8]) = match self {
            Self::Hello(o) => {
                hello = o.bytes();
                (1, 0, &hello)
            }
            Self::Ready(o) if o.min == o.max => {
                hello = o.bytes();
                (2, 0, &hello)
            }
            Self::Request(id, data) => (3, *id, data),
            Self::Cancel(id) => (4, *id, &[]),
            Self::Chunk(id, data) if !data.is_empty() => (5, *id, data),
            Self::Done(id, data) => (6, *id, data),
            Self::Error(id, data) => (7, *id, data),
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        if (kind > 2 && id == 0) || body.len() > MAX_PAYLOAD {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        output.write_all(&((HEADER + body.len()) as u32).to_le_bytes())?;
        output.write_all(&[kind])?;
        output.write_all(&id.to_le_bytes())?;
        output.write_all(body)?;
        output.flush()
    }
}

/// 调用失败。除 `Rejected` 外，发送过的请求失败后会关闭连接，防止迟到的响应污染新请求。
#[derive(Debug)]
pub enum Error {
    /// 管道或进程错误。
    Io(io::Error),
    /// 握手不匹配。
    Incompatible,
    /// 消息种类或请求号不匹配。
    Invalid,
    /// 已关闭。
    Closed,
    /// 超过等待期限。
    Timeout,
    /// 已取消。
    Cancelled,
    /// 请求或回复过大。
    TooLarge,
    /// 对端拒绝请求，附带诊断。
    Rejected(Vec<u8>),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// 字段顺序保证先终止进程组和关闭两路通道，再等待所有管道线程退出。
struct Pipes {
    _process: Process,
    send: SyncSender<Message>,
    recv: Receiver<io::Result<Message>>,
    workers: Workers,
}

struct Workers(Vec<thread::JoinHandle<()>>);

impl Drop for Workers {
    fn drop(&mut self) {
        for worker in self.0.drain(..) {
            let _ = worker.join();
        }
    }
}

impl Pipes {
    fn start(mut process: Process) -> io::Result<(Self, Receiver<io::Result<()>>)> {
        let mut input = process.take_stdin().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut output = process.take_stdout().ok_or(io::ErrorKind::BrokenPipe)?;
        let errors = process.take_stderr();
        let (send, writer) = mpsc::sync_channel::<Message>(2);
        let (reader, recv) = mpsc::sync_channel(1);
        let (ready, written) = mpsc::sync_channel(1);
        let failures = reader.clone();
        let mut pipes = Self {
            _process: process,
            send,
            recv,
            workers: Workers(Vec::with_capacity(3)),
        };
        let workers = &mut pipes.workers.0;
        // 业务错误在协议帧中返回。丢弃诊断日志时同样持续排空管道。
        if let Some(mut errors) = errors {
            workers.push(
                thread::Builder::new()
                    .name("inlay-component stderr".into())
                    .spawn(move || {
                        let _ = io::copy(&mut errors, &mut io::sink());
                    })?,
            );
        }
        // 写管道可能在对端停止读取时阻塞。主机等待的是有期限的响应，超时后回收进程。
        workers.push(
            thread::Builder::new()
                .name("inlay-component stdin".into())
                .spawn(move || {
                    // 只有确认 Ready 已写入管道，宿主才会提交安装并接受业务调用。
                    let Ok(first) = writer.recv() else { return };
                    let result = first.write(&mut input);
                    let failed = result.is_err();
                    if ready.send(result).is_err() || failed {
                        return;
                    }
                    while let Ok(message) = writer.recv() {
                        if let Err(error) = message.write(&mut input) {
                            let _ = failures.send(Err(error));
                            break;
                        }
                    }
                })?,
        );
        workers.push(
            thread::Builder::new()
                .name("inlay-component stdout".into())
                .spawn(move || {
                    loop {
                        let frame = Message::read(&mut output);
                        let failed = frame.is_err();
                        if reader.send(frame).is_err() || failed {
                            break;
                        }
                    }
                })?,
        );
        Ok((pipes, written))
    }

    fn send(&self, message: Message) -> Result<(), Error> {
        self.send.try_send(message).map_err(|_| Error::Closed)
    }

    fn wait(&self, timeout: Duration) -> Result<Message, Error> {
        receive(&self.recv, timeout)
    }
}

fn receive<T>(receiver: &Receiver<io::Result<T>>, timeout: Duration) -> Result<T, Error> {
    match receiver.recv_timeout(timeout) {
        Ok(frame) => frame.map_err(Error::Io),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(Error::Timeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(Error::Closed),
    }
}

fn handshake<T>(
    receiver: &Receiver<io::Result<T>>,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<T, Error> {
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Timeout);
        }
        match receive(receiver, left.min(CANCEL_POLL)) {
            Err(Error::Timeout) => continue,
            _ if cancelled.load(Ordering::Acquire) => return Err(Error::Cancelled),
            result => return result,
        }
    }
}

/// 完成能力握手的组件连接，未激活前没有进程或线程。
pub struct Session {
    pipes: Option<Pipes>,
    version: u32,
    serial: u64,
}

impl Session {
    /// 接管官方组件的进程，等待声明并确认使用的协议。
    ///
    /// # Errors
    ///
    /// 超时、失联、协议或能力不相容时回收进程并返回错误。
    pub fn connect(process: Process, required: Offer, timeout: Duration) -> Result<Self, Error> {
        Self::connect_cancellable(process, required, timeout, &AtomicBool::new(false))
    }

    /// 握手期间响应宿主取消。未收到有效首帧时不发送任何请求，关闭会话时回收进程。
    ///
    /// # Errors
    /// 超时、失联、取消、协议或能力不相容时返回对应错误。
    pub fn connect_cancellable(
        process: Process,
        required: Offer,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<Self, Error> {
        let deadline = Instant::now().checked_add(timeout).ok_or(Error::Timeout)?;
        if cancelled.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        let (pipes, written) = Pipes::start(process)?;
        let Message::Hello(peer) = handshake(&pipes.recv, deadline, cancelled)? else {
            return Err(Error::Invalid);
        };
        let version = required.negotiate(peer).ok_or(Error::Incompatible)?;
        pipes.send(Message::Ready(Offer {
            min: version,
            max: version,
            ..required
        }))?;
        handshake(&written, deadline, cancelled)?;
        Ok(Self {
            pipes: Some(pipes),
            version,
            serial: 0,
        })
    }

    /// 本次连接实际协商的版本。
    pub fn version(&self) -> u32 {
        self.version
    }

    /// 发送单次请求，阻塞等待结果。取消时尽力通知对端并关闭连接。禁止自动重试。
    ///
    /// # Errors
    ///
    /// 对端拒绝、超时、取消、超限、失联或协议错误时返回相应原因。
    pub fn call(
        &mut self,
        payload: Vec<u8>,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<Vec<u8>, Error> {
        if cancelled.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        if payload.len() > MAX_PAYLOAD {
            return Err(Error::TooLarge);
        }
        let Some(deadline) = Instant::now().checked_add(timeout) else {
            return Err(Error::Timeout);
        };
        if timeout.is_zero() {
            return Err(Error::Timeout);
        }
        let pipes = self.pipes.take().ok_or(Error::Closed)?;
        self.serial = self.serial.checked_add(1).ok_or(Error::Closed)?;
        let id = self.serial;
        pipes.send(Message::Request(id, payload))?;
        let mut bytes = Vec::new();
        loop {
            if cancelled.load(Ordering::Acquire) {
                let _ = pipes.send(Message::Cancel(id));
                let _ = pipes.wait(CANCEL_WAIT);
                return Err(Error::Cancelled);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout);
            }
            let message = match pipes.wait(left.min(CANCEL_POLL)) {
                Err(Error::Timeout) => continue,
                result => result?,
            };
            let done = matches!(message, Message::Done(..));
            match message {
                Message::Error(key, reason) if key == id => {
                    self.pipes = Some(pipes);
                    return Err(Error::Rejected(reason));
                }
                Message::Chunk(key, part) | Message::Done(key, part) if key == id => {
                    if bytes.len() + part.len() > MAX_REPLY {
                        return Err(Error::TooLarge);
                    }
                    bytes.extend_from_slice(&part);
                    if done {
                        self.pipes = Some(pipes);
                        return Ok(bytes);
                    }
                }
                _ => return Err(Error::Invalid),
            }
        }
    }
}

#[cfg(test)]
mod tests;
