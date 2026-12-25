//! 磁盘上的原文：分段并行扫描以建立检查点索引，按行号或字符位置定位并读取字节。
//!
//! 远端的原文先复制到本机（[`Mirror`]）：界面线程上按需读取的都是本机的副本。

use super::*;
use sha2::{Digest, Sha256};

/// 原文件中某一行行首的位置记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Checkpoint {
    /// 行号（从 0 起）。
    pub(super) line: u64,
    /// 行首的字节偏移，相对于内容起点（不含 BOM）。
    pub(super) byte: u64,
    /// 行首的字符偏移（从 0 起）。
    pub(super) char: u64,
}

/// 远端文件在本机的副本：[`Original::file`] 指向副本，内容都从副本读取；远端的文件只用来核对
/// 旧内容、取回末尾追加的内容（见 `LargeText::grow`）。
pub(super) struct Mirror {
    /// 远端的文件。
    remote: Handle,
    /// 本机的副本，可写：取回的追加内容写在副本的同一位置。
    copy: Arc<std::fs::File>,
}

impl Mirror {
    /// 创建副本 `copy`（内容已与 `remote` 相同）对应的记录。
    pub(super) fn new(remote: Handle, copy: std::fs::File) -> Self {
        Self {
            remote,
            copy: Arc::new(copy),
        }
    }

    /// 取回远端文件字节偏移 `from..to` 的内容，写到副本的同一位置；应在后台线程调用。
    pub(super) fn fetch(&self, from: u64, to: u64) -> io::Result<()> {
        let mut buf = vec![0; CHUNK];
        let mut at = from;
        while at < to {
            let want = usize::try_from(to - at).map_or(buf.len(), |n| n.min(buf.len()));
            let n = self.remote.read_full(at, &mut buf[..want])?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            inlay_backend::local::write_at(&self.copy, at, &buf[..n])?;
            at += n as u64;
        }
        Ok(())
    }

    fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            remote: self.remote.try_clone()?,
            copy: Arc::clone(&self.copy),
        })
    }
}

/// 磁盘上的原文件及其行索引。
pub(super) struct Original {
    pub(super) file: Handle,
    /// 原文在远端时，本机副本与远端文件的对应；`file` 指向副本。
    pub(super) mirror: Option<Mirror>,
    /// 文件开头是否有 UTF-8 BOM。
    pub(super) bom: bool,
    /// 内容在文件中的起点（字节偏移）：有 BOM 时跳过它。
    pub(super) base: u64,
    /// 建索引时文件的大小（字节）。
    pub(super) size: u64,
    /// 逐字节验证过的文件时间。后台保存的副本和前台共享该记录。
    pub(super) verified: VerifiedTimes,
    /// 扫描到的内容字节数（不含 BOM）。
    pub(super) len: u64,
    /// 扫描到的内容字符数。
    pub(super) chars: u64,
    /// 扫描到的内容中的换行数（`\n` 的个数）。
    pub(super) newlines: u64,
    /// 检查点，行号和字符偏移均升序。
    pub(super) checkpoints: Vec<Checkpoint>,
    /// 超长行内部的位置记录，字符偏移升序；`line` 是所在行的行号。
    ///
    /// 检查点只设在行首，按字符位置查找时最多要从行首读到目标。超长行可达数 MB，
    /// 因此在行内每隔一个读取块（[`CHUNK`]）另记一处，查找时最多读一个读取块。
    pub(super) marks: Vec<Checkpoint>,
    /// 内容是否全部是合法的 UTF-8。
    pub(super) utf8: bool,
    /// 内容中第一个换行是否为 `\r\n`。
    pub(super) crlf: bool,
    /// 最长一行的字节数（不含 `\n`）。
    pub(super) longest_line: u64,
    /// 建索引时读到的原始字节（含 BOM）。追加时继续累计，不必重算新版本的摘要。
    pub(super) hash: Sha256,
}

/// 一段内容的扫描结果。
///
/// 检查点的行号和字符偏移相对于该段开头，字节偏移相对于内容起点（不含 BOM）。
pub(super) struct Segment {
    pub(super) checkpoints: Vec<Checkpoint>,
    /// 超长行内部的位置记录，坐标的含义同 `checkpoints`。
    pub(super) marks: Vec<Checkpoint>,
    /// 段内换行数（个，`\n` 的个数）。
    pub(super) newlines: u64,
    /// 段内字符数（个，非法字节按一个字符计）。
    pub(super) chars: u64,
    /// 实际扫描到的位置（字节偏移）。
    ///
    /// 文件在扫描中被截短时小于计划的终点。
    pub(super) end: u64,
    /// 段内内容是否全部是合法 UTF-8。
    pub(super) utf8: bool,
    /// 段内第一个换行是否为 `\r\n`；段内没有换行时为 `None`。
    pub(super) first_crlf: Option<bool>,
    /// 段内最长一行的字节数（字节，不含 `\n`）。
    pub(super) longest_line: u64,
}

impl Original {
    /// 复制结构体：另建一个指向同一文件的文件句柄，其余字段原样复制。
    pub(super) fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            file: self.file.try_clone()?,
            mirror: self.mirror.as_ref().map(Mirror::try_clone).transpose()?,
            checkpoints: self.checkpoints.clone(),
            marks: self.marks.clone(),
            hash: self.hash.clone(),
            verified: self.verified.clone(),
            ..*self
        })
    }

    /// 原文实际所在的文件：远端的原文是远端的文件，否则是 `file`。
    pub(super) fn source(&self) -> &Handle {
        self.mirror
            .as_ref()
            .map_or(&self.file, |mirror| &mirror.remote)
    }

    /// 文件变长时检查旧内容。远端需要对照远端原文，不能只检查本机副本。
    pub(super) fn prefix_intact(&self) -> bool {
        self.source().digest(Some(self.size)).ok() == Some(self.digest())
    }

    pub(super) fn digest(&self) -> [u8; 32] {
        self.hash.clone().finalize().into()
    }

    /// 打开 `file` 并按 `workers` 个线程分段扫描并建立索引（实际线程数见 [`LargeText::open`]）。
    pub(super) fn open(
        file: Handle,
        workers: u64,
        progress: Option<&ReadProgress>,
    ) -> io::Result<Self> {
        let metadata = file.metadata()?;
        let mut head = [0u8; 3];
        let bom = file.read_full(0, &mut head)? == 3 && head == UTF8_BOM;
        let base = if bom { 3 } else { 0 };
        if let Some(progress) = progress {
            progress.add(base);
        }

        let mut original = Original {
            file,
            mirror: None,
            bom,
            base,
            size: metadata.len,
            verified: Arc::new(Mutex::new((metadata.modified, metadata.changed))),
            len: metadata.len.saturating_sub(base),
            chars: 0,
            newlines: 0,
            checkpoints: Vec::new(),
            marks: Vec::new(),
            utf8: true,
            crlf: false,
            longest_line: 0,
            hash: Sha256::new(),
        };
        original.index(workers, progress)?;
        Ok(original)
    }

    /// 把内容切成约 `count` 段并行扫描，再按顺序合并各段的检查点。
    fn index(&mut self, count: u64, progress: Option<&ReadProgress>) -> io::Result<()> {
        let bounds = segment_bounds(&self.file, self.base, self.len, count)?;

        // 每段使用一个后台线程；线程不能借用 `self.file`，因此克隆文件句柄后以 `Arc` 共享。
        let file = Arc::new(self.file.try_clone()?);
        let (base, parts) = (self.base, bounds.len() - 1);
        let bounds: Arc<[u64]> = bounds.into();
        let progress = progress.cloned();
        // 单段文件在建索引时一并计算摘要。多段的索引仍然并行建，SHA-256 需要顺序输入，
        // 因此让首段的线程接着读完其余段；远端文件此处读的始终是本机副本。
        let mut results = crate::background::split(parts, parts, move |i| {
            let mut hash = (i == 0).then(Sha256::new);
            if let Some(hash) = &mut hash
                && base != 0
            {
                hash.update(UTF8_BOM);
            }
            let segment = scan_segment(
                &file,
                base,
                bounds[i],
                bounds[i + 1],
                progress.as_ref(),
                hash.as_mut().map(|h| (h, 0)),
            )?;
            if let Some(hash) = &mut hash
                && parts > 1
            {
                let mut at = segment.end;
                let mut buf = vec![0; SCAN_CHUNK];
                while at < bounds[parts] {
                    if progress.as_ref().is_some_and(ReadProgress::is_cancelled) {
                        return Err(crate::document::progress::cancelled());
                    }
                    let n = (bounds[parts] - at).min(SCAN_CHUNK as u64) as usize;
                    if file.read_full(base + at, &mut buf[..n])? != n {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    hash.update(&buf[..n]);
                    at += n as u64;
                }
            }
            Ok((segment, hash))
        })
        .into_iter()
        .collect::<io::Result<Vec<_>>>()?;
        self.hash = results[0].1.take().expect("首段记录摘要");
        let segments: Vec<_> = results.into_iter().map(|(segment, _)| segment).collect();

        let total: usize = segments.iter().map(|s| s.checkpoints.len()).sum();
        self.checkpoints = Vec::with_capacity(total);
        let (mut line, mut char) = (0, 0);

        for segment in &segments {
            let shift = |c: &Checkpoint| Checkpoint {
                line: line + c.line,
                byte: c.byte,
                char: char + c.char,
            };
            self.checkpoints
                .extend(segment.checkpoints.iter().map(shift));
            self.marks.extend(segment.marks.iter().map(shift));
            line += segment.newlines;
            char += segment.chars;
            self.utf8 &= segment.utf8;
            self.longest_line = self.longest_line.max(segment.longest_line);
        }

        self.crlf = segments.iter().find_map(|s| s.first_crlf).unwrap_or(false);
        self.len = segments.last().map_or(0, |s| s.end);
        self.newlines = line;
        self.chars = char;
        Ok(())
    }

    /// 读取内容中从 `offset`（字节偏移）开始的字节，不超过建索引时的长度；返回读到的字节数。
    ///
    /// 读取出错时按已到达末尾处理，返回 0。
    pub(super) fn read(&self, offset: u64, buf: &mut [u8]) -> usize {
        let available = self.len.saturating_sub(offset).min(buf.len() as u64) as usize;
        self.file
            .read_full(self.base + offset, &mut buf[..available])
            .unwrap_or(0)
    }

    /// 从 `offset` 读取一块，末尾被截断的多字节字符不计入返回的切片；到达末尾时返回空切片。
    pub(super) fn read_aligned<'b>(&self, offset: u64, buf: &'b mut [u8]) -> &'b [u8] {
        let n = self.read(offset, buf);
        let take = if n < buf.len() {
            n
        } else {
            complete_prefix(&buf[..n]).max(1)
        };
        &buf[..take]
    }

    /// 返回满足 `before` 的最后一个检查点；没有满足条件的检查点时返回第一个检查点。
    fn checkpoint_by(&self, before: impl Fn(&Checkpoint) -> bool) -> Checkpoint {
        self.checkpoints[self.checkpoints.partition_point(before).saturating_sub(1)]
    }

    /// 返回第 `line` 行（从 0 起）行首的（字节偏移，字符偏移）；`line` 超出时取最后一行。
    pub(super) fn locate_line(&self, line: u64) -> (u64, u64) {
        let line = line.min(self.newlines);
        let mut at = self.checkpoint_by(|c| c.line <= line);
        // 超长行的下一行行首恰好有检查点，无需读取；逐行跳过超长行时每行都会执行此分支。
        if at.line == line {
            return (at.byte, at.char);
        }
        let mut buf = [0u8; PROBE];

        while at.line < line {
            let chunk = self.read_aligned(at.byte, &mut buf);

            // 文件被截短，读不到足够的行。
            if chunk.is_empty() {
                break;
            }

            let need = (line - at.line) as usize;

            match memchr::memchr_iter(b'\n', chunk).nth(need - 1) {
                Some(i) => {
                    at = Checkpoint {
                        line,
                        byte: at.byte + i as u64 + 1,
                        char: at.char + char_count(&chunk[..=i]),
                    };
                }
                None => {
                    at.line += memchr::memchr_iter(b'\n', chunk).count() as u64;
                    at.char += char_count(chunk);
                    at.byte += chunk.len() as u64;
                }
            }
        }

        (at.byte, at.char)
    }

    /// 返回原文件中行首字节偏移 `byte` 对应的（行号，字符偏移）。
    pub(super) fn line_at_byte(&self, byte: u64) -> (u64, u64) {
        let byte = byte.min(self.len);
        let mut at = self.checkpoint_by(|c| c.byte <= byte);
        if at.byte == byte {
            return (at.line, at.char);
        }
        let mut buf = [0u8; PROBE];
        while at.byte < byte {
            let want = ((byte - at.byte) as usize).min(buf.len());
            let chunk = self.read_aligned(at.byte, &mut buf[..want]);
            if chunk.is_empty() {
                break;
            }
            at.line += memchr::memchr_iter(b'\n', chunk).count() as u64;
            at.char += char_count(chunk);
            at.byte += chunk.len() as u64;
        }
        (at.line, at.char)
    }

    /// 返回第 `char` 个字符的（字节偏移，所在行号）；`char` 超出时取末尾。
    pub(super) fn locate_char(&self, char: u64) -> (u64, u64) {
        let char = char.min(self.chars);
        let mut at = self.checkpoint_by(|c| c.char <= char);
        // 目标在超长行内部时，从行内最近的位置记录开始读。
        let i = self.marks.partition_point(|m| m.char <= char);
        if let Some(mark) = i.checked_sub(1).map(|i| self.marks[i])
            && mark.byte > at.byte
        {
            at = mark;
        }
        let mut buf = [0u8; PROBE];

        while at.char < char {
            let chunk = self.read_aligned(at.byte, &mut buf);

            if chunk.is_empty() {
                break;
            }

            let need = (char - at.char) as usize;
            let chars = char_count(chunk) as usize;
            let take = if chars > need {
                byte_of_char(chunk, need)
            } else {
                chunk.len()
            };

            at.line += memchr::memchr_iter(b'\n', &chunk[..take]).count() as u64;
            at.char += need.min(chars) as u64;
            at.byte += take as u64;
        }

        (at.byte, at.line)
    }
}

/// 返回各段的分界字节偏移（含起点 0 和终点 `len`）。
///
/// 分界点从等分点后移到下一个换行之后，使每段都从行首开始；无法后移的分界点被舍弃。
fn segment_bounds(file: &Handle, base: u64, len: u64, count: u64) -> io::Result<Vec<u64>> {
    let mut bounds = vec![0];
    let mut buf = [0u8; PROBE];

    for k in 1..count {
        let last = *bounds.last().expect("至少有起点");
        let mut at = (len * k / count).max(last);

        while at < len {
            let n = file.read_full(base + at, &mut buf[..(len - at).min(PROBE as u64) as usize])?;

            if n == 0 {
                at = len;
                break;
            }

            if let Some(i) = memchr::memchr(b'\n', &buf[..n]) {
                at += i as u64 + 1;
                break;
            }

            at += n as u64;
        }

        if at < len && at > last {
            bounds.push(at);
        }
    }

    bounds.push(len);
    Ok(bounds)
}

/// 扫描内容中 `from..to`（字节偏移）这一段：设置检查点、统计换行和字符、找出最长的行、校验 UTF-8。
///
/// `from` 必须是行首。
pub(super) fn scan_segment(
    file: &Handle,
    base: u64,
    from: u64,
    to: u64,
    progress: Option<&ReadProgress>,
    mut digest: Option<(&mut Sha256, u64)>,
) -> io::Result<Segment> {
    // 相邻检查点至少相距 `CHECKPOINT_MIN_BYTES`，个数不超过这个上界：一次分配到位，不扩容。
    let mut checkpoints = Vec::with_capacity(((to - from) / CHECKPOINT_MIN_BYTES) as usize + 1);
    let mut last = Checkpoint {
        line: 0,
        byte: from,
        char: 0,
    };
    checkpoints.push(last);

    let mut segment = Segment {
        checkpoints,
        marks: Vec::new(),
        newlines: 0,
        chars: 0,
        end: from,
        utf8: true,
        first_crlf: None,
        longest_line: 0,
    };
    let mut buf = vec![0u8; SCAN_CHUNK];
    let mut line_start = from;

    while segment.end < to {
        let want = ((to - segment.end) as usize).min(SCAN_CHUNK);
        let n = file.read_full(base + segment.end, &mut buf[..want])?;

        if n == 0 {
            break;
        }

        let start = segment.end;
        // 读到的内容按 `CHUNK` 一块依次处理。
        let mut done = 0;
        while done < n {
            let size = (n - done).min(CHUNK);
            // 块尾被截断的多字节字符留给下一块，使每块都能单独校验和统计字符。
            let take = if n < SCAN_CHUNK && done + size == n {
                size
            } else {
                complete_prefix(&buf[done..done + size])
            };
            // 读满的内容末尾只剩不完整的字符：留给下一次读取。
            if take == 0 && done > 0 {
                break;
            }
            let take = take.max(1);
            let chunk = &buf[done..done + take];
            done += take;
            // 全是 ASCII 的块字符数等于字节数，不必逐字节数。
            let ascii = chunk.is_ascii();
            let valid = ascii || std::str::from_utf8(chunk).is_ok();
            let count = |bytes: &[u8]| {
                if ascii {
                    bytes.len() as u64
                } else if valid {
                    count_valid(bytes)
                } else {
                    char_count(bytes)
                }
            };
            let mut counted = 0;
            segment.utf8 &= valid;

            for i in memchr::memchr_iter(b'\n', chunk) {
                let at = segment.end + i as u64;
                segment
                    .first_crlf
                    .get_or_insert(i > 0 && chunk[i - 1] == b'\r');
                segment.longest_line = segment.longest_line.max(at - line_start);
                segment.newlines += 1;
                line_start = at + 1;

                let bytes = line_start - last.byte;
                if (segment.newlines - last.line >= CHECKPOINT_LINES
                    && bytes >= CHECKPOINT_MIN_BYTES)
                    || bytes >= CHECKPOINT_BYTES
                {
                    segment.chars += count(&chunk[counted..=i]);
                    counted = i + 1;
                    last = Checkpoint {
                        line: segment.newlines,
                        byte: line_start,
                        char: segment.chars,
                    };
                    segment.checkpoints.push(last);
                }
            }

            segment.chars += count(&chunk[counted..]);
            segment.end += take as u64;
            if let Some(progress) = progress {
                progress.add(take as u64);
            }

            // 块尾位于一行中间，且距这一行最近的记录已超过 `CHECKPOINT_BYTES`：在块尾记录位置。
            let recorded = segment
                .marks
                .last()
                .map_or(last.byte, |m| m.byte.max(last.byte));
            if segment.end > line_start && segment.end - recorded >= CHECKPOINT_BYTES {
                segment.marks.push(Checkpoint {
                    line: segment.newlines,
                    byte: segment.end,
                    char: segment.chars,
                });
            }
        }
        // 增长时从原末行行首重扫索引，已计入摘要的字节不能重复累加。
        if let Some((hash, previous)) = &mut digest {
            let skip = previous.saturating_sub(start);
            if skip < done as u64 {
                hash.update(&buf[skip as usize..done]);
            }
        }
    }

    segment.longest_line = segment.longest_line.max(segment.end - line_start);
    Ok(segment)
}
