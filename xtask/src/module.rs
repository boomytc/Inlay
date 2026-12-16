//! 工作区约束及同平台制品的体积比较。可选目录相对于工作区根目录。
use crate::{dev, root};
use std::path::{Path, PathBuf};

pub(crate) fn run(args: &[String]) -> Result<bool, String> {
    match args {
        [cmd] if cmd == "check" => {
            dev::check()?;
            inlay_host::check().map_err(|e| format!("模块契约错误 {e:?}"))?;
            println!("模块依赖和文件规模检查通过");
        }
        [cmd] if cmd == "test" => {
            dev::check()?;
            for args in [
                &[
                    "-p",
                    "inlay-host",
                    "-p",
                    "inlay-components",
                    "-p",
                    "inlay-extensions",
                    "-p",
                    "inlay-process",
                ][..],
                &[
                    "-p",
                    "inlay-git",
                    "-p",
                    "inlay-editor",
                    "-p",
                    "inlay-backend",
                    "-p",
                    "inlay-platform",
                    "--lib",
                    "--",
                    "listeners_are_released",
                    "cancelling_unattended_fetch",
                    "distribution_listing_bounds_output",
                    "remote::control",
                    "remote::registry",
                    "different_owners_can_share_a_title",
                    "disabled_git",
                    "watch::tests",
                ],
                &[
                    "-p",
                    "inlay-app",
                    "--lib",
                    "--",
                    "dormant_modules",
                    "unrelated_settings",
                    "terminal_shutdown",
                    "remote::lifecycle",
                    "disabled_git_releases",
                    "git::lifetime",
                    "cancelling_automatic_fetch",
                    "settings::transition",
                    "pdf_worker_scope",
                    "changing_pdf_disconnects",
                    "cancelling_one_download",
                    "remote_images_need_explicit",
                    "formatting_rejects_an_old_revision",
                    "closing_the_tab_stops_the_tool",
                    "lsp::windows",
                    "turning_off_lsp",
                    "version_queries_require",
                    "vue_documents_pair",
                    "lsp_auto_start_skips",
                    "bitmap_is_owned",
                    "table_follows_",
                    "revoking_the_document",
                    "optional_resources",
                    "notebook",
                    "extension",
                    "terminal::helper",
                    "shells::discovery",
                    "lsp::hub",
                ],
            ] {
                let status = std::process::Command::new(env!("CARGO"))
                    .args(["test", "--locked"])
                    .args(args)
                    .current_dir(root())
                    .status()
                    .map_err(|e| e.to_string())?;
                if !status.success() {
                    return Ok(false);
                }
            }
        }
        [cmd, path] if cmd == "idle" => return idle(&root().join(path)),
        [cmd, ..] if cmd == "size" && args.len() <= 2 => {
            let here = root();
            let before = args.get(1).map(|s| here.join(s));
            let size = |path: &Path| {
                std::fs::metadata(path)
                    .ok()
                    .filter(|f| f.is_file())
                    .map(|m| m.len())
            };
            let mut found = false;
            let baseline_version = before
                .as_ref()
                .and_then(|path| std::fs::read_to_string(path.join("VERSION")).ok());
            for group in artifact_dirs(&here) {
                let dir = here.join("target").join(&group);
                let mut paths: Vec<_> = std::fs::read_dir(dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|f| f.path())
                    .collect();
                paths.sort();
                for path in paths {
                    let name = path.file_name().unwrap().to_string_lossy();
                    if group.ends_with("release")
                        && !matches!(
                            name.as_ref(),
                            "inlay" | "inlay.exe" | "inlay-pty" | "inlay-pty.exe"
                        )
                    {
                        continue;
                    }
                    if group.components().any(|c| c.as_os_str() == "bundle")
                        && ![".dmg", ".deb", ".AppImage", "-setup.exe", ".zip"]
                            .iter()
                            .any(|suffix| name.ends_with(suffix))
                    {
                        continue;
                    }
                    let Some(n) = size(&path) else { continue };
                    let rel = path.strip_prefix(&here).unwrap();
                    let delta = if let Some(old) = before
                        .as_ref()
                        .and_then(|dir| {
                            size(&dir.join(corresponding(rel, baseline_version.as_deref())))
                        })
                        .filter(|&n| n > 0)
                    {
                        let d = i128::from(n) - i128::from(old);
                        let rate = 100. * d as f64 / old as f64;
                        let flag = if d > 100 * 1024 || rate > 1. {
                            " 需复测并说明"
                        } else {
                            ""
                        };
                        format!(" {d:+} B ({rate:+.3}%){flag}")
                    } else if before.is_some() {
                        " 无对照".into()
                    } else {
                        String::new()
                    };
                    println!("{} {n} B{delta}", rel.display());
                    found = true;
                }
            }
            let packages = |root: &Path| -> Result<std::collections::BTreeSet<String>, String> {
                let lock =
                    std::fs::read_to_string(root.join("Cargo.lock")).map_err(|e| e.to_string())?;
                Ok(lock
                    .lines()
                    .filter_map(|line| line.strip_prefix("name = "))
                    .map(|s| s.trim_matches('"').to_owned())
                    .collect())
            };
            if let Some(old) = before {
                let (new, old) = (packages(&here)?, packages(&old)?);
                for name in new.difference(&old) {
                    println!("锁文件新增 {name}");
                }
                for name in old.difference(&new) {
                    println!("锁文件移除 {name}");
                }
            }
            if !found {
                return Err("未找到 target 下的发布制品".into());
            }
        }
        _ => {
            return Err(
                "用法：cargo xtask module check | cargo xtask module test | cargo xtask module idle <对照根目录> | cargo xtask module size [对照工作区根目录]"
                    .into(),
            );
        }
    }
    Ok(true)
}

/// 同时覆盖宿主本地构建和显式指定目标三元组的发布构建，不进入 app 内部或依赖缓存。
fn artifact_dirs(root: &Path) -> Vec<PathBuf> {
    let mut releases = vec![PathBuf::from("release")];
    for entry in std::fs::read_dir(root.join("target"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry.file_name().to_string_lossy().contains('-')
            && entry.path().join("release").is_dir()
        {
            releases.push(PathBuf::from(entry.file_name()).join("release"));
        }
    }
    releases.sort();
    let mut dirs = Vec::new();
    for release in releases {
        dirs.push(release.clone());
        let bundle = release.join("bundle");
        for sub in ["dmg", "deb", "appimage", "nsis"] {
            dirs.push(bundle.join(sub));
        }
        dirs.push(bundle);
    }
    dirs.extend([PathBuf::from("remote-server"), PathBuf::from("dist")]);
    dirs
}

fn corresponding(path: &Path, version: Option<&str>) -> PathBuf {
    let Some((name, version)) = path
        .file_name()
        .and_then(|n| n.to_str())
        .zip(version.map(str::trim))
    else {
        return path.to_owned();
    };
    if !version.is_empty()
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        return path.with_file_name(name.replace(inlay_version::VERSION, version));
    }
    path.to_owned()
}

/// 快照只统计进程仍在持有的资源；短时事件由各服务的生命周期测试覆盖。
fn idle(baseline: &Path) -> Result<bool, String> {
    use std::process::{Command, Stdio};
    if !cfg!(target_os = "macos") {
        return Err("当前线程采样适用于 macOS 桌面基线".into());
    }
    crate::samples::samples().map_err(|e| e.to_string())?;
    let here = root();
    use std::time::{Duration, Instant};
    let mut clean = true;
    let mut peak_before = 0;
    let mut floor_after = usize::MAX;
    for (label, dir) in [
        ("baseline", baseline),
        ("current", &here),
        ("current", &here),
        ("baseline", baseline),
    ] {
        let home = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut child = Command::new(dir.join("target/release/inlay"))
            .arg(crate::samples::samples_dir().join("large.rs"))
            .env("INLAY_BENCH", "idle")
            .env("HOME", home.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let start = Instant::now();
        let pid = child.id().to_string();
        let mut observe = || -> Result<usize, String> {
            let mut stable = usize::MAX;
            for ms in [100, 250, 500, 1000, 1500, 2000, 2500, 3000, 4000, 6000] {
                std::thread::sleep(Duration::from_millis(ms).saturating_sub(start.elapsed()));
                let threads = rows("ps", &["-M", "-p", &pid], false)?
                    .checked_sub(1)
                    .filter(|n| *n > 0)
                    .ok_or("被测窗口已退出")?;
                let children = rows("pgrep", &["-P", &pid], true)?;
                let sockets =
                    rows("lsof", &["-nP", "-a", "-p", &pid, "-i"], true)?.saturating_sub(1);
                println!(
                    "{label} {ms} ms  线程 {threads}  子进程 {children}  网络套接字 {sockets}"
                );
                if label == "current" && (children != 0 || sockets != 0) {
                    clean = false;
                }
                if ms >= 2500 {
                    stable = stable.min(threads);
                }
            }
            Ok(stable)
        };
        // 无论采样结果为何，都先终止并等待测试窗口。
        let sample = observe();
        let _ = child.kill();
        child.wait().map_err(|e| e.to_string())?;
        let threads = sample?;
        if label == "current" {
            floor_after = floor_after.min(threads);
        } else {
            peak_before = peak_before.max(threads);
        }
    }
    // 系统线程池数量会浮动。两次采样均超过对照范围才判为持续增加。
    if floor_after > peak_before {
        eprintln!("两次当前采样均超过对照线程数上限 {peak_before}，请复测定位");
        clean = false;
    }
    Ok(clean)
}

fn rows(command: &str, args: &[&str], allow_empty: bool) -> Result<usize, String> {
    let out = std::process::Command::new(command)
        .args(args)
        .output()
        .map_err(|e| format!("{command} {e}"))?;
    if !(out.status.success()
        || allow_empty && out.status.code() == Some(1) && out.stderr.is_empty())
    {
        return Err(format!(
            "{command} 采样失败 {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_only_the_version_in_artifact_names() {
        let name = format!(
            "target/aarch64-apple-darwin/release/bundle/dmg/Inlay-{}-macos-arm64.dmg",
            inlay_version::VERSION
        );
        let path = Path::new(&name);
        assert!(corresponding(path, Some("0.0.056\n")).ends_with("Inlay-0.0.056-macos-arm64.dmg"));
        assert_eq!(corresponding(path, Some("../other")), path);
        let main = Path::new("target/release/inlay");
        assert_eq!(corresponding(main, Some("0.0.056")), main);
    }
}
