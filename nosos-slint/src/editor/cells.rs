// SPDX-License-Identifier: MPL-2.0
//! Paragraphs and lists in the cells of a table.
use super::*;

impl EditorController {
    /// Edit the paragraphs of the cell with the caret as those of a document.
    /// The caret goes to the place `edit` gives.
    pub(super) fn in_cell(
        &mut self,
        edit: impl FnOnce(&mut EditSession) -> Result<DocPos>,
    ) -> Result<()> {
        let (r, c, _) = self.cursor.cell.ok_or("invalid selection")?;
        let block = self.cursor.range.focus.block;
        let (next, marker) = self.edit.edit_cell(block, (r, c), |cell| {
            let next = edit(cell)?;
            let marker = match cell.document().blocks.get(next.block) {
                Some(Block::Paragraph(p)) => {
                    let marks = p.runs.iter().take_while(|r| r.format.generated_marker);
                    marks.map(|r| r.text.len()).sum()
                }
                _ => 0,
            };
            Ok((next, marker))
        })?;
        let cell = Some((r, c, next.block));
        // A list counts on from before the cell, so its numbers can be longer.
        // Or shorter: "ii." alone can be "v." in the document.
        let offset = next.offset.saturating_sub(marker) + self.marker_at(block, cell);
        self.cursor = Cursor::at(DocPos::new(block, offset));
        self.cursor.cell = cell;
        Ok(())
    }

    /// The line under or above another one at `x`. In a table that is one of the
    /// same cell, or of the cell in the next row, not of the cell beside it.
    pub(super) fn line_beyond(
        &self,
        from: (usize, usize),
        x: f32,
        down: bool,
    ) -> Option<(usize, usize)> {
        let step = |(page, line)| {
            if down {
                self.layout.next_line(page, line)
            } else {
                self.layout.prev_line(page, line)
            }
        };
        let row = |s: &BodyLine| (s.block, s.cell.map(|c| c.0));
        let here = self.body_line(from)?;
        let mut at = from;
        let first = loop {
            at = step(at)?;
            let line = self.body_line(at)?;
            if row(&line) != row(&here) || line.cell.is_none() {
                break line;
            }
            if line.cell.map(|c| c.1) == here.cell.map(|c| c.1) {
                return Some(at);
            }
        };
        let found = at;
        while let Some(line) = self.body_line(at).filter(|line| row(line) == row(&first)) {
            let Some((.., area)) = line.cell else { break };
            if (area.x..area.x + area.w).contains(&x) {
                return Some(at);
            }
            let Some(next) = step(at) else { break };
            at = next
        }
        Some(found)
    }

    /// Make the selected paragraphs items of a `bullet` or `decimal` list, or
    /// of none.
    pub(super) fn make_list(&mut self, kind: &str) -> Result<()> {
        self.change_list(nosos_core::edit::ListEdit::Toggle(kind))
    }

    pub(super) fn change_list(&mut self, edit: nosos_core::edit::ListEdit<'_>) -> Result<()> {
        tracing::debug!(in_table = self.cursor.cell.is_some(), "list edit");
        if self.has_cells() {
            return self.in_chosen_cells(|cell, all| cell.edit_list(0, all.focus.block, edit));
        }
        let (start, end) = self.cursor.range.ordered();
        self.keep_place(|e| match e.cursor.cell {
            Some((r, c, p)) => e
                .edit
                .edit_cell(end.block, (r, c), |cell| cell.edit_list(p, p, edit)),
            None => e.edit.edit_list(start.block, end.block, edit),
        })
    }

    /// Change paragraphs whose marks may come or go: the caret stays where it
    /// is in the text after them.
    pub(super) fn keep_place(
        &mut self,
        change: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let cell = self.cursor.cell;
        let ends = [self.cursor.range.anchor, self.cursor.range.focus];
        let before = ends.map(|pos| self.marker_at(pos.block, cell));
        change(self)?;
        let after = ends.map(|pos| self.marker_at(pos.block, cell));
        let range = &mut self.cursor.range;
        for (i, pos) in [&mut range.anchor, &mut range.focus]
            .into_iter()
            .enumerate()
        {
            pos.offset = pos.offset.saturating_sub(before[i]) + after[i]
        }
        self.cursor.forget();
        Ok(())
    }

    /// Enter: a new paragraph in the cell. In an item without text, the end of
    /// its list, as in Word.
    pub(super) fn enter_in_cell(&mut self, p: usize) -> Result<()> {
        let look = self.next_look();
        let (start, end) = self.cursor.range.ordered();
        let marker = self.marker_at(start.block, self.cursor.cell);
        if marker > 0 && self.text()?.len() == marker {
            return self.make_list("");
        }
        let [from, to] = [start, end].map(|pos| DocPos::new(p, pos.offset.max(marker)));
        self.in_cell(|cell| {
            let at = cell.delete_range(DocRange::new(from, to))?;
            cell.split_paragraph(at)
        })?;
        self.typing = look;
        Ok(())
    }
}
