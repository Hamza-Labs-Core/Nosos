// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_text::{Font, Glyph, Line, Options, Span, Style};
use std::ops::Range;
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}
#[derive(Clone, Debug)]
pub enum Item {
    Glyphs {
        origin: [f32; 2],
        glyphs: Vec<Glyph>,
        color: Color,
    },
    Rect(Rect, Color),
    /// A run background, followed by any link and rules and then its glyphs.
    Highlight(Rect, Color),
    Line([f32; 2], [f32; 2], Color),
    Image(Rect, Option<Arc<[u8]>>),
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
#[derive(Debug)]
pub struct TextLine {
    pub bounds: Rect,
    pub line: Line,
    pub start: usize,
}
#[derive(Debug)]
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
    pub lines: Vec<TextLine>,
    pub text: String,
}
impl Page {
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
                down(a.bounds)
                    .total_cmp(&down(b.bounds))
                    .then(across(a.bounds).total_cmp(&across(b.bounds)))
            })
            .map_or(
                nosos_text::Caret {
                    byte: 0,
                    x: 0.,
                    affinity: nosos_text::Affinity::Downstream,
                },
                |l| {
                    let mut c = l.line.hit(x - l.bounds.x);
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
                out.push(Rect {
                    x: l.bounds.x + x.start,
                    w: x.end - x.start,
                    ..l.bounds
                })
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
struct Row<'a> {
    page_break: bool,
    final_line: bool,
    line: Line,
    para: &'a Paragraph,
    text: String,
    h: f32,
    dx: f32,
    column_width: f32,
}
/// Glyphs and rows placed on pages, for the whole document.
const BUDGET: usize = 350_000;
/// Glyphs and rows shaped, whether or not they reach a page. Clipped headers
/// and notes are shaped without being drawn, so they need a bound of their own.
const SHAPED: usize = 700_000;
/// Glyphs on one page before the text continues on the next.
const PAGE_GLYPHS: usize = 32_000;
/// Floating drawings, and pictures of any kind, on one page.
const PAGE_FLOATS: usize = 256;
const PAGE_PICTURES: usize = 1024;
/// Decoded picture area on one page, in page areas.
const PAGE_PICTURE_AREA: f32 = 4.;
/// Indents leave at least this much of the column.
const MIN_WIDTH: f32 = 36.;
/// Minimum leading for lines without an explicit exact height.
const MIN_LEADING: f32 = 0.8;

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
#[allow(clippy::too_many_arguments)]
fn lines(
    p: &Paragraph,
    width: f32,
    rtl: Option<bool>,
    bleed: [f32; 2],
    max_lines: usize,
    directed: bool,
    editing: bool,
    page_num: Option<usize>,
    default_tab_stop: f32,
    total_pages: Option<usize>,
) -> Result<Vec<Row<'_>>> {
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
    let first = f.indent[2].clamp(-(start + before).max(0.), (width - min).max(0.));
    // The source number of the last run, and the run number given to its spans.
    let mut source = (0u32, 0u32);
    for (idx, r) in p.runs.iter().enumerate() {
        if r.picture.as_ref().is_some_and(|i| i.anchor.is_some()) {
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
                match r.format.field {
                    Some(PageField::Page) => {
                        if let Some(n) = page_num {
                            dynamic = n.to_string();
                            &dynamic
                        } else {
                            &r.text
                        }
                    }
                    Some(PageField::NumPages) => {
                        if let Some(n) = total_pages {
                            dynamic = n.to_string();
                            &dynamic
                        } else {
                            &r.text
                        }
                    }
                    _ => &r.text,
                }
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
            let sz = format.size.unwrap_or(12.);
            let prefix_end = run_text.len() - 1;
            let prefix_w = font.try_face().map_or(0., |face| {
                let scale = sz / face.units_per_em() as f32;
                run_text[..prefix_end]
                    .chars()
                    .map(|ch| {
                        face.glyph_index(ch)
                            .and_then(|gid| face.glyph_hor_advance(gid))
                            .map_or(sz * 0.25, |adv| adv as f32 * scale)
                    })
                    .sum::<f32>()
            });
            let target = -first;
            if target > prefix_w + 0.5 {
                spans.push(Span {
                    range: offset..offset + prefix_end,
                    style: Style {
                        font,
                        size: sz,
                        rtl: format.rtl,
                        object_width: 0.,
                        letter_spacing: format.letter_spacing,
                        language: format.language,
                        run: source.1,
                    },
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
                    },
                });
                runs.push(idx);
                continue;
            }
        }
        let mut prev = None;
        for (pos, c) in run_text.char_indices() {
            let script = if matches!(c,'\u{600}'..='\u{8ff}'|'\u{fb50}'..='\u{fdff}'|'\u{fe70}'..='\u{feff}')
            {
                1
            } else if !c.is_ascii() && !format.western_font.is_empty() {
                2
            } else {
                0
            };
            if prev == Some(script) {
                continue;
            }
            prev = Some(script);
            let cs = script == 1 || format.rtl;
            let font = if cs && !format.cs_font.is_empty() {
                &format.cs_font
            } else if script == 2 || format.font.is_empty() {
                &format.western_font
            } else {
                &format.font
            };
            let bold = if cs {
                format.cs_bold.unwrap_or(format.bold)
            } else {
                format.bold
            };
            let italic = if cs {
                format.cs_italic.unwrap_or(format.italic)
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
                    object_width: r.picture.as_ref().map_or(0., |i| i.width.min(width)),
                    letter_spacing: format.letter_spacing,
                    // Each run keeps its own language. The paragraph's is
                    // only the default for runs without one.
                    language: format.language,
                    run: source.1,
                },
            });
            runs.push(idx);
            if spans.len() > 16384 {
                return Err("paragraph limit");
            }
        }
    }
    let has_inline_graphic = p.format.graphics.as_deref().is_some_and(|gs| {
        gs.iter()
            .any(|g| matches!(g.placement, GraphicPlacement::Inline))
    });
    // The caret needs a line to stand on beside a floating picture or inline VML graphic.
    if text.is_empty() && (!gaps.is_empty() || has_inline_graphic) && !editing {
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
        hyphenate: f.hyphenate,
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
            position: s.position - start,
            ..*s
        })
        .collect();
    let mut out = vec![];
    let mut page_break = false;
    let lines =
        nosos_text::layout_with_stops(&text, &spans, options, &rel_tabs).map_err(|error| {
            match error {
                nosos_text::Error::Font => "no fonts registered",
                _ => "paragraph limit",
            }
        })?;
    for mut line in lines {
        for g in &mut line.glyphs {
            g.span = g.span.and_then(|i| runs.get(i).copied())
        }
        let mut size = 0f32;
        let mut h = if line.glyphs.is_empty() {
            let empty_size = f.para_mark_size.or(f.size).unwrap_or(12.);
            let empty_font_name = if !f.para_mark_font.is_empty() {
                &f.para_mark_font
            } else if !f.font.is_empty() {
                &f.font
            } else {
                &f.western_font
            };
            let m = Font::resolve(empty_font_name, f.bold, f.italic).metrics(empty_size);
            let nat = m.ascent + m.descent + m.line_gap;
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
                if let Some(i) = r.picture.as_ref().filter(|i| i.width > 0.) {
                    h = h.max(i.height * g.advance / i.width + 4.);
                }
            }
            h
        };
        // The first line is set in a box narrowed, or for a hanging indent
        // widened, at its starting edge. Alignment happens inside that box.
        let indent = if out.is_empty() { first } else { 0. };
        let space = (width - indent - line.width).max(0.);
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
        let dx = dx + if line.rtl { end } else { start + indent };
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
        if !exact && !line.glyphs.is_empty() {
            h = h.max(size * MIN_LEADING);
            if line.glyphs.iter().any(|g| g.font.is_alexandria()) {
                h = h.max(line.metrics.ascent + line.metrics.descent);
            }
        }
        let ends = text[line.range.clone()].ends_with('\u{c}');
        if ends {
            line.range.end -= 1;
            line.glyphs.retain(|g| g.byte < line.range.end);
            line.carets.retain(|c| c.byte <= line.range.end)
        }
        let (final_line, row_text) = (
            line.range.end == text.len(),
            text[line.range.clone()].to_owned(),
        );
        if editing && !gaps.is_empty() {
            // A caret at a floating picture stands before it.
            let shift = |byte: usize, after: bool| {
                byte + gaps
                    .iter()
                    .filter(|(at, _)| *at < byte || after && *at == byte)
                    .map(|(_, len)| len)
                    .sum::<usize>()
            };
            line.range = shift(line.range.start, false)..shift(line.range.end, false);
            for g in &mut line.glyphs {
                g.byte = shift(g.byte, true)
            }
            for c in &mut line.carets {
                c.byte = shift(c.byte, false)
            }
        }
        out.push(Row {
            page_break,
            final_line,
            text: row_text,
            line,
            h,
            dx,
            column_width,
            para: p,
        });
        page_break = ends;
    }
    Ok(out)
}
/// A flowed header or footer: its paragraphs, the column, the direction, the
/// height it may take and the margin room on each side, which decides how far
/// an outdent may reach. Sections that agree on all of these share it.
type Running = (usize, usize, u32, u32, Option<bool>, [u32; 2]);
/// A body line and its source. The shaped line range is paragraph-relative.
/// Running headers, notes and other non-editable text have no entry.
#[derive(Debug, Clone, Copy)]
pub struct BodyLine {
    pub page: usize,
    pub line: usize,
    pub block: usize,
    /// Row, column and paragraph within the cell, and the cell's hit area.
    pub cell: Option<(usize, usize, usize, Rect)>,
}

struct Pager<'a> {
    sources: Option<Vec<BodyLine>>,
    block: Option<usize>,
    pages: Vec<Page>,
    section: &'a Section,
    y: f32,
    bottom: f32,
    left: f32,
    width: f32,
    doc: &'a Document,
    first_page: usize,
    top: f32,
    running: std::collections::HashMap<Running, Vec<Row<'a>>>,
    floating: std::collections::HashMap<usize, Vec<&'a Paragraph>>,
    notes: std::collections::HashMap<String, Vec<&'a Paragraph>>,
    budget: usize,
    shaped: usize,
    /// Glyphs on the current page, and whether body text has been placed on it.
    page_glyphs: usize,
    placed: bool,
    pictures: usize,
    picture_area: f32,
    clipped: bool,
    behind: Vec<Item>,
    pending: Vec<(Row<'a>, f32)>,
    /// Vertical `[top, bottom]` exclusion bands on the current page from `topAndBottom` wrapped graphics.
    exclusions: Vec<(f32, f32)>,
    /// Previous paragraph's style & contextual spacing state for `w:contextualSpacing`.
    last_style: Option<Arc<str>>,
    last_contextual: bool,
    last_after: f32,
    /// Suppress `w:before` at the top of a page created by natural overflow (as Word does).
    suppress_before: bool,
    /// Final page count supplied on a second pass when any `NUMPAGES` field is present.
    total_pages: Option<usize>,
    /// `true` if any paragraph, header/footer, table cell, or textbox evaluated a `NUMPAGES` field.
    saw_numpages: bool,
}
impl<'a> Pager<'a> {
    fn flow<'b>(
        &mut self,
        p: &'b Paragraph,
        width: f32,
        bleed: [f32; 2],
        max_lines: usize,
    ) -> Result<Vec<Row<'b>>> {
        let editing = self.sources.is_some() && self.block.is_some();
        let page = (!editing && !self.pages.is_empty()).then_some(self.pages.len());
        self.flow_with(p, width, bleed, max_lines, editing, page)
    }
    fn flow_with<'b>(
        &mut self,
        p: &'b Paragraph,
        width: f32,
        bleed: [f32; 2],
        max_lines: usize,
        editing: bool,
        page_num: Option<usize>,
    ) -> Result<Vec<Row<'b>>> {
        if !editing
            && p.runs
                .iter()
                .any(|r| r.format.field == Some(PageField::NumPages))
        {
            self.saw_numpages = true;
        }
        // Every row costs at least ten units to place, so the rest of the
        // budget bounds the rows worth shaping.
        let max = max_lines.min(BUDGET.saturating_sub(self.budget) / 10 + 1);
        match lines(
            p,
            width,
            self.section.rtl,
            bleed,
            max,
            self.doc.directed_runs,
            editing,
            page_num,
            self.doc.default_tab_stop.unwrap_or(36.),
            self.total_pages,
        ) {
            Err("paragraph limit") => {
                self.clipped = true;
                Ok(vec![])
            }
            Ok(rows) => {
                let chars = p.runs.iter().map(|r| r.text.chars().count()).sum();
                self.shaped += rows
                    .iter()
                    .map(|r| r.line.glyphs.len() + 10)
                    .sum::<usize>()
                    .max(chars);
                if self.shaped > SHAPED {
                    return Err("layout limit");
                }
                self.clipped |= rows.last().is_some_and(|r| r.line.truncated);
                Ok(rows)
            }
            result => result,
        }
    }
    /// Room outside the text column on the physical left and right.
    fn bleed(&self) -> [f32; 2] {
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
    fn floats(&mut self, p: &Paragraph) -> Result<()> {
        for i in p.runs.iter().filter_map(|r| r.picture.as_ref()) {
            if let Some([x, y]) = i.anchor {
                self.budget += 10;
                if self.budget > BUDGET {
                    return Err("layout limit");
                }
                let (w, h) = (self.section.width, self.section.height);
                let visible = Rect {
                    x: x.max(0.),
                    y: y.max(0.),
                    w: (x + i.width).min(w) - x.max(0.),
                    h: (y + i.height).min(h) - y.max(0.),
                };
                // Nothing of a drawing anchored off the page can be seen.
                if !(visible.w > 0. && visible.h > 0.) {
                    continue;
                }
                if self.behind.len() >= PAGE_FLOATS {
                    self.clipped = true;
                    continue;
                }
                if !self.picture(visible.w * visible.h, i.data.is_some()) {
                    continue;
                }
                // A bitmap keeps its frame so that it is not rescaled. A
                // placeholder is only as large as its visible part.
                let frame = if i.data.is_some() {
                    Rect {
                        x,
                        y,
                        w: i.width,
                        h: i.height,
                    }
                } else {
                    visible
                };
                self.behind.push(Item::Image(frame, i.data.clone()));
            }
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        for (note, y) in std::mem::take(&mut self.pending) {
            self.draw(note, self.left, y)?;
        }
        if !self.behind.is_empty() {
            let mut items = std::mem::take(&mut self.behind);
            items.append(&mut self.page().items);
            self.page().items = items;
        }
        Ok(())
    }
    fn page(&mut self) -> &mut Page {
        self.pages.last_mut().expect("first page initialized")
    }
    fn draw(&mut self, row: Row<'_>, x: f32, y: f32) -> Result<()> {
        let Row {
            page_break: _,
            final_line,
            line,
            para,
            text,
            h,
            dx,
            column_width,
        } = row;
        let column_left = x;
        let x = x + dx;
        let baseline = y + if line.metrics.ascent > 0. {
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
        };
        self.budget += line.glyphs.len() + 10;
        if self.budget > BUDGET {
            return Err("layout limit");
        }
        self.page_glyphs += line.glyphs.len();
        let ink = para.format.color.unwrap_or([30, 38, 48]);
        for stop in para.format.tab_stops.as_deref().unwrap_or_default() {
            if stop.alignment == nosos_text::TabAlignment::Bar && stop.position <= column_width {
                let bar = column_left
                    + if line.rtl {
                        column_width - stop.position
                    } else {
                        stop.position
                    };
                self.budget += 1;
                if self.budget > BUDGET {
                    return Err("layout limit");
                }
                self.page()
                    .items
                    .push(Item::Line([bar, y], [bar, y + h], ink));
            }
        }
        for (gap, leader) in &line.leaders {
            let (length, step, at) = match leader {
                nosos_text::TabLeader::Dot => (0.9, 3.4, baseline - 0.6),
                nosos_text::TabLeader::Hyphen => (2.9, 4., baseline - 3.),
            };
            let mut pos = gap.start + 1.;
            while pos + length < gap.end {
                self.budget += 1;
                if self.budget > BUDGET {
                    return Err("layout limit");
                }
                self.page()
                    .items
                    .push(Item::Line([x + pos, at], [x + pos + length, at], ink));
                pos += step;
            }
        }
        let mut drawable = vec![];
        for group in line.glyphs.chunk_by(|a, b| a.span == b.span) {
            let img = para.runs[group[0].span.ok_or("missing span")?]
                .picture
                .as_ref();
            let w: f32 = group.iter().map(|g| g.advance).sum();
            drawable.push(
                img.is_none_or(|i| self.picture(w * i.height * w / i.width, i.data.is_some())),
            );
        }
        let mut drawable = drawable.into_iter();
        let page = self.page();
        let start = page.text.len();
        page.text.push_str(&text);
        if final_line {
            page.text.push('\n')
        }
        for group in line.glyphs.chunk_by(|a, b| a.span == b.span) {
            let run = &para.runs[group[0].span.ok_or("missing span")?];
            let f = &run.format;
            let color = f.color.unwrap_or([30, 38, 48]);
            let w = group.iter().map(|g| g.advance).sum();
            let rect = Rect {
                x: x + group[0].x,
                y,
                w,
                h,
            };
            let drawn = drawable.next().unwrap_or(true);
            if let Some(img) = &run.picture {
                if drawn {
                    page.items.push(Item::Image(
                        Rect {
                            h: img.height * w / img.width,
                            ..rect
                        },
                        img.data.clone(),
                    ));
                }
                continue;
            }
            if let Some(bg) = f.highlight {
                page.items.push(Item::Highlight(rect, bg))
            }
            if let Some(url) = &f.link {
                page.items.push(Item::Link(rect, url.clone()))
            }
            for (enabled, offset) in [(f.underline, 2.), (f.strike, -group[0].size * 0.3)] {
                if enabled {
                    page.items.push(Item::Line(
                        [rect.x, baseline + offset],
                        [rect.x + w, baseline + offset],
                        color,
                    ))
                }
            }
            page.items.push(Item::Glyphs {
                origin: [x, baseline],
                glyphs: group.to_vec(),
                color,
            })
        }
        page.lines.push(TextLine {
            bounds: Rect {
                x,
                y,
                w: line.width,
                h,
            },
            line,
            start,
        });
        Ok(())
    }
    fn new_page(&mut self) -> Result<()> {
        self.finish()?;
        if self.pages.len() >= 512 {
            return Err("page limit");
        }
        let s = self.section;
        self.pages.push(Page {
            truncated: false,
            truncation: TruncationKind::None,
            undrawn: false,
            width: s.width,
            height: s.height,
            items: vec![],
            lines: vec![],
            text: String::new(),
        });
        self.exclusions.clear();
        self.last_style = None;
        self.last_contextual = false;
        self.last_after = 0.;
        self.suppress_before = false;
        self.bottom = s.height - s.margins[2];
        self.top = s.margins[0];
        self.page_glyphs = 0;
        self.placed = false;
        self.pictures = 0;
        self.picture_area = 0.;
        let page = self.pages.len();
        let which = if s.first && page == self.first_page + 1 {
            1
        } else if s.even && page.is_multiple_of(2) {
            2
        } else {
            0
        };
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
            // A long header is walked once for its floating drawings, not
            // once a page.
            let anchored = self
                .floating
                .entry(set.as_ptr() as usize)
                .or_insert_with(|| {
                    let floats = |p: &&Paragraph| {
                        p.runs
                            .iter()
                            .any(|r| r.picture.as_ref().is_some_and(|i| i.anchor.is_some()))
                    };
                    set.iter().filter(floats).take(PAGE_FLOATS).collect()
                })
                .clone();
            for p in anchored {
                self.floats(p)?;
            }
            for p in set {
                self.place_anchored_graphics(p, if header { self.top } else { self.bottom })?;
            }
            let limit = if header {
                self.bottom - 44.
            } else {
                s.height - self.top - 44.
            };
            let limit = (s.height * 0.45).min(limit);
            let dynamic = set
                .iter()
                .any(|p| p.runs.iter().any(|r| r.format.field.is_some()));
            // The flowed rows depend only on these, not on the section, so
            // sections that repeat a header do not shape it again.
            let bleed = self.bleed();
            let rows = if dynamic {
                let mut rows = vec![];
                let mut height = 0.;
                let mut glyphs = 0;
                'running_dyn: for p in set {
                    if p.runs.is_empty() && p.format.graphics.is_some() {
                        continue;
                    }
                    let fit = ((limit - height).max(0.) / min_row(p)) as usize + 2;
                    for row in self.flow_with(p, self.width, bleed, fit, false, Some(page))? {
                        height += row.h;
                        glyphs += row.line.glyphs.len();
                        if height > limit || glyphs > PAGE_GLYPHS / 4 {
                            self.clipped = true;
                            break 'running_dyn;
                        }
                        rows.push(row);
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
                    'running: for p in set {
                        if p.runs.is_empty() && p.format.graphics.is_some() {
                            continue;
                        }
                        // Shape no more rows than the remaining height can show.
                        let fit = ((limit - height).max(0.) / min_row(p)) as usize + 2;
                        for row in self.flow_with(p, self.width, bleed, fit, false, Some(page))? {
                            height += row.h;
                            glyphs += row.line.glyphs.len();
                            if height > limit || glyphs > PAGE_GLYPHS / 4 {
                                self.clipped = true;
                                break 'running;
                            }
                            rows.push(row);
                        }
                    }
                    self.running.insert(key, rows);
                }
                self.running[&key].clone()
            };
            let inline_graphics: Vec<(&Graphic, f32)> = set
                .iter()
                .flat_map(|p| {
                    let indent = p.format.indent[0].max(0.);
                    p.format
                        .graphics
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .filter(|g| matches!(g.placement, GraphicPlacement::Inline))
                        .map(move |g| (g, indent))
                })
                .collect();
            if rows.is_empty() && inline_graphics.is_empty() {
                continue;
            }
            let text_height = rows.iter().map(|r| r.h).sum::<f32>();
            let gfx_height: f32 = inline_graphics.iter().map(|(g, _)| g.height.max(1.)).sum();
            let height = (text_height + gfx_height).min(limit);
            let mut pos = if header {
                let start = if self.doc.directed_runs {
                    s.header_distance.min((self.top - height).max(8.)).max(4.)
                } else {
                    8.
                };
                self.top = self.top.max(start + height + 4.);
                start
            } else {
                let start = if self.doc.directed_runs {
                    let at = s.height - s.footer_distance - height;
                    if at >= self.bottom {
                        at.min(s.height - height - 4.)
                    } else {
                        s.height - height - 8.
                    }
                } else {
                    s.height - height - 8.
                };
                self.bottom = self.bottom.min(start - 4.);
                start
            };
            for row in rows {
                let h = row.h;
                self.draw(row, self.left, pos)?;
                pos += h
            }
            for (g, indent) in inline_graphics {
                let gh = g.height.max(1.);
                self.draw_graphic(g, self.left + indent, pos, false)?;
                pos += gh;
            }
        }
        self.y = self.top;
        Ok(())
    }
    fn reserve_notes(&mut self, row: &Row<'_>) -> Result<()> {
        let mut content = vec![];
        let mut height = 0.;
        for g in &row.line.glyphs {
            if let Some(id) = &row.para.runs[g.span.ok_or("missing span")?].format.note {
                for note in self.notes.remove(&**id).unwrap_or_default() {
                    let limit = self.section.height * 0.6;
                    let fit = ((limit - height).max(0.) / min_row(note)) as usize + 2;
                    for line in self.flow(note, self.width, self.bleed(), fit)? {
                        height += line.h;
                        if height > limit {
                            self.clipped = true;
                            height -= line.h;
                            break;
                        }
                        content.push(line)
                    }
                }
            }
        }
        if content.is_empty() {
            return Ok(());
        }
        self.room(height + row.h + 8.)?;
        while height + row.h + 6. > self.bottom - self.y {
            self.clipped = true;
            let Some(last) = content.pop() else {
                return Ok(());
            };
            height -= last.h;
        }
        if content.is_empty() {
            return Ok(());
        }
        self.bottom -= height + 6.;
        let mut y = self.bottom + 6.;
        for note in content {
            let h = note.h;
            self.pending.push((note, y));
            y += h
        }
        Ok(())
    }
    fn room(&mut self, h: f32) -> Result<()> {
        if self.y + h > self.bottom && self.y > self.top {
            self.new_page()?;
            self.suppress_before = true;
        }
        Ok(())
    }
    /// Continue on a new page when this one holds as many glyphs as a page
    /// may. Line height bounds ordinary text; this bounds marks and other
    /// glyphs that take no room.
    fn crowded(&mut self, glyphs: usize) -> Result<()> {
        if self.placed && self.page_glyphs + glyphs > PAGE_GLYPHS {
            self.new_page()?;
            self.suppress_before = true;
        }
        Ok(())
    }
    fn record(&mut self, cell: Option<(usize, usize, usize, Rect)>) {
        if let (Some(block), Some(sources)) = (self.block, &mut self.sources) {
            let page = self.pages.len() - 1;
            sources.push(BodyLine {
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
        self.budget += g.paths.len() * 4 + 10;
        if self.budget > BUDGET {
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
            for tp in &tb.paragraphs {
                ty += tp.format.spacing[0].unwrap_or(0.);
                let rows = self.flow_with(tp, tw, [0.; 2], 64, false, Some(page_num))?;
                for row in rows {
                    let rh = row.h;
                    self.draw(row, tx, ty)?;
                    ty += rh;
                    if ty > max_y + rh {
                        break;
                    }
                }
                ty += tp.format.spacing[1].unwrap_or(0.);
            }
        }
        Ok(())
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
                    AnchorRef::Margin | AnchorRef::Paragraph => self.left + x,
                };
                let gy = match ref_y {
                    AnchorRef::Page => y,
                    AnchorRef::Margin => self.section.margins[0] + y,
                    AnchorRef::Paragraph => para_y + y,
                };
                self.draw_graphic(g, gx, gy, behind)?;
                if wrap == WrapMode::TopAndBottom {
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
    fn paragraph(&mut self, p: &Paragraph) -> Result<()> {
        if p.format.page_break && self.y > self.top {
            self.new_page()?
        }
        let contextual_collapse = self.placed
            && p.format.contextual_spacing
            && self.last_contextual
            && !p.format.style_id.is_empty()
            && self.last_style.as_deref() == Some(&*p.format.style_id);
        let before = if contextual_collapse {
            self.y = (self.y - self.last_after).max(self.top);
            0.
        } else if !(self.suppress_before && !self.placed && self.doc.directed_runs) {
            p.format.spacing[0].unwrap_or(0.)
        } else {
            0.
        };
        self.suppress_before = false;
        let mut flowed_page = self.pages.len();
        let has_page_field = self.sources.is_none()
            && p.runs
                .iter()
                .any(|r| r.format.field == Some(PageField::Page));
        let mut rows = self.flow(p, self.width, self.bleed(), usize::MAX)?;
        self.floats(p)?;
        let default_after = if self.doc.directed_runs { 0. } else { 6. };
        let n = rows.len();
        if n == 0 {
            let para_top = self.y;
            self.y += before;
            self.place_anchored_graphics(p, para_top)?;
            self.place_inline_graphics(p)?;
            let after = p.format.spacing[1].unwrap_or(0.);
            self.y += after;
            self.last_style = Some(p.format.style_id.clone());
            self.last_contextual = p.format.contextual_spacing;
            self.last_after = after;
            if p.format.break_after {
                self.new_page()?
            }
            return Ok(());
        }
        // Clear any prior paragraph's topAndBottom exclusion band before applying
        // this paragraph's spacing-before, as Word does.
        let first_h = rows[0].h;
        self.clear_exclusions(first_h)?;
        let pages_before_space = self.pages.len();
        let para_top = self.y;
        self.y += before;
        let widow = p.format.widow_control.unwrap_or(true);
        if p.format.keep {
            self.room(rows.iter().map(|r| r.h).sum::<f32>() + 26.)?
        }
        if has_page_field && self.pages.len() != flowed_page {
            flowed_page = self.pages.len();
            rows = self.flow(p, self.width, self.bleed(), usize::MAX)?;
        }
        let n = rows.len();
        let mut rows = rows.into_iter().peekable();
        let mut i = 0;
        let mut anchored_placed = false;
        while let Some(mut row) = rows.next() {
            let mut h = row.h;
            if widow && (i == 0 || i + 2 == n) {
                h += rows.peek().map_or(0., |r| r.h)
            }
            self.crowded(row.line.glyphs.len())?;
            self.clear_exclusions(h)?;
            self.room(h)?;
            if has_page_field && self.pages.len() != flowed_page {
                flowed_page = self.pages.len();
                let reflowed = self.flow(p, self.width, self.bleed(), usize::MAX)?;
                let mut it = reflowed.into_iter().peekable();
                for _ in 0..i {
                    it.next();
                }
                if let Some(updated) = it.next() {
                    row = updated;
                    rows = it;
                }
            }
            if !anchored_placed {
                let anchor_y = if self.pages.len() == pages_before_space {
                    para_top
                } else {
                    self.y
                };
                self.place_anchored_graphics(p, anchor_y)?;
                anchored_placed = true;
                // Re-check exclusions so text of the same paragraph clears any
                // topAndBottom drawing it owns itself.
                self.clear_exclusions(row.h)?;
                self.room(row.h)?;
                if has_page_field && self.pages.len() != flowed_page {
                    flowed_page = self.pages.len();
                    let reflowed = self.flow(p, self.width, self.bleed(), usize::MAX)?;
                    let mut it = reflowed.into_iter().peekable();
                    for _ in 0..i {
                        it.next();
                    }
                    if let Some(updated) = it.next() {
                        row = updated;
                        rows = it;
                    }
                }
            }
            self.reserve_notes(&row)?;
            let y = self.y;
            self.y += row.h;
            self.draw(row, self.left, y)?;
            self.record(None);
            self.placed = true;
            i += 1
        }
        self.place_inline_graphics(p)?;
        let after = p.format.spacing[1].unwrap_or(default_after);
        self.y += after;
        self.last_style = Some(p.format.style_id.clone());
        self.last_contextual = p.format.contextual_spacing;
        self.last_after = after;
        if p.format.break_after {
            self.new_page()?
        }
        Ok(())
    }
    fn table(&mut self, rows: &[Vec<Cell>]) -> Result<()> {
        self.last_style = None;
        self.last_contextual = false;
        self.last_after = 0.;
        for (ri, cells) in rows.iter().enumerate() {
            let columns = cells.iter().map(|c| c.span).sum::<usize>().max(1);
            let Some(first) = cells.first() else { continue };
            let tbl_left = self.left + first.table_indent;
            let avail_w = (self.width - first.table_indent.max(0.)).max(1.);
            let explicit_table = first
                .table_width
                .or_else(|| first.table_fraction.map(|x| x * avail_w));
            let fixed_prelim = |c: &Cell| c.width;
            let fixed_sum = cells.iter().filter_map(fixed_prelim).sum::<f32>();
            let table = if let Some(tw) = explicit_table {
                tw.clamp(1., avail_w)
            } else if first.auto_width && fixed_sum > 0. && cells.iter().all(|c| c.width.is_some())
            {
                fixed_sum.clamp(1., avail_w)
            } else {
                avail_w
            };
            let fixed = |c: &Cell| c.relative_width.map(|x| table * x).or(c.width);
            let occupied = cells.iter().filter_map(fixed).sum::<f32>();
            let auto = cells
                .iter()
                .filter(|c| fixed(c).is_none())
                .map(|c| c.span)
                .sum::<usize>()
                .max(1);
            let natural = |c: &Cell| {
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
            let total = cells.iter().map(natural).sum::<f32>();
            self.budget += cells.len() * 4;
            if self.budget > BUDGET {
                return Err("table limit");
            }
            let mut flowed_page = self.pages.len();
            let row_has_page_field = self.sources.is_none()
                && cells.iter().any(|c| {
                    c.paragraphs.iter().any(|p| {
                        p.runs
                            .iter()
                            .any(|r| r.format.field == Some(PageField::Page))
                    })
                });
            let mut parts = vec![];
            let mut pending = 0;
            let mut x = tbl_left;
            for (ci, c) in cells.iter().enumerate() {
                let w = table * natural(c) / total;
                let [mar_top, mar_right, mar_bottom, mar_left] =
                    c.cell_margins.unwrap_or([3., 5., 3., 5.]);
                let pad_x = mar_left + mar_right;
                let mut content = vec![];
                for (pi, p) in c.paragraphs.iter().enumerate() {
                    let rows = self.flow(p, (w - pad_x).max(1.), [0.; 2], usize::MAX)?;
                    self.floats(p)?;
                    pending += rows.iter().map(|r| r.line.glyphs.len() + 10).sum::<usize>();
                    if pending + self.budget > BUDGET {
                        return Err("table content limit");
                    }
                    let graphics = p.format.graphics.as_deref().unwrap_or(&[]);
                    if rows.is_empty() && !graphics.is_empty() {
                        let inline_h: f32 = graphics
                            .iter()
                            .filter(|g| matches!(g.placement, GraphicPlacement::Inline))
                            .map(|g| g.height.max(1.))
                            .sum();
                        content.push((None, ci, pi, graphics, inline_h));
                    } else {
                        let last_idx = rows.len().saturating_sub(1);
                        for (idx, r) in rows.into_iter().enumerate() {
                            let attached = if idx == last_idx { graphics } else { &[] };
                            let inline_h: f32 = attached
                                .iter()
                                .filter(|g| matches!(g.placement, GraphicPlacement::Inline))
                                .map(|g| g.height.max(1.))
                                .sum();
                            content.push((Some(r), ci, pi, attached, inline_h));
                        }
                    }
                }
                parts.push((
                    if c.mirrored {
                        self.left + self.width - (x - self.left) - w
                    } else {
                        x
                    },
                    w,
                    c,
                    [mar_top, mar_right, mar_bottom, mar_left],
                    content.into_iter().peekable(),
                    ci,
                    0usize,
                ));
                x += w;
            }
            let row_height = first.row_height;
            let mut first_visual = true;
            let mut row_used = 0f32;
            loop {
                self.budget += parts.len() * 5;
                if self.budget > BUDGET {
                    return Err("table limit");
                }
                let mut h = parts
                    .iter_mut()
                    .filter_map(|(_, _, _, mar, it, _, _)| {
                        it.peek().map(|r| {
                            let pad_y = if first_visual { mar[0] + mar[2] } else { 0. };
                            r.0.as_ref().map_or(0., |row| row.h) + r.4 + pad_y
                        })
                    })
                    .fold(0f32, f32::max);
                if h == 0. {
                    let mar = first.cell_margins.unwrap_or([3., 5., 3., 5.]);
                    h = 14. + mar[0] + mar[2];
                }
                let is_last_visual = parts.iter_mut().all(|p| p.4.len() <= 1);
                if let (true, Some((rh, exact))) = (is_last_visual, row_height) {
                    let rem = (rh - row_used).max(1.);
                    if exact && first_visual {
                        h = rh;
                    } else {
                        h = h.max(rem);
                    }
                }
                if parts.iter_mut().any(|p| {
                    p.4.peek()
                        .is_some_and(|r| r.0.as_ref().is_some_and(|row| row.page_break))
                }) {
                    self.new_page()?
                }
                let glyphs = parts
                    .iter_mut()
                    .filter_map(|p| {
                        p.4.peek()
                            .and_then(|e| e.0.as_ref())
                            .map(|r| r.line.glyphs.len())
                    })
                    .sum();
                self.crowded(glyphs)?;
                self.clear_exclusions(h)?;
                self.room(h)?;
                if row_has_page_field && self.pages.len() != flowed_page {
                    flowed_page = self.pages.len();
                    for (_, w, c, mar, it, ci, consumed) in &mut parts {
                        let cell_has_page = c.paragraphs.iter().any(|p| {
                            p.runs
                                .iter()
                                .any(|r| r.format.field == Some(PageField::Page))
                        });
                        if !cell_has_page {
                            continue;
                        }
                        let mut content = vec![];
                        for (pi, p) in c.paragraphs.iter().enumerate() {
                            let rows =
                                self.flow(p, (*w - mar[1] - mar[3]).max(1.), [0.; 2], usize::MAX)?;
                            let graphics = p.format.graphics.as_deref().unwrap_or(&[]);
                            if rows.is_empty() && !graphics.is_empty() {
                                let inline_h: f32 = graphics
                                    .iter()
                                    .filter(|g| matches!(g.placement, GraphicPlacement::Inline))
                                    .map(|g| g.height.max(1.))
                                    .sum();
                                content.push((None, *ci, pi, graphics, inline_h));
                            } else {
                                let last_idx = rows.len().saturating_sub(1);
                                for (idx, r) in rows.into_iter().enumerate() {
                                    let attached = if idx == last_idx { graphics } else { &[] };
                                    let inline_h: f32 = attached
                                        .iter()
                                        .filter(|g| matches!(g.placement, GraphicPlacement::Inline))
                                        .map(|g| g.height.max(1.))
                                        .sum();
                                    content.push((Some(r), *ci, pi, attached, inline_h));
                                }
                            }
                        }
                        let mut next_it = content.into_iter().peekable();
                        for _ in 0..*consumed {
                            next_it.next();
                        }
                        *it = next_it;
                    }
                }
                for part in &mut parts {
                    if let Some((Some(row), _, _, _, _)) = part.4.peek() {
                        self.reserve_notes(row)?
                    }
                }
                let y = self.y;
                for (x, w, c, mar, it, _, consumed) in &mut parts {
                    let (x, w) = (*x, *w);
                    let entry = it.next();
                    if entry.is_some() {
                        *consumed += 1;
                    }
                    let last = it.peek().is_none();
                    let page = self.page();
                    if let Some(fill) = c.fill {
                        page.items.push(Item::Rect(Rect { x, y, w, h }, fill))
                    }
                    for (i, enabled, a, b) in [
                        (0, first_visual && !c.continuation, [x, y], [x + w, y]),
                        (1, true, [x + w, y], [x + w, y + h]),
                        (2, last && !c.continues, [x, y + h], [x + w, y + h]),
                        (3, true, [x, y], [x, y + h]),
                    ] {
                        if let Some(color) = c.sides[i].filter(|_| enabled) {
                            page.items.push(Item::Line(a, b, color))
                        }
                    }
                    if let Some((row, ci, pi, graphics, _)) = entry {
                        let top = y + if first_visual { mar[0] } else { 0. };
                        let mut gy = top;
                        if let Some(r) = row {
                            let rh = r.h;
                            self.draw(r, x + mar[3], gy)?;
                            self.record(Some((ri, ci, pi, Rect { x, y, w, h })));
                            gy += rh;
                        }
                        for g in graphics {
                            match g.placement {
                                GraphicPlacement::Inline => {
                                    self.draw_graphic(g, x + mar[3], gy, false)?;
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
                                        AnchorRef::Paragraph => x + mar[3] + ax,
                                    };
                                    let anchor_y = match ref_y {
                                        AnchorRef::Page => ay,
                                        AnchorRef::Margin => self.section.margins[0] + ay,
                                        AnchorRef::Paragraph => top + ay,
                                    };
                                    self.draw_graphic(g, gx, anchor_y, behind)?;
                                }
                            }
                        }
                    }
                }
                first_visual = false;
                self.placed = true;
                self.y += h;
                row_used += h;
                if parts.iter_mut().all(|p| p.4.peek().is_none()) {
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
pub fn layout(doc: &Document) -> Result<Vec<Page>> {
    paginate(doc, false).map(|(pages, _)| pages)
}

/// Paginate using the same limits as the viewer, recording source positions for hit tests.
pub fn layout_for_editing(doc: &Document) -> Result<(Vec<Page>, Vec<BodyLine>)> {
    paginate(doc, true)
}

fn paginate(doc: &Document, editing: bool) -> Result<(Vec<Page>, Vec<BodyLine>)> {
    let (pages, sources, saw_numpages) = paginate_once(doc, editing, None)?;
    if !editing && saw_numpages {
        let n1 = pages.len();
        let (pages2, sources2, _) = paginate_once(doc, editing, Some(n1))?;
        if pages2.len() != n1 {
            let n2 = pages2.len();
            let (pages3, sources3, _) = paginate_once(doc, editing, Some(n2))?;
            return Ok((pages3, sources3));
        }
        return Ok((pages2, sources2));
    }
    Ok((pages, sources))
}

fn paginate_once(
    doc: &Document,
    editing: bool,
    total_pages: Option<usize>,
) -> Result<(Vec<Page>, Vec<BodyLine>, bool)> {
    let mut notes = std::collections::HashMap::<String, Vec<&Paragraph>>::new();
    for (i, p) in doc.footnotes.iter().chain(&doc.endnotes).enumerate() {
        let key = p
            .format
            .note
            .as_deref()
            .map_or_else(|| (i + 1).to_string(), str::to_owned);
        notes.entry(key).or_default().push(p);
    }
    let mut pager = Pager {
        sources: editing.then(Vec::new),
        block: None,
        pages: vec![],
        section: &doc.section,
        doc,
        first_page: 0,
        top: 0.,
        y: 0.,
        bottom: 0.,
        left: 0.,
        width: 0.,
        running: Default::default(),
        floating: Default::default(),
        notes,
        budget: 0,
        shaped: 0,
        page_glyphs: 0,
        placed: false,
        pictures: 0,
        picture_area: 0.,
        clipped: false,
        pending: vec![],
        behind: vec![],
        exclusions: vec![],
        last_style: None,
        last_contextual: false,
        last_after: 0.,
        suppress_before: false,
        total_pages,
        saw_numpages: false,
    };
    let mut start = 0;
    let result = (|| -> Result<()> {
        for (end, s) in doc
            .sections
            .iter()
            .map(|(i, s)| (*i, s))
            .chain(std::iter::once((doc.blocks.len(), &doc.section)))
        {
            if start == end && !pager.pages.is_empty() {
                continue;
            }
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
            pager.section = s;
            pager.width = width;
            pager.left = left;
            if s.continuous && !pager.pages.is_empty() {
                pager.bottom = s.height - bottom;
            } else {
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
                pager.block = Some(start + index);
                match block {
                    Block::Paragraph(p) => pager.paragraph(p)?,
                    Block::Break => pager.new_page()?,
                    Block::Table(rows) => pager.table(rows)?,
                }
            }
            pager.block = None;
            start = end;
        }
        for group in std::mem::take(&mut pager.notes).into_values() {
            for note in group {
                pager.paragraph(note)?
            }
        }
        for note in &doc.comments {
            pager.paragraph(note)?
        }
        pager.finish()
    })();
    let truncation = match result {
        // Keep three cases distinct: an incomplete file read (blocks saving),
        // an early layout stop after page N, and a local omission (e.g. a tall
        // header or footnote clipped while every page is still shown).
        Ok(()) if doc.truncated => TruncationKind::IncompleteRead,
        Ok(()) if pager.clipped => TruncationKind::LocalOmission,
        Ok(()) => TruncationKind::None,
        Err(e) if e.ends_with("limit") && !pager.pages.is_empty() => {
            if doc.truncated {
                TruncationKind::IncompleteRead
            } else {
                TruncationKind::LayoutStopped
            }
        }
        Err(e) => return Err(e),
    };
    if let (true, Some(first)) = (truncation != TruncationKind::None, pager.pages.first_mut()) {
        first.truncated = true;
        first.truncation = truncation;
    }
    if let (true, Some(first)) = (doc.undrawn, pager.pages.first_mut()) {
        first.undrawn = true;
    }
    Ok((
        pager.pages,
        pager.sources.unwrap_or_default(),
        pager.saw_numpages,
    ))
}
