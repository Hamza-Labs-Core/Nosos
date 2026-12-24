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

    /// Make the paragraph of a cell with the caret an item of a `bullet` or
    /// `decimal` list, or of none.
    pub(super) fn list_in_cell(&mut self, kind: &str) -> Result<()> {
        let Some((r, c, p)) = self.cursor.cell else {
            return Ok(());
        };
        let block = self.cursor.range.focus.block;
        let before = self.marker_at(block, self.cursor.cell);
        self.edit
            .edit_cell(block, (r, c), |cell| cell.set_list(p, p, kind))?;
        let after = self.marker_at(block, self.cursor.cell);
        for pos in [&mut self.cursor.range.anchor, &mut self.cursor.range.focus] {
            pos.offset = pos.offset.saturating_sub(before) + after
        }
        self.cursor.visual = None;
        Ok(())
    }

    /// Enter: a new paragraph in the cell. In an item without text, the end of
    /// its list, as in Word.
    pub(super) fn enter_in_cell(&mut self, p: usize) -> Result<()> {
        let (start, end) = self.cursor.range.ordered();
        let marker = self.marker_at(start.block, self.cursor.cell);
        if marker > 0 && self.text()?.len() == marker {
            return self.list_in_cell("");
        }
        let [from, to] = [start, end].map(|pos| DocPos::new(p, pos.offset.max(marker)));
        self.in_cell(|cell| {
            if from != to {
                cell.delete_range(DocRange::new(from, to))?;
            }
            cell.split_paragraph(from)
        })?;
        self.typing = None;
        Ok(())
    }
}
