// SPDX-License-Identifier: MPL-2.0
//! Read-only projections. Only the source document is used for editing or saving.
use crate::{table::Rows, Block, Cell, Color, Document, Paragraph};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Insertion,
    Deletion,
    From,
    To,
    Formatting,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub(crate) source: usize,
    pub kind: Kind,
    pub author: Arc<str>,
    pub date: Arc<str>,
}
/// What a piece of text has to do with comments, and what stands before it that
/// has no text of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Commented {
    /// The comments whose range the text is in, in the order they start. Pieces
    /// of text in the same comments share it.
    pub ids: Arc<[Arc<str>]>,
    /// The comment this is the mark of, or the words of.
    pub reference: Option<Arc<str>>,
    /// The end of a paragraph that was deleted right before this text.
    pub joined: Option<Arc<DeletedBreak>>,
    /// The place in the source of the undrawn object that this picture is shown
    /// for, or zero. It says nothing of comments.
    pub preview: usize,
    /// The undrawn object this stands for, while a file is written.
    pub object: Option<Arc<crate::write::PreservedObject>>,
}
/// The deleted end of a paragraph, whose text goes on in the same paragraph
/// until the change is rejected.
#[derive(Clone, Debug)]
pub struct DeletedBreak {
    pub info: Arc<Info>,
    /// The look of the paragraph that was joined to the one before it.
    pub next: Arc<crate::Format>,
}
impl PartialEq for DeletedBreak {
    fn eq(&self, other: &Self) -> bool {
        self.info == other.info
            && (Arc::ptr_eq(&self.next, &other.next)
                || (self.next.style_id == other.next.style_id
                    && crate::edit::formats_match(&self.next, &other.next)))
    }
}
/// What a comment says beside its words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommentInfo {
    pub author: Arc<str>,
    pub date: Arc<str>,
    pub initials: Arc<str>,
    /// The comment this one answers.
    pub parent: Option<Arc<str>>,
    pub resolved: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    All,
    Simple,
    Final,
    Original,
}
pub struct Entry {
    pub info: Arc<Info>,
    pub color: Color,
    pub sample: String,
}
pub struct Review {
    pub entries: Vec<Entry>,
    pub document: Document,
}

/// The changes in the order they are met, each once.
#[derive(Default)]
struct Found {
    entries: Vec<Entry>,
    indices: HashMap<(usize, usize), usize>,
    authors: HashMap<Arc<str>, Color>,
}
impl Found {
    fn index(&mut self, part: usize, info: &Arc<Info>, sample: &str) -> usize {
        let Self {
            entries,
            indices,
            authors,
        } = self;
        *indices.entry((part, info.source)).or_insert_with(|| {
            let n = authors.len();
            let color = *authors
                .entry(info.author.clone())
                .or_insert_with(|| author_color(n));
            entries.push(Entry {
                info: info.clone(),
                color,
                sample: sample.into(),
            });
            entries.len() - 1
        })
    }
    fn say(&mut self, index: usize, text: &str) {
        let sample = &mut self.entries[index].sample;
        if sample.len() < 96 {
            sample.extend(text.chars().take(96 - sample.len()));
        }
    }
}

/// The changes of the tables, rows and cells around the text of a cell, by the
/// number that its paragraphs have.
fn around(cell: &Cell, outer: &[Arc<Info>], out: &mut HashMap<u32, Vec<Arc<Info>>>) {
    let mut all = outer.to_vec();
    all.extend(cell.origin.revisions.iter().cloned());
    for inner in cell.origin.nested.iter().flat_map(|r| r.iter().flatten()) {
        around(inner, &all, out)
    }
    if !all.is_empty() {
        out.insert(cell.origin.inner.start, all);
    }
}

/// Take the rows out whose cells all have a change of this kind. `lost` gets
/// the places of the cells whose text goes with them.
fn leave_out(rows: &mut Rows, gone: Kind, lost: &mut Vec<Range<u32>>) {
    let goes = |c: &Cell| c.origin.revisions.iter().any(|i| i.kind == gone);
    if rows.iter().any(|row| row.iter().all(goes)) {
        // The merged cells that go on into the next row and began in one that
        // stays, by their columns.
        let mut kept: HashSet<(usize, usize)> = HashSet::new();
        rows.retain_mut(|row| {
            let stays = !row.iter().all(goes);
            let mut next = HashSet::new();
            for cell in row.iter_mut() {
                let place = (cell.column, cell.span.max(1));
                if stays {
                    cell.continuation &= kept.contains(&place)
                }
                let known = stays || cell.continuation && kept.contains(&place);
                if known && cell.continues {
                    next.insert(place);
                }
            }
            kept = next;
            if !stays {
                lost.extend(row.iter().map(|c| c.origin.inner.clone()))
            }
            stays
        });
        crate::table::relink(rows)
    }
    for cell in rows.iter_mut().flatten() {
        for inner in &mut cell.origin.nested {
            leave_out(Arc::make_mut(inner), gone, lost)
        }
        cell.origin.nested.retain(|inner| !inner.is_empty())
    }
}

impl Review {
    pub fn new(doc: &Document, view: View) -> Self {
        let mut document = doc.clone();
        let mut found = Found::default();
        let mut grids = vec![];
        let mut paragraph = |part: usize, p: &mut Paragraph, table: &[Arc<Info>]| {
            let para = p.format.format_revision.clone();
            let table: Vec<usize> = table.iter().map(|i| found.index(part, i, "")).collect();
            grids.extend(table.iter().copied());
            // What became of the table, the row or the cell became of its text.
            let whole = |found: &Found, kind| {
                let mut all = table.iter().copied();
                all.find(|i| found.entries[*i].info.kind == kind)
            };
            let removed = whole(&found, Kind::Deletion);
            let inserted = whole(&found, Kind::Insertion);
            if p.runs.iter().all(|r| r.text.is_empty()) {
                if let Some(info) = &para {
                    found.index(part, info, "¶");
                }
            }
            if view == View::Original {
                if let Some(old) = &p.format.original_style {
                    // It stays in the inner table that it is in.
                    let inner = p.format.inner;
                    p.format = (**old).clone();
                    p.format.inner = inner;
                }
            }
            p.runs.retain_mut(|run| {
                let f = &mut run.format;
                // A private layout uses link rectangles as hit targets. No URL from
                // the document participates in review navigation.
                f.link = None;
                let mut target = None;
                let mut links = String::new();
                use std::fmt::Write;
                for index in &table {
                    found.say(*index, &run.text);
                    let _ = write!(links, ":{index}");
                }
                for info in [
                    f.revision_info.as_ref(),
                    para.as_ref(),
                    f.format_revision
                        .as_ref()
                        .filter(|v| Some(*v) != para.as_ref()),
                ]
                .into_iter()
                .flatten()
                {
                    let index = found.index(part, info, "");
                    found.say(index, &run.text);
                    target.get_or_insert(index);
                    let _ = write!(links, ":{index}");
                }
                let Some(index) = target.or(removed).or(inserted) else {
                    if !links.is_empty() {
                        f.link = Some(format!("review{links}").into());
                    }
                    return true;
                };
                let deleted = matches!(
                    f.revision_info.as_deref().map(|v| v.kind),
                    Some(Kind::Deletion | Kind::From)
                ) || removed.is_some();
                let added = matches!(
                    f.revision_info.as_deref().map(|v| v.kind),
                    Some(Kind::Insertion | Kind::To)
                ) || inserted.is_some();
                if (view == View::Original && added)
                    || (matches!(view, View::Simple | View::Final) && deleted)
                {
                    return false;
                }
                // Keep revision decorations off the editable and serialized runs.
                if view == View::All {
                    f.color = Some(found.entries[index].color);
                    f.strike |= deleted;
                    f.underline |= !deleted;
                } else if view == View::Original && f.format_revision != para {
                    if let Some(old) = &f.original_style {
                        *f = (**old).clone();
                    }
                }
                if view == View::Simple {
                    f.highlight = Some(found.entries[index].color.map(|c| 204 + c / 5));
                }
                f.link = Some(format!("review{links}").into());
                true
            });
        };
        // Source offsets are local to a package part. Identical offsets in
        // two notes or running stories do not identify the same revision.
        let mut blocks = |part, blocks: &mut [Block]| {
            for block in blocks {
                match block {
                    Block::Paragraph(p) => paragraph(part, p, &[]),
                    Block::Table(rows) => {
                        for cell in rows.iter_mut().flatten() {
                            // Only those of the main text can be decided.
                            let mut known = HashMap::new();
                            if part == 0 {
                                around(cell, &[], &mut known)
                            }
                            for p in &mut cell.paragraphs {
                                let table = known.get(&p.format.inner);
                                paragraph(part, p, table.map_or(&[][..], |v| &v[..]))
                            }
                        }
                    }
                    Block::Break => (),
                }
            }
        };
        blocks(0, &mut document.blocks);
        let mut names: Vec<_> = document.running_blocks.keys().cloned().collect();
        names.sort();
        for (i, key) in names.iter().enumerate() {
            if let Some(story) = document.running_blocks.get_mut(key) {
                blocks(i + 5, Arc::make_mut(story));
            }
        }
        for (i, story) in [
            &mut document.footnotes,
            &mut document.endnotes,
            &mut document.header,
            &mut document.footer,
        ]
        .into_iter()
        .enumerate()
        {
            for p in story {
                paragraph(i + 1, p, &[])
            }
        }
        let mut stories: Vec<_> = document.running.iter_mut().collect();
        stories.sort_by_key(|(key, _)| *key);
        for (i, (key, story)) in stories.into_iter().enumerate() {
            if !document.running_blocks.contains_key(key) {
                for p in story {
                    paragraph(i + 5 + names.len(), p, &[])
                }
            }
        }
        // Rows that are not there in this view leave their table. The table
        // itself stays, as the places of the blocks after it are known.
        let gone = match view {
            View::All => None,
            View::Simple | View::Final => Some(Kind::Deletion),
            View::Original => Some(Kind::Insertion),
        };
        let gone = gone.filter(|kind| grids.iter().any(|i| found.entries[*i].info.kind == *kind));
        if let Some(gone) = gone {
            for block in &mut document.blocks {
                let Block::Table(rows) = block else { continue };
                let mut lost = vec![];
                leave_out(rows, gone, &mut lost);
                lost.retain(|place| !place.is_empty());
                if lost.is_empty() {
                    continue;
                }
                for cell in rows.iter_mut().flatten() {
                    cell.paragraphs
                        .retain(|p| !lost.iter().any(|place| place.contains(&p.format.inner)))
                }
            }
        }
        // A table without text has nothing to quote.
        for index in grids {
            if found.entries[index].sample.is_empty() {
                found.entries[index].sample = "▦".into()
            }
        }
        Self {
            entries: found.entries,
            document,
        }
    }
}

// Begin with distinct dark inks, then vary the shade on subsequent cycles.
fn author_color(index: usize) -> Color {
    const INKS: [Color; 8] = [
        [0, 91, 165],
        [164, 44, 80],
        [0, 110, 76],
        [117, 61, 166],
        [157, 74, 0],
        [0, 105, 122],
        [107, 100, 0],
        [86, 66, 160],
    ];
    let step = (index / INKS.len()).wrapping_mul(37);
    let mut ink = INKS[index % INKS.len()];
    for (i, c) in ink.iter_mut().enumerate() {
        *c = c.saturating_add(((step >> (i * 6)) & 63) as u8);
    }
    ink
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn distinct_inks_for_large_review_groups() {
        let colors: std::collections::HashSet<_> = (0..64).map(super::author_color).collect();
        assert_eq!(colors.len(), 64);
    }

    fn cell(text: &str, props: &str) -> String {
        format!("<w:tc><w:tcPr>{props}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
    }
    fn table(rows: &[(&str, String)]) -> String {
        let rows: String = rows
            .iter()
            .map(|(props, cells)| format!("<w:tr><w:trPr>{props}</w:trPr>{cells}</w:tr>"))
            .collect();
        format!(r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#)
    }
    fn open(body: &str) -> Document {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        zip.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        write!(
            zip,
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:p/></w:body></w:document>"#
        )
        .unwrap();
        crate::parse(&zip.finish().unwrap().into_inner()).unwrap()
    }
    /// How many rows each cell of the first column covers, or 0 where it goes
    /// on from the one above.
    fn covered(rows: &Rows) -> Vec<usize> {
        let first = rows.iter().map(|row| &row[0]);
        first
            .map(|c| if c.continuation { 0 } else { c.rows })
            .collect()
    }

    /// The row that goes in a view is where merged cells began. Those left do
    /// not go on from the cell above that row, which was never one of them.
    #[test]
    fn merged_cells_that_lost_their_first_row_stand_alone() {
        const BEGINS: &str = r#"<w:vMerge w:val="restart"/>"#;
        const GOES_ON: &str = "<w:vMerge/>";
        for (tag, view) in [
            ("del", View::Final),
            ("del", View::Simple),
            ("ins", View::Original),
        ] {
            let change = format!(r#"<w:{tag} w:id="1" w:author="Reviewer"/>"#);
            for (rows, left) in [
                // Alone, or with another one under it.
                (
                    vec![
                        ("", cell("a", "")),
                        (&*change, cell("b", BEGINS)),
                        ("", cell("c", GOES_ON)),
                    ],
                    vec![1, 1],
                ),
                (
                    vec![
                        ("", cell("a", "")),
                        (&*change, cell("b", BEGINS)),
                        ("", cell("c", GOES_ON)),
                        ("", cell("d", GOES_ON)),
                    ],
                    vec![1, 2, 0],
                ),
                // Those whose first row stays are still merged with it.
                (
                    vec![
                        ("", cell("a", BEGINS)),
                        (&*change, cell("b", GOES_ON)),
                        ("", cell("c", GOES_ON)),
                    ],
                    vec![2, 0],
                ),
            ] {
                let body = table(&rows);
                let review = Review::new(&open(&body), view);
                let Some(Block::Table(rows)) = review.document.blocks.first() else {
                    panic!("a table")
                };
                assert_eq!(covered(rows), left, "{view:?}");

                let outer = format!("<w:tc><w:tcPr/>{body}<w:p/></w:tc>");
                let review = Review::new(&open(&table(&[("", outer)])), view);
                let Some(Block::Table(rows)) = review.document.blocks.first() else {
                    panic!("a table")
                };
                let inner = &rows[0][0].origin.nested[0];
                assert_eq!(covered(inner), left, "{view:?} inside a cell");
            }
        }
    }
}
