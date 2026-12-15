//! Paragraph layout in caller units. Offsets are UTF-8 bytes in the original string.
use hyphenation::{Hyphenator, Language, Load, Standard};
pub use rustybuzz::ttf_parser;
use rustybuzz::{Direction, Face, UnicodeBuffer};
use std::{collections::HashSet, ops::Range, sync::LazyLock};
use unicode_bidi::{BidiInfo, Level};
use unicode_joining_type::{get_joining_type, JoiningType::*};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Font(u8);
macro_rules! family {
    ($n:literal) => {
        [
            include_bytes!(concat!("../fonts/", $n, "-Regular.ttf")) as &[u8],
            include_bytes!(concat!("../fonts/", $n, "-Bold.ttf")),
            include_bytes!(concat!("../fonts/", $n, "-Italic.ttf")),
            include_bytes!(concat!("../fonts/", $n, "-BoldItalic.ttf")),
        ]
    };
}
static FACES: LazyLock<Vec<Face<'static>>> = LazyLock::new(|| {
    let mut faces: Vec<_> = [
        family!("Carlito"),
        family!("Caladea"),
        family!("LiberationSans"),
        family!("LiberationSerif"),
    ]
    .into_iter()
    .flatten()
    .map(|bytes| Face::from_slice(bytes, 0).unwrap())
    .collect();
    for weight in [400., 700.] {
        let mut f = Face::from_slice(include_bytes!("../fonts/NotoNaskhArabic.ttf"), 0).unwrap();
        f.set_variations(&[rustybuzz::Variation {
            tag: ttf_parser::Tag::from_bytes(b"wght"),
            value: weight,
        }]);
        faces.push(f);
    }
    faces
});
impl Font {
    pub fn resolve(name: &str, bold: bool, italic: bool) -> Self {
        let base = match name.to_ascii_lowercase().as_str() {
            "cambria" | "caladea" => 4,
            "arial" | "liberation sans" => 8,
            "times" | "times new roman" | "liberation serif" => 12,
            "noto naskh arabic" => 16,
            _ => 0,
        };
        Self(base + bold as u8 + if base != 16 && italic { 2 } else { 0 })
    }
    pub fn face(self) -> &'static ttf_parser::Face<'static> {
        &FACES[self.0 as usize]
    }
    fn fallback(self, c: char) -> Self {
        let ar = Self(16 + self.0 % 2);
        if (('\u{600}'..='\u{8ff}').contains(&c) || self.face().glyph_index(c).is_none())
            && ar.face().glyph_index(c).is_some()
        {
            ar
        } else if self.face().glyph_index(c).is_some() {
            self
        } else {
            Self(8 + self.0 % 2)
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub font: Font,
    pub size: f32,
    pub rtl: bool,
    pub object_width: f32,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            font: Font(0),
            size: 12.,
            rtl: false,
            object_width: 0.,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub width: f32,
    pub rtl: Option<bool>,
    pub justify: bool,
    pub eastern_digits: bool,
    pub hyphenate: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            width: 500.,
            rtl: None,
            justify: false,
            eastern_digits: false,
            hyphenate: false,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Glyph {
    pub font: Font,
    pub size: f32,
    pub id: u16,
    pub byte: usize,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub span: usize,
}
#[derive(Clone, Copy, Debug)]
pub struct Caret {
    pub x: f32,
    pub byte: usize,
}
#[derive(Clone, Debug, Default)]
pub struct Line {
    pub range: Range<usize>,
    pub width: f32,
    pub glyphs: Vec<Glyph>,
    pub carets: Vec<Caret>,
    pub rtl: bool,
    pub kashidas: usize,
}
impl Line {
    pub fn hit(&self, x: f32) -> usize {
        self.carets
            .iter()
            .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
            .map_or(self.range.start, |c| c.byte)
    }
    pub fn selection(&self, r: Range<usize>) -> Vec<Range<f32>> {
        self.carets
            .windows(2)
            .filter_map(|p| {
                let [a, b] = [p[0], p[1]];
                (a.x < b.x
                    && a.byte.min(b.byte) < r.end
                    && a.byte.max(b.byte) > r.start
                    && !r.is_empty())
                .then_some(a.x..b.x)
            })
            .collect()
    }
}
#[derive(Clone, Copy)]
struct Unit {
    start: usize,
    end: usize,
    span: usize,
    style: Style,
    level: Level,
    font: Font,
}
struct Paragraph<'a> {
    text: &'a str,
    options: Options,
    units: Vec<Unit>,
    rtl: bool,
}
fn digit(c: char, eastern: bool) -> char {
    if eastern && c.is_ascii_digit() {
        char::from_u32(0x660 + c as u32 - 48).unwrap_or(c)
    } else {
        c
    }
}
impl Paragraph<'_> {
    fn shape(&self, range: Range<usize>, stretch: &HashSet<usize>, hyphen: bool) -> Line {
        let units = &self.units[range];
        let mut line = Line {
            rtl: self.rtl,
            kashidas: stretch.len(),
            ..Default::default()
        };
        let (Some(first), Some(last)) = (units.first(), units.last()) else {
            return line;
        };
        line.range = first.start..last.end;
        let mut runs: Vec<Range<usize>> = vec![];
        for (i, u) in units.iter().enumerate() {
            if i > 0
                && u.level == units[i - 1].level
                && u.font == units[i - 1].font
                && u.span == units[i - 1].span
            {
                runs.last_mut().unwrap().end += 1
            } else {
                runs.push(i..i + 1)
            }
        }
        let levels: Vec<_> = runs.iter().map(|r| units[r.start].level).collect();
        for index in BidiInfo::reorder_visual(&levels) {
            let part = &units[runs[index].clone()];
            let u = part[0];
            let rtl = u.level.is_rtl();
            let mut buf = UnicodeBuffer::new();
            for v in part {
                for c in self.text[v.start..v.end].chars() {
                    let c = match c {
                        '\u{ad}' if hyphen && v.end == last.end => '-',
                        '\t' => ' ',
                        _ => digit(c, self.options.eastern_digits),
                    };
                    buf.add(c, v.start as u32);
                }
                if stretch.contains(&v.start) {
                    buf.add('ـ', v.start as u32)
                }
                if hyphen && v.end == last.end && !self.text[v.start..v.end].ends_with('\u{ad}') {
                    buf.add('-', v.start as u32)
                }
            }
            buf.set_direction(if rtl {
                Direction::RightToLeft
            } else {
                Direction::LeftToRight
            });
            buf.guess_segment_properties();
            let face = &FACES[u.font.0 as usize];
            let scale = u.style.size / face.units_per_em() as f32;
            let shaped = rustybuzz::shape(face, &[], buf);
            let mut advances = vec![0.; part.len()];
            let mut clusters = vec![false; part.len()];
            for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                let byte = info.cluster as usize;
                let i = part.partition_point(|v| v.start <= byte).saturating_sub(1);
                let advance = if u.style.object_width > 0. {
                    u.style.object_width
                } else {
                    pos.x_advance as f32 * scale
                };
                advances[i] += advance;
                clusters[i] = true;
                line.glyphs.push(Glyph {
                    font: u.font,
                    size: u.style.size,
                    id: info.glyph_id as u16,
                    byte,
                    x: line.width + pos.x_offset as f32 * scale,
                    y: -(pos.y_offset as f32) * scale,
                    advance,
                    span: u.span,
                });
                line.width += advance;
            }
            // A ligature can cover multiple graphemes. Share its advance among caret stops.
            let mut i = 0;
            while i < part.len() {
                let mut end = i + 1;
                while end < part.len() && !clusters[end] {
                    end += 1
                }
                let step = advances[i] / (end - i) as f32;
                advances[i..end].fill(step);
                i = end
            }
            let mut x = line.carets.last().map_or(0., |c| c.x);
            for j in 0..part.len() {
                let i = if rtl { part.len() - 1 - j } else { j };
                let v = part[i];
                line.carets.push(Caret {
                    x,
                    byte: if rtl { v.end } else { v.start },
                });
                x += advances[i];
                line.carets.push(Caret {
                    x,
                    byte: if rtl { v.start } else { v.end },
                });
            }
        }
        line
    }
    fn justify(&self, range: Range<usize>, line: &mut Line) {
        let mut extra = self.options.width - line.width;
        let mut stretch = HashSet::new();
        for pair in self.units[range.clone()].windows(2) {
            let a = pair[0];
            let b = pair[1];
            let c = self.text[a.start..a.end].chars().next().unwrap();
            let d = self.text[b.start..b.end].chars().next().unwrap();
            if a.span != b.span
                || get_joining_type(c) != DualJoining
                || !matches!(get_joining_type(d), DualJoining | RightJoining)
                || c == 'ل' && "اأإآ".contains(d)
            {
                continue;
            }
            let f = a.font.face();
            let Some(w) = f.glyph_index('ـ').and_then(|id| f.glyph_hor_advance(id)) else {
                continue;
            };
            let width = w as f32 * a.style.size / f.units_per_em() as f32;
            if width <= extra {
                stretch.insert(a.start);
                extra -= width
            }
        }
        if !stretch.is_empty() {
            let new = self.shape(range, &stretch, false);
            if new.width <= self.options.width + 0.01 {
                *line = new
            }
        }
        let spaces: Vec<_> = line
            .glyphs
            .iter()
            .filter(|g| self.text[g.byte..].starts_with(' '))
            .map(|g| g.x + g.advance)
            .collect();
        if !spaces.is_empty() && line.width < self.options.width {
            let step = (self.options.width - line.width) / spaces.len() as f32;
            for g in &mut line.glyphs {
                g.x += step * spaces.partition_point(|x| *x <= g.x + 0.001) as f32;
                if self.text[g.byte..].starts_with(' ') {
                    g.advance += step
                }
            }
            for c in &mut line.carets {
                c.x += step * spaces.partition_point(|x| *x <= c.x + 0.001) as f32
            }
            line.width = self.options.width;
        }
    }
}
static ENGLISH: LazyLock<Option<Standard>> =
    LazyLock::new(|| Standard::from_embedded(Language::EnglishUS).ok());
/// Lay out one paragraph. Spans are sorted, non-overlapping and use source byte offsets.
pub fn layout(text: &str, spans: &[Span], options: Options) -> Result<Vec<Line>, &'static str> {
    if text.len() > 32768 || !options.width.is_finite() || options.width <= 0. || spans.len() > 4096
    {
        return Err("paragraph limit");
    }
    let mut prev = 0;
    for s in spans {
        if s.range.start < prev
            || text.get(s.range.clone()).is_none()
            || !(1.0..=512.).contains(&s.style.size)
            || !(0.0..=4096.).contains(&s.style.object_width)
        {
            return Err("invalid span");
        }
        prev = s.range.end
    }
    let bidi = BidiInfo::new(
        text,
        options
            .rtl
            .map(|r| if r { Level::rtl() } else { Level::ltr() }),
    );
    let rtl = bidi.paragraphs.first().is_some_and(|p| p.level.is_rtl());
    let mut units = vec![];
    for (start, g) in text.grapheme_indices(true) {
        if g.len() > 256 {
            return Err("grapheme limit");
        }
        let span = spans.partition_point(|s| s.range.end <= start);
        let style = spans
            .get(span)
            .filter(|s| s.range.contains(&start))
            .map_or_else(Style::default, |s| s.style);
        let c = digit(g.chars().next().unwrap(), options.eastern_digits);
        let level = if style.rtl && !c.is_numeric() && !c.is_ascii_alphabetic() {
            Level::rtl()
        } else {
            bidi.levels[start]
        };
        units.push(Unit {
            start,
            end: start + g.len(),
            span,
            style,
            level,
            font: style.font.fallback(c),
        });
    }
    let p = Paragraph {
        text,
        options,
        units,
        rtl,
    };
    let units = &p.units;
    let empty = HashSet::new();
    let full = p.shape(0..units.len(), &empty, false);
    if units.is_empty() {
        return Ok(vec![full]);
    }
    let mut widths = vec![0.; text.len() + 1];
    for c in full.carets.as_chunks::<2>().0 {
        widths[c[0].byte.min(c[1].byte)] = c[1].x - c[0].x
    }
    let mut breaks = vec![0; text.len() + 1];
    for (i, b) in unicode_linebreak::linebreaks(text) {
        breaks[i] = if b == unicode_linebreak::BreakOpportunity::Mandatory {
            2
        } else {
            1
        }
    }
    if options.hyphenate {
        if let Some(dict) = ENGLISH.as_ref() {
            for (i, w) in text.unicode_word_indices() {
                if w.is_ascii() && w.len() <= 80 {
                    for j in dict.hyphenate(w).breaks {
                        breaks[i + j] = 3
                    }
                }
            }
        }
    }
    let mut lines = vec![];
    let mut start = 0;
    while start < units.len() {
        let mut end = start;
        let mut best = start;
        let mut width = 0.;
        while end < units.len() {
            let u = units[end];
            if end > start && width + widths[u.start] > options.width {
                if best > start {
                    end = best
                }
                break;
            }
            width += widths[u.start];
            end += 1;
            let b = breaks[u.end];
            if b == 2 {
                break;
            }
            if b == 1 || b == 3 && width + u.style.size * 0.4 <= options.width {
                best = end
            }
        }
        let last = units[end - 1];
        let b = breaks[last.end];
        let hyphen =
            end < units.len() && (b == 3 || text[last.start..last.end].ends_with('\u{ad}'));
        let mut line = p.shape(start..end, &empty, hyphen);
        if options.justify && b != 2 && !hyphen {
            p.justify(start..end, &mut line)
        }
        lines.push(line);
        start = end;
    }
    Ok(lines)
}
