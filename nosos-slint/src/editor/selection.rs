// SPDX-License-Identifier: MPL-2.0
//! Selection endpoints use logical UTF-8 positions. Only rectangular selection
//! needs visual order, and it uses the same shaped caret pairs as navigation.
use super::*;
use nosos_core::edit::{Formatting, ParagraphAt, TextPart};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    pub at: ParagraphAt,
    pub bytes: Range<usize>,
}
pub(super) type Pieces = Arc<[Piece]>;
pub(super) type Snapshot = (Cursor, Pieces);

#[derive(Default)]
pub(super) struct Gesture {
    pub add: Option<(Cursor, Pieces)>,
    pub corner: Option<(usize, f32, f32)>,
}

fn len(p: &Paragraph) -> usize {
    p.runs.iter().map(|r| r.text.len()).sum()
}

fn normalize(mut pieces: Vec<Piece>) -> Pieces {
    pieces.sort_unstable_by_key(|p| (p.at, p.bytes.start));
    pieces.dedup_by(|next, prev| {
        if prev.at != next.at || next.bytes.start > prev.bytes.end {
            return false;
        }
        prev.bytes.end = prev.bytes.end.max(next.bytes.end);
        true
    });
    pieces.into()
}

impl Cursor {
    pub(super) fn start_cell(self) -> Option<(usize, usize, usize)> {
        if self.range.anchor.block == self.range.focus.block {
            self.cell
        } else {
            self.origin
        }
    }
}

impl EditorController {
    pub(super) fn multiple(&self) -> bool {
        self.cursor.multi
            || self.cursor.range.anchor.block != self.cursor.range.focus.block
                && (self.cursor.cell.is_some() || self.cursor.origin.is_some() || {
                    let (a, b) = self.cursor.range.ordered();
                    self.edit
                        .document()
                        .blocks
                        .get(a.block..=b.block)
                        .is_some_and(|blocks| blocks.iter().any(|b| matches!(b, Block::Table(_))))
                })
    }

    pub(super) fn pieces(&self) -> Pieces {
        if self.cursor.multi {
            return self.pieces.clone();
        }
        let (a, b) = self.cursor.range.ordered();
        if a == b {
            return Pieces::default();
        }
        if a.block == b.block {
            return Arc::from([Piece {
                at: (a.block, self.cursor.cell),
                bytes: a.offset..b.offset,
            }]);
        }
        let mut from = self.cursor.start_cell();
        let mut to = self.cursor.cell;
        if a != self.cursor.range.anchor {
            std::mem::swap(&mut from, &mut to);
        }
        self.edit
            .selection_paragraphs()
            .filter_map(|(at, p)| {
                if at < (a.block, from) || at > (b.block, to) {
                    return None;
                }
                let lo = if at == (a.block, from) { a.offset } else { 0 };
                let hi = if at == (b.block, to) {
                    b.offset
                } else {
                    len(p)
                };
                Some(Piece { at, bytes: lo..hi })
            })
            .collect()
    }

    /// Where fields are looked for: what is selected, in the text and in
    /// cells, or else the caret.
    pub(super) fn field_parts(&self) -> Vec<TextPart> {
        if let Some((block, cells)) = self.chosen_cells() {
            let rows = self.edit.table(block);
            let inside = |(r, c): (usize, usize)| {
                let cell = rows.and_then(|rows| rows.get(r)?.get(c));
                let paragraphs = cell.map_or(&[][..], |cell| &cell.paragraphs[..]);
                let paragraphs = paragraphs.iter().enumerate();
                paragraphs.map(move |(i, p)| ((block, Some((r, c, i))), 0..len(p)))
            };
            return cells.into_iter().flat_map(inside).collect();
        }
        let pieces = self.pieces();
        if pieces.is_empty() {
            let caret = self.cursor.range.focus;
            let at = (caret.block, self.cursor.cell);
            return vec![(at, caret.offset..caret.offset)];
        }
        let parts = pieces.iter().map(|p| (p.at, p.bytes.clone()));
        parts.collect()
    }

    /// Update the fields there. The selection stays on the same text.
    pub(super) fn update_fields(&mut self, file: &str, ar: bool) -> Result<()> {
        let mut parts = self.field_parts();
        if self.edit.field_code_at(&parts).is_none() {
            return Err("no document field");
        }
        let range = self.cursor.range;
        let mut ends = [
            (
                (range.anchor.block, self.cursor.start_cell()),
                range.anchor.offset,
            ),
            ((range.focus.block, self.cursor.cell), range.focus.offset),
        ];
        self.edit
            .update_fields_at(&mut parts, &mut ends, file, ar)?;
        self.cursor.range.anchor.offset = ends[0].1;
        self.cursor.range.focus.offset = ends[1].1;
        if self.cursor.multi {
            let parts = parts.into_iter();
            self.pieces = normalize(parts.map(|(at, bytes)| Piece { at, bytes }).collect());
        }
        Ok(())
    }

    pub(super) fn selected_paragraph(&self, at: ParagraphAt) -> Result<&Paragraph> {
        match (self.edit.document().blocks.get(at.0), at.1) {
            (Some(Block::Paragraph(p)), None) => Ok(p),
            (Some(Block::Table(rows)), Some((r, c, i))) => rows
                .get(r)
                .and_then(|row| row.get(c))
                .and_then(|cell| cell.paragraphs.get(i))
                .ok_or("invalid selection"),
            _ => Err("invalid selection"),
        }
    }

    /// Check the union before changing any paragraph. The pieces are sorted
    /// and touching ranges have already been combined by normalize.
    pub(super) fn selection_takes_field(&self) -> Result<bool> {
        let pieces = self.pieces();
        for group in pieces.chunk_by(|a, b| a.at == b.at) {
            let p = self.selected_paragraph(group[0].at)?;
            if caret::takes_a_field(p, |run| {
                let i = group.partition_point(|piece| piece.bytes.end <= run.start);
                group.get(i).is_some_and(|piece| {
                    piece.bytes.start <= run.start && run.end <= piece.bytes.end
                })
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn apply_pieces(
        &mut self,
        mut apply: impl FnMut(&mut EditSession, DocRange) -> Result<()>,
    ) -> Result<()> {
        let pieces = self.pieces();
        self.edit.edit_together(|edit| {
            for piece in pieces.iter().rev() {
                let (b, cell) = piece.at;
                let range = |i| {
                    DocRange::new(
                        DocPos::new(i, piece.bytes.start),
                        DocPos::new(i, piece.bytes.end),
                    )
                };
                if let Some((r, c, p)) = cell {
                    edit.edit_cell(b, (r, c), |inside| apply(inside, range(p)))?;
                } else {
                    apply(edit, range(b))?;
                }
            }
            Ok(())
        })
    }

    /// Several disjoint ranges can share a paragraph. Move it once, and
    /// preserve text offsets when a generated number changes width in bytes.
    pub(super) fn indent_pieces(&mut self, increase: bool, lists_only: bool) -> Result<()> {
        use nosos_core::edit::ListEdit;
        let pieces = self.pieces();
        let marker = |at: ParagraphAt| self.marker_at(at.0, at.1);
        let before: Vec<_> = pieces.iter().map(|p| marker(p.at)).collect();
        let ends = [
            (self.cursor.range.anchor.block, self.cursor.start_cell()),
            (self.cursor.range.focus.block, self.cursor.cell),
        ];
        let old = ends.map(marker);
        let patch = ParaFormatPatch {
            start_by: Some(if increase { 36. } else { -36. }),
            ..Default::default()
        };
        let level = if increase {
            ListEdit::Indent
        } else {
            ListEdit::Outdent
        };
        let apply = |session: &mut EditSession, index: usize| {
            let Some(Block::Paragraph(p)) = session.document().blocks.get(index) else {
                return Err("invalid selection");
            };
            if !list_kind(session.document(), p).is_empty() {
                session.edit_list(index, index, level)
            } else if lists_only {
                Ok(())
            } else {
                session.apply_paragraph_format(index, index, &patch)
            }
        };
        self.edit.edit_together(|edit| {
            for group in pieces.chunk_by(|a, b| a.at == b.at) {
                let (block, cell) = group[0].at;
                if let Some((r, c, i)) = cell {
                    edit.edit_cell(block, (r, c), |inside| apply(inside, i))?;
                } else {
                    apply(edit, block)?;
                }
            }
            Ok(())
        })?;
        let shift = |offset: usize, was: usize, at: ParagraphAt| {
            let now = self.marker_at(at.0, at.1);
            if offset == 0 || was == now {
                offset
            } else {
                offset.saturating_sub(was) + now
            }
        };
        let mut range = self.cursor.range;
        range.anchor.offset = shift(range.anchor.offset, old[0], ends[0]);
        range.focus.offset = shift(range.focus.offset, old[1], ends[1]);
        if self.cursor.multi {
            let mut moved = pieces.to_vec();
            for (piece, was) in moved.iter_mut().zip(before) {
                piece.bytes =
                    shift(piece.bytes.start, was, piece.at)..shift(piece.bytes.end, was, piece.at);
            }
            self.pieces = moved.into();
        }
        self.cursor.range = range;
        self.cursor.forget();
        Ok(())
    }

    pub(super) fn change_selected_case(
        &mut self,
        mode: nosos_core::edit::ChangeCase,
    ) -> Result<()> {
        let mut pieces = self.pieces().to_vec();
        // Work backwards so Unicode expansions leave earlier offsets valid.
        self.edit.edit_together(|edit| {
            for part in pieces.iter_mut().rev().filter(|p| !p.bytes.is_empty()) {
                let (block, cell) = part.at;
                let range = DocRange::new(
                    DocPos::new(block, part.bytes.start),
                    DocPos::new(block, part.bytes.end),
                );
                part.bytes.end = edit.change_case(range, cell, mode)?.focus.offset;
            }
            Ok(())
        })?;
        if self.cursor.multi {
            let mut shift = 0isize;
            let mut previous = None;
            for (part, old) in pieces.iter_mut().zip(self.pieces.iter()) {
                if previous != Some(part.at) {
                    shift = 0;
                }
                previous = Some(part.at);
                let delta = part.bytes.end as isize - old.bytes.end as isize;
                part.bytes.start = part.bytes.start.saturating_add_signed(shift);
                part.bytes.end = part.bytes.end.saturating_add_signed(shift);
                shift += delta;
            }
            if let Some(first) = pieces.first() {
                self.cursor = Cursor::at(DocPos::new(first.at.0, first.bytes.end));
                self.cursor.range.anchor.offset = first.bytes.start;
                self.cursor.cell = first.at.1;
                self.cursor.multi = true;
                self.pieces = pieces.into();
            }
        } else if let Some(last) = pieces.last() {
            let range = &mut self.cursor.range;
            if range.anchor.block > range.focus.block {
                range.anchor.offset = last.bytes.end;
            } else {
                range.focus.offset = last.bytes.end;
            }
        }
        Ok(())
    }

    pub(super) fn replace_pieces(&mut self, value: &str) -> Result<()> {
        let pieces = self.pieces();
        let Some(first) = pieces.first() else {
            return Ok(());
        };
        if !self.cursor.multi && first.bytes.start == 0 {
            let last = pieces.last().ok_or("invalid selection")?;
            let whole = {
                let mut all = self.edit.selection_paragraphs();
                all.next().is_some_and(|(at, _)| at == first.at)
                    && all
                        .last()
                        .is_some_and(|(at, p)| at == last.at && len(p) == last.bytes.end)
            };
            if whole {
                let mut next = DocPos::new(0, 0);
                let typing = self.typing.clone();
                self.edit.edit_together(|edit| {
                    for block in (0..edit.block_count()).rev() {
                        if edit.table(block).is_some() {
                            edit.delete_table(block)?;
                        }
                    }
                    let mut body = edit.selection_paragraphs();
                    let (start, p) = body.next().ok_or("invalid selection")?;
                    let (end, q) = body.last().unwrap_or((start, p));
                    let range = DocRange::new(DocPos::new(start.0, 0), DocPos::new(end.0, len(q)));
                    next = edit.replace_selection(range, value, typing.as_ref())?;
                    Ok(())
                })?;
                self.cursor = Cursor::at(next);
                return Ok(());
            }
        }
        let mut left = pieces.len();
        let mut next = DocPos::new(
            first.at.1.map_or(first.at.0, |cell| cell.2),
            first.bytes.start,
        );
        let typing = self.typing.clone();
        self.apply_pieces(|edit, range| {
            left -= 1;
            if left == 0 && !value.is_empty() {
                next = edit.replace_selection(range, value, typing.as_ref())?;
            } else if !range.is_collapsed() {
                let at = edit.delete_range(range)?;
                if left == 0 {
                    next = at;
                }
            }
            Ok(())
        })?;
        self.cursor = Cursor::at(next);
        if let Some((r, c, _)) = first.at.1 {
            self.cursor.cell = Some((r, c, next.block));
            self.cursor.range = DocRange::collapsed(DocPos::new(first.at.0, next.offset));
        }
        Ok(())
    }

    pub(super) fn select_document(&mut self) -> Result<()> {
        let mut all = self.edit.selection_paragraphs();
        let (first, p) = all.next().ok_or("invalid selection")?;
        let (last, q) = all.last().unwrap_or((first, p));
        let end = len(q);
        if first.0 == last.0 && first.1.is_some() {
            return self.choose_table(first.0);
        }
        self.cursor = Cursor {
            range: DocRange::new(DocPos::new(first.0, 0), DocPos::new(last.0, end)),
            origin: first.1,
            cell: last.1,
            ..Cursor::default()
        };
        self.viewed = None;
        self.typing = None;
        self.edit.break_typing_coalesce();
        Ok(())
    }

    pub(super) fn similar(&mut self) -> Result<()> {
        let f = self.run()?;
        let first = self.pieces();
        let base = match first.first() {
            Some(piece) => self.selected_paragraph(piece.at)?,
            None => self.paragraph()?,
        };
        let mut found = vec![];
        for (at, p) in self.edit.selection_paragraphs() {
            if !Formatting::matches_paragraph(&base.format, &p.format) {
                continue;
            }
            let mut offset = 0;
            for r in &p.runs {
                let start = offset;
                offset += r.text.len();
                if start < offset
                    && !r.format.generated_marker
                    && r.picture.is_none()
                    && r.format.object == 0
                    && Formatting::matches_text(&f, &r.format)
                {
                    found.push(Piece {
                        at,
                        bytes: start..offset,
                    });
                }
            }
        }
        let found = normalize(found);
        if let Some(p) = found.first() {
            self.cursor = Cursor::at(DocPos::new(p.at.0, p.bytes.end));
            self.cursor.cell = p.at.1;
            self.cursor.range.anchor.offset = p.bytes.start;
            self.cursor.similar = true;
            self.cursor.multi = true;
            self.pieces = found;
            self.typing = None;
            self.viewed = None;
            self.edit.break_typing_coalesce();
        }
        Ok(())
    }

    pub(super) fn corner(&self) -> Option<(usize, f32, f32)> {
        let row = self.current()?;
        let src = self.body_line(row)?;
        let b = self.line(&src).bounds;
        Some((row.0, b.x + self.caret_x(), b.y + b.h / 2.))
    }

    pub(super) fn rectangle(&mut self, to: (usize, f32, f32)) {
        let Some(from) = self.gesture.corner else {
            return;
        };
        let (top, bottom) = if (from.0, from.2) < (to.0, to.2) {
            (from, to)
        } else {
            (to, from)
        };
        let xs = from.1.min(to.1)..from.1.max(to.1);
        let mut pieces = vec![];
        for page in top.0..=bottom.0 {
            for src in self.layout.page_lines(page) {
                let l = self.line(src);
                let b = l.bounds;
                if (page == top.0 && b.y + b.h < top.2)
                    || (page == bottom.0 && b.y > bottom.2)
                    || b.x > xs.end
                    || b.x + b.w < xs.start
                {
                    continue;
                }
                let at = (src.block, src.cell.map(|(r, c, p, _)| (r, c, p)));
                let marker = self.marker_at(at.0, at.1);
                let skip = usize::from(l.line.rtl) * (l.line.carets.len() % 2);
                for pair in l.line.carets[skip..].chunks(2) {
                    let [a, z] = pair else { continue };
                    if a.x == z.x || !xs.contains(&(b.x + (a.x + z.x) / 2.)) {
                        continue;
                    }
                    let bytes = a.byte.min(z.byte)..a.byte.max(z.byte);
                    if bytes.start >= marker && !bytes.is_empty() {
                        pieces.push(Piece { at, bytes });
                    }
                }
            }
        }
        self.pieces = normalize(pieces);
        self.cursor.multi = true;
        self.cursor.cells = None;
    }

    pub(super) fn pointer(&mut self, page: usize, x: f32, y: f32, mode: &str) -> Result<()> {
        self.gesture = Gesture::default();
        let old = self.pieces();
        self.hit(page, x, y, false)?;
        if self.has_cells() || self.has_picture() {
            return Ok(());
        }
        if mode == "rectangle" {
            self.gesture.corner = Some((page, x, y));
        } else {
            let at = self.cursor.range.focus;
            self.gesture.add = Some((self.cursor, old.clone()));
            let mut pieces = old.to_vec();
            if let Some((start, word)) = self
                .text()?
                .unicode_word_indices()
                .find(|(i, w)| *i <= at.offset && at.offset < i + w.len())
            {
                pieces.push(Piece {
                    at: (at.block, self.cursor.cell),
                    bytes: start..start + word.len(),
                });
                self.cursor.range = DocRange::new(
                    DocPos::new(at.block, start),
                    DocPos::new(at.block, start + word.len()),
                );
            }
            self.pieces = normalize(pieces);
            self.cursor.multi = !self.pieces.is_empty();
        }
        Ok(())
    }

    pub(super) fn drag(&mut self, page: usize, x: f32, y: f32, extend: bool) -> Result<()> {
        if !extend {
            self.gesture = Gesture::default();
        }
        if let Some((anchor, _)) = &self.gesture.add {
            self.cursor = *anchor;
        }
        self.hit(page, x, y, extend)?;
        if let Some((_, old)) = &self.gesture.add {
            let mut pieces = old.to_vec();
            pieces.extend_from_slice(&self.pieces());
            self.pieces = normalize(pieces);
            self.cursor.multi = !self.pieces.is_empty();
        } else if self.gesture.corner.is_some() {
            self.rectangle((page, x, y));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nosos_core::write::write_odt;

    fn document() -> EditorController {
        let mut edit = EditSession::new_blank(false);
        edit.replace_selection(DocRange::collapsed(DocPos::new(0, 0)), "one\ntwo", None)
            .unwrap();
        edit.insert_table(0, 1, 2).unwrap();
        edit.set_cell_text(1, 0, 0, "عربي").unwrap();
        edit.set_cell_text(1, 0, 1, "ABC").unwrap();
        let bytes = write_docx(edit.document()).unwrap();
        EditorController::new(EditSession::open(&bytes).unwrap(), None).unwrap()
    }

    #[test]
    fn disjoint_text_highlights_separately_but_indents_once() {
        let mut edit = EditSession::new_blank(true);
        edit.insert_text(DocPos::new(0, 0), "aa gap bb", None, false)
            .unwrap();
        let mut e = EditorController::new(edit, None).unwrap();
        let at = (0, None);
        e.pieces = normalize(vec![Piece { at, bytes: 0..2 }, Piece { at, bytes: 7..9 }]);
        e.cursor.multi = true;
        e.transact(|e| e.format("highlight", "ffff00")).unwrap();
        let p = e.selected_paragraph(at).unwrap();
        assert_eq!(
            p.runs
                .iter()
                .map(|r| r.format.highlight)
                .collect::<Vec<_>>(),
            [Some([255, 255, 0]), None, Some([255, 255, 0])]
        );
        e.transact(|e| e.format("indent", "")).unwrap();
        assert_eq!(e.selected_paragraph(at).unwrap().format.indent[0], 36.);
        assert!(e.edit.undo());
        assert_eq!(e.selected_paragraph(at).unwrap().format.indent[0], 0.);
    }

    #[test]
    fn list_tab_skips_plain_cells_and_toolbar_moves_them() {
        let mut e = document();
        for block in [0, 2] {
            e.edit.set_list(block, block, "bullet").unwrap();
        }
        let mut e = EditorController::new(e.edit, None).unwrap();
        e.select_document().unwrap();
        e.transact(|e| e.format("list-indent", "")).unwrap();
        for (at, p) in e.edit.selection_paragraphs() {
            if at.1.is_some() {
                assert_eq!(p.format.indent[0], 0.);
            } else {
                assert_eq!(p.format.level, 1);
            }
        }
        e.transact(|e| e.format("list-outdent", "")).unwrap();
        assert!(e
            .edit
            .selection_paragraphs()
            .all(|(_, p)| p.format.level == 0));
        e.transact(|e| e.format("indent", "")).unwrap();
        assert!(e
            .edit
            .selection_paragraphs()
            .all(|(_, p)| p.format.indent[0] >= 36.));
        assert!(e.edit.undo());
        assert!(e
            .edit
            .selection_paragraphs()
            .all(|(_, p)| p.format.level == 0));
    }

    #[test]
    fn ruler_tabs_cross_a_table_in_one_undo_step() {
        let mut e = document();
        e.select_document().unwrap();
        let stops = |editor: &EditorController| {
            editor
                .edit
                .selection_paragraphs()
                .map(|(_, p)| p.format.tab_stops.clone())
                .collect::<Vec<_>>()
        };
        let before = stops(&e);
        e.transact(|e| e.ruler_edit("set|72|3|1")).unwrap();
        let after = stops(&e);
        assert_eq!(after.len(), 4);
        assert!(after.iter().all(|tabs| tabs
            .as_ref()
            .is_some_and(|t| t.iter().any(|s| s.position == 72.))));
        assert!(e.edit.undo());
        assert_eq!(stops(&e), before);
        assert!(e.edit.redo());
        assert_eq!(stops(&e), after);
    }

    #[test]
    fn table_between_paragraphs_is_part_of_the_same_edit() {
        let mut e = document();
        e.select_document().unwrap();
        assert_eq!(e.pieces().len(), 4);
        e.transact(|e| e.format("bold", "")).unwrap();
        assert!(e
            .edit
            .selection_paragraphs()
            .all(|(_, p)| p.runs.iter().all(|r| r.format.bold)));
        let doc = e.edit.document();
        for bytes in [write_docx(doc).unwrap(), write_odt(doc).unwrap()] {
            let reopened = EditSession::open(&bytes).unwrap();
            assert_eq!(
                reopened.table(1).unwrap()[0][0].paragraphs[0].runs[0].text,
                "عربي"
            );
        }
        let fragment = e.fragment(true).unwrap();
        assert!(matches!(&fragment.blocks[1],Block::Table(rows) if rows[0].len()==2));
        e.transact(|e| e.erase(false, false)).unwrap();
        assert_eq!(e.edit.block_count(), 1);
        let saved = write_docx(e.edit.document()).unwrap();
        assert!(EditSession::open(&saved).unwrap().table(1).is_none());
        assert!(e.edit.undo());
        assert!(e.edit.table(1).is_some());
        assert!(e.edit.undo());
        assert!(
            !e.edit.table(1).unwrap()[0][0].paragraphs[0].runs[0]
                .format
                .bold
        );
        assert!(e.edit.redo());
        assert!(e.edit.redo());
        assert_eq!(e.edit.block_count(), 1);
    }

    #[test]
    fn cross_table_copy_and_cut_follow_hidden_text_visibility() {
        let mut e = document();
        e.select_document().unwrap();
        e.transact(|e| e.format("hidden", "")).unwrap();
        assert!(matches!(e.fragment(true), Err(HIDDEN_CUT)));
        let visible = e.fragment(false).unwrap();
        assert!(EditSession::from_document(visible)
            .selection_paragraphs()
            .all(|(_, p)| p.runs.is_empty()));
        e.show_hidden = true;
        assert!(e.fragment(true).is_ok());
    }

    #[test]
    fn backwards_into_cell_preserves_the_unselected_prefix() {
        let mut e = document();
        e.cursor = Cursor {
            range: DocRange::new(DocPos::new(2, 2), DocPos::new(1, "عر".len())),
            cell: Some((0, 0, 0)),
            ..Default::default()
        };
        let pieces = e.pieces();
        assert_eq!(pieces.len(), 3);
        assert_eq!(pieces[0].bytes, "عر".len().."عربي".len());
        e.transact(|e| e.erase(true, false)).unwrap();
        assert_eq!(e.text().unwrap(), "عر");
        assert_eq!(e.edit.paragraph_text(2).unwrap(), "o");
        assert!(e.edit.undo());
        assert_eq!(e.edit.paragraph_text(2).unwrap(), "two");
    }

    #[test]
    fn rectangle_uses_the_same_columns_on_each_line() {
        let mut edit = EditSession::new_blank(false);
        edit.replace_selection(DocRange::collapsed(DocPos::new(0, 0)), "abc\nabc", None)
            .unwrap();
        let mut e = EditorController::new(edit, None).unwrap();
        e.cursor = Cursor::at(DocPos::new(0, 1));
        e.gesture.corner = e.corner();
        e.cursor = Cursor::at(DocPos::new(1, 2));
        e.rectangle(e.corner().unwrap());
        assert_eq!(
            e.pieces()
                .iter()
                .map(|p| p.bytes.clone())
                .collect::<Vec<_>>(),
            [1..2, 1..2]
        );
        e.transact(|e| e.erase(false, false)).unwrap();
        assert_eq!(e.edit.full_text(), "ac\nac");
        assert!(e.edit.undo());
        assert_eq!(e.edit.full_text(), "abc\nabc");
    }

    #[test]
    fn overlapping_additions_merge_without_selecting_the_gap() {
        let at = (0, None);
        let pieces = normalize(vec![
            Piece { at, bytes: 7..9 },
            Piece { at, bytes: 1..4 },
            Piece { at, bytes: 0..2 },
        ]);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].bytes, 0..4);
        assert_eq!(pieces[1].bytes, 7..9);
    }

    #[test]
    fn case_conversion_moves_later_pieces_in_the_same_paragraph() {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "ı gap abc", None, false)
            .unwrap();
        let mut e = EditorController::new(edit, None).unwrap();
        let at = (0, None);
        e.pieces = normalize(vec![Piece { at, bytes: 0..2 }, Piece { at, bytes: 7..10 }]);
        e.cursor.multi = true;
        e.transact(|e| e.change_selected_case(nosos_core::edit::ChangeCase::Upper))
            .unwrap();
        assert_eq!(e.text().unwrap(), "I gap ABC");
        assert_eq!(e.pieces[1].bytes, 6..9);
        assert!(e.edit.undo());
        assert_eq!(e.text().unwrap(), "ı gap abc");
    }

    #[test]
    fn similar_runs_are_disjoint_and_delete_together() {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "aa gap bb", None, false)
            .unwrap();
        for start in [0, 7] {
            let r = DocRange::new(DocPos::new(0, start), DocPos::new(0, start + 2));
            edit.apply_run_format(
                r,
                &RunFormatPatch {
                    bold: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let mut e = EditorController::new(edit, None).unwrap();
        e.cursor = Cursor::at(DocPos::new(0, 1));
        e.similar().unwrap();
        assert_eq!(e.pieces().len(), 2);
        e.transact(|e| e.erase(false, false)).unwrap();
        assert_eq!(e.text().unwrap(), " gap ");
        assert!(e.edit.undo());
        assert_eq!(e.text().unwrap(), "aa gap bb");
        assert!(e.edit.redo());
        assert_eq!(e.text().unwrap(), " gap ");
    }
}
