//! 有明确归属的长连接服务进程和可取消的外部命令。

use std::io;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};

#[cfg(feature = "commands")]
pub mod command;

/// 服务进程的退出与终止。
pub trait Control: Send {
    /// 本机进程号；不在本机运行时为 `None`。
    fn id(&self) -> Option<u32>;
    /// 已退出时返回退出状态，仍在运行时返回 `None`。
    ///
    /// # Errors
    ///
    /// 无法查询时返回错误。
    fn try_wait(&mut self) -> io::Result<Option<Exit>>;
    /// 等待退出并返回退出状态。
    ///
    /// # Errors
    ///
    /// 无法等待时返回错误。
    fn wait(&mut self) -> io::Result<Exit>;
    /// 终止服务器及其派生的进程；已终止时没有效果。
    fn kill(&mut self);
}

/// 服务器的退出状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exit {
    /// 是否正常退出（退出码为 0）。
    pub success: bool,
    /// 用于错误说明的状态描述，例如 `exit status: 1`。
    pub text: String,
}

impl From<std::process::ExitStatus> for Exit {
    fn from(status: std::process::ExitStatus) -> Self {
        Self {
            success: status.success(),
            text: status.to_string(),
        }
    }
}

/// 服务器子进程及其派生的进程，释放时一并终止并回收服务器。
///
/// Unix 上服务器自成一个进程组，终止时向整组发信号。Windows 上服务器位于作业对象中，
/// 终止作业即结束其中的全部进程；作业句柄关闭时其中的进程同样随之结束。
pub struct Process(
    /// 可取出管道或检查退出状态的子进程句柄。
    Child,
    /// 是否已经终止过。整组终止后不会再有进程加入，再次发信号只会作用于复用了组号的进程。
    bool,
    /// 服务器所在的作业对象。无法建立时为空，此时只能终止服务器本身。
    #[cfg(windows)]
    Option<std::os::windows::io::OwnedHandle>,
);

impl Process {
    /// 启动服务器，将标准输入、标准输出和标准错误接至管道。
    ///
    /// Unix 上为服务器建立独立进程组。Windows 上不为服务器新建控制台窗口，并把它放进作业对象：
    /// 启动后才能放入，服务器在此之前启动的进程不在其中。
    ///
    /// # Errors
    ///
    /// 进程无法启动或无法创建管道时返回错误。
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        Self::spawn_with_stderr(command, Stdio::piped())
    }

    /// 自行选择标准错误的去向，标准输入和标准输出仍为管道。
    ///
    /// # Errors
    ///
    /// 无法启动子进程时返回对应错误。
    pub fn spawn_with_stderr(command: &mut Command, stderr: Stdio) -> io::Result<Self> {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(command, 0);
        // 服务器在后台运行，不需要控制台窗口，也不接收发给应用控制台的 Ctrl+C。
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(
            command,
            windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP
                | windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
        );
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()?;
        #[cfg(windows)]
        let job = job_for(&child);
        Ok(Self(
            child,
            false,
            #[cfg(windows)]
            job,
        ))
    }

    /// 取出标准输入管道，第二次调用返回空。
    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.0.stdin.take()
    }

    /// 取出标准输出管道，第二次调用返回空。
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.0.stdout.take()
    }

    /// 取出标准错误管道。未设置管道或已取出时返回空。
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.0.stderr.take()
    }

    /// 终止服务器及其派生的进程。服务器已退出时，只结束仍在运行的派生进程。
    ///
    /// 只在首次调用时生效。
    #[allow(unsafe_code, reason = "按进程组或作业对象终止服务器及其派生的进程")]
    pub fn kill(&mut self) {
        if std::mem::replace(&mut self.1, true) {
            return;
        }
        let reaped = matches!(self.0.try_wait(), Ok(Some(_)));
        #[cfg(unix)]
        if let Ok(group) = libc::pid_t::try_from(self.0.id())
            && may_signal_group(group, reaped)
        {
            // SAFETY: 负的进程号指定该进程组。`kill` 只发送信号，不访问内存，失败时返回 -1。
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
        #[cfg(windows)]
        if let Some(job) = &self.2 {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: 作业句柄由 `self` 持有，调用期间有效；终止作业只影响其中的进程。
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(job.as_raw_handle(), 1)
            };
        }
        if !reaped {
            let _ = self.0.kill();
        }
    }
}

impl Control for Process {
    fn id(&self) -> Option<u32> {
        Some(self.0.id())
    }

    fn try_wait(&mut self) -> io::Result<Option<Exit>> {
        Ok(self.0.try_wait()?.map(Exit::from))
    }

    fn wait(&mut self) -> io::Result<Exit> {
        Ok(self.0.wait()?.into())
    }

    fn kill(&mut self) {
        Process::kill(self);
    }
}

impl Drop for Process {
    /// 终止服务器及其派生的进程，并等待服务器退出以回收进程。
    fn drop(&mut self) {
        self.kill();
        let _ = self.0.wait();
    }
}

/// 是否可以向组号为 `group` 的进程组发信号，`reaped` 为组长是否已被回收。
///
/// 进程组存在期间，组号不会分配给新进程。组长已回收后，只有查询确认该号码没有对应的进程，
/// 组号才仍属于原进程组或已无人使用；号码对应的进程存在或因权限等原因无法查询时，
/// 组号可能已被复用，不发信号。
#[cfg(unix)]
#[allow(unsafe_code, reason = "查询组长的进程号是否已被复用")]
fn may_signal_group(group: libc::pid_t, reaped: bool) -> bool {
    // SAFETY: `getpgid` 只查询，不访问内存；失败时返回 -1 并设置 `errno`。
    !reaped
        || (unsafe { libc::getpgid(group) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH))
}

/// 新建关闭时结束其中进程的作业对象，并把 `child` 放入其中。失败时返回 `None`。
#[cfg(windows)]
#[allow(unsafe_code, reason = "调用 Windows API 建立作业对象并放入服务器进程")]
fn job_for(child: &Child) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    // SAFETY: 两个参数均可为空，表示默认的安全属性且不命名；失败时返回空句柄。
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: `raw` 是刚建立、未交给他处的有效句柄，此后由 `OwnedHandle` 负责关闭。
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    // SAFETY: 全零是该结构的合法值，表示没有任何限制。
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let size = u32::try_from(std::mem::size_of_val(&limits)).ok()?;
    // SAFETY: 指针指向大小为 `size` 的有效结构，调用期间不被修改。
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size,
        )
    };
    // SAFETY: 作业句柄由 `job` 持有，进程句柄由 `child` 持有，调用期间都有效。
    let assigned = set != 0
        && unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } != 0;
    assigned.then_some(job)
}

#[cfg(test)]
mod tests;
