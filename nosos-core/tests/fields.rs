// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::{DocPos, DocRange, EditSession},
    write::write_docx,
    Block,
};

#[test]
fn selected_results_survive_two_word_saves() {
    let mut e = EditSession::new_blank(true);
    let start = DocPos::new(0, 0);
    let end = e
        .insert_document_field(start, "FILENAME", "old.docx", true)
        .unwrap();
    e.insert_document_field(end, r#"IF "a" = "a" "نعم" "لا""#, "", true)
        .unwrap();
    let mut e = EditSession::open(&write_docx(e.document()).unwrap()).unwrap();
    assert_eq!(
        e.field_code(DocRange::collapsed(start)).as_deref(),
        Some("FILENAME")
    );
    e.update_fields(DocRange::new(end, start), "A&B.docx", true)
        .unwrap();
    let again = EditSession::open(&write_docx(e.document()).unwrap()).unwrap();
    assert_eq!(again.paragraph_text(0).unwrap(), "A&B.docxنعم");
    assert_eq!(
        again.field_code(DocRange::collapsed(start)).as_deref(),
        Some("FILENAME")
    );
}
#[test]
fn sequence_uses_preceding_unselected_fields() {
    let mut e = EditSession::new_blank(false);
    let mut pos = DocPos::new(0, 0);
    for _ in 0..3 {
        pos = e
            .insert_document_field(pos, "SEQ Figure", "", false)
            .unwrap();
    }
    assert_eq!(e.paragraph_text(0).unwrap(), "123");
    assert!(e.insert_document_field(pos, "UNKNOWN", "", false).is_err());
}

#[test]
fn native_odt_fields_reopen_and_update() {
    let mut e = EditSession::new_blank(false);
    let start = DocPos::new(0, 0);
    e.insert_document_field(start, "FILENAME", "first.odt", false)
        .unwrap();
    let bytes = nosos_core::write::write_odt(e.document()).unwrap();
    let mut opened = EditSession::open(&bytes).unwrap();
    opened
        .update_fields(DocRange::collapsed(start), "second.odt", false)
        .unwrap();
    assert_eq!(opened.paragraph_text(0).unwrap(), "second.odt");
    assert!(opened.undo());
    assert_eq!(opened.paragraph_text(0).unwrap(), "first.odt");
}

#[test]
fn refresh_only_selected_result_and_undo_once() {
    let mut edit = EditSession::new_blank(false);
    let start = DocPos::new(0, 0);
    let first = edit
        .insert_document_field(start, "FILENAME", "a", false)
        .unwrap();
    let end = edit
        .insert_document_field(first, "FILENAME", "b", false)
        .unwrap();
    let range = edit
        .update_fields(DocRange::new(end, first), "long.docx", false)
        .unwrap();
    assert_eq!(edit.full_text(), "along.docx");
    assert_eq!(range.anchor.offset, "along.docx".len());
    assert!(edit.undo());
    assert_eq!(edit.full_text(), "ab");
}

fn file(body: &str) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_owned(),
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned(),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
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
fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}
/// A field of Word with the result it had when the file was saved.
fn stored(code: &str, result: &str) -> String {
    let mark = |kind| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    format!(
        r#"{}<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>{}{}{}"#,
        mark("begin"),
        mark("separate"),
        run(result),
        mark("end")
    )
}
const NEXT: &str = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
const PLACE: &str = r#"<w:p><w:bookmarkStart w:id="1" w:name="There"/><w:r><w:t>place</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#;

/// "see 9" on the first page, about a place on the second one.
fn about(code: &str, result: &str, place: &str, section: &str) -> Vec<u8> {
    file(&format!(
        "<w:p>{}{}{}</w:p>{NEXT}{place}<w:sectPr>{section}</w:sectPr>",
        run("see "),
        stored(code, result),
        run(" for more")
    ))
}
fn updated(bytes: &[u8]) -> EditSession {
    let mut edit = EditSession::open(bytes).unwrap();
    edit.update_fields(DocRange::collapsed(DocPos::new(0, 5)), "", false)
        .unwrap();
    edit
}

#[test]
fn a_page_reference_shows_the_page_of_its_bookmark() {
    let in_table = format!(
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"2000\"/></w:tblGrid><w:tr><w:tc>{PLACE}</w:tc></w:tr></w:tbl><w:p/>"
    );
    let from = r#"<w:pgNumType w:start="5"/>"#;
    let roman = r#"<w:pgNumType w:fmt="lowerRoman"/>"#;
    let arabic = r#"<w:pgNumType w:fmt="hindiNumbers"/>"#;
    for (code, result, place, section, shown) in [
        ("PAGEREF There", "9", PLACE, "", "2"),
        (r"PAGEREF There \h", "9", PLACE, "", "2"),
        (r#"pageref "THERE" \h \* MERGEFORMAT"#, "9", PLACE, "", "2"),
        // The digits stay those that were there, as in a PAGE field.
        (r"PAGEREF There \h", "٩", PLACE, "", "٢"),
        (r"PAGEREF There \h", "9", in_table.as_str(), "", "2"),
        (r"PAGEREF There \h", "9", PLACE, from, "6"),
        (r"PAGEREF There \h", "9", PLACE, roman, "ii"),
        (r"PAGEREF There \h", "9", PLACE, arabic, "٢"),
        (r"PAGEREF There \* ROMAN", "9", PLACE, "", "II"),
        (r"PAGEREF There \* Arabic", "9", PLACE, roman, "2"),
    ] {
        let bytes = about(code, result, place, section);
        let mut edit = updated(&bytes);
        let whole = format!("see {shown} for more");
        assert_eq!(edit.paragraph_text(0).unwrap(), whole, "{code} {section}");
        let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        assert_eq!(again.paragraph_text(0).unwrap(), whole, "{code} {section}");
        assert_eq!(
            again
                .field_code(DocRange::collapsed(DocPos::new(0, 5)))
                .as_deref(),
            Some(code)
        );
        assert!(edit.undo());
        let old = format!("see {result} for more");
        assert_eq!(edit.paragraph_text(0).unwrap(), old);
    }
}

#[test]
fn a_page_reference_that_leads_nowhere_keeps_its_text() {
    for code in ["PAGEREF Elsewhere", r"PAGEREF There \p", "PAGEREF"] {
        let bytes = about(code, "9", PLACE, "");
        let edit = updated(&bytes);
        assert_eq!(edit.paragraph_text(0).unwrap(), "see 9 for more", "{code}");
        let pages = nosos_core::layout(&nosos_core::parse(&bytes).unwrap()).unwrap();
        assert!(pages[0].text.contains("see 9 for more"), "{code}");
    }
}

/// The pages that are read, not edited, have the right numbers at once.
#[test]
fn pages_are_laid_out_with_the_right_references() {
    for (result, shown) in [("9", "2"), ("٩", "٢"), ("2", "2")] {
        let bytes = about(r"PAGEREF There \h", result, PLACE, "");
        let doc = nosos_core::parse(&bytes).unwrap();
        let pages = nosos_core::layout(&doc).unwrap();
        assert_eq!(pages.len(), 2);
        let whole = format!("see {shown} for more");
        assert!(pages[0].text.contains(&whole), "{}", pages[0].text);
    }
}

#[test]
fn a_page_reference_is_inserted_with_its_number() {
    let bytes = file(&format!("<w:p>{}</w:p>{NEXT}{PLACE}", run("see ")));
    for (ar, shown) in [(false, "see 2"), (true, "see ٢")] {
        let mut edit = EditSession::open(&bytes).unwrap();
        edit.insert_document_field(DocPos::new(0, 4), r"PAGEREF there \h", "", ar)
            .unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), shown);
        assert!(edit
            .insert_document_field(DocPos::new(0, 0), "PAGEREF nowhere", "", ar)
            .is_err());
    }
}

fn tabled(cells: &[String]) -> String {
    let columns = r#"<w:gridCol w:w="2000"/>"#.repeat(cells.len());
    let cells: String = cells
        .iter()
        .map(|c| format!("<w:tc><w:tcPr/>{c}</w:tc>"))
        .collect();
    format!("<w:tbl><w:tblPr/><w:tblGrid>{columns}</w:tblGrid><w:tr>{cells}</w:tr></w:tbl>")
}
fn paragraph(content: String) -> String {
    format!("<w:p>{content}</w:p>")
}
/// The text of the document, with a line for each paragraph.
fn all_text(edit: &EditSession) -> Vec<String> {
    let text = |p: &nosos_core::Paragraph| p.runs.iter().map(|r| r.text.as_str()).collect();
    let mut out: Vec<String> = vec![];
    for block in &edit.document().blocks {
        match block {
            Block::Paragraph(p) => out.push(text(p)),
            Block::Table(rows) => {
                out.extend(rows.iter().flatten().flat_map(|c| &c.paragraphs).map(text))
            }
            Block::Break => (),
        }
    }
    out
}

#[test]
fn a_field_in_a_cell_is_found_and_updated() {
    let field = |result| paragraph(run("in ") + &stored("FILENAME", result));
    let bytes = file(&(tabled(&[field("one"), field("two")]) + "<w:p/>"));
    let mut edit = EditSession::open(&bytes).unwrap();
    let at = (0, Some((0, 1, 0)));
    let mut parts = [(at, 4..4)];
    assert_eq!(edit.field_code_at(&parts).as_deref(), Some("FILENAME"));
    assert_eq!(edit.field_code_at(&[(at, 0..1)]), None);
    let mut places = [(at, 6)];
    edit.update_fields_at(&mut parts, &mut places, "longer.docx", false)
        .unwrap();
    // The caret after the field is still after it.
    assert_eq!(places[0].1, "in longer.docx".len());
    let whole = ["in one", "in longer.docx", ""];
    assert_eq!(all_text(&edit), whole);
    let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
    assert_eq!(all_text(&again), whole);
    assert_eq!(
        again.field_code_at(&[(at, 4..4)]).as_deref(),
        Some("FILENAME")
    );
    assert!(edit.undo());
    assert_eq!(all_text(&edit), ["in one", "in two", ""]);
}

#[test]
fn a_range_updates_the_tables_in_it_in_the_order_of_the_text() {
    let figure = || paragraph(stored("SEQ Figure", "9"));
    let inside = tabled(&[figure()]) + "<w:p/>";
    let bytes = file(&[figure(), tabled(&[figure(), inside]), figure()].concat());
    let mut edit = EditSession::open(&bytes).unwrap();
    let range = DocRange::new(DocPos::new(0, 0), DocPos::new(2, 1));
    let old = ["9", "9", "9", "", "9"];
    assert_eq!(all_text(&edit), old);
    edit.update_fields(range, "", false).unwrap();
    assert_eq!(all_text(&edit), ["1", "2", "3", "", "4"]);
    assert!(edit.undo());
    assert_eq!(all_text(&edit), old);
    // The last one alone still counts those in the table.
    edit.update_fields(DocRange::collapsed(DocPos::new(2, 1)), "", false)
        .unwrap();
    assert_eq!(all_text(&edit), ["9", "9", "9", "", "4"]);
}

/// A new result takes more lines, which moves the place to the next page. The
/// number is that of the page it is on in the end, and all is one step.
#[test]
fn a_page_reference_settles_when_the_update_moves_its_place() {
    let body = |lines: usize| {
        let first = stored("FILENAME", "x") + &run(" see ") + &stored(r"PAGEREF There \h", "9");
        file(&format!(
            r#"{}{}{PLACE}<w:sectPr><w:pgSz w:w="6000" w:h="6000"/><w:pgMar w:top="600" w:right="600" w:bottom="600" w:left="600" w:header="0" w:footer="0" w:gutter="0"/></w:sectPr>"#,
            paragraph(first),
            paragraph(run("line")).repeat(lines)
        ))
    };
    let page = |edit: &EditSession| {
        let pages = nosos_core::layout(edit.document()).unwrap();
        pages.iter().position(|p| p.text.contains("place")).unwrap()
    };
    // The place is the last line of the first page.
    let full = (1..60)
        .map(|lines| EditSession::open(&body(lines)).unwrap())
        .take_while(|edit| page(edit) == 0)
        .last();
    let mut edit = full.expect("a page with room for some lines");
    let old = edit.paragraph_text(0).unwrap();
    assert_eq!(old, "x see 9");
    let name = "long ".repeat(20) + "name";
    let range = DocRange::new(DocPos::new(0, 0), DocPos::new(0, old.len()));
    edit.update_fields(range, &name, false).unwrap();
    assert_eq!(page(&edit), 1);
    assert_eq!(edit.paragraph_text(0).unwrap(), format!("{name} see 2"));
    assert!(edit.undo());
    assert_eq!(edit.paragraph_text(0).unwrap(), old);
    assert!(!edit.undo());
}

/// The letters are the same all together, but not in each field.
#[test]
fn neighbouring_fields_are_updated_when_only_their_border_moves() {
    let (one, two) = (r#"IF 1 = 1 "1" "x""#, r#"IF 1 = 1 "23" "x""#);
    let bytes = file(&paragraph(stored(one, "12") + &stored(two, "3")));
    let mut edit = EditSession::open(&bytes).unwrap();
    let results = |edit: &EditSession| -> Vec<String> {
        let Block::Paragraph(p) = &edit.document().blocks[0] else {
            panic!("a paragraph")
        };
        p.runs.iter().map(|r| r.text.clone()).collect()
    };
    assert_eq!(results(&edit), ["12", "3"]);
    let range = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 3));
    edit.update_fields(range, "", false).unwrap();
    assert_eq!(results(&edit), ["1", "23"]);
    let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
    assert_eq!(results(&again), ["1", "23"]);
    assert!(edit.undo());
    assert_eq!(results(&edit), ["12", "3"]);
}

/// The pieces of text of a paragraph, and whether each is of a field.
fn pieces(edit: &EditSession) -> Vec<(bool, String)> {
    let Block::Paragraph(p) = &edit.document().blocks[0] else {
        panic!("a paragraph")
    };
    let shown = p.runs.iter().filter(|r| !r.text.is_empty());
    let piece = |r: &nosos_core::Run| (r.format.field_code.is_some(), r.text.clone());
    shown.map(piece).collect()
}
fn of(pieces: &[(bool, &str)]) -> Vec<(bool, String)> {
    let owned = pieces
        .iter()
        .map(|(field, text)| (*field, text.to_string()));
    owned.collect()
}
/// Fields with this instruction that show nothing, as files have them.
fn without_result(code: &str) -> Vec<String> {
    let mark = |kind: &str| format!(r#"<w:fldChar w:fldCharType="{kind}"/>"#);
    let (begin, middle, end) = (mark("begin"), mark("separate"), mark("end"));
    let instruction = format!(r#"<w:instrText xml:space="preserve"> {code} </w:instrText>"#);
    let simple = format!(
        r#"<w:fldSimple w:instr=" {} ""#,
        code.replace('"', "&quot;")
    );
    vec![
        stored(code, ""),
        format!("<w:r>{begin}</w:r><w:r>{instruction}</w:r><w:r>{middle}</w:r><w:r>{end}</w:r>"),
        format!("<w:r>{begin}</w:r><w:r>{instruction}</w:r><w:r>{end}</w:r>"),
        format!("<w:r>{begin}{instruction}{middle}{end}</w:r>"),
        format!("<w:r>{begin}{instruction}{end}</w:r>"),
        format!("{simple}/>"),
        format!("{simple}></w:fldSimple>"),
        format!("{simple}><w:r><w:rPr><w:b/></w:rPr></w:r></w:fldSimple>"),
        format!("{simple}><w:r><w:rPr><w:b/></w:rPr><w:t></w:t></w:r></w:fldSimple>"),
    ]
}

/// The new result goes into the field, also where the file has no place for it.
#[test]
fn a_field_without_a_result_gets_one() {
    let (one, two) = (r#"IF 1 = 1 "1" "x""#, r#"IF 1 = 1 "2" "x""#);
    for empty in without_result(two) {
        let body = stored(one, "12") + &empty + &run(" end");
        let mut edit = EditSession::open(&file(&paragraph(body))).unwrap();
        let before = of(&[(true, "12"), (false, " end")]);
        let after = of(&[(true, "1"), (true, "2"), (false, " end")]);
        assert_eq!(pieces(&edit), before, "{empty}");
        let range = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 2));
        edit.update_fields(range, "", false).unwrap();
        assert_eq!(pieces(&edit), after, "{empty}");
        let mut again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        assert_eq!(pieces(&again), after, "{empty}");
        let bold = |edit: &EditSession| {
            let Block::Paragraph(p) = &edit.document().blocks[0] else {
                panic!("a paragraph")
            };
            p.runs.iter().any(|r| r.format.bold && r.text == "2")
        };
        assert_eq!(bold(&again), empty.contains("<w:b/>"), "{empty}");
        // They are up to date now.
        again.update_fields(range, "", false).unwrap();
        assert!(!again.undo(), "{empty}");
        assert!(edit.undo());
        assert_eq!(pieces(&edit), before, "{empty}");
        let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        assert_eq!(pieces(&again), before, "{empty}");
    }
}

/// Typing beside such a field neither fills it nor takes it away.
#[test]
fn a_field_without_a_result_stays_when_text_is_typed() {
    let code = r#"IF 1 = 1 "2" "x""#;
    for empty in without_result(code) {
        let body = run("a") + &empty + &run("b");
        let mut edit = EditSession::open(&file(&paragraph(body))).unwrap();
        edit.insert_text(DocPos::new(0, 2), "c", None, false)
            .unwrap();
        let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        for mut edit in [edit, again] {
            assert_eq!(edit.paragraph_text(0).unwrap(), "abc", "{empty}");
            edit.update_fields(DocRange::collapsed(DocPos::new(0, 1)), "", false)
                .unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), "a2bc", "{empty}");
            let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
            assert_eq!(again.paragraph_text(0).unwrap(), "a2bc", "{empty}");
            assert!(pieces(&again).contains(&(true, "2".into())), "{empty}");
        }
    }
}

/// Marks of an index and the like never show anything, and a result that is
/// still empty changes nothing.
#[test]
fn fields_that_show_nothing_stay_so() {
    let codes = [
        r#"XE "word""#,
        r#"TC "word""#,
        r#"TA \s "word""#,
        r#"SET a "word""#,
        r#"IF 1 = 1 "" "x""#,
    ];
    for code in codes {
        for empty in without_result(code) {
            let bytes = file(&paragraph(run("a") + &empty + &run("b")));
            let mut edit = EditSession::open(&bytes).unwrap();
            let caret = DocRange::collapsed(DocPos::new(0, 1));
            let found = edit.field_code(caret);
            assert_eq!(found.is_some(), code.starts_with("IF"), "{empty}");
            let whole = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 2));
            edit.update_fields(whole, "", false).unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), "ab", "{empty}");
            assert!(!edit.undo(), "{empty}");
        }
    }
    // Nothing is added after a page break either.
    for empty in without_result("FILENAME") {
        let page = r#"<w:r><w:br w:type="page"/></w:r>"#.to_owned();
        let blocks = |content: String| {
            let edit = EditSession::open(&file(&paragraph(content))).unwrap();
            edit.document().blocks.len()
        };
        assert_eq!(blocks(page.clone() + &empty), blocks(page), "{empty}");
    }
}
