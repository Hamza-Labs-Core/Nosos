// SPDX-License-Identifier: MPL-2.0
//! A math box has an axis (the height of a fraction bar) measured from its top.
//! Source order is also speech order, even when placement runs right to left.
use crate::{Color, Format, Item};
use nosos_text::{Glyph, Options, Span, Style};
use roxmltree::Node;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Equation {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) axis: f32,
    glyphs: Vec<Glyph>,
    rules: Vec<([f32; 2], [f32; 2])>,
    words: [String; 2],
    pub(crate) odf: Option<String>,
    pub(crate) input: Option<(String, bool, bool)>,
}

impl Equation {
    pub fn speech(&self, arabic: bool) -> &str {
        self.words[usize::from(arabic)].trim()
    }
    pub(crate) fn cost(&self) -> usize {
        self.glyphs.len() + self.rules.len()
    }
    pub(crate) fn read(n: Node<'_, '_>, f: &Format, odf: Option<String>) -> Option<Self> {
        if n.range().len() > 32768
            || n.descendants()
                .take(2049)
                .any(|d| d.ancestors().take(64).count() >= 64)
            || n.descendants().take(2049).count() > 2048
        {
            return None;
        }
        let rtl = match n.attribute("dir") {
            Some("rtl") => true,
            Some("ltr") => false,
            _ => {
                f.rtl
                    || f.bidi == Some(true)
                    || n.descendants()
                        .any(|a| a.has_tag_name("rtl") && !matches!(val(a), "0" | "false" | "off"))
            }
        };
        let ctx = Context {
            rtl,
            eastern: f.eastern,
            em: f.size.unwrap_or(12.).clamp(4., 96.),
        };
        let mut b = ctx.build(n);
        if b.width <= 0. || b.cost() == 0 {
            return None;
        }
        if odf.is_none() && matches!(n.tag_name().name(), "oMath" | "oMathPara") {
            b.input = Some((
                crate::scholar::math::linear(n),
                rtl,
                n.has_tag_name("oMathPara"),
            ));
        }
        b.odf = odf;
        b.words[0].insert_str(0, "Equation ");
        b.words[1].insert_str(0, "معادلة ");
        Some(b)
    }
    pub(crate) fn draw(&self, items: &mut Vec<Item>, x: f32, axis: f32, k: f32, color: Color) {
        let y = axis - self.axis * k;
        let point = |[u, v]: [f32; 2]| [x + u * k, y + v * k];
        for &(a, b) in &self.rules {
            items.push(Item::Line(point(a), point(b), color));
        }
        let mut glyphs = self.glyphs.clone();
        for g in &mut glyphs {
            g.x *= k;
            g.y *= k;
            g.size *= k;
            g.advance *= k;
        }
        items.push(Item::Glyphs {
            turn: Default::default(),
            origin: [x, y],
            glyphs,
            color,
        });
    }
    fn say(&mut self, en: &str, ar: &str) {
        for (s, w) in self.words.iter_mut().zip([en, ar]) {
            if !w.is_empty() {
                s.push_str(w);
                s.push(' ');
            }
        }
    }
    fn put(&mut self, mut b: Self, x: f32, y: f32) {
        for g in &mut b.glyphs {
            g.x += x;
            g.y += y;
        }
        for (a, z) in &mut b.rules {
            for p in [a, z] {
                p[0] += x;
                p[1] += y;
            }
        }
        self.glyphs.append(&mut b.glyphs);
        self.rules.append(&mut b.rules);
        for (dst, src) in self.words.iter_mut().zip(b.words) {
            dst.push_str(&src);
        }
    }
    fn sized(width: f32, height: f32, axis: f32) -> Self {
        Self {
            width,
            height,
            axis,
            ..Self::default()
        }
    }
}

fn val<'a>(n: Node<'a, '_>) -> &'a str {
    n.attributes()
        .find(|a| a.name() == "val")
        .map_or("", |a| a.value())
}
#[derive(Clone, Copy)]
struct Context {
    rtl: bool,
    eastern: bool,
    em: f32,
}
impl Context {
    fn small(self) -> Self {
        Self {
            em: (self.em * 0.72).max(3.),
            ..self
        }
    }
    fn atom(self, s: &str) -> Equation {
        let mut b = Equation::default();
        if s.is_empty() {
            return b;
        }
        let span = Span {
            range: 0..s.len(),
            style: Style {
                size: self.em,
                rtl: self.rtl,
                ..Style::default()
            },
        };
        if let Ok(line) = nosos_text::measure(
            s,
            &[span],
            Options {
                width: 1e6,
                rtl: Some(self.rtl),
                eastern_digits: self.eastern,
                ..Options::default()
            },
        ) {
            b.width = line.width;
            b.height = self.em * 1.2;
            b.axis = b.height / 2.;
            b.glyphs = line.glyphs;
            for g in &mut b.glyphs {
                g.y += b.axis + self.em * 0.25;
                g.byte = 0;
                g.span = None;
            }
        }
        for ch in s.chars() {
            let mut buf = [0; 4];
            let t = ch.encode_utf8(&mut buf);
            let (en, ar) = match ch {
                '∑' | 'Σ' => ("sum", "مجموع"),
                '∫' => ("integral", "تكامل"),
                '+' => ("plus", "زائد"),
                '-' | '−' => ("minus", "ناقص"),
                '=' => ("equals", "يساوي"),
                '×' | '*' => ("times", "ضرب"),
                '(' | '[' | '{' => ("open bracket", "فتح قوس"),
                ')' | ']' | '}' => ("close bracket", "إغلاق قوس"),
                _ => {
                    for w in &mut b.words {
                        w.push_str(t);
                    }
                    continue;
                }
            };
            for w in &mut b.words {
                if !w.is_empty() && !w.ends_with(' ') {
                    w.push(' ');
                }
            }
            b.say(en, ar);
        }
        for w in &mut b.words {
            if !w.ends_with(' ') {
                w.push(' ');
            }
        }
        b
    }
    fn row(self, parts: Vec<Equation>) -> Equation {
        let axis = parts.iter().map(|b| b.axis).fold(0., f32::max);
        let below = parts.iter().map(|b| b.height - b.axis).fold(0., f32::max);
        let width = parts.iter().map(|b| b.width).sum();
        let mut out = Equation::sized(width, axis + below, axis);
        let mut x = 0.;
        for b in parts {
            let left = if self.rtl { width - x - b.width } else { x };
            x += b.width;
            let y = axis - b.axis;
            out.put(b, left, y);
        }
        out
    }
    fn build(self, n: Node<'_, '_>) -> Equation {
        let tag = n.tag_name().name();
        let em = self.em;
        let children: Vec<_> = n
            .children()
            .filter(|c| {
                c.is_element()
                    && !c.tag_name().name().ends_with("Pr")
                    && !matches!(c.tag_name().name(), "annotation" | "annotation-xml")
            })
            .collect();
        let get = |i: usize, ctx: Self| {
            children
                .get(i)
                .map_or_else(Equation::default, |&c| ctx.build(c))
        };
        let prop = |key: &str, default: &str| {
            n.children()
                .filter(|p| p.tag_name().name().ends_with("Pr"))
                .flat_map(|p| p.children())
                .find(|p| p.has_tag_name(key))
                .map_or_else(|| default.to_owned(), |p| val(p).to_owned())
        };
        match tag {
            "t" | "mi" | "mn" | "mo" | "mtext" | "ms" => self.atom(n.text().unwrap_or("")),
            "f" | "mfrac" => {
                let a = get(0, self);
                let b = get(1, self);
                let w = a.width.max(b.width) + em * 0.4;
                let axis = a.height + em * 0.12;
                let mut out = Equation::sized(w, axis + b.height + em * 0.12, axis);
                out.say("fraction", "كسر");
                let x = (w - a.width) / 2.;
                out.put(a, x, 0.);
                out.say("over", "على");
                let x = (w - b.width) / 2.;
                out.put(b, x, axis + em * 0.12);
                out.say("end fraction", "نهاية الكسر");
                out.rules.push(([0., axis], [w, axis]));
                out
            }
            "rad" | "msqrt" | "mroot" => {
                let (degree, body) = match tag {
                    "rad" if children.len() > 1 => (get(0, self.small()), get(1, self)),
                    "mroot" => (get(1, self.small()), get(0, self)),
                    _ => (
                        Equation::default(),
                        self.row(children.iter().map(|&c| self.build(c)).collect()),
                    ),
                };
                let lead = degree.width.max(em * 0.7);
                let w = lead + body.width + em * 0.15;
                let top = em * 0.2 + degree.height * 0.5;
                let h = body.height + top;
                let mut out = Equation::sized(w, h, body.axis + top);
                if degree.width > 0. {
                    out.say("root of degree", "جذر رتبته");
                    let x = if self.rtl { w - degree.width } else { 0. };
                    out.put(degree, x, 0.);
                    out.say("of", "للعدد");
                } else {
                    out.say("square root of", "الجذر التربيعي للعدد");
                }
                out.put(body, if self.rtl { 0. } else { lead }, top);
                let x = |u| if self.rtl { w - u } else { u };
                let points = [
                    [x(lead - 0.7 * em), h * 0.62],
                    [x(lead - 0.5 * em), h * 0.57],
                    [x(lead - 0.32 * em), h - 0.1 * em],
                    [x(lead - 0.08 * em), top - 0.1 * em],
                    [x(w), top - 0.1 * em],
                ];
                for pair in points.windows(2) {
                    out.rules.push((pair[0], pair[1]));
                }
                out.say("end root", "نهاية الجذر");
                out
            }
            "sSup" | "sSub" | "sSubSup" | "msup" | "msub" | "msubsup" | "munder" | "mover"
            | "munderover" | "nary" => {
                let nary = tag == "nary";
                let base = if nary {
                    Self {
                        em: em * 1.6,
                        ..self
                    }
                    .atom(&prop("chr", "∫"))
                } else {
                    get(0, self)
                };
                let both = matches!(tag, "sSubSup" | "msubsup" | "munderover" | "nary");
                let mut low = Equation::default();
                let mut high = Equation::default();
                if both || matches!(tag, "sSub" | "msub" | "munder") {
                    low = get(usize::from(!nary), self.small());
                }
                if both || matches!(tag, "sSup" | "msup" | "mover") {
                    high = get(if both && !nary { 2 } else { 1 }, self.small());
                }
                let limits = nary || matches!(tag, "munder" | "mover" | "munderover");
                let side = low.width.max(high.width);
                let w = if limits {
                    base.width.max(side)
                } else {
                    base.width + side
                };
                let shift = if limits { 0. } else { em * 0.38 };
                let top = (high.height - shift).max(0.);
                let bottom = top + base.height;
                let mut out =
                    Equation::sized(w, bottom + (low.height - shift).max(0.), top + base.axis);
                let bx = if limits {
                    (w - base.width) / 2.
                } else if self.rtl {
                    side
                } else {
                    0.
                };
                out.put(base, bx, top);
                let left = |v| {
                    if limits {
                        (w - v) / 2.
                    } else if self.rtl {
                        0.
                    } else {
                        w - side
                    }
                };
                if low.width > 0. {
                    if limits {
                        out.say("from", "من")
                    } else {
                        out.say("subscript", "مؤشر سفلي")
                    }
                    let x = left(low.width);
                    out.put(low, x, bottom - shift);
                }
                if high.width > 0. {
                    if limits {
                        out.say("to", "إلى")
                    } else {
                        out.say("to the power of", "أس")
                    }
                    let x = left(high.width);
                    out.put(high, x, 0.);
                }
                if nary {
                    out.say("of", "لـ");
                    self.row(vec![out, get(2, self)])
                } else {
                    out
                }
            }
            "d" | "mfenced" => {
                let open = n
                    .attribute("open")
                    .map(str::to_owned)
                    .unwrap_or_else(|| prop("begChr", "("));
                let close = n
                    .attribute("close")
                    .map(str::to_owned)
                    .unwrap_or_else(|| prop("endChr", ")"));
                let body = self.row(children.iter().map(|&c| self.build(c)).collect());
                let large = Self {
                    em: body.height.max(em).min(200.),
                    ..self
                };
                self.row(vec![large.atom(&open), body, large.atom(&close)])
            }
            "m" | "mtable" | "eqArr" => {
                let rows: Vec<Vec<_>> = children
                    .iter()
                    .map(|r| {
                        if tag == "eqArr" {
                            vec![self.build(*r)]
                        } else {
                            r.children()
                                .filter(|c| {
                                    c.is_element() && matches!(c.tag_name().name(), "e" | "mtd")
                                })
                                .map(|c| self.build(c))
                                .collect()
                        }
                    })
                    .collect();
                let mut widths = vec![0f32; rows.iter().map(Vec::len).max().unwrap_or(0)];
                for row in &rows {
                    for (w, b) in widths.iter_mut().zip(row) {
                        *w = w.max(b.width + em * 0.6);
                    }
                }
                let mut out = Equation::sized(widths.iter().sum(), 0., 0.);
                out.say("matrix", "مصفوفة");
                for row in rows {
                    out.say("row", "صف");
                    let mut x = 0.;
                    let axis = row.iter().map(|b| b.axis).fold(0., f32::max);
                    let below = row.iter().map(|b| b.height - b.axis).fold(0., f32::max);
                    for (w, b) in widths.iter().zip(row) {
                        let center = if self.rtl {
                            out.width - x - w / 2.
                        } else {
                            x + w / 2.
                        };
                        let left = center - b.width / 2.;
                        let y = out.height + axis - b.axis;
                        out.put(b, left, y);
                        x += w;
                    }
                    out.height += axis + below + em * 0.15;
                }
                out.axis = out.height / 2.;
                out.say("end matrix", "نهاية المصفوفة");
                out
            }
            "semantics" => get(0, self),
            "mrow"
                if children.len() >= 3
                    && children[0].has_tag_name("mo")
                    && matches!(children[0].text(), Some("(" | "[" | "{"))
                    && matches!(children[children.len() - 1].text(), Some(")" | "]" | "}")) =>
            {
                let last = children.len() - 1;
                let body = self.row(children[1..last].iter().map(|&c| self.build(c)).collect());
                let large = Self {
                    em: body.height.max(em).min(200.),
                    ..self
                };
                self.row(vec![get(0, large), body, get(last, large)])
            }
            _ => self.row(children.iter().map(|&c| self.build(c)).collect()),
        }
    }
}

#[cfg(all(test, feature = "bundled-fonts"))]
mod tests {
    use super::*;
    fn read(xml: &str, eastern: bool) -> Equation {
        let tree = roxmltree::Document::parse(xml).unwrap();
        Equation::read(
            tree.root_element(),
            &Format {
                eastern,
                ..Format::default()
            },
            None,
        )
        .unwrap()
    }
    #[test]
    fn nested_fraction_root_and_power() {
        let b = read(
            concat!(
                "<math><mfrac><msqrt><mn>4</mn></msqrt>",
                "<msup><mi>x</mi><mn>2</mn></msup></mfrac></math>"
            ),
            false,
        );
        assert_eq!(b.rules.len(), 5);
        assert!(b.glyphs[0].y < b.axis);
        assert!(b.glyphs[2].y < b.glyphs[1].y);
        assert!(b
            .speech(false)
            .contains("square root of 4 end root over x to the power of 2"));
        assert!(b.speech(true).contains("الجذر التربيعي"));
    }
    #[test]
    fn rtl_reverses_columns_but_keeps_speech_order() {
        let b = read(
            r#"<math dir="rtl"><mfenced><mtable><mtr><mtd><mn>1</mn></mtd><mtd><mn>2</mn></mtd></mtr><mtr><mtd><mn>3</mn></mtd></mtr></mtable></mfenced></math>"#,
            true,
        );
        assert!(b.glyphs[1].x > b.glyphs[2].x);
        assert!(b.glyphs[3].y > b.glyphs[1].y);
        assert!(b.speech(true).contains("صف 1 2 صف 3"));
        assert!(b.speech(false).contains("open bracket matrix"));
        assert_eq!(b.glyphs[1].id, read("<mn>١</mn>", false).glyphs[0].id);
    }
    #[test]
    fn omml_operators_keep_limits_and_operand() {
        for (op, word) in [("∑", "sum"), ("∫", "integral")] {
            let b = read(
                &format!(
                    r#"<oMath><nary><naryPr><chr val="{op}"/></naryPr><sub><r><t>0</t></r></sub><sup><r><t>n</t></r></sup><e><r><t>x</t></r></e></nary></oMath>"#
                ),
                false,
            );
            assert!(b
                .speech(false)
                .contains(&format!("{word} from 0 to n of x")));
            assert!(b.glyphs[1].y > b.glyphs[2].y);
        }
    }
    #[test]
    fn alternatives_are_not_read_twice() {
        let b = read(
            "<math><semantics><mi>x</mi><annotation>other</annotation></semantics></math>",
            false,
        );
        assert_eq!(b.speech(false), "Equation x");
    }
}
