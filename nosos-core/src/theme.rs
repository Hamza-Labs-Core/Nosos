// SPDX-License-Identifier: MPL-2.0
//! The fonts and colours a DOCX file takes from its theme, and the shading and
//! borders that use them. A document keeps the names it had: what is resolved
//! here is only what is drawn.
use crate::{Border, BorderStyle, Color};
use std::{fmt::Write, sync::Arc};
type Node<'a> = roxmltree::Node<'a, 'a>;

/// What a piece of formatting said in the file beside the value drawn for it.
/// Each entry holds only while the format still has that value: a font or a
/// colour chosen since then is saved as chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeNames {
    /// By script (`ascii`, `hAnsi`, `cs`): the font, and its name in the theme.
    pub(crate) fonts: [Option<(Arc<str>, Arc<str>)>; 3],
    /// The text colour, and the attributes it came from.
    pub(crate) color: Option<(Color, Arc<str>)>,
    /// The shading of the text, and the attributes it came from.
    pub(crate) shade: Option<(Color, Arc<str>)>,
}
impl ThemeNames {
    pub(crate) fn font(&self, script: usize, name: &str) -> Option<&str> {
        self.fonts[script]
            .as_ref()
            .filter(|(font, _)| **font == *name)
            .map(|(_, theme)| &**theme)
    }
}
/// The attributes of `now`, when they were written for the colour `want`.
pub(crate) fn written(now: Option<&(Color, Arc<str>)>, want: Color) -> Option<&str> {
    now.filter(|(color, _)| *color == want).map(|(_, a)| &**a)
}

/// A colour the theme of a file offers for text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeColor {
    /// The colour it is now.
    pub color: Color,
    /// Its name, such as `accent1`.
    pub name: &'static str,
    /// How much lighter it is than the colour of that name, in percent, or
    /// darker below 0.
    pub lighter: i8,
}
impl ThemeColor {
    /// The attributes of a `w:color` that names it.
    pub(crate) fn attributes(&self) -> Arc<str> {
        let [r, g, b] = self.color;
        let mut out = format!(
            " w:val=\"{r:02X}{g:02X}{b:02X}\" w:themeColor=\"{}\"",
            self.name
        );
        let part = self.part();
        let _ = match self.lighter {
            0 => Ok(()),
            1.. => write!(out, " w:themeTint=\"{part:02X}\""),
            _ => write!(out, " w:themeShade=\"{part:02X}\""),
        };
        out.into()
    }
    /// What is left of the colour, of 255.
    fn part(&self) -> u8 {
        let left = 100 - u32::from(self.lighter.unsigned_abs());
        ((left * 255 + 50) / 100) as u8
    }
}

const SLOTS: [&str; 12] = [
    "dark1",
    "light1",
    "dark2",
    "light2",
    "accent1",
    "accent2",
    "accent3",
    "accent4",
    "accent5",
    "accent6",
    "hyperlink",
    "followedHyperlink",
];
/// The same colours by their names in the theme part.
const PART: [&str; 12] = [
    "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];
/// The names text uses, by the settings attribute that says which slot each is.
const MAPPED: [(&str, &str, usize); 12] = [
    ("background1", "bg1", 1),
    ("text1", "t1", 0),
    ("background2", "bg2", 3),
    ("text2", "t2", 2),
    ("accent1", "accent1", 4),
    ("accent2", "accent2", 5),
    ("accent3", "accent3", 6),
    ("accent4", "accent4", 7),
    ("accent5", "accent5", 8),
    ("accent6", "accent6", 9),
    ("hyperlink", "hyperlink", 10),
    ("followedHyperlink", "followedHyperlink", 11),
];

#[derive(Debug, Default)]
pub(crate) struct Theme {
    /// Headings, then body text: the Latin font and the complex script one.
    fonts: [[Arc<str>; 2]; 2],
    colors: [Option<Color>; 12],
    /// The slot each entry of [`MAPPED`] stands for.
    map: [usize; 12],
    present: bool,
}

fn tag(n: Node<'_>) -> &str {
    n.tag_name().name()
}
fn child<'a>(n: Node<'a>, k: &str) -> Option<Node<'a>> {
    n.children().find(|c| tag(*c) == k)
}
fn attr<'a>(n: Node<'a>, k: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name() == k && a.value().len() <= 128)
        .map_or("", |a| a.value())
}
fn hex(s: &str) -> Option<Color> {
    let v = Some(s)
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u32::from_str_radix(s, 16).ok())?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

impl Theme {
    /// `part` is the root of the theme part, `settings` of the settings.
    pub(crate) fn read(part: Node<'_>, settings: Option<Node<'_>>) -> Self {
        let mut theme = Self {
            map: MAPPED.map(|(_, _, slot)| slot),
            ..Self::default()
        };
        let Some(elements) = child(part, "themeElements") else {
            return theme;
        };
        theme.present = true;
        if let Some(scheme) = child(elements, "clrScheme") {
            for (slot, name) in theme.colors.iter_mut().zip(PART) {
                *slot = child(scheme, name)
                    .and_then(|c| c.children().find(|c| c.is_element()))
                    .and_then(|c| match tag(c) {
                        "srgbClr" => hex(attr(c, "val")),
                        "sysClr" => hex(attr(c, "lastClr")).or(match attr(c, "val") {
                            "windowText" => Some([0; 3]),
                            "window" => Some([255; 3]),
                            _ => None,
                        }),
                        _ => None,
                    })
            }
        }
        // Without a mapping the names stand for themselves.
        if let Some(mapping) = settings.and_then(|s| child(s, "clrSchemeMapping")) {
            for (slot, (_, name, _)) in theme.map.iter_mut().zip(MAPPED) {
                if let Some(i) = SLOTS.iter().position(|s| *s == attr(mapping, name)) {
                    *slot = i
                }
            }
        }
        let language = settings
            .and_then(|s| child(s, "themeFontLang"))
            .map_or("", |l| attr(l, "bidi"));
        let script = script(language);
        if let Some(scheme) = child(elements, "fontScheme") {
            for (fonts, name) in theme.fonts.iter_mut().zip(["majorFont", "minorFont"]) {
                let Some(set) = child(scheme, name) else {
                    continue;
                };
                let face = |k: &str| child(set, k).map_or("", |f| attr(f, "typeface"));
                fonts[0] = face("latin").into();
                // Word takes the entry of the script before the general one.
                fonts[1] = set
                    .children()
                    .find(|f| tag(*f) == "font" && attr(*f, "script") == script)
                    .map(|f| attr(f, "typeface"))
                    .filter(|f| !f.is_empty())
                    .or_else(|| Some(face("cs")).filter(|f| !f.is_empty()))
                    .unwrap_or("Times New Roman")
                    .into()
            }
        }
        theme
    }
    /// The font a name such as `minorHAnsi` stands for.
    fn font(&self, name: &str) -> Option<&Arc<str>> {
        let (major, kind) = match name.strip_prefix("major") {
            Some(kind) => (0, kind),
            None => (1, name.strip_prefix("minor")?),
        };
        let script = match kind {
            "Ascii" | "HAnsi" => 0,
            "Bidi" => 1,
            _ => return None,
        };
        Some(&self.fonts[major][script]).filter(|f| !f.is_empty())
    }
    /// The font `w:rFonts` gives a script, and its name in the theme when it
    /// came from there. A theme font goes before a named one, as in Word.
    pub(crate) fn font_of<'n>(
        &self,
        fonts: Node<'n>,
        key: &str,
        theme_key: &str,
    ) -> Option<(Arc<str>, Option<&'n str>)> {
        let name = attr(fonts, theme_key);
        if let Some(font) = self.font(name) {
            return Some((font.clone(), Some(name)));
        }
        let font = attr(fonts, key);
        (!font.is_empty()).then(|| (font.into(), None))
    }
    fn slot(&self, name: &str) -> Option<Color> {
        let i = match SLOTS[..4].iter().position(|s| *s == name) {
            Some(i) => i,
            None => self.map[MAPPED.iter().position(|(n, ..)| *n == name)?],
        };
        self.colors[i]
    }
    /// The colours to choose from: those of the theme, then the lighter and the
    /// darker ones Word offers of each, a row at a time.
    pub(crate) fn choices(&self) -> Vec<ThemeColor> {
        let named: Option<Vec<ThemeColor>> = MAPPED[..10]
            .iter()
            .map(|&(name, ..)| {
                Some(ThemeColor {
                    color: self.slot(name)?,
                    name,
                    lighter: 0,
                })
            })
            .collect();
        let Some(named) = named.filter(|_| self.present) else {
            return vec![];
        };
        let mut all = named.clone();
        for row in 0..5 {
            all.extend(named.iter().map(|base| {
                let (max, min) = base
                    .color
                    .iter()
                    .fold((0, 255), |(max, min), &c| (c.max(max), c.min(min)));
                let light = (u32::from(max) + u32::from(min)) * 100 / 510;
                let steps: [i8; 5] = match light {
                    0 => [50, 35, 25, 15, 5],
                    1..20 => [90, 75, 50, 25, 10],
                    20..=80 => [80, 60, 40, -25, -50],
                    81..100 => [-10, -25, -50, -75, -90],
                    _ => [-5, -15, -25, -35, -50],
                };
                let mut one = ThemeColor {
                    lighter: steps[row],
                    ..*base
                };
                let part = f32::from(one.part()) / 255.;
                one.color = lighter(base.color, |l| {
                    if one.lighter > 0 {
                        l * part + (1. - part)
                    } else {
                        l * part
                    }
                });
                one
            }))
        }
        all
    }
    /// The colour of `n`: the theme's when it names one the theme has, with its
    /// tint or shade, and otherwise the plain one. `None` is automatic.
    fn pick(&self, n: Node<'_>, plain: &str, names: [&str; 3]) -> Option<Color> {
        let name = attr(n, names[0]);
        if name == "none" && self.present {
            return None;
        }
        let Some(color) = self.slot(name).filter(|_| self.present) else {
            return super::parse::color(attr(n, plain));
        };
        let part = |k: &str| {
            u8::from_str_radix(attr(n, k), 16)
                .ok()
                .map(|v| f32::from(v) / 255.)
        };
        Some(if let Some(t) = part(names[1]) {
            lighter(color, |l| l * t + (1. - t))
        } else if let Some(s) = part(names[2]) {
            lighter(color, |l| l * s)
        } else {
            color
        })
    }
    /// The colour of `w:color`.
    pub(crate) fn ink(&self, n: Node<'_>) -> Option<Color> {
        self.pick(n, "val", ["themeColor", "themeTint", "themeShade"])
    }
    fn line(&self, n: Node<'_>) -> Option<Color> {
        self.pick(n, "color", ["themeColor", "themeTint", "themeShade"])
    }
    pub(crate) fn pattern(&self, n: Node<'_>) -> Option<Arc<crate::Pattern>> {
        let kind = attr(n, "val");
        if !(kind.ends_with("Stripe") || kind.ends_with("Cross") || kind.starts_with("pct")) {
            return None;
        }
        Some(Arc::new(crate::Pattern {
            kind: kind.into(),
            ink: self.line(n).unwrap_or([0; 3]),
            paper: self
                .pick(n, "fill", ["themeFill", "themeFillTint", "themeFillShade"])
                .unwrap_or([255; 3]),
        }))
    }
    /// The colour of `w:shd`. A pattern is drawn as the even mix of its two
    /// colours that it looks like from reading distance.
    pub(crate) fn shading(&self, n: Node<'_>) -> Option<Color> {
        let fill = self.pick(n, "fill", ["themeFill", "themeFillTint", "themeFillShade"]);
        let part = match attr(n, "val") {
            "nil" => return None,
            "" | "clear" => return fill,
            "solid" => 1.,
            // The names drop the half of the eighths.
            "pct12" => 0.125,
            "pct37" => 0.375,
            "pct62" => 0.625,
            "pct87" => 0.875,
            "horzStripe" | "vertStripe" | "diagStripe" | "reverseDiagStripe" | "horzCross" => 0.5,
            "diagCross" => 0.75,
            "thinHorzStripe" | "thinVertStripe" | "thinDiagStripe" | "thinReverseDiagStripe" => {
                0.25
            }
            "thinHorzCross" | "thinDiagCross" => 0.4375,
            other => match other.strip_prefix("pct").and_then(|p| p.parse::<u8>().ok()) {
                Some(p) if p <= 100 => f32::from(p) / 100.,
                _ => return fill,
            },
        };
        let (over, under) = (self.line(n).unwrap_or([0; 3]), fill.unwrap_or([255; 3]));
        Some(std::array::from_fn(|i| {
            (f32::from(under[i]) + (f32::from(over[i]) - f32::from(under[i])) * part).round() as u8
        }))
    }
    /// One side of the border of a paragraph, a table or a cell, or `None` for
    /// no line there.
    pub(crate) fn border(&self, n: Node<'_>) -> Option<Border> {
        if matches!(attr(n, "val"), "nil" | "none") {
            return None;
        }
        let size = |k: &str| {
            attr(n, k)
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.)
        };
        Some(Border {
            color: self.line(n).unwrap_or([0; 3]),
            width: (size("sz").unwrap_or(4.) / 8.).clamp(0.25, 12.),
            space: size("space").unwrap_or(0.).min(31.),
            style: match attr(n, "val") {
                "thick" => BorderStyle::Thick,
                "dotted" => BorderStyle::Dotted,
                "dashed" | "dashSmallGap" | "dotDash" | "dotDotDash" | "dashDotStroked" => {
                    BorderStyle::Dashed
                }
                "double" | "triple" | "doubleWave" => BorderStyle::Double,
                v if v.starts_with("thinThick") || v.starts_with("thickThin") => {
                    BorderStyle::Double
                }
                _ => BorderStyle::Single,
            },
        })
    }
}

/// The theme's name for the script of a language that uses complex scripts.
/// Word takes the Arabic fonts when the settings name none.
fn script(language: &str) -> &'static str {
    let code = language.split(['-', '_']).next().unwrap_or_default();
    match code.to_ascii_lowercase().as_str() {
        "he" | "yi" => "Hebr",
        "th" => "Thai",
        "hi" | "mr" | "ne" | "sa" | "kok" => "Deva",
        "bn" | "as" => "Beng",
        "gu" => "Gujr",
        "pa" => "Guru",
        "kn" => "Knda",
        "ml" => "Mlym",
        "or" => "Orya",
        "ta" => "Taml",
        "te" => "Telu",
        "si" => "Sinh",
        "km" => "Khmr",
        "lo" => "Laoo",
        "my" => "Mymr",
        "bo" => "Tibt",
        "dv" => "Thaa",
        "syr" => "Syrc",
        "ug" => "Uigh",
        "vi" => "Viet",
        _ => "Arab",
    }
}

/// `color` with its lightness changed and its hue and saturation kept.
fn lighter(color: Color, to: impl Fn(f32) -> f32) -> Color {
    let [r, g, b] = color.map(|c| f32::from(c) / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2., max - min);
    let (mut h, mut s) = (0., 0.);
    if d > 0. {
        s = if l > 0.5 {
            d / (2. - max - min)
        } else {
            d / (max + min)
        };
        h = if max == r {
            (g - b) / d + if g < b { 6. } else { 0. }
        } else if max == g {
            (b - r) / d + 2.
        } else {
            (r - g) / d + 4.
        } / 6.;
    }
    let l = to(l).clamp(0., 1.);
    let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
    let p = 2. * l - q;
    [h + 1. / 3., h, h - 1. / 3.].map(|t| {
        let t = t.rem_euclid(1.);
        let v = if t < 1. / 6. {
            p + (q - p) * 6. * t
        } else if t < 0.5 {
            q
        } else if t < 2. / 3. {
            p + (q - p) * (2. / 3. - t) * 6.
        } else {
            p
        };
        (v * 255.).round().clamp(0., 255.) as u8
    })
}

/// Automatic text: white on a ground where Word turns it white, black on any
/// other, and the soft black of the page where there is none.
pub(crate) fn automatic(ground: Option<Color>) -> Color {
    match ground {
        Some([r, g, b])
            if u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 < 60_000 =>
        {
            [255; 3]
        }
        Some(_) => [0; 3],
        None => [30, 38, 48],
    }
}

/// The attributes of a `w:color` or `w:shd`, to write the element again.
pub(crate) fn attributes(n: Node<'_>) -> Arc<str> {
    let mut out = String::new();
    for key in [
        "val",
        "color",
        "themeColor",
        "themeTint",
        "themeShade",
        "fill",
        "themeFill",
        "themeFillTint",
        "themeFillShade",
    ] {
        let value = attr(n, key);
        if !value.is_empty() {
            let _ = write!(out, " w:{key}=\"");
            crate::write::escape_xml_attr(value, &mut out);
            out.push('"')
        }
    }
    out.into()
}

/// Which parts of a table its style treats specially: the first and last row,
/// the first and last column, and the bands of rows and of columns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    pub rows: [bool; 2],
    pub columns: [bool; 2],
    /// Rows, then columns, in one band. Zero for no bands.
    pub bands: [usize; 2],
}
impl Look {
    /// `sizes` are the rows and the columns in one band, as the style says.
    pub(crate) fn read(table: Option<Node<'_>>, sizes: [usize; 2]) -> Self {
        let look = table.and_then(|t| child(t, "tblLook"));
        let bits = look
            .map(|l| attr(l, "val"))
            .filter(|v| !v.is_empty())
            .map_or(0x04A0, |v| u16::from_str_radix(v, 16).unwrap_or(0x04A0));
        let flag = |name: &str, bit: u16| match look.map_or("", |l| attr(l, name)) {
            "" => bits & bit != 0,
            v => !matches!(v, "0" | "false" | "off"),
        };
        let band = |off: bool, size: usize| if off { 0 } else { size };
        Self {
            rows: [flag("firstRow", 0x20), flag("lastRow", 0x40)],
            columns: [flag("firstColumn", 0x80), flag("lastColumn", 0x100)],
            bands: [
                band(flag("noHBand", 0x200), sizes[0]),
                band(flag("noVBand", 0x400), sizes[1]),
            ],
        }
    }
    /// The parts a cell belongs to, from the weakest to the strongest, each
    /// with the sides `[top, right, bottom, left]` of the cell that are on the
    /// edge of that part. `at` is the row and the column of the cell, `of` how
    /// many the table has.
    pub(crate) fn parts(
        &self,
        at: [usize; 2],
        of: [usize; 2],
        cnf: u16,
    ) -> Vec<(&'static str, [bool; 4])> {
        let first = [at[0] == 0, at[1] == 0];
        let last = [at[0] + 1 == of[0], at[1] + 1 == of[1]];
        let edge = [first[0], last[1], last[0], first[1]];
        let flag = |i: u32| cnf & (1u16 << i) != 0;
        let head = [
            self.rows[0] && (first[0] || flag(0)),
            self.columns[0] && (first[1] || flag(2)),
        ];
        let tail = [
            self.rows[1] && (last[0] || flag(1)),
            self.columns[1] && (last[1] || flag(3)),
        ];
        let mut out = vec![("", edge)];
        let headed = [self.rows[0], self.columns[0]];
        let tailed = [self.rows[1], self.columns[1]];
        for (axis, names) in [["band1Horz", "band2Horz"], ["band1Vert", "band2Vert"]]
            .into_iter()
            .enumerate()
        {
            let size = self.bands[axis];
            if size == 0 || head[axis] || tail[axis] {
                continue;
            }
            let i = at[axis] - usize::from(headed[axis]);
            let ends = at[axis] + 1 + usize::from(tailed[axis]) == of[axis];
            let mut sides = edge;
            let (start, end) = if axis == 0 { (0, 2) } else { (3, 1) };
            sides[start] = i.is_multiple_of(size);
            sides[end] = (i + 1).is_multiple_of(size) || ends;
            let bit = if axis == 0 { 6 } else { 4 };
            let band = if flag(bit) {
                0
            } else if flag(bit + 1) {
                1
            } else {
                i / size % 2
            };
            out.push((names[band], sides))
        }
        for (is, name) in [(head[1], "firstCol"), (tail[1], "lastCol")] {
            if is {
                out.push((name, [edge[0], true, edge[2], true]))
            }
        }
        for (is, name) in [(head[0], "firstRow"), (tail[0], "lastRow")] {
            if is {
                out.push((name, [true, edge[1], true, edge[3]]))
            }
        }
        for (is, name) in [
            (
                head[0] && head[1] || self.rows[0] && self.columns[0] && flag(8),
                "nwCell",
            ),
            (
                head[0] && tail[1] || self.rows[0] && self.columns[1] && flag(9),
                "neCell",
            ),
            (
                tail[0] && head[1] || self.rows[1] && self.columns[0] && flag(10),
                "swCell",
            ),
            (
                tail[0] && tail[1] || self.rows[1] && self.columns[1] && flag(11),
                "seCell",
            ),
        ] {
            if is {
                out.push((name, [true; 4]))
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PART_XML: &str = r#"<a:theme xmlns:a="a"><a:themeElements><a:clrScheme name="x"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:hslClr/></a:accent3><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink></a:clrScheme><a:fontScheme name="x"><a:majorFont><a:latin typeface="Cambria"/><a:cs typeface="Tahoma"/><a:font script="Arab" typeface="Arial"/><a:font script="Hebr" typeface="David"/></a:majorFont><a:minorFont><a:latin typeface="Georgia"/><a:cs typeface=""/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;
    fn with<T>(settings: &str, xml: &str, f: impl Fn(&Theme, Node<'_>) -> T) -> T {
        let part = roxmltree::Document::parse(PART_XML).unwrap();
        let settings = format!(
            "<w:settings xmlns:w=\"{}\">{settings}</w:settings>",
            crate::numbering::W_NS
        );
        let settings = roxmltree::Document::parse(&settings).unwrap();
        let xml = format!("<w:x xmlns:w=\"{}\">{xml}</w:x>", crate::numbering::W_NS);
        let xml = roxmltree::Document::parse(&xml).unwrap();
        let theme = Theme::read(part.root_element(), Some(settings.root_element()));
        f(&theme, xml.root_element().first_element_child().unwrap())
    }
    fn ink(settings: &str, attributes: &str) -> Option<String> {
        with(settings, &format!("<w:color {attributes}/>"), |t, n| {
            t.ink(n).map(|[r, g, b]| format!("{r:02X}{g:02X}{b:02X}"))
        })
    }
    // Word itself gave every colour below, for files made for it.
    #[test]
    fn theme_colours_are_the_ones_word_draws() {
        for (attributes, want) in [
            (r#"w:themeColor="accent1""#, "4472C4"),
            (r#"w:themeColor="accent1" w:themeTint="99""#, "8EAADB"),
            (r#"w:themeColor="accent1" w:themeShade="BF""#, "2F5496"),
            (r#"w:themeColor="text1" w:themeTint="A6""#, "595959"),
            (r#"w:themeColor="background1" w:themeShade="BF""#, "BFBFBF"),
            (r#"w:themeColor="dark2""#, "44546A"),
            (r#"w:themeColor="text2" w:themeTint="33""#, "D5DCE4"),
            (r#"w:themeColor="accent6" w:themeShade="80""#, "385623"),
            (r#"w:themeColor="hyperlink""#, "0563C1"),
            (r#"w:themeColor="bogus""#, "123456"),
            (r#"w:themeColor="accent3""#, "123456"),
            (
                r#"w:themeColor="accent2" w:themeTint="33" w:themeShade="80""#,
                "FBE4D5",
            ),
            ("", "123456"),
        ] {
            let got = ink("", &format!("w:val=\"123456\" {attributes}")).unwrap();
            let far = (0..3).any(|i| {
                let part = |s: &str| i32::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
                (part(&got) - part(want)).abs() > 1
            });
            assert!(!far, "{attributes}: {got}, Word {want}");
        }
        assert_eq!(ink("", r#"w:val="123456" w:themeColor="none""#), None);
        assert_eq!(ink("", r#"w:val="auto""#), None);
        assert_eq!(
            ink("", r#"w:val="auto" w:themeColor="accent2""#).unwrap(),
            "ED7D31"
        );
    }
    #[test]
    fn the_settings_say_which_theme_colour_is_text_and_which_is_paper() {
        let map = r#"<w:clrSchemeMapping w:bg1="dark1" w:t1="light1" w:accent1="accent6"/>"#;
        for (name, want) in [
            ("text1", "FFFFFF"),
            ("background1", "000000"),
            ("dark1", "000000"),
            ("accent1", "70AD47"),
            ("accent2", "ED7D31"),
        ] {
            let got = ink(map, &format!("w:val=\"123456\" w:themeColor=\"{name}\""));
            assert_eq!(got.unwrap(), want, "{name}")
        }
    }
    #[test]
    fn theme_fonts_follow_the_script_of_the_document() {
        let font = |lang: &str, key: &str, attributes: &str| {
            with(lang, &format!("<w:rFonts {attributes}/>"), |t, n| {
                t.font_of(n, key, if key == "cs" { "cstheme" } else { "asciiTheme" })
                    .map(|(f, name)| (f.to_string(), name.map(str::to_owned)))
            })
        };
        let named = |f: &str, n: &str| Some((f.to_owned(), Some(n.to_owned())));
        let hebrew = r#"<w:themeFontLang w:bidi="he-IL"/>"#;
        let major = r#"w:asciiTheme="majorHAnsi" w:ascii="Courier New" w:cstheme="majorBidi""#;
        assert_eq!(font("", "ascii", major), named("Cambria", "majorHAnsi"));
        assert_eq!(font("", "cs", major), named("Arial", "majorBidi"));
        assert_eq!(font(hebrew, "cs", major), named("David", "majorBidi"));
        // No entry for the script, and none in general.
        assert_eq!(
            font("", "cs", r#"w:cstheme="minorBidi""#),
            named("Times New Roman", "minorBidi")
        );
        for unknown in [
            r#"w:asciiTheme="other" w:ascii="Arial""#,
            r#"w:ascii="Arial""#,
        ] {
            assert_eq!(font("", "ascii", unknown), Some(("Arial".into(), None)));
        }
        assert_eq!(font("", "ascii", ""), None);
    }
    #[test]
    fn patterns_are_drawn_as_the_mix_they_look_like() {
        let shd = |a: &str| with("", &format!("<w:shd {a}/>"), |t, n| t.shading(n));
        let two = r#"w:color="4472C4" w:fill="FFE699""#;
        assert_eq!(
            shd(&format!("w:val=\"clear\" {two}")),
            Some([255, 230, 153])
        );
        assert_eq!(shd(&format!("w:val=\"solid\" {two}")), Some([68, 114, 196]));
        assert_eq!(
            shd(&format!("w:val=\"pct50\" {two}")),
            Some([162, 172, 175])
        );
        assert_eq!(shd(&format!("w:val=\"nil\" {two}")), None);
        assert_eq!(shd(r#"w:val="clear" w:color="auto" w:fill="auto""#), None);
        assert_eq!(
            shd(r#"w:val="solid" w:color="auto" w:fill="auto""#),
            Some([0; 3])
        );
        // The theme's fill goes before the plain one.
        assert_eq!(
            shd(r#"w:val="clear" w:fill="000000" w:themeFill="accent6""#),
            Some([112, 173, 71])
        );
    }
    #[test]
    fn automatic_text_turns_white_where_word_turns_it() {
        for (ground, white) in [
            ([0x3B; 3], true),
            ([0x3C; 3], false),
            ([0, 0, 255], true),
            ([0xC0, 0, 0], true),
            ([0xD0, 0, 0], false),
            ([0, 0x60, 0], true),
            ([0, 0x68, 0], false),
            ([0x1F, 0x38, 0x64], true),
            ([0x2F, 0x54, 0x96], false),
        ] {
            assert_eq!(automatic(Some(ground)) == [255; 3], white, "{ground:?}");
        }
        assert_eq!(automatic(None), [30, 38, 48]);
    }
}
