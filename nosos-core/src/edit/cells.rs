// SPDX-License-Identifier: MPL-2.0
//! Formatting of the text in a table cell. One change is one undo step.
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
        let looks = |f: &Format| {
            (
                (f.bidi, f.rtl, f.align.clone(), f.heading),
                (f.keep, f.page_break, f.indent, f.spacing),
            )
        };
        let turned = old.runs.iter().zip(&para.runs);
        let turned = turned
            .into_iter()
            .any(|(a, b)| a.format.bidi != b.format.bidi);
        if !turned && looks(&old.format) == looks(&para.format) {
            return Ok(());
        }
        self.put_paragraphs(vec![(at, para)], self.text_bytes, self.word_count);
        Ok(())
    }
}
