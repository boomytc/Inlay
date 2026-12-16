//! 主程序这边：启动辅助进程，在后台线程里收发消息。
//!
//! 读和写各一个线程：主线程发消息只编码进待写的缓冲，辅助进程无响应时也不阻塞界面线程；收到的
//! 消息放进队列，并调用一次 `wake` 唤醒事件循环，主程序取完以后再收到消息才再次唤醒。辅助进程
//! 由连接持有。销毁连接时关闭写管道并限时回收进程。
//!
//! 收发各用一个带锁的队列而不用 `std::sync::mpsc`：通道每种元素类型都要带上一整套实现，本模块的
//! 用法简单，自己实现的代码更少。

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use inlay_process::{Control, Process};

use crate::protocol::{Decoder, FromHelper, Message, ToHelper};

/// 待写给辅助进程的字节。
#[derive(Default)]
struct Outbox {
    /// 待写的字节。
    bytes: Vec<u8>,
    /// 连接已经关闭（写线程把剩下的写完随即退出），或者写入失败（辅助进程不在了）。
    closed: bool,
}

/// 收到的消息。
#[derive(Default)]
struct Inbox {
    /// 收到的消息，先进先出。
    messages: VecDeque<FromHelper>,
    /// 读线程结束了：辅助进程退出了，或者发来的数据不对。
    closed: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 主线程、两条管道和进程回收各持一份。最后一个持有者退出后才能唤醒等待重启的宿主。
type Notify = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Retirement(Mutex<Vec<Notify>>);

impl Drop for Retirement {
    fn drop(&mut self) {
        let handlers = self.0.get_mut().unwrap_or_else(PoisonError::into_inner);
        for handler in handlers.drain(..) {
            handler();
        }
    }
}

/// 和一个辅助进程的连接。
///
/// 丢弃连接时关闭辅助进程的 stdin，辅助进程挂断所有终端后退出。
pub struct Client {
    process: Option<Process>,
    started: Instant,
    outbox: Arc<(Mutex<Outbox>, Condvar)>,
    inbox: Arc<Mutex<Inbox>>,
    woken: Arc<AtomicBool>,
    retirement: Arc<Retirement>,
}

/// [`Client::poll`] 的结果。
#[derive(Debug)]
pub enum Poll {
    /// 一条消息。
    Message(FromHelper),
    /// 暂时没有消息了。
    Empty,
    /// 辅助进程退出了，或者发来的数据不对，连接已经断开。
    Closed,
}

impl Client {
    /// 接管经宿主核验并启动的终端组件，收到消息时在读线程里调用 `wake`。
    ///
    /// # Errors
    ///
    /// 缺少管道或无法创建线程时返回错误，已启动的进程和线程一并停止。
    pub fn attach(mut process: Process, wake: impl Fn() + Send + 'static) -> io::Result<Client> {
        let stdin = process.take_stdin().ok_or(io::ErrorKind::BrokenPipe)?;
        let stdout = process.take_stdout().ok_or(io::ErrorKind::BrokenPipe)?;
        let outbox = Arc::new((Mutex::new(Outbox::default()), Condvar::new()));
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let woken = Arc::new(AtomicBool::new(false));
        let client = Client {
            process: Some(process),
            started: Instant::now(),
            outbox,
            inbox: inbox.clone(),
            woken: woken.clone(),
            retirement: Arc::default(),
        };
        let pending = Arc::clone(&client.outbox);
        let writer = client.retirement.clone();
        thread::Builder::new()
            .name("inlay-pty 写".into())
            .spawn(move || {
                let _writer = writer;
                write_messages(stdin, &pending);
            })?;
        let (received, flag) = (inbox, woken);
        let reader = client.retirement.clone();
        thread::Builder::new()
            .name("inlay-pty 读".into())
            .spawn(move || {
                let _reader = reader;
                read_messages(stdout, &received, &flag, &wake);
                // 辅助进程退出了（或者数据不对）：再唤醒一次，让主程序发现并回收辅助进程。
                lock(&received).closed = true;
                wake();
            })?;

        Ok(client)
    }

    /// 在管道收发结束且辅助进程真正被回收后执行。回调只应用来释放计数并通知宿主。
    pub fn on_reaped(&mut self, done: impl FnOnce() + Send + 'static) {
        lock(&self.retirement.0).push(Box::new(done));
    }

    /// 握手截止时间。跨平台首次启动可能需要系统验证程序，预留 10 秒。
    pub fn handshake_deadline(&self) -> Instant {
        self.started + Duration::from_secs(10)
    }

    /// 发一条消息。
    ///
    /// 连接已经断开时什么也不做；下一次 [`Client::poll`] 会返回 `Closed`。
    pub fn send(&self, message: &ToHelper) {
        let (outbox, ready) = &*self.outbox;
        let mut outbox = lock(outbox);
        if !outbox.closed {
            message.encode(&mut outbox.bytes);
            ready.notify_one();
        }
    }

    /// 取一条收到的消息。
    ///
    /// 主程序被叫醒后应一直取到 `Empty` 或 `Closed`。
    pub fn poll(&self) -> Poll {
        let take = || {
            let mut inbox = lock(&self.inbox);
            match inbox.messages.pop_front() {
                Some(message) => Poll::Message(message),
                None if inbox.closed => Poll::Closed,
                None => Poll::Empty,
            }
        };
        match take() {
            Poll::Empty => {
                // 先清除标志再检查一次：清除之后才到的消息会再次唤醒，不会漏掉。
                self.woken.store(false, Ordering::Release);
                take()
            }
            other => other,
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // 写线程写完剩下的字节就退出，辅助进程的 stdin 随之关闭，挂断终端后退出，读线程回收它。
        let (outbox, ready) = &*self.outbox;
        lock(outbox).closed = true;
        ready.notify_one();
        // 辅助进程用最多 1 秒保留输出并回收终端。允许它自行结束，超时再由
        // Process 的析构函数终止进程组。启动失败时同样自动释放进程。
        if let Some(mut process) = self.process.take() {
            let reaper = self.retirement.clone();
            let _ = thread::Builder::new()
                .name("inlay-pty 回收".into())
                .spawn(move || {
                    let _reaper = reaper;
                    let until = Instant::now() + Duration::from_secs(2);
                    while Instant::now() < until && matches!(process.try_wait(), Ok(None)) {
                        thread::sleep(Duration::from_millis(20));
                    }
                    drop(process);
                });
        }
    }
}

/// 写线程：有字节就整批写出去。
///
/// 连接已经关闭，或者写不进去（辅助进程不在了）时返回。
fn write_messages(mut stdin: impl Write, outbox: &(Mutex<Outbox>, Condvar)) {
    let (outbox, ready) = outbox;
    loop {
        let bytes = {
            let mut pending = lock(outbox);
            while pending.bytes.is_empty() && !pending.closed {
                pending = ready.wait(pending).unwrap_or_else(PoisonError::into_inner);
            }
            if pending.bytes.is_empty() {
                return;
            }
            std::mem::take(&mut pending.bytes)
        };
        if stdin
            .write_all(&bytes)
            .and_then(|()| stdin.flush())
            .is_err()
        {
            lock(outbox).closed = true;
            return;
        }
    }
}

/// 读线程：把辅助进程发来的字节拼成消息放进队列，每批唤醒一次事件循环。
///
/// 辅助进程退出、数据不对时返回。
fn read_messages(mut stdout: impl Read, inbox: &Mutex<Inbox>, woken: &AtomicBool, wake: &dyn Fn()) {
    let mut decoder = Decoder::default();
    // 一次读 64 KiB：辅助进程一轮发的消息通常远小于它，读的次数少。
    let mut buf = vec![0; 64 << 10];
    loop {
        let n = match stdout.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => n,
            // 被信号打断的不算辅助进程退出，再读。
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        decoder.push(&buf[..n]);
        // 一次读到的消息一起放进队列：辅助进程一轮发的（比如重排以后的块和帧）主程序一起取到，
        // 不会只取到一半就去画。
        let mut batch = Vec::new();
        let result = loop {
            match decoder.next_message::<FromHelper>() {
                Ok(Some(message)) => batch.push(message),
                Ok(None) => break Ok(()),
                Err(error) => break Err(error),
            }
        };
        lock(inbox).messages.extend(batch);
        if let Err(error) = result {
            eprintln!("inlay: {error}");
            return;
        }
        if !woken.swap(true, Ordering::AcqRel) {
            wake();
        }
    }
}

#[cfg(test)]
mod tests;
