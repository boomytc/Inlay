//! 「未提交的更改」中的查找：各段接成一份快照交给查找，选中的匹配交回它所在的那一段。

use super::*;
use inlay_core::Lines;

/// 合并差异的查找范围，全文只收录一次未变的上下文。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum FindScope {
    #[default]
    Changes,
    Before,
    After,
    Both,
}

impl FindScope {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Changes => t!("git-find-changes"),
            Self::Before => t!("git-find-before"),
            Self::After => t!("git-find-after"),
            Self::Both => t!("git-find-both"),
        }
    }
}

/// 一个可搜索片段在快照和原文中的起点，均按字符计。
struct Part {
    section: usize,
    side: usize,
    base: usize,
    source: std::ops::Range<usize>,
}

pub(super) struct FindText {
    generation: u64,
    text: Rope,
    parts: Vec<Part>,
    ends: Vec<usize>,
    // 每段每侧的片段索引，按原文位置递增。绘制一行时无需扫描所有改动。
    by_side: Vec<[Vec<usize>; 2]>,
}

/// 查找快照交给查找时用的「一侧」编号的起点：与差异两侧的编号（0、1）分开，后面加上内容的
/// 代数，内容变了查找重新开始。
const FIND_SIDE: usize = 2;

impl App {
    /// 在「未提交的更改」中推进一个时间片的查找，返回（标签的标识，当前匹配的选区）；当前标签
    /// 不是它时返回 `None`。
    ///
    /// 查找的是各段接成的快照（见 [`FindText`]），段的内容变了重新接、重新开始查找。
    pub(in crate::app) fn update_combined_find(&mut self) -> Option<(DocumentId, Selection)> {
        if !self.combined_active() {
            return None;
        }
        let tab = self.git.combined.as_mut()?;
        if tab
            .find
            .as_ref()
            .is_none_or(|f| f.generation != tab.generation)
        {
            tab.find = Some(find_text(&tab.sections, tab.generation, tab.scope));
            tab.found = None;
        }
        let token = FIND_SIDE + tab.generation as usize;
        let selection = tab
            .found
            .map_or_else(Selection::default, |(a, b)| Selection::new(a, b));
        let tab = self.git.combined.as_ref()?;
        let doc = self.editor.document(tab.doc)?;
        if self.bars.search.snapshot_side(doc) != Some(token) {
            self.bars.find.pending_jump = None;
        }
        let find = tab.find.as_ref()?;
        self.bars
            .search
            .update_snapshot_parts(doc, token, &find.text, &find.ends);
        Some((doc.id, selection))
    }

    pub(super) fn cycle_combined_scope(&mut self) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        tab.scope = match tab.scope {
            FindScope::Changes => FindScope::Before,
            FindScope::Before => FindScope::After,
            FindScope::After => FindScope::Both,
            FindScope::Both => FindScope::Changes,
        };
        tab.generation += 1;
        if let Some(i) = tab.current
            && let Body::Ready(view) = &mut tab.sections[i].body
        {
            view.read_selection = None;
        }
        self.search_changed();
    }

    /// 将一侧原文的字符位置换算成用于绘制查找结果的快照位置。
    pub(crate) fn combined_search_pos(&self, i: usize, side: usize, pos: usize) -> Option<usize> {
        let tab = self.combined_tab()?;
        let find = tab
            .find
            .as_ref()
            .filter(|f| f.generation == tab.generation)?;
        let doc = self.editor.document(tab.doc)?;
        if self.bars.search.snapshot_side(doc) != Some(FIND_SIDE + tab.generation as usize) {
            return None;
        }
        let indices = &find.by_side.get(i)?[side];
        let at = indices.partition_point(|&j| find.parts[j].source.start <= pos);
        let part = &find.parts[*indices.get(at.checked_sub(1)?)?];
        part.source
            .contains(&pos)
            .then(|| part.base + pos - part.source.start)
    }

    pub(crate) fn combined_match_side(&self) -> Option<usize> {
        let tab = self.combined_tab()?;
        let find = tab
            .find
            .as_ref()
            .filter(|f| f.generation == tab.generation)?;
        let (start, _) = self.bars.search.current_match()?;
        let n = find.parts.partition_point(|p| p.base <= start);
        Some(find.parts.get(n.checked_sub(1)?)?.side)
    }

    /// 选中查找快照中 `start..end` 处的匹配：展开它所在的段和折叠的未更改内容，标为选区，看不见
    /// 时滚到视口上部三分之一处。
    pub(in crate::app) fn combined_reveal_match(&mut self, start: usize, end: usize) {
        // 匹配所在的段正在折叠：先结束过渡，下面再展开它。
        self.finish_combined_fold(true);
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        let Some(find) = tab.find.as_ref() else {
            return;
        };
        let at = find.parts.partition_point(|p| p.base <= start);
        let Some(part) = at.checked_sub(1).and_then(|at| find.parts.get(at)) else {
            return;
        };
        let (i, side) = (part.section, part.side);
        let offset = (part.source.start + (start - part.base)).min(part.source.end);
        let range = (offset, (offset + (end - start)).min(part.source.end));
        tab.found = Some((start, end));
        self.reveal_combined_selection(i, side, range);
    }

    pub(super) fn reveal_combined_selection(
        &mut self,
        i: usize,
        side: usize,
        range: (usize, usize),
    ) {
        let Some(tab) = self.git.combined.as_mut() else {
            return;
        };
        tab.select_section(i);
        let section = &mut tab.sections[i];
        section.folded = false;
        let Body::Ready(view) = &mut section.body else {
            return;
        };
        view.read_selection = Some(inlay_editor::diff_view::ReadSelection { side, range });
        let text = &view.side(side).text;
        let (line, col) = text.pos_to_line_col(range.0);
        view.reveal_line(side, line);
        view.reveal_line(
            side,
            view.side(side)
                .text
                .char_to_line(range.1.saturating_sub(1).max(range.0)),
        );
        let row = view.row_of_col(side, line, col) as f64;
        let map = view.unified_map();
        let local = if view.is_unified() {
            map.pos_of(side, row)
        } else {
            map.aligned_pos(side, row)
        };
        let pos = self.combined_starts()[i] + self.combined_header_rows(i) + local;
        let scroll = self.combined_scroll();
        let (body, lh) = (self.combined_parts().body, self.fonts.line_height);
        let visible = f64::from(body.h / lh);
        // 查找条已独占一行，正文顶部只需留出吸顶的文件段头。
        let covered = f64::from(self.combined_section_height() / lh);
        if pos < scroll + covered || pos + 1.0 > scroll + visible {
            self.set_combined_scroll((pos - (visible / 3.0).max(covered)).max(0.0));
        }
        self.request_redraw();
    }
}

/// 在同一个文件内按阅读顺序拼接，旧侧改动排在对应新侧改动之前。
fn find_text(sections: &[Section], generation: u64, scope: FindScope) -> FindText {
    let mut text = Rope::new();
    let mut parts = Vec::new();
    let mut by_side = vec![[Vec::new(), Vec::new()]; sections.len()];
    for (section, item) in sections.iter().enumerate() {
        let Body::Ready(view) = &item.body else {
            continue;
        };
        if view.shows_visual_media() {
            continue;
        }
        let mut push = |side: usize, lines: std::ops::Range<usize>| {
            let src = view.side(side);
            if src.missing || lines.is_empty() {
                return;
            }
            let source = src.text.line_to_char(lines.start)..src.text.line_to_char(lines.end);
            if source.is_empty() {
                return;
            }
            let end = text.len_chars();
            if end > 0 && !matches!(text.get_char(end - 1), Some('\n' | '\r')) {
                text.insert(end, "\n");
            }
            by_side[section][side].push(parts.len());
            parts.push(Part {
                section,
                side,
                base: text.len_chars(),
                source: source.clone(),
            });
            text.append(src.text.slice(source).into());
        };
        match scope {
            FindScope::Before => push(LEFT, 0..view.old.text.len_lines()),
            FindScope::After => push(RIGHT, 0..view.new.text.len_lines()),
            FindScope::Changes | FindScope::Both => {
                let mut line = 0;
                for hunk in &view.hunks {
                    if scope == FindScope::Both {
                        push(RIGHT, line..hunk.new.start);
                    }
                    push(LEFT, hunk.old.clone());
                    push(RIGHT, hunk.new.clone());
                    line = hunk.new.end;
                }
                if scope == FindScope::Both {
                    push(RIGHT, line..view.new.text.len_lines());
                }
            }
        }
    }
    let ends = parts.iter().map(|p| p.base + p.source.len()).collect();
    FindText {
        generation,
        text,
        parts,
        by_side,
        ends,
    }
}
