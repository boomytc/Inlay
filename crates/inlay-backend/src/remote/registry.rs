//! 每个目标一个已发布的连接。会话是持有者，表只管理寻址、代号和使用计数。
//! 断线重连时替换代号，旧窗口或任务的迟到释放不会误关新连接。

use super::{Connection, Exec, Output, Unavailable, forward, may_block, unavailable};
use crate::Target;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

struct Entry {
    connection: Arc<Connection>,
    generation: u64,
    users: usize,
}

type Connections = HashMap<Target, Entry>;
static CONNECTIONS: LazyLock<Mutex<Connections>> = LazyLock::new(Mutex::default);
static SERIAL: AtomicU64 = AtomicU64::new(1);

fn connections() -> MutexGuard<'static, Connections> {
    CONNECTIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 窗口、选择器或临时任务对一代连接的使用权。最后一个使用者离开时立即撤下
/// 虚拟路径和端口转发。已取得连接的文件操作和命令可在其独立的引用上收尾。
#[derive(Debug)]
#[must_use = "最后一个会话释放后该目标不再可用"]
pub struct Session {
    target: Target,
    generation: u64,
}

impl Session {
    /// 本会话对应的主机。
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// 连接代号，变化表示断线重连或显式替换。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 这代连接仍在表中，包括等待重新连接的意外断线。显式断开或换代后为假。
    pub fn is_registered(&self) -> bool {
        connections()
            .get(&self.target)
            .is_some_and(|e| e.generation == self.generation)
    }

    /// 连接仍然存在且没有被替换。
    pub fn is_current(&self) -> bool {
        generation(&self.target) == Some(self.generation)
    }

    /// 在本次会话的根目录执行命令。迟到任务不得使用同名主机上的新连接。
    ///
    /// # Errors
    /// 模块已断开、连接被替换、任务取消或命令不能运行时返回错误。
    pub fn exec(&self, exec: &Exec, cancel: &dyn Fn() -> bool) -> io::Result<Output> {
        if !may_block() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let connection = current(&self.target, self.generation, Arc::clone)
            .ok_or_else(|| unavailable(Unavailable::NotConnected))?;
        if cancel() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut exec = exec.clone();
        exec.cwd = b"/".to_vec();
        connection.exec(&exec, cancel, &|_| None)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut registry = connections();
        let Some(entry) = registry
            .get_mut(&self.target)
            .filter(|e| e.generation == self.generation)
        else {
            return;
        };
        entry.users -= 1;
        if entry.users == 0 {
            let removed = registry.remove(&self.target);
            forward::stop_forwards(Some(&self.target));
            drop(registry);
            drop(removed);
        }
    }
}

fn insert(target: Target, connection: Connection, users: usize) -> u64 {
    let generation = SERIAL.fetch_add(1, Ordering::Relaxed);
    let mut registry = connections();
    forward::stop_forwards(Some(&target));
    let old = registry.insert(
        target,
        Entry {
            generation,
            users,
            connection: Arc::new(connection),
        },
    );
    drop(registry);
    if let Some(old) = old {
        old.connection.shutdown_in_background();
    }
    generation
}

/// 仅供无应用宿主的回环测试注册连接，首次会话接管后与正式连接遵循相同生命周期。
#[cfg(any(test, feature = "test-support"))]
pub fn register(target: Target, connection: Connection) {
    insert(target, connection, 0);
}

pub(super) fn publish(target: Target, connection: Connection) -> Session {
    let generation = insert(target.clone(), connection, 1);
    Session { target, generation }
}

/// 加入当前连接，不启动新进程，连接已断开或未建立时返回空。
pub fn acquire(target: &Target) -> Option<Session> {
    let mut registry = connections();
    let entry = registry
        .get_mut(target)
        .filter(|e| !e.connection.link.closed())?;
    entry.users += 1;
    Some(Session {
        target: target.clone(),
        generation: entry.generation,
    })
}

/// 显式断开，强制结束已有请求和端口转发，其他窗口持有的旧会话立即失效。
pub fn disconnect(target: &Target) {
    let mut registry = connections();
    forward::stop_forwards(Some(target));
    let removed = registry.remove(target);
    drop(registry);
    if let Some(removed) = removed {
        removed.connection.shutdown_in_background();
    }
}

/// 断开所有目标并停止转发。
pub fn disconnect_all() {
    let mut registry = connections();
    forward::stop_forwards(None);
    let removed = std::mem::take(&mut *registry);
    drop(registry);
    for entry in removed.into_values() {
        entry.connection.shutdown_in_background();
    }
}

pub(super) fn inspect<R>(target: &Target, read: impl FnOnce(&Arc<Connection>) -> R) -> Option<R> {
    connections().get(target).map(|e| read(&e.connection))
}

/// 当前已连接的目标代号。任务在启动前据此丢弃断线重连之前的请求。
pub fn generation(target: &Target) -> Option<u64> {
    connections()
        .get(target)
        .filter(|e| !e.connection.link.closed())
        .map(|e| e.generation)
}

// 操作只做内存中的登记，持锁期间禁止网络往返。
pub(super) fn current<R>(
    target: &Target,
    generation: u64,
    run: impl FnOnce(&Arc<Connection>) -> R,
) -> Option<R> {
    connections()
        .get(target)
        .filter(|e| e.generation == generation && !e.connection.link.closed())
        .map(|e| run(&e.connection))
}

/// 当前是否有已建立且尚未中断的连接。
pub fn is_connected(target: &Target) -> bool {
    generation(target).is_some()
}

/// 是否有请求在等待而对端已有 20 秒没有动静。
pub fn is_stalled(target: &Target) -> bool {
    inspect(target, |connection| {
        !connection.link.closed() && connection.link.stalled.load(Ordering::Relaxed)
    })
    .unwrap_or(false)
}

/// 已发出的请求数，用于往返次数测量。
pub fn requests(target: &Target) -> u64 {
    inspect(target, |connection| {
        connection.link.sent.load(Ordering::Relaxed)
    })
    .unwrap_or_default()
}

/// 本次连接收到的应答字节数，含帧头，不含 SSH 和网络协议的开销。
pub fn received_bytes(target: &Target) -> u64 {
    inspect(target, |connection| {
        connection.link.received.load(Ordering::Relaxed)
    })
    .unwrap_or_default()
}

/// 返回已连接的各个目标，按名字排序。
pub fn connected() -> Vec<Target> {
    let mut targets: Vec<_> = connections()
        .iter()
        .filter(|(_, entry)| !entry.connection.link.closed())
        .map(|(target, _)| target.clone())
        .collect();
    targets.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    targets
}

pub(crate) fn connection(target: &Target) -> io::Result<Arc<Connection>> {
    if !may_block() {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    inspect(target, Arc::clone).ok_or_else(|| unavailable(Unavailable::NotConnected))
}
