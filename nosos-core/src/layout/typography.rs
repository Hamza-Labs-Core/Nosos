// SPDX-License-Identifier: MPL-2.0
//! Outline the whole shaped span in a common coordinate system. There is no
//! string splitting or reshaping in any of the effect or warp passes.
use super::*;
use crate::typography::{Emphasis, Warp};
use nosos_text::ttf_parser::{GlyphId, OutlineBuilder};
use PathCommand::*;

type Point = [f32; 2];
struct Outline<'a> {
    commands: &'a mut Vec<PathCommand>,
    pen: Point,
    scale: Point,
    lean: f32,
    last: Point,
}
impl Outline<'_> {
    fn at(&self, x: f32, y: f32) -> Point {
        [
            self.pen[0] + x * self.scale[0] + self.lean * y * self.scale[1],
            self.pen[1] - y * self.scale[1],
        ]
    }
}
impl OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.last = self.at(x, y);
        self.commands.push(MoveTo(self.last));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.last = self.at(x, y);
        self.commands.push(LineTo(self.last));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let q = self.at(a, b);
        let end = self.at(x, y);
        let third = |p: Point| [(p[0] + 2. * q[0]) / 3., (p[1] + 2. * q[1]) / 3.];
        self.commands
            .push(CubicTo(third(self.last), third(end), end));
        self.last = end;
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.last = self.at(x, y);
        self.commands
            .push(CubicTo(self.at(a, b), self.at(c, d), self.last));
    }
    fn close(&mut self) {
        self.commands.push(Close);
    }
}
pub(super) fn map(commands: &mut [PathCommand], transform: impl Fn(Point) -> Point) {
    for cmd in commands {
        match cmd {
            MoveTo(p) | LineTo(p) => *p = transform(*p),
            CubicTo(a, b, c) => {
                *a = transform(*a);
                *b = transform(*b);
                *c = transform(*c);
            }
            Close => {}
        }
    }
}
fn warp(commands: &mut [PathCommand], kind: Warp, x: f32, y: f32, width: f32, em: f32) {
    use std::f32::consts::{PI, TAU};
    map(commands, |[a, b]| {
        let t = (a - x) / width.max(1.);
        let arch = (PI * t).sin();
        match kind {
            Warp::Plain => [a, b],
            Warp::Arch => [a, b - em * 0.55 * arch],
            Warp::Wave => [a, b - em * 0.3 * (TAU * t).sin()],
            Warp::Inflate => [a, y + (b - y) * (1. + 0.55 * arch)],
            Warp::Slant => [a, b - em * 0.6 * t],
            Warp::Circle => {
                let angle = (t - 0.5) * TAU;
                let r = width / TAU + y - b;
                [
                    x + width * 0.5 + r * angle.sin(),
                    y - em * 0.5 - r * angle.cos(),
                ]
            }
        }
    });
}
fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| (f32::from(a[i]) * (1. - t) + f32::from(b[i]) * t).round() as u8)
}
fn path(
    items: &mut Vec<Item>,
    commands: Vec<PathCommand>,
    fill: Option<Color>,
    stroke: Option<(Color, f32)>,
) {
    if !commands.is_empty() {
        items.push(Item::Path {
            commands,
            fill,
            stroke: stroke.map(|(color, width)| StrokeStyle {
                color,
                width,
                dash: Vec::new(),
            }),
        });
    }
}
/// Clip a closed contour against one horizontal half plane. Winding is kept,
/// including counters, so both PDF and the canvas can use the same fill.
fn clip(points: &[Point], y: f32, above: bool) -> Vec<Point> {
    let mut output = Vec::new();
    if let Some(&last) = points.last() {
        let mut prev = last;
        for &p in points {
            let inside = |v: Point| (v[1] <= y) == above;
            if inside(p) != inside(prev) {
                output.push([
                    prev[0] + (p[0] - prev[0]) * (y - prev[1]) / (p[1] - prev[1]),
                    y,
                ]);
            }
            if inside(p) {
                output.push(p);
            }
            prev = p;
        }
    }
    output
}
fn gradient(items: &mut Vec<Item>, commands: &[PathCommand], [a, b]: [Color; 2]) {
    let mut contours = Vec::new();
    let mut contour = Vec::new();
    let mut top = f32::MAX;
    let mut bottom = f32::MIN;
    for &command in commands {
        match command {
            MoveTo(p) | LineTo(p) => contour.push(p),
            CubicTo(first, second, end) => {
                let start = contour.last().copied().unwrap_or(first);
                for i in 1..=6 {
                    let t = i as f32 / 6.;
                    let u = 1. - t;
                    contour.push(std::array::from_fn(|j| {
                        u * u * u * start[j]
                            + 3. * u * u * t * first[j]
                            + 3. * u * t * t * second[j]
                            + t * t * t * end[j]
                    }));
                }
            }
            Close => {
                for p in &contour {
                    top = top.min(p[1]);
                    bottom = bottom.max(p[1]);
                }
                contours.push(std::mem::take(&mut contour));
            }
        }
    }
    let step = (bottom - top) / 24.;
    for i in 0..24 {
        let y = top + i as f32 * step;
        let mut band = Vec::new();
        for points in &contours {
            let points = clip(&clip(points, y - 0.06, false), y + step + 0.06, true);
            if let Some((p, rest)) = points.split_first() {
                band.push(MoveTo(*p));
                band.extend(rest.iter().copied().map(LineTo));
                band.push(Close);
            }
        }
        path(items, band, Some(mix(a, b, i as f32 / 23.)), None);
    }
}
pub(super) fn paint(
    items: &mut Vec<Item>,
    group: &[Glyph],
    f: &Format,
    [x, y]: Point,
    width: f32,
    color: Color,
    room: &mut usize,
) -> Result<()> {
    let mut commands = Vec::new();
    for g in group {
        let face = g.font.try_face().ok_or("no fonts registered")?;
        let k = g.size * g.fit / face.units_per_em() as f32;
        let lean = if g.slant { nosos_text::SLANT } else { 0. };
        face.outline_glyph(
            GlyphId(g.id),
            &mut Outline {
                commands: &mut commands,
                pen: [x + g.x - g.y * lean, y + g.y],
                scale: [k * g.width_factor, k],
                lean,
                last: [0.; 2],
            },
        );
        let copies = f.effects.as_ref().map_or(1, |e| {
            1 + usize::from(e.shadow.is_some())
                + usize::from(e.reflection.is_some())
                + 5 * usize::from(e.glow.is_some())
                + 6 * usize::from(e.gradient.is_some())
        });
        if commands.len().saturating_mul(copies) > *room {
            return Err("layout limit");
        }
    }
    if commands.is_empty() {
        return Ok(());
    }
    let before = items.len();
    let size = group[0].size;
    if let Some(kind) = f.art {
        warp(&mut commands, kind, x + group[0].x, y, width, size);
    }
    let empty = crate::typography::Effects::default();
    let e = f.effects.as_deref().unwrap_or(&empty);
    if let Some((c, [dx, dy])) = e.shadow {
        let mut shadow = commands.clone();
        map(&mut shadow, |[a, b]| [a + dx, b + dy]);
        path(items, shadow, Some(c), None);
    }
    if let Some(d) = e.reflection {
        let mut reflection = commands.clone();
        map(&mut reflection, |[a, b]| {
            [a, y + size * 0.3 + d + (y - b) * 0.55]
        });
        path(items, reflection, Some(mix(color, [255; 3], 0.68)), None);
    }
    if let Some((c, r)) = e.glow {
        for i in (1..=5).rev() {
            let t = i as f32 / 5.;
            path(
                items,
                commands.clone(),
                None,
                Some((mix(c, [255; 3], t * 0.93), r * 2. * t)),
            );
        }
    }
    if let Some(colors) = e.gradient {
        gradient(items, &commands, colors);
        if e.outline.is_some() {
            path(items, commands, None, e.outline);
        }
    } else {
        path(items, commands, Some(color), e.outline);
    }
    let cost = items[before..]
        .iter()
        .map(|i| {
            if let Item::Path { commands, .. } = i {
                commands.len()
            } else {
                0
            }
        })
        .sum();
    *room = room.checked_sub(cost).ok_or("layout limit")?;
    Ok(())
}
pub(super) fn guides(
    items: &mut Vec<Item>,
    group: &[Glyph],
    f: &Format,
    [x, y]: Point,
    width: f32,
    color: Color,
) {
    let g = &group[0];
    let add = |items: &mut Vec<Item>, glyphs: Vec<Glyph>, origin| {
        items.push(Item::Glyphs {
            origin,
            glyphs,
            color,
            turn: crate::table::Turn::Horizontal,
        })
    };
    let shape = |text: &str, size| {
        nosos_text::measure(
            text,
            &[Span {
                range: 0..text.len(),
                style: Style {
                    font: g.font,
                    size,
                    ..Default::default()
                },
            }],
            Options::default(),
        )
    };
    if let Some(r) = &f.ruby {
        if let Ok(mut line) = shape(&r.text, r.size) {
            let free = width - line.width;
            let mut dx = free / 2.;
            match r.align.as_ref() {
                "left" => dx = 0.,
                "right" => dx = free,
                "distributeLetter" | "distributeSpace" if line.glyphs.len() > 1 && free > 0. => {
                    let space = r.align.as_ref() == "distributeSpace";
                    let gap = free / (line.glyphs.len() - usize::from(!space)) as f32;
                    dx = if space { gap / 2. } else { 0. };
                    for (i, letter) in line.glyphs.iter_mut().enumerate() {
                        letter.x += gap * i as f32;
                    }
                }
                _ => {}
            }
            add(items, line.glyphs, [x + g.x + dx, y - r.raise]);
        }
    }
    if let Some(kind) = f.emphasis {
        let sign = match kind {
            Emphasis::Dot | Emphasis::UnderDot => "•",
            Emphasis::Circle => "○",
            Emphasis::Comma => "、",
        };
        if let Ok(mut mark) = shape(sign, g.size * 0.45) {
            let dy = if kind == Emphasis::UnderDot {
                0.5
            } else {
                -0.88
            };
            for cluster in group.chunk_by(|a, b| a.byte == b.byte) {
                let advance = cluster.iter().map(|g| g.advance).sum::<f32>();
                if advance > 0. {
                    for glyph in &mut mark.glyphs {
                        glyph.byte = cluster[0].byte;
                    }
                    add(
                        items,
                        mark.glyphs.clone(),
                        [
                            x + cluster[0].x + (advance - mark.width) / 2.,
                            y + dy * g.size,
                        ],
                    );
                }
            }
        }
    }
}
pub(super) fn cjk(p: &Paragraph) -> bool {
    p.runs.iter().flat_map(|r|r.text.chars()).any(|c|matches!(c,'\u{3000}'..='\u{9fff}'|'\u{ac00}'..='\u{d7af}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}'))
}

/// Keep ideographs and phonetic guides upright while advancing on the
/// vertical axis. Non-CJK cells still use the ordinary quarter-turn path.
pub(super) fn upright(items: &mut Vec<Item>, at: usize, direction: crate::table::Turn) {
    let rotated = items.split_off(at);
    for item in rotated {
        if let Item::Glyphs {
            origin,
            glyphs,
            color,
            ..
        } = item
        {
            let sign = if direction == crate::table::Turn::Down {
                1.
            } else {
                -1.
            };
            for group in glyphs.chunk_by(|a, b| a.byte == b.byte) {
                let first = &group[0];
                let width = group.iter().map(|g| g.advance).sum::<f32>();
                let mut glyphs = group.to_vec();
                for g in &mut glyphs {
                    g.x -= first.x;
                }
                items.push(Item::Glyphs {
                    origin: [
                        origin[0] + sign * first.size * 0.35 - width / 2.,
                        origin[1] + sign * (first.x + width / 2.) + first.size * 0.35,
                    ],
                    glyphs,
                    color,
                    turn: crate::table::Turn::Horizontal,
                });
            }
        } else {
            items.push(item);
        }
    }
}
