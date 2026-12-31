// SPDX-License-Identifier: MPL-2.0
//! A copy of a document as a new file.
//!
//! Saving into the file a document came from refuses an edit it cannot write
//! there exactly. The work must not depend on that: a copy is written from
//! what is on screen, without the parts of the file that only the file has,
//! and it says what is missing.
use crate::{
    patch::pages::{Base, Story},
    write::write_docx,
    Block, Change, Document, Format, Paragraph, Result, Run, Section,
};
use std::{
    collections::{BTreeMap, HashMap},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::Arc,
};

/// What a copy does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Lost {
    /// Headers and footers.
    Headers,
    /// Notes and comments are no longer beside their text: they are at the end.
    Notes,
    /// Tracked changes: those made are part of the text.
    Changes,
    /// Drawings and pictures that could not be written, or where they stood.
    Drawings,
    /// Macros.
    Macros,
    /// The styles and the form fields of the file. The text looks the same.
    Styles,
    /// All formatting: the copy is of the text alone.
    Formatting,
}
impl Lost {
    const ALL: [(Self, &'static str); 7] = [
        (Self::Headers, "headers"),
        (Self::Notes, "notes"),
        (Self::Changes, "changes"),
        (Self::Drawings, "drawings"),
        (Self::Macros, "macros"),
        (Self::Styles, "styles"),
        (Self::Formatting, "formatting"),
    ];
    /// A word for a file that remembers it.
    pub fn name(self) -> &'static str {
        let own = Self::ALL.iter().find(|(lost, _)| *lost == self);
        own.map_or("", |(_, name)| name)
    }
    pub fn from_name(name: &str) -> Option<Self> {
        let own = Self::ALL.iter().find(|(_, own)| *own == name);
        own.map(|(lost, _)| *lost)
    }
}

/// A new DOCX file, and what it does not have of the document.
#[derive(Clone, Debug)]
pub struct PlainCopy {
    pub bytes: Vec<u8>,
    pub lost: Vec<Lost>,
}

/// Write `doc` as a new file that owes nothing to the one it came from. A
/// part that cannot be written is left out rather than all of the text.
pub fn plain_copy(doc: &Document) -> Result<PlainCopy> {
    if doc.incomplete() {
        return Err("refusing to serialize truncated document");
    }
    let mut reason = "the saved file would not read back as the edited document";
    for attempt in [with_headers, without_headers, text_only] {
        // Each of them does less than the one before. One that fails, in
        // whatever way, makes room for the next.
        let written = catch_unwind(AssertUnwindSafe(|| {
            let (copy, lost) = attempt(doc);
            let bytes = write_docx(&copy)?;
            let read = crate::parse(&bytes)?;
            Ok::<_, &'static str>((letters(&read) == letters(&copy)).then_some((bytes, lost)))
        }));
        match written {
            Ok(Ok(Some((bytes, mut lost)))) => {
                lost.sort_unstable();
                lost.dedup();
                return Ok(PlainCopy { bytes, lost });
            }
            Ok(Err(error)) => reason = error,
            Ok(Ok(None)) | Err(_) => (),
        }
    }
    Err(reason)
}

fn paragraphs(blocks: &[Block]) -> impl Iterator<Item = &Paragraph> {
    blocks.iter().flat_map(|block| match block {
        Block::Paragraph(p) => vec![&**p],
        Block::Table(rows) => rows
            .iter()
            .flatten()
            .flat_map(|cell| &cell.paragraphs)
            .collect(),
        Block::Break => vec![],
    })
}
/// The text of the body, without what a writer may set another way.
fn letters(doc: &Document) -> String {
    paragraphs(&doc.blocks)
        .flat_map(|p| &p.runs)
        .filter(|r| !r.format.generated_marker)
        .flat_map(|r| r.text.chars())
        .filter(|c| !c.is_whitespace() && !c.is_control() && *c != '\u{fffc}')
        .collect()
}

/// What only the file knows about some text.
fn detached(format: &mut Format, lost: &mut Vec<Lost>) {
    if format.change.is_some() {
        lost.push(Lost::Changes);
        format.change = None
    }
    if format.graphics.take().is_some() {
        lost.push(Lost::Drawings)
    }
    format.revision_info = None;
    format.format_revision = None;
    format.original_style = None;
    format.mark_revision = None;
    format.commented = None;
    format.undrawn = false;
    format.change_author = None;
    format.note = None;
    format.theme = None;
    (format.source, format.run, format.object, format.control) = (0, 0, 0, 0);
    format.simple_field = 0;
    format.complex_field = 0;
    format.control_lines = false;
    format.control_fixed = false;
    format.control_locked = false;
    format.control_in_link = false;
    format.stands_in = false
}
fn clean(p: &mut Paragraph, names: &mut HashMap<u32, Vec<Arc<str>>>, lost: &mut Vec<Lost>) {
    if let Some(own) = names
        .remove(&p.format.source)
        .filter(|_| p.format.source > 0)
    {
        let old = p.format.bookmarks.iter().flat_map(|b| b.iter().cloned());
        p.format.bookmarks = Some(old.chain(own).collect())
    }
    detached(&mut p.format, lost);
    p.runs.retain_mut(|r| {
        let change = r.format.change.clone();
        if matches!(change, Some(Change::Deletion | Change::Comment)) {
            lost.push(if change == Some(Change::Comment) {
                Lost::Notes
            } else {
                Lost::Changes
            });
            return false;
        }
        detached(&mut r.format, lost);
        let Some(picture) = &mut r.picture else {
            return true;
        };
        let known = picture.data.as_ref();
        if !known.is_some_and(|d| crate::drawing::kind(d).is_some()) {
            lost.push(Lost::Drawings);
            r.picture = None;
            r.text = r.text.replace('\u{fffc}', "");
            return !r.text.is_empty();
        }
        if picture.locked
            || picture.anchor.is_some() && picture.side.is_none() && picture.floating.is_none()
        {
            // It goes in the line of text it belongs to.
            lost.push(Lost::Drawings);
            picture.anchor = None;
            picture.floating = None;
            picture.locked = false
        }
        true
    })
}

/// A page number is written as a field when it is an object of its own, in one
/// run. `count` is how many there are.
fn whole_fields(p: &mut Paragraph, count: &mut u32) {
    let mut runs: Vec<Run> = Vec::with_capacity(p.runs.len());
    for mut run in std::mem::take(&mut p.runs) {
        if run.format.field.is_some() {
            let last = runs.last_mut();
            if let Some(last) = last.filter(|last| {
                run.format.field_continuation && last.format.field == run.format.field
            }) {
                last.text.push_str(&run.text);
                continue;
            }
            *count += 1;
            run.format.object = *count;
            run.format.field_continuation = false
        }
        runs.push(run)
    }
    p.runs = runs
}

/// The document as one that was never in a file, without its headers.
fn alone(doc: &Document) -> (Document, Vec<Lost>) {
    let mut lost = vec![];
    let mut out = doc.clone();
    if doc.origin.is_some() {
        lost.push(Lost::Styles)
    }
    if doc.has_macros() {
        lost.push(Lost::Macros)
    }
    if doc.undrawn {
        lost.push(Lost::Drawings)
    }
    if doc.has_revisions {
        lost.push(Lost::Changes)
    }
    out.origin = None;
    out.has_revisions = false;
    out.unsupported_revisions = false;
    out.deleted_breaks = 0;
    out.note_citations.clear();
    out.unserializable_notes = false;
    out.undrawn = false;
    out.unpreserved_undrawn = false;
    out.preserved_objects.clear();
    out.undrawn_kinds.clear();
    out.undrawn_counts.clear();
    out.external.clear();
    let mut names: HashMap<u32, Vec<Arc<str>>> = HashMap::new();
    for (name, source) in std::mem::take(&mut out.bookmarks) {
        if doc.inline_names.contains(&name.to_lowercase()) {
            continue;
        }
        names.entry(source).or_default().push(name)
    }
    for block in &mut out.blocks {
        match block {
            Block::Paragraph(p) => clean(p, &mut names, &mut lost),
            Block::Table(rows) => rows
                .iter_mut()
                .flatten()
                .flat_map(|cell| &mut cell.paragraphs)
                .for_each(|p| clean(p, &mut names, &mut lost)),
            Block::Break => (),
        }
    }
    let notes: Vec<Paragraph> = [&mut out.footnotes, &mut out.endnotes, &mut out.comments]
        .into_iter()
        .flat_map(std::mem::take)
        .collect();
    if !notes.is_empty() {
        lost.push(Lost::Notes);
        out.blocks.push(Block::Break);
        for mut p in notes {
            clean(&mut p, &mut names, &mut lost);
            out.blocks.push(Block::Paragraph(Box::new(p)))
        }
    }
    let end = out.blocks.len();
    for (at, section) in &mut out.sections {
        *at = (*at).min(end);
        section.added = true
    }
    (out, lost)
}
fn sections(doc: &mut Document) -> impl Iterator<Item = &mut Section> {
    let ends = doc.sections.iter_mut().map(|(_, s)| s);
    ends.chain([&mut doc.section])
}

fn with_headers(doc: &Document) -> (Document, Vec<Lost>) {
    let (mut out, mut lost) = alone(doc);
    let mut running = std::mem::take(&mut out.running);
    out.stories.clear();
    // OpenDocument files have one header for all pages.
    for (i, own) in [&mut out.header, &mut out.footer].into_iter().enumerate() {
        let own = std::mem::take(own);
        if own.is_empty() {
            continue;
        }
        let name = ["the header", "the footer"][i];
        running.insert(name.into(), own);
        for s in out
            .sections
            .iter_mut()
            .map(|(_, s)| s)
            .chain([&mut out.section])
        {
            let places = if i == 0 {
                &mut s.headers
            } else {
                &mut s.footers
            };
            places[0].get_or_insert_with(|| name.into());
        }
    }
    let mut names: BTreeMap<(bool, String), String> = BTreeMap::new();
    let mut stories = vec![];
    for section in sections(&mut out) {
        let rtl = section.rtl == Some(true);
        let headers = section.headers.iter_mut().map(|part| (true, part));
        let footers = section.footers.iter_mut().map(|part| (false, part));
        for (header, part) in headers.chain(footers) {
            let Some(old) = part.take() else { continue };
            let Some(text) = running.get(&old) else {
                continue;
            };
            let kind = if header { "header" } else { "footer" };
            let count = names.len() + 1;
            let name = names.entry((header, old)).or_insert_with(|| {
                let name = format!("word/{kind}{count}.xml");
                stories.push((name.clone(), text.clone(), rtl));
                name
            });
            *part = Some(name.clone())
        }
    }
    for (name, mut text, rtl) in stories {
        let mut fields = 0;
        for p in &mut text {
            clean(p, &mut HashMap::new(), &mut lost);
            whole_fields(p, &mut fields)
        }
        let story = Story {
            base: Base::Blank { rtl },
            doc: Document {
                blocks: text
                    .iter()
                    .map(|p| Block::Paragraph(Box::new(p.clone())))
                    .collect(),
                directed_runs: true,
                lists: doc.lists.clone(),
                ..Document::default()
            },
        };
        out.running.insert(name.clone(), text);
        out.stories.insert(name, Arc::new(story));
    }
    (out, lost)
}

fn without_headers(doc: &Document) -> (Document, Vec<Lost>) {
    let (mut out, mut lost) = alone(doc);
    let had = !out.running.is_empty() || !out.header.is_empty() || !out.footer.is_empty();
    if had {
        lost.push(Lost::Headers)
    }
    out.running.clear();
    out.stories.clear();
    out.header.clear();
    out.footer.clear();
    for section in sections(&mut out) {
        (section.first, section.even) = (false, false);
        (section.headers, section.footers) = Default::default();
        (section.header_distance, section.footer_distance) = (36., 36.)
    }
    (out, lost)
}

fn text_only(doc: &Document) -> (Document, Vec<Lost>) {
    let (whole, mut lost) = without_headers(doc);
    lost.push(Lost::Formatting);
    let blocks = whole.blocks.iter().flat_map(|block| match block {
        Block::Break => vec![Block::Break],
        block => paragraphs(std::slice::from_ref(block))
            .map(|p| {
                let text: String = p.runs.iter().map(|r| r.text.as_str()).collect();
                Block::Paragraph(Box::new(Paragraph {
                    format: Format {
                        heading: p.format.heading,
                        keep: p.format.keep,
                        bidi: p.format.bidi,
                        ..Format::default()
                    },
                    runs: vec![Run {
                        text: text.replace('\u{fffc}', ""),
                        format: Format {
                            rtl: p.format.bidi == Some(true),
                            ..Format::default()
                        },
                        picture: None,
                    }],
                }))
            })
            .collect(),
    });
    let copy = Document {
        blocks: blocks.collect(),
        directed_runs: true,
        ..Document::default()
    };
    (copy, lost)
}
