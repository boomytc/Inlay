//! 阅读模式下的单元格边缘、折叠和执行编号。它们不占正文行，也不进入选区和查找。
use super::*;
use inlay_preview::notebook::{CONTROL, Kind, OutputState};

pub(super) fn column(area: Rect) -> (f32, f32) {
    let (gutter, right) = if area.w < 440. {
        (36., 10.)
    } else {
        (44., 16.)
    };
    (
        (area.x + gutter).round(),
        (area.w - gutter - right).max(1.).floor(),
    )
}

/// 仅迭代可见输入和输出。在正文绘制之前画背景，选区、查找命中与复制按钮保留原有层级。
pub(super) fn draw(
    app: &mut App,
    frame: &mut Frame<'_>,
    area: Rect,
    laid: &Laid,
    origin: f32,
    mouse: (f32, f32),
) {
    let md = &app.preview.markdown;
    let Some(cells) = md.cells() else { return };
    let visible = laid.blocks_in(area.y - origin, area.bottom() - origin);
    let first = cells.partition_point(|cell| cell.blocks.end <= visible.start);
    let left = laid.left;
    let width = laid.key.width;
    let base = laid.key.base;
    let p = &*app.palette;
    let language = md.cell_language();
    let label = Font::ui((base * 0.78).clamp(11., 16.));
    let prompt = Font::mono((base * 0.78).clamp(11., 15.));
    let edge = (left - area.x).min(58.);
    let border = p.text.alpha(if p.dark { 0.16 } else { 0.13 });
    let surface = if p.dark {
        Color::hex(0x000000).alpha(0.20)
    } else {
        p.text.alpha(0.026)
    };
    for cell in &cells[first..] {
        let i = cell.blocks.start;
        if i >= visible.end {
            break;
        }
        let last = cell.blocks.end - 1;
        let y = origin + laid.tops[i];
        let height = laid.blocks[i].block.height;
        let end = origin + laid.tops[last] + laid.blocks[last].block.height;
        if end <= area.y || end <= y {
            continue;
        }
        let row = Rect::new(left, y, width, height);
        let over = area.contains(mouse.0, mouse.1) && mouse.1 >= y && mouse.1 < end;
        let cy = y + (height * 0.5).min(base * 1.5);
        let gutter = Rect::new(left - 42.0, cy - 13., 40., 26.).intersect(area);
        let hot = gutter.contains(mouse.0, mouse.1);
        let ink = if hot { p.accent } else { p.text_muted };
        let code = cell.kind == Kind::Code;
        let number = cell.count.filter(|_| code);
        if over {
            frame.rect_clipped(
                Rect::new((left - 46.).max(area.x + 3.), y, 2.5, end - y),
                1.25,
                p.accent,
                area,
            );
        }
        if hot || cell.folded || (over && number.is_none()) {
            let dir = if cell.folded {
                icons::Direction::Right
            } else {
                icons::Direction::Down
            };
            icons::chevron(frame, (left - 17., cy), 7., dir, ink, area);
        } else if let Some(n) = number {
            let id = format!("[{n}]");
            let w = frame.measure(prompt, &id);
            if w + 12. <= edge {
                frame.text(prompt, (left - 9. - w, cy + 4.), &id, ink, area);
            } else {
                let compact = Font::ui(10.);
                let digits = n.to_string();
                let len = frame.measure(compact, &digits);
                if len + 8. <= edge {
                    frame.text(compact, (left - 6. - len, cy + 3.5), &digits, ink, area);
                }
            }
        } else if matches!(
            cell.kind,
            Kind::Text | Kind::Error | Kind::Image | Kind::Unsupported
        ) {
            let (x, y) = (left - 17., cy);
            let c = if cell.kind == Kind::Error {
                p.error
            } else {
                p.text_dim
            };
            frame.stroke(
                &[
                    Stroke::Line(x - 5., y - 4., x - 5., y + 1.),
                    Stroke::Line(x - 5., y + 1., x + 4., y + 1.),
                    Stroke::Line(x + 1., y - 2., x + 4., y + 1.),
                    Stroke::Line(x + 1., y + 4., x + 4., y + 1.),
                ],
                1.25,
                c,
                area,
            );
        }
        let hit = if cell.folded {
            let title = match cell.kind {
                Kind::Markdown => "Markdown",
                Kind::Code if !language.is_empty() => language,
                Kind::Raw => "Raw",
                Kind::Error => t!("preview-notebook-error"),
                Kind::Code => "[…]",
                _ => t!("preview-notebook-output"),
            };
            frame.rect_clipped(row, 3., if over { p.hover } else { surface }, area);
            let value = match cell.outputs {
                Some(OutputState::PossiblyStale) => {
                    format!("{title}  …  {}", t!("preview-notebook-output-stale-short"))
                }
                Some(OutputState::Saved) => {
                    format!("{title}  …  {}", t!("preview-notebook-output-saved"))
                }
                None => format!("{title}  …"),
            };
            frame.text(
                label,
                (left + 14., cy + 4.),
                &value,
                if cell.outputs == Some(OutputState::PossiblyStale) {
                    p.warning
                } else {
                    ink
                },
                row.intersect(area),
            );
            Rect::new(gutter.x, y, row.right() - gutter.x, height).intersect(area)
        } else {
            match cell.kind {
                Kind::Code => {
                    frame.rect_clipped(row, 3., surface, area);
                    let edge = if over { p.text.alpha(0.25) } else { border };
                    outline(frame, row, edge, area);
                    // 与语言名共用输入块底边的留白，不进入正文、查找或复制内容。
                    let mut reserved = 0.;
                    if let Some(state) = cell.outputs {
                        let stale = state == OutputState::PossiblyStale;
                        let mut text = if stale {
                            t!("preview-notebook-output-stale")
                        } else {
                            t!("preview-notebook-output-saved")
                        };
                        if stale && frame.measure(label, text) + 24. > width {
                            text = t!("preview-notebook-output-stale-short");
                        }
                        reserved = frame.measure(label, text) + 12.;
                        frame.text(
                            label,
                            (left + 11., row.bottom() - 7.),
                            text,
                            if stale { p.warning } else { p.text_muted },
                            row.intersect(area),
                        );
                    }
                    if !language.is_empty() {
                        let w = frame.measure(label, language);
                        if reserved + w + 24. < width {
                            frame.text(
                                label,
                                (row.right() - w - 11., row.bottom() - 7.),
                                language,
                                p.text_muted,
                                area,
                            );
                        }
                    }
                }
                Kind::Raw | Kind::Error => {
                    let ink = if cell.kind == Kind::Error {
                        p.error
                    } else {
                        p.text_muted
                    };
                    frame.rect_clipped(
                        Rect::new(left, y + 2., 2., (height - 4.).max(1.)),
                        1.,
                        ink.alpha(0.42),
                        area,
                    );
                }
                _ => {}
            }
            gutter
        };
        if hit.w > 0. && hit.h > 0. {
            app.hits
                .markdown_links
                .push((hit, format!("{CONTROL}{}", cell.toggle), None));
        }
    }
}

fn outline(frame: &mut Frame<'_>, r: Rect, ink: Color, clip: Rect) {
    let (x, y, right, bottom) = (r.x + 0.5, r.y + 0.5, r.right() - 0.5, r.bottom() - 0.5);
    frame.stroke(
        &[
            Stroke::Line(x, y, right, y),
            Stroke::Line(right, y, right, bottom),
            Stroke::Line(right, bottom, x, bottom),
            Stroke::Line(x, bottom, x, y),
        ],
        1.,
        ink,
        clip,
    );
}

/// 笔记本嵌入图片的预览缓存只保留一个绘制尺寸。超限时按比例取样。
pub(super) fn raster_size((w, h): (u32, u32)) -> (u32, u32) {
    let ratio = 2048f32 / w.max(h).max(2048) as f32;
    let side = |value| (value as f32 * ratio).round().clamp(1.0, 2048.0) as u32;
    (side(w), side(h))
}
