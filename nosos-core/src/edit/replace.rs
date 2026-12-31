// SPDX-License-Identifier: MPL-2.0
//! Replacing many pieces of text in one undo step. Only the paragraphs that
//! change are touched, in the body and in table cells, and what stands in them
//! keeps its place: formatting, links, note and comment marks, form fields.
use super::*;
use std::ops::Range;

/// A paragraph: its block and, in a table, its row, cell and place in the cell.
pub type ParagraphAt = (usize, Option<(usize, usize, usize)>);

/// Text to replace: a paragraph and a byte range in its text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextMatch {
    pub at: ParagraphAt,
    pub start: usize,
    pub end: usize,
}

/// The part of a match that differs from its replacement, and what goes there.
struct Piece {
    range: Range<usize>,
    text: String,
    /// The first letters stay, so what is added after them is written as they are.
    after: bool,
}

pub(super) fn paragraph_at(doc: &Document, at: ParagraphAt) -> Option<&Paragraph> {
    match (doc.blocks.get(at.0)?, at.1) {
        (Block::Paragraph(p), None) => Some(p),
        (Block::Table(rows), Some((r, c, p))) => rows.get(r)?.get(c)?.paragraphs.get(p),
        _ => None,
    }
}

pub(super) fn paragraph_at_mut(doc: &mut Document, at: ParagraphAt) -> Option<&mut Paragraph> {
    match (doc.blocks.get_mut(at.0)?, at.1) {
        (Block::Paragraph(p), None) => Some(p),
        (Block::Table(rows), Some((r, c, p))) => rows.get_mut(r)?.get_mut(c)?.paragraphs.get_mut(p),
        _ => None,
    }
}

/// Whether the text of a run can be written over: not a list number, a note
/// mark, a picture, a page number, or text a tracked change deleted.
fn writable(run: &Run) -> bool {
    let f = &run.format;
    lends_format(f)
        && !f.generated_marker
        && !f.control_locked
        && f.field.is_none()
        && run.picture.is_none()
}

/// The part of `old` that `new` changes. Letters that are the same at either
/// end keep the formatting they have.
fn difference(start: usize, old: &str, new: &str) -> Option<Piece> {
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let range = start + prefix..start + old.len() - suffix;
    let text = &new[prefix..new.len() - suffix];
    (!range.is_empty() || !text.is_empty()).then(|| Piece {
        range,
        text: text.to_owned(),
        after: prefix > 0,
    })
}

/// The paragraph with other text in this range, where it can be written over.
pub(super) fn with_text(para: &Paragraph, range: Range<usize>, old: &str, new: &str) -> Paragraph {
    match difference(range.start, old, new) {
        Some(piece) => rewritten(para, &[piece]),
        None => para.clone(),
    }
}

fn rewritten(para: &Paragraph, pieces: &[Piece]) -> Paragraph {
    let mut runs: Vec<Run> = Vec::with_capacity(para.runs.len() + pieces.len());
    let typed = |text: &str, like: &Format| {
        let mut format = like.clone();
        format.change_author = Some(author());
        format.stands_in = true;
        Run {
            text: text.to_owned(),
            format,
            picture: None,
        }
    };
    let mut left = pieces.iter().peekable();
    let mut at = 0;
    for run in &para.runs {
        let end = at + run.text.len();
        if run.text.is_empty() || run.picture.is_some() {
            runs.push(run.clone());
            at = end;
            continue;
        }
        let mut pos = at;
        while let Some(piece) = left.peek() {
            // Text added after letters that stay belongs to their run, which
            // may end right here.
            let begins = piece.range.start < end || (piece.after && piece.range.start == end);
            if !begins {
                break;
            }
            if piece.range.start >= pos {
                let kept = &run.text[pos - at..piece.range.start - at];
                if !kept.is_empty() {
                    runs.push(Run {
                        text: kept.to_owned(),
                        ..run.clone()
                    });
                }
                pos = piece.range.start;
                if !piece.text.is_empty() && (pos < end || piece.range.is_empty()) {
                    runs.push(typed(&piece.text, &run.format));
                } else if !piece.text.is_empty() {
                    // The changed letters begin with the next run.
                    break;
                }
            }
            pos = piece.range.end.clamp(pos, end);
            if piece.range.end > end {
                break;
            }
            left.next();
        }
        if pos < end {
            runs.push(Run {
                text: run.text[pos - at..].to_owned(),
                ..run.clone()
            });
        }
        at = end;
    }
    let mut format = para.format.clone();
    if let Some(marks) = format.anchors.as_mut() {
        for m in Arc::make_mut(marks) {
            for piece in pieces.iter().rev() {
                if m.offset > piece.range.start {
                    m.offset = piece.range.start
                        + piece.text.len()
                        + m.offset.saturating_sub(piece.range.end);
                }
            }
        }
    }
    if let Some(graphics) = format.graphics.as_deref() {
        let moved: Vec<crate::Graphic> = graphics
            .iter()
            .cloned()
            .map(|mut g| {
                let offset = g.text_offset;
                let mut shift = 0isize;
                for piece in pieces {
                    let Range { start, end } = piece.range;
                    if offset > start || (offset == start && start == end && start > 0) {
                        // One inside the text goes to the end of the new text.
                        shift += piece.text.len() as isize - (end.min(offset) - start) as isize;
                    }
                }
                g.text_offset = offset.saturating_add_signed(shift);
                g
            })
            .collect();
        format.graphics = Some(Arc::from(moved));
    }
    Paragraph {
        format,
        runs: coalesce_runs(runs),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeCase {
    Cycle,
    Sentence,
    Lower,
    Upper,
    Words,
    Toggle,
}

impl EditSession {
    /// Transform writable runs together so word and sentence boundaries survive
    /// font changes. Keep the selection in UTF-8 byte coordinates after expansion.
    pub fn change_case(
        &mut self,
        range: DocRange,
        cell: Option<(usize, usize, usize)>,
        mut mode: ChangeCase,
    ) -> Result<DocRange> {
        self.ensure_editable()?;
        let (mut start, mut end) = range.ordered();
        if range.is_collapsed() {
            let para = paragraph_at(&self.doc, (start.block, cell)).ok_or("invalid selection")?;
            let text: String = para.runs.iter().map(|r| r.text.as_str()).collect();
            let Some(word) = nosos_text::word_ranges(&text)
                .find(|w| w.start <= start.offset && start.offset <= w.end)
            else {
                return Ok(range);
            };
            start.offset = word.start;
            end.offset = word.end;
        }
        let mut fresh = vec![];
        let mut text_bytes = self.text_bytes;
        let mut word_count = self.word_count;
        if end.block >= self.doc.blocks.len() {
            return Err("invalid selection");
        }
        for block in start.block..=end.block {
            let at = (block, cell);
            let Some(para) = paragraph_at(&self.doc, at) else {
                continue;
            };
            let text: String = para.runs.iter().map(|r| r.text.as_str()).collect();
            let from = if block == start.block {
                start.offset
            } else {
                0
            };
            let to = if block == end.block {
                end.offset
            } else {
                text.len()
            };
            let selected = text.get(from..to).ok_or("invalid selection")?;
            if mode == ChangeCase::Cycle {
                if let Some(first) = selected
                    .chars()
                    .find(|c| c.is_lowercase() || c.is_uppercase())
                {
                    mode = if first.is_lowercase() {
                        ChangeCase::Words
                    } else if selected.chars().any(char::is_lowercase) {
                        ChangeCase::Upper
                    } else {
                        ChangeCase::Lower
                    };
                }
            }
            let mut words = nosos_text::word_ranges(selected).peekable();
            let mut initial = true;
            let mut offset = 0usize;
            let mut pieces = vec![];
            let mut shift = 0isize;
            for run in &para.runs {
                let a = offset.max(from);
                offset += run.text.len();
                let b = offset.min(to);
                if a >= b || !writable(run) {
                    continue;
                }
                let old = &text[a..b];
                let mut new = String::with_capacity(old.len());
                for (i, c) in old.char_indices() {
                    if mode == ChangeCase::Words {
                        while words.next_if(|w| w.start <= a + i - from).is_some() {
                            initial = true;
                        }
                    }
                    if !c.is_lowercase() && !c.is_uppercase() {
                        new.push(c);
                        if mode == ChangeCase::Sentence
                            && matches!(c, '.' | '!' | '?' | '\u{61f}' | '\u{6d4}' | '\n')
                        {
                            initial = true;
                        }
                        continue;
                    }
                    let upper = match mode {
                        ChangeCase::Upper => true,
                        ChangeCase::Lower | ChangeCase::Cycle => false,
                        ChangeCase::Toggle => c.is_lowercase(),
                        ChangeCase::Sentence | ChangeCase::Words => initial,
                    };
                    initial = false;
                    if upper {
                        new.extend(c.to_uppercase());
                    } else {
                        new.extend(c.to_lowercase());
                    }
                }
                shift += new.len() as isize - old.len() as isize;
                pieces.extend(difference(a, old, &new));
            }
            if pieces.is_empty() {
                continue;
            }
            if text.len().saturating_add_signed(shift) > MAX_PARAGRAPH_BYTES {
                return Err("paragraph text exceeds 128 KiB layout limit");
            }
            text_bytes = text_bytes.saturating_add_signed(shift);
            if text_bytes > MAX_DOC_BYTES {
                return Err("document text exceeds size limit");
            }
            if block == end.block {
                end.offset = end.offset.saturating_add_signed(shift);
            }
            let next = rewritten(para, &pieces);
            word_count = (word_count + paragraph_word_count(&next))
                .saturating_sub(paragraph_word_count(para));
            fresh.push((at, next));
        }
        if fresh.is_empty() {
            return Ok(range);
        }
        self.put_paragraphs(fresh, text_bytes, word_count);
        Ok(if range.anchor == range.ordered().0 {
            DocRange::new(start, end)
        } else {
            DocRange::new(end, start)
        })
    }
}
impl EditSession {
    /// Whether this text can be replaced. A list number, a note or comment
    /// mark, a page number and text deleted in review cannot.
    pub fn can_replace(&self, found: &TextMatch) -> bool {
        let Some(para) = paragraph_at(&self.doc, found.at) else {
            return false;
        };
        let mut at = 0;
        for run in &para.runs {
            let end = at + run.text.len();
            if end > found.start && at < found.end && !writable(run) {
                return false;
            }
            at = end;
        }
        found.start < found.end && found.end <= at
    }

    /// Replace each of these pieces of text with what `with` makes of it, as
    /// one undo step. Pieces that cannot be replaced, or that reach into the
    /// one before, stay. Gives the pieces replaced, each with its new range.
    pub fn replace_matches(
        &mut self,
        found: &[TextMatch],
        with: impl Fn(&str) -> String,
    ) -> Result<Vec<(TextMatch, Range<usize>)>> {
        self.replace_in_text(found, |text, range| with(&text[range]))
    }

    /// The same, and `with` also sees the paragraph around the piece: it gets
    /// all its text and where the piece is in it.
    pub fn replace_in_text(
        &mut self,
        found: &[TextMatch],
        with: impl Fn(&str, Range<usize>) -> String,
    ) -> Result<Vec<(TextMatch, Range<usize>)>> {
        self.ensure_editable()?;
        let found = found.iter().map(|m| (m, ())).collect();
        self.write_matches(found, |text, range, ()| with(text, range))
    }

    /// Replace each piece with what `with` makes of the paragraph, of where the
    /// piece is in it and of what came with it.
    pub(super) fn write_matches<T: Copy>(
        &mut self,
        mut found: Vec<(&TextMatch, T)>,
        with: impl Fn(&str, Range<usize>, T) -> String,
    ) -> Result<Vec<(TextMatch, Range<usize>)>> {
        found.retain(|(m, _)| self.can_replace(m));
        found.sort_by_key(|(m, _)| *m);
        found.dedup_by(|(b, _), (a, _)| b.at == a.at && b.start < a.end);
        let mut done = Vec::with_capacity(found.len());
        let mut fresh: Vec<(ParagraphAt, Paragraph)> = vec![];
        let mut text_bytes = self.text_bytes;
        let mut word_count = self.word_count;
        for matches in found.chunk_by(|(a, _), (b, _)| a.at == b.at) {
            let at = matches[0].0.at;
            let para = paragraph_at(&self.doc, at).ok_or("invalid selection")?;
            let text: String = para.runs.iter().map(|r| r.text.as_str()).collect();
            let mut pieces = vec![];
            let mut shift = 0isize;
            for (m, value) in matches {
                let old = text.get(m.start..m.end).ok_or("invalid selection")?;
                let new = with(&text, m.start..m.end, *value);
                let start = m.start.saturating_add_signed(shift);
                done.push(((*m).clone(), start..start + new.len()));
                shift += new.len() as isize - old.len() as isize;
                pieces.extend(difference(m.start, old, &new));
            }
            if pieces.is_empty() {
                continue;
            }
            if text.len().saturating_add_signed(shift) > MAX_PARAGRAPH_BYTES {
                return Err("paragraph text exceeds 128 KiB layout limit");
            }
            text_bytes = text_bytes.saturating_add_signed(shift);
            if text_bytes > MAX_DOC_BYTES {
                return Err("document text exceeds size limit");
            }
            let next = rewritten(para, &pieces);
            word_count = (word_count + paragraph_word_count(&next))
                .saturating_sub(paragraph_word_count(para));
            fresh.push((at, next));
        }
        if !fresh.is_empty() {
            self.put_paragraphs(fresh, text_bytes, word_count);
        }
        Ok(done)
    }
}

/// Put these paragraphs in, giving back the ones that were there.
pub(super) fn swap_paragraphs(doc: &mut Document, paragraphs: &mut [(ParagraphAt, Paragraph)]) {
    for (at, other) in paragraphs {
        if let Some(para) = paragraph_at_mut(doc, *at) {
            std::mem::swap(para, other);
        }
    }
}

/// The blocks these paragraphs are in, from the first to the last.
pub(super) fn paragraphs_change(paragraphs: &[(ParagraphAt, Paragraph)]) -> EditChange {
    let blocks = || paragraphs.iter().map(|(at, _)| at.0);
    let first = blocks().min().unwrap_or(0);
    let len = blocks().max().map_or(0, |last| last + 1 - first);
    EditChange {
        start_block: first,
        old_len: len,
        new_len: len,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, change: impl FnOnce(&mut Format)) -> Run {
        let mut format = Format::default();
        change(&mut format);
        Run {
            text: text.into(),
            format,
            picture: None,
        }
    }
    fn session(blocks: Vec<Vec<Run>>) -> EditSession {
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks = blocks
            .into_iter()
            .map(|runs| {
                Block::Paragraph(Box::new(Paragraph {
                    format: Format::default(),
                    runs,
                }))
            })
            .collect();
        EditSession::from_document(doc)
    }
    #[test]
    fn case_preserves_runs_arabic_and_history() {
        let mut edit = session(vec![vec![
            run("stra", |_| {}),
            run("\u{df}e", |f| f.bold = true),
            run(" \u{633}\u{644}\u{627}\u{645}", |_| {}),
        ]]);
        let before = edit.full_text();
        let range = edit
            .change_case(
                DocRange::collapsed(DocPos::new(0, 2)),
                None,
                ChangeCase::Upper,
            )
            .unwrap();
        assert_eq!(range.focus.offset, 7);
        assert_eq!(edit.full_text(), before.replace("stra\u{df}e", "STRASSE"));
        assert!(edit.undo());
        assert_eq!(edit.full_text(), before);
        assert!(edit.redo());
        assert!(edit.full_text().starts_with("STRASSE"));
    }
    #[test]
    fn all_case_modes_keep_uncased_scripts_and_selection_direction() {
        let source = "hELLo عَرَبي! woRLD";
        for (mode, expected) in [
            (ChangeCase::Sentence, "Hello عَرَبي! World"),
            (ChangeCase::Lower, "hello عَرَبي! world"),
            (ChangeCase::Upper, "HELLO عَرَبي! WORLD"),
            (ChangeCase::Words, "Hello عَرَبي! World"),
            (ChangeCase::Toggle, "HellO عَرَبي! WOrld"),
        ] {
            let mut edit = session(vec![vec![run(source, |_| {})]]);
            let range = DocRange::new(DocPos::new(0, source.len()), DocPos::new(0, 0));
            assert_eq!(edit.change_case(range, None, mode).unwrap(), range);
            assert_eq!(edit.full_text(), expected);
            assert!(edit.undo());
            assert_eq!(edit.full_text(), source);
        }
    }
    fn at(block: usize, range: Range<usize>) -> TextMatch {
        TextMatch {
            at: (block, None),
            start: range.start,
            end: range.end,
        }
    }
    fn runs(s: &EditSession, block: usize) -> Vec<(String, bool, bool)> {
        let Block::Paragraph(p) = &s.document().blocks[block] else {
            panic!()
        };
        // New text carries the name of its author, so it is a run of its own.
        let mut out: Vec<(String, bool, bool)> = vec![];
        for r in &p.runs {
            let look = (r.format.bold, r.format.link.is_some());
            match out.last_mut() {
                Some(last) if (last.1, last.2) == look => last.0.push_str(&r.text),
                _ => out.push((r.text.clone(), look.0, look.1)),
            }
        }
        out
    }

    #[test]
    fn every_match_is_replaced_in_one_step_and_formats_stay() {
        let mut s = session(vec![
            vec![
                run("see ", |_| {}),
                run("Loom Yard", |f| {
                    f.bold = true;
                    f.link = Some("https://example.com".into());
                }),
                run(" and Loom Yard", |_| {}),
            ],
            vec![run("nothing", |_| {})],
            vec![run("Loom Yard", |_| {})],
        ]);
        let before = format!("{:?}", s.document());
        let words = s.word_count();
        let found = [at(2, 0..9), at(0, 4..13), at(0, 18..27)];
        let done = s
            .replace_matches(&found, |_| "Loom House West".into())
            .unwrap();
        assert_eq!(done.len(), 3);
        assert_eq!(done[1].1, 24..39);
        assert_eq!(
            s.full_text(),
            "see Loom House West and Loom House West\nnothing\nLoom House West"
        );
        assert_eq!(s.word_count(), words + 3);
        assert_eq!(runs(&s, 0)[1], ("Loom House West".into(), true, true));
        assert_eq!(
            s.last_change(),
            Some(EditChange {
                start_block: 0,
                old_len: 3,
                new_len: 3
            })
        );
        let after = format!("{:?}", s.document());
        assert!(s.undo());
        assert_eq!(format!("{:?}", s.document()), before);
        assert_eq!(s.word_count(), words);
        assert!(!s.can_undo());
        assert!(s.redo());
        assert_eq!(format!("{:?}", s.document()), after);
        s.begin_transaction();
        s.replace_matches(&[at(1, 0..7)], |_| String::new())
            .unwrap();
        s.rollback_transaction();
        assert_eq!(format!("{:?}", s.document()), after);
    }

    #[test]
    fn a_match_over_several_runs_takes_the_format_where_the_change_begins() {
        let bold = |f: &mut Format| f.bold = true;
        let mut s = session(vec![vec![
            run("ab", |_| {}),
            run("cd", bold),
            run("ef", |_| {}),
        ]]);
        s.replace_matches(&[at(0, 1..5)], |_| "XY".into()).unwrap();
        assert_eq!(runs(&s, 0), [("aXYf".into(), false, false)]);
        // The first two letters stay, so what changes is bold.
        let mut s = session(vec![vec![
            run("ab", |_| {}),
            run("cd", bold),
            run("ef", |_| {}),
        ]]);
        s.replace_matches(&[at(0, 0..4)], |_| "abZZ".into())
            .unwrap();
        assert_eq!(
            runs(&s, 0),
            [
                ("ab".into(), false, false),
                ("ZZ".into(), true, false),
                ("ef".into(), false, false)
            ]
        );
        // Added at the end of a run, or taken out altogether.
        let mut s = session(vec![vec![run("ab", bold), run("cd", |_| {})]]);
        s.replace_matches(&[at(0, 0..2), at(0, 2..4)], |t| {
            if t == "ab" { "abc" } else { "" }.into()
        })
        .unwrap();
        assert_eq!(runs(&s, 0), [("abc".into(), true, false)]);
    }

    #[test]
    fn marks_and_numbers_are_not_written_over() {
        let mut s = session(vec![vec![
            run("1. ", |f| f.generated_marker = true),
            run("one ", |_| {}),
            run("1", |f| f.object = 7),
            run("1", |f| f.field = Some(crate::PageField::Page)),
            run("1", |f| f.change = Some(crate::Change::Deletion)),
            run("1", |_| {}),
        ]]);
        let ones = [
            at(0, 0..1),
            at(0, 7..8),
            at(0, 8..9),
            at(0, 9..10),
            at(0, 10..11),
        ];
        let done = s.replace_matches(&ones, |_| "22".into()).unwrap();
        assert_eq!(done.len(), 1);
        assert_eq!(s.full_text(), "1. one 11122");
    }

    #[test]
    fn a_step_over_much_text_can_still_be_undone() {
        let long = "word ".repeat(20_000);
        let mut s = session((0..150).map(|_| vec![run(&long, |_| {})]).collect());
        let found: Vec<_> = (0..150).map(|b| at(b, 0..4)).collect();
        s.replace_matches(&found, |_| "text".into()).unwrap();
        assert!(s.full_text().starts_with("text word"));
        assert!(s.undo());
        assert!(s.full_text().starts_with("word word"));
        assert!(s.redo());
    }

    #[test]
    fn too_long_a_result_changes_nothing() {
        let mut s = session(vec![vec![run("a a a", |_| {})]]);
        let before = s.revision();
        let found = [at(0, 0..1), at(0, 2..3)];
        assert!(s
            .replace_matches(&found, |_| "x".repeat(MAX_PARAGRAPH_BYTES))
            .is_err());
        assert_eq!((s.full_text(), s.revision()), ("a a a".into(), before));
    }
}
