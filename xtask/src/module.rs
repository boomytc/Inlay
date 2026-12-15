//! 工作区约束及同平台制品的体积比较。可选目录相对于工作区根目录。
use crate::{dev, root};
use std::path::Path;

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
                    "inlay-app",
                    "--lib",
                    "--",
                    "optional_resources",
                    "notebook",
                    "extension",
                    "terminal::helper",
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
            for group in ["release", "remote-server", "release/bundle", "dist"] {
                let dir = here.join("target").join(group);
                let mut paths: Vec<_> = std::fs::read_dir(dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|f| f.path())
                    .collect();
                paths.sort();
                for path in paths {
                    let name = path.file_name().unwrap().to_string_lossy();
                    if group == "release"
                        && !matches!(
                            name.as_ref(),
                            "inlay" | "inlay.exe" | "inlay-pty" | "inlay-pty.exe"
                        )
                    {
                        continue;
                    }
                    let Some(n) = size(&path) else { continue };
                    let rel = path.strip_prefix(&here).unwrap();
                    let delta = if let Some(old) = before
                        .as_ref()
                        .and_then(|dir| size(&dir.join(rel)))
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
                "用法：cargo xtask module check | cargo xtask module test | cargo xtask module size [对照工作区根目录]"
                    .into(),
            );
        }
    }
    Ok(true)
}
