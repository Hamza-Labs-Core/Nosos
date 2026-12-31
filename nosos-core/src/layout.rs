// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_text::{Caps, Font, Glyph, Line, Options, Span, Style, Symbols};
use std::ops::Range;

mod backdrop;
mod balance;
mod beside;
#[path = "layout/typography.rs"]
mod lettering;
mod page_refs;
mod story;
use balance::{Shaped, Trial, STOP_BALANCED, STOP_TRIAL};
use beside::{sided, Band};
pub use page_refs::page_references;
pub(crate) use page_refs::{PageReferences, MOST_ROUNDS};
pub use story::{story_layout, story_layout_visible, STORY_TOO_TALL};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    fn visible_on(self, section: &Section) -> Option<Self> {
        let x = self.x.max(0.);
        let y = self.y.max(0.);
        let w = (self.x + self.w).min(section.width) - x;
        let h = (self.y + self.h).min(section.height) - y;
        (w > 0. && h > 0.).then_some(Self { x, y, w, h })
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Glyphs {
        /// A quarter turn about the baseline origin, in screen coordinates.
        turn: crate::table::Turn,
        origin: [f32; 2],
        glyphs: Vec<Glyph>,
        color: Color,
    },
    Rect(Rect, Color),
    /// A run background, followed by any link and rules and then its glyphs.
    Highlight(Rect, Color),
    Line([f32; 2], [f32; 2], Color),
    /// A line under or through text, in the color of the text.
    TextLine([f32; 2], [f32; 2], Color),
    /// One tab decoration regardless of how many dots or dashes are visible.
    Leader(Range<f32>, f32, nosos_text::TabLeader, Color),
    Image(Rect, Option<Arc<[u8]>>),
    Adjusted(Rect, Arc<[u8]>, Arc<artwork::Effects>),
    /// Hit target. The following ordinary paths and glyphs paint the object.
    Drawing(Rect, Arc<artwork::Artwork>),
    Link(Rect, Arc<str>),
    /// A filled and/or stroked vector path (e.g. from VML), in page points.
    Path {
        commands: Vec<PathCommand>,
        fill: Option<Color>,
        stroke: Option<StrokeStyle>,
    },
    /// A quiet placeholder box for an object that could not be drawn.
    Placeholder(Rect),
}
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub turn: crate::table::Turn,
    /// Reading-order index, count, left edge and width of the body column.
    pub column: (usize, usize, f32, f32),
    pub bounds: Rect,
    pub line: Line,
    pub start: usize,
}
impl TextLine {
    pub fn along(&self, x: f32, y: f32) -> f32 {
        use crate::table::Turn;
        match self.turn {
            Turn::Horizontal => x - self.bounds.x,
            Turn::Down => y - self.bounds.y,
            Turn::Up => self.bounds.y + self.bounds.h - y,
        }
    }
    pub fn segment(&self, range: Range<f32>) -> Rect {
        use crate::table::Turn;
        let b = self.bounds;
        let length = range.end - range.start;
        match self.turn {
            Turn::Horizontal => Rect {
                x: b.x + range.start,
                w: length,
                ..b
            },
            Turn::Down => Rect {
                y: b.y + range.start,
                h: length,
                ..b
            },
            Turn::Up => Rect {
                y: b.y + b.h - range.end,
                h: length,
                ..b
            },
        }
    }

    pub fn column_distance(&self, x: f32) -> f32 {
        let (_, count, left, width) = self.column;
        if count < 2 {
            0.
        } else {
            (left - x).max(x - left - width).max(0.)
        }
    }
    /// The letters stand on this line of the page.
    pub fn baseline(&self) -> f32 {
        self.bounds.y + baseline(&self.line, self.bounds.h)
    }
}
/// How far below its top the letters of a line of this height stand.
fn baseline(line: &Line, h: f32) -> f32 {
    if line.metrics.ascent > 0. {
        let natural = line.metrics.ascent + line.metrics.descent;
        if h >= natural + line.metrics.line_gap {
            line.metrics.ascent + line.metrics.line_gap * 0.5
        } else if h >= natural {
            line.metrics.ascent + (h - natural) * 0.5
        } else {
            (h - line.metrics.descent).max(h * 0.72).min(h)
        }
    } else {
        h * 0.69
    }
}
#[derive(Debug, PartialEq)]
pub struct Page {
    pub truncated: bool,
    /// Specific reason the document or page is incomplete, separating a local
    /// omission from an early layout stop and from an incomplete file read.
    pub truncation: TruncationKind,
    /// One or more objects on this page could not be drawn (kept in the file).
    pub undrawn: bool,
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
    /// Block, byte offset, frame and paragraph top in paint order.
    pub floating: Vec<(usize, usize, Rect, f32)>,
    pub lines: Vec<TextLine>,
    pub text: String,
    /// The items that draw the header (first) and the footer: those behind
    /// the text, and the others.
    aside: [[Range<usize>; 2]; 2],
    // Paint-only copies at the start of pages or columns.
    repeated: Vec<(Rect, Range<usize>)>,
}
impl Page {
    pub(crate) fn formula(eq: &crate::Equation, arabic: bool) -> Self {
        let mut items = vec![];
        let scale = (500. / eq.width).min(94. / eq.height).min(1.6);
        eq.draw(&mut items, 6., 6. + eq.axis * scale, scale, [20, 20, 20]);
        Self {
            width: 12. + eq.width * scale,
            height: 12. + eq.height * scale,
            items,
            text: eq.speech(arabic).into(),
            lines: vec![],
            floating: vec![],
            aside: Default::default(),
            repeated: vec![],
            truncated: false,
            truncation: TruncationKind::None,
            undrawn: false,
        }
    }
    /// Paint-only table heading. Ignore pointer input inside this rectangle.
    pub fn repeated_header(&self) -> Option<Rect> {
        self.repeated.first().map(|r| r.0)
    }
    /// These items have no corresponding editable text lines.
    pub fn repeated_items(&self) -> Range<usize> {
        self.repeated.first().map_or(0..0, |r| r.1.clone())
    }
    pub fn in_repeated_header(&self, x: f32, y: f32) -> bool {
        self.repeated.iter().any(|(b, _)| b.contains(x, y))
    }
    pub fn repeated_item(&self, index: usize) -> bool {
        self.repeated.iter().any(|(_, r)| r.contains(&index))
    }
    pub fn hit(&self, x: f32, y: f32) -> nosos_text::Caret {
        // The row comes first: a point below the last line belongs to that
        // line, however short it is, and a point past a line's end to that
        // line. Only lines on the same row are told apart by how far across
        // the point is.
        let down = |b: Rect| (b.y - y).max(y - b.y - b.h).max(0.);
        let across = |b: Rect| (b.x - x).max(x - b.x - b.w).max(0.);
        self.lines
            .iter()
            .min_by(|a, b| {
                a.column_distance(x)
                    .total_cmp(&b.column_distance(x))
                    .then(down(a.bounds).total_cmp(&down(b.bounds)))
                    .then(across(a.bounds).total_cmp(&across(b.bounds)))
            })
            .map_or(
                nosos_text::Caret {
                    byte: 0,
                    x: 0.,
                    affinity: nosos_text::Affinity::Downstream,
                },
                |l| {
                    let mut c = l.line.hit(l.along(x, y));
                    c.x += l.bounds.x;
                    c.byte = l.start + c.byte.saturating_sub(l.line.range.start);
                    c
                },
            )
    }
    pub fn selection(&self, r: Range<usize>) -> Vec<Rect> {
        let mut out = vec![];
        for l in &self.lines {
            let offset =
                |i: usize| i.saturating_sub(l.start).min(l.line.range.len()) + l.line.range.start;
            for x in l.line.selection(offset(r.start)..offset(r.end)) {
                out.push(l.segment(x))
            }
        }
        out
    }
    pub fn link(&self, x: f32, y: f32) -> Option<&str> {
        self.items.iter().find_map(|item| match item {
            Item::Link(b, url) if b.contains(x, y) => Some(url.as_ref()),
            _ => None,
        })
    }
}
#[derive(Clone)]
struct OwnedRow {
    page_break: bool,
    column_break: bool,
    final_line: bool,
    line: Line,
    text: String,
    h: f32,
    dx: f32,
    column_width: f32,
    /// Where the paragraph starts and ends across the column, hanging indent
    /// and all: what its shading and borders go around.
    extent: [f32; 2],
    edge: Edge,
    /// Space above and below the text and its borders, inside the row's
    /// height. The body of the document leaves it between its rows instead.
    space: [f32; 2],
}
/// How a row takes part in the shading and borders of its paragraph.
#[derive(Clone, Copy, Default)]
struct Edge {
    /// Room for borders above and below the text, inside the row's height.
    pad: [f32; 2],
    /// The first row of its paragraph, and the last.
    ends: [bool; 2],
    /// The paragraph before is in the same box, and the one after is.
    joined: [bool; 2],
    /// The space below the paragraph, which takes its shade.
    after: f32,
    /// The paragraph whose box this row carries on: its own, or the one before.
    from: usize,
}
/// Rotate the run origins and decorations together. Glyph outlines are
/// transformed by the screen and print backends about the new origins.
fn turn_line(
    items: &mut [Item],
    turn: crate::table::Turn,
    [x, y]: [f32; 2],
    advance: f32,
    height: f32,
) {
    let point = |[a, b]: [f32; 2]| {
        if turn == crate::table::Turn::Down {
            [x + height - (b - y), y + (a - x)]
        } else {
            [x + (b - y), y + advance - (a - x)]
        }
    };
    for item in items {
        match item {
            Item::Glyphs {
                origin,
                turn: angle,
                ..
            } => {
                *angle = turn;
                *origin = point(*origin);
            }
            Item::Path { commands, .. } => lettering::map(commands, point),
            Item::TextLine(a, b, _) => {
                *a = point(*a);
                *b = point(*b);
            }
            Item::Highlight(r, _) | Item::Link(r, _) => {
                let [a, b] = point([r.x, r.y]);
                let [c, d] = point([r.x + r.w, r.y + r.h]);
                *r = Rect {
                    x: a.min(c),
                    y: b.min(d),
                    w: r.h,
                    h: r.w,
                };
            }
            _ => {}
        }
    }
}

/// Resolve one grid for all rows. Measure unbreakable spans with the page
/// shaper, retaining nonbreaking spaces and formatting across run boundaries.
fn table_tracks<'a>(
    doc: &Document,
    rows: &'a [Vec<Cell>],
    width: f32,
    mut text: &'a [Paragraph],
) -> Vec<f32> {
    let Some(first) = rows.iter().flatten().next() else {
        return vec![];
    };
    let Some(fixed) = first.origin.fixed_layout else {
        return vec![];
    };
    let avail = (width - first.table_indent.max(0.)).max(1.);
    let widths = crate::table::widths(rows, |c| c.width);
    let relative = crate::table::widths(rows, |c| c.relative_width);
    let count = widths.len().max(1) as f32;
    let preferred = first
        .table_width
        .or_else(|| first.table_fraction.map(|f| f * avail));
    let grid = widths
        .iter()
        .copied()
        .sum::<Option<f32>>()
        .filter(|w| *w > 0.);
    let mut total = preferred.or(grid).unwrap_or(avail).clamp(1., avail);
    let mut tracks: Vec<_> = widths
        .into_iter()
        .zip(relative)
        .map(|(w, r)| r.map(|v| v * total).or(w).unwrap_or(total / count).max(1.))
        .collect();
    let sum = tracks.iter().sum::<f32>().max(1.);
    for w in &mut tracks {
        *w *= total / sum;
    }
    if fixed {
        return tracks;
    }
    let mut minimum = vec![1f32; tracks.len()];
    for c in rows.iter().flatten() {
        let paragraphs = c.take_text(&mut text);
        if c.continuation {
            continue;
        }
        let pad = c.cell_margins.unwrap_or([3., 5., 3., 5.]);
        let mut need = 0f32;
        for p in paragraphs {
            let mut words = p.clone();
            for r in &mut words.runs {
                r.text = r.text.replace([' ', '\t', '\u{200b}'], "\n");
            }
            need = need.max(content_width(doc, &words).unwrap_or(0.));
        }
        let span = c.column..c.column + c.span.max(1);
        let extra = (need + pad[1] + pad[3] - minimum[span.clone()].iter().sum::<f32>()).max(0.)
            / span.len() as f32;
        for m in &mut minimum[span] {
            *m += extra;
        }
    }
    let required = minimum.iter().sum::<f32>();
    if preferred.is_none() {
        total = total.max(required.min(avail));
    }
    let spare = tracks
        .iter()
        .zip(&minimum)
        .map(|(w, m)| (w - m).max(0.))
        .sum::<f32>();
    for (w, m) in tracks.iter_mut().zip(minimum) {
        *w = if required >= total {
            m * total / required
        } else {
            m + (*w - m).max(0.) * (total - required) / spare.max(f32::EPSILON)
        };
    }
    tracks
}

/// Both levels use the same width, indent and direction rules.
fn row_boxes<'a, 'b>(
    cells: &'a [Cell],
    left: f32,
    width: f32,
    tracks: &'b [f32],
) -> impl Iterator<Item = (&'a Cell, f32, f32)> + use<'a, 'b> {
    use crate::table::RowGap;
    let first = &cells[0];
    let [before, after] = first.origin.gaps.as_deref().copied().unwrap_or_default();
    // Size omitted columns like spans, but emit boxes only for real cells.
    let measure = |c: &Cell| RowGap {
        span: c.span.max(1),
        width: c.width,
        relative_width: c.relative_width,
    };
    let parts = cells
        .iter()
        .map(measure)
        .chain([before, after].into_iter().filter(|p| p.span > 0));
    let columns = parts.clone().map(|p| p.span).sum::<usize>().max(1);
    let tbl_left = left + first.table_indent;
    let avail_w = (width - first.table_indent.max(0.)).max(1.);
    let explicit_table = first
        .table_width
        .or_else(|| first.table_fraction.map(|x| x * avail_w));
    let fixed_sum = parts.clone().filter_map(|p| p.width).sum::<f32>();
    let table = if let Some(tw) = explicit_table {
        tw.clamp(1., avail_w)
    } else if first.auto_width && fixed_sum > 0. && parts.clone().all(|c| c.width.is_some()) {
        fixed_sum.clamp(1., avail_w)
    } else {
        avail_w
    };
    let fixed = move |c: RowGap| c.relative_width.map(|x| table * x).or(c.width);
    let occupied = parts.clone().filter_map(fixed).sum::<f32>();
    let auto = parts
        .clone()
        .filter(|c| fixed(*c).is_none())
        .map(|c| c.span)
        .sum::<usize>()
        .max(1);
    let natural = move |c: RowGap| {
        fixed(c)
            .unwrap_or_else(|| {
                if occupied < table {
                    (table - occupied) * c.span as f32 / auto as f32
                } else {
                    table * c.span as f32 / columns as f32
                }
            })
            .max(1.)
    };
    let total = parts.map(natural).sum::<f32>();

    let mut x = tbl_left;
    if before.span > 0 {
        x += tracks.get(..before.span).map_or_else(
            || table * natural(before) / total,
            |s| s.iter().sum::<f32>(),
        );
    }
    cells.iter().map(move |cell| {
        let w = tracks
            .get(cell.column..cell.column + cell.span.max(1))
            .map_or_else(
                || table * natural(measure(cell)) / total,
                |s| s.iter().sum(),
            );
        let start = if cell.mirrored {
            left + width - (x - left) - w
        } else {
            x
        };
        x += w;
        (cell, start, w)
    })
}

/// One horizontal slice of an inner cell. Tall rows break between slices.
struct InnerLine<'c> {
    cell: &'c Cell,
    x: f32,
    w: f32,
    first: bool,
    last: bool,
    line: Option<CellRow<'c>>,
    /// The paragraphs of the inner cell, by their place in the outer one.
    paragraphs: Range<usize>,
    /// What the height of the inner row still asks for from this slice on.
    asked: f32,
}
/// One line of a table cell, or the drawings of a paragraph without text.
struct CellRow<'c> {
    inner: Vec<InnerLine<'c>>,
    row: Option<OwnedRow>,
    turn: crate::table::Turn,
    paragraph: usize,
    graphics: &'c [Graphic],
    /// The height of the drawings that stand in the line.
    inline: f32,
}
impl CellRow<'_> {
    fn height(&self) -> f32 {
        self.row.as_ref().map_or(0., |r| {
            if self.turn != crate::table::Turn::Horizontal {
                r.line.width.max(r.h)
            } else {
                r.h
            }
        }) + self.inline
    }
    fn glyphs(&self) -> usize {
        self.row.as_ref().map_or(0, |r| r.line.glyphs.len())
            + self
                .inner
                .iter()
                .filter_map(|c| c.line.as_ref())
                .map(Self::glyphs)
                .sum::<usize>()
    }
    /// Whether the cell goes on with this on a new page. A page break in an
    /// inner table does not do that.
    fn breaks_page(&self) -> bool {
        self.row.as_ref().is_some_and(|r| r.page_break)
    }
    /// The lines of text in this one, also those of inner tables, each with
    /// its paragraph. `cell` is the outer cell, which has the text of all.
    fn collect_lines<'a>(&'a self, cell: &'a Cell, out: &mut Vec<(&'a OwnedRow, &'a Paragraph)>) {
        if let Some(row) = &self.row {
            out.push((row, &cell.paragraphs[self.paragraph]))
        }
        for line in self.inner.iter().filter_map(|c| c.line.as_ref()) {
            line.collect_lines(cell, out)
        }
    }
}
/// A cell of the table row being placed, and what is left of it.
struct Part<'c> {
    x: f32,
    w: f32,
    cell: &'c Cell,
    pad: [f32; 4],
    left: std::collections::VecDeque<CellRow<'c>>,
    /// How many were taken from `left` so far.
    consumed: usize,
    column: usize,
    /// The paragraphs that `left` starts within.
    tails: Vec<CellTail>,
}
/// The glyphs in the next `lines` of each cell.
fn glyphs_of(parts: &[Part<'_>], lines: usize) -> usize {
    let next = parts.iter().flat_map(|p| p.left.iter().take(lines));
    next.map(CellRow::glyphs).sum()
}
/// The end of a paragraph of a cell, without the lines on earlier pages.
struct CellTail {
    paragraph: usize,
    text: Paragraph,
    /// The byte it starts at.
    start: usize,
}
/// Where the text of a cell goes on, in the cell itself or in each cell of an
/// inner table row that is divided. By default all of it is still to come.
#[derive(Default)]
struct Rest<'c> {
    /// The paragraphs that are placed.
    done: Vec<Range<usize>>,
    tails: Vec<CellTail>,
    /// The cells of inner rows that began on an earlier page, and what the
    /// height of the row still asks for.
    begun: Vec<(&'c Cell, f32)>,
}
impl Rest<'_> {
    fn is_done(&self, paragraphs: &Range<usize>) -> bool {
        let holds = |d: &Range<usize>| d.start <= paragraphs.start && paragraphs.end <= d.end;
        !paragraphs.is_empty() && self.done.iter().any(holds)
    }
}
/// Shading and side borders on the page that a further row may carry on.
struct Boxed {
    paragraph: usize,
    /// Across the page, and down to where it is drawn.
    across: [f32; 2],
    bottom: f32,
    /// The space after the paragraph, which takes its shade.
    after: f32,
    fill: Option<(usize, Color)>,
    sides: [Option<usize>; 2],
}
/// How far shading and borders stand out from the text on each side in Word.
const OUTSET: f32 = 1.5;
/// Whether a letter is of the Arabic script.
pub fn is_arabic(c: char) -> bool {
    matches!(c, '\u{600}'..='\u{8ff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}
/// Two paragraphs with the same borders and indents share one box.
fn same_box(a: &Paragraph, b: &Paragraph) -> bool {
    match (&a.format.frame, &b.format.frame) {
        (Some(x), Some(y)) => {
            x.borders == y.borders
                && a.format.indent == b.format.indent
                && a.format.bidi == b.format.bidi
        }
        _ => false,
    }
}
fn thickness(border: &Border) -> f32 {
    border.width
        * if border.style == BorderStyle::Thick {
            2.
        } else if border.style == BorderStyle::Double {
            3.
        } else {
            1.
        }
}
/// The space Word gives a paragraph whose own space is automatic.
const AUTO_SPACE: f32 = 14.;
/// The paragraph above or below another one. A table between them keeps its
/// distance to both, and is all that they do not share.
#[derive(Clone, Copy)]
struct Near<'p> {
    paragraph: &'p Paragraph,
    direct: bool,
}
/// The paragraphs above and below, where there are any.
type Around<'p> = [Option<Near<'p>>; 2];
/// The neighbours of paragraph `i` in a cell, a header or a note.
fn around<'p>(i: usize, get: impl Fn(usize) -> Option<&'p Paragraph>) -> Around<'p> {
    [i.checked_sub(1), Some(i + 1)].map(|i| {
        i.and_then(&get).map(|paragraph| Near {
            paragraph,
            direct: true,
        })
    })
}
/// How a document spaces its paragraphs.
#[derive(Clone, Copy)]
struct Spaces {
    gap: Gap,
    /// The space after a paragraph that says nothing of it.
    after: f32,
}
impl Spaces {
    /// What `p` asks for on one side, above (0) or below (1).
    fn asked(self, p: &Paragraph, side: usize, near: Option<Near<'_>>) -> f32 {
        let f = &p.format;
        if f.auto_spacing[side] && self.gap == Gap::Larger {
            // None at the start and end of a cell or the document, and none
            // between the items of one list.
            let item = |n: &Near| {
                let other = &n.paragraph.format;
                n.direct
                    && other.auto_spacing[1 - side]
                    && !matches!(&*f.list, "" | "0")
                    && other.list == f.list
            };
            return match near {
                Some(n) if !item(&n) => AUTO_SPACE,
                _ => 0.,
            };
        }
        f.spacing[side].unwrap_or(if side == 1 { self.after } else { 0. })
    }
    fn kin(p: &Paragraph, near: Option<Near<'_>>) -> bool {
        p.format.contextual_spacing
            && near.is_some_and(|n| n.paragraph.format.style_id == p.format.style_id)
    }
    /// The space left above `p`, under what the paragraph before it leaves.
    fn above(self, p: &Paragraph, near: Option<Near<'_>>) -> f32 {
        if Self::kin(p, near) {
            return 0.;
        }
        let asked = self.asked(p, 0, near);
        match near.filter(|n| n.direct && self.gap == Gap::Larger) {
            Some(n) => {
                let this = Near {
                    paragraph: p,
                    direct: true,
                };
                (asked - self.asked(n.paragraph, 1, Some(this))).max(0.)
            }
            None => asked,
        }
    }
    /// The space `p` leaves below it.
    fn below(self, p: &Paragraph, near: Option<Near<'_>>) -> f32 {
        if Self::kin(p, near) {
            0.
        } else {
            self.asked(p, 1, near)
        }
    }
    /// Put the space of `p` into the height of its first and last rows, where
    /// the rows are placed one by one.
    fn add(self, rows: &mut [OwnedRow], p: &Paragraph, around: Around<'_>) {
        if let Some(row) = rows.first_mut() {
            let space = self.above(p, around[0]);
            row.space[0] = space;
            row.h += space
        }
        if let Some(row) = rows.last_mut().filter(|r| r.final_line) {
            let space = self.below(p, around[1]);
            row.space[1] = space;
            row.h += space
        }
    }
}
/// Mark the rows of `p` with their part in its shading and borders, which take
/// their room here.
fn enclose(rows: &mut [OwnedRow], p: &Paragraph, around: Around<'_>, spaces: Spaces) {
    let Some(frame) = &p.format.frame else {
        return;
    };
    let [before, after] = around.map(|n| n.filter(|n| n.direct).map(|n| n.paragraph));
    let before = before.filter(|b| same_box(b, p));
    let joined = [before.is_some(), after.is_some_and(|a| same_box(p, a))];
    let room = |b: &Option<Border>| b.as_ref().map_or(0., |b| thickness(b) + b.space);
    let [top, _, bottom, _, between] = &frame.borders;
    let count = rows.len();
    let below = spaces.below(p, around[1]);
    for (i, row) in rows.iter_mut().enumerate() {
        let ends = [i == 0, i + 1 == count];
        let above = match (ends[0], joined[0]) {
            (true, false) => room(top),
            (true, true) => between.as_ref().map_or(0., |b| room(between) + b.space),
            _ => 0.,
        };
        let under = if ends[1] && !joined[1] {
            room(bottom)
        } else {
            0.
        };
        row.h += above + under;
        row.edge = Edge {
            pad: [above, under],
            ends,
            joined,
            after: below,
            from: before
                .filter(|_| ends[0])
                .map_or(std::ptr::from_ref(p), std::ptr::from_ref) as usize,
        }
    }
}
/// The rows were made of the text of `p` from byte `start` on: they carry on
/// its box and its offsets.
fn continued(rows: &mut [OwnedRow], p: &Paragraph, start: usize) {
    if let Some(first) = rows.first_mut() {
        let above = std::mem::take(&mut first.edge.pad[0]) + std::mem::take(&mut first.space[0]);
        first.h -= above;
        if p.format.frame.is_some() {
            first.edge.ends[0] = false;
            first.edge.from = std::ptr::from_ref(p) as usize;
        }
    }
    for line in rows.iter_mut().map(|r| &mut r.line) {
        line.range.start += start;
        line.range.end += start;
        line.glyphs.iter_mut().for_each(|g| g.byte += start);
        line.carets.iter_mut().for_each(|c| c.byte += start);
    }
}
// Keep hatch geometry bounded even for very large imported page sizes.
// Paths use the same ink and paper transformations as borders in dark mode.
fn hatch(items: &mut Vec<Item>, r: Rect, p: &Pattern) {
    if r.w <= 0. || r.h <= 0. {
        return;
    }
    let kind = p.kind.to_ascii_lowercase();
    let pct = kind.strip_prefix("pct").and_then(|s| s.parse::<u8>().ok());
    let step = (if pct.is_some() { 2. } else { 4.0_f32 }).max((r.w + r.h) / 512.);
    let width = step
        * match pct {
            Some(n) => (f32::from(n) / 100.).clamp(0.01, 1.).sqrt(),
            None if kind.starts_with("thin") => 0.25,
            None => 0.5,
        };
    let mut commands = Vec::new();
    let mut segment = |x: f32, y: f32, u: f32, v: f32| {
        commands.push(PathCommand::MoveTo([r.x + x, r.y + y]));
        commands.push(PathCommand::LineTo([r.x + u, r.y + v]));
    };
    let cross = kind.ends_with("cross");
    if kind.contains("diag") {
        for mirror in [false, true] {
            if !cross && mirror != kind.contains("reverse") {
                continue;
            }
            let flip = |x: f32| if mirror { r.w - x } else { x };
            for i in 1..((r.w + r.h) / step).ceil() as usize {
                let d = i as f32 * step;
                segment(
                    flip((d - r.h).max(0.)),
                    d.min(r.h),
                    flip(d.min(r.w)),
                    (d - r.w).max(0.),
                );
            }
        }
    } else {
        if pct.is_some() || kind.contains("horz") {
            for i in 0..(r.h / step).ceil() as usize {
                let y = (i as f32 + 0.5) * step;
                if y <= r.h {
                    segment(0., y, r.w, y)
                }
            }
        }
        if cross || kind.contains("vert") {
            for i in 0..(r.w / step).ceil() as usize {
                let x = (i as f32 + 0.5) * step;
                if x <= r.w {
                    segment(x, 0., x, r.h)
                }
            }
        }
    }
    if !commands.is_empty() {
        items.push(Item::Path {
            commands,
            fill: None,
            stroke: Some(StrokeStyle {
                color: p.ink,
                width,
                dash: if pct.is_some() && width < step {
                    vec![width, step - width]
                } else {
                    vec![]
                },
            }),
        })
    }
}

fn word_box(items: &mut Vec<Item>, r: Rect, b: Border) {
    let gap = b.space + thickness(&b) / 2.;
    let xs = [r.x - gap, r.x + r.w + gap];
    let ys = [r.y - gap, r.y + r.h + gap];
    for x in xs {
        rule(items, [x, x], ys, &b);
    }
    for y in ys {
        rule(items, xs, [y, y], &b);
    }
}
/// Draw one straight line of a border, `x` and `y` from where to where along
/// its middle, and say where its items start.
fn rule(items: &mut Vec<Item>, x: [f32; 2], y: [f32; 2], b: &Border) -> usize {
    let mut b = *b;
    if b.style == BorderStyle::Thick {
        b.width *= 2.;
    }
    let at = items.len();
    // The middle of the line, or of each of the two of a double one.
    let shifts: &[f32] = if b.style == BorderStyle::Double {
        &[-1., 1.]
    } else {
        &[0.]
    };
    for shift in shifts {
        let by = shift * b.width;
        let (dx, dy) = if x[0] == x[1] { (by, 0.) } else { (0., by) };
        items.push(Item::Path {
            commands: vec![
                PathCommand::MoveTo([x[0] + dx, y[0] + dy]),
                PathCommand::LineTo([x[1] + dx, y[1] + dy]),
            ],
            fill: None,
            stroke: Some(StrokeStyle {
                color: b.color,
                width: b.width,
                dash: match b.style {
                    BorderStyle::Dotted => vec![b.width, b.width],
                    BorderStyle::Dashed => vec![b.width * 4., b.width * 2.],
                    _ => vec![],
                },
            }),
        })
    }
    at
}
/// Hard page safety ceiling for pathological documents (e.g. infinite page breaks).
pub const MAX_PAGES: usize = 10_000;
// Every document that a layout of 350,000 units and 512 pages could show has
// to open in full. These two are that allowance, for the whole document: within
// it, none of the limits on work below stops the layout.
const SMALL_DOCUMENT: usize = 350_000;
const SMALL_DOCUMENT_PAGES: usize = 512;
/// Glyphs, rows and drawings placed on a single page (per-page bound so long
/// documents paginate to the end while hostile single-page inputs stay
/// bounded). Not below [`SMALL_DOCUMENT`], which may all be on one page.
const PAGE_BUDGET: usize = SMALL_DOCUMENT;
/// A paragraph or table row is shaped before it is split across pages, so it
/// may hold as much as can be shaped between two page starts.
const PENDING_BUDGET: usize = PAGE_SHAPED;
/// Bound retained rows and drawing items across pages, including repeated headers.
/// Thirty thousand paragraphs of two lines each stay within it.
const DOCUMENT_BUDGET: usize = 6_000_000;
/// Glyphs and rows shaped between two page starts, including clipped headers
/// and notes. A row that covers many pages is shaped on its first one.
const PAGE_SHAPED: usize = 700_000;
/// Glyphs and rows shaped in one layout pass, beside those of the pages that
/// are done. Text is shaped once, twice at most; what is left is for text
/// shaped again on every page, such as a text box in a header or a paragraph
/// with a page number that covers many pages.
const DOCUMENT_SHAPED: usize = 6_000_000;
/// Total uncached header/footer shaping across a layout pass, preventing a
/// hostile document with hundreds of distinct section widths and giant headers
/// from defeating the running-header cache.
const RUNNING_SHAPED: usize = 700_000;
/// What a document of many pages may shape of them for each page instead: a
/// header of several lines with a page number in it is not hostile.
const RUNNING_SHAPED_PAGE: usize = 1_000;
/// Glyphs on one page before the text continues on the next.
const PAGE_GLYPHS: usize = 32_000;
/// Maximum pages split by the per-page glyph cap (`PAGE_GLYPHS`) in one pass,
/// bounding hostile exact-1pt/tiny-text bombs while never affecting normal pages.
const MAX_CROWDED_PAGES: usize = 12;
/// Floating drawings, and pictures of any kind, on one page.
const PAGE_FLOATS: usize = 256;
const PAGE_PICTURES: usize = 1024;
/// Decoded picture area on one page, in page areas. A paragraph or row that
/// opens the page has as much again for its floating pictures; the renderer
/// allows for both.
const PAGE_PICTURE_AREA: f32 = 4.;
/// Indents leave at least this much of the column.
const MIN_WIDTH: f32 = 36.;
/// Minimum leading for lines without an explicit exact height.
const MIN_LEADING: f32 = 0.8;

/// Text larger than this can be too high for the room that headers and notes
/// have on a page. It is shown all the same, in part when it is higher than
/// the page.
const LARGE: f32 = 144.;

/// Whether a paragraph has large text, or its end is as high.
fn large(p: &Paragraph) -> bool {
    p.format.para_mark_size.is_some_and(|size| size > LARGE)
        || p.runs.iter().any(|run| {
            let sizes = [run.format.size, run.format.cs_size];
            !run.text.is_empty() && sizes.into_iter().flatten().any(|size| size > LARGE)
        })
}

/// The least room a row of a note takes: large text has that of `LARGE`.
fn least(row: &OwnedRow) -> f32 {
    let sizes = row.line.glyphs.iter().map(|g| g.size);
    let size = sizes.fold(LARGE, f32::max);
    if size > LARGE {
        row.h * LARGE / size
    } else {
        row.h
    }
}

/// Shortest row a paragraph can produce, to bound the rows that fit a height.
fn min_row(p: &Paragraph) -> f32 {
    if let Some(sz) = p.format.para_mark_size {
        return sz.max(1.);
    }
    match p.format.spacing[2] {
        Some(s) if s < 0. => (8. * -s).max(1.),
        Some(s) => s.max(1.),
        None => 8.,
    }
}
/// `bleed` is the room outside the column that an outdent may use on the
/// physical left and right, so text never leaves the page. `directed` says
/// that the source records a direction for every run.
/// Refused for its spans alone, so that fewer of them can still do.
const SPANS: &str = "paragraph spans";
/// Use the same strokes in raster output, print and PDF.
fn underline(page: &mut Page, x: f32, w: f32, y: f32, ink: Color, kind: &str) {
    if w <= 0. {
        return;
    }
    let mut stroke = |a: f32, b: f32, dy: f32, end: f32| {
        page.items
            .push(Item::TextLine([x + a, y + dy], [x + b, y + end], ink))
    };
    match kind {
        "double" => {
            stroke(0., w, 0., 0.);
            stroke(0., w, 1.6, 1.6);
        }
        "thick" => {
            for dy in [-0.55, 0., 0.55] {
                stroke(0., w, dy, dy);
            }
        }
        "dotted" | "dash" | "wave" => {
            let (length, step) = match kind {
                "dotted" => (0.8, 2.),
                "dash" => (3.5, 5.5),
                _ => (1.6, 1.6),
            };
            let mut a = 0.;
            let mut dy = 0.65;
            while a < w {
                let b = (a + length).min(w);
                if kind == "wave" {
                    stroke(a, b, dy, -dy);
                    dy = -dy;
                } else {
                    stroke(a, b, 0., 0.);
                }
                a += step;
            }
        }
        _ => stroke(0., w, 0., 0.),
    }
}
/// What the text asks for beyond its font: its height on the line, and its
/// capitals. `p` is the format of its paragraph.
fn shown(f: &Format, p: &Format) -> Style {
    Style {
        script: f.script,
        text_scale: f.text_scale,
        kern: f.kern,
        features: f.features,
        raised: f.raised,
        mark: f.generated_marker,
        fixed_line: matches!(crate::edit::Pitch::of(p), crate::edit::Pitch::Exactly(_)),
        caps: if f.caps {
            Caps::All
        } else if f.small_caps {
            Caps::Small
        } else {
            Caps::None
        },
        ..Default::default()
    }
}
/// The signs that text drawn in `font` stands for. The mark of a list is what
/// it looks like already.
fn symbols(font: &str, f: &Format) -> Option<Symbols> {
    if f.generated_marker {
        return None;
    }
    let set = |font: &str, letters| {
        let font = SymbolFont::named(font)?;
        Some(Symbols { font, letters })
    };
    // Private use characters mean the symbol font, whatever the direction.
    set(font, true).or_else(|| {
        let others = [&f.font, &f.western_font, &f.cs_font];
        others.into_iter().find_map(|font| set(font, false))
    })
}
/// The text as it is read, with signs in place of the letters of a font such
/// as Wingdings.
pub(crate) fn signs(r: &Run) -> std::borrow::Cow<'_, str> {
    let name = [&r.format.font, &r.format.western_font];
    let name = name.into_iter().find(|name| !name.is_empty());
    let symbols = symbols(name.map_or("", |name| name), &r.format);
    if symbols.is_none() {
        return r.text.as_str().into();
    }
    let look = Style {
        symbols,
        ..Default::default()
    };
    let sign = |c| if c == '\u{2011}' { c } else { look.letter(c) };
    r.text.chars().map(sign).collect::<String>().into()
}
#[allow(clippy::too_many_arguments)]
fn lines(
    doc: &Document,
    p: &Paragraph,
    width: f32,
    rtl: Option<bool>,
    bleed: [f32; 2],
    max_lines: usize,
    directed: bool,
    editing: bool,
    show_hidden: bool,
    numbers: Option<PageNumbers>,
    default_tab_stop: f32,
    beside: &[[f32; 2]],
) -> Result<Vec<OwnedRow>> {
    let lines = |cut| {
        lines_with(
            doc,
            p,
            width,
            rtl,
            bleed,
            max_lines,
            directed,
            editing,
            show_hidden,
            numbers,
            default_tab_stop,
            cut,
            beside,
        )
    };
    // Each is tried only when the one before it takes too many spans, so
    // nothing that is shown already looks different for the later ones.
    for cut in [Cut::Full, Cut::Plain, Cut::Joined] {
        match lines(cut) {
            Err(SPANS) => continue,
            done => return done,
        }
    }
    Err("paragraph limit")
}
/// How the text of a run is cut into spans. A long paragraph with fewer has
/// less of its look, but is shown.
#[derive(Clone, Copy, PartialEq)]
enum Cut {
    /// A font for each script.
    Full,
    /// One font for the text that is not Arabic.
    Plain,
    /// Also, spaces and punctuation stay with the text before them. Otherwise
    /// every Arabic word takes two spans, its own and that of the space.
    Joined,
}
#[allow(clippy::too_many_arguments)]
fn lines_with(
    doc: &Document,
    p: &Paragraph,
    width: f32,
    rtl: Option<bool>,
    bleed: [f32; 2],
    max_lines: usize,
    directed: bool,
    editing: bool,
    show_hidden: bool,
    numbers: Option<PageNumbers>,
    default_tab_stop: f32,
    cut: Cut,
    beside: &[[f32; 2]],
) -> Result<Vec<OwnedRow>> {
    let plain = cut != Cut::Full;
    let mut text = String::new();
    // Floating pictures are not part of the laid out text. An editor still
    // counts them in the paragraph's offsets: where each was, and its length.
    let mut gaps: Vec<(usize, usize)> = vec![];
    let mut spans = vec![];
    let mut runs = vec![];
    let f = &p.format;
    let direction = f.bidi.or(rtl);
    let (before, after) = match direction {
        Some(true) => (bleed[1], bleed[0]),
        Some(false) => (bleed[0], bleed[1]),
        None => (bleed[0].min(bleed[1]), bleed[0].min(bleed[1])),
    };
    let min = width.min(MIN_WIDTH);
    let mut start = f.indent[0].max(-before);
    let mut end = f.indent[1].max(-after);
    let over = start + end - (width - min);
    if over > 0. {
        let cut = over.min(start.max(0.));
        start -= cut;
        end -= (over - cut).min(end.max(0.));
    }
    let column_width = width;
    let width = (width - start - end).max(min);
    let hyphenate = doc
        .hyphenation
        .automatic
        .unwrap_or(f.hyphenate || f.suppress_auto_hyphens == Some(false))
        && f.suppress_auto_hyphens != Some(true);
    let mut first = f.indent[2].clamp(-(start + before).max(0.), (width - min).max(0.));
    // The source number of the last run, and the run number given to its spans.
    let mut source = (0u32, 0u32);
    // Whether the last letter was a Latin one.
    let mut latin = false;
    for (idx, r) in p.runs.iter().enumerate() {
        if (r.format.hidden && !show_hidden)
            || r.picture.as_ref().is_some_and(|i| i.anchor.is_some())
        {
            gaps.push((text.len(), r.text.len()));
            continue;
        }
        let format = &r.format;
        // Neighbours that came from one source run stay one run for the text
        // layout. A run without a source number stands on its own.
        if format.run == 0 || format.run != source.0 {
            source = (format.run, source.1 + 1)
        }
        let offset = text.len();
        let dynamic;
        let run_text: &str = if !editing && r.format.field.is_some() {
            if r.format.field_continuation {
                ""
            } else {
                dynamic = numbers.and_then(|numbers| numbers.display(r.format.field?, &r.text));
                dynamic.as_deref().unwrap_or(&r.text)
            }
        } else {
            &r.text
        };
        if offset + run_text.len() > 131072 {
            return Err("paragraph limit");
        }
        text.push_str(run_text);
        // Align a generated list marker on a hanging-indent paragraph to the
        // hanging stop (matching Word's implicit tab after a list bullet/number)
        // while keeping `Run::text` unchanged.
        if format.generated_marker && first < -0.5 && run_text.ends_with(' ') && run_text.len() >= 2
        {
            let marker_font_name = if !format.font.is_empty() {
                &format.font
            } else {
                &format.western_font
            };
            let font = Font::resolve(marker_font_name, format.bold, format.italic);
            let asked = Some(Font::asked_line(
                marker_font_name,
                format.bold,
                format.italic,
            ));
            let sz = format.size.unwrap_or(12.);
            let shown = shown(format, &p.format);
            let prefix_end = run_text.len() - 1;
            // Measure the actual shaped prefix, including ligatures, fallback
            // fonts, and horizontal scaling. Move the leading edge inward by
            // exactly the amount taken from the spacer after the marker.
            let prefix = Span {
                range: 0..prefix_end,
                style: Style {
                    font,
                    size: sz,
                    rtl: format.rtl,
                    letter_spacing: format.letter_spacing,
                    language: format.language,
                    run: source.1,
                    italic: format.italic,
                    asked,
                    ..shown
                },
            };
            let prefix_w = nosos_text::measure(
                &run_text[..prefix_end],
                std::slice::from_ref(&prefix),
                Options {
                    width: 32000.,
                    rtl: direction,
                    eastern_digits: f.eastern,
                    directed_runs: directed,
                    ..Default::default()
                },
            )
            .map_err(|_| "paragraph limit")?
            .width;
            tracing::trace!(width=prefix_w,alignment=?format.marker_alignment,scale=?format.text_scale,"measured list marker");
            if -first > prefix_w + 0.5 {
                let available = (-first - prefix_w - 2.).max(0.);
                first += match format.marker_alignment {
                    MarkerAlignment::Start => 0.,
                    MarkerAlignment::Center => available * 0.5,
                    MarkerAlignment::End => available,
                };
                let target = -first;
                spans.push(Span {
                    range: offset..offset + prefix_end,
                    ..prefix
                });
                runs.push(idx);
                spans.push(Span {
                    range: offset + prefix_end..text.len(),
                    style: Style {
                        font,
                        size: sz,
                        rtl: format.rtl,
                        object_width: (target - prefix_w).min(width),
                        letter_spacing: 0.,
                        language: format.language,
                        run: source.1,
                        italic: format.italic,
                        asked,
                        ..shown
                    },
                });
                runs.push(idx);
                continue;
            }
        }
        let mut prev = None;
        // Word draws the plain digits of a right-to-left run in the font for
        // Latin text, unless they follow Latin letters.
        let numerals = directed
            && !plain
            && format.rtl
            && !f.eastern
            && !format.font.is_empty()
            && !format.cs_font.is_empty()
            && format.font != format.cs_font;
        for (pos, c) in run_text.char_indices() {
            if c.is_alphabetic() {
                latin = !is_arabic(c)
            }
            let neutral = c.is_whitespace() || c.is_ascii_punctuation();
            if cut == Cut::Joined && neutral && prev.is_some() {
                continue;
            }
            let number = numerals
                && !latin
                && (c.is_ascii_digit()
                    || (prev == Some(3)
                        && matches!(c, '.' | ',')
                        && run_text[pos + 1..].starts_with(|c: char| c.is_ascii_digit())));
            let script = if number {
                3
            } else if is_arabic(c) {
                1
            } else if !c.is_ascii() && !plain && !format.western_font.is_empty() {
                2
            } else {
                0
            };
            if prev == Some(script) {
                continue;
            }
            prev = Some(script);
            let cs = script == 1 || format.rtl;
            let font = if script == 3 {
                &format.font
            } else if cs && !format.cs_font.is_empty() {
                &format.cs_font
            } else if script == 2 || format.font.is_empty() {
                &format.western_font
            } else {
                &format.font
            };
            // Word goes by the direction of the run here, not by its letters,
            // and never takes the bold and italic of Latin text for Arabic.
            let arabic = if directed { format.rtl } else { cs };
            let bold = if arabic {
                format.cs_bold.unwrap_or(!directed && format.bold)
            } else {
                format.bold
            };
            let italic = if arabic {
                format.cs_italic.unwrap_or(!directed && format.italic)
            } else {
                format.italic
            };
            let size = if cs {
                format.cs_size.or(format.size)
            } else {
                format.size
            };
            if let Some(last) = spans.last_mut() {
                let last: &mut Span = last;
                last.range.end = offset + pos
            }
            spans.push(Span {
                range: offset + pos..text.len(),
                style: Style {
                    font: Font::resolve(font, bold, italic),
                    size: size.unwrap_or(12.),
                    rtl: format.rtl,
                    object_width: format.equation.as_ref().map_or_else(
                        || r.picture.as_ref().map_or(0., |i| i.width.min(width)),
                        |m| m.width.min(width).min(4096.),
                    ),
                    letter_spacing: format.letter_spacing,
                    // Each run keeps its own language. The paragraph's is
                    // only the default for runs without one.
                    language: if hyphenate && !arabic {
                        format
                            .proofing
                            .as_ref()
                            .and_then(|p| p.latin.as_deref())
                            .map(nosos_text::hyphen_language)
                            .or(format.language)
                    } else {
                        format.language
                    },
                    run: source.1,
                    italic,
                    asked: Some(Font::asked_line(font, bold, italic)),
                    symbols: symbols(font, format),
                    ..shown(format, &p.format)
                },
            });
            runs.push(idx);
            if spans.len() > 16384 {
                return Err(SPANS);
            }
        }
    }
    let has_inline_graphic = p.format.graphics.as_deref().is_some_and(|gs| {
        gs.iter()
            .any(|g| matches!(g.placement, GraphicPlacement::Inline))
    });
    // The caret needs a line to stand on beside a floating picture or inline VML graphic.
    if text.is_empty() && (!gaps.is_empty() || has_inline_graphic) && !editing && !sided(p) {
        return Ok(vec![]);
    }
    let options = Options {
        first_line_indent: first,
        width,
        tab_width: default_tab_stop.clamp(1., 4096.),
        max_lines: max_lines.max(1),
        rtl: direction,
        justify: matches!(&*f.align, "justify" | "both" | "distribute"),
        eastern_digits: f.eastern,
        hyphenate,
        hyphenation_zone: doc.hyphenation.zone.unwrap_or(0) as f32 / 20.,
        consecutive_hyphen_limit: doc.hyphenation.limit.unwrap_or(0),
        auto_space_de: f.auto_space_de.unwrap_or(false),
        auto_space_dn: f.auto_space_dn.unwrap_or(false),
        character_spacing: doc.compat.character_spacing.unwrap_or_default(),
        balance_widths: doc.compat.balance_widths,
        retain_trailing_spaces: doc.compat.underline_trailing_spaces,
        expand_shift_return: directed && !doc.compat.do_not_expand_shift_return,
        language: f.language,
        directed_runs: directed,
        limits: nosos_text::Limits {
            bytes: 131072,
            spans: 16384,
            grapheme: 1024,
        },
        ..Default::default()
    };
    let rel_tabs: Vec<_> = f
        .tab_stops
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|s| s.alignment != nosos_text::TabAlignment::Bar)
        .map(|s| nosos_text::TabStop {
            // The shaper measures from the leading edge in both directions.
            // Reserve the page number's width even for a physical left stop.
            position: if f.contents {
                width - end - start
            } else {
                s.position - start
            },
            alignment: if f.contents {
                nosos_text::TabAlignment::Right
            } else {
                s.alignment
            },
            ..*s
        })
        .collect();
    let mut out: Vec<OwnedRow> = vec![];
    let mut page_break = false;
    let mut column_break = false;
    // What the pictures at the sides take from each line, beyond the indents.
    let taken: Vec<[f32; 2]> = beside
        .iter()
        .enumerate()
        .map(|(i, [left, right])| {
            let lead = start + if i == 0 { first } else { 0. };
            let (l, r) = match direction {
                Some(true) => (end, lead),
                _ => (lead, end),
            };
            [(left - l).max(0.), (right - r).max(0.)]
        })
        .collect();
    let narrower: Vec<f32> = taken.iter().map(|[l, r]| l + r).collect();
    let normalized;
    let input = if text.contains('\u{b}') {
        normalized = text.replace('\u{b}', "\u{c}");
        &normalized
    } else {
        &text
    };
    let mut lines = nosos_text::layout_beside(input, &spans, options, &rel_tabs, &narrower)
        .map_err(|error| match error {
            nosos_text::Error::Font => "no fonts registered",
            _ => "paragraph limit",
        })?;
    // A trailing column break leaves an editable empty line at the
    // top of the next column, with its own paragraph-relative caret.
    if text.ends_with('\u{b}') && lines.len() < max_lines {
        if let Some(last) = lines
            .last()
            .filter(|l| l.range.end == text.len() && !l.truncated)
        {
            let mut blank = last.clone();
            blank.range = text.len()..text.len();
            blank.glyphs.clear();
            blank.leaders.clear();
            blank.width = 0.;
            blank.kashidas = 0;
            blank.carets = vec![nosos_text::Caret {
                x: 0.,
                byte: text.len(),
                affinity: nosos_text::Affinity::Downstream,
            }];
            lines.push(blank);
        }
    }
    // Prefix sums avoid scanning every hidden run for every caret.
    let mut omitted = vec![0usize];
    for &(_, len) in &gaps {
        omitted.push(omitted.last().copied().unwrap_or(0) + len);
    }
    for mut line in lines {
        for g in &mut line.glyphs {
            g.span = g.span.and_then(|i| runs.get(i).copied())
        }
        let mut size = 0f32;
        let mut above = 0f32;
        let mut below = 0f32;
        for g in &line.glyphs {
            let format = &p.runs[g.span.ok_or("missing span")?].format;
            if let Some(r) = &format.ruby {
                above = above.max(r.raise + r.size);
            }
            if let Some(mark) = format.emphasis {
                if mark == crate::typography::Emphasis::UnderDot {
                    below = below.max(g.size * 0.6);
                } else {
                    above = above.max(g.size * 1.35);
                }
            }
            if format.art.is_some() {
                above = above.max(g.size * 1.7);
                below = below.max(g.size * 0.6);
            }
            if format
                .effects
                .as_ref()
                .is_some_and(|e| e.reflection.is_some())
            {
                below = below.max(g.size);
            }
        }
        line.metrics.ascent = line.metrics.ascent.max(above);
        line.metrics.descent = line.metrics.descent.max(below);
        let mut h = if line.glyphs.is_empty() {
            let empty_size = f.para_mark_size.or(f.size).unwrap_or(12.);
            let empty_font_name = if !f.para_mark_font.is_empty() {
                &f.para_mark_font
            } else if !f.font.is_empty() {
                &f.font
            } else {
                &f.western_font
            };
            let asked = Font::asked_line(empty_font_name, f.bold, f.italic);
            let nat = asked.iter().sum::<f32>() * empty_size;
            if nat > 0. {
                nat
            } else {
                empty_size * 1.2
            }
        } else {
            let nat = line.metrics.ascent + line.metrics.descent + line.metrics.line_gap;
            let mut h = if nat > 0. { nat } else { 14. };
            for g in &line.glyphs {
                let r = &p.runs[g.span.ok_or("missing span")?];
                size = size.max(g.size);
                if let Some(m) = &r.format.equation {
                    let scale = g.advance / m.width;
                    line.metrics.ascent = line.metrics.ascent.max(m.axis * scale + g.size * 0.25);
                    line.metrics.descent = line
                        .metrics
                        .descent
                        .max((m.height - m.axis) * scale - g.size * 0.25);
                    h = h.max(line.metrics.ascent + line.metrics.descent + line.metrics.line_gap);
                }
                if let Some(i) = r.picture.as_ref().filter(|i| i.width > 0.) {
                    h = h.max(i.height * g.advance / i.width + 4.);
                }
            }
            h
        };
        // The first line is set in a box narrowed, or for a hanging indent
        // widened, at its starting edge. Alignment happens inside that box.
        let indent = if out.is_empty() { first } else { 0. };
        let [left, right] = taken.get(out.len()).copied().unwrap_or_default();
        let space = (width - indent - left - right - line.width).max(0.);
        let dx = match &*f.align {
            "center" => space / 2.,
            "right" if f.bidi == Some(true) => 0.,
            "left" if f.bidi == Some(true) => space,
            "right" | "physical-right" => space,
            "left" | "physical-left" => 0.,
            "end" if !line.rtl => space,
            "end" => 0.,
            _ if line.rtl => space,
            _ => 0.,
        };
        let dx = dx + left + if line.rtl { end } else { start + indent };
        let line_rtl = f.bidi.or(rtl).unwrap_or(line.rtl);
        if let Some(spacing) = f.spacing[2] {
            h = if spacing < 0. {
                h * (-spacing)
            } else if f.line_rule_at_least {
                h.max(spacing)
            } else {
                spacing.max(1.)
            }
        }
        let exact = f.spacing[2].is_some_and(|s| s > 0.) && !f.line_rule_at_least;
        if exact {
            // Limit extreme overprinting to four em heights per line pitch.
            // Otherwise a tiny pitch can exhaust the page's glyph area budget.
            h = h.max(size * 0.25);
        } else if !line.glyphs.is_empty() {
            h = h.max(size * MIN_LEADING);
            if line.glyphs.iter().any(|g| g.font.is_alexandria()) {
                h = h.max(line.metrics.ascent + line.metrics.descent);
            }
        }
        let ends = text[line.range.clone()].ends_with('\u{c}');
        let next_column = text[line.range.clone()].ends_with('\u{b}');
        if ends || next_column {
            line.range.end -= 1;
            line.glyphs.retain(|g| g.byte < line.range.end);
            // Selection walks visual caret pairs. A break can be the
            // leftmost cluster in RTL, so removing only its end would
            // pair every remaining caret with the wrong neighbour.
            if let Some(index) = line
                .carets
                .as_chunks::<2>()
                .0
                .iter()
                .position(|pair| pair.iter().any(|c| c.byte > line.range.end))
            {
                let at = index * 2;
                line.carets.drain(at..at + 2);
                if line.carets.is_empty() {
                    line.carets.push(nosos_text::Caret {
                        x: 0.,
                        byte: line.range.end,
                        affinity: nosos_text::Affinity::Downstream,
                    });
                }
            }
        }
        let (final_line, mut row_text) = (
            line.range.end == text.len(),
            text[line.range.clone()].to_owned(),
        );
        if editing
            && !options.retain_trailing_spaces
            && (final_line || ends || next_column || row_text.ends_with(['\n', '\r']))
        {
            trailing_space_carets(&mut line, &row_text, h);
        }
        if editing && !gaps.is_empty() {
            // The editor and PDF cluster offsets are in source bytes. Reserve
            // those bytes without exposing the hidden text to either consumer.
            let mut padded = String::new();
            let mut from = line.range.start;
            let start_gap = gaps.partition_point(|&(at, _)| at < line.range.start);
            for &(at, len) in gaps[start_gap..]
                .iter()
                .take_while(|(at, _)| *at < line.range.end)
            {
                padded.push_str(&text[from..at]);
                padded.extend(std::iter::repeat_n(' ', len));
                from = at;
            }
            padded.push_str(&text[from..line.range.end]);
            row_text = padded;
            // A caret at a floating picture stands before it.
            let shift = |byte: usize, after: bool| {
                byte + omitted[gaps.partition_point(|&(at, _)| at < byte || (after && at == byte))]
            };
            line.range = shift(line.range.start, false)..shift(line.range.end, false);
            for g in &mut line.glyphs {
                g.byte = shift(g.byte, true)
            }
            for c in &mut line.carets {
                c.byte = shift(c.byte, false)
            }
        }
        out.push(OwnedRow {
            column_break,
            page_break,
            final_line,
            text: row_text,
            line,
            h,
            dx,
            column_width,
            extent: if line_rtl {
                [end + left, column_width - start - first.min(0.) - right]
            } else {
                [start + first.min(0.) + left, column_width - end - right]
            },
            edge: Edge::default(),
            space: [0.; 2],
        });
        page_break = ends;
        column_break = next_column;
    }
    Ok(out)
}

/// Shaping collapses trailing spaces to keep them out of line width and
/// alignment. At a hard break or paragraph end each typed space still needs
/// its own caret interval, at the spacing of the editor's formatting dots.
fn trailing_space_carets(line: &mut Line, text: &str, height: f32) {
    let shown = text.trim_end_matches(['\n', '\r']);
    let start = line.range.start + shown.trim_end_matches(' ').len();
    let end = line.range.start + shown.len();
    if start == end {
        return;
    }
    let step = (height * 0.72).clamp(6., 18.) * 0.32;
    let step = if line.rtl { -step } else { step };
    for caret in &mut line.carets {
        // Both sides of a line break stay together beyond the last space.
        if caret.byte > start {
            caret.x += (caret.byte.min(end) - start) as f32 * step;
        }
    }
}

/// A flowed header or footer: its paragraphs, the column, the direction, the
/// height it may take and the margin room on each side, which decides how far
/// an outdent may reach. Sections that agree on all of these share it.
type Running = (usize, usize, u32, u32, Option<bool>, [u32; 2]);
/// Properties shared by every use of one header or footer, across section widths.
/// Even a clipped header can contain thousands of paragraphs after its visible rows.
#[derive(Default)]
struct RunningContent<'a> {
    dynamic: bool,
    /// Whether any of its text is large. Asked once, not on every page.
    large: bool,
    floats: Vec<&'a Paragraph>,
    anchored: Vec<&'a Paragraph>,
    inline: Vec<(&'a Graphic, f32)>,
}

impl<'a> RunningContent<'a> {
    fn collect(set: &'a [Paragraph]) -> Self {
        let mut content = Self::default();
        for p in set {
            content.dynamic |= p.runs.iter().any(|r| r.format.field.is_some());
            content.large = content.large || large(p);
            if content.floats.len() < PAGE_FLOATS
                && p.runs
                    .iter()
                    .any(|r| r.picture.as_ref().is_some_and(|i| i.anchor.is_some()))
            {
                content.floats.push(p);
            }
            if let Some(graphics) = &p.format.graphics {
                if graphics
                    .iter()
                    .any(|g| matches!(g.placement, GraphicPlacement::Anchored { .. }))
                {
                    content.anchored.push(p);
                }
                let indent = p.format.indent[0].max(0.);
                content.inline.extend(
                    graphics
                        .iter()
                        .filter(|g| matches!(g.placement, GraphicPlacement::Inline))
                        .map(|g| (g, indent)),
                );
            }
        }
        content
    }
}

/// The rows of a paragraph that are still to be placed.
#[derive(Clone)]
struct Flow {
    rows: std::collections::VecDeque<OwnedRow>,
    /// The number of the next one, and of all.
    next: usize,
    count: usize,
    /// The width of the column and the page they were broken for.
    width: f32,
    page: usize,
    /// Where the paragraph began, for the drawings anchored to it: the pages
    /// so far, the column and how far down it.
    anchor: (usize, usize, f32),
    /// Which of them have the next one beside them.
    paired: Vec<bool>,
    /// The strips of the page that they pass over, and no other text does.
    passed: Vec<(f32, f32)>,
    /// The text they were broken from when it is not all of the paragraph, and
    /// the byte it starts at.
    tail: Option<(Arc<Paragraph>, usize)>,
}
/// Cached shaped rows for a single body paragraph block.
#[derive(Clone)]
struct CachedPara {
    width_bits: u32,
    bleed: [u32; 2],
    rtl: Option<bool>,
    default_tab_bits: u32,
    rows: Arc<[OwnedRow]>,
    clipped: bool,
    shaped_cost: usize,
}
/// Boundary state recorded at the start of every laid-out page.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PageStart {
    blank: bool,
    counter: Option<LineCounter>,
    section_idx: usize,
    block_idx: usize,
    /// `true` when the page starts cleanly at the beginning of `block_idx`
    /// with no mid-block carryover from an earlier page.
    clean_boundary: bool,
    first_page: usize,
    suppress_before: bool,
    skip_first_before: bool,
    /// Work retained on this page, charged when the page is finished: all of
    /// it, and without the points of drawings.
    cost: usize,
    plain_cost: usize,
}
/// Continuation cursor at the lazy frontier of a [`DocumentLayout`].
#[derive(Clone, Debug)]
struct Frontier {
    counter: Option<LineCounter>,
    section_idx: usize,
    block_idx: usize,
    first_page: usize,
    suppress_before: bool,
    skip_first_before: bool,
    finished: bool,
    stopped: bool,
    clipped: bool,
    saw_numpages: bool,
}
/// Previous laid-out suffix kept during incremental re-layout for convergence splicing.
struct OldTail {
    pages: Vec<Page>,
    page_lines: Vec<Vec<BodyLine>>,
    page_starts: Vec<PageStart>,
    frontier: Frontier,
    /// `new_len as isize - old_len as isize` for the edit.
    delta_blocks: isize,
    /// First block index strictly after the edited range (in NEW block indices).
    after_edit_block: usize,
    /// Index of the first old page in `pages` (its original page index before this edit).
    base_old_page: usize,
}
/// Internal control-flow marker when layout pauses cleanly at a page boundary.
const STOP_LAZY_PAUSE: &str = "__nosos_lazy_pause";
const STOP_CONVERGED: &str = "__nosos_converged";
/// Who asked for the pages does not want them any more.
const STOP_UNWANTED: &str = "__nosos_unwanted";
/// Pages laid out in one part, when the work can be given up in between.
const PART: usize = 32;
/// A body line and its source. The shaped line range is paragraph-relative.
/// Running headers, notes and other non-editable text have no entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyLine {
    pub page: usize,
    pub line: usize,
    pub block: usize,
    /// Row, column and paragraph within the cell, and the cell's hit area.
    pub cell: Option<(usize, usize, usize, Rect)>,
}

#[derive(Clone, Copy)]
pub(crate) struct PageNumbers {
    current: usize,
    total: Option<usize>,
    count: Option<usize>,
    format: Option<&'static str>,
}
impl PageNumbers {
    fn for_page(
        doc: &Document,
        starts: &[PageStart],
        section: usize,
        physical: usize,
        total: Option<usize>,
        count: Option<usize>,
    ) -> Self {
        let mut current = physical;
        let mut format = None;
        let mut restarted = false;
        for idx in (0..=section).rev() {
            let sec = section_at(doc, idx).2;
            format = format.or(sec.page_format);
            if let Some(start) = sec.page_start.filter(|_| !restarted) {
                let first = starts.partition_point(|ps| {
                    ps.section_idx < idx || (ps.section_idx == idx && ps.blank)
                });
                current = (start as usize).saturating_add(physical.saturating_sub(first + 1));
                restarted = true;
            }
            if restarted && format.is_some() {
                break;
            }
        }
        Self {
            current,
            total,
            count,
            format,
        }
    }
    pub(crate) fn display(self, field: PageField, previous: &str) -> Option<String> {
        let n = match field {
            PageField::Page => self.current,
            PageField::NumPages => self.total?,
            PageField::SectionPages => self.count?,
        };
        Some(match self.format {
            None => crate::edit::like(n, previous),
            Some("arabicAlpha") => crate::parse::number(n, "hindiNumbers"),
            Some(kind) if n > 0 => crate::parse::number(n, kind),
            _ => n.to_string(),
        })
    }
}
impl DocumentLayout {
    pub fn page_field_text(
        &self,
        doc: &Document,
        page: usize,
        field: PageField,
        previous: &str,
    ) -> Option<String> {
        self.numbers_on(doc, page)?.display(field, previous)
    }
    pub(crate) fn numbers_on(&self, doc: &Document, page: usize) -> Option<PageNumbers> {
        let section = self.page_starts.get(page)?.section_idx;
        let count = self.section_page_count(section);
        Some(PageNumbers::for_page(
            doc,
            &self.page_starts,
            section,
            page + 1,
            Some(self.pages.len()),
            Some(count),
        ))
    }
}

struct Layer {
    follows_text: bool,
    wrap_top: Option<f32>,
    behind: bool,
    z: u32,
    item: Item,
    hit: (usize, usize, Rect, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LineCounter {
    section: usize,
    page: usize,
    number: u32,
}

struct Pager<'a> {
    counter: Option<LineCounter>,
    running_page: Option<PageNumbers>,
    section_totals: &'a [usize],
    story_docs: std::collections::HashMap<usize, (Document, bool)>,
    templates: std::collections::HashMap<Running, Arc<story::Template>>,
    show_hidden: bool,
    body_start: (usize, usize),
    columns: Vec<(f32, f32)>,
    column: usize,
    deepest: f32,
    body_bottom: f32,
    editing: bool,
    block: Option<usize>,
    pages: Vec<Page>,
    page_lines: Vec<Vec<BodyLine>>,
    page_starts: Vec<PageStart>,
    para_cache: &'a mut Vec<Option<CachedPara>>,
    section: &'a Section,
    section_idx: usize,
    y: f32,
    bottom: f32,
    left: f32,
    width: f32,
    doc: &'a Document,
    first_page: usize,
    top: f32,
    running: std::collections::HashMap<Running, Vec<(OwnedRow, &'a Paragraph)>>,
    running_content: std::collections::HashMap<usize, Arc<RunningContent<'a>>>,
    notes: std::collections::BTreeMap<String, Vec<&'a Paragraph>>,
    completed_cost: usize,
    completed_plain: usize,
    /// Work on the current page, and the points of its drawings beside it.
    budget: usize,
    points: usize,
    shaped: usize,
    /// All that was shaped in this pass. A new page does not reset it.
    shaped_total: usize,
    /// The same for trials, which are no work of the document's own.
    trial_shaped: usize,
    running_shaped: usize,
    crowded_pages: usize,
    /// Glyphs on the current page, and whether body text has been placed on it.
    page_glyphs: usize,
    placed: bool,
    pictures: usize,
    picture_area: f32,
    /// Floating drawings on this page that are not charged to it.
    moved: usize,
    /// The last block that has its place on this page with a heading above it.
    kept: Option<usize>,
    clipped: bool,
    layers: Vec<Layer>,
    behind: Vec<Item>,
    /// Shading and borders on this page, and the cell being filled: its sides
    /// and its colour.
    boxes: Vec<Boxed>,
    cell: Option<([f32; 2], Option<Color>)>,
    pending: Vec<(OwnedRow, &'a Paragraph, f32, f32)>,
    note_positions: std::collections::BTreeMap<u32, (f32, f32, f32)>,
    /// Vertical `[top, bottom]` exclusion bands on the current page from `topAndBottom` wrapped graphics.
    exclusions: Vec<(f32, f32)>,
    /// The pictures at the sides of this page, and what they take from the
    /// lines of the paragraph being broken.
    bands: Vec<Band>,
    insets: Vec<[f32; 2]>,
    /// Suppress `w:before` at the top of a page created by natural overflow (as Word does).
    suppress_before: bool,
    /// Final page count supplied on a second pass when any `NUMPAGES` field is present.
    total_pages: Option<usize>,
    /// `true` if any paragraph, header/footer, table cell, or textbox evaluated a `NUMPAGES` field.
    saw_numpages: bool,
    /// Suppress `w:before` for the very first resumed block after row-0 overflow.
    skip_next_before: bool,
    /// `true` once `self.y += before` has run for the current paragraph.
    before_applied: bool,
    /// `true` while we have not yet drawn any row/graphic of the current block.
    in_clean_block_start: bool,
    /// Page index where this run started (never stop/converge at or before `resume_page`).
    resume_page: usize,
    /// Lazy pause limit: stop cleanly once a new page strictly past `stop_after_page` starts
    /// (and strictly past `stop_after_block` if set).
    stop_after_page: Option<usize>,
    stop_after_block: Option<usize>,
    /// Optional previous suffix for convergence splicing during incremental edits.
    convergence_tail: Option<&'a OldTail>,
    /// Populated when `STOP_LAZY_PAUSE` is triggered.
    paused_at: Option<PageStart>,
    /// Populated when `STOP_CONVERGED` is triggered (index into `convergence_tail.pages`).
    converged_at: Option<usize>,
    /// Asked before each page whether to go on.
    go_on: &'a dyn Fn() -> bool,
    /// The endnotes at the end of each section, by its number.
    ending: std::collections::BTreeMap<usize, Vec<&'a str>>,
    /// The floor of balanced columns, or infinity where they are not, and the
    /// room the first row of each table above it takes in a column of a width.
    target: f32,
    leads: std::collections::BTreeMap<(usize, u32), f32>,
    /// The layout is a trial that is taken back.
    trial: Option<Trial<'a>>,
    again: Shaped,
    /// The page and section whose columns were last looked at, and how often
    /// columns were tried and were balanced.
    tried: Option<(usize, usize)>,
    balanced: [usize; 2],
}
impl<'a> Pager<'a> {
    /// The document so far fits the allowance no limit on work may undercut.
    fn small(&self) -> bool {
        self.pages.len() <= SMALL_DOCUMENT_PAGES
            && self.completed_plain + self.budget <= SMALL_DOCUMENT
    }
    /// More is placed on this page, or in the document, than it may hold.
    fn over_budget(&self) -> bool {
        let page = self.budget + self.points;
        (page > PAGE_BUDGET || self.completed_cost + page > DOCUMENT_BUDGET) && !self.small()
    }
    /// Text was shaped again more often than a document of this size needs.
    fn over_shaped(&self) -> bool {
        self.shaped_total > DOCUMENT_SHAPED + self.completed_plain
    }
    /// The same for headers and footers, which are shaped again on every page
    /// where they have a page number in them.
    fn over_running(&self) -> bool {
        self.running_shaped > RUNNING_SHAPED.max(self.pages.len() * RUNNING_SHAPED_PAGE)
    }
    fn maybe_stop_at_clean_page(&mut self) -> Result<()> {
        let q = self.pages.len().saturating_sub(1);
        if q <= self.resume_page {
            return Ok(());
        }
        let Some(ps) = self.page_starts.last() else {
            return Ok(());
        };
        if !ps.clean_boundary || ps.block_idx >= self.doc.blocks.len() {
            return Ok(());
        }
        if let Some(tail) = self.convergence_tail {
            if !self.saw_numpages && !tail.frontier.stopped && ps.block_idx >= tail.after_edit_block
            {
                let target_old = ps.block_idx as isize - tail.delta_blocks;
                // The box of a paragraph depends on the one before it, and so
                // does the space above it.
                let boxed = ps.block_idx == tail.after_edit_block
                    && matches!(&self.doc.blocks[ps.block_idx],
                        Block::Paragraph(p) if p.format.frame.is_some()
                            || !ps.suppress_before
                                && (p.format.auto_spacing[0]
                                    || p.format.spacing[0].is_some_and(|v| v > 0.)));
                if target_old >= 0 && !boxed {
                    let old_block = target_old as usize;
                    // Reuse a suffix only at its original page number. Even a
                    // body text box can contain a PAGE field, and odd/even
                    // headers depend on the physical page.
                    let old_idx = q - tail.base_old_page;
                    if tail.page_starts.get(old_idx).is_some_and(|old| {
                        old.clean_boundary
                            && old.section_idx == ps.section_idx
                            && old.block_idx == old_block
                            && old.suppress_before == ps.suppress_before
                            && old.skip_first_before == ps.skip_first_before
                            && old.first_page == ps.first_page
                            && old.counter == ps.counter
                    }) {
                        self.pages.pop();
                        self.page_lines.pop();
                        self.page_starts.pop();
                        self.converged_at = Some(old_idx);
                        return Err(STOP_CONVERGED);
                    }
                }
            }
        }
        if let Some(limit) = self.stop_after_page {
            if q > limit && self.stop_after_block.is_none_or(|b| ps.block_idx > b) {
                self.pages.pop();
                self.page_lines.pop();
                self.paused_at = self.page_starts.pop();
                return Err(STOP_LAZY_PAUSE);
            }
        }
        Ok(())
    }
    fn flow(
        &mut self,
        p: &Paragraph,
        width: f32,
        bleed: [f32; 2],
        max_lines: usize,
    ) -> Result<Vec<OwnedRow>> {
        let editing = self.editing && self.block.is_some();
        let page = (!editing && !self.pages.is_empty()).then_some(self.pages.len());
        self.flow_with(p, width, bleed, max_lines, editing, page)
    }
    fn flow_body_cached(&mut self, p: &Paragraph, has_page_field: bool) -> Result<Vec<OwnedRow>> {
        let has_numpages = !self.editing
            && p.runs.iter().any(|r| {
                matches!(
                    r.format.field,
                    Some(PageField::NumPages | PageField::SectionPages)
                )
            });
        if has_numpages {
            self.saw_numpages = true;
        }
        let fields = has_page_field || has_numpages;
        let rows = self.shaped_once(p, self.width, |pager| pager.flow_body(p, fields))?;
        if self.trial.is_none() && self.editing && !fields {
            if let Some(at) = self.block {
                self.keep_shaped(p, at)
            }
        }
        Ok(rows)
    }
    /// Rows of this column as they are kept between edits.
    fn cached(&self, rows: Arc<[OwnedRow]>, clipped: bool, shaped_cost: usize) -> CachedPara {
        CachedPara {
            width_bits: self.width.to_bits(),
            bleed: self.bleed().map(f32::to_bits),
            rtl: self.section.rtl,
            default_tab_bits: self.doc.default_tab_stop.unwrap_or(36.).to_bits(),
            rows,
            clipped,
            shaped_cost,
        }
    }
    fn flow_body(&mut self, p: &Paragraph, fields: bool) -> Result<Vec<OwnedRow>> {
        let bleed = self.bleed();
        if let Some(b_idx) = self.block.filter(|_| self.editing && !fields) {
            let width_bits = self.width.to_bits();
            let bleed_bits = [bleed[0].to_bits(), bleed[1].to_bits()];
            let tab_bits = self.doc.default_tab_stop.unwrap_or(36.).to_bits();
            if let Some(Some(cached)) = self.para_cache.get(b_idx) {
                if cached.width_bits == width_bits
                    && cached.bleed == bleed_bits
                    && cached.rtl == self.section.rtl
                    && cached.default_tab_bits == tab_bits
                {
                    self.shaped += cached.shaped_cost;
                    if self.shaped > PAGE_SHAPED {
                        return Err("layout limit");
                    }
                    self.clipped |= cached.clipped;
                    return Ok(cached.rows.to_vec());
                }
            }
            let prev_clipped = self.clipped;
            let prev_shaped = self.shaped;
            let rows = self.flow(p, self.width, bleed, usize::MAX)?;
            let row_clipped = !prev_clipped && self.clipped;
            let shaped_cost = self.shaped.saturating_sub(prev_shaped);
            // A trial has rows of its own, which the page may not use.
            if self.trial.is_none() {
                let kept = self.cached(Arc::from(rows.as_slice()), row_clipped, shaped_cost);
                if let Some(slot) = self.para_cache.get_mut(b_idx) {
                    *slot = Some(kept);
                }
            }
            return Ok(rows);
        }
        self.flow(p, self.width, bleed, usize::MAX)
    }
    fn flow_with(
        &mut self,
        p: &Paragraph,
        width: f32,
        bleed: [f32; 2],
        max_lines: usize,
        editing: bool,
        page_num: Option<usize>,
    ) -> Result<Vec<OwnedRow>> {
        if !editing
            && p.runs.iter().any(|r| {
                matches!(
                    r.format.field,
                    Some(PageField::NumPages | PageField::SectionPages)
                )
            })
        {
            self.saw_numpages = true;
        }
        // Each staged row costs at least ten units and may land on a later page.
        let max = max_lines.min(PENDING_BUDGET / 10 + 1);
        let chars = p.runs.iter().map(|r| r.text.chars().count()).sum::<usize>();
        let numbers = page_num
            .filter(|_| !editing && p.runs.iter().any(|r| r.format.field.is_some()))
            .map(|physical| self.numbers_at(physical));
        match lines(
            self.doc,
            p,
            width,
            self.section.rtl,
            bleed,
            max,
            self.doc.directed_runs,
            editing,
            self.show_hidden,
            self.running_page.or(numbers),
            self.doc.default_tab_stop.unwrap_or(36.),
            &self.insets,
        ) {
            Err("paragraph limit") => {
                // Finding out that it is too much was work as well.
                self.charge(0, chars)?;
                self.clipped = true;
                Ok(vec![])
            }
            Ok(rows) => {
                let cost = rows
                    .iter()
                    .map(|r| r.line.glyphs.len() + 10)
                    .sum::<usize>()
                    .max(chars);
                self.charge(cost, cost)?;
                self.clipped |= rows.last().is_some_and(|r| r.line.truncated);
                Ok(rows)
            }
            result => result,
        }
    }
    /// The numbers that fields of this section show on a page.
    fn numbers_at(&self, physical: usize) -> PageNumbers {
        PageNumbers::for_page(
            self.doc,
            &self.page_starts,
            self.section_idx,
            physical,
            self.total_pages,
            self.section_totals.get(self.section_idx).copied(),
        )
    }
    /// Charge shaped text to the page, and to the document or the trials.
    fn charge(&mut self, page: usize, all: usize) -> Result<()> {
        self.shaped += page;
        if self.trial.is_some() {
            self.trial_shaped += all;
            if self.shaped > PAGE_SHAPED || self.trial_shaped > DOCUMENT_SHAPED {
                return Err(STOP_TRIAL);
            }
            return Ok(());
        }
        self.shaped_total += all;
        // What was too much for a paragraph takes no room on the page.
        if page > 0 && self.shaped > PAGE_SHAPED || self.over_shaped() {
            return Err("layout limit");
        }
        Ok(())
    }
    /// Room outside the text column on the physical left and right.
    fn bleed(&self) -> [f32; 2] {
        if self.columns.len() > 1 {
            return [0.; 2];
        }
        [
            self.left,
            (self.section.width - self.left - self.width).max(0.),
        ]
    }
    /// Count a picture against the page. Returns whether it may be drawn.
    fn picture(&mut self, area: f32, decoded: bool) -> bool {
        let page = self.section.width * self.section.height;
        if self.pictures >= PAGE_PICTURES
            || decoded && self.picture_area + area > page * PAGE_PICTURE_AREA
        {
            self.clipped = true;
            return false;
        }
        self.pictures += 1;
        if decoded {
            self.picture_area += area
        }
        true
    }
    /// The floating pictures of a paragraph or table row, on the page its
    /// first line is on. One that opens a page may have come over from the page
    /// before with as many as fit there, so it does not share the allowance of
    /// the page. Whether it did come over is not asked: a layout that resumes
    /// at this page cannot know.
    fn block_floats<'p>(&mut self, of: impl IntoIterator<Item = &'p Paragraph>) -> Result<()> {
        if self.placed {
            return of.into_iter().try_for_each(|p| self.floats(p));
        }
        let page = (self.pictures, self.picture_area);
        let (before, moved) = (self.behind.len(), self.moved);
        (self.pictures, self.picture_area, self.moved) = (0, 0., before);
        let result = of.into_iter().try_for_each(|p| self.floats(p));
        (self.pictures, self.picture_area) = page;
        self.moved = moved + self.behind.len() - before;
        result
    }
    fn floats(&mut self, p: &Paragraph) -> Result<()> {
        for i in p.runs.iter().filter_map(|r| r.picture.as_ref()) {
            // Pictures at a side have a place of their own.
            if let Some([x, y]) = i
                .anchor
                .filter(|_| i.side.is_none() && i.floating.is_none())
            {
                let rect = Rect {
                    x,
                    y,
                    w: i.width,
                    h: i.height,
                };
                let Some(visible) = rect.visible_on(self.section) else {
                    continue;
                };
                if self.behind.len() - self.moved >= PAGE_FLOATS {
                    self.clipped = true;
                    break;
                }
                if !self.picture(visible.w * visible.h, i.data.is_some()) {
                    continue;
                }
                // Only retained drawings take space in the display list.
                self.budget += 10;
                if self.over_budget() {
                    return Err("layout limit");
                }
                // A bitmap keeps its frame so that it is not rescaled. A
                // placeholder is only as large as its visible part.
                let frame = if i.data.is_some() { rect } else { visible };
                self.behind.push(i.item(frame));
            }
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        // How far the vertical alignment moves the end of the body down.
        let mut lowered = 0.;
        if self.pages.len() > self.resume_page {
            let index = self.page_starts.last().map_or(0, |ps| ps.section_idx);
            let alignment = section_at(self.doc, index).2.vertical;
            if alignment != "top" {
                let (line, item) = self.body_start;
                let bottom = self.bottom;
                let page = self.pages.last_mut().expect("body page");
                let lines = &mut page.lines[line..];
                let top = lines.iter().map(|l| l.bounds.y).fold(bottom, f32::min);
                let end = lines
                    .iter()
                    .map(|l| l.bounds.y + l.bounds.h)
                    .fold(top, f32::max);
                // Keep moving objects in the body and avoid sliding an earlier
                // row down into a fixed object's wrapping exclusion.
                let mut spare = (bottom - end).max(0.);
                for layer in &self.layers {
                    let rect = layer.hit.2;
                    if layer.follows_text {
                        spare = spare.min((bottom - rect.y - rect.h).max(0.));
                    } else if let Some(edge) = layer.wrap_top {
                        let above = lines
                            .iter()
                            .map(|l| l.bounds.y + l.bounds.h)
                            .filter(|&y| y <= edge)
                            .fold(f32::NEG_INFINITY, f32::max);
                        spare = spare.min(edge - above);
                    }
                }
                let last = lines.iter().map(|l| l.bounds.y).fold(top, f32::max);
                // Assign a baseline, its background and decorations the same
                // offset. Interpolating each glyph's y independently stretches
                // the contents of a line instead of the space between lines.
                let mut rows = Vec::new();
                if alignment == "both" {
                    rows.extend(lines.iter().map(|l| l.bounds.y));
                    rows.sort_by(f32::total_cmp);
                    rows.dedup();
                }
                let shift = |y: f32| match alignment {
                    "center" => spare * 0.5,
                    "bottom" => spare,
                    "both" if last > top => {
                        let index = rows.partition_point(|v| *v <= y).saturating_sub(1);
                        spare * (rows[index] - top) / (last - top)
                    }
                    _ => 0.,
                };
                lowered = shift(last);
                for layer in &mut self.layers {
                    let dy = shift(layer.hit.3);
                    layer.hit.3 += dy;
                    if layer.follows_text {
                        layer.hit.2.y += dy;
                        story::lower(&mut layer.item, dy);
                    }
                }
                for draw in &mut page.items[item..] {
                    match draw {
                        Item::Glyphs { origin, .. } => origin[1] += shift(origin[1]),
                        Item::Rect(r, _)
                        | Item::Highlight(r, _)
                        | Item::Drawing(r, _)
                        | Item::Adjusted(r, _, _)
                        | Item::Image(r, _)
                        | Item::Link(r, _)
                        | Item::Placeholder(r) => r.y += shift(r.y),
                        Item::Line(a, b, _) | Item::TextLine(a, b, _) => {
                            let dy = shift(a[1]);
                            a[1] += dy;
                            b[1] += dy;
                        }
                        Item::Leader(_, y, ..) => *y += shift(*y),
                        Item::Path { .. } => {}
                    }
                }
                for l in lines {
                    l.bounds.y += shift(l.bounds.y)
                }
                for (r, _) in &mut page.repeated {
                    r.y += shift(r.y)
                }
                if let Some(body) = self.page_lines.last_mut() {
                    for src in body {
                        if let Some((_, _, _, r)) = &mut src.cell {
                            r.y += shift(r.y)
                        }
                    }
                }
            }
        }
        for (note, para, x, y) in std::mem::take(&mut self.pending) {
            let (mut top, _, width) = self.note_positions[&x.to_bits()];
            if self.section.notes[0].position == "beneathText" {
                top = top.min(self.y.max(self.deepest) + lowered + 6.);
            }
            if y == 0. {
                let rtl = para
                    .format
                    .bidi
                    .unwrap_or(self.section.rtl.unwrap_or(false));
                let start = x + if rtl { width * 0.7 } else { 0. };
                rule(
                    &mut self.page().items,
                    [start, start + width * 0.3],
                    [top - 4.; 2],
                    &Border {
                        width: 0.6,
                        space: 0.,
                        color: [0, 0, 0],
                        style: BorderStyle::Single,
                    },
                );
            }
            self.draw(note, para, x, top + y)?;
        }
        self.note_positions.clear();
        self.layers.sort_by_key(|layer| (!layer.behind, layer.z));
        for Layer {
            behind, item, hit, ..
        } in std::mem::take(&mut self.layers)
        {
            self.page().floating.push(hit);
            if behind {
                self.behind.push(item)
            } else {
                self.page().items.push(item)
            }
        }
        if !self.behind.is_empty() {
            let moved = self.behind.len();
            for (_, range) in &mut self.page().repeated {
                range.start += moved;
                range.end += moved;
            }
            for [_, front] in &mut self.page().aside {
                *front = front.start + moved..front.end + moved
            }
            let mut items = std::mem::take(&mut self.behind);
            items.append(&mut self.page().items);
            self.page().items = items;
        }
        if self.pages.len() > self.resume_page
            && self
                .page()
                .items
                .iter()
                .any(|i| matches!(i, Item::Drawing(..)))
        {
            let items = std::mem::take(&mut self.page().items);
            let mut offsets = Vec::with_capacity(items.len() + 1);
            for item in items {
                offsets.push(self.page().items.len());
                let drawing = match &item {
                    Item::Drawing(r, art) => Some((*r, art.clone())),
                    _ => None,
                };
                self.page().items.push(item);
                if let Some((r, art)) = drawing {
                    self.draw_graphic(&art.graphic(r.w, r.h), r.x, r.y, false)?;
                }
            }
            offsets.push(self.page().items.len());
            for (_, range) in &mut self.page().repeated {
                *range = offsets[range.start]..offsets[range.end];
            }
            for range in self.page().aside.iter_mut().flatten() {
                *range = offsets[range.start]..offsets[range.end];
            }
        }
        if let Some(start) = self.page_starts.last_mut() {
            // The last page of a resumed prefix was already finalized.
            if self.pages.len() > self.resume_page {
                start.cost = self.budget + self.points;
                start.plain_cost = self.budget;
                if self.over_budget() {
                    return Err("layout limit");
                }
                self.completed_cost += self.budget + self.points;
                self.completed_plain += self.budget;
                (self.budget, self.points) = (0, 0);
            }
        }
        Ok(())
    }
    fn page(&mut self) -> &mut Page {
        self.pages.last_mut().expect("first page initialized")
    }
    fn draw(&mut self, row: OwnedRow, para: &Paragraph, x: f32, y: f32) -> Result<()> {
        let OwnedRow {
            page_break: _,
            column_break: _,
            final_line,
            line,
            text,
            h,
            dx,
            column_width,
            extent,
            edge,
            space,
        } = row;
        let (y, h) = (y + space[0], h - space[0] - space[1]);
        let column_left = x;
        let ground = para.format.frame.as_ref().and_then(|f| f.fill);
        let ground = ground.or(self.cell.and_then(|(_, fill)| fill));
        if para.format.frame.is_some() {
            self.enclosed(para, edge, extent.map(|e| column_left + e), y, h)
        }
        let (y, h) = (y + edge.pad[0], h - edge.pad[0] - edge.pad[1]);
        let x = x + dx;
        let baseline = y + baseline(&line, h);
        self.budget += line.glyphs.len() + 10;
        if self.over_budget() {
            return Err("layout limit");
        }
        self.page_glyphs += line.glyphs.len();
        let ink = para
            .format
            .color
            .unwrap_or_else(|| crate::theme::automatic(ground));
        for stop in para.format.tab_stops.as_deref().unwrap_or_default() {
            if stop.alignment == nosos_text::TabAlignment::Bar && stop.position <= column_width {
                let bar = column_left
                    + if line.rtl {
                        column_width - stop.position
                    } else {
                        stop.position
                    };
                self.budget += 1;
                if self.over_budget() {
                    return Err("layout limit");
                }
                self.page()
                    .items
                    .push(Item::Line([bar, y], [bar, y + h], ink));
            }
        }
        for (gap, leader) in &line.leaders {
            // The tab glyph already counts toward the layout budget.
            self.page().items.push(Item::Leader(
                x + gap.start..x + gap.end,
                baseline,
                *leader,
                ink,
            ));
        }
        let mut drawable = vec![];
        for group in line.glyphs.chunk_by(|a, b| a.span == b.span) {
            if let Some(m) = &para.runs[group[0].span.ok_or("missing span")?]
                .format
                .equation
            {
                self.budget += m.cost();
                self.page_glyphs += m.cost();
                if self.over_budget() {
                    return Err("layout limit");
                }
            }
            let run = &para.runs[group[0].span.ok_or("missing span")?];
            let img = run.picture.as_ref();
            let w: f32 = group.iter().map(|g| g.advance).sum();
            let f = &run.format;
            // Patterned underlines emit multiple display-list strokes.
            if f.underline || f.hidden {
                let pattern = if f.underline {
                    match f.underline_kind.as_deref() {
                        Some("wave" | "dash" | "dotted") => (w / 1.6).ceil() as usize,
                        Some("words") => group.len(),
                        Some("double") => 2,
                        Some("thick") => 3,
                        _ => 1,
                    }
                } else {
                    0
                };
                self.budget += pattern
                    + if f.hidden {
                        (w / 2.).ceil() as usize
                    } else {
                        0
                    };
                if self.over_budget() {
                    return Err("layout limit");
                }
            }
            drawable.push(
                img.is_none_or(|i| self.picture(w * i.height * w / i.width, i.data.is_some())),
            );
        }
        let allowance = PAGE_BUDGET
            .saturating_sub(self.points)
            .min(DOCUMENT_BUDGET.saturating_sub(self.completed_cost + self.points));
        let mut remaining = allowance;
        let mut drawable = drawable.into_iter();
        let column = (self.column, self.columns.len(), self.left, self.width);
        let page = self.page();
        let start = page.text.len();
        page.text.push_str(&text);
        if final_line {
            page.text.push('\n')
        }
        let mut shaded = None;
        let mut boxes: Vec<(Rect, Border)> = Vec::new();
        for group in line.glyphs.chunk_by(|a, b| a.span == b.span) {
            let run = &para.runs[group[0].span.ok_or("missing span")?];
            let f = &run.format;
            let color = f
                .color
                .unwrap_or_else(|| crate::theme::automatic(f.shade.or(ground)));
            let w = group.iter().map(|g| g.advance).sum();
            let rect = Rect {
                x: x + group[0].x,
                y,
                w,
                h,
            };
            let drawn = drawable.next().unwrap_or(true);
            if let Some(m) = &f.equation {
                m.draw(
                    &mut page.items,
                    rect.x,
                    baseline - group[0].size * 0.25,
                    w / m.width,
                    color,
                );
                continue;
            }
            if let Some(img) = &run.picture {
                if drawn {
                    page.items.push(img.item(Rect {
                        h: img.height * w / img.width,
                        ..rect
                    }));
                }
                continue;
            }
            if let Some(b) = f.run_border {
                match boxes.last_mut() {
                    Some((r, old)) if *old == b && (r.x + r.w - rect.x).abs() < 0.05 => {
                        r.w += rect.w
                    }
                    _ => boxes.push((rect, b)),
                }
            }
            if let Some(bg) = f.highlight {
                page.items.push(Item::Highlight(rect, bg))
            } else if let Some(p) = &f.pattern {
                shaded = None;
                page.items.push(Item::Rect(rect, p.paper));
                hatch(&mut page.items, rect, p);
            } else if let Some(shade) = f.shade {
                // One rectangle for neighbours of one colour, so that no seam
                // shows between them.
                let meets = |r: &Rect| {
                    (r.x + r.w - rect.x).abs() < 0.05 || (rect.x + rect.w - r.x).abs() < 0.05
                };
                match shaded.and_then(|at: usize| page.items.get_mut(at)) {
                    Some(Item::Rect(r, c)) if *c == shade && meets(r) => {
                        r.x = r.x.min(rect.x);
                        r.w += rect.w
                    }
                    _ => {
                        shaded = Some(page.items.len());
                        page.items.push(Item::Rect(rect, shade))
                    }
                }
            } else {
                shaded = None
            }
            if let Some(url) = &f.link {
                page.items.push(Item::Link(rect, url.clone()))
            }
            // The line under raised text goes up with it. That of a
            // superscript stays, and that of a subscript makes room for it.
            let size = group[0].size;
            let under = 2. - f.raised - (f.script.lift() * size).min(0.);
            let kind = f.underline_kind.as_deref().unwrap_or("single");
            if f.underline {
                let ink = f.underline_color.unwrap_or(color);
                if kind == "words" {
                    let mut pen = rect.x;
                    for g in group {
                        let at = g.byte.saturating_sub(line.range.start);
                        if text
                            .get(at..)
                            .and_then(|s| s.chars().next())
                            .is_some_and(|c| !c.is_whitespace())
                            && g.advance > 0.
                        {
                            underline(page, pen, g.advance, baseline + under, ink, "single");
                        }
                        pen += g.advance;
                    }
                } else {
                    underline(page, rect.x, w, baseline + under, ink, kind);
                }
            }
            if f.hidden {
                underline(
                    page,
                    rect.x,
                    w,
                    baseline + under + if f.underline { 3. } else { 0. },
                    color,
                    "dotted",
                );
            }
            let through = -f.raised - (f.script.lift() + f.script.scale() * 0.3) * size;
            for (enabled, offset) in [
                (f.strike && !f.double_strike, through),
                (f.double_strike, through - size * 0.05),
                (f.double_strike, through + size * 0.05),
            ] {
                if enabled {
                    page.items.push(Item::TextLine(
                        [rect.x, baseline + offset],
                        [rect.x + w, baseline + offset],
                        color,
                    ))
                }
            }
            if f.effects.is_some() || f.art.is_some() {
                lettering::paint(
                    &mut page.items,
                    group,
                    f,
                    [x, baseline],
                    w,
                    color,
                    &mut remaining,
                )?;
            } else {
                page.items.push(Item::Glyphs {
                    turn: crate::table::Turn::Horizontal,
                    origin: [x, baseline],
                    glyphs: group.to_vec(),
                    color,
                });
            }
            if f.ruby.is_some() || f.emphasis.is_some() {
                lettering::guides(&mut page.items, group, f, [x, baseline], w, color);
            }
        }
        for (r, b) in boxes {
            word_box(&mut page.items, r, b)
        }
        page.lines.push(TextLine {
            turn: crate::table::Turn::Horizontal,
            column,
            bounds: Rect {
                x,
                y,
                w: line.width,
                h,
            },
            line,
            start,
        });
        self.points += allowance - remaining;
        Ok(())
    }
    /// Fill the cells of a table row, each from where to how wide, for `h`
    /// down from here. Neighbours of one colour, and the lines of one cell,
    /// are one rectangle, so that no seam shows between them. `filled` has
    /// the page and the rectangles of the line above in the same row.
    fn fill_cells(
        &mut self,
        filled: &mut ((usize, usize), Vec<usize>),
        cells: impl Iterator<Item = (f32, f32, Option<Color>)>,
        h: f32,
    ) {
        let (y, number) = (self.y, (self.pages.len(), self.column));
        let items = &mut self.page().items;
        let mut fills: Vec<(Rect, Color)> = vec![];
        for (x, w, color) in cells {
            let Some(color) = color else { continue };
            match fills.last_mut() {
                Some((r, c))
                    if *c == color
                        && ((r.x + r.w - x).abs() < 0.05 || (x + w - r.x).abs() < 0.05) =>
                {
                    r.x = r.x.min(x);
                    r.w += w
                }
                _ => fills.push((Rect { x, y, w, h }, color)),
            }
        }
        let above = std::mem::replace(filled, (number, vec![]));
        for (n, (rect, color)) in fills.into_iter().enumerate() {
            let at = above.1.get(n).filter(|_| above.0 == number).copied();
            if let Some((at, Item::Rect(r, _))) = at.and_then(|i| Some((i, items.get_mut(i)?))) {
                r.h = y + h - r.y;
                filled.1.push(at)
            } else {
                filled.1.push(items.len());
                items.push(Item::Rect(rect, color))
            }
        }
    }
    /// Draw the shading and borders of `para` for one of its rows, `y` to
    /// `y + h` with the room for the borders. What a row before left on this
    /// page is carried on, over any space between two paragraphs in one box.
    /// Nothing is charged: a row adds a few items at most, and has paid more.
    fn enclosed(&mut self, para: &Paragraph, edge: Edge, text: [f32; 2], y: f32, h: f32) {
        let Some(frame) = &para.format.frame else {
            return;
        };
        let [top, right, bottom, left, between] = &frame.borders;
        let reach = |b: &Option<Border>| b.as_ref().map_or(0., |b| b.space) + OUTSET;
        let mut across = [text[0] - reach(left), text[1] + reach(right)];
        let mut open = [left, right];
        if let Some((sides, _)) = self.cell {
            // A cell shows what fits between its own sides.
            if across[0] < sides[0] {
                (across[0], open[0]) = (sides[0], &None)
            }
            if across[1] > sides[1] {
                (across[1], open[1]) = (sides[1], &None)
            }
        }
        if across[1] <= across[0] {
            return;
        }
        // Word leaves the room beside a left border unshaded when there is
        // none on the right.
        let shaded = if right.is_some() {
            across[0]
        } else {
            across[0].max(text[0] - OUTSET)
        };
        let in_cell = self.cell.is_some();
        let earlier = (!edge.ends[0] || edge.joined[0])
            .then(|| {
                self.boxes.iter().rposition(|b| {
                    b.paragraph == edge.from && b.across == across && b.bottom <= y + 0.05
                })
            })
            .flatten()
            .map(|i| self.boxes.swap_remove(i));
        let first = edge.ends[0] && !edge.joined[0];
        let last = edge.ends[1] && !edge.joined[1];
        let over = top.as_ref().filter(|_| first).map_or(0., thickness);
        let under = bottom.as_ref().filter(|_| last).map_or(0., thickness);
        let (start, end) = (y + over, y + h - under);
        let from = earlier.as_ref().map_or(start, |b| b.bottom);
        let items = &mut self.pages.last_mut().expect("first page initialized").items;
        // The space after a paragraph takes its own shading, and the rest of
        // the space before the next one takes that of the next.
        let shared = earlier
            .as_ref()
            .filter(|_| frame.fill.is_some())
            .map_or(start, |b| (from + b.after).min(start));
        let mut fill = None;
        let carried = earlier.as_ref().and_then(|b| b.fill);
        if let Some(p) = &frame.pattern {
            let rect = Rect {
                x: shaded,
                y: from,
                w: across[1] - shaded,
                h: end - from,
            };
            items.push(Item::Rect(rect, p.paper));
            hatch(items, rect, p);
        } else if let Some(color) = frame.fill {
            fill = Some(match carried {
                Some((at, c)) if c == color && !in_cell => {
                    if let Item::Rect(r, _) = &mut items[at] {
                        r.h = end - r.y
                    }
                    (at, c)
                }
                _ => {
                    let y = match carried {
                        Some((_, c)) if c == color => from,
                        Some(_) => shared,
                        None => start,
                    };
                    let rect = Rect {
                        x: shaded,
                        y,
                        w: across[1] - shaded,
                        h: end - y,
                    };
                    items.push(Item::Rect(rect, color));
                    (items.len() - 1, color)
                }
            })
        }
        if let Some((at, color)) = carried.filter(|c| Some(c.1) != frame.fill) {
            if shared > from + 0.05 && !in_cell {
                if let Item::Rect(r, _) = &mut items[at] {
                    r.h = shared - r.y
                }
            } else if shared > from + 0.05 {
                let rect = Rect {
                    x: shaded,
                    y: from,
                    w: across[1] - shaded,
                    h: shared - from,
                };
                items.push(Item::Rect(rect, color))
            }
        }
        // Side borders run past the corners, so that no notch is left there.
        let ends = [y.min(from), y + h];
        let mut sides = [None; 2];
        for (i, side) in open.into_iter().enumerate() {
            let Some(b) = side else { continue };
            let half = thickness(b) / 2.;
            let x = if i == 0 {
                across[0] - half
            } else {
                across[1] + half
            };
            let old = earlier.as_ref().and_then(|e| e.sides[i]);
            sides[i] = Some(match old.filter(|_| !in_cell) {
                Some(at) => {
                    let lines = if b.style == BorderStyle::Double { 2 } else { 1 };
                    for item in &mut items[at..at + lines] {
                        if let Item::Path { commands, .. } = item {
                            if let Some(PathCommand::LineTo(p)) = commands.last_mut() {
                                p[1] = ends[1]
                            }
                        }
                    }
                    at
                }
                None => rule(items, [x; 2], ends, b),
            })
        }
        let wide = [
            across[0] - open[0].as_ref().map_or(0., thickness),
            across[1] + open[1].as_ref().map_or(0., thickness),
        ];
        if let Some(b) = top.as_ref().filter(|_| first) {
            rule(items, wide, [y + thickness(b) / 2.; 2], b);
        }
        if let Some(b) = between.as_ref().filter(|_| edge.ends[0] && edge.joined[0]) {
            let at = y + b.space + thickness(b) / 2.;
            rule(items, across, [at; 2], b);
        }
        if let Some(b) = bottom.as_ref().filter(|_| last) {
            rule(items, wide, [y + h - thickness(b) / 2.; 2], b);
        }
        self.boxes.push(Boxed {
            paragraph: std::ptr::from_ref(para) as usize,
            across,
            bottom: end,
            after: edge.after,
            fill,
            sides,
        });
    }
    /// The endnotes that stand at the end of this section.
    fn end_section(&mut self) -> Result<()> {
        let ids = self.ending.get(&self.section_idx).cloned();
        for id in ids.unwrap_or_default() {
            if let Some((_, group)) = self.take_notes(id) {
                for (i, note) in group.iter().enumerate() {
                    self.paragraph(note, around(i, |j| group.get(j).copied()))?;
                }
            }
        }
        Ok(())
    }
    // Charge all work before the caller can stop at the first clipped row.
    // A different section width may require shaping the entire header again.
    fn flow_running(
        &mut self,
        p: &Paragraph,
        bleed: [f32; 2],
        fit: usize,
        page: usize,
    ) -> Result<Vec<OwnedRow>> {
        let before = self.shaped;
        let rows = self.flow_with(p, self.width, bleed, fit, false, Some(page))?;
        self.running_shaped += self.shaped.saturating_sub(before);
        if self.over_running() {
            return Err("layout limit");
        }
        Ok(rows)
    }

    fn begin_columns(&mut self) {
        let s = self.section;
        let count = usize::from(s.columns.unwrap_or(1).clamp(1, 45));
        let full = self.width;
        let explicit = s.column_sizes.len() == count;
        let gap = |i: usize| {
            if i + 1 == count {
                0.
            } else if explicit {
                s.column_sizes[i].1
            } else {
                s.column_gap.unwrap_or(36.)
            }
            .max(0.)
        };
        let gaps = (0..count).map(gap).sum::<f32>();
        let scale = (full * 0.9 / gaps.max(0.01)).min(1.);
        let available = full - gaps * scale;
        let weight = |i: usize| {
            if explicit {
                s.column_sizes[i].0.max(0.1)
            } else {
                1.
            }
        };
        let total = (0..count).map(weight).sum::<f32>();
        let rtl = s.rtl.or(self.doc.section.rtl).unwrap_or(false);
        let mut edge = self.left + if rtl { full } else { 0. };
        self.columns.clear();
        for i in 0..count {
            let w = available * weight(i) / total;
            self.columns.push((if rtl { edge - w } else { edge }, w));
            edge += if rtl { -1. } else { 1. } * (w + gap(i) * scale);
        }
        self.column = 0;
        (self.left, self.width) = self.columns[0];
        self.deepest = self.y;
        self.top = self.y;
        self.body_bottom = self.bottom;
    }
    fn end_columns(&mut self, continuous: bool) {
        self.drop_floor();
        if self.columns.len() > 1 {
            self.y = self.deepest.max(self.y);
            if self.section.column_separator {
                let bottom = if continuous {
                    self.y.min(self.body_bottom)
                } else {
                    self.body_bottom
                };
                let page = self.pages.last_mut().expect("body page");
                for pair in self.columns.windows(2) {
                    let [(a, w), (b, v)] = [pair[0], pair[1]];
                    let x = if a < b {
                        (a + w + b) * 0.5
                    } else {
                        (b + v + a) * 0.5
                    };
                    page.items
                        .push(Item::Line([x, self.top], [x, bottom], [0; 3]));
                }
            }
        }
        self.columns.clear();
    }
    fn advance_column(&mut self) -> Result<()> {
        self.trial_moves(self.column + 1 >= self.columns.len())?;
        if self.column + 1 >= self.columns.len() {
            return self.new_page();
        }
        self.deepest = self.deepest.max(self.y);
        self.column += 1;
        (self.left, self.width) = self.columns[self.column];
        self.y = self.top;
        self.kept = None;
        self.exclusions.clear();
        self.bands.clear();
        self.boxes.clear();
        Ok(())
    }
    fn new_page(&mut self) -> Result<()> {
        self.start_page(false)
    }
    fn start_page(&mut self, blank: bool) -> Result<()> {
        if self.trial.is_some() {
            return Err(STOP_TRIAL);
        }
        if !(self.go_on)() {
            return Err(STOP_UNWANTED);
        }
        self.end_columns(false);
        if !self.pages.is_empty() {
            self.finish()?;
        }
        if (self.running_page.is_some() && !self.pages.is_empty()) || self.pages.len() >= MAX_PAGES
        {
            return Err("page limit");
        }
        let s = self.section;
        self.left = s.margins[3];
        self.width = validate_section(s)?;
        self.column = 0;
        self.pages.push(Page {
            truncated: false,
            truncation: TruncationKind::None,
            undrawn: false,
            width: s.width,
            height: s.height,
            items: vec![],
            lines: vec![],
            text: String::new(),
            floating: vec![],
            aside: Default::default(),
            repeated: vec![],
        });
        self.page_lines.push(vec![]);
        self.page_starts.push(PageStart {
            blank,
            counter: self.counter,
            section_idx: self.section_idx,
            block_idx: self.block.unwrap_or(self.doc.blocks.len()),
            clean_boundary: self.in_clean_block_start,
            first_page: self.first_page,
            suppress_before: false,
            skip_first_before: false,
            cost: 0,
            plain_cost: 0,
        });
        self.budget = 0;
        self.points = 0;
        self.shaped = 0;
        self.exclusions.clear();
        self.bands.clear();
        self.boxes.clear();
        self.suppress_before = false;
        self.bottom = s.height - s.margins[2];
        self.top = s.margins[0];
        self.page_glyphs = 0;
        self.placed = false;
        self.pictures = 0;
        self.picture_area = 0.;
        self.moved = 0;
        self.kept = None;
        if blank {
            self.body_start = (0, 0);
            self.y = self.top;
            return Ok(());
        }
        let page = self.pages.len();
        let which = if s.first && page == self.first_page + 1 {
            1
        } else if s.even && page.is_multiple_of(2) {
            2
        } else {
            0
        };
        backdrop::paint(&self.doc.design, s, &mut self.behind)?;
        if let Some(Item::Path { commands, .. }) = self.behind.last() {
            self.points += commands.len();
        }
        for header in [true, false] {
            let refs = if header { &s.headers } else { &s.footers };
            let default = if header {
                &self.doc.header
            } else {
                &self.doc.footer
            };
            let set = refs[which]
                .as_ref()
                .and_then(|id| self.doc.running.get(id))
                .unwrap_or(default);
            if let Some(blocks) = refs[which]
                .as_deref()
                .or_else(|| {
                    (self.doc.odt_origin.is_some()).then_some(if header {
                        "odt:header"
                    } else {
                        "odt:footer"
                    })
                })
                .and_then(|key| self.doc.story_blocks(key))
            {
                self.draw_story(blocks, header, set)?;
                continue;
            }
            if set.is_empty() {
                continue;
            }
            let first = [self.behind.len(), self.page().items.len()];
            let content = self
                .running_content
                .entry(set.as_ptr() as usize)
                .or_insert_with(|| Arc::new(RunningContent::collect(set)))
                .clone();
            for &p in &content.floats {
                self.floats(p)?;
            }
            for &p in &content.anchored {
                self.place_anchored_graphics(p, if header { self.top } else { self.bottom })?;
            }
            let limit = if header {
                self.bottom - 44.
            } else {
                s.height - self.top - 44.
            };
            // Rows of large text are drawn for as long as they begin on the
            // page. The body then keeps a quarter of it.
            let tall = content.large;
            let limit = if tall {
                s.height
            } else {
                (s.height * 0.45).min(limit)
            };
            let keep = (s.height * 0.25).max(44.);
            let full = |above: f32, height: f32| {
                if tall {
                    above >= limit
                } else {
                    height > limit
                }
            };
            // The flowed rows depend only on these, not on the section, so
            // sections that repeat a header do not shape it again.
            let bleed = self.bleed();
            let rows: Vec<(OwnedRow, &'a Paragraph)> = if content.dynamic {
                let mut rows = vec![];
                let mut height = 0.;
                let mut glyphs = 0;
                'running_dyn: for (i, p) in set.iter().enumerate() {
                    if p.runs.is_empty() && p.format.graphics.is_some() {
                        continue;
                    }
                    let fit = ((limit - height).max(0.) / min_row(p)) as usize + 2;
                    let mut flowed = self.flow_running(p, bleed, fit, page)?;
                    self.place(&mut flowed, p, around(i, |i| set.get(i)));
                    for row in flowed {
                        let above = height;
                        height += row.h;
                        glyphs += row.line.glyphs.len();
                        if full(above, height) || glyphs > PAGE_GLYPHS / 4 {
                            self.clipped = true;
                            break 'running_dyn;
                        }
                        rows.push((row, p));
                    }
                }
                rows
            } else {
                let key: Running = (
                    set.as_ptr() as usize,
                    set.len(),
                    self.width.to_bits(),
                    limit.to_bits(),
                    s.rtl,
                    [bleed[0].to_bits(), bleed[1].to_bits()],
                );
                if !self.running.contains_key(&key) {
                    let mut rows = vec![];
                    let mut height = 0.;
                    let mut glyphs = 0;
                    'running: for (i, p) in set.iter().enumerate() {
                        if p.runs.is_empty() && p.format.graphics.is_some() {
                            continue;
                        }
                        // Shape no more rows than the remaining height can show.
                        let fit = ((limit - height).max(0.) / min_row(p)) as usize + 2;
                        let mut flowed = self.flow_running(p, bleed, fit, page)?;
                        self.place(&mut flowed, p, around(i, |i| set.get(i)));
                        for row in flowed {
                            let above = height;
                            height += row.h;
                            glyphs += row.line.glyphs.len();
                            if full(above, height) || glyphs > PAGE_GLYPHS / 4 {
                                self.clipped = true;
                                break 'running;
                            }
                            rows.push((row, p));
                        }
                    }
                    self.running.insert(key, rows);
                }
                self.running[&key].clone()
            };
            let inline_graphics = &content.inline;
            let floats = [self.behind.len(), self.page().items.len()];
            self.page().aside[usize::from(!header)] = [first[0]..floats[0], first[1]..floats[1]];
            if rows.is_empty() && inline_graphics.is_empty() {
                continue;
            }
            let text_height = rows.iter().map(|(r, _)| r.h).sum::<f32>();
            let gfx_height: f32 = inline_graphics.iter().map(|(g, _)| g.height.max(1.)).sum();
            let height = text_height + gfx_height;
            let height = if tall { height } else { height.min(limit) };
            let mut pos = if header {
                // In Word a header keeps its place and moves the text down.
                let (start, gap) = if self.doc.directed_runs {
                    let lowest = (self.bottom - 44. - height).max(4.);
                    (s.header_distance.clamp(4., lowest), 0.)
                } else {
                    (8., 4.)
                };
                let mut end = start + height + gap;
                if tall {
                    end = end.min(self.bottom - keep)
                }
                self.top = self.top.max(end);
                start
            } else {
                let (start, gap) = if self.doc.directed_runs {
                    let at = s.height - s.footer_distance - height;
                    let highest = (self.top + 44.).min(s.height - height - 4.);
                    (at.clamp(highest, s.height - height - 4.), 0.)
                } else {
                    (s.height - height - 8., 4.)
                };
                let mut end = start - gap;
                if tall {
                    end = end.max(self.top + keep)
                }
                self.bottom = self.bottom.min(end);
                start.max(4.)
            };
            for (row, p) in rows {
                let h = row.h;
                self.draw(row, p, self.left, pos)?;
                pos += h
            }
            for &(g, indent) in inline_graphics {
                let gh = g.height.max(1.);
                self.draw_graphic(g, self.left + indent, pos, false)?;
                pos += gh;
            }
            let last = [self.behind.len(), self.page().items.len()];
            self.page().aside[usize::from(!header)] = [first[0]..last[0], first[1]..last[1]];
        }
        self.body_start = (self.page().lines.len(), self.page().items.len());
        self.y = self.top;
        self.begin_columns();
        Ok(())
    }
    /// Make room at the foot of the page for the notes that `rows` refer to,
    /// which stand side by side and take `row_h`. They go to the next column or
    /// page with all of their notes when those do not fit here. On another
    /// page, or in a column of another width, the notes and what is around
    /// them can be broken in another way: the answer is then false and the
    /// notes are still to be placed. Each time the place is a further one.
    ///
    /// When `lowest` says how far down this page is taken with the rows in
    /// place, they do not go on: nothing changes and the answer is false.
    fn notes_of_all(
        &mut self,
        rows: &[(&OwnedRow, &Paragraph)],
        row_h: f32,
        lowest: Option<f32>,
    ) -> Result<bool> {
        let mut content: Vec<(OwnedRow, &'a Paragraph)> = vec![];
        let most = self.section.height * 0.6;
        let mut height = 0.;
        let mut taken = vec![];
        let mut overflowed = false;
        let clipped = self.clipped;
        let glyphs = rows
            .iter()
            .flat_map(|(row, para)| row.line.glyphs.iter().map(move |g| (g, para)));
        for (g, para) in glyphs {
            if let Some(id) = &para.runs[g.span.ok_or("missing span")?].format.note {
                if id.starts_with("end:") {
                    continue;
                }
                if let Some((id, found)) = self.take_notes(id) {
                    for (i, note) in found.iter().enumerate() {
                        let note = *note;
                        let fit = ((most - height).max(0.) / min_row(note)) as usize + 2;
                        let mut flowed =
                            self.shaped_once_at(note, self.width, 0, fit, |pager| {
                                pager.flow(note, pager.width, pager.bleed(), fit)
                            })?;
                        self.place(&mut flowed, note, around(i, |i| found.get(i).copied()));
                        for line in flowed {
                            let room = least(&line);
                            if height + room > most {
                                overflowed = true;
                                self.clipped = true;
                                break;
                            }
                            height += room;
                            content.push((line, note))
                        }
                    }
                    taken.push((id, found))
                }
            }
        }
        if content.is_empty() {
            return Ok(true);
        }
        // Large text takes all of its height where there is room for it.
        let whole: f32 = content.iter().map(|(line, _)| line.h).sum();
        let wanted = whole.min(most).max(height);
        // Notes that are too much for one page together can each be shown in
        // full where their lines are placed one by one.
        let crowded = overflowed && taken.len() > 1;
        if lowest.is_some_and(|y| crowded || y + wanted + 8. > self.bottom) {
            self.give_back_notes(taken);
            self.clipped = clipped;
            return Ok(false);
        }
        if lowest.is_none() {
            let (page, width) = (self.pages.len(), self.width);
            self.room_with(row_h, wanted + 8.)?;
            let turned = self.pages.len() != page;
            let resized = (self.width - width).abs() > 0.01;
            if turned || resized {
                self.give_back_notes(taken);
                self.clipped = clipped;
                return Ok(false);
            }
            let own = rows.iter().map(|(row, _)| least(row)).fold(0f32, f32::max);
            while height + own + 6. > self.bottom - self.y {
                self.clipped = true;
                let Some((last, _)) = content.pop() else {
                    return Ok(true);
                };
                height -= least(&last);
            }
        }
        if content.is_empty() {
            return Ok(true);
        }
        // The rest of the room goes to the rows of large text.
        let whole: f32 = content.iter().map(|(line, _)| line.h).sum();
        let extra = whole - height;
        let part = if extra > 0.01 {
            let y = lowest.unwrap_or(self.y + row_h);
            let room = (self.bottom - y - 6.).min(most) - height;
            (room / extra).clamp(0., 1.)
        } else {
            0.
        };
        let height = height + extra * part;
        self.bottom -= height + 6.;
        // Reservations grow upward. Earlier notes remain above later ones.
        let reservation = self.note_positions.entry(self.left.to_bits()).or_insert((
            self.bottom + 6.,
            0.,
            self.width,
        ));
        reservation.0 = self.bottom + 6.;
        let mut y = reservation.1;
        reservation.1 += height + 6.;
        for (note, note_para) in content {
            let h = least(&note) + (note.h - least(&note)) * part;
            self.pending.push((note, note_para, self.left, y));
            y += h
        }
        Ok(true)
    }
    fn room(&mut self, h: f32) -> Result<()> {
        self.room_with(h, 0.)
    }
    /// Go on in the next column or page when `h` does not fit in this one, or
    /// when `notes` at the foot of the page do not fit under it.
    fn room_with(&mut self, h: f32, notes: f32) -> Result<()> {
        let floor = self.floor();
        let over = |y: f32| y + h > floor || y + h + notes > self.bottom;
        if !over(self.y) {
            return Ok(());
        }
        self.trial_overflows()?;
        if self.is_at_top() {
            return Ok(());
        }
        self.move_on()
    }
    /// Whether what does not fit here has no better place further on.
    fn is_at_top(&self) -> bool {
        let shortened = self.top > self.section.margins[0] && self.section.continuous;
        self.y <= self.top && !(shortened && self.placed)
    }
    /// Whether notes, or the text above a continuous section, leave less room
    /// in the columns of this page than those of a new one have. A trial has
    /// the places of the notes that were on the page before it.
    fn is_shortened(&self) -> bool {
        let under = self.top > self.section.margins[0] && self.section.continuous && self.placed;
        under || !self.note_positions.is_empty()
    }
    /// Go on in the next column or page.
    fn move_on(&mut self) -> Result<()> {
        self.advance_column()?;
        if self.column == 0 {
            self.carried_over()
        }
        Ok(())
    }
    /// The page was started for what did not fit on the one before.
    fn carried_over(&mut self) {
        self.suppress_before = true;
        if let Some(ps) = self.page_starts.last_mut() {
            ps.suppress_before = true;
            if self.in_clean_block_start && self.before_applied {
                ps.skip_first_before = true;
            }
        }
    }
    /// Continue on a new page when this one holds as many glyphs as a page
    /// may. Line height bounds ordinary text; this bounds marks and other
    /// glyphs that take no room.
    fn crowded(&mut self, glyphs: usize) -> Result<()> {
        if self.placed && self.page_glyphs + glyphs > PAGE_GLYPHS {
            self.crowded_pages += 1;
            if self.crowded_pages > MAX_CROWDED_PAGES && !self.small() {
                return Err("layout limit");
            }
            self.new_page()?;
            self.carried_over()
        }
        Ok(())
    }
    /// Margin labels are display items only. They don't acquire an editable
    /// range, enter the page's text, or change the line height.
    fn number_line(&mut self, p: &Paragraph) -> Result<()> {
        let Some(spec) = self.section.line_numbers.filter(|s| s.count_by > 0) else {
            self.counter = None;
            return Ok(());
        };
        if p.format.suppress_line_numbers == Some(true) {
            return Ok(());
        }
        let page = self.pages.len();
        let section = self.section_idx;
        let prior = self.counter.filter(|old| match spec.restart {
            LineRestart::NewPage => old.page == page,
            LineRestart::NewSection => old.section == section,
            LineRestart::Continuous => true,
        });
        let number = prior.map_or(spec.start, |old| old.number).saturating_add(1);
        self.counter = Some(LineCounter {
            page,
            section,
            number,
        });
        if !number.is_multiple_of(spec.count_by) {
            return Ok(());
        }
        tracing::trace!(section, page, number, "draw margin number");
        let text = number.to_string();
        let line = nosos_text::measure(
            &text,
            &[Span {
                range: 0..text.len(),
                style: Style {
                    size: 10.,
                    ..Default::default()
                },
            }],
            Options {
                eastern_digits: p.format.eastern,
                ..Default::default()
            },
        )
        .map_err(|_| "no fonts registered")?;
        let distance = spec.distance.unwrap_or(240) as f32 / 20.;
        let x = if self.section.rtl.or(self.doc.section.rtl) == Some(true) {
            self.left + self.width + distance
        } else {
            self.left - distance - line.width
        };
        self.budget += line.glyphs.len() + 1;
        self.page_glyphs += line.glyphs.len();
        if self.over_budget() {
            return Err("layout limit");
        }
        let page = self.page();
        let baseline = page.lines.last().ok_or("missing span")?.baseline();
        page.items.push(Item::Glyphs {
            turn: crate::table::Turn::Horizontal,
            origin: [x, baseline],
            glyphs: line.glyphs,
            color: [0; 3],
        });
        Ok(())
    }
    fn record(&mut self, cell: Option<(usize, usize, usize, Rect)>) {
        if let (Some(block), true) = (self.block, self.editing) {
            let page = self.pages.len() - 1;
            self.page_lines[page].push(BodyLine {
                page,
                line: self.pages[page].lines.len() - 1,
                block,
                cell,
            });
        }
    }
    fn clear_exclusions(&mut self, h: f32) -> Result<()> {
        let mut i = 0;
        while i < self.exclusions.len() {
            let (top, bottom) = self.exclusions[i];
            if self.y < bottom - 0.01 && self.y + h > top + 0.01 {
                let pages = self.pages.len();
                self.y = bottom;
                self.room(h)?;
                if self.pages.len() != pages {
                    return Ok(());
                }
                i = 0;
                continue;
            }
            i += 1;
        }
        Ok(())
    }
    fn draw_graphic(
        &mut self,
        g: &Graphic,
        origin_x: f32,
        origin_y: f32,
        behind: bool,
    ) -> Result<()> {
        self.budget += 10 + g.paths.len() * 4;
        self.points += g.paths.iter().map(|p| p.commands.len()).sum::<usize>();
        if self.over_budget() {
            return Err("layout limit");
        }
        if g.placeholder.is_some() {
            let rect = Rect {
                x: origin_x,
                y: origin_y,
                w: g.width.max(12.),
                h: g.height.max(12.),
            };
            self.page().undrawn = true;
            if behind {
                self.behind.push(Item::Placeholder(rect));
            } else {
                self.page().items.push(Item::Placeholder(rect));
            }
        }
        for vp in &g.paths {
            let commands = vp
                .commands
                .iter()
                .map(|c| match *c {
                    PathCommand::MoveTo([x, y]) => {
                        PathCommand::MoveTo([origin_x + x, origin_y + y])
                    }
                    PathCommand::LineTo([x, y]) => {
                        PathCommand::LineTo([origin_x + x, origin_y + y])
                    }
                    PathCommand::CubicTo([x1, y1], [x2, y2], [x3, y3]) => PathCommand::CubicTo(
                        [origin_x + x1, origin_y + y1],
                        [origin_x + x2, origin_y + y2],
                        [origin_x + x3, origin_y + y3],
                    ),
                    PathCommand::Close => PathCommand::Close,
                })
                .collect();
            let item = Item::Path {
                commands,
                fill: vp.fill,
                stroke: vp.stroke.clone(),
            };
            if behind {
                self.behind.push(item);
            } else {
                self.page().items.push(item);
            }
        }
        let page_num = self.pages.len();
        for tb in &g.textboxes {
            let mut ty = origin_y + tb.rect.y;
            let tx = origin_x + tb.rect.x;
            let tw = tb.rect.w.max(1.);
            let max_y = origin_y + tb.rect.y + tb.rect.h.max(1.);
            for (i, tp) in tb.paragraphs.iter().enumerate() {
                let mut rows = self.flow_with(tp, tw, [0.; 2], 64, false, Some(page_num))?;
                let set = &tb.paragraphs;
                self.place(&mut rows, tp, around(i, |i| set.get(i)));
                for row in rows {
                    let rh = row.h;
                    self.draw(row, tp, tx, ty)?;
                    ty += rh;
                    if ty > max_y + rh {
                        break;
                    }
                }
            }
        }
        Ok(())
    }
    /// Word 97 lets text flow under a negative line-relative anchor if
    /// honoring its wrap would force the anchoring paragraph off the page.
    fn legacy_wrap(&self, p: &Paragraph, reference: AnchorRef, offset: f32, bottom: f32) -> bool {
        self.doc.compat.shape_layout_like_ww8
            && reference == AnchorRef::Line
            && offset < 0.
            && self.placed
            && self.y + min_row(p) <= self.bottom
            && bottom + min_row(p) > self.bottom
    }
    fn place_anchored_graphics(&mut self, p: &Paragraph, para_y: f32) -> Result<()> {
        let Some(graphics) = p.format.graphics.as_deref() else {
            return Ok(());
        };
        for g in graphics {
            if let GraphicPlacement::Anchored {
                x,
                y,
                ref_x,
                ref_y,
                wrap,
                wrap_top,
                wrap_bottom,
                behind,
            } = g.placement
            {
                let gx = match ref_x {
                    AnchorRef::Page => x,
                    AnchorRef::Margin | AnchorRef::Paragraph | AnchorRef::Line => self.left + x,
                };
                let gy = match ref_y {
                    AnchorRef::Page => y,
                    AnchorRef::Margin => self.section.margins[0] + y,
                    AnchorRef::Line | AnchorRef::Paragraph => para_y + y,
                };
                self.draw_graphic(g, gx, gy, behind)?;
                if wrap == WrapMode::TopAndBottom
                    && !self.legacy_wrap(p, ref_y, y, gy + g.height + wrap_bottom)
                {
                    self.exclusions
                        .push((gy - wrap_top, gy + g.height + wrap_bottom));
                }
            }
        }
        Ok(())
    }
    fn place_inline_graphics(&mut self, p: &Paragraph) -> Result<()> {
        let Some(graphics) = p.format.graphics.as_deref() else {
            return Ok(());
        };
        for g in graphics {
            if matches!(g.placement, GraphicPlacement::Inline) {
                let h = g.height.max(1.);
                self.clear_exclusions(h)?;
                self.room(h)?;
                let gx = self.left + p.format.indent[0].max(0.);
                let gy = self.y;
                self.draw_graphic(g, gx, gy, false)?;
                self.y += h;
                self.placed = true;
            }
        }
        Ok(())
    }
    /// How the body spaces its paragraphs.
    fn spaces(&self) -> Spaces {
        Spaces {
            gap: self.doc.gap,
            after: if self.doc.directed_runs { 0. } else { 6. },
        }
    }
    /// Give the rows of a paragraph outside the body their part in its box and
    /// the space around it.
    fn place(&self, rows: &mut [OwnedRow], p: &Paragraph, around: Around<'_>) {
        let spaces = Spaces {
            gap: self.doc.gap,
            after: 0.,
        };
        enclose(rows, p, around, spaces);
        spaces.add(rows, p, around)
    }
    /// The paragraphs above and below block `at` of the body. Asked of the
    /// document each time, so that a layout that resumes here finds the same.
    fn neighbours(&self, at: usize) -> Around<'a> {
        let doc = self.doc;
        [at.checked_sub(1), Some(at + 1)].map(|to| {
            let direct = |paragraph, direct| Near { paragraph, direct };
            match doc.blocks.get(to?)? {
                Block::Paragraph(p) => Some(direct(&**p, true)),
                Block::Table(rows) => {
                    let paragraph = if to < Some(at) {
                        rows.last()?.last()?.paragraphs.last()?
                    } else {
                        rows.first()?.first()?.paragraphs.first()?
                    };
                    Some(direct(paragraph, false))
                }
                Block::Break => None,
            }
        })
    }
    /// A vertical paragraph occupies a band of columns. The same rows that
    /// map UTF-8 ranges to carets are used, with the inline axis turned.
    fn vertical(&mut self, p: &Paragraph) -> Result<()> {
        let turn = self.section.direction;
        let down = turn == crate::table::Turn::Down;
        let length = (self.bottom - self.top).max(1.);
        let mut used = 0.;
        let mut height = 0f32;
        let rows = self.flow(p, length, [0.; 2], usize::MAX)?;
        if let Some(first) = rows.first() {
            self.room(first.line.width.min(length))?;
        }
        for mut row in rows {
            self.crowded(row.line.glyphs.len())?;
            let w = row.h;
            let advance = row.line.width.max(1.);
            if row.page_break || used + w > self.width || self.y + advance > self.bottom {
                self.new_page()?;
                used = 0.;
                height = 0.;
            }
            let left = self.left + if down { self.width - used - w } else { used };
            let top = self.y;
            row.dx = 0.;
            let at = self.page().items.len();
            self.draw(row, p, left, top)?;
            self.turn_last(at, turn, [left, top], advance, w, true);
            self.record(None);
            self.placed = true;
            height = height.max(advance);
            used += w;
        }
        self.y += height;
        Ok(())
    }
    fn turn_last(
        &mut self,
        at: usize,
        turn: crate::table::Turn,
        corner: [f32; 2],
        advance: f32,
        height: f32,
        upright: bool,
    ) {
        let page = self.page();
        turn_line(&mut page.items[at..], turn, corner, advance, height);
        if upright {
            lettering::upright(&mut page.items, at, turn);
        }
        if let Some(line) = page.lines.last_mut() {
            line.turn = turn;
            line.bounds = Rect {
                x: corner[0],
                y: corner[1],
                w: height,
                h: advance,
            };
        }
    }
    fn paragraph(&mut self, p: &Paragraph, around: Around<'_>) -> Result<()> {
        self.in_clean_block_start = true;
        self.before_applied = false;
        if p.format.page_break && (self.y > self.top || self.column > 0) {
            self.new_page()?;
            self.clean_page()?;
        }
        if let Some(frame) = &p.format.text_frame {
            return self.positioned_text(p, frame);
        }
        if self.section.direction != crate::table::Turn::Horizontal && lettering::cjk(p) {
            return self.vertical(p);
        }
        // Word leaves no space above at the top of a page, except on the first
        // page of the document or of a section.
        let previous = self.block.and_then(|b| b.checked_sub(1));
        let broken = previous.is_some_and(|b| matches!(self.doc.blocks.get(b), Some(Block::Break)))
            || p.format.page_break && previous.is_some() && !self.doc.space_after_break;
        let topmost = !self.placed && self.doc.directed_runs && (self.suppress_before || broken);
        let spaces = self.spaces();
        let before = if std::mem::take(&mut self.skip_next_before) || topmost {
            0.
        } else {
            spaces.above(p, around[0])
        };
        self.suppress_before = false;
        let mut flowed_page = self.pages.len();
        let has_page_field = self.has_page_field(p);
        let mut rows = self.flow_body_cached(p, has_page_field)?;
        enclose(&mut rows, p, around, spaces);
        let n = rows.len();
        if n == 0 {
            self.in_clean_block_start = false;
            self.floats(p)?;
            let para_top = self.y;
            self.y += before;
            self.place_anchored_graphics(p, para_top)?;
            self.place_inline_graphics(p)?;
            self.y += Spaces {
                after: 0.,
                ..spaces
            }
            .below(p, around[1]);
            if p.format.break_after {
                self.in_clean_block_start = true;
                self.block = self.block.map(|b| b + 1);
                self.new_page()?;
            }
            return Ok(());
        }
        // Clear any prior paragraph's topAndBottom exclusion band before applying
        // this paragraph's spacing-before, as Word does.
        let first_h = rows[0].h;
        let before_excl = self.pages.len();
        self.clear_exclusions(first_h)?;
        if self.pages.len() != before_excl {
            if before != 0. {
                if let Some(ps) = self.page_starts.last_mut() {
                    ps.clean_boundary = false;
                }
            } else {
                self.clean_page()?;
            }
        }
        let before_column = self.column;
        let pages_before_space = self.pages.len();
        let para_top = self.y;
        self.y += before;
        let widow = p.format.widow_control.unwrap_or(true);
        self.before_applied = true;
        let mut room = rows.iter().map(|r| r.h).sum::<f32>();
        // One that is longer than a page is divided in any case.
        if p.format.keep || p.format.keep_lines {
            self.trial_keeps(room)?
        }
        if (p.format.keep || p.format.keep_lines) && room <= self.floor() - self.top {
            let before_keep = self.pages.len();
            // Its place was found with that of a heading above it, where at
            // least its start is on this page.
            if self.kept.is_some() && self.kept >= self.block {
                let start = rows.iter().take(1 + usize::from(widow));
                self.room(start.map(|r| r.h).sum())?
            }
            if self.kept.is_none() || self.kept < self.block {
                let mut kept = None;
                if p.format.keep {
                    let (more, last) = self.kept_after(p, room)?;
                    (room, kept) = (room + more, last)
                }
                // At the top of a page there is no better place.
                if para_top > self.top && self.pages.len() == before_keep {
                    self.room(room)?
                }
                self.kept = kept
            }
            if self.pages.len() != before_keep {
                self.clean_page()?;
            }
        }
        if has_page_field && self.pages.len() != flowed_page {
            flowed_page = self.pages.len();
            rows = self.flow(p, self.width, self.bleed(), usize::MAX)?;
            enclose(&mut rows, p, around, spaces);
        }
        let mut paired = Vec::new();
        let mut passed = vec![];
        if !self.bands.is_empty() || sided(p) {
            let (flowed, base) = self.wrapped(p, &rows, &mut paired)?;
            passed = self.exclusions[base..].to_vec();
            if let Some(flowed) = flowed {
                rows = flowed;
                enclose(&mut rows, p, around, spaces);
            }
        }
        let flow = Flow {
            next: 0,
            count: rows.len(),
            width: rows.first().map_or(self.width, |r| r.column_width),
            page: flowed_page,
            anchor: (pages_before_space, before_column, para_top),
            paired,
            passed,
            tail: None,
            rows: rows.into(),
        };
        self.place_rows(p, around, flow)
    }
    /// Place the rows of a paragraph from the next one on, and what stands
    /// under them.
    fn place_rows(&mut self, p: &Paragraph, around: Around<'_>, mut flow: Flow) -> Result<()> {
        let widow = p.format.widow_control.unwrap_or(true);
        let has_page_field = self.has_page_field(p);
        let wrap_column = (self.pages.len(), self.column);
        let mut fragment_height = 0f32;
        'rows: while let Some(mut row) = flow.rows.pop_front() {
            let i = flow.next;
            let before_row_page = self.pages.len();
            if row.column_break {
                self.in_clean_block_start = false;
                self.advance_column()?;
            }
            let mut h = row.h;
            let after = flow.rows.front();
            if widow && (i == 0 || i + 2 == flow.count) && !after.is_some_and(|r| r.column_break) {
                h += after.map_or(0., |r| r.h)
            }
            self.crowded(row.line.glyphs.len())?;
            // Each line has its own place between the strips.
            self.clear_exclusions(if flow.passed.is_empty() { h } else { row.h })?;
            self.room(h)?;
            if i == 0 {
                if self.pages.len() != before_row_page {
                    self.clean_page()?;
                }
                self.in_clean_block_start = false;
                self.block_floats([p])?;
                let (page, column, top) = flow.anchor;
                let anchor_y = if self.pages.len() == page && self.column == column {
                    top
                } else {
                    self.y
                };
                self.place_anchored_graphics(p, anchor_y)?;
                // Re-check exclusions so text of the same paragraph clears any
                // topAndBottom drawing it owns itself.
                self.clear_exclusions(row.h)?;
                self.room(row.h)?;
            }
            let mut noted = false;
            loop {
                // Text is broken for the column it is in and has the numbers
                // of the page it is on, whatever else it holds.
                let turned = has_page_field && self.pages.len() != flow.page;
                let resized = (flow.width - self.width).abs() > 0.01 && !sided(p);
                if turned || resized {
                    flow.rows.push_front(row);
                    self.break_again(p, around, has_page_field, &mut flow)?;
                    let Some(first) = flow.rows.pop_front() else {
                        break 'rows;
                    };
                    row = first;
                }
                // The last page of a long paragraph has its columns balanced
                // too. One that begins on a page was looked at before.
                let opened = self.pages.len() != before_row_page && (i > 0 || noted);
                if opened && self.untried() {
                    flow.rows.push_front(row);
                    self.balance_rest(p, around, &flow);
                    let Some(first) = flow.rows.pop_front() else {
                        break 'rows;
                    };
                    row = first;
                }
                if self.notes_of_all(&[(&row, p)], row.h, None)? {
                    break;
                }
                // Its notes took the line to another column or page.
                noted = true;
            }
            let y = self.y;
            if !flow.paired.is_empty() && wrap_column != (self.pages.len(), self.column) {
                flow.paired.clear();
                fragment_height = 0.;
            }
            let paired = flow.paired.get(i).copied().unwrap_or(false);
            fragment_height = fragment_height.max(row.h);
            if !paired || flow.rows.is_empty() {
                self.y += fragment_height;
                fragment_height = 0.;
            }
            self.draw(row, p, self.left, y)?;
            if self.block.is_some() && !paired {
                self.number_line(p)?;
            }
            self.record(None);
            self.placed = true;
            flow.next += 1
        }
        if !flow.passed.is_empty() {
            self.exclusions.retain(|e| !flow.passed.contains(e))
        }
        self.place_inline_graphics(p)?;
        self.y += self.spaces().below(p, around[1]);
        if p.format.break_after {
            self.in_clean_block_start = true;
            self.block = self.block.map(|b| b + 1);
            self.new_page()?;
        }
        Ok(())
    }
    /// Whether the rows of the paragraph depend on the page they are on.
    fn has_page_field(&self, p: &Paragraph) -> bool {
        !self.editing
            && p.runs
                .iter()
                .any(|r| r.format.field == Some(PageField::Page))
    }
    /// Break the text that is left again, for this column and page. It starts
    /// at the first byte that is not placed, however many lines there were.
    fn break_again(
        &mut self,
        p: &Paragraph,
        around: Around<'_>,
        has_page_field: bool,
        flow: &mut Flow,
    ) -> Result<()> {
        let spaces = self.spaces();
        let mut tail = None;
        let mut rows = if flow.next == 0 {
            self.flow_body_cached(p, has_page_field)?
        } else {
            let start = flow.rows.front().map_or(0, |r| r.line.range.start);
            let left = match &flow.tail {
                Some((from, at)) => self.text_after(from, start.saturating_sub(*at), flow.page),
                None => self.text_after(p, start, flow.page),
            };
            let rows = self.shaped_once_at(p, self.width, start, usize::MAX, |pager| {
                pager.flow(&left, pager.width, pager.bleed(), usize::MAX)
            })?;
            tail = Some((Arc::new(left), start));
            rows
        };
        if rows.is_empty() {
            return Ok(());
        }
        enclose(&mut rows, p, around, spaces);
        if let Some((_, start)) = tail {
            continued(&mut rows, p, start);
            flow.tail = tail;
        }
        flow.count = flow.next + rows.len();
        flow.rows = rows.into();
        flow.width = self.width;
        flow.page = self.pages.len();
        Ok(())
    }
    /// The paragraph without the first `skip` bytes of the text that was laid
    /// out of it for `page`. Every run stays, so that rows still name theirs.
    fn text_after(&self, p: &Paragraph, mut skip: usize, page: usize) -> Paragraph {
        let mut left = p.clone();
        if skip > 0 {
            left.format.indent[2] = 0.;
        }
        let editing = self.editing && self.block.is_some();
        let numbers = self.running_page.unwrap_or_else(|| self.numbers_at(page));
        for r in &mut left.runs {
            if skip == 0 {
                break;
            }
            // An editor counts what is not shown and the text of a field as it
            // is in the source. Elsewhere only what is shown was laid out.
            if !editing {
                let floating = r.picture.as_ref().is_some_and(|i| i.anchor.is_some());
                if r.format.hidden && !self.show_hidden || floating {
                    continue;
                }
                if let Some(field) = r.format.field.take() {
                    if std::mem::take(&mut r.format.field_continuation) {
                        r.text.clear();
                    } else if let Some(shown) = numbers.display(field, &r.text) {
                        r.text = shown
                    }
                }
            }
            let taken = skip.min(r.text.len());
            r.text.drain(..taken);
            skip -= taken;
        }
        left
    }
    /// The room that what is kept with `p` takes under it, and the last block
    /// this looked at. `room` is what the lines of `p` take. A heading, another
    /// one under it and the start of the text after them are all on one page.
    fn kept_after(&mut self, p: &Paragraph, room: f32) -> Result<(f32, Option<usize>)> {
        // A line of text and a little space, where nothing more is known.
        const LEAST: f32 = 26.;
        let Some(first) = self.block else {
            return Ok((LEAST, None));
        };
        let page = self.floor() - self.top;
        let spaces = self.spaces();
        let end = section_at(self.doc, self.section_idx).1;
        let (mut p, mut at, mut need, mut least) = (p, first, 0., None);
        loop {
            let around = self.neighbours(at);
            let next = around[1].filter(|n| n.direct && at + 1 < end);
            let Some(next) = next.filter(|n| !n.paragraph.format.page_break) else {
                // Of a table above the floor the first row is known.
                let lead = self.leads.get(&(at + 1, self.width.to_bits()));
                let lead = lead.map_or(LEAST, |h| spaces.below(p, around[1]) + h);
                return Ok((need + lead, Some(at)));
            };
            let format = &next.paragraph.format;
            let whole = format.keep || format.keep_lines;
            // The next one is shaped twice, so not where it surely fits.
            if !whole && self.floor() - self.y - room - need > 200. {
                return Ok((need + LEAST, Some(at + 1)));
            }
            let this = Near {
                paragraph: p,
                direct: true,
            };
            let gap = spaces.below(p, around[1]) + spaces.above(next.paragraph, Some(this));
            let fields = next.paragraph.runs.iter().any(|r| r.format.field.is_some());
            self.block = Some(at + 1);
            let rows = self.flow_body_cached(next.paragraph, fields);
            self.block = Some(first);
            let rows = rows?;
            let all: f32 = rows.iter().map(|r| r.h).sum();
            let start = 1 + usize::from(format.widow_control.unwrap_or(true));
            let start: f32 = gap + rows.iter().take(start).map(|r| r.h).sum::<f32>();
            let least = *least.get_or_insert(start);
            if whole {
                self.trial_keeps(room + need + gap + all)?
            }
            if !whole || room + need + gap + all > page {
                // One that ends the row, or is longer than a page, is divided
                // after its start. A row that no page holds fills this one:
                // only its first paragraph and the start of the next stay
                // together.
                let divided = (!format.keep || all > page) && room + need + start <= page;
                let more = if divided { need + start } else { least };
                return Ok((more, Some(at + 1)));
            }
            need += gap + all;
            at += 1;
            if !format.keep {
                return Ok((need, Some(at)));
            }
            p = next.paragraph;
        }
    }
    /// Shape what a cell holds into the rows it is drawn in. `pending` counts
    /// what the cells of one table row have waiting.
    fn cell_rows<'c>(
        &mut self,
        cell: &'c Cell,
        width: f32,
        pending: &mut usize,
    ) -> Result<Vec<CellRow<'c>>> {
        self.flow_cell(cell, &cell.paragraphs, 0, width, pending, &Rest::default())
    }
    /// Shape what a cell has left again, for the numbers of this page. It was
    /// shaped for `page`. The text goes on at the first byte that is not
    /// placed, however many lines there were before it.
    fn renumber(&mut self, part: &mut Part<'_>, page: usize) -> Result<()> {
        let mut rest = Rest::default();
        if part.consumed > 0 {
            let Some(next) = part.left.front() else {
                return Ok(());
            };
            self.rest_of(next, 0, part, page, &mut rest);
        }
        let cell = part.cell;
        let width = part.w - part.pad[1] - part.pad[3];
        let rows = self.flow_cell(cell, &cell.paragraphs, 0, width, &mut 0, &rest)?;
        part.left = rows.into();
        part.tails = rest.tails;
        Ok(())
    }
    /// Note what comes before `next` in a cell whose first paragraph is
    /// `first`, and in the cells of inner tables that `next` goes through.
    fn rest_of<'c>(
        &self,
        next: &CellRow<'c>,
        first: usize,
        part: &Part<'c>,
        page: usize,
        rest: &mut Rest<'c>,
    ) {
        if let Some(inner) = next.inner.first() {
            rest.done.push(first..inner.paragraphs.start);
            for column in &next.inner {
                if !column.first {
                    rest.begun.push((column.cell, column.asked))
                }
                match &column.line {
                    Some(line) => self.rest_of(line, column.paragraphs.start, part, page, rest),
                    None => rest.done.push(column.paragraphs.clone()),
                }
            }
            return;
        }
        // A line of text, or drawings that have a paragraph for themselves.
        let paragraph = next.paragraph;
        rest.done.push(first..paragraph);
        let start = next.row.as_ref().map_or(0, |row| row.line.range.start);
        if start > 0 {
            let before = part.tails.iter().find(|t| t.paragraph == paragraph);
            let (from, at) = before.map_or((&part.cell.paragraphs[paragraph], 0), |t| {
                (&t.text, t.start)
            });
            let text = self.text_after(from, start.saturating_sub(at), page);
            rest.tails.push(CellTail {
                paragraph,
                text,
                start,
            })
        }
    }
    /// The rows of the paragraphs of a cell, from what is not placed yet on.
    fn flow_cell<'c>(
        &mut self,
        cell: &'c Cell,
        text: &'c [Paragraph],
        mut offset: usize,
        width: f32,
        pending: &mut usize,
        rest: &Rest<'_>,
    ) -> Result<Vec<CellRow<'c>>> {
        let mut content = vec![];
        let turned = cell.origin.turn != crate::table::Turn::Horizontal;
        let text_width = if turned {
            cell.row_height
                .map_or(180., |h| h.0 - 6.)
                .clamp(12., (self.bottom - self.top).max(12.))
        } else {
            width
        };
        for (mut ps, grid) in cell.content(text) {
            if let Some(rows) = grid {
                let tracks = table_tracks(self.doc, rows, width, ps);
                for cells in rows.iter().filter(|r| !r.is_empty()) {
                    let mut columns = vec![];
                    let above = offset;
                    for (child, x, w) in row_boxes(cells, 0., width.max(1.), &tracks) {
                        let pad = child.cell_margins.unwrap_or([3., 5., 3., 5.]);
                        let here = child.take_text(&mut ps);
                        let paragraphs = offset..offset + here.len();
                        let lines = if rest.is_done(&paragraphs) {
                            vec![]
                        } else {
                            let width = w - pad[1] - pad[3];
                            self.flow_cell(child, here, offset, width, pending, rest)?
                        };
                        offset += here.len();
                        columns.push((child, x, w, pad, paragraphs, lines.into_iter()));
                    }
                    if rest.is_done(&(above..offset)) {
                        continue;
                    }
                    let begun = rest.begun.iter().find(|(c, _)| std::ptr::eq(*c, &cells[0]));
                    let count = columns.iter().map(|c| c.5.len()).max().unwrap_or(0).max(1);
                    *pending += count * columns.len() * 10;
                    if *pending > PENDING_BUDGET {
                        return Err("table content limit");
                    }
                    let mut remaining =
                        begun.map_or(cells[0].row_height.map_or(0., |h| h.0), |b| b.1);
                    for i in 0..count {
                        let first = i == 0 && begun.is_none();
                        let last = i + 1 == count;
                        let mut height = 1f32;
                        let mut inner = Vec::with_capacity(columns.len());
                        for (cell, x, w, pad, paragraphs, lines) in &mut columns {
                            let line = lines.next();
                            let h = line.as_ref().map_or(0., CellRow::height);
                            height = height.max(
                                h + if first { pad[0] } else { 0. }
                                    + if last { pad[2] } else { 0. },
                            );
                            inner.push(InnerLine {
                                cell,
                                x: *x,
                                w: *w,
                                first,
                                last,
                                line,
                                paragraphs: paragraphs.clone(),
                                asked: remaining,
                            });
                        }
                        if last {
                            height = height.max(remaining);
                        }
                        remaining -= height;
                        content.push(CellRow {
                            turn: cell.origin.turn,
                            inner,
                            row: None,
                            paragraph: 0,
                            graphics: &[],
                            inline: height,
                        });
                    }
                }
                continue;
            }
            for (i, p) in ps.iter().enumerate() {
                let paragraph = offset + i;
                if rest.is_done(&(paragraph..paragraph + 1)) {
                    continue;
                }
                let width = text_width.max(1.);
                let tail = rest.tails.iter().find(|t| t.paragraph == paragraph);
                let (text, start) = tail.map_or((p, 0), |t| (&t.text, t.start));
                let mut rows = self.shaped_once_at(p, width, start, usize::MAX, |pager| {
                    pager.flow(text, width, [0.; 2], usize::MAX)
                })?;
                self.place(&mut rows, p, around(i, |i| ps.get(i)));
                if start > 0 {
                    continued(&mut rows, p, start)
                }
                *pending += rows.iter().map(|r| r.line.glyphs.len() + 10).sum::<usize>();
                if *pending > PENDING_BUDGET {
                    return Err("table content limit");
                }
                let graphics = p.format.graphics.as_deref().unwrap_or(&[]);
                let inline: f32 = graphics
                    .iter()
                    .filter(|g| matches!(g.placement, GraphicPlacement::Inline))
                    .map(|g| g.height.max(1.))
                    .sum();
                if rows.is_empty() && !graphics.is_empty() {
                    content.push(CellRow {
                        turn: cell.origin.turn,
                        inner: vec![],
                        row: None,
                        paragraph,
                        graphics,
                        inline,
                    });
                    continue;
                }
                // The drawings come with the last line.
                let last = rows.len().saturating_sub(1);
                for (i, row) in rows.into_iter().enumerate() {
                    let (graphics, inline) = if i == last {
                        (graphics, inline)
                    } else {
                        (&[][..], 0.)
                    };
                    content.push(CellRow {
                        turn: cell.origin.turn,
                        inner: vec![],
                        row: Some(row),
                        paragraph,
                        graphics,
                        inline,
                    });
                }
            }
            offset += ps.len();
        }
        Ok(content)
    }
    #[allow(clippy::too_many_arguments)]
    fn draw_cell_line(
        &mut self,
        entry: CellRow<'_>,
        root: &Cell,
        address: (usize, usize),
        area: Rect,
        top: f32,
        [inset, right]: [f32; 2],
        fill: Option<Color>,
    ) -> Result<()> {
        let Rect {
            x,
            w,
            y: top_edge,
            h,
        } = area;
        let below = top_edge + h;
        let mut gy = top;
        let height = entry.height();
        for part in entry.inner {
            let c = part.cell;
            let x = x + inset + part.x;
            let w = part.w;
            let rect = Rect {
                x,
                y: top,
                w,
                h: height,
            };
            let items = &mut self.page().items;
            if let Some(color) = c.fill {
                items.push(Item::Rect(rect, color));
            }
            for (side, at) in [(1, x + w), (3, x)] {
                if let Some(b) = &c.sides[side] {
                    rule(items, [at; 2], [top, top + height], b);
                }
            }
            for (side, at, show) in [
                (0, top, part.first && !c.continuation),
                (2, top + height, part.last && !c.continues),
            ] {
                if let Some(b) = c.sides[side].as_ref().filter(|_| show) {
                    rule(items, [x, x + w], [at; 2], b);
                }
            }
            if let Some(line) = part.line {
                let pad = c.cell_margins.unwrap_or([3., 5., 3., 5.]);
                let inset_top = if part.first { pad[0] } else { 0. };
                let shift = if part.first && part.last {
                    let spare = (height - line.height() - pad[0] - pad[2]).max(0.);
                    c.origin.vertical.offset(spare)
                } else {
                    0.
                };
                self.draw_cell_line(
                    line,
                    root,
                    address,
                    rect,
                    top + inset_top + shift,
                    [pad[3], pad[1]],
                    c.fill.or(fill),
                )?;
            }
        }
        if let Some(mut r) = entry.row {
            let start = self.page().items.len();
            let turn = entry.turn;
            let turned = turn != crate::table::Turn::Horizontal;
            let advance = r.line.width;
            let para = &root.paragraphs[entry.paragraph];
            if turned {
                let room = (w - right - inset - r.h).max(0.);
                r.dx = match para.format.align.as_ref() {
                    "center" => room / 2.,
                    "physical-right" | "right" => room,
                    _ => 0.,
                };
            }
            let corner = [x + inset + r.dx, top];
            let line_height = r.h;
            gy += if turned { advance.max(r.h) } else { r.h };
            self.cell = Some(([x, x + w], fill));
            let drawn = self.draw(r, para, x + inset, top);
            self.cell = None;
            drawn?;
            if turned {
                self.turn_last(
                    start,
                    turn,
                    corner,
                    advance,
                    line_height,
                    lettering::cjk(para),
                );
            }
            let around = Rect {
                x,
                y: top_edge,
                w,
                h: below - top_edge,
            };
            self.record(Some((address.0, address.1, entry.paragraph, around)));
        }

        for g in entry.graphics {
            match g.placement {
                GraphicPlacement::Inline => {
                    self.draw_graphic(g, x + inset, gy, false)?;
                    gy += g.height.max(1.);
                }
                GraphicPlacement::Anchored {
                    x: ax,
                    y: ay,
                    ref_x,
                    ref_y,
                    behind,
                    ..
                } => {
                    let gx = match ref_x {
                        AnchorRef::Page => ax,
                        AnchorRef::Margin => self.left + ax,
                        AnchorRef::Line | AnchorRef::Paragraph => x + inset + ax,
                    };
                    let anchor_y = match ref_y {
                        AnchorRef::Page => ay,
                        AnchorRef::Margin => self.section.margins[0] + ay,
                        AnchorRef::Line | AnchorRef::Paragraph => top + ay,
                    };
                    self.draw_graphic(g, gx, anchor_y, behind)?;
                }
            }
        }

        Ok(())
    }
    fn table(&mut self, rows: &[Vec<Cell>]) -> Result<()> {
        self.in_clean_block_start = true;
        self.before_applied = false;
        self.skip_next_before = false;
        self.below_bands();
        let table_width = self.columns.iter().map(|v| v.1).fold(self.width, f32::min);
        let tracks = table_tracks(self.doc, rows, table_width, &[]);
        let heads = crate::table::header_rows(rows);
        let mut header = Vec::<Item>::new();
        let mut header_top = None;
        let mut header_height = 0.;
        let mut header_glyphs = 0;
        let mut header_points = 0;
        let mut table_page = (self.pages.len(), self.column);
        for (ri, cells) in rows.iter().enumerate() {
            let Some(first) = cells.first() else { continue };
            self.budget += cells.len() * 4;
            if self.over_budget() {
                return Err("table limit");
            }
            let mut flowed_page = self.pages.len();
            let row_has_page_field = !self.editing
                && cells.iter().any(|c| {
                    c.paragraphs.iter().any(|p| {
                        p.runs
                            .iter()
                            .any(|r| r.format.field == Some(PageField::Page))
                    })
                });
            // Keep split rows and repeated headings within the narrowest
            // column they can occupy.
            let mut parts: Vec<Part<'_>> = vec![];
            let mut pending = 0;
            for (column, (cell, x, w)) in
                row_boxes(cells, self.left, table_width, &tracks).enumerate()
            {
                let pad = cell.cell_margins.unwrap_or([3., 5., 3., 5.]);
                let left = self.cell_rows(cell, w - pad[1] - pad[3], &mut pending)?;
                parts.push(Part {
                    x,
                    w,
                    cell,
                    pad,
                    left: left.into(),
                    consumed: 0,
                    column,
                    tails: vec![],
                });
            }
            // In Word a line between two rows takes its own room: that of the
            // row below it, and at the end of the table that of the last row.
            let edge = |side: usize, hidden: fn(&Cell) -> bool| {
                let lines = cells.iter().filter(|c| !hidden(c));
                let lines = lines.filter_map(|c| c.sides[side].as_ref());
                let widest = lines.map(thickness).fold(0f32, f32::max);
                if self.doc.directed_runs {
                    widest
                } else {
                    0.
                }
            };
            let over = edge(0, |c| c.continuation);
            let is_last = ri + 1 == rows.len();
            let under = if is_last {
                edge(2, |c| c.continues)
            } else {
                0.
            };
            let row_height = first.row_height;
            let mut first_part = true;
            let mut filled = ((0, 0), vec![]);
            let mut row_used = 0f32;
            // Each round draws what fits on one page.
            loop {
                self.budget += parts.len() * 5;
                if self.over_budget() {
                    return Err("table limit");
                }
                let over = if first_part { over } else { 0. };
                let left = row_height.map(|(rh, exact)| ((rh - row_used).max(1.), exact));
                let fixed = left.filter(|(_, exact)| *exact && first_part);
                // Whether one line is left at most, what has to fit for the
                // row to start here, and the height of all of it. That is
                // infinite for a row that no page holds undivided. `page` is
                // the height of a full column.
                let measure = |parts: &[Part<'_>], page: f32| {
                    let single = parts.iter().all(|p| p.left.len() <= 1);
                    let pad = |p: &Part<'_>| if first_part { p.pad[0] + p.pad[2] } else { 0. };
                    let mut need = parts
                        .iter()
                        .filter_map(|p| p.left.front().map(|r| r.height() + pad(p)))
                        .fold(0f32, f32::max);
                    if need == 0. {
                        let mar = first.cell_margins.unwrap_or([3., 5., 3., 5.]);
                        need = 14. + mar[0] + mar[2];
                    }
                    need += over;
                    if let Some((rh, _)) = fixed {
                        need = rh
                    } else if let Some((rh, _)) = left.filter(|_| single) {
                        need = need.max(rh)
                    } else if let Some((rh, _)) = left.filter(|_| first_part) {
                        need = need.max(rh.min(page))
                    }
                    let mut later = parts.iter().flat_map(|p| p.left.iter().skip(1));
                    if !first_part
                        || later.any(CellRow::breaks_page)
                        || glyphs_of(parts, usize::MAX) > PAGE_GLYPHS
                    {
                        return (single, need, f32::INFINITY);
                    }
                    let entire = parts
                        .iter()
                        .map(|p| pad(p) + p.left.iter().map(CellRow::height).sum::<f32>())
                        .fold(0f32, f32::max);
                    (single, need, entire + over + under)
                };
                let (mut single, mut need, entire) = measure(&parts, self.bottom - self.top);
                let old_left = self.left;
                // Above a floor no row is divided that a full column holds.
                let mut may_keep = first_part && fixed.is_none();
                let mut keep_whole = false;
                let mut lead = need;
                if may_keep && entire <= self.bottom - self.top {
                    lead = need.max(entire);
                    if first.origin.keep || self.target.is_finite() {
                        self.trial_keeps(entire)?;
                        need = lead;
                        keep_whole = true
                    }
                }
                let opens = ri == 0 && first_part && self.trial.is_some();
                if let Some(at) = self.block.filter(|_| opens) {
                    self.leads.insert((at, self.width.to_bits()), lead);
                }
                let mut before_tbl_page = self.pages.len();
                let [top, _, foot, _] = self.section.margins;
                if parts
                    .iter()
                    .any(|p| p.left.front().is_some_and(CellRow::breaks_page))
                {
                    self.new_page()?
                } else if may_keep
                    && !keep_whole
                    && first.origin.keep
                    && entire <= self.section.height - top - foot
                    && self.is_shortened()
                {
                    // Too tall for the columns here, but not for a page.
                    self.new_page()?;
                    self.carried_over()
                }
                self.crowded(glyphs_of(&parts, 1))?;
                self.clear_exclusions(need)?;
                self.room(need)?;
                // The row goes on with the notes of all its cells together,
                // until they fit under it. They are those of the first lines
                // or, when the row is kept whole, those of all lines.
                loop {
                    if ri == 0 && first_part && self.pages.len() != before_tbl_page {
                        before_tbl_page = self.pages.len();
                        self.clean_page()?;
                    }
                    let page = self.bottom - self.top;
                    if self.pages.len() != flowed_page {
                        if row_has_page_field {
                            for part in &mut parts {
                                if part.cell.paragraphs.iter().any(|p| self.has_page_field(p)) {
                                    self.renumber(part, flowed_page)?
                                }
                            }
                        }
                        flowed_page = self.pages.len();
                        // The row can have more lines here than it had.
                        let (one, least, entire) = measure(&parts, page);
                        (single, need) = (one, least);
                        keep_whole = may_keep
                            && entire <= page
                            && (first.origin.keep || self.target.is_finite());
                        if keep_whole {
                            need = need.max(entire)
                        }
                        self.room(need)?;
                        if self.pages.len() != flowed_page {
                            continue;
                        }
                    }
                    let lines = if keep_whole { usize::MAX } else { 1 };
                    let glyphs = glyphs_of(&parts, lines);
                    if keep_whole && self.page_glyphs + glyphs > PAGE_GLYPHS {
                        self.crowded(glyphs)?;
                        if self.pages.len() == flowed_page {
                            // With its headers no page holds all of the row.
                            (may_keep, keep_whole) = (false, false);
                            (single, need, _) = measure(&parts, page);
                        }
                        continue;
                    }
                    let mut noted = vec![];
                    for part in &parts {
                        for row in part.left.iter().take(lines) {
                            row.collect_lines(part.cell, &mut noted)
                        }
                    }
                    let lowest = keep_whole.then_some(self.y + need);
                    if self.notes_of_all(&noted, need, lowest)? {
                        break;
                    }
                    if !keep_whole {
                        continue;
                    }
                    self.trial_overflows()?;
                    if !self.is_at_top() {
                        self.move_on()?;
                        continue;
                    }
                    // Notes of an earlier column take room from this one too.
                    if !self.pending.is_empty() {
                        self.new_page()?;
                        self.carried_over();
                        continue;
                    }
                    // Not even an empty column holds the row with all of its
                    // notes. It is divided, and each line keeps its own.
                    (may_keep, keep_whole) = (false, false);
                    (single, need, _) = measure(&parts, page);
                }
                for part in &mut parts {
                    part.x += self.left - old_left;
                }
                let glyphs = glyphs_of(&parts, if keep_whole { usize::MAX } else { 1 });
                if first_part {
                    self.in_clean_block_start = false;
                    self.block_floats(cells.iter().flat_map(|c| &c.paragraphs))?;
                }
                // Decide only after forced breaks, exclusions and footnotes.
                // Never start another page to make a copy fit. The next
                // fragment must still be able to consume its first line.
                if table_page != (self.pages.len(), self.column)
                    && ri >= heads
                    && !header.is_empty()
                {
                    let bottom = self.y + header_height;
                    let required = bottom + need + if single { under } else { 0. };
                    if required <= self.floor()
                        && self.page_glyphs + header_glyphs + glyphs <= PAGE_GLYPHS
                        && !self
                            .exclusions
                            .iter()
                            .any(|&(a, b)| self.y < b && required > a)
                    {
                        let bounds = Rect {
                            x: self.left,
                            y: self.y,
                            w: self.width,
                            h: header_height,
                        };
                        let page = self.page();
                        let start = page.items.len();
                        page.items.extend(header.iter().cloned().map(|mut item| {
                            story::shift(&mut item, bounds.x);
                            story::lower(&mut item, bounds.y - header_top.unwrap_or(bounds.y));
                            item
                        }));
                        page.repeated.push((bounds, start..page.items.len()));
                        self.y = bottom;
                        self.page_glyphs += header_glyphs;
                        self.budget += header.len() + header_glyphs;
                        self.points += header_points;
                    }
                }
                table_page = (self.pages.len(), self.column);
                let items_start = self.page().items.len();
                let y = self.y;
                // Fill the cells evenly, each with its own rows, for as long
                // as they fit.
                let mut here: Vec<Vec<(f32, CellRow<'_>)>> = parts.iter().map(|_| vec![]).collect();
                let mut ends: Vec<f32> = parts
                    .iter()
                    .map(|p| y + over + if first_part { p.pad[0] } else { 0. })
                    .collect();
                let mut open = vec![true; parts.len()];
                let mut placed = 0;
                loop {
                    let next = (0..parts.len())
                        .filter(|&i| open[i] && !parts[i].left.is_empty())
                        .min_by(|&a, &b| ends[a].total_cmp(&ends[b]));
                    let Some(i) = next else { break };
                    let part = &mut parts[i];
                    let foot = if part.left.len() == 1 {
                        part.pad[2]
                    } else {
                        0.
                    };
                    let Some(row) = part.left.front() else { break };
                    let end = ends[i] + row.height();
                    if !here[i].is_empty() {
                        let split = row.breaks_page();
                        let crossed = self
                            .exclusions
                            .iter()
                            .any(|(top, bottom)| ends[i] < bottom - 0.01 && end > top + 0.01);
                        let mut fits = !split
                            && !crossed
                            && end + foot <= self.floor() + 0.01
                            && self.page_glyphs + placed + row.glyphs() <= PAGE_GLYPHS;
                        if fits {
                            let lowest = ends.iter().copied().fold(end + foot, f32::max);
                            let mut noted = vec![];
                            row.collect_lines(part.cell, &mut noted);
                            fits = self.notes_of_all(&noted, row.height(), Some(lowest))?
                        }
                        if !fits {
                            open[i] = false;
                            continue;
                        }
                    }
                    placed += row.glyphs();
                    if let Some(row) = part.left.pop_front() {
                        part.consumed += 1;
                        here[i].push((ends[i], row));
                        ends[i] = end
                    }
                }
                let done = parts.iter().all(|p| p.left.is_empty());
                let mut h = if here.iter().all(Vec::is_empty) {
                    need
                } else {
                    let end = |(p, end): (&Part<'_>, &f32)| {
                        end - y + if p.left.is_empty() { p.pad[2] } else { 0. }
                    };
                    parts.iter().zip(&ends).map(end).fold(0f32, f32::max)
                };
                if done {
                    h = match (fixed, left) {
                        (Some((rh, _)), _) => rh,
                        (_, Some((rh, _))) if single => h.max(rh),
                        (_, Some((rh, _))) => h.max(rh.min(self.floor() - y)),
                        _ => h,
                    } + under
                }
                if self.running_page.is_some() && h > self.bottom - y {
                    self.clipped = true;
                    h = (self.bottom - y).max(0.);
                }
                self.fill_cells(
                    &mut filled,
                    parts.iter().map(|p| (p.x, p.w, p.cell.fill)),
                    h,
                );
                let own_room = self.doc.directed_runs;
                let items = &mut self.page().items;
                for part in &parts {
                    let (x, w, c) = (part.x, part.w, part.cell);
                    let half =
                        |side: usize| c.sides[side].as_ref().map_or(0., |b| thickness(b) / 2.);
                    // The lines across cover the corners.
                    let wide = [x - half(3), x + w + half(1)];
                    for (side, x) in [(1, x + w), (3, x)] {
                        if let Some(b) = &c.sides[side] {
                            rule(items, [x; 2], [y, y + h], b);
                        }
                    }
                    if let Some(b) = c.sides[0]
                        .as_ref()
                        .filter(|_| first_part && !c.continuation)
                    {
                        let at = y + if own_room { half(0) } else { 0. };
                        rule(items, wide, [at; 2], b);
                    }
                    if let Some(b) = c.sides[2].as_ref().filter(|_| done && !c.continues) {
                        let shift = match (own_room, is_last) {
                            (false, _) => 0.,
                            (_, true) => -half(2),
                            (_, false) => half(2),
                        };
                        rule(items, wide, [y + h + shift; 2], b);
                    }
                }
                for ((part, here), end) in parts.iter().zip(here).zip(ends) {
                    let (x, w, c, pad) = (part.x, part.w, part.cell, part.pad);
                    let count = here.len();
                    let spare = if done && first_part {
                        (y + h - under - pad[2] - end).max(0.)
                    } else {
                        0.
                    };
                    let shift = c.origin.vertical.offset(spare);
                    let mut top_edge = y;
                    for (n, (top, entry)) in here.into_iter().enumerate() {
                        let top = top + shift;
                        let below = if n + 1 == count {
                            y + h
                        } else {
                            top + entry.height()
                        };
                        self.draw_cell_line(
                            entry,
                            c,
                            (ri, part.column),
                            Rect {
                                x,
                                y: top_edge,
                                w,
                                h: below - top_edge,
                            },
                            top,
                            [pad[3], pad[1]],
                            c.fill,
                        )?;
                        top_edge = below;
                    }
                }
                // Keep the actual paint order, including merged edges, inner
                // tables and rotated glyph origins. No body lines are copied.
                if ri < heads && heads < rows.len() {
                    if header_height + h < self.section.height {
                        let offset = *header_top.get_or_insert(y) + header_height - y;
                        let left = self.left;
                        for mut item in self.page().items[items_start..].iter().cloned() {
                            story::shift(&mut item, -left);
                            match &item {
                                Item::Glyphs { glyphs, .. } => header_glyphs += glyphs.len(),
                                Item::Path { commands, .. } => header_points += commands.len(),
                                _ => {}
                            }
                            story::lower(&mut item, offset);
                            header.push(item);
                        }
                    } else {
                        header.clear();
                    }
                    header_height += h;
                }
                first_part = false;
                self.placed = true;
                self.y += h;
                row_used += h;
                if done {
                    break;
                }
            }
        }
        if !self.doc.directed_runs {
            self.y += 6.;
        }
        Ok(())
    }
}

/// Lazy, incremental pagination engine for a [`Document`].
///
/// Lays out pages on demand as far as needed and re-lays only the affected
/// range after an edit, reusing cached shaped rows for untouched paragraphs
/// and splicing the unchanged suffix as soon as page boundaries converge.
pub struct DocumentLayout {
    running_page: Option<PageNumbers>,
    section_totals: Vec<usize>,
    laid_height: f32,
    shaped: usize,
    show_hidden: bool,
    editing: bool,
    pages: Vec<Page>,
    page_lines: Vec<Vec<BodyLine>>,
    page_starts: Vec<PageStart>,
    para_cache: Vec<Option<CachedPara>>,
    frontier: Frontier,
    total_pages: Option<usize>,
}

pub(crate) fn validate_section(s: &Section) -> Result<f32> {
    let [top, right, bottom, left] = s.margins;
    let width = s.width - left - right;
    if !(72.0..=2400.).contains(&s.width)
        || !(72.0..=2400.).contains(&s.height)
        || s.margins.iter().any(|m| !m.is_finite() || *m < 0.)
        || width < 24.
        || s.height - top - bottom < 32.
    {
        return Err("invalid page geometry");
    }
    Ok(width)
}

fn section_at(doc: &Document, idx: usize) -> (usize, usize, &Section) {
    let start = if idx == 0 {
        0
    } else {
        doc.sections
            .get(idx - 1)
            .map_or(doc.blocks.len(), |(end, _)| *end)
    };
    if let Some((end, s)) = doc.sections.get(idx) {
        (start, *end, s)
    } else {
        (start, doc.blocks.len(), &doc.section)
    }
}

impl DocumentLayout {
    /// Prepare a lazy layout for `doc` without shaping any pages yet.
    pub fn new(doc: &Document, editing: bool) -> Result<Self> {
        Self::with_hidden(doc, editing, false)
    }
    /// Reveal hidden runs only for the editor view. Printing uses the default.
    pub fn with_hidden(doc: &Document, editing: bool, show_hidden: bool) -> Result<Self> {
        for (_, s) in doc
            .sections
            .iter()
            .map(|(i, s)| (*i, s))
            .chain(std::iter::once((doc.blocks.len(), &doc.section)))
        {
            validate_section(s)?;
        }
        Ok(Self {
            editing,
            running_page: None,
            section_totals: vec![],
            laid_height: 0.,
            shaped: 0,
            show_hidden,
            pages: Vec::new(),
            page_lines: Vec::new(),
            page_starts: Vec::new(),
            para_cache: if editing {
                vec![None; doc.blocks.len()]
            } else {
                Vec::new()
            },
            frontier: Frontier {
                counter: None,
                section_idx: 0,
                block_idx: 0,
                first_page: 0,
                suppress_before: false,
                skip_first_before: false,
                finished: false,
                stopped: false,
                clipped: false,
                saw_numpages: false,
            },
            total_pages: None,
        })
    }

    /// Collapse unused paper below text in the editor's continuous view.
    /// The raster tiles keep bounded sizes even for very long documents.
    pub fn trim_continuous(&mut self) {
        for page in &mut self.pages {
            let bottom = page
                .lines
                .iter()
                .map(|l| l.bounds.y + l.bounds.h)
                .fold(1f32, f32::max);
            let bottom = page.items.iter().fold(bottom, |y, item| match item {
                Item::Rect(r, _)
                | Item::Image(r, _)
                | Item::Adjusted(r, ..)
                | Item::Drawing(r, _)
                | Item::Placeholder(r) => y.max(r.y + r.h),
                Item::Line(a, b, _) => y.max(a[1]).max(b[1]),
                Item::Path { commands, .. } => commands.iter().fold(y, |v, c| match c {
                    PathCommand::MoveTo(p)
                    | PathCommand::LineTo(p)
                    | PathCommand::CubicTo(_, _, p) => v.max(p[1]),
                    PathCommand::Close => v,
                }),
                _ => y,
            });
            page.height = page.height.min(bottom.ceil() + 1.);
        }
    }
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    pub fn page(&self, i: usize) -> Option<&Page> {
        self.pages.get(i)
    }

    pub fn page_lines(&self, page: usize) -> &[BodyLine] {
        self.page_lines.get(page).map_or(&[], Vec::as_slice)
    }

    pub fn all_lines(&self) -> Vec<BodyLine> {
        let cap: usize = self.page_lines.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(cap);
        for pl in &self.page_lines {
            out.extend_from_slice(pl);
        }
        out
    }

    pub fn is_finished(&self) -> bool {
        self.frontier.finished
    }

    pub fn layout_stopped(&self) -> bool {
        self.frontier.stopped
    }

    pub fn truncation(&self, doc: &Document) -> TruncationKind {
        if doc.truncated {
            TruncationKind::IncompleteRead
        } else if self.frontier.stopped {
            TruncationKind::LayoutStopped
        } else if self.frontier.clipped {
            TruncationKind::LocalOmission
        } else {
            TruncationKind::None
        }
    }

    /// Ensure pages `0..=target_page` are laid out (returns whether `target_page` exists).
    pub fn ensure_page(&mut self, doc: &Document, target_page: usize) -> Result<bool> {
        if self.pages.len() > target_page || self.frontier.finished {
            return Ok(target_page < self.pages.len());
        }
        self.run_from(doc, Some(target_page), None, None)?;
        Ok(target_page < self.pages.len())
    }

    /// Ensure layout has reached at least `target_block`.
    pub fn ensure_block(&mut self, doc: &Document, target_block: usize) -> Result<bool> {
        if !self.frontier.finished && self.frontier.block_idx <= target_block {
            self.run_from(doc, Some(0), Some(target_block), None)?;
        }
        Ok(target_block < doc.blocks.len())
    }

    /// Finish laying out all remaining pages and resolve dynamic page totals.
    pub fn ensure_all(&mut self, doc: &Document) -> Result<()> {
        if !self.frontier.finished {
            self.run_from(doc, None, None, None)?;
        }
        self.with_totals(&mut |layout| layout.run_from(doc, None, None, None))?;
        self.stamp_first_page_flags(doc);
        Ok(())
    }

    /// The same for a long wait that can be given up. `go_on` is asked before
    /// each page, also while the pages are laid out once more for their total.
    /// The limit on the text counts for each part anew, as it does while pages
    /// are laid out on demand. Whether all pages are there: a layout that was
    /// given up is of no use.
    pub fn ensure_all_while(&mut self, doc: &Document, go_on: &dyn Fn() -> bool) -> Result<bool> {
        let mut run = |layout: &mut Self| -> Result<()> {
            while !layout.frontier.finished {
                let last = layout.pages.len() + PART;
                layout.run_while(doc, Some(last), None, None, go_on)?;
            }
            Ok(())
        };
        let done = run(self).and_then(|()| {
            // A document that did not fit has no total.
            if self.frontier.stopped {
                Ok(())
            } else {
                self.with_totals(&mut run)
            }
        });
        match done {
            Err(STOP_UNWANTED) => return Ok(false),
            done => done?,
        }
        self.stamp_first_page_flags(doc);
        Ok(true)
    }

    /// Once all pages are there it is known how many "Page 1 of 9" is about.
    /// `run` lays out all of them again.
    fn with_totals(&mut self, run: &mut dyn FnMut(&mut Self) -> Result<()>) -> Result<()> {
        if self.frontier.saw_numpages && self.total_pages.is_none() {
            let n1 = self.pages.len();
            let sections = self.count_sections();
            self.reset_pages(Some(n1));
            run(self)?;
            if self.pages.len() != n1 || sections != self.count_sections() {
                let n2 = self.pages.len();
                self.reset_pages(Some(n2));
                run(self)?;
            }
        }
        Ok(())
    }

    /// Incrementally update layout after an edit to `doc`, reusing cached rows
    /// for untouched paragraphs and stopping as soon as pagination converges or
    /// reaches `keep_through_page + 2`.
    pub fn apply_edit(
        &mut self,
        doc: &Document,
        change: Option<crate::edit::EditChange>,
        keep_through_page: usize,
    ) -> Result<()> {
        // Page totals, note reservations and clipping can depend on distant pages.
        // Rebuild these documents so no stale field or omission survives an edit.
        if !self.editing
            || !doc.footnotes.is_empty()
            || !doc.endnotes.is_empty()
            || self.frontier.clipped
            || self.frontier.stopped
            || self.frontier.saw_numpages
        {
            self.para_cache.fill(None);
            if self.editing {
                self.para_cache.resize(doc.blocks.len(), None);
            }
            self.reset_pages(None);
            return self.ensure_all(doc);
        }
        let Some(change) = change else {
            self.para_cache = if self.editing {
                vec![None; doc.blocks.len()]
            } else {
                Vec::new()
            };
            self.reset_pages(None);
            self.run_from(doc, Some(keep_through_page.saturating_add(2)), None, None)?;
            return Ok(());
        };
        if self.editing {
            let old_end = change.start_block.saturating_add(change.old_len);
            if old_end <= self.para_cache.len() {
                self.para_cache.splice(
                    change.start_block..old_end,
                    std::iter::repeat_n(None, change.new_len),
                );
            } else {
                self.para_cache = vec![None; doc.blocks.len()];
            }
        }
        let dirty_block = change.start_block.saturating_sub(1);
        let resume = |block: usize| {
            let mut starts = self.page_starts.iter().enumerate().rev();
            starts
                .find(|(_, ps)| ps.clean_boundary && ps.block_idx <= block)
                .map_or(0, |(i, _)| i)
        };
        let mut resume_page = resume(dirty_block);
        // A page that starts with what is kept with the next paragraph may do so
        // for the one that changed. What is kept together is on one page, so
        // the page before does not.
        let start = self
            .page_starts
            .get(resume_page)
            .map_or(0, |ps| ps.block_idx);
        if start > 0 && matches!(doc.blocks.get(start), Some(Block::Paragraph(p)) if p.format.keep)
        {
            resume_page = resume(start - 1)
        }

        if resume_page == 0 && self.pages.is_empty() {
            self.reset_pages(None);
            self.run_from(doc, Some(keep_through_page.saturating_add(2)), None, None)?;
            return Ok(());
        }

        let old_pages = self.pages.split_off(resume_page);
        let old_lines = self.page_lines.split_off(resume_page);
        let old_starts = self.page_starts.split_off(resume_page);
        let old_frontier = self.frontier.clone();

        let resume_start = old_starts.first().cloned().unwrap_or(PageStart {
            blank: false,
            counter: None,
            section_idx: 0,
            block_idx: 0,
            clean_boundary: true,
            first_page: 0,
            suppress_before: false,
            skip_first_before: false,
            cost: 0,
            plain_cost: 0,
        });
        self.frontier = Frontier {
            counter: resume_start.counter,
            section_idx: resume_start.section_idx,
            block_idx: resume_start.block_idx,
            first_page: resume_start.first_page,
            suppress_before: resume_start.suppress_before,
            skip_first_before: resume_start.skip_first_before,
            finished: false,
            stopped: false,
            clipped: false,
            saw_numpages: false,
        };
        let delta_blocks = change.new_len as isize - change.old_len as isize;
        let after_edit_block = change.start_block.saturating_add(change.new_len);
        let tail = OldTail {
            pages: old_pages,
            page_lines: old_lines,
            page_starts: old_starts,
            frontier: old_frontier,
            delta_blocks,
            after_edit_block,
            base_old_page: resume_page,
        };
        let stop_page = keep_through_page.max(resume_page).saturating_add(2);
        self.run_from(doc, Some(stop_page), None, Some(tail))?;
        Ok(())
    }

    /// Locate the first editable line across all currently laid-out pages.
    pub fn first_line(&self) -> Option<(usize, usize)> {
        self.page_lines
            .iter()
            .enumerate()
            .find(|(_, pl)| !pl.is_empty())
            .map(|(p, _)| (p, 0))
    }

    /// Locate the editable line `(page, index_in_page_lines)` for a cursor position.
    pub fn find_line_for_cursor(
        &self,
        block: usize,
        cell: Option<(usize, usize, usize)>,
        offset: usize,
    ) -> Option<(usize, usize)> {
        if self.pages.is_empty() {
            return None;
        }
        // Binary search to the first page that can contain `block` (including
        // blocks that start mid-page or span multiple pages).
        let p_idx = self
            .page_starts
            .partition_point(|ps| ps.block_idx < block)
            .saturating_sub(1);
        let mut best = None;
        for p in p_idx..self.pages.len() {
            if p > p_idx && self.page_starts[p].block_idx > block {
                break;
            }
            for (li, s) in self.page_lines[p].iter().enumerate() {
                if s.block == block && s.cell.map(|(r, c, cp, _)| (r, c, cp)) == cell {
                    let row = &self.pages[p].lines[s.line];
                    if row.line.range.start <= offset {
                        best = Some((p, li));
                    }
                }
            }
        }
        best
    }

    /// Locate the first editable line on or after `block`.
    pub fn find_first_line_of_block(&self, block: usize) -> Option<(usize, usize)> {
        if self.pages.is_empty() {
            return None;
        }
        let p_idx = self
            .page_starts
            .partition_point(|ps| ps.block_idx < block)
            .saturating_sub(1);
        for p in p_idx..self.pages.len() {
            if p > p_idx && self.page_starts[p].block_idx > block {
                break;
            }
            if let Some(li) = self.page_lines[p].iter().position(|s| s.block == block) {
                return Some((p, li));
            }
        }
        None
    }

    pub fn next_line(&self, page: usize, line_idx: usize) -> Option<(usize, usize)> {
        if line_idx + 1 < self.page_lines.get(page)?.len() {
            return Some((page, line_idx + 1));
        }
        self.page_lines
            .iter()
            .enumerate()
            .skip(page + 1)
            .find(|(_, pl)| !pl.is_empty())
            .map(|(p, _)| (p, 0))
    }

    pub fn prev_line(&self, page: usize, line_idx: usize) -> Option<(usize, usize)> {
        if let Some(prev) = line_idx.checked_sub(1) {
            return Some((page, prev));
        }
        self.page_lines
            .get(..page)?
            .iter()
            .enumerate()
            .rev()
            .find(|(_, pl)| !pl.is_empty())
            .map(|(p, pl)| (p, pl.len() - 1))
    }

    pub fn any_line_matching(&self, block: usize, cell: Option<(usize, usize, usize)>) -> bool {
        if self.pages.is_empty() {
            return false;
        }
        let p_idx = self
            .page_starts
            .partition_point(|ps| ps.block_idx < block)
            .saturating_sub(1);
        for p in p_idx..self.pages.len() {
            if p > p_idx && self.page_starts[p].block_idx > block {
                break;
            }
            if self.page_lines[p]
                .iter()
                .any(|s| s.block == block && s.cell.map(|(r, c, cp, _)| (r, c, cp)) == cell)
            {
                return true;
            }
        }
        false
    }

    fn count_sections(&self) -> Vec<usize> {
        let mut counts = vec![];
        for page in self.page_starts.iter().filter(|p| !p.blank) {
            if counts.len() <= page.section_idx {
                counts.resize(page.section_idx + 1, 0);
            }
            counts[page.section_idx] += 1;
        }
        counts
    }

    fn reset_pages(&mut self, total_pages: Option<usize>) {
        self.section_totals = if total_pages.is_some() {
            self.count_sections()
        } else {
            vec![]
        };
        self.pages.clear();
        self.page_lines.clear();
        self.page_starts.clear();
        self.total_pages = total_pages;
        self.frontier = Frontier {
            counter: None,
            section_idx: 0,
            block_idx: 0,
            first_page: 0,
            suppress_before: false,
            skip_first_before: false,
            finished: false,
            stopped: false,
            clipped: false,
            saw_numpages: false,
        };
    }

    fn stamp_first_page_flags(&mut self, doc: &Document) {
        let truncation = self.truncation(doc);
        if let Some(first) = self.pages.first_mut() {
            first.truncated = truncation != TruncationKind::None;
            first.truncation = truncation;
            if doc.undrawn {
                first.undrawn = true;
            }
        }
    }

    fn run_from(
        &mut self,
        doc: &Document,
        stop_after_page: Option<usize>,
        stop_after_block: Option<usize>,
        convergence_tail: Option<OldTail>,
    ) -> Result<()> {
        let (page, block) = (stop_after_page, stop_after_block);
        self.run_while(doc, page, block, convergence_tail, &|| true)
    }

    fn run_while(
        &mut self,
        doc: &Document,
        stop_after_page: Option<usize>,
        stop_after_block: Option<usize>,
        mut convergence_tail: Option<OldTail>,
        go_on: &dyn Fn() -> bool,
    ) -> Result<()> {
        let resume_page = self.pages.len();
        let mut notes = std::collections::BTreeMap::<String, Vec<&Paragraph>>::new();
        for (i, p) in doc.footnotes.iter().chain(&doc.endnotes).enumerate() {
            let key = p
                .format
                .note
                .as_deref()
                .map_or_else(|| (i + 1).to_string(), str::to_owned);
            // Only the first paragraph of a note has its number.
            if p.format.numbered_note
                && p.runs.first().is_none_or(|r| r.text.is_empty())
                && !notes.contains_key(&key)
            {
                continue;
            }
            notes.entry(key).or_default().push(p);
        }
        let mut ending = std::collections::BTreeMap::<usize, Vec<&str>>::new();
        if !doc.endnotes.is_empty() {
            for ((block, _), p) in crate::edit::links::paragraphs(doc) {
                let index = doc.sections.partition_point(|(end, _)| *end <= block);
                let at = if section_at(doc, index).2.notes[1].position == "sectEnd" {
                    index
                } else {
                    doc.sections.len()
                };
                for id in p
                    .runs
                    .iter()
                    .filter_map(|r| r.format.note.as_deref())
                    .filter(|id| id.starts_with("end:"))
                {
                    ending.entry(at).or_default().push(id);
                }
            }
        }
        // A footnote can move its reference to the next page. Keep its reservation
        // in the same pass, without copying a growing set of IDs at every boundary.
        let stop_after_page = if notes.is_empty() {
            stop_after_page
        } else {
            None
        };
        let completed_cost = self.page_starts.iter().map(|p| p.cost).sum();
        let completed_plain = self.page_starts.iter().map(|p| p.plain_cost).sum();
        let num_sections = doc.sections.len() + 1;
        let start_sec_idx = self
            .frontier
            .section_idx
            .min(num_sections.saturating_sub(1));
        let (_, _, init_sec) = section_at(doc, start_sec_idx);
        let mut pager = Pager {
            body_start: (0, 0),
            counter: self.frontier.counter,
            running_page: self.running_page,
            section_totals: &self.section_totals,
            story_docs: Default::default(),
            templates: Default::default(),
            columns: vec![],
            column: 0,
            deepest: 0.,
            body_bottom: 0.,
            editing: self.editing,
            show_hidden: self.show_hidden,
            block: Some(self.frontier.block_idx),
            pages: std::mem::take(&mut self.pages),
            page_lines: std::mem::take(&mut self.page_lines),
            page_starts: std::mem::take(&mut self.page_starts),
            para_cache: &mut self.para_cache,
            section: init_sec,
            section_idx: start_sec_idx,
            doc,
            first_page: self.frontier.first_page,
            top: 0.,
            y: 0.,
            bottom: 0.,
            left: 0.,
            width: 0.,
            running: Default::default(),
            running_content: Default::default(),
            notes,
            completed_cost,
            completed_plain,
            budget: 0,
            points: 0,
            shaped: 0,
            shaped_total: 0,
            trial_shaped: 0,
            running_shaped: 0,
            crowded_pages: 0,
            page_glyphs: 0,
            placed: false,
            pictures: 0,
            picture_area: 0.,
            moved: 0,
            kept: None,
            clipped: self.frontier.clipped,
            pending: vec![],
            note_positions: Default::default(),
            layers: vec![],
            behind: vec![],
            boxes: vec![],
            cell: None,
            exclusions: vec![],
            bands: vec![],
            insets: vec![],
            total_pages: self.total_pages,
            saw_numpages: self.frontier.saw_numpages,
            suppress_before: self.frontier.suppress_before,
            skip_next_before: self.frontier.skip_first_before,
            before_applied: false,
            in_clean_block_start: true,
            resume_page,
            stop_after_page,
            stop_after_block,
            convergence_tail: convergence_tail.as_ref(),
            paused_at: None,
            converged_at: None,
            go_on,
            ending,
            target: f32::INFINITY,
            leads: Default::default(),
            trial: None,
            again: Default::default(),
            tried: None,
            balanced: [0; 2],
        };
        let mut resumed_first_section = resume_page > 0;
        let resume_block_idx = self.frontier.block_idx;
        let resume_suppress = self.frontier.suppress_before;
        let resume_skip_before = self.frontier.skip_first_before;
        let result = (|| -> Result<()> {
            for sec_idx in start_sec_idx..num_sections {
                let (sec_start, end, s) = section_at(doc, sec_idx);
                let start = if sec_idx == start_sec_idx {
                    resume_block_idx.max(sec_start)
                } else {
                    sec_start
                };
                if start == end && !pager.pages.is_empty() && !resumed_first_section {
                    continue;
                }
                let width = validate_section(s)?;
                let [_top, _right, bottom, left] = s.margins;
                pager.end_columns(s.continuous);
                pager.section = s;
                pager.section_idx = sec_idx;
                pager.width = width;
                pager.left = left;
                pager.block = Some(start);
                pager.in_clean_block_start = true;
                if resumed_first_section {
                    resumed_first_section = false;
                    pager.new_page()?;
                    pager.suppress_before = resume_suppress;
                    pager.skip_next_before = resume_skip_before;
                    if let Some(ps) = pager.page_starts.last_mut() {
                        ps.suppress_before = resume_suppress;
                        ps.skip_first_before = resume_skip_before;
                    }
                } else if s.continuous && !pager.pages.is_empty() {
                    // The notes of the text above stay at the foot of the page.
                    pager.bottom = (s.height - bottom).min(pager.bottom);
                    pager.begin_columns();
                } else {
                    if let Some(odd) = s.parity.filter(|_| !pager.pages.is_empty()) {
                        let rtl = s.rtl.or(doc.section.rtl).unwrap_or(false);
                        if pager.pages.len().is_multiple_of(2) != (odd ^ rtl) {
                            pager.start_page(true)?;
                        }
                    }
                    pager.first_page = pager.pages.len();
                    pager.new_page()?;
                }
                for (index, block) in doc
                    .blocks
                    .get(start..end)
                    .ok_or("invalid section")?
                    .iter()
                    .enumerate()
                {
                    let b_idx = start + index;
                    pager.block = Some(b_idx);
                    if !pager.placed && pager.pages.len() > resume_page + 1 {
                        if let Some(ps) = pager.page_starts.last_mut() {
                            // A manual break can start the page in the previous
                            // section. A continuous section inherits that page's
                            // top margin, headers and size until the next break.
                            if ps.section_idx == sec_idx {
                                ps.block_idx = b_idx;
                                ps.clean_boundary = true;
                            } else {
                                ps.clean_boundary = false;
                            }
                        }
                        pager.maybe_stop_at_clean_page()?;
                    }
                    pager.balance();
                    loop {
                        let laid = match block {
                            Block::Paragraph(p) => pager.paragraph(p, pager.neighbours(b_idx)),
                            Block::Break => {
                                pager.in_clean_block_start = true;
                                pager.block = Some(b_idx + 1);
                                pager.new_page()
                            }
                            Block::Table(rows) => pager.table(rows),
                        };
                        match laid {
                            // It opens a page and starts again above a floor.
                            Err(STOP_BALANCED) => (),
                            laid => break laid?,
                        }
                    }
                }
                pager.block = None;
                pager.end_section()?;
            }
            for group in std::mem::take(&mut pager.notes).into_values() {
                for (i, note) in group.iter().enumerate() {
                    pager.paragraph(note, around(i, |i| group.get(i).copied()))?
                }
            }
            for (i, note) in doc.comments.iter().enumerate() {
                pager.paragraph(note, around(i, |i| doc.comments.get(i)))?
            }
            pager.end_columns(false);
            pager.finish()
        })();

        self.laid_height = pager.y - pager.top;
        self.shaped = pager.shaped_total;
        let paused_at = pager.paused_at.take();
        let converged_at = pager.converged_at.take();
        let clipped = pager.clipped;
        let saw_numpages = pager.saw_numpages;
        let [tried, balanced] = pager.balanced;
        // Not for every key that is typed: those lay out from a later page or
        // up to where the old pages still hold.
        if tried > 0 && resume_page == 0 && !matches!(result, Err(STOP_CONVERGED)) {
            tracing::debug!(
                tried,
                balanced,
                "balanced columns above a continuous section"
            );
        }
        self.pages = pager.pages;
        self.page_lines = pager.page_lines;
        self.page_starts = pager.page_starts;

        match result {
            Ok(()) => {
                self.frontier.block_idx = doc.blocks.len();
                self.frontier.section_idx = num_sections.saturating_sub(1);
                self.frontier.finished = true;
                self.frontier.stopped = false;
                self.frontier.clipped |= clipped;
                self.frontier.saw_numpages |= saw_numpages;
                self.stamp_first_page_flags(doc);
                Ok(())
            }
            Err(STOP_CONVERGED) => {
                let old_idx = converged_at.unwrap_or(0);
                let mut tail = convergence_tail.take().expect("convergence tail present");
                let delta_blocks = tail.delta_blocks;
                let mut tail_pages = tail.pages.split_off(old_idx);
                let mut tail_lines = tail.page_lines.split_off(old_idx);
                let mut tail_starts = tail.page_starts.split_off(old_idx);
                if delta_blocks != 0 {
                    for page in &mut tail_pages {
                        for (block, ..) in &mut page.floating {
                            *block = (*block as isize + delta_blocks) as usize;
                        }
                    }
                    for pl in &mut tail_lines {
                        for bl in pl {
                            bl.block = (bl.block as isize + delta_blocks) as usize;
                        }
                    }
                    for ps in &mut tail_starts {
                        ps.block_idx = (ps.block_idx as isize + delta_blocks) as usize;
                    }
                }
                self.pages.extend(tail_pages);
                self.page_lines.extend(tail_lines);
                self.page_starts.extend(tail_starts);
                let sum = |cost: fn(&PageStart) -> usize| self.page_starts.iter().map(cost).sum();
                let (cost, plain): (usize, usize) = (sum(|p| p.cost), sum(|p| p.plain_cost));
                let small = self.pages.len() <= SMALL_DOCUMENT_PAGES && plain <= SMALL_DOCUMENT;
                if cost > DOCUMENT_BUDGET && !small {
                    self.reset_pages(None);
                    return self.ensure_all(doc);
                }
                self.frontier = tail.frontier;
                if !self.frontier.finished {
                    self.frontier.block_idx =
                        (self.frontier.block_idx as isize + delta_blocks) as usize;
                }
                self.frontier.clipped |= clipped;
                self.frontier.saw_numpages |= saw_numpages;
                self.stamp_first_page_flags(doc);
                Ok(())
            }
            Err(STOP_LAZY_PAUSE) => {
                let ps = paused_at.expect("lazy pause boundary present");
                self.frontier = Frontier {
                    counter: ps.counter,
                    section_idx: ps.section_idx,
                    block_idx: ps.block_idx,
                    first_page: ps.first_page,
                    suppress_before: ps.suppress_before,
                    skip_first_before: ps.skip_first_before,
                    finished: false,
                    stopped: false,
                    clipped: self.frontier.clipped || clipped,
                    saw_numpages: self.frontier.saw_numpages || saw_numpages,
                };
                self.stamp_first_page_flags(doc);
                Ok(())
            }
            Err(e) if e.ends_with("limit") && !self.pages.is_empty() => {
                tracing::warn!(
                    pages = self.pages.len(),
                    blocks = doc.blocks.len(),
                    shaped = self.shaped,
                    reason = e,
                    "the layout stopped at a limit"
                );
                self.frontier.finished = true;
                self.frontier.stopped = true;
                self.frontier.clipped |= clipped;
                self.frontier.saw_numpages |= saw_numpages;
                self.stamp_first_page_flags(doc);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
}

pub fn layout(doc: &Document) -> Result<Vec<Page>> {
    let settled = page_refs::settled(doc);
    let doc = settled.as_ref().unwrap_or(doc);
    let mut engine = DocumentLayout::new(doc, false)?;
    engine.ensure_all(doc)?;
    Ok(engine.pages)
}

/// Paginate using the same limits as the viewer, recording source positions for hit tests.
pub fn layout_for_editing(doc: &Document) -> Result<(Vec<Page>, Vec<BodyLine>)> {
    let mut engine = DocumentLayout::new(doc, true)?;
    engine.ensure_all(doc)?;
    let lines = engine.all_lines();
    Ok((engine.pages, lines))
}

/// Measure the paragraph with the same fonts, tabs and script shaping as the page.
pub(crate) fn content_width(doc: &Document, p: &Paragraph) -> Option<f32> {
    let rows = lines(
        doc,
        p,
        32000.,
        doc.section.rtl,
        [0.; 2],
        4096,
        doc.directed_runs,
        false,
        false, // AutoFit measures the printed text, regardless of the editor view.
        None,
        doc.default_tab_stop.unwrap_or(36.),
        &[],
    )
    .ok()?;
    Some(
        rows.iter().map(|r| r.line.width).fold(0., f32::max)
            + p.format.indent[0].max(0.)
            + p.format.indent[1].max(0.),
    )
}
