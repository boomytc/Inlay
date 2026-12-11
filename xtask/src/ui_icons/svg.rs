//! UI 图标 SVG 解析与路径规范化：将基本形状与路径指令统一转为 24×24 绝对坐标命令。

use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::Path;

use roxmltree::{Document, Node};

/// 规范化后的矢量路径指令。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// 单个解析后的 SVG 图标。
#[derive(Debug, Clone)]
pub(super) struct ParsedIcon {
    /// 文件名词干（kebab-case，如 `inline-math`）。
    pub(super) stem: String,
    /// Rust 枚举变体名（PascalCase，如 `InlineMath`）。
    pub(super) variant: String,
    /// 原始 SVG 文本（用于预览页）。
    pub(super) svg_source: String,
    /// 按 SVG 文档顺序存放，每个图元独立填充和描边。
    pub(super) shapes: Vec<Shape>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fill {
    None,
    Tint,
    Solid,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shape {
    pub(super) commands: Vec<Cmd>,
    pub(super) fill: Fill,
    pub(super) stroke: bool,
}

/// 继承自祖先节点的绘制属性。
#[derive(Debug, Clone, Copy)]
struct Style {
    fill_on: bool,
    tint: bool,
    stroke_on: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill_on: false,
            tint: false,
            stroke_on: true,
        }
    }
}

impl Style {
    fn resolve(self, node: Node<'_, '_>) -> Result<Self, String> {
        let mut next = self;
        if let Some(fill) = node.attribute("fill") {
            next.fill_on = paint_on("fill", fill)?;
        }
        if let Some(opacity) = node.attribute("fill-opacity") {
            next.tint = match parse_f32(opacity, "fill-opacity")? {
                0.14 => true,
                1.0 => false,
                _ => return Err(format!("fill-opacity={opacity:?} 只能是 0.14 或 1")),
            };
        }
        if let Some(stroke) = node.attribute("stroke") {
            next.stroke_on = paint_on("stroke", stroke)?;
        }
        Ok(next)
    }
}

fn paint_on(name: &str, value: &str) -> Result<bool, String> {
    match value.trim() {
        "none" => Ok(false),
        "currentColor" => Ok(true),
        _ => Err(format!("{name}={value:?} 只能是 none 或 currentColor")),
    }
}

fn validate_attributes(node: Node<'_, '_>, geometry: &[&str]) -> Result<(), String> {
    for attr in node.attributes() {
        let name = attr.name();
        if attr.namespace().is_some()
            || !(geometry.contains(&name) || matches!(name, "fill" | "fill-opacity" | "stroke"))
        {
            return Err(format!(
                "<{}> 不支持属性 {name}={:?}",
                node.tag_name().name(),
                attr.value()
            ));
        }
    }
    Ok(())
}

fn validate_root(root: Node<'_, '_>) -> Result<(), String> {
    if root.tag_name().name() != "svg"
        || root.tag_name().namespace() != Some("http://www.w3.org/2000/svg")
    {
        return Err("根元素必须是 SVG 命名空间中的 <svg>".to_owned());
    }
    validate_attributes(
        root,
        &[
            "viewBox",
            "width",
            "height",
            "stroke-width",
            "stroke-linecap",
            "stroke-linejoin",
        ],
    )?;
    let view_box = root.attribute("viewBox").ok_or("<svg> 缺少 viewBox")?;
    if !view_box
        .split_ascii_whitespace()
        .map(|part| parse_f32(part, "viewBox"))
        .eq([Ok(0.0), Ok(0.0), Ok(24.0), Ok(24.0)])
    {
        return Err(format!("viewBox={view_box:?} 必须为 0 0 24 24"));
    }
    for name in ["width", "height"] {
        if let Some(size) = root.attribute(name)
            && parse_f32(size, name)? != 24.0
        {
            return Err(format!("{name}={size:?} 必须为 24"));
        }
    }
    for (name, expected) in [
        ("stroke-width", "1.75"),
        ("stroke-linecap", "round"),
        ("stroke-linejoin", "round"),
    ] {
        if root.attribute(name) != Some(expected) {
            return Err(format!("<svg> 必须设置 {name}={expected:?}"));
        }
    }
    for name in ["fill", "stroke"] {
        if root.attribute(name).is_none() {
            return Err(format!("<svg> 缺少 {name}"));
        }
    }
    Ok(())
}

/// 把 `kebab-case` 转换为 `PascalCase`。
fn to_pascal_case(stem: &str) -> String {
    let mut out = String::new();
    for part in stem.split(['-', '_']) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    out
}

/// 读取并解析 `ui-icons/` 下的全部 SVG 文件（按文件名排序）。
pub(super) fn load_all(dir: &Path) -> Result<Vec<ParsedIcon>, String> {
    let error = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(error)? {
        let path = entry.map_err(error)?.path();
        if path.extension().is_some_and(|ext| ext == "svg") {
            files.push(path);
        }
    }
    files.sort();
    files.iter().map(|p| parse_svg_file(p)).collect()
}

/// 解析单个 SVG 文件。
fn parse_svg_file(path: &Path) -> Result<ParsedIcon, String> {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("无效文件名：{}", path.display()))?
        .to_owned();
    let svg_source =
        std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_svg(stem, svg_source).map_err(|e| format!("{}: {e}", path.display()))
}

fn parse_svg(stem: String, svg_source: String) -> Result<ParsedIcon, String> {
    let doc = Document::parse(&svg_source).map_err(|e| format!("XML 解析失败：{e}"))?;
    let root = doc.root_element();
    validate_root(root)?;

    let root_style = Style::default().resolve(root)?;
    let mut shapes = Vec::new();
    collect_node(root, root_style, &mut shapes)?;

    if shapes.is_empty() {
        return Err("不含任何可绘制几何图元".to_owned());
    }

    Ok(ParsedIcon {
        variant: to_pascal_case(&stem),
        stem,
        svg_source,
        shapes,
    })
}

fn collect_node(
    node: Node<'_, '_>,
    inherited: Style,
    shapes: &mut Vec<Shape>,
) -> Result<(), String> {
    for child in node.children().filter(|n| n.is_element()) {
        let name = child.tag_name();
        let tag = name.name();
        if name.namespace() != node.tag_name().namespace() {
            return Err(format!("<{tag}> 必须使用 SVG 命名空间"));
        }
        let geometry: &[&str] = match tag {
            "g" | "title" | "desc" => &[],
            "path" => &["d"],
            "line" => &["x1", "y1", "x2", "y2"],
            "rect" => &["x", "y", "width", "height", "rx", "ry"],
            "circle" => &["cx", "cy", "r"],
            "ellipse" => &["cx", "cy", "rx", "ry"],
            "polyline" | "polygon" => &["points"],
            other => return Err(format!("不支持的 SVG 元素 <{other}>")),
        };
        validate_attributes(child, geometry)?;
        let style = inherited.resolve(child)?;
        if tag == "g" {
            collect_node(child, style, shapes)?;
            continue;
        }
        if child.children().any(|node| node.is_element()) {
            return Err(format!("<{tag}> 不支持子元素"));
        }
        let cmds = match tag {
            "path" => {
                let d = child.attribute("d").ok_or("<path> 缺少 d 属性")?;
                parse_path_d(d)?
            }
            "line" => {
                let x1 = attr_f32(child, "x1", 0.0)?;
                let y1 = attr_f32(child, "y1", 0.0)?;
                let x2 = attr_f32(child, "x2", 0.0)?;
                let y2 = attr_f32(child, "y2", 0.0)?;
                vec![Cmd::Move(x1, y1), Cmd::Line(x2, y2)]
            }
            "rect" => {
                let x = attr_f32(child, "x", 0.0)?;
                let y = attr_f32(child, "y", 0.0)?;
                let w = attr_f32(child, "width", 0.0)?;
                let h = attr_f32(child, "height", 0.0)?;
                let rx = child
                    .attribute("rx")
                    .map(|v| parse_f32(v, "rx"))
                    .transpose()?;
                let ry = child
                    .attribute("ry")
                    .map(|v| parse_f32(v, "ry"))
                    .transpose()?;
                let (rx, ry) = match (rx, ry) {
                    (Some(a), Some(b)) => (a, b),
                    (Some(a), None) => (a, a),
                    (None, Some(b)) => (b, b),
                    (None, None) => (0.0, 0.0),
                };
                rect_cmds(x, y, w, h, rx, ry)
            }
            "circle" => {
                let cx = attr_f32(child, "cx", 0.0)?;
                let cy = attr_f32(child, "cy", 0.0)?;
                let r = attr_f32(child, "r", 0.0)?;
                ellipse_cmds(cx, cy, r, r)
            }
            "ellipse" => {
                let cx = attr_f32(child, "cx", 0.0)?;
                let cy = attr_f32(child, "cy", 0.0)?;
                let rx = attr_f32(child, "rx", 0.0)?;
                let ry = attr_f32(child, "ry", 0.0)?;
                ellipse_cmds(cx, cy, rx, ry)
            }
            "polyline" | "polygon" => {
                let points = child.attribute("points").ok_or("缺少 points 属性")?;
                poly_cmds(points, tag == "polygon")?
            }
            "title" | "desc" => continue,
            _ => unreachable!("已校验 SVG 元素"),
        };
        let fill = match (style.fill_on, style.tint) {
            (false, _) => Fill::None,
            (true, true) => Fill::Tint,
            (true, false) => Fill::Solid,
        };
        if !cmds.is_empty() && (fill != Fill::None || style.stroke_on) {
            shapes.push(Shape {
                commands: cmds,
                fill,
                stroke: style.stroke_on,
            });
        }
    }
    Ok(())
}

fn attr_f32(node: Node<'_, '_>, name: &str, default: f32) -> Result<f32, String> {
    match node.attribute(name) {
        Some(raw) => parse_f32(raw, name),
        None => Ok(default),
    }
}

fn parse_f32(raw: &str, name: &str) -> Result<f32, String> {
    raw.trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{name}={raw:?} 必须是有限数字"))
}

/// 生成圆或椭圆（用 4 段三次贝塞尔曲线逼近）。
fn ellipse_cmds(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<Cmd> {
    if rx <= 0.0 || ry <= 0.0 {
        return Vec::new();
    }
    const K: f32 = 0.552_284_8;
    let (kx, ky) = (K * rx, K * ry);
    vec![
        Cmd::Move(cx + rx, cy),
        Cmd::Cubic(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        Cmd::Cubic(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        Cmd::Cubic(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        Cmd::Cubic(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        Cmd::Close,
    ]
}

/// 生成矩形（支持 `rx`/`ry` 圆角）。
fn rect_cmds(x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) -> Vec<Cmd> {
    if w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let rx = rx.max(0.0).min(w / 2.0);
    let ry = ry.max(0.0).min(h / 2.0);
    if rx == 0.0 || ry == 0.0 {
        return vec![
            Cmd::Move(x, y),
            Cmd::Line(x + w, y),
            Cmd::Line(x + w, y + h),
            Cmd::Line(x, y + h),
            Cmd::Close,
        ];
    }
    const K: f32 = 0.552_284_8;
    let kx = rx * K;
    let ky = ry * K;
    let r = x + w;
    let b = y + h;
    let mut cmds = Vec::with_capacity(10);
    cmds.push(Cmd::Move(x + rx, y));
    if r - rx > x + rx {
        cmds.push(Cmd::Line(r - rx, y));
    }
    cmds.push(Cmd::Cubic(r - rx + kx, y, r, y + ry - ky, r, y + ry));
    if b - ry > y + ry {
        cmds.push(Cmd::Line(r, b - ry));
    }
    cmds.push(Cmd::Cubic(r, b - ry + ky, r - rx + kx, b, r - rx, b));
    if r - rx > x + rx {
        cmds.push(Cmd::Line(x + rx, b));
    }
    cmds.push(Cmd::Cubic(x + rx - kx, b, x, b - ry + ky, x, b - ry));
    if b - ry > y + ry {
        cmds.push(Cmd::Line(x, y + ry));
    }
    cmds.push(Cmd::Cubic(x, y + ry - ky, x + rx - kx, y, x + rx, y));
    cmds.push(Cmd::Close);
    cmds
}

fn poly_cmds(points: &str, closed: bool) -> Result<Vec<Cmd>, String> {
    let mut p = PathScanner::new(points);
    let mut nums = Vec::new();
    while !p.is_eof() {
        nums.push(p.next_number()?);
    }
    if nums.len() < 2 || nums.len() % 2 != 0 {
        return Err(format!("points 坐标数量不合法：{points:?}"));
    }
    let mut cmds = Vec::with_capacity(nums.len() / 2 + 1);
    cmds.push(Cmd::Move(nums[0], nums[1]));
    for pair in nums[2..].as_chunks::<2>().0 {
        cmds.push(Cmd::Line(pair[0], pair[1]));
    }
    if closed {
        cmds.push(Cmd::Close);
    }
    Ok(cmds)
}

/// SVG `<path d="...">` 解析器，输出规范化绝对坐标指令。
fn parse_path_d(d: &str) -> Result<Vec<Cmd>, String> {
    let mut scanner = PathScanner::new(d);
    let mut cmds = Vec::new();
    let mut cur = (0.0_f32, 0.0_f32);
    let mut start = (0.0_f32, 0.0_f32);
    let mut last_cmd = '\0';
    let mut last_cubic_ctrl: Option<(f32, f32)> = None;
    let mut last_quad_ctrl: Option<(f32, f32)> = None;
    let mut current_cmd: Option<char> = None;

    while !scanner.is_eof() {
        scanner.skip_sep();
        if scanner.is_eof() {
            break;
        }
        let ch = scanner.peek_char().ok_or("路径意外结束")?;
        if cmds.is_empty() && !matches!(ch, 'M' | 'm') {
            return Err(format!("路径必须以 M 或 m 开头：{d:?}"));
        }
        let cmd = if ch.is_ascii_alphabetic() {
            scanner.bump();
            ch
        } else if let Some(prev) = current_cmd {
            match prev {
                'M' => 'L',
                'm' => 'l',
                other => other,
            }
        } else {
            return Err(format!("路径必须以指令字母开头：{d:?}"));
        };
        current_cmd = Some(cmd);

        let rel = cmd.is_ascii_lowercase();
        let abs_pt = |x: f32, y: f32, cur: (f32, f32)| -> (f32, f32) {
            if rel { (cur.0 + x, cur.1 + y) } else { (x, y) }
        };

        match cmd {
            'M' | 'm' => {
                let pt = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                cmds.push(Cmd::Move(pt.0, pt.1));
                cur = pt;
                start = pt;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'L' | 'l' => {
                let pt = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                cmds.push(Cmd::Line(pt.0, pt.1));
                cur = pt;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'H' | 'h' => {
                let x = scanner.next_number()?;
                cur = (if rel { cur.0 + x } else { x }, cur.1);
                cmds.push(Cmd::Line(cur.0, cur.1));
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'V' | 'v' => {
                let y = scanner.next_number()?;
                cur = (cur.0, if rel { cur.1 + y } else { y });
                cmds.push(Cmd::Line(cur.0, cur.1));
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'C' | 'c' => {
                let c1 = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                let c2 = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                let pt = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                cmds.push(Cmd::Cubic(c1.0, c1.1, c2.0, c2.1, pt.0, pt.1));
                cur = pt;
                last_cubic_ctrl = Some(c2);
                last_quad_ctrl = None;
            }
            'S' | 's' => {
                let c1 = match last_cmd {
                    'C' | 'c' | 'S' | 's' => last_cubic_ctrl
                        .map(|c| (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1))
                        .unwrap_or(cur),
                    _ => cur,
                };
                let c2 = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                let pt = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                cmds.push(Cmd::Cubic(c1.0, c1.1, c2.0, c2.1, pt.0, pt.1));
                cur = pt;
                last_cubic_ctrl = Some(c2);
                last_quad_ctrl = None;
            }
            'Q' | 'q' => {
                let c = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                let pt = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                cmds.push(Cmd::Quad(c.0, c.1, pt.0, pt.1));
                cur = pt;
                last_quad_ctrl = Some(c);
                last_cubic_ctrl = None;
            }
            'T' | 't' => {
                let c = match last_cmd {
                    'Q' | 'q' | 'T' | 't' => last_quad_ctrl
                        .map(|q| (2.0 * cur.0 - q.0, 2.0 * cur.1 - q.1))
                        .unwrap_or(cur),
                    _ => cur,
                };
                let pt = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                cmds.push(Cmd::Quad(c.0, c.1, pt.0, pt.1));
                cur = pt;
                last_quad_ctrl = Some(c);
                last_cubic_ctrl = None;
            }
            'A' | 'a' => {
                let rx = scanner.next_number()?;
                let ry = scanner.next_number()?;
                let rot_deg = scanner.next_number()?;
                let large_arc = scanner.next_flag()?;
                let sweep = scanner.next_flag()?;
                let pt = abs_pt(scanner.next_number()?, scanner.next_number()?, cur);
                arc_to_cubics(cur, rx, ry, rot_deg, large_arc, sweep, pt, &mut cmds);
                cur = pt;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'Z' | 'z' => {
                cmds.push(Cmd::Close);
                cur = start;
                current_cmd = None;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            other => return Err(format!("不支持的路径指令 '{other}'")),
        }
        last_cmd = cmd;
    }

    Ok(cmds)
}

/// W3C SVG 规范 F.6.5/F.6.6：把椭圆弧转换为 ≤ 90° 的三次贝塞尔曲线段。
#[allow(clippy::too_many_arguments)]
fn arc_to_cubics(
    from: (f32, f32),
    rx_in: f32,
    ry_in: f32,
    x_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    to: (f32, f32),
    out: &mut Vec<Cmd>,
) {
    if (from.0 - to.0).abs() < 1e-6 && (from.1 - to.1).abs() < 1e-6 {
        return;
    }
    let mut rx = rx_in.abs();
    let mut ry = ry_in.abs();
    if rx < 1e-6 || ry < 1e-6 {
        out.push(Cmd::Line(to.0, to.1));
        return;
    }

    let phi = x_rot_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();

    let dx2 = (from.0 - to.0) * 0.5;
    let dy2 = (from.1 - to.1) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let lambda = x1p2 / rx2 + y1p2 / ry2;
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }
    let rx2 = rx * rx;
    let ry2 = ry * ry;

    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = rx2 * y1p2 + ry2 * x1p2;
    let factor = if den > 1e-12 {
        (num / den).sqrt() * if large_arc == sweep { -1.0 } else { 1.0 }
    } else {
        0.0
    };
    let cxp = factor * (rx * y1p) / ry;
    let cyp = factor * -(ry * x1p) / rx;

    let cx = cos_phi * cxp - sin_phi * cyp + (from.0 + to.0) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (from.1 + to.1) * 0.5;

    let vec_angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt();
        let ratio = if len > 1e-12 {
            (dot / len).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        let sign = if ux * vy - uy * vx < 0.0 { -1.0 } else { 1.0 };
        sign * ratio.acos()
    };

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = vec_angle(1.0, 0.0, ux, uy);
    let mut dtheta = vec_angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += TAU;
    }

    // 减去极小容差，避免 acos() 在不同平台 libm 间 1-ULP 偏差把整 180°/90° 圆弧多进位一段。
    let segments = ((dtheta.abs() / FRAC_PI_2) - 1e-6).ceil().max(1.0) as usize;
    let step = dtheta / segments as f32;

    for i in 0..segments {
        let t1 = theta1 + step * i as f32;
        let t2 = t1 + step;
        let alpha = (4.0 / 3.0) * (step * 0.25).tan();

        let (sin1, cos1) = t1.sin_cos();
        let (sin2, cos2) = t2.sin_cos();

        let ep1 = (cos1 - alpha * sin1, sin1 + alpha * cos1);
        let ep2 = (cos2 + alpha * sin2, sin2 - alpha * cos2);
        let p2 = (cos2, sin2);

        let map = |(px, py): (f32, f32)| -> (f32, f32) {
            let sx = rx * px;
            let sy = ry * py;
            (
                cx + cos_phi * sx - sin_phi * sy,
                cy + sin_phi * sx + cos_phi * sy,
            )
        };
        let c1 = map(ep1);
        let c2 = map(ep2);
        let end = if i + 1 == segments { to } else { map(p2) };
        out.push(Cmd::Cubic(c1.0, c1.1, c2.0, c2.1, end.0, end.1));
    }
}

struct PathScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PathScanner<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&mut self) -> bool {
        self.skip_sep();
        self.pos >= self.bytes.len()
    }

    fn peek_char(&self) -> Option<char> {
        self.bytes.get(self.pos).map(|&b| b as char)
    }

    fn bump(&mut self) {
        self.pos += 1;
    }

    fn skip_sep(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_whitespace() || b == b',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn next_flag(&mut self) -> Result<bool, String> {
        self.skip_sep();
        match self.bytes.get(self.pos) {
            Some(b'0') => {
                self.pos += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.pos += 1;
                Ok(true)
            }
            _ => Err("弧参数缺少 0/1 标志位".to_owned()),
        }
    }

    fn next_number(&mut self) -> Result<f32, String> {
        self.skip_sep();
        let start = self.pos;
        if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut has_digit = false;
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_digit() {
                has_digit = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            while let Some(&b) = self.bytes.get(self.pos) {
                if b.is_ascii_digit() {
                    has_digit = true;
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if has_digit && matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while let Some(&b) = self.bytes.get(self.pos) {
                if b.is_ascii_digit() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if !has_digit {
            let tail = std::str::from_utf8(&self.bytes[start..]).unwrap_or("");
            return Err(format!("无法解析坐标数字：{tail:?}"));
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "路径含非 UTF-8 字符".to_owned())?;
        parse_f32(s, "坐标")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">"#;

    #[test]
    fn rejects_svg_changes_the_runtime_cannot_render() {
        let path = r#"<path d="M4 4H10"/>"#;
        let cases = [
            (ROOT.replace("24 24", "48 48"), path, "viewBox"),
            (ROOT.replace("1.75", "3"), path, "stroke-width"),
            (
                ROOT.to_owned(),
                r#"<path transform="translate(4 5)" d="M4 4H10"/>"#,
                "transform",
            ),
            (
                ROOT.to_owned(),
                r#"<g opacity="0"><path d="M4 4H10"/></g>"#,
                "opacity",
            ),
            (
                ROOT.to_owned(),
                r#"<path style="display:none" d="M4 4H10"/>"#,
                "style",
            ),
            (
                ROOT.to_owned(),
                r#"<path clip-path="url(#clip)" d="M4 4H10"/>"#,
                "clip-path",
            ),
            (
                ROOT.to_owned(),
                r#"<path fill="red" d="M4 4H10V10Z"/>"#,
                "fill",
            ),
            (
                ROOT.to_owned(),
                r#"<path fill-opacity="0.3" d="M4 4H10V10Z"/>"#,
                "fill-opacity",
            ),
            (
                ROOT.to_owned(),
                r#"<path d="M4 4H10"><animate attributeName="d"/></path>"#,
                "子元素",
            ),
            (ROOT.to_owned(), r#"<path d="L4 4H10"/>"#, "M 或 m"),
        ];
        for (root, shape, expected) in cases {
            let error =
                parse_svg("probe".to_owned(), format!("{root}{shape}</svg>")).expect_err(expected);
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn keeps_overlapping_paints_separate_and_in_document_order() {
        let source = format!(
            r#"{ROOT}<g fill="currentColor" fill-opacity="0.14">
               <rect x="3" y="4" width="13" height="12" stroke="none"/>
               <path d="M8 8H12V12Z" fill-opacity="1"/>
               <g><rect x="8" y="8" width="13" height="12" stroke="none"/></g>
               </g></svg>"#
        );
        let icon = parse_svg("probe".to_owned(), source).unwrap();
        let paints: Vec<_> = icon
            .shapes
            .iter()
            .map(|shape| (shape.commands[0], shape.fill, shape.stroke))
            .collect();
        assert_eq!(
            paints,
            [
                (Cmd::Move(3.0, 4.0), Fill::Tint, false),
                (Cmd::Move(8.0, 8.0), Fill::Solid, true),
                (Cmd::Move(8.0, 8.0), Fill::Tint, false),
            ]
        );
    }
}
