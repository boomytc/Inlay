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

/// 后台检查绑定发起时的文档和冲突状态。文件监视可能只更新磁盘版本，不改动编辑版本。
#[derive(PartialEq, Eq)]
struct ConflictState {
    id: DocumentId,
    path: Option<PathBuf>,
    revision: u64,
    disk: DiskVersion,
    conflict: Option<DiskVersion>,
}

/// 后台读取的比较结果，在应用之前仍需核对文档。
pub struct DiskComparison {
    state: ConflictState,
    loaded: Loaded,
    sides: Option<(String, String)>,
}

/// 后台核对过原始文件内容的覆盖决定。
pub struct VerifiedConflict(ConflictState);

impl Document {
    pub(super) fn remember_merge_base(&mut self) {
        self.merge_base = self
            .text
            .rope()
            .filter(|r| r.len_bytes() <= 2 << 20)
            .cloned();
    }

    /// 返回可用于外部修改三方合并的共同基线。恢复时无法确定来源的备份不能推断基线。
    pub fn conflict_base(&self) -> Option<&Rope> {
        (self.in_conflict()
            && !self.in_provisional()
            && self.readonly_reason().is_none()
            && self
                .path
                .as_deref()
                .is_some_and(|p| !inlay_backend::is_remote(p))
            && self.text.rope()?.len_bytes() <= 2 << 20)
            .then_some(self.merge_base.as_ref()?)
    }

    /// 只接受对应预览的磁盘和编辑版本，按一次编辑换入结果。撤回到旧基线仍是未保存状态。
    pub fn finish_conflict_merge(
        &mut self,
        checked: Option<VerifiedConflict>,
        disk: Rope,
        changes: Vec<inlay_core::Change>,
    ) -> bool {
        let Some(sent) = self.text.rope().cloned() else {
            return false;
        };
        if self.conflict_base().is_none() || !self.finish_keep_mine(checked) {
            return false;
        }
        self.history.mark_saved_version(u64::MAX);
        self.apply_formatted(&sent, changes, 0);
        if self.text.rope() == Some(&disk) {
            self.history.mark_saved();
        }
        self.merge_base = Some(disk);
        true
    }

    fn conflict_state(&self) -> ConflictState {
        ConflictState {
            id: self.id,
            path: self.path.clone(),
            revision: self.revision,
            disk: self.disk,
            conflict: self.conflict,
        }
    }

    /// 磁盘文件是否已被其他程序修改，而文档也有未保存的修改，用户还没有决定保留哪一边。
    pub fn in_conflict(&self) -> bool {
        self.conflict.is_some()
    }

    pub(super) fn note_conflict(&mut self, found: DiskVersion) {
        self.disk = found;
        self.conflict.get_or_insert(found);
    }

    /// 是否在保存时会覆盖其他程序对磁盘文件所做的修改：已经标记为冲突，或者磁盘文件自上次读写后
    /// 又被修改了（文件监视还没来得及通知）。
    ///
    /// 后一种情况同时标记为冲突。
    ///
    /// 磁盘上已没有该文件、没有路径时返回 `false`：保存只会新建文件。
    pub fn check_overwrite(&mut self) -> bool {
        // 十六进制、专用预览等视图没有文本的磁盘基线。只读的文本仍可检查外部变更。
        if !self.holds_file_text() {
            return false;
        }
        if self.in_conflict() {
            return true;
        }
        let Some(path) = &self.path else {
            return false;
        };
        let Ok(metadata) = inlay_backend::fs::metadata(path) else {
            return false;
        };
        if let Some(found) = self.disk.mismatch(path, metadata) {
            self.note_conflict(found);
        }
        self.in_conflict()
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
        let compare = self.prepare_disk_comparison();
        self.finish_disk_comparison(compare()?)
    }

    /// 为后台比较保留编辑快照。远端文件读取和大文件的原文检查都在返回的任务中进行。
    pub fn prepare_disk_comparison(
        &self,
    ) -> impl FnOnce() -> Result<DiskComparison, OpenError> + Send + use<> {
        let state = self.conflict_state();
        let (chosen, encoding) = (self.chosen, self.encoding);
        let current = match &self.text {
            Content::Rope(rope) => Ok(Content::Rope(rope.clone())),
            Content::Large(large) => large.try_clone().map(|text| Content::Large(Box::new(text))),
        };
        move || {
            let path = state.path.as_deref().ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, t!("editor-file-no-path"))
            })?;
            let too_large = || io::Error::other(t!("editor-large-cannot-compare"));
            if inlay_backend::fs::metadata(path)?.len > LARGE_FILE {
                return Err(too_large().into());
            }
            let current = current?;
            // 原地截断会令大文件片段引用失效，不能把缺失的原文当成拿到了完整缓冲区。
            if let Content::Large(large) = &current
                && large.original_changed()
            {
                return Err(io::Error::other(t!("editor-original-changed")).into());
            }
            let mine = current
                .text_range(0, usize::MAX, COPY_LIMIT)
                .ok_or_else(too_large)?;
            let loaded = load_chosen(path, chosen, false, encoding, None)?;
            let disk = loaded.text.rope().ok_or_else(too_large)?.to_string();
            let sides = (mine != disk
                || matches!(loaded.encoding, Encoding::Lossy | Encoding::Binary))
            .then_some((disk, mine));
            Ok(DiskComparison {
                state,
                loaded,
                sides,
            })
        }
    }

    /// 只允许字节可逆的小文本进入三方合并；不可解码时保留原冲突。
    ///
    /// # Errors
    ///
    /// 没有共同基线、编码变化、内容过大或快照已过期时返回错误。
    pub fn finish_merge_comparison(
        &mut self,
        result: DiskComparison,
    ) -> Result<Option<(String, String)>, OpenError> {
        if self.conflict_base().is_none()
            || self.encoding != result.loaded.encoding
            || result
                .loaded
                .text
                .rope()
                .is_none_or(|r| r.len_bytes() > 2 << 20)
        {
            return Err(io::Error::other(t!("editor-original-changed")).into());
        }
        self.finish_disk_comparison(result)
    }

    /// 在原文档上应用比较结果，见 [`Document::compare_with_disk`]。
    ///
    /// # Errors
    ///
    /// 检查期间编辑或磁盘版本有变化时拒绝过期结果。
    pub fn finish_disk_comparison(
        &mut self,
        result: DiskComparison,
    ) -> Result<Option<(String, String)>, OpenError> {
        let DiskComparison {
            state,
            loaded,
            sides,
        } = result;
        if self.conflict_state() != state {
            return Err(io::Error::other(t!("editor-original-changed")).into());
        }
        if sides.is_some() {
            if self.in_conflict() {
                self.disk = loaded.disk;
                self.conflict = Some(loaded.disk);
            }
            return Ok(sides);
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
        self.disk = loaded.disk;
        self.history.mark_saved();
        self.remember_merge_base();
        self.conflict = None;
    }

    /// 保留未保存的修改。若冲突提示或比较之后磁盘又有变化，返回 `false` 并保留冲突。
    pub fn keep_mine(&mut self) -> bool {
        self.keep_mine_if(self.disk)
    }

    /// 确认框打开期间可能收到监视事件或发起新的比较，只接受原来那一版。
    pub fn keep_mine_if(&mut self, expected: DiskVersion) -> bool {
        let check = self.prepare_keep_mine(expected);
        self.finish_keep_mine(check())
    }

    /// 准备后台核对目标文件的原始内容，失败时不授予覆盖权限。
    pub fn prepare_keep_mine(
        &self,
        expected: DiskVersion,
    ) -> impl FnOnce() -> Option<VerifiedConflict> + Send + use<> {
        let state = self.conflict_state();
        let source = match &self.text {
            Content::Large(text) => Some(text.check_source()),
            Content::Rope(_) => None,
        };
        move || {
            if state.conflict != Some(expected)
                || state.disk != expected
                || source.is_some_and(|intact| !intact())
            {
                return None;
            }
            let path = state.path.as_deref()?;
            let current = DiskVersion::from(inlay_backend::fs::metadata(path).ok()?);
            (expected.same_base(current) && expected.matches_content(current.verified(path)))
                .then_some(VerifiedConflict(state))
        }
    }

    /// 只解除后台已核对、期间没有再变化的那一次冲突。
    pub fn finish_keep_mine(&mut self, checked: Option<VerifiedConflict>) -> bool {
        if checked.is_none_or(|result| result.0 != self.conflict_state()) {
            return false;
        }
        self.conflict = None;
        self.merge_base = None;
        true
    }
}
