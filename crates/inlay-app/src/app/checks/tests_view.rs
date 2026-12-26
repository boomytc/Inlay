//! 被动发现本地测试。扫描只读源文件，命令须经用户选择确认，输出仍留在原终端。
use super::*;
use crate::app::editor::test_gutter::{rust_attributes, test_declaration, test_file};
use crate::app::{NoticeKind, terminal::run::RunEntry};
use inlay_backend::fs;
use inlay_config::RunConfig;
use inlay_core::Lines;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::Path,
    sync::Arc,
};

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(in crate::app) struct Batch {
    ids: Vec<TestId>,
}

// 文件与名称不变时，重新发现也可能选到不同的 Cargo 目标或执行目录。
#[derive(Clone, Debug, PartialEq, Eq)]
struct TestId {
    path: PathBuf,
    name: String,
    root: PathBuf,
    folder: PathBuf,
    runner: Runner,
    target: Option<CargoTarget>,
}

impl Batch {
    fn matcher(&self) -> impl Fn(&Case) -> bool {
        let ids: HashMap<_, _> = self
            .ids
            .iter()
            .map(|id| ((&id.path, &id.name), id))
            .collect();
        move |c| {
            ids.get(&(&c.path, &c.name)).is_some_and(|id| {
                id.root == c.root
                    && id.folder == c.folder
                    && id.runner == c.runner
                    && id.target == c.target
            })
        }
    }
}

pub(in crate::app) struct Selection {
    path: PathBuf,
    line: Option<usize>,
    exact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd)]
enum Runner {
    Rust,
    Go,
    Python,
}

#[derive(Debug, Clone, PartialEq, Eq, Ord, PartialOrd)]
enum CargoTarget {
    Lib,
    Bin(String),
    Test(String),
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Outcome {
    #[default]
    Unknown,
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug)]
pub(super) struct Case {
    root: PathBuf,
    tested: Option<u64>,
    path: PathBuf,
    line: usize,
    last_line: usize,
    name: String,
    folder: PathBuf,
    runner: Runner,
    target: Option<CargoTarget>,
    state: Outcome,
    detail: String,
    /// 即使旧终端的历史晚于新一轮到达，也只接受最后一次派发的结果。
    latest: std::sync::Weak<Batch>,
}

impl Case {
    fn id(&self) -> TestId {
        TestId {
            path: self.path.clone(),
            name: self.name.clone(),
            root: self.root.clone(),
            folder: self.folder.clone(),
            runner: self.runner,
            target: self.target.clone(),
        }
    }

    pub(super) fn issue(&self, suite: &Suite) -> Problem {
        let (sign, severity) = match self.state {
            Outcome::Passed => ("✓", Severity::Information),
            Outcome::Failed => ("×", Severity::Error),
            Outcome::Skipped => ("–", Severity::Warning),
            Outcome::Unknown => ("○", Severity::Hint),
        };
        let (sign, severity, detail) = if self.stale(suite) {
            (
                "↻",
                Severity::Warning,
                format!("{}  {sign}  {}", t!("checks-stale"), self.detail),
            )
        } else {
            (sign, severity, self.detail.clone())
        };
        let detail = if self.state == Outcome::Unknown && self.tested.is_none() {
            t!("checks-unverified").to_owned()
        } else {
            detail
        };
        let title = format!("{sign}  {}  {detail}", self.name);
        issue(self.path.clone(), self.line, 0, title, severity)
    }
}

#[derive(Default)]
pub(crate) struct Suite {
    pub(super) cases: Vec<Case>,
    last: Batch,
    versions: HashMap<PathBuf, u64>,
    tested_paths: std::collections::BTreeSet<PathBuf>,
    dirty_roots: std::collections::HashSet<PathBuf>,
    scan: Option<std::sync::Arc<()>>,
    active: Option<Arc<Batch>>,
    pending: VecDeque<RunEntry>,
    pub(crate) last_elapsed: Option<u32>,
}

impl Suite {
    pub(crate) fn empty_label(&self) -> &'static str {
        if self.scan.is_some() {
            t!("checks-scanning")
        } else {
            t!("checks-no-tests")
        }
    }
    pub(super) fn clear_discovery(&mut self) {
        *self = Self {
            active: self.active.take(),
            ..Self::default()
        };
    }

    pub(super) fn cancel_scan(&mut self) {
        self.scan = None;
    }
    pub(in crate::app) fn cancel_queue(&mut self) {
        self.active = None;
        self.pending.clear();
    }
    fn dispatch(&mut self, batch: &Arc<Batch>) {
        let matches = batch.matcher();
        for case in &mut self.cases {
            if matches(case) {
                case.state = Outcome::Unknown;
                case.detail.clear();
                case.latest = Arc::downgrade(batch);
                self.tested_paths.insert(case.path.clone());
                case.tested = Some(*self.versions.entry(case.root.clone()).or_default());
            }
        }
        self.active = Some(batch.clone());
    }

    pub(in crate::app) fn record(
        &mut self,
        batch: &Arc<Batch>,
        output: &str,
        elapsed: Option<u32>,
        failed: bool,
        truncated: bool,
    ) {
        let key = Arc::downgrade(batch);
        let mut outcomes = HashMap::new();
        let mut reasons = HashMap::new();
        let mut previous = "";
        let mut panic = None;
        for line in output.lines() {
            let line = line.trim();
            if let Some(name) = line
                .strip_prefix("thread '")
                .and_then(|s| s.split_once('\''))
                .map(|v| v.0)
            {
                panic = Some(name);
            } else if let Some(name) = panic.take()
                && !line.is_empty()
            {
                reasons.insert(name, line);
            }
            if let Some((name, state, detail)) = parse_result(line) {
                if line.starts_with("--- FAIL:") && previous.contains(": ") {
                    reasons.insert(name, previous);
                }
                let entry = outcomes.entry(name).or_insert((state, detail));
                if state == Outcome::Failed {
                    *entry = (state, detail);
                }
            }
            previous = line;
        }
        let mut found_failure = false;
        for case in &mut self.cases {
            if !case.latest.ptr_eq(&key) {
                continue;
            }
            self.last_elapsed = elapsed;
            let result = if case.runner == Runner::Python {
                let relative = case.path.strip_prefix(&case.folder).unwrap_or(&case.path);
                let node = format!("{}::{}", relative.display(), case.name);
                outcomes.get(node.replace(std::path::MAIN_SEPARATOR, "/").as_str())
            } else {
                outcomes.get(case.name.as_str())
            };
            if let Some(&(state, detail)) = result {
                found_failure |= state == Outcome::Failed;
                case.state = state;
                case.detail = if state == Outcome::Failed
                    && let Some(reason) = reasons.get(case.name.as_str())
                {
                    reason.chars().take(300).collect()
                } else if detail.is_empty() && batch.ids.len() == 1 {
                    elapsed.map(|ms| format!("{ms} ms")).unwrap_or_default()
                } else {
                    detail.to_owned()
                };
            } else {
                case.state = Outcome::Unknown;
                case.detail.clear();
            }
        }
        // 参数化用例可能先成功后失败。输出不完整，或进程失败却没有匹配的
        // 失败用例时，不把前面已输出的成功当成本批通过的依据。
        if truncated || (failed && !found_failure) {
            for case in &mut self.cases {
                if case.latest.ptr_eq(&key) && case.state != Outcome::Failed {
                    case.state = Outcome::Unknown;
                    case.detail = if truncated {
                        t!("checks-incomplete")
                    } else {
                        t!("checks-aborted")
                    }
                    .to_owned();
                }
            }
        }
    }
}

fn parse_result(line: &str) -> Option<(&str, Outcome, &str)> {
    if let Some((name, result)) = line
        .strip_prefix("test ")
        .and_then(|s| s.split_once(" ... "))
    {
        let status = match result.split_whitespace().next()? {
            "ok" => Outcome::Passed,
            "FAILED" => Outcome::Failed,
            "ignored" => Outcome::Skipped,
            _ => return None,
        };
        return Some((name, status, ""));
    }
    if let Some(result) = line.strip_prefix("--- ") {
        let mut words = result.split_whitespace();
        let status = match words.next()? {
            "PASS:" => Outcome::Passed,
            "FAIL:" => Outcome::Failed,
            "SKIP:" => Outcome::Skipped,
            _ => return None,
        };
        return Some((words.next()?, status, words.next().unwrap_or_default()));
    }
    // pytest 的路径、参数值可以含空格，方括号也可能是目录名的一部分。
    let (path, test) = line.split_once("::")?;
    let mut words = test.split_whitespace().rev();
    let state = words.find_map(|word| match word {
        "PASSED" | "XPASS" => Some(Outcome::Passed),
        "FAILED" | "ERROR" => Some(Outcome::Failed),
        "SKIPPED" | "XFAIL" => Some(Outcome::Skipped),
        _ => None,
    })?;
    let name = test.split(['[', ' ', '\t']).next()?;
    Some((&line[..path.len() + 2 + name.len()], state, ""))
}

fn identifier(text: &str) -> Option<&str> {
    let s = text
        .split(|c: char| c != '_' && !c.is_alphanumeric())
        .next()?;
    (!s.is_empty()).then_some(s)
}

fn discover_file(root: &Path, path: &Path, text: &str, cases: &mut Vec<Case>) {
    let Some(file) = path.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    let runner = if file.ends_with(".rs") {
        Runner::Rust
    } else if file.ends_with("_test.go") {
        Runner::Go
    } else if file.ends_with("_test.py") || file.starts_with("test") && file.ends_with(".py") {
        Runner::Python
    } else {
        return;
    };
    let mut folder = dir;
    let mut prefix = Vec::new();
    let mut target = None;
    if runner == Runner::Rust {
        if !text.contains("test") {
            return;
        }
        let Some(package) = dir
            .ancestors()
            .take_while(|p| p.starts_with(root))
            .find(|p| fs::is_file(p.join("Cargo.toml")))
        else {
            return;
        };
        folder = package;
        let Ok(relative) = path.strip_prefix(folder) else {
            return;
        };
        let stem = relative.with_extension("");
        let mut parts = stem.iter().map(|p| p.to_string_lossy().into_owned());
        let Some(tree) = parts.next() else { return };
        let Some(first) = parts.next() else { return };
        prefix.extend(parts);
        let binary = || {
            let (manifest, true) = fs::read_range(package.join("Cargo.toml"), 0, 1 << 20).ok()?
            else {
                return None;
            };
            inlay_config::cargo_package_name(std::str::from_utf8(&manifest).ok()?)
                .map(CargoTarget::Bin)
        };
        target = match tree.as_str() {
            "tests" => Some(CargoTarget::Test(first)),
            "src" if first == "bin" && !prefix.is_empty() => {
                Some(CargoTarget::Bin(prefix.remove(0)))
            }
            "src" if first == "main" && prefix.is_empty() => binary(),
            "src" if first == "lib" && prefix.is_empty() => Some(CargoTarget::Lib),
            "src" => {
                prefix.insert(0, first);
                if fs::is_file(package.join("src/lib.rs")) {
                    Some(CargoTarget::Lib)
                } else {
                    binary()
                }
            }
            _ => return,
        };
        if target.is_none() {
            return;
        }
        if prefix.last().is_some_and(|s| s == "mod")
            || prefix.len() == 1
                && prefix[0] == "main"
                && matches!(target, Some(CargoTarget::Test(_) | CargoTarget::Bin(_)))
                && (tree == "tests" || relative.starts_with("src/bin"))
        {
            prefix.pop();
        }
    } else if runner == Runner::Python {
        folder = dir
            .ancestors()
            .take_while(|p| p.starts_with(root))
            .find(|p| {
                ["pytest.ini", "pyproject.toml", "setup.cfg"]
                    .iter()
                    .any(|n| fs::is_file(p.join(n)))
            })
            .unwrap_or(root);
    }
    let mut current: Option<(usize, usize)> = None;
    let mut attr = false;
    let mut modules = Vec::<(usize, String)>::new();
    for (line, raw) in text.lines().enumerate() {
        let s = raw.trim();
        if s.is_empty() || s.starts_with("//") {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        if let Some((at, level)) = current {
            if indent > level
                || (runner != Runner::Python && indent == level && s.starts_with(['{', '}']))
            {
                cases[at].last_line = line;
            }
            if indent <= level && !s.starts_with('{') {
                current = None;
            }
        }
        while modules.last().is_some_and(|(i, _)| *i >= indent) {
            modules.pop();
        }
        let name = test_declaration(path, s, attr);
        match runner {
            Runner::Rust => {
                let (is_test, rest) = rust_attributes(s);
                if rest.is_empty() || rest.starts_with("//") {
                    attr |= is_test;
                    continue;
                }
                attr = false;
                let rest = rest.strip_prefix("pub ").unwrap_or(rest);
                if let Some(part) = rest
                    .strip_prefix("mod ")
                    .and_then(identifier)
                    .filter(|_| rest.contains('{'))
                {
                    modules.push((indent, part.to_owned()));
                }
            }
            Runner::Python => {
                if let Some(name) = s
                    .strip_prefix("class ")
                    .and_then(identifier)
                    .filter(|n| n.starts_with("Test"))
                {
                    modules.push((indent, name.to_owned()));
                }
                if indent > 0 && modules.is_empty() {
                    continue;
                }
            }
            Runner::Go => {}
        }
        let Some(name) = name else {
            continue;
        };
        if cases.len() >= 20_000 {
            break;
        }
        // 在拼接前限制深层模块名，防止一个很长的父名称在每个子用例中重复分配。
        if name.len() + modules.iter().map(|(_, s)| s.len() + 2).sum::<usize>() > 1024 {
            continue;
        }
        let name = prefix
            .iter()
            .map(String::as_str)
            .chain(modules.iter().map(|(_, s)| s.as_str()))
            .chain([name])
            .collect::<Vec<_>>()
            .join("::");
        current = Some((cases.len(), indent));
        cases.push(Case {
            root: root.to_path_buf(),
            tested: None,
            path: path.to_owned(),
            folder: folder.to_owned(),
            line,
            last_line: line,
            name,
            runner,
            target: target.clone(),
            state: Outcome::Unknown,
            detail: String::new(),
            latest: Default::default(),
        });
    }
}

fn scan(roots: &[PathBuf], only: Option<&Path>, ticket: &std::sync::Weak<()>) -> (Vec<Case>, bool) {
    let mut cases = Vec::new();
    let mut budget = 128u64 << 20;
    let mut partial = false;
    for root in roots {
        let mut inspect = |path: &Path| {
            if !test_file(path) {
                return;
            }
            let Ok(m) = fs::symlink_metadata(path) else {
                return;
            };
            if !m.is_file() {
                return;
            }
            if m.len > budget || m.len > 2 << 20 || cases.len() >= 20000 {
                partial = true;
                return;
            }
            budget -= m.len;
            if let Ok((bytes, true)) = fs::read_range(path, 0, 2 << 20)
                && let Ok(text) = std::str::from_utf8(&bytes)
            {
                discover_file(root, path, text, &mut cases);
            }
        };
        if let Some(path) = only {
            if path.starts_with(root) {
                inspect(path);
            }
        } else {
            let index = inlay_editor::FileIndex::collect_now_with(root, &[]);
            for path in (0..index.len()).filter_map(|i| index.absolute(i)) {
                if ticket.strong_count() == 0 {
                    return (Vec::new(), false);
                }
                inspect(&path);
            }
            partial |= index.failed();
        }
    }
    cases.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    partial |= cases.len() >= 20_000;
    (cases, partial)
}

fn commands(cases: &[Case]) -> Vec<RunEntry> {
    let mut groups = BTreeMap::new();
    for case in cases {
        groups
            .entry((&case.folder, case.runner, &case.target))
            .or_insert_with(Vec::new)
            .push(case);
    }
    let mut entries = Vec::new();
    for ((folder, runner, target), group) in groups {
        for chunk in group.chunks(80) {
            let (program, args) = match runner {
                Runner::Rust => {
                    let mut args = Vec::new();
                    match target {
                        Some(CargoTarget::Lib) => args.push("--lib".to_owned()),
                        Some(CargoTarget::Bin(name)) => {
                            args.extend(["--bin".to_owned(), name.clone()])
                        }
                        Some(CargoTarget::Test(name)) => {
                            args.extend(["--test".to_owned(), name.clone()])
                        }
                        None => continue,
                    }
                    args.extend(["--".to_owned(), "--exact".to_owned()]);
                    args.extend(chunk.iter().map(|c| c.name.clone()));
                    ("cargo test", args)
                }
                Runner::Go => {
                    let names = chunk
                        .iter()
                        .map(|c| c.name.as_str())
                        .collect::<Vec<_>>()
                        .join("|");
                    (
                        "go test",
                        vec![
                            "-count=1".into(),
                            "-v".into(),
                            "-run".into(),
                            format!("^({names})$"),
                            ".".into(),
                        ],
                    )
                }
                Runner::Python => {
                    let mut args = vec!["-v".into(), "--color=no".into(), "--".into()];
                    args.extend(chunk.iter().map(|c| {
                        let relative = c.path.strip_prefix(folder).unwrap_or(&c.path);
                        format!("{}::{}", relative.display(), c.name)
                    }));
                    ("pytest", args)
                }
            };
            let name = format!(
                "{} · {} · {}",
                t!("checks-test-name"),
                program,
                entries.len() + 1
            );
            let config = RunConfig {
                name,
                command: program.into(),
                args,
                cwd: None,
                env: Vec::new(),
                steps: Vec::new(),
                ready: None,
            };
            let mut entry = RunEntry::local(folder.clone(), config);
            let ids = chunk.iter().map(|c| c.id()).collect();
            entry.tests = Some(Arc::new(Batch { ids }));
            entries.push(entry);
        }
    }
    entries
}

impl App {
    pub(in crate::app) fn run_test_at_line(&mut self, line: usize) {
        self.run_test_position(Some(line), true);
    }
    pub(in crate::app) fn run_test_here(&mut self, all: bool) {
        let line = self
            .editor
            .active()
            .map(|doc| doc.text().line_of(doc.selection.head));
        self.run_test_position(if all { None } else { line }, false);
    }
    fn run_test_position(&mut self, line: Option<usize>, exact: bool) {
        let Some(doc) = self.editor.active() else {
            return;
        };
        let Some(path) = doc.path.clone() else {
            self.flash(t!("checks-no-match"));
            return;
        };
        if doc.is_dirty() {
            self.flash(t!("checks-dirty"));
            return;
        }
        self.discover_tests(Some(Selection { path, line, exact }));
    }
    pub(in crate::app) fn discover_tests(&mut self, current: Option<Selection>) {
        let roots: Vec<_> = self
            .editor
            .workspace
            .iter()
            .flat_map(|w| w.folders())
            .filter(|p| !inlay_backend::is_remote(p))
            .map(Path::to_owned)
            .collect();
        if roots.is_empty() {
            self.flash(t!("checks-local"));
            return;
        }
        let ticket = std::sync::Arc::new(());
        let pending = Arc::downgrade(&ticket);
        let active = pending.clone();
        self.checks.suite.scan = Some(ticket);
        let dirs = roots;
        let only = current.as_ref().map(|c| c.path.clone());
        self.prepare(
            move || scan(&dirs, only.as_deref(), &pending),
            move |app, (mut cases, partial)| {
                let panel = &mut app.checks;
                if !panel
                    .suite
                    .scan
                    .as_ref()
                    .is_some_and(|t| std::sync::Weak::ptr_eq(&Arc::downgrade(t), &active))
                {
                    return;
                }
                panel.suite.scan = None;
                if partial {
                    app.notify(NoticeKind::Warning, t!("checks-partial"));
                }
                if let Some(Selection { path, line, exact }) = current {
                    if app.editor.active().and_then(|d| d.path.as_ref()) != Some(&path) {
                        return;
                    }
                    if let Some(line) = line {
                        cases.retain(|c| {
                            if exact {
                                c.line == line
                            } else {
                                (c.line..=c.last_line).contains(&line)
                            }
                        });
                        cases = cases.pop().into_iter().collect();
                    }
                    app.confirm_test_cases(cases);
                } else {
                    let old: HashMap<_, _> = app
                        .checks
                        .suite
                        .cases
                        .drain(..)
                        .map(|c| {
                            (
                                (c.path, c.name),
                                (
                                    c.root, c.folder, c.target, c.state, c.detail, c.latest,
                                    c.tested,
                                ),
                            )
                        })
                        .collect();
                    for c in &mut cases {
                        if let Some((root, folder, target, state, detail, latest, tested)) =
                            old.get(&(c.path.clone(), c.name.clone()))
                            && *root == c.root
                            && *folder == c.folder
                            && *target == c.target
                        {
                            c.state = *state;
                            c.detail = detail.clone();
                            c.latest = latest.clone();
                            c.tested = *tested;
                        }
                    }
                    app.checks.suite.tested_paths = cases
                        .iter()
                        .filter(|c| c.tested.is_some())
                        .map(|c| c.path.clone())
                        .collect();
                    app.checks.suite.cases = cases;
                    app.checks.hits.clear();
                    app.checks.dirty = true;
                    app.request_redraw();
                }
            },
        );
    }
    pub(super) fn run_test_ids(&mut self, ids: Vec<usize>) {
        let cases = ids
            .into_iter()
            .filter_map(|i| self.checks.suite.cases.get(i).cloned())
            .collect();
        self.confirm_test_cases(cases);
    }

    /// 使用发现结果划分测试范围，选择后保留用例快照，避免刷新列表时索引漂移。
    pub(super) fn select_test_module(&mut self) {
        let mut modules = BTreeMap::<(PathBuf, String), Vec<Case>>::new();
        for case in &self.checks.suite.cases {
            let label = match case.runner {
                Runner::Go => ".".to_owned(),
                Runner::Rust => {
                    let target = match &case.target {
                        Some(CargoTarget::Lib) => "--lib".to_owned(),
                        Some(CargoTarget::Bin(name)) => format!("--bin {name}"),
                        Some(CargoTarget::Test(name)) => format!("--test {name}"),
                        None => continue,
                    };
                    match case.name.rsplit_once("::") {
                        Some((module, _)) => format!("{target} · {module}"),
                        None => target,
                    }
                }
                Runner::Python => case
                    .path
                    .strip_prefix(&case.folder)
                    .unwrap_or(&case.path)
                    .display()
                    .to_string(),
            };
            modules
                .entry((case.folder.clone(), label))
                .or_default()
                .push(case.clone());
        }
        if modules.is_empty() {
            self.flash(t!("checks-no-match"));
            return;
        }
        let titles = modules
            .iter()
            .map(|((folder, label), cases)| {
                let root = self
                    .relative_path(folder)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| inlay_editor::display_name(folder).into_owned());
                format!("{root} · {label}  ({})", cases.len())
            })
            .collect();
        let groups: Vec<_> = modules.into_values().collect();
        self.choose_titles(titles, move |app, i| {
            app.confirm_test_cases(groups[i].clone())
        });
    }

    pub(in crate::app) fn rerun_failed_tests(&mut self) {
        let cases = self
            .checks
            .suite
            .cases
            .iter()
            .filter(|c| c.state == Outcome::Failed)
            .cloned()
            .collect();
        self.confirm_test_cases(cases);
    }
    pub(in crate::app) fn rerun_test_batch(&mut self, batch: &Batch) {
        let matches = batch.matcher();
        let cases = self
            .checks
            .suite
            .cases
            .iter()
            .filter(|c| matches(c))
            .cloned()
            .collect::<Vec<_>>();
        if cases.len() == batch.ids.len() {
            self.confirm_test_cases(cases);
        } else {
            self.flash(t!("checks-no-match"));
        }
    }

    fn tests_available(&mut self, cases: &[Case]) -> bool {
        if self.checks.suite.active.is_some() {
            self.flash(t!("checks-busy"));
            return false;
        }
        if cases.iter().any(|c| {
            self.editor
                .documents
                .iter()
                .any(|d| d.path.as_ref() == Some(&c.path) && d.is_dirty())
        }) {
            self.flash(t!("checks-dirty"));
            return false;
        }
        true
    }

    fn confirm_test_cases(&mut self, cases: Vec<Case>) {
        if cases.is_empty() {
            self.flash(t!("checks-no-match"));
            return;
        }
        if !self.tests_available(&cases) {
            return;
        }
        let entries = commands(&cases);
        let detail = entries
            .iter()
            .map(|e| e.local_preview(self.config.terminal_shell.as_deref()))
            .collect::<Vec<_>>()
            .join("\n");
        let run = crate::app::input::context_menu::MenuLabel {
            title: t!("checks-confirm", count = cases.len()),
            subtitle: Some(detail.clone()),
            tooltip: Some(detail),
        };
        let cancel = crate::app::input::context_menu::MenuLabel::plain(t!("common-cancel"));
        self.show_choices(vec![(run, None), (cancel, None)], move |app, index| {
            if index != 0 || !app.terminal_enabled() || !app.tests_available(&cases) {
                return;
            }
            if cases.iter().any(|c| {
                app.editor
                    .workspace
                    .as_ref()
                    .and_then(|ws| ws.folder_of(&c.path))
                    != Some(c.root.as_path())
            }) {
                app.flash(t!("checks-not-here"));
                return;
            }
            let suite = &mut app.checks.suite;
            let positions: HashMap<_, _> = suite
                .cases
                .iter()
                .enumerate()
                .map(|(i, c)| ((c.path.clone(), c.name.clone()), i))
                .collect();
            for case in &cases {
                if let Some(&i) = positions.get(&(case.path.clone(), case.name.clone())) {
                    // 光标或行号命令会单独重扫文件。刷新位置，同时保留尚未派发的批次的状态。
                    if suite.cases[i].id() != case.id() {
                        suite.cases[i] = case.clone();
                        continue;
                    }
                    suite.cases[i].line = case.line;
                    suite.cases[i].last_line = case.last_line;
                } else {
                    suite.cases.push(case.clone());
                }
            }
            app.checks.dirty = true;
            suite.last.ids = cases.iter().map(|c| c.id()).collect();
            suite.pending = entries.clone().into();
            app.next_test_batch();
        });
    }

    // 只由用户确认和辅助进程的退出事件推进，终端里的文字不会启动命令。
    fn next_test_batch(&mut self) {
        let suite = &mut self.checks.suite;
        suite.active = None;
        let Some(entry) = suite.pending.pop_front() else {
            return;
        };
        if !self
            .editor
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.folder_of(&entry.folder).is_some())
        {
            suite.cancel_queue();
            return;
        }
        let Some(batch) = &entry.tests else {
            suite.cancel_queue();
            return;
        };
        if self
            .editor
            .documents
            .iter()
            .any(|d| d.is_dirty() && batch.ids.iter().any(|id| d.path.as_ref() == Some(&id.path)))
        {
            suite.cancel_queue();
            self.flash(t!("checks-dirty"));
            return;
        }
        suite.dispatch(batch);
        self.checks.dirty = true;
        self.start_run(entry);
    }

    pub(in crate::app) fn test_batch_exited(&mut self, batch: &Arc<Batch>, stopped: bool) {
        if self
            .checks
            .suite
            .active
            .as_ref()
            .is_some_and(|b| Arc::ptr_eq(b, batch))
        {
            if stopped {
                self.checks.suite.cancel_queue();
            } else {
                self.next_test_batch();
            }
        }
    }
}

mod freshness;
#[cfg(test)]
mod tests;
