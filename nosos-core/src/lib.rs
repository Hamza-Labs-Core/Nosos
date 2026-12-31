// SPDX-License-Identifier: MPL-2.0
//! Bounded office package reader and paginated document model. Geometry is in points.
pub mod artwork;
mod drawing;
pub mod embedded;
pub use patch::{automation, compare};
pub mod edit;
mod equation;
mod error;
mod flat;
mod format;
#[cfg(not(target_arch = "wasm32"))]
pub mod hub;
mod layout;
mod legacy;
pub mod mail;
mod mark;
mod markdown;
pub mod merge;
mod text_frame;
pub use text_frame::TextFrame;
#[cfg(not(target_arch = "wasm32"))]
mod new_name;
mod numbering;
mod package;
mod parse;
mod patch;
pub use patch::{controls, organizer, scholar};
pub mod plain;
pub mod properties;
pub mod review;
pub mod rtf;
#[cfg(not(target_arch = "wasm32"))]
pub mod store;
pub mod table;
mod theme;
pub mod typography;
mod vml;
pub mod write;
pub use equation::Equation;
pub use error::{error_kind, ErrorKind, ERROR_KINDS};
pub use format::{parse_as, parse_text, DocumentFormat, TextFile};
pub use layout::*;
pub use mark::MarkLook;
pub use markdown::parse_markdown;
pub use nosos_text::{Script, SymbolFont};
pub use parse::{
    parse,
    styles::{Style, StyleKind, Styles, NO_STYLE},
};
pub use patch::pages::Story;
pub use patch::pages::{add_document_comment, set_restriction, Comment};
use std::sync::Arc;
pub use theme::{ThemeColor, ThemeNames};
pub type Result<T> = std::result::Result<T, &'static str>;
pub type Color = [u8; 3];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageDesign {
    pub paper: Option<Color>,
    pub border: Option<Color>,
    pub watermark: Option<Watermark>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Watermark {
    Text(Arc<str>),
    Picture(Arc<[u8]>),
}
impl PageDesign {
    pub fn rgb([r, g, b]: Color) -> String {
        format!("{r:02X}{g:02X}{b:02X}")
    }
}
/// Whether the input has an OLE compound file signature. After a successful
/// parse this identifies an imported binary Word file, even if renamed.
pub fn is_compound_file(bytes: &[u8]) -> bool {
    legacy::matches(bytes)
}
/// The smallest and the largest size of text, in points, as in Word.
pub const SIZES: [f32; 2] = [1., 1638.];
/// What a file says about checking the spelling of some text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Proofing {
    /// The language of Latin text in it, such as `en-GB`.
    pub latin: Option<Arc<str>>,
    /// The language of Arabic and other complex text in it, such as `ar-SA`.
    pub complex: Option<Arc<str>>,
    /// East Asian text (Word eastAsia, ODF language-asian).
    pub east_asia: Option<Arc<str>>,
    /// It is not to be checked (`w:noProof`), such as a name or some code.
    pub off: bool,
}

/// A sign the file names by a font and the code it has there (`w:sym`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Sign {
    pub font: Arc<str>,
    pub code: Arc<str>,
    /// The character that stands for it in the text.
    pub shown: char,
}

/// A zero-width boundary in the paragraph's UTF-8 text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkBoundary {
    pub name: Arc<str>,
    pub offset: usize,
    /// None for a point, true for a range start, false for its end.
    pub start: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct Format {
    pub features: nosos_text::Features,
    pub effects: Option<Arc<typography::Effects>>,
    pub art: Option<typography::Warp>,
    pub ruby: Option<Arc<typography::Ruby>>,
    pub emphasis: Option<typography::Emphasis>,
    pub anchors: Option<Arc<Vec<BookmarkBoundary>>>,
    /// An editable formula occupying a single object replacement character.
    pub equation: Option<Arc<Equation>>,
    /// The sign that [`Sign::shown`] is in this text. Any other character in
    /// it is what it is.
    pub symbol: Option<Arc<Sign>>,
    pub cs_font: Arc<str>,
    pub western_font: Arc<str>,
    pub cs_size: Option<f32>,
    pub cs_bold: Option<bool>,
    pub cs_italic: Option<bool>,
    pub bold_set: bool,
    pub hidden: bool,
    /// Identifies a Word column break, including legacy runs stored as a newline.
    pub column_break: bool,
    pub language: Option<&'static str>,
    /// The languages to check the spelling in.
    pub proofing: Option<Arc<Proofing>>,
    pub level: usize,
    pub indent: [f32; 3],
    pub spacing: [Option<f32>; 3],
    /// The space before and after is left to the program that shows the file
    /// (`w:beforeAutospacing`, `w:afterAutospacing`), whatever `spacing` says.
    pub auto_spacing: [bool; 2],
    pub note: Option<Arc<str>>,
    /// A note with an editable plain body and a generated citation.
    pub numbered_note: bool,
    /// Cached heading index, distinct from a list of illustrations.
    pub contents: bool,
    /// A comment reference in the body, in document order.
    pub comment_reference: bool,
    pub font: Arc<str>,
    pub size: Option<f32>,
    pub color: Option<Color>,
    pub highlight: Option<Color>,
    /// Background of the text (`w:rPr/w:shd`), under any highlight.
    pub shade: Option<Color>,
    pub run_border: Option<Border>,
    pub pattern: Option<Arc<Pattern>>,
    /// Shading and borders of the paragraph (`w:pPr/w:shd`, `w:pPr/w:pBdr`).
    pub frame: Option<Arc<Frame>>,
    /// Word paragraph positioning and drop capitals (w:framePr).
    pub text_frame: Option<Arc<TextFrame>>,
    /// What the font, colour and shading of the text are called in the
    /// theme of the file, so that a save can name them the same way.
    pub theme: Option<Arc<ThemeNames>>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub underline_kind: Option<Arc<str>>,
    pub underline_color: Option<Color>,
    /// Percentage of nominal width. None uses the font's natural width.
    pub text_scale: Option<u16>,
    /// Minimum font size in half points for pair kerning. Zero disables it.
    pub kern: Option<u16>,
    pub strike: bool,
    /// Struck through with two lines (`w:dstrike`), in place of one.
    pub double_strike: bool,
    /// Superscript or subscript (`w:vertAlign`).
    pub script: Script,
    /// How far the text is raised, or lowered below 0, in points
    /// (`w:position`).
    pub raised: f32,
    /// Shown in capitals (`w:caps`). The text itself stays as it is written.
    pub caps: bool,
    /// Shown in small capitals (`w:smallCaps`). `caps` goes before it.
    pub small_caps: bool,
    pub rtl: bool,
    pub bidi: Option<bool>,
    pub align: Arc<str>,
    pub heading: u8,
    pub keep: bool,
    /// All lines of the paragraph are on one page (`w:keepLines`).
    pub keep_lines: bool,
    pub page_break: bool,
    pub break_after: bool,
    pub hyphenate: bool,
    pub suppress_auto_hyphens: Option<bool>,
    pub suppress_line_numbers: Option<bool>,
    pub auto_space_de: Option<bool>,
    pub auto_space_dn: Option<bool>,
    /// Alignment in the hanging space, only on a generated marker.
    pub marker_alignment: MarkerAlignment,
    pub eastern: bool,
    pub list: Arc<str>,
    /// The address a link leads to, or `#` and the name of a bookmark.
    pub link: Option<Arc<str>>,
    pub change: Option<Change>,
    pub revision_info: Option<Arc<review::Info>>,
    pub format_revision: Option<Arc<review::Info>>,
    pub original_style: Option<Arc<Format>>,
    /// Who added or deleted the end of this paragraph, apart from a change of
    /// its look, which [`format_revision`](Self::format_revision) has.
    pub mark_revision: Option<Arc<review::Info>>,
    /// The comments on this text, and the one whose mark or words this is.
    pub commented: Option<Arc<review::Commented>>,
    /// Author active when this run was typed or inserted, so later author
    /// changes never reattribute earlier edits on save.
    pub change_author: Option<Arc<str>>,
    /// The run of the source this text came from, numbered from one, when
    /// one source run became several [`Run`]s: a DOCX `w:r` with several
    /// text children. Neighbouring runs with the same number are laid out as
    /// one run. Zero when unknown: the [`Run`] then stands on its own.
    pub run: u32,
    /// `true` when this run was synthesized by the parser for a list marker (e.g. `• ` / `1. `)
    /// rather than authored body text; skipped during `.docx` serialization when `w:numPr` is emitted.
    pub generated_marker: bool,
    /// The paragraph of the source this came from, numbered from one in body
    /// order. A paragraph keeps it through edits, and both halves of a split
    /// one have it. Zero for a new paragraph and in formats that are not DOCX.
    pub source: u32,
    /// Source offset of the innermost nested cell owning this paragraph.
    /// Zero for a paragraph outside nested tables.
    pub inner: u32,
    /// The object this text stands for, numbered from one: a picture, a note
    /// or comment mark, an equation, a text box. Neighbouring runs with the
    /// same number are one object, which edits keep or delete whole. Zero for
    /// ordinary text.
    pub object: u32,
    /// The form field this text is inside, numbered from one: an inline
    /// content control or a simple field of a DOCX file. A paragraph break
    /// cannot fall inside one, since the file has no way to write that. Zero
    /// outside one.
    pub control: u32,
    /// Enter inside [`control`](Self::control) adds a line break, as Word
    /// does in a rich text control, a plain text one that allows several
    /// lines, or a field. When false, as in a date or a list, Enter does
    /// nothing there.
    pub control_lines: bool,
    /// A structured or locked control cannot accept free text in Forms only mode.
    pub control_fixed: bool,
    /// The control around this, or one around that, says that what is in it
    /// stays as it is. On a paragraph, all of it is inside that control.
    pub control_locked: bool,
    /// The form field sits inside a link. The file writes the link around
    /// all of the field, so the link can change only on all of its text.
    pub control_in_link: bool,
    /// Independent of an enclosing structured document control.
    pub simple_field: u32,
    /// Innermost Word result, including text typed between its runs.
    pub complex_field: u32,
    /// Fields crossing the paragraph boundaries, in nesting order.
    pub fields_in: Option<Arc<[u32]>>,
    pub fields_out: Option<Arc<[u32]>>,
    /// Written in the place of text of the same [`run`](Self::run) by a
    /// replacement: a field or a bookmark around that text stays around it.
    /// Text typed over all of a field takes the field away instead.
    pub stands_in: bool,
    /// Dynamic page field (`PAGE`, `NUMPAGES`) carried by this run.
    pub field: Option<PageField>,
    /// Word instruction associated with a cached non-pagination result.
    pub field_code: Option<Arc<str>>,
    /// Numbered caption, cross-reference or illustration index.
    pub reference: Option<Reference>,
    /// `true` on the second and later runs of a multi-run page field result so
    /// dynamic evaluation replaces the whole field once without duplicating it.
    pub field_continuation: bool,
    /// Vector graphics (e.g. VML shapes, dividers, and text boxes) and quiet
    /// placeholders attached to a paragraph.
    pub graphics: Option<Arc<[Graphic]>>,
    /// The paragraph holds, or held, something that nothing here stands for,
    /// such as an embedded object, a drawing without a size or hidden text.
    pub undrawn: bool,
    /// Run-level character spacing (`w:rPr/w:spacing/@w:val`), in points.
    pub letter_spacing: f32,
    /// Whether positive `spacing[2]` uses `atLeast` rather than `exact`.
    pub line_rule_at_least: bool,
    /// Paragraph widow/orphan control (`w:widowControl`). `None` defaults to enabled.
    pub widow_control: Option<bool>,
    /// Suppress spacing between adjacent paragraphs sharing the same style (`w:contextualSpacing`).
    pub contextual_spacing: bool,
    /// Paragraph style identifier for contextual spacing comparisons.
    pub style_id: Arc<str>,
    /// Word style stops suppressed by direct formatting, in twips.
    pub tab_clears: Arc<[i32]>,
    /// Custom tab stop positions in points from the paragraph margin (`w:pPr/w:tabs`).
    pub tab_stops: Option<Arc<[nosos_text::TabStop]>>,
    /// Paragraph-mark font size (`w:pPr/w:rPr/w:sz`) for empty paragraph height, in points.
    pub para_mark_size: Option<f32>,
    /// Paragraph-mark font name (`w:pPr/w:rPr/w:rFonts`) for empty paragraph height.
    pub para_mark_font: Arc<str>,
    /// What the paragraph mark (`w:pPr/w:rPr`) says of its look, which is that
    /// of the mark of a list item.
    pub mark: Option<Arc<MarkLook>>,
    /// Tracks which `[left, right, first/hanging]` indents were explicitly set.
    pub indent_set: [bool; 3],
    /// Names a link inside the document can lead to, given to this paragraph
    /// since it was read. A save writes them as bookmarks.
    pub bookmarks: Option<Arc<[Arc<str>]>>,
    /// What the style of the table says of the text of this paragraph, which
    /// is in a cell of it.
    pub under: Option<Arc<Format>>,
    /// Additional conditional table regions specified by this paragraph.
    pub table_conditions: u16,
    /// The style of this text alone (`w:rStyle`), or nothing.
    pub char_style: Arc<str>,
    /// The paragraph, or this text, was given a style here. A save writes the
    /// style, and what is different from it.
    pub restyled: bool,
    /// The look of this text was taken away here. A save leaves out what the
    /// app does not show of it too, such as its border.
    pub cleared: bool,
}

/// The space between two paragraphs of which one asks for space after it and
/// the other for space before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gap {
    /// The larger of the two, as in Word.
    #[default]
    Larger,
    /// Both of them.
    Both,
}

/// How the line of a border is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BorderStyle {
    Thick,
    #[default]
    Single,
    Double,
    Dotted,
    Dashed,
}

/// One side of the border of a paragraph or a table cell, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub color: Color,
    pub width: f32,
    /// Room between the line and the text.
    pub space: f32,
    pub style: BorderStyle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub kind: Arc<str>,
    pub ink: Color,
    pub paper: Color,
}

/// Shading and borders of a paragraph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub pattern: Option<Arc<Pattern>>,
    pub fill: Option<Color>,
    /// Top, right, bottom and left, then the line between two paragraphs
    /// that share the same borders.
    pub borders: [Option<Border>; 5],
}

/// Kind of object in a document that the engine cannot draw yet.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UndrawnKind {
    Chart,
    SmartArt,
    Shape,
    Drawing,
    EmbeddedObject,
    LinkedPicture,
}

/// Why a document or page is incomplete.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TruncationKind {
    #[default]
    None,
    /// A local piece (such as a tall header, footnote, picture, or oversized
    /// paragraph) could not be laid out, while every page of the document is present.
    LocalOmission,
    /// Layout stopped early after hitting a page or work budget limit.
    LayoutStopped,
    /// The file itself was not read in full; editing and saving are disabled.
    IncompleteRead,
}

/// Fields whose result depends on the order of the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reference {
    Sequence(Arc<str>),
    Target(Arc<str>),
    Note(Arc<str>),
    Figures(Arc<str>),
}

impl Reference {
    pub(crate) fn word(code: &str) -> Option<Self> {
        let mut words = code.split_whitespace();
        let kind = words.next()?;
        let name = if kind.eq_ignore_ascii_case("TOC") {
            words.find(|w| w.eq_ignore_ascii_case(r"\c"))?;
            words.next()?
        } else {
            words.next()?
        }
        .trim_matches('"');
        if !Self::valid(name) {
            return None;
        }
        if kind.eq_ignore_ascii_case("SEQ") {
            // Leave special counters (restart, repeat, chapter, etc.) to Word.
            if words.any(|w| {
                w != r"\*"
                    && !w.eq_ignore_ascii_case("arabic")
                    && !w.eq_ignore_ascii_case("mergeformat")
            }) {
                return None;
            }
            Some(Self::Sequence(name.into()))
        } else if kind.eq_ignore_ascii_case("NOTEREF") {
            Some(Self::Note(name.into()))
        } else if kind.eq_ignore_ascii_case("REF") {
            if words.any(|w| {
                !w.eq_ignore_ascii_case(r"\h")
                    && w != r"\*"
                    && !w.eq_ignore_ascii_case("mergeformat")
            }) {
                return None;
            }
            Some(Self::Target(name.into()))
        } else if kind.eq_ignore_ascii_case("TOC") {
            Some(Self::Figures(name.into()))
        } else {
            None
        }
    }

    pub(crate) fn valid(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 160
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    }

    pub(crate) fn instruction(&self) -> String {
        match self {
            Self::Sequence(s) => format!(r"SEQ {s} \* ARABIC"),
            Self::Note(s) => format!(r"NOTEREF {s} \h"),
            Self::Target(s) => format!(r"REF {s} \h"),
            Self::Figures(s) => format!(r#"TOC \c "{s}" \h \n"#),
        }
    }
}

/// Dynamic field evaluated per page during layout.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageField {
    Page,
    NumPages,
    SectionPages,
}

/// A single command in a vector path, in local graphic points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    MoveTo([f32; 2]),
    LineTo([f32; 2]),
    CubicTo([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

/// Stroke appearance for a vector path.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeStyle {
    pub color: Color,
    pub width: f32,
    /// Dash/gap lengths in points (empty means solid).
    pub dash: Vec<f32>,
}

/// A filled and/or stroked vector path, relative to its graphic's origin.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorPath {
    pub commands: Vec<PathCommand>,
    pub fill: Option<Color>,
    pub stroke: Option<StrokeStyle>,
}

/// Reference coordinate origin for an anchored graphic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AnchorRef {
    Line,
    Page,
    Margin,
    #[default]
    Paragraph,
}

/// Text wrapping mode for an anchored graphic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WrapMode {
    #[default]
    None,
    TopAndBottom,
    Square,
    Tight,
    Through,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WrapSide {
    #[default]
    Both,
    Left,
    Right,
    Largest,
}

/// Distances are in page points. Polygon coordinates are fractions of the extent.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Float {
    pub wrap: WrapMode,
    pub text: WrapSide,
    pub distance: [f32; 4],
    pub polygon: Arc<[[f32; 2]]>,
    pub horizontal: AnchorRef,
    pub vertical: AnchorRef,
    pub align: [Option<Arc<str>>; 2],
    pub behind: bool,
    pub z: u32,
    pub odt_anchor: Option<Arc<str>>,
    /// A simple DrawingML preset carried by the original document.
    pub shape: Option<Preset>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub geometry: Arc<str>,
    pub fill: Option<Color>,
    pub stroke: Option<StrokeStyle>,
}

/// How a graphic is positioned relative to its paragraph or page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GraphicPlacement {
    Inline,
    Anchored {
        x: f32,
        y: f32,
        ref_x: AnchorRef,
        ref_y: AnchorRef,
        wrap: WrapMode,
        wrap_top: f32,
        wrap_bottom: f32,
        behind: bool,
    },
}

/// Text box content inside a vector graphic (e.g. VML `v:textbox` / `w:txbxContent`).
#[derive(Clone, Debug)]
pub struct GraphicTextBox {
    /// Local box `(x, y, w, h)` relative to the graphic origin, after applying `inset`.
    pub rect: Rect,
    pub paragraphs: Vec<Paragraph>,
}

/// A vector graphic (such as VML) or a quiet placeholder for an undrawn object.
#[derive(Clone, Debug)]
pub struct Graphic {
    pub width: f32,
    pub height: f32,
    pub placement: GraphicPlacement,
    pub paths: Vec<VectorPath>,
    pub textboxes: Vec<GraphicTextBox>,
    /// When `Some`, this graphic is a quiet placeholder for an undrawn object.
    pub placeholder: Option<UndrawnKind>,
    /// Byte offset in the owning paragraph's text where this graphic appeared.
    pub text_offset: usize,
    /// The source contains undrawn content, possibly in a sibling or an
    /// alternate branch. Deleting surrounding text must retain this graphic.
    pub preserve_on_text_edit: bool,
    /// Byte offset of the source object in the main document XML (`0` if synthetic or non-main).
    pub source_id: usize,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Insertion,
    Deletion,
    Comment,
}
/// The side of the text column a picture stands at, with text beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}
/// The longest side of a picture, in points: that of the largest page.
pub(crate) const LONGEST_SIDE: f32 = 1584.;
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub art: Option<Arc<artwork::Artwork>>,
    pub effects: artwork::Effects,
    /// Explicitly compressed media may replace its own original part.
    pub compressed: bool,
    /// Floating drawing origin in page points. Excluded from text flow. For a
    /// picture at a side it is measured from the side and from the top of the
    /// paragraph.
    pub anchor: Option<[f32; 2]>,
    pub floating: Option<Arc<Float>>,
    pub data: Option<Arc<[u8]>>,
    pub source: Arc<str>,
    pub width: f32,
    pub height: f32,
    /// What it shows, for people who do not see it.
    pub alt: Arc<str>,
    pub side: Option<Side>,
    /// Its source holds more than one plain picture, so it stays as it is.
    pub locked: bool,
    /// The file shows a part of it only. The crop goes when another picture
    /// takes its place.
    pub cropped: bool,
}
#[derive(Clone, Debug)]
pub struct Run {
    pub text: String,
    pub format: Format,
    pub picture: Option<Picture>,
}
#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    pub format: Format,
    pub runs: Vec<Run>,
}
#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub column: usize,
    pub mirrored: bool,
    /// The lines at the top, right, bottom and left.
    pub sides: [Option<Border>; 4],
    pub relative_width: Option<f32>,
    pub table_width: Option<f32>,
    pub table_fraction: Option<f32>,
    pub continues: bool,
    pub paragraphs: Vec<Paragraph>,
    pub width: Option<f32>,
    pub span: usize,
    pub rows: usize,
    pub fill: Option<Color>,
    pub border: Option<Color>,
    pub continuation: bool,
    /// Word repeats this header row on subsequent pages.
    pub header_row: bool,
    /// Explicit row height `(points, is_exact)` from `w:trPr/w:trHeight`.
    pub row_height: Option<(f32, bool)>,
    /// Table left indent from `w:tblPr/w:tblInd`, in points.
    pub table_indent: f32,
    /// Cell inner margins `[top, right, bottom, left]` in points (`w:tblCellMar`).
    pub cell_margins: Option<[f32; 4]>,
    /// Table width is `auto` (`w:tblW w:type="auto"`), using natural column widths without stretching.
    pub auto_width: bool,
    /// Where the file has it, and what the file says of its look.
    pub origin: table::CellOrigin,
}
#[derive(Clone, Debug)]
pub enum Block {
    Paragraph(Box<Paragraph>),
    Table(Vec<Vec<Cell>>),
    Break,
}
/// Values in Word settings are kept in twips and retain the absence of a setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hyphenation {
    pub automatic: Option<bool>,
    pub zone: Option<u32>,
    pub limit: Option<u16>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Compatibility {
    pub mode: Option<u16>,
    pub underline_trailing_spaces: bool,
    pub shape_layout_like_ww8: bool,
    pub do_not_expand_shift_return: bool,
    pub balance_widths: bool,
    pub character_spacing: Option<nosos_text::CharacterSpacing>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineRestart {
    Continuous,
    #[default]
    NewPage,
    NewSection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineNumbers {
    pub count_by: u32,
    /// Word stores the number of lines skipped before numbering starts.
    pub start: u32,
    /// Twips from the text column, or automatic.
    pub distance: Option<u32>,
    pub restart: LineRestart,
}

impl Default for LineNumbers {
    fn default() -> Self {
        Self {
            count_by: 1,
            start: 0,
            distance: None,
            restart: LineRestart::NewPage,
        }
    }
}

impl LineNumbers {
    pub(crate) fn xml(self, p: &str) -> String {
        let restart = match self.restart {
            LineRestart::Continuous => "continuous",
            LineRestart::NewPage => "newPage",
            LineRestart::NewSection => "newSection",
        };
        let distance = self
            .distance
            .map_or_else(String::new, |d| format!(r#" {p}:distance="{d}""#));
        format!(
            r#"<{p}:lnNumType {p}:countBy="{}" {p}:start="{}"{distance} {p}:restart="{restart}"/>"#,
            self.count_by, self.start
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkerAlignment {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub line_numbers: Option<LineNumbers>,
    pub direction: table::Turn,
    pub notes: [scholar::NoteOptions; 2],
    pub first: bool,
    pub even: bool,
    pub headers: [Option<String>; 3],
    pub footers: [Option<String>; 3],
    pub width: f32,
    pub height: f32,
    pub margins: [f32; 4],
    pub rtl: Option<bool>,
    /// Continuous section break (`w:sectPr/w:type w:val="continuous"`): does not start a new page.
    pub continuous: bool,
    pub parity: Option<bool>, // true for odd pages
    pub page_start: Option<u32>,
    pub page_format: Option<&'static str>,
    pub vertical: &'static str,
    pub columns: Option<u16>,
    pub column_gap: Option<f32>,
    /// Width weights and trailing spaces in reading order (DOCX uses points).
    pub column_sizes: Vec<(f32, f32)>,
    pub column_separator: bool,
    /// Header distance from top edge (`pgMar/@header`), in points.
    pub header_distance: f32,
    /// Footer distance from bottom edge (`pgMar/@footer`), in points.
    pub footer_distance: f32,
    /// The section was made here: the file has no end of one at its end.
    pub added: bool,
    /// Original paragraph section index for byte-preserving edits after deletion.
    pub source_section: Option<usize>,
}
impl Section {
    pub const FORMATS: [&str; 8] = [
        "decimal",
        "lowerRoman",
        "upperRoman",
        "lowerLetter",
        "upperLetter",
        "arabicAlpha",
        "arabicAbjad",
        "hindiNumbers",
    ];
    pub const ALIGNMENTS: [&str; 4] = ["top", "center", "both", "bottom"];
    pub fn break_type(&self) -> &'static str {
        match (self.continuous, self.parity) {
            (true, _) => "continuous",
            (_, Some(true)) => "oddPage",
            (_, Some(false)) => "evenPage",
            _ => "nextPage",
        }
    }
    pub(crate) fn numbering_xml(&self, p: &str) -> Option<String> {
        let mut attrs = String::new();
        if let Some(fmt) = self.page_format.filter(|v| Self::FORMATS.contains(v)) {
            attrs += &format!(r#" {p}:fmt="{fmt}""#)
        }
        if let Some(n) = self.page_start {
            attrs += &format!(r#" {p}:start="{n}""#)
        }
        (!attrs.is_empty()).then(|| format!("<{p}:pgNumType{attrs}/>"))
    }
    pub(crate) fn alignment_xml(&self, p: &str) -> Option<String> {
        (self.vertical != "top" && Self::ALIGNMENTS.contains(&self.vertical))
            .then(|| format!(r#"<{p}:vAlign {p}:val="{}"/>"#, self.vertical))
    }
    pub(crate) fn same_numbering(&self, b: &Self) -> bool {
        self.page_format == b.page_format
            && self.page_start == b.page_start
            && self.vertical == b.vertical
            && self.break_type() == b.break_type()
    }
    pub(crate) fn same_columns(&self, other: &Self) -> bool {
        self.columns == other.columns
            && self.column_gap == other.column_gap
            && self.column_separator == other.column_separator
            && self.column_sizes == other.column_sizes
    }
    pub(crate) fn columns_xml(&self, p: &str) -> Option<String> {
        let count = self.columns?;
        let mut xml = format!(r#"<{p}:cols {p}:num="{count}""#);
        if let Some(g) = self.column_gap {
            xml.push_str(&format!(r#" {p}:space="{}""#, (g * 20.).round() as u32));
        }
        if self.column_separator {
            xml.push_str(&format!(r#" {p}:sep="1""#));
        }
        if self.column_sizes.is_empty() {
            xml.push_str("/>");
        } else {
            xml.push_str(&format!(r#" {p}:equalWidth="0">"#));
            for &(w, g) in &self.column_sizes {
                xml.push_str(&format!(
                    r#"<{p}:col {p}:w="{}" {p}:space="{}"/>"#,
                    (w * 20.).round() as u32,
                    (g * 20.).round() as u32
                ));
            }
            xml.push_str(&format!("</{p}:cols>"));
        }
        Some(xml)
    }
}
impl Default for Section {
    fn default() -> Self {
        Self {
            line_numbers: None,
            direction: table::Turn::Horizontal,
            notes: scholar::default_notes(),
            first: false,
            even: false,
            headers: Default::default(),
            footers: Default::default(),
            width: 612.,
            height: 792.,
            margins: [54.; 4],
            rtl: None,
            continuous: false,
            parity: None,
            page_start: None,
            page_format: None,
            vertical: "top",
            columns: None,
            column_gap: None,
            column_sizes: vec![],
            column_separator: false,
            header_distance: 36.,
            footer_distance: 36.,
            added: false,
            source_section: None,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct Document {
    pub compat: Compatibility,
    pub hyphenation: Hyphenation,
    pub design: PageDesign,
    pub properties: properties::Properties,
    /// Also records clearing the last value in an imported file.
    pub properties_edited: bool,
    /// A malformed or oversized property part could not be inspected.
    pub properties_unreadable: bool,
    /// Core, extended and custom properties, indexed case-insensitively.
    pub field_properties: std::collections::BTreeMap<String, String>,
    /// The colours the theme of the file offers for text, in the order Word
    /// shows them: ten, then five rows of lighter and darker ones. Empty for a
    /// file without a theme.
    pub theme_colors: Arc<[ThemeColor]>,
    /// The input contains tracked changes, including revisions with no visible run.
    pub has_revisions: bool,
    /// Some of those changes are not on text, a paragraph or its look, such as
    /// a new table row. Only the package they came in can keep them.
    pub unsupported_revisions: bool,
    pub track_changes: bool,
    pub truncated: bool,
    pub sections: Vec<(usize, Section)>,
    /// Imported running stories containing tables, in source order. Edits
    /// in `stories` take precedence over this immutable copy.
    pub running_blocks: std::collections::HashMap<String, Arc<[Block]>>,
    pub running: std::collections::HashMap<String, Vec<Paragraph>>,
    /// The headers and footers that were edited or made here, by the path of
    /// their part. [`running`](Self::running) has their paragraphs too.
    pub stories: std::collections::BTreeMap<String, Arc<Story>>,
    pub endnotes: Vec<Paragraph>,
    pub section: Section,
    pub blocks: Vec<Block>,
    pub header: Vec<Paragraph>,
    pub footer: Vec<Paragraph>,
    pub footnotes: Vec<Paragraph>,
    pub comments: Vec<Paragraph>,
    /// How many ends of paragraphs OpenDocument text says were deleted. The
    /// text after each has it in [`Commented::joined`](review::Commented::joined).
    pub deleted_breaks: usize,
    /// The marks of notes that are not their number, by the id of the note, and
    /// whether the file says that the mark is the author's own.
    pub note_citations: std::collections::BTreeMap<Arc<str>, (Arc<str>, bool)>,
    /// The mark of a note is longer than any that is kept. Only the package it
    /// came in can keep it.
    pub unserializable_notes: bool,
    /// The undrawn objects that a new file of the same format can have too.
    pub preserved_objects: Vec<Arc<write::PreservedObject>>,
    /// Some undrawn objects are not among those. Only the package they came in
    /// can keep them.
    pub unpreserved_undrawn: bool,
    /// Who wrote each comment, and its place in a thread, by its id.
    pub comment_info: std::collections::BTreeMap<Arc<str>, review::CommentInfo>,
    pub external: Vec<Arc<str>>,
    /// The source records a direction for every run (DOCX `w:rtl`). A run
    /// without it that holds only Latin text or numbers then stays a
    /// left-to-right unit inside a right-to-left paragraph. False for ODF.
    pub directed_runs: bool,
    /// How the space after a paragraph and the space before the next combine.
    pub gap: Gap,
    /// A paragraph that starts a page of its own keeps its space before
    /// there, as in the compatibility modes of Word before 2013.
    pub space_after_break: bool,
    /// How each DOCX list numbers its items, by numbering instance (`w:numId`),
    /// with level overrides applied. Editors label list markers from it again
    /// when items move, and the writer saves it.
    pub lists: std::collections::BTreeMap<Arc<str>, ListStyle>,
    /// The styles to choose from. None for those of a new document.
    pub styles: Option<Arc<Styles>>,
    /// DOCX picture bullets (`w:numPicBullet`), which list levels name by id.
    pub picture_bullets: Vec<PictureBullet>,
    /// One or more objects the engine does not draw, such as charts and shapes,
    /// were left out of the view. The text is whole and [`origin`](Self::origin)
    /// keeps the objects, so it can be edited and saved.
    pub undrawn: bool,
    /// Kinds of undrawn objects present in the document, deduplicated in encounter order.
    pub undrawn_kinds: Vec<UndrawnKind>,
    /// Default tab stop interval (`w:settings/w:defaultTabStop`), in points.
    pub default_tab_stop: Option<f32>,
    /// Count of undrawn objects per kind, in encounter order.
    pub undrawn_counts: Vec<(UndrawnKind, usize)>,
    /// The bookmarks of a DOCX body: the name of each and the number of the
    /// paragraph it starts in ([`Format::source`]).
    pub bookmarks: Vec<(Arc<str>, u32)>,
    /// Source names whose live boundaries are maintained by the editor.
    pub inline_names: std::collections::BTreeSet<String>,
    /// Original run boundaries (exclusive start, inclusive end) for REF.
    pub bookmark_runs: std::collections::BTreeMap<String, (u32, u32)>,
    /// The DOCX package this was read from. A save changes the edited
    /// paragraphs in it and keeps everything else as it was.
    pub origin: Option<Origin>,
    /// Original OpenDocument package, kept separate from the Word patcher.
    pub odt_origin: Option<Origin>,
    /// The format of the file it is from, which a save keeps.
    pub format: DocumentFormat,
    /// What the RTF file this was read from has and the document does not. A
    /// save over that file would lose it.
    pub rtf_unread: std::collections::BTreeSet<rtf::RtfLoss>,
    /// What a text file says beside its text. None for one that was not in a
    /// text file.
    pub text_file: Option<Arc<TextFile>>,
    /// Resolved ODF style definitions, separate from direct edits to their text.
    pub odt_styles: std::collections::BTreeMap<Arc<str>, Arc<Format>>,
}

/// The bytes of the package a [`Document`] was read from, shared by its copies.
#[derive(Clone)]
pub struct Origin(pub(crate) Arc<[u8]>);

impl Origin {
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Origin({} bytes)", self.0.len())
    }
}

/// A picture a list draws in place of a bullet character, kept for saving as
/// the `w:numPicBullet` element it was, with the images it shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PictureBullet {
    /// `w:numPicBulletId`, the id list levels name in `w:lvlPicBulletId`.
    pub id: Arc<str>,
    /// The element as written, with the `w` prefix for WordprocessingML.
    pub xml: Arc<str>,
    /// The namespaces declared around the element, by prefix (empty for the
    /// default namespace), that its XML uses without declaring.
    pub namespaces: Vec<(Arc<str>, Arc<str>)>,
    /// The images it shows.
    pub images: Vec<PictureImage>,
}

/// An image a picture bullet shows, by the relationship id its XML names.
#[derive(Clone, Debug, PartialEq)]
pub struct PictureImage {
    pub rel: Arc<str>,
    /// Where it is in the package, as `word/media/image1.png`.
    pub path: Arc<str>,
    pub bytes: Arc<[u8]>,
}

/// How one level of a list labels its items: the first number, the number
/// format (`decimal`, `lowerLetter`, `bullet`, ...) and the label pattern, with
/// `%1` to `%9` standing for the numbers of the levels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListLevel {
    pub alignment: MarkerAlignment,
    pub text_scale: Option<u16>,
    pub start: usize,
    pub format: Arc<str>,
    pub text: Arc<str>,
    /// `w:lvlRestart`: the level is numbered afresh only after a level up to
    /// this one-based level; zero never. `None` restarts after any shallower one.
    pub restart: Option<usize>,
    /// `w:isLgl`: every number in the label is a decimal one.
    pub legal: bool,
    /// The font the label is drawn in, which decides what a symbol bullet is.
    pub font: Arc<str>,
    /// The source level's other properties, as WordprocessingML with the `w`
    /// prefix, kept for saving: those before `w:lvlText` (paragraph style,
    /// suffix) and those after it (picture bullet, justification, indents,
    /// label font). Only known level properties are saved, in schema order.
    pub before_text: Arc<str>,
    pub after_text: Arc<str>,
    /// Level paragraph indents `[left, right, first/hanging]` in points (`lvl/pPr/ind`).
    pub indent: [Option<f32>; 3],
    /// Level marker color (`lvl/rPr/color`): a color, or the automatic one.
    pub color: Option<Option<Color>>,
    /// Level marker font size (`lvl/rPr/sz`), in points.
    pub size: Option<f32>,
    /// Level marker bold (`lvl/rPr/b`).
    pub bold: Option<bool>,
    /// Level marker italic (`lvl/rPr/i`).
    pub italic: Option<bool>,
    /// The size, bold and italic of Arabic letters in the marker (`szCs`,
    /// `bCs` and `iCs`).
    pub cs_size: Option<f32>,
    pub cs_bold: Option<bool>,
    pub cs_italic: Option<bool>,
}

/// The nine levels of a list, and the count it shares with other lists:
/// numbering instances of one abstract list continue each other's numbers,
/// unless one overrides a level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListStyle {
    pub levels: [ListLevel; 9],
    /// The key of the count; lists with an empty one are counted each alone.
    pub counter: Arc<str>,
    /// The abstract list's own properties before its levels (`w:nsid`,
    /// `w:multiLevelType`, `w:tmpl`, `w:name`, `w:styleLink`), kept for saving.
    pub head: Arc<str>,
}

impl ListStyle {
    /// The count `list` numbers its items on: the one it shares with other
    /// lists, or its own when it shares none, as a list built by hand.
    pub fn count_key(&self, list: &str) -> Arc<str> {
        if self.counter.is_empty() {
            format!("n{list}").into()
        } else {
            self.counter.clone()
        }
    }
}

impl Format {
    /// What the colour of the text is called in the theme of its file, in the
    /// attributes of `w:color`. `None` for a colour of its own.
    pub fn color_in_theme(&self) -> Option<&str> {
        theme::written(self.theme.as_ref()?.color.as_ref(), self.color?)
            .filter(|name| name.contains("themeColor"))
    }
}

impl Document {
    /// Whether its changes and comments are written as OpenDocument text has
    /// them, also when the file it was read from is not at hand. One that came
    /// from a Word file, or is new, stays as Word has it until it is saved,
    /// whatever format it is saved in.
    pub(crate) fn reviewed_as_odt(&self) -> bool {
        self.odt_origin.is_some() || (self.format.is_open_document() && !self.directed_runs)
    }
    /// The fonts the text of the document asks for: the ones of its Arabic
    /// letters and of its other letters.
    pub fn fonts(&self) -> Vec<Arc<str>> {
        const MOST: usize = 200;
        let all = std::cell::RefCell::new(Vec::<Arc<str>>::new());
        let full = self.any_paragraph(|p| {
            let mut all = all.borrow_mut();
            for run in &p.runs {
                let f = &run.format;
                let latin = [&f.font, &f.western_font]
                    .into_iter()
                    .find(|name| !name.is_empty())
                    .unwrap_or(&f.font);
                let arabic = Some(&f.cs_font).filter(|name| !name.is_empty());
                let arabic = arabic.unwrap_or(latin);
                let (mut known, mut other) = (all.contains(arabic), all.contains(latin));
                if known && other || f.symbol.is_some() || f.generated_marker {
                    continue;
                }
                for c in run.text.chars().filter(|c| c.is_alphanumeric()) {
                    let (name, there) = if f.rtl || is_arabic(c) {
                        (arabic, &mut known)
                    } else {
                        (latin, &mut other)
                    };
                    if !std::mem::replace(there, true) && !name.is_empty() && !all.contains(name) {
                        all.push(name.clone())
                    }
                }
            }
            all.len() >= MOST
        });
        let mut all = all.into_inner();
        if full {
            all.truncate(MOST)
        }
        all
    }
    pub(crate) fn story_blocks(&self, key: &str) -> Option<&[Block]> {
        if let Some(story) = self.stories.get(key) {
            let blocks = &story.doc.blocks;
            return blocks
                .iter()
                .any(|b| matches!(b, Block::Table(_)))
                .then_some(blocks);
        }
        self.running_blocks.get(key).map(AsRef::as_ref)
    }

    fn any_paragraph(&self, test: impl Fn(&Paragraph) -> bool) -> bool {
        self.blocks.iter().any(|block| match block {
            Block::Paragraph(p) => test(p),
            Block::Table(rows) => rows
                .iter()
                .flatten()
                .any(|cell| cell.paragraphs.iter().any(&test)),
            Block::Break => false,
        }) || self
            .header
            .iter()
            .chain(&self.footer)
            .chain(&self.footnotes)
            .chain(&self.endnotes)
            .chain(&self.comments)
            .chain(self.running.values().flatten())
            .any(test)
    }

    /// The file this was read from holds macros. Only a macro-enabled file
    /// can keep them.
    pub fn has_macros(&self) -> bool {
        self.origin
            .as_ref()
            .is_some_and(|origin| patch::has_macros(&origin.0))
    }

    /// The file this was read from is digitally signed. Saving an edit into
    /// it takes the signature away, as Word does, since it would no longer
    /// match.
    pub fn is_signed(&self) -> bool {
        self.origin
            .as_ref()
            .is_some_and(|origin| patch::has_signature(&origin.0))
    }

    /// The file this was read from has Word's "Restrict editing" turned on:
    /// its author lets it be read, or only filled in, commented on or changed
    /// with tracking.
    pub fn editing_restricted(&self) -> bool {
        self.origin
            .as_ref()
            .is_some_and(|origin| patch::editing_restricted(&origin.0))
    }
    pub fn restriction(&self) -> Option<&'static str> {
        patch::restriction(&self.origin.as_ref()?.0)
    }

    /// Part of the text is missing because the file was not read in full,
    /// so an edit or a save could lose it.
    pub fn incomplete(&self) -> bool {
        self.truncated
    }
}

/// The package in `bytes` is digitally signed.
pub fn is_signed(bytes: &[u8]) -> bool {
    patch::has_signature(bytes)
}

/// Only explicit network and mail schemes are candidates for host approval.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkScheme {
    Http,
    Https,
    Mailto,
    Unc,
    File,
    JavaScript,
    Other,
    Relative,
}
pub fn classify_link(target: &str) -> LinkScheme {
    let t = target.trim();
    if t.strip_prefix(['\\', '/'])
        .is_some_and(|rest| rest.starts_with(['\\', '/']))
    {
        return LinkScheme::Unc;
    }
    if t.chars().any(char::is_control) || t.contains('\\') {
        return LinkScheme::Other;
    }
    let Some((scheme, tail)) = t.split_once(':') else {
        return LinkScheme::Relative;
    };
    match scheme.to_ascii_lowercase().as_str() {
        "http" if tail.starts_with("//") => LinkScheme::Http,
        "https" if tail.starts_with("//") => LinkScheme::Https,
        "mailto" => LinkScheme::Mailto,
        "javascript" => LinkScheme::JavaScript,
        "file" => LinkScheme::File,
        _ => LinkScheme::Other,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schemes() {
        for (url, k) in [
            ("HTTP://host", LinkScheme::Http),
            ("https://example.org", LinkScheme::Https),
            ("mailto:a@b", LinkScheme::Mailto),
            ("file:///a", LinkScheme::File),
            (" JaVaScript:x", LinkScheme::JavaScript),
            (r"\\host\share", LinkScheme::Unc),
            ("//host/path", LinkScheme::Unc),
        ] {
            assert_eq!(classify_link(url), k)
        }
    }
}
