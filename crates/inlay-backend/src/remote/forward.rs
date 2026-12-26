//! 端口转发：把远端主机上本机回环地址的一个端口转发到本机，供浏览器打开远端终端里启动的开发
//! 服务器。
//!
//! 先经连接在远端查出有程序监听的回环地址。连接以可复用的方式建立时（见 `Ssh::share`），转发
//! 挂在这条连接上（`ssh -O forward`），不再登录，连接结束时随之消失；否则另起一个只转发端口的
//! `ssh -N`，断开连接时结束它。本机一侧只监听回环地址，其他机器连不上。

use std::io::{self, Read};
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::{Exec, Session, Ssh, Unavailable, registry, ssh_options, unavailable};
use crate::Target;

/// 等待转发就绪的最长时间（30 秒）：另起 `ssh` 时含连接和登录，不复用连接时可能要等用户的
/// 密钥代理确认。
const READY: Duration = Duration::from_secs(30);

/// 检查转发是否就绪的间隔（毫秒）。
const POLL: Duration = Duration::from_millis(50);

/// 在远端查询监听的地址等待的最长时间（10 秒）：每个地址最多 3 秒，另加一次往返。
const LISTENING: Duration = Duration::from_secs(10);

/// 服务进程的 `listening` 查询在各地址上都没有程序监听时的退出码。
const NOT_LISTENING: i32 = 3;

/// 本机的端口在选好之后、`ssh` 监听之前被占用时，最多选几次端口。
const BIND_ATTEMPTS: usize = 3;

/// 留下的 `ssh` 错误输出的字节数上限：只用于说明失败的原因。
const STDERR_KEEP: usize = 4096;

/// 一个已建立的转发。
struct Forward {
    target: Target,
    generation: u64,
    id: u64,
    spec: String,
    https: bool,
    /// 网址中远端的主机和端口。
    remote: (String, u16),
    /// 本机的端口。
    local: u16,
    /// 只转发端口的 `ssh`；挂在复用的连接上时为 `None`。
    child: Option<Child>,
    /// Windows 上放着 `child` 的作业对象：本程序意外结束、句柄随之关闭时系统结束 `ssh`。
    #[cfg(windows)]
    _job: Option<std::os::windows::io::OwnedHandle>,
}

/// 进程中已建立的转发。
static FORWARDS: Mutex<Vec<Forward>> = Mutex::new(Vec::new());

/// 正在建立转发时持有：同一个端口连点两次时，第二次等第一次建好后沿用，不另选端口。
static ESTABLISHING: Mutex<()> = Mutex::new(());

/// 把 `target` 上回环地址 `host`（`localhost`、`127.0.0.1`、`0.0.0.0`、`::1`、`::`）的端口
/// `port` 转发到本机，返回转发快照：端口空闲时与远端相同，否则另选一个空闲的端口。同一个
/// 端口已经转发过时沿用。以 https 记录服务列表重开此端口所需的协议。
///
/// 服务监听的是 IPv4 还是 IPv6 的回环地址，从网址上看不出（`localhost`），各主机上的 `sshd`
/// 解析 `localhost` 的结果也不同：先在远端查出有程序监听的地址（服务进程的 `listening`
/// 查询），转发到这个地址。不复用连接时按 `options` 另起 `ssh`（不让它成为被复用的一方），
/// `prepare` 为它补上环境变量（输入请求的通道）。会等待网络，不能在界面线程上调用。
///
/// # Errors
///
/// 没有到 `target` 的连接时返回连接的错误；远端没有程序在这个端口上监听时返回
/// [`io::ErrorKind::ConnectionRefused`]；`ssh` 无法转发时返回它报告的原因；超过等待时间时
/// 返回 [`io::ErrorKind::TimedOut`]。
pub fn forward_port(
    session: &Session,
    host: &str,
    port: u16,
    https: bool,
    options: Ssh,
    prepare: &dyn Fn(&mut Command),
) -> io::Result<ForwardedPort> {
    if port == 0 || !matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "::1" | "::") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let _establishing = ESTABLISHING.lock().unwrap_or_else(PoisonError::into_inner);
    let target = session.target();
    if !session.is_current() {
        return Err(unavailable(Unavailable::NotConnected));
    }
    let remote = (host.to_owned(), port);
    {
        let mut forwards = lock();
        // 已经结束的 `ssh` 不再算数。
        forwards
            .retain_mut(|f| (f.child.as_mut()).is_none_or(|c| matches!(c.try_wait(), Ok(None))));
        if let Some(found) = forwards.iter_mut().find(|f| {
            f.target == *target && f.generation == session.generation() && f.remote == remote
        }) {
            found.https = https;
            return Ok(found.snapshot());
        }
    }
    let address = listening(session, host, port)?;
    let (local, spec, mut child) = establish(session, &address, port, options, prepare)?;
    // 断开和转发登记共用同一代检查，迟到的转发不能挂到重连后的主机。
    let installed = registry::current(target, session.generation(), |_| {
        let forward = Forward {
            target: target.clone(),
            generation: session.generation(),
            id: next_forward_id(),
            https,
            spec,
            remote,
            local,
            #[cfg(windows)]
            _job: child.as_ref().and_then(super::server::tree::job_for),
            child: child.take(),
        };
        let snapshot = forward.snapshot();
        lock().push(forward);
        snapshot
    });
    if let Some(forward) = installed {
        Ok(forward)
    } else {
        if let Some(mut child) = child {
            end(&mut child);
            let _ = child.wait();
        }
        Err(unavailable(Unavailable::NotConnected))
    }
}

/// 把 `target` 上的 `address:port` 转发到本机空闲的端口，返回本机的端口，以及不复用连接时另起
/// 的 `ssh`；参数见 [`forward_port`]。
fn establish(
    session: &Session,
    address: &str,
    port: u16,
    options: Ssh,
    prepare: &dyn Fn(&mut Command),
) -> io::Result<(u16, String, Option<Child>)> {
    let target = session.target();
    // 远端的 IPv6 地址写在方括号中；本机监听 `localhost` 的 IPv4 和 IPv6 回环地址。
    let address = match address.contains(':') {
        true => format!("[{address}]"),
        false => address.to_owned(),
    };
    let mut attempts = 0;
    loop {
        let shared = registry::current(target, session.generation(), |connection| {
            connection.shared()
        })
        .ok_or_else(|| unavailable(Unavailable::NotConnected))?;
        let local = free_port(port)?;
        let spec = format!("localhost:{local}:{address}:{port}");
        let established = match shared {
            Some(shared) => control(target, &shared, "forward", &spec).map(|()| None),
            None => {
                let options = Ssh {
                    share: false,
                    ..options
                };
                let mut command = ssh_options(target, options);
                command.args(["-N", "-o", "ExitOnForwardFailure=yes", "-L", &spec]);
                command.arg(&*target.host());
                prepare(&mut command);
                start(command, local).map(Some)
            }
        };
        attempts += 1;
        match established {
            Ok(child) => return Ok((local, spec, child)),
            // 选好的端口在 `ssh` 监听之前被别的程序占用了：换一个再试。
            Err(_) if attempts < BIND_ATTEMPTS && free_port(local).ok() != Some(local) => {}
            Err(error) => return Err(error),
        }
    }
}

/// 在 `target` 上查出有程序在端口 `port` 上监听的回环地址：网址的主机 `host` 是 `localhost`
/// 或监听所有地址（`0.0.0.0`、`::`）时，IPv4 和 IPv6 的回环地址都可能，依次查。
///
/// 远端的服务进程版本较旧、不认这条查询时，取第一个可能的地址。
///
/// # Errors
///
/// 都没有程序监听时返回 [`io::ErrorKind::ConnectionRefused`]；连接的错误原样返回。
fn listening(session: &Session, host: &str, port: u16) -> io::Result<String> {
    let candidates: &[&str] = match host {
        "localhost" | "0.0.0.0" => &["127.0.0.1", "::1"],
        "::" => &["::1", "127.0.0.1"],
        host => &[host][..],
    };
    let exec = candidates.iter().fold(
        Exec::this_server().arg("listening").arg(port.to_string()),
        |exec, address| exec.arg(address),
    );
    let deadline = Instant::now() + LISTENING;
    let output = session.exec(&exec, &|| Instant::now() >= deadline)?;
    let found = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    match output.code {
        Some(NOT_LISTENING) => Err(io::ErrorKind::ConnectionRefused.into()),
        // 旧版本的服务进程把不认得的参数当作普通的启动，什么也不输出。
        Some(0) if found.is_empty() => Ok(candidates[0].to_owned()),
        Some(0) if candidates.contains(&found.as_str()) => Ok(found),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn next_forward_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// 当前进程的转发快照。用单次转发的 ID 关闭，旧菜单不能关掉重连后的同名端口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardedPort {
    id: u64,
    /// 连接的目标主机。
    pub target: Target,
    /// 建立转发时的连接代号。
    pub generation: u64,
    /// 远端服务网址中的回环主机名或地址。
    pub host: String,
    /// 远端端口。
    pub port: u16,
    /// 用户最近为此转发选择的是 HTTPS。
    pub https: bool,
    /// 本机转发入口。
    pub local: u16,
}

/// 已连接的映射。不会发起新的连接。
pub fn forwarded_ports() -> Vec<ForwardedPort> {
    let mut forwards = lock();
    forwards.retain_mut(|f| {
        f.child
            .as_mut()
            .is_none_or(|c| matches!(c.try_wait(), Ok(None)))
    });
    forwards.iter().map(Forward::snapshot).collect()
}

impl Forward {
    fn snapshot(&self) -> ForwardedPort {
        ForwardedPort {
            id: self.id,
            target: self.target.clone(),
            generation: self.generation,
            host: self.remote.0.clone(),
            port: self.remote.1,
            https: self.https,
            local: self.local,
        }
    }
}

/// 停止一条转发。只结束本程序发起的隧道，保留 SSH 会话。
///
/// # Errors
/// 关闭失败或复用的主连接已断开。
pub fn stop_forwarded_port(port: &ForwardedPort) -> io::Result<()> {
    let _establishing = ESTABLISHING.lock().unwrap_or_else(PoisonError::into_inner);
    let mut forward = {
        let mut forwards = lock();
        let Some(i) = forwards.iter().position(|f| f.id == port.id) else {
            return Ok(());
        };
        forwards.swap_remove(i)
    };
    if let Some(child) = &mut forward.child {
        end(child);
        child.wait()?;
        return Ok(());
    }
    let target = forward.target.clone();
    let generation = forward.generation;
    let shared = registry::current(&target, generation, |c| c.shared())
        .flatten()
        .ok_or_else(|| unavailable(Unavailable::NotConnected))?;
    let result = control(&target, &shared, "cancel", &forward.spec);
    if result.is_err() {
        let _ = registry::current(&target, generation, |_| lock().push(forward));
    }
    result
}

/// 检查同一代远端会话的回环 TCP 端口，不建立转发。
///
/// # Errors
/// 会话断开、超时、服务端不支持或查询失败。
pub fn loopback_listening(
    session: &Session,
    port: u16,
    cancel: &dyn Fn() -> bool,
) -> io::Result<bool> {
    let command = Exec::this_server()
        .arg("listening")
        .arg(port.to_string())
        .arg("127.0.0.1")
        .arg("::1");
    let result = session.exec(&command, cancel)?;
    match result.code {
        Some(0) if matches!(result.stdout.as_slice(), b"127.0.0.1" | b"::1") => Ok(true),
        Some(NOT_LISTENING) => Ok(false),
        _ => Err(io::ErrorKind::Unsupported.into()),
    }
}

/// 停止全部转发：本程序退出时调用，另起的 `ssh` 不留在后台。
pub fn stop_port_forwards() {
    stop_forwards(None);
}

/// 停止转发：`target` 为 `None` 时停止全部。挂在复用的连接上的转发随连接结束，不另行处理。
pub(super) fn stop_forwards(target: Option<&Target>) {
    let mut forwards = lock();
    let (stopped, kept) = std::mem::take(&mut *forwards)
        .into_iter()
        .partition(|f| target.is_none_or(|target| f.target == *target));
    *forwards = kept;
    drop(forwards);
    let mut children: Vec<Child> = (stopped.into_iter()).filter_map(|f| f.child).collect();
    if children.is_empty() {
        return;
    }
    // 立即结束（本程序随后可能退出），在后台回收，不在调用的线程上等待。
    children.iter_mut().for_each(end);
    thread::spawn(move || {
        for mut child in children {
            let _ = child.wait();
        }
    });
}

fn lock() -> std::sync::MutexGuard<'static, Vec<Forward>> {
    FORWARDS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 返回本机空闲的端口：`preferred` 在 IPv4 和 IPv6 的回环地址上都空闲时取它，否则由系统另选。
///
/// 没有 IPv6 时只看 IPv4。端口在检查之后、`ssh` 监听之前被占用时，转发失败并报告原因。
fn free_port(preferred: u16) -> io::Result<u16> {
    choose_port(preferred, |port| {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = v4.local_addr()?.port();
        match TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => Err(error),
            _ => Ok(port),
        }
    })
}

fn choose_port(preferred: u16, free: impl Fn(u16) -> io::Result<u16>) -> io::Result<u16> {
    // 系统另选的端口在 IPv6 上可能已被占用：多试几次。
    free(preferred).or_else(|_| {
        (0..8)
            .find_map(|_| free(0).ok())
            .ok_or(io::ErrorKind::AddrInUse.into())
    })
}

/// 在复用的连接上加一个转发，`spec` 是 `-L` 的值；`shared` 是复用连接的选项（见 [`shared`]）。
/// 等 `ssh -O forward` 结束。
///
/// # Errors
///
/// 无法运行、超过等待时间，或以失败结束时返回错误，后者带着 `ssh` 报告的原因。
fn control(target: &Target, shared: &[String], action: &str, spec: &str) -> io::Result<()> {
    let mut command = ssh_options(target, Ssh::default());
    command.args(shared).args(["-O", action, "-L", spec]);
    command.arg(&*target.host());
    let mut child = (command.stdin(Stdio::null()).stdout(Stdio::null()))
        .stderr(Stdio::piped())
        .spawn()?;
    let stderr = collect(child.stderr.take());
    let deadline = Instant::now() + READY;
    loop {
        if let Some(status) = child.try_wait()? {
            return match status.success() {
                true => Ok(()),
                false => Err(failed(&stderr)),
            };
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(POLL);
    }
}

/// 启动只转发端口的 `ssh`，等本机的端口可以连接时返回它。
///
/// Unix 上由 `sh` 看管：`sh` 的标准输入是本程序持有的管道，本程序退出（包括意外结束）时
/// 管道关闭，`sh` 随即结束 `ssh`，不留在后台。Windows 上由作业对象做同样的事（见
/// `Forward::_job`）。
///
/// # Errors
///
/// 无法启动、在就绪之前结束或超过等待时间时返回错误，前者带着 `ssh` 报告的原因。
fn start(command: Command, local: u16) -> io::Result<Child> {
    let mut command = guarded(command);
    let mut child = (command.stdout(Stdio::null()))
        .stderr(Stdio::piped())
        .spawn()?;
    // 一直读走错误输出：浏览器连到远端没有监听的端口时 `ssh` 每次都写一行，管道写满会使它停住。
    let stderr = collect(child.stderr.take());
    let deadline = Instant::now() + READY;
    let address = (Ipv4Addr::LOCALHOST, local).into();
    loop {
        if child.try_wait()?.is_some() {
            end(&mut child);
            // 留给读线程读完最后的输出。
            thread::sleep(POLL);
            return Err(failed(&stderr));
        }
        if TcpStream::connect_timeout(&address, POLL).is_ok() {
            return Ok(child);
        }
        if Instant::now() >= deadline {
            end(&mut child);
            let _ = child.wait();
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(POLL);
    }
}

/// 读到本程序的管道关闭就结束 `ssh` 的脚本：`ssh` 是脚本的参数，退出码同 `ssh`。
///
/// 非交互的 `sh` 把后台命令的标准输入换成 `/dev/null`，因此先把管道留在 3 号描述符上。
#[cfg(unix)]
const GUARD: &str = concat!(
    r#"exec 3<&0; "$@" </dev/null 3<&- & s=$!; "#,
    r#"{ read -r _ <&3; kill "$s"; } 2>/dev/null & wait "$s""#,
);

/// 返回在 `sh` 的看管下运行 `command` 的命令（见 [`start`]），标准输入是管道。
#[cfg(unix)]
fn guarded(command: Command) -> Command {
    let mut guard = Command::new("sh");
    guard.args(["-c", GUARD, "sh"]).arg(command.get_program());
    guard.args(command.get_args());
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => guard.env(key, value),
            None => guard.env_remove(key),
        };
    }
    guard.stdin(Stdio::piped());
    guard
}

/// Windows 上由作业对象看管，命令不变。
#[cfg(not(unix))]
fn guarded(mut command: Command) -> Command {
    command.stdin(Stdio::null());
    command
}

/// 结束 `start` 启动的 `ssh`：Unix 上关掉看管它的 `sh` 的标准输入，`sh` 随即结束 `ssh`。
fn end(child: &mut Child) {
    drop(child.stdin.take());
    let _ = child.kill();
}

/// 在后台读完 `stream`，留下最后 [`STDERR_KEEP`] 字节。
fn collect(stream: Option<impl Read + Send + 'static>) -> Arc<Mutex<Vec<u8>>> {
    let kept = Arc::new(Mutex::new(Vec::new()));
    if let Some(mut stream) = stream {
        let into = Arc::clone(&kept);
        thread::spawn(move || {
            let mut buf = [0; 1024];
            while let Ok(n) = stream.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut kept = into.lock().unwrap_or_else(PoisonError::into_inner);
                kept.extend_from_slice(&buf[..n]);
                let over = kept.len().saturating_sub(STDERR_KEEP);
                kept.drain(..over);
            }
        });
    }
    kept
}

/// `ssh` 失败的错误：取它报告的最后一行。
fn failed(stderr: &Mutex<Vec<u8>>) -> io::Error {
    let stderr = stderr.lock().unwrap_or_else(PoisonError::into_inner);
    let text = String::from_utf8_lossy(&stderr);
    let line = text.lines().map(str::trim).rfind(|l| !l.is_empty());
    io::Error::other(line.unwrap_or("ssh exited").to_owned())
}

#[cfg(test)]
mod tests;
