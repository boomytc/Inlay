//! 位图缩放及流式解码共用的采样规则。
use super::Pixels;
use std::thread;

/// 缩放时启用多线程的像素数下限（像素）。
///
/// 源图与目标图像素数的较大者达到该值时，才把缩放分给多个线程；取自调参，避免小图承担线程开销。
const PARALLEL_MIN: usize = 256 * 1024;

/// 把长边超过 `max` 的图按比例缩小；不超过时原样返回。
pub fn shrink(pixels: Pixels, max: u32) -> Pixels {
    let size = kept_size(pixels.width, pixels.height, max);
    if size == (pixels.width, pixels.height) {
        return pixels;
    }
    resize(&pixels, size.0, size.1)
}

/// 返回长边缩到不超过 `max` 之后的（宽，高）；每边至少为 1 像素。
pub fn kept_size(width: u32, height: u32, max: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= max {
        return (width, height);
    }
    let scale = |n: u32| ((u64::from(n) * u64::from(max)) / u64::from(long)).max(1) as u32;
    (scale(width), scale(height))
}

/// 缩放到 `width` × `height` 像素；`width`、`height` 为 0 时按 1 处理。
///
/// 缩小时，每个新像素取它覆盖的原像素的平均，按不透明度加权，因此透明边缘不会出现黑边；
/// 放大时取最近的原像素，小图标放大后仍是清晰的方块。像素数较多时（达到 `PARALLEL_MIN`）按行分段，
/// 用多个线程并行处理（最多 8 个）。
pub fn resize(src: &Pixels, width: u32, height: u32) -> Pixels {
    let (w, h) = (width.max(1) as usize, height.max(1) as usize);
    let mut rgba = vec![0u8; w * h * 4];
    let row_bytes = w * 4;
    let work = (src.width as usize * src.height as usize).max(w * h);
    let threads = if work < PARALLEL_MIN {
        1
    } else {
        thread::available_parallelism().map_or(1, |n| n.get().min(8))
    };
    let rows_each = h.div_ceil(threads);
    thread::scope(|scope| {
        for (i, chunk) in rgba.chunks_mut(rows_each * row_bytes).enumerate() {
            let first = i * rows_each;
            let mut job = move || resize_rows(src, w, h, first, chunk);
            if threads == 1 {
                job();
            } else {
                scope.spawn(job);
            }
        }
    });
    Pixels {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}

/// 计算 [`resize`] 结果中从第 `first` 行（从 0 起）开始的若干行，填满 `out`。
fn resize_rows(src: &Pixels, w: usize, h: usize, first: usize, out: &mut [u8]) {
    let (sw, sh) = (src.width as usize, src.height as usize);
    if w >= sw && h >= sh {
        for (row, line) in out.chunks_exact_mut(w * 4).enumerate() {
            let sy = (first + row) * sh / h;
            for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let s = (sy * sw + x * sw / w) * 4;
                px.copy_from_slice(&src.rgba[s..s + 4]);
            }
        }
        return;
    }
    let columns = spans(w, sw);
    for (row, line) in out.chunks_exact_mut(w * 4).enumerate() {
        let (y0, y1) = span(first + row, h, sh);
        for (px, &(x0, x1)) in line.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
            let mut sum = [0u64; 4];
            for sy in y0..y1 {
                let start = (sy * sw + x0) * 4;
                accumulate(&mut sum, &src.rgba[start..start + (x1 - x0) * 4]);
            }
            px.copy_from_slice(&average(sum, ((y1 - y0) * (x1 - x0)) as u64));
        }
    }
}

/// 把 `total` 个原像素均分给 `n` 个新像素，返回第 `i` 个新像素覆盖的原像素范围（左闭右开）。
///
/// 每个范围至少有一个原像素：放大的那一边（`n` 大于 `total`）相邻的新像素可以覆盖同一个原像素。
pub fn span(i: usize, n: usize, total: usize) -> (usize, usize) {
    let start = i * total / n;
    (start, ((i + 1) * total / n).max(start + 1).min(total))
}

/// 返回全部 `n` 个新像素的 [`span`]。
pub fn spans(n: usize, total: usize) -> Vec<(usize, usize)> {
    (0..n).map(|i| span(i, n, total)).collect()
}

/// 把一段 RGBA 像素累加到 `sum`：R、G、B 各乘不透明度后相加，不透明度直接相加。
pub fn accumulate(sum: &mut [u64; 4], pixels: &[u8]) {
    for p in pixels.as_chunks::<4>().0 {
        let a = u64::from(p[3]);
        sum[0] += u64::from(p[0]) * a;
        sum[1] += u64::from(p[1]) * a;
        sum[2] += u64::from(p[2]) * a;
        sum[3] += a;
    }
}

/// 由 [`accumulate`] 对 `n` 个原像素累加的结果，返回按不透明度加权的平均像素。
pub fn average([r, g, b, a]: [u64; 4], n: u64) -> [u8; 4] {
    let channel = |total: u64| total.checked_div(a).unwrap_or(0) as u8;
    [channel(r), channel(g), channel(b), (a / n) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::size_label;

    const KEEP_MAX: u32 = 2560;
    #[test]
    fn bilinear_regions_interpolate_alpha_at_the_same_positions_as_the_full_image() {
        let pixels = Pixels {
            width: 2,
            height: 2,
            rgba: vec![0, 255, 0, 0, 0, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 255],
        };
        let full = pixels.bilinear_region((3, 3), [0, 0, 3, 3]);
        let part = pixels.bilinear_region((3, 3), [1, 1, 2, 1]);
        assert_eq!(part.rgba, full.rgba[16..24]);
        assert_eq!(part.rgba, [255, 0, 0, 128, 255, 0, 0, 128]);
    }

    #[test]
    fn shrinking_averages_and_keeps_transparent_edges_clean() {
        // 2×1：一个不透明的红、一个全透明的黑。缩成 1×1：颜色是红（全透明的像素不参与颜色平均），
        // 不透明度为一半。
        let pixels = Pixels {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 0, 0],
        };
        assert_eq!(resize(&pixels, 1, 1).rgba, [255, 0, 0, 127]);
        // 放大取最近的像素。
        assert_eq!(
            resize(&pixels, 4, 1).rgba[..8],
            [255, 0, 0, 255, 255, 0, 0, 255]
        );
        // 长边超过上限时按比例缩小，分段并行与单段处理的结果相同。
        let (width, height) = (KEEP_MAX * 2, 64);
        let big = Pixels {
            width,
            height,
            rgba: (0..width * height * 4)
                .map(|i| (i * 7 % 251) as u8)
                .collect(),
        };
        let small = shrink(big.clone(), KEEP_MAX);
        assert_eq!((small.width, small.height), (KEEP_MAX, height / 2));
        let mut whole = vec![0; small.rgba.len()];
        resize_rows(
            &big,
            KEEP_MAX as usize,
            (height / 2) as usize,
            0,
            &mut whole,
        );
        assert!(whole == small.rgba);
        assert_eq!(size_label(245 * 1024), "245 KB");
        assert_eq!(size_label(1_468_006), "1.4 MB");
        assert_eq!(size_label(3 << 30), "3.0 GB");
    }
}
