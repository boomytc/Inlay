//! 日常开发：只测改动涉及的 crate（`cargo xtask test`），清掉调试构建里过时的目标文件
//! （`cargo xtask tidy`）。
//!
//! macOS 上调试构建的调试信息留在 `target/debug/deps` 的各个 `.rcgu.o` 里（`split-debuginfo =
//! "unpacked"`），cargo 不清理；数量达到数十万个后，每次启动需要数十秒。改成 `packed` 可避免堆积，
//! 但每次链接都要多执行几秒 `dsymutil`，因此继续用 `unpacked`，定期删除没有可执行文件引用的文件。

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::root;

/// workspace 里的一个 crate：包名、所在目录（相对根目录）、依赖的 workspace 内的包。
struct Member {
    /// 包名。
    name: String,
    /// 所在目录（相对 workspace 根目录）。
    dir: PathBuf,
    /// 依赖的 workspace 内包名。
    deps: Vec<String>,
}

/// 各 crate 允许依赖的 workspace 内的包；未列出的 crate 不允许依赖任何内部包。
///
/// 依赖只能指向更底层的 crate：`inlay-backend`、`inlay-emoji` 不依赖任何内部包，`inlay-core` 只依赖
/// `inlay-emoji`；`inlay-editor` 不依赖窗口与渲染，只有 `inlay-app` 同时依赖编辑器与渲染层
/// （`cpui-render`，不是内部包）。
/// 新增内部依赖时必须在此登记。
const LAYERS: &[(&str, &[&str])] = &[
    ("inlay", &["inlay-app"]),
    ("inlay-host", &["inlay-modules"]),
    ("inlay-formats", &["inlay-modules", "inlay-i18n"]),
    (
        "inlay-app",
        &[
            "inlay-git",
            "inlay-platform",
            "inlay-tools",
            "inlay-host",
            "inlay-modules",
            "inlay-extensions",
            "inlay-components",
            "inlay-backend",
            "inlay-config",
            "inlay-core",
            "inlay-editor",
            "inlay-emoji",
            "inlay-i18n",
            "inlay-lsp",
            "inlay-preview",
            "inlay-pty",
            "inlay-search",
            "inlay-syntax",
            "inlay-typeset",
            "inlay-version",
            "inlay-vim",
        ],
    ),
    (
        "inlay-components",
        &["inlay-process", "inlay-version", "inlay-modules"],
    ),
    (
        "inlay-platform",
        &[
            "inlay-backend",
            "inlay-config",
            "inlay-i18n",
            "inlay-process",
            "inlay-search",
        ],
    ),
    (
        "inlay-tools",
        &[
            "inlay-modules",
            "inlay-platform",
            "inlay-process",
            "inlay-backend",
            "inlay-config",
            "inlay-core",
            "inlay-i18n",
            "inlay-syntax",
            "inlay-lsp",
        ],
    ),
    (
        "inlay-git",
        &[
            "inlay-modules",
            "inlay-process",
            "inlay-tools",
            "inlay-platform",
            "inlay-core",
            "inlay-backend",
            "inlay-config",
            "inlay-i18n",
        ],
    ),
    ("inlay-process", &["inlay-backend", "inlay-i18n"]),
    (
        "inlay-lsp",
        &["inlay-process", "inlay-language", "inlay-json"],
    ),
    (
        "inlay-editor",
        &[
            "inlay-formats",
            "inlay-platform",
            "inlay-modules",
            "inlay-backend",
            "inlay-config",
            "inlay-core",
            "inlay-i18n",
            "inlay-language",
            "inlay-search",
            "inlay-syntax",
        ],
    ),
    // `inlay-typeset` 用 `inlay-core` 判断哪些文字需要整形，与编辑区相同。
    (
        "inlay-typeset",
        &[
            "inlay-core",
            "inlay-emoji",
            "inlay-i18n",
            "inlay-preview",
            "inlay-syntax",
        ],
    ),
    (
        "inlay-config",
        &["inlay-backend", "inlay-i18n", "inlay-syntax"],
    ),
    (
        "inlay-extensions",
        &["inlay-config", "inlay-syntax", "inlay-modules"],
    ),
    (
        "inlay-preview",
        &[
            "inlay-modules",
            "inlay-backend",
            "inlay-i18n",
            "inlay-json",
            "inlay-formats",
        ],
    ),
    ("inlay-syntax", &["inlay-core"]),
    ("inlay-vim", &["inlay-core"]),
    (
        "inlay-pty",
        &["inlay-emoji", "inlay-version", "inlay-process"],
    ),
    ("inlay-core", &["inlay-emoji"]),
    ("inlay-search", &["inlay-backend", "inlay-core"]),
    (
        "inlay-server",
        &["inlay-backend", "inlay-search", "inlay-watch"],
    ),
    // 消息中的路径与服务进程用同一种写法（`host_path`）；`inlay-config` 仅测试依赖。
    ("inlay-watch", &["inlay-backend", "inlay-config"]),
    // `xtask` 编译语言定义时与 `inlay-syntax` 共用规则数据的格式。
    (
        "xtask",
        &[
            "inlay-host",
            "inlay-json",
            "inlay-config",
            "inlay-preview",
            "inlay-syntax",
            "inlay-version",
            "inlay-vim",
        ],
    ),
];

/// 单个源文件的行数上限（行）：项目约定的规模上限，超出的文件按职责拆分。
const MAX_LINES: usize = 1500;

/// 返回超过 [`MAX_LINES`] 的源文件，每项写明行数；全部合规时为空。
///
/// `sizes` 是各源文件的路径（相对 workspace 根目录，以 `/` 分隔）和行数。
fn size_violations(sizes: &[(String, usize)]) -> Vec<String> {
    (sizes.iter())
        .filter(|(_, lines)| *lines > MAX_LINES)
        .map(|(path, lines)| format!("{path} 有 {lines} 行，超过 {MAX_LINES} 行"))
        .collect()
}

/// 返回 `members` 各自目录下全部 `.rs` 文件的路径（相对 `root`，以 `/` 分隔）和行数，按路径排序。
///
/// # Errors
///
/// 无法读取某个目录或文件时返回原因。
fn source_sizes(root: &Path, members: &[Member]) -> Result<Vec<(String, usize)>, String> {
    fn scan(root: &Path, dir: &Path, sizes: &mut Vec<(String, usize)>) -> Result<(), String> {
        let entries = std::fs::read_dir(root.join(dir))
            .map_err(|e| format!("无法读取 {}：{e}", dir.display()))?;
        for entry in entries.flatten() {
            let path = dir.join(entry.file_name());
            if root.join(&path).is_dir() {
                scan(root, &path, sizes)?;
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(root.join(&path))
                    .map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
                let name: Vec<_> = path.iter().map(|part| part.to_string_lossy()).collect();
                sizes.push((name.join("/"), text.lines().count()));
            }
        }
        Ok(())
    }
    let mut sizes = Vec::new();
    for member in members {
        scan(root, &member.dir, &mut sizes)?;
    }
    sizes.sort();
    Ok(sizes)
}

/// 返回 `clippy.toml` 的文本 `text` 中的设置行：去掉注释行和空行，每行去掉首尾空白。
fn clippy_settings(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

/// 返回 `base`（根目录 `clippy.toml` 的设置行）中没有出现在 `copy`（某个 crate 自己的那一份）
/// 中的行；`copy` 重复了全部设置时为空。
///
/// clippy 只读取离源文件最近的一份配置，crate 自己的配置必须重复根目录的全部设置。
fn missing_settings<'a>(base: &[&'a str], copy: &[&str]) -> Vec<&'a str> {
    (base.iter().copied())
        .filter(|line| !copy.contains(line))
        .collect()
}

/// 返回各 crate 自己的 `clippy.toml` 中缺少的根目录设置，每项写成「文件：设置行」，同时返回
/// 检查过的配置份数；全部重复了根目录的设置时前者为空。
///
/// # Errors
///
/// 无法读取根目录或某个 crate 的 `clippy.toml` 时返回原因。
fn clippy_violations(root: &Path, members: &[Member]) -> Result<(Vec<String>, usize), String> {
    let read = |path: &Path| {
        std::fs::read_to_string(root.join(path))
            .map_err(|e| format!("无法读取 {}：{e}", path.display()))
    };
    let base = read(Path::new("clippy.toml"))?;
    let base = clippy_settings(&base);
    let (mut violations, mut copies) = (Vec::new(), 0);
    for member in members {
        let path = member.dir.join("clippy.toml");
        if root.join(&path).is_file() {
            let copy = read(&path)?;
            for line in missing_settings(&base, &clippy_settings(&copy)) {
                violations.push(format!("{}：{line}", path.display()));
            }
            copies += 1;
        }
    }
    Ok((violations, copies))
}

/// 返回不在 [`LAYERS`] 允许范围内的依赖，每项写成「包 → 依赖」；全部合规时为空。
fn layer_violations(members: &[Member]) -> Vec<String> {
    let mut violations = Vec::new();
    for member in members {
        let allowed = LAYERS
            .iter()
            .find(|(name, _)| *name == member.name)
            .map_or(&[][..], |(_, deps)| deps);
        for dep in &member.deps {
            if !allowed.contains(&dep.as_str()) {
                violations.push(format!("{} → {dep}", member.name));
            }
        }
    }
    // 白名单约束每条边。额外检查经基础设施间接引入业务实现的情形。
    for start in members {
        let mut queue = vec![start];
        let mut seen = HashSet::new();
        while let Some(parent) = queue.pop() {
            if !seen.insert(&parent.name) {
                continue;
            }
            for dep in &parent.deps {
                if dep == &start.name {
                    violations.push(format!("循环依赖经过 {}", start.name));
                } else if start.name == "inlay-editor"
                    && matches!(
                        dep.as_str(),
                        "inlay-app"
                            | "inlay-lsp"
                            | "inlay-preview"
                            | "inlay-git"
                            | "inlay-pty"
                            | "inlay-components"
                            | "inlay-tools"
                            | "inlay-extensions"
                    )
                {
                    violations.push(format!("编辑器经 {} 引入 {dep}", parent.name));
                } else if let Some(child) = members.iter().find(|m| &m.name == dep) {
                    queue.push(child);
                }
            }
        }
    }
    violations
}

/// 使用 Cargo 解析后的包名和依赖边，包含重命名、可选、平台及构建依赖。
fn members(root: &Path) -> Result<Vec<Member>, String> {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
            "--locked",
        ])
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|e| e.to_string())?;
    let meta = inlay_json::Value::parse(text).ok_or("Cargo 元数据无效")?;
    let base = PathBuf::from(
        meta.field("workspace_root")
            .and_then(inlay_json::Value::text)
            .ok_or("缺少工作区根目录")?,
    );
    let packages = meta
        .field("packages")
        .and_then(inlay_json::Value::array)
        .ok_or("缺少工作区包")?;
    let mut members = Vec::new();
    for pkg in packages {
        let string = |key| {
            pkg.field(key)
                .and_then(inlay_json::Value::text)
                .ok_or_else(|| format!("缺少包字段 {key}"))
        };
        let name = string("name")?;
        let path = PathBuf::from(string("manifest_path")?);
        let dir = path
            .strip_prefix(&base)
            .ok()
            .and_then(Path::parent)
            .ok_or("包不在工作区中")?
            .to_owned();
        let deps = pkg
            .field("dependencies")
            .and_then(inlay_json::Value::array)
            .ok_or("缺少依赖列表")?
            .filter_map(|d| d.field("name")?.text())
            .collect();
        members.push(Member { name, dir, deps });
    }
    let names: HashSet<_> = members.iter().map(|m| m.name.clone()).collect();
    for m in &mut members {
        m.deps.retain(|name| names.contains(name));
        m.deps.sort();
        m.deps.dedup();
    }
    members.sort_by(|a, b| a.dir.cmp(&b.dir));
    Ok(members)
}

/// 返回和 `HEAD` 相比改动过的文件（相对根目录），包括还没跟踪的新文件。
///
/// `base` 给出时和它比较。
///
/// # Errors
///
/// `git` 无法运行或退出状态非零时返回原因。
fn changed_files(root: &Path, base: Option<&str>) -> Result<Vec<PathBuf>, String> {
    let git = |args: &[&str]| -> Result<String, String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .map_err(|e| format!("无法运行 git：{e}"))?;
        if !output.status.success() {
            return Err(format!(
                "git {} 失败：{}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let mut files: BTreeSet<PathBuf> = BTreeSet::new();
    let diff = git(&["diff", "--name-only", base.unwrap_or("HEAD"), "--"])?;
    let untracked = git(&["ls-files", "--others", "--exclude-standard"])?;
    for line in diff.lines().chain(untracked.lines()) {
        if !line.is_empty() {
            files.insert(PathBuf::from(line));
        }
    }
    Ok(files.into_iter().collect())
}

/// 返回要测的包：改动的文件所在的包，以及直接、间接依赖这些包的包。
///
/// 根目录的 `Cargo.toml`、`Cargo.lock`、`VERSION`、`.cargo/`、`rust-toolchain.toml` 变了时
/// 全部要测；不属于任何包的文档文件不算。
fn affected(members: &[Member], changed: &[PathBuf]) -> Vec<String> {
    let global = [
        "Cargo.toml",
        "Cargo.lock",
        "VERSION",
        "rust-toolchain.toml",
        ".cargo",
    ];
    if changed
        .iter()
        .any(|f| global.iter().any(|g| f.starts_with(g)))
    {
        return members.iter().map(|m| m.name.clone()).collect();
    }
    let mut chosen: HashSet<&str> = members
        .iter()
        .filter(|m| changed.iter().any(|f| f.starts_with(&m.dir)))
        .map(|m| m.name.as_str())
        .collect();
    // 反复把依赖了已选包的包加进来，直到不再变化，得到依赖链上的全部包。
    loop {
        let before = chosen.len();
        for m in members {
            if m.deps.iter().any(|d| chosen.contains(d.as_str())) {
                chosen.insert(&m.name);
            }
        }
        if chosen.len() == before {
            break;
        }
    }
    members
        .iter()
        .filter(|m| chosen.contains(m.name.as_str()))
        .map(|m| m.name.clone())
        .collect()
}

/// `cargo xtask test [--all] [--base <提交>] [-- 传给 cargo test 的参数]`。
///
/// 只测改动涉及的包，测完清理过时的目标文件；`--` 之后的参数原样交给 `cargo test`，例如测试名的
/// 过滤条件。
///
/// # Errors
///
/// 参数不对、`git` 或 `cargo` 无法运行时返回原因。测试失败时返回 `Ok(false)`。
pub fn test(args: &[String]) -> Result<bool, String> {
    let root = root();
    let mut all = false;
    let mut base = None;
    let mut rest: &[String] = &[];
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--all" => all = true,
            "--base" => {
                i += 1;
                base = Some(args.get(i).ok_or("--base 后面要跟提交或分支")?.as_str());
            }
            "--" => {
                rest = &args[i + 1..];
                break;
            }
            other => {
                return Err(format!(
                    "test 不认识参数 {other}（测试名的过滤条件写在 -- 之后）"
                ));
            }
        }
        i += 1;
    }

    let members = members(&root)?;
    check_members(&root, &members)?;
    let packages = if all {
        members.iter().map(|m| m.name.clone()).collect()
    } else {
        affected(&members, &changed_files(&root, base)?)
    };
    if packages.is_empty() {
        println!("没有改动涉及任何 crate（只改了文档之类），不用测试。要全部测试用 --all。");
        return Ok(true);
    }
    println!("测试：{}", packages.join("、"));

    let mut command = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    command.current_dir(&root).args(["test", "--no-fail-fast"]);
    for p in &packages {
        command.args(["-p", p]);
    }
    if !rest.is_empty() {
        command.arg("--").args(rest);
    }
    let passed = command
        .status()
        .map_err(|e| format!("无法运行 cargo：{e}"))?
        .success();

    if let Err(e) = tidy() {
        eprintln!("xtask：清理目标文件失败：{e}");
    }
    Ok(passed)
}

/// `cargo xtask tidy`：删除 `target/debug/deps` 中已没有被任何可执行文件引用的 `.rcgu.o`。
///
/// 仅在 macOS 上执行，其他平台直接返回。当前的可执行文件引用的目标文件保留，进程中止时的调用栈和
/// 调试器需要使用。
///
/// # Errors
///
/// 读不了目录、`nm` 无法运行时返回原因。
pub fn tidy() -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let debug = root().join("target").join("debug");
    let deps = debug.join("deps");
    let Ok(entries) = std::fs::read_dir(&deps) else {
        return Ok(());
    };
    let mut objects = Vec::new();
    let mut executables = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".rcgu.o") {
            objects.push(path);
        } else if is_executable(&path) {
            executables.push(path);
        }
    }
    for dir in [debug.clone(), debug.join("examples")] {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if is_executable(&entry.path()) {
                executables.push(entry.path());
            }
        }
    }

    let mut referenced: HashSet<PathBuf> = HashSet::new();
    for exe in &executables {
        let output = Command::new("nm")
            .args(["-ap"])
            .arg(exe)
            .output()
            .map_err(|e| format!("无法运行 nm：{e}"))?;
        // 调试映射里每个目标文件一行：`… OSO /…/deps/inlay-….rcgu.o`。
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some((_, path)) = line.split_once(" OSO ") {
                referenced.insert(PathBuf::from(path.trim()));
            }
        }
    }

    let (mut removed, mut bytes) = (0usize, 0u64);
    for object in objects {
        if !referenced.contains(&object) {
            bytes += std::fs::metadata(&object).map_or(0, |m| m.len());
            if std::fs::remove_file(&object).is_ok() {
                removed += 1;
            }
        }
    }
    if removed > 0 {
        println!(
            "清理了 {removed} 个过时的目标文件（{:.1} MB）",
            bytes as f64 / 1e6
        );
    }
    Ok(())
}

/// 是否是可执行的普通文件（测试程序、`inlay`）。
///
/// 目录、`.d` 依赖文件、库不算。
fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.extension().is_none()
            && std::fs::metadata(path)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
mod tests;

/// 只检查工作区约束，不运行测试或删除目标文件。
pub(crate) fn check() -> Result<(), String> {
    let root = root();
    check_members(&root, &members(&root)?)
}

fn check_members(root: &Path, members: &[Member]) -> Result<(), String> {
    let violations = layer_violations(members);
    if !violations.is_empty() {
        return Err(format!(
            "依赖不符合分层规则（见 `LAYERS`）：{}",
            violations.join("、")
        ));
    }
    let violations = size_violations(&source_sizes(root, members)?);
    if !violations.is_empty() {
        return Err(format!("文件不符合规模约定：{}", violations.join("、")));
    }
    let (violations, _) = clippy_violations(root, members)?;
    if !violations.is_empty() {
        return Err(format!(
            "crate 的 clippy.toml 缺少根目录的设置：{}",
            violations.join("、")
        ));
    }
    Ok(())
}
