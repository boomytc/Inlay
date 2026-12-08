//! 产品图标的入场动画：纸面先淡入，墨迹从上横、竖画到下横逐段显现。

use inlay_preview::image;

use super::{App, animation::stage};

/// 两套图标中的墨迹都在这块区域内，两侧留有可取样的纸面。
const INK_X: (f32, f32) = (0.23, 0.77);
const INK_Y: (f32, f32) = (0.16, 0.84);
/// 墨迹在纸面淡入末段开始出现。留出一段柔和的笔锋，避免逐像素硬切。
const INK_START: f32 = 0.31;
const INK_EDGE: f32 = 0.06;

pub(crate) fn paper_opacity(build: f32) -> f32 {
    stage(build, 0.0, 0.36)
}

#[derive(Debug)]
pub(super) struct Logo {
    size: u32,
    dark: bool,
    rgba: Vec<u8>,
    ink: Option<InkReveal>,
}

impl App {
    /// 返回当前外观和物理尺寸下的图标像素。入场完成后直接使用完整图标。
    pub(crate) fn product_logo(&mut self, size: u32, build: f32) -> &[u8] {
        let dark = self.palette.dark;
        if self
            .settings
            .logo
            .as_ref()
            .is_none_or(|logo| (logo.size, logo.dark) != (size, dark))
        {
            self.settings.logo = Some(Logo::new(size, dark));
        }
        self.settings
            .logo
            .as_mut()
            .map_or(&[], |logo| logo.frame(build))
    }
}

impl Logo {
    fn new(size: u32, dark: bool) -> Self {
        let source: &[u8] = if dark {
            include_bytes!("../../assets/icon-dark.png")
        } else {
            include_bytes!("../../assets/icon-light.png")
        };
        let rgba = image::decode_bytes(source)
            .map(|pixels| image::resize(&pixels, size, size).rgba)
            .unwrap_or_default();
        Self {
            size,
            dark,
            rgba,
            ink: None,
        }
    }

    fn frame(&mut self, build: f32) -> &[u8] {
        if build >= 1.0 || self.size == 0 || self.rgba.is_empty() {
            return &self.rgba;
        }
        self.ink
            .get_or_insert_with(|| InkReveal::new(&self.rgba, self.size as usize, self.dark))
            .frame(&self.rgba, (build - INK_START) / (1.0 - INK_START))
    }
}

#[derive(Debug)]
struct InkReveal {
    frame: Vec<u8>,
    ink: Vec<InkPixel>,
}

#[derive(Debug)]
struct InkPixel {
    offset: usize,
    paper: [u8; 3],
    start: f32,
}

impl InkReveal {
    fn new(rgba: &[u8], size: usize, dark: bool) -> Self {
        let mut ink = Vec::new();
        for (row_index, row) in rgba.as_chunks::<4>().0.chunks_exact(size).enumerate() {
            let y = (row_index as f32 + 0.5) / size as f32;
            if !(INK_Y.0..=INK_Y.1).contains(&y) {
                continue;
            }
            for (column, pixel) in row.iter().enumerate() {
                let x = (column as f32 + 0.5) / size as f32;
                if !(INK_X.0..=INK_X.1).contains(&x) {
                    continue;
                }
                // 从同一行两侧取样，延续纸面的色调和纹理，只在墨迹处替换颜色。
                let across = (x - INK_X.0) / (INK_X.1 - INK_X.0);
                let left = row[(mix(0.22, 0.12, across) * size as f32) as usize];
                let right = row[(mix(0.88, 0.78, across) * size as f32) as usize];
                let paper: [u8; 3] = std::array::from_fn(|i| blend(left[i], right[i], across));
                let contrast = f32::from(if dark {
                    pixel[0].saturating_sub(paper[0])
                } else {
                    paper[0].saturating_sub(pixel[0])
                });
                // 笔画边缘只有很弱的色差，也要遮住，否则纸面会先露出字的轮廓。
                let coverage = stage(contrast, 2.0, 9.0);
                if coverage > 0.0 {
                    ink.push(InkPixel {
                        offset: 4 * (row_index * size + column),
                        paper: std::array::from_fn(|i| blend(pixel[i], paper[i], coverage)),
                        start: stroke_progress(x, y) * (1.0 - INK_EDGE),
                    });
                }
            }
        }
        Self {
            frame: rgba.to_vec(),
            ink,
        }
    }

    fn frame(&mut self, original: &[u8], progress: f32) -> &[u8] {
        for pixel in &self.ink {
            let reveal = stage(progress, pixel.start, pixel.start + INK_EDGE);
            for (i, paper) in pixel.paper.into_iter().enumerate() {
                let at = pixel.offset + i;
                self.frame[at] = blend(paper, original[at], reveal);
            }
        }
        &self.frame
    }
}

/// 上横从左向右，竖画从上向下，下横从右向左；交接处的进度平滑衔接。
fn stroke_progress(x: f32, y: f32) -> f32 {
    let across = (x - INK_X.0) / (INK_X.1 - INK_X.0);
    let top = 0.32 * across;
    let stem = mix(0.22, 0.70, ((y - 0.29) / (0.74 - 0.29)).clamp(0.0, 1.0));
    let bottom = mix(1.0, 0.61, across);
    let upper = mix(top, stem, stage(y, 0.29, 0.38));
    mix(upper, bottom, stage(y, 0.68, 0.77))
}

fn mix(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

fn blend(from: u8, to: u8, t: f32) -> u8 {
    mix(f32::from(from), f32::from(to), t).round() as u8
}
