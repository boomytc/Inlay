//! `cargo xtask ui-icons`：把 `crates/inlay-app/assets/ui-icons/*.svg` 编译为静态 Rust 矢量路径，
//! 并支持 `--check` 校验与 `--preview` 生成对比预览页。

mod preview;
mod svg;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use svg::{Cmd, ParsedIcon};

/// UI 图标 SVG 源文件所在目录。
pub fn ui_icons_dir() -> PathBuf {
    crate::root().join("crates/inlay-app/assets/ui-icons")
}

/// 桌面文档 SVG 源文件所在目录。
fn file_icons_dir() -> PathBuf {
    crate::root().join("crates/inlay-app/assets/file-icons")
}

/// 生成的源码所在目录。
fn generated_dir() -> PathBuf {
    crate::root().join("crates/inlay-app/src/icons")
}

/// 把浮点数格式化为清晰的 `f32` 字面量（保留至多 3 位小数，至少带 `.0`）。
pub(super) fn fmt_f32(v: f32) -> String {
    let rounded = (v * 1000.0).round() / 1000.0;
    let value = if rounded == 0.0 { 0.0 } else { rounded };
    let mut s = format!("{value:.3}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.push('0');
    }
    s
}

#[derive(Clone, Copy)]
struct Span {
    verb_start: usize,
    verb_len: usize,
    coord_start: usize,
}

fn push_cmds(cmds: &[Cmd], verbs: &mut Vec<u8>, coords: &mut Vec<f32>) -> Result<Span, String> {
    let verb_start = verbs.len();
    let coord_start = coords.len();
    for &cmd in cmds {
        match cmd {
            Cmd::Move(x, y) => {
                verbs.push(0);
                coords.extend_from_slice(&[x, y]);
            }
            Cmd::Line(x, y) => {
                verbs.push(1);
                coords.extend_from_slice(&[x, y]);
            }
            Cmd::Quad(cx, cy, x, y) => {
                verbs.push(2);
                coords.extend_from_slice(&[cx, cy, x, y]);
            }
            Cmd::Cubic(c1x, c1y, c2x, c2y, x, y) => {
                verbs.push(3);
                coords.extend_from_slice(&[c1x, c1y, c2x, c2y, x, y]);
            }
            Cmd::Close => verbs.push(4),
        }
    }
    let verb_len = verbs.len() - verb_start;
    if verbs.len() > usize::from(u16::MAX) || coords.len() > usize::from(u16::MAX) {
        return Err("生成的 UI 图标矢量表超出 u16 索引范围".to_owned());
    }
    Ok(Span {
        verb_start,
        verb_len,
        coord_start,
    })
}

const GENERATED_HEADER: &str =
    "//! 由 `cargo xtask ui-icons` 根据 `assets/ui-icons/` 生成，不要手动修改。\n\n";

/// 生成图标索引及其引用的静态平铺矢量表。
fn generate_rust(icons: &[ParsedIcon]) -> Result<[(&'static str, String); 2], String> {
    let mut verbs = Vec::new();
    let mut coords = Vec::new();
    let mut entries = String::new();
    for icon in icons {
        let _ = writeln!(entries, "    &[ // {}", icon.variant);
        for shape in &icon.shapes {
            let Span {
                verb_start,
                verb_len,
                coord_start,
            } = push_cmds(&shape.commands, &mut verbs, &mut coords)?;
            let (fill, stroke) = (shape.fill, shape.stroke);
            let _ = writeln!(
                entries,
                "        VectorShape {{ path: Span({verb_start}, {verb_len}, {coord_start}), fill: Fill::{fill:?}, stroke: {stroke} }},"
            );
        }
        entries.push_str("    ],\n");
    }

    let count = icons.len();
    let mut s = GENERATED_HEADER.to_owned();
    s.push_str(
        "mod geometry;\npub(super) use geometry::{COORDS, VERBS};\n\n\
         /// 单个图层的矢量指令区间：`(verb_start, verb_len, coord_start)`，指向 [`VERBS`] 与 [`COORDS`]。\n\
         #[derive(Debug, Clone, Copy)]\n\
         pub(super) struct Span(pub(super) u16, pub(super) u16, pub(super) u16);\n\n\
         /// 单个 SVG 图元的填充方式。\n\
         #[derive(Debug, Clone, Copy)]\n\
         pub(super) enum Fill {\n\
         None,\n\
         Tint,\n\
         Solid,\n\
         }\n\n\
         /// 按原稿顺序独立绘制的矢量图元。\n\
         #[derive(Debug, Clone, Copy)]\n\
         pub(super) struct VectorShape {\n\
         pub(super) path: Span,\n\
         pub(super) fill: Fill,\n\
         pub(super) stroke: bool,\n\
         }\n\n",
    );
    let mut geometry = GENERATED_HEADER.to_owned();
    geometry.push_str(
        "/// 全部图标共享的扁平指令码：`0=Move(2)`、`1=Line(2)`、`2=Quad(4)`、`3=Cubic(6)`、`4=Close(0)`。\n\
         #[rustfmt::skip]\n\
         pub(in crate::icons) static VERBS: &[u8] = &[\n",
    );
    for chunk in verbs.chunks(36) {
        let line: Vec<String> = chunk.iter().map(u8::to_string).collect();
        let _ = writeln!(geometry, "    {},", line.join(", "));
    }
    geometry.push_str(
        "];\n\n/// 全部图标共享的 24×24 网格坐标表。\n#[rustfmt::skip]\npub(in crate::icons) static COORDS: &[f32] = &[\n",
    );
    for chunk in coords.chunks(16) {
        let line: Vec<String> = chunk.iter().map(|&c| fmt_f32(c)).collect();
        let _ = writeln!(geometry, "    {},", line.join(", "));
    }
    geometry.push_str("];\n");
    s.push_str(
        "/// 已迁移到自有 SVG 库的 UI 图标。\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n\
         #[repr(u16)]\n\
         pub(crate) enum UiIcon {\n",
    );
    for icon in icons {
        let _ = writeln!(s, "    {},", icon.variant);
    }
    let _ = writeln!(
        s,
        "}}\n\n#[rustfmt::skip]\nstatic ICONS: [&[VectorShape]; {count}] = ["
    );
    s.push_str(&entries);
    s.push_str(
        "];\n\n\
         impl UiIcon {\n\
         /// 返回该图标按原稿顺序排列的图元。\n\
         pub(super) const fn shapes(self) -> &'static [VectorShape] {\n\
         ICONS[self as usize]\n\
         }\n",
    );
    s.push_str("\n    #[cfg(test)]\n    pub(crate) const CATALOGUE: &'static [(Self, &'static str)] = &[\n");
    for icon in icons {
        let _ = writeln!(s, "        (Self::{}, {:?}),", icon.variant, icon.stem);
    }
    s.push_str("    ];\n}\n");

    Ok([
        ("generated.rs", rustfmt(s)),
        ("generated/geometry.rs", rustfmt(geometry)),
    ])
}

/// 用 rustfmt 排版生成的代码，使其与 `cargo fmt` 的结果一致；rustfmt 不可用时原样返回。
fn rustfmt(code: String) -> String {
    use std::io::Write;
    let child = std::process::Command::new("rustfmt")
        .args([
            "--edition",
            "2024",
            "--config",
            "skip_children=true",
            "--emit",
            "stdout",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return code;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(code.as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) if out.status.success() => String::from_utf8(out.stdout).unwrap_or(code),
        _ => code,
    }
}

/// 执行 `cargo xtask ui-icons [--check] [--preview [路径]]`。
///
/// # Errors
///
/// SVG 解析失败、`--check` 发现生成文件过期，或读写输出文件失败时返回错误描述。
pub fn run(args: &[String]) -> Result<bool, String> {
    let mut check = false;
    let mut preview_out: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => check = true,
            "--preview" => {
                let path = args
                    .get(i + 1)
                    .filter(|next| !next.starts_with("--"))
                    .map(PathBuf::from);
                if path.is_some() {
                    i += 1;
                }
                preview_out = Some(
                    path.unwrap_or_else(|| crate::root().join("target/ui-icons-preview.html")),
                );
            }
            other => return Err(format!("ui-icons 不认识参数 {other}")),
        }
        i += 1;
    }

    let icons = svg::load_all(&ui_icons_dir())?;
    let files = generate_rust(&icons)?;
    let output = generated_dir();

    if (check || preview_out.is_some())
        && let Some((name, _)) = files.iter().find(|(name, code)| {
            std::fs::read_to_string(output.join(name)).as_ref().ok() != Some(code)
        })
    {
        return Err(format!(
            "UI 图标数据 {name} 不是最新的，请运行 `cargo xtask ui-icons`"
        ));
    }
    if let Some(preview_path) = preview_out {
        write_preview(&preview_path, &icons)?;
        println!("{}", preview_path.display());
        return Ok(true);
    }
    if check {
        return Ok(true);
    }

    std::fs::create_dir_all(output.join("generated")).map_err(|e| e.to_string())?;
    for (name, code) in files {
        let path = output.join(name);
        std::fs::write(&path, code).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("{}", path.display());
    }
    Ok(true)
}

const CAPTURE_VARIANTS: [(&str, &str); 4] = [
    ("light-1x", "浅色 · 1×"),
    ("dark-1x", "深色 · 1×"),
    ("light-2x", "浅色 · 2×"),
    ("dark-2x", "深色 · 2×"),
];

const STATE_CAPTURE: &str = "ui-icons";
const CATALOGUE_CAPTURE: &str = "ui-icons-catalogue";

fn captures(prefix: &str) -> [(String, &'static str); 4] {
    CAPTURE_VARIANTS.map(|(variant, label)| (format!("{prefix}-{variant}.png"), label))
}

fn write_preview(path: &Path, icons: &[ParsedIcon]) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("预览需要有效的文件名")?;
    let assets = format!("{name}.assets");
    let output_dir = path.with_file_name(&assets);
    let mut assets_url = String::new();
    for byte in assets.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            assets_url.push(char::from(byte));
        } else {
            let _ = write!(assets_url, "%{byte:02X}");
        }
    }
    let html = preview::build_preview_html(icons, &file_icons_dir(), &assets_url)?;

    let screenshots = tempfile::tempdir().map_err(|e| format!("创建图标截图目录失败：{e}"))?;
    let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(crate::root())
        .env("INLAY_SNAPSHOT_DIR", screenshots.path())
        .args([
            "test",
            "-p",
            "inlay-app",
            "--lib",
            "--locked",
            "--",
            "--ignored",
            "--exact",
            "app::snapshot::shots::ui_icons::snapshot_ui_icons",
        ])
        .status()
        .map_err(|e| format!("启动应用截图测试失败：{e}"))?;
    if !status.success() {
        return Err(format!("应用图标截图测试失败：{status}"));
    }

    let files = [captures(STATE_CAPTURE), captures(CATALOGUE_CAPTURE)];
    for (name, _) in files.iter().flatten() {
        if !screenshots.path().join(name).is_file() {
            return Err(format!("应用截图测试缺少输出 {name}"));
        }
    }
    std::fs::create_dir_all(&output_dir).map_err(|e| format!("{}: {e}", output_dir.display()))?;
    for (name, _) in files.iter().flatten() {
        std::fs::copy(screenshots.path().join(name), output_dir.join(name))
            .map_err(|e| format!("写入截图 {name} 失败：{e}"))?;
    }

    std::fs::write(path, html).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_ui_icon_svgs_parse_cleanly() {
        let icons = super::svg::load_all(&super::ui_icons_dir()).unwrap();
        assert!(!icons.is_empty());
    }

    #[test]
    fn generated_ui_icons_are_current() {
        assert_eq!(super::run(&["--check".to_owned()]), Ok(true));
    }
}
