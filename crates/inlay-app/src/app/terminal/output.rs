//! 终端最近输出的保存和恢复：每个 shell 终端对应状态文件旁 `terminals` 目录中的一个文件，辅助
//! 进程在换目录、关闭窗口和退出时写入，重新打开目录时先写回终端，接着显示上次的内容。

#![allow(
    clippy::disallowed_methods,
    reason = "只访问本机：输出保存在状态文件旁"
)]

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::*;

/// 上次的输出最多读入的字节数（1 MiB），与辅助进程保存的上限相同。
const REPLAY_BYTES: u64 = 1 << 20;

/// 新建终端时的输出保存。
pub(super) struct OutputStart {
    /// 保存的文件名，记在标签上。
    pub name: String,
    /// 先写回终端的上次的输出；不恢复时为空。
    pub replay: Vec<u8>,
    /// 交给辅助进程的文件路径。
    pub record: Vec<u8>,
}

impl App {
    /// 保存终端最近输出的目录；设置中关闭了保存，或者没有状态文件（测量启动时间、测试）时为
    /// `None`。
    pub(super) fn terminal_outputs_dir(&self) -> Option<PathBuf> {
        if !self.config.saves_terminal_output(&self.state) {
            return None;
        }
        inlay_config::terminal_outputs_dir(self.store.state_path.as_deref()?)
    }

    /// 设置中关闭了保存：各终端不再保存，已经保存的输出在后台全部删掉。
    pub(crate) fn stop_terminal_outputs(&mut self) {
        let t = &mut self.terminal;
        let client = t.client.as_ref();
        let mut forget = |tab: &mut TermTab| {
            if tab.output.take().is_some()
                && let Some(client) = client
            {
                client.send(&ToHelper::Record {
                    tab: tab.id,
                    save: false,
                });
            }
        };
        let groups = t.groups.iter_mut().map(|group| &mut group.tabs);
        for tab in std::iter::once(&mut t.tabs).chain(groups).flatten() {
            forget(tab);
            if let Some(split) = &mut tab.split {
                split.others.iter_mut().for_each(&mut forget);
            }
        }
        t.want_outputs.clear();
        let dir = self.store.state_path.as_deref();
        if let Some(dir) = dir.and_then(inlay_config::terminal_outputs_dir) {
            prune_in_background(dir, HashSet::new());
        }
    }
}

/// 新建终端时的输出保存：恢复现场时沿用上次的文件名 `saved`，读出其中的输出，后面接一行淡色
/// 的说明；没有时新起一个文件名。
pub(super) fn start_output(dir: &Path, saved: Option<&str>) -> OutputStart {
    let name = saved.map_or_else(new_name, str::to_owned);
    let path = dir.join(&name);
    let mut bytes = Vec::new();
    if saved.is_some() {
        let read = std::fs::File::open(&path)
            .and_then(|file| file.take(REPLAY_BYTES).read_to_end(&mut bytes));
        if read.is_ok_and(|n| n > 0) {
            bytes = replay_output(&bytes);
        } else {
            bytes.clear();
        }
    }
    OutputStart {
        name,
        replay: bytes,
        record: os_bytes(path.as_os_str()),
    }
}

/// 保存的是整个终端画面，含上次恢复时写入的分隔行。只识别整行带相同样式的提示，
/// 普通输出中的同名文字保留。窄屏软换行在保存时会重置再恢复样式。
fn replay_output(saved: &[u8]) -> Vec<u8> {
    const DIM: &str = "\x1b[0;2m";
    const RESET: &str = "\x1b[0m";
    let note = inlay_i18n::t!("terminal-output-restored");
    let mut replay = Vec::with_capacity(saved.len() + note.len() + 16);
    for line in saved.split_inclusive(|&b| b == b'\n') {
        if let Some(text) = line
            .strip_prefix(DIM.as_bytes())
            .and_then(|line| line.strip_suffix(b"\x1b[0m\r\n"))
            .and_then(|text| std::str::from_utf8(text).ok())
            && text
                .split("\x1b[0m\x1b[0;2m")
                .flat_map(str::bytes)
                .eq(note.bytes())
        {
            continue;
        }
        replay.extend_from_slice(line);
    }
    if !replay.is_empty() {
        replay.extend_from_slice(format!("{DIM}{note}{RESET}\r\n").as_bytes());
    }
    replay
}

/// 在后台删掉 `dir` 中不在 `keep` 里的文件：现场不再记着的输出，以及没写完的临时文件。
pub(crate) fn prune_in_background(dir: PathBuf, keep: HashSet<String>) {
    let prune = move || {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_str().is_some_and(|name| keep.contains(name)) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    };
    let spawned = std::thread::Builder::new()
        .name("inlay-terminal-outputs".to_owned())
        .spawn(prune);
    if let Err(error) = spawned {
        eprintln!("inlay: 无法清理终端输出：{error}");
    }
}

/// 新的保存文件名：时间（纳秒）、进程号和计数，不会与已有的重名，只含字母、数字和 `-`。
fn new_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{now:x}-{:x}-{n:x}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_and_saving_keeps_one_separator_after_real_output() {
        let note = inlay_i18n::t!("terminal-output-restored");
        let marker = format!("\x1b[0;2m{note}\x1b[0m\r\n");
        let old = format!(
            "first\r\n{}{note}\r\n{}",
            marker.repeat(8),
            marker.repeat(3)
        );
        let mut replay = replay_output(old.as_bytes());
        let mut output = format!("first\r\n{note}\r\n");
        for cols in [80, 9, 11, 80] {
            assert_eq!(replay, format!("{output}{marker}").as_bytes());
            let mut term = inlay_pty::Terminal::new(cols, 4, 100);
            term.feed(&replay);
            term.feed(b"next\r\n\x1b]133;A\x07$ ");
            output.push_str("next\r\n");
            replay = replay_output(&term.recent_output());
        }
        assert_eq!(replay, format!("{output}{marker}").as_bytes());
        assert!(replay_output(marker.repeat(2).as_bytes()).is_empty());
    }
}
