//! 工作树（`git worktree`）：同一个仓库在几个目录里各签出一个分支。
//!
//! 列出工作树、算出新建工作树的目录、把被忽略的文件复制到新工作树，并在移除之前检查里面
//! 未提交的改动。主要类型是 [`Worktree`] 与 [`WorktreeCheck`]。

use ignore::gitignore::GitignoreBuilder;

use super::*;

/// 仓库的一个工作树及其签出状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// 工作树的目录；能解析时是解析过符号链接的真实路径，与打开目录时记下的路径相同。
    pub path: PathBuf,
    /// 签出的分支或游离的提交；裸仓库的主工作树没有签出，为 `None`。
    pub head: Option<Head>,
    /// `HEAD` 指向的提交的完整提交号；裸仓库、还没有提交的分支为 `None`。
    pub oid: Option<String>,
    /// 是否被锁定（`git worktree lock`）：不会被移除、移动、清理。
    pub locked: bool,
    /// 目录是否已经不存在，`git worktree prune` 会清掉这条记录。
    pub prunable: bool,
}

impl Worktree {
    /// 签出的分支名；游离的 `HEAD`、裸仓库时返回 `None`。
    pub fn branch(&self) -> Option<&str> {
        match &self.head {
            Some(Head::Branch(name)) => Some(name),
            _ => None,
        }
    }
}

/// 移除工作树之前的检查结果（[`Git::check_worktree`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorktreeCheck {
    /// 修改过（含已暂存）的文件数。
    pub changed: usize,
    /// 未跟踪的文件数，不含被忽略的文件。
    pub untracked: usize,
    /// 签出的分支能否用 `git branch -d` 删除：有上游时看是否已合并到上游，没有上游时看是否已
    /// 合并到当前仓库的 `HEAD`。
    pub merged: bool,
    /// 游离的 `HEAD` 上不在任何分支、标签、远程分支上的提交数。
    ///
    /// 移除工作树时连同它的引用日志一起清掉，这些提交将无法找回。
    pub unreachable: usize,
}

/// 返回仓库的名字：主工作树的目录名，裸仓库去掉 `.git` 后缀（`inlay.git` → `inlay`）。
pub fn repo_name(main: &Path) -> String {
    let name = crate::display_name(main);
    name.strip_suffix(".git").unwrap_or(&name).to_owned()
}

/// 返回新建工作树的目录：`folder` 下的 `<仓库名>/<分支名>`；没有 `folder` 时放在主工作树
/// `main` 旁边的 `<仓库名>.worktrees/<分支名>`，同名目录已存在时加后缀。
///
/// `main` 是子模块时按最外层的仓库算（[`worktree_anchor`]），目录名前面加上子模块的相对路径
/// （`app.worktrees/libs-core-feat`）。`folder` 对应配置项 `git.worktreeRoot`，开头的 `~/` 展开为
/// `home`（`main` 所在系统中用户的主目录，[`crate::wsl::home_dir`]），相对路径相对于 `main`。
pub fn worktree_dir(
    main: &Path,
    folder: Option<&str>,
    home: Option<&Path>,
    branch: &str,
) -> PathBuf {
    let anchor = worktree_anchor(main);
    let inner = main.strip_prefix(&anchor).unwrap_or(Path::new(""));
    let mut name: Vec<String> = (inner.components())
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    name.push(branch.to_owned());
    unique_dir(&worktree_parent(&anchor, folder, home), &name.join("-"))
}

/// 返回新建工作树放在哪个仓库旁边：主工作树 `main`；它是子模块（Git 目录在外层仓库的 `.git`
/// 里）时是最外层的那个仓库，新工作树不放进其他仓库的工作目录里。
pub fn worktree_anchor(main: &Path) -> PathBuf {
    let real = |p: PathBuf| inlay_config::files::canonicalize(&p).unwrap_or(p);
    let mut anchor = main.to_path_buf();
    while let Some(outer) = anchor.parent().and_then(find_root) {
        let own = git_common_dir(&anchor).map(real);
        let store = real(outer.join(".git"));
        if !own.is_some_and(|dir| dir.starts_with(&store)) {
            break;
        }
        anchor = outer;
    }
    anchor
}

/// 返回新建工作树所在的上层目录：`folder` 下的 `<仓库名>`；没有 `folder` 时是主工作树
/// `main` 旁边的 `<仓库名>.worktrees`。
///
/// 以下情况同样使用 `main` 旁边的目录：
///
/// - `folder` 以 `~/` 开头，而 `home` 未知；
/// - `folder` 与 `main` 不在同一系统中（[`crate::wsl::same_system`]）。
pub fn worktree_parent(main: &Path, folder: Option<&str>, home: Option<&Path>) -> PathBuf {
    let repo = repo_name(main);
    let configured = folder.and_then(|folder| match folder.strip_prefix("~/") {
        Some(rest) => home.map(|home| home.join(rest)),
        None => Some(main.join(folder)),
    });
    match configured.filter(|dir| crate::wsl::same_system(main, dir)) {
        Some(dir) => dir.join(repo),
        None => main
            .parent()
            .unwrap_or(main)
            .join(format!("{repo}.worktrees")),
    }
}

/// 返回 `parent` 下给分支 `branch` 用的目录：分支名里的 `/` 换成 `-`，同名的文件或目录已存在时
/// 依次加 `-2`、`-3` 等后缀。
pub fn unique_dir(parent: &Path, branch: &str) -> PathBuf {
    let name = branch.replace('/', "-");
    let mut dir = parent.join(&name);
    let mut n = 2;
    while inlay_backend::fs::symlink_metadata(&dir).is_ok() {
        dir = parent.join(format!("{name}-{n}"));
        n += 1;
    }
    dir
}

/// 对已登记的附属工作树执行的操作。
pub enum WorktreeEdit {
    /// 设置锁定状态。
    Lock(bool),
    /// 移动到尚不存在的路径。
    Move(PathBuf),
    /// 重新关联外部移动后的目录。
    Repair(PathBuf),
}

impl Git {
    /// 再读一次登记状态，避免菜单或路径输入期间工作树被移动、锁定或清理。
    ///
    /// # Errors
    /// 登记状态已变化、目标路径不符合操作要求或 Git 执行失败时返回错误。
    pub fn edit_worktree(
        &self,
        root: &Path,
        source: &Path,
        edit: WorktreeEdit,
    ) -> Result<String, String> {
        use inlay_backend::fs;
        use inlay_i18n::t;
        let cancel = Cancel::default();
        let trees = self.worktrees(root, &cancel)?;
        let stale = || t!("git-worktree-stale").to_owned();
        let tree = trees
            .iter()
            .skip(1)
            .find(|w| w.path == source)
            .ok_or_else(stale)?;
        let from = host::arg(root, source);
        match edit {
            WorktreeEdit::Lock(lock) if tree.locked != lock && !tree.prunable => self.operate(
                root,
                &[
                    "worktree",
                    if lock { "lock" } else { "unlock" },
                    "--",
                    &from,
                ],
            ),
            WorktreeEdit::Move(dest) if !tree.locked && !tree.prunable && source != root => {
                // Git 对已存在的目录会追加原目录名，和输入条显示的目标不符。
                match fs::symlink_metadata(&dest) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.to_string()),
                    Ok(_) => return Err(t!("git-worktree-destination-exists").to_owned()),
                }
                self.operate(
                    root,
                    &["worktree", "move", "--", &from, &host::arg(root, &dest)],
                )
            }
            WorktreeEdit::Repair(dest) if tree.prunable && !tree.locked => {
                // 核对双向链接：新目录指向本仓库的登记项，该项仍指向所选旧路径。
                let invalid = || t!("git-worktree-wrong-folder").to_owned();
                let real = |p: PathBuf| inlay_config::files::canonicalize(p).map_err(|_| invalid());
                let records = real(self.common_dir(root, &cancel)?.join("worktrees"))?;
                let dir = real(git_dir(&dest).ok_or_else(invalid)?)?;
                if dir.parent() != Some(records.as_path()) {
                    return Err(invalid());
                }
                let previous = fs::read_to_string(dir.join("gitdir")).map_err(|_| invalid())?;
                if host::resolve(&dir, previous.trim()) != source.join(".git") {
                    return Err(invalid());
                }
                self.operate(root, &["worktree", "repair", "--", &host::arg(root, &dest)])
            }
            _ => Err(stale()),
        }
    }

    /// 返回仓库 `root` 的所有工作树，主工作树在最前面。
    ///
    /// 只有一个工作树时（共用的 `git` 目录里没有 `worktrees/`，绝大多数仓库都是这样）不运行
    /// `git`，返回空列表，调用方按只有主工作树处理。
    ///
    /// `git` 2.36 以前不支持 `-z`，此时改用以换行分隔的输出；路径中含换行时该格式无法解析。
    ///
    /// # Errors
    ///
    /// `git` 运行失败时返回原因。
    pub fn worktrees(&self, root: &Path, cancel: &Cancel) -> Result<Vec<Worktree>, String> {
        if !git_common_dir(root).is_some_and(|d| inlay_backend::fs::is_dir(d.join("worktrees"))) {
            return Ok(Vec::new());
        }
        let mut command = self.command(root);
        command
            .args(["worktree", "list", "--porcelain", "-z"])
            .stderr(Stdio::piped());
        let output = process::run(&mut command, Vec::new(), STATUS_TIMEOUT, cancel)
            .map_err(|e| describe(&e))?;
        let mut worktrees = match output.status.code() {
            Some(0) => parse_worktrees(&output.stdout, b'\0'),
            // `git` 遇到不支持的选项时按用法错误退出，退出码为 129。
            Some(129) => {
                let mut command = self.command(root);
                command.args(["worktree", "list", "--porcelain"]);
                parse_worktrees(&self.run(&mut command, STATUS_TIMEOUT, cancel)?, b'\n')
            }
            _ => return Err(failure(&output.stderr)),
        };
        // `git` 给出的路径写法不一（`/tmp` 和 `/private/tmp`）：先统一解开符号链接，再尽量换回
        // `root` 的写法（见 [`crate::respell`]），与打开时记下的路径（可能经过符号链接）对应。
        for worktree in &mut worktrees {
            worktree.path = crate::host::resolve(root, &worktree.path.to_string_lossy());
            if let Ok(real) = inlay_config::files::canonicalize(&worktree.path) {
                worktree.path = real;
            }
        }
        self.main_checkout(root, &mut worktrees, cancel);
        if let Ok(real) = inlay_config::files::canonicalize(root)
            && real != root
        {
            for worktree in &mut worktrees {
                if let Some(path) = crate::respell(&worktree.path, root, &real) {
                    worktree.path = path;
                }
            }
        }
        Ok(worktrees)
    }

    /// 子模块的主工作树 `git` 写成它的 Git 目录（工作目录记在 `core.worktree`）：换成工作目录。
    fn main_checkout(&self, root: &Path, worktrees: &mut [Worktree], cancel: &Cancel) {
        let common = git_common_dir(root).and_then(|d| inlay_config::files::canonicalize(d).ok());
        let Some(main) = (worktrees.first_mut())
            .filter(|w| w.head.is_some() && common.as_ref() == Some(&w.path))
        else {
            return;
        };
        let mut command = self.command(&main.path);
        command.args(["rev-parse", "--show-toplevel"]);
        let Ok(top) = self.run(&mut command, STATUS_TIMEOUT, cancel) else {
            return;
        };
        let top = crate::host::resolve(root, String::from_utf8_lossy(&top).trim());
        main.path = inlay_config::files::canonicalize(&top).unwrap_or(top);
    }

    /// 把仓库 `from` 里被忽略、匹配 `globs` 的文件复制到新建的工作树 `to` 的同一位置。
    ///
    /// 返回复制的文件数，`to` 里已经有的不覆盖。目录规则应用到后代，排除规则优先。
    /// WSL 发行版中的仓库在发行版内复制，以保留可执行位和符号链接。
    ///
    /// # Errors
    ///
    /// glob 有误、`git` 运行失败或复制失败时返回原因；失败之前已复制的文件保留。
    pub fn copy_ignored(
        &self,
        from: &Path,
        to: &Path,
        globs: &[String],
        cancel: &Cancel,
    ) -> Result<usize, String> {
        if globs.is_empty() {
            return Ok(0);
        }
        let host = |p: &Path| inlay_backend::locate(p).map(|at| at.target);
        if host(from) != host(to)
            || !inlay_backend::fs::symlink_metadata(to).is_ok_and(|m| m.is_dir())
        {
            return Err(inlay_i18n::t!("git-worktree-wrong-folder").to_owned());
        }
        // 使用 Gitignore 的三态匹配结果，区分没有匹配（继承父目录）与显式排除。
        let mut builder = GitignoreBuilder::new(from);
        builder.allow_unclosed_class(false);
        let (include, exclude): (Vec<_>, _) = globs.iter().partition(|g| !g.starts_with('!'));
        for glob in include.into_iter().chain(exclude) {
            builder.add_line(None, glob).map_err(|e| {
                let (glob, error) = (glob.as_str(), e.to_string());
                inlay_i18n::t!("git-worktree-copy-invalid-glob", glob = glob, error = error)
            })?;
        }
        let globs = builder.build().map_err(|e| e.to_string())?;
        let mut command = self.command(from);
        command.args([
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
        ]);
        // 按文件枚举，不能对命中的目录直接递归复制，否则会带走被排除的密钥或嵌套仓库。
        let stdout = self.run(&mut command, STATUS_TIMEOUT, cancel)?;
        let failed = |path: &str, error: String| {
            inlay_i18n::t!("git-worktree-copy-failed", path = path, error = error)
        };
        let mut entries = Vec::new();
        'files: for entry in stdout.split(|&b| b == 0).filter(|e| !e.is_empty()) {
            let Ok(relative) = std::str::from_utf8(entry) else {
                // 有损替换可能误指另一个文件。
                continue;
            };
            if relative.ends_with('/')
                || (cfg!(windows) && relative.contains('\\'))
                || Path::new(relative).components().any(|component| {
                    !matches!(component, std::path::Component::Normal(_))
                        || component.as_os_str().eq_ignore_ascii_case(".git")
                })
            {
                continue;
            }
            let source = from.join(relative);
            let mut selected = false;
            for path in source.ancestors().take_while(|&p| p != from) {
                // 新工作树在被忽略的子目录内时，整个子目录都不复制。
                if to.starts_with(path) {
                    continue 'files;
                }
                let rule = globs.matched(path, path != source);
                // 复制规则的方向与 .gitignore 相反，普通规则选中，! 排除。
                if rule.is_whitelist() {
                    continue 'files;
                }
                selected |= rule.is_ignore();
            }
            if !selected {
                continue;
            }
            // 新分支可能把目录签出为指向工作树外的链接。源路径也不能穿过链接。
            for root in [from, to] {
                let mut parent = root.to_owned();
                if let Some(path) = Path::new(relative).parent() {
                    for part in path {
                        parent.push(part);
                        match inlay_backend::fs::symlink_metadata(&parent) {
                            Ok(meta) if meta.is_dir() => {}
                            Err(e) if root == to && e.kind() == std::io::ErrorKind::NotFound => {
                                break;
                            }
                            _ => {
                                return Err(failed(
                                    relative,
                                    inlay_i18n::t!("git-worktree-wrong-folder").to_owned(),
                                ));
                            }
                        }
                    }
                }
            }
            match inlay_backend::fs::symlink_metadata(to.join(relative)) {
                Ok(_) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(failed(relative, e.to_string())),
            }
            let meta = inlay_backend::fs::symlink_metadata(&source)
                .map_err(|e| failed(relative, e.to_string()))?;
            if !meta.is_file() && !meta.is_symlink() {
                continue;
            }
            entries.push(relative.to_owned());
        }
        if let (Some(source), Some(target)) =
            (crate::wsl::locate_here(from), crate::wsl::locate_here(to))
            && source.distro.eq_ignore_ascii_case(&target.distro)
        {
            return crate::wsl::copy_entries(&source, &target, &entries, cancel)
                .map_err(|(path, error)| failed(&path, error));
        }
        let mut copied = 0;
        for relative in &entries {
            let (source, target) = (from.join(relative), to.join(relative));
            let copy = || {
                if let Some(parent) = target.parent() {
                    inlay_backend::fs::create_dir_all(parent)?;
                }
                let meta = inlay_backend::fs::symlink_metadata(&source)?;
                if meta.is_symlink() {
                    inlay_backend::fs::copy_symlink(&source, &target)
                } else if meta.is_file() {
                    inlay_backend::fs::copy(&source, &target).map(drop)
                } else {
                    Err(std::io::ErrorKind::InvalidInput.into())
                }
            };
            copy().map_err(|e| failed(relative, e.to_string()))?;
            copied += 1;
        }
        Ok(copied)
    }

    /// 移除工作树 `worktree` 之前检查：里面有多少未提交的改动，签出的分支是否已合并到仓库
    /// `root` 的 `HEAD`。
    ///
    /// # Errors
    ///
    /// `root` 的配置不可信（移除算改仓库的操作），或 `git` 运行失败时返回原因。
    pub fn check_worktree(
        &self,
        root: &Path,
        worktree: &Worktree,
        cancel: &Cancel,
    ) -> Result<WorktreeCheck, String> {
        self.require_trust(root)?;
        let mut command = self.command(&worktree.path);
        command.args(["status", "--porcelain", "-z", "--no-renames"]);
        // 不进入子模块：其配置不在信任检查的范围内。
        command.args(["--untracked-files=all", "--ignore-submodules=dirty"]);
        let stdout = self.run(&mut command, STATUS_TIMEOUT, cancel)?;
        let mut check = WorktreeCheck::default();
        for entry in stdout.split(|&b| b == 0).filter(|e| !e.is_empty()) {
            if entry.starts_with(b"??") {
                check.untracked += 1;
            } else {
                check.changed += 1;
            }
        }
        match worktree.branch() {
            Some(branch) => check.merged = self.deletable(root, branch, cancel)?,
            None => {
                let mut command = self.command(&worktree.path);
                command.args(["rev-list", "--count", "HEAD", "--not"]);
                command.args(["--branches", "--tags", "--remotes"]);
                let stdout = self.run(&mut command, STATUS_TIMEOUT, cancel)?;
                check.unreachable = String::from_utf8_lossy(&stdout).trim().parse().unwrap_or(0);
            }
        }
        Ok(check)
    }

    /// 返回本地分支 `branch` 能否用 `git branch -d` 删除：有上游时看是否已合并到上游，没有
    /// 上游或上游引用已不存在时看是否已合并到仓库 `root` 的 `HEAD`。
    fn deletable(&self, root: &Path, branch: &str, cancel: &Cancel) -> Result<bool, String> {
        // 模式 `refs/heads/feat` 也匹配 `refs/heads/feat/x`，因此按完整的引用名比较。
        let full = format!("refs/heads/{branch}");
        let mut command = self.command(root);
        command.args([
            "for-each-ref",
            "--format=%(refname)%00%(upstream)%00%(upstream:track)",
        ]);
        command.arg(&full);
        let stdout = self.run(&mut command, STATUS_TIMEOUT, cancel)?;
        let text = String::from_utf8_lossy(&stdout);
        let upstream = text.lines().find_map(|line| {
            let mut fields = line.split('\0');
            let (name, upstream, track) = (fields.next()?, fields.next()?, fields.next()?);
            (name == full && !upstream.is_empty() && track != "[gone]").then(|| upstream.to_owned())
        });
        let target = upstream.unwrap_or_else(|| "HEAD".to_owned());
        let mut command = self.command(root);
        command
            .arg("for-each-ref")
            .arg(format!("--merged={target}"));
        command.arg("--format=%(refname)").arg(&full);
        let stdout = self.run(&mut command, STATUS_TIMEOUT, cancel)?;
        Ok(String::from_utf8_lossy(&stdout).lines().any(|r| r == full))
    }
}

/// 解析 `git worktree list --porcelain` 的输出，返回各工作树及其签出状态。
///
/// 每个工作树若干个字段：`worktree 路径`、`HEAD 提交号`、`branch refs/heads/x`、`detached`、
/// `bare`、`locked [原因]`、`prunable [原因]`。各字段以 `terminator` 结尾，带 `-z` 时为 NUL，
/// 否则为换行；工作树之间多一个 `terminator`。
pub(super) fn parse_worktrees(output: &[u8], terminator: u8) -> Vec<Worktree> {
    let mut worktrees = Vec::new();
    let mut current: Option<(Worktree, Option<String>)> = None;
    for field in output.split(|&b| b == terminator) {
        let field = String::from_utf8_lossy(field);
        let (key, value) = field.split_once(' ').unwrap_or((&field, ""));
        match key {
            "worktree" => {
                worktrees.extend(current.take().map(finish));
                let worktree = Worktree {
                    path: PathBuf::from(value),
                    head: None,
                    oid: None,
                    locked: false,
                    prunable: false,
                };
                current = Some((worktree, None));
            }
            _ => {
                let Some((worktree, oid)) = current.as_mut() else {
                    continue;
                };
                match key {
                    "HEAD" => *oid = Some(value.to_owned()),
                    "branch" => {
                        let name = value.strip_prefix("refs/heads/").unwrap_or(value);
                        worktree.head = Some(Head::Branch(name.to_owned()));
                    }
                    "locked" => worktree.locked = true,
                    "prunable" => worktree.prunable = true,
                    _ => {}
                }
            }
        }
    }
    worktrees.extend(current.map(finish));
    worktrees
}

/// 读完一个工作树的字段后补全它：没有分支、有提交号的是游离的 `HEAD`（裸仓库两者都没有）。
fn finish((mut worktree, oid): (Worktree, Option<String>)) -> Worktree {
    // 尚无提交的分支的提交号全为 0。
    let oid = oid.filter(|o| !o.is_empty() && o.bytes().any(|b| b != b'0'));
    if worktree.head.is_none()
        && let Some(oid) = &oid
    {
        worktree.head = Some(Head::Detached(oid.chars().take(7).collect()));
    }
    worktree.oid = oid;
    worktree
}

#[cfg(test)]
mod tests;
