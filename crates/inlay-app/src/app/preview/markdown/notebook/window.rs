//! 窗格只持有视口附近的阅读块。全局查找和跨批次选区使用单元格索引定位。
use super::*;

impl Reader {
    fn align_text(&self, laid: &mut laid::Laid) {
        let Some(lookup) = self.lookup.as_ref() else {
            return;
        };
        let mut current = None;
        let mut chars = 0;
        for ((range, start), entry) in laid.ranges.iter().zip(&mut laid.starts).zip(&laid.blocks) {
            if current != Some(range.start) {
                let Some(i) = self.index.part_at(range.start) else {
                    continue;
                };
                chars = lookup.start(i);
                current = Some(range.start);
            }
            *start = chars;
            chars += entry.block.chars;
        }
        laid.chars = lookup.chars();
    }
}

impl MarkdownPreview {
    /// 滚动到预留范围边缘才准备新窗口。后台工作期间合并滚动，下一次读取直接定位最新视口。
    pub(in crate::app::preview::markdown) fn next_notebook_window(&mut self) -> bool {
        let Some(reader) = self.notebook.as_ref() else {
            return false;
        };
        let y = self.scroll();
        if self.pending.is_some()
            || self.layout.is_none()
            || !reader.geometry.needs(&reader.window, y, self.area.h)
            || reader.geometry.window(&reader.index, &reader.view, y) == reader.window
        {
            return false;
        }
        if self.selection.is_some_and(|(a, b)| a != b) {
            self.index_notebook();
        }
        true
    }

    pub(crate) fn turning_page(&self) -> bool {
        self.notebook.as_ref().is_some_and(|reader| reader.moving)
    }

    pub(crate) fn notebook_origin(&self) -> f32 {
        self.notebook
            .as_ref()
            .map_or(0.0, |reader| reader.geometry.top(reader.window.start))
    }

    /// 换批后保留上次的单元格和相对高度。拖到底部时紧贴末尾。
    pub(crate) fn place_notebook(&mut self, laid: &mut laid::Laid, pad: f32) -> f32 {
        let old = self.scroll();
        let bottom = old > 0.0 && old >= self.max_scroll() - 0.5;
        let Some(reader) = self.notebook.as_mut() else {
            return 0.0;
        };
        reader.moving = false;
        if !reader.geometry.windowed() {
            return 0.0;
        }
        let mut measured = Vec::with_capacity(reader.window.len() + 1);
        let mut prev = None;
        for (range, top) in laid.ranges.iter().zip(&laid.tops) {
            if prev != Some(range.start) {
                measured.push(*top);
                prev = Some(range.start);
            }
        }
        measured.push(laid.height);
        let anchor = reader.geometry.at(old - pad);
        let before = reader.geometry.top(anchor);
        let last = reader.geometry.count();
        let geometry = Arc::make_mut(&mut reader.geometry);
        geometry.measure(reader.window.start, &measured);
        laid.height = geometry.top(last);
        reader.align_text(laid);
        let max = (laid.height + 2.0 * pad - self.area.h).max(0.0);
        let y = if let Some(at) = reader.jump.filter(|i| reader.window.contains(i)) {
            reader.jump = None;
            reader.geometry.top(at) + pad - self.area.h / 3.0
        } else if bottom && reader.window.end == last {
            max
        } else {
            old + (reader.geometry.top(anchor) - before)
        };
        let scroll = y.clamp(0.0, max);
        self.set_scroll(scroll);
        scroll - old
    }

    /// 首次全局查找、全选或选区离开当前批次时才建立正文位置索引。
    pub(in crate::app::preview::markdown) fn index_notebook(&mut self) {
        let Some(reader) = self
            .notebook
            .as_mut()
            .filter(|r| r.geometry.windowed() && r.lookup.is_none())
        else {
            return;
        };
        let Some(laid) = self.layout.as_mut() else {
            return;
        };
        let old = self.selection.map(|(a, b)| {
            let locate = |at: usize| {
                let i = laid.starts.partition_point(|&s| s <= at).saturating_sub(1);
                (
                    i,
                    at.saturating_sub(laid.starts.get(i).copied().unwrap_or(0)),
                )
            };
            (locate(a), locate(b))
        });
        reader.lookup = Some(Arc::new(TextIndex::new(&reader.index, &reader.view)));
        reader.align_text(laid);
        if let Some((a, b)) = old {
            let at = |(i, d): (usize, usize)| laid.starts.get(i).copied().unwrap_or(0) + d;
            self.selection = Some((at(a), at(b)));
        }
    }

    pub(crate) fn notebook_text(&self) -> Option<&str> {
        Some(self.notebook.as_ref()?.lookup.as_ref()?.text())
    }

    /// 当前窗口内的选区沿用实际排版文字，横跨窗口时才用全局索引。
    pub(in crate::app::preview::markdown) fn notebook_selection(
        &self,
        from: usize,
        to: usize,
    ) -> Option<String> {
        let reader = self.notebook.as_ref()?;
        let index = reader.lookup.as_ref()?;
        if from >= index.start(reader.window.start) && to <= index.start(reader.window.end) {
            return None;
        }
        Some(index.text().chars().skip(from).take(to - from).collect())
    }

    /// 不在当前批次中的查找结果直接按索引跳转，无需依次展开前面的内容。
    pub(in crate::app::preview::markdown) fn seek_notebook(&mut self, from: usize) -> bool {
        let Some(reader) = self.notebook.as_mut() else {
            return false;
        };
        let Some(index) = reader.lookup.as_ref() else {
            return false;
        };
        let part = index.part(from);
        if reader.window.contains(&part) {
            return false;
        }
        let y = reader.geometry.top(part);
        reader.jump = Some(part);
        self.scroll_to(y);
        true
    }
}
