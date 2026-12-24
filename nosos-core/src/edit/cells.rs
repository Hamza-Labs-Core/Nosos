// SPDX-License-Identifier: MPL-2.0
//! The text in a table cell and how it looks. One change is one undo step.
use super::replace::paragraph_at;
use super::*;
use std::ops::Range;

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
    /// The paragraphs of a cell as a document.
    pub(super) fn inside(&self, paragraphs: &[Paragraph]) -> EditSession {
        let paragraphs = paragraphs.iter().cloned();
        EditSession::from_document(Document {
            blocks: paragraphs.map(|p| Block::Paragraph(Box::new(p))).collect(),
            lists: self.doc.lists.clone(),
            styles: self.doc.styles.clone(),
            has_revisions: self.doc.has_revisions,
            directed_runs: self.doc.directed_runs,
            ..Default::default()
        })
    }

    /// Edit the paragraphs of a cell as if they were all of a document, so what
    /// works on the page works in a cell too. One step to undo.
    pub fn edit_cell<T>(
        &mut self,
        block: usize,
        (row, col): (usize, usize),
        edit: impl FnOnce(&mut EditSession) -> Result<T>,
    ) -> Result<T> {
        self.ensure_editable()?;
        let cell = match self.doc.blocks.get(block) {
            Some(Block::Table(rows)) => rows.get(row).and_then(|r| r.get(col)),
            _ => None,
        };
        let cell = cell.ok_or("table cell out of bounds")?;
        let list = |p: &Paragraph| p.format.list.clone();
        let mut lists: Vec<_> = cell.paragraphs.iter().map(list).collect();
        let mut inside = self.inside(&cell.paragraphs);
        let out = edit(&mut inside)?;
        if inside.revision == 0 {
            return Ok(out);
        }
        let edited = inside.doc.blocks.into_iter().map(|block| match block {
            Block::Paragraph(p) => Ok(*p),
            _ => Err("select text without crossing a table"),
        });
        let edited = edited.collect::<Result<Vec<_>>>()?;
        lists.extend(edited.iter().map(list));
        lists.retain(|list| !list.is_empty());
        let bytes = |all: &[Paragraph]| all.iter().map(paragraph_text_bytes).sum::<usize>();
        if self.text_bytes - bytes(&cell.paragraphs) + bytes(&edited) > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        let old_blocks = vec![self.doc.blocks[block].clone()];
        let (old_text_bytes, old_word_count) = (self.text_bytes, self.word_count);
        self.break_typing_coalesce();
        let doc = self.doc_mut();
        doc.lists = inside.doc.lists;
        doc.styles = inside.doc.styles;
        if let Some(Block::Table(rows)) = doc.blocks.get_mut(block) {
            rows[row][col].paragraphs = edited
        }
        // The numbers go on over the whole document.
        let markers = relabel_list_markers(doc, &lists, block..block + 1);
        self.text_bytes = document_text_bytes(&self.doc);
        self.word_count = document_word_count(&self.doc);
        self.record_change(
            UndoPayload::Blocks {
                start: block,
                old_blocks,
                new_len: 1,
                old_sections: None,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
        Ok(out)
    }

    /// Whether these two paragraphs of a cell, one after the other, can become
    /// one: not when a table inside the cell begins or ends between them.
    pub fn joins_in_cell(&self, at: ParagraphAt) -> bool {
        let Some((r, c, p)) = at.1 else { return false };
        let inner = |p: usize| {
            Some(
                paragraph_at(&self.doc, (at.0, Some((r, c, p))))?
                    .format
                    .inner,
            )
        };
        inner(p).is_some() && inner(p) == inner(p + 1)
    }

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
        // The mark of an item follows its text, if it has any.
        let marked = mark::has_text(&para.runs);
        for run in &mut middle {
            if !(marked && run.format.generated_marker) {
                patch.apply_to(&mut run.format)
            }
        }
        runs.extend(middle);
        runs.extend(right);
        let runs = coalesce_runs(runs);
        if same_runs(&runs, &para.runs) {
            return Ok(());
        }
        let format = para.format.clone();
        let mut para = Paragraph { format, runs };
        mark::dress(&mut para, &self.doc.lists, Some(patch));
        self.put_paragraphs(vec![(at, para)], self.text_bytes, self.word_count);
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
        self.write_in_cell(at, part, value, format, false)
    }

    /// Delete words of a paragraph of a cell that nobody selected. A drawing
    /// between them stays, at the place where they were.
    pub fn delete_cell_words(&mut self, at: ParagraphAt, part: Range<usize>) -> Result<usize> {
        self.write_in_cell(at, part, "", None, true)
    }

    fn write_in_cell(
        &mut self,
        at: ParagraphAt,
        part: Range<usize>,
        value: &str,
        format: Option<&Format>,
        keep_drawings: bool,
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
        let stays = mark::has_text(&left) || mark::has_text(&right);
        let new_text = !stays && (format.is_some() || !mark::has_text(&old.runs));
        let mut para = Paragraph {
            format: old.format.clone(),
            runs: left,
        };
        cut_graphics(&mut para, start..end, kept_bytes, keep_drawings);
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
        if new_text && mark::has_text(&para.runs) {
            mark::dress(&mut para, &self.doc.lists, None)
        }
        let word_count = (self.word_count + paragraph_word_count(&para))
            .saturating_sub(paragraph_word_count(old));
        self.put_paragraphs(vec![(at, para)], text_bytes, word_count);
        Ok(start + value.len())
    }

    /// Change the alignment, the direction, the spacing or the style of a
    /// paragraph of a cell. For a list, see [`set_list`](Self::set_list).
    pub fn format_cell_paragraph(
        &mut self,
        at: ParagraphAt,
        patch: &ParaFormatPatch,
    ) -> Result<()> {
        self.ensure_editable()?;
        let old = paragraph_at(&self.doc, at).ok_or("invalid selection")?;
        let mut para = old.clone();
        patch.apply_to(&mut para.format);
        if patch.heading.is_some() {
            mark::plain(&mut para, &self.doc.lists)
        }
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
