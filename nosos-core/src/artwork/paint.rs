// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};

const COLORS: [Color; 6] = [
    [33, 100, 174],
    [14, 143, 121],
    [210, 103, 41],
    [115, 78, 167],
    [191, 59, 95],
    [58, 135, 157],
];
fn line(color: Color, width: f32) -> StrokeStyle {
    StrokeStyle {
        color,
        width,
        dash: vec![],
    }
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Graphic {
    fn path(
        &mut self,
        points: impl IntoIterator<Item = [f32; 2]>,
        fill: Option<Color>,
        stroke: Option<StrokeStyle>,
    ) {
        let mut points = points.into_iter();
        let Some(first) = points.next() else { return };
        let mut commands = vec![PathCommand::MoveTo(first)];
        commands.extend(points.map(PathCommand::LineTo));
        if fill.is_some() {
            commands.push(PathCommand::Close)
        }
        self.paths.push(VectorPath {
            commands,
            fill,
            stroke,
        })
    }
    fn block(&mut self, r: Rect, color: Color) {
        let Rect { x, y, w, h } = r;
        self.path(
            [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
            Some(color),
            None,
        )
    }
    fn label(&mut self, r: Rect, text: &str, rtl: bool, size: f32) {
        if text.is_empty() {
            return;
        }
        let format = Format {
            size: Some(size),
            bidi: Some(rtl),
            align: "center".into(),
            color: Some([28, 39, 59]),
            ..Default::default()
        };
        let paragraphs = text
            .split('\n')
            .take(128)
            .map(|t| Paragraph {
                format: format.clone(),
                runs: vec![Run {
                    text: t.into(),
                    format: format.clone(),
                    picture: None,
                }],
            })
            .collect();
        self.textboxes.push(GraphicTextBox {
            rect: r,
            paragraphs,
        })
    }
    fn shape(&mut self, r: Rect, shape: &Shape) {
        let Rect { x, y, w, h } = r;
        let geom = &*shape.style.geometry;
        let points = match geom {
            "line" => vec![[0., 0.], [1., 1.]],
            "rightArrow" | "leftArrow" => vec![
                [0., 0.28],
                [0.63, 0.28],
                [0.63, 0.],
                [1., 0.5],
                [0.63, 1.],
                [0.63, 0.72],
                [0., 0.72],
                [0., 0.28],
            ],
            "wedgeRectCallout" => vec![
                [0., 0.],
                [1., 0.],
                [1., 0.8],
                [0.45, 0.8],
                [0.15, 1.],
                [0.23, 0.8],
                [0., 0.8],
                [0., 0.],
            ],
            "star5" => (0..=10)
                .map(|i| {
                    let a = i as f32 * TAU / 10. - FRAC_PI_2;
                    let radius = if i % 2 == 0 { 0.5 } else { 0.21 };
                    [0.5 + radius * a.cos(), 0.5 + radius * a.sin()]
                })
                .collect(),
            "ribbon" => vec![
                [0., 0.2],
                [0.14, 0.2],
                [0.14, 0.],
                [0.86, 0.],
                [0.86, 0.2],
                [1., 0.2],
                [0.92, 0.6],
                [1., 1.],
                [0.86, 1.],
                [0.86, 0.8],
                [0.14, 0.8],
                [0.14, 1.],
                [0., 1.],
                [0.08, 0.6],
                [0., 0.2],
            ],
            "roundRect" => (0..=36)
                .map(|i| {
                    let corner = i % 36 / 9;
                    let a = (corner as f32 + (i % 9) as f32 / 8.) * FRAC_PI_2;
                    let [cx, cy] = [[0.9, 0.9], [0.1, 0.9], [0.1, 0.1], [0.9, 0.1]][corner];
                    [cx + 0.1 * a.cos(), cy + 0.1 * a.sin()]
                })
                .collect(),
            _ => shape.style.outline(),
        };
        self.path(
            points.into_iter().map(|[u, v]| {
                [
                    x + w * if geom == "leftArrow" { 1. - u } else { u },
                    y + h * v,
                ]
            }),
            shape.style.fill,
            shape.style.stroke.clone(),
        );
        let size = (h * 0.34).clamp(6., 12.);
        let top = if geom == "textBox" {
            4.
        } else {
            (h * 0.45 - size * 0.6).max(0.)
        };
        self.label(
            rect(x + 4., y + top, w - 8., h - top),
            &shape.text,
            shape.rtl,
            size,
        );
    }
    fn chart(&mut self, c: &Chart) {
        let (w, h) = (self.width, self.height);
        let (n, m) = (c.categories.len(), c.series.len());
        if n == 0 || m == 0 {
            return;
        }
        let color = |i: usize| COLORS[i % COLORS.len()];
        let at = |i: usize, len: usize| if c.rtl { len - 1 - i } else { i };
        let (left, top, pw, ph) = (
            if c.rtl { 4. } else { w * 0.16 },
            6.,
            w * 0.8,
            (h - 45.).max(1.),
        );
        let legend = if c.kind == "pie" { n } else { m };
        let cell = w / legend as f32;
        let mut entry = |i: usize, name: &str| {
            let x = cell * at(i, legend) as f32;
            self.block(
                rect(x + if c.rtl { cell - 9. } else { 1. }, h - 15., 7., 7.),
                color(i),
            );
            self.label(
                rect(x + if c.rtl { 0. } else { 10. }, h - 18., cell - 11., 18.),
                name,
                c.rtl,
                9.,
            );
        };
        if c.kind == "pie" {
            for (i, name) in c.categories.iter().enumerate() {
                entry(i, name);
            }
        } else {
            for (i, (name, _)) in c.series.iter().enumerate() {
                entry(i, name);
            }
        }
        if c.kind == "pie" {
            let sum: f32 = c.series[0].1.iter().map(|v| v.abs()).sum();
            if sum == 0. {
                return;
            }
            let center = [w / 2., (h - 21.) / 2.];
            let radius = center[0].min(center[1]) * 0.94;
            let mut start = -FRAC_PI_2;
            for (i, v) in c.series[0].1.iter().enumerate() {
                let sweep = v.abs() / sum * TAU * if c.rtl { -1. } else { 1. };
                let arc = (0..=48).map(|k| {
                    let a = start + sweep * k as f32 / 48.;
                    [center[0] + radius * a.cos(), center[1] + radius * a.sin()]
                });
                self.path(std::iter::once(center).chain(arc), Some(color(i)), None);
                start += sweep;
            }
            return;
        }
        let (mut min, mut max) = (0_f32, 0_f32);
        for v in c.series.iter().flat_map(|(_, vs)| vs) {
            min = min.min(*v);
            max = max.max(*v);
        }
        if max == min {
            max += 1.
        }
        let unit = |v: f32| (v - min) / (max - min);
        let horiz = c.kind == "bar";
        let value = |v: f32| {
            if horiz {
                left + pw * if c.rtl { 1. - unit(v) } else { unit(v) }
            } else {
                top + ph * (1. - unit(v))
            }
        };
        let zero = value(0.);
        let axis = if c.rtl { left + pw + 1. } else { 0. };
        for k in 0..=4 {
            let v = min + (max - min) * k as f32 / 4.;
            let pos = value(v);
            let (rule, label) = if horiz {
                (
                    rect(pos, top, 0.6, ph),
                    rect(pos - 14., top + ph + 1., 28., 14.),
                )
            } else {
                (
                    rect(left, pos, pw, 0.6),
                    rect(axis, pos - 5., w * 0.15, 13.),
                )
            };
            self.block(rule, [203, 212, 222]);
            let mut tick = format!("{v:.1}");
            if c.rtl {
                tick = tick
                    .chars()
                    .map(|ch| match ch {
                        '0'..='9' => {
                            char::from_u32('٠' as u32 + ch as u32 - '0' as u32).unwrap_or(ch)
                        }
                        '.' => '٫',
                        _ => ch,
                    })
                    .collect();
            }
            self.label(label, &tick, c.rtl, 8.);
        }
        let band = if horiz { ph } else { pw } / n as f32;
        let size = band * 0.8 / m as f32;
        for (j, (_, vs)) in c.series.iter().enumerate().rev() {
            let mut points = vec![];
            for (i, v) in vs.iter().take(n).enumerate() {
                let x = left + band * at(i, n) as f32;
                let y = top + band * i as f32;
                if j == 0 {
                    let label = if horiz {
                        rect(axis, y + band / 2. - 5., w * 0.15, 14.)
                    } else {
                        rect(x, top + ph + 1., band, 14.)
                    };
                    self.label(label, &c.categories[i], c.rtl, 8.);
                }
                let z = value(*v);
                let offset = band * 0.1 + size * j as f32;
                match c.kind.as_str() {
                    "bar" => self.block(
                        rect(z.min(zero), y + offset, (z - zero).abs(), size),
                        color(j),
                    ),
                    "column" => self.block(
                        rect(x + offset, z.min(zero), size, (z - zero).abs()),
                        color(j),
                    ),
                    _ => points.push([x + band / 2., z]),
                }
            }
            if !points.is_empty() {
                let area = c.kind == "area";
                if area {
                    points.push([points[points.len() - 1][0], zero]);
                    points.push([points[0][0], zero]);
                } else {
                    for &[x, y] in &points {
                        self.block(rect(x - 1.5, y - 1.5, 3., 3.), color(j))
                    }
                }
                self.path(
                    points,
                    area.then(|| color(j).map(|n| n / 2 + 120)),
                    Some(line(color(j), 1.6)),
                )
            }
        }
    }
}
impl Artwork {
    pub(crate) fn graphic(&self, w: f32, h: f32) -> Graphic {
        let mut g = Graphic {
            width: w,
            height: h,
            paths: vec![],
            textboxes: vec![],
            placement: GraphicPlacement::Inline,
            placeholder: None,
            text_offset: 0,
            source_id: 0,
            preserve_on_text_edit: false,
        };
        match self {
            Self::Shape(shape) => g.shape(rect(0., 0., w, h), shape),
            Self::Chart(chart) => g.chart(chart),
            Self::Diagram(d) => {
                for &(a, b) in &d.connectors {
                    let (Some((parent, _)), Some((child, _))) = (d.nodes.get(a), d.nodes.get(b))
                    else {
                        continue;
                    };
                    let (x, y) = ((parent.x + parent.w / 2.) * w, (parent.y + parent.h) * h);
                    let (end, base) = ((child.x + child.w / 2.) * w, child.y * h);
                    let mid = (y + base) / 2.;
                    g.path(
                        [[x, y], [x, mid], [end, mid], [end, base]],
                        None,
                        Some(line([73, 103, 142], 1.2)),
                    );
                }
                for (r, shape) in &d.nodes {
                    g.shape(rect(r.x * w, r.y * h, r.w * w, r.h * h), shape)
                }
            }
            Self::Ink(strokes) => {
                for s in strokes {
                    let color = if s.highlighter {
                        s.color.map(|n| n / 2 + 127)
                    } else {
                        s.color
                    };
                    g.path(s.points.iter().copied(), None, Some(line(color, s.width)));
                }
            }
        }
        g
    }
}
