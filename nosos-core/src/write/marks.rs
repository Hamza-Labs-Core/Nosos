// SPDX-License-Identifier: MPL-2.0
//! Tracked changes, comments and notes of a document that is written into a new
//! file. A file that can be patched keeps its own, and does not come here.
use super::*;
use crate::review::{Info, Kind};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

type Id = Arc<str>;
/// A part beside the main one: its name, its XML and the links in it.
pub(super) type Story = (String, String, Vec<(String, String)>);

const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
/// What the reader paints the words of a comment with.
const COMMENT: Color = [255, 246, 187];

fn changed(f: &Format) -> bool {
    matches!(f.change, Some(Change::Insertion | Change::Deletion))
}
/// The change of a run that adds or deletes it.
pub(super) fn change(f: &Format) -> Option<(&Change, &Arc<Info>)> {
    f.change
        .as_ref()
        .filter(|_| changed(f))
        .zip(f.revision_info.as_ref())
}
fn running(doc: &Document) -> impl Iterator<Item = &Paragraph> {
    doc.header
        .iter()
        .chain(&doc.footer)
        .chain(doc.running.values().flatten())
}
/// The paragraphs of the text. Cells that others are merged over are in a Word
/// file, and are not in OpenDocument text.
pub(super) fn paragraphs(doc: &Document, merged: bool) -> impl Iterator<Item = &Paragraph> {
    doc.blocks.iter().flat_map(move |block| {
        let (own, cells) = match block {
            Block::Paragraph(p) => (Some(&**p), None),
            Block::Table(rows) => (None, Some(rows)),
            Block::Break => (None, None),
        };
        let cells = cells
            .into_iter()
            .flatten()
            .flatten()
            .filter(move |cell| merged || !cell.continuation)
            .flat_map(|cell| &cell.paragraphs);
        own.into_iter().chain(cells)
    })
}
fn reference(f: &Format) -> Option<&Id> {
    f.commented.as_ref()?.reference.as_ref()
}
fn comment_ids(doc: &Document) -> Vec<Id> {
    let mut seen = HashSet::new();
    doc.comments
        .iter()
        .filter_map(|p| reference(&p.format))
        .filter(|id| seen.insert((*id).clone()))
        .cloned()
        .collect()
}

/// Whether every tracked change can be written.
pub(super) fn check(doc: &Document) -> Result<()> {
    // Text that was moved is two changes that belong together. A new file would
    // have them apart.
    let moved = |info: &Option<Arc<Info>>| {
        let kind = info.as_ref().map(|info| info.kind);
        matches!(kind, Some(Kind::From | Kind::To))
    };
    let unknown = |f: &Format| {
        changed(f) && f.revision_info.is_none()
            || moved(&f.revision_info)
            || moved(&f.mark_revision)
    };
    if doc.unsupported_revisions
        || doc.any_paragraph(|p| unknown(&p.format) || p.runs.iter().any(|r| unknown(&r.format)))
        || running(doc).any(|p| p.runs.iter().any(|r| changed(&r.format)))
    {
        return Err(REVISION_SAVE_ERROR);
    }
    Ok(())
}
/// Whether every comment and note is where a new file can have one.
pub(super) fn notes_fit(doc: &Document) -> bool {
    let known: HashSet<Id> = comment_ids(doc).into_iter().collect();
    let marked = |f: &Format| f.comment_reference || f.change == Some(Change::Comment);
    let lost = |f: &Format| marked(f) && !reference(f).is_some_and(|id| known.contains(id));
    let aside = running(doc).chain(&doc.footnotes).chain(&doc.endnotes);
    let notes = doc.footnotes.iter().chain(&doc.endnotes);
    !(doc.unserializable_notes
        || paragraphs(doc, true).any(|p| p.runs.iter().any(|r| lost(&r.format)))
        || aside.flat_map(|p| &p.runs).any(|r| marked(&r.format))
        || doc.comments.iter().any(|p| reference(&p.format).is_none())
        || notes
            .filter(|p| !p.format.numbered_note)
            .any(|p| p.format.note.as_deref().and_then(note_number).is_none()))
}
/// The document with a paragraph again after each deleted end of one, as the
/// writers know such a change.
pub(super) fn parted(doc: &Document) -> Result<Option<Document>> {
    if doc.deleted_breaks == 0 {
        return Ok(None);
    }
    let joined = |r: &Run| r.format.commented.as_ref()?.joined.clone();
    let mut done: Vec<Arc<crate::review::DeletedBreak>> = vec![];
    let mut part = |p: &Paragraph| {
        let mut out = vec![Paragraph {
            format: p.format.clone(),
            runs: vec![],
        }];
        let anchors = p.format.anchors.clone();
        let (mut offset, mut starts) = (0, vec![0]);
        for r in &p.runs {
            // Text that was typed in the middle of a run left it in two.
            let new = joined(r).filter(|j| !done.iter().any(|d| Arc::ptr_eq(d, j)));
            if let Some(join) = new {
                let mut format = (*join.next).clone();
                format.source = p.format.source;
                format.inner = p.format.inner;
                if let Some(before) = out.last_mut() {
                    // What ends the paragraph ends the last of its parts.
                    format.mark_revision = before.format.mark_revision.take();
                    format.break_after = std::mem::take(&mut before.format.break_after);
                    before.format.mark_revision = Some(join.info.clone());
                }
                out.push(Paragraph {
                    format,
                    runs: vec![],
                });
                starts.push(offset);
                done.push(join)
            }
            offset += r.text.len();
            if let Some(last) = out.last_mut() {
                last.runs.push(r.clone())
            }
        }
        if let Some(anchors) = anchors.filter(|_| out.len() > 1) {
            for (i, part) in out.iter_mut().enumerate() {
                let from = starts[i];
                let to = starts.get(i + 1).copied().unwrap_or(usize::MAX);
                let own: Vec<_> = anchors
                    .iter()
                    .filter(|m| {
                        let first = i == 0 || m.offset >= from;
                        first && m.offset < to
                    })
                    .map(|m| {
                        let mut m = m.clone();
                        m.offset -= from;
                        m
                    })
                    .collect();
                part.format.anchors = (!own.is_empty()).then(|| Arc::new(own))
            }
        }
        out
    };
    let mut out = doc.clone();
    out.blocks = vec![];
    for (i, block) in doc.blocks.iter().enumerate() {
        match block {
            Block::Paragraph(p) => {
                let parts = part(p).into_iter().map(Box::new);
                out.blocks.extend(parts.map(Block::Paragraph))
            }
            Block::Table(rows) => {
                let mut rows = rows.clone();
                for cell in rows.iter_mut().flatten() {
                    cell.paragraphs = cell.paragraphs.iter().flat_map(&mut part).collect()
                }
                out.blocks.push(Block::Table(rows))
            }
            Block::Break => out.blocks.push(Block::Break),
        }
        for (new, (end, _)) in out.sections.iter_mut().zip(&doc.sections) {
            if *end == i + 1 {
                new.0 = out.blocks.len()
            }
        }
    }
    // An edit can take the place of a change away. Then nothing says where the
    // paragraph ended.
    if done.len() != doc.deleted_breaks {
        return Err(REVISION_SAVE_ERROR);
    }
    Ok(Some(out))
}
fn note_number(id: &str) -> Option<i32> {
    let number = id.strip_prefix("end:").unwrap_or(id).parse::<i32>().ok()?;
    (number > 0).then_some(number)
}

/// A time as both formats write it, or nothing for one they would not read.
pub(super) fn date(text: &str) -> Option<String> {
    let (time, rest) = (text.get(..19)?, text.get(19..)?);
    chrono::NaiveDateTime::parse_from_str(time, "%Y-%m-%dT%H:%M:%S").ok()?;
    let zone = rest.strip_prefix('.').map_or(rest, |rest| {
        rest.trim_start_matches(|c: char| c.is_ascii_digit())
    });
    let whole = format!("{time}{zone}");
    (zone.is_empty() || chrono::DateTime::parse_from_rfc3339(&whole).is_ok()).then_some(whole)
}
fn attribute(name: &str, value: &str, most: usize) -> String {
    let cut: String = value.chars().take(most).collect();
    let mut out = format!(" {name}=\"");
    escape_xml_attr(&cut, &mut out);
    out.push('"');
    out
}
/// The author and time of something. The schema wants an author, even if none
/// is known, and names of at most 255 letters.
fn signed(author: &str, time: &str) -> String {
    let mut out = attribute("w:author", author, 255);
    if let Some(time) = date(time) {
        out.push_str(&attribute("w:date", &time, 40))
    }
    out
}
fn revision_tag(kind: Kind) -> &'static str {
    match kind {
        Kind::Insertion | Kind::To => "ins",
        _ => "del",
    }
}
/// A change of the look of this text that is not one of its whole paragraph.
pub(super) fn formatting<'f>(paragraph: &Format, f: &'f Format) -> Option<&'f Info> {
    f.format_revision
        .as_deref()
        .filter(|info| info.kind == Kind::Formatting)
        .filter(|_| paragraph.format_revision != f.format_revision)
}

/// The words of a comment, without what the reader added to show them.
pub(super) fn words(doc: &Document, id: &Id) -> Vec<Paragraph> {
    let own = doc
        .comments
        .iter()
        .filter(|p| reference(&p.format) == Some(id));
    own.map(|p| {
        let mut p = p.clone();
        let label = p
            .runs
            .first()
            .is_some_and(|r| r.text.starts_with('[') && r.text.ends_with("] "));
        if doc.directed_runs && label {
            p.runs.remove(0);
        }
        p.format.commented = None;
        for r in &mut p.runs {
            let f = &mut r.format;
            f.commented = None;
            f.highlight = f.highlight.filter(|c| *c != COMMENT);
            f.change = f.revision_info.as_ref().map(|info| {
                if revision_tag(info.kind) == "ins" {
                    Change::Insertion
                } else {
                    Change::Deletion
                }
            });
        }
        p
    })
    .collect()
}

/// Where the marks of the comments go, as the writer passes over the text.
#[derive(Default)]
pub(super) struct Marks {
    /// The bytes of text each comment is on that are not written yet.
    left: HashMap<Id, usize>,
    open: HashSet<Id>,
    placed: HashSet<Id>,
    /// The place of each comment among the others.
    numbers: HashMap<Id, usize>,
    /// Those that have a place in the text of their own.
    anchored: HashSet<Id>,
    /// Answers that have no place in the text. They go with what they answer.
    answers: HashMap<Id, Vec<Id>>,
    /// The notes that are not written by `pages::footnotes`.
    notes: HashSet<Id>,
    cited: HashSet<Id>,
    /// The marks that are not a number.
    citations: std::collections::BTreeMap<Id, (Arc<str>, bool)>,
    /// What the text shows for each note.
    labels: HashMap<Id, String>,
    changes: usize,
    /// The text itself is being written, not a header, a note or a comment.
    pub(super) body: bool,
    /// Goes before the text of the next paragraph.
    pub(super) lead: String,
}
/// The comments that start before a run, that end after it, and one that has
/// only a place there.
#[derive(Default)]
pub(super) struct Edges {
    pub(super) starts: Vec<Id>,
    pub(super) ends: Vec<Id>,
    pub(super) point: Option<Id>,
}

impl Marks {
    pub(super) fn of(doc: &Document, merged: bool) -> Self {
        let ids = comment_ids(doc);
        let mut marks = Self {
            numbers: ids.iter().cloned().zip(0..).collect(),
            notes: doc
                .footnotes
                .iter()
                .chain(&doc.endnotes)
                .filter(|p| !p.format.numbered_note)
                .filter_map(|p| p.format.note.clone())
                .collect(),
            citations: doc.note_citations.clone(),
            ..Self::default()
        };
        for run in paragraphs(doc, merged).flat_map(|p| &p.runs) {
            if let Some(id) = &run.format.note {
                marks.labels.insert(id.clone(), run.text.clone());
            }
        }
        if ids.is_empty() {
            return marks;
        }
        let mut points = HashSet::new();
        for run in paragraphs(doc, merged).flat_map(|p| &p.runs) {
            let Some(on) = &run.format.commented else {
                continue;
            };
            // The writers pass over these without a look at their comments.
            if passed(&run.format, merged) {
                continue;
            }
            points.extend(on.reference.clone());
            for id in on.ids.iter().filter(|_| !run.text.is_empty()) {
                if marks.numbers.contains_key(id) {
                    *marks.left.entry(id.clone()).or_default() += run.text.len()
                }
            }
        }
        marks.anchored = points.iter().chain(marks.left.keys()).cloned().collect();
        for id in ids {
            let parent = doc.comment_info.get(&id).and_then(|c| c.parent.clone());
            if let Some(parent) = parent {
                if !points.contains(&id) && !marks.left.contains_key(&id) {
                    marks.answers.entry(parent).or_default().push(id)
                }
            }
        }
        marks
    }
    /// Whether this comment is in the new file, for one that answers it.
    pub(super) fn has(&self, id: &Id) -> bool {
        self.numbers.contains_key(id) && (self.anchored.contains(id) || self.placed.contains(id))
    }
    /// The mark of a note that is not a number, and whether the author chose it.
    pub(super) fn own_mark(&self, id: &str) -> Option<(&Arc<str>, bool)> {
        self.citations.get(id).map(|(text, own)| (text, *own))
    }
    /// Whether the first run of this note is the number the reader put there.
    pub(super) fn labelled(&self, p: &Paragraph) -> bool {
        let (Some(first), Some(id)) = (p.runs.first(), &p.format.note) else {
            return false;
        };
        let raw = id.strip_prefix("end:").unwrap_or(id);
        let shown = first.text.strip_suffix(' ');
        first.format.run == 0
            && (first.text.is_empty()
                || first.text == format!("[{raw}] ")
                || shown.is_some_and(|s| self.labels.get(id).is_some_and(|label| label == s)))
    }
    /// Whether this run only shows the mark that the note before it has.
    pub(super) fn repeats(&self, note: &Format, run: &Run) -> bool {
        let mark = note.note.as_deref().and_then(|id| self.own_mark(id));
        note.run != 0
            && run.format.run == note.run
            && mark.is_some_and(|(text, _)| **text == *run.text)
    }
    /// Whether this run is only the mark of a comment that is written from its
    /// words.
    pub(super) fn knows(&self, f: &Format) -> bool {
        f.comment_reference && reference(f).is_some_and(|id| self.numbers.contains_key(id))
    }
    pub(super) fn edges(&mut self, run: &Run) -> Edges {
        let mut edges = Edges::default();
        let Some(on) = &run.format.commented else {
            return edges;
        };
        for id in on.ids.iter().chain(&on.reference) {
            if self.left.get(id).is_some_and(|n| *n > 0) && self.open.insert(id.clone()) {
                edges.starts.push(id.clone())
            }
        }
        for id in on.ids.iter() {
            let Some(left) = self.left.get_mut(id).filter(|n| **n > 0) else {
                continue;
            };
            *left = left.saturating_sub(run.text.len());
            if *left == 0 && self.open.remove(id) {
                edges.ends.push(id.clone())
            }
        }
        edges.point = on.reference.clone().filter(|id| {
            self.numbers.contains_key(id)
                && !self.left.contains_key(id)
                && !self.placed.contains(id)
        });
        edges
    }
    /// This comment and the answers that have to go where it does.
    pub(super) fn thread(&mut self, id: &Id) -> Vec<Id> {
        let mut all = vec![id.clone()];
        let mut at = 0;
        while let Some(id) = all.get(at).cloned() {
            self.placed.insert(id.clone());
            all.extend(self.answers.remove(&id).into_iter().flatten());
            at += 1;
        }
        all
    }
    /// The comments that get a place in the text, with the answers to them.
    pub(super) fn written(mut self) -> Vec<Id> {
        let known = |id: &&Id| self.numbers.contains_key(*id);
        let own: Vec<Id> = self.anchored.iter().filter(known).cloned().collect();
        own.iter().flat_map(|id| self.thread(id)).collect()
    }
    /// Every range that was started has ended.
    pub(super) fn whole(&self) -> bool {
        self.open.is_empty()
    }
    pub(super) fn next_change(&mut self) -> usize {
        self.changes += 1;
        self.changes
    }

    // ------------------------------------------------------------- Word files

    /// The start of an element that records a change, without its end.
    pub(super) fn stamp(&mut self, tag: &str, info: &Info) -> String {
        format!(
            r#"<w:{tag} w:id="{}"{}"#,
            self.next_change(),
            signed(&info.author, &info.date)
        )
    }
    /// What the change of a paragraph mark says in the look of the mark.
    pub(super) fn paragraph_mark(&mut self, f: &Format) -> Option<String> {
        let info = f.mark_revision.as_ref()?;
        Some(self.stamp(revision_tag(info.kind), info) + "/>")
    }
    /// What goes around a run that was added or deleted.
    pub(super) fn around(&mut self, f: &Format) -> (String, &'static str) {
        match (&f.change, &f.revision_info) {
            (Some(Change::Insertion), Some(info)) => (self.stamp("ins", info) + ">", "</w:ins>"),
            (Some(Change::Deletion), Some(info)) => (self.stamp("del", info) + ">", "</w:del>"),
            _ => (String::new(), ""),
        }
    }
    fn citations(&mut self, id: &Id, out: &mut String) {
        for id in self.thread(id) {
            let _ = write!(
                out,
                r#"<w:r><w:commentReference w:id="{}"/></w:r>"#,
                self.numbers.get(&id).copied().unwrap_or_default()
            );
        }
    }
    /// Write the marks of comments before a run, and give those after it.
    pub(super) fn comment(&mut self, run: &Run, out: &mut String) -> String {
        let mut after = String::new();
        if self.numbers.is_empty() {
            return after;
        }
        let edges = self.edges(run);
        for id in &edges.starts {
            let _ = write!(out, r#"<w:commentRangeStart w:id="{}"/>"#, self.numbers[id]);
        }
        for id in &edges.ends {
            let _ = write!(after, r#"<w:commentRangeEnd w:id="{}"/>"#, self.numbers[id]);
            self.citations(id, &mut after)
        }
        if let Some(id) = &edges.point {
            self.citations(id, out)
        }
        after
    }
    /// The mark of a note this module writes.
    pub(super) fn citation(&mut self, f: &Format) -> Option<String> {
        let id = f.note.as_ref().filter(|id| self.notes.contains(*id))?;
        let number = note_number(id)?;
        self.cited.insert(id.clone());
        let kind = if id.starts_with("end:") {
            "endnote"
        } else {
            "footnote"
        };
        let (mut own, mut mark) = (String::new(), "");
        if let Some((text, _)) = self.citations.get(id) {
            let tag = if f.change == Some(Change::Deletion) {
                "delText"
            } else {
                "t"
            };
            let _ = write!(own, r#"<w:{tag} xml:space="preserve">"#);
            escape_xml_text(text, &mut own);
            let _ = write!(own, "</w:{tag}>");
            mark = r#" w:customMarkFollows="1""#
        }
        Some(format!(
            r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{kind}Reference{mark} w:id="{number}"/>{own}</w:r>"#
        ))
    }
}

fn note_story(
    doc: &Document,
    kind: &str,
    notes: &[Paragraph],
    num: &mut Numbering<'_>,
) -> Option<Story> {
    let mut seen = HashSet::new();
    let ids: Vec<&Id> = notes
        .iter()
        .filter_map(|p| p.format.note.as_ref())
        .filter(|id| num.marks.cited.contains(*id) && seen.insert(*id))
        .collect();
    if ids.is_empty() {
        return None;
    }
    let mut xml = format!(
        r#"<w:{kind}s xmlns:w="{W_NS}" xmlns:r="{R_NS}"><w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}>"#
    );
    let mut links = vec![];
    for id in ids {
        let number = note_number(id)?;
        let _ = write!(xml, r#"<w:{kind} w:id="{number}">"#);
        let own = num.marks.own_mark(id).map(|(text, _)| text.clone());
        let mut mark = format!("<w:{kind}Ref/>");
        if let Some(text) = &own {
            mark = r#"<w:t xml:space="preserve">"#.into();
            escape_xml_text(text, &mut mark);
            mark.push_str("</w:t>")
        }
        num.marks.lead =
            format!(r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr>{mark}</w:r>"#);
        for p in notes.iter().filter(|p| p.format.note.as_ref() == Some(id)) {
            let mut p = p.clone();
            if doc.directed_runs {
                // The number the reader shows before the words.
                if num.marks.labelled(&p) {
                    p.runs.remove(0);
                }
                // A mark of the author is one of the words in a Word file.
                if own.as_ref().is_some_and(|own| starts_with(&p, own)) {
                    num.marks.lead.clear()
                }
            } else if !num.marks.lead.is_empty() {
                num.marks
                    .lead
                    .push_str(r#"<w:r><w:t xml:space="preserve"> </w:t></w:r>"#)
            }
            write_para_xml(&p, &mut links, num, None, &mut xml)
        }
        let _ = write!(xml, "</w:{kind}>");
    }
    let _ = write!(xml, "</w:{kind}s>");
    Some((format!("{kind}s"), xml, links))
}

/// Whether the writers leave this run out, and count it with no comment.
pub(super) fn passed(f: &Format, merged: bool) -> bool {
    f.generated_marker || (!merged && f.field_continuation)
}
fn starts_with(p: &Paragraph, mark: &str) -> bool {
    let mut words = p.runs.iter().map(|r| &*r.text).filter(|t| !t.is_empty());
    words.next().is_some_and(|text| text.starts_with(mark))
}
/// The words of a note without the mark that OpenDocument text has beside them.
pub(super) fn unmarked(p: &Paragraph, mark: &str) -> Paragraph {
    let mut p = p.clone();
    let label = usize::from(p.runs.first().is_some_and(|r| r.format.run == 0));
    let first = p.runs.iter_mut().skip(label).find(|r| !r.text.is_empty());
    if let Some(r) = first {
        if let Some(rest) = r.text.strip_prefix(mark) {
            r.text = rest.strip_prefix(' ').unwrap_or(rest).to_owned()
        }
    }
    p
}

/// The parts for the comments and the notes the text has marks of.
pub(super) fn stories(doc: &Document, num: &mut Numbering<'_>) -> Vec<Story> {
    let mut out = vec![];
    out.extend(note_story(doc, "footnote", &doc.footnotes, num));
    out.extend(note_story(doc, "endnote", &doc.endnotes, num));
    let ids = comment_ids(doc);
    let count = ids.len();
    // A comment goes when the text it was on is deleted, as in Word.
    let ids: Vec<Id> = ids
        .into_iter()
        .filter(|id| num.marks.placed.contains(id))
        .collect();
    if !ids.is_empty() {
        let mut xml = format!(
            r#"<w:comments xmlns:w="{W_NS}" xmlns:r="{R_NS}" xmlns:mc="{MC}" xmlns:w14="{W14}" mc:Ignorable="w14">"#
        );
        let mut threads =
            format!(r#"<w15:commentsEx xmlns:mc="{MC}" xmlns:w15="{W15}" mc:Ignorable="w15">"#);
        let mut threaded = false;
        let mut links = vec![];
        let none = Default::default();
        for id in &ids {
            let number = num.marks.numbers[id];
            let info = doc.comment_info.get(id).unwrap_or(&none);
            let initials = if info.initials.is_empty() {
                String::new()
            } else {
                attribute("w:initials", &info.initials, 9)
            };
            let _ = write!(
                xml,
                r#"<w:comment w:id="{number}"{}{initials}>"#,
                signed(&info.author, &info.date)
            );
            let mut own = words(doc, id);
            let last = own.pop().unwrap_or_default();
            for p in &own {
                write_para_xml(p, &mut links, num, None, &mut xml)
            }
            let at = xml.len() + "<w:p".len();
            write_para_xml(&last, &mut links, num, None, &mut xml);
            // A thread names a comment by its last paragraph.
            xml.insert_str(at, &format!(r#" w14:paraId="{:08X}""#, number + 1));
            xml.push_str("</w:comment>");
            let _ = write!(threads, r#"<w15:commentEx w15:paraId="{:08X}""#, number + 1);
            let parent = info.parent.as_ref().filter(|p| ids.contains(p));
            if let Some(parent) = parent {
                let _ = write!(
                    threads,
                    r#" w15:paraIdParent="{:08X}""#,
                    num.marks.numbers[parent] + 1
                );
            }
            let _ = write!(threads, r#" w15:done="{}"/>"#, u8::from(info.resolved));
            threaded |= parent.is_some() || info.resolved;
        }
        xml.push_str("</w:comments>");
        threads.push_str("</w15:commentsEx>");
        out.push(("comments".into(), xml, links));
        if threaded {
            out.push(("commentsExtended".into(), threads, vec![]))
        }
    }
    let (changes, notes) = (num.marks.changes, num.marks.cited.len());
    if changes + notes + count > 0 {
        tracing::info!(
            changes,
            notes,
            comments = ids.len(),
            left_out = count - ids.len(),
            "wrote tracked changes, comments and notes into a new file"
        );
    }
    out
}

/// The document with its bookmarks where they are in the XML, which has the
/// marks of comments in places of its own, and the marks of notes as text.
pub(super) fn without_comment_marks(doc: &Document) -> Option<Document> {
    let own = |r: &Run| {
        let id = r.format.note.as_ref().filter(|_| !r.format.numbered_note);
        id.and_then(|id| doc.note_citations.get(id))
    };
    let holds = |p: &Paragraph| {
        let differs = |r: &Run| r.format.comment_reference || own(r).is_some();
        p.format.anchors.is_some() && p.runs.iter().any(differs)
    };
    if !paragraphs(doc, true).any(holds) {
        return None;
    }
    let mut out = doc.clone();
    let settle = |p: &mut Paragraph| {
        let (mut end, mut shift) = (0, 0isize);
        let mut changes = vec![];
        let mut runs: Vec<Run> = vec![];
        for (i, r) in p.runs.iter().enumerate() {
            end += r.text.len();
            if r.format.comment_reference {
                shift -= r.text.len() as isize;
                changes.push((end, shift));
                continue;
            }
            runs.push(r.clone());
            let Some((mark, _)) = own(r) else { continue };
            let follows = p.runs.get(i + 1).is_some_and(|next| {
                r.format.run != 0 && next.format.run == r.format.run && next.text == **mark
            });
            if !follows {
                shift += mark.len() as isize;
                changes.push((end, shift));
                runs.push(Run {
                    text: mark.to_string(),
                    format: Format::default(),
                    picture: None,
                })
            }
        }
        crate::edit::references::shift_anchors(p, &changes);
        p.runs = runs
    };
    for block in &mut out.blocks {
        match block {
            Block::Paragraph(p) => settle(p),
            Block::Table(rows) => rows
                .iter_mut()
                .flatten()
                .flat_map(|cell| &mut cell.paragraphs)
                .for_each(settle),
            Block::Break => {}
        }
    }
    Some(out)
}
