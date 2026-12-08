//! 安装包的应用图标，以及从同一套 SVG 生成的文档图标。

use std::path::{Path, PathBuf};

use inlay_preview::image::{Picture, Pixels};

const APP_SIZES: [u32; 4] = [16, 32, 48, 256];
const DOCUMENT_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

/// 读取系统图标和各平台安装包共用的浅色图标。
pub(crate) fn load_app_icon() -> Result<Picture, String> {
    inlay_preview::image::load_bytes(include_bytes!(
        "../../crates/inlay-app/assets/icon-light.png"
    ))
}

/// 解码浅色应用图标的原图像素（未缩放），供 macOS 图标与 `Assets.car` 裁切填充。
pub(crate) fn decode_app_icon() -> Result<Pixels, String> {
    inlay_preview::image::decode_bytes(include_bytes!(
        "../../crates/inlay-app/assets/icon-light.png"
    ))
}

/// 解码深色应用图标的原图像素（未缩放），供 macOS 深色外观图标使用。
pub(crate) fn decode_dark_app_icon() -> Result<Pixels, String> {
    inlay_preview::image::decode_bytes(include_bytes!(
        "../../crates/inlay-app/assets/icon-dark.png"
    ))
}

fn document_sources() -> PathBuf {
    crate::root().join("crates/inlay-app/assets/file-icons")
}

/// 读取一组文档图标，边长不超过 40 像素时用小尺寸款。
pub(crate) fn document_icon(name: &str) -> Result<impl Fn(u32) -> Pixels, String> {
    let dir = document_sources();
    let load = |file: &str| {
        let path = dir.join(file);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("读不到 {}：{e}", path.display()))?;
        inlay_preview::svg::load(&text, None, None).map_err(|e| format!("{}：{e}", path.display()))
    };
    let large = load(&format!("{name}.svg"))?;
    let small = load(&format!("{name}-small.svg"))?;
    Ok(move |size| {
        let picture = if size <= 40 { &small } else { &large };
        picture.render(size, size)
    })
}

/// 在 `out` 中生成 `inlay.png`（256 像素）、`inlay.ico` 和 `document-icons/` 下的文档 ICO。
///
/// 嵌入 Windows 可执行文件的 `crates/inlay-app/assets/inlay.ico` 是其中一次的结果，提交在仓库里
/// （构建 Windows 版本时不必生成图标）；改了浅色源图以后要把新生成的文件复制过去，否则测试失败。
/// 文档 ICO 对应 `release/windows/icons/` 下的文件。
///
/// # Errors
///
/// 解码源图或写入图标失败时返回原因。
pub fn write(out: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(out).map_err(io)?;
    let picture = load_app_icon()?;
    let images = png_sizes(APP_SIZES, |size| picture.render(size, size))?;
    std::fs::write(out.join("inlay.png"), &images[APP_SIZES.len() - 1].1).map_err(io)?;
    std::fs::write(out.join("inlay.ico"), ico(&images)).map_err(io)?;

    let docs = out.join("document-icons");
    std::fs::create_dir_all(&docs).map_err(io)?;
    for entry in std::fs::read_dir(document_sources()).map_err(io)? {
        let name = entry.map_err(io)?.file_name();
        let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".svg")) else {
            continue;
        };
        if !stem.ends_with("-small") {
            let images = png_sizes(DOCUMENT_SIZES, document_icon(stem)?)?;
            std::fs::write(docs.join(format!("{stem}.ico")), ico(&images)).map_err(io)?;
        }
    }
    Ok(())
}

fn png_sizes(
    sizes: impl IntoIterator<Item = u32>,
    render: impl Fn(u32) -> Pixels,
) -> Result<Vec<(u32, Vec<u8>)>, String> {
    sizes
        .into_iter()
        .map(|size| {
            let pixels = render(size);
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, size, size);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .and_then(|mut writer| writer.write_image_data(&pixels.rgba))
                .map_err(|e| e.to_string())?;
            Ok((size, bytes))
        })
        .collect()
}

fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    // ICO 目录：6 字节文件头（保留 0、类型 1、图像数），之后每项 16 字节；
    // 第一项图像数据的偏移等于头长加上目录项总长。
    let mut ico = vec![0, 0, 1, 0];
    ico.extend((images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (size, bytes) in images {
        // ICO 的宽高字段各 1 字节，用 0 表示 256 像素。
        let dimension = if *size == 256 { 0 } else { *size as u8 };
        ico.extend([dimension, dimension, 0, 0]);
        ico.extend(1u16.to_le_bytes());
        ico.extend(32u16.to_le_bytes());
        ico.extend((bytes.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        offset += bytes.len();
    }
    for (_, bytes) in images {
        ico.extend(bytes);
    }
    ico
}

#[cfg(test)]
mod tests;
