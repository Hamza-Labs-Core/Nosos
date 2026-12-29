// SPDX-License-Identifier: MPL-2.0
//! Printing and "Save as PDF": the pages of the editor, drawn as text and
//! shapes in the real colours of the document.
mod destinations;
mod language;
mod numbers;
use crate::{EditorController, EditorWindow};
use maktab_kit::print::{
    compose,
    pdf::{Bookmark, Canvas, Clusters, Glyph, Paint, Stroke},
    session::{Config, Extra, Outcome},
    setup::{Margins, Orientation},
    tiny_skia_path::{Path, PathBuilder},
    Cancel, Error, Info, Pages, Printout, Result, Setup, Source,
};
use nosos_core::{
    Block, BodyLine, Color, Document, DocumentLayout, Item, Page, PathCommand, Rect, TextLine,
    TruncationKind,
};
use nosos_text::ttf_parser::{GlyphId, OutlineBuilder};
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Weak, sync::Arc};

const COMMENTS: &str = "comments";

/// The document as it was when the print window opened.
pub struct Paper {
    document: Document,
    title: String,
}

impl Paper {
    pub fn new(document: Document, title: String) -> Self {
        Self { document, title }
    }
}

impl Source for Paper {
    fn build(&self, setup: &Setup, cancel: &Cancel) -> Result<Printout> {
        crate::document_fonts().map_err(failed)?;
        let mut own = laid_out_anew(&self.document, setup);
        let mut layout = laid_out(own.as_ref().unwrap_or(&self.document), cancel)?;
        // A longer number can move the text, and so the number itself.
        for _ in 0..MOST_ROUNDS {
            let document = own.as_ref().unwrap_or(&self.document);
            let Some(numbered) = numbers::numbered(document, &layout) else {
                break;
            };
            layout = laid_out(&numbered, cancel)?;
            own = Some(numbered);
        }
        let document = own.as_ref().unwrap_or(&self.document);
        tracing::debug!(pages=layout.pages().len(), automatic=?document.hyphenation.automatic,
            numbered=document.section.line_numbers.is_some() || document.sections.iter().any(|(_,s)|s.line_numbers.is_some()),
            "laid out PDF text and margin labels");
        let info = Info {
            title: self.title.clone(),
            language: language::of(document, layout.pages()),
            app: "Nosos".into(),
        };
        let mut drawn = Drawn {
            document,
            layout: &layout,
            targets: destinations::targets(document, &layout, setup)?,
            vectors: RefCell::new(VectorCache {
                remaining: 16_000_000,
                images: Default::default(),
            }),
        };
        let mut printout = compose(&info, &drawn, setup, cancel)?;
        if !drawn.targets.is_empty() && !destinations::resolve(&mut printout.pdf, &drawn.targets) {
            // A changed PDF backend must never leave a placeholder web address.
            // Reuse the vector cache and its remaining budget on the second pass.
            drawn.targets.clear();
            printout = compose(&info, &drawn, setup, cancel)?;
        }
        printout.partial |= document.undrawn || layout.truncation(document) != TruncationKind::None;
        Ok(printout)
    }
}

/// How often the text is laid out again for the numbers in it. They are right
/// after the first time, unless they moved each other to another page.
const MOST_ROUNDS: usize = 3;

fn failed(e: &str) -> Error {
    Error::Document(e.into())
}

/// All pages in the layout of the editor, so that they are those on screen.
fn laid_out(document: &Document, cancel: &Cancel) -> Result<DocumentLayout> {
    let mut layout = DocumentLayout::new(document, true).map_err(failed)?;
    let go_on = || !cancel.is_cancelled();
    if layout.ensure_all_while(document, &go_on).map_err(failed)? {
        Ok(layout)
    } else {
        Err(Error::Cancelled)
    }
}

/// Apply the print choices that can change line and page breaks to a
/// private copy. Reuse the editor snapshot when nothing changes.
fn laid_out_anew(document: &Document, setup: &Setup) -> Option<Document> {
    let margins = setup.margins.points();
    // Setups outside the window (including command-line PDF) have no
    // comments option. Only an explicit off switch hides them.
    let hide_comments = setup.options.get(COMMENTS) == Some(&0);
    if !hide_comments && margins.is_none() && setup.orientation == Orientation::Document {
        return None;
    }
    let mut document = document.clone();
    if hide_comments {
        document.comments.clear();
        let omit_marks = |p: &mut nosos_core::Paragraph| {
            // PDF link destinations use byte offsets in the print copy.
            // A point inside an omitted reference collapses to its start.
            let mut removed = Vec::new();
            let (mut offset, mut total) = (0, 0);
            p.runs.retain(|run| {
                let start = offset;
                offset += run.text.len();
                if run.format.comment_reference {
                    total += run.text.len();
                    removed.push((start, offset, total));
                    false
                } else {
                    true
                }
            });
            if removed.is_empty() {
                return;
            }
            if let Some(anchors) = &mut p.format.anchors {
                for mark in Arc::make_mut(anchors) {
                    let n = removed.partition_point(|&(start, _, _)| start < mark.offset);
                    if n > 0 {
                        let (_, end, bytes) = removed[n - 1];
                        mark.offset = mark.offset.max(end) - bytes;
                    }
                }
            }
        };
        for block in &mut document.blocks {
            match block {
                Block::Paragraph(p) => omit_marks(p),
                Block::Table(rows) => {
                    for cell in rows.iter_mut().flatten() {
                        cell.paragraphs.iter_mut().for_each(omit_marks);
                    }
                }
                Block::Break => {}
            }
        }
        document
            .header
            .iter_mut()
            .chain(&mut document.footer)
            .chain(&mut document.footnotes)
            .chain(&mut document.endnotes)
            .chain(document.running.values_mut().flatten())
            .for_each(omit_marks);
    }
    let sections = document.sections.iter_mut().map(|(_, section)| section);
    for section in sections.chain([&mut document.section]) {
        (section.width, section.height) = setup.orientation.apply((section.width, section.height));
        if let Some(points) = margins {
            section.margins = points;
        }
        if setup.margins == Margins::None {
            section.header_distance = 0.;
            section.footer_distance = 0.;
        }
    }
    Some(document)
}

fn mostly_arabic(pages: &[Page]) -> bool {
    let (mut arabic, mut others) = (0usize, 0usize);
    for c in pages.iter().take(20).flat_map(|p| p.text.chars()) {
        if matches!(c, '\u{620}'..='\u{6ff}') {
            arabic += 1
        } else if c.is_alphabetic() {
            others += 1
        }
    }
    arabic > others
}

type VectorKey = (*const u8, (u32, u32));
struct VectorCache {
    remaining: u64,
    images: std::collections::HashMap<VectorKey, Option<Arc<[u8]>>>,
}
struct Drawn<'a> {
    vectors: RefCell<VectorCache>,
    document: &'a Document,
    layout: &'a DocumentLayout,
    targets: destinations::Targets,
}

impl Pages for Drawn<'_> {
    fn count(&self) -> usize {
        self.layout.pages().len()
    }
    fn size(&self, page: usize) -> (f32, f32) {
        self.layout
            .page(page)
            .map_or((1., 1.), |p| (p.width, p.height))
    }
    fn draw(&self, page: usize, canvas: &mut Canvas<'_>, cancel: &Cancel) -> Result<()> {
        match self.layout.page(page) {
            Some(page) => draw(
                page,
                canvas,
                cancel,
                &self.targets,
                &mut self.vectors.borrow_mut(),
            ),
            None => Ok(()),
        }
    }
    /// The headings, as in the outline beside the editor.
    fn bookmarks(&self) -> Vec<Bookmark> {
        let mut out = vec![];
        let mut last = None;
        for page in 0..self.count() {
            for BodyLine {
                line, block, cell, ..
            } in self.layout.page_lines(page)
            {
                if cell.is_some() || last == Some(*block) {
                    continue;
                }
                last = Some(*block);
                let Some(Block::Paragraph(p)) = self.document.blocks.get(*block) else {
                    continue;
                };
                let title: String = p.runs.iter().map(|r| r.text.as_str()).collect();
                let title = title.replace('\u{fffc}', "");
                if !(1..=9).contains(&p.format.heading) || title.trim().is_empty() {
                    continue;
                }
                let line = self.layout.page(page).and_then(|p| p.lines.get(*line));
                out.push(Bookmark {
                    title: title.trim().into(),
                    level: p.format.heading,
                    page,
                    top: line.map_or(0., |l| l.bounds.y),
                });
            }
        }
        out
    }
}

/// Finds the line and so the letters of each piece of text. The layout gives
/// the pieces of a line in the order they have in it, line after line.
struct Letters<'a> {
    lines: &'a [TextLine],
    line: usize,
    glyph: usize,
    clusters: Clusters,
    /// The line `clusters` is of.
    known: Option<usize>,
}

impl<'a> Letters<'a> {
    fn of(&mut self, origin: [f32; 2], piece: &[nosos_text::Glyph]) -> Option<&'a TextLine> {
        let (mut line, mut glyph) = (self.line, self.glyph);
        // A piece without a line would search all of a long page each time.
        for _ in 0..64 {
            let row = self.lines.get(line)?;
            if row.bounds.x == origin[0] {
                let rest = row.line.glyphs.get(glyph..).unwrap_or_default();
                if let Some(at) = rest
                    .windows(piece.len().max(1))
                    .position(|w| w[0] == piece[0] && w == piece)
                {
                    (self.line, self.glyph) = (line, glyph + at + piece.len());
                    if self.known != Some(line) {
                        self.known = Some(line);
                        let end = row.line.range.end;
                        self.clusters = Clusters::new(
                            row.line.glyphs.iter().map(|g| place(row, g.byte)),
                            place(row, end),
                        );
                    }
                    return Some(row);
                }
            }
            (line, glyph) = (line + 1, 0);
        }
        None
    }
}

/// Where a letter of a line is in the text of the page.
fn place(row: &TextLine, byte: usize) -> usize {
    row.start + byte.saturating_sub(row.line.range.start)
}

fn solid([r, g, b]: Color) -> Paint {
    Paint::Solid([r, g, b, 255])
}

fn draw(
    page: &Page,
    canvas: &mut Canvas<'_>,
    cancel: &Cancel,
    targets: &destinations::Targets,
    cache: &mut VectorCache,
) -> Result<()> {
    let mut letters = Letters {
        lines: &page.lines,
        line: 0,
        glyph: 0,
        clusters: Clusters::default(),
        known: None,
    };
    let rule = Stroke::new(0.7);
    let VectorCache {
        remaining,
        images: vectors,
    } = cache;
    for (index, item) in page.items.iter().enumerate() {
        if index.is_multiple_of(256) {
            cancel.check()?;
        }
        match item {
            Item::Glyphs {
                turn,
                origin,
                glyphs,
                color,
            } if !glyphs.is_empty() => {
                use nosos_core::table::Turn;
                let [x, y] = *origin;
                match turn {
                    Turn::Down => canvas.push_transform([0., 1., -1., 0., x + y, y - x]),
                    Turn::Up => canvas.push_transform([0., -1., 1., 0., x - y, y + x]),
                    Turn::Horizontal => {}
                }
                // Copies have no line and must not consume a matching body run.
                let row = if page.repeated_item(index) {
                    None
                } else {
                    letters.of(*origin, glyphs)
                };
                let pieces =
                    glyphs.chunk_by(|a, b| a.slant == b.slant && a.width_factor == b.width_factor);
                for piece in pieces {
                    let factor = piece[0].width_factor;
                    let drawn: Vec<Glyph> = piece
                        .iter()
                        .filter_map(|g| {
                            Some(Glyph {
                                face: g.font.try_face()?,
                                id: g.id,
                                // Superscript, small capitals and the like.
                                size: g.size * g.fit,
                                x: origin[0] + g.x / factor,
                                y: origin[1] + g.y,
                                advance: g.advance / factor,
                                start: row.map_or(usize::MAX, |row| place(row, g.byte)),
                            })
                        })
                        .collect();
                    let slant = piece[0].slant;
                    if slant {
                        // Leaned over about the baseline.
                        let lean = nosos_text::SLANT;
                        canvas.push_transform([1., 0., -lean, 1., lean * origin[1], 0.]);
                    }
                    if factor != 1. {
                        canvas.push_transform([factor, 0., 0., 1., origin[0] * (1. - factor), 0.]);
                    }
                    canvas.text(&page.text, &drawn, &letters.clusters, &solid(*color));
                    for g in piece.iter().filter(|g| g.font.heavy()) {
                        let size = g.size * g.fit;
                        if let Some(path) =
                            letter(g, [origin[0] + g.x / factor, origin[1] + g.y], size)
                        {
                            // As on screen: a line along the edge, for bold
                            // letters of a font without them.
                            canvas.stroke(&path, &solid(*color), &Stroke::new(size / 28.))
                        }
                    }
                    if factor != 1. {
                        canvas.pop();
                    }
                    if slant {
                        canvas.pop();
                    }
                }
                if *turn != Turn::Horizontal {
                    canvas.pop();
                }
            }
            Item::Glyphs { .. } => {}
            Item::Leader(gap, baseline, leader, color) => {
                let (length, step, at) = match leader {
                    nosos_text::TabLeader::Solid => {
                        let start = gap.start + 1.;
                        let end = gap.end;
                        if end > start {
                            canvas.line(
                                (start, *baseline),
                                (end, *baseline),
                                &solid(*color),
                                &rule,
                            );
                        }
                        continue;
                    }
                    nosos_text::TabLeader::Dot => (0.9, 3.4, baseline - 0.6),
                    nosos_text::TabLeader::Hyphen => (2.9, 4., baseline - 3.),
                };
                let start = gap.start.max(0.) + 1.;
                let end = gap.end.min(page.width);
                // As on screen: one or two marks alone read as punctuation.
                let marks = ((end - start - length) / step).floor() + 1.;
                if marks >= 3. {
                    let dashes = Stroke {
                        dash: vec![length, step - length],
                        ..Stroke::new(0.7)
                    };
                    let stop = start + (marks - 1.) * step + length;
                    canvas.line((start, at), (stop, at), &solid(*color), &dashes);
                }
            }
            Item::Line(a, b, color) | Item::TextLine(a, b, color) => {
                canvas.line((a[0], a[1]), (b[0], b[1]), &solid(*color), &rule)
            }
            Item::Highlight(r, color) | Item::Rect(r, color) => {
                canvas.fill_rect(r.x, r.y, r.w, r.h, &solid(*color))
            }
            Item::Drawing(..) => {}
            Item::Adjusted(r, data, fx) => {
                if let Ok((b, image)) = nosos_render::adjusted(data, fx, *r, 4., remaining) {
                    let size = (image.width(), image.height());
                    canvas.pixels(
                        &Arc::<[u8]>::from(image.take()),
                        size,
                        true,
                        b.x,
                        b.y,
                        b.w,
                        b.h,
                    );
                } else {
                    outline(canvas, *r)
                }
            }
            Item::Image(r, Some(data))
                if {
                    // Render at 288 dpi, independent of screen zoom.
                    if let Some(size) = nosos_render::vector_size(data, r.w * 4., r.h * 4.) {
                        let key = (data.as_ptr(), size);
                        let pixels = vectors.entry(key).or_insert_with(|| {
                            nosos_render::vector_picture(data, size, remaining)
                                .ok()
                                .map(|p| Arc::<[u8]>::from(p.take()))
                        });
                        pixels
                            .as_ref()
                            .is_some_and(|p| canvas.pixels(p, size, true, r.x, r.y, r.w, r.h))
                    } else if nosos_render::orientation(data).is_some() {
                        nosos_render::adjusted(data, &Default::default(), *r, 4., remaining)
                            .is_ok_and(|(_, image)| {
                                let size = (image.width(), image.height());
                                canvas.pixels(
                                    &Arc::<[u8]>::from(image.take()),
                                    size,
                                    true,
                                    r.x,
                                    r.y,
                                    r.w,
                                    r.h,
                                )
                            })
                    } else {
                        canvas.picture(data, r.x, r.y, r.w, r.h)
                    }
                } => {}
            Item::Image(r, _) => {
                canvas.fill_rect(r.x, r.y, r.w, r.h, &solid([220, 224, 230]));
                let (cross, thin) = (solid([140, 150, 160]), Stroke::new(1.));
                canvas.line((r.x, r.y), (r.x + r.w, r.y + r.h), &cross, &thin);
                canvas.line((r.x + r.w, r.y), (r.x, r.y + r.h), &cross, &thin);
            }
            Item::Placeholder(r) => {
                canvas.fill_rect(r.x, r.y, r.w, r.h, &solid([242, 244, 247]));
                outline(canvas, *r);
            }
            Item::Link(r, url) => {
                if let Some(target) = targets.get(url.as_ref()) {
                    canvas.link(r.x, r.y, r.w, r.h, &target.marker)
                } else if let Some(url) = crate::desktop::address(url) {
                    canvas.link(r.x, r.y, r.w, r.h, &url)
                }
            }
            Item::Path {
                commands,
                fill,
                stroke,
            } => {
                let mut path = PathBuilder::new();
                for command in commands {
                    match *command {
                        PathCommand::MoveTo([x, y]) => path.move_to(x, y),
                        PathCommand::LineTo([x, y]) => path.line_to(x, y),
                        PathCommand::CubicTo([a, b], [c, d], [x, y]) => {
                            path.cubic_to(a, b, c, d, x, y)
                        }
                        PathCommand::Close => path.close(),
                    }
                }
                let Some(path) = path.finish() else { continue };
                if let Some(color) = fill {
                    canvas.fill(&path, &solid(*color), false)
                }
                if let Some(s) = stroke {
                    let stroke = Stroke {
                        dash: s.dash.clone(),
                        ..Stroke::new(s.width)
                    };
                    canvas.stroke(&path, &solid(s.color), &stroke)
                }
            }
        }
    }
    Ok(())
}

/// The shape of a letter in its place on the page.
fn letter(g: &nosos_text::Glyph, at: [f32; 2], size: f32) -> Option<Path> {
    struct Shape {
        path: PathBuilder,
        at: [f32; 2],
        scale: f32,
    }
    impl Shape {
        fn to(&self, x: f32, y: f32) -> (f32, f32) {
            (self.at[0] + x * self.scale, self.at[1] - y * self.scale)
        }
    }
    impl OutlineBuilder for Shape {
        fn move_to(&mut self, x: f32, y: f32) {
            let (x, y) = self.to(x, y);
            self.path.move_to(x, y)
        }
        fn line_to(&mut self, x: f32, y: f32) {
            let (x, y) = self.to(x, y);
            self.path.line_to(x, y)
        }
        fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
            let ((a, b), (x, y)) = (self.to(a, b), self.to(x, y));
            self.path.quad_to(a, b, x, y)
        }
        fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
            let ((a, b), (c, d), (x, y)) = (self.to(a, b), self.to(c, d), self.to(x, y));
            self.path.cubic_to(a, b, c, d, x, y)
        }
        fn close(&mut self) {
            self.path.close()
        }
    }
    let face = g.font.try_face()?;
    let mut shape = Shape {
        path: PathBuilder::new(),
        at,
        scale: size / f32::from(face.units_per_em()),
    };
    face.outline_glyph(GlyphId(g.id), &mut shape)?;
    shape.path.finish()
}

fn outline(canvas: &mut Canvas<'_>, r: Rect) {
    let mut path = PathBuilder::new();
    path.move_to(r.x, r.y);
    path.line_to(r.x + r.w, r.y);
    path.line_to(r.x + r.w, r.y + r.h);
    path.line_to(r.x, r.y + r.h);
    path.close();
    if let Some(path) = path.finish() {
        canvas.stroke(&path, &solid([196, 203, 212]), &Stroke::new(0.75))
    }
}

/// The document as a PDF, for the command line.
pub fn to_pdf(document: Document, title: &str) -> Result<Printout> {
    Paper::new(document, title.into()).build(&Setup::default(), &Cancel::default())
}

/// Opens the print window over the document.
pub(crate) fn open(ui: &EditorWindow, editor: Weak<RefCell<EditorController>>) {
    let Some(shared) = editor.upgrade() else {
        return;
    };
    let arabic = ui.get_ui_rtl();
    let (paper, title, suggested, desktop) = {
        let this = shared.borrow();
        let title = this.title(arabic);
        let paper = Paper::new(this.session().document().clone(), title.clone());
        (paper, title, this.pdf_path(arabic), this.desktop())
    };
    let hooks = crate::print_window::Hooks {
        suggest: Box::new(move |_| suggested.clone()),
        closed: Box::new(move |ui, outcome| {
            if let Some(shared) = editor.upgrade() {
                if let Ok(mut this) = shared.try_borrow_mut() {
                    this.printed(ui, &outcome)
                }
            }
            ui.invoke_focus_editor();
        }),
        printers: (desktop.printers)(),
    };
    let mut config = Config::new(arabic, title);
    if !paper.document.comments.is_empty() {
        config.extras.push(Extra {
            id: COMMENTS,
            label: ("Print comments", "طباعة التعليقات"),
            choices: Vec::new(),
        });
        config.setup.options.insert(COMMENTS, 1);
    }
    crate::print_window::open(ui, config, Arc::new(paper), hooks);
}

/// A job is on its way to the printer or a PDF to its file, or the user is
/// choosing that file. The window must stay until it is done.
pub(crate) fn busy(ui: &EditorWindow) -> bool {
    let state = ui.global::<crate::PrintState>();
    state.get_open() && (state.get_printing() || state.get_saving() || maktab_kit::files::asking())
}

/// Closes the print window, so that a question does not come up under it.
pub(crate) fn dismiss(ui: &EditorWindow) {
    let state = ui.global::<crate::PrintState>();
    if state.get_open() && !busy(ui) {
        state.invoke_close();
    }
}

/// What to tell when the print window closed.
pub(crate) fn told(outcome: &Outcome, arabic: bool) -> Option<String> {
    let name = |path: &std::path::Path| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    Some(match (outcome, arabic) {
        (Outcome::None, _) => return None,
        (Outcome::Printed, false) => "Sent to the printer.".into(),
        (Outcome::Printed, true) => "أُرسل المستند إلى الطابعة.".into(),
        (Outcome::Stopped, false) => {
            "Printing stopped. Some pages may already have been printed.".into()
        }
        (Outcome::Stopped, true) => "توقفت الطباعة. ربما طُبعت بعض الصفحات.".into(),
        (Outcome::Saved(path), false) => format!("Saved as {}", name(path)),
        (Outcome::Saved(path), true) => format!("حُفظ باسم \u{2068}{}\u{2069}", name(path)),
    })
}

#[cfg(test)]
mod review_print_tests {
    use super::*;
    use nosos_core::{
        edit::{DocPos, DocRange, EditSession},
        write::{write_docx, write_odt},
    };

    #[test]
    fn hiding_a_thread_keeps_the_bookmark_at_the_same_word() {
        let mut original = EditSession::new_blank(false);
        original
            .insert_text(DocPos::default(), "abc هنا", None, false)
            .unwrap();
        let point = Some(((0, None), 4));
        original.set_bookmark("Destination", point).unwrap();
        for write in [write_docx, write_odt] {
            let mut edit = EditSession::open(&write(original.document()).unwrap()).unwrap();
            let range = DocRange::collapsed(DocPos::new(0, 1));
            edit.comment(range, 0, "add", "Note").unwrap();
            edit.comment(range, 0, "reply", "Reply").unwrap();
            let doc = edit.document();
            assert_eq!(doc.comments.len(), 2);
            let before = doc.bookmark_positions()["destination"];
            assert!(before.1 > 4);
            let mut setup = Setup::default();
            setup.options.insert(COMMENTS, 0);
            let clean = laid_out_anew(doc, &setup).unwrap();
            assert!(clean.comments.is_empty());
            assert_eq!(
                clean.bookmark_positions().get("destination").copied(),
                point
            );
            assert_eq!(
                EditSession::from_document(clean)
                    .paragraph_text(0)
                    .as_deref(),
                Some("abc هنا")
            );
            setup.options.insert(COMMENTS, 1);
            let printed = laid_out_anew(doc, &setup);
            let printed = printed.as_ref().unwrap_or(doc);
            assert_eq!(printed.comments.len(), 2);
            assert_eq!(printed.bookmark_positions()["destination"], before);
        }
    }
}
