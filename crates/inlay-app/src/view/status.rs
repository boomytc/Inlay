//! 状态栏与顶部路径导航栏绘制。
//!
//! 底部状态栏左侧仅保留 Vim 模式状态与临时提示消息；右侧依次是光标位置、行尾、编码、缩进、
//! 语言、分支和工具开关。文件路径、配置键路径和代码符号路径由 `crumbs` 子模块绘制在各窗格顶部。

use inlay_core::Lines;
use inlay_i18n::t;

use super::*;
use crate::app::{StatusEntry, StatusItem, StatusKey, StatusMotion, indent_label};
use crate::icons::Direction;

mod crumbs;
pub(super) use crumbs::draw_breadcrumbs;

/// 常规状态项之间的间距（逻辑像素）。
const STATUS_GAP: f32 = 15.0;
/// 工具图标组与文字之间的间距（含居中的细分隔线）。
const TOOL_GAP: f32 = 24.0;
/// 状态栏右端相邻两个图标的墨迹之间的距离（逻辑像素）；图标按墨迹宽度排开，宽窄不同的图标
/// 间隙一致。取自调参：略宽于图标本身，各图标清楚分开，与文字项之间的 `STATUS_GAP` 相近。
const ICON_GAP: f32 = 16.0;
/// 状态栏各图标墨迹的宽度（逻辑像素），按 2 倍缩放渲染实测：设置的齿轮、锁、查看提交记录的
/// 时钟，以及终端和远端主机共用的圆角框。
const GEAR_INK: f32 = 14.0;
/// 见 [`GEAR_INK`]。
const LOCK_INK: f32 = 12.0;
/// 见 [`GEAR_INK`]。
const HISTORY_INK: f32 = 13.0;
/// 见 [`GEAR_INK`]。
const BOX_INK: f32 = 16.0;
/// 提示种类图标的墨迹宽度（逻辑像素），与图标的绘制大小 11×11 相同。
const MARK_INK: f32 = 11.0;

/// 按钮底色在文字两侧各超出的宽度（逻辑像素）。
const BUTTON_PAD: f32 = 5.0;

/// 状态栏左侧一段文字截短后仍然显示的最小宽度（逻辑像素）。
///
/// 取自调参：小号界面字体下约为「…」加三四个汉字的宽度，更窄时文字无法辨认。
const MIN_TEXT: f32 = 60.0;

/// 状态栏左侧消息区（Vim 模式、两段快捷键等待提示、`flash` 等）保底预留的最小宽度（逻辑像素）。
const MIN_LEFT_AREA: f32 = 160.0;

/// 状态栏分支名和工作树名占用的最大宽度（逻辑像素，含图标与下拉箭头）；超出时截短并在悬停提示中显示全名。
const BRANCH_MAX_WIDTH: f32 = 160.0;

/// 窗口极窄时分支名和工作树名继续收窄的下限（逻辑像素，含图标与下拉箭头）。
const BRANCH_MIN_WIDTH: f32 = 64.0;

/// 窗口较窄时按优先级依次隐藏的低频文档元数据。
const DOCUMENT_DROP_ORDER: [StatusKey; 5] = [
    StatusKey::LineEnding,
    StatusKey::Encoding,
    StatusKey::Indent,
    StatusKey::ReadingTime,
    StatusKey::Words,
];

/// 文档组的项，按从左到右的顺序。
const DOCUMENT: &[StatusKey] = &[
    StatusKey::Words,
    StatusKey::ReadingTime,
    StatusKey::CursorOffscreen,
    StatusKey::Position,
    StatusKey::LineEnding,
    StatusKey::Encoding,
    StatusKey::Indent,
    StatusKey::Language,
    StatusKey::Lsp,
];

/// 图片预览组的项，按从左到右的顺序。
const PICTURE: &[StatusKey] = &[
    StatusKey::PictureMissing,
    StatusKey::PictureSize,
    StatusKey::PictureFile,
    StatusKey::PictureFormat,
];

/// PDF 预览组的项。
const PDF: &[StatusKey] = &[StatusKey::PdfPage];

/// 分支图标的宽度（逻辑像素），位于分支名左侧。
const BRANCH_ICON: f32 = 14.0;

/// 下拉箭头的宽度（逻辑像素），位于分支名右侧。
const BRANCH_ARROW: f32 = 12.0;

/// 更新按钮中图标所占的宽度（逻辑像素）：直径 11 的图标，加上与文字之间的间距。
const UPDATE_ICON: f32 = 16.0;

/// 更新失败时按钮的底色：出错色的不透明度，悬停时为第二个值。
///
/// 取 0.18：与搜索面板中将被替换的文字的底色相同，红字在上面清楚可读。
const UPDATE_ERROR_TINT: (f32, f32) = (0.18, 0.27);

/// 分支图标的线条超出内容左边的最大距离（逻辑像素，取自调参），裁剪时为其留出余量。
const ICON_OVERHANG: f32 = 2.0;

/// 状态项文字中代表错误图标的字符（Unicode 私用区）：绘制时换成图标，其后是条数。
const ERROR_MARK: char = '\u{E000}';
/// 状态项文字中代表警告图标的字符，见 [`ERROR_MARK`]。
const WARNING_MARK: char = '\u{E001}';
/// 一个图标记号所占的宽度（逻辑像素）：与前文的间距 8、图标 11、图标与条数的间距 3。
const MARK_ADVANCE: f32 = 22.0;

/// 状态项左侧的间距。行尾、编码、缩进和语言是一组，组内靠拢。
fn status_gap(key: StatusKey) -> f32 {
    match key {
        StatusKey::ReadingTime => 8.0,
        StatusKey::Encoding | StatusKey::Indent | StatusKey::Language => 12.0,
        _ => STATUS_GAP,
    }
}

/// 返回字号为 `size` 时最宽的数字字符，用于让含数字的状态项在位数不变时不抖动宽度。
fn widest_digit(frame: &mut Frame<'_>, size: f32) -> char {
    ('0'..='9')
        .map(|digit| {
            (
                frame.measure(Font::ui(size), digit.encode_utf8(&mut [0; 4])),
                digit,
            )
        })
        .fold((0.0, '0'), |a, b| if b.0 > a.0 { b } else { a })
        .1
}

/// 动态读数用界面字体的等宽数字，中文、标点和单位仍按原字宽排版。
fn tabular(key: StatusKey) -> bool {
    matches!(
        key,
        StatusKey::Position
            | StatusKey::Words
            | StatusKey::ReadingTime
            | StatusKey::PdfPage
            | StatusKey::PictureSize
    )
}

/// 测量单个状态项在状态栏中的占用宽度（不含项间距）。
fn measure_entry_width(
    frame: &mut Frame<'_>,
    size: f32,
    widest: char,
    key: StatusKey,
    text: &str,
    item: Option<StatusItem>,
) -> (f32, f32) {
    if key == StatusKey::CursorOffscreen {
        return (12.0, 12.0);
    }
    if tabular(key) {
        let width = measure_stable(frame, size, widest, text);
        return (width, width);
    }
    let extra = match item {
        Some(StatusItem::Branch | StatusItem::Worktree) => BRANCH_ICON + BRANCH_ARROW,
        Some(StatusItem::Update) => UPDATE_ICON,
        _ => 0.0,
    };
    // 下载的百分比按「100%」计宽：从个位数涨到 100 时按钮不变宽。
    let stable: String = if key == StatusKey::Update && text.ends_with('%') {
        format!("{widest}{widest}{widest}%")
    } else {
        text.chars()
            .map(|c| if c.is_ascii_digit() { widest } else { c })
            .collect()
    };
    (
        measure_marked(frame, size, text) + extra,
        measure_marked(frame, size, &stable) + extra,
    )
}

/// 把 `text` 中的 ASCII 数字替换为 `widest` 后按状态栏标记规则测宽（与 [`measure_entry_width`] 一致）。
fn measure_stable(frame: &mut Frame<'_>, size: f32, widest: char, text: &str) -> f32 {
    let stable: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { widest } else { c })
        .collect();
    measure_marked(frame, size, &stable)
}

/// 把分支文字截短到最多 `max_w` 逻辑像素：优先截短分支名，保留领先/落后提交数。
fn fit_branch_label(
    frame: &mut Frame<'_>,
    size: f32,
    widest: char,
    label: &str,
    max_w: f32,
) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    if measure_stable(frame, size, widest, label) <= max_w {
        return label.to_owned();
    }
    let (name, _, _) = branch_parts(label);
    let suffix = &label[name.len()..];
    let suffix_w = measure_stable(frame, size, widest, suffix);
    let name_room = max_w - suffix_w;
    if name_room >= 36.0 && !suffix.is_empty() {
        let mut short = ellipsize(frame, name, size, name_room).into_owned();
        while !short.is_empty()
            && measure_stable(frame, size, widest, &format!("{short}{suffix}")) > max_w
        {
            let trimmed = short.trim_end_matches('…');
            let Some((last, _)) = trimmed.char_indices().next_back() else {
                short.clear();
                break;
            };
            short = format!("{}…", &trimmed[..last]);
        }
        format!("{short}{suffix}")
    } else {
        ellipsize(frame, label, size, max_w).into_owned()
    }
}

/// 返回状态栏分支项的完整文字（未截短），供状态栏绘制与悬停提示共用。
pub(in crate::view) fn branch_full_label(app: &App) -> Option<String> {
    app.git
        .status
        .as_ref()
        .and_then(branch_label)
        .map(|mut label| {
            if let Some(running) = &app.git.branch.running {
                label.push_str(" · ");
                label.push_str(&t!(
                    "workspace-status-branch-running",
                    task = running.as_str()
                ));
            } else if let Some(operation) = app.git.status.as_ref().and_then(|s| s.operation) {
                label.push_str(" · ");
                let operation = operation.label();
                label.push_str(&t!(
                    "workspace-status-branch-operation",
                    operation = operation
                ));
            }
            label
        })
}

/// 返回状态栏工作树/仓库位置项的完整文字（未截短），供状态栏绘制与悬停提示共用。
pub(in crate::view) fn worktree_full_label(app: &App) -> Option<String> {
    if app.git.status.is_some() && app.git_has_locations() {
        let (name, worktree) = app.git_location_label();
        Some(worktree.map_or(name.clone(), |worktree| format!("{name} › {worktree}")))
    } else {
        None
    }
}

/// 状态栏使用窗框底色，和面板底色不同。预留 8 位通道量化余量。
fn status_muted(p: &Palette) -> Color {
    crate::theme::readable(p.text_muted, p.frame_bg, 4.55)
}

/// 同一帧的各组共用字号对应的数字步长与次要文字颜色。
#[derive(Clone, Copy)]
struct StatusText {
    widest: char,
    muted: Color,
}

/// 从 `right` 起向左绘制状态栏右侧的一组项，并把可点击项的命中区域追加到 `hits`。
///
/// `group` 列出该组可能出现的全部项，`entries` 是本帧要显示的项，宽度与不透明度由 `motion`
/// 计算。`opacity` 为整组内容的不透明度，小于 1 时各项随之淡化且不可点击。返回时 `right` 位于
/// 最左一项的左间距外。
#[allow(clippy::too_many_arguments)]
fn draw_group(
    frame: &mut Frame<'_>,
    app: &App,
    motion: &mut StatusMotion,
    animate: bool,
    style: StatusText,
    group: &[StatusKey],
    entries: Vec<(StatusKey, String, Option<StatusItem>)>,
    opacity: f32,
    bar: Rect,
    right: &mut f32,
    hits: &mut Vec<(Rect, StatusItem)>,
) {
    let size = app.fonts.ui_small;
    let entries = entries
        .into_iter()
        .map(|(key, text, item)| {
            let (content, width) = measure_entry_width(frame, size, style.widest, key, &text, item);
            StatusEntry {
                key,
                content,
                width,
                text,
                item,
            }
        })
        .collect();

    let p = &*app.palette;
    let min_x = bar.x + 4.0;
    for row in motion.sync(group, entries, animate).into_iter().rev() {
        let w = row.width;
        if *right - w < min_x {
            // 超出状态栏左边界时不再越界绘制，也不登记窗外命中区域。
            break;
        }
        *right -= w;
        let pill = Rect::new(
            *right - BUTTON_PAD,
            bar.y + 4.0,
            w + 2.0 * BUTTON_PAD,
            bar.h - 8.0,
        );
        // 更新按钮一直铺着底色，出现、消失时随宽度伸缩、随文字淡入淡出；图标在左端。
        if row.key == StatusKey::Update
            && let Some(button) = update_button(app)
        {
            let hovered =
                row.item.is_some() && app.pointer.hover == Hover::Status(StatusItem::Update);
            let (fill, ink) = button.colors(p, hovered);
            let alpha = row.alpha.max(row.previous.as_ref().map_or(0.0, |f| f.2)) * opacity;
            frame.rect_clipped(pill, RADIUS_ROW, fill.alpha(fill.a * alpha), bar);
            let clip = bar.intersect(pill);
            let center = (*right + UPDATE_ICON / 2.0 - 2.5, bar.y + bar.h / 2.0);
            button.draw_icon(frame, center, ink.alpha(ink.a * row.alpha * opacity), clip);
            if let Some(item) = row.item.filter(|_| opacity >= 1.0) {
                let hit = pill.intersect(bar);
                if hit.w > 0.0 && hit.h > 0.0 {
                    hits.push((hit, item));
                }
            }
        } else if let Some(item) = row.item.filter(|_| opacity >= 1.0) {
            // 可点击项与路径各段的样式相同：悬停时铺按钮底色，菜单打开时显示为按下状态。
            draw_button(
                frame,
                p,
                pill,
                bar,
                app.pointer.hover == Hover::Status(item),
                app.overlays.menu_button == Some(MenuButton::Status(item))
                    || (item == StatusItem::Branch
                        && app.branch_picker_from(crate::app::GitAnchor::Status)),
            );
            let hit = pill.intersect(bar);
            if hit.w > 0.0 && hit.h > 0.0 {
                hits.push((hit, item));
            }
        }
        // 内容靠右对齐（更新按钮除外，见下）。宽度过渡途中内容可能宽于占用宽度，超出部分不绘制，
        // 以免与左侧的项重叠。裁剪范围向左多留 `ICON_OVERHANG`：分支图标的线条略超出内容的左边，
        // 不留时会被裁去。
        let clip = bar.intersect(Rect::new(
            *right - ICON_OVERHANG,
            bar.y,
            w + ICON_OVERHANG,
            bar.h,
        ));
        // 更新按钮的文字紧跟在左端的图标后面，百分比按「100%」留出的空位在右边。
        let mut draw = |text: &str, content: f32, alpha: f32| {
            let x = if row.key == StatusKey::Update {
                *right
            } else {
                *right + w - content
            };
            draw_content(
                frame,
                app,
                x,
                bar,
                clip,
                text,
                row.key,
                style,
                alpha * opacity,
            );
        };
        if let Some((text, content, alpha)) = &row.previous {
            draw(text, *content, *alpha);
        }
        draw(&row.text.0, row.text.1, row.alpha);
        *right -= status_gap(row.key) * row.share;
    }
}

/// 在 `x` 处绘制 `key` 一项的内容，不透明度为 `alpha`，超出 `clip` 的部分不绘制。
///
/// 工作树和分支的左侧是图标，右侧是下拉箭头。更新按钮的图标由 `draw_group` 画在按钮左端，
/// 这里只画文字，颜色随按钮的状态变化。
#[allow(clippy::too_many_arguments)]
fn draw_content(
    frame: &mut Frame<'_>,
    app: &App,
    x: f32,
    bar: Rect,
    clip: Rect,
    text: &str,
    key: StatusKey,
    style: StatusText,
    alpha: f32,
) {
    if alpha <= 0.0 {
        return;
    }
    let p = &*app.palette;
    let fade = |c: Color| c.alpha(c.a * alpha);
    if key == StatusKey::CursorOffscreen {
        let cy = icon_center_y(app, bar, app.fonts.ui_small);
        let dir = if text == "up" {
            Direction::Up
        } else {
            Direction::Down
        };
        let hovered = app.pointer.hover == Hover::Status(StatusItem::CursorOffscreen);
        let color = if hovered { p.text } else { p.accent };
        icons::chevron(frame, (x + 6.0, cy), 6.5, dir, fade(color), clip);
        return;
    }
    let ink = match key {
        StatusKey::Position | StatusKey::PdfPage | StatusKey::PictureSize => p.text,
        StatusKey::Update => {
            let hovered = app.pointer.hover == Hover::Status(StatusItem::Update);
            update_button(app).map_or(style.muted, |button| button.colors(p, hovered).1)
        }
        _ => style.muted,
    };
    if tabular(key) {
        // 与 measure_stable 同用最宽数字的步长，避免 1:11 变成 1:18 时连冒号也跟着动。
        let font = Font::ui(app.fonts.ui_small);
        let cell = frame.measure(font, style.widest.encode_utf8(&mut [0; 4]));
        let mut x = x;
        let mut start = 0;
        for (i, digit) in text.match_indices(|c: char| c.is_ascii_digit()) {
            if i > start {
                x = ui_text_small(frame, app, x, bar, &text[start..i], fade(ink), clip);
            }
            let offset = (cell - frame.measure(font, digit)) / 2.0;
            ui_text_small(frame, app, x + offset, bar, digit, fade(ink), clip);
            x += cell;
            start = i + digit.len();
        }
        ui_text_small(frame, app, x, bar, &text[start..], fade(ink), clip);
        return;
    }
    let picker = matches!(key, StatusKey::Branch | StatusKey::Worktree);
    let icon = match key {
        _ if picker => BRANCH_ICON,
        StatusKey::Update => UPDATE_ICON,
        _ => 0.0,
    };
    if picker {
        let cy = icon_center_y(app, bar, app.fonts.ui_small);
        let text_w = frame.measure(Font::ui(app.fonts.ui_small), text);
        if key == StatusKey::Branch {
            icons::branch_small(frame, (x + 4.0, cy), fade(style.muted), clip);
        } else {
            icons::folder_small(frame, (x + 4.0, cy), fade(style.muted), clip);
        }
        let arrow = (x + icon + text_w + 7.0, cy);
        icons::chevron(frame, arrow, 5.5, Direction::Down, fade(p.text_dim), clip);
    }
    let mut x = x + icon;
    if key == StatusKey::Branch {
        // 分支名后面和上游差的提交数：落后蓝色、领先绿色，其余文字的颜色不变。
        let (name, counts, rest) = branch_parts(text);
        x = ui_text_small(frame, app, x, bar, name, fade(ink), clip);
        if !counts.is_empty() {
            x += frame.measure(Font::ui(app.fonts.ui_small), " ");
        }
        let paint = |side| fade(git::track::ink(p, side));
        x = git::track::draw(frame, app, (x, bar), &counts, clip, paint);
        ui_text_small(frame, app, x, bar, rest, fade(ink), clip);
        return;
    }
    // 文字中的图标记号换成错误、警告图标，颜色与行号栏的问题圆点相同。
    let mut rest = text;
    while let Some(at) = rest.find([ERROR_MARK, WARNING_MARK]) {
        x = ui_text_small(frame, app, x, bar, &rest[..at], fade(ink), clip);
        let center = (
            x + 8.0 + MARK_INK / 2.0,
            icon_center_y(app, bar, app.fonts.ui_small),
        );
        if rest[at..].starts_with(ERROR_MARK) {
            icons::error(frame, center, fade(p.error), clip);
        } else {
            icons::warning(frame, center, fade(p.warning), clip);
        }
        x += MARK_ADVANCE;
        rest = &rest[at + ERROR_MARK.len_utf8()..];
    }
    ui_text_small(frame, app, x, bar, rest, fade(ink), clip);
}

/// 返回状态项文字 `text` 按小号界面字体绘制的宽度（逻辑像素），图标记号按 [`MARK_ADVANCE`] 计。
fn measure_marked(frame: &mut Frame<'_>, size: f32, text: &str) -> f32 {
    let is_mark = |c| c == ERROR_MARK || c == WARNING_MARK;
    let marks = text.chars().filter(|&c| is_mark(c)).count();
    let words: f32 = (text.split(is_mark))
        .map(|part| frame.measure(Font::ui(size), part))
        .sum();
    words + MARK_ADVANCE * marks as f32
}

/// 返回语言服务器状态项的文字：状态文案，就绪时其后是错误、警告的图标记号和条数，没有的一项
/// 省略。
fn lsp_label(mut label: String, counts: Option<(usize, usize)>) -> String {
    use std::fmt::Write as _;
    let (errors, warnings) = counts.unwrap_or_default();
    for (mark, count) in [(ERROR_MARK, errors), (WARNING_MARK, warnings)] {
        if count > 0 {
            let _ = write!(label, "{mark}{count}");
        }
    }
    label
}

/// 状态栏上的更新按钮：按钮上显示点击会做什么，版本号、进度的细节和失败的原因在悬停提示里。
struct UpdateButton {
    /// 按钮左端的图标。
    icon: UpdateIcon,
    /// 按钮上的文字。
    label: String,
}

/// 更新按钮的图标，表示更新进行到哪一步。
#[derive(Clone, Copy, PartialEq, Eq)]
enum UpdateIcon {
    /// 找到了新版本，点击下载安装（macOS 上打开 Sparkle 的更新窗口）。
    Download,
    /// 正在下载，已下载的百分比。
    Progress(u8),
    /// 已经装好（Windows 上为已下载），点击重新启动。
    Restart,
    /// 下载或安装失败，点击重试。
    Retry,
}

impl UpdateButton {
    /// 返回按钮的底色和文字、图标的颜色；`hovered` 为鼠标是否在按钮上。
    ///
    /// 平时铺淡强调色，不和代码抢注意力；只有「重新启动」铺满强调色：更新要等这一步才完成。
    /// 「更新」悬停时也铺满，表示可以点；失败时铺淡的出错色（[`UPDATE_ERROR_TINT`]）。
    fn colors(&self, p: &Palette, hovered: bool) -> (Color, Color) {
        match self.icon {
            UpdateIcon::Restart => (p.accent_fill, p.text_on_accent),
            UpdateIcon::Download if hovered => (p.accent_fill, p.text_on_accent),
            UpdateIcon::Retry => {
                let (rest, hover) = UPDATE_ERROR_TINT;
                (p.error.alpha(if hovered { hover } else { rest }), p.error)
            }
            UpdateIcon::Download | UpdateIcon::Progress(_) => (p.selected, p.accent),
        }
    }

    /// 以 `center` 为中心、用 `color` 绘制按钮的图标。
    fn draw_icon(&self, frame: &mut Frame<'_>, center: (f32, f32), color: Color, clip: Rect) {
        match self.icon {
            UpdateIcon::Download => icons::download(frame, center, color, clip),
            UpdateIcon::Progress(percent) => {
                let track = color.alpha(color.a * 0.3);
                let fraction = f32::from(percent) / 100.0;
                icons::progress_ring(frame, center, fraction, color, track, clip);
            }
            UpdateIcon::Restart => icons::refresh(frame, center, color, clip),
            UpdateIcon::Retry => icons::warning(frame, center, color, clip),
        }
    }
}

/// 返回状态栏上的更新按钮；后台检查没有找到新版本时为 `None`。
///
/// macOS 上下载、安装和重新启动都在 Sparkle 的窗口里进行，按钮一直是「更新」。
fn update_button(app: &App) -> Option<UpdateButton> {
    use crate::inlay::UpdateState;
    app.link.shared.update.borrow().as_ref()?;
    let (icon, label) = match &*app.link.shared.update_state.borrow() {
        UpdateState::Downloading(_, percent) => {
            (UpdateIcon::Progress(*percent), format!("{percent}%"))
        }
        UpdateState::Ready(_) => (
            UpdateIcon::Restart,
            t!("workspace-status-update-restart").to_owned(),
        ),
        UpdateState::InstallFailed(_) => (
            UpdateIcon::Retry,
            t!("workspace-status-update-retry").to_owned(),
        ),
        _ => (
            UpdateIcon::Download,
            t!("workspace-status-update").to_owned(),
        ),
    };
    Some(UpdateButton { icon, label })
}

/// 返回更新按钮的悬停提示：与「关于」页的更新状态相同，写明版本号、进度或失败的原因。
///
/// 找到新版本后再次检查失败时，按钮仍是「更新」，提示仍写找到的版本。
pub(in crate::view) fn update_tooltip(app: &App) -> Option<String> {
    use crate::inlay::UpdateState;
    let version = app.link.shared.update.borrow().clone()?;
    let tip = match &*app.link.shared.update_state.borrow() {
        UpdateState::Downloading(..) | UpdateState::Ready(_) | UpdateState::InstallFailed(_) => {
            return Some(super::settings::update_status(app).0);
        }
        _ => t!("settings-updates-found", version = version.as_str()),
    };
    Some(tip)
}

/// 绘制底部状态栏，并更新右侧可点击项的命中区域（`Hits::status`）。
pub(super) fn draw_status(app: &mut App, frame: &mut Frame<'_>) {
    let palette = std::sync::Arc::clone(&app.palette);
    let p = &*palette;
    let bar = app.layout.status;
    frame.surface(bar, p.frame_bg);
    // Vim 模式的命令行与查找占用整行。
    if app.vim_prompt_open() {
        draw_command_line(app, frame);
        return;
    }
    // 隐藏时只剩窗口底边的边距，没有可以点击的项。
    if !app.status_bar_shown() {
        return;
    }
    // 绘制各组时同时读取 `app`，因此过渡状态先移出，绘制结束后恢复。
    let animate = app.animate_status();
    let mut motion = std::mem::take(&mut app.status.motion);

    let doc = app.editor.active();
    // 无法显示文本的文件没有光标、编码等信息；仍在读取中的文件这些信息也尚不可用。
    // 「未提交的更改」标签下面是一个空文档，没有光标、编码和语言可说。
    let shown = doc.filter(|d| app.active_shows_text() && !d.is_pending());
    let mut right = bar.right() - 14.0;
    let mut status_hits = Vec::new();

    // 最右边始终是设置按钮，不随模块和当前文档变化：悬停时与其他可点击项一样铺按钮底色。
    let item = StatusItem::Settings;
    let (pill, center) = icon_slot(bar, &mut right, GEAR_INK, 1.0);
    let hovered = app.pointer.hover == Hover::Status(item);
    draw_button(frame, p, pill, bar, hovered, false);
    let color = if hovered { p.text } else { p.text_muted };
    icons::gear(frame, center, color, bar);
    status_hits.push((pill, item));

    // 终端模块开着时左边是终端面板的开关：悬停时与其他可点击项一样铺按钮底色，面板开着时图标亮、
    // 保存时灰。面板保存、后台有命令结束了时右上角一个小点（失败了是红的），和标签上的一样。开关模
    // 块时淡入淡出，左边的几项跟着滑过去（`App::track_modules`）；消失途中点不到。
    let enabled = app.terminal_enabled();
    let share = app.motion.module_fx.terminal.share(enabled);
    let opacity = app.motion.module_fx.terminal.opacity(enabled);
    if share > 0.0 {
        let item = StatusItem::Terminal;
        let (pill, center) = icon_slot(bar, &mut right, BOX_INK, share);
        let open = app.terminal_dock_shown(crate::app::terminal::Dock::Primary);
        let hovered = enabled && app.pointer.hover == Hover::Status(item);
        frame.with_opacity(opacity, |frame| {
            draw_toggle(frame, p, pill, bar, hovered, open);
        });
        let color = if open || hovered {
            p.text
        } else {
            p.text_muted
        };
        icons::terminal(frame, center, color.alpha(opacity), bar);
        let t = &app.terminal;
        let unseen = (0..t.group_count())
            .filter(|&at| {
                if t.editor_at(at).is_none()
                    && t.group_dock(at) == crate::app::terminal::Dock::Other
                {
                    !t.group_shown(at)
                } else {
                    !open
                }
            })
            .flat_map(|at| t.group_tabs(at))
            .filter_map(|tab| tab.group_mark())
            .filter(|&mark| mark != crate::app::terminal::TabMark::Busy);
        // 收起的终端里最要紧的一个点：运行中的不算。
        if let Some(mark) = unseen.min() {
            let dot = terminal::mark_color(p, mark);
            let at = Rect::new(pill.right() - 7.0, pill.y + 2.0, 5.0, 5.0);
            frame.rect_clipped(at, 2.5, dot.alpha(opacity), bar);
        }
        if app.terminal_enabled() {
            status_hits.push((pill, item));
        }
    }

    draw_other_terminal_toggle(app, frame, bar, &mut right, &mut status_hits);
    draw_outline_toggle(app, frame, bar, &mut right, &mut status_hits);
    draw_git_panel_toggle(app, frame, bar, &mut right, &mut status_hits);

    // 远程模块开着时终端开关左边是连接远端主机的按钮：点击打开主机面板。打开的目录在远端
    // 主机上时图标亮，否则灰。出现、消失的方式与终端开关相同。
    let enabled = app.remote_enabled();
    let share = app.motion.module_fx.remote.share(enabled);
    let opacity = app.motion.module_fx.remote.opacity(enabled);
    if share > 0.0 {
        let item = StatusItem::Remote;
        let (pill, center) = icon_slot(bar, &mut right, BOX_INK, share);
        let connected = app.editor.root().is_some_and(inlay_backend::is_remote);
        let hovered = enabled && app.pointer.hover == Hover::Status(item);
        frame.with_opacity(opacity, |frame| {
            draw_button(frame, p, pill, bar, hovered, false);
        });
        // 打开着远端目录而连接已断开、或对端迟迟没有响应时用提醒色。
        let troubled = (app.editor.root().and_then(inlay_backend::locate)).is_some_and(|at| {
            !inlay_backend::remote::is_connected(&at.target)
                || inlay_backend::remote::is_stalled(&at.target)
        });
        let color = if troubled {
            p.warning
        } else if connected || hovered {
            p.text
        } else {
            p.text_muted
        };
        icons::remote(frame, center, color.alpha(opacity), bar);
        if enabled {
            status_hits.push((pill, item));
        }
    }

    draw_missed_notices(app, frame, bar, &mut right, &mut status_hits);

    // 只读开关位于远程按钮左侧；文档因自身的状态而只读时不显示。
    if let Some(doc) = shown.filter(|doc| doc.can_lock()) {
        let item = StatusItem::ReadOnly;
        let (pill, center) = icon_slot(bar, &mut right, LOCK_INK, 1.0);
        let locked = doc.readonly_reason().is_some();
        let hovered = app.pointer.hover == Hover::Status(item);
        let pressed = app.overlays.menu_button == Some(MenuButton::Status(item));
        draw_button(frame, p, pill, bar, hovered || locked, pressed);
        let color = if locked || hovered {
            p.text
        } else {
            p.text_muted
        };
        icons::status_lock(frame, center, !locked, color, bar);
        status_hits.push((pill, item));
    }

    // 图标从右向左排，最后一个槽位已经让出了 ICON_GAP。
    right -= TOOL_GAP - ICON_GAP;
    let tools_edge = right;
    let size = app.fonts.ui_small;
    let widest = widest_digit(frame, size);
    let style = StatusText {
        widest,
        muted: status_muted(p),
    };

    // 后台检查更新找到了新版本：在终端开关左边放一个更新按钮（见 [`update_button`]）。
    let mut items = Vec::new();
    if let Some(button) = update_button(app) {
        items.push((StatusKey::Update, button.label, Some(StatusItem::Update)));
    }
    draw_group(
        frame,
        app,
        &mut motion,
        animate,
        style,
        &[StatusKey::Update],
        items,
        1.0,
        bar,
        &mut right,
        &mut status_hits,
    );

    // 图片、SVG 预览：依次显示图片大小（像素）、文件大小、格式，以及 SVG 中未能绘制的特性。
    // 切换源代码与预览的按钮在标签栏右端（`Layout::preview`）。
    let mut items = Vec::new();
    let picture = doc.and_then(|d| d.picture()).or_else(|| {
        (app.effective_preview_mode() == Some(inlay_editor::PreviewMode::Preview))
            .then(|| app.shown_picture().map(|(picture, _)| picture))
            .flatten()
    });
    if let Some(picture) = picture {
        if !picture.missing().is_empty() {
            let features = picture.missing().join(t!("workspace-list-separator"));
            let text = t!("workspace-status-not-shown", features = features);
            items.push((StatusKey::PictureMissing, text, None));
        }
        let size = format!("{} × {}", picture.width, picture.height);
        items.push((StatusKey::PictureSize, size, None));
        let file = inlay_preview::image::size_label(picture.file_size);
        items.push((StatusKey::PictureFile, file, None));
        items.push((StatusKey::PictureFormat, picture.format.to_owned(), None));
    }
    draw_group(
        frame,
        app,
        &mut motion,
        animate,
        style,
        PICTURE,
        items,
        1.0,
        bar,
        &mut right,
        &mut status_hits,
    );

    // PDF 预览：视口中线所在的页和总页数。
    let mut items = Vec::new();
    if let Some((page, total)) = app.preview.pdf.page {
        let text = t!("preview-pdf-page", page = page + 1, total = total);
        items.push((StatusKey::PdfPage, text, None));
    }
    draw_group(
        frame,
        app,
        &mut motion,
        animate,
        style,
        PDF,
        items,
        1.0,
        bar,
        &mut right,
        &mut status_hits,
    );

    let mut items = Vec::new();
    if let Some(doc) = shown {
        let (line, col) = doc.text().pos_to_line_col(doc.selection.head);
        let selected = doc.selection.to() - doc.selection.from();
        let language = doc.highlighter.language();
        let extra = doc.extra_selections();
        let position = if extra.is_empty() {
            let position = format!("{}:{}", line + 1, col + 1);
            // 选区跨过多行时同时显示行数。
            match (selected, doc.text().lines_spanned(doc.selection.range())) {
                (0, _) => position,
                (n, 1) => t!(
                    "workspace-status-position-selected",
                    position = position,
                    count = n
                ),
                (n, lines) => t!(
                    "workspace-status-position-lines",
                    position = position,
                    lines = lines,
                    count = n
                ),
            }
        } else {
            // 多光标：显示选区个数和一共选中的字符数。
            let count = extra.len() + 1;
            match selected + doc.extra_selected_chars() {
                0 => t!("workspace-status-selections", count = count),
                n => t!(
                    "workspace-status-selections-chars",
                    count = count,
                    chars = n
                ),
            }
        };
        let indent = indent_label(doc.indent(), doc.tab_width(app.editor.tab_width));
        // 仅供查看的标签（格式化输出）没有可修改的缩进、行尾和编码。
        let clickable = |item| doc.title.is_none().then_some(item);

        items = vec![(StatusKey::Position, position, Some(StatusItem::Position))];
        if let Some((above, _)) = app.caret_offscreen() {
            items.insert(
                0,
                (
                    StatusKey::CursorOffscreen,
                    if above { "up" } else { "down" }.to_owned(),
                    Some(StatusItem::CursorOffscreen),
                ),
            );
        }
        if let Some((total, selected)) = app.word_count() {
            let words = match selected {
                0 => t!("workspace-status-words", count = total),
                n => t!(
                    "workspace-status-words-selected",
                    selected = n,
                    count = total
                ),
            };
            let time = crate::app::preview::markdown::chapters::reading_time(total);
            items.insert(0, (StatusKey::ReadingTime, time, None));
            items.insert(0, (StatusKey::Words, words, None));
        }
        items.extend([
            (
                StatusKey::LineEnding,
                doc.line_ending.label().to_owned(),
                clickable(StatusItem::LineEnding),
            ),
            (
                StatusKey::Encoding,
                inlay_editor::encoding::label(doc.encoding).to_owned(),
                clickable(StatusItem::Encoding),
            ),
            (StatusKey::Indent, indent, clickable(StatusItem::Indent)),
            (
                StatusKey::Language,
                doc.highlighter
                    .syntax_name()
                    .unwrap_or(language.name)
                    .to_owned(),
                clickable(StatusItem::Language),
            ),
        ]);
    } else if let Some(view) = doc.and_then(|d| d.hex.as_deref()) {
        // 十六进制视图：光标所在的偏移和选中的字节数；编码一项可以切回文本。
        let range = view.selection();
        let offset = format!("0x{:X}", view.head);
        let position = match range.end - range.start {
            0 | 1 => t!("hex-status-offset", offset = offset),
            n => t!("hex-status-selected", offset = offset, count = n),
        };
        let hex = t!("editor-encoding-hex").to_owned();
        items = vec![
            (StatusKey::Position, position, Some(StatusItem::Position)),
            (StatusKey::Encoding, hex, Some(StatusItem::Encoding)),
        ];
    }
    if let Some(label) = app.lsp_status() {
        let label = lsp_label(label, app.lsp_counts());
        items.push((StatusKey::Lsp, label, Some(StatusItem::Lsp)));
    }

    // 提前准备标志胶囊与 Git 分支/工作树项的宽度，以便在窄窗口下为左侧消息区预留至少
    // `MIN_LEFT_AREA`（160px），并按优先级有序隐藏低频文档元数据。
    let flags: Vec<(&str, bool, f32)> = shown
        .map(|doc| {
            [
                (doc.readonly, t!("workspace-status-readonly"), true),
                (doc.is_large(), t!("workspace-status-large-file"), false),
            ]
            .into_iter()
            .filter(|(on, ..)| *on)
            .map(|(_, text, locked)| {
                let icon_w = if locked { 13.0 } else { 0.0 };
                let w = frame.measure(Font::ui(app.fonts.ui_small), text) + icon_w + 16.0;
                (text, locked, w)
            })
            .collect()
        })
        .unwrap_or_default();
    let flags_w: f32 = flags.iter().map(|(_, _, w)| *w + 2.0).sum();

    // Git 模块开着、目录在仓库里时，右侧一组的最左边是工作树（有多个位置时）和分支名，分支名有上游
    // 时跟着领先落后的提交数，有分支操作在跑时跟着在做什么。点击弹出系统菜单。开关模块、换仓库时淡
    // 入淡出（`App::track_modules`），消失途中用最后绘制的分支名；左边的路径能占的宽度跟着慢慢变。
    let live = branch_full_label(app);
    let branch_share = app.motion.module_fx.branch.share(live.is_some());
    let branch_opacity = app.motion.module_fx.branch.opacity(live.is_some());
    if live.is_some() {
        app.motion.module_fx.branch_label.clone_from(&live);
    }
    let branch_text = live
        .or_else(|| app.motion.module_fx.branch_label.clone())
        .filter(|_| branch_share > 0.0);
    let worktree_text = branch_text.as_ref().and_then(|_| worktree_full_label(app));
    let git_sync_shown = branch_text.is_some()
        && app.git.status.is_some()
        && app.git_sync_state() != crate::app::SyncState::NoRemote;
    let git_sync_w = if git_sync_shown {
        HISTORY_INK + ICON_GAP
    } else {
        0.0
    };

    let measure_entries =
        |frame: &mut Frame<'_>, list: &[(StatusKey, String, Option<StatusItem>)]| {
            list.iter()
                .map(|(k, text, item)| {
                    measure_entry_width(frame, size, widest, *k, text, *item).1 + status_gap(*k)
                })
                .sum::<f32>()
        };
    let branch_chrome = BRANCH_ICON + BRANCH_ARROW;
    let measure_git = |frame: &mut Frame<'_>, cap: f32| -> f32 {
        let Some(ref branch) = branch_text else {
            return 0.0;
        };
        let text_cap = (cap - branch_chrome).max(0.0);
        let fitted_branch = fit_branch_label(frame, size, widest, branch, text_cap);
        let mut total = git_sync_w
            + measure_entry_width(
                frame,
                size,
                widest,
                StatusKey::Branch,
                &fitted_branch,
                Some(StatusItem::Branch),
            )
            .1
            + STATUS_GAP;
        if let Some(ref wt) = worktree_text {
            let fitted_wt = ellipsize(frame, wt, size, text_cap);
            total += measure_entry_width(
                frame,
                size,
                widest,
                StatusKey::Worktree,
                &fitted_wt,
                Some(StatusItem::Worktree),
            )
            .1 + STATUS_GAP;
        }
        total * branch_share
    };

    let left_floor = (bar.x + MIN_LEFT_AREA + 16.0).min(bar.right());
    let avail = (right - left_floor).max(0.0);
    let git_full_w = measure_git(frame, BRANCH_MAX_WIDTH);
    let doc_budget = (avail - flags_w - git_full_w).max(0.0);
    let mut doc_w = measure_entries(frame, &items);
    for drop_key in DOCUMENT_DROP_ORDER {
        if doc_w <= doc_budget {
            break;
        }
        let before = items.len();
        items.retain(|(key, ..)| *key != drop_key);
        if items.len() != before {
            doc_w = measure_entries(frame, &items);
        }
    }
    let branch_cap = if branch_text.is_some() && doc_w + flags_w + git_full_w > avail {
        let count = 1 + usize::from(worktree_text.is_some());
        let git_room = ((avail - doc_w - flags_w) / branch_share - git_sync_w).max(0.0);
        (git_room / count as f32 - STATUS_GAP).clamp(BRANCH_MIN_WIDTH, BRANCH_MAX_WIDTH)
    } else {
        BRANCH_MAX_WIDTH
    };

    draw_group(
        frame,
        app,
        &mut motion,
        animate,
        style,
        DOCUMENT,
        items,
        1.0,
        bar,
        &mut right,
        &mut status_hits,
    );

    let min_x = bar.x + 4.0;
    for (text, locked, w) in flags {
        let icon_w = if locked { 13.0 } else { 0.0 };
        let chip = Rect::new(right + 8.0 - w, bar.y + 4.0, w, bar.h - 8.0);
        if chip.x < min_x {
            break;
        }
        frame.rounded(chip, chip.h / 2.0, p.selected_inactive);

        if locked {
            let cy = icon_center_y(app, chip, app.fonts.ui_small);
            icons::lock(frame, (chip.x + 13.0, cy), p.text, bar);
        }

        let x = chip.x + 8.0 + icon_w;
        ui_text_small(frame, app, x, chip, text, p.text, bar);
        right = chip.x - 10.0;
    }

    if let Some(label) = branch_text {
        let start = right;
        draw_git_sync_button(
            app,
            frame,
            bar,
            branch_opacity,
            &mut right,
            &mut status_hits,
        );
        let text_cap = (branch_cap - branch_chrome).max(0.0);
        let mut git_items = Vec::new();
        if let Some(name) = worktree_text {
            let shown = ellipsize(frame, &name, size, text_cap).into_owned();
            git_items.push((StatusKey::Worktree, shown, Some(StatusItem::Worktree)));
        }
        let shown = fit_branch_label(frame, size, widest, &label, text_cap);
        git_items.push((StatusKey::Branch, shown, Some(StatusItem::Branch)));
        draw_group(
            frame,
            app,
            &mut motion,
            animate,
            style,
            &[StatusKey::Worktree, StatusKey::Branch],
            git_items,
            branch_opacity,
            bar,
            &mut right,
            &mut status_hits,
        );
        right = start - (start - right) * branch_share;
    }

    // 空工作区只有工具，不留孤立的分隔线或额外的空白。
    if right < tools_edge {
        let x = (tools_edge + TOOL_GAP / 2.0).floor();
        let line = Rect::new(x, bar.y + (bar.h - 14.0) / 2.0, 1.0, 14.0);
        frame.rect_clipped(line, 0.0, p.tab_divider, bar);
    } else {
        right += TOOL_GAP - ICON_GAP;
    }

    let left = Rect::new(bar.x, bar.y, (right - 16.0 - bar.x).max(0.0), bar.h);
    let mut x = bar.x + 14.0;

    // 底部状态栏左侧仅保留 Vim 模式状态和临时提示消息；文件路径已移至各窗格顶部的路径导航栏。
    let vim = app.vim_status();
    let message = app.status_text().map(std::borrow::Cow::into_owned);
    let message = message.as_deref();

    // Vim 模式的状态（模式、未完成的按键）排在消息之前。
    if let Some(vim) = vim {
        x = ui_text_small(frame, app, x, bar, &vim, p.text, left) + 16.0;
    }

    // 消息放不下时从中间截短，悬停时提示全文；可用宽度不超过 `MIN_TEXT` 时不显示。
    let room = left.right() - x;
    app.hits.status_message = None;
    if let Some(message) = message
        && room > MIN_TEXT
    {
        let shown = ellipsize(frame, message, app.fonts.ui_small, room);
        let end = ui_text_small(frame, app, x, bar, &shown, p.status_message, left);
        if shown != message {
            app.hits.status_message = Some(Rect::new(x, bar.y, end - x, bar.h));
        }
    }

    app.status.motion = motion;
    app.hits.status = status_hits;
}

/// 在状态栏所在的一行绘制 Vim 模式的命令行或查找：开头是 `:`、`/` 或 `?`，其后是输入框。
fn draw_command_line(app: &mut App, frame: &mut Frame<'_>) {
    let Some(mut field) = app.bars.goto_input.take() else {
        return;
    };
    let p = &*app.palette;
    let bar = app.layout.status;
    let title = match app.bars.prompt_kind {
        crate::app::PromptKind::VimSearch { forward: true } => "/",
        crate::app::PromptKind::VimSearch { forward: false } => "?",
        _ => ":",
    };
    let start = super::ui_text(frame, app, bar.x + 14.0, bar, title, p.text, bar) + 2.0;
    let area = Rect::new(start, bar.y, (bar.right() - 14.0 - start).max(0.0), bar.h);
    let focused = app.focus == crate::app::Focus::Prompt;
    let caret = super::fields::draw_bar_field(app, frame, area, &mut field, "", focused);
    app.bars.goto_input = Some(field);
    if caret.is_some() {
        app.ime.cursor = caret;
    }
    // 状态栏的各项没有绘制，不可点击。
    app.hits.status = Vec::new();
}

/// 状态栏上的分支：分支名（分离头指针时是提交号），和上游有差异时加上落后的 `↓N`、领先的
/// `↑M`。
fn branch_label(status: &inlay_git::Status) -> Option<String> {
    use inlay_git::Head;
    let mut label = match status.head.as_ref()? {
        Head::Branch(name) => name.clone(),
        Head::Detached(oid) => format!("({oid})"),
    };
    for count in git::track::counts(status.ahead, status.behind) {
        label.push(' ');
        label.push_str(&count.text);
    }
    Some(label)
}

/// 把 [`branch_label`] 写出的文字（其后可以接着 ` · ` 和正在做的事）拆成分支名、提交数和其余
/// 的文字。Git 的分支名里没有空格，名字之后以空格隔开的 `↓N`、`↑M` 就是提交数。
fn branch_parts(text: &str) -> (&str, Vec<git::track::Count>, &str) {
    let name = text.split(' ').next().unwrap_or_default();
    let mut rest = &text[name.len()..];
    let mut counts = Vec::new();
    while let Some(word) = rest.strip_prefix(' ') {
        let word = word.split(' ').next().unwrap_or_default();
        let side = match word.chars().next() {
            Some('↓') => git::track::Side::Behind,
            Some('↑') => git::track::Side::Ahead,
            _ => break,
        };
        counts.push(git::track::Count {
            text: word.to_owned(),
            side,
        });
        rest = &rest[1 + word.len()..];
    }
    (name, counts, rest)
}

/// 在 `right` 左边排一个墨迹宽 `ink` 的图标按钮，`right` 左移该宽度与 [`ICON_GAP`]（乘以
/// `share`：开关模块时左边各项跟着滑动）；返回按钮底色的范围和图标的中心。
fn icon_slot(bar: Rect, right: &mut f32, ink: f32, share: f32) -> (Rect, (f32, f32)) {
    let cx = *right - ink / 2.0;
    *right -= (ink + ICON_GAP) * share;
    let w = icons::SIDEBAR_WIDTH + 2.0 * BUTTON_PAD;
    let pill = Rect::new(cx - w / 2.0, bar.y + 4.0, w, bar.h - 8.0);
    (pill, (cx, bar.y + bar.h / 2.0))
}

/// 绘制错过提示的提醒：有未经查看即收起的警告或出错时排在终端、Git 面板和远程按钮的左边，
/// 图标为其中最严重的种类；出现、消失的方式与终端开关相同。`right` 是左边剩下的右沿，画完后左移。
fn draw_missed_notices(
    app: &App,
    frame: &mut Frame<'_>,
    bar: Rect,
    right: &mut f32,
    hits: &mut Vec<(Rect, StatusItem)>,
) {
    let missed = app.notices.missed();
    let share = app.motion.module_fx.notices.share(missed.is_some());
    if share <= 0.0 {
        return;
    }
    let opacity = app.motion.module_fx.notices.opacity(missed.is_some());
    let item = StatusItem::Notices;
    let (pill, center) = icon_slot(bar, right, MARK_INK, share);
    let hovered = missed.is_some() && app.pointer.hover == Hover::Status(item);
    frame.with_opacity(opacity, |frame| {
        draw_button(frame, &app.palette, pill, bar, hovered, false);
        let kind = missed.unwrap_or(crate::app::NoticeKind::Warning);
        super::overlays::draw_kind_icon(app, frame, kind, center, bar);
    });
    if missed.is_some() {
        hits.push((pill, item));
    }
}

/// 启用大纲时显示独立的状态栏开关。大纲可见或鼠标悬停时高亮。
fn draw_outline_toggle(
    app: &App,
    frame: &mut Frame<'_>,
    bar: Rect,
    right: &mut f32,
    hits: &mut Vec<(Rect, StatusItem)>,
) {
    let p = &*app.palette;
    let enabled = app.outline_enabled();
    let share = app.motion.module_fx.outline.share(enabled);
    if share <= 0.0 {
        return;
    }
    let opacity = app.motion.module_fx.outline.opacity(enabled);
    let item = StatusItem::Outline;
    let (pill, center) = icon_slot(bar, right, BOX_INK, share);
    let hovered = enabled && app.pointer.hover == Hover::Status(item);
    let open = app.outline_shown();
    frame.with_opacity(opacity, |frame| {
        draw_toggle(frame, p, pill, bar, hovered, open);
    });
    let color = if open || hovered {
        p.text
    } else {
        p.text_muted
    };
    icons::outline(frame, center, color.alpha(opacity), bar);
    if enabled {
        hits.push((pill, item));
    }
}

/// 绘制另一侧辅助栏的开关。图标表示停靠位置，栏内只有大纲时由大纲开关控制。
fn draw_other_terminal_toggle(
    app: &App,
    frame: &mut Frame<'_>,
    bar: Rect,
    right: &mut f32,
    hits: &mut Vec<(Rect, StatusItem)>,
) {
    use crate::app::terminal::Dock;
    let p = &*app.palette;
    let enabled = app.other_terminal_button();
    let share = app.motion.module_fx.other_terminal.share(enabled);
    if share <= 0.0 {
        return;
    }
    let opacity = app.motion.module_fx.other_terminal.opacity(enabled);
    let item = StatusItem::OtherTerminal;
    let (pill, center) = icon_slot(bar, right, BOX_INK, share);
    let hovered = enabled && app.pointer.hover == Hover::Status(item);
    let open = app.terminal_dock_shown(Dock::Other);
    frame.with_opacity(opacity, |frame| {
        draw_toggle(frame, p, pill, bar, hovered, open);
    });
    let color = if open || hovered {
        p.text
    } else {
        p.text_muted
    };
    let side = app.dock_right(Dock::Other);
    icons::panel(frame, center, side, color.alpha(opacity), bar);
    if enabled {
        hits.push((pill, item));
    }
}

/// 绘制状态栏上分支旁的一键同步按钮：仓库配置了远程时显示，点击执行同步、发布或获取；
/// 有领先/落后/未发布时强调色高亮，运行中旋转，成功后短暂显示对勾。
fn draw_git_sync_button(
    app: &App,
    frame: &mut Frame<'_>,
    bar: Rect,
    opacity: f32,
    right: &mut f32,
    hits: &mut Vec<(Rect, StatusItem)>,
) {
    use crate::app::SyncState;
    let state = app.git_sync_state();
    if app.git.status.is_none()
        || state == SyncState::NoRemote
        || *right - HISTORY_INK < bar.x + 4.0
    {
        return;
    }
    let p = &*app.palette;
    let item = StatusItem::GitSync;
    let (pill, center) = icon_slot(bar, right, HISTORY_INK, 1.0);
    let running = app.git.branch.running.is_some();
    let hovered = opacity >= 1.0 && !running && app.pointer.hover == Hover::Status(item);
    frame.with_opacity(opacity, |frame| {
        draw_button(frame, p, pill, bar, hovered, false);
    });
    let done = app.git.branch.finished.filter(|_| !running);
    let leaving = running || done.is_some_and(|clock| clock.linear() < 0.5);
    let check = if running { 0.0 } else { app.sync_check() };
    let busy = matches!(
        state,
        SyncState::Publish | SyncState::Push(_) | SyncState::Pull(_) | SyncState::Both { .. }
    );
    let ink = if leaving {
        p.text_muted
    } else if busy {
        p.accent
    } else if hovered {
        p.text
    } else {
        p.text_muted
    };
    let faded = ink.alpha(ink.a * (1.0 - check) * opacity);
    if leaving {
        icons::sync_turned(frame, center, icons::spin_turn(), faded, bar);
    } else {
        match state {
            SyncState::Publish | SyncState::Push(_) => icons::git_push(frame, center, faded, bar),
            SyncState::Pull(_) => icons::git_pull(frame, center, faded, bar),
            SyncState::Both { .. } => icons::sync(frame, center, faded, bar),
            SyncState::InSync | SyncState::NoRemote | SyncState::Hidden => {
                icons::git_fetch(frame, center, faded, bar)
            }
        }
    }
    if check > 0.0 {
        icons::check(frame, center, 11.0, p.git_added.alpha(check * opacity), bar);
    }
    if opacity >= 1.0 {
        hits.push((pill, item));
    }
}

/// 绘制状态栏上 Git 面板的开关：日志在 Git 面板中时位于终端开关左边，面板显示着时图标亮，否则
/// 灰；出现、消失的方式与终端开关相同。`right` 是左边剩下的右沿，画完后左移；位置记入 `hits`。
fn draw_git_panel_toggle(
    app: &App,
    frame: &mut Frame<'_>,
    bar: Rect,
    right: &mut f32,
    hits: &mut Vec<(Rect, StatusItem)>,
) {
    let p = &*app.palette;
    let enabled = app.git_panel_button();
    let share = app.motion.module_fx.git_panel.share(enabled);
    if share <= 0.0 {
        return;
    }
    let opacity = app.motion.module_fx.git_panel.opacity(enabled);
    let item = StatusItem::GitPanel;
    let (pill, center) = icon_slot(bar, right, HISTORY_INK, share);
    let hovered = enabled && app.pointer.hover == Hover::Status(item);
    let open = app.git_panel_shown();
    frame.with_opacity(opacity, |frame| {
        draw_toggle(frame, p, pill, bar, hovered, open);
    });
    let color = if open || hovered {
        p.text
    } else {
        p.text_muted
    };
    icons::history(frame, center, color.alpha(opacity), bar);
    if enabled {
        hits.push((pill, item));
    }
}

#[cfg(test)]
mod tests;
