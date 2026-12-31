// SPDX-License-Identifier: MPL-2.0
//! The rows and columns of a table: how its cells look by their place in it,
//! and what adding, deleting and moving rows and columns does to them.
use crate::{theme::Look, Border, Cell, Color};
use std::{collections::HashMap, ops::Range, sync::Arc};

pub(crate) type Rows = Vec<Vec<Cell>>;

/// The borders of a table or a cell: top, right, bottom, left, and those
/// between rows and between columns. Nothing said, no border, or its line.
pub(crate) type Sides = [Option<Option<Border>>; 6];

/// What a part of a table's style says of its cells.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Dress {
    pub shade: Option<Option<Color>>,
    pub margins: [Option<f32>; 4],
    pub sides: Sides,
}
impl Dress {
    /// What `self` says, and `base` where it says nothing.
    pub fn over(self, base: Self) -> Self {
        Self {
            shade: self.shade.or(base.shade),
            margins: std::array::from_fn(|i| self.margins[i].or(base.margins[i])),
            sides: std::array::from_fn(|i| self.sides[i].or(base.sides[i])),
        }
    }
}

/// The parts of a table that a style can treat specially.
pub(crate) const PARTS: [&str; 12] = [
    "band1Horz",
    "band2Horz",
    "band1Vert",
    "band2Vert",
    "firstCol",
    "lastCol",
    "firstRow",
    "lastRow",
    "nwCell",
    "neCell",
    "swCell",
    "seCell",
];

/// What the file says of a whole table, for telling how a cell looks at any
/// place in it.
#[derive(Clone, Debug)]
pub struct TableLook {
    pub(crate) word: bool,
    pub(crate) look: Look,
    pub(crate) sizes: [usize; 2],
    /// The id of its style.
    pub(crate) style: Arc<str>,
    pub(crate) borders: Sides,
    /// The shading behind all cells.
    pub(crate) ground: Option<Color>,
    /// What the style says of every cell.
    pub(crate) whole: Dress,
    /// What it says of its parts, and whether that is of their text too.
    pub(crate) special: Vec<(&'static str, Dress, bool)>,
}
impl TableLook {
    /// The parts of the table that say something of the text in a cell, the
    /// strongest last. `at` is the row and the column, `of` how many there are.
    pub(crate) fn text(&self, at: [usize; 2], of: [usize; 2], cnf: u16) -> Vec<&'static str> {
        if self.special.iter().all(|s| !s.2) {
            return vec![];
        }
        let parts = self
            .look
            .parts(at, of, cnf)
            .into_iter()
            .map(|(name, _)| name);
        parts
            .filter(|name| self.special.iter().any(|s| s.0 == *name && s.2))
            .collect()
    }
}

/// What the file says of one cell itself.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CellDress {
    pub fill: Option<Option<Color>>,
    pub sides: [Option<Option<Border>>; 4],
    /// The line where nothing else says one.
    pub plain: Option<Border>,
}

/// Omitted columns participate in row sizing but have no content or hit area.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RowGap {
    pub span: usize,
    pub width: Option<f32>,
    pub relative_width: Option<f32>,
}

/// Where a cell came from: the numbers of its row and of itself among those of
/// the source, from one. Zero is for a table that the source does not have.
#[derive(Clone, Debug, Default)]
pub struct CellOrigin {
    pub keep: bool,
    /// Individual column widths hidden under a spanning cell.
    pub(crate) tracks: Vec<f32>,
    pub table_margins: Option<[f32; 4]>,
    pub custom_margins: bool,
    pub(crate) gaps: Option<Arc<[RowGap; 2]>>,
    pub vertical: Vertical,
    pub turn: Turn,
    pub gallery: Option<Gallery>,
    /// Explicit layout preference. None preserves an unspecified source mode.
    pub fixed_layout: Option<bool>,
    pub(crate) cnf: u16,
    pub(crate) direct_padding: [Option<f32>; 4],
    // Source byte positions identify a cell and all its descendants. Text lives
    // once, in the outer cell's editable paragraph stream.
    pub(crate) inner: Range<u32>,
    pub(crate) nested: Vec<Arc<Rows>>,
    pub(crate) look: Option<Arc<TableLook>>,
    pub(crate) dress: CellDress,
    /// The parts of the table whose word on the text its text has.
    pub(crate) text: Vec<&'static str>,
    pub(crate) row: u32,
    pub(crate) cell: u32,
    /// The row is a new one that looks like that of the source.
    pub(crate) new_row: bool,
    /// The same of the cell.
    pub(crate) new_cell: bool,
    /// The tracked changes of the table, of the row and of the cell itself.
    /// Each cell knows all three, as any of them may go first.
    pub(crate) revisions: Vec<Arc<crate::review::Info>>,
}
impl CellOrigin {
    pub fn options(&self) -> Gallery {
        self.gallery.unwrap_or_else(|| {
            self.look.as_ref().map_or_else(Gallery::default, |t| {
                Gallery::from_look(Palette::Ocean, &t.look)
            })
        })
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        let key = |o: &Self| (o.row, o.cell, o.new_row, o.new_cell);
        key(self) == key(other)
            && self.vertical == other.vertical
            && self.turn == other.turn
            && self.gallery == other.gallery
            && self.fixed_layout == other.fixed_layout
            && self.options() == other.options()
            && self.dress.fill == other.dress.fill
            && self.dress.sides == other.dress.sides
    }
}

/// Tell how each cell looks: what it says itself, what the parts of the table
/// it is in say, and what the whole table says.
pub(crate) fn resolve(rows: &mut [Vec<Cell>]) {
    let Some(table) = rows.iter().flatten().find_map(|c| c.origin.look.clone()) else {
        // A table made here says all of it in its cells.
        return;
    };
    let count = rows.len();
    let borders = table.borders;
    let mut inside: Vec<Vec<[Option<Border>; 2]>> = Vec::with_capacity(count);
    // Whether each side comes from the cell itself, or from its part of
    // the table: such a border goes before one of the whole table.
    let mut own: Vec<Vec<[bool; 4]>> = Vec::with_capacity(count);
    // The first cell of the merged ones in each column.
    let mut roots: HashMap<usize, (usize, usize)> = HashMap::new();
    for i in 0..count {
        let cells = rows[i].len();
        let (mut inner, mut owned) = (Vec::with_capacity(cells), Vec::with_capacity(cells));
        for j in 0..cells {
            // The borders and shading of the parts of the table this cell
            // is in, from the weakest to the strongest.
            let mut styled: Vec<(Dress, [bool; 4])> = vec![];
            let parts = match table.style.is_empty() {
                true => vec![],
                false => table
                    .look
                    .parts([i, j], [count, cells], rows[i][j].origin.cnf),
            };
            for (name, sides) in parts {
                if name.is_empty() {
                    // Its shading is the ground of the table.
                    let whole = Dress {
                        shade: None,
                        ..table.whole
                    };
                    styled.push((whole, sides))
                } else if let Some(part) = table.special.iter().find(|s| s.0 == name) {
                    styled.push((part.1, sides))
                }
            }
            let cell = &mut rows[i][j];
            if table.word
                && (!cell.origin.custom_margins
                    || cell.origin.direct_padding.iter().any(Option::is_some))
            {
                let base = cell.origin.table_margins.unwrap_or([0., 5.4, 0., 5.4]);
                let padding: [_; 4] = std::array::from_fn(|k| {
                    cell.origin.direct_padding[k]
                        .or_else(|| styled.iter().rev().find_map(|(part, _)| part.margins[k]))
                });
                cell.cell_margins = if padding.iter().any(Option::is_some) {
                    Some(std::array::from_fn(|k| padding[k].unwrap_or(base[k])))
                } else {
                    cell.origin.table_margins
                };
            }
            let (says, column) = (cell.origin.dress, cell.column);
            let shade = says.fill;
            let mut fill = shade
                .or_else(|| styled.iter().rev().find_map(|(part, _)| part.shade))
                .unwrap_or(table.ground);
            // Of the cell itself, or of its parts of the table. A side in
            // the middle of a part has that part's inside border.
            let local: [_; 4] = std::array::from_fn(|i| {
                says.sides[i].or_else(|| {
                    styled
                        .iter()
                        .rev()
                        .find_map(|(part, outer)| part.sides[if outer[i] { i } else { 4 + i % 2 }])
                })
            });
            owned.push(local.map(|side| side.flatten().is_some()));
            let mut sides: [_; 4] = std::array::from_fn(|side| {
                let of = match side {
                    0 if i > 0 => 4,
                    3 if j > 0 => 5,
                    _ => side,
                };
                local[side].or(borders[of]).unwrap_or(says.plain)
            });
            let mut edges = [
                local[1].or(borders[5]).unwrap_or(says.plain),
                local[2].or(borders[4]).unwrap_or(says.plain),
            ];
            if !cell.continuation {
                roots.insert(column, (i, j));
            } else if let Some((r, c)) = roots.get(&column).filter(|_| table.word) {
                // Merged cells are one, with the shade of the first.
                let root = &rows[*r][*c];
                fill = root.fill;
                if local[2].is_none() && root.sides[2].is_some() {
                    sides[2] = root.sides[2];
                    edges[1] = root.sides[2]
                }
            }
            inner.push(edges);
            let cell = &mut rows[i][j];
            cell.fill = fill;
            cell.sides = sides
        }
        inside.push(inner);
        own.push(owned)
    }
    // Two cells share the line between them. One that says how it looks
    // goes before one that only has the look of the whole table.
    for i in 0..count {
        for j in 0..rows[i].len() {
            if j + 1 < rows[i].len() {
                match (own[i][j][1], own[i][j + 1][3]) {
                    (true, false) => rows[i][j + 1].sides[3] = inside[i][j][0],
                    (false, true) => inside[i][j][0] = rows[i][j + 1].sides[3],
                    _ => (),
                }
            }
            let (column, span) = (rows[i][j].column, rows[i][j].span);
            let Some(below) = rows.get(i + 1).and_then(|next| {
                let k = next.binary_search_by_key(&column, |c| c.column).ok()?;
                (next[k].span == span && !next[k].continuation).then_some(k)
            }) else {
                continue;
            };
            match (own[i][j][2], own[i + 1][below][0]) {
                (true, false) => rows[i + 1][below].sides[0] = inside[i][j][1],
                (false, true) => inside[i][j][1] = rows[i + 1][below].sides[0],
                _ => (),
            }
        }
    }
    for (i, row) in rows.iter_mut().enumerate() {
        let cells = row.len();
        for (j, cell) in row.iter_mut().enumerate() {
            if j + 1 < cells {
                cell.sides[1] = inside[i][j][0]
            }
            if i + 1 < count {
                cell.sides[2] = inside[i][j][1]
            }
            if cell.mirrored {
                cell.sides.swap(1, 3)
            }
        }
    }
}

/// The cells that are in other parts of the table than their text looks like,
/// by row and place, with those parts.
pub(crate) fn other_parts(rows: &Rows) -> Vec<(usize, usize, Vec<&'static str>)> {
    let mut out = vec![];
    for (i, row) in rows.iter().enumerate() {
        for (j, cell) in row.iter().enumerate() {
            let Some(look) = &cell.origin.look else {
                continue;
            };
            let parts = look.text([i, j], [rows.len(), row.len()], cell.origin.cnf);
            if parts != cell.origin.text
                || cell
                    .paragraphs
                    .iter()
                    .any(|p| p.format.table_conditions != 0)
            {
                out.push((i, j, parts))
            }
        }
    }
    out
}

/// Count again which cells are merged with those under them. What went on from
/// a cell that is gone stands for itself.
pub(crate) fn relink(rows: &mut Rows) {
    let mut roots: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut last: HashMap<usize, (usize, usize)> = HashMap::new();
    for i in 0..rows.len() {
        for j in 0..rows[i].len() {
            let column = rows[i][j].column;
            rows[i][j].rows = 1;
            rows[i][j].continues = false;
            let root = roots.get(&column).filter(|_| rows[i][j].continuation);
            if let Some(&(r, c)) = root {
                rows[r][c].rows += 1;
                if let Some(&(r, c)) = last.get(&column) {
                    rows[r][c].continues = true
                }
            } else {
                rows[i][j].continuation = false;
                roots.insert(column, (i, j));
            }
            last.insert(column, (i, j));
        }
    }
}

/// The number of columns of the grid that the cells stand in.
pub fn columns(rows: &[Vec<Cell>]) -> usize {
    let ends = rows.iter().filter_map(|row| row.last());
    ends.map(|c| c.column + c.span.max(1)).max().unwrap_or(0)
}

/// The cell of a row that stands in a column of the grid.
pub fn cell_at(row: &[Cell], column: usize) -> Option<usize> {
    let i = row.partition_point(|c| c.column + c.span.max(1) <= column);
    row.get(i).filter(|c| c.column <= column).map(|_| i)
}

/// The width of each column of the grid, where the cells tell it.
pub(crate) fn widths(rows: &[Vec<Cell>], width: fn(&Cell) -> Option<f32>) -> Vec<Option<f32>> {
    let mut out = vec![None; columns(rows)];
    // From cells of one column first, then from the wider ones.
    let mut cells: Vec<&Cell> = rows.iter().flatten().collect();
    cells.sort_by_key(|c| c.span);
    for cell in cells {
        let Some(all) = width(cell) else { continue };
        let of = cell.column..cell.column + cell.span.max(1);
        let tracks = &cell.origin.tracks;
        if tracks.len() == of.len() && (tracks.iter().sum::<f32>() - all).abs() < 0.06 {
            for (v, w) in out[of].iter_mut().zip(tracks) {
                v.get_or_insert(*w);
            }
            continue;
        }
        let known: f32 = out[of.clone()].iter().flatten().sum();
        let open = out[of.clone()].iter().filter(|w| w.is_none()).count();
        for w in out[of].iter_mut().filter(|w| w.is_none()) {
            *w = Some(((all - known) / open as f32).max(1.))
        }
    }
    out
}

/// How wide a cell across these columns is, or `own` where they do not tell.
fn across_of(all: &[Option<f32>], of: Range<usize>, own: Option<f32>) -> Option<f32> {
    own?;
    all[of].iter().copied().sum::<Option<f32>>().or(own)
}

/// Whether all rows stand in the same columns from the first to the last.
pub(crate) fn even(rows: &[Vec<Cell>]) -> bool {
    let all = columns(rows);
    let end = |c: &Cell| c.column + c.span.max(1);
    let full = |row: &Vec<Cell>| {
        row.first().is_some_and(|c| c.column == 0) && row.last().is_some_and(|c| end(c) == all)
    };
    rows.iter().all(full)
}

/// An empty cell that looks like `cell`. It has the first paragraph of that,
/// for its format alone.
pub(crate) fn like(cell: &Cell, new_row: bool) -> Cell {
    let first = cell.paragraphs.first();
    let mut format = first.map_or_else(Default::default, |p| p.format.clone());
    // A save writes the style of a paragraph the file does not have, and what
    // is different from it.
    format.restyled |= format.source != 0;
    format.source = 0;
    format.inner = 0;
    format.table_conditions = 0;
    format.page_break = false;
    format.break_after = false;
    format.graphics = None;
    format.undrawn = false;
    format.bookmarks = None;
    format.anchors = None;
    format.mark_revision = None;
    Cell {
        column: cell.column,
        mirrored: cell.mirrored,
        sides: cell.sides,
        relative_width: cell.relative_width,
        table_width: cell.table_width,
        table_fraction: cell.table_fraction,
        continues: false,
        paragraphs: vec![crate::Paragraph {
            format,
            runs: vec![],
        }],
        width: cell.width,
        span: cell.span,
        rows: 1,
        fill: cell.fill,
        border: cell.border,
        continuation: false,
        row_height: cell.row_height,
        header_row: cell.header_row && !new_row,
        table_indent: cell.table_indent,
        cell_margins: cell.cell_margins,
        auto_width: cell.auto_width,
        origin: CellOrigin {
            nested: vec![],
            cnf: 0,
            new_row: cell.origin.new_row || new_row,
            new_cell: true,
            revisions: vec![],
            ..cell.origin.clone()
        },
    }
}

/// A gap ends the header prefix. Never cut a vertical merge at its bottom.
pub fn header_rows(rows: &[Vec<Cell>]) -> usize {
    let count = rows
        .iter()
        .take_while(|r| r.first().is_some_and(|c| c.header_row))
        .count();
    whole_rows(rows, 0..count).end
}

/// Rows that belong together: with every row of the cells merged across them.
pub fn whole_rows(rows: &[Vec<Cell>], range: Range<usize>) -> Range<usize> {
    let mut out = range.start.min(rows.len())..range.end.min(rows.len());
    let continued = |i: usize| {
        rows.get(i)
            .is_some_and(|r| r.iter().any(|c| c.continuation))
    };
    while out.start > 0 && continued(out.start) {
        out.start -= 1
    }
    while out.end > out.start && continued(out.end) {
        out.end += 1
    }
    out
}

/// Columns that belong together: with every column of the cells across them.
pub fn whole_columns(rows: &[Vec<Cell>], range: Range<usize>) -> Range<usize> {
    let all = columns(rows);
    let mut out = range.start.min(all)..range.end.min(all);
    loop {
        let was = out.clone();
        if !out.is_empty() {
            for cell in rows.iter().flatten() {
                let (start, end) = (cell.column, cell.column + cell.span.max(1));
                if start < out.end && end > out.start {
                    out = out.start.min(start)..out.end.max(end)
                }
            }
        }
        if out == was {
            return out;
        }
    }
}

/// Add `count` empty rows that look like the row `model`, above the row `at`.
pub(crate) fn insert_rows(rows: &mut Rows, at: usize, count: usize, model: usize) {
    let Some(from) = rows.get(model) else { return };
    // A cell merged across this place grows with it.
    let through = |cell: &Cell| {
        let under = rows.get(at).filter(|_| at > 0);
        let same = |c: &&Cell| c.column == cell.column && c.span == cell.span;
        under.is_some_and(|r| r.iter().find(same).is_some_and(|c| c.continuation))
    };
    let header_row = at < header_rows(rows);
    let row: Vec<Cell> = from
        .iter()
        .map(|cell| Cell {
            header_row,
            continuation: through(cell),
            ..like(cell, true)
        })
        .collect();
    rows.splice(at..at, std::iter::repeat_n(row, count));
    settle(rows)
}

/// Take rows away. A cell that is merged with some below them stays there,
/// with all that is in it.
pub(crate) fn delete_rows(rows: &mut Rows, range: Range<usize>) {
    let below = range.end;
    if below < rows.len() {
        let mut stay: Vec<(usize, usize, usize)> = vec![];
        for (i, row) in rows.iter().enumerate().take(below).skip(range.start) {
            for (j, cell) in row.iter().enumerate() {
                if !cell.continuation && i + cell.rows > below {
                    let next = rows[below].iter();
                    let found = next
                        .enumerate()
                        .find(|(_, c)| c.column == cell.column && c.continuation);
                    if let Some((k, _)) = found {
                        stay.push((i, j, k))
                    }
                }
            }
        }
        for (i, j, k) in stay {
            let mut cell = std::mem::take(&mut rows[i][j]);
            let old = &rows[below][k];
            cell.row_height = old.row_height;
            cell.origin.row = old.origin.row;
            cell.origin.new_row = old.origin.new_row;
            cell.span = old.span;
            rows[below][k] = cell
        }
    }
    rows.drain(range);
    settle(rows)
}

/// Add `count` empty columns before the column `at` of the grid. They look
/// like the one after them, or with `after` like the one before them.
/// `room` is the width the table has on the page.
pub(crate) fn insert_columns(rows: &mut Rows, at: usize, count: usize, after: bool, room: f32) {
    let model = if after { at.wrapping_sub(1) } else { at };
    let fixed = widths(rows, |c| c.width);
    let relative = widths(rows, |c| c.relative_width);
    let width = |all: &[Option<f32>]| all.get(model).copied().flatten();
    let (wide, part) = (width(&fixed), width(&relative));
    for row in rows.iter_mut() {
        let Some((start, end)) = row
            .first()
            .zip(row.last())
            .map(|(a, b)| (a.column, b.column + b.span.max(1)))
        else {
            continue;
        };
        let place = row.partition_point(|c| c.column < at);
        // Whether the row has a cell in the column the new ones look like.
        let inside = match after {
            true => start < at && at <= end,
            false => start <= at && at < end,
        };
        // Inside a cell that is as wide as several columns, it gets wider.
        let across = place.checked_sub(1).map(|i| &mut row[i]);
        if let Some(cell) = across.filter(|c| c.column + c.span.max(1) > at) {
            let of = cell.column..cell.column + cell.span.max(1);
            cell.span = of.len() + count;
            let more = |w: Option<f32>| w.unwrap_or(0.) * count as f32;
            cell.width = across_of(&fixed, of.clone(), cell.width).map(|w| w + more(wide));
            let all = across_of(&relative, of, cell.relative_width);
            cell.relative_width = all.map(|w| w + more(part))
        } else if inside {
            let beside = if after { place - 1 } else { place };
            let cell = Cell {
                span: 1,
                width: wide.or(row[beside].width),
                relative_width: part.or(row[beside].relative_width),
                ..like(&row[beside], false)
            };
            row.splice(place..place, std::iter::repeat_n(cell, count));
        }
        // A row that starts further in, or ends before, keeps its cells.
        let further = !inside && start >= at;
        let mut column = if further { start + count } else { start };
        for cell in row {
            cell.column = column;
            column += cell.span.max(1)
        }
    }
    // The table does not grow over the edge of the page.
    let sum = |all: &[Option<f32>]| all.iter().flatten().sum::<f32>();
    let (before, now) = (sum(&fixed), sum(&widths(rows, |c| c.width)));
    if now > before.max(room) && now > 0. {
        let by = before.max(room) / now;
        for cell in rows.iter_mut().flatten() {
            cell.width = cell.width.map(|w| w * by)
        }
    }
    for cell in rows.iter_mut().flatten() {
        // A table without widths has all the room there is already.
        if let Some(all) = cell.table_width.as_mut().filter(|_| before > 0.) {
            *all = (*all * now / before).min(all.max(room))
        }
    }
    let (before, now) = (sum(&relative), sum(&widths(rows, |c| c.relative_width)));
    if now > before.max(1.) {
        for cell in rows.iter_mut().flatten() {
            cell.relative_width = cell.relative_width.map(|w| w * before.max(1.) / now)
        }
    }
    resize_gaps(rows);
    settle(rows)
}

/// Take columns of the grid away. A cell across more than these gets narrower.
pub(crate) fn delete_columns(rows: &mut Rows, range: Range<usize>) {
    let fixed = widths(rows, |c| c.width);
    let relative = widths(rows, |c| c.relative_width);
    let sum = |all: &[Option<f32>]| all.iter().flatten().sum::<f32>();
    let before = sum(&fixed);
    let gone = |c: usize| range.contains(&c);
    for cell in rows.iter_mut().flatten() {
        let of = cell.column..cell.column + cell.span.max(1);
        let taken = of.clone().filter(|c| gone(*c)).count();
        if taken == 0 {
            // Only its place changes.
        } else if taken < of.len() {
            let left = |all: &[Option<f32>], own: Option<f32>| {
                let left = of.clone().filter(|c| !gone(*c)).map(|c| all[c]);
                own.and_then(|own| left.sum::<Option<f32>>().or(Some(own)))
            };
            cell.width = left(&fixed, cell.width);
            cell.relative_width = left(&relative, cell.relative_width)
        }
        cell.span = of.len() - taken;
        cell.column -= (0..cell.column).filter(|c| gone(*c)).count()
    }
    for row in rows.iter_mut() {
        row.retain(|c| c.span > 0)
    }
    rows.retain(|row| !row.is_empty());
    let left: f32 = (0..fixed.len())
        .filter(|c| !gone(*c))
        .filter_map(|c| fixed[c])
        .sum();
    if before > 0. {
        for cell in rows.iter_mut().flatten() {
            cell.table_width = cell.table_width.map(|w| (w * left / before).max(1.))
        }
    }
    resize_gaps(rows);
    settle(rows)
}

/// Column edits can add or remove columns in the omitted part of a row.
/// Use the same column widths as the grid written back to the file.
fn resize_gaps(rows: &mut Rows) {
    if !rows.iter().flatten().any(|cell| cell.origin.gaps.is_some()) {
        return;
    }
    let fixed = widths(rows, |c| c.width);
    let relative = widths(rows, |c| c.relative_width);
    for row in rows {
        let Some((first, last)) = row.first().zip(row.last()) else {
            continue;
        };
        let Some(gaps) = &first.origin.gaps else {
            continue;
        };
        let resize = |range: Range<usize>, gap: RowGap| {
            let width = fixed[range.clone()].iter().copied().sum::<Option<f32>>();
            let fraction = relative[range.clone()].iter().copied().sum::<Option<f32>>();
            if width.is_none() && fraction.is_none() && gap.span == range.len() {
                return gap;
            }
            RowGap {
                span: range.len(),
                width,
                relative_width: fraction,
            }
        };
        let end = last.column + last.span.max(1);
        let before = resize(0..first.column, gaps[0]);
        let after = if gaps[1].span == 0 {
            gaps[1]
        } else {
            resize(end..fixed.len(), gaps[1])
        };
        let gaps = Arc::new([before, after]);
        for cell in row {
            cell.origin.gaps = Some(gaps.clone());
        }
    }
}

/// Move rows to stand before the row `to`. Both are whole: they cut no cell
/// that is merged across them.
pub(crate) fn move_rows(rows: &mut Rows, range: Range<usize>, to: usize) {
    shift(rows, range, to);
    settle(rows)
}

/// The same with columns of the grid.
pub(crate) fn move_columns(rows: &mut Rows, range: Range<usize>, to: usize) {
    for row in rows.iter_mut() {
        let start = row.first().map_or(0, |c| c.column);
        let from = row.partition_point(|c| c.column < range.start);
        let end = row.partition_point(|c| c.column < range.end);
        let place = row.partition_point(|c| c.column < to);
        shift(row, from..end, place);
        let mut column = start;
        for cell in row {
            cell.column = column;
            column += cell.span.max(1)
        }
    }
    settle(rows)
}

fn shift<T>(all: &mut [T], range: Range<usize>, to: usize) {
    if to >= range.end {
        all[range.start..to].rotate_left(range.len())
    } else if to < range.start {
        all[to..range.end].rotate_right(range.len())
    }
}

/// Whether columns can change places: not where rows begin or end at different
/// columns, as no row can have a hole.
pub(crate) fn columns_move(rows: &[Vec<Cell>]) -> bool {
    even(rows)
}

fn settle(rows: &mut Rows) {
    relink(rows);
    resolve(rows)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vertical {
    #[default]
    Top,
    Center,
    Bottom,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    #[default]
    Horizontal,
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Palette {
    Ocean,
    Sage,
    Sand,
}
impl Palette {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Ocean => "NososOcean",
            Self::Sage => "NososSage",
            Self::Sand => "NososSand",
        }
    }
    pub(crate) fn shades(self) -> [Color; 6] {
        let [a, b, c, d] = match self {
            Self::Ocean => [
                [227, 241, 253],
                [190, 222, 249],
                [140, 196, 240],
                [174, 211, 243],
            ],
            Self::Sage => [
                [231, 245, 236],
                [191, 231, 211],
                [140, 209, 177],
                [172, 225, 199],
            ],
            Self::Sand => [
                [255, 246, 225],
                [255, 228, 176],
                [248, 196, 119],
                [255, 215, 151],
            ],
        };
        [a, b, c, d, b, a]
    }
}
pub(crate) const PALETTES: [Palette; 3] = [Palette::Ocean, Palette::Sage, Palette::Sand];
pub(crate) const REGIONS: [&str; 6] = [
    "band1Horz",
    "firstCol",
    "firstRow",
    "lastRow",
    "lastCol",
    "band1Vert",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gallery {
    pub palette: Palette,
    pub header: bool,
    pub total: bool,
    pub first: bool,
    pub bands: bool,
    pub last: bool,
    pub vertical_bands: bool,
}
impl Default for Gallery {
    fn default() -> Self {
        Self {
            palette: Palette::Ocean,
            header: true,
            total: false,
            first: false,
            bands: true,
            last: false,
            vertical_bands: false,
        }
    }
}
impl Gallery {
    pub(crate) fn read(id: &str, look: &Look) -> Option<Self> {
        Some(Self::from_look(
            PALETTES.into_iter().find(|p| p.id() == id)?,
            look,
        ))
    }
    fn from_look(palette: Palette, look: &Look) -> Self {
        Self {
            palette,
            last: look.columns[1],
            vertical_bands: look.bands[1] != 0,
            header: look.rows[0],
            total: look.rows[1],
            first: look.columns[0],
            bands: look.bands[0] != 0,
        }
    }
    fn flags(self, sizes: [usize; 2]) -> Look {
        Look {
            rows: [self.header, self.total],
            columns: [self.first, self.last],
            bands: [
                if self.bands { sizes[0].max(1) } else { 0 },
                if self.vertical_bands {
                    sizes[1].max(1)
                } else {
                    0
                },
            ],
        }
    }
    pub(crate) fn options(self, rows: &mut Rows) {
        let Some(mut table) = rows
            .iter()
            .flatten()
            .find_map(|c| c.origin.look.clone())
            .filter(|t| !t.style.is_empty())
        else {
            return self.apply(rows);
        };
        let t = Arc::make_mut(&mut table);
        t.look = self.flags(t.sizes);
        for c in rows.iter_mut().flatten() {
            c.origin.look = Some(table.clone());
            if c.origin.gallery.is_some() {
                c.origin.gallery = Some(self);
            }
        }
    }
    pub(crate) fn apply(self, rows: &mut Rows) {
        let special = REGIONS
            .into_iter()
            .zip(self.palette.shades())
            .map(|(name, color)| {
                (
                    name,
                    Dress {
                        shade: Some(Some(color)),
                        ..Dress::default()
                    },
                    false,
                )
            })
            .collect();
        let look = Arc::new(TableLook {
            word: true,
            sizes: [1, 1],
            look: self.flags([1, 1]),
            style: self.palette.id().into(),
            borders: [None; 6],
            ground: None,
            whole: Dress::default(),
            special,
        });
        for c in rows.iter_mut().flatten() {
            if c.origin.gallery.is_none() {
                c.origin.dress.fill = None;
            }
            c.origin.gallery = Some(self);
            c.origin.look = Some(look.clone());
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum TableFormat {
    Style(Gallery),
    Options(Gallery),
    FixedLayout(bool),
    Direction(bool),
    Shade(Option<Color>),
    /// Physical edges in top, right, bottom, left order.
    Lines([bool; 4], Option<Border>),
    Align(Vertical, &'static str),
    Rotate(Turn),
}

impl Cell {
    /// Take this cell's share of the remaining paragraphs of an inner table.
    pub(crate) fn take_text<'a>(
        &'a self,
        rest: &mut &'a [crate::Paragraph],
    ) -> &'a [crate::Paragraph] {
        if self.origin.inner.is_empty() {
            return &self.paragraphs;
        }
        let n = rest
            .iter()
            .take_while(|p| self.origin.inner.contains(&p.format.inner))
            .count();
        let (here, after) = rest.split_at(n);
        *rest = after;
        here
    }

    /// Runs of direct paragraphs interleaved with nested grids, in source order.
    pub(crate) fn content<'a>(
        &'a self,
        mut ps: &'a [crate::Paragraph],
    ) -> impl Iterator<Item = (&'a [crate::Paragraph], Option<&'a Rows>)> {
        let mut tables = self.origin.nested.iter();
        std::iter::from_fn(move || {
            let first = ps.first()?.format.inner;
            let own = self.origin.inner.start;
            let mut grid = None;
            let n = if first == own {
                ps.iter().take_while(|p| p.format.inner == own).count()
            } else {
                let mut count = 1;
                for rows in tables.by_ref() {
                    let mut rest = ps;
                    for cell in rows.iter().flatten() {
                        cell.take_text(&mut rest);
                    }
                    if rest.len() != ps.len() {
                        count = ps.len() - rest.len();
                        grid = Some(rows.as_ref());
                        break;
                    }
                }
                count
            };
            let (here, after) = ps.split_at(n);
            ps = after;
            Some((here, grid))
        })
    }

    /// One-based address in the innermost table for assistive technology.
    pub fn inner_place(&self, paragraph: usize) -> Option<(usize, usize)> {
        let id = self.paragraphs.get(paragraph)?.format.inner;
        let mut parent = self;
        let mut place = None;
        while id != parent.origin.inner.start {
            let (r, c) = parent
                .origin
                .nested
                .iter()
                .flat_map(|rows| rows.iter().enumerate())
                .find_map(|(r, row)| {
                    row.iter()
                        .find(|c| c.origin.inner.contains(&id))
                        .map(|c| (r, c))
                })?;
            place = Some((r + 1, c.column + 1));
            parent = c;
        }
        place
    }
}

impl Vertical {
    pub(crate) fn offset(self, spare: f32) -> f32 {
        match self {
            Self::Top => 0.,
            Self::Center => spare * 0.5,
            Self::Bottom => spare,
        }
    }
}

/// Dimensions are in typographic points.
#[derive(Clone, Copy, Debug)]
pub enum Sizing {
    Divider(f32),
    Width(f32),
    Height(f32, bool),
    Keep(bool),
    TableMargin(f32),
    CellMargin(f32),
    Content,
    Page,
    Columns,
    Rows,
}

pub(crate) fn apply_grid(rows: &mut Rows, grid: &[f32]) {
    let total = grid.iter().sum();
    for c in rows.iter_mut().flatten() {
        let tracks = &grid[c.column..c.column + c.span.max(1)];
        c.origin.tracks = if tracks.len() > 1 {
            tracks.to_vec()
        } else {
            vec![]
        };
        c.width = Some(tracks.iter().sum());
        c.relative_width = None;
        c.table_width = Some(total);
        c.table_fraction = None;
        c.auto_width = false;
    }
    resize_gaps(rows);
}
