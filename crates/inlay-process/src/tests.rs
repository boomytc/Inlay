//! 服务进程回收、进程组和管道释放。

use super::*;
use std::io::Read;

/// 等待子进程管道关闭的测试时限（5 秒）。
///
/// 为线程调度留出时间。测试中的子进程未被终止时 30 秒后才退出，时限远小于此。
const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// 断言管道的写入端在时限内全部关闭，即持有它的进程都已结束。
fn assert_closes(mut pipe: impl Read + Send + 'static) {
    let (done, closed) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = io::copy(&mut pipe, &mut io::sink());
        let _ = done.send(());
    });
    assert!(closed.recv_timeout(CLOSE_WAIT).is_ok());
}

/// 服务器正常退出后，释放句柄时结束它留在后台的子进程，使其不再占用输出管道。
#[cfg(unix)]
#[test]
fn dropping_an_exited_server_kills_its_leftover_children() {
    let mut process = Process::spawn(Command::new("sh").args(["-c", "sleep 30 & exit 0"])).unwrap();
    let stdout = process.0.stdout.take().unwrap();
    assert!(process.0.wait().unwrap().success());
    drop(process);
    assert_closes(stdout);
}

/// 组长已回收时，只在组号没有对应进程时向进程组发信号；组号对应的进程存在时不发信号。
#[cfg(unix)]
#[test]
fn reaped_leader_group_is_signaled_only_while_its_pid_is_unused() {
    let mut process = Process::spawn(Command::new("sh").args(["-c", "sleep 30 & exit 0"])).unwrap();
    let stdout = process.0.stdout.take().unwrap();
    let group = libc::pid_t::try_from(process.0.id()).unwrap();
    assert!(process.0.wait().unwrap().success());
    assert!(may_signal_group(group, true));
    assert!(may_signal_group(group, false));
    // 测试进程自身存在，用它的进程号代表已被新进程占用的组号。
    let taken = libc::pid_t::try_from(std::process::id()).unwrap();
    assert!(!may_signal_group(taken, true));
    drop(process);
    assert_closes(stdout);
}

/// 终止经命令解释器启动的服务器时，一并结束解释器启动的进程。
#[test]
fn killing_a_server_kills_the_processes_it_started() {
    #[cfg(unix)]
    let mut command = Command::new("sh");
    // 子进程先在后台启动再输出：读到输出时子进程已经存在。先输出再启动时，终止信号可能恰好
    // 赶上创建子进程，新进程收不到发给进程组的信号。
    #[cfg(unix)]
    command.args(["-c", "sleep 30 & echo ready; wait"]);
    #[cfg(windows)]
    let mut command = Command::new("cmd");
    // 服务器启动后才放入作业对象。第一个 `ping` 间隔 1 秒发两次请求，期间完成放入，
    // 第二个 `ping` 因而在作业对象中启动；第一个的输出丢弃，读到的输出来自第二个。
    #[cfg(windows)]
    std::os::windows::process::CommandExt::raw_arg(
        command.arg("/C"),
        "ping -n 2 127.0.0.1 >nul & ping -n 30 127.0.0.1",
    );
    let mut process = Process::spawn(&mut command).unwrap();
    let mut stdout = process.0.stdout.take().unwrap();
    // 读到输出后再终止，此时解释器已经启动了子进程。
    assert!(stdout.read(&mut [0; 64]).unwrap() > 0);
    process.kill();
    assert_closes(stdout);
    let _ = process.0.wait();
}
