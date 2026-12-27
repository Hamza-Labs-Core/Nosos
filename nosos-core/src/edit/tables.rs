// SPDX-License-Identifier: MPL-2.0
//! Adding, deleting and moving the rows and columns of a table. Each is one
//! step to undo, and cells merged across several of them stay whole.
use super::*;
use crate::table::{self, Rows};
use std::ops::Range;

/// A table has no more columns than Word gives it.
const MOST_COLUMNS: usize = 63;
/// What a table may hold after rows or columns were added.
const MOST_CELLS: usize = 50_000;
const TOO_LARGE: &str = "invalid table dimensions";
const NO_TABLE: &str = "expected table";
/// The columns of a table whose rows start or end at different places.
pub const UNEVEN: &str = "columns of an uneven table do not move";

impl EditSession {
    /// Extend the prefix through the selection, or remove it from here down.
    pub fn toggle_table_header(&mut self, block: usize, down: Range<usize>) -> Result<()> {
        let rows = self.rows_at(block)?;
        if down.is_empty() || down.end > rows.len() {
            return Err(TOO_LARGE);
        }
        let group = table::whole_rows(rows, down);
        let end = if group.end <= table::header_rows(rows) {
            group.start
        } else {
            group.end
        };
        self.change_table(block, |rows| {
            for (i, row) in rows.iter_mut().enumerate() {
                for cell in row {
                    cell.header_row = i < end;
                }
            }
        })
    }

    /// Apply one undoable change to a rectangular selection of grid cells.
    pub fn format_table(
        &mut self,
        block: usize,
        down: Range<usize>,
        wide: Range<usize>,
        change: table::TableFormat,
    ) -> Result<()> {
        use table::TableFormat::*;
        let rows = self.rows_at(block)?;
        if down.is_empty()
            || down.end > rows.len()
            || wide.is_empty()
            || wide.end > table::columns(rows)
        {
            return Err(TOO_LARGE);
        }
        self.change_table(block, |rows| {
            for c in rows.iter_mut().flatten() {
                if c.origin.look.is_none() {
                    c.origin.dress.sides = c.sides.map(Some);
                    if c.mirrored {
                        c.origin.dress.sides.swap(1, 3);
                    }
                    c.origin.dress.fill = c.fill.map(Some);
                }
            }
            if let Style(style) = change {
                style.apply(rows);
            }
            for (i, row) in rows.iter_mut().enumerate() {
                for c in row {
                    let a = c.column;
                    let b = a + c.span.max(1);
                    let across = a < wide.end && b > wide.start;
                    let inside = down.contains(&i) && across;
                    match change {
                        Direction(rtl) => c.mirrored = rtl,
                        Shade(fill) if inside => c.origin.dress.fill = Some(fill),
                        Rotate(turn) if inside => c.origin.turn = turn,
                        Align(vertical, align) if inside => {
                            c.origin.vertical = vertical;
                            for p in c.paragraphs.iter_mut().filter(|p| p.format.inner == 0) {
                                p.format.align = align.into();
                            }
                        }
                        Lines(mut edges, line) => {
                            if c.mirrored {
                                edges.swap(1, 3)
                            }
                            // The other cell sharing a painted edge must agree, even
                            // when it falls just outside the selection.
                            let neighbor = [
                                i > down.start && i <= down.end && across,
                                down.contains(&i) && wide.contains(&b),
                                down.contains(&(i + 1)) && across,
                                down.contains(&i) && a > wide.start && a <= wide.end,
                            ];
                            for (side, shared) in neighbor.into_iter().enumerate() {
                                if inside && edges[side] || shared && edges[(side + 2) % 4] {
                                    c.origin.dress.sides[side] = Some(line);
                                    c.border = None;
                                }
                            }
                        }
                        _ => {}
                    }
                    if c.origin.look.is_none() {
                        c.fill = c.origin.dress.fill.flatten();
                        c.sides = c.origin.dress.sides.map(Option::flatten);
                        if c.mirrored {
                            c.sides.swap(1, 3)
                        }
                    }
                }
            }
            table::resolve(rows);
        })
    }

    /// The rows of the table at `block`.
    pub fn table(&self, block: usize) -> Option<&[Vec<Cell>]> {
        match self.doc.blocks.get(block) {
            Some(Block::Table(rows)) => Some(rows),
            _ => None,
        }
    }

    fn rows_at(&self, block: usize) -> Result<&[Vec<Cell>]> {
        self.ensure_editable()?;
        self.table(block).ok_or(NO_TABLE)
    }

    /// Add empty rows above the row `row`, or under it. They look like it.
    /// Gives the first of them.
    pub fn insert_rows(
        &mut self,
        block: usize,
        row: usize,
        count: usize,
        under: bool,
    ) -> Result<usize> {
        let rows = self.rows_at(block)?;
        let model = rows.get(row).ok_or("table cell out of bounds")?;
        let cells: usize = rows.iter().map(Vec::len).sum();
        if count == 0 || count > MAX_TABLE_ROWS || cells + count * model.len() > MOST_CELLS {
            return Err(TOO_LARGE);
        }
        let at = row + usize::from(under);
        self.change_table(block, |rows| table::insert_rows(rows, at, count, row))?;
        Ok(at)
    }

    /// Add empty columns before the column `column` of the grid, or after it.
    /// They look like it. Gives the first of them.
    pub fn insert_columns(
        &mut self,
        block: usize,
        column: usize,
        count: usize,
        after: bool,
    ) -> Result<usize> {
        let rows = self.rows_at(block)?;
        let all = table::columns(rows);
        if column >= all {
            return Err("table cell out of bounds");
        }
        let cells: usize = rows.iter().map(Vec::len).sum();
        if count == 0 || all + count > MOST_COLUMNS || cells + count * rows.len() > MOST_CELLS {
            return Err(TOO_LARGE);
        }
        let section = self.doc.sections.iter().find(|(end, _)| block < *end);
        let page = section.map_or(&self.doc.section, |(_, s)| s);
        let room = (page.width - page.margins[1] - page.margins[3]).max(1.);
        let at = column + usize::from(after);
        self.change_table(block, |rows| {
            table::insert_columns(rows, at, count, after, room)
        })?;
        Ok(at)
    }

    /// Delete rows. When none are left the table goes. Whether it is there
    /// still.
    pub fn delete_rows(&mut self, block: usize, range: Range<usize>) -> Result<bool> {
        let rows = self.rows_at(block)?;
        if range.is_empty() || range.end > rows.len() {
            return Err("table cell out of bounds");
        }
        if range.len() == rows.len() {
            return self.delete_table(block).map(|()| false);
        }
        self.change_table(block, |rows| table::delete_rows(rows, range))?;
        Ok(true)
    }

    /// Delete columns of the grid. A cell across more than these gets
    /// narrower. When no column is left the table goes. Whether it is there
    /// still.
    pub fn delete_columns(&mut self, block: usize, range: Range<usize>) -> Result<bool> {
        let rows = self.rows_at(block)?;
        let all = table::columns(rows);
        if range.is_empty() || range.end > all {
            return Err("table cell out of bounds");
        }
        if range.len() == all {
            return self.delete_table(block).map(|()| false);
        }
        self.change_table(block, |rows| table::delete_columns(rows, range))?;
        Ok(true)
    }

    /// Move rows to stand before the row `to`, or at the end. Rows that cells
    /// are merged across go together, and are not taken apart. Gives where
    /// they are then.
    pub fn move_rows(
        &mut self,
        block: usize,
        range: Range<usize>,
        to: usize,
    ) -> Result<Range<usize>> {
        let (range, to) = self.rows_go(block, range, to)?;
        if range.is_empty() || range.start <= to && to <= range.end {
            return Ok(range);
        }
        self.change_table(block, |rows| table::move_rows(rows, range.clone(), to))?;
        Ok(landed(range, to))
    }

    /// The same with columns of the grid.
    pub fn move_columns(
        &mut self,
        block: usize,
        range: Range<usize>,
        to: usize,
    ) -> Result<Range<usize>> {
        let (range, to) = self.columns_go(block, range, to)?;
        if range.is_empty() || range.start <= to && to <= range.end {
            return Ok(range);
        }
        self.change_table(block, |rows| table::move_columns(rows, range.clone(), to))?;
        Ok(landed(range, to))
    }

    /// Which rows would move, and before which row, when these are to stand
    /// before the row `to`.
    pub fn rows_go(
        &self,
        block: usize,
        range: Range<usize>,
        to: usize,
    ) -> Result<(Range<usize>, usize)> {
        let rows = self.rows_at(block)?;
        let range = table::whole_rows(rows, range);
        let to = place(to, &range, rows.len(), |r| table::whole_rows(rows, r));
        Ok((range, to))
    }

    /// The same with columns of the grid.
    pub fn columns_go(
        &self,
        block: usize,
        range: Range<usize>,
        to: usize,
    ) -> Result<(Range<usize>, usize)> {
        let rows = self.rows_at(block)?;
        let all = table::columns(rows);
        let range = table::whole_columns(rows, range);
        let to = place(to, &range, all, |r| table::whole_columns(rows, r));
        let moves = !range.is_empty() && (to < range.start || range.end < to);
        if moves && !table::columns_move(rows) {
            return Err(UNEVEN);
        }
        Ok((range, to))
    }

    /// Take the text out of cells, by their row and their place in it. Each
    /// keeps one empty paragraph.
    pub fn clear_cells(&mut self, block: usize, cells: &[(usize, usize)]) -> Result<()> {
        let rows = self.rows_at(block)?;
        let mut new = vec![];
        for &(i, j) in cells {
            let cell = rows.get(i).and_then(|row| row.get(j));
            let all = &cell.ok_or("table cell out of bounds")?.paragraphs;
            if all.len() < 2 && !all.iter().any(says) {
                continue;
            }
            // The same as selecting all of the cell and deleting that. A table
            // inside the cell stays, without its text.
            let mut inside = self.inside(all);
            let last = all.len().saturating_sub(1);
            let end = |p: usize| DocPos::new(p, inside_len(&all[p]));
            let parts = match all.iter().any(|p| p.format.inner != 0) {
                true => (0..=last).map(|p| (DocPos::new(p, 0), end(p))).collect(),
                false => vec![(DocPos::new(0, 0), end(last))],
            };
            for (from, to) in parts {
                inside.delete_range(DocRange::new(from, to))?;
            }
            let left = inside.doc.blocks.into_iter().filter_map(|b| match b {
                Block::Paragraph(p) => Some(*p),
                _ => None,
            });
            new.push((i, j, left.collect::<Vec<_>>()))
        }
        if new.is_empty() {
            return Ok(());
        }
        self.change_table(block, |rows| {
            for (i, j, paragraphs) in new {
                rows[i][j].paragraphs = paragraphs
            }
        })
    }

    /// Delete a table and all that is in it. A document that would have no
    /// text after it gets an empty paragraph.
    pub fn delete_table(&mut self, block: usize) -> Result<()> {
        let lists = lists_of(self.rows_at(block)?);
        let blocks = &self.doc.blocks;
        let text = |b: Option<&Block>| matches!(b, Some(Block::Paragraph(_)));
        let before = block.checked_sub(1).and_then(|b| blocks.get(b));
        let alone = blocks.len() == block + 1 && !text(before);
        // The end of a section needs a paragraph too.
        let ends = self.doc.sections.iter().any(|(end, _)| *end == block + 1);
        let new = (alone || ends).then(|| {
            let rtl = self.section_rtl_at(block);
            let format = Format {
                bidi: Some(rtl),
                rtl,
                ..Format::default()
            };
            Block::Paragraph(Box::new(Paragraph {
                format,
                runs: vec![],
            }))
        });
        let old_sections = (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
        let (old_text_bytes, old_word_count) = (self.text_bytes, self.word_count);
        let new_len = usize::from(new.is_some());
        self.break_typing_coalesce();
        let doc = self.doc_mut();
        let old_blocks: Vec<Block> = doc.blocks.splice(block..block + 1, new).collect();
        if new_len == 0 {
            rebase_sections_remove(&mut doc.sections, block, 1)
        }
        let markers = relabel_list_markers(doc, &lists, block..block + new_len);
        self.text_bytes = document_text_bytes(&self.doc);
        self.word_count = document_word_count(&self.doc);
        self.record_change(
            UndoPayload::Blocks {
                start: block,
                old_blocks,
                new_len,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
        Ok(())
    }

    /// Change the cells of a table, and what goes with their place in it.
    pub(super) fn change_table(
        &mut self,
        block: usize,
        change: impl FnOnce(&mut Rows),
    ) -> Result<()> {
        let mut rows = self.rows_at(block)?.to_vec();
        let mut lists = lists_of(&rows);
        change(&mut rows);
        let known = self.all_lists(&self.styles());
        self.place_text(&mut rows)?;
        for cell in rows.iter_mut().flatten().filter(|c| c.origin.new_cell) {
            for p in cell.paragraphs.iter_mut().filter(|p| p.runs.is_empty()) {
                // A row under an item of a list has the next one.
                p.runs.extend(styles::new_mark(&p.format, &known))
            }
        }
        lists.extend(lists_of(&rows));
        lists.sort();
        lists.dedup();
        let (old_text_bytes, old_word_count) = (self.text_bytes, self.word_count);
        self.break_typing_coalesce();
        let doc = self.doc_mut();
        let old_blocks = vec![std::mem::replace(
            &mut doc.blocks[block],
            Block::Table(rows),
        )];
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
        Ok(())
    }

    /// The style of a table says how the text of its parts looks, such as bold
    /// in the first row. Text that is in another part now looks like that.
    fn place_text(&self, rows: &mut Rows) -> Result<()> {
        let moved = table::other_parts(rows);
        if moved.is_empty() {
            return Ok(());
        }
        self.styles().open(|open| {
            for (i, j, parts) in moved {
                let cell = &mut rows[i][j];
                let Some(look) = cell.origin.look.clone() else {
                    continue;
                };
                let under = Arc::new(open.under(&look.style, &parts)?);
                for p in cell.paragraphs.iter_mut().filter(|p| p.format.inner == 0) {
                    open.put_over(p, &under)?
                }
                cell.origin.text = parts
            }
            Ok(())
        })
    }
}

/// Whether a paragraph has anything in it that a person put there.
fn says(p: &Paragraph) -> bool {
    p.format.graphics.is_some() || p.runs.iter().any(|r| !r.format.generated_marker)
}

fn inside_len(p: &Paragraph) -> usize {
    p.runs.iter().map(|r| r.text.len()).sum()
}

fn lists_of(rows: &[Vec<Cell>]) -> Vec<Arc<str>> {
    let paragraphs = rows.iter().flatten().flat_map(|c| &c.paragraphs);
    let mut lists: Vec<_> = paragraphs.map(|p| p.format.list.clone()).collect();
    lists.sort();
    lists.dedup();
    lists.retain(|list| !matches!(&**list, "" | "0"));
    lists
}

/// Where `to` is, or the next place in the same direction that does not take
/// apart what belongs together.
fn place(
    to: usize,
    from: &Range<usize>,
    all: usize,
    whole: impl Fn(Range<usize>) -> Range<usize>,
) -> usize {
    let to = to.min(all);
    if to == 0 || to == all {
        return to;
    }
    // The two beside it belong together.
    let around = whole(to..to + 1);
    if around.start == to {
        to
    } else if to < from.start {
        around.start
    } else {
        around.end
    }
}

fn landed(range: Range<usize>, to: usize) -> Range<usize> {
    let start = if to > range.start {
        to - range.len()
    } else {
        to
    };
    start..start + range.len()
}
