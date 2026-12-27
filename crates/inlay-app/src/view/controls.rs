//! 工作区、设置和开始页共用的控件绘制：点击后弹出菜单的值、开关、分段控件的底槽和凸起的一段。
//!
//! 这里只绘制，控件的位置、状态和点击区域由调用方决定。

use super::workspace::panel::over;
use super::*;

/// 绘制点击后弹出菜单的值：平时是一段右对齐的淡色文本（未选择时 `dim` 为真，颜色更淡），
/// 其后一对上下小箭头表示可选；悬停时铺悬停底色。
///
/// 不绘制边框，样式与字体名等其他设置项一致。
pub(in crate::view) fn popup_value(
    app: &App,
    frame: &mut Frame<'_>,
    rect: Rect,
    text: &str,
    dim: bool,
    hovered: bool,
    clip: Rect,
) {
    let p = &*app.palette;
    if hovered {
        frame.rect_clipped(rect, RADIUS_ROW, p.hover, clip);
    }
    let area = Rect::new(
        rect.x + 10.0,
        rect.y,
        (rect.w - 10.0 - SETTINGS_GLYPH_PAD).max(0.0),
        rect.h,
    );
    let arrows = (area.right() - 3.0, rect.y + rect.h / 2.0);
    icons::up_down(frame, arrows, p.text_dim, clip);

    let room = Rect::new(area.x, area.y, (area.w - 16.0).max(0.0), area.h);
    let text = ellipsize(frame, text, app.fonts.ui, room.w);
    let w = frame.measure(Font::ui(app.fonts.ui), &text);
    let color = if dim { p.text_dim } else { p.text_muted };
    ui_text(frame, app, room.right() - w, room, &text, color, room);
}

/// 绘制开关 `track`：圆角底色，开启时为强调色、圆钮在右侧，关闭时为灰色、圆钮在左侧。
///
/// `t` 是开启程度：0 为关闭，1 为开启，切换途中在两者之间，圆钮和强调色随之过渡。
pub(in crate::view) fn switch(frame: &mut Frame<'_>, p: &Palette, track: Rect, t: f32, clip: Rect) {
    let radius = track.h / 2.0;
    frame.rect_clipped(track, radius, p.switch_off, clip);
    if t > 0.0 {
        frame.rect_clipped(track, radius, p.accent.alpha(p.accent.a * t), clip);
    }
    let knob = track.h - 4.0;
    let left = track.x + 2.0;
    let x = left + (track.right() - 2.0 - knob - left) * t;
    let knob = Rect::new(x, track.y + 2.0, knob, knob);
    frame.rect_clipped(knob, knob.h / 2.0, p.switch_knob, clip);
}

/// 分段控件里凸起那一段的底色和细边：浅色配色是叠了 [`SEGMENT_LIGHT`] 白色的卡片底色、淡黑边；
/// 深色配色是比底槽 `track` 亮一档的灰、淡白边。
///
/// 都是不透明色，叠在底槽上不会透出下面。浅色配色的卡片近白时凸起的一段接近纯白；卡片带颜色
/// （例如米色）时同样偏向该颜色，不显得突兀。
fn segment_colors(p: &Palette, track: Color) -> (Color, Color) {
    let white = Color::hex(0xFFFFFF);
    if p.dark {
        let raised = over(track, white.alpha(0.09));
        (raised, over(track, white.alpha(0.14)))
    } else {
        let raised = over(p.editor_bg, white.alpha(SEGMENT_LIGHT));
        (raised, over(track, Color::hex(0x000000).alpha(0.08)))
    }
}

/// 浅色配色中分段控件凸起的一段在卡片底色上叠加的白色不透明度（0 到 1）。
///
/// 取自调参：内置浅色配色的卡片叠加后每个通道与纯白相差不超过 6（最暖的 `#F7F4EE` 为
/// `#FDFCFA`）；米色卡片 `#F2E5BC` 叠加后为 `#FBF7EB`，仍明显亮于底槽。
const SEGMENT_LIGHT: f32 = 0.7;

/// 绘制分段控件的底槽 `track` 和其中凸起的一段 `slot`（没有选中项时为 `None`），各段的文字由
/// 调用方压在上面。`under` 是控件下面的底色，返回底槽和选中段叠加后的底色，供图标和提示圆点使用。
pub(in crate::view) fn segment_track(
    frame: &mut Frame<'_>,
    p: &Palette,
    track: Rect,
    under: Color,
    slot: Option<Rect>,
    clip: Rect,
) -> (Color, Color) {
    frame.rect_clipped(track, RADIUS_TAB, p.hover, clip);
    let track_bg = over(under, p.hover);
    let (raised, edge) = segment_colors(p, track_bg);
    if let Some(slot) = slot {
        frame.rect_clipped(slot, RADIUS_ROW, edge, clip);
        frame.rect_clipped(slot.inset(0.5, 0.5), RADIUS_ROW - 0.5, raised, clip);
    }
    (track_bg, raised)
}

/// 线性混合两个颜色（`t = 0.0` 为 `a`，`t = 1.0` 为 `b`）。
fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// 零堆分配 CPU 扫描微光文字：在 `row` 内以 `1.4s` 周期的余弦高光波从左向右扫过。
///
/// 关闭动画时直接以次要色绘制，不逐字符切片。
#[allow(clippy::too_many_arguments)]
pub(crate) fn shimmer_text(
    frame: &mut Frame<'_>,
    app: &App,
    x: f32,
    row: Rect,
    text: &str,
    size: f32,
    clip: Rect,
) -> f32 {
    static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let p = &*app.palette;
    if !app.will_animate() || text.is_empty() {
        return label(frame, app, size, (x, row), text, p.text_dim, clip);
    }

    let elapsed = ORIGIN
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f32();
    let cycle = (elapsed / 1.4).fract();
    let count = text.chars().count().max(1) as f32;
    let band = 4.5_f32;
    let center = cycle * (count + 2.0 * band) - band;
    let baseline = ui_baseline(app, row, size);

    let mut cursor = x;
    let mut dim_start: Option<usize> = None;
    for (idx, (start, ch)) in text.char_indices().enumerate() {
        let dist = ((idx as f32 - center).abs() / band).min(1.0);
        if dist >= 1.0 {
            if dim_start.is_none() {
                dim_start = Some(start);
            }
            continue;
        }
        if let Some(run_start) = dim_start.take()
            && start > run_start
        {
            cursor = frame.text(
                Font::ui(size),
                (cursor, baseline),
                &text[run_start..start],
                p.text_dim,
                clip,
            );
        }
        let shine = 0.5 + 0.5 * (dist * std::f32::consts::PI).cos();
        let color = lerp_color(p.text_dim, p.text, shine);
        let end = start + ch.len_utf8();
        cursor = frame.text(
            Font::ui(size),
            (cursor, baseline),
            &text[start..end],
            color,
            clip,
        );
    }
    if let Some(run_start) = dim_start {
        cursor = frame.text(
            Font::ui(size),
            (cursor, baseline),
            &text[run_start..],
            p.text_dim,
            clip,
        );
    }
    cursor
}

/// 测量单个 `<Kbd>` 快捷键胶囊的宽度（逻辑像素）。
pub(in crate::view) fn measure_kbd(frame: &mut Frame<'_>, size: f32, key: &str) -> f32 {
    frame.measure(Font::ui(size), key) + 10.0
}

/// 在 `x` 起、`row` 内垂直居中绘制一个轻量 `<Kbd>` 圆角胶囊（4px 圆角、`1px` 细边框与淡底色），
/// 返回绘制结束后的右边缘横坐标。
pub(in crate::view) fn draw_kbd(
    app: &App,
    frame: &mut Frame<'_>,
    x: f32,
    row: Rect,
    key: &str,
    clip: Rect,
) -> f32 {
    let p = &*app.palette;
    let size = app.fonts.ui_small;
    let w = measure_kbd(frame, size, key);
    let h = 18.0_f32.min((row.h - 2.0).max(14.0));
    let chip = Rect::new(x.round(), (row.y + (row.h - h) / 2.0).round(), w, h);
    frame.rect_clipped(chip, 4.0, p.border, clip);
    frame.rect_clipped(chip.inset(1.0, 1.0), 3.0, p.group_bg, clip);
    caps_label(
        frame,
        app,
        size,
        (chip.x + 5.0, chip),
        key,
        p.text_muted,
        clip,
    );
    chip.right()
}

/// 在 `row` 的右端垂直居中绘制快捷键的圆角键帽。
pub(in crate::view) fn draw_keycap(
    app: &App,
    frame: &mut Frame<'_>,
    row: Rect,
    key: &str,
    clip: Rect,
) {
    let w = measure_kbd(frame, app.fonts.ui_small, key);
    let _ = draw_kbd(app, frame, row.right() - w, row, key, clip);
}

/// 绘制键盘焦点外环：在 `rect` 内沿绘制 1 像素（按整数物理像素对齐）的强调色细轮廓。
///
/// 仅用于键盘焦点可见态（`App::show_focus_ring`），鼠标普通点击不绘制，避免视觉噪点。
pub(in crate::view) fn draw_focus_ring(
    frame: &mut Frame<'_>,
    p: &Palette,
    rect: Rect,
    radius: f32,
    clip: Rect,
) {
    if rect.w <= 2.0 || rect.h <= 2.0 {
        return;
    }
    let scale = frame.scale();
    let ring = scale.round().max(1.0) / scale;
    let inset = ring * 0.5;
    let stroke = Stroke::rounded_rect(rect.inset(inset, inset), (radius - inset).max(0.0));
    frame.stroke(stroke.as_slice(), ring, p.accent, clip);
}
