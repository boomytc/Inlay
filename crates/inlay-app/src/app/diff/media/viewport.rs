//! 独立图片与视觉 SVG 差异的联动缩放、平移视口与光栅化缓存。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use cpui_render::Rect;
use inlay_editor::DocumentId;
use inlay_editor::diff_view::{DiffView, ImageDiffMode, LEFT, MediaDiff, RIGHT};
use inlay_preview::image::{Picture, Pixels, Source as PictureSource};
use inlay_preview::svg;

use crate::app::animation::{Spring, SpringPreset};
use crate::app::preview::pdf::PINCH_STEP;
use crate::app::{App, Drag};

/// 独立图片差异视口四周的留白（逻辑像素）。
pub(crate) const IMAGE_DIFF_MARGIN: f32 = 20.0;
/// 合并差异内嵌图片视口四周的留白（逻辑像素）。
pub(crate) const COMBINED_IMAGE_MARGIN: f32 = 10.0;
/// 独立图片叠图模式顶部不透明度滑块条高度（逻辑像素）。
pub(crate) const OVERLAY_STRIP_H: f32 = 30.0;
/// SVG 小图标适应区域时的最小长边（逻辑像素），与单图预览保持一致。
const VECTOR_MIN: f32 = 256.0;
/// 可选缩放档位（1.0 为适应画布）。
const ZOOMS: [f32; 15] = [
    0.5, 0.67, 0.8, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0,
];

/// 缩放过渡动画状态（`anchor` 以所在单栏视口左上角为原点存储，使并排双栏联动缩放保持一致）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct DiffZoomMotion {
    pub(crate) spring: Spring,
    at: (f32, f32),
    anchor: (f32, f32),
}

/// 独立图片 / 视觉 SVG 差异标签的联动缩放与平移状态。
///
/// 以 `(DocumentId, Option<PathBuf>)` 作为绑定键：预览槽或上一/下一文件复用同一 `DocumentId`
/// 切换文件时自动重置视口，而同一文件原地刷新（`Target::Refresh`）时保留缩放和平移。
pub(crate) struct ImageDiffViewport {
    pub(crate) key: Option<(DocumentId, Option<PathBuf>)>,
    pub(crate) zoom: f32,
    pub(crate) scroll: (f32, f32),
    pub(crate) pinch: f32,
    pub(crate) zoom_motion: Option<DiffZoomMotion>,
}

impl Default for ImageDiffViewport {
    fn default() -> Self {
        Self {
            key: None,
            zoom: 1.0,
            scroll: (0.0, 0.0),
            pinch: 0.0,
            zoom_motion: None,
        }
    }
}

/// 计算独立图片差异中单个画布视口矩形（与 `view/diff/media` 共享，确保绘制、缩放与拖拽一致）。
pub(crate) fn standalone_image_stage(body: Rect, media: &MediaDiff) -> Rect {
    let both_ready = media.both_pictures().is_some();
    match media.image_mode {
        ImageDiffMode::SideBySide if media.has_both_sides() => {
            let half = ((body.w - 1.0) / 2.0).floor().max(1.0);
            Rect::new(body.x, body.y, half, body.h)
        }
        ImageDiffMode::Swipe | ImageDiffMode::Overlay if !both_ready && media.has_both_sides() => {
            let half = ((body.w - 1.0) / 2.0).floor().max(1.0);
            Rect::new(body.x, body.y, half, body.h)
        }
        ImageDiffMode::Overlay if both_ready && body.h > OVERLAY_STRIP_H + 32.0 => Rect::new(
            body.x,
            body.y + OVERLAY_STRIP_H,
            body.w,
            (body.h - OVERLAY_STRIP_H).max(1.0),
        ),
        _ => body,
    }
}

/// 缓存缩放后的位图与叠图透明位图，避免逐帧重复重采样；以 [`Weak`] 校验对象身份避免地址复用。
#[derive(Default)]
pub(crate) struct ImageDiffRenderCache {
    /// `(Weak<Picture>, target_w, target_h, pixels)` → 缩放后的 RGBA 像素（最多保留 16 项）。
    pub(crate) scaled: Vec<(Weak<Picture>, u32, u32, Arc<Pixels>)>,
    /// `(Weak<Pixels>, opacity_u8, pixels)` → 按不透明度调制 alpha 后的 RGBA 像素（最多保留 8 项）。
    pub(crate) overlay: Vec<(Weak<Pixels>, u8, Arc<Pixels>)>,
}

impl ImageDiffRenderCache {
    /// 获取或计算缩放到 `(w, h)` 的位图；放大位图直接复用原图交给 GPU 缩放，避免 UI 线程重采样。
    pub(crate) fn scaled_for(&mut self, pic: &Arc<Picture>, w: u32, h: u32) -> Arc<Pixels> {
        let (target_w, target_h, direct_raster) = match &pic.source {
            PictureSource::Raster(src) if w >= src.width && h >= src.height => {
                (src.width.max(1), src.height.max(1), Some(src))
            }
            _ => (w.max(1), h.max(1), None),
        };
        if let Some((_, _, _, hit)) = self.scaled.iter().find(|(weak, cw, ch, _)| {
            *cw == target_w
                && *ch == target_h
                && weak.upgrade().is_some_and(|p| Arc::ptr_eq(&p, pic))
        }) {
            return Arc::clone(hit);
        }
        self.scaled.retain(|(weak, ..)| weak.strong_count() > 0);
        if self.scaled.len() >= 16 {
            self.scaled.remove(0);
        }
        let rendered = match direct_raster {
            Some(src) => Arc::new(src.clone()),
            None => Arc::new(pic.render(target_w, target_h)),
        };
        self.scaled.push((
            Arc::downgrade(pic),
            target_w,
            target_h,
            Arc::clone(&rendered),
        ));
        rendered
    }

    /// 获取或计算将 `pixels` 整体乘以 `opacity`（0.0..=1.0）后的位图（叠图模式使用）。
    pub(crate) fn overlay_for(&mut self, pixels: &Arc<Pixels>, opacity: f32) -> Arc<Pixels> {
        let alpha_u8 = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        if let Some((_, _, cached)) = self.overlay.iter().find(|(weak, cached_a, _)| {
            *cached_a == alpha_u8 && weak.upgrade().is_some_and(|p| Arc::ptr_eq(&p, pixels))
        }) {
            return Arc::clone(cached);
        }
        self.overlay.retain(|(weak, ..)| weak.strong_count() > 0);
        if self.overlay.len() >= 8 {
            self.overlay.remove(0);
        }
        let mut rgba = pixels.rgba.clone();
        let a_scale = u32::from(alpha_u8);
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = ((u32::from(px[3]) * a_scale + 127) / 255) as u8;
        }
        let modulated = Arc::new(Pixels {
            width: pixels.width,
            height: pixels.height,
            rgba,
        });
        self.overlay
            .push((Arc::downgrade(pixels), alpha_u8, Arc::clone(&modulated)));
        modulated
    }
}

/// 共同画布的逻辑像素尺度：两侧按相同缩放比例对齐到 `(max_w, max_h)`。
#[derive(Debug, Clone, Copy)]
pub(crate) struct CanvasMetrics {
    /// `zoom == 1.0` 时每个原图像素对应的逻辑像素数。
    pub(crate) base_scale: f32,
    /// `zoom == 1.0` 时共同画布的逻辑尺寸 `(w, h)`。
    pub(crate) fit: (f32, f32),
}

/// 根据两侧图片计算共同画布基准尺寸和 `zoom == 1.0` 时的适配缩放比例。
pub(crate) fn canvas_metrics(
    left: Option<&Picture>,
    right: Option<&Picture>,
    area: Rect,
    margin: f32,
) -> Option<CanvasMetrics> {
    let room = area.inset(margin, margin);
    if room.w <= 1.0 || room.h <= 1.0 {
        return None;
    }
    let (lw, lh) = left.map_or((0, 0), |p| (p.width.max(1), p.height.max(1)));
    let (rw, rh) = right.map_or((0, 0), |p| (p.width.max(1), p.height.max(1)));
    let canvas_w = lw.max(rw).max(1) as f32;
    let canvas_h = lh.max(rh).max(1) as f32;
    let vector = left.is_some_and(|p| matches!(p.source, PictureSource::Vector(_)))
        || right.is_some_and(|p| matches!(p.source, PictureSource::Vector(_)));
    let natural = if vector {
        (VECTOR_MIN / canvas_w.max(canvas_h)).max(1.0)
    } else {
        1.0
    };
    let base_scale = (room.w / canvas_w).min(room.h / canvas_h).min(natural);
    let fit = (
        (canvas_w * base_scale).max(1.0),
        (canvas_h * base_scale).max(1.0),
    );
    Some(CanvasMetrics { base_scale, fit })
}

/// 返回缩放倍数为 `zoom` 时共同画布超出 `area` 的最大可滚动范围。
fn scroll_range(zoom: f32, fit: (f32, f32), area: Rect, margin: f32) -> (f32, f32) {
    let beyond = |size: f32, room: f32| (size * zoom + margin * 2.0 - room).max(0.0);
    (beyond(fit.0, area.w), beyond(fit.1, area.h))
}

/// 返回共同画布在 `area` 中的位置矩形（逻辑像素）。
fn placed_canvas(zoom: f32, scroll: (f32, f32), fit: (f32, f32), area: Rect, margin: f32) -> Rect {
    let (w, h) = (fit.0 * zoom, fit.1 * zoom);
    let max = scroll_range(zoom, fit, area, margin);
    let along = |size: f32, room: f32, s: f32, m: f32| (room + m - size) / 2.0 - s.clamp(0.0, m);
    Rect::new(
        area.x + along(w, area.w, scroll.0, max.0),
        area.y + along(h, area.h, scroll.1, max.1),
        w,
        h,
    )
}

/// 返回缩放倍数为 `zoom` 时，保持相对位置 `at` 停在相对视口偏移 `rel_anchor` 所需的滚动位置。
fn hold_canvas(
    zoom: f32,
    at: (f32, f32),
    rel_anchor: (f32, f32),
    fit: (f32, f32),
    area: Rect,
    margin: f32,
) -> (f32, f32) {
    let origin = placed_canvas(zoom, (0.0, 0.0), fit, area, margin);
    let max = scroll_range(zoom, fit, area, margin);
    let anchor = (area.x + rel_anchor.0, area.y + rel_anchor.1);
    (
        (origin.x + at.0 * origin.w - anchor.0).clamp(0.0, max.0),
        (origin.y + at.1 * origin.h - anchor.1).clamp(0.0, max.1),
    )
}

impl ImageDiffViewport {
    /// 判断当前视口是否绑定到指定文档及其文件路径。
    pub(crate) fn matches(&self, doc_id: DocumentId, view: &DiffView) -> bool {
        self.key
            .as_ref()
            .is_some_and(|(id, path)| *id == doc_id && path.as_deref() == view.file_path())
    }

    /// 返回当前帧（含缩放过渡动画）共同画布在 `area` 中的矩形与有效缩放比例。
    pub(crate) fn canvas_rect(
        &self,
        metrics: CanvasMetrics,
        area: Rect,
        margin: f32,
    ) -> (Rect, f32) {
        match self.zoom_motion {
            Some(m) => {
                let z = m.spring.value();
                let scroll = hold_canvas(z, m.at, m.anchor, metrics.fit, area, margin);
                (
                    placed_canvas(z, scroll, metrics.fit, area, margin),
                    metrics.base_scale * z,
                )
            }
            None => (
                placed_canvas(self.zoom, self.scroll, metrics.fit, area, margin),
                metrics.base_scale * self.zoom,
            ),
        }
    }

    /// 返回目标稳态缩放（而非过渡动画中间帧）对应的像素缩放比例，供光栅化缓存复用。
    pub(crate) fn settled_pixel_scale(&self, metrics: CanvasMetrics) -> f32 {
        metrics.base_scale * self.zoom
    }

    /// 将一张尺寸为 `(pic.width, pic.height)` 的图片按相同比例 `pixel_scale` 居中摆放到 `canvas` 内。
    pub(crate) fn place_picture_in_canvas(pic: &Picture, canvas: Rect, pixel_scale: f32) -> Rect {
        let w = (pic.width.max(1) as f32 * pixel_scale).max(1.0);
        let h = (pic.height.max(1) as f32 * pixel_scale).max(1.0);
        Rect::new(
            canvas.x + (canvas.w - w) * 0.5,
            canvas.y + (canvas.h - h) * 0.5,
            w,
            h,
        )
    }

    fn scroll_by(&mut self, (dx, dy): (f32, f32), fit: (f32, f32), area: Rect) {
        self.zoom_motion = None;
        let max = scroll_range(self.zoom, fit, area, IMAGE_DIFF_MARGIN);
        self.scroll = (
            (self.scroll.0.clamp(0.0, max.0) - dx).clamp(0.0, max.0),
            (self.scroll.1.clamp(0.0, max.1) - dy).clamp(0.0, max.1),
        );
    }

    fn zoom_to(
        &mut self,
        zoom: f32,
        anchor: (f32, f32),
        metrics: CanvasMetrics,
        area: Rect,
        animate: bool,
    ) {
        let (before, _) = self.canvas_rect(metrics, area, IMAGE_DIFF_MARGIN);
        let at = (
            (anchor.0 - before.x) / before.w.max(1.0),
            (anchor.1 - before.y) / before.h.max(1.0),
        );
        let rel_anchor = (anchor.0 - area.x, anchor.1 - area.y);
        let from = before.w / metrics.fit.0.max(1.0);
        self.zoom = zoom;
        self.scroll = hold_canvas(zoom, at, rel_anchor, metrics.fit, area, IMAGE_DIFF_MARGIN);
        self.zoom_motion = if animate {
            let spring = match self.zoom_motion {
                Some(prev) => prev.spring.retarget(zoom),
                None => Spring::unit(from, zoom, SpringPreset::Gentle),
            };
            Some(DiffZoomMotion {
                spring,
                at,
                anchor: rel_anchor,
            })
        } else {
            None
        };
    }

    pub(crate) fn reset(&mut self) {
        self.zoom = 1.0;
        self.scroll = (0.0, 0.0);
        self.pinch = 0.0;
        self.zoom_motion = None;
    }
}

impl App {
    /// 当前是否显示独立图片 / 视觉 SVG 差异，且 `(x, y)` 位于其正文区域内（不含合并差异与后台分屏）。
    pub(crate) fn diff_image_at(&self, x: f32, y: f32) -> bool {
        if self.is_background_pane()
            || self.combined_active()
            || self.combined_inside_id().is_some()
        {
            return false;
        }
        let Some(doc) = self.editor.active() else {
            return false;
        };
        let Some(view) = doc.diff.as_deref() else {
            return false;
        };
        if !view.media.as_ref().is_some_and(MediaDiff::is_image_visual)
            || !self.diff.media.viewport.matches(doc.id, view)
        {
            return false;
        }
        self.diff_parts(view).body.contains(x, y)
    }

    /// 计算当前独立图片差异的单视口区域与共同画布基准尺度。
    fn active_diff_image_fit(&self) -> Option<(CanvasMetrics, Rect, bool)> {
        if self.is_background_pane() {
            return None;
        }
        let doc = self.editor.active()?;
        let view = doc.diff.as_deref()?;
        if !self.diff.media.viewport.matches(doc.id, view) {
            return None;
        }
        let media = view.media.as_ref().filter(|m| m.is_image_visual())?;
        let left = media.sides[LEFT].picture().map(|p| p.as_ref());
        let right = media.sides[RIGHT].picture().map(|p| p.as_ref());
        if left.is_none() && right.is_none() {
            return None;
        }
        let body = self.diff_parts(view).body;
        let viewport_rect = standalone_image_stage(body, media);
        let metrics = canvas_metrics(left, right, viewport_rect, IMAGE_DIFF_MARGIN)?;
        let vector = left.is_some_and(|p| matches!(p.source, PictureSource::Vector(_)))
            || right.is_some_and(|p| matches!(p.source, PictureSource::Vector(_)));
        Some((metrics, viewport_rect, vector))
    }

    /// 独立图片差异当前是否放大到超出视口、可以拖拽平移。
    pub(crate) fn diff_image_pannable(&self) -> bool {
        self.active_diff_image_fit()
            .is_some_and(|(metrics, area, _)| {
                let (ax, ay) = scroll_range(
                    self.diff.media.viewport.zoom,
                    metrics.fit,
                    area,
                    IMAGE_DIFF_MARGIN,
                );
                ax > 0.0 || ay > 0.0
            })
    }

    /// 将屏幕锚点坐标折算到主基准视口中（并排模式下右栏鼠标点映射到左栏同相对位置）。
    fn map_diff_image_anchor(&self, anchor: (f32, f32), base_area: Rect) -> (f32, f32) {
        let right = self.diff.media.last_panes[RIGHT];
        if right.w > 0.0 && right.contains(anchor.0, anchor.1) {
            (base_area.x + (anchor.0 - right.x), anchor.1)
        } else {
            anchor
        }
    }

    /// 确保前台窗格的图片差异视口与当前激活文档及文件路径同步（后台分屏不改动视口）。
    pub(crate) fn sync_diff_image_viewport(&mut self) {
        if self.is_background_pane() {
            return;
        }
        let image_key = self.editor.active().and_then(|d| {
            let view = d.diff.as_deref()?;
            view.media
                .as_ref()
                .is_some_and(MediaDiff::is_image_visual)
                .then(|| (d.id, view.file_path().map(Path::to_path_buf)))
        });
        if self.diff.media.viewport.key != image_key {
            self.diff.media.viewport = ImageDiffViewport {
                key: image_key,
                ..ImageDiffViewport::default()
            };
            if matches!(
                self.pointer.drag,
                Drag::DiffImagePan { .. } | Drag::DiffSwipe { .. } | Drag::DiffOpacity { .. }
            ) {
                self.pointer.drag = Drag::None;
                self.update_cursor_icon();
            }
        }
    }

    /// 平移独立图片差异视口（两侧联动）。
    pub(crate) fn scroll_diff_image_by(&mut self, dx: f32, dy: f32) {
        self.sync_diff_image_viewport();
        if let Some((metrics, area, _)) = self.active_diff_image_fit() {
            self.diff
                .media
                .viewport
                .scroll_by((dx, dy), metrics.fit, area);
            self.request_redraw();
        }
    }

    /// 缩放独立图片差异：`up` 为 `Some(true)` 放大一档、`Some(false)` 缩小一档、`None` 还原适应。
    pub(crate) fn zoom_diff_image(&mut self, up: Option<bool>, anchor: Option<(f32, f32)>) -> bool {
        self.sync_diff_image_viewport();
        let Some((metrics, area, vector)) = self.active_diff_image_fit() else {
            return !self.is_background_pane() && self.diff.media.viewport.key.is_some();
        };
        let old = self.diff.media.viewport.zoom;
        let limit = if vector {
            let scale = self.frame.renderer.as_ref().map_or(1.0, |r| r.scale());
            svg::MAX_EDGE as f32 / scale
        } else {
            f32::INFINITY
        };
        let fits = |z: &f32| *z <= 1.0 || metrics.fit.0.max(metrics.fit.1) * *z <= limit;
        let next = match up {
            Some(true) => ZOOMS.into_iter().find(|z| *z > old).filter(fits),
            Some(false) => ZOOMS.into_iter().rev().find(|z| *z < old),
            None => Some(1.0),
        };
        let zoom = next.unwrap_or(old);
        if (zoom - old).abs() > f32::EPSILON
            || (up.is_none() && self.diff.media.viewport.scroll != (0.0, 0.0))
        {
            let anchor = anchor
                .map(|a| self.map_diff_image_anchor(a, area))
                .unwrap_or((area.x + area.w / 2.0, area.y + area.h / 2.0));
            let animate = self.animate_ready();
            if up.is_none() {
                self.diff.media.viewport.reset();
            } else {
                self.diff
                    .media
                    .viewport
                    .zoom_to(zoom, anchor, metrics, area, animate);
            }
            self.request_redraw();
        }
        true
    }

    /// 处理触控板捏合缩放独立图片差异。
    pub(crate) fn pinch_diff_image(&mut self, delta: f32) -> bool {
        let (x, y) = self.pointer.mouse;
        if !self.diff_image_at(x, y) {
            return false;
        }
        self.diff.media.viewport.pinch += delta;
        let up = if self.diff.media.viewport.pinch >= PINCH_STEP {
            Some(true)
        } else if self.diff.media.viewport.pinch <= -PINCH_STEP {
            Some(false)
        } else {
            None
        };
        if let Some(up) = up {
            self.diff.media.viewport.pinch = 0.0;
            self.zoom_diff_image(Some(up), Some((x, y)));
        }
        true
    }

    /// 重置独立图片差异缩放和平移。
    pub(crate) fn reset_diff_image_view(&mut self) {
        self.diff.media.viewport.reset();
        self.request_redraw();
    }

    /// 拖动平移独立图片差异。
    pub(crate) fn drag_diff_image(&mut self, x: f32, y: f32, at: (f32, f32)) {
        self.scroll_diff_image_by(x - at.0, y - at.1);
        self.pointer.drag = Drag::DiffImagePan { at: (x, y) };
    }
}
