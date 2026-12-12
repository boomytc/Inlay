//! 固定工作量的离屏测量。由 cargo xtask trend 在独立测试进程中运行。
use super::*;
use std::time::{Duration, Instant};

const FILES: usize = 5_000;
const TABS: usize = 64;

fn resident_kib() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        Some(super::memory::footprint() / 1024)
    }
    #[cfg(target_os = "linux")]
    {
        let stats = std::fs::read_to_string("/proc/self/status").ok()?;
        stats.lines().find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[test]
#[ignore = "大工程与多标签长时间测量，使用 cargo xtask trend"]
fn measure_workspace_trend() {
    let seconds = std::env::var("INLAY_SOAK_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let home = tempfile::tempdir().unwrap();
    let dir = inlay_config::files::canonicalize(home.path()).unwrap();
    for i in 0..FILES {
        let folder = dir.join(format!("module-{:03}", i / 100));
        if i % 100 == 0 {
            std::fs::create_dir(&folder).unwrap();
        }
        std::fs::write(
            folder.join(format!("item_{i}.rs")),
            format!("pub fn item_{i}() {{}}\n// trend_probe\n"),
        )
        .unwrap();
    }
    let mut app = blank_app(false);
    let start = Instant::now();
    app.open_path(&dir);
    app.open_picker();
    while !app.overlays.picker.index.is_ready() {
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "index did not finish"
        );
        std::thread::sleep(Duration::from_millis(1));
        app.picker_indexed();
    }
    assert_eq!(app.overlays.picker.index.len(), FILES);
    println!(
        "TREND index_5000_ms {:.3}",
        start.elapsed().as_secs_f64() * 1000.
    );
    app.close_picker();
    let start = Instant::now();
    app.open_global_search(false);
    app.panels.global.query.set_text("trend_probe");
    app.run_global_search();
    finish_search(&mut app);
    assert_eq!(app.panels.global.engine.total(), FILES);
    println!(
        "TREND search_5000_ms {:.3}",
        start.elapsed().as_secs_f64() * 1000.
    );
    app.show_files();
    let start = Instant::now();
    for i in 0..TABS {
        app.open_path(&dir.join(format!("module-000/item_{i}.rs")));
    }
    assert_eq!(app.editor.documents.len(), TABS);
    println!(
        "TREND open_64_ms {:.3}",
        start.elapsed().as_secs_f64() * 1000.
    );
    let switch = |app: &mut App, i| {
        app.activate_tab(i);
        app.run(inlay_editor::Command::Insert("x".into()));
        paint_once(app);
        app.run(inlay_editor::Command::Undo);
        assert!(!app.editor.active().unwrap().is_dirty());
    };
    for i in 0..TABS {
        switch(&mut app, i);
    }
    let before = resident_kib();
    let start = Instant::now();
    let mut times = Vec::new();
    let mut iterations = 0_usize;
    while start.elapsed() < Duration::from_secs(seconds) || iterations < TABS {
        let tick = Instant::now();
        switch(&mut app, iterations % TABS);
        let ms = tick.elapsed().as_secs_f64() * 1000.;
        if times.len() < 16384 {
            times.push(ms);
        } else {
            times[iterations % 16384] = ms;
        }
        iterations += 1;
    }
    let elapsed = start.elapsed().as_secs_f64();
    let after = resident_kib();
    times.sort_by(f64::total_cmp);
    println!("TREND cycles_per_sec {:.3}", iterations as f64 / elapsed);
    println!(
        "TREND switch_edit_undo_p95_ms {:.3}",
        times[(times.len() - 1) * 95 / 100]
    );
    if let (Some(a), Some(b)) = (before, after) {
        println!("TREND warm_memory_kib {a}");
        println!("TREND final_memory_kib {b}");
        println!("TREND growth_kib {}", b as i64 - a as i64);
    }
}
