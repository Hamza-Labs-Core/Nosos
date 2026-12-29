// SPDX-License-Identifier: MPL-2.0
//! Paragraph layout in caller units. Offsets are UTF-8 bytes in the original string.
mod features;
#[cfg(not(target_arch = "wasm32"))]
mod installed;
mod look;
pub use features::Features;
mod registry;
mod symbols;
#[cfg(not(target_arch = "wasm32"))]
pub use installed::{
    font_names, show_words, use_fonts, use_fonts_within, use_installed_fonts, FontName,
};
pub use look::{Caps, Script};
pub use registry::{FontRegistry, Metrics};
pub use rustybuzz::Feature;
pub use symbols::{SymbolFont, Symbols};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    Limit,
    InvalidSpan,
    InvalidWidth,
    Font,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: usize,
    pub spans: usize,
    pub grapheme: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 32768,
            spans: 4096,
            grapheme: 256,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Affinity {
    Upstream,
    #[default]
    Downstream,
}
#[cfg(not(target_arch = "wasm32"))]
use hyphenation::{Hyphenator, Language, Load, Standard};
pub use rustybuzz::ttf_parser;
use rustybuzz::{Direction, Face, ShapePlan, UnicodeBuffer};
#[cfg(feature = "bundled-fonts")]
use std::sync::LazyLock;
use std::{collections::HashSet, ops::Range};
use unicode_bidi::{BidiInfo, Level};

/// Clamp `byte_offset` to the nearest valid extended Unicode grapheme cluster boundary at or
/// before `byte_offset` (matching the grapheme segmentation used during paragraph shaping).
pub fn clamp_grapheme_boundary(text: &str, byte_offset: usize) -> usize {
    let target = byte_offset.min(text.len());
    if target == text.len() {
        return target;
    }
    let mut last = 0usize;
    for (idx, _) in text.grapheme_indices(true) {
        if idx > target {
            break;
        }
        last = idx;
    }
    last
}

/// Number of bytes in the first extended grapheme, including combining marks.
pub fn first_grapheme_len(text: &str) -> usize {
    text.graphemes(true).next().map_or(0, str::len)
}

/// Return `true` iff `text` consists of exactly one extended Unicode grapheme cluster.
pub fn is_single_grapheme(text: &str) -> bool {
    let mut iter = text.graphemes(true);
    iter.next().is_some() && iter.next().is_none()
}
use unicode_joining_type::{get_joining_type, JoiningType::*};
use unicode_segmentation::UnicodeSegmentation;

/// The largest size of text. Word has 1638 points.
const MAX_SIZE: f32 = 2048.;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Font(u16);
#[cfg(feature = "bundled-fonts")]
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
fn variable_weight(mut face: Face<'_>, weight: f32) -> Face<'_> {
    face.set_variations(&[rustybuzz::Variation {
        tag: ttf_parser::Tag::from_bytes(b"wght"),
        value: weight,
    }]);
    face
}
#[cfg(feature = "bundled-fonts")]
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
        let face = Face::from_slice(include_bytes!("../fonts/NotoNaskhArabic.ttf"), 0).unwrap();
        faces.push(variable_weight(face, weight));
    }
    for data in family!("LiberationMono") {
        faces.push(Face::from_slice(data, 0).unwrap());
    }
    faces.push(Face::from_slice(include_bytes!("../fonts/NotoSansSymbols2.ttf"), 0).unwrap());
    faces.push(Face::from_slice(include_bytes!("../fonts/NotoEmoji.ttf"), 0).unwrap());
    faces
});
// IDs 0..24 are the standard pack, 24..56 are host registry entries and those
// from 64 on are fonts of the computer.
// Keep both variable instances stable for the lifetime of cached display lists.
const ALEXANDRIA_BASE: u16 = 56;
static ALEXANDRIA: std::sync::OnceLock<[Face<'static>; 2]> = std::sync::OnceLock::new();
/// Signs no other font here has: Nosos Symbols.
const SIGNS_ID: u16 = 58;
#[cfg(feature = "bundled-fonts")]
static SIGNS: LazyLock<Option<Face<'static>>> =
    LazyLock::new(|| Face::from_slice(include_bytes!("../fonts/NososSymbols.ttf"), 0));

/// Share a trusted, already embedded Alexandria variable font with documents.
/// Call before opening files. Hosts without the UI font keep normal substitution.
pub fn register_alexandria(bytes: &'static [u8]) -> Result<(), Error> {
    if ALEXANDRIA.get().is_none() {
        let face = Face::from_slice(bytes, 0).ok_or(Error::Font)?;
        if !face.variation_axes().into_iter().any(|a| {
            a.tag == ttf_parser::Tag::from_bytes(b"wght")
                && a.min_value <= 400.
                && a.max_value >= 700.
        }) {
            return Err(Error::Font);
        }
        ALEXANDRIA.get_or_init(|| {
            [
                variable_weight(face.clone(), 400.),
                variable_weight(face, 700.),
            ]
        });
    }
    Ok(())
}
impl Font {
    /// Whether this face uses the shared Alexandria document metrics.
    pub fn is_alexandria(self) -> bool {
        self.0 >= ALEXANDRIA_BASE && self.0 <= ALEXANDRIA_BASE + 1
    }
    fn family(name: &str) -> Option<u16> {
        Some(match name.to_ascii_lowercase().as_str() {
            "calibri" | "carlito" => 0,
            "cambria" | "caladea" => 4,
            "arial" | "liberation sans" => 8,
            "times" | "times new roman" | "liberation serif" => 12,
            "noto naskh arabic" => 16,
            "courier new" | "liberation mono" | "monospace" => 18,
            #[cfg(not(feature = "bundled-fonts"))]
            "noto sans symbols 2" => 22,
            #[cfg(not(feature = "bundled-fonts"))]
            "noto emoji" => 23,
            _ => return None,
        })
    }
    fn variant(base: u16, bold: bool, italic: bool) -> Self {
        if base >= 22 {
            return Self(base);
        }
        Self(base + bold as u16 + if base != 16 && italic { 2 } else { 0 })
    }
    pub fn resolve(name: &str, bold: bool, italic: bool) -> Self {
        if name.eq_ignore_ascii_case("Alexandria") && ALEXANDRIA.get().is_some() {
            return Self(ALEXANDRIA_BASE + u16::from(bold));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(font) = installed::resolve(name, bold, italic) {
            return font;
        }
        Self::variant(Self::family(name).unwrap_or(0), bold, italic).with_requested_bold(bold)
    }
    #[cfg(feature = "bundled-fonts")]
    pub fn face(self) -> &'static ttf_parser::Face<'static> {
        self.try_face().expect("bundled font face")
    }
    fn fallback(self, g: &str) -> Result<Self, Error> {
        let covers = |font: Self| {
            g.chars().all(|c| {
                c.is_control()
                    || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{fe0f}' | '\u{feff}')
                    || font.try_face().is_some_and(|f| f.glyph_index(c).is_some())
            })
        };
        let primary = self.primary().ok_or(Error::Font)?;
        if covers(primary) {
            return Ok(primary);
        }
        let weight = self.bold() as u16;
        Ok([16 + weight, 8 + weight, 22, 23, SIGNS_ID, weight]
            .into_iter()
            .filter_map(|id| Self(id).loaded())
            .find(|&font| covers(font))
            .unwrap_or(primary))
    }
    /// Whether one of the fonts has a picture of this character.
    pub fn draws(c: char) -> bool {
        Self(0)
            .fallback(c.encode_utf8(&mut [0; 4]))
            .ok()
            .and_then(Self::try_face)
            .is_some_and(|f| f.glyph_index(c).is_some())
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub features: Features,
    pub font: Font,
    pub size: f32,
    pub rtl: bool,
    pub object_width: f32,
    /// Language of this span. `None` takes [`Options::language`].
    pub language: Option<&'static str>,
    /// Source run this span belongs to, or 0 when every span is its own run.
    /// A run split into several spans, for instance by script, gives them
    /// one non-zero id. Directional marks typed into a run end with it.
    pub run: u32,
    /// Additional inter-character spacing for this span, in points.
    pub letter_spacing: f32,
    pub text_scale: Option<u16>,
    pub kern: Option<u16>,
    /// The text is italic. A glyph from a face without an italic, as the
    /// Arabic ones are, is then leaned over when it is drawn.
    pub italic: bool,
    /// Ascent, descent and line gap of the font the text asks for, in ems,
    /// from [`Font::asked_line`]. When another font
    /// is drawn in its place, for text or for Arabic letters, the line keeps
    /// the height of the one asked for. `None` takes the font that is drawn.
    pub asked: Option<[f32; 3]>,
    /// Superscript or subscript. The line keeps its height.
    pub script: Script,
    /// How far the text is raised, or lowered below 0. The line makes room.
    pub raised: f32,
    /// Lines have a height of their own, so raised text gets no room, and the
    /// text around it stays where it is.
    pub fixed_line: bool,
    pub caps: Caps,
    /// The text is set in a font of signs, such as Wingdings.
    pub symbols: Option<Symbols>,
    /// The number or bullet of a list item. It goes in the direction of the
    /// paragraph, apart from the text after it.
    pub mark: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            font: Font(0),
            features: Features::default(),
            size: 12.,
            rtl: false,
            object_width: 0.,
            language: None,
            run: 0,
            letter_spacing: 0.,
            text_scale: None,
            kern: None,
            italic: false,
            asked: None,
            script: Script::None,
            raised: 0.,
            fixed_line: false,
            caps: Caps::None,
            symbols: None,
            mark: false,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}
/// East Asian punctuation compression (Word's characterSpacingControl).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CharacterSpacing {
    #[default]
    Natural,
    Punctuation,
    PunctuationAndKana,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub kashida: bool,
    pub language: Option<&'static str>,
    pub features: &'static [Feature],
    pub letter_spacing: f32,
    pub tab_width: f32,
    pub max_lines: usize,
    pub ellipsis: bool,
    pub limits: Limits,
    pub first_line_indent: f32,
    pub width: f32,
    pub rtl: Option<bool>,
    pub justify: bool,
    pub eastern_digits: bool,
    pub hyphenate: bool,
    /// Maximum residual width to leave before moving a whole word, in points.
    pub hyphenation_zone: f32,
    /// Zero allows any number of successive automatic breaks.
    pub consecutive_hyphen_limit: u16,
    pub auto_space_de: bool,
    pub auto_space_dn: bool,
    pub character_spacing: CharacterSpacing,
    pub balance_widths: bool,
    pub expand_shift_return: bool,
    pub retain_trailing_spaces: bool,
    /// The source records a direction for every run, as DOCX does with
    /// `w:rtl`. A run without it that holds no right-to-left letter is then
    /// a left-to-right unit inside a right-to-left paragraph. Leave it off
    /// for sources without run directions (ODF, plain strings), which follow
    /// the plain bidirectional algorithm.
    pub directed_runs: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            first_line_indent: 0.,
            width: 500.,
            kashida: true,
            language: None,
            features: &[],
            letter_spacing: 0.,
            tab_width: 36.,
            max_lines: usize::MAX,
            ellipsis: false,
            limits: Limits::default(),
            rtl: None,
            justify: false,
            eastern_digits: false,
            hyphenate: false,
            hyphenation_zone: 0.,
            consecutive_hyphen_limit: 0,
            auto_space_de: false,
            auto_space_dn: false,
            character_spacing: CharacterSpacing::default(),
            balance_widths: false,
            expand_shift_return: false,
            retain_trailing_spaces: false,
            directed_runs: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub font: Font,
    /// The size of the text, as the file has it.
    pub size: f32,
    /// How much of that size the letter is drawn at. Below 1 for a
    /// replacement font whose letters are too high for the line, for
    /// superscript and subscript, and for small capitals.
    pub fit: f32,
    pub width_factor: f32,
    pub id: u16,
    pub byte: usize,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
    pub span: Option<usize>,
    /// Draw this glyph leaned over by [`SLANT`] about the baseline.
    pub slant: bool,
}
/// How far a leaned glyph moves to the right for its height, as in Word.
pub const SLANT: f32 = 1. / 3.;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub affinity: Affinity,
    pub x: f32,
    pub byte: usize,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub metrics: Metrics,
    pub truncated: bool,
    pub range: Range<usize>,
    pub width: f32,
    pub glyphs: Vec<Glyph>,
    pub carets: Vec<Caret>,
    pub rtl: bool,
    pub kashidas: usize,
    /// Visual intervals occupied by tab leaders, independent of source text.
    pub leaders: Vec<(Range<f32>, TabLeader)>,
}
impl Line {
    pub fn hit(&self, x: f32) -> Caret {
        let i = self.carets.partition_point(|c| c.x <= x);
        let left = i.checked_sub(1).and_then(|j| self.carets.get(j));
        let right = self.carets.get(i);
        match (left, right) {
            (Some(a), Some(b)) if x - a.x > b.x - x => *b,
            (Some(a), _) => *a,
            (_, Some(b)) => *b,
            _ => Caret {
                x: 0.,
                byte: self.range.start,
                affinity: Affinity::Downstream,
            },
        }
    }
    pub fn visual_step(&self, from: Caret, right: bool) -> Option<Caret> {
        let i = self
            .carets
            .iter()
            .position(|c| c.byte == from.byte && c.affinity == from.affinity && c.x == from.x)?;
        if right {
            self.carets[i + 1..].iter().find(|c| c.x != from.x).copied()
        } else {
            self.carets[..i]
                .iter()
                .rev()
                .find(|c| c.x != from.x)
                .copied()
        }
    }
    pub fn selection(&self, r: Range<usize>) -> Vec<Range<f32>> {
        self.carets
            .as_chunks::<2>()
            .0
            .iter()
            .filter_map(|p| {
                let [a, b] = [p[0], p[1]];
                (a.x < b.x
                    && a.byte.min(b.byte) < r.end
                    && a.byte.max(b.byte) > r.start
                    && !r.is_empty())
                .then_some(a.x..b.x)
            })
            .fold(Vec::<Range<f32>>::new(), |mut acc, item| {
                if let Some(tail) = acc
                    .last_mut()
                    .filter(|prev| (prev.end - item.start).abs() < 0.01)
                {
                    tail.end = item.end
                } else {
                    acc.push(item)
                }
                acc
            })
    }
}
/// Tab positions are measured from the paragraph's leading edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabStop {
    pub position: f32,
    pub alignment: TabAlignment,
    pub leader: Option<TabLeader>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAlignment {
    Left,
    Right,
    Center,
    Decimal,
    Bar,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabLeader {
    Dot,
    Hyphen,
    Solid,
}

#[derive(Clone, Copy)]
struct Unit {
    tab_advance: Option<f32>,
    leader: Option<TabLeader>,
    digit_base: u32,
    start: usize,
    end: usize,
    span: Option<usize>,
    style: Style,
    /// How large it is drawn, for the size of its style.
    scale: f32,
    level: Level,
    font: Font,
}
struct Paragraph<'a> {
    text: &'a str,
    options: Options,
    units: Vec<Unit>,
    rtl: bool,
}
type PlanKey = (
    usize,
    bool,
    rustybuzz::Script,
    Option<&'static str>,
    usize,
    usize,
    bool,
    Option<bool>,
    Features,
);
thread_local! {
    /// Process-stable shaping plans reused across paragraphs on the current thread.
    static SHAPE_PLANS: std::cell::RefCell<std::collections::HashMap<PlanKey, ShapePlan>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}
fn shape_with_cached_plan(
    rtl: bool,
    language: Option<&'static str>,
    features: &'static [Feature],
    apart: bool,
    switches: (Option<bool>, Features),
    face: &'static Face<'static>,
    buf: UnicodeBuffer,
) -> rustybuzz::GlyphBuffer {
    let (kern, choices) = switches;
    let key: PlanKey = (
        std::ptr::from_ref(face) as usize,
        rtl,
        buf.script(),
        language,
        if features.is_empty() {
            0
        } else {
            features.as_ptr() as usize
        },
        features.len(),
        apart,
        kern,
        choices,
    );
    SHAPE_PLANS.with(|cell| {
        let mut plans = cell.borrow_mut();
        if plans.len() >= 256 && !plans.contains_key(&key) {
            plans.clear();
        }
        let plan = plans.entry(key).or_insert_with(|| {
            let mut all = features.to_vec();
            choices.append(&mut all);
            if let Some(on) = kern {
                all.push(Feature::new(
                    ttf_parser::Tag::from_bytes(b"kern"),
                    u32::from(on),
                    ..,
                ));
            }
            if apart {
                // One glyph for "ti" has no room inside for a gap.
                all.extend(
                    [b"liga", b"clig"]
                        .map(|tag| Feature::new(ttf_parser::Tag::from_bytes(tag), 0, ..)),
                );
            }
            ShapePlan::new(
                face,
                buf.direction(),
                Some(buf.script()),
                buf.language().as_ref(),
                &all,
            )
        });
        rustybuzz::shape_with_plan(face, plan, buf)
    })
}
/// Urdu is set in Nastaliq, which is never stretched with a kashida.
fn urdu(language: Option<&str>) -> bool {
    language.is_some_and(|lang| {
        lang.split(['-', '_'])
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("ur"))
    })
}
fn digit(c: char, base: u32) -> char {
    if base != 0 && c.is_ascii_digit() {
        char::from_u32(base + c as u32 - 48).unwrap_or(c)
    } else {
        c
    }
}
fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3100..=0x312f | 0x3400..=0x9fff |
        0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x323af)
}

impl Paragraph<'_> {
    /// The gap belongs to the boundary, so it disappears at a line break.
    fn boundary(&self, a: Unit, b: Unit) -> f32 {
        let opts = self.options;
        if !(opts.auto_space_de || opts.auto_space_dn)
            || a.style.object_width != 0.
            || b.style.object_width != 0.
        {
            return 0.;
        }
        let first = |v: Unit| self.text[v.start..v.end].chars().next().unwrap();
        let (x, y) = (first(a), first(b));
        let (east, other) = if is_cjk(x) {
            (a, y)
        } else if is_cjk(y) {
            (b, x)
        } else {
            return 0.;
        };
        if (opts.auto_space_de
            && other.is_alphabetic()
            && (other as u32 <= 0x024f || matches!(other as u32, 0x1e00..=0x1eff)))
            || (opts.auto_space_dn && other.is_ascii_digit())
        {
            east.style.size * 0.25
        } else {
            0.
        }
    }

    fn adjusted_width(&self, unit: Unit, own: f32, em: f32) -> f32 {
        let opts = self.options;
        if own == 0.
            || (!opts.balance_widths && opts.character_spacing == CharacterSpacing::Natural)
        {
            return own;
        }
        let ch = self.text[unit.start..unit.end].chars().next().unwrap();
        if opts.balance_widths
            && matches!(ch, ' ' | '\u{3000}')
            && unit.font.try_face().is_some_and(|f| f.is_monospaced())
        {
            return if ch == ' ' { em / 2. } else { em };
        }
        if opts.character_spacing != CharacterSpacing::Natural
            && "、。，．：；！？「」『』【】（）〈〉《》".contains(ch)
        {
            own.min(em / 2.)
        } else if opts.character_spacing == CharacterSpacing::PunctuationAndKana
            && matches!(ch,'ぁ'..='ゖ'|'ァ'..='ヺ')
        {
            own * 0.9
        } else {
            own
        }
    }

    /// The language of one unit: its own span's, else the paragraph's.
    fn language(&self, u: &Unit) -> Option<&'static str> {
        u.style.language.or(self.options.language)
    }
    /// The room added after each letter of this unit.
    fn gap(&self, u: &Unit) -> f32 {
        if self.text[u.start..u.end].chars().any(
            |c| matches!(c,'\u{600}'..='\u{8ff}'|'\u{fb50}'..='\u{fdff}'|'\u{fe70}'..='\u{feff}'),
        ) {
            return 0.;
        }
        self.options.letter_spacing + u.style.letter_spacing
    }
    /// Whether both can be shaped as one. Letters with a gap have no
    /// ligatures. Arabic ones stay joined.
    fn same_gap(&self, a: &Unit, b: &Unit) -> bool {
        let joins = |u: &Unit| {
            let letter = self.text[u.start..u.end].chars().next();
            letter.is_some_and(|c| get_joining_type(c) != NonJoining)
        };
        (self.gap(a) == 0.) == (self.gap(b) == 0.) || joins(a) && joins(b)
    }
    fn shape(&self, range: Range<usize>, stretch: &HashSet<usize>, hyphen: bool) -> Line {
        let mut resolved = self.units[range].to_vec();
        // L1 resets separators and preceding whitespace, including the line suffix.
        let base = if self.rtl { Level::rtl() } else { Level::ltr() };
        let mut reset = true;
        for v in resolved.iter_mut().rev() {
            let g = &self.text[v.start..v.end];
            if g.contains(['\n', '\r', '\t', '\u{c}']) {
                reset = true
            }
            if reset
                && g.chars().all(|c| {
                    c.is_whitespace() || matches!(c,'\u{2066}'..='\u{2069}'|'\u{202a}'..='\u{202e}')
                })
            {
                v.level = base
            } else {
                reset = false
            }
        }
        let units = &resolved[..];
        let mut line = Line {
            rtl: self.rtl,
            kashidas: stretch.len(),
            ..Default::default()
        };
        let (Some(first), Some(last)) = (units.first(), units.last()) else {
            return line;
        };
        line.range = first.start..last.end;
        let visible_end = first.start
            + self.text[line.range.clone()]
                .trim_end_matches(|c| {
                    matches!(c, '\n' | '\r' | '\u{c}')
                        || (c == ' ' && !self.options.retain_trailing_spaces)
                })
                .len();
        let mut runs: Vec<Range<usize>> = vec![];
        for (i, u) in units.iter().enumerate() {
            if i > 0
                && u.level == units[i - 1].level
                && u.font == units[i - 1].font
                && u.style.level_with(&units[i - 1].style)
                && u.scale == units[i - 1].scale
                && self.same_gap(u, &units[i - 1])
                && self.language(u) == self.language(&units[i - 1])
                && u.style.object_width == 0.
                && units[i - 1].style.object_width == 0.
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
            let context = &self.text[units[runs[index].start.saturating_sub(5)].start..u.start];
            #[cfg(test)]
            assert!(
                context.graphemes(true).take(6).count() <= 5,
                "unbounded pre-context"
            );
            buf.set_pre_context(context);

            let language = self.language(&u);
            if let Some(lang) = language.and_then(|s| s.parse().ok()) {
                buf.set_language(lang)
            }
            // Stretch at a legal join before shaping. The inserted stroke
            // shares the preceding cluster and never enters the saved text.
            let mut expansion = 0.;
            let mut first_join = true;
            for (at, v) in part.iter().enumerate() {
                for c in self.text[v.start..v.end].chars() {
                    let c = match c {
                        '\u{ad}' if hyphen && v.end == last.end => '-',
                        '\t' | '\n' | '\r' | '\u{c}' => ' ',
                        _ => v.style.letter(digit(c, v.digit_base)),
                    };
                    buf.add(c, v.start as u32);
                }
                let gap = self.options.letter_spacing + v.style.letter_spacing;
                if let Some(next) = part.get(at + 1).filter(|_| gap > 0. && !urdu(language)) {
                    let left = &self.text[v.start..v.end];
                    let right = &self.text[next.start..next.end];
                    let a = left.chars().next().unwrap();
                    let b = right.chars().next().unwrap();
                    if ('\u{600}'..='\u{6ff}').contains(&a)
                        && get_joining_type(a) == DualJoining
                        && matches!(get_joining_type(b), DualJoining | RightJoining)
                        && !left.contains('\u{200c}')
                        && !right.contains('\u{200c}')
                        && !(a == '\u{644}'
                            && matches!(b, '\u{622}'..='\u{625}' | '\u{627}' | '\u{671}'))
                    {
                        expansion += gap;
                        let step = (v.style.size * 0.25).max(0.5);
                        if first_join || expansion >= step * 0.5 {
                            first_join = false;
                            buf.add('\u{640}', v.start as u32);
                            expansion -= step;
                            line.kashidas += 1;
                        }
                    }
                }
                if stretch.contains(&v.start) {
                    buf.add('ـ', v.start as u32)
                }
                if hyphen && v.end == last.end && !self.text[v.start..v.end].ends_with('\u{ad}') {
                    buf.add('-', v.start as u32)
                }
            }
            let context = &self.text
                [part[part.len() - 1].end..units[(runs[index].end + 4).min(units.len() - 1)].end];
            #[cfg(test)]
            assert!(
                context.graphemes(true).take(6).count() <= 5,
                "unbounded post-context"
            );
            buf.set_post_context(context);
            buf.set_direction(if rtl {
                Direction::RightToLeft
            } else {
                Direction::LeftToRight
            });
            buf.guess_segment_properties();
            let Some(face) = u.font.try_buzz() else {
                continue;
            };
            grow(&mut line.metrics, line_metrics(&u.style, u.font));
            let (fit, rise) = fitted(&u.style, u.font);
            let fit = fit * u.scale;
            let lift = rise * u.scale * u.style.size + u.style.lift();
            let scale = u.style.size * fit / face.units_per_em() as f32;
            let apart = self.gap(&u) != 0. && buf.script() != rustybuzz::script::ARABIC;
            let features = self.options.features;
            let width_factor = f32::from(u.style.text_scale.unwrap_or(100).clamp(1, 600)) / 100.;
            let kern = u
                .style
                .kern
                .map(|n| n != 0 && u.style.size * 2. >= f32::from(n));
            let shaped = shape_with_cached_plan(
                rtl,
                language,
                features,
                apart,
                (kern, u.style.features),
                face,
                buf,
            );
            let mut advances = vec![0.; part.len()];
            let mut clusters = vec![false; part.len()];
            let infos = shaped.glyph_infos();
            // The advances of the letter so far, without its gap.
            let mut letter = 0.;
            for (at, (info, pos)) in infos.iter().zip(shaped.glyph_positions()).enumerate() {
                let byte = info.cluster as usize;
                let i = part.partition_point(|v| v.start <= byte).saturating_sub(1);
                let advance = if byte >= visible_end {
                    0.
                } else if let Some(gap) = part[i].tab_advance {
                    gap
                } else if u.style.object_width > 0. {
                    u.style.object_width
                } else {
                    // The gap comes once, after the marks of the letter: they
                    // are placed from where it ends.
                    let own = (pos.x_advance as f32 * scale * width_factor).max(0.);
                    let own = self.adjusted_width(part[i], own, u.style.size * fit * width_factor);
                    letter += own;
                    let hyphen = hyphen && byte == last.start;
                    let ends = infos.get(at + 1).is_none_or(|n| n.cluster != info.cluster);
                    let whole = if ends || hyphen {
                        std::mem::take(&mut letter)
                    } else {
                        0.
                    };
                    if whole > 0. {
                        let space = units
                            .get(runs[index].start + i + 1)
                            .map_or(0., |next| self.boundary(part[i], *next));
                        own + self.gap(&part[i]).max(-whole) + space
                    } else {
                        own
                    }
                };
                // Stacked Arabic marks can extend beyond the nominal ascender
                // even in the kit's expanded version of Alexandria.
                if u.font.is_alexandria() && (pos.y_offset != 0 || pos.x_advance == 0) {
                    if let Some(b) =
                        face.glyph_bounding_box(ttf_parser::GlyphId(info.glyph_id as u16))
                    {
                        let top = (f32::from(b.y_max) + pos.y_offset as f32) * scale + lift;
                        let bottom = -(f32::from(b.y_min) + pos.y_offset as f32) * scale - lift;
                        line.metrics.ascent = line.metrics.ascent.max(top);
                        line.metrics.baseline = line.metrics.ascent;
                        line.metrics.descent = line.metrics.descent.max(bottom);
                    }
                }
                if let Some(leader) = part[i].leader {
                    line.leaders
                        .push((line.width..line.width + advance, leader));
                }
                advances[i] += advance;
                clusters[i] = true;
                line.glyphs.push(Glyph {
                    font: u.font,
                    size: u.style.size,
                    fit,
                    width_factor,
                    id: info.glyph_id as u16,
                    byte,
                    x: line.width + pos.x_offset as f32 * scale * width_factor,
                    y: -(pos.y_offset as f32) * scale - lift,
                    advance,
                    span: part[i].span,
                    slant: u.style.italic && !u.font.italic(),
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
                    affinity: if rtl {
                        Affinity::Upstream
                    } else {
                        Affinity::Downstream
                    },
                    byte: if rtl { v.end } else { v.start },
                });
                x += advances[i];
                line.carets.push(Caret {
                    x,
                    affinity: if rtl {
                        Affinity::Downstream
                    } else {
                        Affinity::Upstream
                    },
                    byte: if rtl { v.start } else { v.end },
                });
            }
        }
        line
    }
    fn justify(&self, range: Range<usize>, line: &mut Line, hyphen: bool, available: f32) {
        let extra = available - line.width;
        if extra <= 0. {
            return;
        }
        let units = &self.units[range.clone()];
        let source = |v: Unit| &self.text[v.start..v.end];
        let letter = |v: Unit| source(v).chars().next().unwrap();
        let mut candidates = vec![];
        if self.options.kashida {
            for word in units.split(|u| !letter(*u).is_alphabetic()) {
                // The language is resolved for each word, so an Urdu run in
                // an Arabic paragraph is left alone and the Arabic around it
                // is still stretched.
                if word.len() < 2 || word.iter().any(|u| urdu(self.language(u))) {
                    continue;
                }
                let base: String = word.iter().map(|u| letter(*u)).collect();
                if base.contains("الله")
                    || base.contains("لله")
                    || base.contains("للہ")
                    || base.contains('ﷲ')
                {
                    continue;
                }
                let mut best = None;
                for i in (0..word.len() - 1).rev() {
                    let (a, b) = (word[i], word[i + 1]);
                    let (c, d) = (letter(a), letter(b));
                    if a.font != b.font
                        || a.level != b.level
                        || !a.style.level_with(&b.style)
                        || !('\u{600}'..='\u{6ff}').contains(&c)
                        || !('\u{600}'..='\u{6ff}').contains(&d)
                        || source(a).contains('\u{200c}')
                        || source(b).contains('\u{200c}')
                        || get_joining_type(c) != DualJoining
                        || !matches!(get_joining_type(d), DualJoining | RightJoining)
                        || c == 'ل' && "اأإآٱٲٳ".contains(d)
                        || i == 1 && base.starts_with("ال")
                    {
                        continue;
                    }
                    let final_pair = i + 2 == word.len();
                    let rank = if "سشصض".contains(c) {
                        0
                    } else if final_pair && "ةهحدذ".contains(d) {
                        1
                    } else if final_pair && "رزو".contains(d) {
                        2
                    } else if i > 0 && "كکگل".contains(c) {
                        3
                    } else {
                        4
                    };
                    if best.is_none_or(|(r, _)| rank < r) {
                        best = Some((rank, a))
                    }
                }
                if let Some((priority, a)) = best {
                    candidates.push((priority, a))
                }
            }
        }
        candidates.sort_by_key(|(priority, u)| (*priority, std::cmp::Reverse(u.start)));
        let mut stretch = HashSet::new();
        let mut remaining = extra * 0.75;
        for (_, a) in candidates {
            let Some(f) = a.font.try_face() else {
                continue;
            };
            let Some(w) = f.glyph_index('ـ').and_then(|id| f.glyph_hor_advance(id)) else {
                continue;
            };
            let size = a.style.size * fitted(&a.style, a.font).0 * a.scale;
            let width = w as f32 * size / f.units_per_em() as f32;
            if width <= remaining {
                stretch.insert(a.start);
                remaining -= width
            }
        }
        // Re-shaping may change kerning. Back off progressively with bounded work.
        while !stretch.is_empty() {
            let new = self.shape(range.clone(), &stretch, hyphen);
            if new.width <= available + 0.01 {
                *line = new;
                break;
            }
            let mut keys: Vec<_> = stretch.iter().copied().collect();
            keys.sort_unstable();
            for key in &keys[..keys.len().div_ceil(2)] {
                stretch.remove(key);
            }
        }
        let adjustable = |g: &Glyph| {
            if g.advance <= 0. || !self.text[g.byte..].starts_with(' ') {
                return false;
            }
            let at = units.partition_point(|u| u.start < g.byte);
            units
                .get(at)
                .is_some_and(|u| !u.style.mark && u.style.object_width == 0.)
        };
        let spaces: Vec<_> = line
            .glyphs
            .iter()
            .filter(|g| adjustable(g))
            .map(|g| g.x + g.advance)
            .collect();
        if !spaces.is_empty() && line.width < available {
            let step = (available - line.width) / spaces.len() as f32;
            for g in &mut line.glyphs {
                g.x += step * spaces.partition_point(|x| *x <= g.x + 0.001) as f32;
                if adjustable(g) {
                    g.advance += step
                }
            }
            for c in &mut line.carets {
                c.x += step * spaces.partition_point(|x| *x <= c.x + 0.001) as f32
            }
            line.width = available;
        }
    }
}
/// What the line is as high as for this text. Signs and emoji from a font of
/// their own keep the height of that one.
fn line_metrics(style: &Style, font: Font) -> Metrics {
    let own = font.metrics(style.size);
    let mut line = match style.asked {
        Some([ascent, descent, gap]) if font.is_arabic() || Some(font) == style.font.primary() => {
            Metrics {
                ascent: ascent * style.size,
                descent: descent * style.size,
                line_gap: gap * style.size,
                baseline: ascent * style.size,
                ..own
            }
        }
        _ => own,
    };
    // A picture stands on the line.
    if style.object_width == 0. && !style.fixed_line {
        line.ascent += style.raised.max(0.);
        line.baseline = line.ascent;
        line.descent += (-style.raised).max(0.);
    }
    line
}
/// How Arabic letters drawn in place of another font fit its line: their size
/// and how far they stand above the baseline, in ems.
///
/// The Arabic letters of Arial, Times New Roman and Calibri are smaller than
/// the bundled ones and stand a little higher, and so stay inside a lower
/// line. As they are, the dots of a final yeh would hang out of a shaded cell.
fn fitted(style: &Style, font: Font) -> (f32, f32) {
    /// From the baseline up to the hamza on an alef, and down to those dots.
    const LETTERS: [f32; 2] = [0.9, 0.434];
    let Some([ascent, descent, gap]) = style.asked else {
        return (1., 0.);
    };
    if !font.is_arabic() || Some(font) == style.font.primary() {
        return (1., 0.);
    }
    let below = descent + gap / 2.;
    let fit = ((ascent + gap + descent) / (LETTERS[0] + LETTERS[1])).clamp(0.7, 1.);
    (fit, (LETTERS[1] * fit - below).clamp(0., 0.15))
}
fn grow(line: &mut Metrics, font: Metrics) {
    line.ascent = line.ascent.max(font.ascent);
    line.baseline = line.ascent;
    line.descent = line.descent.max(font.descent);
    line.line_gap = line.line_gap.max(font.line_gap);
    line.underline = line.underline.max(font.underline);
    line.underline_thickness = line.underline_thickness.max(font.underline_thickness);
}
/// Byte ranges of left-to-right units inside a right-to-left paragraph whose
/// source records a direction for every run.
///
/// Word resolves punctuation by the direction of its own run. A
/// run without the right-to-left property that holds no right-to-left letter
/// is therefore a left-to-right unit, so "50%" keeps its sign on the right.
/// Each run is judged on its own text: what the runs beside it hold does not
/// change it. Units join across the plain runs of spaces or punctuation
/// between them, and a number takes the signs written directly against it
/// ("50" then "%" in a second run) as it would inside one run.
///
/// The spaces at the ends of a unit are no part of it. Nothing in the file
/// gives them a direction (ISO/IEC 29500-1, 17.3.2.30: only `w:rtl` does), so
/// they take that of the text on both sides, or else of the paragraph. As a
/// part of the unit, the space after a Latin word would stand before it.
fn ltr_runs(text: &str, spans: &[Span]) -> Vec<Range<usize>> {
    use unicode_bidi::{bidi_class, BidiClass::*};
    // Runs in text order, with the text outside every span as plain runs.
    // Spans of one source run are one piece.
    let mut pieces: Vec<(Range<usize>, bool, u32)> = vec![];
    let mut pos = 0;
    for s in spans {
        if pos < s.range.start {
            pieces.push((pos..s.range.start, false, 0))
        }
        pos = s.range.end;
        let (rtl, run) = (s.style.rtl || s.style.mark, s.style.run);
        let joined = pieces.last_mut().is_some_and(|last| {
            let same = run != 0 && last.2 == run && last.1 == rtl;
            if same {
                last.0.end = pos
            }
            same
        });
        if !joined && !s.range.is_empty() {
            pieces.push((s.range.clone(), rtl, run))
        }
    }
    if pos < text.len() {
        pieces.push((pos..text.len(), false, 0))
    }
    let mut out: Vec<Range<usize>> = vec![];
    let mut open: Option<Range<usize>> = None;
    for (r, rtl, _) in &pieces {
        // 0: right-to-left or holding a right-to-left letter or a paragraph
        // separator, 1: spaces and punctuation only, 2: left-to-right.
        let mut kind = if *rtl { 0 } else { 1 };
        for c in text[r.clone()].chars() {
            if kind == 0 {
                break;
            }
            match bidi_class(c) {
                R | AL | B => kind = 0,
                L | EN => kind = 2,
                _ => (),
            }
        }
        match kind {
            2 => {
                if let Some(unit) = &mut open {
                    unit.end = r.end
                } else {
                    open = Some(r.clone())
                }
            }
            // Joins the unit only if a left-to-right run follows.
            1 => (),
            _ => out.extend(open.take()),
        }
    }
    out.extend(open);
    for unit in &mut out {
        let inside = &text[unit.clone()];
        let (start, end) = (
            inside.len() - inside.trim_start().len(),
            inside.trim_end().len(),
        );
        *unit = unit.start + start..unit.start + end
    }
    // A sign written against a number belongs to it whichever plain run holds it.
    let plain = |at: usize| {
        let i = pieces.partition_point(|p| p.0.end <= at);
        pieces.get(i).is_some_and(|p| !p.1 && p.0.contains(&at))
    };
    let number = |c: Option<char>| c.is_some_and(|c| bidi_class(c) == EN);
    for i in 0..out.len() {
        let floor = if i > 0 { out[i - 1].end } else { 0 };
        let ceiling = out.get(i + 1).map_or(text.len(), |next| next.start);
        let unit = &mut out[i];
        if number(text[unit.clone()].chars().next_back()) {
            while let Some(c) = text[unit.end..].chars().next() {
                if bidi_class(c) != ET || !plain(unit.end) || unit.end >= ceiling {
                    break;
                }
                unit.end += c.len_utf8()
            }
        }
        if number(text[unit.clone()].chars().next()) {
            while let Some(c) = text[..unit.start].chars().next_back() {
                let at = unit.start - c.len_utf8();
                if bidi_class(c) != ET || !plain(at) || at < floor {
                    break;
                }
                unit.start = at
            }
        }
    }
    out
}
/// Normalize a proofing tag without keeping document strings in the registry.
#[cfg(not(target_arch = "wasm32"))]
pub fn hyphen_language(tag: &str) -> &'static str {
    let code = tag.to_ascii_lowercase().replace('_', "-");
    let primary = code.split('-').next().unwrap_or_default();
    match code.as_str() {
        "en-gb" => "en-gb",
        _ => match primary {
            "en" => "en-us",
            "de" => "de-1996",
            "el" => "el-monoton",
            _ => Language::try_from_code(primary).map_or("und", |lang| lang.code()),
        },
    }
}

/// Normalize a proofing tag on wasm32 without embedding desktop hyphenation corpora.
#[cfg(target_arch = "wasm32")]
pub fn hyphen_language(tag: &str) -> &'static str {
    let code = tag.to_ascii_lowercase().replace('_', "-");
    let primary = code.split('-').next().unwrap_or_default();
    match code.as_str() {
        "en-gb" => "en-gb",
        _ => match primary {
            "en" => "en-us",
            "de" => "de-1996",
            "el" => "el-monoton",
            "af" => "af",
            "be" => "be",
            "bg" => "bg",
            "bn" => "bn",
            "ca" => "ca",
            "cop" => "cop",
            "cs" => "cs",
            "cu" => "cu",
            "cy" => "cy",
            "da" => "da",
            "es" => "es",
            "et" => "et",
            "eu" => "eu",
            "fi" => "fi",
            "fr" => "fr",
            "fur" => "fur",
            "ga" => "ga",
            "gl" => "gl",
            "grc" => "grc",
            "gu" => "gu",
            "hi" => "hi",
            "hr" => "hr",
            "hsb" => "hsb",
            "hu" => "hu",
            "hy" => "hy",
            "ia" => "ia",
            "id" => "id",
            "is" => "is",
            "it" => "it",
            "ka" => "ka",
            "kn" => "kn",
            "la" => "la",
            "lt" => "lt",
            "lv" => "lv",
            "ml" => "ml",
            "mn" => "mn",
            "mr" => "mr",
            "mul" => "mul",
            "nb" => "nb",
            "nl" => "nl",
            "nn" => "nn",
            "oc" => "oc",
            "or" => "or",
            "pa" => "pa",
            "pl" => "pl",
            "pms" => "pms",
            "pt" => "pt",
            "rm" => "rm",
            "ro" => "ro",
            "ru" => "ru",
            "sa" => "sa",
            "sh" => "sh",
            "sk" => "sk",
            "sl" => "sl",
            "sv" => "sv",
            "ta" => "ta",
            "te" => "te",
            "th" => "th",
            "tk" => "tk",
            "tr" => "tr",
            "uk" => "uk",
            "zh" => "zh",
            _ => "und",
        },
    }
}

fn arabic_letter(c: char) -> bool {
    matches!(c as u32, 0x600..=0x6ff | 0x750..=0x77f | 0x870..=0x8ff | 0xfb50..=0xfdff |
        0xfe70..=0xfeff | 0x10ec0..=0x10eff | 0x1ee00..=0x1eeff)
}

#[cfg(target_arch = "wasm32")]
fn dictionary_breaks(_p: &Paragraph<'_>, _breaks: &mut [u8]) {}

#[cfg(not(target_arch = "wasm32"))]
fn dictionary_breaks(p: &Paragraph<'_>, breaks: &mut [u8]) {
    // The finite set of embedded dictionaries is loaded only as encountered.
    thread_local! {
        static DICTS: std::cell::RefCell<std::collections::HashMap<Language,Option<Standard>>> = Default::default();
    }
    DICTS.with_borrow_mut(|dicts| {
        let mut at = 0;
        for (i, w) in p.text.unicode_word_indices() {
            if w.len() > 160 || w.contains('\u{ad}') || w.chars().any(arabic_letter) {
                continue;
            }
            while at + 1 < p.units.len() && p.units[at].end <= i {
                at += 1;
            }
            let code = p.language(&p.units[at]).unwrap_or("en-us");
            let Some(lang) = Language::try_from_code(code)
                .or_else(|| Language::try_from_code(hyphen_language(code)))
            else {
                continue;
            };
            let dict = dicts
                .entry(lang)
                .or_insert_with(|| Standard::from_embedded(lang).ok());
            if let Some(dict) = dict {
                for j in dict.hyphenate(w).breaks {
                    if j > 0 && j < w.len() && w.is_char_boundary(j) {
                        breaks[i + j] = 3;
                    }
                }
            }
        }
    });
}

fn dash_width(u: Unit) -> f32 {
    let Some(face) = u.font.try_face() else {
        return u.style.size;
    };
    let advance = face
        .glyph_index('-')
        .and_then(|id| face.glyph_hor_advance(id))
        .unwrap_or_default();
    f32::from(advance)
        * u.style.size
        * fitted(&u.style, u.font).0
        * u.scale
        * f32::from(u.style.text_scale.unwrap_or(100).clamp(1, 600))
        / (100. * f32::from(face.units_per_em()))
        + u.style.letter_spacing.max(0.)
}

pub fn layout(text: &str, spans: &[Span], options: Options) -> Result<Vec<Line>, Error> {
    layout_with_tabs(text, spans, options, &[])
}

/// Lay out one paragraph using custom tab stop positions (in points from line start).
pub fn layout_with_tabs(
    text: &str,
    spans: &[Span],
    options: Options,
    tab_stops: &[f32],
) -> Result<Vec<Line>, Error> {
    let stops: Vec<_> = tab_stops
        .iter()
        .map(|&position| TabStop {
            position,
            alignment: TabAlignment::Left,
            leader: None,
        })
        .collect();
    layout_with_stops(text, spans, options, &stops)
}

/// Lay out with sorted directional stops, measured from the unindented line.
pub fn layout_with_stops(
    text: &str,
    spans: &[Span],
    options: Options,
    tab_stops: &[TabStop],
) -> Result<Vec<Line>, Error> {
    layout_beside(text, spans, options, tab_stops, &[])
}

/// Lay out beside something that takes room from the lines: `narrower` says
/// how much from each, from the first on.
pub fn layout_beside(
    text: &str,
    spans: &[Span],
    options: Options,
    tab_stops: &[TabStop],
    narrower: &[f32],
) -> Result<Vec<Line>, Error> {
    if text.len() > options.limits.bytes.min(262144)
        || spans.len() > options.limits.spans.min(32768)
        || options.max_lines == 0
    {
        return Err(Error::Limit);
    }
    if !options.width.is_finite()
        || options.width <= 0.
        || !(1.0..=4096.).contains(&options.tab_width)
        || !(-512.0..=512.).contains(&options.letter_spacing)
    {
        return Err(Error::InvalidWidth);
    }
    let mut prev = 0;
    for s in spans {
        if s.range.start < prev
            || text.get(s.range.clone()).is_none()
            || !(1.0..=MAX_SIZE).contains(&s.style.size)
            || !(0.0..=4096.).contains(&s.style.object_width)
            || !(-512.0..=512.).contains(&s.style.raised)
        {
            return Err(Error::InvalidSpan);
        }
        prev = s.range.end
    }
    let base = options.rtl.unwrap_or_else(|| {
        unicode_bidi::BidiInfo::new(text, None)
            .paragraphs
            .first()
            .is_some_and(|p| p.level.is_rtl())
    });
    let ltr = if base && options.directed_runs {
        ltr_runs(text, spans)
    } else {
        vec![]
    };
    let mut ltr = ltr.into_iter().peekable();
    let mut units = vec![];
    let mut positions = vec![];
    let mut display = String::new();
    // The embedding opened for the current run, and the explicit marks the
    // run text has opened itself (true for an isolate).
    let mut embedded = None;
    let mut literal: Vec<bool> = vec![];
    let close = |display: &mut String, literal: &mut Vec<bool>| {
        while let Some(isolate) = literal.pop() {
            display.push(if isolate { '\u{2069}' } else { '\u{202c}' })
        }
    };
    let mut arabic = options.rtl.unwrap_or(true);
    // The span and source run of the previous grapheme.
    let mut run: Option<(Option<usize>, u32)> = None;
    let mut mark = false;
    for (start, g) in text.grapheme_indices(true) {
        if g.len() > options.limits.grapheme.min(4096) {
            return Err(Error::Limit);
        }
        let index = spans.partition_point(|s| s.range.end <= start);
        let matched = spans.get(index).filter(|s| s.range.contains(&start));
        let style = matched.map_or_else(Style::default, |s| s.style);
        // Explicit marks typed into a run end with it. An override left open
        // in one run would otherwise reverse the runs after it.
        let here = (matched.map(|_| index), style.run);
        if run.is_some_and(|prev| {
            prev.0 != here.0 && (here.1 == 0 || prev.1 != here.1 || prev.0.and(here.0).is_none())
        }) {
            close(&mut display, &mut literal)
        }
        run = Some(here);
        // The signs of a number take the direction of the paragraph, whatever
        // the text after it is.
        if mark && !style.mark {
            display.push(if base { '\u{200f}' } else { '\u{200e}' })
        }
        mark = style.mark;
        while ltr.peek().is_some_and(|r| r.end <= start) {
            ltr.next();
        }
        let separator = g
            .chars()
            .any(|c| unicode_bidi::bidi_class(c) == unicode_bidi::BidiClass::B);
        // An embedding, unlike an isolate, participates in surrounding neutral
        // resolution. A run in the paragraph direction needs none: nesting it
        // would lift it above the numbers and Latin words between such runs
        // and reverse the clause.
        let embed = if separator || style.mark {
            None
        } else if style.rtl {
            (!base).then_some('\u{202b}')
        } else {
            ltr.peek()
                .is_some_and(|r| r.contains(&start))
                .then_some('\u{202a}')
        };
        if embed != embedded {
            close(&mut display, &mut literal);
            if embedded.is_some() {
                display.push('\u{202c}')
            }
            display.extend(embed);
            embedded = embed;
        }
        let first = g.chars().next().unwrap();
        if first.is_alphabetic() {
            arabic = matches!(unicode_bidi::bidi_class(first), unicode_bidi::BidiClass::AL)
        }
        let digit_base = if options.eastern_digits && arabic && style.symbols.is_none() {
            if style
                .language
                .or(options.language)
                .is_some_and(|s| s.starts_with("fa"))
            {
                0x6f0
            } else {
                0x660
            }
        } else {
            0
        };
        let offset = display.len();
        positions.push(offset);
        for c in g.chars() {
            // Keep balanced marks. A closing mark with nothing of its own to
            // close would end the run embedding, so it becomes a boundary neutral.
            let keep = match c {
                '\u{202a}' | '\u{202b}' | '\u{202d}' | '\u{202e}' | '\u{2066}'..='\u{2068}' => {
                    literal.len() < 32 && {
                        literal.push(c >= '\u{2066}');
                        true
                    }
                }
                '\u{202c}' => literal.last() == Some(&false) && literal.pop().is_some(),
                '\u{2069}' => literal
                    .iter()
                    .rposition(|isolate| *isolate)
                    .is_some_and(|i| {
                        literal.truncate(i);
                        true
                    }),
                _ => true,
            };
            display.push(if keep {
                digit(c, digit_base)
            } else {
                '\u{200b}'
            })
        }
        if separator {
            literal.clear()
        }
        units.push(Unit {
            tab_advance: None,
            leader: None,
            start,
            end: start + g.len(),
            digit_base,
            span: matched.map(|_| index),
            style,
            scale: style.scale(g),
            level: Level::ltr(),
            font: {
                let text = &display[offset..];
                // U+00AD is invisible until a break. Select the face for the
                // dash that shape() will draw and dash_width() will measure.
                if text == "\u{ad}" {
                    style.font.fallback("-")?
                } else if text.chars().all(|c| style.letter(c) == c) {
                    style.font.fallback(text)?
                } else {
                    let shown: String = text.chars().map(|c| style.letter(c)).collect();
                    style.font.fallback(&shown)?
                }
            },
        });
    }
    close(&mut display, &mut literal);
    if embedded.is_some() {
        display.push('\u{202c}')
    }
    let bidi = BidiInfo::new(
        &display,
        Some(if base { Level::rtl() } else { Level::ltr() }),
    );
    for (u, i) in units.iter_mut().zip(positions) {
        u.level = bidi.levels[i]
    }
    let rtl = base;
    let mut p = Paragraph {
        text,
        options,
        units,
        rtl,
    };
    let units = &p.units;
    let empty = HashSet::new();
    let mut full = p.shape(0..units.len(), &empty, false);
    if units.is_empty() {
        let style = spans.first().map_or_else(Style::default, |s| s.style);
        full.metrics = style.font.try_metrics(style.size).ok_or(Error::Font)?;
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
        dictionary_breaks(&p, &mut breaks);
    }
    // Only a selected discretionary break draws a dash. Never select one
    // adjacent to Arabic, even when the source contains a soft hyphen.
    for (i, u) in units.iter().enumerate() {
        if text[u.start..u.end].ends_with('\u{ad}') && i + 1 < units.len() {
            let adjacent = &text[units[i.saturating_sub(1)].start..units[i + 1].end];
            breaks[u.end] = if adjacent.chars().any(arabic_letter) {
                0
            } else {
                4
            };
        }
    }
    let gaps: Vec<_> = if options.auto_space_de || options.auto_space_dn {
        units
            .windows(2)
            .map(|pair| p.boundary(pair[0], pair[1]))
            .collect()
    } else {
        Vec::new()
    };
    let mut consecutive = 0u16;
    tracing::trace!(
        units = units.len(),
        automatic = options.hyphenate,
        "breaking paragraph"
    );
    let mut lines = vec![];
    let mut start = 0;
    while start < p.units.len() {
        let units = &mut p.units;
        let taken = narrower.get(lines.len()).copied().unwrap_or(0.);
        let available = if start == 0 {
            (options.width - options.first_line_indent - taken).max(1.)
        } else {
            (options.width - taken).max(1.)
        };
        let mut end = start;
        let mut best = start;
        let mut last_word_end = None;
        let mut chosen_dash = false;
        let mut width = 0.;
        while end < units.len() {
            let u = units[end];
            if text[u.start..u.end].starts_with('\t') {
                // Measure the following field before deciding whether it fits.
                // Its visual edge is mirrored for RTL, but numbers still run LTR.
                let indent = if start == 0 {
                    options.first_line_indent
                } else {
                    0.
                };
                let cursor = width + indent;
                let next = tab_stops.partition_point(|s| s.position <= cursor + 0.01);
                let stop = tab_stops[next..]
                    .iter()
                    .find(|s| s.alignment != TabAlignment::Bar);
                let gap = if let Some(stop) = stop {
                    let mut field = 0.;
                    let mut decimal = None;
                    for v in &units[end + 1..] {
                        let ch = &text[v.start..v.end];
                        if ch.starts_with(['\t', '\n', '\r', '\u{c}']) {
                            break;
                        }
                        // A comma before a group of three digits belongs to
                        // the integer (1,234). Keep decimal commas in 123,45.
                        let grouping = ch.starts_with(',')
                            && text[v.end..]
                                .chars()
                                .take(4)
                                .take_while(char::is_ascii_digit)
                                .count()
                                == 3;
                        if !grouping && ch.starts_with(['.', ',', '٫']) {
                            decimal = Some(field);
                        }
                        field += widths[v.start];
                    }
                    let offset = match stop.alignment {
                        TabAlignment::Right => field,
                        TabAlignment::Center => field * 0.5,
                        TabAlignment::Decimal => {
                            decimal.map_or(if rtl { 0. } else { field }, |before| {
                                if rtl {
                                    field - before
                                } else {
                                    before
                                }
                            })
                        }
                        _ => 0.,
                    };
                    (stop.position - cursor - offset).max(0.)
                } else {
                    options.tab_width - cursor.rem_euclid(options.tab_width)
                };
                // A stop behind the cursor was skipped above. If the stop
                // is ahead but its aligned field overlaps the preceding text,
                // keep a visible separator instead of joining two numbers.
                // The first shaping pass measures the tab as a normal space
                // in its run. Keep that width intact if wrapping retries it.
                units[end].tab_advance = Some(gap.max(widths[u.start]).max(2.));
                units[end].leader = stop.and_then(|s| s.leader);
            }
            let advance = units[end].tab_advance.unwrap_or(widths[u.start]);
            if end > start
                && !text[u.start..u.end].starts_with([' ', '\n', '\r', '\u{c}'])
                && width + advance - gaps.get(end).copied().unwrap_or(0.) > available + 0.001
            {
                if best > start {
                    end = best
                }
                break;
            }
            width += advance;
            end += 1;
            let b = breaks[u.end];
            if b == 2 {
                break;
            }
            if b == 1 {
                last_word_end = Some(width);
                best = end;
                chosen_dash = false;
            } else if b == 3 || b == 4 {
                let allowed = b == 4
                    || ((options.consecutive_hyphen_limit == 0
                        || consecutive < options.consecutive_hyphen_limit)
                        && last_word_end.is_none_or(|w| available - w > options.hyphenation_zone));
                if allowed && width + dash_width(u) <= available {
                    best = end;
                    chosen_dash = true;
                }
            }
        }
        let last = units[end - 1];
        let b = breaks[last.end];
        let hyphen = end < units.len() && end == best && chosen_dash;
        consecutive = if hyphen {
            consecutive.saturating_add(1)
        } else {
            0
        };
        let mut line = p.shape(start..end, &empty, hyphen);
        let units = &p.units;
        if end < units.len() && lines.len() + 1 == options.max_lines {
            line.truncated = true;
            if options.ellipsis {
                let font = units[start].style.font.fallback("…")?;
                let face = font.try_face().ok_or(Error::Font)?;
                if let Some(id) = face.glyph_index('…') {
                    let size = units[start].style.size;
                    let width_factor =
                        f32::from(units[start].style.text_scale.unwrap_or(100).clamp(1, 600))
                            / 100.;
                    let advance =
                        face.glyph_hor_advance(id).unwrap_or_default() as f32 * size * width_factor
                            / face.units_per_em() as f32;
                    while end > start
                        && text[units[end - 1].start..units[end - 1].end]
                            .trim()
                            .is_empty()
                    {
                        end -= 1;
                    }
                    let mut w = p.shape(start..end, &empty, false).width;
                    while end > start && w + advance > available {
                        end -= 1;
                        w -= widths[units[end].start]
                    }
                    line = p.shape(start..end, &empty, false);
                    if end == start {
                        line.range = units[start].start..units[start].start
                    }
                    let glyph = Glyph {
                        font,
                        size,
                        fit: 1.,
                        width_factor,
                        id: id.0,
                        byte: line.range.end,
                        x: if rtl { 0. } else { line.width },
                        y: 0.,
                        advance,
                        span: units[start].span,
                        slant: units[start].style.italic && !font.italic(),
                    };
                    if rtl {
                        for g in &mut line.glyphs {
                            g.x += advance
                        }
                        for c in &mut line.carets {
                            c.x += advance
                        }
                        line.glyphs.insert(0, glyph)
                    } else {
                        line.glyphs.push(glyph)
                    }
                    line.width += advance;
                    line.truncated = true;
                    grow(&mut line.metrics, font.metrics(size));
                }
            }
            lines.push(line);
            break;
        }
        let manual = options.expand_shift_return && text[last.start..last.end].ends_with('\n');
        if options.justify && (b != 2 || manual) && !text[line.range.clone()].contains('\t') {
            p.justify(start..end, &mut line, hyphen, available)
        }
        lines.push(line);
        start = end;
    }
    Ok(lines)
}

/// Measure the first line, optionally eliding overflowing content.
pub fn measure(text: &str, spans: &[Span], mut options: Options) -> Result<Line, Error> {
    options.max_lines = 1;
    Ok(layout(text, spans, options)?.remove(0))
}

/// Unicode word ranges, including combining marks and internal apostrophes.
pub fn word_ranges(text: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    text.unicode_word_indices()
        .map(|(start, word)| start..start + word.len())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn font_bytes(file: &str) -> Vec<u8> {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("fonts")
                .join(file),
        )
        .unwrap()
    }

    fn register_base() -> (Font, Font) {
        let db = FontRegistry::default();
        // Register in reverse order to exercise name-based fallback.
        let arabic = db
            .register(
                "Noto Naskh Arabic",
                400,
                false,
                &font_bytes("NotoNaskhArabic.ttf"),
                0,
            )
            .unwrap();
        let latin = db
            .register("Carlito", 400, false, &font_bytes("Carlito-Regular.ttf"), 0)
            .unwrap();
        assert_eq!(db.resolve("carlito", 400, false), latin);
        assert_eq!(db.resolve("Noto Naskh Arabic", 400, false), arabic);
        (latin, arabic)
    }

    #[test]
    fn runtime_pack_matches_default_shaping() {
        let (latin, arabic) = register_base();
        for (text, font) in [("A12", latin), ("سَلَام", arabic)] {
            let span = Span {
                range: 0..text.len(),
                style: Style {
                    font,
                    ..Style::default()
                },
            };
            let actual = measure(text, &[span], Options::default()).unwrap();
            let default = measure(text, &[], Options::default()).unwrap();
            let positions = |line: &Line| {
                line.glyphs
                    .iter()
                    .map(|g| (g.id, g.byte, g.x, g.y, g.advance))
                    .collect::<Vec<_>>()
            };
            assert_eq!(positions(&actual), positions(&default));
            assert_eq!(actual.metrics.ascent, default.metrics.ascent);
            assert_eq!(actual.metrics.descent, default.metrics.descent);
            assert!(actual.glyphs.iter().all(|g| g.font == font));
            let ids: Vec<_> = actual.glyphs.iter().map(|g| g.id).collect();
            if font == latin {
                assert_eq!(ids, [3, 400, 401]);
                assert_eq!(actual.width, (1185. + 2. * 1038.) * 12. / 2048.);
            } else {
                assert!(actual.rtl);
                assert_eq!(ids, [72, 11, 380, 69, 380, 35]);
                assert!((actual.width - 1757. * 12. / 1000.).abs() < 0.001);
                assert_eq!(actual.glyphs.iter().filter(|g| g.advance == 0.).count(), 2);
            }
        }
        #[cfg(not(feature = "bundled-fonts"))]
        {
            assert!(std::ptr::eq(
                Font::resolve("Calibri", false, false).try_face().unwrap(),
                latin.try_face().unwrap(),
            ));
            assert!(std::ptr::eq(
                Font::resolve("Noto Naskh Arabic", false, false)
                    .try_face()
                    .unwrap(),
                arabic.try_face().unwrap(),
            ));
            let mixed = measure("العَرَبِيَّة A12 ٣٤", &[], Options::default()).unwrap();
            assert!(mixed.glyphs.iter().all(|g| g.id != 0));
            assert!(mixed.glyphs.iter().any(|g| g.font == latin));
            assert!(mixed.glyphs.iter().any(|g| g.font == arabic));
        }
    }

    #[test]
    fn short_context() {
        register_base();
        layout(&"aس".repeat(500), &[], Options::default()).unwrap();
    }
    #[test]
    fn registered_weight() {
        register_base();
        let db = FontRegistry::default();
        for i in 0..2 {
            let font = db
                .register(
                    &format!("Test{i}"),
                    400,
                    false,
                    &font_bytes("Carlito-Regular.ttf"),
                    0,
                )
                .unwrap();
            assert_eq!(
                font.fallback("س").unwrap(),
                Font::resolve("Noto Naskh Arabic", false, false)
                    .primary()
                    .unwrap()
            )
        }
    }
}
