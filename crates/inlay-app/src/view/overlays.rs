//! 浮在编辑区上的条和卡片：查找条、跳转条、快速打开卡片和右上角的提示条。
//!
//! 各元素的几何由 `crate::layout` 计算；本模块按当前状态绘制，并把可点击的按钮记入
//! `App` 上对应的 `*_hits` 表，点击处理在 `app` 各模块中。

use inlay_core::Lines;
use inlay_editor::goto::TargetPos;
use inlay_i18n::t;

use super::*;
use crate::app::{
    ConflictAction, Focus, NoticeKind, PICKER_ICON_X, PICKER_ROW, PICKER_TEXT_X, PickerPart, Recent,
};
use crate::icons::Direction;
use crate::layout::{PickerParts, SearchButton};

mod notice;
pub(super) use notice::draw_notice_stack;
pub(crate) mod picker;
use picker::{
    clip_right, draw_picker_footer, draw_picker_group_headers, draw_picker_selected_pill,
    palette_shows_subtitle,
};

/// 绘制查找条（⌘F、⌥⌘F）：浮在编辑区右上角，内含查找输入框，展开后含替换输入框。
pub(super) fn draw_search(app: &mut App, frame: &mut Frame<'_>) {
    // 绘制时需要更新输入框中记录的几何信息：先将输入框从 `app` 中取出，绘制后放回。
    let mut find = std::mem::take(&mut app.bars.find.input);
    let mut replace = std::mem::take(&mut app.bars.find.replace_input);
    let caret = draw_search_bar(app, frame, &mut find, &mut replace);
    app.bars.find.input = find;
    app.bars.find.replace_input = replace;

    if caret.is_some() {
        app.ime.cursor = caret;
    }
}

/// 绘制查找条的内容，返回有焦点的输入框的光标矩形（供输入法候选框定位）。
///
/// 第一行：左侧是展开替换的箭头和查找输入框，输入框右端是匹配计数；右侧是区分大小写、全字匹配、
/// 正则三个开关，竖线之后是上一个、下一个、关闭，以及「只显示匹配的行」开关。
/// 展开后第二行是替换输入框和两个替换按钮。
fn draw_search_bar(
    app: &App,
    frame: &mut Frame<'_>,
    find: &mut TextField,
    replace: &mut TextField,
) -> Option<Rect> {
    let p = &*app.palette;
    let bar = app.layout.search;
    let parts = SearchParts::new(bar);
    let search = &app.bars.search;
    let hovered = |button| app.pointer.hover == Hover::Search(button);
    let expanded = parts.replace_field.w > 0.0;
    let can_replace = app.can_replace();
    draw_card(frame, p, bar, RADIUS_BAR, p.popup_bg);

    draw_button(
        frame,
        p,
        parts.expand,
        bar,
        can_replace && hovered(SearchButton::Expand),
        false,
    );
    let direction = if app.bars.find.replace_open {
        Direction::Down
    } else {
        Direction::Right
    };
    icons::chevron(
        frame,
        center(parts.expand),
        8.0,
        direction,
        if can_replace {
            p.text_muted
        } else {
            p.text_dim
        },
        bar,
    );

    let query = &search.query;
    let matches = search.total_matches();
    // 正则回溯超出上限时，计数是下限。
    let incomplete = search.gave_up();
    let total = if incomplete {
        format!("{matches}+")
    } else {
        matches.to_string()
    };
    let searching = !search.is_counted();
    let count = match (matches, search.current) {
        (0, _) if query.is_empty() => String::new(),
        _ if search.error().is_some() => t!("workspace-find-regex-invalid").to_owned(),
        (0, _) if searching => t!("workspace-find-searching").to_owned(),
        (0, _) => t!("workspace-find-no-results").to_owned(),
        (_, Some(i)) => format!("{}/{total}{}", i + 1, if searching { "…" } else { "" }),
        (_, None) => {
            let more = if incomplete { "+" } else { "" };
            let count = t!("workspace-find-count", count = matches, more = more);
            format!("{count}{}", if searching { "…" } else { "" })
        }
    };
    let failed = search.error().is_some() || (!query.is_empty() && matches == 0 && !searching);
    let count_color = if failed { p.error } else { p.text_muted };

    // 匹配计数夹紧在输入区内部右端，为输入框保底保留至少 `SEARCH_FIELD_MIN`（90px）可用宽度，
    // 防止「无结果」「正则表达式无效」等长文案压盖左侧展开箭头或挤灭输入框。
    let field = parts.field;
    let count_gap = 10.0;
    let min_input = crate::layout::SEARCH_FIELD_MIN.min(field.w);
    let count_room = (field.w - min_input - count_gap).max(0.0);
    let (shown_count, count_x, text_right) = if count.is_empty() || count_room < 12.0 {
        (Cow::Borrowed(""), field.right(), field.right())
    } else {
        let shown = ellipsize(frame, &count, app.fonts.ui_small, count_room);
        let measured = frame.measure(Font::ui(app.fonts.ui_small), &shown);
        let min_count_x = (field.x + min_input + count_gap).min(field.right());
        let x = (field.right() - measured).clamp(min_count_x, field.right());
        (shown, x, (x - count_gap).max(field.x + min_input))
    };
    if !shown_count.is_empty() {
        let count_clip = Rect::new(
            count_x,
            field.y,
            (field.right() - count_x).max(0.0),
            field.h,
        );
        ui_text_small(
            frame,
            app,
            count_x,
            field,
            &shown_count,
            count_color,
            count_clip,
        );
    }
    let text_area = Rect::new(field.x, field.y, (text_right - field.x).max(0.0), field.h);
    let focused = app.focus == Focus::Search;
    let mut caret = draw_bar_field(
        app,
        frame,
        text_area,
        find,
        t!("workspace-find-placeholder"),
        focused,
    );

    if parts.compact {
        let sep = Rect::new(
            bar.x + 6.0,
            bar.y + BAR_HEIGHT,
            (bar.w - 12.0).max(0.0),
            1.0,
        );
        frame.rect_clipped(sep, 0.0, p.popup_border, bar);
    }

    let toggles = [
        (
            parts.case_toggle,
            search.case_sensitive,
            hovered(SearchButton::Case),
        ),
        (
            parts.word_toggle,
            search.whole_word,
            hovered(SearchButton::Word),
        ),
        (
            parts.regex_toggle,
            search.regex,
            hovered(SearchButton::Regex),
        ),
    ];
    draw_search_options(app, frame, toggles, bar);

    frame.rect(parts.divider, p.popup_border);

    // 没有结果时，上一个、下一个、替换按钮都置灰，悬停也不响应。
    let can_step = matches > 0;
    let step = if can_step { p.text_muted } else { p.text_dim };
    for button in [SearchButton::Prev, SearchButton::Next] {
        let rect = parts.rect(button);
        draw_button(frame, p, rect, bar, can_step && hovered(button), false);
    }
    // 「只显示匹配的行」开关：开启时与三个选项开关一样铺强调色底色。差异标签里用不了（两侧
    // 按改动对齐），预览上也用不了（没有「行」），置灰。
    let on = app.bars.find.filter_lines;
    let filter_usable = app.editor.active().is_none_or(|d| d.diff_view().is_none())
        && !app.combined_active()
        && !app.markdown_focused()
        && !app.markdown_live();
    draw_toggle(
        frame,
        p,
        parts.filter,
        bar,
        filter_usable && hovered(SearchButton::Filter),
        on,
    );
    let filter_color = match (filter_usable, on) {
        (false, _) => p.text_dim,
        (true, true) => p.accent,
        (true, false) => p.text_muted,
    };
    icons::filter(frame, center(parts.filter), filter_color, bar);
    draw_button(
        frame,
        p,
        parts.close,
        bar,
        hovered(SearchButton::Close),
        false,
    );
    icons::chevron(frame, center(parts.prev), 8.0, Direction::Up, step, bar);
    icons::chevron(frame, center(parts.next), 8.0, Direction::Down, step, bar);
    icons::close(frame, center(parts.close), 7.0, p.text_muted, bar);

    if !expanded {
        return caret;
    }

    let replace_alpha = app.bars.find.replace_share().clamp(0.0, 1.0);
    let replace_area = parts.replace_field;
    let replace_clip = bar.intersect(Rect::new(
        bar.x,
        replace_area.y,
        bar.w,
        (bar.bottom() - replace_area.y).max(0.0),
    ));
    frame.with_opacity(replace_alpha, |frame| {
        let line = Rect::new(
            field.x,
            replace_area.y,
            (parts.close.right() - field.x).max(0.0),
            1.0,
        );
        frame.rect_clipped(line, 0.0, p.popup_border, replace_clip);

        let focused = app.focus == Focus::Replace;
        let placeholder = t!("workspace-find-replace-placeholder");
        if replace_clip.h >= BAR_HEIGHT * 0.5 {
            let replace_caret =
                draw_bar_field(app, frame, replace_area, replace, placeholder, focused);
            caret = caret.or(replace_caret);
        }

        // 「替换」「全部替换」是图标按钮，靠右对齐；没有结果时置灰。
        for button in [SearchButton::ReplaceOne, SearchButton::ReplaceAll] {
            let rect = parts.rect(button);
            draw_button(
                frame,
                p,
                rect,
                replace_clip,
                can_step && hovered(button),
                false,
            );

            if button == SearchButton::ReplaceOne {
                icons::replace_one(frame, center(rect), step, replace_clip);
            } else {
                icons::replace_all(frame, center(rect), step, replace_clip);
            }
        }
    });

    caret
}

/// 绘制跳转条（⌃G）：样式与查找条相同，浮在编辑区顶部居中，右端显示总行数。
pub(super) fn draw_goto(app: &mut App, frame: &mut Frame<'_>) {
    let Some(mut field) = app.bars.goto_input.take() else {
        return;
    };

    let caret = {
        let app = &*app;
        let p = &*app.palette;
        let bar = app.prompt_bar();
        draw_card(frame, p, bar, RADIUS_BAR, p.popup_bg);

        // 跳转到行、储藏说明，或者输入新标签的名字。
        let (title, placeholder, hint) = match &app.bars.prompt_kind {
            crate::app::PromptKind::GoTo => {
                let total = app.editor.active().map_or(0, |d| d.text().line_count());
                (
                    t!("workspace-goto-title"),
                    t!("workspace-goto-placeholder"),
                    t!("workspace-goto-total", count = total),
                )
            }
            crate::app::PromptKind::GoToOffset => {
                let view = app.editor.active().and_then(|d| d.hex.as_deref());
                let size = inlay_editor::size_text(view.map_or(0, |v| v.size()));
                (
                    t!("hex-goto-title"),
                    t!("hex-goto-placeholder"),
                    t!("hex-goto-total", size = size),
                )
            }
            crate::app::PromptKind::Stash | crate::app::PromptKind::StashFiles(_) => (
                t!("workspace-stash-title"),
                t!("workspace-stash-placeholder"),
                t!("workspace-stash-hint").to_owned(),
            ),
            crate::app::PromptKind::RenameBranch { .. } => (
                t!("workspace-rename-branch-title"),
                t!("workspace-rename-branch-placeholder"),
                t!("workspace-rename-branch-hint").to_owned(),
            ),
            crate::app::PromptKind::NewTag { at } => (
                t!("workspace-tag-title"),
                t!("workspace-tag-placeholder"),
                t!(
                    "workspace-tag-hint",
                    commit = crate::app::git::log::short(at)
                ),
            ),
            // Vim 模式的命令行与查找画在状态栏所在的一行，不经此处。
            crate::app::PromptKind::VimSearch { .. } | crate::app::PromptKind::VimCommand => {
                ("", "", String::new())
            }
        };
        // 右侧的说明最多占一半宽度，保证输入框留有空间。
        let (size, max) = (app.fonts.ui_small, bar.w / 2.0);
        let hint = super::ellipsize(frame, &hint, size, max).into_owned();
        let hint_x = bar.right() - 14.0 - frame.measure(Font::ui(app.fonts.ui_small), &hint);
        ui_text_small(frame, app, hint_x, bar, &hint, p.text_dim, bar);

        let start = ui_text(frame, app, bar.x + 14.0, bar, title, p.text_muted, bar) + 10.0;
        let area = Rect::new(start, bar.y, (hint_x - 10.0 - start).max(0.0), bar.h);
        let focused = app.focus == Focus::Prompt;
        draw_bar_field(app, frame, area, &mut field, placeholder, focused)
    };

    app.bars.goto_input = Some(field);

    if caret.is_some() {
        app.ime.cursor = caret;
    }
}

/// 绘制面板中第 `i` 条结果所在行 `row` 的悬停底色（选中行由共享弹簧胶囊统一绘制）。
fn draw_pick_row(app: &App, frame: &mut Frame<'_>, row: Rect, i: usize, clip: Rect) {
    if i == app.overlays.picker.selected || app.pointer.hover != Hover::PickerRow(i) {
        return;
    }
    frame.rect_clipped(row.inset(6.0, 1.0), RADIUS_ROW, app.palette.hover, clip);
}

/// 绘制快速打开卡片（⌘P）：上方是输入框，下方是结果列表。
///
/// 文件列表中每条是「文件名 + 淡色的所在目录」，输入框右端显示文件总数。输入框以 `>` 开头时是命令
/// 面板（⇧⌘P），每条是「命令 + 淡色的英文名」，右侧是快捷键；以 `@` 开头时列出当前文档的符号，
/// 按层级缩进名字（有查询时按匹配度重排、改为平铺并附上淡色的上级符号）。列出最近的目录（⌃R）时，
/// 每条是「目录名 + 淡色的上级目录」。
///
/// 文件索引尚未建好时，列表区显示「正在索引文件…」。结果超出列表时右端有滚动条。
pub(super) fn draw_picker(app: &mut App, frame: &mut Frame<'_>) {
    draw_picker_card(app, frame);
    if let Some((list, scroll, content)) = app.picker_list_extent() {
        draw_scrollbar(app, frame, ScrollArea::Picker, 0, list, scroll, content);
    }
}

/// 绘制选择面板的卡片和结果列表，见 [`draw_picker`]。
fn draw_picker_card(app: &mut App, frame: &mut Frame<'_>) {
    if app.picker_is_git() {
        super::git::picker::draw(app, frame);
        return;
    }
    let rect = app.layout.picker;
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }

    if app.overlays.picker.places.is_some() {
        if let Some(caret) = super::editor::places::draw_live(app, frame, rect) {
            app.ime.cursor = Some(caret);
        }
        let bar = crate::app::workspace::picker::picker_parts(app, rect).bar;
        let dock = crate::app::workspace::picker::places_dock_button(bar);
        app.hits.picker_parts = vec![(dock, crate::app::PickerPart::DockPlaces)];
        return;
    }

    let parts = crate::app::workspace::picker::picker_parts(app, rect);
    let (bar, list) = (parts.bar, parts.list);

    let text_right = {
        let app_mut = &mut *app;
        let p = &*app_mut.palette;

        draw_card(frame, p, rect, RADIUS_BAR, p.popup_bg);

        // 输入框一行：左侧是放大镜，中间是输入区，右侧显示条目总数。放大镜与下方各行的文件
        // 图标处于同一条竖直轴线上。
        let x = bar.x + PICKER_ICON_X + icons::FILE_WIDTH / 2.0;
        let cy = bar.y + bar.h / 2.0;
        icons::magnifier(frame, (x, cy), p.text_dim, bar);

        let total = if app_mut.overlays.picker.folders {
            // 「新窗口打开」的提示已移入底栏，顶部输入行不再挤占宽度。
            String::new()
        } else if app_mut.overlays.picker.recent_files {
            t!(
                "workspace-picker-recent-files",
                count = app_mut.overlays.picker.hits.len()
            )
        } else if app_mut.overlays.picker.remote.is_some() {
            // 目录阶段在右端显示正在浏览的主机。
            app_mut.remote_picker_host().unwrap_or_default().to_owned()
        } else if app_mut.overlays.picker.vim_list.is_some()
            || app_mut.overlays.picker.git_forge.is_some()
        {
            String::new()
        } else if app_mut.overlays.picker.languages {
            let count = inlay_syntax::languages().len();
            t!("workspace-picker-languages", count = count)
        } else if let Some(list) = &app_mut.overlays.picker.python {
            let count = list.found.len();
            t!("terminal-python-count", count = count)
        } else if app_mut.overlays.picker.notices {
            let count = app_mut.notices.history().len();
            t!("workspace-picker-notices", count = count)
        } else if app_mut.picker_lists_commands() {
            t!(
                "workspace-picker-commands",
                count = app_mut.overlays.picker.hits.len()
            )
        } else if app_mut.picker_lists_symbols() {
            t!(
                "workspace-picker-symbols",
                count = app_mut.overlays.picker.hits.len()
            )
        } else if picker_goes_to_line(app_mut) {
            let total = app_mut.editor.active().map_or(0, |d| d.text().line_count());
            t!("workspace-goto-total", count = total)
        } else if app_mut.editor.root().is_none() {
            // 没有打开目录：只能输入完整路径，没有文件数可写。
            String::new()
        } else {
            // 有查询时写成「命中数 / 总数」，否则只显示总数，无法看出筛选后的数量。
            let total = app_mut.overlays.picker.index.quick_open_len();
            match app_mut.overlays.picker.index.matches() {
                Some(n) => t!("workspace-picker-files-matched", matched = n, total = total),
                None => t!("workspace-picker-files", count = total),
            }
        };
        if total.is_empty() {
            bar.right() - 14.0
        } else {
            let hint_w = frame.measure(Font::ui(app_mut.fonts.ui_small), &total);
            let hint_x = bar.right() - 14.0 - hint_w;
            ui_text_small(frame, app_mut, hint_x, bar, &total, p.text_muted, bar);
            hint_x - 12.0
        }
    };

    // 输入文本与下方各行的名称从同一个 x 位置开始，右端紧贴右侧提示文字（无提示时释放整行宽度）。
    let text_x = bar.x + PICKER_TEXT_X;
    let text_w = (text_right - text_x).max(0.0);
    let text_area = Rect::new(text_x, bar.y, text_w, bar.h);

    let placeholder = if app.overlays.picker.folders {
        t!("workspace-picker-folders-placeholder")
    } else if app.overlays.picker.recent_files {
        t!("workspace-picker-recent-files-placeholder")
    } else if app.overlays.picker.languages {
        t!("workspace-picker-languages-placeholder")
    } else if app.overlays.picker.python.is_some() {
        t!("terminal-python-placeholder")
    } else if app.overlays.picker.notices {
        t!("workspace-picker-notices-placeholder")
    } else if app.overlays.picker.remote.is_some() {
        match app.remote_picker_host() {
            Some(_) => t!("workspace-picker-remote-folders-placeholder"),
            None => t!("workspace-picker-remote-hosts-placeholder"),
        }
    } else if let Some(list) = &app.overlays.picker.git_forge {
        list.placeholder()
    } else if let Some(list) = &app.overlays.picker.vim_list {
        match list.kind {
            inlay_vim::Listing::Registers => t!("workspace-picker-vim-registers"),
            inlay_vim::Listing::Marks => t!("workspace-picker-vim-marks"),
            inlay_vim::Listing::Buffers => t!("workspace-picker-vim-buffers"),
        }
    } else {
        t!("workspace-picker-placeholder")
    };
    let caret = {
        let app_mut = &mut *app;
        let focused = app_mut.focus == Focus::Picker;
        let mut field = std::mem::take(&mut app_mut.overlays.picker.input);
        let caret = draw_bar_field(app_mut, frame, text_area, &mut field, placeholder, focused);
        app_mut.overlays.picker.input = field;
        caret
    };

    if caret.is_some() {
        app.ime.cursor = caret;
    }

    if rect.h <= BAR_HEIGHT {
        return;
    }

    let border = app.palette.border;
    frame.rect_clipped(
        Rect::new(bar.x + 1.0, bar.bottom(), bar.w - 2.0, 1.0),
        0.0,
        border,
        rect,
    );
    draw_picker_footer(app, frame, parts.footer, rect);

    let file_indexing = app.picker_in_text_mode()
        && !app.picker_lists_commands()
        && !app.picker_lists_symbols()
        && app.picker_indexing();
    if !app.overlays.picker.hits.is_empty() && !file_indexing {
        draw_picker_selected_pill(app, frame, &parts);
    } else {
        app.motion
            .animator
            .remove_layout(crate::app::animation::LayoutKey::PickerSelectedPill);
    }
    let p = &*app.palette;

    if app.overlays.picker.folders {
        app.hits.picker_parts = draw_folder_rows(app, frame, &parts);
        return;
    }
    if app.overlays.picker.remote.is_some() {
        app.hits.picker_parts = draw_remote_rows(app, frame, &parts);
        return;
    }
    if app.overlays.picker.vim_list.is_some() {
        draw_vim_rows(app, frame, &parts);
        return;
    }
    if app.overlays.picker.git_forge.is_some() {
        picker::draw_forge_rows(app, frame, &parts);
        return;
    }
    if app.overlays.picker.languages {
        draw_language_rows(app, frame, &parts);
        return;
    }
    if app.overlays.picker.python.is_some() {
        draw_python_rows(app, frame, &parts);
        return;
    }
    if app.overlays.picker.notices {
        draw_notice_rows(app, frame, &parts);
        return;
    }
    if app.picker_lists_commands() {
        draw_palette_rows(app, frame, &parts);
        return;
    }
    if app.picker_lists_symbols() {
        draw_symbol_rows(app, frame, &parts);
        return;
    }
    // 没有打开目录、也没有写出存在的文件：说明可以输入完整路径或命令。
    if app.editor.root().is_none() && app.overlays.picker.hits.is_empty() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        let message = t!("workspace-picker-no-folder");
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            message,
            p.text_dim,
            list,
        );
        return;
    }
    if app.picker_indexing() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        shimmer_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            t!("workspace-picker-indexing"),
            app.fonts.ui,
            list,
        );
        return;
    }

    if app.overlays.picker.hits.is_empty() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        let message = match app.overlays.picker.goto {
            _ if !picker_goes_to_line(app) => None,
            Some(goto) => Some(goto_message(goto)),
            None => Some(t!("workspace-picker-goto-hint").to_owned()),
        };
        let message = match message {
            Some(message) => message,
            _ if app.overlays.picker.recent_files => {
                match app.overlays.picker.input.text().trim() {
                    "" => t!("workspace-picker-no-recent-files").to_owned(),
                    _ => t!("workspace-picker-no-matching-recent-files").to_owned(),
                }
            }
            _ if app.overlays.picker.index.failed() => t!("workspace-picker-unlisted").to_owned(),
            _ if app.overlays.picker.index.quick_open_len() == 0 => {
                t!("workspace-picker-folder-empty").to_owned()
            }
            _ => t!("workspace-picker-no-matching-files").to_owned(),
        };
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            &message,
            p.text_dim,
            list,
        );
        return;
    }

    let scroll = drawn_scroll(app.overlays.picker.scroll);
    draw_picker_group_headers(app, frame, &parts, scroll);

    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let index = app.overlays.picker.hits[i];
        let row = parts.row(i, scroll);
        // 滚动时列表上下两端的行只露出一部分，绘制时裁剪到列表区域内。
        let clip = row.intersect(list);

        let Some(file) = app.overlays.picker.index.file(index) else {
            continue;
        };

        draw_pick_row(app, frame, row, i, clip);

        let (dir, name) = match file.path.rsplit_once('/') {
            Some((dir, name)) => (dir, name),
            None => ("", file.path),
        };

        let cy = icon_center_y(app, row, app.fonts.ui);
        draw_file_icon(frame, p, (row.x + PICKER_ICON_X, cy), name, clip);

        // 在「最近打开」分组且未拆出自然分组标题时在第一行右侧显示「最近打开」标注。
        let mut right = row.right() - 12.0;
        if i == 0 && app.overlays.picker.recent > 0 && parts.group_split.is_none() {
            let label = t!("workspace-picker-recently-opened");
            right -= frame.measure(Font::ui(app.fonts.ui_small), label);
            ui_text_small(frame, app, right, row, label, p.text_muted, clip);
            right -= 12.0;
        }

        // 查询命中的字用强调色标出，文件名和目录名分别标注；按右侧边界截短并裁剪，防止撞字。
        let matched = app.picker_matched(i);
        let dir_len = file.path.chars().count() - name.chars().count();
        let name_x = row.x + PICKER_TEXT_X;
        let name_room = (right - name_x).max(0.0);
        let shown_name = ellipsize(frame, name, app.fonts.ui, name_room);
        let in_name: Vec<usize> = if shown_name.len() == name.len() {
            matched
                .iter()
                .filter_map(|&c| c.checked_sub(dir_len))
                .collect()
        } else {
            Vec::new()
        };
        let text_clip = clip_right(clip, right);
        let at = (name_x, row);
        let x = marked_label(
            frame,
            app,
            app.fonts.ui,
            at,
            &shown_name,
            &in_name,
            p.text,
            text_clip,
        );

        if !dir.is_empty() {
            let room = (right - x - 8.0).max(0.0);
            if room > 20.0 {
                let shown = ellipsize(frame, dir, app.fonts.ui_small, room);
                // 从中间截短了的目录下标对不上，不标。
                let in_dir: Vec<usize> = if shown.len() == dir.len() {
                    matched.iter().copied().filter(|&c| c < dir_len).collect()
                } else {
                    Vec::new()
                };
                let at = (x + 8.0, row);
                let size = app.fonts.ui_small;
                marked_label(
                    frame,
                    app,
                    size,
                    at,
                    &shown,
                    &in_dir,
                    p.text_muted,
                    text_clip,
                );
            }
        }
    }
}

/// 绘制连接远端主机的选择面板：图标、名字，其后是淡色的说明；各行之后（没有行时在第一行的
/// 位置）是正在读取、读取失败或没有匹配项的说明。
///
/// 返回各行行尾「✕」的矩形。
fn draw_remote_rows(
    app: &App,
    frame: &mut Frame<'_>,
    parts: &PickerParts,
) -> Vec<(Rect, PickerPart)> {
    use crate::app::remote::picker::RowIcon;

    let p = &*app.palette;
    let list = parts.list;
    let mut hits = Vec::new();
    let Some(rows) = app.overlays.picker.remote.as_ref().map(|shown| &shown.rows) else {
        return hits;
    };
    let scroll = drawn_scroll(app.overlays.picker.scroll);
    let count = app.overlays.picker.hits.len();
    for i in parts.visible(scroll, count) {
        let Some(item) = rows.get(app.overlays.picker.hits[i]) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        let forget = PickerPart::ForgetRemote(i);
        let selected = i == app.overlays.picker.selected;
        draw_pick_row(app, frame, row, i, clip);
        if !selected && app.pointer.hover == Hover::PickerPart(forget) {
            frame.rect_clipped(row.inset(6.0, 1.0), RADIUS_ROW, p.hover, clip);
        }
        let cy = icon_center_y(app, row, app.fonts.ui);
        // 各种图标的中心与文件图标的中心对齐。
        let middle = row.x + PICKER_ICON_X + icons::FILE_WIDTH / 2.0;
        match item.icon {
            RowIcon::Host => icons::server(frame, (middle, cy), p.text_muted, clip),
            RowIcon::Config => icons::gear(frame, (middle, cy), p.text_muted, clip),
            RowIcon::Project => {
                draw_file_icon(frame, p, (row.x + PICKER_ICON_X, cy), &item.title, clip);
            }
            RowIcon::Folder | RowIcon::Open => {
                let x = middle - icons::FOLDER_WIDTH / 2.0;
                let open = item.icon == RowIcon::Open;
                icons::folder(frame, (x, cy - 6.0), open, p.folder, clip);
            }
        }
        let x = ui_text(
            frame,
            app,
            row.x + PICKER_TEXT_X,
            row,
            &item.title,
            p.text,
            clip,
        );
        // 可以移除的行在行尾有「✕」，只在选中或悬停时显示，位置同最近目录面板中的一样。
        let mut right = row.right() - 14.0;
        if item.removable {
            let close = Rect::new(
                row.right() - 8.0 - BUTTON_SMALL,
                row.y + 2.0,
                BUTTON_SMALL,
                row.h - 4.0,
            );
            let hovered = matches!(app.pointer.hover,
                Hover::PickerRow(r) | Hover::PickerPart(PickerPart::ForgetRemote(r)) if r == i);
            if selected || hovered {
                let over = app.pointer.hover == Hover::PickerPart(forget);
                draw_button(frame, p, close, clip, over, false);
                icons::close(frame, center(close), 6.5, p.text_muted, clip);
                hits.push((close, forget));
            }
            right = close.x - 8.0;
        }
        // 选中的一行在右端提示可用的按键，说明文字让出相应的位置。
        if let Some(hint) = item.hint.filter(|_| selected) {
            right -= frame.measure(Font::ui(app.fonts.ui_small), hint);
            ui_text_small(frame, app, right, row, hint, p.text_dim, clip);
            right -= 12.0;
        }
        let room = (right - x - 12.0).max(0.0);
        if room > 20.0 && !item.detail.is_empty() {
            let text = ellipsize(frame, &item.detail, app.fonts.ui_small, room);
            ui_text_small(frame, app, x + 12.0, row, &text, p.text_dim, clip);
        }
    }
    if let Some(message) = app.remote_picker_message() {
        let y = list.y + count as f32 * PICKER_ROW - scroll;
        let row = Rect::new(list.x, y, list.w, PICKER_ROW);
        if row.intersect(list).h > 0.0 {
            ui_text(
                frame,
                app,
                list.x + PICKER_TEXT_X,
                row,
                &message,
                p.text_dim,
                list,
            );
        }
    }
    hits
}

/// 绘制 Vim 模式的寄存器、标记或文档的列表：名字，其后是淡色的内容预览。
fn draw_vim_rows(app: &App, frame: &mut Frame<'_>, parts: &PickerParts) {
    let p = &*app.palette;
    let list = parts.list;
    let Some(rows) = app
        .overlays
        .picker
        .vim_list
        .as_ref()
        .map(|shown| &shown.rows)
    else {
        return;
    };
    if app.overlays.picker.hits.is_empty() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        let message = t!("workspace-picker-vim-empty");
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            message,
            p.text_dim,
            list,
        );
        return;
    }
    let scroll = drawn_scroll(app.overlays.picker.scroll);
    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let Some(item) = rows.get(app.overlays.picker.hits[i]) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        draw_pick_row(app, frame, row, i, clip);
        let x = ui_text(
            frame,
            app,
            row.x + PICKER_TEXT_X,
            row,
            &item.label,
            p.text,
            clip,
        );
        let room = (row.right() - 14.0 - x - 12.0).max(0.0);
        if room > 20.0 {
            let text = ellipsize(frame, &item.text, app.fonts.ui_small, room);
            ui_text_small(frame, app, x + 12.0, row, &text, p.text_dim, clip);
        }
    }
}

/// 绘制命令面板的结果列表：命令名，其后是淡色的英文名，右侧是快捷键；最近执行过的命令
/// 分组的第一行标注「最近使用」。
fn draw_palette_rows(app: &App, frame: &mut Frame<'_>, parts: &PickerParts) {
    let p = &*app.palette;
    let list = parts.list;
    if app.overlays.picker.hits.is_empty() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            t!("workspace-picker-no-matching-commands"),
            p.text_dim,
            list,
        );
        return;
    }

    let scroll = drawn_scroll(app.overlays.picker.scroll);
    draw_picker_group_headers(app, frame, parts, scroll);
    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let Some(&action) = crate::app::palette().get(app.overlays.picker.hits[i]) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        draw_pick_row(app, frame, row, i, clip);

        let mut right = row.right() - 14.0;
        let family = app.palette_family(i, action);
        if family.is_none()
            && let Some(shortcut) = keymap::shortcut(action)
        {
            let kw = measure_kbd(frame, app.fonts.ui_small, &shortcut);
            draw_kbd(app, frame, right - kw, row, &shortcut, clip);
            right -= kw + 12.0;
        }
        if i == 0 && app.overlays.picker.recent > 0 && parts.group_split.is_none() {
            let label = t!("workspace-picker-recently-used");
            right -= frame.measure(Font::ui(app.fonts.ui_small), label);
            ui_text_small(frame, app, right, row, label, p.text_muted, clip);
            right -= 16.0;
        }

        // 查询命中的字用强调色标出来：中文名、英文名谁命中标谁；按右侧快捷键/标注边界截断并裁剪。
        let title = family.unwrap_or_else(|| action.title());
        let title_x = row.x + PICKER_TEXT_X;
        let title_room = (right - title_x).max(0.0);
        let shown_title = truncate_end(frame, title, app.fonts.ui, title_room);
        let marked = if shown_title.len() == title.len() {
            app.palette_matched(title)
        } else {
            let keep = shown_title.chars().count().saturating_sub(1);
            app.palette_matched(title)
                .into_iter()
                .filter(|&c| c < keep)
                .collect()
        };
        let text_clip = clip_right(clip, right);
        let at = (title_x, row);
        let x = marked_label(
            frame,
            app,
            app.fonts.ui,
            at,
            &shown_title,
            &marked,
            p.text,
            text_clip,
        );
        let detail = action.english();
        let room = (right - x - 8.0).max(0.0);
        if family.is_none() && palette_shows_subtitle(title, detail) && room > 20.0 {
            let text = ellipsize(frame, detail, app.fonts.ui_small, room);
            let marked = if text.len() == detail.len() {
                app.palette_matched(&text)
            } else {
                Vec::new()
            };
            let (at, size) = ((x + 8.0, row), app.fonts.ui_small);
            marked_label(
                frame,
                app,
                size,
                at,
                &text,
                &marked,
                p.text_muted,
                text_clip,
            );
        }
    }
}

/// 绘制语言列表：每行开头是这种语言的文件的图标，名字中命中查询的字标出，右侧淡色写出
/// 扩展名；当前文档的语言在最右边打勾。
fn draw_language_rows(app: &App, frame: &mut Frame<'_>, parts: &PickerParts) {
    use crate::app::LanguageRow;
    let p = &*app.palette;
    let list = parts.list;
    if app.overlays.picker.hits.is_empty() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        let message = t!("workspace-picker-no-matching-languages");
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            message,
            p.text_dim,
            list,
        );
        return;
    }
    let current = app.editor.active().map(|d| d.highlighter.language().id);
    let scroll = drawn_scroll(app.overlays.picker.scroll);
    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let Some(language) = LanguageRow::of(app.overlays.picker.hits[i]) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        draw_pick_row(app, frame, row, i, clip);
        let listed = language.language();
        let cy = icon_center_y(app, row, app.fonts.ui);
        if let Some(listed) = listed {
            let (glyph, color) = p.language_icon(listed);
            icons::file(frame, (row.x + PICKER_ICON_X, cy - 7.5), glyph, color, clip);
        }
        let mut right = row.right() - 14.0;
        if listed.is_some_and(|l| Some(l.id) == current) {
            right -= 9.0;
            icons::check(frame, (right + 4.5, cy), 9.0, p.accent, clip);
            right -= 12.0;
        }
        let extensions = language.extensions();
        if !extensions.is_empty() {
            right -= frame.measure(Font::ui(app.fonts.ui_small), &extensions);
            ui_text_small(frame, app, right, row, &extensions, p.text_muted, clip);
            right -= 16.0;
        }
        let title = language.title();
        let marked = app.language_matched(i);
        let at = (row.x + PICKER_TEXT_X, row);
        let clip = Rect::new(clip.x, clip.y, (right - clip.x).max(0.0), clip.h);
        marked_label(frame, app, app.fonts.ui, at, title, &marked, p.text, clip);
    }
}

/// 绘制 Python 解释器：每行开头是 Python 的图标（「自动选择」没有），名字中命中查询的字标出，
/// 右侧淡色写出路径，当前的选择后面打勾。路径过长时从中间截短，最多占行宽的一半。
fn draw_python_rows(app: &App, frame: &mut Frame<'_>, parts: &PickerParts) {
    use crate::app::terminal::python::picker::PythonRow;
    let p = &*app.palette;
    let list = parts.list;
    let Some(python) = app.overlays.picker.python.as_ref() else {
        return;
    };
    if app.overlays.picker.hits.is_empty() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        let message = t!("terminal-python-none");
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            message,
            p.text_dim,
            list,
        );
        return;
    }
    let chosen = app.chosen_python();
    let language = inlay_syntax::languages().iter().find(|l| l.id == "python");
    let scroll = drawn_scroll(app.overlays.picker.scroll);
    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let Some(item) = python.row(app.overlays.picker.hits[i]) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        draw_pick_row(app, frame, row, i, clip);
        let cy = icon_center_y(app, row, app.fonts.ui);
        let current = match item {
            PythonRow::Auto => chosen.is_none(),
            PythonRow::Interpreter(found) => chosen.as_ref() == Some(&found.python),
        };
        if let (PythonRow::Interpreter(_), Some(language)) = (item, language) {
            let (glyph, color) = p.language_icon(language);
            icons::file(frame, (row.x + PICKER_ICON_X, cy - 7.5), glyph, color, clip);
        }
        let mut right = row.right() - 14.0;
        if current {
            right -= 9.0;
            icons::check(frame, (right + 4.5, cy), 9.0, p.accent, clip);
            right -= 12.0;
        }
        let detail = python.detail(item);
        let size = app.fonts.ui_small;
        let detail = crate::view::ellipsize(frame, &detail, size, row.w / 2.0);
        right -= frame.measure(Font::ui(size), &detail);
        ui_text_small(frame, app, right, row, &detail, p.text_muted, clip);
        right -= 16.0;
        let title = python.title(item);
        let marked = app.python_matched(i);
        let at = (row.x + PICKER_TEXT_X, row);
        let clip = Rect::new(clip.x, clip.y, (right - clip.x).max(0.0), clip.h);
        marked_label(frame, app, app.fonts.ui, at, &title, &marked, p.text, clip);
    }
}

/// 绘制最近的提示：每行开头是提示种类的图标，消息中命中查询的字标出，右侧淡色写出显示的时间。
fn draw_notice_rows(app: &App, frame: &mut Frame<'_>, parts: &PickerParts) {
    let p = &*app.palette;
    let list = parts.list;
    if app.overlays.picker.hits.is_empty() {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        let message = match app.notices.history().is_empty() {
            true => t!("workspace-picker-no-notices"),
            false => t!("workspace-picker-no-matching-notices"),
        };
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            message,
            p.text_dim,
            list,
        );
        return;
    }
    let now = std::time::Instant::now();
    let scroll = drawn_scroll(app.overlays.picker.scroll);
    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let Some(logged) = app.notices.history().get(app.overlays.picker.hits[i]) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        draw_pick_row(app, frame, row, i, clip);
        let icon = (
            row.x + PICKER_ICON_X + icons::FILE_WIDTH / 2.0,
            icon_center_y(app, row, app.fonts.ui),
        );
        draw_kind_icon(app, frame, logged.kind, icon, clip);
        let ago = logged.ago(now);
        let right = row.right() - 14.0 - frame.measure(Font::ui(app.fonts.ui_small), &ago);
        ui_text_small(frame, app, right, row, &ago, p.text_muted, clip);
        let room = (right - 16.0 - row.x - PICKER_TEXT_X).max(0.0);
        let text = ellipsize(frame, &logged.text, app.fonts.ui, room);
        let marked = match text.len() == logged.text.len() {
            true => app.notice_history_matched(i),
            false => Vec::new(),
        };
        let at = (row.x + PICKER_TEXT_X, row);
        marked_label(frame, app, app.fonts.ui, at, &text, &marked, p.text, clip);
    }
}

/// 在 `center` 处绘制提示种类 `kind` 的图标：信息、完成、警告、出错各用其颜色。
pub(super) fn draw_kind_icon(
    app: &App,
    frame: &mut Frame<'_>,
    kind: NoticeKind,
    center: (f32, f32),
    clip: Rect,
) {
    let p = &*app.palette;
    match kind {
        NoticeKind::Info => icons::info(frame, center, p.accent, clip),
        NoticeKind::Done => icons::done(frame, center, p.git_added, clip),
        NoticeKind::Warning => icons::warning(frame, center, p.warning, clip),
        NoticeKind::Error => icons::error(frame, center, p.error, clip),
    }
}

/// 绘制当前文档的符号列表：与大纲相同的种类图标，名称，其后是淡色的上级符号（所属的类型或
/// 标题），右侧是淡色的符号种类。查询为空时图标和名称一起按层级缩进，不写上级符号。
fn draw_symbol_rows(app: &App, frame: &mut Frame<'_>, parts: &PickerParts) {
    let p = &*app.palette;
    let list = parts.list;
    let empty = match &app.overlays.picker.symbols {
        None => Some(t!("workspace-no-open-file")),
        Some(s) if s.too_large => Some(t!("workspace-picker-symbols-too-large")),
        Some(s) if s.items.is_empty() => Some(t!("workspace-picker-no-symbols")),
        Some(_) if app.overlays.picker.hits.is_empty() => {
            Some(t!("workspace-picker-no-matching-symbols"))
        }
        Some(_) => None,
    };
    if let Some(message) = empty {
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        ui_text(
            frame,
            app,
            list.x + PICKER_TEXT_X,
            row,
            message,
            p.text_dim,
            list,
        );
        return;
    }
    let Some(symbols) = app.overlays.picker.symbols.as_ref() else {
        return;
    };

    let scroll = drawn_scroll(app.overlays.picker.scroll);
    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let Some(symbol) = symbols.items.get(app.overlays.picker.hits[i]) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        draw_pick_row(app, frame, row, i, clip);

        // 查询为空时列表按文件顺序排列，是完整的符号树，图标和名字一起按层级缩进；有查询时按
        // 匹配度重排，缩进会浮空，改由行尾的上级符号表示归属。
        let indent = if symbols.indented {
            symbol_indent(symbol.depth, row.w)
        } else {
            0.0
        };
        // 第一层的图标与其他列表的文件图标、输入框的放大镜在同一条竖直轴线上。
        let cy = icon_center_y(app, row, app.fonts.ui);
        let (glyph, color) = p.symbol_icon(symbol.kind);
        let icon_x = row.x + PICKER_ICON_X + indent;
        icons::symbol(frame, (icon_x, cy - 7.5), glyph, color, clip);

        let label = symbol.kind.label();
        let right = row.right() - 14.0 - frame.measure(Font::ui(app.fonts.ui_small), label);
        ui_text_small(frame, app, right, row, label, p.text_muted, clip);

        let name_x = row.x + PICKER_TEXT_X + indent;
        let room = (right - name_x - 16.0).max(0.0);
        let name = ellipsize(frame, &symbol.name, app.fonts.ui, room);
        let x = ui_text(frame, app, name_x, row, &name, p.text, clip);
        let room = (right - x - 8.0 - 16.0).max(0.0);
        if !symbols.indented
            && let Some(container) = &symbol.container
            && room > 20.0
        {
            let container = ellipsize(frame, container, app.fonts.ui_small, room);
            ui_text_small(frame, app, x + 8.0, row, &container, p.text_muted, clip);
        }
    }
}

/// 符号行的缩进（逻辑像素）：每深一层缩进 `TREE_INDENT`，与侧栏大纲相同；最多占到行宽的三分之一，
/// 使名字和右侧的种类名仍有位置。
fn symbol_indent(depth: usize, width: f32) -> f32 {
    (depth as f32 * TREE_INDENT).min(width / 3.0)
}

/// 绘制最近打开的目录和文件：图标、名字，其后是淡色的上级目录；选中或悬停的那一行右端有
/// 「✕」，点击后从最近列表中移除这一项。返回画出的「✕」，点击和悬停按它们判断。
fn draw_folder_rows(
    app: &App,
    frame: &mut Frame<'_>,
    parts: &PickerParts,
) -> Vec<(Rect, PickerPart)> {
    let p = &*app.palette;
    let list = parts.list;
    if app.overlays.picker.hits.is_empty() {
        let root = app.session_path();
        let other = app.state.recent.iter().any(|f| Some(f.as_path()) != root);
        let files = app
            .state
            .recent_files
            .iter()
            .any(|f| !app.state.file_in_workspace(f));
        let message = if other || files {
            t!("workspace-picker-no-matching-folders")
        } else {
            t!("workspace-picker-no-recent-folders")
        };
        let row = Rect::new(list.x, list.y, list.w, list.h.min(PICKER_ROW));
        let x = list.x + PICKER_TEXT_X;
        ui_text(frame, app, x, row, message, p.text_dim, list);
        return Vec::new();
    }

    let mut hits = Vec::new();
    let scroll = drawn_scroll(app.overlays.picker.scroll);
    let parents = app.recent_folder_parents();
    let file_parents = app.recent_file_parents();
    for i in parts.visible(scroll, app.overlays.picker.hits.len()) {
        let index = app.overlays.picker.hits[i];
        let entry = app.recent_entry(index);
        let parent = match entry {
            Some(Recent::Folder(_)) => parents.get(index),
            _ => file_parents.get(index - app.state.recent.len()),
        };
        let (Some(entry), Some(parent)) = (entry, parent) else {
            continue;
        };
        let row = parts.row(i, scroll);
        let clip = row.intersect(list);
        let forget = PickerPart::ForgetFolder(i);
        let selected = i == app.overlays.picker.selected;
        let hovered = matches!(app.pointer.hover,
            Hover::PickerRow(r) | Hover::PickerPart(PickerPart::ForgetFolder(r)) if r == i);
        draw_pick_row(app, frame, row, i, clip);
        if !selected && app.pointer.hover == Hover::PickerPart(forget) {
            frame.rect_clipped(row.inset(6.0, 1.0), RADIUS_ROW, p.hover, clip);
        }

        // 目录图标与文件列表的文件图标、输入框的放大镜在同一条竖直轴线上。
        let cy = icon_center_y(app, row, app.fonts.ui);
        let x = row.x + PICKER_ICON_X + (icons::FILE_WIDTH - icons::FOLDER_WIDTH) / 2.0;
        let name = match entry {
            Recent::Folder(folder) => {
                if crate::app::recent_host(folder).is_some() {
                    icons::server(
                        frame,
                        (x + icons::FOLDER_WIDTH / 2.0, cy),
                        p.text_muted,
                        clip,
                    );
                } else if app.recent_group(folder).is_some() {
                    icons::folders(frame, (x, cy - 6.0), p.folder, clip);
                } else {
                    icons::folder(frame, (x, cy - 6.0), false, p.folder, clip);
                }
                app.recent_title(folder)
            }
            Recent::File(file) => {
                let name = inlay_editor::display_name(file).into_owned();
                draw_file_icon(frame, p, (row.x + PICKER_ICON_X, cy), &name, clip);
                name
            }
        };

        // 「✕」只在选中或悬停时显示，但位置始终预留，名称和上级目录不会因它出现而移动。
        let close = Rect::new(
            row.right() - 8.0 - BUTTON_SMALL,
            row.y + 2.0,
            BUTTON_SMALL,
            row.h - 4.0,
        );
        if selected || hovered {
            let over = app.pointer.hover == Hover::PickerPart(forget);
            draw_button(frame, p, close, clip, over, false);
            icons::close(frame, center(close), 6.5, p.text_muted, clip);
            hits.push((close, forget));
        }

        // 查询命中的字用强调色标出；截短了的文字下标对不上，不标。上级目录放不下时截短，同名
        // 目录保留区分彼此的部分（见 `fit_parent`）。
        let (in_name, in_parent) = app.folder_matched(i);
        let tag = match entry {
            Recent::Folder(folder) => app.recent_tag(folder),
            Recent::File(_) => None,
        };
        let tag_w = tag.map_or(0.0, |tag| 6.0 + frame.measure(Font::ui(app.fonts.ui), tag));
        let width = close.x - 8.0 - (row.x + PICKER_TEXT_X);
        let parent_w = recent_parent_space(frame, parent, app.fonts.ui_small, width);
        let room = (width - tag_w - parent_w).max(0.0);
        let shown = ellipsize(frame, &name, app.fonts.ui, room);
        let marks = if shown.len() == name.len() {
            in_name
        } else {
            Vec::new()
        };
        let at = (row.x + PICKER_TEXT_X, row);
        let mut x = marked_label(frame, app, app.fonts.ui, at, &shown, &marks, p.text, clip);
        if let Some(tag) = tag {
            x = ui_text(frame, app, x + 6.0, row, tag, p.text_muted, clip);
        }
        let room = close.x - 8.0 - (x + 8.0);
        if !parent.text.is_empty() && room > 20.0 {
            let shown = fit_parent(frame, parent, app.fonts.ui_small, room);
            let marks = if shown == parent.text {
                in_parent
            } else {
                Vec::new()
            };
            let (at, size) = ((x + 8.0, row), app.fonts.ui_small);
            marked_label(frame, app, size, at, &shown, &marks, p.text_muted, clip);
        }
    }
    hits
}

/// 提示条与所在区域（[`App::overlay_area`]）右上角之间的距离（逻辑像素），上边和右边相同。
const NOTICE_MARGIN: f32 = 8.0;
/// 提示条、冲突卡片左侧图标的中心离卡片左边的距离（逻辑像素）。
const NOTICE_ICON_X: f32 = 16.0;
/// 提示条、冲突卡片中文字离卡片左边的距离（逻辑像素）。
pub(crate) const NOTICE_TEXT_X: f32 = 30.0;
/// 提示条的高度（逻辑像素）。
const NOTICE_H: f32 = 36.0;

/// 绘制当前文档的冲突卡片：靠在右上角，左边是提醒图标和一句「已被其他程序修改」的说明，
/// 右边依次是「比较」「使用磁盘版本」「保留当前修改」。
///
/// 返回卡片和各按钮的矩形；当前文档没有冲突时不绘制，返回 `None`。卡片一直显示到用户选择
/// 为止，不会自动消失。名字太长时从中间截短。
pub(super) fn draw_conflict(
    app: &App,
    frame: &mut Frame<'_>,
) -> Option<(Rect, Vec<(Rect, ConflictAction)>)> {
    let name = app.active_conflict()?;
    let p = &*app.palette;
    let area = app.overlay_area();
    let font = app.fonts.ui;

    let labels: Vec<f32> = ConflictAction::ALL
        .iter()
        .map(|a| frame.measure(Font::ui(font), a.label()) + 16.0)
        .collect();
    let buttons_w: f32 = labels.iter().sum::<f32>() + BUTTON_GAP * (labels.len() - 1) as f32;
    let fixed = frame.measure(
        Font::ui(font),
        &t!("workspace-conflict-modified", name = ""),
    );
    // 文字与按钮之间留 16，按钮右边留 8。
    let room =
        (area.w - 2.0 * NOTICE_MARGIN - 20.0 - NOTICE_TEXT_X - 16.0 - buttons_w - 8.0 - fixed)
            .max(24.0);
    let name = ellipsize(frame, &name, font, room).into_owned();
    let message = t!("workspace-conflict-modified", name = name);
    let text_w = frame.measure(Font::ui(font), &message);
    let width = NOTICE_TEXT_X + text_w + 16.0 + buttons_w + 8.0;
    let top = app.overlay_top() + NOTICE_MARGIN;
    let card = Rect::new(area.right() - NOTICE_MARGIN - width, top, width, 36.0);

    draw_card(frame, p, card, RADIUS_BAR, p.popup_bg);
    let icon = (
        card.x + NOTICE_ICON_X,
        text_icon_center_y(app, card, font, &message),
    );
    icons::warning(frame, icon, p.warning, card);
    ui_text(
        frame,
        app,
        card.x + NOTICE_TEXT_X,
        card,
        &message,
        p.text,
        card,
    );

    let mut x = card.right() - 8.0 - buttons_w;
    let y = card.y + (card.h - BUTTON_SMALL) / 2.0;
    let mut buttons = Vec::new();
    for (&action, w) in ConflictAction::ALL.iter().zip(labels) {
        let button = Rect::new(x, y, w, BUTTON_SMALL);
        let hovered = app.pointer.hover == Hover::ConflictButton(action);
        draw_button(frame, p, button, card, hovered, false);
        ui_text(
            frame,
            app,
            button.x + 8.0,
            button,
            action.label(),
            p.accent,
            card,
        );
        buttons.push((button, action));
        x += w + BUTTON_GAP;
    }
    Some((card, buttons))
}

/// 快速打开是否只写了位置（`:行`）：在当前文件中跳转，不列出文件。
fn picker_goes_to_line(app: &App) -> bool {
    app.picker_in_text_mode()
        && app
            .overlays
            .picker
            .input
            .text()
            .trim_start()
            .starts_with(':')
}

/// 快速打开中只写位置时的说明：转到哪一处，或选中哪一段。
fn goto_message(goto: TargetPos) -> String {
    // 行号、列号按文字传入：作为数字时会按界面语言加上千位分隔符。
    let place = |line: i64, col: Option<usize>| {
        let line = line.to_string();
        match col {
            Some(col) => {
                let column = col.to_string();
                t!(
                    "workspace-picker-place-line-column",
                    line = line,
                    column = column
                )
            }
            None => t!("workspace-picker-place-line", line = line),
        }
    };
    let line = goto.line.unsigned_abs().to_string();
    match (goto.end, goto.col) {
        (Some((end, col)), _) => {
            let (start, end) = (place(goto.line, goto.col), place(end as i64, col));
            t!("workspace-picker-goto-range", start = start, end = end)
        }
        _ if goto.line < 0 => t!("workspace-picker-goto-last-line", line = line),
        (None, Some(col)) => {
            let column = col.to_string();
            t!(
                "workspace-picker-goto-line-column",
                line = line,
                column = column
            )
        }
        (None, None) => t!("workspace-picker-goto-line", line = line),
    }
    .to_owned()
}
