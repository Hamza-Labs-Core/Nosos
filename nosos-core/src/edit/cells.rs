// SPDX-License-Identifier: MPL-2.0
//! The text in a table cell and how it looks. One change is one undo step.
use super::replace::paragraph_at;
use super::*;
use std::ops::Range;

/// Lists count over the paragraphs of the page, not yet over those of cells.
pub const NO_LIST_IN_CELL: &str = "lists cannot be made in a table cell yet";

/// The same place, or the start or end of the object it is inside of.
fn clear_of_objects(para: &Paragraph, offset: usize, end: bool) -> usize {
    let mut at = 0;
    let same = |a: &Run, b: &Run| a.format.object != 0 && a.format.object == b.format.object;
    for group in para.runs.chunk_by(same) {
        let next = at + group.iter().map(|r| r.text.len()).sum::<usize>();
        if group[0].format.object != 0 && at < offset && offset < next {
            return if end { next } else { at };
        }
        at = next;
    }
    offset
}

/// Whether two texts are the same in every run and its look.
fn same_runs(a: &[Run], b: &[Run]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.text == b.text && formats_match(&a.format, &b.format))
}

impl EditSession {
    /// Change how a part of the text of a cell looks.
    pub fn format_cell_text(
        &mut self,
        at: ParagraphAt,
        part: Range<usize>,
        patch: &RunFormatPatch,
    ) -> Result<()> {
        self.ensure_editable()?;
        let para = paragraph_at(&self.doc, at).ok_or("invalid selection")?;
        let text: String = para.runs.iter().map(|r| r.text.as_str()).collect();
        text.get(part.clone()).ok_or("invalid selection")?;
        let start = clear_of_objects(para, part.start, false);
        let end = clear_of_objects(para, part.end, true);
        if start == end || patch.is_empty() {
            return Ok(());
        }
        let (mut runs, rest) = split_runs_at(para, start);
        let rest = Paragraph {
            runs: rest,
            ..Default::default()
        };
        let (mut middle, right) = split_runs_at(&rest, end - start);
        for run in &mut middle {
            patch.apply_to(&mut run.format)
        }
        runs.extend(middle);
        runs.extend(right);
        let runs = coalesce_runs(runs);
        if same_runs(&runs, &para.runs) {
            return Ok(());
        }
        let format = para.format.clone();
        self.put_paragraphs(
            vec![(at, Paragraph { format, runs })],
            self.text_bytes,
            self.word_count,
        );
        Ok(())
    }

    /// Put text in place of a part of a paragraph of a cell, in `format` or as
    /// the text beside it. What else is in the cell stays: its other
    /// paragraphs, pictures, notes, and text a tracked change deleted. Gives
    /// the place after the new text.
    pub fn replace_cell_text(
        &mut self,
        at: ParagraphAt,
        part: Range<usize>,
        value: &str,
        format: Option<&Format>,
    ) -> Result<usize> {
        self.ensure_editable()?;
        if value.contains(['\n', '\r']) {
            return Err("use one line per cell");
        }
        if value.len() > MAX_INSERT_BYTES {
            return Err("inserted text exceeds size limit");
        }
        let old = paragraph_at(&self.doc, at).ok_or("invalid selection")?;
        let text: String = old.runs.iter().map(|r| r.text.as_str()).collect();
        text.get(part.clone()).ok_or("invalid selection")?;
        // The number of a list is not text.
        let marks = old.runs.iter().take_while(|r| r.format.generated_marker);
        let marker: usize = marks.map(|r| r.text.len()).sum();
        let [start, end] = [part.start, part.end]
            .map(|offset| nosos_text::clamp_grapheme_boundary(&text, offset).max(marker));
        // An object is replaced whole. A caret inside one moves past it.
        let start = clear_of_objects(old, start, part.is_empty());
        let end = clear_of_objects(old, end, true).max(start);
        let (left, rest) = split_runs_at(old, start);
        let rest = Paragraph {
            runs: rest,
            ..Default::default()
        };
        let (middle, right) = split_runs_at(&rest, end - start);
        let first = middle.first().cloned();
        let deleted = |r: &Run| r.format.change == Some(crate::Change::Deletion);
        let kept: Vec<Run> = middle.into_iter().filter(deleted).collect();
        let kept_bytes: usize = kept.iter().map(|r| r.text.len()).sum();
        if value.is_empty() && kept_bytes == end - start {
            return Ok(start);
        }
        if text.len() - (end - start) + kept_bytes + value.len() > MAX_PARAGRAPH_BYTES {
            return Err("paragraph text exceeds 128 KiB layout limit");
        }
        let text_bytes = self.text_bytes - (end - start) + kept_bytes + value.len();
        if text_bytes > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        let mut para = Paragraph {
            format: old.format.clone(),
            runs: left,
        };
        cut_graphics(&mut para, start..end, kept_bytes);
        if !value.is_empty() {
            shift_graphics(&mut para, start, value.len());
            let left = &para.runs;
            let typed = match format {
                Some(f) => authored(f.clone(), &old.format),
                None => {
                    let beside = [first.as_ref(), left.last(), right.first()];
                    let f = inherited(beside, (left, &right), &old.format);
                    if start == end {
                        outside_link(f, left, &right, &old.format)
                    } else {
                        f
                    }
                }
            };
            para.runs.push(Run {
                text: value.to_owned(),
                format: typed,
                picture: None,
            });
        }
        para.runs.extend(kept);
        para.runs.extend(right);
        para.runs = coalesce_runs(para.runs);
        let word_count = (self.word_count + paragraph_word_count(&para))
            .saturating_sub(paragraph_word_count(old));
        self.put_paragraphs(vec![(at, para)], text_bytes, word_count);
        Ok(start + value.len())
    }

    /// Change the alignment, the direction, the spacing or the style of a
    /// paragraph of a cell.
    pub fn format_cell_paragraph(
        &mut self,
        at: ParagraphAt,
        patch: &ParaFormatPatch,
    ) -> Result<()> {
        self.ensure_editable()?;
        if patch.list.is_some() || patch.level.is_some() {
            return Err(NO_LIST_IN_CELL);
        }
        let old = paragraph_at(&self.doc, at).ok_or("invalid selection")?;
        let mut para = old.clone();
        patch.apply_to(&mut para.format);
        if let Some(rtl) = patch.rtl {
            for run in &mut para.runs {
                run.format.bidi = Some(rtl)
            }
        }
        let turned = old.runs.iter().zip(&para.runs);
        let turned = turned
            .into_iter()
            .any(|(a, b)| a.format.bidi != b.format.bidi);
        if !turned && paragraphs::looks(&old.format) == paragraphs::looks(&para.format) {
            return Ok(());
        }
        self.put_paragraphs(vec![(at, para)], self.text_bytes, self.word_count);
        Ok(())
    }
}
