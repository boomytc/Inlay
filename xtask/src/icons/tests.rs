//! `icons` 的测试：提交的 ICO 与源图一致，以及由应用 ICO 转换成的 Windows 资源文件的结构。

use super::*;
use crate::root;

#[path = "../../../crates/inlay/build_icon.rs"]
mod build_icon;

/// 读取提交在仓库里、嵌入 Windows 可执行文件的 ICO。
fn committed_ico() -> Vec<u8> {
    std::fs::read(root().join("crates/inlay-app/assets/inlay.ico")).unwrap()
}

/// 返回 ICO 中各图像的（目录中的边长字节，PNG 数据）。
fn images(ico: &[u8]) -> Vec<(u8, &[u8])> {
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    (0..count)
        .map(|i| {
            let entry = &ico[6 + 16 * i..6 + 16 * (i + 1)];
            let long = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap());
            let (size, offset) = (long(8) as usize, long(12) as usize);
            (entry[0], &ico[offset..offset + size])
        })
        .collect()
}

#[test]
fn the_committed_icon_matches_the_light_artwork() {
    let picture = load_app_icon().unwrap();
    assert_icon_matches("inlay.ico", &committed_ico(), &APP_SIZES, |size| {
        picture.render(size, size)
    });
}

#[test]
fn the_windows_document_icons_match_the_svg_artwork() {
    let directory = root().join("release/windows/icons");
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "ico") {
            let name = path.file_stem().unwrap().to_str().unwrap();
            assert_icon_matches(
                name,
                &std::fs::read(&path).unwrap(),
                &DOCUMENT_SIZES,
                document_icon(name).unwrap(),
            );
        }
    }
}

fn assert_icon_matches(name: &str, ico: &[u8], sizes: &[u32], render: impl Fn(u32) -> Pixels) {
    let images = images(ico);
    assert_eq!(images.len(), sizes.len(), "{name}");
    for ((dimension, bytes), &size) in images.into_iter().zip(sizes) {
        assert_eq!(dimension, size as u8, "{name}");
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut decoded).unwrap();
        assert_eq!((frame.width, frame.height), (size, size), "{name}");
        // 浮点运算在不同的处理器上有细微差别，允许每个分量差一点。
        let expected = render(size).rgba;
        let same = decoded.len() == expected.len()
            && decoded
                .iter()
                .zip(&expected)
                .all(|(a, b)| a.abs_diff(*b) <= 2);
        assert!(same, "用 cargo xtask icons 重新生成 {name}（{size} px）");
    }
}

#[test]
fn the_icon_becomes_resources_the_linker_accepts() {
    let ico = committed_ico();
    let res = build_icon::icon_resources(&ico, 1).unwrap();

    // 逐条读出（类型，名称，数据）。
    let mut records = Vec::new();
    let mut at = 0;
    while at < res.len() {
        let long = |at: usize| u32::from_le_bytes(res[at..at + 4].try_into().unwrap());
        let word = |at: usize| u16::from_le_bytes(res[at..at + 2].try_into().unwrap());
        let (size, header) = (long(at) as usize, long(at + 4) as usize);
        assert_eq!(header, 32);
        assert_eq!((word(at + 8), word(at + 12)), (0xffff, 0xffff));
        let data = &res[at + header..at + header + size];
        records.push((word(at + 10), word(at + 14), data));
        at = (at + header + size).next_multiple_of(4);
    }

    // 第一条是全零的文件头，然后是各个尺寸，最后是图标组。
    assert_eq!(records[0], (0, 0, &[][..]));
    let images = images(&ico);
    assert_eq!(records.len(), images.len() + 2);
    for (i, (_, bytes)) in images.iter().enumerate() {
        assert_eq!(records[i + 1], (3, i as u16 + 1, *bytes));
    }
    let (kind, name, group) = *records.last().unwrap();
    assert_eq!((kind, name), (14, 1));
    assert_eq!(group.len(), 6 + 14 * images.len());
    assert_eq!(group[..6], [0, 0, 1, 0, images.len() as u8, 0]);
    // 最后两字节是该尺寸的编号。
    assert_eq!(group[6 + 14 - 2..6 + 14], [1, 0]);
}

#[test]
fn a_file_that_is_not_an_icon_is_rejected() {
    assert_eq!(build_icon::icon_resources(b"not an icon", 1), None);
    // 目录项指向文件之外。
    let mut ico = vec![0, 0, 1, 0, 1, 0];
    ico.extend([0; 8]);
    ico.extend(100u32.to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    assert_eq!(build_icon::icon_resources(&ico, 1), None);
}

/// macOS 图标的底板在 1024 × 1024 的画布上精确居中为 824 × 824（四周各留 100 像素），且四角满铺无透明缝。
#[test]
fn the_macos_icon_follows_the_app_icon_template() {
    let raw = decode_app_icon().unwrap();
    let (tile, _) = crate::dmg::full_bleed_tile(&raw);
    assert_eq!(tile.width, tile.height);
    // 满铺正方形底板的所有像素都应完全不透明（包括四角）。
    assert!(tile.rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

    let pixels = crate::dmg::macos_icon(&tile, 1024);
    assert_eq!((pixels.width, pixels.height), (1024, 1024));
    let opaque = |x: usize, y: usize| pixels.rgba[(y * 1024 + x) * 4 + 3] > 128;
    let left = (0..1024).find(|&x| opaque(x, 512)).unwrap();
    let right = (0..1024).rev().find(|&x| opaque(x, 512)).unwrap();
    let top = (0..1024).find(|&y| opaque(512, y)).unwrap();
    let bottom = (0..1024).rev().find(|&y| opaque(512, y)).unwrap();
    assert_eq!(right + 1 - left, 824);
    assert_eq!(bottom + 1 - top, 824);
    assert_eq!(
        [left, 1023 - right, top, 1023 - bottom],
        [100, 100, 100, 100]
    );
}
