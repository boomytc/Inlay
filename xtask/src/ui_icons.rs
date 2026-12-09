//! `cargo xtask ui-icons`：把 `crates/inlay-app/assets/ui-icons/*.svg` 编译为静态 Rust 矢量路径，
//! 并支持 `--check` 校验与 `--preview` 生成对比预览页。

mod preview;
mod svg;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use cpui_icons::IconName;
use svg::{Cmd, ParsedIcon};

/// UI 图标 SVG 源文件所在目录。
pub fn ui_icons_dir() -> PathBuf {
    crate::root().join("crates/inlay-app/assets/ui-icons")
}

/// 桌面文档 SVG 源文件所在目录。
fn file_icons_dir() -> PathBuf {
    crate::root().join("crates/inlay-app/assets/file-icons")
}

/// 编译目标文件路径。
fn generated_path() -> PathBuf {
    crate::root().join("crates/inlay-app/src/icons/generated.rs")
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

fn fmt_span(span: Span) -> String {
    if span.verb_len == 0 {
        "E".to_owned()
    } else {
        format!(
            "Span({}, {}, {})",
            span.verb_start, span.verb_len, span.coord_start
        )
    }
}

/// 生成紧凑的静态平铺矢量表 `crates/inlay-app/src/icons/generated.rs`。
fn generate_rust(icons: &[ParsedIcon]) -> Result<String, String> {
    let mut verbs = Vec::new();
    let mut coords = Vec::new();
    let mut entries = Vec::with_capacity(icons.len());
    for icon in icons {
        let tint = push_cmds(&icon.tint, &mut verbs, &mut coords)?;
        let solid = push_cmds(&icon.solid, &mut verbs, &mut coords)?;
        let stroke = push_cmds(&icon.stroke, &mut verbs, &mut coords)?;
        entries.push((&icon.variant, tint, solid, stroke));
    }

    let count = icons.len();
    let mut s = String::from(
        "//! 由 `cargo xtask ui-icons` 根据 `assets/ui-icons/` 生成，不要手动修改。\n\n\
         /// 单个图层的矢量指令区间：`(verb_start, verb_len, coord_start)`，指向 [`VERBS`] 与 [`COORDS`]。\n\
         #[derive(Debug, Clone, Copy)]\n\
         pub(super) struct Span(pub(super) u16, pub(super) u16, pub(super) u16);\n\n\
         const E: Span = Span(0, 0, 0);\n\n\
         /// 单个图标的轻双色分层矢量区间。\n\
         #[derive(Debug, Clone, Copy)]\n\
         pub(super) struct VectorIcon {\n\
         /// 低透明度同色微填充层。\n\
         pub(super) tint: Span,\n\
         /// 100% 实心填充层。\n\
         pub(super) solid: Span,\n\
         /// 统一圆头描边层。\n\
         pub(super) stroke: Span,\n\
         }\n\n\
         const fn vi(tint: Span, solid: Span, stroke: Span) -> VectorIcon {\n\
         VectorIcon { tint, solid, stroke }\n\
         }\n\n\
         /// 全部图标共享的扁平指令码：`0=Move(2)`、`1=Line(2)`、`2=Quad(4)`、`3=Cubic(6)`、`4=Close(0)`。\n\
         #[rustfmt::skip]\n\
         pub(super) static VERBS: &[u8] = &[\n",
    );
    for chunk in verbs.chunks(36) {
        let line: Vec<String> = chunk.iter().map(u8::to_string).collect();
        let _ = writeln!(s, "    {},", line.join(", "));
    }
    s.push_str(
        "];\n\n/// 全部图标共享的 24×24 网格坐标表。\n#[rustfmt::skip]\npub(super) static COORDS: &[f32] = &[\n",
    );
    for chunk in coords.chunks(16) {
        let line: Vec<String> = chunk.iter().map(|&c| fmt_f32(c)).collect();
        let _ = writeln!(s, "    {},", line.join(", "));
    }
    s.push_str(
        "];\n\n\
         /// 已迁移到自有 SVG 库的 UI 图标。\n\
         #[derive(Debug, Clone, Copy, PartialEq, Eq)]\n\
         #[repr(u16)]\n\
         pub(super) enum UiIcon {\n",
    );
    for icon in icons {
        let _ = writeln!(s, "    {},", icon.variant);
    }
    let _ = writeln!(
        s,
        "}}\n\n#[rustfmt::skip]\nstatic ICONS: [VectorIcon; {count}] = ["
    );
    for (variant, tint, solid, stroke) in entries {
        let _ = writeln!(
            s,
            "    vi({}, {}, {}), // {variant}",
            fmt_span(tint),
            fmt_span(solid),
            fmt_span(stroke),
        );
    }
    s.push_str(
        "];\n\n\
         impl UiIcon {\n\
         /// 返回该图标的静态分层矢量区间。\n\
         pub(super) const fn data(self) -> VectorIcon {\n\
         ICONS[self as usize]\n\
         }\n\
         }\n\n\
         /// 若 `cpui-icons` 中的图标已有新版 SVG 替代，返回对应的 [`UiIcon`]。\n\
         pub(super) fn from_cpui(icon: cpui_icons::IconName) -> Option<UiIcon> {\n\
         match icon {\n",
    );

    let cpui_names: BTreeMap<&str, IconName> =
        IconName::ALL.iter().map(|&n| (n.name(), n)).collect();
    for icon in icons {
        if let Some(cpui) = cpui_names.get(icon.variant.as_str()) {
            let _ = writeln!(
                s,
                "cpui_icons::IconName::{} => Some(UiIcon::{}),",
                cpui.name(),
                icon.variant
            );
        }
    }
    s.push_str("_ => None,\n}\n}\n");

    Ok(rustfmt(s))
}

/// 用 rustfmt 排版生成的代码，使其与 `cargo fmt` 的结果一致；rustfmt 不可用时原样返回。
fn rustfmt(code: String) -> String {
    use std::io::Write;
    let child = std::process::Command::new("rustfmt")
        .args(["--edition", "2024", "--emit", "stdout"])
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
    let code = generate_rust(&icons)?;
    let out_path = generated_path();

    if check {
        if std::fs::read_to_string(&out_path).unwrap_or_default() != code {
            return Err("生成的 UI 图标数据不是最新的，请运行 `cargo xtask ui-icons`".to_owned());
        }
        return Ok(true);
    }

    if let Some(preview_path) = preview_out {
        if let Some(parent) = preview_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let html = preview::build_preview_html(&icons, &file_icons_dir());
        std::fs::write(&preview_path, html).map_err(|e| e.to_string())?;
        println!("{}", preview_path.display());
        return Ok(true);
    }

    std::fs::write(&out_path, code).map_err(|e| e.to_string())?;
    println!("{}", out_path.display());
    Ok(true)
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
