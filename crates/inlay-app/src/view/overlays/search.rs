//! 文件内查找条及替换行的绘制。

use super::*;
use crate::icons::Direction;
use crate::layout::SearchButton;

/// 绘制查找条（⌘F、⌥⌘F）：浮在编辑区右上角，内含查找输入框，展开后含替换输入框。
pub(in crate::view) fn draw_search(app: &mut App, frame: &mut Frame<'_>) {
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
    let mut count = match (matches, search.current) {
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
    if search.line_only() {
        count = format!("{} · {count}", t!("workspace-find-line-only"));
    }
    let failed = search.error().is_some()
        || search.line_only()
        || (!query.is_empty() && matches == 0 && !searching);
    let count_color = if failed { p.error } else { p.text_muted };

    // 匹配计数夹紧在输入区内部右端，为输入框保底保留至少 `SEARCH_FIELD_MIN`（90px）可用宽度，
    // 防止「无结果」「正则表达式无效」等长文案压盖左侧展开箭头或挤灭输入框。
    let field = parts.field;
    let count_gap = 10.0;
    let min_input = crate::layout::SEARCH_FIELD_MIN.min(field.w);
    let count_room = (field.w - min_input - count_gap).max(0.0);
    // 分栏查找的范围取决于最后点击的窗格。空间不足时优先保留完整计数。
    if app.effective_preview_mode() == Some(inlay_editor::PreviewMode::Split)
        && app.editor.active().is_some_and(|doc| {
            doc.preview_kind()
                .is_some_and(inlay_editor::PreviewKind::typeset)
        })
    {
        let scope = if app.markdown_focused() {
            t!("preview-mode-preview")
        } else {
            t!("preview-mode-source")
        };
        let scoped = if count.is_empty() {
            scope.to_owned()
        } else {
            format!("{scope} · {count}")
        };
        if frame.measure(Font::ui(app.fonts.ui_small), &scoped) <= count_room {
            count = scoped;
        }
    }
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
