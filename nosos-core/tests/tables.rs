// SPDX-License-Identifier: MPL-2.0
//! Adding, deleting and moving rows and columns, on the page and in the file:
//! what is seen after an edit is what the saved file says, cells merged across
//! rows and columns stay whole, and the rest of the file stays as it was.
use nosos_core::{
    edit::{DocPos, EditSession, UNEVEN},
    table::{cell_at, columns, whole_columns, whole_rows},
    write::write_docx,
    Block, Cell, Document,
};
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// A table style with a dark bold first row, a bold first column and bands.
const STYLES: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style><w:style w:type="table" w:styleId="Bands"><w:name w:val="Bands"/><w:basedOn w:val="TableNormal"/><w:tblPr><w:tblStyleRowBandSize w:val="1"/><w:tblBorders><w:top w:val="single" w:sz="12" w:space="0" w:color="224466"/><w:bottom w:val="single" w:sz="12" w:space="0" w:color="224466"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="AABBCC"/></w:tblBorders></w:tblPr><w:tblStylePr w:type="firstRow"><w:rPr><w:b/><w:color w:val="FFFFFF"/></w:rPr><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="224466"/></w:tcPr></w:tblStylePr><w:tblStylePr w:type="firstCol"><w:rPr><w:b/></w:rPr></w:tblStylePr><w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="DDEEFF"/></w:tcPr></w:tblStylePr></w:style>"#;

fn file(body: &str) -> Vec<u8> {
    let types = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{types}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{types}.styles+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/styles" Target="styles.xml"/></Relationships>"#
            ),
        ),
        (
            "word/styles.xml",
            format!(r#"<w:styles xmlns:w="{W}">{STYLES}</w:styles>"#),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}"><w:body>{body}<w:p/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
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
    format!("<w:tc><w:tcPr><w:tcW w:w=\"2000\" w:type=\"dxa\"/>{props}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
}
fn grid(columns: usize) -> String {
    format!(
        "<w:tblGrid>{}</w:tblGrid>",
        "<w:gridCol w:w=\"2000\"/>".repeat(columns)
    )
}
/// Three rows and three columns, a1 to c3, in the style with bands. The first
/// row is repeated on each page.
fn styled() -> String {
    let rows: String = (1..=3)
        .map(|r| {
            let cells: String = ["a", "b", "c"]
                .iter()
                .map(|c| cell(&format!("{c}{r}"), ""))
                .collect();
            let head = if r == 1 {
                "<w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>"
            } else {
                ""
            };
            format!("<w:tr>{head}{cells}</w:tr>")
        })
        .collect();
    format!("<w:tbl><w:tblPr><w:tblStyle w:val=\"Bands\"/><w:tblW w:w=\"6000\" w:type=\"dxa\"/><w:tblLook w:val=\"04A0\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"1\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"1\"/></w:tblPr>{}{rows}</w:tbl>", grid(3))
}
/// Cells merged across rows and columns, a row that starts further in, and a
/// content control around a row and one around a cell:
///
/// ```text
/// wide wide  tall
/// a2   b2    (tall)
/// a3   b3    c3
/// (  ) b4    c4
/// ```
fn merged(props: &str) -> String {
    let wide = "<w:gridSpan w:val=\"2\"/>";
    let row = |head: &str, cells: &[String]| format!("<w:tr>{head}{}</w:tr>", cells.concat());
    let rows = [
        row("", &[cell("wide", wide).replace("2000", "4000"), cell("tall", "<w:vMerge w:val=\"restart\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"FFEEAA\"/>")]),
        row("", &[
            format!("<w:sdt><w:sdtPr><w:tag w:val=\"box\"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>", cell("a2", "")),
            cell("b2", ""),
            cell("", "<w:vMerge/>"),
        ]),
        format!("<w:sdt><w:sdtPr><w:tag w:val=\"line\"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>", row("", &[cell("a3", ""), cell("b3", ""), cell("c3", "")])),
        row("<w:trPr><w:gridBefore w:val=\"1\"/><w:wBefore w:w=\"2000\" w:type=\"dxa\"/></w:trPr>", &[cell("b4", ""), cell("c4", "")]),
    ];
    format!("<w:tbl><w:tblPr>{props}<w:tblW w:w=\"0\" w:type=\"auto\"/><w:tblBorders><w:top w:val=\"double\" w:sz=\"4\" w:space=\"0\" w:color=\"880000\"/><w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"000000\"/><w:bottom w:val=\"double\" w:sz=\"4\" w:space=\"0\" w:color=\"880000\"/><w:right w:val=\"single\" w:sz=\"8\" w:space=\"0\" w:color=\"000000\"/><w:insideH w:val=\"dotted\" w:sz=\"4\" w:space=\"0\" w:color=\"000000\"/><w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"008800\"/></w:tblBorders></w:tblPr>{}{}</w:tbl>", grid(3), rows.concat())
}
fn open(body: &str) -> EditSession {
    EditSession::open(&file(body)).unwrap()
}
fn rows(doc: &Document) -> &Vec<Vec<Cell>> {
    let table = doc.blocks.iter().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    table.expect("a table")
}
fn text(cell: &Cell) -> String {
    let lines = cell.paragraphs.iter().map(|p| {
        let runs = p.runs.iter().map(|r| r.text.as_str());
        runs.collect::<String>()
    });
    lines.collect::<Vec<_>>().join("/")
}
/// The text of each row. A cell that goes on from the one above is `^`.
fn texts(doc: &Document) -> Vec<String> {
    let row = |row: &Vec<Cell>| {
        let cells = row.iter().map(|c| {
            let text = if c.continuation { "^".into() } else { text(c) };
            text + &"+".repeat(c.span - 1)
        });
        cells.collect::<Vec<_>>().join("|")
    };
    rows(doc).iter().map(row).collect()
}
/// All that is seen of the cells, and their widths.
fn look(doc: &Document) -> Vec<(String, [f32; 2])> {
    let mut out = vec![];
    for (i, row) in rows(doc).iter().enumerate() {
        for c in row {
            let p = &c.paragraphs[0];
            let bold = p.runs.first().map_or(p.format.bold, |r| r.format.bold);
            let color = p.runs.first().map_or(p.format.color, |r| r.format.color);
            let seen = format!(
                "{i}:{} {:?} span {} rows {} {} {} fill {:?} {:?} bold {bold} {color:?} align {} style {}",
                c.column,
                text(c),
                c.span,
                c.rows,
                c.continuation,
                c.continues,
                c.fill,
                c.sides,
                p.format.align,
                p.format.style_id,
            );
            out.push((seen, [c.width, c.table_width].map(|w| w.unwrap_or(-1.))))
        }
    }
    out
}
/// Save, see that the file says what is on the page, and keep it for the check
/// with the Open XML SDK in CI.
fn saved(edit: &EditSession, name: &str) -> (EditSession, String) {
    let bytes = write_docx(edit.document()).unwrap_or_else(|e| panic!("{name}: {e}"));
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES").filter(|_| !name.is_empty()) {
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::path::Path::new(&folder).join(format!("tables-{name}.docx"));
        std::fs::write(file, &bytes).unwrap();
    }
    let again = EditSession::open(&bytes).unwrap();
    let xml = main_xml(&bytes);
    let (here, there) = (look(edit.document()), look(again.document()));
    for (here, there) in here.iter().zip(&there) {
        assert_eq!(here.0, there.0, "{name}\n{xml}");
        // The file has twentieths of a point.
        let near = |i: usize| (here.1[i] - there.1[i]).abs() < 0.06;
        assert!(near(0) && near(1), "{name}: {here:?} {there:?}\n{xml}")
    }
    assert_eq!(here.len(), there.len(), "{name}");
    (again, xml)
}

#[test]
fn a_row_is_added_above_and_below() {
    let mut edit = open(&styled());
    assert_eq!(edit.insert_rows(0, 1, 2, true).unwrap(), 2);
    assert_eq!(edit.insert_rows(0, 0, 1, false).unwrap(), 0);
    let after = ["||", "a1|b1|c1", "a2|b2|c2", "||", "||", "a3|b3|c3"];
    assert_eq!(texts(edit.document()), after);
    // The bands go on, and the new first row is the dark bold one.
    let fills: Vec<_> = rows(edit.document()).iter().map(|r| r[1].fill).collect();
    let (dark, band) = (Some([0x22, 0x44, 0x66]), Some([0xDD, 0xEE, 0xFF]));
    assert_eq!(fills, [dark, band, None, band, None, band]);
    let bold = |r: usize| rows(edit.document())[r][1].paragraphs[0].format.bold;
    assert_eq!([bold(0), bold(1), bold(3)], [true, false, false]);
    let (_, xml) = saved(&edit, "rows");
    // The first rows are repeated on each page, and only those.
    assert_eq!(xml.matches("<w:tblHeader/>").count(), 2);
    // Each step is one undo.
    assert!(edit.undo());
    assert!(edit.undo());
    assert!(!edit.undo());
    assert_eq!(write_docx(edit.document()).unwrap(), file(&styled()));
    assert!(edit.redo() && edit.redo());
    assert_eq!(texts(edit.document()), after);
}

#[test]
fn a_row_under_the_first_one_looks_like_the_others() {
    let mut edit = open(&styled());
    edit.insert_rows(0, 0, 1, true).unwrap();
    edit.set_cell_text(0, 1, 1, "new").unwrap();
    let new = &rows(edit.document())[1][1].paragraphs[0];
    assert!(!new.format.bold && !new.runs[0].format.bold);
    assert_eq!(new.runs[0].format.color, None);
    let (_, xml) = saved(&edit, "under-the-first");
    assert_eq!(xml.matches("<w:tblHeader/>").count(), 1);
    assert_eq!(xml.matches("<w:cantSplit/>").count(), 2);
    // Nothing is said of the text that its place in the table says already.
    assert!(!xml.contains("<w:b/>") && !xml.contains("<w:b "), "{xml}");
}

#[test]
fn rows_above_the_repeated_ones_are_repeated_too() {
    // The rows from the first one on that are repeated.
    let heads = |xml: &str| {
        let rows: Vec<bool> = xml
            .split("<w:tr>")
            .skip(1)
            .map(|row| row.contains("<w:tblHeader/>"))
            .collect();
        let first = rows.iter().take_while(|head| **head).count();
        assert_eq!(first, rows.iter().filter(|head| **head).count(), "{xml}");
        first
    };
    let mut edit = open(&styled());
    edit.insert_rows(0, 0, 3, false).unwrap();
    assert_eq!(nosos_core::table::header_rows(rows(edit.document())), 4);
    assert_eq!(heads(&saved(&edit, "above-the-header").1), 4);
    // Under them a row is like any other.
    edit.insert_rows(0, 3, 2, true).unwrap();
    assert_eq!(heads(&saved(&edit, "around-the-header").1), 4);
    // Two of them, and one between.
    let two = styled().replacen(
        "<w:tr><w:tc>",
        "<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc>",
        1,
    );
    let mut edit = open(&two);
    edit.insert_rows(0, 0, 1, true).unwrap();
    assert_eq!(heads(&saved(&edit, "in-the-header").1), 3);
}

#[test]
fn a_mark_that_ends_elsewhere_stays_when_its_cell_goes() {
    let start = |id: u32| format!(r#"<w:bookmarkStart w:id="{id}" w:name="mark{id}"/>"#);
    let end = |id: u32| format!(r#"<w:bookmarkEnd w:id="{id}"/>"#);
    let mark = |text: &str, before: String, after: String| {
        let run = format!("<w:r><w:t>{text}</w:t></w:r>");
        (run.clone(), format!("{before}{run}{after}"))
    };
    let mut body = styled();
    for (from, to) in [
        // From the second row to the third, and in the second alone.
        mark("a2", start(1), String::new()),
        mark("a3", String::new(), end(1)),
        mark("b2", start(2), end(2)),
        // Ranges of comments and of what may be changed, to after the table.
        mark(
            "c2",
            format!(r#"{}<w:permStart w:id="7" w:edGrp="everyone"/>"#, start(3)),
            String::new(),
        ),
    ] {
        assert!(body.contains(&from));
        body = body.replace(&from, &to)
    }
    body += &format!(
        r#"<w:p><w:r><w:t>after</w:t></w:r>{}<w:permEnd w:id="7"/></w:p>"#,
        end(3)
    );
    let count = |xml: &str, text: &str| xml.matches(text).count();
    let mut edit = open(&body);
    edit.delete_rows(0, 1..2).unwrap();
    let (_, xml) = saved(&edit, "marks-of-a-row");
    for id in [1, 3] {
        assert_eq!(
            (count(&xml, &start(id)), count(&xml, &end(id))),
            (1, 1),
            "{xml}"
        );
    }
    assert_eq!(
        (count(&xml, &start(2)), count(&xml, &end(2))),
        (0, 0),
        "{xml}"
    );
    assert_eq!(
        (count(&xml, "<w:permStart "), count(&xml, "<w:permEnd ")),
        (1, 1)
    );
    // The whole table, with another one after it that stays as it is.
    let mut edit = open(&format!("{body}{}<w:p/>", styled()));
    edit.delete_table(0).unwrap();
    let (_, xml) = saved(&edit, "marks-of-a-table");
    assert_eq!(count(&xml, "<w:tbl>"), 1, "{xml}");
    for id in [1, 2] {
        assert_eq!(
            (count(&xml, &start(id)), count(&xml, &end(id))),
            (0, 0),
            "{xml}"
        );
    }
    assert_eq!(
        (count(&xml, &start(3)), count(&xml, &end(3))),
        (1, 1),
        "{xml}"
    );
    assert_eq!(
        (count(&xml, "<w:permStart "), count(&xml, "<w:permEnd ")),
        (1, 1)
    );
    // The same with columns, and nothing twice when they only move.
    let mut edit = open(&body);
    edit.delete_columns(0, 2..3).unwrap();
    edit.move_columns(0, 0..1, 2).unwrap();
    edit.move_rows(0, 1..2, 3).unwrap();
    let (_, xml) = saved(&edit, "marks-of-a-column");
    for id in [1, 2, 3] {
        assert_eq!(
            (count(&xml, &start(id)), count(&xml, &end(id))),
            (1, 1),
            "{xml}"
        );
    }
    assert_eq!(
        (count(&xml, "<w:permStart "), count(&xml, "<w:permEnd ")),
        (1, 1)
    );
}

#[test]
fn a_comment_goes_with_its_mark() {
    // It begins in the paragraph before, and ends in the second row.
    let start = r#"<w:commentRangeStart w:id="5"/>"#;
    let end = r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r>"#;
    let run = "<w:r><w:t>a2</w:t></w:r>";
    let table = styled().replace(run, &format!("{run}{end}"));
    let body = format!("<w:p>{start}<w:r><w:t>before</w:t></w:r></w:p>{table}");
    let mut edit = open(&body);
    edit.delete_rows(1, 1..2).unwrap();
    let (_, xml) = saved(&edit, "comment-of-a-row");
    assert!(!xml.contains("<w:comment"), "{xml}");
    assert!(xml.contains("<w:t>before</w:t>"));
    // With another row all of it stays.
    let mut edit = open(&body);
    edit.delete_rows(1, 2..3).unwrap();
    let (_, xml) = saved(&edit, "");
    assert!(xml.contains(start) && xml.contains(end), "{xml}");
}

#[test]
fn what_comes_where_a_comment_began_is_saved() {
    // The comment begins between two rows, or between two cells.
    let start = r#"<w:commentRangeStart w:id="5"/>"#;
    let end = r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r>"#;
    let file = |rows: String, columns: usize| {
        let table = format!("<w:tbl><w:tblPr/>{}{rows}</w:tbl><w:p/>", grid(columns));
        let run = "<w:r><w:t>2</w:t></w:r>";
        assert_eq!(table.matches(run).count(), 1);
        table.replace(run, &format!("{run}{end}"))
    };
    let row = |text: &str| format!("<w:tr>{}</w:tr>", cell(text, ""));
    let rows = file(
        [&row("1"), start, &row("2"), &row("3"), &row("4")].concat(),
        1,
    );
    let mut edit = open(&rows);
    edit.delete_rows(0, 1..2).unwrap();
    edit.move_rows(0, 2..3, 1).unwrap();
    assert_eq!(texts(edit.document()), ["1", "4", "3"]);
    let (again, xml) = saved(&edit, "a-row-where-a-comment-began");
    assert_eq!(texts(again.document()), ["1", "4", "3"]);
    assert!(!xml.contains("<w:comment"), "{xml}");

    let mut edit = open(&rows);
    edit.delete_rows(0, 1..2).unwrap();
    edit.insert_rows(0, 0, 1, true).unwrap();
    edit.edit_cells(0, &[(1, 0)], |cell| {
        cell.insert_text(DocPos::new(0, 0), "new", None, false)
            .map(|_| ())
    })
    .unwrap();
    let (again, xml) = saved(&edit, "a-new-row-where-a-comment-began");
    assert_eq!(texts(again.document()), ["1", "new", "3", "4"]);
    assert!(!xml.contains("<w:comment"), "{xml}");

    let [one, two, three, four] = ["1", "2", "3", "4"].map(|text| cell(text, ""));
    let row = format!("<w:tr>{one}{start}{two}{three}{four}</w:tr>");
    let mut edit = open(&file(row, 4));
    edit.delete_columns(0, 1..2).unwrap();
    edit.move_columns(0, 2..3, 1).unwrap();
    let (again, xml) = saved(&edit, "a-column-where-a-comment-began");
    assert_eq!(texts(again.document()), ["1|4|3"]);
    assert!(!xml.contains("<w:comment"), "{xml}");
}

#[test]
fn a_joined_paragraph_knows_of_what_is_not_shown() {
    let object = r#"<w:p><w:r><w:object/></w:r><w:r><w:t>b</w:t></w:r></w:p>"#;
    let mut edit = open(&format!("<w:p><w:r><w:t>a</w:t></w:r></w:p>{object}"));
    let undrawn = |edit: &EditSession| match &edit.document().blocks[0] {
        Block::Paragraph(p) => p.format.undrawn,
        _ => panic!(),
    };
    assert!(!undrawn(&edit));
    edit.merge_with_previous(1).unwrap();
    assert!(undrawn(&edit));
}

#[test]
fn a_control_around_a_row_moves_with_what_is_in_it() {
    let mark = r#"<w:bookmarkStart w:id="1" w:name="mark"/>"#;
    let end = r#"<w:bookmarkEnd w:id="1"/>"#;
    let rows = styled();
    let at = rows.rfind("<w:tr>").unwrap();
    let to = rows.rfind("</w:tbl>").unwrap();
    let body = format!(
        r#"{}<w:sdt><w:sdtPr><w:tag w:val="row"/></w:sdtPr><w:sdtContent>{mark}{}</w:sdtContent></w:sdt></w:tbl><w:p><w:r><w:t>after</w:t></w:r>{end}</w:p>"#,
        &rows[..at],
        &rows[at..to]
    );
    let mut edit = open(&body);
    edit.move_rows(0, 2..3, 1).unwrap();
    let (_, xml) = saved(&edit, "a-control-moves");
    for text in [mark, end, "<w:sdt>"] {
        assert_eq!(xml.matches(text).count(), 1, "{xml}");
    }
}

#[test]
fn text_that_only_moves_keeps_its_markup() {
    let body = styled().replace(
        "<w:p><w:r><w:t>a1",
        "<w:p><w:pPr><w:mirrorIndents/><w:jc w:val=\"center\"/></w:pPr><w:r><w:rPr><w:w w:val=\"90\"/></w:rPr><w:t>a1",
    );
    let mut edit = open(&body);
    edit.move_rows(0, 0..1, 3).unwrap();
    assert_eq!(texts(edit.document()), ["a2|b2|c2", "a3|b3|c3", "a1|b1|c1"]);
    let moved = &rows(edit.document())[2][1].paragraphs[0].runs[0];
    assert!(!moved.format.bold);
    let (_, xml) = saved(&edit, "moved-first");
    let whole = main_xml(&file(&body));
    let row = &whole[whole.find("<w:tr>").unwrap()..whole.find("</w:tr>").unwrap() + 7];
    assert!(xml.contains(row), "{xml}");
    // And back is as it was.
    edit.move_rows(0, 2..3, 0).unwrap();
    assert_eq!(write_docx(edit.document()).unwrap(), file(&body));
}

#[test]
fn a_column_is_added_and_the_table_stays_on_the_page() {
    let mut edit = open(&styled());
    assert_eq!(edit.insert_columns(0, 0, 1, false).unwrap(), 0);
    assert_eq!(edit.insert_columns(0, 3, 1, true).unwrap(), 4);
    assert_eq!(
        texts(edit.document()),
        ["|a1|b1|c1|", "|a2|b2|c2|", "|a3|b3|c3|"]
    );
    // The text has 468 points of the page, and five columns want 500.
    let all: f32 = rows(edit.document())[0]
        .iter()
        .filter_map(|c| c.width)
        .sum();
    assert!((all - 468.).abs() < 0.5, "{all}");
    let (_, xml) = saved(&edit, "columns");
    assert_eq!(xml.matches("<w:gridCol ").count(), 5);
    // The first column is the bold one now.
    let bold = |c: usize| {
        let p = &rows(edit.document())[1][c].paragraphs[0];
        p.runs.first().map_or(p.format.bold, |r| r.format.bold)
    };
    assert_eq!([bold(0), bold(1)], [true, false]);
}

#[test]
fn rows_and_columns_are_deleted() {
    let mut edit = open(&styled());
    assert!(edit.delete_rows(0, 1..2).unwrap());
    assert!(edit.delete_columns(0, 0..2).unwrap());
    assert_eq!(texts(edit.document()), ["c1", "c3"]);
    let (_, xml) = saved(&edit, "deleted");
    assert!(!xml.contains("a1") && !xml.contains("b2"));
    assert_eq!(xml.matches("<w:gridCol ").count(), 1);
    assert!(
        xml.contains("<w:tblW w:w=\"2000\" w:type=\"dxa\"/>"),
        "{xml}"
    );
    // The last row takes the table with it.
    assert!(!edit.delete_rows(0, 0..2).unwrap());
    let blocks = &edit.document().blocks;
    assert!(matches!(&blocks[..], [Block::Paragraph(_)]));
    assert!(!main_xml(&write_docx(edit.document()).unwrap()).contains("w:tbl"));
    assert!(edit.undo());
    assert_eq!(texts(edit.document()), ["c1", "c3"]);
}

#[test]
fn a_table_alone_leaves_a_paragraph() {
    let mut edit = EditSession::new_blank(true);
    let table = edit.insert_table(0, 2, 2).unwrap();
    edit.delete_table(table).unwrap();
    assert_eq!(edit.document().blocks.len(), 1);
    edit.insert_table(0, 1, 1).unwrap();
    let mut doc = edit.document().clone();
    doc.blocks.remove(0);
    let mut edit = EditSession::from_document(doc);
    assert!(!edit.delete_columns(0, 0..1).unwrap());
    assert!(matches!(
        &edit.document().blocks[..],
        [Block::Paragraph(p)] if p.format.bidi == Some(true)
    ));
}

#[test]
fn merged_cells_stay_whole_when_rows_come_and_go() {
    let mut edit = open(&merged(""));
    let start = ["wide+|tall", "a2|b2|^", "a3|b3|c3", "b4|c4"];
    assert_eq!(texts(edit.document()), start);
    // Between two rows a cell is merged across, it gets taller.
    edit.insert_rows(0, 0, 1, true).unwrap();
    let grown = ["wide+|tall", "+|^", "a2|b2|^", "a3|b3|c3", "b4|c4"];
    assert_eq!(texts(edit.document()), grown);
    assert_eq!(rows(edit.document())[0][1].rows, 3);
    saved(&edit, "merged-rows");
    // Without its first row it stands in the next, with its text and color.
    edit.delete_rows(0, 0..2).unwrap();
    assert_eq!(texts(edit.document()), ["a2|b2|tall", "a3|b3|c3", "b4|c4"]);
    let tall = &rows(edit.document())[0][2];
    assert_eq!((tall.rows, tall.fill), (1, Some([0xFF, 0xEE, 0xAA])));
    let (_, xml) = saved(&edit, "merged-first-row-gone");
    // Its content control is still around the cell beside it.
    assert!(xml.contains("<w:tag w:val=\"box\"/>") && xml.contains("<w:tag w:val=\"line\"/>"));
    // A control goes with the last row in it.
    edit.delete_rows(0, 1..2).unwrap();
    let (_, xml) = saved(&edit, "control-gone");
    assert!(!xml.contains("<w:tag w:val=\"line\"/>"));
    for _ in 0..3 {
        assert!(edit.undo())
    }
    assert_eq!(write_docx(edit.document()).unwrap(), file(&merged("")));
}

#[test]
fn merged_cells_stay_whole_when_columns_come_and_go() {
    let mut edit = open(&merged(""));
    // Inside a cell of two columns: that one gets wider.
    edit.insert_columns(0, 0, 1, true).unwrap();
    let wider = ["wide++|tall", "a2||b2|^", "a3||b3|c3", "b4|c4"];
    assert_eq!(texts(edit.document()), wider);
    assert_eq!(rows(edit.document())[3][0].column, 2);
    let (_, xml) = saved(&edit, "merged-columns");
    assert!(xml.contains("<w:gridSpan w:val=\"3\"/>"));
    assert!(xml.contains("<w:gridBefore w:val=\"2\"/>"), "{xml}");
    edit.delete_columns(0, 0..2).unwrap();
    let left = ["wide|tall", "b2|^", "b3|c3", "b4|c4"];
    assert_eq!(texts(edit.document()), left);
    let (_, xml) = saved(&edit, "merged-columns-gone");
    assert!(
        !xml.contains("gridSpan") && !xml.contains("gridBefore"),
        "{xml}"
    );
    // The column of the tall cell takes all of it.
    edit.delete_columns(0, 1..2).unwrap();
    let (_, xml) = saved(&edit, "tall-gone");
    assert!(!xml.contains("vMerge"));
}

#[test]
fn rows_that_belong_together_move_together() {
    let mut edit = open(&merged(""));
    // The second row alone would tear the tall cell.
    let rows_of = rows(edit.document());
    assert_eq!(whole_rows(rows_of, 1..2), 0..2);
    assert_eq!(whole_columns(rows_of, 1..2), 0..2);
    assert_eq!(edit.move_rows(0, 1..2, 3).unwrap(), 1..3);
    let moved = ["a3|b3|c3", "wide+|tall", "a2|b2|^", "b4|c4"];
    assert_eq!(texts(edit.document()), moved);
    let (_, xml) = saved(&edit, "merged-moved");
    assert!(xml.contains("<w:tag w:val=\"line\"/>"));
    // Not into the middle of them either, but past them.
    assert_eq!(edit.move_rows(0, 0..1, 2).unwrap(), 2..3);
    assert_eq!(
        texts(edit.document()),
        ["wide+|tall", "a2|b2|^", "a3|b3|c3", "b4|c4"]
    );
    assert_eq!(write_docx(edit.document()).unwrap(), file(&merged("")));
    // A row that starts further in keeps the columns where they are.
    assert_eq!(edit.move_columns(0, 2..3, 0), Err(UNEVEN));
    edit.delete_rows(0, 3..4).unwrap();
    assert_eq!(edit.move_columns(0, 2..3, 1).unwrap(), 0..1);
    assert_eq!(
        texts(edit.document()),
        ["tall|wide+", "^|a2|b2", "c3|a3|b3"]
    );
    saved(&edit, "merged-columns-moved");
}

#[test]
fn an_arabic_table_keeps_its_sides() {
    let mut edit = open(&merged("<w:bidiVisual/>"));
    assert!(rows(edit.document())[0][0].mirrored);
    edit.insert_columns(0, 2, 1, true).unwrap();
    edit.insert_rows(0, 2, 1, true).unwrap();
    edit.delete_columns(0, 0..1).unwrap();
    assert!(rows(edit.document()).iter().flatten().all(|c| c.mirrored));
    saved(&edit, "arabic");
}

#[test]
fn a_new_row_goes_on_with_the_numbers() {
    let mut edit = EditSession::new_blank(false);
    let table = edit.insert_table(0, 2, 2).unwrap();
    for row in 0..2 {
        edit.edit_cell(table, (row, 0), |cell| cell.set_list(0, 0, "decimal"))
            .unwrap();
    }
    let first = |edit: &EditSession| -> Vec<String> {
        let rows = rows(edit.document());
        rows.iter().map(|r| text(&r[0])).collect()
    };
    // The lists of two cells may be one or two: a new row goes on with the one
    // it is under.
    let before = first(&edit);
    edit.insert_rows(table, 1, 1, true).unwrap();
    let after = first(&edit);
    assert_eq!(after.len(), 3);
    assert_eq!(after[..2], before[..]);
    assert!(!after[2].is_empty() && after[2] != after[1], "{after:?}");
}

#[test]
fn cells_are_emptied_and_text_beside_them_stays() {
    let mut edit = open(&styled());
    edit.clear_cells(0, &[(1, 0), (1, 1), (2, 1)]).unwrap();
    assert_eq!(texts(edit.document()), ["a1|b1|c1", "||c2", "a3||c3"]);
    saved(&edit, "cleared");
    assert!(edit.undo());
    assert!(!edit.undo());
    // Nothing to take out is nothing to undo.
    edit.insert_rows(0, 0, 1, true).unwrap();
    edit.clear_cells(0, &[(1, 0), (1, 1)]).unwrap();
    assert!(edit.undo());
    assert!(!edit.undo());
}

#[test]
fn too_many_are_refused_and_change_nothing() {
    let mut edit = open(&styled());
    assert!(edit.insert_columns(0, 0, 61, true).is_err());
    assert!(edit.insert_columns(0, 3, 1, true).is_err());
    assert!(edit.insert_rows(0, 0, 501, true).is_err());
    assert!(edit.insert_rows(0, 3, 1, true).is_err());
    assert!(edit.insert_rows(1, 0, 1, true).is_err());
    assert!(edit.delete_rows(0, 2..4).is_err());
    assert!(edit.delete_columns(0, 1..1).is_err());
    assert!(!edit.undo());
    assert_eq!(edit.insert_columns(0, 2, 60, true).unwrap(), 3);
    assert_eq!(columns(rows(edit.document())), 63);
    saved(&edit, "widest");
}

/// Many edits one after the other, on tables of all kinds. The file says what
/// is on the page after each, and undoing all of them gives the first file.
#[test]
fn any_order_of_edits_can_be_saved_and_undone() {
    let bodies = [
        styled(),
        merged(""),
        merged("<w:bidiVisual/>"),
        merged("<w:tblStyle w:val=\"Bands\"/>"),
    ];
    let mut seed = 7u32;
    let mut pick = move |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as usize % n.max(1)
    };
    for (kind, body) in bodies.iter().enumerate() {
        for _ in 0..25 {
            let mut edit = open(body);
            let mut done = vec![];
            for _ in 0..8 {
                let now = rows(edit.document());
                let (high, wide) = (now.len(), columns(now));
                let (r, c) = (pick(high), pick(wide));
                let what = pick(8);
                done.push((what, r, c));
                let result = match what {
                    0 | 1 => edit.insert_rows(0, r, 1 + c % 2, what == 1).err(),
                    2 | 3 => edit.insert_columns(0, c, 1 + r % 2, what == 3).err(),
                    4 if high > 1 => edit.delete_rows(0, r..r + 1).err(),
                    5 if wide > 1 => edit.delete_columns(0, c..c + 1).err(),
                    6 => edit.move_rows(0, r..r + 1, pick(high + 1)).err(),
                    7 => edit.move_columns(0, c..c + 1, pick(wide + 1)).err(),
                    _ => {
                        let row = &rows(edit.document())[r];
                        let at = cell_at(row, c).filter(|at| !row[*at].continuation);
                        at.and_then(|at| edit.set_cell_text(0, r, at, "typed").err())
                    }
                };
                assert!(
                    result.is_none_or(|e| e == UNEVEN),
                    "{kind} {done:?} {result:?}"
                );
                let doc = edit.document();
                let Some(Block::Table(all)) = doc.blocks.first() else {
                    break;
                };
                assert!(all.iter().all(|row| !row.is_empty()), "{kind} {done:?}");
                saved(&edit, "");
            }
            while edit.undo() {}
            assert_eq!(
                write_docx(edit.document()).unwrap(),
                file(body),
                "{kind} {done:?}"
            );
        }
    }
}

#[test]
fn a_new_table_is_edited_and_saved_too() {
    for rtl in [false, true] {
        let mut edit = EditSession::new_blank(rtl);
        edit.insert_text(DocPos::new(0, 0), "x", None, false)
            .unwrap();
        let table = edit.insert_table(0, 3, 2).unwrap();
        edit.set_cell_text(table, 0, 0, "a").unwrap();
        edit.insert_rows(table, 0, 1, false).unwrap();
        edit.insert_columns(table, 1, 1, true).unwrap();
        edit.move_rows(table, 1..2, 4).unwrap();
        assert_eq!(texts(edit.document()), ["||", "||", "||", "a||"]);
        let name = if rtl { "new-arabic" } else { "new" };
        let bytes = write_docx(edit.document()).unwrap();
        let again = EditSession::open(&bytes).unwrap();
        assert_eq!(texts(again.document()), texts(edit.document()));
        // The file that was made is edited as any other.
        let mut again = again;
        again.delete_columns(table, 0..1).unwrap();
        again.insert_rows(table, 3, 1, true).unwrap();
        saved(&again, name);
    }
}

#[test]
fn gallery_is_a_word_style_and_the_first_column_follows_reading_order() {
    use nosos_core::table::{Gallery, Palette, TableFormat::*};
    let mut edit = open(&styled());
    let gallery = Gallery {
        palette: Palette::Sage,
        first: true,
        total: true,
        ..Gallery::default()
    };
    edit.format_table(0, 0..1, 0..1, Style(gallery)).unwrap();
    edit.format_table(0, 0..1, 0..1, Direction(true)).unwrap();
    let bytes = write_docx(edit.document()).unwrap();
    let main = main_xml(&bytes);
    assert!(main.contains(r#"<w:tblStyle w:val="NososSage"/>"#));
    assert!(!main.contains("<w:shd"));
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut styles = String::new();
    archive
        .by_name("word/styles.xml")
        .unwrap()
        .read_to_string(&mut styles)
        .unwrap();
    assert!(styles.contains(r#"w:type="table" w:customStyle="1" w:styleId="NososSage""#));
    for region in ["firstRow", "lastRow", "firstCol", "band1Horz"] {
        assert!(styles.contains(&format!(r#"<w:tblStylePr w:type="{region}">"#)));
    }
    let reopened = EditSession::open(&bytes).unwrap();
    let cells = rows(reopened.document());
    assert!(cells[1][0].mirrored);
    assert_eq!(cells[1][0].origin.gallery, Some(gallery));
    assert_eq!(cells[1][0].fill, Some([191, 231, 211]));
    assert_eq!(cells[1][1].fill, Some([231, 245, 236]));
    assert_eq!(cells[0][1].fill, Some([140, 209, 177]));
    assert_eq!(cells[2][1].fill, Some([172, 225, 199]));
}

#[test]
fn shared_lines_and_turned_cells_round_trip_and_undo() {
    use nosos_core::{
        table::{TableFormat::*, Turn, Vertical},
        write::write_odt,
        Border, BorderStyle,
    };
    let mut edit = open(&styled());
    let line = Border {
        style: BorderStyle::Dashed,
        color: [12, 34, 56],
        width: 1.,
        space: 0.,
    };
    let right = [false, true, false, false];
    for change in [
        Lines(right, Some(line)),
        Shade(Some([201, 202, 203])),
        Align(Vertical::Bottom, "center"),
        Rotate(Turn::Up),
    ] {
        edit.format_table(0, 1..2, 0..1, change).unwrap();
    }
    edit.format_table(0, 1..2, 0..1, Lines(right, None))
        .unwrap();
    assert_eq!(rows(edit.document())[1][1].sides[3], None);
    assert!(edit.undo());
    for bytes in [
        write_docx(edit.document()).unwrap(),
        write_odt(edit.document()).unwrap(),
    ] {
        let doc = nosos_core::parse(&bytes).unwrap();
        let row = &rows(&doc)[1];
        assert_eq!(row[0].origin.vertical, Vertical::Bottom);
        assert_eq!(row[0].origin.turn, Turn::Up);
        assert_eq!(row[0].sides[1], Some(line));
        assert_eq!(row[1].sides[3], Some(line));
        assert_eq!(row[0].fill, Some([201, 202, 203]));
        assert_eq!(row[0].paragraphs[0].format.align.as_ref(), "center");
    }
}

#[test]
fn nested_cells_keep_their_geometry_text_and_direction() {
    use nosos_core::{layout_for_editing, write::write_odt, Item};
    for rtl in [false, true] {
        let bidi = |on: bool| if on { "<w:bidiVisual/>" } else { "" };
        let first = cell(
            "أول",
            r#"<w:tcBorders><w:top w:val="single" w:sz="16" w:color="227744"/></w:tcBorders>"#,
        )
        .replace("2000", "1000");
        let grid_inner = format!(
            r#"<w:tbl><w:tblPr>{}<w:tblW w:w="3000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{first}{}</w:tr></w:tbl>"#,
            bidi(rtl),
            cell("two", "")
        );
        let body = format!(
            r#"<w:tbl><w:tblPr>{}</w:tblPr>{}<w:tr><w:tc><w:p><w:r><w:t>before</w:t></w:r></w:p>{grid_inner}<w:p><w:r><w:t>after</w:t></w:r></w:p></w:tc>{}</w:tr></w:tbl>"#,
            bidi(!rtl),
            grid(2),
            cell("outside", "")
        );
        let mut edit = open(&body);
        let (pages, lines) = layout_for_editing(edit.document()).unwrap();
        let area = |col, para| {
            lines
                .iter()
                .filter_map(|l| l.cell)
                .find(|(r, c, p, _)| (*r, *c, *p) == (0, col, para))
                .unwrap()
                .3
        };
        let a = area(0, 1);
        let b = area(0, 2);
        assert_eq!(a.x > b.x, rtl);
        assert_eq!(area(0, 0).x > area(1, 0).x, !rtl);
        assert!((a.w - 50.).abs() < 0.1 && (b.w - 100.).abs() < 0.1);
        assert_eq!(a.y, b.y);
        assert!(area(0, 0).y < a.y && area(0, 3).y > b.y);
        assert!(pages[0]
            .items
            .iter()
            .any(|i| matches!(i,Item::Path{stroke:Some(line),..} if (line.width-2.).abs()<0.01)));
        let block = lines.iter().find(|l| l.cell.is_some()).unwrap().block;
        edit.replace_cell_text((block, Some((0, 0, 0))), 0..6, "changed", None)
            .unwrap();
        let saved = write_docx(edit.document()).unwrap();
        assert!(main_xml(&saved).contains(&grid_inner));
        edit.replace_cell_text((block, Some((0, 0, 2))), 0..3, "edited", None)
            .unwrap();
        for bytes in [
            write_docx(edit.document()).unwrap(),
            write_odt(edit.document()).unwrap(),
        ] {
            let reopened = EditSession::open(&bytes).unwrap();
            let outer = &rows(reopened.document())[0][0];
            assert_eq!(outer.inner_place(1), Some((1, 1)));
            assert_eq!(outer.inner_place(2), Some((1, 2)));
            assert_eq!(outer.inner_place(3), None);
            assert!(text(outer).contains("edited"));
            assert_eq!(outer.mirrored, !rtl);
            let (pages, lines) = layout_for_editing(reopened.document()).unwrap();
            assert!(pages[0].items.iter().any(
                |i| matches!(i,Item::Path{stroke:Some(line),..} if (line.width-2.).abs()<0.01)
            ));
            let x = |n| {
                lines
                    .iter()
                    .filter_map(|l| l.cell)
                    .find(|(_, c, p, _)| *c == 0 && *p == n)
                    .unwrap()
                    .3
                    .x
            };
            assert_eq!(x(1) > x(2), rtl);
        }
    }
}

#[test]
fn wrapped_inner_rows_continue_across_pages_without_losing_the_outer_address() {
    let long = cell(&"word ".repeat(1500), "");
    let body=format!("<w:tbl>{}<w:tr><w:tc><w:tbl>{}<w:tr>{long}{}</w:tr></w:tbl><w:p><w:r><w:t>after</w:t></w:r></w:p></w:tc></w:tr></w:tbl>", grid(1),grid(2),cell("short",""));
    let edit = open(&body);
    let (pages, lines) = nosos_core::layout_for_editing(edit.document()).unwrap();
    assert!(pages.len() > 1);
    let in_cell = |p| {
        lines
            .iter()
            .filter(move |l| l.cell.is_some_and(|(r, c, i, _)| (r, c, i) == (0, 0, p)))
    };
    assert_eq!(in_cell(0).next().unwrap().page, 0);
    assert!(in_cell(0).next_back().unwrap().page > 0);
    assert_eq!(in_cell(1).count(), 1);
    assert!(in_cell(2).next().unwrap().page >= in_cell(0).next_back().unwrap().page);
}

#[test]
fn formatting_the_outer_table_preserves_inner_cell_formatting() {
    use nosos_core::{
        layout_for_editing,
        table::{Gallery, TableFormat::*, Turn, Vertical},
        write::write_odt,
        Item,
    };
    let inner = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:type="dxa" w:w="1700"/></w:tblPr>{}<w:tr>{}</w:tr></w:tbl>"#,
        grid(1),
        cell(
            "child",
            r#"<w:shd w:fill="B0DDEE"/><w:textDirection w:val="tbRl"/><w:vAlign w:val="bottom"/>"#
        )
    );
    let body = format!(
        "<w:tbl>{}<w:tr><w:tc>{inner}<w:p/></w:tc></w:tr></w:tbl>",
        grid(1)
    );
    let mut edit = open(&body);
    for change in [
        Style(Gallery::default()),
        Direction(true),
        Align(Vertical::Center, "center"),
    ] {
        edit.format_table(0, 0..1, 0..1, change).unwrap();
    }
    let word = write_docx(edit.document()).unwrap();
    assert!(main_xml(&word).contains(&inner));
    for bytes in [word, write_odt(edit.document()).unwrap()] {
        let doc = nosos_core::parse(&bytes).unwrap();
        let outer = &rows(&doc)[0][0];
        assert!(outer.mirrored);
        assert_eq!(outer.origin.vertical, Vertical::Center);
        assert_eq!(outer.inner_place(0), Some((1, 1)));
        let (pages, _) = layout_for_editing(&doc).unwrap();
        assert!(pages[0].items.iter().any(|item| matches!(
            item,
            Item::Glyphs {
                turn: Turn::Down,
                ..
            }
        )));
        assert!(pages[0]
            .items
            .iter()
            .any(|item| matches!(item, Item::Rect(_, [176, 221, 238]))));
    }
}

#[test]
fn rectangle_and_subdivision_survive_word_and_history() {
    use nosos_core::table::Sizing::*;
    let mut e = open(&styled());
    e.merge_cells(0, 0..2, 0..2).unwrap();
    assert_eq!(texts(e.document())[0], "a1/b1/a2/b2+|c1");
    assert!(e.undo());
    assert_eq!(texts(e.document())[0], "a1|b1|c1");
    assert!(e.redo());
    let bytes = write_docx(e.document()).unwrap();
    let mut e = EditSession::open(&bytes).unwrap();
    assert_eq!(rows(e.document())[0][0].rows, 2);
    assert_eq!(text(&rows(e.document())[0][0]), "a1/b1/a2/b2");
    e.split_cell(0, 0, 0, 2, 2).unwrap();
    assert!(!rows(e.document())[1][0].continuation);
    e.split_cell(0, 2, 1, 2, 3).unwrap();
    let r = rows(e.document());
    assert_eq!(columns(r), 5);
    assert_eq!(r[0][1].span, 3);
    assert!(r[3][0].continuation);
    for action in [
        Content,
        Page,
        Columns,
        Rows,
        Width(55.),
        Height(32., true),
        Keep(true),
        TableMargin(6.),
        CellMargin(2.),
    ] {
        e.size_cells(0, 2..3, 1..2, action).unwrap();
    }
    let bytes = write_docx(e.document()).unwrap();
    assert_eq!(main_xml(&bytes).matches("<w:gridCol ").count(), 5);
    let e = EditSession::open(&bytes).unwrap();
    let r = rows(e.document());
    assert_eq!(r[2][1].width, Some(55.));
    assert_eq!(r[2][1].row_height, Some((32., true)));
    assert!(r[2][1].origin.keep);
    assert_eq!(r[2][1].cell_margins, Some([2.; 4]));
    assert_eq!(r[0][0].cell_margins, Some([6.; 4]));
}

#[test]
fn fitting_preserves_ratios_and_distributing_equalizes_the_selection() {
    use nosos_core::table::Sizing::*;
    let mut e = open(&styled());
    e.size_cells(0, 0..1, 0..1, Width(200.)).unwrap();
    e.size_cells(0, 0..1, 0..1, Page).unwrap();
    let r = rows(e.document());
    assert!((r[0][0].width.unwrap() - 234.).abs() < 1e-3);
    assert!((r[0][0].table_width.unwrap() - 468.).abs() < 1e-3);
    e.size_cells(0, 0..1, 0..3, Columns).unwrap();
    assert!(rows(e.document())[0]
        .iter()
        .all(|c| (c.width.unwrap() - 156.).abs() < 1e-3));
    e.size_cells(0, 0..1, 0..1, Content).unwrap();
    assert!(rows(e.document())[0][0].table_width.unwrap() < 468.);
    e.size_cells(0, 0..1, 0..1, Height(35., false)).unwrap();
    e.size_cells(0, 0..2, 0..1, Rows).unwrap();
    assert_eq!(rows(e.document())[1][0].row_height, Some((35., true)));
}

#[test]
fn odt_covered_cells_recover_the_rectangular_span() {
    use nosos_core::table::Sizing::*;
    let mut e = open(&styled());
    e.merge_cells(0, 0..2, 0..2).unwrap();
    e.size_cells(0, 0..1, 0..2, Height(42., false)).unwrap();
    e.size_cells(0, 0..1, 0..2, CellMargin(3.)).unwrap();
    let bytes = nosos_core::write::write_odt(e.document()).unwrap();
    let doc = nosos_core::parse(&bytes).unwrap();
    let r = rows(&doc);
    assert_eq!((r[0][0].rows, r[1][0].span), (2, 2));
    assert_eq!(r[0][0].row_height, Some((42., false)));
    assert_eq!(r[0][0].cell_margins, Some([3.; 4]));
    assert!(r[0][0].origin.keep);
}

#[test]
fn repeated_rows_are_paint_only_and_keep_their_grid() {
    use nosos_core::{layout_for_editing, Item};
    let mark = "<w:trPr><w:tblHeader/></w:trPr>";
    let rtl = merged("<w:bidiVisual/>").replace("wide", "عنوان").replacen(
        "<w:tr>",
        &format!("<w:tr>{mark}"),
        1,
    );
    for (source, count) in [
        (styled(), 1),
        (
            styled().replacen("<w:tr><w:tc>", &format!("<w:tr>{mark}<w:tc>"), 1),
            2,
        ),
        (rtl, 2),
    ] {
        let body = format!("<w:tr>{}</w:tr>", cell("body", "").repeat(3)).repeat(160);
        let edit = open(&source.replace("</w:tbl>", &format!("{body}</w:tbl>")));
        let (pages, lines) = layout_for_editing(edit.document()).unwrap();
        assert!(pages.len() >= 3);
        let first = &pages[0];
        for page in &pages[1..] {
            let bounds = page.repeated_header().unwrap();
            let items = &page.items[page.repeated_items()];
            assert!(items.iter().any(|i| matches!(i, Item::Rect(..))));
            assert!(items.iter().any(|i| matches!(
                i,
                Item::Path {
                    stroke: Some(_),
                    ..
                }
            )));
            assert!(items.iter().any(|i| matches!(i, Item::Glyphs { .. })));
            assert!(first.items.starts_with(items));
            assert!(page
                .lines
                .iter()
                .all(|l| l.bounds.y >= bounds.y + bounds.h - 0.01));
        }
        assert!(lines
            .iter()
            .filter(|l| l.page > 0)
            .all(|l| l.cell.is_none_or(|c| c.0 >= count)));
        assert_eq!(
            pages
                .iter()
                .map(|p| p.text.matches("body").count())
                .sum::<usize>(),
            480
        );
    }
}

#[test]
fn oversized_and_nonleading_headers_do_not_repeat() {
    for prefix in [0, 80] {
        let mut xml = String::from("<w:tbl>");
        xml += &grid(1);
        for i in 0..150 {
            let mark = if i < prefix || i == 100 {
                "<w:trPr><w:tblHeader/></w:trPr>"
            } else {
                ""
            };
            xml += &format!("<w:tr>{mark}{}</w:tr>", cell("content", ""));
        }
        xml += "</w:tbl>";
        let edit = open(&xml);
        let (pages, _) = nosos_core::layout_for_editing(edit.document()).unwrap();
        assert!((2..150).contains(&pages.len()));
        assert!(pages.iter().all(|p| p.repeated_header().is_none()));
        assert_eq!(
            pages
                .iter()
                .map(|p| p.text.matches("content").count())
                .sum::<usize>(),
            150
        );
    }
}

#[test]
fn changing_the_header_prefix_preserves_other_row_properties() {
    let mut edit = open(&styled());
    edit.toggle_table_header(0, 1..2).unwrap();
    let (mut again, xml) = saved(&edit, "repeat");
    assert_eq!(xml.matches("<w:tblHeader/>").count(), 2);
    again.toggle_table_header(0, 0..1).unwrap();
    let (_, xml) = saved(&again, "unrepeat");
    assert!(!xml.contains("tblHeader"));
    assert!(xml.contains("<w:cantSplit/>"));
    let mut inserted = open(&styled());
    inserted.insert_rows(0, 0, 1, false).unwrap();
    inserted.toggle_table_header(0, 0..1).unwrap();
    assert!(!saved(&inserted, "unrepeat-inserted")
        .1
        .contains("tblHeader"));
}

#[test]
fn a_split_body_row_gets_a_header_on_each_fragment() {
    let source = format!(
        "<w:tbl>{}<w:tr><w:trPr><w:tblHeader/></w:trPr>{}</w:tr><w:tr>{}</w:tr></w:tbl>",
        grid(1),
        cell("title", ""),
        cell(&"word ".repeat(2000), "")
    );
    let edit = open(&source);
    let (pages, lines) = nosos_core::layout_for_editing(edit.document()).unwrap();
    assert!(pages.len() >= 3);
    assert!(pages[1..].iter().all(|p| p.repeated_header().is_some()));
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.cell.is_some_and(|c| c.0 == 0))
            .count(),
        1
    );
    assert_eq!(
        pages
            .iter()
            .map(|p| p.text.matches("word").count())
            .sum::<usize>(),
        2000
    );
}

#[test]
fn a_header_that_fits_alone_leaves_the_next_page_for_the_body() {
    let mut doc = open(&styled()).document().clone();
    let height = doc.section.height - doc.section.margins[0] - doc.section.margins[2];
    let Block::Table(rows) = &mut doc.blocks[0] else {
        panic!()
    };
    for c in &mut rows[0] {
        c.row_height = Some((height - 1., true));
    }
    let (pages, _) = nosos_core::layout_for_editing(&doc).unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages[1].repeated_header().is_none());
    assert!(pages[1].text.contains("a2") && pages[1].text.contains("c3"));
}

#[test]
fn inserting_next_to_a_table_keeps_two_tables_in_word_in_one_step() {
    for before in [false, true] {
        let mut edit = open(&format!("<w:p/>{}", styled()));
        let count = edit.document().blocks.len();
        let at = edit.insert_table(usize::from(!before), 1, 1).unwrap();
        assert_eq!(at, if before { 1 } else { 3 });
        assert_eq!(edit.table(at).unwrap().len(), 1);
        assert!(edit.undo());
        assert_eq!(edit.document().blocks.len(), count);
        assert_eq!(edit.table(1).unwrap().len(), 3);
        assert!(edit.redo());
        let bytes = write_docx(edit.document()).unwrap();
        let xml = main_xml(&bytes);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        let body = parsed
            .descendants()
            .find(|n| n.has_tag_name("body"))
            .unwrap();
        let tags: Vec<_> = body
            .children()
            .filter(|n| n.is_element())
            .map(|n| n.tag_name().name())
            .collect();
        assert_eq!(&tags[1..4], &["tbl", "p", "tbl"], "{xml}");
        let again = EditSession::open(&bytes).unwrap();
        assert_eq!(again.table(at).unwrap().len(), 1);
        assert_eq!(again.table(4 - at).unwrap().len(), 3);
        assert_eq!(again.paragraph_text(2).as_deref(), Some(""));
    }
}

#[test]
fn resizing_and_splitting_repeated_rows_preserves_header_and_pagination_flags() {
    use nosos_core::table::{header_rows, Sizing};
    let mut edit = open(&styled());
    edit.toggle_table_header(0, 1..2).unwrap();
    edit.size_cells(0, 1..2, 0..1, Sizing::Height(37., true))
        .unwrap();
    edit.size_cells(0, 1..2, 0..1, Sizing::Keep(true)).unwrap();
    edit.split_cell(0, 1, 0, 2, 2).unwrap();
    let bytes = write_docx(edit.document()).unwrap();
    let mut again = EditSession::open(&bytes).unwrap();
    assert_eq!(header_rows(rows(again.document())), 3);
    for row in &rows(again.document())[1..3] {
        assert!(row[0].header_row && row[0].origin.keep);
        assert_eq!(row[0].row_height, Some((37., true)));
    }
    again.toggle_table_header(0, 1..2).unwrap();
    again
        .size_cells(0, 1..3, 0..1, Sizing::Height(28., false))
        .unwrap();
    let bytes = write_docx(again.document()).unwrap();
    let restored = EditSession::open(&bytes).unwrap();
    let table = rows(restored.document());
    assert_eq!(header_rows(table), 1);
    for row in &table[1..3] {
        assert!(!row[0].header_row && row[0].origin.keep);
        assert_eq!(row[0].row_height, Some((28., false)));
    }
}

#[test]
fn changing_look_keeps_imported_style_and_history() {
    use nosos_core::table::TableFormat::Options;
    let body = styled();
    let mut edit = open(&body);
    let mut options = rows(edit.document())[0][0].origin.options();
    assert!(options.header && options.first && options.bands);
    options.header = false;
    options.last = true;
    options.vertical_bands = true;
    edit.format_table(0, 0..1, 0..1, Options(options)).unwrap();
    let (again, xml) = saved(&edit, "imported-look");
    assert!(xml.contains(r#"<w:tblStyle w:val="Bands"/>"#));
    assert!(xml.contains(r#"<w:tblLook w:val="0180"/>"#));
    let first = &rows(again.document())[0][1];
    assert_eq!(first.origin.options(), options);
    assert_eq!(first.fill, Some([0xdd, 0xee, 0xff]));
    assert!(!first.paragraphs[0].runs[0].format.bold);
    assert!(edit.undo());
    assert_eq!(write_docx(edit.document()).unwrap(), file(&body));
    assert!(edit.redo());
    assert_eq!(look(edit.document()), look(again.document()));
}

#[test]
fn explicit_layout_uses_one_grid_and_preserves_look() {
    use nosos_core::table::TableFormat::FixedLayout;
    let body = styled()
        .replace("a2", "WWWWWWWWWWWWWWWWWW")
        .replace("<w:tblLook", r#"<w:tblLayout w:type="fixed"/><w:tblLook"#);
    let mut edit = open(&body);
    let widths = |doc: &Document| {
        let (_, lines) = nosos_core::layout_for_editing(doc).unwrap();
        [0, 1, 2].map(|col| {
            lines
                .iter()
                .filter_map(|l| l.cell)
                .find(|c| c.0 == 0 && c.1 == col)
                .unwrap()
                .3
                .w
        })
    };
    let fixed = widths(edit.document());
    assert!((fixed[0] - 100.).abs() < 0.1);
    edit.format_table(0, 0..1, 0..1, FixedLayout(false))
        .unwrap();
    let (again, xml) = saved(&edit, "autofit");
    assert!(xml.contains(r#"<w:tblLayout w:type="autofit"/>"#));
    assert_eq!(xml.matches("<w:tblLayout").count(), 1);
    assert!(xml.contains(r#"<w:tblLook w:val="04A0" w:firstRow="1""#));
    let auto = widths(again.document());
    assert!(auto[0] > fixed[0]);
    assert!((auto.iter().sum::<f32>() - 300.).abs() < 0.1);
    assert!(edit.undo());
    assert_eq!(widths(edit.document()), fixed);
    assert!(edit.redo());
    assert_eq!(widths(edit.document()), auto);
}

#[test]
fn cell_and_paragraph_conditions_are_scoped() {
    let body = styled()
        .replace(
            &cell("b3", ""),
            &cell("b3", "").replace("<w:tcPr>", r#"<w:tcPr><w:cnfStyle w:val="100000000000"/>"#),
        )
        .replace(
            "<w:p><w:r><w:t>c3",
            r#"<w:p><w:pPr><w:cnfStyle w:firstRow="1"/></w:pPr><w:r><w:t>c3"#,
        );
    let edit = open(&body);
    let row = &rows(edit.document())[2];
    assert_eq!(row[1].fill, Some([0x22, 0x44, 0x66]));
    assert_eq!(row[2].fill, None);
    assert!(row[2].paragraphs[0].runs[0].format.bold);
    assert_eq!(write_docx(edit.document()).unwrap(), file(&body));
}

/// A table for inside a cell, with one row.
fn inner(words: &[&str]) -> String {
    let cells: String = words
        .iter()
        .map(|w| cell(w, "").replace("2000", "700"))
        .collect();
    let columns = "<w:gridCol w:w=\"700\"/>".repeat(words.len());
    format!("<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr><w:tblGrid>{columns}</w:tblGrid><w:tr>{cells}</w:tr></w:tbl>")
}
/// A cell with this content.
fn holding(content: &str) -> String {
    format!("<w:tc><w:tcPr><w:tcW w:w=\"2000\" w:type=\"dxa\"/></w:tcPr>{content}</w:tc>")
}
fn outer(columns: usize, rows: &[String]) -> String {
    let rows: String = rows.iter().map(|r| format!("<w:tr>{r}</w:tr>")).collect();
    format!(
        "<w:tbl><w:tblPr><w:tblW w:w=\"{}\" w:type=\"dxa\"/></w:tblPr>{}{rows}</w:tbl>",
        columns * 2000,
        grid(columns)
    )
}

#[test]
fn cells_with_tables_inside_are_merged_in_order() {
    use nosos_core::write::write_odt;
    let (first, second) = (inner(&["x", "y"]), inner(&["z"]));
    let words = |t: &str| format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>");
    let body = outer(
        3,
        &[
            [
                cell("a1", ""),
                holding(&format!("{}{first}<w:p/>", words("b1"))),
                cell("c1", ""),
            ]
            .concat(),
            [
                holding(&format!("{second}{}", words("end"))),
                cell("b2", ""),
                cell("c2", ""),
            ]
            .concat(),
        ],
    );
    let mut edit = open(&body);
    let before = texts(edit.document());
    edit.merge_cells(0, 0..2, 0..2).unwrap();
    let whole = "a1/b1/x/y//z/end/b2";
    let check = |doc: &Document, whole: &str| {
        let root = &rows(doc)[0][0];
        assert_eq!(text(root), whole);
        assert_eq!((root.rows, root.span), (2, 2));
        let places: Vec<_> = (0..8).map(|i| root.inner_place(i)).collect();
        let (one, two) = (Some((1, 1)), Some((1, 2)));
        assert_eq!(places, [None, None, one, two, None, one, None, None]);
        assert_eq!(text(&rows(doc)[0][1]), "c1");
        assert_eq!(text(&rows(doc)[1][1]), "c2");
    };
    check(edit.document(), whole);
    assert!(edit.undo());
    assert_eq!(texts(edit.document()), before);
    assert!(edit.redo());
    check(edit.document(), whole);

    let (again, xml) = saved(&edit, "merged-inner");
    check(again.document(), whole);
    // The tables moved with all of their markup, and the text after them.
    assert!(xml.contains(&first) && xml.contains(&second), "{xml}");
    assert_eq!(xml.matches("<w:tbl>").count(), 3, "{xml}");
    assert!(!xml.contains("</w:tbl></w:tc>"), "{xml}");
    assert!(xml.find(&first) < xml.find(&second), "{xml}");

    // They are still tables that are edited, before a save and after it.
    for mut edit in [edit, again] {
        edit.replace_cell_text((0, Some((0, 0, 3))), 0..1, "why", None)
            .unwrap();
        let whole = "a1/b1/x/why//z/end/b2";
        check(edit.document(), whole);
        let (again, xml) = saved(&edit, "");
        check(again.document(), whole);
        assert!(
            xml.contains(&second)
                && xml.contains("<w:gridCol w:w=\"700\"/><w:gridCol w:w=\"700\"/>"),
            "{xml}"
        );
        let odt = EditSession::open(&write_odt(edit.document()).unwrap()).unwrap();
        check(odt.document(), whole);
    }
}

#[test]
fn a_table_inside_the_first_cell_stays_where_it_is() {
    let table = inner(&["x"]);
    let body = outer(
        2,
        &[[holding(&format!("{table}<w:p/>")), cell("b1", "")].concat()],
    );
    let mut edit = open(&body);
    edit.merge_cells(0, 0..1, 0..2).unwrap();
    assert_eq!(texts(edit.document()), ["x//b1+"]);
    let (again, xml) = saved(&edit, "merged-first-inner");
    assert_eq!(texts(again.document()), ["x//b1+"]);
    assert_eq!(xml.matches(&table).count(), 1, "{xml}");
}

#[test]
fn a_new_cell_takes_a_table_from_the_next_one() {
    let table = inner(&["x"]);
    let body = outer(
        2,
        &[[holding(&format!("{table}<w:p/>")), cell("b1", "")].concat()],
    );
    let mut edit = open(&body);
    edit.insert_columns(0, 0, 1, false).unwrap();
    edit.merge_cells(0, 0..1, 0..2).unwrap();
    let bytes = write_docx(edit.document()).unwrap();
    let xml = main_xml(&bytes);
    assert_eq!(xml.matches(&table).count(), 1, "{xml}");
    let again = EditSession::open(&bytes).unwrap();
    let root = &rows(again.document())[0][0];
    assert_eq!(text(root), "/x/");
    assert_eq!(root.inner_place(1), Some((1, 1)));
    assert_eq!(texts(again.document()), texts(edit.document()));
}

/// Merged cells inside a cell cover a paragraph of the file that is not shown.
/// The cells after them keep their own text in every format.
#[test]
fn merged_cells_of_an_inner_table_do_not_take_the_text_of_others() {
    use nosos_core::write::write_odt;
    let small = |text: &str, props: &str| cell(text, props).replace("2000", "700");
    let start =
        r#"<w:vMerge w:val="restart"/><w:shd w:val="clear" w:color="auto" w:fill="FFEEAA"/>"#;
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="700"/><w:gridCol w:w="700"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>"#,
        small("m", start),
        small("r1", ""),
        small("", "<w:vMerge/>"),
        small("low", "")
    );
    let body = outer(
        2,
        &[[cell("a1", ""), holding(&format!("{table}<w:p/>"))].concat()],
    );
    let mut edit = open(&body);
    edit.merge_cells(0, 0..1, 0..2).unwrap();
    let check = |doc: &Document, name: &str| {
        let root = &rows(doc)[0][0];
        let all = text(root);
        let words: Vec<_> = all.split('/').filter(|w| !w.is_empty()).collect();
        assert_eq!(words, ["a1", "m", "r1", "low"], "{name}");
        for (word, place) in [("m", (1, 1)), ("r1", (1, 2)), ("low", (2, 2))] {
            let at = all.split('/').position(|w| w == word).unwrap();
            assert_eq!(root.inner_place(at), Some(place), "{name}: {word}");
        }
    };
    // Without the package it came in, a file is written anew.
    let alone = |bytes: &[u8]| {
        let mut doc = nosos_core::parse(bytes).unwrap();
        (doc.origin, doc.odt_origin) = (None, None);
        doc
    };
    let odt = |doc: &Document, name: &str| {
        let bytes = write_odt(doc).unwrap();
        check(&nosos_core::parse(&bytes).unwrap(), name);
        let mut zip = zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
        let mut xml = String::new();
        zip.by_name("content.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains(r#"number-rows-spanned="2""#), "{name}: {xml}");
        assert!(xml.to_uppercase().contains("#FFEEAA"), "{name}: {xml}");
        bytes
    };
    check(edit.document(), "merged");
    let (again, _) = saved(&edit, "merged-inner-rows");
    check(again.document(), "saved");
    let opened = odt(edit.document(), "odt");
    odt(&alone(&opened), "odt anew");

    let fresh = alone(&write_docx(edit.document()).unwrap());
    odt(&fresh, "odt from a new docx");
    let bytes = write_docx(&fresh).unwrap();
    check(&nosos_core::parse(&bytes).unwrap(), "docx anew");
    let xml = main_xml(&bytes);
    assert_eq!(xml.matches("<w:vMerge").count(), 2, "{xml}");
    assert_eq!(xml.matches("restart").count(), 1, "{xml}");
    assert!(xml.to_uppercase().contains("FFEEAA"), "{xml}");
}
