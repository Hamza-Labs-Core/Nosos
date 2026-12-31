// SPDX-License-Identifier: MPL-2.0
//! Deciding the tracked changes of tables: those of their look and columns,
//! and rows and cells that were added, taken away or merged.
use super::*;
use crate::patch::tables::{around, fields_split, mark, own_parts, pairs, CELL_ORDER};

type Edits = Vec<(Range<usize>, String)>;

/// Changes that say what became of the row or the cell they are in.
const MARKS: [&str; 5] = ["ins", "del", "cellIns", "cellDel", "cellMerge"];

/// What a decision does to the tables of a document.
#[derive(Default)]
pub(super) struct Decision {
    pub edits: Edits,
    /// The tables, rows and cells that go, in the order of the file.
    gone: Vec<Range<usize>>,
    tables: Vec<Reshaped>,
}
/// A table whose rows may not fit its columns any more.
struct Reshaped {
    start: usize,
    /// The columns that lost a cell.
    columns: Vec<usize>,
    /// Every row was as wide as the table.
    even: bool,
    /// How many columns the widest row had, with the rows that go.
    widest: usize,
    /// The columns are those of before, as the file has them.
    restored: bool,
    /// The cells that a decision merged with the one above, by row and place
    /// among those that stay.
    merged: Vec<(usize, usize)>,
}

/// Whether a change is of the row it stands in, not of text.
pub(super) fn of_row(n: Node<'_>) -> bool {
    n.parent().is_some_and(|p| name(p) == "trPr")
}
fn count(owner: Node<'_>, props: &str, tag: &str) -> usize {
    let value = find(owner, props).and_then(|pr| find(pr, tag));
    let value = value.and_then(|n| attribute(n, "val").parse::<usize>().ok());
    value.unwrap_or(0).min(64)
}
fn span(cell: Node<'_>) -> usize {
    count(cell, "tcPr", "gridSpan").max(1)
}
fn tables_of<'a>(root: Node<'a>, ns: &'a str) -> impl Iterator<Item = Node<'a>> {
    root.descendants()
        .filter(move |n| name(*n) == "tbl" && n.tag_name().namespace() == Some(ns))
}
/// What a merge that was recorded says of a cell, now and before: "rest" where
/// merged cells begin, "cont" where they go on.
fn ways<'a>(merge: Node<'a>) -> [&'a str; 2] {
    [attribute(merge, "vMerge"), attribute(merge, "vMergeOrig")]
}
fn merges(way: &str) -> bool {
    matches!(way, "cont" | "rest")
}
/// The properties of a cell with a mark of merged cells where the schema has
/// it.
fn put_merge(ns: &str, parts: &mut Vec<(&str, String)>, first: bool) {
    let rank = |tag: &str| CELL_ORDER.iter().position(|t| *t == tag);
    let at = parts.iter().position(|k| rank(k.0) > rank("vMerge"));
    let text = merge_xml(ns, first);
    parts.insert(at.unwrap_or(parts.len()), ("vMerge", text))
}
fn merge_xml(ns: &str, first: bool) -> String {
    let value = if first { r#" w:val="restart""# } else { "" };
    format!(r#"<w:vMerge xmlns:w="{ns}"{value}/>"#)
}

/// The properties `tag` of `owner` after the decision, if it is about them.
fn properties<'a>(
    raw: &str,
    ns: &str,
    (owner, tag): (Node<'a>, &str),
    chosen: &impl Fn(Node<'a>) -> bool,
    accept: bool,
) -> Result<Option<(Range<usize>, String)>> {
    let Some(pr) = find(owner, tag) else {
        return Ok(None);
    };
    let is_mark = |k: Node<'a>| MARKS.contains(&name(k));
    let is_change = |k: Node<'a>| name(k).ends_with("Change");
    let decided = |k: Node<'a>| (is_mark(k) || is_change(k)) && chosen(k);
    let kids: Vec<Node<'a>> = pr.children().filter(|k| k.is_element()).collect();
    if !kids.iter().any(|k| decided(*k)) {
        return Ok(None);
    }
    let part = |k: Node<'a>| (name(k), raw[k.range()].to_owned());
    let left = kids.iter().copied().filter(|k| !decided(*k));
    let change = kids.iter().copied().find(|k| is_change(*k) && chosen(*k));
    let mut out: Vec<(&str, String)> = match change.filter(|_| !accept) {
        Some(change) => {
            let old = find(change, tag).ok_or(UNSAFE)?;
            let old = old.children().filter(|k| k.is_element());
            old.filter(|k| !is_mark(*k) && !is_change(*k))
                .chain(left.filter(|k| is_mark(*k)))
                .map(part)
                .collect()
        }
        None => left.map(part).collect(),
    };
    let merge = kids
        .iter()
        .find(|k| name(**k) == "cellMerge" && chosen(**k));
    if let Some(merge) = merge {
        let mut ways = ways(*merge);
        if !accept {
            ways.reverse()
        }
        // With neither known, what the cell says itself is all there is.
        if ways != [""; 2] {
            out.retain(|k| k.0 != "vMerge");
            if merges(ways[0]) {
                put_merge(ns, &mut out, ways[0] == "rest")
            }
        }
    }
    let text: String = out.into_iter().map(|k| k.1).collect();
    let own = &raw[pr.range()];
    // Only the table itself needs its properties when they say nothing.
    let text = match text.is_empty() && tag != "tblPr" {
        true => text,
        false => format!("{}{text}{}", start_tag(own), end_tag(own)),
    };
    Ok(Some((pr.range(), text)))
}

/// What to do about the changes of tables: all of them, or that at `target`.
pub(super) fn decide<'a>(
    raw: &str,
    root: Node<'a>,
    ns: &'a str,
    target: Option<usize>,
    accept: bool,
) -> Result<Decision> {
    let chosen = |n: Node<'a>| target.is_none_or(|at| n.range().start == at);
    let start = |n: Node<'a>| n.range().start;
    let goes = |owner: Node<'a>, tag: &str, [added, taken]: [&str; 2]| {
        let props = find(owner, tag).into_iter().flat_map(|p| p.children());
        let wanted = if accept { taken } else { added };
        props.filter(|n| name(*n) == wanted).any(chosen)
    };
    let tables: Vec<Node<'a>> = tables_of(root, ns).collect();
    // Rows and cells that go, and what has none left of them.
    let mut gone = HashSet::new();
    for table in &tables {
        let (mut rows, mut lost) = (0usize, 0usize);
        for row in own_parts(*table, "tr") {
            let (mut cells, mut empty) = (0usize, 0usize);
            for cell in own_parts(row, "tc") {
                cells += 1;
                if goes(cell, "tcPr", ["cellIns", "cellDel"]) {
                    empty += 1;
                    gone.insert(start(cell));
                }
            }
            rows += 1;
            if goes(row, "trPr", ["ins", "del"]) || cells > 0 && cells == empty {
                lost += 1;
                gone.insert(start(row));
            }
        }
        if rows > 0 && rows == lost {
            gone.insert(start(*table));
        }
    }
    let mut out = Decision::default();
    let mut cuts: Vec<Node<'a>> = vec![];
    for table in &tables {
        let mut holders = table.ancestors().skip(1);
        if holders.any(|a| gone.contains(&start(a))) {
            continue;
        }
        if gone.contains(&start(*table)) {
            cuts.push(*table);
            continue;
        }
        let mut edit = |owner: Node<'a>, tag: &str| -> Result<bool> {
            let edit = properties(raw, ns, (owner, tag), &chosen, accept)?;
            let any = edit.is_some();
            out.edits.extend(edit);
            Ok(any)
        };
        edit(*table, "tblPr")?;
        let mut reshaped = false;
        let mut columns = vec![];
        let mut even = true;
        let mut restored = false;
        let mut merged = vec![];
        let (mut widest, mut rows) = (0usize, 0usize);
        let grid = find(*table, "tblGrid");
        let wide = grid.map_or(0, |g| {
            g.children().filter(|c| name(*c) == "gridCol").count()
        });
        for row in own_parts(*table, "tr") {
            let wide_row = own_parts(row, "tc").map(span).sum::<usize>();
            widest = widest.max(count(row, "trPr", "gridBefore") + wide_row);
            if gone.contains(&start(row)) {
                cuts.push(around(row, *table, "tr", &gone));
                reshaped = true;
                continue;
            }
            edit(row, "tblPrEx")?;
            reshaped |= edit(row, "trPr")?;
            let mut column = count(row, "trPr", "gridBefore");
            let mut place = 0;
            for cell in own_parts(row, "tc") {
                let next = column + span(cell);
                if gone.contains(&start(cell)) {
                    cuts.push(around(cell, row, "tc", &gone));
                    columns.extend(column..next);
                    reshaped = true;
                } else {
                    reshaped |= edit(cell, "tcPr")?;
                    let merge = find(cell, "tcPr").and_then(|pr| find(pr, "cellMerge"));
                    let way = merge.filter(|m| chosen(*m)).map(ways);
                    if way.is_some_and(|w| w[usize::from(!accept)] == "cont") {
                        merged.push((rows, place))
                    }
                    place += 1
                }
                column = next
            }
            rows += 1;
            even &= column + count(row, "trPr", "gridAfter") == wide;
        }
        let change = grid.and_then(|g| find(g, "tblGridChange"));
        if let (Some(grid), Some(change)) = (grid, change.filter(|c| chosen(*c))) {
            if accept {
                out.edits.push((change.range(), String::new()))
            } else {
                let old = find(change, "tblGrid").ok_or(UNSAFE)?;
                let old = old.children().filter(|c| name(*c) == "gridCol");
                let old: String = old.map(|c| &raw[c.range()]).collect();
                let own = &raw[grid.range()];
                let text = format!("{}{old}{}", start_tag(own), end_tag(own));
                out.edits.push((grid.range(), text));
                // The old columns are known, so none is to be found out.
                columns.clear();
                restored = true;
                reshaped = true
            }
        }
        if reshaped {
            columns.sort_unstable();
            columns.dedup();
            out.tables.push(Reshaped {
                start: start(*table),
                columns,
                even,
                widest,
                restored,
                merged,
            })
        }
    }
    cuts.sort_by_key(|n| start(*n));
    cuts.dedup_by_key(|n| start(*n));
    if fields_split(cuts.iter().copied()) {
        return Err("this edit would split a field, such as a table of contents");
    }
    let marks: Vec<Node<'a>> = cuts
        .iter()
        .flat_map(|n| n.descendants())
        .filter(|n| mark(*n).is_some())
        .collect();
    let paired = pairs(&marks);
    for cut in cuts {
        // A mark with its other end elsewhere stays.
        let stays = |n: &Node<'a>| {
            let moves = target.is_none() && name(*n).starts_with("move");
            mark(*n).is_some() && !moves && !paired.contains(&start(*n))
        };
        let left = cut.descendants().filter(stays);
        let mut text: String = left.map(|n| &raw[n.range()]).collect();
        if name(cut) == "tbl" && lone(cut, &gone) {
            text += &format!(r#"<w:p xmlns:w="{ns}"/>"#)
        }
        out.gone.push(cut.range());
        out.edits.push((cut.range(), text))
    }
    Ok(out)
}

/// Whether what holds this table has no other block once it is gone. Of a few
/// that go together the first one tells.
fn lone<'a>(table: Node<'a>, gone: &HashSet<usize>) -> bool {
    let Some(parent) = table.parent() else {
        return false;
    };
    let mut blocks = parent
        .children()
        .filter(|n| matches!(name(*n), "p" | "tbl" | "sdt" | "customXml" | "altChunk"));
    let goes = |n: Node<'a>| gone.contains(&n.range().start);
    blocks.clone().all(goes) && blocks.next() == Some(table)
}

impl Decision {
    /// Whether what stands at `at` goes with a row, a cell or a table.
    pub(super) fn takes(&self, at: usize) -> bool {
        let next = self.gone.partition_point(|r| r.start <= at);
        next > 0 && self.gone[next - 1].contains(&at)
    }

    pub(super) fn reshaped(&self) -> usize {
        self.tables.len()
    }

    /// Put all edits in, and make rows and columns fit each other again.
    pub(super) fn finish(
        &self,
        raw: &str,
        root: Node<'_>,
        ns: &str,
        edits: Edits,
    ) -> Result<String> {
        let mut wanted = vec![];
        let mut left = 0usize;
        for table in tables_of(root, ns) {
            let at = table.range().start;
            let next = edits.partition_point(|(r, _)| r.start <= at);
            if next > 0 && edits[next - 1].0.contains(&at) {
                continue;
            }
            if let Some(known) = self.tables.iter().find(|t| t.start == at) {
                wanted.push((left, known))
            }
            left += 1
        }
        let text = splice(raw, edits);
        if wanted.is_empty() {
            return Ok(text);
        }
        let mut fixes = vec![];
        {
            let tree = xml(text.as_bytes())?;
            let tables: Vec<_> = tables_of(tree.root_element(), ns).collect();
            for (i, known) in wanted {
                let table = tables.get(i).ok_or(UNSAFE)?;
                fit(&text, ns, *table, known, &mut fixes)
            }
        }
        Ok(splice(&text, fixes))
    }
}

struct Row<'a> {
    node: Node<'a>,
    /// Each cell with its first column.
    cells: Vec<(Node<'a>, usize)>,
    end: usize,
    after: usize,
}

/// Drop the columns no row has any more, add those that are missing, and make
/// merged cells start somewhere.
fn fit(raw: &str, ns: &str, table: Node<'_>, known: &Reshaped, fixes: &mut Edits) {
    let rows: Vec<Row<'_>> = own_parts(table, "tr")
        .map(|node| {
            let mut end = count(node, "trPr", "gridBefore");
            let cells = own_parts(node, "tc").map(|cell| {
                let at = end;
                end += span(cell);
                (cell, at)
            });
            let cells = cells.collect();
            Row {
                node,
                cells,
                end,
                after: count(node, "trPr", "gridAfter"),
            }
        })
        .collect();
    let widest = rows.iter().map(|r| r.end).max().unwrap_or(0);
    if let Some(grid) = find(table, "tblGrid") {
        let kids: Vec<Node<'_>> = grid.children().filter(|c| c.is_element()).collect();
        let (columns, others): (Vec<_>, Vec<_>) =
            kids.into_iter().partition(|c| name(*c) == "gridCol");
        // As many as the widest row got narrower by now, or as lost a cell.
        // The last ones go where it is not known which.
        let spare = columns.len().saturating_sub(widest);
        let shrank = known.widest.saturating_sub(widest);
        let mut drops = spare.min(known.columns.len().max(shrank));
        if known.restored {
            drops = 0
        }
        let mut dropped: Vec<usize> = vec![];
        let lost = known.columns.iter().copied();
        for c in lost.chain((0..columns.len()).rev()) {
            if dropped.len() < drops && c < columns.len() && !dropped.contains(&c) {
                dropped.push(c)
            }
        }
        let missing = widest.saturating_sub(columns.len());
        if !dropped.is_empty() || missing > 0 {
            let kept = columns.iter().enumerate();
            let kept = kept.filter(|(i, _)| !dropped.contains(i));
            let mut text: String = kept.map(|(_, c)| &raw[c.range()]).collect();
            let last = columns.last().map(|c| raw[c.range()].to_owned());
            let last = last.unwrap_or_else(|| format!(r#"<w:gridCol xmlns:w="{ns}" w:w="720"/>"#));
            text += &last.repeat(missing);
            text.extend(others.iter().map(|c| &raw[c.range()]));
            let own = &raw[grid.range()];
            let text = format!("{}{text}{}", start_tag(own), end_tag(own));
            fixes.push((grid.range(), text))
        }
        let total = columns.len() - dropped.len() + missing;
        for row in &rows {
            let after = total - row.end;
            if row.after > after || known.even && row.after < after {
                fixes.push(leave_out(raw, ns, row.node, after))
            }
        }
    }
    let merge = |cell: Node<'_>| {
        let merge = find(cell, "tcPr").and_then(|pr| find(pr, "vMerge"));
        merge.map(|m| (m.range(), attribute(m, "val") == "restart"))
    };
    for (i, row) in rows.iter().enumerate() {
        for (j, (cell, column)) in row.cells.iter().enumerate() {
            let Some((range, false)) = merge(*cell) else {
                continue;
            };
            let near = |row: Option<&Row<'_>>| {
                let cell = row?.cells.iter().find(|c| c.1 == *column)?;
                Some(merge(cell.0)?.1)
            };
            if i > 0 && near(rows.get(i - 1)).is_some() {
                continue;
            }
            let above = i.checked_sub(1).and_then(|i| {
                let mut cells = rows[i].cells.iter();
                let above = cells.find(|c| c.1 == *column)?.0;
                (span(above) == span(*cell)).then_some(above)
            });
            if let Some(above) = above {
                let pending = find(above, "tcPr").and_then(|pr| find(pr, "cellMerge"));
                match pending {
                    // Whether they are merged is still to be decided there.
                    Some(merge) if ways(merge).into_iter().any(merges) => continue,
                    None if known.merged.contains(&(i, j)) => {
                        fixes.push(begin_merge(raw, ns, above));
                        continue;
                    }
                    _ => (),
                }
            }
            // What it went on from is gone.
            let text = match near(rows.get(i + 1)) {
                Some(false) => merge_xml(ns, true),
                _ => String::new(),
            };
            fixes.push((range, text))
        }
    }
}

/// Make a cell the first one of those that are merged.
fn begin_merge(raw: &str, ns: &str, cell: Node<'_>) -> (Range<usize>, String) {
    let Some(pr) = find(cell, "tcPr") else {
        let at = cell.range().start + element_head(&raw[cell.range()]);
        let text = merge_xml(ns, true);
        return (at..at, format!(r#"<w:tcPr xmlns:w="{ns}">{text}</w:tcPr>"#));
    };
    let kids = pr.children().filter(|k| k.is_element());
    let mut parts: Vec<_> = kids.map(|k| (name(k), raw[k.range()].to_owned())).collect();
    put_merge(ns, &mut parts, true);
    let text: String = parts.into_iter().map(|k| k.1).collect();
    let own = &raw[pr.range()];
    let text = format!("{}{text}{}", start_tag(own), end_tag(own));
    (pr.range(), text)
}

/// Say how many columns a row leaves out after its last cell.
fn leave_out(raw: &str, ns: &str, row: Node<'_>, columns: usize) -> (Range<usize>, String) {
    let mut text = match columns {
        0 => String::new(),
        n => format!(r#"<w:gridAfter xmlns:w="{ns}" w:val="{n}"/>"#),
    };
    let Some(pr) = find(row, "trPr") else {
        let at = find(row, "tblPrEx").map_or_else(
            || row.range().start + element_head(&raw[row.range()]),
            |ex| ex.range().end,
        );
        return (at..at, format!(r#"<w:trPr xmlns:w="{ns}">{text}</w:trPr>"#));
    };
    let kids = pr.children().filter(|k| k.is_element());
    let kids = kids.filter(|k| !matches!(name(*k), "gridAfter" | "wAfter"));
    text.extend(kids.map(|k| &raw[k.range()]));
    if !text.is_empty() {
        let own = &raw[pr.range()];
        text = format!("{}{text}{}", start_tag(own), end_tag(own))
    }
    (pr.range(), text)
}
