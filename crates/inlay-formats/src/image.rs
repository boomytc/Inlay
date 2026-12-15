//! 图片视图的像素、缩放和矢量图接口。编解码与文件读写由格式提供者负责。
use std::sync::Arc;

pub mod resample;
pub use resample::resize;

/// 解码后的位图：RGBA8，不预乘 alpha。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    /// 宽度（像素）。
    pub width: u32,
    /// 高度（像素）。
    pub height: u32,
    /// 像素数据，每 4 字节一个像素，按 R、G、B、A 排列，不预乘。
    pub rgba: Vec<u8>,
}

impl Pixels {
    /// 坐标处的像素，返回预乘不透明度的 RGBA，分量范围为 0..=255；越界时取最近的边缘。
    pub fn texel(&self, x: isize, y: isize) -> [f32; 4] {
        let x = x.clamp(0, self.width as isize - 1) as usize;
        let y = y.clamp(0, self.height as isize - 1) as usize;
        premultiply(&self.rgba.as_chunks::<4>().0[y * self.width as usize + x])
    }

    /// 按双线性插值取预乘的颜色。坐标相对图片左上角，第一个像素的中心为 (0.5, 0.5)。
    pub fn bilinear(&self, u: f32, v: f32) -> [f32; 4] {
        bilinear(|x, y| self.texel(x, y), u, v)
    }

    /// 按双线性插值把位图缩放到 `size`（宽、高），只生成其中从 (x0, y0) 起、宽高为
    /// (width, height) 的部分，与整张缩放后对应位置的像素相同。颜色按不透明度加权，全透明的像素
    /// 中存储的颜色不渗入边缘。
    pub fn bilinear_region(&self, size: (u32, u32), [x0, y0, width, height]: [u32; 4]) -> Pixels {
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        if width == 0 || height == 0 {
            return Pixels {
                width,
                height,
                rgba,
            };
        }
        let (sx, sy) = (
            self.width as f32 / size.0 as f32,
            self.height as f32 / size.1 as f32,
        );
        let at = |to: u32, scale: f32| (to as f32 + 0.5) * scale;
        // 目标像素左上方的原像素：插值取它和右边、下边、右下的共四个。
        let before = |c: f32| (c - 0.5).floor() as isize;
        let clamped = |c: isize, size: u32| c.clamp(0, size as isize - 1);
        let left = clamped(before(at(x0, sx)), self.width);
        let right = clamped(before(at(x0 + width - 1, sx)) + 1, self.width);
        let source = self.rgba.as_chunks::<4>().0;
        let stride = self.width as usize;
        // 只留相邻两行用到的部分，各预乘一次：放大时每个原像素要被相邻的多个目标像素读取，
        // 而整片预乘后的副本是原图的 4 倍大。
        let premultiplied = |row: isize, out: &mut Vec<[f32; 4]>| {
            let start = row as usize * stride;
            let span = &source[start + left as usize..=start + right as usize];
            out.clear();
            out.extend(span.iter().map(premultiply));
        };
        let columns = (right - left + 1) as usize;
        let mut upper = (-1, Vec::with_capacity(columns));
        let mut lower = (-1, Vec::with_capacity(columns));
        for y in y0..y0 + height {
            let v = at(y, sy);
            let row = before(v);
            let (above, below) = (clamped(row, self.height), clamped(row + 1, self.height));
            if upper.0 != above {
                if lower.0 == above {
                    std::mem::swap(&mut upper, &mut lower);
                } else {
                    premultiplied(above, &mut upper.1);
                    upper.0 = above;
                }
            }
            if lower.0 != below {
                premultiplied(below, &mut lower.1);
                lower.0 = below;
            }
            let texel = |x: isize, y: isize| {
                let x = (x.clamp(left, right) - left) as usize;
                if y == row { upper.1[x] } else { lower.1[x] }
            };
            for x in x0..x0 + width {
                let [r, g, b, a] = bilinear(texel, at(x, sx), v);
                let unmul = if a > 0.0 { 255.0 / a } else { 0.0 };
                let channel = |c: f32| (c * unmul).round() as u8;
                rgba.extend_from_slice(&[channel(r), channel(g), channel(b), a.round() as u8]);
            }
        }
        Pixels {
            width,
            height,
            rgba,
        }
    }
}

/// 一个像素（非预乘的 RGBA）预乘不透明度后的分量，范围为 0..=255。
fn premultiply(p: &[u8; 4]) -> [f32; 4] {
    let alpha = f32::from(p[3]) / 255.0;
    [
        f32::from(p[0]) * alpha,
        f32::from(p[1]) * alpha,
        f32::from(p[2]) * alpha,
        f32::from(p[3]),
    ]
}

/// 在 (`u`, `v`) 处按双线性插值，`texel` 返回整数坐标处的预乘颜色。坐标相对图片左上角，第一个
/// 像素的中心为 (0.5, 0.5)。
fn bilinear(texel: impl Fn(isize, isize) -> [f32; 4], u: f32, v: f32) -> [f32; 4] {
    let (u, v) = (u - 0.5, v - 0.5);
    let (x, y) = (u.floor(), v.floor());
    let (fx, fy) = (u - x, v - y);
    let (x, y) = (x as isize, y as isize);
    let (tl, tr) = (texel(x, y), texel(x + 1, y));
    let (bl, br) = (texel(x, y + 1), texel(x + 1, y + 1));
    std::array::from_fn(|i| {
        let top = tl[i] + (tr[i] - tl[i]) * fx;
        let bottom = bl[i] + (br[i] - bl[i]) * fx;
        top + (bottom - top) * fy
    })
}

/// 按需生成位图的矢量图。解析器和图形内部数据由格式提供者持有。
pub trait Vector: std::fmt::Debug + Send + Sync {
    /// 声明的宽度与高度（像素）。
    fn natural_size(&self) -> (f32, f32);
    /// 绘制整张图。
    fn render(&self, width: u32, height: u32) -> Pixels;
    /// 按指定尺寸排版，只绘制给定的矩形（左、上、宽、高）。
    fn render_region(&self, size: (u32, u32), region: [u32; 4]) -> Pixels;
    /// 未能绘制的内容，如文字或滤镜。
    fn missing(&self) -> &[&'static str] {
        &[]
    }
}

/// 图片内容：已解码的像素，或可按显示大小重新绘制的矢量图。
#[derive(Debug, Clone)]
pub enum Source {
    /// 位图，已解码成 RGBA8。
    Raster(Pixels),
    /// 矢量图形，按显示大小临时绘制。
    Vector(Arc<dyn Vector>),
}

/// 一张用于预览的图片。
#[derive(Debug, Clone)]
pub struct Picture {
    /// 原图宽度（像素），状态栏显示；SVG 取 SVG 声明的大小。
    pub width: u32,
    /// 原图高度（像素）。
    pub height: u32,
    /// 格式名，例如 `PNG`、`JPEG`、`SVG`。
    pub format: &'static str,
    /// 文件大小（字节）。
    pub file_size: u64,
    /// 图片内容：位图或矢量图形。
    pub source: Source,
    /// 是否含透明像素；为 `true` 时绘制在棋盘格上。
    pub transparent: bool,
    /// 每个逻辑像素对应的像素数。
    pub density: u32,
}

impl Picture {
    /// 渲染为 `width` × `height` 像素的位图。
    pub fn render(&self, width: u32, height: u32) -> Pixels {
        match &self.source {
            Source::Raster(pixels) => resize(pixels, width, height),
            Source::Vector(drawing) => drawing.render(width, height),
        }
    }

    /// 返回矢量图中未能绘制的内容的名称（如文字、滤镜，用于状态栏提示）；位图返回空切片。
    pub fn missing(&self) -> &[&'static str] {
        match &self.source {
            Source::Vector(drawing) => drawing.missing(),
            Source::Raster(_) => &[],
        }
    }
}

/// 把文件大小格式化为「245 KB」「1.4 MB」「2.1 GB」这样的文字（1 KB = 1024 字节）：不足 1 KB
/// 写字节数，KB 取整，更大的取一位小数。
pub fn size_label(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    if bytes < 1 << 20 {
        return format!("{} KB", (bytes + 512) >> 10);
    }
    let mut size = bytes as f64 / f64::from(1 << 20);
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}
