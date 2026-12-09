//! 编辑区顶部的路径导航栏（面包屑）：文件路径（文件名前带文件类型图标）、配置键路径和代码符号路径。
//!
//! 放不下时依次折叠靠近开头的中间目录、省略开头目录、折叠外层代码符号，最后才截短文件名或当前符号。

use inlay_editor::symbols::SymbolKind;

use super::*;
use crate::app::{
    BreadcrumbTarget, CRUMB_PAD, Crumb, FILE_ICON_SLOT, MenuButton, SYMBOL_ICON_SLOT,
    symbol_display_name,
};

/// 路径导航栏左右内边距（逻辑像素），与底部状态栏和编辑区左侧留白保持一致。
const PAD_X: f32 = 14.0;

/// 相邻两段文字之间的距离（逻辑像素），右向小箭头绘制在正中。
const CRUMB_GAP: f32 = 20.0;

/// 路径导航栏中显示的一段路径。
struct ShownPath<'a> {
    /// 在 `App::crumbs` 中的下标；折叠若干中间目录后的「…」为 `None`。
    index: Option<usize>,
    /// 显示的文字。
    name: Cow<'a, str>,
}

/// 路径导航栏中显示的一段代码符号。
struct ShownSymbol<'a> {
    /// 符号下标和种类；折叠若干外层符号后的「…」为 `None`。
    meta: Option<(usize, SymbolKind)>,
    /// 显示的文字。
    name: Cow<'a, str>,
}

/// 绘制当前窗格顶部的路径导航栏，并更新本帧可点击路径段与符号段的命中区域（`Hits::crumbs`）。
///
/// 路径导航栏与编辑区同底色、无重横线；仅在当前窗格内容向下滚动时，在栏下沿绘制极淡的过渡阴影。
pub(in crate::view) fn draw_breadcrumbs(app: &mut App, frame: &mut Frame<'_>) {
    let bar = app.layout.breadcrumb;
    if bar.h <= 0.0 || bar.w <= 0.0 {
        app.hits.crumbs.clear();
        app.hits.crumb_symbols = None;
        return;
    }

    // 确保无事件循环驱动的场景（如快照测试或刚切换文档的首帧）也能拿到符号。
    app.sync_breadcrumb_symbols(std::time::Instant::now());

    let palette = std::sync::Arc::clone(&app.palette);
    let p = &*palette;
    frame.surface_clipped(bar, 0.0, p.editor_bg, bar);

    let crumbs = app.crumbs();
    if crumbs.is_empty() {
        app.hits.crumbs.clear();
        app.hits.crumb_symbols = None;
        return;
    }

    let active_doc_id = app.editor.active().map(|d| d.id);
    let file_icon_name = app.editor.active().map(tab_icon_name).unwrap_or_default();
    let key_path = app.key_path();
    let mut symbols: Vec<(usize, SymbolKind, String)> = Vec::new();
    let mut crumb_symbols = None;
    if key_path.is_none()
        && let Some((all, generation)) = app.breadcrumb_symbols_with_gen()
    {
        symbols = app
            .breadcrumb_symbol_path()
            .into_iter()
            .filter_map(|idx| {
                let sym = all.get(idx)?;
                Some((idx, sym.kind, symbol_display_name(sym).into_owned()))
            })
            .collect();
        crumb_symbols = active_doc_id.map(|id| (id, generation));
    }

    let size = app.fonts.ui_small;
    let max = (bar.w - 2.0 * PAD_X).max(0.0);
    let names: Vec<&str> = crumbs.iter().map(|c| c.name.as_str()).collect();
    let has_path = crumbs.first().is_some_and(|c| c.path.is_some());
    let file_index = crumbs.len() - 1;

    let (shown_path, shown_symbols, shown_key_path) = fit_breadcrumbs(
        frame,
        &names,
        has_path,
        &symbols,
        key_path.as_deref(),
        size,
        max,
    );

    let clip = Rect::new(
        bar.x + PAD_X - CRUMB_PAD,
        bar.y,
        (bar.w - 2.0 * PAD_X + 2.0 * CRUMB_PAD).max(0.0),
        bar.h,
    );
    let cy = icon_center_y(app, bar, size);
    let mut x = bar.x + PAD_X;
    let mut hits = Vec::new();
    let mut drew_any = false;

    let total_trailing = shown_symbols.len() + usize::from(shown_key_path.is_some());

    for (at, part) in shown_path.iter().enumerate() {
        if drew_any {
            let arrow = (x + CRUMB_GAP / 2.0, cy);
            icons::chevron(frame, arrow, 5.5, Direction::Right, p.text_dim, clip);
            x += CRUMB_GAP;
        }
        drew_any = true;

        let is_file = part.index == Some(file_index);
        let icon_w = if is_file { FILE_ICON_SLOT } else { 0.0 };
        let text_w = frame.measure(Font::ui(size), &part.name);
        let total_w = icon_w + text_w;
        let is_last = total_trailing == 0 && at + 1 == shown_path.len();

        let (hovered, pressed) = if let Some(i) = part
            .index
            .filter(|&i| crumbs.get(i).is_some_and(Crumb::clickable))
        {
            let target = BreadcrumbTarget::Path(i);
            let pill = Rect::new(
                x - CRUMB_PAD,
                bar.y + 2.0,
                total_w + 2.0 * CRUMB_PAD,
                (bar.h - 4.0).max(0.0),
            );
            let hovered = app.pointer.hover == Hover::Crumb(target);
            let pressed = !app.panes.drawing_background
                && app.overlays.menu_button == Some(MenuButton::Crumb(target));
            draw_button(frame, p, pill, clip, hovered, pressed);
            let visible = pill.intersect(clip);
            if visible.w > 0.0 && visible.h > 0.0 {
                hits.push((visible, target));
            }
            (hovered, pressed)
        } else {
            (false, false)
        };

        if is_file {
            draw_file_icon(frame, p, (x, cy), &file_icon_name, clip);
            x += FILE_ICON_SLOT;
        }
        let color = if is_last || hovered || pressed {
            p.text
        } else {
            p.text_muted
        };
        x = ui_text_small(frame, app, x, bar, &part.name, color, clip);
    }

    for (at, sym) in shown_symbols.iter().enumerate() {
        if drew_any {
            let arrow = (x + CRUMB_GAP / 2.0, cy);
            icons::chevron(frame, arrow, 5.5, Direction::Right, p.text_dim, clip);
            x += CRUMB_GAP;
        }
        drew_any = true;

        let is_last = shown_key_path.is_none() && at + 1 == shown_symbols.len();
        let text_w = frame.measure(Font::ui(size), &sym.name);

        if let Some((sym_idx, kind)) = sym.meta {
            let total_w = SYMBOL_ICON_SLOT + text_w;
            let target = BreadcrumbTarget::Symbol(sym_idx);
            let pill = Rect::new(
                x - CRUMB_PAD,
                bar.y + 2.0,
                total_w + 2.0 * CRUMB_PAD,
                (bar.h - 4.0).max(0.0),
            );
            let hovered = app.pointer.hover == Hover::Crumb(target);
            let pressed = !app.panes.drawing_background
                && app.overlays.menu_button == Some(MenuButton::Crumb(target));
            draw_button(frame, p, pill, clip, hovered, pressed);
            let visible = pill.intersect(clip);
            if visible.w > 0.0 && visible.h > 0.0 {
                hits.push((visible, target));
            }
            let (glyph, icon_color) = p.symbol_icon(kind);
            icons::symbol(frame, (x, cy - 7.5), glyph, icon_color, clip);
            x += SYMBOL_ICON_SLOT;
            let color = if is_last || hovered || pressed {
                p.text
            } else {
                p.text_muted
            };
            x = ui_text_small(frame, app, x, bar, &sym.name, color, clip);
        } else {
            x = ui_text_small(frame, app, x, bar, &sym.name, p.text_muted, clip);
        }
    }

    if let Some(key) = shown_key_path {
        if drew_any {
            let arrow = (x + CRUMB_GAP / 2.0, cy);
            icons::chevron(frame, arrow, 5.5, Direction::Right, p.text_dim, clip);
            x += CRUMB_GAP;
        }
        ui_text_small(frame, app, x, bar, &key, p.text, clip);
    }

    app.hits.crumbs = hits;
    app.hits.crumb_symbols = crumb_symbols;
    if !app.panes.drawing_background {
        app.sync_breadcrumb_popup_anchor();
    }

    // 仅在内容向下滚动且顶部无固定表头时，在下沿绘制极淡的过渡阴影，把路径栏与滚动的内容轻柔分开。
    let below_h = app.layout.editor.h.max(app.layout.split.h);
    if let Some((shadow_x, shadow_w)) = app.breadcrumb_shadow_range()
        && below_h > 0.0
        && shadow_w > 0.0
    {
        let caster = Rect::new(shadow_x, bar.y, shadow_w, bar.h);
        let shadow_zone = Rect::new(shadow_x, bar.bottom(), shadow_w, 8.0_f32.min(below_h));
        frame.within(shadow_zone, |frame| {
            let covered = frame.covered(caster, 0.0);
            let color = p.shadow.alpha(p.shadow.a * 0.55);
            frame.shadow(caster, 0.0, 5.0, 0.0, color, Some(covered));
        });
    }
}

/// 计算路径段（含文件图标）连同段间箭头的总宽度（逻辑像素）。
fn path_width(frame: &mut Frame<'_>, shown: &[ShownPath<'_>], file_index: usize, size: f32) -> f32 {
    let items: f32 = shown
        .iter()
        .map(|part| {
            let icon = if part.index == Some(file_index) {
                FILE_ICON_SLOT
            } else {
                0.0
            };
            icon + frame.measure(Font::ui(size), &part.name)
        })
        .sum();
    items + CRUMB_GAP * shown.len().saturating_sub(1) as f32
}

/// 计算代码符号段（含符号图标）连同段间箭头的总宽度（逻辑像素）。
fn symbols_width(frame: &mut Frame<'_>, shown: &[ShownSymbol<'_>], size: f32) -> f32 {
    let items: f32 = shown
        .iter()
        .map(|part| {
            let icon = if part.meta.is_some() {
                SYMBOL_ICON_SLOT
            } else {
                0.0
            };
            icon + frame.measure(Font::ui(size), &part.name)
        })
        .sum();
    items + CRUMB_GAP * shown.len().saturating_sub(1) as f32
}

/// 将文件路径段、代码符号段或配置键路径排入 `max`（逻辑像素）宽以内。
#[allow(clippy::too_many_arguments)]
fn fit_breadcrumbs<'a>(
    frame: &mut Frame<'_>,
    names: &[&'a str],
    has_path: bool,
    symbols: &'a [(usize, SymbolKind, String)],
    key_path: Option<&'a str>,
    size: f32,
    max: f32,
) -> (
    Vec<ShownPath<'a>>,
    Vec<ShownSymbol<'a>>,
    Option<Cow<'a, str>>,
) {
    let file_index = names.len().saturating_sub(1);

    if !symbols.is_empty() {
        let make_syms = |hidden: usize| -> Vec<ShownSymbol<'a>> {
            let mut out = Vec::with_capacity(symbols.len() - hidden + usize::from(hidden > 0));
            if hidden > 0 {
                out.push(ShownSymbol {
                    meta: None,
                    name: Cow::Borrowed("…"),
                });
            }
            for &(idx, kind, ref name) in &symbols[hidden..] {
                out.push(ShownSymbol {
                    meta: Some((idx, kind)),
                    name: Cow::Borrowed(name.as_str()),
                });
            }
            out
        };

        let mark_w = if names.len() > 1 {
            frame.measure(Font::ui(size), "…") + CRUMB_GAP
        } else {
            0.0
        };
        let min_path = mark_w + FILE_ICON_SLOT + MIN_TEXT;

        for hidden in 0..symbols.len() {
            let syms = make_syms(hidden);
            let sym_w = symbols_width(frame, &syms, size);
            let path_budget = max - CRUMB_GAP - sym_w;
            if path_budget >= min_path {
                let path = fit_path(frame, names, has_path, size, path_budget);
                return (path, syms, None);
            }
        }

        // 极窄窗格：先省略符号前导「…」，再按比例平分文件名与当前符号；若剩余文字空间仍不足以
        // 辨认两端，优先完整显示路径并隐藏符号，避免退化为满屏省略号。
        let &(last_idx, last_kind, ref last_name) = symbols.last().unwrap();
        let sym_mark_w = if symbols.len() > 1 {
            frame.measure(Font::ui(size), "…") + CRUMB_GAP
        } else {
            0.0
        };
        let fixed_with_mark = mark_w + FILE_ICON_SLOT + CRUMB_GAP + sym_mark_w + SYMBOL_ICON_SLOT;
        let (show_sym_mark, fixed) = if max - fixed_with_mark >= MIN_TEXT {
            (symbols.len() > 1, fixed_with_mark)
        } else {
            (
                false,
                mark_w + FILE_ICON_SLOT + CRUMB_GAP + SYMBOL_ICON_SLOT,
            )
        };
        let room = max - fixed;
        if room < MIN_TEXT {
            return (
                fit_path(frame, names, has_path, size, max),
                Vec::new(),
                None,
            );
        }
        let file_room = (room * 0.45).max(0.0);
        let sym_room = (room - file_room).max(0.0);

        let mut path = Vec::new();
        if names.len() > 1 {
            path.push(ShownPath {
                index: None,
                name: Cow::Borrowed("…"),
            });
        }
        let file_name = if names.len() == 1
            && has_path
            && (names[0].contains('/') || names[0].contains('\\'))
        {
            shorten_path(frame, names[0], size, file_room)
        } else {
            ellipsize(frame, names[file_index], size, file_room)
        };
        path.push(ShownPath {
            index: Some(file_index),
            name: file_name,
        });

        let mut syms = Vec::new();
        if show_sym_mark {
            syms.push(ShownSymbol {
                meta: None,
                name: Cow::Borrowed("…"),
            });
        }
        syms.push(ShownSymbol {
            meta: Some((last_idx, last_kind)),
            name: ellipsize(frame, last_name, size, sym_room),
        });
        return (path, syms, None);
    }

    if let Some(key) = key_path {
        let key_w = frame.measure(Font::ui(size), key);
        let path_full = fit_path(frame, names, has_path, size, max);
        let used = path_width(frame, &path_full, file_index, size);
        let room = max - used - CRUMB_GAP;
        if room >= key_w {
            return (path_full, Vec::new(), Some(Cow::Borrowed(key)));
        }
        // 目录较深时优先折叠中间目录，为键路径留出空间。
        let want_key = key_w.min(max * 0.4).max(MIN_TEXT);
        let path_budget = (max - CRUMB_GAP - want_key).max(FILE_ICON_SLOT + MIN_TEXT);
        let path = fit_path(frame, names, has_path, size, path_budget);
        let used = path_width(frame, &path, file_index, size);
        let room = max - used - CRUMB_GAP;
        if room > MIN_TEXT {
            return (path, Vec::new(), Some(ellipsize(frame, key, size, room)));
        }
        return (path_full, Vec::new(), None);
    }

    (
        fit_path(frame, names, has_path, size, max),
        Vec::new(),
        None,
    )
}

/// 把路径各段的名字 `names`（最后一段带文件类型图标）排进 `max`（逻辑像素）宽以内。
///
/// 依次折叠靠近第一段的目录、截短第一段、去掉第一段、截短文件名。只有一段时，`has_path` 为真
/// 且包含路径分隔符时按 [`shorten_path`] 截短，否则按 [`ellipsize`] 截短。
fn fit_path<'a>(
    frame: &mut Frame<'_>,
    names: &[&'a str],
    has_path: bool,
    size: f32,
    max: f32,
) -> Vec<ShownPath<'a>> {
    let whole = |index: usize| ShownPath {
        index: Some(index),
        name: Cow::Borrowed(names[index]),
    };
    let folded = || ShownPath {
        index: None,
        name: Cow::Borrowed("…"),
    };
    let Some(last) = names.len().checked_sub(1) else {
        return Vec::new();
    };
    if last == 0 {
        let room = (max - FILE_ICON_SLOT).max(0.0);
        let name = if has_path && (names[0].contains('/') || names[0].contains('\\')) {
            shorten_path(frame, names[0], size, room)
        } else {
            ellipsize(frame, names[0], size, room)
        };
        return vec![ShownPath {
            index: Some(0),
            name,
        }];
    }
    // 第 1 到 `hidden` 段折叠成一个「…」；`hidden` 为 0 时全部显示。
    for hidden in 0..last {
        let mut shown = vec![whole(0)];
        shown.extend((hidden > 0).then(folded));
        shown.extend((hidden + 1..=last).map(whole));
        if path_width(frame, &shown, last, size) <= max {
            return shown;
        }
    }
    // 仅当存在被折叠的中间目录（`last > 1`）时才在第一段与文件名之间插入「…」。
    let tail: Vec<ShownPath<'a>> = if last > 1 {
        vec![folded(), whole(last)]
    } else {
        vec![whole(last)]
    };
    let room = max - path_width(frame, &tail, last, size) - CRUMB_GAP;
    if room > MIN_TEXT {
        let mut shown = Vec::with_capacity(tail.len() + 1);
        shown.push(ShownPath {
            index: Some(0),
            name: ellipsize(frame, names[0], size, room),
        });
        shown.extend(tail);
        return shown;
    }
    let mark = folded();
    let mark_w = frame.measure(Font::ui(size), &mark.name) + CRUMB_GAP;
    let file = ShownPath {
        index: Some(last),
        name: ellipsize(
            frame,
            names[last],
            size,
            (max - mark_w - FILE_ICON_SLOT).max(0.0),
        ),
    };
    vec![mark, file]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorten_path_preserves_windows_filename_with_backslashes() {
        let mut renderer =
            cpui_render::Renderer::offscreen(400.0, 100.0, 1.0, Color::hex(0)).expect("offscreen");
        let path = r"C:\Users\developer\projects\very_long_folder_name\main.rs";
        renderer.draw(|frame| {
            let full = frame.measure(Font::ui(12.0), path);
            let max = full * 0.7;
            let short = shorten_path(frame, path, 12.0, max);
            assert!(
                short.ends_with("main.rs"),
                "Windows 路径截短应保持文件名完整，实际={short}"
            );
            assert!(short.contains('…'), "过长目录应含省略号，实际={short}");
            assert!(frame.measure(Font::ui(12.0), &short) <= max + 0.5);
        });
    }

    #[test]
    fn fit_breadcrumbs_restores_full_path_when_key_path_is_dropped() {
        let mut renderer =
            cpui_render::Renderer::offscreen(400.0, 100.0, 1.0, Color::hex(0)).expect("offscreen");
        renderer.draw(|frame| {
            let names = ["configs", "app.json"];
            let key = "deep.nested.setting.key";
            let size = 12.0;
            // 取一个刚好能放下完整路径、但扣除最小路径预算后剩余空间不足 `MIN_TEXT` 的宽度。
            let full_w = path_width(
                frame,
                &[
                    ShownPath {
                        index: Some(0),
                        name: Cow::Borrowed(names[0]),
                    },
                    ShownPath {
                        index: Some(1),
                        name: Cow::Borrowed(names[1]),
                    },
                ],
                1,
                size,
            );
            let max = full_w + 10.0;
            let (shown_path, shown_syms, shown_key) =
                fit_breadcrumbs(frame, &names, true, &[], Some(key), size, max);
            assert!(shown_syms.is_empty());
            assert!(
                shown_key.is_none(),
                "剩余宽度不足 MIN_TEXT 时应舍弃 key_path，实际={shown_key:?}"
            );
            let rendered: Vec<&str> = shown_path.iter().map(|p| p.name.as_ref()).collect();
            assert_eq!(rendered, names, "舍弃 key_path 后应恢复完整路径");
        });
    }
}
