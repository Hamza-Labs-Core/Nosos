// SPDX-License-Identifier: MPL-2.0
//! Decorations precede all stories and never enter selection or search.
use super::*;
use nosos_text::ttf_parser::{GlyphId, OutlineBuilder};
use PathCommand::*;

struct Outline {
    commands: Vec<PathCommand>,
    center: [f32; 2],
    offset: [f32; 2],
    scale: f32,
    last: [f32; 2],
}
impl Outline {
    fn point(&self, x: f32, y: f32) -> [f32; 2] {
        let x = self.offset[0] + x * self.scale;
        let y = self.offset[1] - y * self.scale;
        let k = std::f32::consts::FRAC_1_SQRT_2;
        [self.center[0] + (x + y) * k, self.center[1] + (y - x) * k]
    }
}
impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.last = self.point(x, y);
        self.commands.push(MoveTo(self.last))
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.last = self.point(x, y);
        self.commands.push(LineTo(self.last))
    }
    fn quad_to(&mut self, x: f32, y: f32, u: f32, v: f32) {
        let q = self.point(x, y);
        let control = |p: [f32; 2]| [(p[0] + 2. * q[0]) / 3., (p[1] + 2. * q[1]) / 3.];
        let end = self.point(u, v);
        self.commands
            .push(CubicTo(control(self.last), control(end), end));
        self.last = end;
    }
    fn curve_to(&mut self, x: f32, y: f32, u: f32, v: f32, a: f32, b: f32) {
        self.last = self.point(a, b);
        self.commands
            .push(CubicTo(self.point(x, y), self.point(u, v), self.last))
    }
    fn close(&mut self) {
        self.commands.push(Close)
    }
}

pub(super) fn paint(d: &PageDesign, s: &Section, items: &mut Vec<Item>) -> Result<()> {
    let (w, h) = (s.width, s.height);
    if let Some(c) = d.paper {
        items.push(Item::Rect(Rect { x: 0., y: 0., w, h }, c))
    }
    if let Some(c) = d.border {
        let m = 18f32.min(w.min(h) / 4.);
        for x in [m, w - m] {
            items.push(Item::Line([x, m], [x, h - m], c))
        }
        for y in [m, h - m] {
            items.push(Item::Line([m, y], [w - m, y], c))
        }
    }
    match &d.watermark {
        None => (),
        Some(Watermark::Picture(data)) => {
            let side = w.min(h) * 0.6;
            items.push(Item::Image(
                Rect {
                    x: (w - side) / 2.,
                    y: (h - side) / 2.,
                    w: side,
                    h: side,
                },
                Some(data.clone()),
            ))
        }
        Some(Watermark::Text(text)) if !text.is_empty() && text.len() <= 512 => {
            let spans = [Span {
                range: 0..text.len(),
                style: Style {
                    size: 48.,
                    ..Default::default()
                },
            }];
            let line = nosos_text::measure(
                text,
                &spans,
                Options {
                    width: 32000.,
                    ..Default::default()
                },
            )
            .map_err(|_| "layout limit")?;
            let fit = (w.min(h) / line.width.max(1.)).min(2.);
            let mut path = Outline {
                commands: vec![],
                center: [w / 2., h / 2.],
                offset: [0.; 2],
                scale: 1.,
                last: [0.; 2],
            };
            for g in line.glyphs {
                let face = g.font.try_face().ok_or("no fonts registered")?;
                path.scale = g.size * g.fit * fit / face.units_per_em() as f32;
                path.offset = [(g.x - line.width / 2.) * fit, (g.y + 16.) * fit];
                face.outline_glyph(GlyphId(g.id), &mut path);
                if path.commands.len() > 32000 {
                    return Err("layout limit");
                }
            }
            items.push(Item::Path {
                commands: path.commands,
                fill: Some([210; 3]),
                stroke: None,
            })
        }
        _ => (),
    }
    Ok(())
}
