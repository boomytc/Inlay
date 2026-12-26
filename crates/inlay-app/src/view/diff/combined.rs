//! 「未提交的更改」标签的绘制：顶部的工具栏，各段的段头和差异，视口顶边所在那一段的段头
//! 吸顶，以及滚动条上每处更改的位置。
//!
//! 各段的差异按差异标签的方式绘制：把露出来的那一段换进标签（`App::draw_combined_section`），
//! 只绘制正文，不绘制差异的标题栏。

use super::*;
use crate::app::git::DiffKind;
use crate::app::git::combined::{Body, CombinedHit, SECTION_ROW, Section};
use crate::layout::{GIT_LANE, Ruler, editor_content_height};
use crate::view::workspace::sidebar::git_color;
use cpui_render::{Font, Stroke};

/// 段与段之间斜线纹的线距（逻辑像素，取自调参）：够疏，不显得杂乱。
const HATCH: f32 = 6.0;
/// 段头上文件图标的左边离段头左边缘的距离（逻辑像素），左边让出折叠箭头。
const ICON_X: f32 = 30.0;
/// 段头上文件名的左边离段头左边缘的距离（逻辑像素）：「正在比较」与它对齐。
const NAME_X: f32 = ICON_X + icons::FILE_WIDTH + 8.0;
/// 段头右端的统计离右边缘的距离（逻辑像素）：让出滚动条和概览标尺。
const END_PAD: f32 = 20.0;
/// 段头上统计之间的间距（逻辑像素）。
const STAT_GAP: f32 = 8.0;
/// 段头上至少留给文件名的宽度（逻辑像素），统计和原因在此之外截短。
const NAME_MIN: f32 = 120.0;

/// 绘制第 `index` 个文档（「未提交的更改」标签）。
pub(in crate::view) fn draw_combined(app: &mut App, frame: &mut Frame<'_>, index: usize) {
    let parts = app.combined_parts();
    let palette = std::sync::Arc::clone(&app.palette);
    let p = &*palette;
    let lh = app.fonts.line_height;
    let scroll = app.editor.documents[index].scroll_line.max(0.0);
    let starts = app.combined_starts();
    let mut hits: Vec<(Rect, CombinedHit)> = Vec::new();
    let mut section_hits = Vec::new();
    let count = app.combined_tab().map_or(0, |t| t.sections.len());
    let y_of = |row: f64| parts.body.y + ((row - scroll) * f64::from(lh)) as f32;
    app.note_combined_hover();

    app.diff.media.combined_canvases.clear();
    let current = (0..count).rfind(|&i| starts[i] + f64::from(app.combined_gap(i) / lh) < scroll);
    for i in 0..count {
        let (top, bottom) = (y_of(starts[i]), y_of(starts[i + 1]));
        if bottom <= parts.body.y || top >= parts.body.bottom() {
            continue;
        }
        // 先画差异，段头画在上面。段头露出来而正文还在视口外（段头刚从底边上来）时不画正文：
        // 正文没有露出的部分，换进标签时会按整个正文区从这一段的开头画，盖在上一段上。
        let mut diff_hits = Vec::new();
        if let Some((full_rect, clip_rect)) = app.combined_media_full_rect(&starts, i) {
            let sec_id = app
                .combined_tab()
                .and_then(|t| t.sections.get(i))
                .map_or(0, |s| s.id);
            app.draw_combined_section(i, |app| {
                draw_media_section_body(
                    app,
                    frame,
                    (index, sec_id),
                    full_rect,
                    clip_rect,
                    &mut diff_hits,
                )
            });
        } else if app.combined_section_area(i).is_some() {
            app.update_combined_blame(i);
            app.draw_combined_section(i, |app| {
                draw_section_body(app, frame, (index, i), &mut diff_hits)
            });
        }
        section_hits.push((i, diff_hits));
        let Some(section) = app.combined_tab().and_then(|t| t.sections.get(i)) else {
            continue;
        };
        if let (false, Body::Waiting) = (section.folded, &section.body) {
            let row = Rect::new(
                parts.body.x,
                y_of(starts[i] + app.combined_header_rows(i)),
                parts.body.w,
                lh,
            );
            let text = t!("git-combined-comparing");
            ui_text(
                frame,
                app,
                row.x + NAME_X,
                row,
                text,
                p.text_dim,
                parts.body,
            );
        }
        let header = Rect::new(parts.body.x, top, parts.body.w, app.combined_header(i));
        draw_section_header(app, frame, i, header, parts.body, false, &mut hits);
    }

    // 视口顶边所在那一段的段头已经滚出去时，贴在顶边，看得出正在看哪个文件。段头的那一行
    // 还没滚过顶边（顶边落在它上面的间隔里）时不贴：贴上的一份会和它本身叠在一起。
    if let Some(i) = current {
        // 下一段的间隔上来时把它顶上去。
        let next = y_of(starts[i + 1]);
        let height = app.combined_section_height();
        let y = (next - height).min(parts.body.y);
        let header = Rect::new(parts.body.x, y, parts.body.w, height);
        draw_section_header(app, frame, i, header, parts.body, true, &mut hits);
    }

    if count == 0 {
        let row = Rect::new(parts.body.x, parts.body.y + 24.0, parts.body.w, lh);
        let text = t!("git-combined-empty");
        let w = frame.measure(Font::ui(app.fonts.ui), text);
        let x = row.x + (row.w - w) / 2.0;
        ui_text(frame, app, x, row, text, p.text_muted, parts.body);
    }

    draw_toolbar(app, frame, parts.toolbar, &mut hits);
    draw_combined_scrollbar(app, frame, index, parts.body, &starts);
    // 段头上的按钮叠在差异上面：先列出的先命中。
    hits.reverse();
    app.hits.combined = hits;
    if let Some(tab) = app.git.combined.as_mut() {
        tab.section_hits = section_hits;
    }
}

/// 绘制换进标签的第 `section` 段差异（第 `index` 个文档）的正文和逐行追溯一栏（见
/// [`draw_diff`]，不含标题栏、滚动条和吸顶的行）。
///
/// 悬停在这一段的部件上时临时换成差异自己的悬停目标，展开按钮、追溯一格的高亮照常绘制。
fn draw_section_body(
    app: &mut App,
    frame: &mut Frame<'_>,
    (index, section): (usize, usize),
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let Some(mut view) = app.editor.documents[index].take_diff() else {
        return;
    };
    let hovered = app.combined_tab().and_then(|t| t.hovered) == Some(section);
    let hover = app.pointer.hover;
    if !hovered {
        app.pointer.hover = Hover::None;
    }
    let parts = app.diff_parts(&view);
    let doc = &app.editor.documents[index];
    let visible = f64::from(parts.body.h / app.fonts.line_height);
    let pos = doc.scroll_line.max(0.0);
    let scroll = Scroll {
        rows: [
            view.side_scroll(LEFT, pos, visible),
            view.side_scroll(RIGHT, pos, visible),
        ],
        x: doc.scroll_x,
    };
    let rows = visible_rows(scroll.rows[RIGHT], parts.body.h, app.fonts.line_height);
    let mut edit = edit_state(app, &view, new_lines(&view, rows));
    edit.searched = None;
    if app.layout.search.h > 0.0 {
        edit.combined_search = Some(section);
        if let Some(selection) = view.read_selection
            && let Some(base) = app.combined_search_pos(section, selection.side, selection.range.0)
            && app.bars.search.current_match()
                == Some((base, base + selection.range.1.abs_diff(selection.range.0)))
        {
            edit.read = None;
        }
    }
    let id = app.editor.documents[index].id;
    let key = app
        .combined_tab()
        .and_then(|t| t.sections.get(section))
        .map(|s| s.id);
    // 这一段正在展开、折叠未更改的内容：同差异标签的过渡。滚动时照常绘制：各段的位置
    // （`App::combined_starts`）一直按过渡中的高度算，两边要一致。
    let shift = (app.motion.diff_fold.as_ref())
        .filter(|m| m.doc == id && m.section == key && view.is_open(m.gap))
        .map(|m| FoldShift {
            rows: m.rows.clone(),
            hidden: m.hidden(app.fonts.line_height),
            line_height: app.fonts.line_height,
        });
    let scroll = (scroll, shift.as_ref());
    let drawn = draw_body(app, frame, &mut view, &parts, scroll, pos, &edit, hits);
    if let Some(key) = key {
        let blame = |side| crate::app::git::blame::BlameKey::Section(id, key, side);
        blame::draw(app, frame, (blame, &view), &parts, &drawn, hits);
    }
    hits.extend(split::hit(&parts));
    app.pointer.hover = hover;
    app.editor.documents[index].set_diff(Some(view));
}

/// 绘制换进标签的媒体段正文（按完整限高矩形排版并裁切到视口，避免半滚出视口时缩放变形）。
fn draw_media_section_body(
    app: &mut App,
    frame: &mut Frame<'_>,
    (index, section_id): (usize, u32),
    full_rect: Rect,
    clip_rect: Rect,
    hits: &mut Vec<(Rect, DiffTarget)>,
) {
    let Some(view) = app.editor.documents[index].take_diff() else {
        return;
    };
    let hovered = app
        .combined_tab()
        .and_then(|t| t.hovered.and_then(|i| t.sections.get(i)))
        .is_some_and(|s| s.id == section_id);
    let hover = app.pointer.hover;
    if !hovered {
        app.pointer.hover = Hover::None;
    }
    super::media::draw_combined_body(app, frame, &view, section_id, full_rect, clip_rect, hits);
    app.pointer.hover = hover;
    app.editor.documents[index].set_diff(Some(view));
}

/// 绘制第 `i` 段的段头（在 `rect`，裁到 `clip`），排法同提交视图的文件行：左边是折叠箭头、
/// 文件图标、文件名和所在目录，右边是增删行数（不显示内容时是原因）和状态字母；悬停时增删行数
/// 左边出现「打开文件」和「在差异标签中打开」。`pinned` 为真时是吸顶的那一份，分隔线画在下面。
fn draw_section_header(
    app: &App,
    frame: &mut Frame<'_>,
    i: usize,
    rect: Rect,
    clip: Rect,
    pinned: bool,
    hits: &mut Vec<(Rect, CombinedHit)>,
) {
    let Some(section) = app.combined_tab().and_then(|t| t.sections.get(i)) else {
        return;
    };
    let p = &*app.palette;
    // 不吸顶时上面是与上一段之间的间隔；第一段的间隔在滚动范围之上，看不见，不画。
    let rect = if pinned {
        rect
    } else {
        let gap = Rect::new(rect.x, rect.y, rect.w, app.combined_gap(i));
        if i > 0 {
            draw_gap(frame, p, gap, clip);
        }
        Rect::new(rect.x, gap.bottom(), rect.w, app.combined_section_height())
    };
    let clip = rect.intersect(clip);
    if clip.h <= 0.0 {
        return;
    }
    let hovered = |hit| app.pointer.hover == Hover::Combined(hit);
    let active = hovered(CombinedHit::Header(i))
        || hovered(CombinedHit::Review(i))
        || hovered(CombinedHit::Note(i))
        || hovered(CombinedHit::OpenFile(i))
        || hovered(CombinedHit::OpenDiff(i))
        || hovered(CombinedHit::ToggleVisual(i));
    frame.surface(clip, p.editor_bg);
    if active {
        frame.rect(clip, p.hover);
    }
    if app.combined_tab().is_some_and(|tab| tab.current == Some(i)) {
        frame.rect_clipped(
            Rect::new(rect.x, rect.y + 6.0, 2.0, rect.h - 12.0),
            1.0,
            p.accent,
            clip,
        );
    }
    // 吸顶时下面一条分隔线，与下面滚动的内容分开。
    if pinned {
        let line = Rect::new(rect.x, rect.bottom() - 1.0, rect.w, 1.0);
        frame.rect_clipped(line, 0.0, p.separator, clip);
    }

    hits.push((rect.intersect(clip), CombinedHit::Header(i)));
    let stacked = rect.h > SECTION_ROW;
    let rect = Rect::new(rect.x, rect.y, rect.w, SECTION_ROW);
    let cy = icon_center_y(app, rect, app.fonts.ui);
    // 折叠、展开的过渡中箭头跟着正文转动。
    let angle = app.combined_section_open(i) * std::f32::consts::FRAC_PI_2;
    icons::chevron_turned(frame, (rect.x + 16.0, cy), 8.0, angle, p.text_muted, clip);
    let name = (section.path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut x = draw_file_icon(frame, p, (rect.x + ICON_X, cy), &name, clip) + 8.0;
    // 同一个文件可能同时有两段。先确定比较范围占用的位置，避免后面的增删行数挤掉它。
    let external = app.combined_commit().is_some_and(|c| c.external);
    if app.combined_commit().is_none() || external {
        let (label, color) = match section.kind {
            DiffKind::Staged => (t!("git-review-staged"), p.git_added),
            DiffKind::Unstaged => (t!("git-review-unstaged"), p.git_modified),
            DiffKind::Whole if section.change == inlay_git::Change::Conflicted => {
                (t!("git-review-conflict"), p.git_deleted)
            }
            DiffKind::Whole => (t!("git-review-worktree"), p.text_muted),
        };
        let small = app.fonts.ui_small;
        if stacked {
            let row = Rect::new(
                x,
                rect.bottom() - 4.0,
                (rect.right() - x - END_PAD).max(0.0),
                20.0,
            );
            let label = ellipsize(frame, label, small, row.w);
            ui_text_small(frame, app, x, row, &label, color, clip);
        } else {
            x = ui_text_small(frame, app, x, rect, label, color, clip) + 12.0;
        }
    }

    // 右端自右向左：状态字母、删除和新增的行数（为 0 的不写），不显示内容时是原因。
    let small = app.fonts.ui_small;
    let mut right = rect.right() - END_PAD;
    let mut texts = vec![(
        section.change.letter().to_string(),
        git_color(p, section.change),
    )];
    if let Some(mode) = section.object_mode() {
        texts.push((mode.to_owned(), p.text_dim));
    }
    let (is_svg, svg_visual, is_media_section, media_badge, media_delta) = match &section.body {
        Body::Ready(view) => {
            let is_svg = view.is_svg();
            let svg_visual = is_svg && view.shows_visual_media();
            let is_media = view.media.is_some();
            let show_media_meta = view
                .media
                .as_ref()
                .is_some_and(|m| m.kind != inlay_editor::diff_view::MediaDiffKind::Svg || m.visual);
            let badge = show_media_meta
                .then(|| {
                    view.media
                        .as_ref()
                        .and_then(crate::app::diff::media::media_combined_summary)
                })
                .flatten();
            let delta = show_media_meta
                .then(|| {
                    view.media
                        .as_ref()
                        .and_then(crate::app::diff::media::media_size_delta)
                })
                .flatten();
            (is_svg, svg_visual, is_media, badge, delta)
        }
        _ => (false, false, false, None, None),
    };
    match (&section.body, section.stats(), media_badge) {
        (Body::Skipped(reason), _, _) => {
            // 错误句截掉中间的否定词会改变含义。窄栏只显示状态，悬停再给出原文。
            let room =
                right - x - NAME_MIN - STAT_GAP - frame.measure(Font::ui(small), &texts[0].0);
            let label = if frame.measure(Font::ui(small), reason) <= room {
                reason.clone()
            } else {
                t!("git-review-unavailable", count = 1)
            };
            texts.push((label, p.text_dim));
        }
        (_, _, Some(badge)) => {
            if let Some((delta_text, delta)) = media_delta {
                let color = match delta.cmp(&0) {
                    std::cmp::Ordering::Greater => p.git_added,
                    std::cmp::Ordering::Less => p.git_deleted,
                    std::cmp::Ordering::Equal => p.text_dim,
                };
                texts.push((delta_text, color));
            }
            texts.push((badge, p.text_dim));
        }
        (_, Some((added, removed)), None) => {
            if removed > 0 {
                texts.push((format!("−{removed}"), p.git_deleted));
            }
            if added > 0 {
                texts.push((format!("+{added}"), p.git_added));
            }
        }
        _ => {}
    }
    for (text, color) in &texts {
        let room = (right - x - NAME_MIN).max(0.0);
        if room <= 0.0 {
            break;
        }
        let text = ellipsize(frame, text, small, room);
        right -= frame.measure(Font::ui(small), &text);
        ui_text_small(frame, app, right, rect, &text, *color, clip);
        right -= STAT_GAP;
    }
    // 媒体段始终显示「在差异标签中打开」（便于精细缩放/同步对比），SVG 段提供「视觉对比 / 源码差异」切换；
    // 其余文本段悬停时出现按钮。
    let y = rect.y + (rect.h - BUTTON) / 2.0;
    if let Some(tab) = app.combined_tab().filter(|_| section.reviewable()) {
        let hit = CombinedHit::Review(i);
        let done = tab.reviewed(section);
        let label = if done {
            t!("git-review-done")
        } else if tab.needs_review(section) {
            t!("git-review-again")
        } else {
            t!("git-review-mark")
        };
        let width = (frame.measure(Font::ui(small), label) + 16.0).ceil();
        let button = Rect::new(right - width, y, width, BUTTON);
        if button.x > x + 18.0 {
            right = button.x - 5.0;
            draw_button(frame, p, button, clip, hovered(hit), done);
            let ink = if done {
                p.accent
            } else if tab.needs_review(section) {
                p.git_modified
            } else {
                p.text_muted
            };
            ui_text_small(frame, app, button.x + 8.0, button, label, ink, clip);
            hits.push((button.intersect(clip), hit));
        }
    }
    if let Some(tab) = app.combined_tab().filter(|t| t.branch_notes().is_some()) {
        let marked = tab.review_note(section).is_some();
        let hit = CombinedHit::Note(i);
        let label = tab.note_button(section);
        let w = frame.measure(Font::ui(small), &label) + 14.0;
        let button = Rect::new(right - w, y, w, BUTTON);
        if button.x > x + NAME_MIN {
            right = button.x - 4.0;
            draw_button(frame, p, button, clip, hovered(hit), marked);
            ui_text_small(
                frame,
                app,
                button.x + 7.0,
                button,
                &label,
                if marked { p.warning } else { p.text_muted },
                clip,
            );
            hits.push((button.intersect(clip), hit));
        }
    }
    if is_svg {
        let hit = CombinedHit::ToggleVisual(i);
        let label = if svg_visual {
            t!("git-diff-media-source")
        } else {
            t!("git-diff-media-visual")
        };
        let bw = (frame.measure(Font::ui(small), label) + 14.0).round();
        let button = Rect::new(right - bw, y, bw, BUTTON);
        if button.x > x + NAME_MIN {
            right = button.x - 4.0;
            draw_button(frame, p, button, clip, hovered(hit), svg_visual);
            let ink = if svg_visual {
                p.accent
            } else if hovered(hit) {
                p.text
            } else {
                p.text_muted
            };
            ui_text_small(frame, app, button.x + 7.0, button, label, ink, clip);
            hits.push((button.intersect(clip), hit));
        }
    }
    if !external && (active || is_media_section) {
        let show: &[CombinedHit] = if active {
            &[CombinedHit::OpenDiff(i), CombinedHit::OpenFile(i)]
        } else {
            &[CombinedHit::OpenDiff(i)]
        };
        for &hit in show {
            let button = Rect::new(right - BUTTON, y, BUTTON, BUTTON);
            if button.x <= x + NAME_MIN {
                break;
            }
            right = button.x - 2.0;
            draw_button(frame, p, button, clip, hovered(hit), false);
            let color = if hovered(hit) { p.text } else { p.text_muted };
            match hit {
                CombinedHit::OpenFile(_) => icons::open_file(frame, center(button), color, clip),
                _ => icons::external(frame, center(button), color, clip),
            }
            hits.push((button.intersect(clip), hit));
        }
    }

    // 文件名，后面是仓库内的目录（淡色、小一号，过长时从中间截短）。
    let name_clip = Rect::new(x, rect.y, (right - 8.0 - x).max(0.0), rect.h).intersect(clip);
    let name = ellipsize(frame, &name, app.fonts.ui, name_clip.w);
    let end = ui_text(frame, app, x, rect, &name, p.text, name_clip);
    let dir = if let Some(from) = &section.from {
        let relative = |path: &std::path::Path| {
            app.git
                .root
                .as_deref()
                .and_then(|root| path.strip_prefix(root).ok())
                .unwrap_or(path)
                .display()
                .to_string()
        };
        Some(format!("{} → {}", relative(from), relative(&section.path)))
    } else {
        app.combined_commit()
            .map(|c| c.root.as_path())
            .or(app.git.root.as_deref())
            .and_then(|root| section.path.parent()?.strip_prefix(root).ok())
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.display().to_string())
    };
    if let Some(dir) = dir {
        let x = end + 6.0;
        let dir = ellipsize(frame, &dir, small, (name_clip.right() - x).max(0.0));
        ui_text_small(frame, app, x, rect, &dir, p.text_dim, name_clip);
    }
}

/// 返回工具栏和段头上按钮的悬停提示。跳过的段提供完整原因。
pub(in crate::view) fn tooltip(app: &App, hit: CombinedHit) -> Option<(Rect, String)> {
    use crate::keymap::Action;
    use crate::layout::with_key;
    let rect = app.hits.combined.iter().find(|(_, h)| *h == hit)?.0;
    let tip = match hit {
        CombinedHit::Scope => t!("git-find-switch").to_owned(),
        CombinedHit::More => t!("workspace-tip-more-actions").to_owned(),
        CombinedHit::NextUnread => t!("git-review-next").to_owned(),
        CombinedHit::Notes => t!("git-review-threads").to_owned(),
        CombinedHit::MergeReviewed => t!("git-review-merge").to_owned(),
        CombinedHit::Note(i) => {
            let tab = app.combined_tab()?;
            tab.review_note(tab.sections.get(i)?)
                .unwrap_or(t!("git-review-note"))
                .to_owned()
        }
        CombinedHit::Review(i) => {
            let tab = app.combined_tab()?;
            if tab.reviewed(tab.sections.get(i)?) {
                t!("git-review-unmark")
            } else {
                t!("git-review-mark")
            }
            .to_owned()
        }
        CombinedHit::OpenFile(_) => t!("git-combined-open-file").to_owned(),
        CombinedHit::OpenDiff(_) => t!("git-combined-open-diff").to_owned(),
        CombinedHit::ToggleVisual(i) => {
            let visual = app
                .combined_tab()
                .and_then(|t| t.sections.get(i))
                .is_some_and(|s| matches!(&s.body, Body::Ready(v) if v.shows_visual_media()));
            if visual {
                t!("git-diff-media-source").to_owned()
            } else {
                t!("git-diff-media-visual").to_owned()
            }
        }
        CombinedHit::Previous => with_key(
            t!("git-combined-previous"),
            Some(Action::PreviousDifference),
        ),
        CombinedHit::Next => with_key(t!("git-combined-next"), Some(Action::NextDifference)),
        CombinedHit::FoldFiles | CombinedHit::Collapse | CombinedHit::Layout => app
            .combined_tools()
            .into_iter()
            .find(|(tool, _)| *tool == hit)?
            .1
            .to_owned(),
        CombinedHit::View => with_key(
            t!("settings-git-combined-diff"),
            Some(Action::GitToggleCombinedDiff),
        ),
        CombinedHit::Header(i) => match &app.combined_tab()?.sections.get(i)?.body {
            Body::Skipped(reason) => reason.clone(),
            _ => return None,
        },
    };
    Some((rect, tip))
}

/// 进度和审阅操作优先。空间不足时整组差异工具移到菜单，统计按完整字段取舍。
fn draw_toolbar(app: &App, frame: &mut Frame<'_>, bar: Rect, hits: &mut Vec<(Rect, CombinedHit)>) {
    let p = &*app.palette;
    frame.surface(bar, p.editor_bg);
    frame.rect(
        Rect::new(bar.x, bar.bottom() - 1.0, bar.w, 1.0),
        p.separator,
    );
    let Some(tab) = app.combined_tab() else {
        return;
    };
    let small = app.fonts.ui_small;
    let font = Font::ui(small);
    let (done, count) = tab.review_counts();
    let skipped = tab.unavailable_count();
    let commit = app.combined_commit();
    let mut progress = if commit.is_some_and(|c| c.loading) {
        t!("git-log-details-loading-files").to_owned()
    } else {
        t!("git-review-progress", done = done, count = count)
    };
    if skipped > 0 {
        progress.push_str(" · ");
        progress.push_str(&t!("git-review-unavailable", count = skipped));
    }
    let split = bar.h > crate::app::diff::DIFF_HEADER;
    let summary = Rect::new(bar.x, bar.y, bar.w, bar.h - if split { 30.0 } else { 0.0 });
    let y = bar.bottom() - (crate::app::diff::DIFF_HEADER + BUTTON) / 2.0;
    let progress_w = frame.measure(font, &progress).ceil();
    let mut actions = vec![];
    if app.layout.search.h > 0.0 {
        let mut label = if bar.w >= 620.0 {
            format!("{} · {}", t!("git-find-label"), tab.scope.label())
        } else {
            tab.scope.label().to_owned()
        };
        if let Some(side) = app.combined_match_side() {
            label.push_str(" · ");
            label.push_str(if side == LEFT {
                t!("git-find-old")
            } else {
                t!("git-find-new")
            });
        }
        actions.push((CombinedHit::Scope, label, true));
    }
    if let Some(notes) = tab.branch_notes().filter(|n| !n.is_empty()) {
        actions.push((
            CombinedHit::Notes,
            format!("{} {}", t!("git-review-threads"), notes.len()),
            true,
        ));
    }
    if tab.can_merge_reviewed() && commit.is_some_and(|c| app.git.root.as_ref() == Some(&c.root)) {
        actions.push((
            CombinedHit::MergeReviewed,
            t!("git-review-merge").to_owned(),
            false,
        ));
    }
    if done < count {
        actions.push((
            CombinedHit::NextUnread,
            t!("git-review-next").to_owned(),
            false,
        ));
    }
    let action_w: f32 = actions
        .iter()
        .map(|(_, label, _)| frame.measure(font, label).ceil() + 23.0)
        .sum();
    let reserve = action_w + if split { 0.0 } else { progress_w + 12.0 };
    let mut right = bar.right() - 10.0;
    let mut tools = app.combined_tools();
    if bar.w < 20.0 + reserve + (BUTTON + 2.0) * tools.len() as f32 {
        tools = vec![(CombinedHit::More, t!("workspace-tip-more-actions"))];
    }
    for (hit, _) in tools.into_iter().rev() {
        let rect = Rect::new(right - BUTTON, y, BUTTON, BUTTON);
        if rect.x < bar.x {
            break;
        }
        right = rect.x - 2.0;
        let hovered = app.pointer.hover == Hover::Combined(hit);
        draw_button(frame, p, rect, bar, hovered, hit == CombinedHit::View);
        let c = center(rect);
        let color = p.text_muted;
        match hit {
            CombinedHit::More => icons::more(frame, c, color, rect),
            CombinedHit::Note(_) => icons::plus(frame, c, 9.0, color, rect),
            CombinedHit::View => icons::files(frame, c, 1.0, p.text, rect),
            CombinedHit::Layout if app.editor.diff_unified => icons::split(frame, c, color, rect),
            CombinedHit::Layout => icons::diff_inline(frame, c, color, rect),
            CombinedHit::Collapse if app.combined_collapses() => {
                icons::expand_all(frame, c, color, rect)
            }
            CombinedHit::Collapse => icons::collapse_all(frame, c, color, rect),
            CombinedHit::Next => icons::chevron(frame, c, 8.0, Direction::Down, color, rect),
            CombinedHit::FoldFiles => {
                icons::fold_files(frame, c, !app.combined_files_folded(), color, rect)
            }
            _ => icons::chevron(frame, c, 8.0, Direction::Up, color, rect),
        }
        hits.push((rect, hit));
    }
    let mut remaining = actions.len();
    for (hit, label, selected) in actions {
        let room = right - bar.x - 5.0;
        let max_width = if room < action_w && remaining > 1 {
            room / remaining as f32 - 4.0
        } else {
            room
        };
        remaining -= 1;
        if max_width < BUTTON {
            continue;
        }
        let label = ellipsize(frame, &label, small, max_width - 18.0);
        let width = (frame.measure(font, &label) + 18.0).ceil().min(max_width);
        let button = Rect::new(right - width, y, width, BUTTON);
        let hover = app.pointer.hover == Hover::Combined(hit);
        draw_button(frame, p, button, bar, hover, selected);
        ui_text_small(
            frame,
            app,
            button.x + 9.0,
            button,
            &label,
            if selected { p.accent } else { p.text },
            button,
        );
        hits.push((button, hit));
        right = button.x - 5.0;
    }
    if split {
        right = summary.right() - 8.0;
    }
    let clip = Rect::new(
        summary.x,
        summary.y,
        (right - summary.x).max(0.0),
        summary.h,
    );
    let mut x = ui_text_small(
        frame,
        app,
        summary.x + 10.0,
        summary,
        &progress,
        p.text,
        clip,
    ) + 12.0;
    let (added, removed) = match commit.filter(|c| !c.external) {
        Some(commit) => commit.lines,
        None => tab
            .sections
            .iter()
            .filter_map(Section::stats)
            .fold((0, 0), |(a, r), (x, y)| (a + x, r + y)),
    };
    let files = t!("git-combined-files", count = tab.file_count());
    if x + frame.measure(font, &files) <= right {
        x = ui_text_small(frame, app, x, summary, &files, p.text_muted, clip) + 12.0;
    }
    let stats = [
        (added, format!("+{added}"), p.git_added),
        (removed, format!("−{removed}"), p.git_deleted),
    ];
    let visible = stats.iter().filter(|(n, ..)| *n > 0);
    let needed: f32 = visible
        .clone()
        .map(|(_, text, _)| frame.measure(font, text) + STAT_GAP)
        .sum();
    if x + needed <= right {
        for (_, text, color) in visible {
            x = ui_text_small(frame, app, x, summary, text, *color, clip) + STAT_GAP;
        }
    }
}

/// 绘制滚动条和概览标尺：每处更改在标尺上标出位置，颜色同差异中这一处的底色。
fn draw_combined_scrollbar(
    app: &mut App,
    frame: &mut Frame<'_>,
    index: usize,
    track: Rect,
    starts: &[f64],
) {
    let doc = &app.editor.documents[index];
    let scroll = (doc.scroll_line * f64::from(app.fonts.line_height)) as f32;
    let owner = doc.id.0;
    let total = app.combined_rows().max(1);
    let content = editor_content_height(total, track.h, app.fonts.line_height);
    let ruler = Ruler::new(track, total);
    let p = &*app.palette;
    for (i, section) in app
        .combined_tab()
        .map_or(&[][..], |t| &t.sections[..])
        .iter()
        .enumerate()
    {
        let (false, Body::Ready(view)) = (section.folded, &section.body) else {
            continue;
        };
        if view.shows_visual_media() {
            continue;
        }
        let base = starts[i] + app.combined_header_rows(i);
        for (h, hunk) in view.hunks.iter().enumerate() {
            let span = view.hunk_span(h);
            let rows = (base + span.start).floor() as usize..(base + span.end).ceil() as usize;
            ruler.mark(frame, GIT_LANE, rows, hunk_shade(p, hunk).mark);
        }
    }
    draw_scrollbar(
        app,
        frame,
        ScrollArea::Editor,
        owner,
        track,
        scroll,
        content,
    );
}

/// 在 `gap` 画两个文件之间的间隔：上下各一条分隔线，中间是 45° 的细斜线纹。
///
/// 斜线逐条描、端点对齐到物理像素：每条形状相同，滚动时只取渲染器缓存的蒙版贴上，不逐像素
/// 重新计算整条间隔。
fn draw_gap(frame: &mut Frame<'_>, p: &Palette, gap: Rect, clip: Rect) {
    let clip = gap.intersect(clip);
    if clip.h <= 0.0 {
        return;
    }
    frame.surface(clip, p.editor_bg);
    if gap.h <= 1.0 {
        frame.rect_clipped(gap, 0.0, p.separator, clip);
        return;
    }
    let scale = frame.scale();
    let snap = |v: f32| (v * scale).round() / scale;
    let (top, bottom) = (snap(gap.y), snap(gap.bottom()));
    let rise = bottom - top;
    let color = p.separator.alpha(p.separator.a * 0.8);
    let mut x = snap(gap.x - rise);
    while x < clip.right() {
        if x + rise > clip.x {
            frame.stroke(&[Stroke::Line(x, bottom, x + rise, top)], 1.0, color, clip);
        }
        x += HATCH;
    }
    for y in [gap.y, gap.bottom() - 1.0] {
        frame.rect_clipped(Rect::new(gap.x, y, gap.w, 1.0), 0.0, p.separator, clip);
    }
}
