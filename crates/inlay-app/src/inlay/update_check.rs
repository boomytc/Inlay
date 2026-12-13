//! 所有窗口、所有平台共用一个检查计划。事件循环负责唤醒，平台只负责实际检查和安装。
//! 本机缓存只记检查结果和状态栏上的版本号，不能作为下载或安装凭据。

#![allow(clippy::disallowed_methods, reason = "只访问本机的更新检查缓存")]

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::{Inlay, UpdateState};

const STARTUP: Duration = Duration::from_secs(5);
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const RETRY: Duration = Duration::from_secs(30 * 60);
// 单调时钟可能不计算睡眠时间，空闲时也定期核对系统时钟。不请求网络。
const RECHECK_CLOCK: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Latest,
    Available,
    Failed,
}

#[derive(Debug, PartialEq, Eq)]
struct Record {
    at: SystemTime,
    outcome: Outcome,
    hint: Option<String>,
}

impl Record {
    fn remaining(&self, now: SystemTime) -> Duration {
        let Ok(elapsed) = now.duration_since(self.at) else {
            // 时钟回拨，不能让未来的时间戳无限期推迟检查。
            return Duration::ZERO;
        };
        let interval = if self.outcome == Outcome::Failed {
            RETRY
        } else {
            INTERVAL
        };
        interval.saturating_sub(elapsed)
    }

    // “关于”页沿用最近一次检查的结果。Sparkle 已收起的提示不能被误报为“已是最新”。
    fn restored_state(&self) -> UpdateState {
        match self.outcome {
            Outcome::Latest => UpdateState::Latest,
            Outcome::Failed => UpdateState::Failed(None),
            Outcome::Available => self
                .hint
                .clone()
                .map_or(UpdateState::Idle, UpdateState::Found),
        }
    }

    fn read(path: &Path) -> Option<Self> {
        let mut text = String::new();
        File::open(path)
            .ok()?
            .take(512)
            .read_to_string(&mut text)
            .ok()?;
        let mut fields = text.split_whitespace();
        if fields.next()? != inlay_version::VERSION {
            return None;
        }
        let at = UNIX_EPOCH.checked_add(Duration::from_millis(fields.next()?.parse().ok()?))?;
        let outcome = match fields.next()? {
            "ok" => Outcome::Latest,
            "found" => Outcome::Available,
            "failed" => Outcome::Failed,
            _ => return None,
        };
        let hint = fields.next().map(str::to_owned);
        if fields.next().is_some()
            || (outcome == Outcome::Latest && hint.is_some())
            || hint.as_deref().is_some_and(|s| {
                s.len() > 96
                    || !s
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c))
                    || !inlay_config::compare_versions(s, inlay_version::VERSION).is_gt()
            })
        {
            return None;
        }
        Some(Self { at, outcome, hint })
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        let Some(dir) = path.parent() else {
            return Ok(());
        };
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let millis = self
            .at
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let status = match self.outcome {
            Outcome::Latest => "ok",
            Outcome::Available => "found",
            Outcome::Failed => "failed",
        };
        writeln!(
            file,
            "{} {millis} {status} {}",
            inlay_version::VERSION,
            self.hint.as_deref().unwrap_or("")
        )?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}

// 仅关闭本进程的句柄可能让同时启动的子进程继续持锁，检查结束时显式解除。
struct CheckLock(File);

impl Drop for CheckLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(super) struct Schedule {
    path: Option<PathBuf>,
    last: Option<Record>,
    earliest: Instant,
    // 自动检查期间持有；另一个独立进程先完成时复用它的结果。
    guard: Option<CheckLock>,
}

#[derive(Debug, PartialEq, Eq)]
enum Due {
    Wait(Instant),
    Restore(UpdateState, Option<String>),
    Check,
}

impl Schedule {
    pub(super) fn new(feeds: &[String]) -> Self {
        let path = inlay_config::files::cache_dir().map(|dir| {
            let hash = Sha256::digest(feeds.join("\n"));
            dir.join(format!("update-check-{}-{hash:x}", std::env::consts::ARCH))
        });
        Self::at(path, Instant::now())
    }

    fn at(path: Option<PathBuf>, start: Instant) -> Self {
        Self {
            path,
            last: None,
            earliest: start + STARTUP,
            guard: None,
        }
    }

    fn poll(&mut self, now: Instant, wall: SystemTime) -> Due {
        if now < self.earliest {
            return Due::Wait(self.earliest);
        }
        if let Some(last) = &self.last {
            let left = last.remaining(wall);
            if !left.is_zero() {
                return Due::Wait(now + left.min(RECHECK_CLOCK));
            }
        }
        if let Some(path) = &self.path {
            if let Some(dir) = path.parent()
                && fs::create_dir_all(dir).is_ok()
                && let Ok(file) = File::options()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(path.with_extension("lock"))
            {
                match file.try_lock() {
                    Err(fs::TryLockError::WouldBlock) => {
                        self.earliest = now + STARTUP;
                        return Due::Wait(self.earliest);
                    }
                    Ok(()) => self.guard = Some(CheckLock(file)),
                    Err(fs::TryLockError::Error(_)) => {}
                }
            }
            if let Some(record) = Record::read(path).filter(|r| !r.remaining(wall).is_zero()) {
                let restored = Due::Restore(record.restored_state(), record.hint.clone());
                self.last = Some(record);
                self.guard = None;
                return restored;
            }
        }
        // Checking 通过事件队列异步返回，在此之前不重复派发。
        self.earliest = now + STARTUP;
        Due::Check
    }

    fn finish(&mut self, state: &UpdateState, hint: Option<String>, wall: SystemTime) {
        let outcome = match state {
            UpdateState::Latest => Outcome::Latest,
            UpdateState::Found(_) => Outcome::Available,
            UpdateState::Failed(_) => Outcome::Failed,
            _ => return,
        };
        self.last = Some(Record {
            at: wall,
            outcome,
            hint,
        });
        self.save();
        self.guard = None;
    }

    // Sparkle 的状态栏回调可能晚于检查完成；用户关闭提示不能重置检查时间。
    fn hint_changed(&mut self, hint: &Option<String>) {
        if let Some(last) = &mut self.last
            && &last.hint != hint
        {
            last.hint.clone_from(hint);
            self.save();
        }
    }

    fn save(&self) {
        if let (Some(path), Some(last)) = (&self.path, &self.last) {
            let _ = last.write(path);
        }
    }
}

impl Inlay {
    /// 只有更新器可用、有窗口且设置允许时，才为后台检查唤醒事件循环。
    pub(super) fn update_wake(&mut self) -> Option<Instant> {
        let schedule = self.update_check.as_mut()?;
        let enabled = self.windows.first()?.app.config.update_auto_check != Some(false);
        if !enabled
            || matches!(
                *self.shared.update_state.borrow(),
                UpdateState::Checking | UpdateState::Downloading(..) | UpdateState::Ready(_)
            )
        {
            return None;
        }
        let now = Instant::now();
        match schedule.poll(now, SystemTime::now()) {
            Due::Wait(until) => Some(until),
            Due::Restore(state, hint) => {
                *self.shared.update_state.borrow_mut() = state;
                self.show_update(hint);
                Some(now)
            }
            Due::Check => {
                #[cfg(target_os = "macos")]
                crate::macos::check_for_updates(false);
                #[cfg(not(target_os = "macos"))]
                crate::updates::check();
                None
            }
        }
    }

    pub(super) fn show_update(&mut self, version: Option<String>) {
        if let Some(schedule) = &mut self.update_check
            && !matches!(*self.shared.update_state.borrow(), UpdateState::Checking)
        {
            schedule.hint_changed(&version);
        }
        *self.shared.update.borrow_mut() = version;
        for slot in &mut self.windows {
            slot.app.request_redraw();
        }
    }

    pub(super) fn update_status(&mut self, state: UpdateState) {
        if let Some(schedule) = &mut self.update_check
            && matches!(*self.shared.update_state.borrow(), UpdateState::Checking)
        {
            schedule.finish(
                &state,
                self.shared.update.borrow().clone(),
                SystemTime::now(),
            );
        }
        *self.shared.update_state.borrow_mut() = state;
        for slot in &mut self.windows {
            slot.app.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests;
