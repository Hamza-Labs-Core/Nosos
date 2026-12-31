// SPDX-License-Identifier: MPL-2.0
//! The text of footnotes and endnotes, with a line for each paragraph. A
//! change goes only into the paragraphs that differ, and there only into the
//! letters that do, so that everything beside them keeps its look.
use super::references::renumber;
use super::replace::{paragraph_at, ParagraphAt};
use super::*;
use std::ops::Range;

/// How a break inside a paragraph is shown among the lines.
pub(crate) const SOFT: char = '\u{2028}';
const MAX_NOTE_BYTES: usize = 65536;
const MAX_LINES: usize = 1000;
const NOT_PLAIN: &str = "the document uses markup that cannot be edited safely";

/// Where a paragraph of a note that was changed comes from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// This old one as it was.
    Keep(usize),
    /// This old one, with the text of this new one.
    Change(usize, usize),
    /// A new one that looks like this old one, with this text.
    Add(usize, usize),
}

/// How the old paragraphs become the new ones. The first one, which has the
/// number of the note, is always there. The old ones in no step are gone.
pub(crate) fn steps(old: &[String], new: &[String]) -> Vec<Step> {
    let (Some((first, old)), Some((begin, new))) = (old.split_first(), new.split_first()) else {
        return vec![];
    };
    let mut out = vec![if first == begin {
        Step::Keep(0)
    } else {
        Step::Change(0, 0)
    }];
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let rest = old[head..].iter().rev().zip(new[head..].iter().rev());
    let tail = rest.take_while(|(a, b)| a == b).count();
    out.extend((1..=head).map(Step::Keep));
    let gone = old.len() - head - tail;
    for i in 0..new.len() - head - tail {
        let to = head + 1 + i;
        out.push(if i < gone {
            Step::Change(to, to)
        } else {
            Step::Add(head + gone, to)
        });
    }
    out.extend((old.len() - tail + 1..=old.len()).map(Step::Keep));
    out
}

/// The part of the old text that goes, and what comes in its place.
pub(crate) fn difference<'a>(old: &str, new: &'a str) -> (Range<usize>, &'a str) {
    let same = |(a, b): &(char, char)| a == b;
    let long = |(a, _): (char, char)| a.len_utf8();
    let head: usize = old
        .chars()
        .zip(new.chars())
        .take_while(same)
        .map(long)
        .sum();
    let tail: usize = old[head..]
        .chars()
        .rev()
        .zip(new[head..].chars().rev())
        .take_while(same)
        .map(long)
        .sum();
    (head..old.len() - tail, &new[head..new.len() - tail])
}

/// How many runs before the words of a note show its number.
fn number_runs(doc: &Document, p: &Paragraph) -> usize {
    let own = |r: &Run| r.format.run == 0;
    usize::from(p.format.numbered_note || doc.directed_runs && p.runs.first().is_some_and(own))
}
fn is_deleted(r: &Run) -> bool {
    r.format.change == Some(crate::Change::Deletion)
}
fn shown(text: &str) -> String {
    text.replace('\n', SOFT.encode_utf8(&mut [0; 4]))
}

/// The paragraphs of a note, without its number.
pub(crate) fn lines_of(doc: &Document, id: &str) -> Vec<String> {
    let notes = if id.starts_with("end:") {
        &doc.endnotes
    } else {
        &doc.footnotes
    };
    notes
        .iter()
        .filter(|p| p.format.note.as_deref() == Some(id))
        .map(|p| {
            let runs = p.runs.iter().skip(number_runs(doc, p));
            runs.filter(|r| !is_deleted(r))
                .map(|r| shown(&r.text))
                .collect()
        })
        .collect()
}

/// What was typed or pasted for a note, as its paragraphs.
pub(crate) fn typed_lines(text: &str) -> Result<Vec<String>> {
    if text.trim().is_empty() || text.len() > MAX_NOTE_BYTES {
        return Err("invalid selection");
    }
    let text = text.replace("\r\n", "\n").replace(['\r', '\u{2029}'], "\n");
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            line.chars()
                .filter(|c| *c == '\t' || !c.is_control())
                .collect()
        })
        .collect();
    if lines.len() > MAX_LINES {
        return Err("invalid selection");
    }
    Ok(lines)
}

/// Text that can be typed over, and no picture, field or mark.
fn is_plain(r: &Run) -> bool {
    let f = &r.format;
    r.picture.is_none()
        && f.object == 0
        && f.equation.is_none()
        && f.note.is_none()
        && f.symbol.is_none()
        && f.field.is_none()
        && f.field_code.is_none()
        && f.reference.is_none()
        && f.simple_field == 0
        && f.complex_field == 0
        && !f.comment_reference
        && !f.generated_marker
        && !f.stands_in
}

/// The paragraph with this text in place of the one it has.
fn retyped(p: &Paragraph, number: usize, old: &str, new: &str) -> Result<Paragraph> {
    let (gone, typed) = difference(old, new);
    let mut out = p.clone();
    let (mut at, mut placed) = (0, typed.is_empty());
    for r in out.runs.iter_mut().skip(number) {
        if is_deleted(r) {
            continue;
        }
        let mut text = shown(&r.text);
        let start = at;
        at += text.len();
        let part = gone.start.clamp(start, at) - start..gone.end.clamp(start, at) - start;
        let here = !placed && is_plain(r) && (start..=at).contains(&gone.start);
        if part.is_empty() && !here {
            continue;
        }
        if !is_plain(r) {
            return Err(NOT_PLAIN);
        }
        text.replace_range(part, if here { typed } else { "" });
        placed |= here;
        r.text = text.replace(SOFT, "\n");
    }
    if !placed {
        if gone.start != at {
            return Err(NOT_PLAIN);
        }
        out.runs.push(Run {
            text: typed.replace(SOFT, "\n"),
            format: look_of(p, number),
            picture: None,
        });
    }
    let mut left = number;
    out.runs.retain(|r| {
        // The number stays, also when it is not shown.
        let own = left > 0;
        left = left.saturating_sub(1);
        own || !r.text.is_empty() || r.picture.is_some()
    });
    Ok(out)
}
/// How text goes on after the last words of a paragraph.
fn look_of(p: &Paragraph, number: usize) -> Format {
    let mut words = p.runs.iter().skip(number);
    let last = words.rfind(|r| is_plain(r) && !is_deleted(r));
    let mut format = last.map_or_else(Format::default, |r| r.format.clone());
    format.link = None;
    format.change = None;
    format.revision_info = None;
    format.commented = None;
    format.control = 0;
    format.control_locked = false;
    format
}
/// Another paragraph after one of the note.
fn next_to(p: &Paragraph, number: usize, text: &str) -> Paragraph {
    let mut out = Paragraph {
        format: p.format.clone(),
        runs: p.runs.iter().take(number).cloned().collect(),
    };
    out.format.bookmarks = None;
    out.format.anchors = None;
    out.format.graphics = None;
    out.format.mark_revision = None;
    for r in &mut out.runs {
        r.text.clear();
    }
    if !text.is_empty() {
        out.runs.push(Run {
            text: text.replace(SOFT, "\n"),
            format: look_of(p, number),
            picture: None,
        });
    }
    out
}

/// The paragraphs of a note that is written here.
pub(super) fn authored(id: &Arc<str>, lines: &[String], rtl: bool) -> Vec<Paragraph> {
    lines
        .iter()
        .map(|line| {
            let mut p = Paragraph::default();
            p.format.note = Some(id.clone());
            p.format.numbered_note = true;
            p.format.bidi = Some(rtl);
            p.format.rtl = rtl;
            // The number is in the first one only.
            p.runs.push(Run {
                text: String::new(),
                format: Format {
                    script: Script::Above,
                    rtl,
                    ..Default::default()
                },
                picture: None,
            });
            if !line.is_empty() {
                p.runs.push(Run {
                    text: line.replace(SOFT, "\n"),
                    format: Format {
                        rtl,
                        size: Some(10.),
                        ..Default::default()
                    },
                    picture: None,
                });
            }
            p
        })
        .collect()
}
/// Put these paragraphs in the place of those that the note has, or after all.
pub(super) fn put(notes: &mut Vec<Paragraph>, id: &str, next: Vec<Paragraph>) {
    let own = |p: &Paragraph| p.format.note.as_deref() == Some(id);
    let at = notes.iter().position(own).unwrap_or(notes.len());
    notes.retain(|p| !own(p));
    notes.splice(at..at, next);
}

impl EditSession {
    /// The footnote or the endnote whose mark is beside this place in a
    /// paragraph, and its text with a line for each paragraph.
    pub fn note_at(&self, at: ParagraphAt, offset: usize) -> Option<(Arc<str>, String)> {
        let p = paragraph_at(&self.doc, at)?;
        let mut end = 0;
        for r in &p.runs {
            let start = end;
            end += r.text.len();
            if (start..=end).contains(&offset) && !is_deleted(r) {
                if let Some(id) = &r.format.note {
                    return Some((id.clone(), self.note_text(id)?));
                }
            }
        }
        None
    }

    /// The text of a note, with a line for each of its paragraphs.
    pub fn note_text(&self, id: &str) -> Option<String> {
        let lines = lines_of(&self.doc, id);
        if lines.is_empty() {
            return None;
        }
        let text = lines.join("\n");
        // Word puts a space between the number and the words.
        Some(text.strip_prefix(' ').unwrap_or(&text).to_owned())
    }

    /// Give a footnote or an endnote this text, with a line for each paragraph.
    pub fn set_note(&mut self, id: &str, text: &str) -> Result<()> {
        self.ensure_editable()?;
        let old = lines_of(&self.doc, id);
        let mut new = typed_lines(text)?;
        if old.is_empty() {
            return Err("invalid selection");
        }
        if old[0].starts_with(' ') && !new[0].starts_with(' ') {
            new[0].insert(0, ' ');
        }
        if old == new {
            return Ok(());
        }
        self.unlocked_note(id)?;
        let result = if self.doc.origin.is_some() && self.doc.odt_origin.is_none() {
            self.patch_note(id, &old, &new)
        } else {
            self.retype_note(id, &old, &new)
        };
        tracing::info!(
            endnote = id.starts_with("end:"),
            before = old.len(),
            after = new.len(),
            success = result.is_ok(),
            "changed the paragraphs of a note"
        );
        result
    }

    /// Refuse to write a note anew that has locked text in it.
    pub(super) fn unlocked_note(&self, id: &str) -> Result<()> {
        let all = self.doc.footnotes.iter().chain(&self.doc.endnotes);
        let mut own = all.filter(|p| p.format.note.as_deref() == Some(id));
        if own.any(locks::is_locked) {
            return Err(locks::LOCKED);
        }
        Ok(())
    }

    fn retype_note(&mut self, id: &str, old: &[String], new: &[String]) -> Result<()> {
        let mut doc = self.doc.clone();
        let notes = if id.starts_with("end:") {
            &self.doc.endnotes
        } else {
            &self.doc.footnotes
        };
        let own: Vec<&Paragraph> = notes
            .iter()
            .filter(|p| p.format.note.as_deref() == Some(id))
            .collect();
        let number = |p: &Paragraph| number_runs(&self.doc, p);
        let mut used = vec![false; own.len()];
        let mut next = vec![];
        for step in steps(old, new) {
            match step {
                Step::Keep(i) => {
                    used[i] = true;
                    next.push(own[i].clone());
                }
                Step::Change(i, j) => {
                    used[i] = true;
                    next.push(retyped(own[i], number(own[i]), &old[i], &new[j])?);
                }
                Step::Add(i, j) => next.push(next_to(own[i], number(own[i]), &new[j])),
            }
        }
        for (p, used) in own.iter().zip(used) {
            if !used && !p.runs.iter().skip(number(p)).all(is_plain) {
                return Err(NOT_PLAIN);
            }
        }
        let notes = if id.starts_with("end:") {
            &mut doc.endnotes
        } else {
            &mut doc.footnotes
        };
        put(notes, id, next);
        self.settle_notes(doc)
    }

    /// Number the notes of `doc` and go on with it.
    pub(super) fn settle_notes(&mut self, mut doc: Document) -> Result<()> {
        renumber(&mut doc);
        // The notes of OpenDocument text that others wrote have no run for a
        // number, and what is there is not to be written over.
        let numbered = doc.directed_runs || doc.footnotes.iter().all(|p| p.format.numbered_note);
        if numbered
            && doc
                .sections
                .iter()
                .map(|(_, s)| s)
                .chain([&doc.section])
                .any(|s| s.notes[0].restart == "eachPage")
        {
            crate::scholar::renumber(&mut doc, &mut crate::parse::Trace::default());
        }
        let size = |notes: &[Paragraph]| notes.iter().map(paragraph_text_bytes).sum::<usize>();
        if document_text_bytes(&doc) > MAX_DOC_BYTES
            || size(&doc.footnotes) > MAX_DOC_BYTES
            || size(&doc.endnotes) > MAX_DOC_BYTES
        {
            return Err("document text exceeds size limit");
        }
        self.commit_package(Self::from_document(doc))
    }
}
