//! 项目的运行配置（`.inlay/run.json`）：在终端面板的标签栏上选择、运行、重新运行和停止，输出显示在
//! 终端标签中。
//!
//! 普通命令在交互式 shell 中执行（见 [`shell`]）。独立环境、脚本等使用专用标签，重跑时替换，
//! 不随现场恢复。没有配置文件时列出从项目文件识别出的命令，不写文件。配置和项目文件都来自
//! 仓库，内容不可信：每个配置第一次运行前和内容改变后都要用户确认（[`RunConfig::approval`]），
//! 只由用户的操作触发运行。
//!
//! 优先使用当前终端所在子目录的配置，没有时依次列出工作区各目录的配置。命令相对于所属目录运行。

use crate::app::mailbox::Mailbox;
use std::path::{Path, PathBuf};

use inlay_config::{
    RunConfig, affects_detected_configs, create_run_configs, detected_run_configs,
    load_run_configs, run_configs_path,
};
use inlay_i18n::t;
use inlay_pty::protocol::ToHelper;

use super::helper::{
    Integration, Launch, bytes_path, default_shell_applies, environment, launch, os_bytes,
};
use super::{HeaderHit, TabEnd, TermTab, TerminalPanel};
use crate::app::NoticeKind;
use crate::app::input::context_menu::menu_below;
use crate::app::input::context_menu::{MenuButton, MenuTarget};
use crate::app::lifecycle::alert::AlertButton;
use crate::app::{App, UserEvent};

/// 传给辅助进程的环境变量，每项是（键，值）。
type Env = Vec<(Vec<u8>, Vec<u8>)>;

/// 终端面板标签栏上运行配置的三个按钮。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunButton {
    /// 配置名和下拉箭头。
    Menu,
    /// 运行；运行中是重新运行。
    Start,
    /// 停止。
    Stop,
}

/// 一个运行配置和它所属的目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunEntry {
    /// 配置所属的目录（工作区文件夹或终端所在的子目录）：相对的工作目录相对于它，用户同意运行的记录
    /// 也按它区分。
    pub folder: PathBuf,
    pub config: RunConfig,
    /// 来自测试列表的选择快照，仅用于关联对应进程的输出与下一批用例。
    pub(in crate::app) tests: Option<std::sync::Arc<crate::app::checks::tests_view::Batch>>,
    /// 配置是从项目文件识别出来的，不是写在配置文件里的。
    pub detected: bool,
    /// 读取配置时的远端连接代号。只允许在同一代连接上启动。
    pub(super) generation: Option<u64>,
    /// 任务组名和阶段。子任务独立保留输出，不占用单独运行同一命令的标签。
    step: Option<(String, usize)>,
    /// 工作树初始化生成的临时组合，重启也须重新确认，不保存授权。
    setup: bool,
}

impl RunEntry {
    /// 明确的本机任务，例如用户启动的脚本或测试。没有远端连接代号的任务不能在远端执行。
    pub(in crate::app) fn local(folder: PathBuf, config: RunConfig) -> Self {
        Self {
            folder,
            config,
            detected: false,
            generation: None,
            tests: None,
            step: None,
            setup: false,
        }
    }

    pub(super) fn report_command(&self, shell: Option<&str>) -> String {
        let kind = if self.generation.is_some() {
            ssh::kind(&self.folder)
        } else {
            let dir = run_directory(&self.config, &self.folder);
            launch_kind(&local_launch(&dir, shell, cfg!(windows)), cfg!(windows))
        };
        command_line(&self.config, kind)
    }

    pub(in crate::app) fn local_preview(&self, shell: Option<&str>) -> String {
        let dir = run_directory(&self.config, &self.folder);
        let windows = cfg!(windows);
        let kind = launch_kind(&local_launch(&dir, shell, windows), windows);
        let line = command_line(&self.config, kind);
        format!("{} · {line}", dir.display())
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect()
    }

    /// 菜单副标题，按阶段显示任务依赖关系。
    pub(in crate::app) fn summary(&self) -> String {
        if self.config.steps.is_empty() {
            return self.config.command.clone();
        }
        self.config
            .steps
            .iter()
            .map(|stage| {
                stage
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" + ")
            })
            .collect::<Vec<_>>()
            .join(" → ")
    }

    /// 是否是同一个配置：所属目录和名字相同（内容可能已经改了）。
    fn same(&self, folder: &Path, name: &str) -> bool {
        self.folder == folder && self.config.name == name
    }

    fn same_task(&self, other: &Self) -> bool {
        self.tests.is_some() == other.tests.is_some()
            && self.step == other.step
            && self.same(&other.folder, &other.config.name)
    }
}

/// 窗口中各目录的运行配置。
#[derive(Default)]
pub(crate) struct RunConfigs {
    /// 上一次请求读取的目录。切换目录时丢弃原目录的待办操作。
    scope: RunScope,
    pub(in crate::app) setup_path: Option<PathBuf>,
    /// 只在原终端的下一次提示符执行，中途切换或输入即取消。
    pub(super) interrupted: Option<shell::Interrupted>,
    /// 当前菜单中的配置。
    pub list: Vec<RunEntry>,
    /// 每个目录上次选中的配置，最近选择的在后。现场只保存最后一次选择。
    selected: Vec<(PathBuf, String)>,
    /// 上一次报告的问题：文件没有变化时不重复提示。
    problems: Vec<String>,
    /// 向后台发出过几次读取；只采用最后一次的结果。
    loads: u64,
    /// 后台读好的配置的通道：发送端交给工作线程，接收端由界面线程轮询。
    results: Mailbox<Loaded>,
    ready: Mailbox<workflow::Probe>,
    edits: Mailbox<(PathBuf, u64, std::io::Result<bool>)>,
    /// 等配置读好后在界面线程上继续做的事（运行、打开菜单）。
    after: Vec<AfterLoad>,
}

/// 运行配置读好后在界面线程上继续做的事。
type AfterLoad = Box<dyn FnOnce(&mut App)>;

/// 后台读好的运行配置。
struct Loaded {
    /// 第几次读取。
    load: u64,
    list: Vec<RunEntry>,
    /// 遇到的问题，每项是一条完整的提示。
    problems: Vec<String>,
}

impl RunConfigs {
    /// 当前选中的配置。
    pub fn current(&self) -> Option<&RunEntry> {
        let chosen = self
            .selected
            .iter()
            .rev()
            .find_map(|(folder, name)| self.list.iter().find(|entry| entry.same(folder, name)));
        chosen.or_else(|| self.list.first())
    }

    /// 返回配置 `entry` 显示的名字：配置来自不止一个目录时前面加上目录名，以「 · 」隔开（与菜单
    /// 副标题中的分隔相同）。
    pub fn label(&self, entry: &RunEntry) -> String {
        let name = entry.config.name.as_str();
        if self.list.iter().all(|e| e.folder == entry.folder) {
            return name.to_owned();
        }
        format!("{} · {name}", inlay_editor::display_name(&entry.folder))
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
struct RunScope {
    /// 当前终端在工作区内的子目录。
    subdir: Option<PathBuf>,
    /// 打开的目录在前，其后是附加的目录。
    folders: Vec<PathBuf>,
    /// 重连会废弃上一代请求和回调，即使文件夹的路径不变。
    connections: Vec<(inlay_backend::Target, u64)>,
}

impl RunScope {
    fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.subdir.iter().chain(&self.folders)
    }

    /// 子目录有配置文件（即使是空的）或识别到命令时，使用该目录的菜单。
    fn load(&self) -> (Vec<RunEntry>, Vec<String>) {
        let mut entries = Vec::new();
        let mut messages = Vec::new();
        for folder in self.paths() {
            let generation = ssh::generation(folder);
            if let Some(at) = inlay_backend::locate(folder)
                && !self
                    .connections
                    .iter()
                    .any(|(target, id)| *target == at.target && Some(*id) == generation)
            {
                continue;
            }
            let (mut list, problems) = load_run_configs(folder);
            // 配置文件优先；没有文件时列出识别到的命令。文件存在但为空时尊重用户的选择。
            let detected = list.is_empty()
                && problems.is_empty()
                && !inlay_backend::fs::exists(run_configs_path(folder));
            if detected {
                list = detected_run_configs(folder);
            }
            entries.extend(list.into_iter().map(|config| RunEntry {
                folder: folder.clone(),
                config,
                detected,
                generation,
                tests: None,
                step: None,
                setup: false,
            }));
            messages.extend(problems.iter().map(|problem| {
                let problem = problem.as_str();
                if Some(folder) == self.folders.first() {
                    t!("terminal-run-config-problem", problem = problem).to_owned()
                } else {
                    let folder = inlay_editor::display_name(folder);
                    t!(
                        "terminal-run-config-problem-in",
                        folder = folder,
                        problem = problem
                    )
                    .to_owned()
                }
            }));
            if Some(folder) == self.subdir.as_ref() && (!detected || !entries.is_empty()) {
                break;
            }
        }
        (entries, messages)
    }
}

/// 等辅助进程准备好、知道面板尺寸以后要启动的配置。
pub(super) struct RunStart {
    pub(super) entry: RunEntry,
    pub(super) launch: Launch,
    pub(super) env: Env,
    /// 写在输出之前的命令行。
    pub(super) banner: Vec<u8>,
    /// 标签上显示的名字（见 [`RunConfigs::label`]）。
    pub(super) label: String,
    /// 启动后替换的旧标签（编号）。
    pub(super) replaces: Option<u16>,
    pub(super) directory: PathBuf,
}

/// 运行命令行用的 shell 属于哪一类：决定启动参数和引号规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShellKind {
    Posix,
    PowerShell,
    Cmd,
    /// `wsl.exe`：命令在发行版内由用户的 shell 执行。
    Wsl,
}

/// 按程序名判断 shell 的类别，不认识的按 POSIX shell 处理。
fn shell_kind(program: &[u8]) -> ShellKind {
    let program = String::from_utf8_lossy(program).to_ascii_lowercase();
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
    match name.strip_suffix(".exe").unwrap_or(name) {
        "pwsh" | "powershell" => ShellKind::PowerShell,
        "cmd" => ShellKind::Cmd,
        "wsl" => ShellKind::Wsl,
        _ => ShellKind::Posix,
    }
}

/// 给参数加上 `kind` 对应的 shell 的引号，使它按原样传给程序。
fn quote(arg: &str, kind: ShellKind) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        return arg.to_owned();
    }
    match kind {
        ShellKind::Posix | ShellKind::Wsl => format!("'{}'", arg.replace('\'', r"'\''")),
        ShellKind::PowerShell => format!("'{}'", arg.replace('\'', "''")),
        ShellKind::Cmd => format!("\"{}\"", arg.replace('"', "\"\"")),
    }
}

/// 拼出交给 shell 的命令行：命令加上加了引号的参数。
fn command_line(config: &RunConfig, kind: ShellKind) -> String {
    let mut line = config.command.clone();
    for arg in &config.args {
        line.push(' ');
        line.push_str(&quote(arg, kind));
    }
    line
}

/// 返回启动方式 `launch` 使用的 shell 的类别。
fn launch_kind(launch: &Launch, windows: bool) -> ShellKind {
    match &launch.program {
        Some(program) => shell_kind(program),
        None if windows => ShellKind::PowerShell,
        None => ShellKind::Posix,
    }
}

/// 输出前显示命令行和完整工作目录，区分不同项目里的同名命令。
///
/// 这一行带 shell 集成的命令边界标记（OSC 133 `A`、`B`，行尾 `C`），与终端里输入的命令一样
/// 成为一个命令块：滚动时命令行吸顶，程序退出后由辅助进程写入结束标记和退出码。配置来自项目
/// 仓库，控制字符换成空格，不能借此改写终端的内容。
fn banner(command: &str, dir: &Path) -> Vec<u8> {
    let line = format!("▶ {command}  ({})", dir.display());
    let line: String = (line.chars())
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("\x1b]133;A\x07\x1b]133;B\x07\x1b[2m{line}\x1b[0m\r\n\x1b]133;C\x07").into_bytes()
}

/// 确认框、终端首行和实际启动使用同一工作目录。
fn run_directory(config: &RunConfig, folder: &Path) -> PathBuf {
    match config.cwd.as_deref() {
        None | Some(".") => folder.to_path_buf(),
        Some(cwd) => ssh::directory(folder, cwd).unwrap_or_else(|| folder.join(cwd)),
    }
}

fn local_launch(dir: &Path, shell: Option<&str>, windows: bool) -> Launch {
    let cwd = os_bytes(dir.as_os_str());
    // 默认 shell 是本机的命令：目录在 WSL 发行版中时命令在发行版内运行。
    let shell = shell.filter(|_| default_shell_applies(&cwd, windows));
    launch(shell, cwd, windows, Integration::Off)
}

/// 返回运行 `config` 的启动方式、完整的环境变量和终端首行；`env` 是继承的环境。
///
/// 命令由用户的 shell 执行，和在终端里输入一样可以使用别名、管道和配置文件设置的 `PATH`。环境变量
/// 不经 `wsl.exe` 传递，在发行版内的命令行中设置。
fn run_launch(
    config: &RunConfig,
    root: &Path,
    shell: Option<&str>,
    windows: bool,
    mut env: Env,
) -> (Launch, Env, Vec<u8>) {
    let dir = run_directory(config, root);
    let mut launch = local_launch(&dir, shell, windows);
    let kind = launch_kind(&launch, windows);
    let mut line = command_line(config, kind);
    let banner = banner(&line, &dir);
    let args: Vec<String> = match kind {
        ShellKind::Posix => vec!["-i".into(), "-c".into(), line],
        ShellKind::PowerShell => vec!["-NoLogo".into(), "-Command".into(), line],
        ShellKind::Cmd => vec!["/C".into(), line],
        ShellKind::Wsl => {
            for (key, value) in config.env.iter().rev() {
                line.insert_str(0, &format!("export {key}={}; ", quote(value, kind)));
            }
            let script = r#"exec "${SHELL:-/bin/sh}" -lic "$1""#;
            let args = ["--exec", "sh", "-c", script, "sh"];
            args.into_iter().map(str::to_owned).chain([line]).collect()
        }
    };
    launch.args.extend(args.into_iter().map(String::into_bytes));
    if kind != ShellKind::Wsl {
        for (key, value) in &config.env {
            env.retain(|(old, _)| {
                if windows {
                    !old.eq_ignore_ascii_case(key.as_bytes())
                } else {
                    old != key.as_bytes()
                }
            });
            env.push((key.clone().into_bytes(), value.clone().into_bytes()));
        }
    }
    (launch, env, banner)
}

/// 记录用户同意运行 `config` 时使用的键：同一个文件中的各配置分别记录。
///
/// 名字接在配置文件的路径后面，不用 `Path::join`：名字写成绝对路径时它会取代整个路径，键就
/// 成了别的目录的。
fn trust_key(root: &Path, config: &RunConfig) -> PathBuf {
    let mut key = run_configs_path(root).into_os_string();
    key.push(std::path::MAIN_SEPARATOR_STR);
    key.push(&config.name);
    PathBuf::from(key)
}

impl App {
    /// 在后台重新读取各目录的运行配置；终端模块关着或没有打开目录时清空。
    pub(in crate::app) fn reload_run_configs(&mut self) {
        self.reload_run_configs_then(|_| {});
    }

    /// 同 [`App::reload_run_configs`]，配置读好换上后在界面线程上调用 `after`；期间换了目录时
    /// 不调用。
    fn reload_run_configs_then(&mut self, after: impl FnOnce(&mut App) + 'static) {
        let scope = self.run_scope();
        if self.run.scope != scope {
            self.run.after.clear();
            self.run.list.clear();
            self.run.scope = scope.clone();
            if self.overlays.menu_button == Some(MenuButton::RunConfigs) {
                self.dismiss_popup();
            }
            self.request_redraw();
        }
        self.run.loads += 1;
        self.run.after.push(Box::new(after));
        let load = self.run.loads;
        if scope.folders.is_empty() {
            self.run_configs_loaded(Vec::new(), Vec::new());
            return;
        }
        let sender = self.run.results.sender();
        self.spawn_then(UserEvent::RunConfigsLoaded, move || {
            let (list, problems) = scope.load();
            let _ = sender.send(Loaded {
                load,
                list,
                problems,
            });
        });
    }

    /// 运行标签沿用命令的来源目录，避免切到输出时丢掉停止和重新运行的入口。
    /// shell 上报的目录来自终端输出，只在工作区内查找，不接受带 `..` 的路径。
    fn run_subdir(&self) -> Option<PathBuf> {
        let ws = self.editor.workspace.as_ref()?;
        let tab = self.terminal.tab()?;
        if !self.terminal_enabled() {
            return None;
        }
        let path = match &tab.run {
            Some(entry) => entry.folder.clone(),
            None => bytes_path(&tab.cwd),
        };
        let path = ws.links().logical(&path).unwrap_or(path);
        let folder = ws.folder_of(&path)?;
        let relative = path.strip_prefix(folder).ok()?;
        let safe = relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        (safe && path != folder).then_some(path)
    }

    fn run_scope(&self) -> RunScope {
        let Some(ws) = self
            .editor
            .workspace
            .as_ref()
            .filter(|_| self.terminal_enabled())
        else {
            return RunScope::default();
        };
        RunScope {
            subdir: self.run_subdir(),
            folders: ws.folders().map(Path::to_path_buf).collect(),
            connections: ws
                .folders()
                .filter(|_| self.remote_enabled())
                .filter_map(|path| {
                    Some((inlay_backend::locate(path)?.target, ssh::generation(path)?))
                })
                .collect(),
        }
    }

    /// 切换终端或 shell 报告工作目录时调用。临时换入后台栏处理消息不算切换。
    pub(super) fn sync_run_directory(&mut self) {
        self.check_interrupt_target();
        if !self.terminal.borrowed && self.run.scope.subdir != self.run_subdir() {
            self.reload_run_configs();
        }
    }

    /// 收取后台读好的运行配置：只采用最后一次读取的，期间换了目录的丢弃。
    pub(in crate::app) fn poll_run_configs(&mut self) {
        self.poll_services();
        while let Ok((folder, generation, result)) = self.run.edits.try_recv() {
            if self.remote_enabled()
                && self.run_scope().paths().any(|path| *path == folder)
                && ssh::generation(&folder) == Some(generation)
            {
                self.open_config_result(folder, result);
            }
        }
        while let Ok(loaded) = self.run.results.try_recv() {
            if loaded.load != self.run.loads {
                continue;
            }
            if self.run_scope() == self.run.scope {
                self.run_configs_loaded(loaded.list, loaded.problems);
            } else {
                self.run.after.clear();
            }
        }
    }

    /// 换上读好的运行配置，报告其中新出现的问题，再做等着它的事。
    fn run_configs_loaded(&mut self, list: Vec<RunEntry>, problems: Vec<String>) {
        let changed = self.run.list != list;
        self.run.list = list;
        if self.run.problems != problems {
            if let Some(problem) = problems.first() {
                self.notify(NoticeKind::Error, problem.clone());
            }
            self.run.problems = problems;
        }
        if changed {
            self.relayout();
            self.request_redraw();
        }
        for after in std::mem::take(&mut self.run.after) {
            after(self);
        }
    }

    /// 打开另一个目录时恢复现场中选中的配置（`run` 是名字，`folder` 是所属目录）。
    pub(in crate::app) fn switch_run_configs(
        &mut self,
        run: Option<String>,
        folder: Option<PathBuf>,
    ) {
        let root = self.editor.root().map(Path::to_path_buf);
        self.run.selected = run
            .zip(folder.or(root))
            .map(|(name, folder)| (folder, name))
            .into_iter()
            .collect();
        self.run.interrupted = None;
        self.run.problems.clear();
        self.run.list.clear();
        self.run.after.clear();
        if let Some(path) = self.run.setup_path.take()
            && self
                .editor
                .root()
                .is_some_and(|p| inlay_editor::same_folder(p, &path))
            && self.terminal_enabled()
        {
            self.setup_worktree(true);
        } else {
            self.reload_run_configs();
        }
    }

    /// 窗口建好时读取运行配置和上次选中的配置：启动时恢复的目录不经过 `open_folder_now`。
    pub(in crate::app) fn load_run_configs_for_window(&mut self) {
        let session = self.current_session();
        let run = session.map(|s| (s.run.clone(), s.run_folder.clone()));
        let (run, folder) = run.unwrap_or_default();
        self.switch_run_configs(run, folder);
    }

    /// 返回现场中记下的选中的配置：名字，和不在打开的目录中时所属的目录（在打开的目录中时只记
    /// 名字，与只有一个目录时相同）。
    pub(in crate::app) fn session_run(&self) -> (Option<String>, Option<PathBuf>) {
        let Some((folder, name)) = self.run.selected.last().cloned() else {
            return (None, None);
        };
        let root = self.editor.root();
        (
            Some(name),
            (root != Some(folder.as_path())).then_some(folder),
        )
    }

    /// 一批文件变化里有某个目录的运行配置文件时重新读取。
    pub(in crate::app) fn run_configs_changed(&mut self, rescan: bool, paths: &[PathBuf]) {
        let affected = |path: &PathBuf| {
            self.run.scope.paths().any(|folder| {
                *path == run_configs_path(folder) || affects_detected_configs(folder, path)
            })
        };
        if rescan || paths.iter().any(affected) {
            self.reload_run_configs();
        }
    }

    /// 返回配置所在栏及终端编号。分屏时任务可能已经不在前台。
    fn running_config(&self, entry: &RunEntry) -> Option<(usize, u16)> {
        if self.terminal.crashed {
            return None;
        }
        self.terminal.run_pane(entry, true)
    }

    /// 当前选中的配置是否正在运行。
    pub(crate) fn run_config_running(&self) -> bool {
        self.run
            .current()
            .is_some_and(|entry| self.config_running(entry))
    }

    /// 运行当前选中的配置，已在运行时结束后重新运行；还没有配置时打开配置文件。
    pub(in crate::app) fn run_current_config(&mut self) {
        // 刷新期间子项目的命令消失时，不能误运行回退菜单中的另一条命令。
        let tab = self.terminal.tab().map(|tab| tab.id);
        let target = self
            .run
            .current()
            .map(|entry| (entry.folder.clone(), entry.config.name.clone()));
        self.reload_run_configs_then(move |app| {
            if app.terminal.tab().map(|tab| tab.id) != tab {
                return;
            }
            if let Some((folder, name)) = target
                && !app
                    .run
                    .current()
                    .is_some_and(|entry| entry.same(&folder, &name))
            {
                return;
            }
            app.run_loaded_config();
        });
    }

    /// 运行刚读好的配置里当前选中的一个：第一次运行或内容变了时先询问。
    fn run_loaded_config(&mut self) {
        let Some(entry) = self.run.current().cloned() else {
            self.edit_run_configs();
            return;
        };
        self.confirm_config(entry);
    }

    /// 远端执行每次确认，项目任务组一次展示完整的命令、环境变量与工作目录。
    pub(super) fn confirm_config(&mut self, entry: RunEntry) {
        let setup = entry.setup;
        if !self.can_launch_config(&entry) {
            return;
        }
        let config = &entry.config;
        let key = trust_key(&entry.folder, config);
        let trusted =
            entry.generation.is_none() && self.state.command_approved(&key, &config.approval());
        // 没有窗口（测试）时无法询问，也不会有用户的操作触发运行。
        if trusted && !setup || self.window.handle.is_none() {
            self.run_in_shell(entry);
            return;
        }
        let label = self.run.label(&entry);
        let message = t!("terminal-run-confirm", name = label);
        let mut detail = if entry.detected {
            t!("terminal-run-confirm-detected").to_owned()
        } else {
            t!("terminal-run-confirm-detail").to_owned()
        };
        if let Some(at) = inlay_backend::locate(&entry.folder) {
            detail.push_str("\n\n");
            detail.push_str(&t!("terminal-run-host", host = at.target.as_str()));
        }
        let mut described = std::collections::HashSet::new();
        let mut describe = |config: &RunConfig, step: Option<usize>| {
            detail.push_str("\n\n");
            if let Some(index) = step {
                detail.push_str(&t!(
                    "terminal-run-step",
                    step = index + 1,
                    name = config.name.as_str()
                ));
                // 同一文件中的命令名唯一，重复阶段仍显示其序号及名称。
                if !described.insert(std::ptr::from_ref(config)) {
                    return;
                }
                detail.push('\n');
            }
            let dir = run_directory(config, &entry.folder);
            let kind = if entry.generation.is_some() {
                ssh::kind(&entry.folder)
            } else {
                let shell = self.config.terminal_shell.as_deref();
                launch_kind(&local_launch(&dir, shell, cfg!(windows)), cfg!(windows))
            };
            let command = command_line(config, kind);
            detail.push_str(&t!("terminal-run-confirm-command", command = command));
            let cwd = inlay_backend::native_lossy(&dir);
            detail.push('\n');
            detail.push_str(&t!("terminal-run-confirm-cwd", cwd = cwd.as_ref()));
            if let Some((port, timeout)) = config.ready
                && step.is_some()
            {
                detail.push('\n');
                detail.push_str(&t!(
                    "terminal-service-ready",
                    port = port.to_string(),
                    timeout = timeout.to_string()
                ));
            }
            for (key, value) in &config.env {
                detail.push('\n');
                let variable = format!("{key}={value}");
                detail.push_str(&t!("terminal-run-confirm-env", variable = variable));
            }
        };
        if config.steps.is_empty() {
            describe(config, None);
        } else {
            for (i, stage) in config.steps.iter().enumerate() {
                for command in stage {
                    describe(command, Some(i));
                }
            }
        }
        let buttons = vec![
            AlertButton::new(t!("terminal-run-confirm-action")),
            AlertButton::cancel(t!("common-cancel")),
        ];
        let tab = self.terminal.tab().map(|tab| tab.id);
        self.show_alert(&message, &detail, buttons, None, move |index, _| {
            if index != 0 {
                return None;
            }
            if setup {
                let task = entry.clone();
                return Some(UserEvent::Completed(crate::app::Completion(Box::new(
                    move |app| {
                        if app.editor.root() == Some(task.folder.as_path())
                            && app.can_launch_config(&task)
                        {
                            app.start_run(task);
                        }
                    },
                ))));
            }
            Some(UserEvent::RunApproved(Box::new(entry.clone()), tab))
        });
    }

    /// 本机命令记住确认时的配置，远端不保留上一次同意的内容。
    pub(crate) fn approved_run(&mut self, entry: RunEntry) {
        if !self.can_launch_config(&entry)
            || !self.run.scope.paths().any(|path| *path == entry.folder)
        {
            return;
        }
        if entry.generation.is_none() {
            let key = trust_key(&entry.folder, &entry.config);
            let approval = entry.config.approval();
            self.update_state(move |state| state.approve_command_only(&key, &approval));
        }
        self.run_in_shell(entry);
    }

    /// 启动 `entry`：还在运行时先停止，退出后再启动；已退出的标签被新标签替换。
    pub(in crate::app) fn start_run(&mut self, entry: RunEntry) {
        if !self.can_launch_config(&entry) {
            return;
        }
        if !entry.config.steps.is_empty() {
            self.start_workflow(entry);
            return;
        }
        // 辅助进程退出了：先恢复其他标签，运行配置的旧标签随之消失。
        if self.terminal.crashed {
            self.restart_terminal_tab();
        }
        // 这个配置的标签在别的栏里：改用那一栏，在原来的标签里重新运行。
        if let Some((at, id)) = self.running_config(&entry) {
            self.focus_terminal_group(at);
            let t = &mut self.terminal;
            let Some(index) = t.index_of(id) else { return };
            t.active = index;
            let Some(tab) = t.by_id(id) else { return };
            tab.rerun = true;
            // 退出后按这一次的配置启动：配置文件在运行期间可能已修改。
            tab.run = Some(entry);
            if let Some(client) = &t.client {
                client.send(&ToHelper::Stop { tab: id });
            }
            self.drop_other_tab_state();
            self.reveal_run_panel();
            return;
        }
        let old = self.terminal.run_pane(&entry, false);
        if let Some((at, _)) = old {
            self.focus_terminal_group(at);
        }
        if let Some(start) = self.prepare_run(entry, old.map(|(_, id)| id)) {
            self.terminal
                .run_queue
                .retain(|item| !item.entry.same_task(&start.entry));
            self.terminal.run_queue.push(start);
            self.reveal_run_panel();
        }
    }

    fn can_launch_config(&mut self, entry: &RunEntry) -> bool {
        if !self.terminal_enabled() {
            return false;
        }
        let remote = inlay_backend::is_remote(&entry.folder);
        if !entry.connected()
            || remote && !self.remote_enabled()
            || remote != inlay_backend::is_remote(&run_directory(&entry.config, &entry.folder))
        {
            self.notify(NoticeKind::Warning, t!("terminal-run-remote"));
            return false;
        }
        true
    }

    fn prepare_run(&mut self, entry: RunEntry, replaces: Option<u16>) -> Option<RunStart> {
        if !self.can_launch_config(&entry) {
            return None;
        }
        let prompt = self.config.terminal_prompt != Some(false);
        let env = environment(prompt, &super::python::TermPython::Found);
        let shell = self.config.terminal_shell.as_deref();
        let config = &entry.config;
        let directory = run_directory(config, &entry.folder);
        let (launch, env, banner) = if inlay_backend::is_remote(&entry.folder) {
            let Some(launch) = ssh::launch(config, &directory, env) else {
                self.notify(NoticeKind::Warning, t!("terminal-run-remote"));
                return None;
            };
            launch
        } else {
            run_launch(config, &entry.folder, shell, cfg!(windows), env)
        };
        let label = match &entry.step {
            Some((name, index)) => format!("{name} · {} · {}", index + 1, config.name),
            None => self.run.label(&entry),
        };
        Some(RunStart {
            entry,
            launch,
            env,
            banner,
            label,
            replaces,
            directory,
        })
    }

    /// 显示终端面板并启动辅助进程。焦点留在原处，不打断正在进行的编辑。
    fn reveal_run_panel(&mut self) {
        self.ensure_terminal_panel_group();
        self.reveal_terminal_dock(super::Dock::Primary);
        self.set_terminal_open(true);
        self.hide_aux_tab(super::Dock::Primary);
        if self.terminal.height <= 0.0 {
            self.terminal.height = super::DEFAULT_HEIGHT;
        }
        self.start_terminal();
        self.terminal_activated();
        self.relayout();
        self.request_redraw();
    }

    /// 停止当前选中的配置，标签保留。
    pub(in crate::app) fn stop_current_config(&mut self) {
        if let Some(i) = self
            .run
            .current()
            .and_then(|entry| self.workflow_index(entry))
        {
            self.stop_workflow(i, None);
            return;
        }
        if self
            .run
            .current()
            .is_some_and(|entry| self.shell_running(entry))
        {
            if let Some(tab) = self.terminal.tab_mut()
                && let Some(run) = &mut tab.shell_run
            {
                run.stopped = true;
            }
            self.terminal_input(vec![3]);
            return;
        }
        let Some(entry) = self.run.current() else {
            return;
        };
        self.terminal
            .run_queue
            .retain(|start| !start.entry.same_task(entry));
        let Some((at, id)) = self.running_config(entry) else {
            self.request_redraw();
            return;
        };
        self.stop_run_pane(at, id);
    }

    fn stop_run_pane(&mut self, at: usize, id: u16) {
        self.with_terminal_group(at, |app| {
            let t = &mut app.terminal;
            let Some(tab) = t.by_id(id) else { return };
            tab.rerun = false;
            tab.stopped = true;
            if let Some(client) = &t.client {
                client.send(&ToHelper::Stop { tab: id });
            }
        });
    }

    /// 按下运行配置的按钮。
    pub(crate) fn press_run_button(&mut self, button: RunButton) {
        match button {
            RunButton::Menu => self.reload_run_configs_then(|app| {
                let hit = HeaderHit::Run(RunButton::Menu);
                let menu = app.hits.terminal.iter().find(|(_, h)| *h == hit);
                let Some(&(menu, _)) = menu else {
                    return;
                };
                let at = menu_below(menu);
                app.open_button_menu(MenuButton::RunConfigs, MenuTarget::RunConfigs, at);
            }),
            RunButton::Start => self.run_current_config(),
            RunButton::Stop => self.stop_current_config(),
        }
    }

    /// 选中第 `index` 个配置。
    pub(in crate::app) fn select_run_config(&mut self, index: usize) {
        if let Some(entry) = self.run.list.get(index) {
            self.run
                .selected
                .retain(|(folder, _)| *folder != entry.folder);
            self.run
                .selected
                .push((entry.folder.clone(), entry.config.name.clone()));
            self.remember_session();
        }
    }

    /// 打开当前配置所属目录（没有配置时是打开的目录）的运行配置文件，不存在时先用示例新建：这是
    /// 唯一往项目里写文件的地方，由用户的操作触发。
    pub(in crate::app) fn edit_run_configs(&mut self) {
        let current = self.run.current().map(|entry| entry.folder.clone());
        let Some(folder) = current.or_else(|| self.run.scope.paths().next().cloned()) else {
            return;
        };
        if inlay_backend::is_remote(&folder) {
            let Some(generation) = ssh::generation(&folder).filter(|_| self.remote_enabled())
            else {
                self.notify(NoticeKind::Warning, t!("terminal-run-remote"));
                return;
            };
            let sender = self.run.edits.sender();
            self.spawn_ordered_then(UserEvent::RunConfigsLoaded, move || {
                let result = inlay_config::create_remote_run_configs(&folder, generation);
                let _ = sender.send((folder, generation, result));
            });
        } else {
            let result = create_run_configs(&folder);
            self.open_config_result(folder, result);
        }
    }

    fn open_config_result(&mut self, folder: PathBuf, result: std::io::Result<bool>) {
        match result {
            Ok(created) => {
                self.open_path(&run_configs_path(&folder));
                // 刚生成的命令来自 Inlay，文件也已打开在用户面前。
                self.reload_run_configs_then(move |app| {
                    if created {
                        app.trust_run_configs(&folder);
                    }
                });
            }
            Err(error) => {
                self.notify(
                    NoticeKind::Error,
                    t!("terminal-run-create-failed", error = error.to_string()),
                );
            }
        }
    }

    /// 保存了文档 `id`：是某个目录的运行配置文件时重新读取，并视为用户已经看过其中的命令，运行时
    /// 不再询问。
    pub(in crate::app) fn run_file_saved(&mut self, id: inlay_editor::DocumentId) {
        let doc = self.editor.document(id).and_then(|doc| doc.path.as_ref());
        let folder = self
            .run
            .scope
            .paths()
            .find(|folder| doc.is_some_and(|doc| *doc == run_configs_path(folder)))
            .cloned();
        if let Some(folder) = folder {
            self.reload_run_configs_then(move |app| app.trust_run_configs(&folder));
        }
    }

    /// 记下目录 `folder` 的配置文件中所有配置的内容，运行时不再询问。
    fn trust_run_configs(&mut self, folder: &Path) {
        if inlay_backend::is_remote(folder) {
            return;
        }
        let trusted: Vec<(PathBuf, String)> = (self.run.list.iter())
            .filter(|entry| entry.folder == folder && entry.config.steps.is_empty())
            .map(|entry| (trust_key(folder, &entry.config), entry.config.approval()))
            .collect();
        self.update_state(move |state| {
            for (key, approval) in &trusted {
                state.approve_command_only(key, approval);
            }
        });
    }

    /// 配置 `entry` 的程序是否正在运行。
    pub(in crate::app) fn config_running(&self, entry: &RunEntry) -> bool {
        self.workflow_index(entry).is_some()
            || self.shell_running(entry)
            || self.running_config(entry).is_some()
            || self
                .terminal
                .run_queue
                .iter()
                .any(|item| item.entry.same_task(entry))
    }

    /// 编号是 `id` 的运行配置标签的程序退出了：不在眼前时用标签上的小点提醒，失败时再提示一声。
    pub(super) fn run_tab_exited(&mut self, id: u16, code: i32) {
        let t = &mut self.terminal;
        let seen = t.group_shown(t.group_at) && t.index_of(id) == Some(t.active);
        let Some(tab) = t.by_id(id).filter(|tab| !tab.stopped && !seen) else {
            return;
        };
        if tab.run.is_none() {
            return;
        }
        let name = tab.name.clone();
        tab.unseen = Some(code != 0);
        if code != 0 {
            self.notify(
                NoticeKind::Error,
                t!("terminal-run-failed", name = name.as_str(), code = code),
            );
        }
    }
}

impl TerminalPanel {
    /// 后台栏、编辑器内的终端也可启动服务，不能只检查当前栏。
    fn pane_by_id(&self, id: u16) -> Option<&TermTab> {
        self.all_tabs()
            .flat_map(TermTab::panes)
            .find(|tab| tab.id == id)
    }

    fn run_pane(&self, entry: &RunEntry, running: bool) -> Option<(usize, u16)> {
        (0..self.group_count()).find_map(|at| {
            let pane = self
                .group_tabs(at)
                .iter()
                .flat_map(TermTab::panes)
                .find(|pane| {
                    matches!(pane.ended, Some(TabEnd::Exited(_))) != running
                        && pane.run.as_ref().is_some_and(|r| r.same_task(entry))
                })?;
            Some((at, pane.id))
        })
    }

    /// 重跑只替换对应的终端，保留同一标签内的其他分屏和各自的宽度。
    pub(super) fn place_run_tab(
        &mut self,
        group: usize,
        mut tab: TermTab,
        old: Option<u16>,
    ) -> Option<u16> {
        if let Some(old) = old
            && let Some(at) = self.group_of(old)
        {
            let (tabs, active) = match self.groups.get_mut(at) {
                Some(group) if at != self.group_at => (&mut group.tabs, &mut group.active),
                _ => (&mut self.tabs, &mut self.active),
            };
            if let Some(index) = tabs.iter().position(|t| t.panes().any(|p| p.id == old)) {
                let (mut panes, _) = super::take_group(tabs, index);
                let pos = panes
                    .iter()
                    .position(|p| p.id == old)
                    .expect("已找到旧终端");
                tab.share = panes[pos].share;
                panes[pos] = tab;
                super::put_group(tabs, index, panes, pos);
                *active = index;
                return Some(old);
            }
        }
        self.place_tab(group, tab, None);
        None
    }
}

#[cfg(all(test, unix))]
impl super::TerminalPanel {
    /// 测试用：等着启动的配置数量。
    pub(crate) fn run_waiting(&self) -> usize {
        self.run_queue.len()
    }
}

mod script;
mod services;
mod setup;
mod ssh;
mod workflow;
pub(super) use workflow::Workflow;
mod shell;
pub(crate) use shell::RunChoice;
pub(super) use shell::ShellRun;

#[cfg(test)]
mod tests;
