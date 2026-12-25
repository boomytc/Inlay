//! 确认时保留同一次 status 的暂存对象。最后核实时先取得 Git 的写锁，
//! 让命令和钩子都使用锁内的索引，避免在核实之后重新打开可变的暂存区。

use super::*;
use inlay_backend::fs;
use inlay_i18n::t;

/// 相对同一 HEAD 的暂存差异，包含文件模式、对象号以及改名前后的路径。
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct IndexSnapshot(Arc<[u8]>);

impl From<Vec<u8>> for IndexSnapshot {
    fn from(value: Vec<u8>) -> Self {
        Self(value.into())
    }
}

/// 仅在后台任务中持有。放弃或出错时释放本次创建的锁，原索引保持不变。
pub struct LockedIndex {
    git: Git,
    root: PathBuf,
    path: PathBuf,
    published: bool,
}

impl Drop for LockedIndex {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Git {
    /// 将当前索引复制进标准的 index.lock，供这一次提交核对与使用。
    ///
    /// # Errors
    ///
    /// 不受信任、已有写入者或无法复制索引时拒绝操作。
    pub fn lock_index(&self, root: &Path) -> Result<LockedIndex, String> {
        self.require_trust(root)?;
        let dir = git_dir(root).ok_or_else(|| t!("git-status-unreadable").to_owned())?;
        let path = dir.join("index.lock");
        let mut git = self.clone();
        git.index_file = Some(
            if inlay_backend::is_remote(root) || wsl::locate_here(root).is_some() {
                host::arg(root, &path).into()
            } else {
                path.as_os_str().to_owned()
            },
        );
        fs::create_new(&path, &[]).map_err(|e| format!("index.lock: {e}"))?;
        let lock = LockedIndex {
            git,
            root: root.to_owned(),
            path,
            published: false,
        };
        if let Err(e) = fs::copy(dir.join("index"), &lock.path) {
            // 新仓库首次暂存前还没有 index。在锁文件内创建符合仓库格式的空索引。
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(format!("index: {e}"));
            }
            lock.git.operate(root, &["read-tree", "--empty"])?;
        }
        Ok(lock)
    }
}

impl LockedIndex {
    /// 核对即将提交的暂存区。
    ///
    /// # Errors
    ///
    /// 同 [`Git::status`]。
    pub fn status(&self) -> Result<Status, String> {
        self.git.status(&self.root, &Cancel::default())
    }

    /// 在独占索引上暂存已确认的文件，发布前仍可检查结果。
    ///
    /// # Errors
    ///
    /// 同 [`Git::stage`]。
    pub fn stage_paths(&self, paths: &[PathBuf]) -> Result<(), String> {
        self.git.stage(&self.root, paths).map(drop)
    }

    /// 仅把提交前整理的已知结果写入受保护的索引。
    ///
    /// # Errors
    ///
    /// 同 [`Git::stage_content`]。
    pub fn stage_content(&self, path: &Path, content: Vec<u8>) -> Result<(), String> {
        self.git.stage_content(&self.root, path, content)
    }

    /// 原子安装整理或提交后的索引（包括用户 Git 钩子的改动）。
    ///
    /// # Errors
    ///
    /// Git 目录无法写入时返回错误。
    pub fn publish(mut self) -> Result<(), String> {
        fs::rename(&self.path, self.path.with_file_name("index"))
            .map_err(|e| format!("index: {e}"))?;
        self.published = true;
        Ok(())
    }

    /// 提交已核对的索引。解决冲突时，只在此索引里登记已解决的文件。
    ///
    /// # Errors
    ///
    /// 暂存、提交或安装索引失败时返回错误。
    pub fn commit(
        self,
        message: &str,
        options: CommitOptions,
        resolved: &[PathBuf],
    ) -> Result<String, String> {
        if !resolved.is_empty() {
            self.git.stage(&self.root, resolved)?;
        }
        let oid = self.git.commit_with(&self.root, message, options)?;
        self.publish()?;
        Ok(oid)
    }
}
