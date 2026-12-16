//! 远端主机上的 shell 准备：首次创建远端终端时按需准备。同一代连接的多个窗口共用一次工作。

use super::{App, RemoteState, UserEvent};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use inlay_backend::Target;
use inlay_backend::remote::{self, Exec};

use crate::app::terminal::shells::ShellChoice;

/// 把 shell 集成脚本写到远端的脚本：参数是成对的相对路径和内容，写到主目录下的
/// `inlay_pty::scripts::REMOTE_DIR`。先写到旁边再改名替换：正在启动的 shell 不会读到写了一半的
/// 脚本。目录和文件只有用户本人可以访问。
const INSTALL_SHELL: &str = concat!(
    r#"umask 077; d=$HOME/$1; shift; while [ $# -gt 1 ]; do f=$d/$1; "#,
    r#"mkdir -p "${f%/*}" && printf %s "$2" > "$f.new" && mv -f "$f.new" "$f" || exit 1; "#,
    r#"shift 2; done"#,
);

/// 只在需要远端终端时登记。关闭终端时撤销清理令牌，最后一名使用者同时取消仍在执行的请求。
#[derive(Default)]
pub(super) struct Clients(HashMap<Target, (u64, bool, inlay_host::Cleanup)>);

impl RemoteState {
    pub(in crate::app) fn drop_shells(&mut self) {
        self.terminal = Clients::default();
    }
}

impl App {
    /// 只从终端的新建队列调用。无事件循环的离屏测试使用显式的模拟准备结果。
    pub(in crate::app) fn prepare_remote_shells(&mut self, target: &Target) {
        if !self.remote_enabled() || !self.terminal_enabled() {
            return;
        }
        let Some(proxy) = self.link.proxy.clone() else {
            return;
        };
        let Some(session) = remote::acquire(target) else {
            return;
        };
        let generation = session.generation();
        let install = self.config.terminal_shell_integration != Some(false);
        if self
            .remote
            .terminal
            .0
            .get(target)
            .is_some_and(|(id, integrated, _)| *id == generation && *integrated == install)
        {
            return;
        }
        let Some(owner) = self.native(
            inlay_modules::Builtin::Terminal,
            inlay_modules::Scope::Workspace(self.module_window()),
            inlay_modules::Capability::Service,
            inlay_modules::Permission::Terminal,
        ) else {
            return;
        };
        let (client, job) = join(session, install);
        let Ok(guard) = owner.on_release(move || drop(client)) else {
            return;
        };
        self.remote
            .terminal
            .0
            .insert(target.clone(), (generation, install, guard));
        if let Some(mut job) = job {
            job.done = Some(Box::new(move || {
                let _ = proxy.send_event(UserEvent::RemoteShells);
            }));
            // 线程无法启动时 Setup 的析构仍会唤醒所有等待者，终端降级为普通登录。
            let _ = std::thread::Builder::new()
                .name("inlay-remote-shell".into())
                .spawn(move || job.run(install));
        }
    }
}

const SHELLS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
type Cache = HashMap<Target, Entry>;
static SHELLS: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);
fn cache() -> std::sync::MutexGuard<'static, Cache> {
    SHELLS.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Entry {
    generation: u64,
    integrated: bool,
    cancelled: Arc<AtomicBool>,
    clients: usize,
    waiting: usize,
    ready: bool,
    shells: Vec<ShellChoice>,
}

pub(in crate::app) struct Client {
    target: Target,
    cancelled: Arc<AtomicBool>,
}
impl Drop for Client {
    fn drop(&mut self) {
        let mut known = cache();
        if let Some(entry) = known
            .get_mut(&self.target)
            .filter(|e| Arc::ptr_eq(&e.cancelled, &self.cancelled))
        {
            entry.clients -= 1;
            if entry.clients == 0 {
                entry.cancelled.store(true, Ordering::Release);
                known.remove(&self.target);
            }
        }
    }
}

pub(in crate::app) fn join(session: remote::Session, install: bool) -> (Client, Option<Setup>) {
    let target = session.target().clone();
    let mut known = cache();
    let entry = known.entry(target.clone()).or_default();
    let fresh = entry.generation != session.generation() || entry.integrated != install;
    if fresh {
        entry.cancelled.store(true, Ordering::Release);
        *entry = Entry {
            generation: session.generation(),
            integrated: install,
            waiting: 1,
            ..Entry::default()
        };
    }
    entry.clients += 1;
    let client = Client {
        target: target.clone(),
        cancelled: entry.cancelled.clone(),
    };
    let setup = fresh.then(|| Setup {
        target,
        session: Some(session),
        cancelled: entry.cancelled.clone(),
        done: None,
    });
    (client, setup)
}

/// 一个准备任务。工作完成或中途退出都必须结束等待状态。
pub(crate) struct Setup {
    target: Target,
    session: Option<remote::Session>,
    cancelled: Arc<AtomicBool>,
    done: Option<Box<dyn Fn() + Send>>,
}

impl Setup {
    #[cfg(test)]
    pub(crate) fn begin(target: &Target, done: Option<Box<dyn Fn() + Send>>) -> Self {
        let mut known = cache();
        let entry = known.entry(target.clone()).or_default();
        entry.waiting += 1;
        Self {
            target: target.clone(),
            session: None,
            cancelled: entry.cancelled.clone(),
            done,
        }
    }

    pub(in crate::app) fn run(self, install: bool) {
        use inlay_backend::remote::{Host, Shell};
        let Some(session) = &self.session else {
            return;
        };
        let deadline = std::time::Instant::now() + SHELLS_TIMEOUT;
        let stop =
            || self.cancelled.load(Ordering::Acquire) || std::time::Instant::now() >= deadline;
        if stop() || !session.is_current() {
            return;
        }
        let (ready, choices) = match remote::host(&self.target) {
            Some(Host::Windows(Shell::Cmd | Shell::PowerShell)) => {
                (false, detect_windows_shells(session, &stop))
            }
            _ if !install => (false, detect_shells(session, &stop)),
            _ => std::thread::scope(|scope| {
                let writing = scope.spawn(|| install_shell_scripts(session, &stop));
                let found = detect_shells(session, &stop);
                (writing.join().unwrap_or(false), found)
            }),
        };
        if let Some(entry) = cache()
            .get_mut(&self.target)
            .filter(|e| Arc::ptr_eq(&e.cancelled, &self.cancelled))
        {
            entry.shells = choices;
            entry.ready = ready;
        }
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(entry) = cache()
            .get_mut(&self.target)
            .filter(|e| Arc::ptr_eq(&e.cancelled, &self.cancelled))
        {
            entry.waiting -= 1;
        }
        if let Some(done) = self.done.take() {
            done();
        }
    }
}

pub(crate) fn shell_pending(target: &Target) -> bool {
    cache().get(target).is_some_and(|e| e.waiting != 0)
}
pub(crate) fn shell_ready(target: &Target) -> bool {
    cache().get(target).is_some_and(|e| e.ready)
}
pub(crate) fn shells(target: &Target) -> Vec<ShellChoice> {
    cache()
        .get(target)
        .map_or_else(Vec::new, |e| e.shells.clone())
}
#[cfg(all(test, unix))]
pub(crate) fn set_shell_ready(target: &Target, written: bool) {
    cache().entry(target.clone()).or_default().ready = written;
}
#[cfg(all(test, unix))]
pub(crate) fn set_shells(target: &Target, shells: Vec<ShellChoice>) {
    cache().entry(target.clone()).or_default().shells = shells;
}

/// 列出 `target` 上的 shell 并记下来，一次往返；每次连接都重新检测。
fn detect_shells(session: &remote::Session, stop: &dyn Fn() -> bool) -> Vec<ShellChoice> {
    let mut exec = Exec::new("sh")
        .arg("-c")
        .arg(crate::app::terminal::shells::REMOTE_DETECT)
        .arg("inlay");
    for path in crate::app::terminal::shells::remote_candidates() {
        exec = exec.arg(path);
    }
    session
        .exec(&exec, stop)
        .ok()
        .map_or_else(Vec::new, |output| {
            crate::app::terminal::shells::remote_shells(&String::from_utf8_lossy(&output.stdout))
        })
}

/// 列出 Windows 主机 `target` 上的 shell 并记下来：先取得服务进程的环境变量，再请它判断
/// 可能的程序是否存在，两次往返。
fn detect_windows_shells(session: &remote::Session, stop: &dyn Fn() -> bool) -> Vec<ShellChoice> {
    use std::collections::{HashMap, HashSet};

    let ask = |exec: &Exec| {
        let output = session.exec(exec, stop).ok()?;
        (output.code == Some(0)).then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    ask(&Exec::this_server().arg("env")).map_or_else(Vec::new, |env| {
        // Windows 的环境变量名不区分大小写。
        let env: HashMap<String, String> = (env.lines())
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_ascii_uppercase(), value.to_owned()))
            .collect();
        let var = |key: &str| env.get(&key.to_ascii_uppercase()).cloned();
        let candidates = crate::app::terminal::shells::remote_windows_candidates(var);
        let exists = Exec::this_server().arg("exists");
        let exists = candidates.iter().fold(exists, |exec, path| exec.arg(path));
        let existing: HashSet<String> = ask(&exists)
            .map(|out| out.lines().map(str::to_owned).collect())
            .unwrap_or_default();
        crate::app::terminal::shells::remote_windows_shells(var, |path| existing.contains(path))
    })
}

/// 在启用集成时写脚本。主目录只读等失败情况下该主机的终端仍可普通登录。
fn install_shell_scripts(session: &remote::Session, stop: &dyn Fn() -> bool) -> bool {
    let mut exec = Exec::new("sh")
        .arg("-c")
        .arg(INSTALL_SHELL)
        .arg("inlay")
        .arg(inlay_pty::scripts::REMOTE_DIR);
    for (name, content) in inlay_pty::scripts::remote() {
        exec = exec.arg(name).arg(content.as_ref());
    }
    session
        .exec(&exec, stop)
        .is_ok_and(|output| output.code == Some(0))
}

#[cfg(test)]
mod tests;
