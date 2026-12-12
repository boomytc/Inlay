//! 固定场景的可追加时间序列，带工作负载与环境标识。桌面预算与离屏延迟分开记录。
use std::collections::BTreeMap;
use std::io::Write;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::root;

const HEADER: &str = "epoch\tcommit\tversion\tos\tarch\trustc\tseconds\tmetric\tvalue";

fn parse(output: &str) -> Result<BTreeMap<String, f64>, String> {
    let mut results = BTreeMap::new();
    for line in output
        .lines()
        .filter_map(|line| line.split_once("TREND ").map(|(_, metric)| metric))
    {
        let (name, raw) = line.rsplit_once(' ').ok_or(line)?;
        let value = raw.parse::<f64>().map_err(|_| line)?;
        if !value.is_finite()
            || name.contains('\t')
            || results.insert(name.to_owned(), value).is_some()
        {
            return Err(format!("无效或重复的指标 {line}"));
        }
    }
    if results.is_empty() {
        return Err("未采集到性能数据".into());
    }
    Ok(results)
}

fn collect(cmd: &mut Command, required: &str) -> Result<(BTreeMap<String, f64>, bool), String> {
    let output = cmd
        .current_dir(root())
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    let metrics = parse(&stdout)?;
    if !metrics.contains_key(required) {
        return Err(format!("测量中断，缺少 {required}"));
    }
    Ok((metrics, output.status.success()))
}

/// `cargo xtask trend [秒数] [--desktop]`。额外的桌面基准需要可用的图形会话。
pub fn run(args: &[String]) -> Result<bool, String> {
    let desktop = args.iter().any(|a| a == "--desktop");
    let mut lengths = args.iter().filter(|a| a.as_str() != "--desktop");
    let seconds = lengths
        .next()
        .map_or(Ok(60), |n| n.parse::<u64>())
        .map_err(|_| "秒数必须是整数")?;
    if !(1..=86400).contains(&seconds) || lengths.next().is_some() {
        return Err("用法：cargo xtask trend [1..86400] [--desktop]".into());
    }
    let run = |filter: &str, required: &str| {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut cmd = Command::new(env!("CARGO"));
        cmd.args([
            "test",
            "-p",
            "inlay-app",
            "--lib",
            "--locked",
            filter,
            "--",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("INLAY_SOAK_SECONDS", seconds.to_string());
        for var in ["TMPDIR", "TEMP", "TMP"] {
            cmd.env(var, tmp.path());
        }
        let (metrics, ok) = collect(&mut cmd, required)?;
        if !ok {
            return Err(format!("{} 测量失败", filter));
        }
        Ok(metrics)
    };
    let mut metrics = run("measure_workspace_trend", "switch_edit_undo_p95_ms")?;
    #[cfg(unix)]
    metrics.extend(run("measure_remote_round_trips", "remote_focus_requests")?);
    let mut passed = true;
    if desktop {
        let mut cmd = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        cmd.args(["bench", "5"]).env("INLAY_TREND", "1");
        let (extra, ok) = collect(&mut cmd, "desktop_complete")?;
        metrics.extend(extra);
        passed = ok;
    }
    let describe = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .current_dir(root())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_else(|| "unknown".into())
    };
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let mut commit = describe("git", &["rev-parse", "HEAD"]);
    if !describe("git", &["status", "--porcelain"]).is_empty() {
        commit.push_str("-dirty");
    }
    let version = inlay_version::VERSION;
    let compiler = describe("rustc", &["--version"]);
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let out = std::env::var_os("INLAY_TREND_DIR")
        .map_or_else(|| root().join("target/performance"), Into::into);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let file = out.join("trend.tsv");
    let history = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let profile = format!("{os}\t{arch}\t{compiler}\t{seconds}");
    let mut previous = BTreeMap::new();
    for line in history.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() == 9
            && fields[3..7].join("\t") == profile
            && let Ok(value) = fields[8].parse::<f64>()
        {
            previous.insert(fields[7], value);
        }
    }
    let mut summary = format!(
        "### Inlay {version} · {os} {arch} · {seconds}s\n\n| Metric | Value | Δ previous |\n|---|---:|---:|\n"
    );
    let mut rows = String::new();
    if history.is_empty() {
        rows.push_str(HEADER);
        rows.push('\n');
    }
    for (metric, value) in metrics {
        let delta = previous
            .get(metric.as_str())
            .map_or_else(|| "—".into(), |v| format!("{:+.3}", value - v));
        summary.push_str(&format!("| {metric} | {value:.3} | {delta} |\n"));
        rows.push_str(&format!(
            "{epoch}\t{commit}\t{version}\t{profile}\t{metric}\t{value:.3}\n"
        ));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut f| f.write_all(rows.as_bytes()))
        .map_err(|e| e.to_string())?;
    std::fs::write(out.join("summary.md"), summary).map_err(|e| e.to_string())?;
    println!("记录已追加到 {}", file.display());
    Ok(passed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trend_requires_finite_distinct_measurements() {
        assert!(parse("test result: ok").is_err());
        assert!(parse("TREND x NaN").is_err());
        assert!(parse("TREND x 2\nTREND x 1").is_err());
        assert_eq!(
            parse("test measure_workspace_trend ... TREND name with spaces 0.42").unwrap()["name with spaces"],
            0.42
        );
    }
}
