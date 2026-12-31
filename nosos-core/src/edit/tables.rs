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
            } else if let Options(options) = change {
                options.options(rows);
            }
            for (i, row) in rows.iter_mut().enumerate() {
                for c in row {
                    let a = c.column;
                    let b = a + c.span.max(1);
                    let across = a < wide.end && b > wide.start;
                    let inside = down.contains(&i) && across;
                    match change {
                        Direction(rtl) => c.mirrored = rtl,
                        FixedLayout(fixed) => c.origin.fixed_layout = Some(fixed),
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
        let rows = self.rows_at(block)?;
        if locks::in_rows(rows) {
            return Err(locks::LOCKED);
        }
        let lists = lists_of(rows);
        let blocks = &self.doc.blocks;
        let text = |b: Option<&Block>| matches!(b, Some(Block::Paragraph(_)));
        let before = block.checked_sub(1).and_then(|b| blocks.get(b));
        let alone = blocks.len() == block + 1 && !text(before);
        // The end of a section needs a paragraph too.
        let ends = self.doc.sections.iter().any(|(end, _)| *end == block + 1);
        let new = (alone || ends).then(|| {
            let rtl = self.rtl_beside(block);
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
        let held = locks::Held::of(&rows);
        change(&mut rows);
        // A new row looks like the one beside it, but is not in its controls.
        let new = rows.iter_mut().flatten().filter(|c| c.origin.new_cell);
        for p in new.flat_map(|c| &mut c.paragraphs) {
            p.format.control_locked = false;
            for run in &mut p.runs {
                run.format.control_locked = false;
            }
        }
        held.is_in(&rows)?;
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
                let of = [rows.len(), rows[i].len()];
                let cell = &mut rows[i][j];
                let Some(look) = cell.origin.look.clone() else {
                    continue;
                };
                let under = Arc::new(open.under(&look.style, &parts)?);
                for p in cell.paragraphs.iter_mut().filter(|p| p.format.inner == 0) {
                    if p.format.table_conditions == 0 {
                        open.put_over(p, &under)?
                    } else {
                        let regions =
                            look.text([i, j], of, cell.origin.cnf | p.format.table_conditions);
                        let specific = Arc::new(open.under(&look.style, &regions)?);
                        open.put_over(p, &specific)?;
                    }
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

impl EditSession {
    fn table_grid(&self, block: usize) -> Result<(Vec<f32>, f32)> {
        let rows = self.rows_at(block)?;
        let first = rows.iter().flatten().next().ok_or(NO_TABLE)?;
        let page = self
            .doc
            .sections
            .iter()
            .find(|(end, _)| block < *end)
            .map_or(&self.doc.section, |(_, s)| s);
        let room =
            (page.width - page.margins[1] - page.margins[3] - first.table_indent.max(0.)).max(1.);
        let total = first
            .table_width
            .unwrap_or(room * first.table_fraction.unwrap_or(1.));
        let widths = table::widths(rows, |c| c.width);
        let fallback = total / widths.len().max(1) as f32;
        Ok((
            widths.into_iter().map(|v| v.unwrap_or(fallback)).collect(),
            room,
        ))
    }

    /// Fold complete cells into the leading cell, keeping the order of their
    /// paragraphs and of the tables inside them.
    pub fn merge_cells(
        &mut self,
        block: usize,
        down: Range<usize>,
        wide: Range<usize>,
    ) -> Result<()> {
        let rows = self.rows_at(block)?;
        let (grid, _) = self.table_grid(block)?;
        if down.is_empty() || wide.is_empty() || down.end > rows.len() || wide.end > grid.len() {
            return Err(TOO_LARGE);
        }
        let mut ranges = vec![];
        for i in down.clone() {
            let row = &rows[i];
            let start = table::cell_at(row, wide.start).ok_or(UNEVEN)?;
            let end = table::cell_at(row, wide.end - 1).ok_or(UNEVEN)? + 1;
            if row[start].column != wide.start
                || row[end - 1].column + row[end - 1].span.max(1) != wide.end
                || row[start..end]
                    .iter()
                    .any(|c| (i == down.start && c.continuation) || i + c.rows.max(1) > down.end)
            {
                return Err(UNEVEN);
            }
            ranges.push(start..end);
        }
        let inner: usize = down
            .clone()
            .zip(&ranges)
            .flat_map(|(i, range)| &rows[i][range.clone()])
            .map(|c| c.origin.nested.len())
            .sum();
        tracing::debug!(
            rows = down.len(),
            columns = wide.len(),
            inner,
            "merging table cells"
        );
        self.change_table(block, |rows| {
            let mut text: Vec<Paragraph> = vec![];
            let mut nested = vec![];
            let first = ranges[0].start;
            for (i, range) in down.clone().zip(ranges) {
                let row = &mut rows[i];
                let at = range.start;
                let mut cells = row.drain(range).collect::<Vec<_>>();
                let mut root = cells.remove(0);
                let empty = (i != down.start).then(|| table::like(&root, false));
                let end = table::like(&root, false).paragraphs;
                for (j, cell) in std::iter::once(&mut root)
                    .chain(cells.iter_mut())
                    .enumerate()
                {
                    // An empty paragraph keeps two inner tables apart.
                    let covered = cell.continuation && cell.origin.nested.is_empty();
                    nested.append(&mut cell.origin.nested);
                    for mut p in cell.paragraphs.drain(..) {
                        if covered && !says(&p) {
                            continue;
                        }
                        // The text of an inner table moves with its table, so
                        // it is still that of the file.
                        if p.format.inner == 0 && (i != down.start || j != 0) {
                            p.format.source = 0;
                        }
                        text.push(p);
                    }
                    // A cell ends with a paragraph of its own.
                    if text.last().is_some_and(|p| p.format.inner != 0) {
                        text.extend(end.iter().cloned());
                    }
                }
                if let Some(blank) = empty {
                    root = blank;
                }
                root.span = wide.len();
                root.continuation = i != down.start;
                row.insert(at, root);
            }
            rows[down.start][first].paragraphs = text;
            rows[down.start][first].origin.nested = nested;
            table::relink(rows);
            table::apply_grid(rows, &grid);
            table::resolve(rows);
        })
    }

    /// Refine the grid at the far edges of the cell. Neighbors span the
    /// additional tracks, so only the requested cell gains editable parts.
    pub fn split_cell(
        &mut self,
        block: usize,
        top: usize,
        left: usize,
        height: usize,
        width: usize,
    ) -> Result<()> {
        let rows = self.rows_at(block)?;
        let cell = rows
            .get(top)
            .and_then(|r| table::cell_at(r, left).map(|j| &r[j]))
            .ok_or(UNEVEN)?;
        if cell.continuation
            || cell.column != left
            || !table::even(rows)
            || !(1..=500).contains(&height)
            || !(1..=MOST_COLUMNS).contains(&width)
        {
            return Err(TOO_LARGE);
        }
        let (mut grid, _) = self.table_grid(block)?;
        let old_h = cell.rows.max(1);
        let old_w = cell.span.max(1);
        let h = height.max(old_h);
        let w = width.max(old_w);
        let dx = w - old_w;
        let dy = h - old_h;
        if top + old_h > rows.len()
            || grid.len() + dx > MOST_COLUMNS
            || (rows.len() + dy) * (grid.len() + dx) > MOST_CELLS
        {
            return Err(TOO_LARGE);
        }
        for row in &rows[top..top + old_h] {
            let c = &row[table::cell_at(row, left).ok_or(UNEVEN)?];
            if c.column != left || c.span.max(1) != old_w {
                return Err(UNEVEN);
            }
        }
        let last = left + old_w - 1;
        let unit = grid[last] / (dx + 1) as f32;
        grid.splice(last..=last, std::iter::repeat_n(unit, dx + 1));
        self.change_table(block, |rows| {
            for c in rows.iter_mut().flatten() {
                if c.column > last {
                    c.column += dx;
                } else if c.column + c.span.max(1) > last {
                    c.span = c.span.max(1) + dx;
                }
            }
            let bottom = top + old_h;
            let extra: Vec<Vec<Cell>> = (0..dy)
                .map(|_| {
                    rows[bottom - 1]
                        .iter()
                        .map(|c| {
                            let mut next = table::like(c, true);
                            next.header_row = c.header_row;
                            next.continuation = true;
                            next
                        })
                        .collect()
                })
                .collect();
            rows.splice(bottom..bottom, extra);
            for (i, row) in rows[top..top + h].iter_mut().enumerate() {
                let at = table::cell_at(row, left).unwrap();
                let mut first = row.remove(at);
                first.continuation = i > 0 && i * height / h == (i - 1) * height / h;
                for j in (1..width).rev() {
                    let mut part = table::like(&first, false);
                    part.column = left + j * w / width;
                    part.span = (j + 1) * w / width - j * w / width;
                    part.continuation = first.continuation;
                    row.insert(at, part);
                }
                first.span = w / width;
                row.insert(at, first);
            }
            table::relink(rows);
            table::apply_grid(rows, &grid);
            table::resolve(rows);
        })
    }

    /// Apply one sizing command to logical grid coordinates in reading order.
    pub fn size_cells(
        &mut self,
        block: usize,
        down: Range<usize>,
        wide: Range<usize>,
        action: table::Sizing,
    ) -> Result<()> {
        use table::Sizing::*;
        let (mut grid, room) = self.table_grid(block)?;
        let rows = self.rows_at(block)?;
        if down.is_empty() || wide.is_empty() || down.end > rows.len() || wide.end > grid.len() {
            return Err(TOO_LARGE);
        }
        let mut set_grid = true;
        match action {
            Divider(v) if v.is_finite() => {
                let j = wide.start;
                let mut delta = v.max(1. - grid[j]);
                if j + 1 < grid.len() {
                    delta = delta.min(grid[j + 1] - 1.);
                    grid[j + 1] -= delta;
                } else {
                    delta = delta.min((room - grid.iter().sum::<f32>()).max(0.));
                }
                grid[j] += delta;
            }
            Width(v) if (1.0..=2000.).contains(&v) => grid[wide.clone()].fill(v),
            Columns => {
                let mean = grid[wide.clone()].iter().sum::<f32>() / wide.len() as f32;
                grid[wide.clone()].fill(mean);
            }
            Page => {
                let ratio = room / grid.iter().sum::<f32>();
                for v in &mut grid {
                    *v *= ratio;
                }
            }
            Content => {
                grid.fill(12.);
                for cell in rows.iter().flatten() {
                    let pad = cell.cell_margins.unwrap_or([3., 5., 3., 5.]);
                    let text = cell
                        .paragraphs
                        .iter()
                        .map(|p| {
                            crate::layout::content_width(&self.doc, p).unwrap_or_else(|| {
                                p.runs
                                    .iter()
                                    .map(|r| {
                                        r.text.chars().count() as f32
                                            * r.format.size.unwrap_or(11.)
                                            * 0.55
                                    })
                                    .sum::<f32>()
                            })
                        })
                        .fold(0., f32::max);
                    let span = cell.span.max(1);
                    let need = (text + pad[1] + pad[3] + 2.) / span as f32;
                    for v in &mut grid[cell.column..cell.column + span] {
                        *v = v.max(need);
                    }
                }
                let ratio = (room / grid.iter().sum::<f32>()).min(1.);
                for v in &mut grid {
                    *v *= ratio;
                }
            }
            Height(v, _) if (1.0..=2000.).contains(&v) => set_grid = false,
            CellMargin(v) | TableMargin(v) if (0.0..=200.).contains(&v) => set_grid = false,
            Keep(_) | Rows => set_grid = false,
            _ => return Err(TOO_LARGE),
        }
        self.change_table(block, |rows| {
            if set_grid {
                table::apply_grid(rows, &grid);
                return;
            }
            let equal = rows[down.clone()]
                .iter()
                .flatten()
                .map(|c| c.row_height.map_or(20., |h| h.0))
                .fold(1., f32::max);
            for (i, row) in rows.iter_mut().enumerate() {
                for c in row {
                    if let TableMargin(v) = action {
                        c.origin.table_margins = Some([v; 4]);
                        if !c.origin.custom_margins {
                            c.cell_margins = Some([v; 4]);
                        }
                    }
                    if !down.contains(&i) {
                        continue;
                    }
                    match action {
                        Height(v, exact) => c.row_height = Some((v, exact)),
                        Rows => c.row_height = Some((equal, true)),
                        Keep(v) => c.origin.keep = v,
                        CellMargin(v)
                            if c.column < wide.end && c.column + c.span.max(1) > wide.start =>
                        {
                            c.origin.custom_margins = true;
                            c.origin.direct_padding = [Some(v); 4];
                            c.cell_margins = Some([v; 4]);
                        }
                        _ => {}
                    }
                }
            }
        })
    }
}
