// SPDX-License-Identifier: MPL-2.0
//! Tables: what of them is selected, and adding, deleting and moving their
//! rows and columns with the pointer and the keyboard.
use super::*;
use crate::TableState;
use nosos_core::{
    table::{cell_at, columns},
    Cell, Rect,
};
use std::collections::BTreeMap;

/// The caret is not in a table.
pub(super) const NOT_IN_TABLE: &str = "put the caret in a table";
/// Rows or columns that no table can have.
const BAD_COUNT: &str = "invalid table dimensions";
/// How far beside a table a press selects a row, and above it a column.
const BESIDE: f32 = 14.;
const ABOVE: f32 = 6.;
/// And how far below its top edge, where text stands right above the table.
const INSIDE: f32 = 3.;
/// Cells that hold more than text are not cut: only text goes along.
pub(super) const NOT_CUT: &str = "the selected cells hold more than text";
/// How far the pointer goes before a press becomes a drag.
const DRAG: f32 = 4.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Cells,
    Rows,
    Columns,
    Table,
}

/// The cells that are selected as such, not as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Chosen {
    kind: Kind,
    /// The row and the column of the grid where it began, and where it ends.
    from: (usize, usize),
    to: (usize, usize),
    /// The paragraph of the cell, and the offset, where text was selected
    /// before the selection went on to other cells.
    text: Option<(usize, usize)>,
}

/// A part of a table: rows, and columns of the grid.
#[derive(Clone, Debug, PartialEq)]
struct Area {
    block: usize,
    down: Range<usize>,
    wide: Range<usize>,
}

/// A divider in logical grid coordinates, with its starting bounds on the page.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Resize {
    block: usize,
    index: usize,
    vertical: bool,
    mirrored: bool,
    guide: Rect,
    delta: f32,
}
/// Rows, columns or a divider held by the pointer.
struct Moving {
    resize: Option<Resize>,
    rows: bool,
    /// Where they were taken: the page and the place on it.
    at: (usize, f32, f32),
    dragged: bool,
    /// Before which row or column they go when they are let go here.
    to: Option<usize>,
    /// The line that shows it, on this page.
    line: Option<(usize, Rect)>,
}

#[derive(Default)]
pub(super) struct Tables {
    moving: Option<Moving>,
    pen: Option<Option<nosos_core::Border>>,
    ink: Option<nosos_core::Color>,
    line: nosos_core::BorderStyle,
    erase: bool,
}

/// What a press at a place does with a table.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    /// It selects a row or a column of the table at this block.
    Row(usize, usize),
    Column(usize, usize),
    /// It takes the selected rows or columns, to drag them.
    Resize(Resize),
    Chosen,
}

/// The rows of a table that are on a page, and where its columns are.
struct Grid {
    /// The row, its top and its bottom.
    rows: Vec<(usize, f32, f32)>,
    /// Where each column of the grid starts, as it is read, and the last ends.
    edges: BTreeMap<usize, f32>,
}

impl Grid {
    fn sides(&self) -> (f32, f32) {
        let all = self.edges.values();
        all.fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(*x), b.max(*x)))
    }
    fn holds_x(&self, x: f32) -> bool {
        let (left, right) = self.sides();
        (left..=right).contains(&x)
    }
    /// The row at a height, or the nearest one.
    fn row(&self, y: f32) -> Option<usize> {
        let away = |r: &&(usize, f32, f32)| (r.1 - y).max(y - r.2).max(0.);
        let near = self.rows.iter().min_by(|a, b| away(a).total_cmp(&away(b)));
        near.map(|r| r.0)
    }
    /// The column of the grid at a place, or the nearest one.
    fn column(&self, x: f32) -> Option<usize> {
        let edges: Vec<_> = self.edges.iter().collect();
        let away = |pair: &&[(&usize, &f32)]| {
            let (a, b) = (*pair[0].1, *pair[1].1);
            (a.min(b) - x).max(x - a.max(b)).max(0.)
        };
        let near = edges
            .windows(2)
            .min_by(|a, b| away(a).total_cmp(&away(b)))?;
        Some(*near[0].0)
    }
    fn cell(&self, (_, top, bottom): (usize, f32, f32), cell: &Cell) -> Option<Rect> {
        let a = *self.edges.get(&cell.column)?;
        let b = *self.edges.get(&(cell.column + cell.span.max(1)))?;
        Some(Rect {
            x: a.min(b),
            y: top,
            w: (a - b).abs(),
            h: bottom - top,
        })
    }
}

fn meets(cell: &Cell, wide: &Range<usize>) -> bool {
    cell.column < wide.end && cell.column + cell.span.max(1) > wide.start
}

/// The columns of the cell that stands at a place of the grid.
fn across(rows: &[Vec<Cell>], (row, column): (usize, usize)) -> Range<usize> {
    let cell = rows.get(row).and_then(|row| row.get(cell_at(row, column)?));
    cell.map_or(column..column + 1, |c| c.column..c.column + c.span.max(1))
}

/// The cell with the text of this place: of merged cells, the first.
fn home(rows: &[Vec<Cell>], (mut row, column): (usize, usize)) -> Option<(usize, usize)> {
    let mut at = cell_at(rows.get(row)?, column)?;
    while row > 0 && rows[row][at].continuation {
        let Some(above) = cell_at(&rows[row - 1], column) else {
            break;
        };
        (row, at) = (row - 1, above);
    }
    Some((row, at))
}

/// Take in the rest of the cells that are only partly in the area.
fn grow(rows: &[Vec<Cell>], down: &mut Range<usize>, wide: &mut Range<usize>) {
    loop {
        let was = (down.clone(), wide.clone());
        for cell in rows[down.clone()].iter().flatten() {
            if meets(cell, wide) {
                wide.start = wide.start.min(cell.column);
                wide.end = wide.end.max(cell.column + cell.span.max(1));
            }
        }
        let goes_on = |row: usize, wide: &Range<usize>| {
            let mut cells = rows[row].iter();
            cells.any(|c| c.continuation && meets(c, wide))
        };
        while down.start > 0 && goes_on(down.start, wide) {
            down.start -= 1
        }
        while down.end < rows.len() && goes_on(down.end, wide) {
            down.end += 1
        }
        if (&was.0, &was.1) == (&*down, &*wide) {
            return;
        }
    }
}

/// The number of rows and of columns, as `3x4`. Nothing is two of each.
fn size(typed: &str) -> Result<(usize, usize)> {
    if typed.is_empty() {
        return Ok((2, 2));
    }
    let number = |part: &str| {
        let digits: String = part.trim().chars().map(western).collect();
        digits.parse::<usize>().ok()
    };
    let (rows, columns) = typed.split_once('x').ok_or(BAD_COUNT)?;
    let size = number(rows).zip(number(columns));
    size.ok_or(BAD_COUNT)
}

fn western(c: char) -> char {
    match c {
        '٠'..='٩' | '۰'..='۹' => char::from(b'0' + (c as u32 % 16) as u8),
        c => c,
    }
}

impl EditorController {
    /// The part of the table that is selected as cells.
    fn chosen_area(&self) -> Option<Area> {
        let chosen = self.cursor.cells?;
        let block = self.cursor.range.focus.block;
        let rows = self.edit.table(block)?;
        let (a, b) = (across(rows, chosen.from), across(rows, chosen.to));
        let (top, bottom) = (
            chosen.from.0.min(chosen.to.0),
            chosen.from.0.max(chosen.to.0),
        );
        let mut down = top.min(rows.len())..(bottom + 1).min(rows.len());
        let mut wide = a.start.min(b.start)..a.end.max(b.end);
        let all = 0..columns(rows);
        match chosen.kind {
            Kind::Cells => grow(rows, &mut down, &mut wide),
            Kind::Rows => wide = all,
            Kind::Columns => down = 0..rows.len(),
            Kind::Table => (down, wide) = (0..rows.len(), all),
        }
        Some(Area { block, down, wide })
    }

    /// The same, or else the cell the caret is in.
    fn table_area(&self) -> Result<Area> {
        if let Some(area) = self.chosen_area() {
            return Ok(area);
        }
        let (row, at, _) = self.cursor.cell.ok_or(NOT_IN_TABLE)?;
        let block = self.cursor.range.focus.block;
        let rows = self.edit.table(block).ok_or(NOT_IN_TABLE)?;
        let cell = rows.get(row).and_then(|r| r.get(at)).ok_or(NOT_IN_TABLE)?;
        let goes_on =
            |row: &Vec<Cell>| cell_at(row, cell.column).is_some_and(|at| row[at].continuation);
        let merged = rows[row + 1..].iter().take_while(|r| goes_on(r)).count();
        Ok(Area {
            block,
            down: row..row + 1 + merged,
            wide: cell.column..cell.column + cell.span.max(1),
        })
    }

    /// The selected cells that have text of their own, by row and place.
    pub(super) fn chosen_cells(&self) -> Option<(usize, Vec<(usize, usize)>)> {
        let area = self.chosen_area()?;
        let rows = self.edit.table(area.block)?;
        let mut cells = vec![];
        for row in area.down {
            let here = rows[row].iter().enumerate();
            let here = here.filter(|(_, c)| !c.continuation && meets(c, &area.wide));
            cells.extend(here.map(|(at, _)| (row, at)));
        }
        Some((area.block, cells))
    }

    pub(super) fn whole_table(&self) -> bool {
        self.cursor.cells.is_some_and(|c| c.kind == Kind::Table)
    }

    pub(super) fn selection_origin(&self) -> (DocPos, Option<(usize, usize, usize)>) {
        let b = self.cursor.range.anchor.block;
        if let Some(chosen) = self.cursor.cells {
            if let Some((r, c)) = self.edit.table(b).and_then(|rows| home(rows, chosen.from)) {
                let (p, offset) = chosen.text.unwrap_or_default();
                return (DocPos::new(b, offset), Some((r, c, p)));
            }
        }
        (self.cursor.range.anchor, self.cursor.start_cell())
    }

    pub(super) fn has_cells(&self) -> bool {
        self.cursor.cells.is_some()
    }

    /// Put the caret in the cell at a place of the grid.
    pub(super) fn enter_cell(&mut self, block: usize, at: (usize, usize)) -> Result<()> {
        let rows = self.edit.table(block).ok_or(NOT_IN_TABLE)?;
        let last = (at.0.min(rows.len().saturating_sub(1)), at.1);
        let (row, place) = home(rows, last).ok_or("table cell out of bounds")?;
        let cell = Some((row, place, 0));
        self.cursor = Cursor::at(DocPos::new(block, self.marker_at(block, cell)));
        self.cursor.cell = cell;
        self.typing = None;
        self.edit.break_typing_coalesce();
        Ok(())
    }

    /// Select cells to see them. Nothing else that is looked at counts then.
    fn go_choose(&mut self, block: usize, chosen: Chosen) -> Result<()> {
        self.choose_cells(block, chosen)?;
        self.viewed = None;
        Ok(())
    }

    /// Why the document cannot be changed comes before anything else.
    fn must_edit(&self) -> Result<()> {
        if let Some(reason) = self.view_only {
            return Err(reason);
        }
        if self.restricted {
            return Err(RESTRICTED);
        }
        self.edit.ensure_editable()
    }

    fn choose_cells(&mut self, block: usize, chosen: Chosen) -> Result<()> {
        self.enter_cell(block, chosen.to)?;
        self.cursor.cells = Some(chosen);
        Ok(())
    }

    fn choose_area(&mut self, area: &Area, kind: Kind) -> Result<()> {
        let chosen = Chosen {
            kind,
            // The caret is in the first of them.
            from: (area.down.end - 1, area.wide.end - 1),
            to: (area.down.start, area.wide.start),
            text: None,
        };
        self.go_choose(area.block, chosen)
    }

    /// The selection goes on to a place that is not in the paragraph it began
    /// in: to other cells of the table, or back from them.
    pub(super) fn extend_over(
        &mut self,
        block: usize,
        cell: Option<(usize, usize, usize)>,
        offset: usize,
    ) -> Result<()> {
        const ONE_TABLE: &str = "select text within one cell";
        let focus = self.cursor.range.focus;
        let (Some((row, at, p)), Some(own)) = (cell, self.cursor.cell) else {
            return Err(ONE_TABLE);
        };
        let rows = self.edit.table(block).ok_or(ONE_TABLE)?;
        if block != focus.block {
            return Err(ONE_TABLE);
        }
        let to = rows.get(row).and_then(|r| r.get(at));
        let to = (row, to.ok_or("table cell out of bounds")?.column);
        let chosen = match self.cursor.cells {
            Some(chosen) => {
                let began = home(rows, chosen.from) == Some((row, at));
                let text = chosen.text.filter(|text| began && text.0 == p);
                if let Some((_, from)) = text {
                    let [from, to] = [from, offset].map(|at| DocPos::new(block, at));
                    self.cursor = Cursor {
                        range: DocRange::new(from, to),
                        cell,
                        ..Cursor::default()
                    };
                    return Ok(());
                }
                Chosen { to, ..chosen }
            }
            None => Chosen {
                kind: Kind::Cells,
                from: to_grid(rows, own),
                to,
                text: Some((own.2, self.cursor.range.anchor.offset)),
            },
        };
        self.choose_cells(block, chosen)
    }

    /// An arrow with Shift, or Home or End, while cells are selected.
    pub(super) fn step_cells(&mut self, cmd: &str) -> Result<()> {
        let block = self.cursor.range.focus.block;
        let (Some(chosen), Some(rows)) = (self.cursor.cells, self.edit.table(block)) else {
            return Ok(());
        };
        let (row, column) = chosen.to;
        let here = across(rows, chosen.to);
        let all = columns(rows);
        let mirrored = rows.iter().flatten().next().is_some_and(|c| c.mirrored);
        let goes_on = |row: usize| {
            rows.get(row).is_some_and(|cells| {
                cell_at(cells, column).is_some_and(|at| cells[at].continuation)
            })
        };
        let to = match cmd {
            "up" => {
                let top = home(rows, chosen.to).map_or(row, |home| home.0);
                (top.saturating_sub(1), column)
            }
            "down" => {
                let mut next = row + 1;
                while goes_on(next) {
                    next += 1
                }
                (next.min(rows.len() - 1), column)
            }
            "home" => (row, 0),
            "end" => (row, all.saturating_sub(1)),
            _ => {
                let left = matches!(cmd, "left" | "word-left" | "line-left");
                if left == mirrored {
                    (row, here.end.min(all.saturating_sub(1)))
                } else {
                    (row, here.start.saturating_sub(1))
                }
            }
        };
        if to == chosen.to && chosen.text.is_some() && !matches!(cmd, "home" | "end") {
            let forward = match cmd {
                "up" => false,
                "down" => true,
                _ => matches!(cmd, "left" | "word-left" | "line-left") == mirrored,
            };
            let target = if forward {
                block.checked_add(1)
            } else {
                block.checked_sub(1)
            };
            if let Some(b) = target {
                if let Some(text) = self.edit.paragraph_text(b) {
                    let end = if forward { 0 } else { text.len() };
                    if let Some((page, line)) = self.layout.find_line_for_cursor(b, None, end) {
                        return self.go(page, line, end, None, true);
                    }
                }
            }
        }
        self.go_choose(block, Chosen { to, ..chosen })
    }

    /// Take the text out of the selected cells.
    fn clear_chosen(&mut self) -> Result<()> {
        if let Some((block, cells)) = self.chosen_cells() {
            self.edit.clear_cells(block, &cells)?;
            self.stay_in_cell();
        }
        Ok(())
    }

    /// The mark of a list in the cell of the caret may be another one now.
    fn stay_in_cell(&mut self) {
        let block = self.cursor.range.focus.block;
        let at = DocPos::new(block, self.marker_at(block, self.cursor.cell));
        self.cursor.range = DocRange::collapsed(at);
    }

    /// Where text that is typed now goes: the caret, or the first of the
    /// selected cells.
    pub(super) fn typed_at(&self) -> (DocPos, Option<(usize, usize, usize)>) {
        let here = (self.cursor.range.ordered().0, self.cursor.cell);
        let first = self.chosen_cells().and_then(|(block, cells)| {
            let (row, at) = *cells.first()?;
            let cell = Some((row, at, 0));
            Some((DocPos::new(block, self.marker_at(block, cell)), cell))
        });
        first.unwrap_or(here)
    }

    /// What is typed takes the place of what is in the selected cells, and is
    /// written in the first of them. One step to undo.
    pub(super) fn type_over_cells(&mut self, value: &str, coalesce: bool) -> Result<()> {
        if value.is_empty() {
            return self.clear_chosen();
        }
        let before = self.edit.revision();
        let typing = self.typing.clone();
        self.clear_chosen()?;
        let (pos, cell) = self.typed_at();
        self.cursor = Cursor::at(pos);
        self.cursor.cell = cell;
        self.typing = typing;
        let cleared = self.edit.revision();
        self.replace_input(self.cursor.range, value, coalesce)?;
        if cleared != before && self.edit.revision() != cleared {
            self.edit.join_steps()
        }
        Ok(())
    }

    /// Backspace or Delete with cells selected. As in Word, Backspace takes
    /// whole rows and columns away and Delete only what is in them.
    pub(super) fn erase_cells(&mut self, back: bool) -> Result<()> {
        let kind = self.cursor.cells.map(|chosen| chosen.kind);
        match kind {
            Some(Kind::Rows) if back => self.delete_from_table("table-delete-row"),
            Some(Kind::Columns) if back => self.delete_from_table("table-delete-column"),
            Some(Kind::Table) if back => self.delete_from_table("table-delete"),
            _ => self.clear_chosen(),
        }?;
        // A key that is held does not go on in the next cell.
        self.cursor.whole = Some(self.cursor.range);
        Ok(())
    }

    /// Cut the selected cells: whole rows and columns go, as in Word, and of
    /// other cells the text. Nothing that is not on the clipboard is lost.
    pub(super) fn cut_cells(&mut self) -> Result<()> {
        if let Some((block, cells)) = self.chosen_cells() {
            let rows = self.edit.table(block).unwrap_or(&[]);
            let paragraphs = cells.iter().flat_map(|&(r, at)| &rows[r][at].paragraphs);
            // The number of a page is only text.
            let object = |r: &nosos_core::Run| {
                r.format.object != 0 && r.format.field.is_none()
                    || r.format.note.is_some()
                    || r.picture.is_some()
                    || r.text.contains('\u{FFFC}')
            };
            let mut more = paragraphs.map(|p| {
                p.format.undrawn || p.format.graphics.is_some() || p.runs.iter().any(object)
            });
            if more.any(|more| more) {
                return Err(NOT_CUT);
            }
        }
        self.copy(true)?;
        self.erase_cells(true)
    }

    /// Change the paragraphs of each selected cell, all of them as one step.
    /// The range is all of a cell.
    pub(super) fn in_chosen_cells(
        &mut self,
        mut edit: impl FnMut(&mut EditSession, DocRange) -> Result<()>,
    ) -> Result<()> {
        let Some((block, cells)) = self.chosen_cells() else {
            return Ok(());
        };
        self.edit.edit_cells(block, &cells, |cell| {
            let last = cell.block_count().saturating_sub(1);
            let end = cell.paragraph_text(last).map_or(0, |text| text.len());
            let all = DocRange::new(DocPos::new(0, 0), DocPos::new(last, end));
            edit(cell, all)
        })?;
        self.stay_in_cell();
        Ok(())
    }

    /// Keep the same grid for both clipboard formats.
    pub(super) fn selected_rows(&self) -> Option<Vec<Vec<Cell>>> {
        let area = self.chosen_area()?;
        let rows = self.edit.table(area.block)?;
        let selected: Vec<Vec<Cell>> = rows[area.down.clone()]
            .iter()
            .map(|row| {
                row.iter()
                    .filter(|c| meets(c, &area.wide))
                    .cloned()
                    .collect()
            })
            .collect();
        Some(selected)
    }
    pub(super) fn paste_origin(&self) -> Option<(usize, usize)> {
        self.chosen_cells()
            .and_then(|(_, cells)| cells.first().copied())
            .or_else(|| self.cursor.cell.map(|(r, c, _)| (r, c)))
    }
    pub(super) fn cells_text(rows: &[Vec<Cell>]) -> String {
        let text = |cell: &Cell| {
            let paragraphs = cell.paragraphs.iter().map(|p| {
                let runs = p.runs.iter().filter(|r| !r.format.generated_marker);
                let text: String = runs.map(|r| r.text.as_str()).collect();
                text.replace('\u{FFFC}', "")
            });
            paragraphs.collect::<Vec<_>>()
        };
        let mut cells = rows.iter().flatten().filter(|c| !c.continuation);
        if let (Some(one), None) = (cells.next(), cells.next()) {
            return text(one).join("\n");
        }
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|c| text(c).join(" ").replace(['\t', '\n'], " "))
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn table_command(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        match cmd {
            "tables" => {
                self.must_edit()?;
                ui.set_dialog("table".into());
                return Ok(());
            }
            "table" => {
                self.must_edit()?;
                let (rows, columns) = size(arg)?;
                self.add_table(rows, columns)?;
                ui.set_dialog("".into());
                return Ok(());
            }
            "table-stop" => {
                self.tables.pen = None;
                return Ok(());
            }
            "table-leave" => {
                self.cursor.cells = None;
                return Ok(());
            }
            "table-drop" => return self.let_go(arg == "cancel"),
            _ if !cmd.starts_with("table-select") => self.must_edit()?,
            _ => {}
        }
        let area = self.table_area()?;
        let block = area.block;
        let many = self.has_cells();
        match cmd {
            "table-format" => {
                self.tables.pen = None;
                ui.set_dialog("table-format".into());
                Ok(())
            }
            "table-paint" => self.paint_table(ui, area, arg),
            "table-select-cell" => self.choose_area(&area, Kind::Cells),
            "table-select-row" => self.choose_area(&area, Kind::Rows),
            "table-select-column" => self.choose_area(&area, Kind::Columns),
            "table-select" => self.choose_table(block),
            "table-row-above" | "table-row-below" => {
                let count = if many { area.down.len() } else { 1 };
                let under = cmd == "table-row-below";
                let row = if under {
                    area.down.end - 1
                } else {
                    area.down.start
                };
                let new = self.edit.insert_rows(block, row, count, under)?;
                self.enter_cell(block, (new, area.wide.start))
            }
            "table-column-left" | "table-column-right" => {
                let count = if many { area.wide.len() } else { 1 };
                let after = (cmd == "table-column-right") != self.mirrored(block);
                let column = if after {
                    area.wide.end - 1
                } else {
                    area.wide.start
                };
                let new = self.edit.insert_columns(block, column, count, after)?;
                self.enter_cell(block, (area.down.start, new))
            }
            "table-move-up" => self.shift(&area, true, false),
            "table-move-down" => self.shift(&area, true, true),
            "table-move-left" => self.shift(&area, false, self.mirrored(block)),
            "table-move-right" => self.shift(&area, false, !self.mirrored(block)),
            _ => self.delete_from_table(cmd),
        }
    }

    fn paint_table(&mut self, ui: &EditorWindow, area: Area, arg: &str) -> Result<()> {
        use nosos_core::{
            table::{Palette, TableFormat::*, Turn, Vertical},
            Border, BorderStyle,
        };
        let block = area.block;
        if let Some(spec) = arg.strip_prefix("size-") {
            use nosos_core::table::Sizing::*;
            let (key, value) = spec.split_once('=').unwrap_or((spec, ""));
            let number = || {
                value
                    .trim()
                    .chars()
                    .map(western)
                    .collect::<String>()
                    .replace(['٫', ','], ".")
                    .parse::<f32>()
                    .map_err(|_| BAD_COUNT)
            };
            let at = (area.down.start, area.wide.start);
            match key {
                "merge" => self.edit.merge_cells(block, area.down, area.wide)?,
                "split" => {
                    let (h, w) = size(value)?;
                    self.edit.split_cell(block, at.0, at.1, h, w)?;
                }
                _ => {
                    let action = match key {
                        "content" => Content,
                        "page" => Page,
                        "columns" => Columns,
                        "rows" => Rows,
                        "keep" => Keep(true),
                        "allow" => Keep(false),
                        "width" => Width(number()?),
                        "exact" | "minimum" => Height(number()?, key == "exact"),
                        "table" => TableMargin(number()?),
                        "cell" => CellMargin(number()?),
                        _ => return Err(BAD_COUNT),
                    };
                    let all = self.edit.table(block).ok_or(NOT_IN_TABLE)?;
                    let down = if key == "rows" && area.down.len() == 1 {
                        0..all.len()
                    } else {
                        area.down
                    };
                    let wide = if key == "columns" && area.wide.len() == 1 {
                        0..columns(all)
                    } else {
                        area.wide
                    };
                    self.edit.size_cells(block, down, wide, action)?;
                }
            }
            ui.set_dialog("".into());
            return self.enter_cell(block, at);
        }
        if arg == "repeat" {
            self.edit.toggle_table_header(block, area.down)?;
            ui.set_dialog("".into());
            return Ok(());
        }
        let mut gallery = self
            .edit
            .table(block)
            .and_then(|r| r.iter().flatten().next())
            .map(|c| c.origin.options())
            .unwrap_or_default();
        let line = (!self.tables.erase || arg == "pencil").then_some(Border {
            color: self.tables.ink.unwrap_or([32, 45, 60]),
            style: self.tables.line,
            width: 1.,
            space: 0.,
        });
        let change = match arg {
            "ocean" | "sage" | "sand" | "header" | "total" | "first" | "bands" | "last"
            | "vertical-bands" => {
                match arg {
                    "ocean" => gallery.palette = Palette::Ocean,
                    "sage" => gallery.palette = Palette::Sage,
                    "sand" => gallery.palette = Palette::Sand,
                    "header" => gallery.header = !gallery.header,
                    "total" => gallery.total = !gallery.total,
                    "last" => gallery.last = !gallery.last,
                    "vertical-bands" => gallery.vertical_bands = !gallery.vertical_bands,
                    "first" => gallery.first = !gallery.first,
                    _ => gallery.bands = !gallery.bands,
                }
                if matches!(arg, "ocean" | "sage" | "sand") {
                    Style(gallery)
                } else {
                    Options(gallery)
                }
            }
            "fixed" | "autofit" => FixedLayout(arg == "fixed"),
            "direction" => Direction(!self.mirrored(block)),
            "blue" => Shade(Some([195, 225, 255])),
            "green" => Shade(Some([193, 237, 207])),
            "gold" => Shade(Some([255, 228, 165])),
            "clear" => Shade(None),
            "horizontal" => Rotate(Turn::Horizontal),
            "down" => Rotate(Turn::Down),
            "up" => Rotate(Turn::Up),
            "solid" | "double" | "dash" | "dot" | "erase" => {
                self.tables.erase = arg == "erase";
                self.tables.line = match arg {
                    "double" => BorderStyle::Double,
                    "dash" => BorderStyle::Dashed,
                    "dot" => BorderStyle::Dotted,
                    _ => BorderStyle::Single,
                };
                return Ok(());
            }
            "black" | "navy" | "red" => {
                self.tables.ink = Some(match arg {
                    "navy" => [22, 88, 165],
                    "red" => [185, 35, 45],
                    _ => [32, 45, 60],
                });
                return Ok(());
            }
            "pencil" | "eraser" => {
                self.tables.pen = Some(if arg == "eraser" { None } else { line });
                ui.set_dialog("".into());
                return Ok(());
            }
            "all" | "none" | "top" | "right" | "bottom" | "left" => {
                let edges = ["top", "right", "bottom", "left"]
                    .map(|s| s == arg || matches!(arg, "all" | "none"));
                Lines(edges, if arg == "none" { None } else { line })
            }
            _ => {
                let (v, h) = arg.split_once('-').ok_or(BAD_COUNT)?;
                let vertical = match v {
                    "top" => Vertical::Top,
                    "middle" => Vertical::Center,
                    "bottom" => Vertical::Bottom,
                    _ => return Err(BAD_COUNT),
                };
                let align = match h {
                    "left" => "physical-left",
                    "center" => "center",
                    "right" => "physical-right",
                    _ => return Err(BAD_COUNT),
                };
                Align(vertical, align)
            }
        };
        self.edit
            .format_table(block, area.down, area.wide, change)?;
        ui.set_dialog("".into());
        Ok(())
    }

    fn mirrored(&self, block: usize) -> bool {
        let mut cells = self.edit.table(block).into_iter().flatten().flatten();
        cells.next().is_some_and(|c| c.mirrored)
    }

    pub(super) fn choose_table(&mut self, block: usize) -> Result<()> {
        let rows = self.edit.table(block).ok_or(NOT_IN_TABLE)?;
        let area = Area {
            block,
            down: 0..rows.len(),
            wide: 0..columns(rows),
        };
        self.choose_area(&area, Kind::Table)
    }

    /// Select all, in a table: the text of the paragraph, and then the table.
    pub(super) fn all_in_table(&mut self) -> Result<bool> {
        let Some(cell) = self.cursor.cell else {
            return Ok(false);
        };
        let block = self.cursor.range.focus.block;
        let (start, end) = self.cursor.range.ordered();
        // A text range holds offsets in one paragraph. Select the whole
        // cell when it takes more than one range to cover its contents.
        if !self.has_cells()
            && self
                .edit
                .table(block)
                .and_then(|rows| rows.get(cell.0)?.get(cell.1))
                .is_some_and(|c| c.paragraphs.len() > 1)
        {
            let area = self.table_area()?;
            self.choose_area(&area, Kind::Cells)?;
            return Ok(true);
        }
        let first = self.marker_at(block, Some(cell));
        let whole = start.offset <= first && end.offset == self.text()?.len();
        if !self.has_cells() && !whole {
            return Ok(false);
        }
        self.choose_table(block)?;
        Ok(true)
    }

    fn add_table(&mut self, rows: usize, columns: usize) -> Result<()> {
        let pos = self.cursor.range.focus;
        let block = self.edit.insert_table(pos.block, rows, columns)?;
        // There is always a place to go on after it, as in Word.
        let after = self.edit.document().blocks.get(block + 1);
        if !matches!(after, Some(Block::Paragraph(_))) {
            self.edit.exit_table(block)?;
            self.edit.join_steps()
        }
        self.enter_cell(block, (0, 0))
    }

    /// A row under the last one, as Tab makes it in the last cell.
    pub(super) fn add_last_row(&mut self) -> Result<()> {
        let block = self.cursor.range.focus.block;
        let rows = self.edit.table(block).ok_or(NOT_IN_TABLE)?;
        let new = self.edit.insert_rows(block, rows.len() - 1, 1, true)?;
        self.enter_cell(block, (new, 0))
    }

    fn delete_from_table(&mut self, cmd: &str) -> Result<()> {
        let area = self.table_area()?;
        let block = area.block;
        let left = match cmd {
            "table-delete-row" => self.edit.delete_rows(block, area.down.clone())?,
            "table-delete-column" => self.edit.delete_columns(block, area.wide.clone())?,
            "table-delete" => self.edit.delete_table(block).map(|()| false)?,
            _ => return Err("unknown command"),
        };
        if !left {
            return self.beside_table(block);
        }
        let last = self.edit.table(block).map_or(0, columns).max(1) - 1;
        self.enter_cell(block, (area.down.start, area.wide.start.min(last)))
    }

    /// Put the caret where a table was.
    fn beside_table(&mut self, block: usize) -> Result<()> {
        let blocks = &self.edit.document().blocks;
        let holds = |at: &usize| !matches!(blocks[*at], Block::Break);
        let at = block.min(blocks.len());
        let next = (at..blocks.len()).find(holds);
        let before = (0..at).rev().find(holds);
        let (at, end) = match (next, before) {
            (Some(next), _) if next == block => (next, false),
            (_, Some(before)) => (before, true),
            (Some(next), None) => (next, false),
            _ => return Err("select a paragraph"),
        };
        if let Some(rows) = self.edit.table(at) {
            let row = if end { rows.len() - 1 } else { 0 };
            return self.enter_cell(at, (row, 0));
        }
        let offset = match self.edit.paragraph_text(at) {
            Some(text) if end => text.len(),
            _ => self.marker_len(at),
        };
        self.cursor = Cursor::at(DocPos::new(at, offset));
        self.typing = None;
        Ok(())
    }

    /// Move the rows or the columns by one place, `on` as they are read.
    fn shift(&mut self, area: &Area, rows: bool, on: bool) -> Result<()> {
        let range = if rows { &area.down } else { &area.wide };
        let (block, start) = (area.block, range.start);
        let (whole, _) = if rows {
            self.edit.rows_go(block, range.clone(), start)?
        } else {
            self.edit.columns_go(block, range.clone(), start)?
        };
        let table = self.edit.table(block).ok_or(NOT_IN_TABLE)?;
        let all = if rows { table.len() } else { columns(table) };
        let to = match on {
            true if whole.end < all => whole.end + 1,
            false if whole.start > 0 => whole.start - 1,
            _ => return Ok(()),
        };
        self.move_to(area, rows, to)
    }

    /// Have the rows or the columns of the area stand before `to`. The caret
    /// and the selection go with them.
    fn move_to(&mut self, area: &Area, rows: bool, to: usize) -> Result<()> {
        let block = area.block;
        let cursor = self.cursor;
        let marker = self.marker_at(block, cursor.cell);
        let place = |table: &[Vec<Cell>]| Some(to_grid(table, cursor.cell?));
        let caret = self.edit.table(block).and_then(place);
        let (before, after) = if rows {
            let (whole, _) = self.edit.rows_go(block, area.down.clone(), to)?;
            (whole, self.edit.move_rows(block, area.down.clone(), to)?)
        } else {
            let (whole, _) = self.edit.columns_go(block, area.wide.clone(), to)?;
            (whole, self.edit.move_columns(block, area.wide.clone(), to)?)
        };
        let moved = |(row, column): (usize, usize)| {
            let go = |at: usize| (at + after.start).saturating_sub(before.start);
            if rows {
                (go(row), column)
            } else {
                (row, go(column))
            }
        };
        if let Some(chosen) = cursor.cells {
            let chosen = Chosen {
                from: moved(chosen.from),
                to: moved(chosen.to),
                ..chosen
            };
            return self.choose_cells(block, chosen);
        }
        let (Some(caret), Some((.., p))) = (caret, cursor.cell) else {
            return Ok(());
        };
        let table = self.edit.table(block).ok_or(NOT_IN_TABLE)?;
        let (row, at) = home(table, moved(caret)).ok_or("table cell out of bounds")?;
        self.cursor.cell = Some((row, at, p));
        // The number of a list may be another one there.
        let now = self.marker_at(block, self.cursor.cell);
        for pos in [&mut self.cursor.range.anchor, &mut self.cursor.range.focus] {
            pos.offset = pos.offset.saturating_sub(marker) + now
        }
        self.cursor.forget();
        Ok(())
    }

    /// Where the rows and the columns of a table are on a page.
    fn grid(&self, page: usize, block: usize) -> Option<Grid> {
        let table = self.edit.table(block)?;
        let mut grid = Grid {
            rows: vec![],
            edges: BTreeMap::new(),
        };
        for src in self.layout.page_lines(page) {
            let Some((row, at, _, area)) = src.cell.filter(|_| src.block == block) else {
                continue;
            };
            let Some(cell) = table.get(row).and_then(|r| r.get(at)) else {
                continue;
            };
            let bottom = area.y + area.h;
            match grid.rows.last_mut().filter(|last| last.0 == row) {
                Some(last) => {
                    last.1 = last.1.min(area.y);
                    last.2 = last.2.max(bottom);
                }
                None => grid.rows.push((row, area.y, bottom)),
            }
            let (left, right) = (area.x, area.x + area.w);
            let (start, end) = if cell.mirrored {
                (right, left)
            } else {
                (left, right)
            };
            grid.edges.entry(cell.column).or_insert(start);
            grid.edges
                .entry(cell.column + cell.span.max(1))
                .or_insert(end);
        }
        (!grid.rows.is_empty()).then_some(grid)
    }

    /// Where the selected cells are on a page.
    pub(super) fn cell_rects(&self, page: usize) -> Vec<Rect> {
        let area = self.chosen_area();
        let grid = area.and_then(|area| Some((self.grid(page, area.block)?, area)));
        let Some((grid, area)) = grid else {
            return vec![];
        };
        let table = self.edit.table(area.block).unwrap_or_default();
        let mut out = vec![];
        for &row in grid.rows.iter().filter(|row| area.down.contains(&row.0)) {
            let cells = table[row.0].iter().filter(|c| meets(c, &area.wide));
            out.extend(cells.filter_map(|cell| grid.cell(row, cell)))
        }
        out
    }

    /// What a press at a place of a page does with a table there.
    fn grip(&self, page: usize, x: f32, y: f32) -> Option<Grip> {
        let kind = self.cursor.cells.map(|chosen| chosen.kind);
        if self.can_edit()
            && matches!(kind, Some(Kind::Rows | Kind::Columns))
            && self.cell_rects(page).iter().any(|r| r.contains(x, y))
        {
            return Some(Grip::Chosen);
        }
        let mut last = None;
        for src in self.layout.page_lines(page) {
            if src.cell.is_none() || last.replace(src.block) == Some(src.block) {
                continue;
            }
            let Some(grid) = self.grid(page, src.block) else {
                continue;
            };
            let (left, right) = grid.sides();
            let (top, bottom) = (grid.rows[0].1, grid.rows[grid.rows.len() - 1].2);
            if self.can_edit() && grid.holds_x(x) && (top..=bottom + 2.).contains(&y) {
                let block = src.block;
                let mirrored = self.mirrored(block);
                for &(index, start, end) in &grid.rows {
                    if (end - y).abs() <= 2. {
                        return Some(Grip::Resize(Resize {
                            block,
                            index,
                            vertical: false,
                            mirrored,
                            guide: Rect {
                                x: left,
                                y: end,
                                w: right - left,
                                h: end - start,
                            },
                            delta: 0.,
                        }));
                    }
                }
                if let Some(row) = grid.row(y).and_then(|i| self.edit.table(block)?.get(i)) {
                    for c in row {
                        let edge = c.column + c.span.max(1);
                        if let Some(&at) = grid.edges.get(&edge).filter(|at| (**at - x).abs() <= 2.)
                        {
                            return Some(Grip::Resize(Resize {
                                block,
                                index: edge - 1,
                                vertical: true,
                                mirrored,
                                guide: Rect {
                                    x: at,
                                    y: top,
                                    w: 1.,
                                    h: bottom - top,
                                },
                                delta: 0.,
                            }));
                        }
                    }
                }
            }
            let beside = !grid.holds_x(x) && (left - BESIDE..=right + BESIDE).contains(&x);
            // A press on text is for the text.
            let text = |y: f32, x: Option<f32>| {
                let mut lines = self.layout.page_lines(page).iter();
                lines.any(|other| {
                    let r = self.line(other).bounds;
                    other.block != src.block
                        && (r.y..r.y + r.h).contains(&y)
                        && x.is_none_or(|x| (r.x..r.x + r.w).contains(&x))
                })
            };
            if beside && (top..=bottom).contains(&y) && !text(y, Some(x)) {
                return Some(Grip::Row(src.block, grid.row(y)?));
            }
            let above = (top - ABOVE..top).contains(&y) && !text(y, None);
            // With little room above it, the edge itself is for the columns.
            let edge = (top..top + INSIDE).contains(&y) && text(top - INSIDE, None);
            if grid.holds_x(x) && (above || edge) {
                return Some(Grip::Column(src.block, grid.column(x)?));
            }
        }
        None
    }

    pub(super) fn can_edit(&self) -> bool {
        self.view_only.is_none() && !self.restricted
    }

    /// What the pointer shows at a place of a page on screen: 1 and 2 where a
    /// press selects a row or a column, 3 where it takes them.
    pub(super) fn grip_at(&self, page: usize, x: f32, y: f32) -> i32 {
        let page = self.page_of(page);
        match page.and_then(|page| self.grip(page, x, y)) {
            Some(Grip::Row(..)) => 1,
            Some(Grip::Column(..)) => 2,
            Some(Grip::Chosen) => 3,
            Some(Grip::Resize(r)) => {
                if r.vertical {
                    4
                } else {
                    5
                }
            }
            None => 0,
        }
    }

    /// A press, or a drag with `extend`, on a table. Whether it was one.
    pub(super) fn hit_table(&mut self, page: usize, x: f32, y: f32, extend: bool) -> Result<bool> {
        if !extend {
            if let Some(line) = self.tables.pen.take() {
                self.must_edit()?;
                let hit = self.layout.page_lines(page).iter().find_map(|src| {
                    let (row, at, _, rect) = src.cell?;
                    let cell = self.edit.table(src.block)?.get(row)?.get(at)?;
                    if !rect.contains(x, y) {
                        return None;
                    }
                    let grid = self.grid(page, src.block)?;
                    let bounds = grid.rows.iter().find(|r| r.0 == row)?;
                    let area = Rect {
                        y: bounds.1,
                        h: bounds.2 - bounds.1,
                        ..rect
                    };
                    if !area.contains(x, y) {
                        return None;
                    }
                    let dist = [
                        y - area.y,
                        area.x + area.w - x,
                        area.y + area.h - y,
                        x - area.x,
                    ];
                    let side = (0..4).min_by(|&a, &b| dist[a].total_cmp(&dist[b]))?;
                    Some((
                        src.block,
                        row,
                        cell.column..cell.column + cell.span.max(1),
                        side,
                    ))
                });
                if let Some((block, row, wide, side)) = hit {
                    let edges = std::array::from_fn(|i| i == side);
                    self.edit.format_table(
                        block,
                        row..row + 1,
                        wide,
                        nosos_core::table::TableFormat::Lines(edges, line),
                    )?;
                    return Ok(true);
                }
            }
        }
        if extend {
            if self.tables.moving.is_some() {
                self.drag_over(page, x, y);
                return Ok(true);
            }
            let Some(chosen) = self.cursor.cells.filter(|c| c.kind != Kind::Cells) else {
                return Ok(false);
            };
            let block = self.cursor.range.focus.block;
            let to = self.grid(page, block).and_then(|grid| match chosen.kind {
                Kind::Rows => Some((grid.row(y)?, chosen.to.1)),
                Kind::Columns => Some((chosen.to.0, grid.column(x)?)),
                _ => None,
            });
            if let Some(to) = to.filter(|to| *to != chosen.to) {
                self.go_choose(block, Chosen { to, ..chosen })?
            }
            return Ok(true);
        }
        self.tables.moving = None;
        let (block, row, column, kind) = match self.grip(page, x, y) {
            None => return Ok(false),
            Some(Grip::Resize(r)) => {
                self.must_edit()?;
                let target = if r.vertical {
                    (
                        self.grid(page, r.block).and_then(|g| g.row(y)).unwrap_or(0),
                        r.index,
                    )
                } else {
                    (
                        r.index,
                        self.edit.table(r.block).ok_or(NOT_IN_TABLE)?[r.index][0].column,
                    )
                };
                self.enter_cell(r.block, target)?;
                self.tables.moving = Some(Moving {
                    resize: Some(r),
                    rows: !r.vertical,
                    at: (page, x, y),
                    dragged: false,
                    to: None,
                    line: None,
                });
                return Ok(true);
            }
            Some(Grip::Chosen) => {
                self.tables.moving = Some(Moving {
                    resize: None,
                    rows: self.cursor.cells.is_some_and(|c| c.kind == Kind::Rows),
                    at: (page, x, y),
                    dragged: false,
                    to: None,
                    line: None,
                });
                return Ok(true);
            }
            Some(Grip::Row(block, row)) => (block, row, 0, Kind::Rows),
            Some(Grip::Column(block, column)) => (block, 0, column, Kind::Columns),
        };
        let at = (row, column);
        let chosen = Chosen {
            kind,
            from: at,
            to: at,
            text: None,
        };
        self.go_choose(block, chosen)?;
        Ok(true)
    }

    /// The pointer holds rows or columns over a place: where would they go?
    fn drag_over(&mut self, page: usize, x: f32, y: f32) {
        let Some(mut moving) = self.tables.moving.take() else {
            return;
        };
        let (from, px, py) = moving.at;
        if moving.dragged || page != from || (x - px).hypot(y - py) >= DRAG {
            moving.dragged = true;
            if let Some(r) = &mut moving.resize {
                let mut line = r.guide;
                if r.vertical {
                    line.x += x - px;
                    r.delta = if r.mirrored { px - x } else { x - px };
                } else {
                    line.y += y - py;
                    line.h = 1.;
                    r.delta = y - py;
                }
                moving.line = Some((from, line));
            } else {
                (moving.to, moving.line) = self.drop_line(moving.rows, page, x, y);
            }
        }
        self.tables.moving = Some(moving)
    }

    fn drop_line(
        &self,
        rows: bool,
        page: usize,
        x: f32,
        y: f32,
    ) -> (Option<usize>, Option<(usize, Rect)>) {
        let found = self
            .chosen_area()
            .and_then(|area| Some((self.grid(page, area.block)?, area)));
        let Some((grid, area)) = found else {
            return (None, None);
        };
        // The lines between the rows, or the columns, that are on the page.
        let edges: Vec<(usize, f32)> = if rows {
            let tops = grid.rows.iter().map(|r| (r.0, r.1));
            let last = grid.rows.last().map(|r| (r.0 + 1, r.2));
            tops.chain(last).collect()
        } else {
            grid.edges.iter().map(|(at, x)| (*at, *x)).collect()
        };
        let place = if rows { y } else { x };
        let away = |edge: &(usize, f32)| (edge.1 - place).abs();
        let near = edges.iter().min_by(|a, b| away(a).total_cmp(&away(b)));
        let Some(&(to, _)) = near else {
            return (None, None);
        };
        let go = if rows {
            self.edit.rows_go(area.block, area.down, to)
        } else {
            self.edit.columns_go(area.block, area.wide, to)
        };
        let Ok((range, to)) = go else {
            // Letting go says why.
            return (Some(to), None);
        };
        if (range.start..=range.end).contains(&to) {
            return (None, None);
        }
        let (left, right) = grid.sides();
        let (top, bottom) = (grid.rows[0].1, grid.rows[grid.rows.len() - 1].2);
        let line = edges.iter().find(|edge| edge.0 == to).map(|&(_, at)| {
            if rows {
                Rect {
                    x: left,
                    y: at - 1.,
                    w: right - left,
                    h: 2.,
                }
            } else {
                Rect {
                    x: at - 1.,
                    y: top,
                    w: 2.,
                    h: bottom - top,
                }
            }
        });
        (Some(to), line.map(|line| (page, line)))
    }

    /// The pointer lets go of the rows or columns it held. A press without a
    /// drag puts the caret there.
    fn let_go(&mut self, cancel: bool) -> Result<()> {
        let Some(moving) = self.tables.moving.take().filter(|_| !cancel) else {
            return Ok(());
        };
        if let Some(r) = moving.resize {
            if !moving.dragged || r.delta == 0. {
                return Ok(());
            }
            use nosos_core::table::Sizing;
            let range = r.index..r.index + 1;
            return if r.vertical {
                self.edit
                    .size_cells(r.block, 0..1, range, Sizing::Divider(r.delta))
            } else {
                self.edit.size_cells(
                    r.block,
                    range,
                    0..1,
                    Sizing::Height((r.guide.h + r.delta).clamp(1., 2000.), true),
                )
            };
        }
        if !moving.dragged {
            let (page, x, y) = moving.at;
            self.cursor.cells = None;
            return self.hit_page(page, x, y, false);
        }
        match (moving.to, self.chosen_area()) {
            (Some(to), Some(area)) => self.move_to(&area, moving.rows, to),
            _ => Ok(()),
        }
    }

    /// What the window shows of the table the caret is in.
    pub(super) fn table_state(&self, arabic: bool) -> TableState {
        let mut state = TableState::default();
        let Ok(area) = self.table_area() else {
            return state;
        };
        if self.viewed.is_some() || self.has_picture() {
            return state;
        }
        let table = self.edit.table(area.block).unwrap_or_default();
        let kind = self.cursor.cells.map(|chosen| chosen.kind);
        let gallery = table
            .iter()
            .flatten()
            .next()
            .map(|c| c.origin.options())
            .unwrap_or_default();
        state.keep = table[area.down.start][0].origin.keep;
        state.first = gallery.first;
        state.last_column = gallery.last;
        state.vertical_bands = gallery.vertical_bands;
        state.fixed_layout = table[area.down.start][0].origin.fixed_layout == Some(true);
        state.header = gallery.header;
        state.repeating = area.down.end <= nosos_core::table::header_rows(table);
        state.total = gallery.total;
        state.bands = gallery.bands;
        state.rtl_table = self.mirrored(area.block);
        state.drawing = self.tables.pen.is_some();
        state.shown = self.can_edit();
        state.selected = kind.is_some();
        state.moving = self.tables.moving.is_some();
        let (rows, wide) = (area.down.len(), area.wide.len());
        state.place = match (kind, arabic) {
            (None, false) => format!(
                "Table: row {} of {}, column {} of {}",
                area.down.start + 1,
                table.len(),
                area.wide.start + 1,
                columns(table)
            ),
            (None, true) => format!(
                "جدول: الصف {} من {}، العمود {} من {}",
                area.down.start + 1,
                table.len(),
                area.wide.start + 1,
                columns(table)
            ),
            (Some(Kind::Table), false) => "The whole table is selected".into(),
            (Some(Kind::Table), true) => "الجدول كله محدد".into(),
            (Some(Kind::Rows), false) => format!("Selected rows: {rows}"),
            (Some(Kind::Rows), true) => format!("عدد الصفوف المحددة: {rows}"),
            (Some(Kind::Columns), false) => format!("Selected columns: {wide}"),
            (Some(Kind::Columns), true) => format!("عدد الأعمدة المحددة: {wide}"),
            (Some(Kind::Cells), false) => format!("Selected cells: {rows} by {wide}"),
            (Some(Kind::Cells), true) => format!("الخلايا المحددة: {rows} في {wide}"),
        }
        .into();
        if let Some((r, c, p)) = self.cursor.cell.filter(|_| kind.is_none()) {
            if let Some((row, col)) = table[r][c].inner_place(p) {
                state.place = if arabic {
                    format!("{}، جدول داخلي، الصف {row}، العمود {col}", state.place)
                } else {
                    format!("{}, inner table, row {row}, column {col}", state.place)
                }
                .into();
            }
            let cell = &table[r][c];
            if cell.span > 1 || cell.rows > 1 {
                state.place = if arabic {
                    format!(
                        "{}، خلية مدمجة، {} في {}",
                        state.place, cell.rows, cell.span
                    )
                } else {
                    format!(
                        "{}, merged cell, {} by {}",
                        state.place, cell.rows, cell.span
                    )
                }
                .into();
            }
            let count = table[r][c].paragraphs.len();
            if count > 1 {
                state.place = if arabic {
                    format!("{}، الفقرة {} من {count}", state.place, p + 1)
                } else {
                    format!("{}, paragraph {} of {count}", state.place, p + 1)
                }
                .into();
            }
        }
        let line = self.tables.moving.as_ref().and_then(|m| m.line);
        let line = line.and_then(|(page, line)| {
            let page = if self.in_margin() {
                self.page_shown()
            } else {
                page
            };
            self.on_canvas(page, line)
        });
        if let Some(line) = line {
            state.dropping = true;
            (state.x, state.y) = (line.x, line.y);
            (state.w, state.h) = (line.w, line.h);
        }
        state
    }
}

/// The place of the grid where a cell stands.
fn to_grid(rows: &[Vec<Cell>], (row, at, _): (usize, usize, usize)) -> (usize, usize) {
    let cell = rows.get(row).and_then(|r| r.get(at));
    (row, cell.map_or(0, |c| c.column))
}
