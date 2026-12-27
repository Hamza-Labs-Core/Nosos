// SPDX-License-Identifier: MPL-2.0
//! MS-EMF, MS-WMF and MS-EMFPLUS. All offsets are relative to an already
//! sliced record. No record controls the next offset without a length check.
use base64::{engine::general_purpose::STANDARD, Engine};
use std::fmt::Write;
mod plus;

#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);
impl<'a> Bytes<'a> {
    fn sub(self, p: usize, len: usize) -> Option<Self> {
        Some(Self(self.0.get(p..)?.get(..len)?))
    }
    fn tail(self, p: usize) -> Option<Self> {
        Some(Self(self.0.get(p..)?))
    }
    fn word(self, p: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.sub(p, 2)?.0.try_into().ok()?))
    }
    fn short(self, p: usize) -> Option<f32> {
        Some(self.word(p)? as i16 as f32)
    }
    fn d(self, p: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.sub(p, 4)?.0.try_into().ok()?))
    }
    fn n(self, p: usize) -> Option<usize> {
        Some(self.d(p)? as usize)
    }
    fn i(self, p: usize) -> Option<f32> {
        coord(self.d(p)? as i32 as f32)
    }
    fn f(self, p: usize) -> Option<f32> {
        coord(f32::from_bits(self.d(p)?))
    }
    fn pair(self, p: usize) -> Option<Point> {
        Some([self.i(p)?, self.i(p + 4)?])
    }
    fn yx(self, p: usize) -> Option<Point> {
        Some([self.short(p + 2)?, self.short(p)?])
    }
    fn matrix(self, p: usize) -> Option<Matrix> {
        Some([
            self.f(p)?,
            self.f(p + 4)?,
            self.f(p + 8)?,
            self.f(p + 12)?,
            self.f(p + 16)?,
            self.f(p + 20)?,
        ])
    }
    fn string(self, p: usize, n: usize, wide: bool, arabic: bool) -> Option<String> {
        if n > 8192 {
            return None;
        }
        if wide {
            Some(String::from_utf16_lossy(
                &self
                    .sub(p, 2 * n)?
                    .0
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes(*b))
                    .collect::<Vec<_>>(),
            ))
        } else {
            Some(self.sub(p, n)?.0.iter().map(|&b| ansi(b, arabic)).collect())
        }
    }
}
fn coord(v: f32) -> Option<f32> {
    (v.abs() <= 1e7).then_some(v)
}
fn ansi(b: u8, arabic: bool) -> char {
    if arabic && b >= 128 {
        return ARABIC[(b - 128) as usize];
    }
    if (128..160).contains(&b) {
        return WEST[(b - 128) as usize];
    }
    char::from(b)
}
type Point = [f32; 2];
type Matrix = [f32; 6];
const UNIT: Matrix = [1., 0., 0., 1., 0., 0.];
fn mul([a, b, c, d, e, f]: Matrix, [g, h, i, j, k, l]: Matrix) -> Matrix {
    [
        a * g + c * h,
        b * g + d * h,
        a * i + c * j,
        b * i + d * j,
        a * k + c * l + e,
        b * k + d * l + f,
    ]
}
fn color(v: u32) -> String {
    format!("#{:02x}{:02x}{:02x}", v & 255, v >> 8 & 255, v >> 16 & 255)
}
#[derive(Clone)]
enum Object {
    Pen(String),
    Brush(String),
    Font(f32, bool, bool),
}
fn pen(style: u32, w: f32, c: String) -> Object {
    let width = w.abs().max(1.);
    let dash = match style & 15 {
        1 => "4 2",
        2 => "1 2",
        3 => "4 2 1 2",
        4 => "4 2 1 2 1 2",
        _ => "none",
    };
    Object::Pen(if style & 15 == 5 {
        "stroke='none'".into()
    } else {
        format!(
            "stroke='{c}' stroke-width='{width}' stroke-dasharray='{dash}' stroke-linejoin='round'"
        )
    })
}
fn brush(style: u32, c: u32) -> Object {
    Object::Brush(if style == 1 { "none".into() } else { color(c) })
}
#[derive(Clone)]
struct Dc {
    origin: Point,
    window: Point,
    viewport: Point,
    offset: Point,
    mode: u32,
    world: Matrix,
    clockwise: bool,
    at: Point,
    stroke: String,
    fill: String,
    rule: &'static str,
    clip: String,
    text: String,
    size: f32,
    arabic: bool,
    bold: bool,
    align: u32,
}
impl Dc {
    fn transform(&self) -> Option<String> {
        let mut sx = self.viewport[0] / self.window[0];
        let mut sy = self.viewport[1] / self.window[1];
        if self.mode == 7 {
            let s = sx.abs().min(sy.abs());
            sx = s.copysign(sx);
            sy = s.copysign(sy)
        }
        let m = mul(
            [
                sx,
                0.,
                0.,
                sy,
                self.offset[0] - sx * self.origin[0],
                self.offset[1] - sy * self.origin[1],
            ],
            self.world,
        );
        for v in m {
            coord(v)?;
        }
        let [a, b, c, d, e, f] = m;
        Some(format!("matrix({a} {b} {c} {d} {e} {f})"))
    }
    fn select(&mut self, obj: &Object) {
        match obj {
            Object::Pen(v) => self.stroke.clone_from(v),
            Object::Brush(v) => self.fill.clone_from(v),
            Object::Font(size, arabic, bold) => {
                self.size = size.abs().clamp(1., 4096.);
                self.arabic = *arabic;
                self.bold = *bold;
            }
        }
    }
}
struct Scene {
    dc: Dc,
    stack: Vec<Dc>,
    objects: Vec<Option<Object>>,
    out: String,
    path: Option<String>,
    clips: usize,
    pixels: u64,
}
impl Scene {
    fn new() -> Self {
        Self {
            dc: Dc {
                origin: [0.; 2],
                window: [1.; 2],
                viewport: [1.; 2],
                offset: [0.; 2],
                mode: 1,
                world: UNIT,
                clockwise: false,
                at: [0.; 2],
                stroke: "stroke='black'".into(),
                fill: "white".into(),
                rule: "evenodd",
                clip: String::new(),
                text: "black".into(),
                size: 12.,
                arabic: false,
                bold: false,
                align: 0,
            },
            stack: vec![],
            objects: vec![None; 1024],
            out: String::new(),
            path: None,
            clips: 0,
            pixels: 4_194_304,
        }
    }
    fn save(&mut self) -> Option<()> {
        if self.stack.len() >= 32 {
            return None;
        }
        self.stack.push(self.dc.clone());
        Some(())
    }
    fn restore(&mut self, level: i32) -> Option<()> {
        let idx = if level < 0 {
            self.stack
                .len()
                .checked_sub(level.unsigned_abs() as usize)?
        } else {
            (level as usize).checked_sub(1)?
        };
        self.dc = self.stack.get(idx)?.clone();
        self.stack.truncate(idx);
        Some(())
    }
    fn select(&mut self, id: u32) -> Option<()> {
        if id & 0x80000000 != 0 {
            let stock = match id & 0xffff {
                0 => brush(0, 0xffffff),
                1 => brush(0, 0xc0c0c0),
                2 => brush(0, 0x808080),
                3 => brush(0, 0x404040),
                4 => brush(0, 0),
                5 => brush(1, 0),
                6 => pen(0, 1., "white".into()),
                7 => pen(0, 1., "black".into()),
                8 => pen(5, 1., String::new()),
                _ => return Some(()),
            };
            self.dc.select(&stock)
        } else if let Some(obj) = self.objects.get(id as usize)?.as_ref() {
            self.dc.select(obj)
        }
        Some(())
    }
    fn emit(&mut self, body: &str) -> Option<()> {
        let t = self.dc.transform()?;
        if self.dc.clip.is_empty() {
            write!(self.out, "<g transform='{t}'>{body}</g>").ok()?
        } else {
            write!(
                self.out,
                "<g clip-path='url(#{})'><g transform='{t}'>{body}</g></g>",
                self.dc.clip
            )
            .ok()?
        }
        (self.out.len() <= 8 << 20).then_some(())
    }
    fn clip(&mut self, path: &str) -> Option<()> {
        self.clips += 1;
        if self.clips > 128 {
            return None;
        }
        let name = format!("c{}", self.clips);
        write!(
            self.out,
            "<defs><clipPath id='{name}'><path transform='{}' d='{path}'/></clipPath></defs>",
            self.dc.transform()?
        )
        .ok()?;
        if self.out.len() > 8 << 20 {
            return None;
        }
        self.dc.clip = name;
        Some(())
    }
    fn draw(&mut self, path: &str, fill: bool, stroke: bool) -> Option<()> {
        if let Some(p) = &mut self.path {
            p.push_str(path);
            return (p.len() < 512 * 1024).then_some(());
        }
        let ink = if fill { self.dc.fill.as_str() } else { "none" };
        let line = if stroke {
            self.dc.stroke.as_str()
        } else {
            "stroke='none'"
        };
        self.emit(&format!(
            "<path d='{path}' fill='{ink}' fill-rule='{}' {line}/>",
            self.dc.rule
        ))
    }
    fn line(&mut self, [x, y]: Point, draw: bool) -> Option<()> {
        let [a, b] = self.dc.at;
        self.dc.at = [x, y];
        if let Some(path) = &mut self.path {
            if draw && path.is_empty() {
                write!(path, "M{a} {b}").ok()?
            }
            write!(path, "{}{x} {y}", if draw { "L" } else { "M" }).ok()?;
        } else if draw {
            self.draw(&format!("M{a} {b}L{x} {y}"), false, true)?
        }
        Some(())
    }
    fn words(&mut self, [x, y]: Point, s: &str) -> Option<()> {
        let s = s
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let anchor = match self.dc.align & 6 {
            6 => "middle",
            2 => "end",
            _ => "start",
        };
        let size = self.dc.size;
        let y = match self.dc.align & 24 {
            24 => y,
            8 => y - size * 0.2,
            _ => y + size * 0.8,
        };
        let weight = if self.dc.bold { 700 } else { 400 };
        self.emit(&format!("<text x='{x}' y='{y}' font-size='{size}' font-weight='{weight}' text-anchor='{anchor}' fill='{}'>{s}</text>",self.dc.text))
    }
    fn image(&mut self, data: &[u8], [x, y]: Point, [w, h]: Point) -> Option<()> {
        let map = crate::decode(data, &mut self.pixels).ok()?;
        self.bitmap(&map, [x, y], [w, h])
    }
    fn bitmap(&mut self, map: &tiny_skia::Pixmap, [x, y]: Point, [w, h]: Point) -> Option<()> {
        let png = STANDARD.encode(map.encode_png().ok()?);
        self.emit(&format!("<image x='{x}' y='{y}' width='{w}' height='{h}' preserveAspectRatio='none' xlink:href='data:image/png;base64,{png}'/>"))
    }
    fn dib(&mut self, info: Bytes<'_>, bits: Bytes<'_>, at: Point, size: Point) -> Option<()> {
        let len = 14 + info.0.len() + bits.0.len();
        if len > 8 << 20 {
            return None;
        }
        let mut bmp = Vec::with_capacity(len);
        bmp.extend(b"BM");
        bmp.extend((len as u32).to_le_bytes());
        bmp.extend([0; 4]);
        bmp.extend(((14 + info.0.len()) as u32).to_le_bytes());
        bmp.extend(info.0);
        bmp.extend(bits.0);
        self.image(&bmp, at, size)
    }
}
fn rect([x, y]: Point, [a, b]: Point) -> String {
    format!("M{x} {y}H{a}V{b}H{x}Z")
}
fn ellipse([x, y]: Point, [a, b]: Point) -> String {
    let rx = (a - x).abs() / 2.;
    let ry = (b - y).abs() / 2.;
    let cy = (y + b) / 2.;
    format!("M{x} {cy}A{rx} {ry} 0 1 0 {a} {cy}A{rx} {ry} 0 1 0 {x} {cy}Z")
}
fn arc_path(lo: Point, hi: Point, start: Point, end: Point, kind: u32, clockwise: bool) -> String {
    let cx = (lo[0] + hi[0]) / 2.;
    let cy = (lo[1] + hi[1]) / 2.;
    let rx = ((hi[0] - lo[0]) / 2.).abs().max(0.001);
    let ry = ((hi[1] - lo[1]) / 2.).abs().max(0.001);
    let angle = |[x, y]: Point| ((y - cy) / ry).atan2((x - cx) / rx);
    let a = angle(start);
    let b = angle(end);
    let delta = (if clockwise { b - a } else { a - b }).rem_euclid(std::f32::consts::TAU);
    let large = u8::from(delta > std::f32::consts::PI);
    let mut path = format!(
        "M{} {}A{rx} {ry} 0 {large} {} {} {}",
        cx + rx * a.cos(),
        cy + ry * a.sin(),
        u8::from(clockwise),
        cx + rx * b.cos(),
        cy + ry * b.sin()
    );
    if kind == 47 {
        write!(path, "L{cx} {cy}").unwrap()
    }
    if matches!(kind, 46 | 47) {
        path.push('Z')
    }
    path
}

fn polygon(s: &mut Scene, r: Bytes<'_>, kind: u32, small: bool, wmf: bool) -> Option<()> {
    let count = if wmf {
        usize::from(r.word(0)?)
    } else {
        r.n(24)?
    };
    let stride = if small { 4 } else { 8 };
    if count == 0 || count > 16384 {
        return None;
    }
    let data = r.sub(if wmf { 2 } else { 28 }, stride * count)?;
    let mut path = String::new();
    let to = matches!(kind, 5 | 6);
    let bezier = matches!(kind, 2 | 5);
    if to && s.path.as_ref().is_none_or(String::is_empty) {
        write!(path, "M{} {}", s.dc.at[0], s.dc.at[1]).ok()?;
    }
    for i in 0..count {
        let p = i * stride;
        let [x, y] = if small {
            [data.short(p)?, data.short(p + 2)?]
        } else {
            data.pair(p)?
        };
        let cmd = if i == 0 && !to {
            "M"
        } else if bezier {
            if i % 3 == usize::from(!to) {
                "C"
            } else {
                " "
            }
        } else {
            "L"
        };
        write!(path, "{cmd}{x} {y}").ok()?;
        if to {
            s.dc.at = [x, y]
        }
    }
    if kind == 3 {
        path.push('Z')
    }
    s.draw(&path, kind == 3, true)
}
// PolyPolygon and PolyPolyline keep the subpaths together for the fill rule.
fn multi(s: &mut Scene, r: Bytes<'_>, small: bool, wmf: bool, fill: bool) -> Option<()> {
    let (n, start, step) = if wmf {
        (usize::from(r.word(0)?), 2, 2)
    } else {
        (r.n(24)?, 32, 4)
    };
    if n > 1024 {
        return None;
    }
    let mut pos = start + n * step;
    let mut path = String::new();
    let mut budget = 16384usize;
    for i in 0..n {
        let off = start + i * step;
        let count = if wmf {
            usize::from(r.word(off)?)
        } else {
            r.n(off)?
        };
        budget = budget.checked_sub(count)?;
        for j in 0..count {
            let [x, y] = if small {
                [r.short(pos)?, r.short(pos + 2)?]
            } else {
                r.pair(pos)?
            };
            pos += if small { 4 } else { 8 };
            write!(path, "{}{x} {y}", if j == 0 { "M" } else { "L" }).ok()?;
        }
        if fill {
            path.push('Z')
        }
    }
    s.draw(&path, fill, true)
}
fn gradient(s: &mut Scene, r: Bytes<'_>) -> Option<()> {
    let count = r.n(24)?;
    let pairs = r.n(28)?;
    let mode = r.d(32)?;
    if count > 16384 || pairs > 1024 || mode > 1 {
        return None;
    }
    let vertices = r.sub(36, count * 16)?;
    let vertex = |i: usize| -> Option<(Point, String)> {
        if i >= count {
            return None;
        }
        let p = i * 16;
        Some((
            vertices.pair(p)?,
            format!(
                "#{:02x}{:02x}{:02x}",
                vertices.word(p + 8)? >> 8,
                vertices.word(p + 10)? >> 8,
                vertices.word(p + 12)? >> 8
            ),
        ))
    };
    for i in 0..pairs {
        let p = 36 + count * 16 + i * 8;
        let (a, c) = vertex(r.n(p)?)?;
        let (b, d) = vertex(r.n(p + 4)?)?;
        let id = s.out.len();
        let axis = if mode == 0 {
            "x2='100%' y2='0%'"
        } else {
            "x2='0%' y2='100%'"
        };
        write!(s.out,"<defs><linearGradient id='g{id}' {axis}><stop stop-color='{c}'/><stop offset='1' stop-color='{d}'/></linearGradient></defs>").ok()?;
        s.emit(&format!("<path d='{}' fill='url(#g{id})'/>", rect(a, b)))?;
    }
    Some(())
}
fn emf(s: &mut Scene, r: Bytes<'_>, k: u32) -> Option<()> {
    match k {
        7 | 8 | 90 | 91 => multi(s, r, k >= 90, false, matches!(k, 8 | 91))?,
        118 => gradient(s, r)?,
        2..=6 => polygon(s, r, k, false, false)?,
        85..=89 => polygon(s, r, k - 83, true, false)?,
        9 => s.dc.window = r.pair(8)?,
        10 => s.dc.origin = r.pair(8)?,
        11 => s.dc.viewport = r.pair(8)?,
        12 => s.dc.offset = r.pair(8)?,
        17 => s.dc.mode = r.d(8)?,
        19 => s.dc.rule = if r.d(8)? == 2 { "nonzero" } else { "evenodd" },
        22 => s.dc.align = r.d(8)?,
        24 => s.dc.text = color(r.d(8)?),
        27 | 54 => s.line(r.pair(8)?, k == 54)?,
        30 => s.clip(&rect(r.pair(8)?, r.pair(16)?))?,
        31 | 32 => {
            let dst = if k == 31 {
                &mut s.dc.viewport
            } else {
                &mut s.dc.window
            };
            dst[0] *= r.i(8)? / r.i(12)?;
            dst[1] *= r.i(16)? / r.i(20)?;
        }
        33 => s.save()?,
        34 => s.restore(r.d(8)? as i32)?,
        35 => s.dc.world = r.matrix(8)?,
        36 => {
            let m = r.matrix(8)?;
            s.dc.world = match r.d(32)? {
                1 => UNIT,
                2 => mul(s.dc.world, m),
                3 => mul(m, s.dc.world),
                4 => m,
                _ => return None,
            }
        }
        37 => s.select(r.d(8)?)?,
        38 | 39 | 82 | 95 => {
            let obj = match k {
                38 => pen(r.d(12)?, r.i(16)?, color(r.d(24)?)),
                39 => brush(r.d(12)?, r.d(16)?),
                82 => Object::Font(r.i(12)?, *r.0.get(35)? == 178, r.i(28)? >= 600.),
                _ => pen(r.d(28)?, r.i(32)?, color(r.d(40)?)),
            };
            *s.objects.get_mut(r.n(8)?)? = Some(obj)
        }
        40 => *s.objects.get_mut(r.n(8)?)? = None,
        42 => s.draw(&ellipse(r.pair(8)?, r.pair(16)?), true, true)?,
        43 | 44 => s.draw(&rect(r.pair(8)?, r.pair(16)?), true, true)?,
        45..=47 | 55 => s.draw(
            &arc_path(
                r.pair(8)?,
                r.pair(16)?,
                r.pair(24)?,
                r.pair(32)?,
                k,
                s.dc.clockwise,
            ),
            matches!(k, 46 | 47),
            true,
        )?,
        57 => s.dc.clockwise = r.d(8)? == 2,
        59 => s.path = Some(String::new()),
        61 => s.path.as_mut()?.push('Z'),
        62..=64 => {
            let path = s.path.take()?;
            s.draw(&path, k != 64, k != 62)?
        }
        67 => {
            let path = s.path.take()?;
            s.clip(&path)?
        }
        68 => s.path = None,
        75 if r.d(8)? == 0 => s.dc.clip.clear(),
        76 | 77 | 80 | 81 | 114 | 116 => {
            let p = if matches!(k, 80 | 81) { 48 } else { 84 };
            if r.n(p + 4)? != 0 {
                let info = r.sub(r.n(p)?, r.n(p + 4)?)?;
                let bits = r.sub(r.n(p + 8)?, r.n(p + 12)?)?;
                let size = match k {
                    81 => r.pair(72)?,
                    80 => r.pair(40)?,
                    _ => r.pair(32)?,
                };
                s.dib(info, bits, r.pair(24)?, size)?
            }
        }
        83 | 84 if r.d(52)? & 16 == 0 => {
            let text = r.string(r.n(48)?, r.n(44)?, k == 84, s.dc.arabic)?;
            s.words(r.pair(36)?, &text)?
        }
        _ => {}
    }
    Some(())
}
fn wmf(s: &mut Scene, r: Bytes<'_>, k: u32) -> Option<()> {
    let p = r.tail(6)?;
    match k {
        0x538 => multi(s, p, true, true, true)?,
        0x103 => s.dc.mode = u32::from(p.word(0)?),
        0x106 => {
            s.dc.rule = if p.word(0)? == 2 {
                "nonzero"
            } else {
                "evenodd"
            }
        }
        0x209 => s.dc.text = color(p.d(0)?),
        0x12e => s.dc.align = u32::from(p.word(0)?),
        0x20b => s.dc.origin = p.yx(0)?,
        0x20c => s.dc.window = p.yx(0)?,
        0x20d => s.dc.offset = p.yx(0)?,
        0x20e => s.dc.viewport = p.yx(0)?,
        0x214 | 0x213 => s.line(p.yx(0)?, k == 0x213)?,
        0x41b | 0x61c => {
            let o = usize::from(k == 0x61c) * 4;
            s.draw(&rect(p.yx(o + 4)?, p.yx(o)?), true, true)?
        }
        0x418 => s.draw(&ellipse(p.yx(4)?, p.yx(0)?), true, true)?,
        0x416 => s.clip(&rect(p.yx(4)?, p.yx(0)?))?,
        0x817 | 0x81a | 0x830 => {
            let kind = match k {
                0x81a => 47,
                0x830 => 46,
                _ => 45,
            };
            s.draw(
                &arc_path(p.yx(12)?, p.yx(8)?, p.yx(4)?, p.yx(0)?, kind, false),
                kind != 45,
                true,
            )?
        }
        0x324 | 0x325 => polygon(s, p, if k == 0x324 { 3 } else { 4 }, true, true)?,
        0x1e => s.save()?,
        0x127 => s.restore(i32::from(p.word(0)? as i16))?,
        0x12d => {
            let id = u32::from(p.word(0)?);
            s.select(if id & 0x8000 != 0 {
                0x80000000 | (id & 0x7fff)
            } else {
                id
            })?
        }
        0x1f0 => *s.objects.get_mut(usize::from(p.word(0)?))? = None,
        0x2fa | 0x2fb | 0x2fc | 0x6ff | 0x1f9 | 0x142 | 0xf7 => {
            let obj = match k {
                0x2fa => pen(u32::from(p.word(0)?), p.short(2)?, color(p.d(6)?)),
                0x2fb => Object::Font(p.short(0)?, *p.0.get(13)? == 178, p.short(8)? >= 600.),
                0x2fc => brush(u32::from(p.word(0)?), p.d(2)?),
                _ => brush(1, 0),
            };
            *s.objects.iter_mut().find(|x| x.is_none())? = Some(obj)
        }
        0x521 => {
            let n = usize::from(p.word(0)?);
            s.words(
                p.yx(2 + n.next_multiple_of(2))?,
                &p.string(2, n, false, s.dc.arabic)?,
            )?
        }
        0xa32 => {
            let off = if p.word(6)? & 6 != 0 { 16 } else { 8 };
            s.words(
                p.yx(0)?,
                &p.string(off, usize::from(p.word(4)?), false, s.dc.arabic)?,
            )?
        }
        0xf43 | 0xb41 | 0x940 => {
            let off = match k {
                0xf43 => 22,
                0xb41 => 20,
                _ => 16,
            };
            let dib = p.tail(off)?;
            let hdr = dib.n(0)?;
            if !(40..=124).contains(&hdr) {
                return None;
            }
            let colors = match dib.n(32)? {
                0 if dib.word(14)? <= 8 => 1usize << dib.word(14)?,
                v => v,
            };
            if colors > 256 {
                return None;
            }
            let split = hdr + 4 * colors + if hdr == 40 && dib.d(16)? == 3 { 12 } else { 0 };
            s.dib(
                dib.sub(0, split)?,
                dib.tail(split)?,
                p.yx(off - 4)?,
                p.yx(off - 8)?,
            )?
        }
        _ => {}
    }
    Some(())
}
pub(super) fn read(data: &[u8]) -> Option<String> {
    let b = Bytes(data);
    let enhanced = data.get(40..44) == Some(b" EMF");
    let placeable = b.d(0)? == 0x9ac6cdd7;
    let mut scene = Scene::new();
    let mut plus = plus::Plus::new();
    let (mut pos, end, mut bounds) = if enhanced {
        if b.d(0)? != 1 || b.n(4)? < 88 {
            return None;
        }
        (b.n(4)?, b.n(48)?, Some((b.pair(8)?, b.pair(16)?)))
    } else {
        let h = if placeable { 22 } else { 0 };
        if !matches!(b.word(h)?, 1 | 2) || b.word(h + 2)? != 9 {
            return None;
        }
        let bounds = if placeable {
            Some(([b.short(6)?, b.short(8)?], [b.short(10)?, b.short(12)?]))
        } else {
            None
        };
        (h + 18, h.checked_add(b.n(h + 6)?.checked_mul(2)?)?, bounds)
    };
    let file = b.sub(0, end)?;
    for _ in 0..16384 {
        let tail = file.tail(pos)?;
        let (k, len) = if enhanced {
            (tail.d(0)?, tail.n(4)?)
        } else {
            (u32::from(tail.word(4)?), tail.n(0)?.checked_mul(2)?)
        };
        if len < if enhanced { 8 } else { 6 } || (enhanced && !len.is_multiple_of(4)) {
            return None;
        }
        let r = tail.sub(0, len)?;
        pos += len;
        if k == if enhanced { 14 } else { 0 } {
            let out = if plus.complete() {
                plus.scene.out
            } else {
                scene.out
            };
            if out.is_empty() {
                return None;
            }
            let ([x, y], [a, b]) = bounds?;
            let w = a - x;
            let h = b - y;
            if w <= 0. || h <= 0. {
                return None;
            }
            return Some(format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' viewBox='{x} {y} {w} {h}'>{out}</svg>"));
        }
        if enhanced {
            if k == 70 {
                let comment = r.sub(12, r.n(8)?)?;
                if comment.0.starts_with(b"EMF+") {
                    plus.records(comment.tail(4)?)?
                }
            } else {
                emf(&mut scene, r, k)?
            }
        } else {
            wmf(&mut scene, r, k)?;
            if k == 0x20c && bounds.is_none() {
                let [w, h] = scene.dc.window;
                bounds = Some(([0., 0.], [w.abs(), h.abs()]));
            }
        }
        if matches!((enhanced, k), (false, 0x20c) | (true, 9)) && scene.dc.viewport == [1.; 2] {
            let ([x, y], [a, b]) = bounds?;
            scene.dc.viewport = [a - x, b - y];
            if !enhanced {
                scene.dc.offset = [x, y]
            }
        }
    }
    None
}

const ARABIC: [char; 128] = [
    '\u{20ac}', '\u{67e}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{679}', '\u{2039}', '\u{152}', '\u{686}', '\u{698}', '\u{688}',
    '\u{6af}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{6a9}', '\u{2122}', '\u{691}', '\u{203a}', '\u{153}', '\u{200c}', '\u{200d}', '\u{6ba}',
    '\u{a0}', '\u{60c}', '\u{a2}', '\u{a3}', '\u{a4}', '\u{a5}', '\u{a6}', '\u{a7}', '\u{a8}',
    '\u{a9}', '\u{6be}', '\u{ab}', '\u{ac}', '\u{ad}', '\u{ae}', '\u{af}', '\u{b0}', '\u{b1}',
    '\u{b2}', '\u{b3}', '\u{b4}', '\u{b5}', '\u{b6}', '\u{b7}', '\u{b8}', '\u{b9}', '\u{61b}',
    '\u{bb}', '\u{bc}', '\u{bd}', '\u{be}', '\u{61f}', '\u{6c1}', '\u{621}', '\u{622}', '\u{623}',
    '\u{624}', '\u{625}', '\u{626}', '\u{627}', '\u{628}', '\u{629}', '\u{62a}', '\u{62b}',
    '\u{62c}', '\u{62d}', '\u{62e}', '\u{62f}', '\u{630}', '\u{631}', '\u{632}', '\u{633}',
    '\u{634}', '\u{635}', '\u{636}', '\u{d7}', '\u{637}', '\u{638}', '\u{639}', '\u{63a}',
    '\u{640}', '\u{641}', '\u{642}', '\u{643}', '\u{e0}', '\u{644}', '\u{e2}', '\u{645}',
    '\u{646}', '\u{647}', '\u{648}', '\u{e7}', '\u{e8}', '\u{e9}', '\u{ea}', '\u{eb}', '\u{649}',
    '\u{64a}', '\u{ee}', '\u{ef}', '\u{64b}', '\u{64c}', '\u{64d}', '\u{64e}', '\u{f4}', '\u{64f}',
    '\u{650}', '\u{f7}', '\u{651}', '\u{f9}', '\u{652}', '\u{fb}', '\u{fc}', '\u{200e}',
    '\u{200f}', '\u{6d2}',
];

const WEST: [char; 32] = [
    '\u{20ac}', '\u{fffd}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{fffd}', '\u{17d}', '\u{fffd}',
    '\u{fffd}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{fffd}', '\u{17e}', '\u{178}',
];
