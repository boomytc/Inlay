//! 项目的运行配置：`root` 下的 `.inlay/run.json`，由用户编辑，可以随仓库共享。
//!
//! 文件内容来自项目仓库，不可信：这里只负责解析和校验，运行前是否询问用户由调用方决定（见
//! [`RunConfig::approval`]）。

use std::path::{Path, PathBuf};

use inlay_backend::fs;
use inlay_i18n::t;
use std::sync::Arc;

use crate::json::Json;

mod detect;

use detect::detect_commands;
pub use detect::{cargo_package_name, python_tool};

/// 一个运行配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunConfig {
    /// 名字，在同一个文件中唯一。
    pub name: String,
    /// 组合任务中各阶段按顺序执行，同一阶段的命令并行。只含普通命令，不递归展开。
    pub steps: Vec<Vec<Arc<RunConfig>>>,
    /// 在任务组内持续运行，回环 TCP 端口就绪后允许下一阶段开始。端口和毫秒超时。
    pub ready: Option<(u16, u32)>,
    /// 交给 shell 执行的命令行。
    pub command: String,
    /// 追加在命令行之后的参数，每项按原样传给程序。
    pub args: Vec<String>,
    /// 工作目录，相对路径相对于打开的目录；`None` 表示打开的目录。
    pub cwd: Option<String>,
    /// 额外的环境变量，每项是（键，值），按键排序。
    pub env: Vec<(String, String)>,
}

impl RunConfig {
    /// 返回运行内容的原文：用户同意运行后记下，命令、参数、目录或环境变量改变时重新询问。
    ///
    /// 名字不在其中。各部分前面记有种类和个数，每项前面记有长度：内容在相邻的项、参数与环境
    /// 变量之间移动时原文不同。
    pub fn approval(&self) -> String {
        let mut text = if self.ready.is_some() {
            String::from("service:1:")
        } else if self.steps.is_empty() {
            String::new()
        } else {
            String::from("workflow:2:")
        };
        let mut add = |item: &str| {
            text.push_str(&item.len().to_string());
            text.push(':');
            text.push_str(item);
        };
        if !self.steps.is_empty() {
            // 同一条命令可在多个阶段重复出现。命令全文只存一次，避免长命令按引用次数膨胀。
            let mut seen = std::collections::HashMap::new();
            for stage in &self.steps {
                add(&stage.len().to_string());
                for command in stage {
                    let id = Arc::as_ptr(command);
                    if let Some(index) = seen.get(&id) {
                        add(&format!("ref {index}"));
                    } else {
                        seen.insert(id, seen.len());
                        add("command");
                        add(&command.name);
                        add(&command.approval());
                    }
                }
            }
            return text;
        }
        if let Some((port, timeout)) = self.ready {
            add(&format!("ready {port} {timeout}"));
        }
        add(&self.command);
        add(self.cwd.as_deref().unwrap_or_default());
        add(&format!("args {}", self.args.len()));
        self.args.iter().for_each(|arg| add(arg));
        add(&format!("env {}", self.env.len()));
        for (key, value) in &self.env {
            add(key);
            add(value);
        }
        text
    }
}

/// 返回运行配置文件的路径。
pub fn run_configs_path(root: &Path) -> PathBuf {
    root.join(".inlay").join("run.json")
}

/// 读取 `root` 的运行配置，返回可用的配置和遇到的问题。
///
/// 文件不存在时两者都为空；单项无效时跳过该项，其余仍可使用。远端目录必须在后台读取。
pub fn load_run_configs(root: &Path) -> (Vec<RunConfig>, Vec<String>) {
    match fs::read_to_string(run_configs_path(root)) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), Vec::new()),
        Err(e) => {
            let problem = t!("config-run-read-failed", error = e.to_string());
            (Vec::new(), vec![problem])
        }
    }
}

/// `path` 变化时是否要重新识别项目的命令：它是项目根目录 `root` 下的标记文件。
pub fn affects_detected_configs(root: &Path, path: &Path) -> bool {
    detect::is_marker(root, path)
}

/// 返回从项目文件识别出的配置：没有配置文件时直接提供，不往项目里写文件。
pub fn detected_run_configs(root: &Path) -> Vec<RunConfig> {
    let commands = detect_commands(root).into_iter();
    commands
        .map(|(name, command)| RunConfig {
            name,
            steps: Vec::new(),
            ready: None,
            command,
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
        })
        .collect()
}

/// 配置文件不存在时新建，内容按项目类型生成；已存在时不改动。返回是否新建了文件。
///
/// # Errors
///
/// 无法创建目录或写入文件时返回对应的 `std::io::Error`。
pub fn create_run_configs(root: &Path) -> std::io::Result<bool> {
    if let Some(at) = inlay_backend::locate(root) {
        let generation = inlay_backend::remote::generation(&at.target)
            .ok_or(std::io::ErrorKind::NotConnected)?;
        return create_remote_run_configs(root, generation);
    }
    inlay_backend::ensure_local(root)?;
    create_config_file(root, None)
}

/// 在点击编辑时的远端连接上创建配置，耗时的项目识别期间可能已发生重连。
///
/// # Errors
///
/// 连接已替换、路径不匹配或无法写入时返回错误。
pub fn create_remote_run_configs(root: &Path, generation: u64) -> std::io::Result<bool> {
    if !inlay_backend::locate(root)
        .is_some_and(|at| inlay_backend::remote::generation(&at.target) == Some(generation))
    {
        return Err(std::io::ErrorKind::NotConnected.into());
    }
    create_config_file(root, Some(generation))
}

fn create_config_file(root: &Path, generation: Option<u64>) -> std::io::Result<bool> {
    let path = run_configs_path(root);
    if fs::exists(&path) {
        return Ok(false);
    }
    let contents = template(root);
    let result = if let Some(id) = generation {
        inlay_backend::remote::create_new_with_parents(&path, id, contents.as_bytes())
    } else {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::create_new(&path, contents.as_bytes())
    };
    match result {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// 返回新建配置文件的内容，每项都写明全部字段，便于修改。
///
/// 认出项目类型时列出常用命令，否则是一个各 shell 都能运行的示例，不冒充项目的命令。
fn template(root: &Path) -> String {
    let string = |text: &str| Json::String(text.to_owned()).compact();
    let note = t!("config-run-template-note");
    let mut commands = detect_commands(root);
    if commands.is_empty() {
        commands.push(("example".to_owned(), "echo \"Hello from Inlay\"".to_owned()));
    }
    let items = commands.iter().map(|(name, command)| {
        let (name, command) = (string(name), string(command));
        [
            format!("    {{\n      \"name\": {name},\n"),
            format!("      \"command\": {command},\n"),
            "      \"args\": [],\n      \"cwd\": \".\",\n".to_owned(),
            "      \"env\": {}\n    }".to_owned(),
        ]
        .concat()
    });
    let items = items.collect::<Vec<_>>().join(",\n");
    format!("{{\n  // {note}\n  \"configurations\": [\n{items}\n  ]\n}}\n")
}

fn parse(source: &str) -> (Vec<RunConfig>, Vec<String>) {
    let root = Json::parse_jsonc(source);
    let Some(object) = root.as_ref().and_then(|(root, _)| root.as_object()) else {
        return (Vec::new(), vec![t!("config-run-invalid-json").to_owned()]);
    };
    let mut problems = Vec::new();
    let mut configs: Vec<RunConfig> = Vec::new();
    let mut groups = Vec::new();
    for (key, value) in object {
        if key != "configurations" {
            problems.push(t!("config-run-unsupported-key", key = key.as_str()));
            continue;
        }
        let Some(items) = value.as_array() else {
            problems.push(t!("config-run-invalid-json").to_owned());
            continue;
        };
        for (index, item) in items.iter().enumerate() {
            if let Some(obj) = item.as_object()
                && let Some(raw) = obj.get("steps")
            {
                let Some(name) = obj
                    .get("name")
                    .and_then(text)
                    .filter(|s| !s.trim().is_empty())
                else {
                    problems.push(t!("config-run-invalid-entry", index = index + 1));
                    continue;
                };
                if obj.len() != 2 {
                    problems.push(t!("config-run-invalid-steps", name = name.as_str()));
                } else if configs.iter().any(|c| c.name == name) {
                    problems.push(t!("config-run-duplicate-name", name = name.as_str()));
                } else {
                    groups.push((configs.len(), raw));
                    configs.push(RunConfig {
                        name,
                        steps: Vec::new(),
                        ready: None,
                        command: String::new(),
                        cwd: None,
                        args: Vec::new(),
                        env: Vec::new(),
                    });
                }
                continue;
            }
            match config(item, &mut problems) {
                None => problems.push(t!("config-run-invalid-entry", index = index + 1)),
                Some(config) if configs.iter().any(|c| c.name == config.name) => {
                    problems.push(t!("config-run-duplicate-name", name = config.name.as_str()));
                }
                Some(config) => configs.push(config),
            }
        }
    }
    // 先收齐普通命令，允许向后引用。组合任务不能引用另一个组合，避免循环和指数展开。
    let commands: std::collections::HashMap<_, _> = configs
        .iter()
        .filter(|entry| !entry.command.is_empty())
        .map(|entry| (entry.name.clone(), Arc::new(entry.clone())))
        .collect();
    for (i, raw) in groups {
        let group = &mut configs[i];
        let Some(steps) = stages(raw, &commands) else {
            problems.push(t!("config-run-invalid-steps", name = group.name.as_str()));
            continue;
        };
        group.steps = steps;
    }
    configs.retain(|entry| !entry.command.is_empty() || !entry.steps.is_empty());
    (configs, problems)
}

/// 字符串是一条命令，数组是一组并行命令。空阶段、重复的并行命令或未知名称使整组无效。
fn stages(
    raw: &Json,
    commands: &std::collections::HashMap<String, Arc<RunConfig>>,
) -> Option<Vec<Vec<Arc<RunConfig>>>> {
    let mut result = Vec::new();
    let mut ports = std::collections::HashSet::new();
    for stage in raw.as_array()? {
        let mut parallel = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let names = stage
            .as_array()
            .unwrap_or_else(|| std::slice::from_ref(stage));
        for item in names {
            let entry = commands.get(item.as_str()?)?;
            if !seen.insert(Arc::as_ptr(entry))
                || entry.ready.is_some_and(|(p, _)| !ports.insert(p))
            {
                return None;
            }
            parallel.push(Arc::clone(entry));
        }
        if parallel.is_empty() {
            return None;
        }
        result.push(parallel);
    }
    (!result.is_empty()).then_some(result)
}

/// 解析一项配置；缺少名字或命令、字段类型不对时返回 `None`。
fn config(item: &Json, problems: &mut Vec<String>) -> Option<RunConfig> {
    let object = item.as_object()?;
    let number = |raw: &Json, max: u32| {
        let n = raw.as_number()?;
        (n.fract() == 0.0 && (1.0..=f64::from(max)).contains(&n)).then_some(n as u32)
    };
    let ready = match object.get("readyPort") {
        Some(value) => {
            let port = number(value, u16::MAX.into())?;
            let timeout = match object.get("readyTimeoutMs") {
                Some(value) => number(value, 600_000)?,
                None => 30_000,
            };
            Some((port as u16, timeout))
        }
        None if object.contains_key("readyTimeoutMs") => return None,
        None => None,
    };
    let mut config = RunConfig {
        name: text(object.get("name")?).filter(|s| !s.trim().is_empty())?,
        steps: Vec::new(),
        ready,
        command: text(object.get("command")?).filter(|s| !s.trim().is_empty())?,
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
    };
    for (key, value) in object {
        match key.as_str() {
            "name" | "command" | "readyPort" | "readyTimeoutMs" => {}
            "args" => {
                let args = value.as_array()?.iter().map(text);
                config.args = args.collect::<Option<_>>()?;
            }
            "cwd" => config.cwd = Some(text(value)?),
            "env" => {
                for (name, value) in value.as_object()? {
                    if name.is_empty() || name.contains(['=', '\0']) {
                        return None;
                    }
                    config.env.push((name.clone(), text(value)?));
                }
            }
            _ => problems.push(t!("config-run-unsupported-key", key = key.as_str())),
        }
    }
    Some(config)
}

/// 返回字符串的内容；不是字符串或含 NUL（无法传给操作系统）时返回 `None`。
fn text(value: &Json) -> Option<String> {
    value
        .as_str()
        .filter(|s| !s.contains('\0'))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests;
