//! 命令面板（`⇧⌘P`）。
//!
//! 命令面板与快速打开共用同一张卡片：输入框以 `>` 开头时列出命令，否则列出文件。
//! 命令列表和快捷键都来自键位表。本模块同时提供命令、符号两种列表共用的模糊匹配函数
//! [`needle`] 和 [`rate`]。

use super::*;
use crate::keymap::{self, Action};

fn has_number(query: &str) -> bool {
    query
        .chars()
        .any(|c| c.is_ascii_digit() || "一二三四五六七八九".contains(c))
}

/// 命令面板列出的命令列表。
///
/// 内容是键位表中 `in_palette` 为真的动作，顺序与键位表一致；快捷键取自键位表。
pub fn palette() -> &'static [Action] {
    static LIST: std::sync::OnceLock<Vec<Action>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        keymap::ACTIONS
            .iter()
            .copied()
            .filter(|a| a.in_palette())
            .collect()
    })
}

/// 在命令面板里按 `query` 查找可执行的命令，返回 [`palette`] 中各项的下标，按匹配度从高到低
/// 排列；`query` 为空白时按声明顺序返回全部命令。
///
/// 对同一条命令，同时尝试本地化的名称和英文原名，取更靠前的那一侧。支持按空白分词的多词与
/// 词边界匹配。
pub fn search_palette(query: &str) -> Vec<usize> {
    if query.trim().is_empty() {
        return (0..palette().len()).collect();
    }

    let mut scored: Vec<(u32, usize)> = palette()
        .iter()
        .enumerate()
        .filter_map(|(i, action)| {
            let best = [action.title(), action.english()]
                .into_iter()
                .filter_map(|text| rate_query(query, text))
                .min()?;
            Some((best, i))
        })
        .collect();
    scored.sort();
    scored.into_iter().map(|(_, i)| i).collect()
}

/// 将查询串规范化为字符序列：转为小写，并去掉空白字符。
pub(in crate::app) fn needle(query: &str) -> Vec<char> {
    query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 将 `text` 拆分为去掉空白的小写字符序列、对应的原文字符下标，以及是否为词边界（首字符、
/// 分隔符后或驼峰大写跳变处）。
fn boundary_chars(text: &str) -> Vec<(char, usize, bool)> {
    let mut out = Vec::new();
    let mut at_boundary = true;
    let mut prev_lower = false;
    for (orig_idx, ch) in text.chars().enumerate() {
        if ch.is_whitespace() {
            at_boundary = true;
            prev_lower = false;
            continue;
        }
        let boundary = at_boundary || (prev_lower && ch.is_uppercase());
        let is_sep = matches!(ch, '/' | '\\' | '_' | '-' | '.');
        for lower in ch.to_lowercase() {
            out.push((lower, orig_idx, boundary));
        }
        at_boundary = is_sep;
        prev_lower = ch.is_lowercase();
    }
    out
}

/// 分散命中的基础阈值：低于该值表示连续命中，不低于该值表示分散子序列命中。
const SCATTERED_BASE: u32 = 1000;
/// 允许运行完整边界 DP 对齐的最大模式长度与文本长度，避免超长输入拖慢响应。
const DP_MAX_NEEDLE: usize = 64;
const DP_MAX_HAY: usize = 512;

fn rate_and_positions(needle: &[char], hay: &[(char, usize, bool)]) -> Option<(u32, Vec<usize>)> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }

    // 优先尝试连续匹配：词边界处起点排在非词边界起点之前，均低于 `SCATTERED_BASE`。
    let mut best_contiguous: Option<(u32, usize)> = None;
    for at in 0..=hay.len() - needle.len() {
        if hay[at..at + needle.len()]
            .iter()
            .map(|h| h.0)
            .eq(needle.iter().copied())
        {
            let boundary = hay[at].2;
            let score = if boundary {
                (at as u32).min(499)
            } else {
                500 + (at as u32).min(499)
            };
            if best_contiguous.is_none_or(|(best, _)| score < best) {
                best_contiguous = Some((score, at));
            }
        }
    }
    if let Some((score, at)) = best_contiguous {
        let positions = hay[at..at + needle.len()].iter().map(|h| h.1).collect();
        return Some((score, positions));
    }

    // 快速子序列可行性检查。
    {
        let mut rest = hay.iter();
        for c in needle {
            rest.find(|h| h.0 == *c)?;
        }
    }

    if needle.len() > DP_MAX_NEEDLE || hay.len() > DP_MAX_HAY {
        let mut rest = hay.iter();
        let mut first = None;
        let mut positions = Vec::with_capacity(needle.len());
        for (k, c) in needle.iter().enumerate() {
            let item = rest.find(|h| h.0 == *c)?;
            if k == 0 {
                first = Some(item.1);
            }
            positions.push(item.1);
        }
        return Some((SCATTERED_BASE + first.unwrap_or(0) as u32, positions));
    }

    // 使用动态规划在分散匹配中选择优先贴合词边界与连续片段的位置序列。
    let m = needle.len();
    let n = hay.len();
    let mut prev_cost = vec![u32::MAX; n];
    let mut back = vec![vec![usize::MAX; n]; m];
    for j in 0..n {
        if hay[j].0 == needle[0] {
            let boundary_penalty = if hay[j].2 { 0 } else { 14 };
            prev_cost[j] = (j as u32).min(200) * 2 + boundary_penalty;
        }
    }

    for k in 1..m {
        let mut next_cost = vec![u32::MAX; n];
        let mut best_prev_cost = u32::MAX;
        let mut best_prev_idx = usize::MAX;
        for j in 0..n {
            if hay[j].0 == needle[k] {
                let mut chosen: Option<(u32, usize)> = None;
                if j > 0 && prev_cost[j - 1] < u32::MAX {
                    chosen = Some((prev_cost[j - 1], j - 1));
                }
                if best_prev_cost < u32::MAX {
                    let gap = j - best_prev_idx - 1;
                    let step_cost = if gap == 0 {
                        0
                    } else {
                        (gap as u32).min(40) * 4 + if hay[j].2 { 2 } else { 16 }
                    };
                    let cand = (best_prev_cost.saturating_add(step_cost), best_prev_idx);
                    if chosen.is_none_or(|(best, _)| cand.0 < best) {
                        chosen = Some(cand);
                    }
                }
                if let Some((cost, pred)) = chosen {
                    next_cost[j] = cost;
                    back[k][j] = pred;
                }
            }
            if prev_cost[j] < best_prev_cost {
                best_prev_cost = prev_cost[j];
                best_prev_idx = j;
            }
        }
        prev_cost = next_cost;
    }

    let (end_j, &raw_score) = prev_cost
        .iter()
        .enumerate()
        .filter(|(_, c)| **c < u32::MAX)
        .min_by_key(|(j, c)| (**c, *j))?;

    let mut positions = Vec::with_capacity(m);
    let mut cur = end_j;
    for k in (0..m).rev() {
        positions.push(hay[cur].1);
        cur = back[k][cur];
    }
    positions.reverse();
    Some((SCATTERED_BASE + raw_score, positions))
}

/// 返回 `needle` 与 `text` 的匹配得分，得分越小匹配度越高；不匹配时返回 `None`。
///
/// 得分规则：连续出现且起点为词边界时得分 `0..499`，非词边界连续出现时为 `500..999`；
/// 分散子序列命中时为 `1000` 起，优先贴合词边界与连续字母片段。
pub(in crate::app) fn rate(needle: &[char], text: &str) -> Option<u32> {
    if needle.is_empty() {
        return None;
    }
    let hay = boundary_chars(text);
    rate_and_positions(needle, &hay).map(|(score, _)| score)
}

/// 多词与词边界感知的查询打分（按空白切分多个词，全部命中才返回得分）。
pub(in crate::app) fn rate_query(query: &str, text: &str) -> Option<u32> {
    let tokens: Vec<Vec<char>> = query
        .split_whitespace()
        .map(needle)
        .filter(|n| !n.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let hay = boundary_chars(text);
    let mut contiguous = true;
    let mut total = 0_u32;
    for tok in &tokens {
        let (score, _) = rate_and_positions(tok, &hay)?;
        if score >= SCATTERED_BASE {
            contiguous = false;
        }
        total = total.saturating_add(score);
    }
    if contiguous {
        Some((total / tokens.len() as u32).min(SCATTERED_BASE - 1))
    } else {
        Some(SCATTERED_BASE + total)
    }
}

/// 返回 `needle` 在 `text` 里命中的字符下标，面板据此把这些字符标出来。
///
/// 下标按 `text` 原文计算，升序排列，与 [`rate`] 使用同一对齐结果；不命中时为空。
pub(in crate::app) fn matched(needle: &[char], text: &str) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let hay = boundary_chars(text);
    let mut out = rate_and_positions(needle, &hay).map_or_else(Vec::new, |(_, pos)| pos);
    out.dedup();
    out
}

/// 返回按空白切分后的多词查询在 `text` 里命中的字符下标（升序去重）。
pub(in crate::app) fn matched_query(query: &str, text: &str) -> Vec<usize> {
    let tokens: Vec<Vec<char>> = query
        .split_whitespace()
        .map(needle)
        .filter(|n| !n.is_empty())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    let hay = boundary_chars(text);
    let mut all = Vec::new();
    for tok in &tokens {
        let Some((_, pos)) = rate_and_positions(tok, &hay) else {
            return Vec::new();
        };
        all.extend(pos);
    }
    all.sort_unstable();
    all.dedup();
    all
}

impl App {
    /// 命令面板里查询（去掉开头的 `>`）在命令名 `text` 里命中的字符下标：画的时候标出来。
    pub(crate) fn palette_matched(&self, text: &str) -> Vec<usize> {
        matched_query(
            self.overlays.picker.input.text().trim_start_matches('>'),
            text,
        )
    }

    /// 打开命令面板（`⇧⌘P`）。
    ///
    /// 命令面板即预填 `>` 的快速打开；删除 `>` 后回到文件列表。
    pub(in crate::app) fn open_palette(&mut self) {
        self.finish_name_input();
        self.overlays.picker.places = None;
        self.overlays.picker.branch_rows = None;
        self.overlays.picker.location_rows = None;
        self.overlays.picker.folders = false;
        self.overlays.picker.recent_files = false;
        self.overlays.picker.languages = false;
        self.overlays.picker.python = None;
        self.overlays.picker.notices = false;
        self.overlays.picker.vim_list = None;
        self.overlays.picker.git_forge = None;
        self.overlays.picker.remote = None;
        self.overlays.picker.open = true;
        self.overlays.picker.doc = self.editor.active().map(|d| d.id);
        self.overlays.picker.input.set_text(">");
        // 光标放在 `>` 之后，输入的字符作为命令查询，而不是替换 `>`。
        self.overlays.picker.input.set_caret(1, false);
        self.overlays.picker.selected = 0;
        self.overlays.picker.scroll = 0.0;
        self.overlays.picker.select_run = None;
        self.overlays.picker.select_urgency = 1.0;
        self.overlays.picker.pill_snap = true;
        self.focus = Focus::Picker;
        self.picker_refresh();
        self.relayout();
        self.reset_blink();
        self.request_redraw();
    }

    /// 切换命令面板（`⇧⌘P`、F1）：已显示命令列表时关闭，否则打开。
    pub(super) fn toggle_palette(&mut self) {
        if self.overlays.picker.open && self.picker_lists_commands() {
            self.close_picker();
        } else {
            self.open_palette();
        }
    }

    /// 是否正在列出命令：快速打开的输入框以 `>` 开头（见 [`App::picker_in_text_mode`]）。
    pub(crate) fn picker_lists_commands(&self) -> bool {
        self.picker_in_text_mode() && self.overlays.picker.input.text().starts_with('>')
    }

    /// 按当前查询刷新命令列表；查询为空时，最近执行过的命令排在最前。
    pub(in crate::app) fn palette_refresh(&mut self) {
        let query = self
            .overlays
            .picker
            .input
            .text()
            .trim_start_matches('>')
            .to_owned();
        // 进入编号列表后可用方向键选择，也可直接输入编号。
        let expanded =
            palette()
                .iter()
                .filter_map(|a| a.numbered())
                .find_map(|(members, title)| {
                    let number = query.trim().strip_prefix(title)?.trim();
                    Some((members, number))
                });
        let mut hits = if let Some((members, number)) = expanded {
            members
                .iter()
                .enumerate()
                .filter(|(i, _)| number.is_empty() || (i + 1).to_string() == number)
                .filter_map(|(_, a)| palette().iter().position(|item| item == a))
                .collect()
        } else {
            search_palette(&query)
        };
        // 关着的模块的命令不列出来。
        hits.retain(|&i| self.action_available(palette()[i]));
        self.overlays.picker.recent = 0;
        if query.trim().is_empty() {
            let recent: Vec<usize> = self
                .history
                .commands
                .iter()
                .filter(|&&a| self.action_available(a))
                .filter_map(|&a| palette().iter().position(|&e| e == a))
                .collect();
            hits.retain(|i| !recent.contains(i));
            self.overlays.picker.recent = recent.len();
            hits.splice(0..0, recent);
        }
        if expanded.is_none() && !has_number(&query) {
            let recent = self.overlays.picker.recent;
            let mut seen = Vec::new();
            let mut pos = 0;
            hits.retain(|&i| {
                pos += 1;
                if pos <= recent {
                    return true;
                }
                let Some((members, _)) = palette()[i].numbered() else {
                    return true;
                };
                if seen.contains(&members[0]) {
                    return false;
                }
                seen.push(members[0]);
                true
            });
        }
        self.overlays.picker.hits = hits;
    }

    pub(crate) fn palette_family(&self, row: usize, action: Action) -> Option<&'static str> {
        let picker = &self.overlays.picker;
        let (_, title) = action.numbered()?;
        let query = picker.input.text().trim_start_matches('>').trim();
        (row >= picker.recent && query != title && !has_number(query)).then_some(title)
    }

    /// 执行选中的命令：关闭面板，并将该命令记为最近执行（最多保留 5 条）。
    pub(in crate::app) fn palette_accept(&mut self) {
        let Some(&action) = self
            .overlays
            .picker
            .hits
            .get(self.overlays.picker.selected)
            .and_then(|&i| palette().get(i))
        else {
            return;
        };
        if let Some(title) = self.palette_family(self.overlays.picker.selected, action) {
            let picker = &mut self.overlays.picker;
            let text = format!(">{title}");
            picker.input.set_text(&text);
            picker.input.set_caret(text.len(), false);
            picker.selected = 0;
            picker.scroll = 0.0;
            self.picker_refresh();
            self.request_redraw();
            return;
        }
        self.close_picker();
        self.history.commands.retain(|&a| a != action);
        self.history.commands.insert(0, action);
        self.history.commands.truncate(5);
        self.run_action(action);
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests;
