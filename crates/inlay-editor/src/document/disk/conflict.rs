//! 冲突文档的比较与显式采用。只有用户选择采用磁盘版本时才会替换编辑缓冲区。

use super::*;

/// 「使用磁盘版本」要在后台执行的读取和比较，见 [`Document::begin_take_disk_version`]。
pub struct DiskTake {
    path: PathBuf,
    /// 发起时文档的编码：非 UTF-8 的文件按该编码重新解码。
    encoding: Encoding,
    /// 用户选的编码（见 `Document::chosen`）：有时按它解码。
    chosen: Option<Encoding>,
    /// 发起时文档的内容；可以逐行比较、按一次编辑换上新内容时为 `Some`。
    current: Option<Rope>,
    revision: u64,
}

impl DiskTake {
    /// 读取文件，可以逐行比较时算出改动（耗时与文件大小成正比，在后台线程上调用）。
    pub fn read(self) -> DiskTaken {
        let binary = self.encoding == Encoding::Binary;
        let loaded = load_chosen(&self.path, self.chosen, binary, self.encoding, None);
        let changes = match (&loaded, &self.current) {
            (Ok(fresh), Some(current))
                if !matches!(fresh.encoding, Encoding::Lossy | Encoding::Binary) =>
            {
                match &fresh.text {
                    Content::Rope(rope) => {
                        let (old, new) = (current.to_string(), rope.to_string());
                        Some(if old == new {
                            Vec::new()
                        } else {
                            diff::line_changes(&old, &new)
                        })
                    }
                    Content::Large(_) => None,
                }
            }
            _ => None,
        };
        DiskTaken {
            path: self.path,
            revision: self.revision,
            loaded,
            changes,
        }
    }
}

/// 后台读好的磁盘版本，交给 [`Document::finish_take_disk_version`]。
pub struct DiskTaken {
    path: PathBuf,
    revision: u64,
    loaded: Result<Loaded, OpenError>,
    /// 从发起时的内容到磁盘内容的逐行改动；无法逐行比较时为 `None`，整个重新读取。
    changes: Option<Vec<inlay_core::Change>>,
}

impl Document {
    /// 磁盘文件是否已被其他程序修改，而文档也有未保存的修改，用户还没有决定保留哪一边。
    pub fn in_conflict(&self) -> bool {
        self.conflict
    }

    /// 是否在保存时会覆盖其他程序对磁盘文件所做的修改：已经标记为冲突，或者磁盘文件自上次读写后
    /// 又被修改了（文件监视还没来得及通知）。
    ///
    /// 后一种情况同时标记为冲突。
    ///
    /// 磁盘上已没有该文件、没有路径时返回 `false`：保存只会新建文件。
    pub fn check_overwrite(&mut self) -> bool {
        if self.conflict {
            return true;
        }
        let Some(path) = &self.path else {
            return false;
        };
        let Ok(metadata) = inlay_backend::fs::metadata(path) else {
            return false;
        };
        if self.disk_differs(&metadata) {
            (self.disk_mtime, self.disk_len) = (metadata.modified, metadata.len);
            self.conflict = true;
        }
        self.conflict
    }

    /// 读出磁盘上的当前内容（按文档的编码解码，换行统一为 `\n`），用于和未保存的内容比较。
    ///
    /// # Errors
    ///
    /// 没有路径、读取失败、文件变成二进制、超过大小上限，或是按需读取的大文件时返回 [`OpenError`]。
    pub fn disk_text(&self) -> Result<String, OpenError> {
        let path = self
            .path
            .as_deref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, t!("editor-file-no-path")))?;
        saved_text(path, self.encoding)
    }

    /// 比较一次读取到的磁盘内容和当前内容。返回两侧的完整文本（磁盘、当前）；完全相同
    /// 时仅同步这次读取的保存信息并解除冲突，返回 `None`。比较绝不替换编辑缓冲区。
    ///
    /// # Errors
    ///
    /// 任一侧无法完整取得时保留冲突和未保存的修改。
    pub fn compare_with_disk(&mut self) -> Result<Option<(String, String)>, OpenError> {
        let path = self
            .path
            .as_deref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, t!("editor-file-no-path")))?;
        let too_large = || io::Error::other(t!("editor-large-cannot-compare"));
        if inlay_backend::fs::metadata(path)?.len > LARGE_FILE {
            return Err(too_large().into());
        }
        // 原地截断会令大文件片段引用失效，不能把缺失的原文当成拿到了完整缓冲区。
        if let Content::Large(large) = &self.text
            && large.original_changed()
        {
            return Err(io::Error::other(t!("editor-original-changed")).into());
        }
        let mine = self.text_range(0, usize::MAX).ok_or_else(too_large)?;
        let loaded = load_chosen(path, self.chosen, false, self.encoding, None)?;
        let disk = loaded.text.rope().ok_or_else(too_large)?.to_string();
        if mine != disk || matches!(loaded.encoding, Encoding::Lossy | Encoding::Binary) {
            return Ok(Some((disk, mine)));
        }
        self.accept_disk_metadata(loaded);
        Ok(None)
    }

    /// 解决冲突：换成磁盘上的内容，放弃未保存的修改。
    ///
    /// 在调用的线程上读取和比较；界面线程上用 [`Document::begin_take_disk_version`]，交给后台。
    /// 返回值的含义见 [`Document::finish_take_disk_version`]。
    ///
    /// # Errors
    ///
    /// 读取失败时返回 [`OpenError`]，文档不变。
    pub fn take_disk_version(&mut self) -> Result<bool, OpenError> {
        let Some(take) = self.begin_take_disk_version() else {
            return Ok(false);
        };
        Ok(self.finish_take_disk_version(take.read())?.unwrap_or(false))
    }

    /// 准备「使用磁盘版本」：返回要在后台执行的读取和比较，自身不访问磁盘。
    ///
    /// 文档没有路径时返回 `None`。
    pub fn begin_take_disk_version(&self) -> Option<DiskTake> {
        let path = self.path.clone()?;
        let current = match &self.text {
            Content::Rope(rope) if self.text_editable() => Some(rope.clone()),
            _ => None,
        };
        Some(DiskTake {
            path,
            encoding: self.encoding,
            chosen: self.chosen,
            current,
            revision: self.revision,
        })
    }

    /// 换上后台读好的磁盘版本 `taken`，放弃未保存的修改。
    ///
    /// 换内容算一次修改，⌘Z 可以回到放弃之前的内容，返回 `Some(true)`；大文件、只读文档或内容有
    /// 无法解码的字节时整个重新读取，撤销记录清空并返回 `Some(false)`；读取期间文档被编辑过或换了
    /// 路径时不换，返回 `None`。
    ///
    /// # Errors
    ///
    /// 读取失败时返回 [`OpenError`]，文档不变。
    pub fn finish_take_disk_version(
        &mut self,
        taken: DiskTaken,
    ) -> Result<Option<bool>, OpenError> {
        if self.revision != taken.revision || self.path.as_deref() != Some(taken.path.as_path()) {
            return Ok(None);
        }
        let loaded = taken.loaded?;
        let Some(changes) = taken.changes.filter(|_| self.text_editable()) else {
            self.replace_content(loaded);
            return Ok(Some(false));
        };

        if !changes.is_empty() {
            let before = self.selection;
            let mapped = diff::map_positions(&changes, &[before.anchor, before.head]);
            let after = Selection {
                anchor: mapped[0],
                head: mapped[1],
            };
            // 预览中的 SVG 暂时只读，`apply` 会忽略修改：替换内容时临时解除。
            let readonly = std::mem::replace(&mut self.readonly, false);
            self.apply_unlocked(Transaction::new(changes, before, after, EditKind::Other));
            self.readonly = readonly;
            self.selection = after.clamped(self.text.end_pos());
        }
        self.accept_disk_metadata(loaded);
        Ok(Some(true))
    }

    /// 文本已和本次读取的快照一致，不再打开路径，以免误用之后的另一次改写。
    fn accept_disk_metadata(&mut self, loaded: Loaded) {
        self.encoding = loaded.encoding;
        self.escape_origin = loaded.origin;
        self.line_ending = loaded.line_ending;
        self.disk_mtime = loaded.mtime;
        self.disk_len = loaded.len;
        self.history.mark_saved();
        self.conflict = false;
    }

    /// 解决冲突：保留未保存的修改，下次保存时覆盖磁盘上的内容（之后自动保存也仍然进行）。
    pub fn keep_mine(&mut self) {
        if let Some(path) = &self.path
            && let Ok(metadata) = inlay_backend::fs::metadata(path)
        {
            (self.disk_mtime, self.disk_len) = (metadata.modified, metadata.len);
        }
        self.conflict = false;
    }
}
