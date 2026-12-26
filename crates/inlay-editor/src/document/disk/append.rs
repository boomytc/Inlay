//! 磁盘文件只在末尾追加了内容（例如日志持续写入）时，校验旧内容后只接入新增部分，保留索引和撤销记录。
//!
//! 读、比对和接上都在后台做（[`Reread::read`]）：发起时复制整个文档内容（rope 的复制只是加
//! 引用计数；大文件复制文件句柄和行索引，不复制内容），后台对着副本比对原内容、读追加的部分
//! 并接到副本末尾；界面线程上只把接好的副本换入文档（[`Document::apply_append`]）。

use super::*;

#[cfg(test)]
mod tests;

/// 检查是否仅追加时使用的文档副本，见 [`Document::append_source`]。
pub(super) enum Append {
    /// 整个读进内存的文本，`disk_len` 是上次读写时文件的字节数，`bom` 是文件开头 BOM 的字节数。
    Rope { rope: Rope, disk_len: u64, bom: u64 },
    /// 大文件：在副本上把行索引向后扩展。
    Large(Box<LargeText>),
}

impl std::fmt::Debug for Append {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Append::Rope { .. } => "Append::Rope",
            Append::Large(_) => "Append::Large",
        })
    }
}

/// 后台读好的追加部分，交给 [`Document::apply_append`]。
///
/// `disk` 是接上以后的磁盘版本。
pub(super) enum Appended {
    /// 末尾已经接上追加内容的 rope，换掉原来那份。
    Rope { rope: Rope, disk: DiskVersion },
    /// 行索引已经扩展好的大文件，换掉原来那份。
    Large {
        text: Box<LargeText>,
        disk: DiskVersion,
    },
}

impl Append {
    /// 读 `path` 末尾追加的部分（在后台线程上调用）。
    ///
    /// 不是只在末尾追加（原内容对不上、文件变短），或追加部分不是完整的 UTF-8 文字时返回
    /// `None`，由调用方整个重读。
    pub(super) fn read(
        self,
        path: &Path,
        known: DiskVersion,
        encoding: Encoding,
    ) -> Option<Appended> {
        match self {
            Append::Rope {
                rope,
                disk_len,
                bom,
            } => read_rope(path, rope, disk_len, bom),
            Append::Large(mut text) => {
                // 远端保存后仍在使用原镜像和编辑片段。只有之后真的追加，才在本机合并一次，
                // 不重新下载已上传的原文。grow 会在服务端核对合并结果与当前前缀。
                if inlay_backend::is_remote(path) && Some(text.disk_digest()) != known.digest {
                    let mut copy = io::BufWriter::new(remote_scratch().ok()?);
                    if encoding == Encoding::Utf8Bom {
                        copy.write_all(&UTF8_BOM).ok()?;
                    }
                    text.write_to(&mut copy).ok()?;
                    let remote = inlay_backend::fs::Handle::open(path).ok()?;
                    *text = LargeText::open_mirror(remote, copy.into_inner().ok()?, known.modified)
                        .ok()?;
                }
                if Some(text.disk_digest()) != known.digest {
                    return None;
                }
                let (_, metadata) = text.grow_with_metadata()?;
                if !known.same_file(metadata.into()) {
                    return None;
                }
                if text.has_overlong_lines() {
                    return None;
                }
                let disk = DiskVersion::from(metadata).with_digest(text.disk_digest());
                Some(Appended::Large { text, disk })
            }
        }
    }
}

/// 读 `path` 中 `disk_len` 之后追加的文字，接到 `rope` 末尾。
///
/// 以下情况返回 `None`：
///
/// - 原内容对不上，或追加部分含非法的 UTF-8 序列、像二进制内容；
/// - 追加量超过 `MAX_APPEND`，或新文件超过 [`LARGE_FILE`]。
fn read_rope(path: &Path, mut rope: Rope, disk_len: u64, bom: u64) -> Option<Appended> {
    /// 一次追加的最大字节数（字节，16 MiB）。
    ///
    /// 追加部分整段读进内存后合成字符串，超过该值改由整个重读处理，使单次追加占用的内存有上限。
    /// 该上限取自调参：日志一类的文件每次追加量通常只有几 KB 到几百 KB。
    const MAX_APPEND: u64 = 16 << 20;

    // 文件信息与随后各段的读取来自同一次打开。
    let file = inlay_backend::fs::Handle::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let (old, new) = (disk_len, metadata.len);
    if new <= old || new - old > MAX_APPEND || new > LARGE_FILE {
        return None;
    }

    // 旧内容必须完整匹配。服务端核验前缀，网络只回传摘要和新增部分。
    if old != bom + rope.len_bytes() as u64 {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(&UTF8_BOM[..bom as usize]);
    for chunk in rope.chunks() {
        hash.update(chunk.as_bytes());
    }
    let expected: Checksum = hash.clone().finalize().into();
    if file.digest(Some(old)).ok()? != expected {
        return None;
    }
    let mut added = vec![0; (new - old) as usize];
    if file.read_full(old, &mut added).ok()? != added.len() {
        return None;
    }
    // 其他程序可能正在写入，最后一个字符只写入了部分字节：只追加前面完整的部分，其余留到下次。
    let complete = match std::str::from_utf8(&added) {
        Ok(_) => added.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => return None,
    };
    added.truncate(complete);
    let added = String::from_utf8(added).ok()?;
    if added.is_empty() || looks_binary(added.as_bytes()) {
        return None;
    }
    hash.update(added.as_bytes());
    rope.insert(rope.len_chars(), &added);
    Some(Appended::Rope {
        rope,
        disk: DiskVersion {
            digest: Some(hash.finalize().into()),
            len: old + complete as u64,
            ..metadata.into()
        },
    })
}

impl Document {
    /// 能增量接入追加内容时返回所需的副本：编码是 UTF-8，大文件还要能复制文件句柄。
    pub(super) fn append_source(&self) -> Option<Append> {
        if !matches!(self.encoding, Encoding::Utf8 | Encoding::Utf8Bom) {
            return None;
        }
        match &self.text {
            Content::Rope(rope) => Some(Append::Rope {
                rope: rope.clone(),
                disk_len: self.disk.len,
                bom: if self.encoding == Encoding::Utf8Bom {
                    3
                } else {
                    0
                },
            }),
            Content::Large(large) => large.try_clone().ok().map(|l| Append::Large(Box::new(l))),
        }
    }

    /// 把后台读好的追加部分 `appended` 接到文档末尾。
    ///
    /// 撤销记录中的位置都在原内容范围内，追加到末尾不影响它们；当前内容就是磁盘上的内容。
    pub(super) fn apply_append(&mut self, appended: Appended) {
        let line = self.text.line_count() - 1;
        // 最后一行可能变长，其列索引不再可用。
        self.whole.forget();
        match appended {
            Appended::Rope { rope, disk } => {
                self.text = Content::Rope(rope);
                self.disk = disk;
                self.appended_rope(line);
            }
            // 大文件：原文留在磁盘上，换上行索引向后扩展过的那份。
            Appended::Large { text, disk } => {
                self.text = Content::Large(text);
                self.disk = disk;
                self.highlighter.invalidate_from(line);
                self.revision += 1;
            }
        }
        self.reset_lsp_text();
        self.history.mark_saved();
        self.remember_merge_base();
    }

    /// rope 末尾接上了内容，原来的最后一行是第 `line` 行：重新高亮、更新折叠。
    fn appended_rope(&mut self, line: usize) {
        self.highlighter.invalidate_from(line);
        self.revision += 1;
        self.appended(line);
    }
}
