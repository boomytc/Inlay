use super::*;

fn next_release() -> String {
    let (date, revision) = inlay_version::VERSION.rsplit_once('.').unwrap();
    format!("{date}.{}", revision.parse::<u32>().unwrap() + 1)
}

fn clock() -> (Instant, SystemTime) {
    (
        Instant::now(),
        UNIX_EPOCH + Duration::from_secs(1_800_000_000),
    )
}

#[test]
fn startup_debounce_and_exact_boundaries_survive_restart() {
    let (start, wall) = clock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("check");
    let new = || Schedule::at(Some(path.clone()), start);
    let after = |s| start + Duration::from_secs(s);
    let mut first = new();
    assert_eq!(first.poll(after(4), wall), Due::Wait(after(5)));
    assert_eq!(first.poll(after(5), wall), Due::Check);
    assert!(matches!(first.poll(after(5), wall), Due::Wait(_)));
    // 同一时刻启动的独立进程不能重复请求。
    let mut other = new();
    assert!(matches!(other.poll(after(5), wall), Due::Wait(_)));
    // 模拟同时启动的子进程仍持有复制的文件描述符。
    let _inherited = first.guard.as_ref().unwrap().0.try_clone().unwrap();
    first.finish(&UpdateState::Latest, None, wall);
    assert_eq!(
        other.poll(after(10), wall),
        Due::Restore(UpdateState::Latest, None)
    );
    for (state, seconds) in [
        (UpdateState::Latest, 21600),
        (UpdateState::Found(next_release()), 21600),
        (UpdateState::Failed(None), 1800),
    ] {
        let mut app = new();
        let hint = match &state {
            UpdateState::Found(v) => Some(v.clone()),
            _ => None,
        };
        app.finish(&state, hint.clone(), wall);
        let mut restarted = new();
        let due = wall + Duration::from_secs(seconds);
        assert_eq!(
            restarted.poll(after(5), due - Duration::from_secs(2)),
            Due::Restore(state, hint)
        );
        assert_eq!(
            restarted.poll(after(6), due - Duration::from_secs(1)),
            Due::Wait(after(7))
        );
        assert_eq!(restarted.poll(after(7), due), Due::Check);
    }
}

#[test]
fn manual_checks_replace_the_deadline_and_sleep_counts() {
    let (start, wall) = clock();
    let mut app = Schedule::at(None, start);
    let tick = start + STARTUP;
    let at = |s| wall + Duration::from_secs(s);
    app.finish(&UpdateState::Latest, None, wall);
    // 用户手动检查失败。休眠后单调时钟只前进几秒，仍按系统时钟补查。
    app.finish(&UpdateState::Failed(None), None, at(100));
    assert!(matches!(app.poll(tick, at(1899)), Due::Wait(_)));
    assert_eq!(app.poll(tick, at(1900)), Due::Check);
    app.finish(&UpdateState::Failed(None), None, at(1901));
    app.finish(&UpdateState::Latest, None, at(1902));
    app.finish(&UpdateState::InstallFailed("disk".into()), None, at(1950));
    assert!(matches!(app.poll(tick + STARTUP, at(3701)), Due::Wait(_)));
    assert_eq!(app.poll(tick + STARTUP, at(23502)), Due::Check);
}

#[test]
fn late_and_dismissed_hints_do_not_reset_the_clock() {
    let (start, wall) = clock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("check");
    let new = || Schedule::at(Some(path.clone()), start);
    let mut app = new();
    let version = next_release();
    app.finish(&UpdateState::Found(version.clone()), None, wall);
    app.hint_changed(&Some(version.clone()));
    assert_eq!(
        new().poll(start + STARTUP, wall),
        Due::Restore(UpdateState::Found(version.clone()), Some(version))
    );
    app.hint_changed(&None);
    assert_eq!(
        new().poll(start + STARTUP, wall),
        Due::Restore(UpdateState::Idle, None)
    );
    assert_eq!(new().poll(start + STARTUP, wall + INTERVAL), Due::Check);
}

#[test]
fn bad_or_old_cache_cannot_block_checks() {
    let (start, wall) = clock();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("check");
    let v = inlay_version::VERSION;
    for value in [
        "invalid".to_owned(),
        "0.0.001 1800000000000 ok".to_owned(),
        format!("{v} 1800000000000 unknown"),
        format!("{v} 1800000000001 ok"),
        format!("{v} 1800000000000 found https://example.org/evil"),
        format!("{v} 1800000000000 found {v}"),
        format!("{v} 1800000000000 found 999.0.1"),
        format!("{v} 1800000000000 ok {}", next_release()),
    ] {
        fs::write(&path, &value).unwrap();
        let mut app = Schedule::at(Some(path.clone()), start);
        assert_eq!(app.poll(start + STARTUP, wall), Due::Check, "{value}");
    }
    // 缓存目录不可用时，当前进程仍然限频。
    let mut app = Schedule::at(Some(path.join("impossible")), start);
    let tick = start + STARTUP;
    assert_eq!(app.poll(tick, wall), Due::Check);
    app.finish(&UpdateState::Latest, None, wall);
    assert!(matches!(app.poll(tick + STARTUP, wall), Due::Wait(_)));
    assert_eq!(
        app.poll(tick + STARTUP, wall - Duration::from_secs(1)),
        Due::Check
    );
}

#[test]
fn platform_events_preserve_the_hint_across_failed_checks_and_clear_it_when_current() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("check");
    let mut app = Inlay::new(None, None);
    app.update_check = Some(Schedule::at(Some(path.clone()), Instant::now()));
    let version = next_release();
    for hint_first in [true, false] {
        app.update_status(UpdateState::Checking);
        if hint_first {
            app.show_update(Some(version.clone()));
        }
        app.update_status(UpdateState::Found(version.clone()));
        if !hint_first {
            app.show_update(Some(version.clone()));
        }
        let found = Record::read(&path).unwrap();
        assert_eq!(found.hint.as_ref(), Some(&version));
        assert_eq!(found.outcome, Outcome::Available);
        // 安装阶段的失败不能把成功的清单检查改成失败。
        app.update_status(UpdateState::Failed(None));
        assert_eq!(Record::read(&path).unwrap(), found);
        app.update_status(UpdateState::Checking);
        app.update_status(UpdateState::Failed(None));
        let failed = Record::read(&path).unwrap();
        assert_eq!(failed.restored_state(), UpdateState::Failed(None));
        assert_eq!(failed.hint.as_ref(), Some(&version));
        app.update_status(UpdateState::Checking);
        app.show_update(None);
        app.update_status(UpdateState::Latest);
        let latest = Record::read(&path).unwrap();
        assert_eq!(latest.restored_state(), UpdateState::Latest);
        assert!(latest.hint.is_none());
    }
}
