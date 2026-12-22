// SPDX-License-Identifier: MPL-2.0
//! Bounded VML (`w:pict`) parser for shapes, lines, groups, and text boxes.
use crate::{
    AnchorRef, Color, Graphic, GraphicPlacement, GraphicTextBox, Paragraph, PathCommand, Rect,
    Result, StrokeStyle, VectorPath, WrapMode,
};
use roxmltree::Node;
use std::collections::HashMap;

const MAX_VML_DEPTH: usize = 16;
const MAX_VML_PATHS: usize = 256;
const MAX_PATH_COMMANDS: usize = 4096;
const MAX_SHAPETYPES: usize = 256;

/// Stored defaults from a `<v:shapetype>` element, referenced by `<v:shape type="#id">`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Shapetype {
    pub coordorigin: Option<[f32; 2]>,
    pub coordsize: Option<[f32; 2]>,
    pub path: Option<String>,
    pub filled: Option<bool>,
    pub fillcolor: Option<Color>,
    pub stroked: Option<bool>,
    pub strokecolor: Option<Color>,
    pub strokeweight: Option<f32>,
    pub dashstyle: Option<String>,
}

fn tag<'a>(n: Node<'a, 'a>) -> &'a str {
    n.tag_name().name()
}

fn attr<'a>(n: Node<'a, 'a>, k: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name().eq_ignore_ascii_case(k) && a.value().len() <= 16384)
        .map_or("", |a| a.value())
}

fn child<'a>(n: Node<'a, 'a>, k: &str) -> Option<Node<'a, 'a>> {
    n.children()
        .find(|c| c.is_element() && tag(*c).eq_ignore_ascii_case(k))
}

fn vml_bool(s: &str) -> Option<bool> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("f") || s.eq_ignore_ascii_case("false") || s == "0" {
        Some(false)
    } else if s.eq_ignore_ascii_case("t") || s.eq_ignore_ascii_case("true") || s == "1" {
        Some(true)
    } else {
        None
    }
}

fn parse_f32(s: &str) -> Option<f32> {
    s.trim()
        .parse::<f32>()
        .ok()
        .filter(|x| x.is_finite() && x.abs() < 1e9)
}

/// Parse a CSS length into points. Returns `None` if unitless (unless `zero` is exact 0).
pub(crate) fn parse_css_length(s: &str) -> Option<f32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    for (unit, factor) in [
        ("pt", 1.0f32),
        ("in", 72.0),
        ("cm", 72.0 / 2.54),
        ("mm", 72.0 / 25.4),
        ("px", 0.75),
        ("pc", 12.0),
        ("emu", 1.0 / 12700.0),
    ] {
        if let Some(v) = lower.strip_suffix(unit) {
            return parse_f32(v).map(|x| x * factor);
        }
    }
    if parse_f32(&lower) == Some(0.0) {
        return Some(0.0);
    }
    None
}

/// Parse a CSS length if it has units, otherwise parse a unitless number in `unit_scale` points.
fn parse_length_or_units(s: &str, unit_scale: f32) -> Option<f32> {
    parse_css_length(s).or_else(|| parse_f32(s).map(|v| v * unit_scale))
}

/// Parse a VML color attribute such as `#933634`, `#933634 [1605]`, `#abc`, or named colors.
pub(crate) fn parse_vml_color(raw: &str) -> Option<Color> {
    let first = raw
        .trim()
        .split(|c: char| c.is_whitespace() || c == '[')
        .next()?
        .trim();
    if first.is_empty()
        || first.eq_ignore_ascii_case("none")
        || first.eq_ignore_ascii_case("transparent")
    {
        return None;
    }
    let hex = first.strip_prefix('#').unwrap_or(first);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let v = u32::from_str_radix(hex, 16).ok()?;
        return Some([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
    }
    if first.starts_with('#') && hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
        let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
        let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
        return Some([r, g, b]);
    }
    let v = match first.to_ascii_lowercase().as_str() {
        "black" | "windowtext" => 0x000000,
        "white" | "window" => 0xffffff,
        "red" => 0xff0000,
        "green" => 0x008000,
        "lime" => 0x00ff00,
        "blue" => 0x0000ff,
        "yellow" => 0xffff00,
        "cyan" | "aqua" => 0x00ffff,
        "magenta" | "fuchsia" => 0xff00ff,
        "gray" | "grey" => 0x808080,
        "silver" | "lightgray" | "lightgrey" => 0xc0c0c0,
        "darkgray" | "darkgrey" => 0x404040,
        "maroon" => 0x800000,
        "olive" => 0x808000,
        "navy" => 0x000080,
        "purple" => 0x800080,
        "teal" => 0x008080,
        "orange" => 0xffa500,
        _ => return None,
    };
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Parse VML `dashstyle` (named or numeric multiples of stroke weight) into point intervals.
pub(crate) fn parse_dashstyle(raw: &str, weight: f32) -> Vec<f32> {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("solid") {
        return vec![];
    }
    let w = weight.max(0.25);
    let named: Option<&[f32]> = match s.to_ascii_lowercase().as_str() {
        "shortdash" => Some(&[3., 1.]),
        "shortdot" => Some(&[1., 1.]),
        "shortdashdot" => Some(&[3., 1., 1., 1.]),
        "shortdashdotdot" => Some(&[3., 1., 1., 1., 1., 1.]),
        "dot" => Some(&[1., 3.]),
        "dash" => Some(&[4., 3.]),
        "longdash" => Some(&[8., 3.]),
        "dashdot" => Some(&[4., 3., 1., 3.]),
        "longdashdot" => Some(&[8., 3., 1., 3.]),
        "longdashdotdot" => Some(&[8., 3., 1., 3., 1., 3.]),
        _ => None,
    };
    if let Some(pattern) = named {
        return pattern.iter().map(|v| v * w).collect();
    }
    let mut nums = Vec::new();
    for tok in s.split(|c: char| c.is_whitespace() || c == ',').take(16) {
        if tok.is_empty() {
            continue;
        }
        let Some(v) = parse_f32(tok).filter(|v| *v > 0.0) else {
            return vec![];
        };
        nums.push((v * w).clamp(0.1, 200.0));
    }
    if nums.is_empty() {
        return vec![];
    }
    if !nums.len().is_multiple_of(2) {
        let copy = nums.clone();
        nums.extend(copy);
    }
    nums
}

/// Semicolon-separated CSS `style` pairs.
struct StyleMap<'a>(Vec<(&'a str, &'a str)>);

impl<'a> StyleMap<'a> {
    fn parse(raw: &'a str) -> Self {
        let mut out = Vec::new();
        for part in raw.split(';').take(64) {
            if let Some((k, v)) = part.split_once(':') {
                let k = k.trim();
                let v = v.trim();
                if !k.is_empty() && !v.is_empty() {
                    out.push((k, v));
                }
            }
        }
        Self(out)
    }

    fn get(&self, key: &str) -> Option<&'a str> {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| *v)
    }

    fn len_pt(&self, key: &str) -> Option<f32> {
        self.get(key).and_then(parse_css_length)
    }

    fn len_or_coord(&self, key: &str, scale: f32) -> Option<f32> {
        self.get(key).and_then(|v| parse_length_or_units(v, scale))
    }
}

fn parse_pair_f32(s: &str) -> Option<[f32; 2]> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((a, b)) = s.split_once(',') {
        let x = if a.trim().is_empty() {
            0.0
        } else {
            parse_f32(a)?
        };
        let y = if b.trim().is_empty() {
            0.0
        } else {
            parse_f32(b)?
        };
        return Some([x, y]);
    }
    let mut it = s.split_whitespace();
    let x = parse_f32(it.next()?)?;
    let y = parse_f32(it.next()?)?;
    Some([x, y])
}

/// Parse a coordinate pair like `"34.55pt,25.55pt"` or `"691,498"`.
/// Returns `(x, y, has_css_units)`.
fn parse_point_pair(s: &str) -> Option<(f32, f32, bool)> {
    let s = s.trim();
    let (a, b) = s.split_once(',').or_else(|| {
        let mut it = s.split_whitespace();
        Some((it.next()?, it.next()?))
    })?;
    let (a, b) = (a.trim(), b.trim());
    if let (Some(x), Some(y)) = (parse_css_length(a), parse_css_length(b)) {
        // Distinguish explicit units from bare "0,0".
        let has_unit = a.chars().any(|c| c.is_ascii_alphabetic())
            || b.chars().any(|c| c.is_ascii_alphabetic());
        if has_unit {
            return Some((x, y, true));
        }
    }
    let x = if a.is_empty() { 0.0 } else { parse_f32(a)? };
    let y = if b.is_empty() { 0.0 } else { parse_f32(b)? };
    Some((x, y, false))
}

/// Active VML coordinate-space mapping from local `(lx, ly)` to graphic-local points.
#[derive(Clone, Copy, Debug)]
struct Space {
    origin: [f32; 2],
    size: [f32; 2],
    rect: Rect,
}

impl Space {
    fn map(&self, lx: f32, ly: f32) -> [f32; 2] {
        let sx = if self.size[0].abs() > 1e-6 {
            self.rect.w / self.size[0]
        } else {
            0.0
        };
        let sy = if self.size[1].abs() > 1e-6 {
            self.rect.h / self.size[1]
        } else {
            0.0
        };
        [
            self.rect.x + (lx - self.origin[0]) * sx,
            self.rect.y + (ly - self.origin[1]) * sy,
        ]
    }

    fn scale_x(&self) -> f32 {
        if self.size[0].abs() > 1e-6 {
            self.rect.w / self.size[0]
        } else {
            1.0
        }
    }

    fn scale_y(&self) -> f32 {
        if self.size[1].abs() > 1e-6 {
            self.rect.h / self.size[1]
        } else {
            1.0
        }
    }
}

/// Parse VML path number arguments, honoring omitted zero entries around commas (e.g. `",21600"` -> `[0, 21600]`, `"10884,"` -> `[10884, 0]`).
fn parse_path_numbers(raw: &str) -> Vec<f32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return vec![];
    }
    let mut out = Vec::new();
    for piece in trimmed.split(',') {
        let p = piece.trim();
        if p.is_empty() {
            out.push(0.0);
            continue;
        }
        // Handle whitespace-separated or sign-separated tokens like "10-20".
        for word in p.split_whitespace() {
            let bytes = word.as_bytes();
            let mut start = 0;
            for i in 1..bytes.len() {
                if matches!(bytes[i], b'+' | b'-') && !matches!(bytes[i - 1], b'e' | b'E') {
                    if let Some(v) = parse_f32(&word[start..i]) {
                        out.push(v);
                    }
                    start = i;
                }
            }
            if let Some(v) = parse_f32(&word[start..]) {
                out.push(v);
            }
        }
    }
    out
}

/// Parse a VML path string into graphic-local `PathCommand`s, plus `(allow_fill, allow_stroke)`.
fn parse_vml_path(path: &str, space: Space) -> (Vec<PathCommand>, bool, bool) {
    let bytes = path.as_bytes();
    let mut cmds = Vec::new();
    let mut allow_fill = true;
    let mut allow_stroke = true;
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let mut i = 0;

    while i < bytes.len() && cmds.len() < MAX_PATH_COMMANDS {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let cmd_start = i;
        // Check known two-letter VML path commands first.
        let two = bytes
            .get(i..i + 2)
            .and_then(|s| std::str::from_utf8(s).ok());
        let cmd = match two {
            Some(
                "nf" | "ns" | "qb" | "wa" | "wr" | "at" | "ar" | "ae" | "al" | "qx" | "qy" | "ha"
                | "hb" | "hd" | "he",
            ) => {
                i += 2;
                &path[cmd_start..i]
            }
            _ => {
                i += 1;
                &path[cmd_start..i]
            }
        };
        let arg_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let args = &path[arg_start..i];
        match cmd {
            "e" => break,
            "x" => cmds.push(PathCommand::Close),
            "nf" => allow_fill = false,
            "ns" => allow_stroke = false,
            "m" => {
                let nums = parse_path_numbers(args);
                if nums.len() >= 2 {
                    cx = nums[0];
                    cy = nums[1];
                    cmds.push(PathCommand::MoveTo(space.map(cx, cy)));
                    for &[x, y] in nums[2..].as_chunks::<2>().0 {
                        cx = x;
                        cy = y;
                        cmds.push(PathCommand::LineTo(space.map(cx, cy)));
                    }
                }
            }
            "t" => {
                let nums = parse_path_numbers(args);
                if nums.len() >= 2 {
                    cx += nums[0];
                    cy += nums[1];
                    cmds.push(PathCommand::MoveTo(space.map(cx, cy)));
                    for &[dx, dy] in nums[2..].as_chunks::<2>().0 {
                        cx += dx;
                        cy += dy;
                        cmds.push(PathCommand::LineTo(space.map(cx, cy)));
                    }
                }
            }
            "l" => {
                let nums = parse_path_numbers(args);
                for &[x, y] in nums.as_chunks::<2>().0 {
                    cx = x;
                    cy = y;
                    cmds.push(PathCommand::LineTo(space.map(cx, cy)));
                }
            }
            "r" => {
                let nums = parse_path_numbers(args);
                for &[dx, dy] in nums.as_chunks::<2>().0 {
                    cx += dx;
                    cy += dy;
                    cmds.push(PathCommand::LineTo(space.map(cx, cy)));
                }
            }
            "c" => {
                let nums = parse_path_numbers(args);
                for &[x1, y1, x2, y2, x3, y3] in nums.as_chunks::<6>().0 {
                    let p1 = space.map(x1, y1);
                    let p2 = space.map(x2, y2);
                    cx = x3;
                    cy = y3;
                    let p3 = space.map(cx, cy);
                    cmds.push(PathCommand::CubicTo(p1, p2, p3));
                }
            }
            "v" => {
                let nums = parse_path_numbers(args);
                for &[dx1, dy1, dx2, dy2, dx3, dy3] in nums.as_chunks::<6>().0 {
                    let p1 = space.map(cx + dx1, cy + dy1);
                    let p2 = space.map(cx + dx2, cy + dy2);
                    cx += dx3;
                    cy += dy3;
                    let p3 = space.map(cx, cy);
                    cmds.push(PathCommand::CubicTo(p1, p2, p3));
                }
            }
            _ => {}
        }
    }
    (cmds, allow_fill, allow_stroke)
}

/// Register a `<v:shapetype>` element into `types`.
pub(crate) fn register_shapetype(n: Node<'_, '_>, types: &mut HashMap<String, Shapetype>) {
    if types.len() >= MAX_SHAPETYPES {
        return;
    }
    let id = attr(n, "id").trim();
    if id.is_empty() {
        return;
    }
    let stroke_el = child(n, "stroke");
    let fill_el = child(n, "fill");
    let path_el = child(n, "path");
    let path = path_el
        .map(|p| attr(p, "v"))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let p = attr(n, "path");
            (!p.is_empty()).then_some(p)
        })
        .map(str::to_owned);
    let filled = fill_el
        .and_then(|f| vml_bool(attr(f, "on")))
        .or_else(|| vml_bool(attr(n, "filled")));
    let fillcolor = fill_el
        .and_then(|f| parse_vml_color(attr(f, "color")))
        .or_else(|| parse_vml_color(attr(n, "fillcolor")));
    let stroked = stroke_el
        .and_then(|s| vml_bool(attr(s, "on")))
        .or_else(|| vml_bool(attr(n, "stroked")));
    let strokecolor = stroke_el
        .and_then(|s| parse_vml_color(attr(s, "color")))
        .or_else(|| parse_vml_color(attr(n, "strokecolor")));
    let strokeweight = stroke_el
        .and_then(|s| parse_css_length(attr(s, "weight")))
        .or_else(|| parse_css_length(attr(n, "strokeweight")));
    let dashstyle = stroke_el
        .map(|s| attr(s, "dashstyle"))
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    types.insert(
        id.to_owned(),
        Shapetype {
            coordorigin: parse_pair_f32(attr(n, "coordorigin")),
            coordsize: parse_pair_f32(attr(n, "coordsize")),
            path,
            filled,
            fillcolor,
            stroked,
            strokecolor,
            strokeweight,
            dashstyle,
        },
    );
}

fn resolve_fill_stroke(
    n: Node<'_, '_>,
    template: Option<&Shapetype>,
    default_filled: bool,
) -> (Option<Color>, Option<StrokeStyle>) {
    let fill_el = child(n, "fill");
    let stroke_el = child(n, "stroke");

    let filled = fill_el
        .and_then(|f| vml_bool(attr(f, "on")))
        .or_else(|| vml_bool(attr(n, "filled")))
        .or_else(|| template.and_then(|t| t.filled))
        .unwrap_or(default_filled);
    let fill = if filled {
        let color = fill_el
            .and_then(|f| parse_vml_color(attr(f, "color")))
            .or_else(|| parse_vml_color(attr(n, "fillcolor")))
            .or_else(|| template.and_then(|t| t.fillcolor))
            .unwrap_or([255, 255, 255]);
        Some(color)
    } else {
        None
    };

    let stroked = stroke_el
        .and_then(|s| vml_bool(attr(s, "on")))
        .or_else(|| vml_bool(attr(n, "stroked")))
        .or_else(|| template.and_then(|t| t.stroked))
        .unwrap_or(true);
    let stroke = if stroked {
        let color = stroke_el
            .and_then(|s| parse_vml_color(attr(s, "color")))
            .or_else(|| parse_vml_color(attr(n, "strokecolor")))
            .or_else(|| template.and_then(|t| t.strokecolor))
            .unwrap_or([0, 0, 0]);
        let width = stroke_el
            .and_then(|s| parse_css_length(attr(s, "weight")))
            .or_else(|| parse_css_length(attr(n, "strokeweight")))
            .or_else(|| template.and_then(|t| t.strokeweight))
            .unwrap_or(0.75)
            .clamp(0.1, 72.0);
        let dash_raw = stroke_el
            .map(|s| attr(s, "dashstyle"))
            .filter(|s| !s.is_empty())
            .or_else(|| template.and_then(|t| t.dashstyle.as_deref()))
            .unwrap_or("");
        let dash = parse_dashstyle(dash_raw, width);
        Some(StrokeStyle { color, width, dash })
    } else {
        None
    };

    (fill, stroke)
}

/// Parse `<v:textbox inset="...">` + `<w:txbxContent>` inside `shape_node`.
fn parse_textbox<'a>(
    shape_node: Node<'a, 'a>,
    box_rect: Rect,
    parse_para: &mut impl FnMut(Node<'a, 'a>) -> Result<Paragraph>,
) -> Result<Option<GraphicTextBox>> {
    let Some(tb) = child(shape_node, "textbox") else {
        return Ok(None);
    };
    let Some(content) = tb
        .children()
        .find(|c| c.is_element() && tag(*c) == "txbxContent")
    else {
        return Ok(None);
    };
    // Default VML textbox inset: left=0.1in (7.2pt), top=0.05in (3.6pt), right=0.1in, bottom=0.05in.
    let mut inset = [7.2f32, 3.6, 7.2, 3.6];
    let raw_inset = attr(tb, "inset");
    if !raw_inset.trim().is_empty() {
        for (i, part) in raw_inset.split(',').take(4).enumerate() {
            if let Some(v) = parse_css_length(part) {
                inset[i] = v.max(0.0);
            }
        }
    }
    let rect = Rect {
        x: box_rect.x + inset[0],
        y: box_rect.y + inset[1],
        w: (box_rect.w - inset[0] - inset[2]).max(1.0),
        h: (box_rect.h - inset[1] - inset[3]).max(1.0),
    };
    let mut paragraphs = Vec::new();
    for p in content
        .children()
        .filter(|c| c.is_element() && matches!(tag(*c), "p" | "h"))
    {
        paragraphs.push(parse_para(p)?);
    }
    Ok(Some(GraphicTextBox { rect, paragraphs }))
}

#[allow(clippy::too_many_arguments)]
fn collect_element<'a>(
    node: Node<'a, 'a>,
    parent_space: Option<Space>,
    local_box: Rect,
    depth: usize,
    types: &HashMap<String, Shapetype>,
    paths: &mut Vec<VectorPath>,
    textboxes: &mut Vec<GraphicTextBox>,
    parse_para: &mut impl FnMut(Node<'a, 'a>) -> Result<Paragraph>,
) -> Result<bool> {
    if depth > MAX_VML_DEPTH || paths.len() >= MAX_VML_PATHS {
        return Ok(false);
    }
    let style = StyleMap::parse(attr(node, "style"));
    if style
        .get("visibility")
        .is_some_and(|v| v.eq_ignore_ascii_case("hidden"))
    {
        return Ok(true);
    }

    // Resolve this element's box inside the parent group's coordinate space, if any.
    let elem_box = if let Some(ps) = parent_space {
        let sx = ps.scale_x();
        let sy = ps.scale_y();
        let x = style
            .get("left")
            .or_else(|| style.get("margin-left"))
            .and_then(|raw| {
                let has_unit = raw.chars().any(|c| c.is_ascii_alphabetic());
                if has_unit {
                    parse_css_length(raw).map(|v| ps.rect.x + v)
                } else {
                    parse_f32(raw).map(|v| ps.map(v, 0.0)[0])
                }
            })
            .unwrap_or(ps.rect.x);
        let y = style
            .get("top")
            .or_else(|| style.get("margin-top"))
            .and_then(|raw| {
                let has_unit = raw.chars().any(|c| c.is_ascii_alphabetic());
                if has_unit {
                    parse_css_length(raw).map(|v| ps.rect.y + v)
                } else {
                    parse_f32(raw).map(|v| ps.map(0.0, v)[1])
                }
            })
            .unwrap_or(ps.rect.y);
        let w = style.len_or_coord("width", sx).unwrap_or(ps.rect.w);
        let h = style.len_or_coord("height", sy).unwrap_or(ps.rect.h);
        Rect { x, y, w, h }
    } else {
        local_box
    };

    match tag(node) {
        "group" => {
            let origin = parse_pair_f32(attr(node, "coordorigin")).unwrap_or([0.0, 0.0]);
            let size = parse_pair_f32(attr(node, "coordsize")).unwrap_or([1000.0, 1000.0]);
            let space = Space {
                origin,
                size,
                rect: elem_box,
            };
            let mut any = false;
            for c in node.children().filter(|c| c.is_element()) {
                match tag(c) {
                    "group" | "line" | "shape" | "rect" => {
                        if collect_element(
                            c,
                            Some(space),
                            elem_box,
                            depth + 1,
                            types,
                            paths,
                            textboxes,
                            parse_para,
                        )? {
                            any = true;
                        }
                    }
                    "wrap" | "anchorlock" | "lock" | "shapetype" => {}
                    _ => {}
                }
            }
            Ok(any)
        }
        "line" => {
            let (_, stroke) = resolve_fill_stroke(node, None, false);
            let Some(stroke) = stroke else {
                return Ok(true);
            };
            let from = parse_point_pair(attr(node, "from")).unwrap_or((0.0, 0.0, false));
            let to = parse_point_pair(attr(node, "to")).unwrap_or((100.0, 0.0, false));
            let map_end = |(x, y, has_units): (f32, f32, bool)| -> [f32; 2] {
                if has_units {
                    if parent_space.is_none() {
                        // Top-level v:line: local_box was shifted to min(from, to) already.
                        let (fx, fy, _) = from;
                        let (tx, ty, _) = to;
                        [x - fx.min(tx), y - fy.min(ty)]
                    } else {
                        [elem_box.x + x, elem_box.y + y]
                    }
                } else if let Some(ps) = parent_space {
                    ps.map(x, y)
                } else {
                    [x, y]
                }
            };
            let p0 = map_end(from);
            let p1 = map_end(to);
            paths.push(VectorPath {
                commands: vec![PathCommand::MoveTo(p0), PathCommand::LineTo(p1)],
                fill: None,
                stroke: Some(stroke),
            });
            Ok(true)
        }
        "rect" => {
            let (fill, stroke) = resolve_fill_stroke(node, None, true);
            if fill.is_some() || stroke.is_some() {
                let Rect { x, y, w, h } = elem_box;
                paths.push(VectorPath {
                    commands: vec![
                        PathCommand::MoveTo([x, y]),
                        PathCommand::LineTo([x + w, y]),
                        PathCommand::LineTo([x + w, y + h]),
                        PathCommand::LineTo([x, y + h]),
                        PathCommand::Close,
                    ],
                    fill,
                    stroke,
                });
            }
            if let Some(tb) = parse_textbox(node, elem_box, parse_para)? {
                textboxes.push(tb);
            }
            Ok(true)
        }
        "shape" => {
            let type_ref = attr(node, "type").trim().trim_start_matches('#');
            let template = (!type_ref.is_empty())
                .then(|| types.get(type_ref))
                .flatten();
            let origin = parse_pair_f32(attr(node, "coordorigin"))
                .or_else(|| template.and_then(|t| t.coordorigin))
                .unwrap_or([0.0, 0.0]);
            let size = parse_pair_f32(attr(node, "coordsize"))
                .or_else(|| template.and_then(|t| t.coordsize))
                .unwrap_or([1000.0, 1000.0]);
            let path_str = child(node, "path")
                .map(|p| attr(p, "v"))
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    let p = attr(node, "path");
                    (!p.is_empty()).then_some(p)
                })
                .or_else(|| template.and_then(|t| t.path.as_deref()));

            let (fill, stroke) = resolve_fill_stroke(node, template, true);
            let mut drew_anything = false;
            if let Some(path_str) = path_str {
                let space = Space {
                    origin,
                    size,
                    rect: elem_box,
                };
                let (commands, allow_fill, allow_stroke) = parse_vml_path(path_str, space);
                if !commands.is_empty() {
                    let f = fill.filter(|_| allow_fill);
                    let s = stroke.filter(|_| allow_stroke);
                    if f.is_some() || s.is_some() {
                        paths.push(VectorPath {
                            commands,
                            fill: f,
                            stroke: s,
                        });
                    }
                    drew_anything = true;
                }
            } else if child(node, "textbox").is_some() {
                if fill.is_some() || stroke.is_some() {
                    let Rect { x, y, w, h } = elem_box;
                    paths.push(VectorPath {
                        commands: vec![
                            PathCommand::MoveTo([x, y]),
                            PathCommand::LineTo([x + w, y]),
                            PathCommand::LineTo([x + w, y + h]),
                            PathCommand::LineTo([x, y + h]),
                            PathCommand::Close,
                        ],
                        fill,
                        stroke,
                    });
                }
                drew_anything = true;
            }
            if let Some(tb) = parse_textbox(node, elem_box, parse_para)? {
                textboxes.push(tb);
                drew_anything = true;
            }
            Ok(drew_anything)
        }
        _ => Ok(false),
    }
}

fn parse_anchor_ref(s: &str, default: AnchorRef) -> AnchorRef {
    match s.trim().to_ascii_lowercase().as_str() {
        "page" => AnchorRef::Page,
        "margin" | "column" | "text" | "left-margin-area" | "right-margin-area"
        | "top-margin-area" | "bottom-margin-area" => AnchorRef::Margin,
        "para" | "paragraph" | "line" | "char" => AnchorRef::Paragraph,
        _ => default,
    }
}

/// Try to parse a `<w:pict>` node into one or more vector [`Graphic`]s.
/// Returns `Ok(Some(graphics))` if all visual elements in `<w:pict>` were understood,
/// or `Ok(None)` if the `<w:pict>` holds no supported VML geometry.
pub(crate) fn parse_pict<'a>(
    pict: Node<'a, 'a>,
    types: &mut HashMap<String, Shapetype>,
    parse_para: &mut impl FnMut(Node<'a, 'a>) -> Result<Paragraph>,
) -> Result<Option<Vec<Graphic>>> {
    for c in pict.children().filter(|c| c.is_element()) {
        if tag(c) == "shapetype" {
            register_shapetype(c, types);
        }
    }
    let mut graphics = Vec::new();
    let mut saw_visual = false;
    let mut all_supported = true;

    for c in pict.children().filter(|c| c.is_element()) {
        let name = tag(c);
        if matches!(name, "shapetype" | "binData" | "control") {
            continue;
        }
        saw_visual = true;
        if !matches!(name, "group" | "line" | "shape" | "rect") {
            all_supported = false;
            continue;
        }
        let style = StyleMap::parse(attr(c, "style"));
        let wrap_el = child(c, "wrap");
        let is_absolute = style
            .get("position")
            .is_some_and(|v| v.eq_ignore_ascii_case("absolute"))
            || wrap_el.is_some();

        let (x, y, width, height) = if name == "line"
            && style.len_pt("width").is_none()
            && style.len_pt("height").is_none()
        {
            let from = parse_point_pair(attr(c, "from")).unwrap_or((0.0, 0.0, true));
            let to = parse_point_pair(attr(c, "to")).unwrap_or((100.0, 0.0, true));
            let min_x = from.0.min(to.0);
            let min_y = from.1.min(to.1);
            let w = (from.0 - to.0).abs().clamp(0.0, 2400.0);
            let h = (from.1 - to.1).abs().clamp(0.0, 2400.0);
            let ox =
                style.len_pt("left").unwrap_or(0.0) + style.len_pt("margin-left").unwrap_or(0.0);
            let oy = style.len_pt("top").unwrap_or(0.0) + style.len_pt("margin-top").unwrap_or(0.0);
            (ox + min_x, oy + min_y, w, h)
        } else {
            let ox =
                style.len_pt("left").unwrap_or(0.0) + style.len_pt("margin-left").unwrap_or(0.0);
            let oy = style.len_pt("top").unwrap_or(0.0) + style.len_pt("margin-top").unwrap_or(0.0);
            let w = style.len_pt("width").unwrap_or(0.0).clamp(0.0, 2400.0);
            let h = style.len_pt("height").unwrap_or(0.0).clamp(0.0, 2400.0);
            (ox, oy, w, h)
        };

        let placement = if is_absolute {
            let ref_x = wrap_el
                .map(|w| attr(w, "anchorx"))
                .filter(|s| !s.is_empty())
                .or_else(|| style.get("mso-position-horizontal-relative"))
                .map_or(AnchorRef::Margin, |s| {
                    parse_anchor_ref(s, AnchorRef::Margin)
                });
            let ref_y = wrap_el
                .map(|w| attr(w, "anchory"))
                .filter(|s| !s.is_empty())
                .or_else(|| style.get("mso-position-vertical-relative"))
                .map_or(AnchorRef::Paragraph, |s| {
                    parse_anchor_ref(s, AnchorRef::Paragraph)
                });
            let wrap = wrap_el
                .map(|w| attr(w, "type"))
                .filter(|s| s.eq_ignore_ascii_case("topAndBottom"))
                .map_or(WrapMode::None, |_| WrapMode::TopAndBottom);
            let wrap_top = style
                .len_pt("mso-wrap-distance-top")
                .unwrap_or(0.0)
                .clamp(0.0, 144.0);
            let wrap_bottom = style
                .len_pt("mso-wrap-distance-bottom")
                .unwrap_or(0.0)
                .clamp(0.0, 144.0);
            let behind = style
                .get("z-index")
                .and_then(|z| z.trim().parse::<i64>().ok())
                .is_some_and(|z| z < 0);
            GraphicPlacement::Anchored {
                x,
                y,
                ref_x,
                ref_y,
                wrap,
                wrap_top,
                wrap_bottom,
                behind,
            }
        } else {
            GraphicPlacement::Inline
        };

        let local_box = Rect {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
        };
        let mut paths = Vec::new();
        let mut textboxes = Vec::new();
        let supported = collect_element(
            c,
            None,
            local_box,
            0,
            types,
            &mut paths,
            &mut textboxes,
            parse_para,
        )?;
        if !supported {
            all_supported = false;
            continue;
        }
        graphics.push(Graphic {
            width,
            height,
            placement,
            paths,
            textboxes,
            placeholder: None,
        });
    }

    if saw_visual && all_supported && !graphics.is_empty() {
        Ok(Some(graphics))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vml_paths_with_omitted_zero_coords() {
        let space = Space {
            origin: [691.0, 334.0],
            size: [10884.0, 0.0],
            rect: Rect {
                x: 0.0,
                y: 0.0,
                w: 544.2,
                h: 0.1,
            },
        };
        let (cmds, fill, stroke) = parse_vml_path("m691,334r10884,e", space);
        assert!(fill && stroke);
        assert_eq!(
            cmds,
            [
                PathCommand::MoveTo([0.0, 0.0]),
                PathCommand::LineTo([544.2, 0.0]),
            ]
        );

        let box_space = Space {
            origin: [0.0, 0.0],
            size: [21600.0, 21600.0],
            rect: Rect {
                x: 0.0,
                y: 0.0,
                w: 20.0,
                h: 10.0,
            },
        };
        let (cmds, _, _) = parse_vml_path("m,l,21600r21600,l21600,xe", box_space);
        assert_eq!(
            cmds,
            [
                PathCommand::MoveTo([0.0, 0.0]),
                PathCommand::LineTo([0.0, 10.0]),
                PathCommand::LineTo([20.0, 10.0]),
                PathCommand::LineTo([20.0, 0.0]),
                PathCommand::Close,
            ]
        );
    }

    #[test]
    fn parses_numeric_and_named_dashstyles() {
        assert_eq!(parse_dashstyle("1 1", 0.5), [0.5, 0.5]);
        assert!(parse_dashstyle("solid", 1.0).is_empty());
        assert_eq!(parse_dashstyle("dash", 1.0), [4.0, 3.0]);
        assert_eq!(parse_dashstyle("2", 1.0), [2.0, 2.0]);
    }

    #[test]
    fn parses_vml_colors_and_lengths() {
        assert_eq!(parse_vml_color("#933634"), Some([0x93, 0x36, 0x34]));
        assert_eq!(parse_vml_color("#612322 [1605]"), Some([0x61, 0x23, 0x22]));
        assert_eq!(parse_vml_color("#f0a"), Some([0xff, 0x00, 0xaa]));
        assert_eq!(parse_vml_color("none"), None);
        assert_eq!(parse_css_length(".5pt"), Some(0.5));
        assert_eq!(parse_css_length("1.5pt"), Some(1.5));
        assert_eq!(parse_css_length("0"), Some(0.0));
    }
}
