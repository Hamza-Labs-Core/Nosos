// SPDX-License-Identifier: MPL-2.0
//! Accepting and rejecting the tracked changes of tables: of their look, of
//! their columns, and of rows and cells that were added, taken away or merged.
use nosos_core::{
    edit::EditSession,
    layout,
    review::{Kind, Review, View},
    write::write_docx,
    Block, Document,
};
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WHO: &str = r#"w:author="Reviewer" w:date="2026-01-05T09:00:00Z""#;

fn file(body: &str) -> Vec<u8> {
    let types = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{types}.document.main+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}"><w:body>{body}<w:p><w:r><w:t>after</w:t></w:r></w:p></w:body></w:document>"#
            ),
        ),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, text) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap()
    }
    zip.finish().unwrap().into_inner()
}
fn open(body: &str) -> EditSession {
    EditSession::open(&file(body)).unwrap()
}
fn main_xml(bytes: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}
fn cell(text: &str, props: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{props}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
    )
}
fn row(props: &str, cells: &[String]) -> String {
    let props = match props {
        "" => String::new(),
        _ => format!("<w:trPr>{props}</w:trPr>"),
    };
    format!("<w:tr>{props}{}</w:tr>", cells.concat())
}
fn grid(columns: usize, change: &str) -> String {
    let columns = r#"<w:gridCol w:w="2000"/>"#.repeat(columns);
    format!("<w:tblGrid>{columns}{change}</w:tblGrid>")
}
fn table(grid: String, rows: &[String]) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr>{grid}{}</w:tbl>"#,
        rows.concat()
    )
}
fn mark(tag: &str, id: usize) -> String {
    format!(r#"<w:{tag} w:id="{id}" {WHO}/>"#)
}
/// The text of a cell as Word writes that of a row that was added or deleted.
fn changed(text: &str, tag: &str, id: usize) -> String {
    let part = if tag == "ins" { "t" } else { "delText" };
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:rPr>{}</w:rPr></w:pPr><w:{tag} w:id="{}" {WHO}><w:r><w:{part}>{text}</w:{part}></w:r></w:{tag}></w:p></w:tc>"#,
        mark(tag, id),
        id + 1
    )
}
fn texts(edit: &EditSession) -> Vec<String> {
    lines(edit.document())
}
/// The text of each row of the first table.
fn lines(doc: &Document) -> Vec<String> {
    let table = doc.blocks.iter().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    let line = |row: &Vec<nosos_core::Cell>| {
        let cells = row.iter().map(|c| {
            let runs = c.paragraphs.iter().flat_map(|p| &p.runs);
            runs.map(|r| r.text.as_str()).collect::<String>()
        });
        cells.collect::<Vec<_>>().join("|")
    };
    table.map_or(vec![], |rows| rows.iter().map(line).collect())
}
fn kinds(edit: &EditSession) -> Vec<Kind> {
    let review = Review::new(edit.document(), View::All);
    review.entries.iter().map(|e| e.info.kind).collect()
}
fn count(n: roxmltree::Node<'_, '_>, props: &str, tag: &str) -> usize {
    let child = |n: roxmltree::Node<'_, '_>, tag: &str| {
        n.children()
            .find(|c| c.has_tag_name((W, tag)))
            .map(|c| c.id())
    };
    let doc = n.document();
    child(n, props)
        .and_then(|pr| child(doc.get_node(pr)?, tag))
        .and_then(|n| doc.get_node(n)?.attribute((W, "val")))
        .map_or(0, |v| v.parse().unwrap())
}
/// Save, and see that each row fills the grid, that each merged cell goes on
/// from one above it that is as wide, and that each cell ends with a paragraph.
fn saved(edit: &EditSession, name: &str) -> String {
    let bytes = write_docx(edit.document()).unwrap_or_else(|e| panic!("{name}: {e}"));
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::path::Path::new(&folder).join(format!("table-changes-{name}.docx"));
        std::fs::write(file, &bytes).unwrap();
    }
    let xml = main_xml(&bytes);
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let kids = |n: roxmltree::Node<'_, '_>, tag: &'static str| {
        let found = n.children().filter(|c| c.has_tag_name((W, tag)));
        found.map(|c| c.id()).collect::<Vec<_>>()
    };
    let node = |id| tree.get_node(id).unwrap();
    for table in tree.descendants().filter(|n| n.has_tag_name((W, "tbl"))) {
        let wide = kids(node(kids(table, "tblGrid")[0]), "gridCol").len();
        let mut above: Vec<(usize, usize)> = vec![];
        let rows = kids(table, "tr");
        assert!(!rows.is_empty(), "{name}: {xml}");
        for row in rows.into_iter().map(node) {
            let mut at = count(row, "trPr", "gridBefore");
            let mut merged = vec![];
            for cell in kids(row, "tc").into_iter().map(node) {
                let wide = count(cell, "tcPr", "gridSpan").max(1);
                let merge = kids(cell, "tcPr").first().and_then(|pr| {
                    let merge = kids(node(*pr), "vMerge");
                    merge.first().map(|m| node(*m).attribute((W, "val")))
                });
                // Whether it is merged may still be open.
                let props = kids(cell, "tcPr").first().map(|pr| node(*pr));
                if props.is_some_and(|pr| !kids(pr, "cellMerge").is_empty()) {
                    merged.push((at, wide))
                }
                if let Some(value) = merge {
                    let goes_on = value != Some("restart");
                    assert!(!goes_on || above.contains(&(at, wide)), "{name}: {xml}");
                    merged.push((at, wide))
                }
                at += wide;
                let last = cell.last_element_child().unwrap();
                assert!(last.has_tag_name((W, "p")), "{name}: {xml}");
            }
            at += count(row, "trPr", "gridAfter");
            assert_eq!(at, wide, "{name}: {xml}");
            above = merged
        }
    }
    xml
}
/// Whether anything in a file is still tracked.
fn tracked(xml: &str) -> bool {
    [
        "<w:ins ",
        "<w:del ",
        "Change ",
        "<w:cellIns",
        "<w:cellDel",
        "<w:cellMerge",
    ]
    .iter()
    .any(|tag| xml.contains(tag))
}

/// A row that stays, one that was added and one that was deleted.
fn rows_changed() -> String {
    table(
        grid(2, ""),
        &[
            row("", &[cell("a1", ""), cell("b1", "")]),
            row(
                &mark("ins", 10),
                &[changed("a2", "ins", 11), changed("b2", "ins", 13)],
            ),
            row(
                &mark("del", 20),
                &[changed("a3", "del", 21), changed("b3", "del", 23)],
            ),
        ],
    )
}

#[test]
fn all_rows_that_were_added_or_deleted_are_decided() {
    for (accept, left) in [(true, "a2|b2"), (false, "a3|b3")] {
        let mut edit = open(&rows_changed());
        edit.decide_changes(None, accept).unwrap();
        assert_eq!(texts(&edit), ["a1|b1", left], "accept {accept}");
        assert!(kinds(&edit).is_empty());
        let xml = saved(&edit, &format!("rows-{accept}"));
        assert!(!tracked(&xml), "{xml}");
        assert!(edit.undo());
        assert_eq!(texts(&edit).len(), 3);
        assert!(edit.redo());
        assert_eq!(texts(&edit), ["a1|b1", left]);
    }
}

#[test]
fn one_row_is_decided_by_itself() {
    let all = open(&rows_changed());
    let entries = kinds(&all);
    let added = entries.iter().position(|k| *k == Kind::Insertion).unwrap();
    let deleted = entries.iter().position(|k| *k == Kind::Deletion).unwrap();
    for (index, accept, left) in [
        (added, false, vec!["a1|b1", "a3|b3"]),
        (added, true, vec!["a1|b1", "a2|b2", "a3|b3"]),
        (deleted, true, vec!["a1|b1", "a2|b2"]),
        (deleted, false, vec!["a1|b1", "a2|b2", "a3|b3"]),
    ] {
        let mut edit = open(&rows_changed());
        edit.decide_changes(Some(index), accept).unwrap();
        let name = format!("row-{index}-{accept}");
        assert_eq!(texts(&edit), left, "{name}");
        let xml = saved(&edit, &name);
        // The other change is still there.
        let row = |tag: &str| xml.contains(&format!("<w:trPr><w:{tag} "));
        assert_eq!(row("ins"), index != added, "{name}: {xml}");
        assert_eq!(row("del"), index != deleted, "{name}: {xml}");
    }
}

#[test]
fn a_table_whose_rows_all_go_goes_too() {
    let gone = table(
        grid(1, ""),
        &[row(&mark("ins", 1), &[changed("new", "ins", 2)])],
    );
    let mut edit = open(&gone);
    edit.decide_changes(None, false).unwrap();
    assert!(texts(&edit).is_empty());
    assert_eq!(edit.full_text().trim(), "after");
    saved(&edit, "whole");
    // One inside a cell leaves that cell with its paragraph.
    let outer = table(
        grid(1, ""),
        &[format!("<w:tr><w:tc><w:tcPr/>{gone}<w:p/></w:tc></w:tr>")],
    );
    let mut edit = open(&outer);
    assert_eq!(kinds(&edit)[0], Kind::Insertion);
    edit.decide_changes(None, false).unwrap();
    assert_eq!(texts(&edit), [""]);
    let xml = saved(&edit, "inner");
    assert_eq!(xml.matches("<w:tbl>").count(), 1, "{xml}");
}

/// The middle column was added or deleted, in each row by itself.
fn column_changed(tag: &str, change: &str) -> String {
    let rows: Vec<String> = (1..=2)
        .map(|r| {
            row(
                "",
                &[
                    cell(&format!("a{r}"), ""),
                    cell(&format!("b{r}"), &mark(tag, r)),
                    cell(&format!("c{r}"), ""),
                ],
            )
        })
        .collect();
    table(grid(3, change), &rows)
}

#[test]
fn a_column_that_goes_takes_its_place_in_the_grid() {
    for (tag, goes) in [("cellIns", false), ("cellDel", true)] {
        let kind = if tag == "cellIns" {
            Kind::Insertion
        } else {
            Kind::Deletion
        };
        let mut edit = open(&column_changed(tag, ""));
        assert_eq!(kinds(&edit), [kind; 2]);
        edit.decide_changes(None, goes).unwrap();
        assert_eq!(texts(&edit), ["a1|c1", "a2|c2"], "{tag}");
        let xml = saved(&edit, &format!("column-{tag}"));
        assert_eq!(xml.matches("<w:gridCol ").count(), 2, "{xml}");
        assert!(!tracked(&xml), "{xml}");

        let mut edit = open(&column_changed(tag, ""));
        edit.decide_changes(None, !goes).unwrap();
        assert_eq!(texts(&edit), ["a1|b1|c1", "a2|b2|c2"], "{tag}");
        let xml = saved(&edit, &format!("column-stays-{tag}"));
        assert!(!tracked(&xml), "{xml}");
    }
}

#[test]
fn one_cell_that_goes_leaves_its_row_short() {
    let mut edit = open(&column_changed("cellIns", ""));
    edit.decide_changes(Some(0), false).unwrap();
    assert_eq!(texts(&edit), ["a1|c1", "a2|b2|c2"]);
    let xml = saved(&edit, "one-cell");
    assert_eq!(xml.matches("<w:gridCol ").count(), 3, "{xml}");
    assert_eq!(xml.matches("<w:cellIns ").count(), 1, "{xml}");
    // With the other one the column is gone.
    edit.decide_changes(Some(0), false).unwrap();
    assert_eq!(texts(&edit), ["a1|c1", "a2|c2"]);
    let xml = saved(&edit, "both-cells");
    assert_eq!(xml.matches("<w:gridCol ").count(), 2, "{xml}");
    assert!(!xml.contains("gridAfter"), "{xml}");
}

#[test]
fn the_grid_of_before_comes_back() {
    let change = r#"<w:tblGridChange w:id="9"><w:tblGrid><w:gridCol w:w="2500"/><w:gridCol w:w="3500"/></w:tblGrid></w:tblGridChange>"#;
    let mut edit = open(&column_changed("cellIns", change));
    assert_eq!(kinds(&edit).len(), 3);
    edit.decide_changes(None, false).unwrap();
    let xml = saved(&edit, "grid-rejected");
    assert!(
        xml.contains(r#"<w:tblGrid><w:gridCol w:w="2500"/><w:gridCol w:w="3500"/></w:tblGrid>"#),
        "{xml}"
    );
    let mut edit = open(&column_changed("cellIns", change));
    edit.decide_changes(None, true).unwrap();
    let xml = saved(&edit, "grid-accepted");
    assert_eq!(xml.matches("<w:gridCol ").count(), 3, "{xml}");
    assert!(!tracked(&xml), "{xml}");
}

/// The width of the table, the height of a row and the shade of a cell.
fn look_changed() -> String {
    let cell = format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="AA0000"/><w:tcPrChange w:id="4" {WHO}><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="00AA00"/></w:tcPr></w:tcPrChange></w:tcPr><w:p><w:r><w:t>one</w:t></w:r></w:p></w:tc>"#
    );
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="2000" w:type="dxa"/><w:jc w:val="right"/><w:tblPrChange w:id="1" {WHO}><w:tblPr><w:tblW w:w="3000" w:type="dxa"/></w:tblPr></w:tblPrChange></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tblPrEx><w:jc w:val="right"/><w:tblPrExChange w:id="2" {WHO}><w:tblPrEx><w:jc w:val="center"/></w:tblPrEx></w:tblPrExChange></w:tblPrEx><w:trPr><w:trHeight w:val="600"/><w:trPrChange w:id="3" {WHO}><w:trPr><w:trHeight w:val="400"/></w:trPr></w:trPrChange></w:trPr>{cell}</w:tr></w:tbl>"#
    )
}

#[test]
fn the_look_of_tables_rows_and_cells_is_decided() {
    let now = [
        r#"<w:jc w:val="right"/></w:tblPr>"#,
        r#"<w:tblPrEx><w:jc w:val="right"/></w:tblPrEx>"#,
        r#"<w:trPr><w:trHeight w:val="600"/></w:trPr>"#,
        r#"w:fill="AA0000"/></w:tcPr>"#,
    ];
    let before = [
        r#"<w:tblPr><w:tblW w:w="3000" w:type="dxa"/></w:tblPr>"#,
        r#"<w:tblPrEx><w:jc w:val="center"/></w:tblPrEx>"#,
        r#"<w:trPr><w:trHeight w:val="400"/></w:trPr>"#,
        r#"w:fill="00AA00"/></w:tcPr>"#,
    ];
    for (accept, look) in [(true, now), (false, before)] {
        let mut edit = open(&look_changed());
        assert_eq!(kinds(&edit), [Kind::Formatting; 4]);
        edit.decide_changes(None, accept).unwrap();
        let xml = saved(&edit, &format!("look-{accept}"));
        assert!(!tracked(&xml), "{xml}");
        for part in look {
            assert!(xml.contains(part), "accept {accept}, {part}: {xml}");
        }
        // Each of them by itself, in the order of the list.
        for (i, part) in look.iter().enumerate() {
            let mut edit = open(&look_changed());
            edit.decide_changes(Some(i), accept).unwrap();
            assert_eq!(kinds(&edit).len(), 3);
            let xml = saved(&edit, &format!("look-{accept}-{i}"));
            assert!(xml.contains(part), "accept {accept}, {part}: {xml}");
            assert_eq!(xml.matches("Change ").count(), 3, "{xml}");
        }
    }
}

#[test]
fn cells_that_were_merged_are_decided() {
    let merge = |id: usize, now: &str, before: &str| {
        let before = match before {
            "" => String::new(),
            _ => format!(r#" w:vMergeOrig="{before}""#),
        };
        format!(r#"<w:cellMerge w:id="{id}" {WHO} w:vMerge="{now}"{before}/>"#)
    };
    let merged = table(
        grid(2, ""),
        &[
            row("", &[cell("top", &merge(1, "rest", "")), cell("b1", "")]),
            row("", &[cell("", &merge(2, "cont", "")), cell("b2", "")]),
        ],
    );
    let mut edit = open(&merged);
    edit.decide_changes(None, true).unwrap();
    let xml = saved(&edit, "merge-accepted");
    assert!(xml.contains(r#"w:val="restart"/>"#), "{xml}");
    assert_eq!(xml.matches("<w:vMerge ").count(), 2, "{xml}");
    assert!(!tracked(&xml), "{xml}");
    let mut edit = open(&merged);
    edit.decide_changes(None, false).unwrap();
    let xml = saved(&edit, "merge-rejected");
    assert!(!xml.contains("vMerge") && !tracked(&xml), "{xml}");

    let split = table(
        grid(1, ""),
        &[
            row("", &[cell("top", r#"<w:vMerge w:val="restart"/>"#)]),
            row("", &[cell("own", &merge(1, "rest", "cont"))]),
        ],
    );
    let mut edit = open(&split);
    edit.decide_changes(None, false).unwrap();
    let doc = edit.document();
    let Some(Block::Table(rows)) = doc.blocks.first() else {
        panic!("a table")
    };
    assert_eq!(rows[0][0].rows, 2);
    assert!(rows[1][0].continuation);
    saved(&edit, "split-rejected");
}

#[test]
fn merged_cells_begin_again_when_their_first_row_goes() {
    let body = table(
        grid(2, ""),
        &[
            row(
                &mark("ins", 1),
                &[cell("m", r#"<w:vMerge w:val="restart"/>"#), cell("b1", "")],
            ),
            row("", &[cell("x", "<w:vMerge/>"), cell("b2", "")]),
            row("", &[cell("y", "<w:vMerge/>"), cell("b3", "")]),
        ],
    );
    let mut edit = open(&body);
    edit.decide_changes(None, false).unwrap();
    let doc = edit.document();
    let Some(Block::Table(rows)) = doc.blocks.first() else {
        panic!("a table")
    };
    assert_eq!(rows.len(), 2);
    assert!(!rows[0][0].continuation && rows[0][0].rows == 2);
    let xml = saved(&edit, "merged-rows");
    assert_eq!(xml.matches("restart").count(), 1, "{xml}");
}

/// A wide heading over three columns had two before one was added.
#[test]
fn a_heading_over_an_added_column_is_as_wide_as_before() {
    let heading = format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/><w:gridSpan w:val="3"/><w:tcPrChange w:id="1" {WHO}><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:gridSpan w:val="2"/></w:tcPr></w:tcPrChange></w:tcPr><w:p><w:r><w:t>heading</w:t></w:r></w:p></w:tc>"#
    );
    let body = table(
        grid(3, ""),
        &[
            row("", &[heading]),
            row(
                "",
                &[cell("a", ""), cell("b", &mark("cellIns", 2)), cell("c", "")],
            ),
        ],
    );
    let mut edit = open(&body);
    edit.decide_changes(None, false).unwrap();
    assert_eq!(texts(&edit), ["heading", "a|c"]);
    let xml = saved(&edit, "heading");
    assert_eq!(xml.matches("<w:gridCol ").count(), 2, "{xml}");
}

/// A bookmark that ends after the row that goes keeps both ends.
#[test]
fn marks_with_an_end_elsewhere_stay() {
    let start = r#"<w:bookmarkStart w:id="70" w:name="kept"/>"#;
    let pair = r#"<w:bookmarkStart w:id="71" w:name="lost"/><w:bookmarkEnd w:id="71"/>"#;
    let gone = cell("a2", "").replace("<w:p>", &format!("<w:p>{start}{pair}"));
    let stays = cell("a3", "").replace("</w:p>", r#"<w:bookmarkEnd w:id="70"/></w:p>"#);
    let body = table(
        grid(1, ""),
        &[
            row("", &[cell("a1", "")]),
            row(&mark("ins", 1), &[gone]),
            row("", &[stays]),
        ],
    );
    let mut edit = open(&body);
    edit.decide_changes(None, false).unwrap();
    assert_eq!(texts(&edit), ["a1", "a3"]);
    let xml = main_xml(&write_docx(edit.document()).unwrap());
    assert!(xml.contains(r#"w:name="kept""#), "{xml}");
    assert!(!xml.contains(r#"w:name="lost""#), "{xml}");
    assert!(xml.contains(r#"<w:bookmarkEnd w:id="70"/>"#), "{xml}");
}

/// A cell that was merged with others, or parted from them.
fn cell_merge(id: usize, now: &str, before: &str) -> String {
    let way = |name: &str, value: &str| match value {
        "" => String::new(),
        _ => format!(r#" w:{name}="{value}""#),
    };
    let (now, before) = (way("vMerge", now), way("vMergeOrig", before));
    format!(r#"<w:cellMerge w:id="{id}" {WHO}{now}{before}/>"#)
}
/// How many rows the first cell of the first row covers.
fn covered(edit: &EditSession) -> usize {
    let Some(Block::Table(rows)) = edit.document().blocks.first() else {
        panic!("a table")
    };
    assert_eq!(rows[1][0].continuation, rows[0][0].rows == 2);
    rows[0][0].rows
}

/// The change may be recorded in the lower cell alone. The one above it is then
/// where the merged cells begin.
#[test]
fn a_lower_cell_that_was_merged_alone_is_merged() {
    let below = cell("", &cell_merge(1, "cont", ""));
    let bare = "<w:tc><w:p><w:r><w:t>top</w:t></w:r></w:p></w:tc>".to_owned();
    let shaded = cell("top", r#"<w:vAlign w:val="center"/>"#);
    for (name, top) in [("bare", bare), ("shaded", shaded)] {
        let body = table(
            grid(2, ""),
            &[
                row("", &[top, cell("b1", "")]),
                row("", &[below.clone(), cell("b2", "")]),
            ],
        );
        let mut edit = open(&body);
        edit.decide_changes(Some(0), true).unwrap();
        assert_eq!(covered(&edit), 2, "{name}");
        let xml = saved(&edit, &format!("merge-alone-{name}"));
        assert_eq!(xml.matches("<w:vMerge ").count(), 2, "{name}: {xml}");
        assert!(!tracked(&xml), "{name}: {xml}");
        let mut edit = open(&body);
        edit.decide_changes(Some(0), false).unwrap();
        assert_eq!(covered(&edit), 1, "{name}");
        let xml = saved(&edit, &format!("merge-alone-{name}-rejected"));
        assert!(!xml.contains("vMerge"), "{name}: {xml}");
    }
    // A cell of another width above it is not one it can go on from.
    let wide = cell("wide", r#"<w:gridSpan w:val="2"/>"#);
    let body = table(
        grid(2, ""),
        &[row("", &[wide]), row("", &[below, cell("b2", "")])],
    );
    let mut edit = open(&body);
    edit.decide_changes(Some(0), true).unwrap();
    let xml = saved(&edit, "merge-alone-wide");
    assert!(!xml.contains("vMerge"), "{xml}");
}

/// The changes of two merged cells are decided from below.
#[test]
fn merged_cells_are_decided_one_by_one_from_below() {
    let pair = |ways: [[&str; 2]; 2]| {
        let [top, low] = ways;
        table(
            grid(2, ""),
            &[
                row(
                    "",
                    &[cell("top", &cell_merge(1, top[0], top[1])), cell("b1", "")],
                ),
                row(
                    "",
                    &[cell("low", &cell_merge(2, low[0], low[1])), cell("b2", "")],
                ),
            ],
        )
    };
    for (name, accept, body) in [
        ("merge", true, pair([["rest", ""], ["cont", ""]])),
        ("split", false, pair([["", "rest"], ["", "cont"]])),
        ("part", false, pair([["rest", "rest"], ["rest", "cont"]])),
    ] {
        let mut edit = open(&body);
        assert_eq!(kinds(&edit).len(), 2, "{name}");
        edit.decide_changes(Some(1), accept).unwrap();
        let xml = saved(&edit, &format!("{name}-low"));
        assert_eq!(xml.matches("<w:vMerge ").count(), 1, "{name}: {xml}");
        assert_eq!(xml.matches("<w:cellMerge ").count(), 1, "{name}: {xml}");
        edit.decide_changes(Some(0), accept).unwrap();
        assert_eq!(covered(&edit), 2, "{name}");
        let xml = saved(&edit, &format!("{name}-both"));
        assert!(!tracked(&xml), "{name}: {xml}");
        assert_eq!(xml.matches("restart").count(), 1, "{name}: {xml}");
        // The other way for the upper one parts them.
        let mut edit = open(&body);
        edit.decide_changes(Some(1), accept).unwrap();
        edit.decide_changes(Some(0), !accept).unwrap();
        saved(&edit, &format!("{name}-mixed"));
    }
}

/// A wide heading and the column that was added under it, one after the other.
#[test]
fn a_grid_gets_narrower_whichever_change_goes_first() {
    let heading = format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/><w:gridSpan w:val="3"/><w:tcPrChange w:id="1" {WHO}><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:gridSpan w:val="2"/></w:tcPr></w:tcPrChange></w:tcPr><w:p><w:r><w:t>heading</w:t></w:r></w:p></w:tc>"#
    );
    let body = table(
        grid(3, ""),
        &[
            row("", &[heading]),
            row(
                "",
                &[cell("a", ""), cell("b", &mark("cellIns", 2)), cell("c", "")],
            ),
        ],
    );
    for order in [[0, 0], [1, 0]] {
        let mut edit = open(&body);
        for (step, index) in order.into_iter().enumerate() {
            edit.decide_changes(Some(index), false).unwrap();
            let xml = saved(&edit, &format!("heading-{}-{step}", order[0]));
            let columns = xml.matches("<w:gridCol ").count();
            assert_eq!(columns, 3 - step, "{order:?} {step}: {xml}");
        }
        assert_eq!(texts(&edit), ["heading", "a|c"], "{order:?}");
        let xml = saved(&edit, "");
        assert!(!xml.contains("gridAfter"), "{order:?}: {xml}");
    }
}

#[test]
fn a_wider_row_that_goes_takes_its_columns_along() {
    let short = r#"<w:gridAfter w:val="1"/>"#;
    let body = table(
        grid(3, ""),
        &[
            row(short, &[cell("a1", ""), cell("b1", "")]),
            row(
                &mark("ins", 1),
                &[cell("a2", ""), cell("b2", ""), cell("c2", "")],
            ),
            row(short, &[cell("a3", ""), cell("b3", "")]),
        ],
    );
    let mut edit = open(&body);
    edit.decide_changes(None, false).unwrap();
    assert_eq!(texts(&edit), ["a1|b1", "a3|b3"]);
    let xml = saved(&edit, "wide-row");
    assert_eq!(xml.matches("<w:gridCol ").count(), 2, "{xml}");
    assert!(!xml.contains("gridAfter"), "{xml}");
    let mut edit = open(&body);
    edit.decide_changes(None, true).unwrap();
    let xml = saved(&edit, "wide-row-stays");
    assert_eq!(xml.matches("<w:gridCol ").count(), 3, "{xml}");
}

/// Rows and cells that were added or deleted without a change of their text,
/// in each view of the review.
#[test]
fn views_show_what_became_of_rows_and_cells() {
    let rows = table(
        grid(2, ""),
        &[
            row("", &[cell("a1", ""), cell("b1", "")]),
            row(&mark("ins", 1), &[cell("a2", ""), cell("b2", "")]),
            row(&mark("del", 2), &[cell("a3", ""), cell("b3", "")]),
        ],
    );
    let cells = table(
        grid(3, ""),
        &[row(
            "",
            &[
                cell("a", ""),
                cell("b", &mark("cellIns", 1)),
                cell("c", &mark("cellDel", 2)),
            ],
        )],
    );
    for (body, all, now, before) in [
        (
            rows,
            vec!["a1|b1", "a2|b2", "a3|b3"],
            vec!["a1|b1", "a2|b2"],
            vec!["a1|b1", "a3|b3"],
        ),
        (cells, vec!["a|b|c"], vec!["a|b|"], vec!["a||c"]),
    ] {
        let edit = open(&body);
        let doc = edit.document();
        for (view, seen) in [
            (View::All, &all),
            (View::Simple, &now),
            (View::Final, &now),
            (View::Original, &before),
        ] {
            let review = Review::new(doc, view);
            assert_eq!(lines(&review.document), *seen, "{view:?}");
            assert_eq!(review.entries.len(), 2, "{view:?}");
            assert_eq!(review.document.blocks.len(), doc.blocks.len());
            assert!(layout(&review.document).is_ok(), "{view:?}");
        }
        // Text that was added is underlined, and what was deleted is struck.
        let review = Review::new(doc, View::All);
        let Some(Block::Table(rows)) = review.document.blocks.first() else {
            panic!("a table")
        };
        for cell in rows.iter().flatten() {
            let run = &cell.paragraphs[0].runs[0];
            let look = (run.format.underline, run.format.strike);
            let wanted = match &*run.text {
                "a2" | "b2" | "b" => (true, false),
                "a3" | "b3" | "c" => (false, true),
                _ => (false, false),
            };
            assert_eq!(look, wanted, "{}", run.text);
        }
    }
}

#[test]
fn views_leave_out_whole_tables_and_rows_inside_a_cell() {
    let gone = table(grid(1, ""), &[row(&mark("del", 1), &[cell("old", "")])]);
    let edit = open(&gone);
    let review = Review::new(edit.document(), View::Final);
    assert!(lines(&review.document).is_empty());
    assert_eq!(
        review.document.blocks.len(),
        edit.document().blocks.len(),
        "the places of the blocks stay"
    );
    let pages = layout(&review.document).unwrap();
    assert_eq!(pages[0].text.trim(), "after");

    // The row that goes began a merged cell. The next one stands for itself.
    let inner = table(
        grid(1, ""),
        &[
            row(
                &mark("del", 1),
                &[cell("x", r#"<w:vMerge w:val="restart"/>"#)],
            ),
            row("", &[cell("y", "<w:vMerge/>")]),
        ],
    );
    let edit = open(&inner);
    let review = Review::new(edit.document(), View::Simple);
    let Some(Block::Table(rows)) = review.document.blocks.first() else {
        panic!("a table")
    };
    assert_eq!(rows.len(), 1);
    assert!(!rows[0][0].continuation && rows[0][0].rows == 1);

    let outer = table(
        grid(1, ""),
        &[format!("<w:tr><w:tc><w:tcPr/>{inner}<w:p/></w:tc></w:tr>")],
    );
    let edit = open(&outer);
    let review = Review::new(edit.document(), View::Final);
    let Some(Block::Table(rows)) = review.document.blocks.first() else {
        panic!("a table")
    };
    assert_eq!(rows[0][0].paragraphs.len(), 2);
    assert_eq!(rows[0][0].inner_place(0), Some((1, 1)));
    assert_eq!(lines(&review.document), ["y"]);
    let before = Review::new(edit.document(), View::Original);
    assert_eq!(lines(&before.document), ["xy"]);
}

/// The first row of merged cells goes. Those above it at the same place are
/// merged too, but are wider, so what is left does not go on from them.
#[test]
fn merged_cells_do_not_go_on_from_wider_ones() {
    let wide = |merge: &str| cell("wide", &format!(r#"<w:gridSpan w:val="2"/>{merge}"#));
    let begins = r#"<w:vMerge w:val="restart"/>"#;
    let goes_on = "<w:vMerge/>";
    for left in [1, 2] {
        let mut rows = vec![
            row("", &[wide(begins)]),
            row("", &[wide(goes_on)]),
            row(&mark("del", 1), &[cell("x", begins), cell("b", "")]),
        ];
        rows.extend((0..left).map(|_| row("", &[cell("y", goes_on), cell("c", "")])));
        let mut edit = open(&table(grid(2, ""), &rows));
        edit.decide_changes(None, true).unwrap();
        let xml = saved(&edit, &format!("narrow-under-wide-{left}"));
        // One cell alone is not merged, and two begin a merge of their own.
        let own = if left == 1 { 0 } else { 2 };
        assert_eq!(xml.matches("<w:vMerge").count(), 2 + own, "{xml}");
        assert_eq!(xml.matches("restart").count(), left, "{xml}");
    }
    // Both lost their first row, and what is left of them does not meet.
    let rows = [
        row(&mark("del", 1), &[cell("x", begins), cell("b", "")]),
        row("", &[cell("y", goes_on), cell("c", "")]),
        row(&mark("del", 2), &[wide(begins)]),
        row("", &[wide(goes_on)]),
    ];
    let mut edit = open(&table(grid(2, ""), &rows));
    edit.decide_changes(None, true).unwrap();
    let xml = saved(&edit, "narrow-over-wide");
    assert!(!xml.contains("vMerge"), "{xml}");
}

fn wide_grid(widths: &[usize], change: &str) -> String {
    let columns: String = widths
        .iter()
        .map(|w| format!(r#"<w:gridCol w:w="{w}"/>"#))
        .collect();
    format!("<w:tblGrid>{columns}{change}</w:tblGrid>")
}
fn wide_cell(text: &str, width: usize, props: &str) -> String {
    cell(text, props).replace(r#"w:w="2000""#, &format!(r#"w:w="{width}""#))
}
/// The widths of the columns of the first table.
fn column_widths(xml: &str) -> Vec<usize> {
    let tree = roxmltree::Document::parse(xml).unwrap();
    let grid = tree.descendants().find(|n| n.has_tag_name((W, "tblGrid")));
    let columns = grid.unwrap().children();
    columns
        .filter(|n| n.has_tag_name((W, "gridCol")))
        .map(|n| n.attribute((W, "w")).unwrap().parse().unwrap())
        .collect()
}

/// The middle one of three columns was added under a heading. Its width goes
/// with it, whichever change is decided first.
#[test]
fn the_column_that_goes_takes_its_own_width() {
    let heading = format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/><w:gridSpan w:val="3"/><w:tcPrChange w:id="1" {WHO}><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:gridSpan w:val="2"/></w:tcPr></w:tcPrChange></w:tcPr><w:p><w:r><w:t>heading</w:t></w:r></w:p></w:tc>"#
    );
    let body = table(
        wide_grid(&[1000, 2000, 3000], ""),
        &[
            row("", &[heading]),
            row(
                "",
                &[
                    wide_cell("a", 1000, ""),
                    wide_cell("b", 2000, &mark("cellIns", 2)),
                    wide_cell("c", 3000, ""),
                ],
            ),
        ],
    );
    for order in [[0, 0], [1, 0]] {
        let mut edit = open(&body);
        for index in order {
            edit.decide_changes(Some(index), false).unwrap();
        }
        let xml = saved(&edit, &format!("unequal-{}", order[0]));
        assert_eq!(column_widths(&xml), [1000, 3000], "{order:?}: {xml}");
        assert_eq!(texts(&edit), ["heading", "a|c"], "{order:?}");
    }
    let mut edit = open(&body);
    edit.decide_changes(None, false).unwrap();
    let xml = saved(&edit, "unequal-all");
    assert_eq!(column_widths(&xml), [1000, 3000], "{xml}");
}

/// The columns of before are put back while a cell that was added is still
/// there. It has a column of its own until it goes too.
#[test]
fn a_cell_still_to_be_decided_keeps_its_column() {
    let change = r#"<w:tblGridChange w:id="9"><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid></w:tblGridChange>"#;
    let body = table(
        wide_grid(&[1000, 2000, 3000], change),
        &[row(
            "",
            &[
                wide_cell("new", 1000, &mark("cellIns", 1)),
                wide_cell("a", 2000, ""),
                wide_cell("b", 3000, ""),
            ],
        )],
    );
    for order in [[0, 0], [1, 0]] {
        let mut edit = open(&body);
        assert_eq!(kinds(&edit), [Kind::Formatting, Kind::Insertion]);
        edit.decide_changes(Some(order[0]), false).unwrap();
        let xml = saved(&edit, &format!("restored-{}-first", order[0]));
        if order == [0, 0] {
            assert_eq!(column_widths(&xml), [1000, 2000, 3000], "{xml}");
        }
        edit.decide_changes(Some(order[1]), false).unwrap();
        let xml = saved(&edit, &format!("restored-{}-both", order[0]));
        assert_eq!(column_widths(&xml), [2000, 3000], "{order:?}: {xml}");
        assert_eq!(texts(&edit), ["a|b"], "{order:?}");
        assert!(!tracked(&xml), "{xml}");
    }
}

/// How many rows each cell in the first column covers.
fn covered_rows(doc: &Document) -> Vec<usize> {
    let table = doc.blocks.iter().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    let first = table.unwrap().iter().map(|row| &row[0]);
    first
        .map(|c| if c.continuation { 0 } else { c.rows })
        .collect()
}

/// Two groups of merged cells follow each other, and the second one loses the
/// row it began in. What is left of it does not go on from the first one.
#[test]
fn a_merge_that_lost_its_first_row_does_not_join_the_one_above() {
    let begins = r#"<w:vMerge w:val="restart"/>"#;
    let goes_on = "<w:vMerge/>";
    let kept = |text: &str, merge: &str| row("", &[cell(text, merge), cell("x", "")]);
    let gone = |tag: &str, merge: &str| {
        let first = changed("gone", tag, 21).replace("</w:tcPr>", &format!("{merge}</w:tcPr>"));
        row(&mark(tag, 20), &[first, changed("y", tag, 23)])
    };
    for (accept, tag, view) in [(true, "del", View::Final), (false, "ins", View::Original)] {
        for (name, rows, left) in [
            (
                "alone",
                vec![
                    kept("a", begins),
                    kept("b", goes_on),
                    gone(tag, begins),
                    kept("c", goes_on),
                ],
                vec![2, 0, 1],
            ),
            (
                "two",
                vec![
                    kept("a", begins),
                    kept("b", goes_on),
                    gone(tag, begins),
                    kept("c", goes_on),
                    kept("d", goes_on),
                ],
                vec![2, 0, 2, 0],
            ),
            (
                "more-gone",
                vec![
                    kept("a", begins),
                    gone(tag, begins),
                    gone(tag, goes_on),
                    kept("c", goes_on),
                    gone(tag, begins),
                    kept("d", goes_on),
                ],
                vec![1, 1, 1],
            ),
            // The row that goes is in the middle of a group.
            (
                "middle",
                vec![
                    kept("a", begins),
                    gone(tag, goes_on),
                    kept("b", goes_on),
                    kept("c", goes_on),
                ],
                vec![3, 0, 0],
            ),
        ] {
            let mut edit = open(&table(grid(2, ""), &rows));
            let shown = Review::new(edit.document(), view);
            assert_eq!(covered_rows(&shown.document), left, "{name} {view:?}");
            edit.decide_changes(None, accept).unwrap();
            let xml = saved(&edit, &format!("groups-{name}-{tag}"));
            let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
            assert_eq!(
                covered_rows(again.document()),
                left,
                "{name} {view:?}: {xml}"
            );
        }
    }
}

/// The columns of before are put back, and the cell that was added does not say
/// how wide it is. Its column keeps the width it had.
#[test]
fn a_column_without_a_width_in_its_cells_keeps_its_own() {
    let change = r#"<w:tblGridChange w:id="9"><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid></w:tblGridChange>"#;
    let new = cell("new", &mark("cellIns", 1)).replace(r#"<w:tcW w:w="2000" w:type="dxa"/>"#, "");
    assert!(!new.contains("tcW"));
    let body = table(
        wide_grid(&[1000, 2000, 3000], change),
        &[row(
            "",
            &[new, wide_cell("a", 2000, ""), wide_cell("b", 3000, "")],
        )],
    );
    let mut edit = open(&body);
    assert_eq!(kinds(&edit), [Kind::Formatting, Kind::Insertion]);
    edit.decide_changes(Some(0), false).unwrap();
    let xml = saved(&edit, "no-width-restored");
    assert_eq!(column_widths(&xml), [1000, 2000, 3000], "{xml}");
    edit.decide_changes(None, true).unwrap();
    let xml = saved(&edit, "no-width-kept");
    assert_eq!(column_widths(&xml), [1000, 2000, 3000], "{xml}");
    assert_eq!(texts(&edit), ["new|a|b"]);
    assert!(!tracked(&xml), "{xml}");
}
