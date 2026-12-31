// SPDX-License-Identifier: MPL-2.0
//! Saving tables that got or lost rows or columns, or have them in another
//! order. Rows and cells of the file keep their markup, wherever they go. New
//! ones get the properties of the one they look like.
use super::*;
use crate::table::{columns, widths};

const UNSAFE: &str = "the document uses markup that cannot be edited safely";
/// The properties of a cell, in the order of the schema.
pub(super) const CELL_ORDER: [&str; 18] = [
    "cnfStyle",
    "tcW",
    "gridSpan",
    "hMerge",
    "vMerge",
    "tcBorders",
    "shd",
    "noWrap",
    "tcMar",
    "textDirection",
    "tcFitText",
    "vAlign",
    "hideMark",
    "headers",
    "cellIns",
    "cellDel",
    "cellMerge",
    "tcPrChange",
];
/// What belongs to one cell or one row alone: a new one does not get it.
const OWN: [&str; 11] = [
    "cnfStyle",
    "gridSpan",
    "hMerge",
    "vMerge",
    "headers",
    "cellIns",
    "cellDel",
    "cellMerge",
    "tcPrChange",
    "ins",
    "del",
];

/// A cell of the new table.
struct Placed<'a> {
    /// The cell of the file it is, or looks like.
    node: Node<'a>,
    own: bool,
    old: &'a Cell,
    new: &'a Cell,
}

/// Whether a table inside a cell was in another one in the file.
fn comes(cell: &Placed<'_>, inner: &Rows) -> bool {
    let first = inner.iter().flatten().next();
    let at = first.map_or(0, |c| c.origin.inner.start as usize);
    !cell.own || !cell.node.range().contains(&at)
}

/// Which of these numbers can stay where they are when the others move: the
/// longest part of them that is in order.
fn in_order(all: &[usize]) -> Vec<bool> {
    let mut ends: Vec<usize> = vec![];
    let mut before = vec![usize::MAX; all.len()];
    for (i, n) in all.iter().enumerate() {
        let at = ends.partition_point(|e| all[*e] < *n);
        if at > 0 {
            before[i] = ends[at - 1]
        }
        if at == ends.len() {
            ends.push(i)
        } else {
            ends[at] = i
        }
    }
    let mut out = vec![false; all.len()];
    let mut at = ends.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        out[at] = true;
        at = before[at]
    }
    out
}

/// The elements `tag` that belong to `n` itself, not to a table inside it.
pub(super) fn own_parts<'a>(n: Node<'a>, tag: &'static str) -> impl Iterator<Item = Node<'a>> {
    let outer = if tag == "tr" { "tbl" } else { "tr" };
    let inside = move |x: &Node<'a>| {
        let mut around = x.ancestors().skip(1).take_while(|a| *a != n);
        name(*x) == tag && !around.any(|a| name(a) == outer || name(a) == tag)
    };
    n.descendants().skip(1).filter(inside)
}

/// The largest element around `n`, inside `within`, with no other parts like
/// it but those in `with`.
pub(super) fn around<'a>(
    n: Node<'a>,
    within: Node<'a>,
    tag: &'static str,
    with: &HashSet<usize>,
) -> Node<'a> {
    let start = n.range().start;
    let fits = |a: &Node<'a>| {
        own_parts(*a, tag).all(|x| x.range().start == start || with.contains(&x.range().start))
    };
    let wrappers = n.ancestors().skip(1).take_while(|a| *a != within);
    wrappers.take_while(fits).last().unwrap_or(n)
}

/// What a mark is one end of, such as a bookmark or the range of a comment, and
/// whether it is the start.
pub(super) fn mark<'a>(n: Node<'a>) -> Option<((&'a str, &'a str), bool)> {
    let tag = name(n);
    let (kind, starts) = match tag.strip_suffix("Start") {
        Some(kind) => (kind, true),
        None => (tag.strip_suffix("End")?, false),
    };
    let known = matches!(kind, "bookmark" | "perm") || kind.ends_with("Range");
    known.then(|| ((kind, attribute(n, "id")), starts))
}

/// Where the marks begin of which both ends are among these.
pub(super) fn pairs(marks: &[Node<'_>]) -> HashSet<usize> {
    let mut ends: HashMap<_, [Option<usize>; 2]> = HashMap::new();
    for n in marks {
        if let Some((key, starts)) = mark(*n) {
            ends.entry(key).or_default()[usize::from(starts)] = Some(n.range().start)
        }
    }
    let both = ends.into_values().filter(|both| !both.contains(&None));
    both.flatten().flatten().collect()
}

/// Whether the parts of fields in these cells, in this order, do not fit.
pub(super) fn fields_split<'a>(cells: impl Iterator<Item = Node<'a>>) -> bool {
    let mut depth = 0i32;
    for n in cells.flat_map(|c| c.descendants()) {
        if name(n) == "fldChar" {
            match attribute(n, "fldCharType") {
                "begin" => depth += 1,
                "end" => depth -= 1,
                _ => (),
            }
            if depth < 0 {
                return true;
            }
        }
    }
    depth != 0
}

fn width_xml(tag: &str, points: Option<f32>, part: Option<f32>) -> Option<String> {
    let (value, kind) = match (part, points) {
        (Some(part), _) => (part * 5000., "pct"),
        (None, points) => (points? * 20., "dxa"),
    };
    let value = value.round().max(1.);
    Some(format!("<w:{tag} w:w=\"{value}\" w:type=\"{kind}\"/>"))
}

/// The text of cells that are in another part of a table now looks like the
/// style says of that part. So does what was read from the file, for a save to
/// see only what the user changed.
pub(super) fn settle_places(read: &mut Document, trace: &mut Trace, doc: &Document) -> Result<()> {
    fn cells(doc: &Document) -> impl Iterator<Item = &Cell> {
        let tables = doc.blocks.iter().filter_map(|b| match b {
            Block::Table(rows) => Some(rows),
            _ => None,
        });
        tables.flatten().flatten()
    }
    let own = |c: &&Cell| c.origin.cell != 0 && !c.origin.new_cell;
    let now: HashMap<u32, &Vec<&'static str>> = cells(doc)
        .filter(own)
        .map(|c| (c.origin.cell, &c.origin.text))
        .collect();
    let moved = |c: &Cell| {
        now.get(&c.origin.cell)
            .filter(|parts| ***parts != c.origin.text)
            .copied()
    };
    if !cells(read).any(|c| moved(c).is_some()) {
        return Ok(());
    }
    let styles = read.styles.clone();
    let styles = styles.unwrap_or_else(crate::Styles::new_document);
    styles.open(|open| {
        for block in &mut read.blocks {
            let Block::Table(rows) = block else { continue };
            for cell in rows.iter_mut().flatten() {
                let Some(parts) = moved(cell) else { continue };
                let Some(look) = cell.origin.look.clone() else {
                    continue;
                };
                let under = Arc::new(open.under(&look.style, parts)?);
                for p in cell.paragraphs.iter_mut().filter(|p| p.format.inner == 0) {
                    open.put_over(p, &under)?;
                    let at = (p.format.source as usize).wrapping_sub(1);
                    let Some((range, format)) = trace.paragraphs.get_mut(at) else {
                        continue;
                    };
                    let of = format.clone();
                    open.over_other(format, &of, &under)?;
                    let from = trace.leaves.partition_point(|l| l.at < range.start);
                    let to = trace.leaves.partition_point(|l| l.at < range.end);
                    let mut runs = HashSet::new();
                    for leaf in &mut trace.leaves[from..to] {
                        runs.insert(leaf.format.run);
                        open.over_other(&mut leaf.format, &of, &under)?
                    }
                    for run in runs {
                        let at = (run as usize).wrapping_sub(1);
                        if let Some(format) = trace.runs.get_mut(at) {
                            open.over_other(format, &of, &under)?
                        }
                    }
                }
                cell.origin.text.clone_from(parts)
            }
        }
        Ok(())
    })
}

impl<'a> Saver<'a> {
    fn part(&self, starts: &[usize], number: u32) -> Result<Node<'a>> {
        let at = (number as usize).checked_sub(1).and_then(|i| starts.get(i));
        at.and_then(|at| self.elements.get(at))
            .copied()
            .ok_or(UNSAFE)
    }

    /// A header is a row property, even when the cells are unchanged.
    pub(super) fn mark_header(&mut self, cell: &Cell, enabled: bool) -> Result<()> {
        let row = self.part(&self.trace.rows, cell.origin.row)?;
        self.set_header(row, [0, 0], enabled)
    }

    fn set_header(&mut self, row: Node<'a>, moves: [isize; 2], enabled: bool) -> Result<()> {
        if let Some(pr) = find(row, "trPr") {
            let text = self.row_properties(pr, moves, enabled, None, |tag| tag != "tblHeader");
            self.edits.push((pr.range(), text));
        } else if enabled {
            let pos = own_parts(row, "tc").next().ok_or(UNSAFE)?.range().start;
            self.edits
                .push((pos..pos, "<w:trPr><w:tblHeader/></w:trPr>".into()));
        }
        Ok(())
    }

    /// Save a table whose rows or cells are not those of the file any more.
    pub(super) fn table_shape(
        &mut self,
        unit: &Unit<'a>,
        read: &'a Rows,
        new: &'a Rows,
    ) -> Result<()> {
        let trace = self.trace;
        let table = *self.elements.get(&unit.range.start).ok_or(UNSAFE)?;
        let olds: HashMap<u32, &'a Cell> =
            read.iter().flatten().map(|c| (c.origin.cell, c)).collect();
        let old_rows: HashMap<u32, &'a [Cell]> = read
            .iter()
            .filter_map(|row| Some((row.first()?.origin.row, &row[..])))
            .collect();
        // Where each cell is from. A cell or a row is itself only once.
        let mut used = HashSet::new();
        let mut rows: Vec<(Node<'a>, bool, Vec<Placed<'a>>)> = vec![];
        for row in new {
            let origin = &row.first().ok_or(UNSAFE)?.origin;
            let node = self.part(&trace.rows, origin.row)?;
            let own = !origin.new_row && used.insert(node.range().start);
            let mut cells = vec![];
            for cell in row {
                let origin = &cell.origin;
                let node = self.part(&trace.cells, origin.cell)?;
                cells.push(Placed {
                    node,
                    own: !origin.new_cell && used.insert(node.range().start),
                    old: olds.get(&origin.cell).copied().ok_or(UNSAFE)?,
                    new: cell,
                })
            }
            rows.push((node, own, cells))
        }
        let before = own_parts(table, "tr").flat_map(|row| own_parts(row, "tc"));
        let after = rows.iter().flat_map(|r| &r.2);
        let after = after.filter(|c| c.own).map(|c| c.node);
        if fields_split(after) && !fields_split(before) {
            return Err("this edit would split a field, such as a table of contents");
        }
        self.placed.extend(&used);
        for cell in rows.iter().flat_map(|r| &r.2) {
            for (_, inner) in cell.new.content(&cell.new.paragraphs) {
                if let Some(inner) = inner.filter(|inner| comes(cell, inner)) {
                    let node = self.inner_table(inner)?;
                    self.placed.insert(node.range().start);
                }
            }
        }
        self.marks_go(read)?;
        self.table_head(table, read, new);
        for cell in rows.iter().flat_map(|r| &r.2).filter(|c| c.own) {
            if let Some(text) = self.cell_properties(cell) {
                let start = cell.node.range().start;
                let at = match find(cell.node, "tcPr") {
                    Some(pr) => pr.range(),
                    None => {
                        let at = start + element_head(self.slice(cell.node));
                        at..at
                    }
                };
                self.edits.push((at, text))
            }
            // What came with a table of another cell goes after the rest.
            let mut own = 0;
            for (ps, inner) in cell.new.content(&cell.new.paragraphs) {
                if inner.is_some_and(|inner| comes(cell, inner)) {
                    break;
                }
                own += ps.len()
            }
            self.cell_text(table, &cell.old.paragraphs, &cell.new.paragraphs[..own])?;
            if own < cell.new.paragraphs.len() {
                let mut text = String::new();
                self.merged_text(table, cell.new, own, &mut text)?;
                let end = self.slice(cell.node).rfind("</").ok_or(UNSAFE)?;
                let at = cell.node.range().start + end;
                self.edits.push((at..at, text))
            }
        }
        // Content controls that lost their text go before their cells move.
        let inside = |r: &Range<usize>| unit.range.start < r.start && r.end < unit.range.end;
        let emptied = self.emptied_wrappers();
        self.edits
            .extend(emptied.into_iter().filter(|(r, _)| inside(r)));

        let grid = [read, new].map(|rows| columns(rows) as isize);
        let place = |cells: &[Cell]| -> [isize; 2] {
            let first = cells.first().map_or(0, |c| c.column);
            let last = cells.last().map_or(0, |c| c.column + c.span.max(1));
            [first as isize, last as isize]
        };
        let mut texts: Vec<Option<String>> = vec![];
        // The cells of each row first: a cell can come from a row that goes.
        let mut leave = vec![];
        for (i, (node, own, cells)) in rows.iter().enumerate() {
            let old = *old_rows.get(&new[i][0].origin.row).ok_or(UNSAFE)?;
            let (was, now) = (place(old), place(&new[i]));
            let moves = [now[0] - was[0], (grid[1] - now[1]) - (grid[0] - was[1])];
            let header = new[i][0].header_row;
            let model = find(*node, "trPr");
            let add_header = header && !old[0].header_row;
            let current = &new[i][0];
            let dimensions = (old[0].row_height != current.row_height
                || old[0].origin.keep != current.origin.keep)
                .then(|| crate::write::row_dimensions(current));
            let fresh = || {
                format!(
                    "<w:trPr>{}{}</w:trPr>",
                    dimensions.as_deref().unwrap_or_default(),
                    if add_header { "<w:tblHeader/>" } else { "" }
                )
            };
            if *own {
                if dimensions.is_some() {
                    if let Some(pr) = model {
                        let text = self.row_properties(
                            pr,
                            moves,
                            add_header,
                            dimensions.as_deref(),
                            |tag| header || tag != "tblHeader",
                        );
                        self.edits.push((pr.range(), text));
                    } else {
                        let at = own_parts(*node, "tc").next().ok_or(UNSAFE)?.range().start;
                        self.edits.push((at..at, fresh()));
                    }
                } else if header != old[0].header_row {
                    self.set_header(*node, moves, header)?;
                } else if moves != [0, 0] {
                    if let Some(pr) = model {
                        let text = self.row_properties(pr, moves, false, None, |_| true);
                        self.edits.push((pr.range(), text))
                    }
                }
                let nodes = old.iter().map(|c| self.part(&trace.cells, c.origin.cell));
                let nodes = nodes.collect::<Result<Vec<_>>>()?;
                self.cells_in_place(*node, &nodes, cells, &mut leave)?;
                texts.push(None)
            } else {
                let mut text = String::from("<w:tr>");
                if let Some(ex) = find(*node, "tblPrEx") {
                    let kids = ex.children().filter(|k| k.is_element());
                    let kids = kids.filter(|k| name(*k) != "tblPrExChange");
                    let kids: String = kids.map(|k| self.slice(k)).collect();
                    if !kids.is_empty() {
                        let raw = self.slice(ex);
                        let _ = write!(text, "{}{kids}{}", start_tag(raw), end_tag(raw));
                    }
                }
                if let Some(pr) = model {
                    text +=
                        &self.row_properties(pr, moves, add_header, dimensions.as_deref(), |tag| {
                            !OWN.contains(&tag)
                                && tag != "trPrChange"
                                && (header || tag != "tblHeader")
                        })
                } else if add_header || dimensions.is_some() {
                    text += &fresh();
                }
                for cell in cells {
                    text += &self.cell_out(cell)?
                }
                text += "</w:tr>";
                texts.push(Some(text))
            }
        }
        self.edits.append(&mut leave);

        // Then the rows.
        let own: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].1).collect();
        let starts: Vec<usize> = own.iter().map(|i| rows[*i].0.range().start).collect();
        let stays = in_order(&starts);
        let mut still = HashSet::new();
        for (at, i) in own.iter().enumerate() {
            if stays[at] {
                still.insert(*i);
            } else {
                let outer = around(rows[*i].0, table, "tr", &HashSet::new());
                // What is around the row goes with it.
                self.placed.insert(outer.range().start);
                texts[*i] = Some(self.taken(outer.range()))
            }
        }
        let kept: HashSet<usize> = still.iter().map(|i| rows[*i].0.range().start).collect();
        // Those that were read: anything else stays as it is.
        let nodes = read.iter().filter_map(|row| row.first());
        let nodes = nodes.map(|c| self.part(&trace.rows, c.origin.row));
        let nodes = nodes.collect::<Result<Vec<_>>>()?;
        let order = rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.0, still.contains(&i), texts[i].take()));
        self.put(table, "tr", &nodes, &kept, order.collect(), &mut vec![])
    }

    /// The cells of a row of the file: those that go, come and stay.
    fn cells_in_place(
        &mut self,
        row: Node<'a>,
        nodes: &[Node<'a>],
        cells: &[Placed<'a>],
        leave: &mut Vec<(Range<usize>, String)>,
    ) -> Result<()> {
        let here: HashSet<usize> = nodes.iter().map(|n| n.range().start).collect();
        let start = |c: &Placed<'a>| c.node.range().start;
        let is_here = |c: &Placed<'a>| c.own && here.contains(&start(c));
        let own: Vec<usize> = cells.iter().filter(|c| is_here(c)).map(start).collect();
        let stays = in_order(&own);
        let kept: HashSet<usize> = own
            .iter()
            .zip(stays)
            .filter(|(_, stays)| *stays)
            .map(|(start, _)| *start)
            .collect();
        if kept.len() == nodes.len() && cells.len() == nodes.len() {
            return Ok(());
        }
        let mut order = vec![];
        for cell in cells {
            let stays = is_here(cell) && kept.contains(&start(cell));
            let text = match stays {
                true => None,
                false => Some(self.cell_out(cell)?),
            };
            order.push((cell.node, stays, text))
        }
        self.put(row, "tc", nodes, &kept, order, leave)
    }

    /// Write what is new between the parts of `within` that stay, and take
    /// away the others. Those of `nodes` in `kept` stay. What is taken away is
    /// told in `leave` first, when something of it is still to be read.
    fn put(
        &mut self,
        within: Node<'a>,
        tag: &'static str,
        nodes: &[Node<'a>],
        kept: &HashSet<usize>,
        order: Vec<(Node<'a>, bool, Option<String>)>,
        leave: &mut Vec<(Range<usize>, String)>,
    ) -> Result<()> {
        let none = HashSet::new();
        let first = nodes.iter().find(|n| kept.contains(&n.range().start));
        let first = first.or(nodes.first()).ok_or(UNSAFE)?;
        let mut at = around(*first, within, tag, &none).range().start;
        for (node, stays, text) in order {
            if stays {
                at = around(node, within, tag, &none).range().end
            } else if let Some(text) = text {
                self.edits.push((at..at, text))
            }
        }
        let goes: HashSet<usize> = nodes
            .iter()
            .map(|n| n.range().start)
            .filter(|n| !kept.contains(n))
            .collect();
        for node in nodes.iter().filter(|n| goes.contains(&n.range().start)) {
            let outer = around(*node, within, tag, &goes);
            // A mark with its other end elsewhere stays.
            let marks = if self.placed.contains(&outer.range().start) {
                String::new()
            } else {
                self.marks_left(outer)
            };
            // After what comes in at the same place.
            if tag == "tr" {
                self.edits.push((outer.range(), marks))
            } else {
                leave.push((outer.range(), marks))
            }
        }
        Ok(())
    }

    /// Find the marks that go: those with both ends in rows or cells that do.
    fn marks_go(&mut self, read: &'a Rows) -> Result<()> {
        let mut marks = vec![];
        for row in read {
            let Some(first) = row.first() else { continue };
            let node = self.part(&self.trace.rows, first.origin.row)?;
            let mut gone = vec![];
            if self.placed.contains(&node.range().start) {
                for cell in row {
                    gone.push(self.part(&self.trace.cells, cell.origin.cell)?)
                }
                gone.retain(|n| !self.placed.contains(&n.range().start))
            } else {
                gone.push(node)
            }
            for n in gone {
                marks.extend(self.own_marks(n));
                self.comments_go(n)
            }
        }
        self.unmarked.extend(pairs(&marks));
        Ok(())
    }

    /// The markup of the marks in a table that goes whose other end is not in
    /// it.
    pub(super) fn marks_of_table(&mut self, unit: &Unit<'a>) -> String {
        let is_table = matches!(unit.read.first(), Some(Piece::Table(_)));
        let table = self.elements.get(&unit.range.start).copied();
        let Some(table) = table.filter(|_| is_table) else {
            return String::new();
        };
        self.comments_go(table);
        let gone = pairs(&self.own_marks(table));
        self.unmarked.extend(gone);
        self.marks_left(table)
    }

    /// Without its mark a comment is gone, and so is its range, wherever the
    /// ends of that are.
    fn comments_go(&mut self, outer: Node<'a>) {
        let gone = self.own(outer, |n| name(n) == "commentReference");
        let gone: HashSet<&str> = gone.into_iter().map(|n| attribute(n, "id")).collect();
        if gone.is_empty() {
            return;
        }
        let ends = |n: &Node<'a>| {
            matches!(name(*n), "commentRangeStart" | "commentRangeEnd")
                && gone.contains(attribute(*n, "id"))
        };
        let tree = self.tree;
        for n in tree.descendants().filter(ends) {
            self.unmarked.insert(n.range().start);
            self.edits.push((n.range(), String::new()))
        }
        self.uncommented.extend(gone)
    }

    fn own_marks(&self, outer: Node<'a>) -> Vec<Node<'a>> {
        self.own(outer, |n| mark(n).is_some())
    }

    /// What is in a row or a cell that goes, but for what is in cells that
    /// only move away from there.
    fn own(&self, outer: Node<'a>, wanted: impl Fn(Node<'a>) -> bool) -> Vec<Node<'a>> {
        let stays = |n: &Node<'a>| {
            let mut around = n.ancestors().take_while(|a| *a != outer);
            !around.any(|a| self.placed.contains(&a.range().start))
        };
        let all = outer.descendants().filter(|n| wanted(*n));
        all.filter(stays).collect()
    }

    /// The markup of the marks that stay when this goes.
    fn marks_left(&self, outer: Node<'a>) -> String {
        let marks = self.own_marks(outer).into_iter();
        let marks = marks.filter(|n| !self.unmarked.contains(&n.range().start));
        marks.map(|n| self.slice(n)).collect()
    }

    /// The markup of a part of the file with the edits in it, which are done
    /// then.
    fn taken(&mut self, range: Range<usize>) -> String {
        let all = std::mem::take(&mut self.edits);
        let (inside, rest): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|(r, _)| range.start < r.start && r.end < range.end);
        self.edits = rest;
        let inside = inside
            .into_iter()
            .map(|(r, text)| (r.start - range.start..r.end - range.start, text));
        splice(&self.raw[range.clone()], outermost(inside.collect()))
    }

    /// A cell that comes to a row: one of another row or place, or a new one.
    fn cell_out(&mut self, cell: &Placed<'a>) -> Result<String> {
        if cell.own {
            let row = cell.node.ancestors().find(|a| name(*a) == "tr");
            let outer = around(cell.node, row.ok_or(UNSAFE)?, "tc", &HashSet::new());
            self.placed.insert(outer.range().start);
            return Ok(self.taken(outer.range()));
        }
        let mut text = String::from("<w:tc>");
        text += &self.cell_properties(cell).unwrap_or_default();
        let table = cell.node.ancestors().skip(1);
        let table = table.filter(|a| name(*a) == "tbl").last().ok_or(UNSAFE)?;
        self.in_cell = true;
        let result = self.merged_text(table, cell.new, 0, &mut text);
        self.in_cell = false;
        result?;
        if cell.new.paragraphs.is_empty() {
            text += "<w:p/>"
        }
        text += "</w:tc>";
        Ok(text)
    }

    /// The text of a cell from the paragraph `from` on, where it was not in the
    /// file. The tables in it are of other cells: their markup moves here, with
    /// the edits in it.
    fn merged_text(
        &mut self,
        table: Node<'a>,
        cell: &'a Cell,
        from: usize,
        out: &mut String,
    ) -> Result<()> {
        let mut at = 0;
        let (mut moved, mut ends) = (0usize, true);
        for (ps, inner) in cell.content(&cell.paragraphs) {
            let here = at;
            at += ps.len();
            if here < from {
                continue;
            }
            ends = inner.is_none();
            let Some(inner) = inner else {
                if ps.iter().any(|p| p.format.inner != 0) {
                    return Err(UNSAFE);
                }
                for p in ps {
                    self.new_paragraph(p, out)?
                }
                continue;
            };
            let range = self.inner_table(inner)?.range();
            let old = self.read_inside(&range).ok_or(UNSAFE)?;
            self.cell_text(table, old, ps)?;
            *out += &self.taken(range);
            moved += 1
        }
        if !ends {
            *out += "<w:p/>"
        }
        tracing::debug!(moved, "inner tables moved into a merged cell");
        Ok(())
    }

    /// The markup of a table inside a cell, with the content controls around
    /// it alone.
    fn inner_table(&self, rows: &Rows) -> Result<Node<'a>> {
        let first = rows.iter().flatten().next().ok_or(UNSAFE)?;
        let cell = self.elements.get(&(first.origin.inner.start as usize));
        let mut around = cell.ok_or(UNSAFE)?.ancestors().skip(1);
        let table = around.find(|a| name(*a) == "tbl").ok_or(UNSAFE)?;
        let range = table.range();
        let alone = |a: &Node<'a>| {
            let mut text = a.descendants().filter(|n| name(*n) == "p");
            text.all(|p| range.contains(&p.range().start))
        };
        let controls = around
            .take_while(|a| name(*a) != "tc")
            .take_while(alone)
            .filter(|a| matches!(name(*a), "sdt" | "customXml"));
        Ok(controls.last().unwrap_or(table))
    }

    /// The paragraphs that were read from a part of a cell.
    fn read_inside(&self, range: &Range<usize>) -> Option<&'a [Paragraph]> {
        let read = self.read;
        let inside = |p: &Paragraph| {
            let at = (p.format.source as usize).wrapping_sub(1);
            let found = self.trace.paragraphs.get(at);
            found.is_some_and(|(r, _)| range.contains(&r.start))
        };
        let tables = read.blocks.iter().filter_map(|b| match b {
            Block::Table(rows) => Some(rows),
            _ => None,
        });
        tables.flatten().flatten().find_map(|cell| {
            let from = cell.paragraphs.iter().position(inside)?;
            let after = &cell.paragraphs[from..];
            let count = after.iter().take_while(|p| inside(p)).count();
            Some(&after[..count])
        })
    }

    /// The properties to write for a cell. None when the file has them so.
    fn cell_properties(&self, cell: &Placed<'a>) -> Option<String> {
        let (old, new) = (cell.old, cell.new);
        let source = find(cell.node, "tcPr");
        let kids = source.into_iter().flat_map(|pr| pr.children());
        let mut kids: Vec<(&str, String)> = kids
            .filter(|k| k.is_element() && (cell.own || !OWN.contains(&name(*k))))
            .map(|k| (name(k), self.slice(k).to_owned()))
            .collect();
        let mut changed = !cell.own;
        let mut put = |tag: &'static str, text: Option<String>| {
            changed = true;
            let rank = |tag: &str| CELL_ORDER.iter().position(|t| *t == tag);
            let same = kids.iter().position(|k| k.0 == tag);
            match (same, text) {
                (Some(i), Some(text)) => kids[i].1 = text,
                (Some(i), None) => {
                    kids.remove(i);
                }
                (None, Some(text)) => {
                    let at = kids.iter().position(|k| rank(k.0) > rank(tag));
                    kids.insert(at.unwrap_or(kids.len()), (tag, text))
                }
                (None, None) => (),
            }
        };
        if old.origin.dress.sides != new.origin.dress.sides {
            put("tcBorders", Some(crate::write::cell_edges(new)));
        }
        if old.origin.dress.fill != new.origin.dress.fill {
            put("shd", new.origin.dress.fill.map(crate::write::cell_fill));
        }
        if new.origin.custom_margins
            && (!old.origin.custom_margins
                || old.origin.direct_padding != new.origin.direct_padding)
        {
            put(
                "tcMar",
                new.cell_margins
                    .map(|m| crate::write::margin_xml("tcMar", m)),
            );
        }
        if old.origin.turn != new.origin.turn {
            put("textDirection", crate::write::cell_turn(new));
        }
        if old.origin.vertical != new.origin.vertical {
            put("vAlign", crate::write::cell_vertical(new));
        }
        if (old.width, old.relative_width) != (new.width, new.relative_width) {
            if let Some(text) = width_xml("tcW", new.width, new.relative_width) {
                put("tcW", Some(text))
            }
        }
        let has = |tag: &str| source.filter(|_| cell.own).and_then(|pr| find(pr, tag));
        let span = has("gridSpan").map_or("", |n| attribute(n, "val"));
        let span = span.parse::<usize>().unwrap_or(1).max(1);
        if span != new.span.max(1) {
            let text = format!("<w:gridSpan w:val=\"{}\"/>", new.span);
            put("gridSpan", (new.span > 1).then_some(text))
        }
        let merge = has("vMerge").map(|n| attribute(n, "val") == "restart");
        let wanted = match (new.continuation, new.rows > 1) {
            (true, _) => Some(false),
            (_, true) => Some(true),
            // The first of cells that only it is left of.
            _ => merge.filter(|first| *first && old.rows <= 1),
        };
        if merge != wanted {
            put(
                "vMerge",
                wanted.map(|first| {
                    match first {
                        true => "<w:vMerge w:val=\"restart\"/>",
                        false => "<w:vMerge/>",
                    }
                    .to_owned()
                }),
            )
        }
        if !changed {
            return None;
        }
        let kids: String = kids.into_iter().map(|k| k.1).collect();
        Some(match source {
            Some(pr) => {
                let raw = self.slice(pr);
                format!("{}{kids}{}", start_tag(raw), end_tag(raw))
            }
            None if kids.is_empty() => String::new(),
            None => format!("<w:tcPr>{kids}</w:tcPr>"),
        })
    }

    /// The properties of a row, for how many more columns it leaves out before
    /// its first cell and after its last.
    fn row_properties(
        &self,
        pr: Node<'a>,
        more: [isize; 2],
        add_header: bool,
        mut dimensions: Option<&str>,
        keep: impl Fn(&str) -> bool,
    ) -> String {
        let mut kids = String::new();
        let mut pending = add_header;
        for kid in pr.children().filter(|k| k.is_element()) {
            let tag = name(kid);
            if dimensions.is_some() && matches!(tag, "cantSplit" | "trHeight") {
                continue;
            }
            if matches!(
                tag,
                "tblHeader" | "tblCellSpacing" | "jc" | "hidden" | "ins" | "del" | "trPrChange"
            ) {
                kids += dimensions.take().unwrap_or_default();
            }
            if pending
                && matches!(
                    tag,
                    "tblHeader" | "tblCellSpacing" | "jc" | "hidden" | "ins" | "del" | "trPrChange"
                )
            {
                kids += "<w:tblHeader/>";
                pending = false;
            }
            if add_header && tag == "tblHeader" {
                continue;
            }
            let side = match tag {
                "gridBefore" | "wBefore" => 0,
                "gridAfter" | "wAfter" => 1,
                _ => {
                    if keep(tag) {
                        kids += self.slice(kid)
                    }
                    continue;
                }
            };
            if more[side] == 0 {
                kids += self.slice(kid)
            } else if tag.starts_with("grid") {
                // The width of what is left out follows from the columns.
                let count = attribute(kid, "val").parse::<isize>().unwrap_or(0) + more[side];
                if count > 0 {
                    let _ = write!(kids, "<w:{tag} w:val=\"{count}\"/>");
                }
            }
        }
        kids += dimensions.unwrap_or_default();
        if pending {
            kids += "<w:tblHeader/>";
        }
        if kids.is_empty() {
            return kids;
        }
        let raw = self.slice(pr);
        format!("{}{kids}{}", start_tag(raw), end_tag(raw))
    }

    /// The width of the table and its columns.
    fn table_head(&mut self, table: Node<'a>, read: &Rows, new: &Rows) {
        let head = find(table, "tblPr");
        let width = |rows: &Rows| rows.iter().flatten().next().and_then(|c| c.table_width);
        let before = read.iter().flatten().next();
        let after = new.iter().flatten().next();
        let gallery = after.and_then(|c| c.origin.gallery);
        let style_changed =
            gallery.map(|g| g.palette) != before.and_then(|c| c.origin.gallery).map(|g| g.palette);
        let options = after.map(|c| c.origin.options());
        let look_changed = options != before.map(|c| c.origin.options());
        let layout = after.and_then(|c| c.origin.fixed_layout);
        let layout_changed = layout != before.and_then(|c| c.origin.fixed_layout);
        let rtl = after.is_some_and(|c| c.mirrored);
        let direction_changed = rtl != before.is_some_and(|c| c.mirrored);
        let margins = after.and_then(|c| c.origin.table_margins);
        let changed = margins != before.and_then(|c| c.origin.table_margins);
        let resize = width(new) != width(read);
        if style_changed || look_changed || layout_changed || direction_changed || changed || resize
        {
            let mut mar = margins
                .filter(|_| changed)
                .map(|m| crate::write::margin_xml("tblCellMar", m));
            let mut size = resize
                .then(|| width_xml("tblW", width(new), None))
                .flatten();
            let tags = gallery
                .filter(|_| style_changed)
                .map(crate::write::gallery_tags);
            let mut kids = tags.as_ref().map_or_else(String::new, |t| t[0].clone());
            let mut bidi = direction_changed && rtl;
            let mut look = options
                .filter(|_| look_changed || style_changed)
                .map(|g| crate::write::gallery_tags(g)[1].clone());
            let mut mode = layout
                .filter(|_| layout_changed)
                .map(crate::write::layout_xml);
            for n in head.into_iter().flat_map(|h| h.children()) {
                if !n.is_element() {
                    kids += self.slice(n);
                    continue;
                }
                let tag = name(n);
                if changed && tag == "tblCellMar" || resize && tag == "tblW" {
                    continue;
                }
                if layout_changed && tag == "tblLayout"
                    || look_changed && tag == "tblLook"
                    || style_changed && matches!(tag, "tblStyle" | "tblLook" | "shd")
                    || direction_changed && tag == "bidiVisual"
                {
                    continue;
                }
                if bidi && !matches!(tag, "tblStyle" | "tblpPr" | "tblOverlap") {
                    kids += "<w:bidiVisual/>";
                    bidi = false;
                }
                if !matches!(
                    tag,
                    "tblStyle"
                        | "tblpPr"
                        | "tblOverlap"
                        | "bidiVisual"
                        | "tblStyleRowBandSize"
                        | "tblStyleColBandSize"
                ) {
                    kids += &size.take().unwrap_or_default();
                }
                if matches!(
                    tag,
                    "tblCellMar" | "tblLook" | "tblCaption" | "tblDescription" | "tblPrChange"
                ) {
                    kids += &mode.take().unwrap_or_default();
                }
                if matches!(
                    tag,
                    "tblLook" | "tblCaption" | "tblDescription" | "tblPrChange"
                ) {
                    kids += &mar.take().unwrap_or_default();
                }
                if matches!(tag, "tblCaption" | "tblDescription" | "tblPrChange") {
                    if let Some(text) = look.take() {
                        kids += &text;
                    }
                }
                kids += self.slice(n);
            }
            if bidi {
                kids += "<w:bidiVisual/>";
            }
            kids += &size.unwrap_or_default();
            kids += &mode.unwrap_or_default();
            kids += &mar.unwrap_or_default();
            if let Some(text) = look {
                kids += &text;
            }
            let at = table.range().start + element_head(self.slice(table));
            let range = head.map_or(at..at, |h| h.range());
            let replacement = if let Some(h) = head {
                let raw = self.slice(h);
                format!("{}{kids}{}", start_tag(raw), end_tag(raw))
            } else {
                format!("<w:tblPr>{kids}</w:tblPr>")
            };
            self.edits.push((range, replacement));
        }
        let (was, now) = (widths(read, |c| c.width), widths(new, |c| c.width));
        if was == now {
            return;
        }
        let grid = find(table, "tblGrid");
        let columns = grid.into_iter().flat_map(|g| g.children());
        let columns = columns.filter(|g| name(*g) == "gridCol");
        // Columns no row reaches.
        let rest: String = columns.skip(was.len()).map(|c| self.slice(c)).collect();
        let mut text = String::from("<w:tblGrid>");
        for width in now {
            match width {
                Some(w) => {
                    let _ = write!(text, "<w:gridCol w:w=\"{}\"/>", (w * 20.).round().max(1.));
                }
                None => text += "<w:gridCol/>",
            }
        }
        text += &rest;
        text += "</w:tblGrid>";
        let at = match (grid, head) {
            (Some(grid), _) => grid.range(),
            (None, Some(head)) => head.range().end..head.range().end,
            (None, None) => {
                let at = table.range().start + element_head(self.slice(table));
                at..at
            }
        };
        self.edits.push((at, text))
    }
}
