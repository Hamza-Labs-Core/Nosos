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

/// Update all fields, once before a save and once after it, and save again.
/// The text of the paragraphs is the same each time, and so is that of the
/// fields.
fn updated_both_ways(edit: EditSession, lines: &[&str], fields: &[&str], name: &str) {
    let reopened = |edit: &EditSession| {
        let bytes = write_docx(edit.document()).unwrap_or_else(|e| panic!("{name}: {e}"));
        EditSession::open(&bytes).unwrap()
    };
    let shown = |edit: &EditSession| -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for block in &edit.document().blocks {
            if let Block::Paragraph(p) = block {
                let fields = p.runs.iter().filter(|r| r.format.field_code.is_some());
                out.extend(fields.map(|r| r.text.clone()))
            }
        }
        out
    };
    let saved = reopened(&edit);
    for (order, mut edit) in [("before", edit), ("after", saved)] {
        let last = edit.document().blocks.len() - 1;
        let end = DocPos::new(last, edit.paragraph_text(last).unwrap().len());
        let whole = DocRange::new(DocPos::new(0, 0), end);
        edit.update_fields(whole, "", false).unwrap();
        assert_eq!(all_text(&edit), lines, "{order} {name}");
        assert_eq!(shown(&edit), fields, "{order} {name}");
        let again = reopened(&edit);
        assert_eq!(all_text(&again), lines, "saved {order} {name}");
        assert_eq!(shown(&again), fields, "saved {order} {name}");
    }
}

/// Text typed right where such a field is goes in front of it, and looks like
/// the text beside it.
#[test]
fn text_typed_at_a_field_without_a_result_goes_before_it() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        for (left, whole) in [("a", "ac2b"), ("", "c2b")] {
            let start = if left.is_empty() {
                String::new()
            } else {
                run(left)
            };
            let body = paragraph(start + &empty + &run("b"));
            let mut edit = EditSession::open(&file(&body)).unwrap();
            edit.insert_text(DocPos::new(0, left.len()), "c", None, false)
                .unwrap();
            let Block::Paragraph(p) = &edit.document().blocks[0] else {
                panic!("a paragraph")
            };
            let typed = p.runs.iter().find(|r| r.text.contains('c')).unwrap();
            assert!(!typed.format.bold, "{empty}");
            updated_both_ways(edit, &[whole], &["2"], &empty);
        }
    }
}

/// Such a field stays when the text beside it goes, and is in one of the two
/// paragraphs when that text is divided.
#[test]
fn a_field_without_a_result_stays_when_text_beside_it_changes() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        let open = |end: &str| {
            let end = if end.is_empty() {
                String::new()
            } else {
                run(end)
            };
            EditSession::open(&file(&paragraph(run("a") + &empty + &end))).unwrap()
        };
        let part = |a, b| DocRange::new(DocPos::new(0, a), DocPos::new(0, b));
        let mut edit = open("b");
        edit.delete_range(part(1, 2)).unwrap();
        updated_both_ways(edit, &["a2"], &["2"], &empty);
        let mut edit = open("b");
        edit.delete_range(part(0, 1)).unwrap();
        updated_both_ways(edit, &["2b"], &["2"], &empty);
        let mut edit = open("b");
        edit.replace_selection(part(1, 2), "c", None).unwrap();
        updated_both_ways(edit, &["a2c"], &["2"], &empty);
        let mut edit = open("b");
        edit.split_paragraph(DocPos::new(0, 1)).unwrap();
        updated_both_ways(edit, &["a", "2b"], &["2"], &empty);
        let mut edit = open("");
        edit.split_paragraph(DocPos::new(0, 1)).unwrap();
        updated_both_ways(edit, &["a2", ""], &["2"], &empty);
    }
}

/// What is typed beside a new result is not part of the field in the file: the
/// next update would take it away.
#[test]
fn text_typed_beside_a_new_result_stays_out_of_the_field() {
    let code = r#"IF 1 = 1 "2" "x""#;
    let simple = format!(
        r#"<w:fldSimple w:instr="{}">{}</w:fldSimple>"#,
        code.replace('"', "&quot;"),
        run("3")
    );
    let mut all = without_result(code);
    all.extend([stored(code, "3"), simple]);
    for field in all {
        for (left, right) in [("a", "b"), ("", "")] {
            let text = |text: &str| match text {
                "" => String::new(),
                _ => run(text),
            };
            let body = paragraph(text(left) + &field + &text(right));
            let mut edit = EditSession::open(&file(&body)).unwrap();
            let end = edit.paragraph_text(0).unwrap().len();
            let whole = DocRange::new(DocPos::new(0, 0), DocPos::new(0, end));
            edit.update_fields(whole, "", false).unwrap();
            let at = left.len();
            edit.insert_text(DocPos::new(0, at + 1), "d", None, false)
                .unwrap();
            edit.insert_text(DocPos::new(0, at), "c", None, false)
                .unwrap();
            let line = format!("{left}c2d{right}");
            updated_both_ways(edit, &[&line], &["2"], &field);
        }
    }
}

/// A shorter name takes fewer lines, which moves the place to the page before.
/// The reference at the end of the selection is still in it for the second
/// round, though it showed nothing at first.
#[test]
fn a_page_reference_without_a_result_settles_at_the_end_of_the_selection() {
    let long = "long ".repeat(20) + "name";
    let body = |name: &str, field: &str, lines: usize| {
        file(&format!(
            r#"{}{}{PLACE}<w:sectPr><w:pgSz w:w="6000" w:h="6000"/><w:pgMar w:top="600" w:right="600" w:bottom="600" w:left="600" w:header="0" w:footer="0" w:gutter="0"/></w:sectPr>"#,
            paragraph(stored("FILENAME", name) + field),
            paragraph(run("line")).repeat(lines)
        ))
    };
    let page = |edit: &EditSession| {
        let pages = nosos_core::layout(edit.document()).unwrap();
        pages.iter().position(|p| p.text.contains("place")).unwrap()
    };
    // With the short name, the place is the last line of the first page.
    let lines = (1..60)
        .take_while(|lines| page(&EditSession::open(&body("x", "", *lines)).unwrap()) == 0)
        .last()
        .expect("a page with room for some lines");
    for empty in without_result(r"PAGEREF There \h") {
        for backwards in [false, true] {
            let mut edit = EditSession::open(&body(&long, &empty, lines)).unwrap();
            assert_eq!(page(&edit), 1, "{empty}");
            assert_eq!(edit.paragraph_text(0).unwrap(), long, "{empty}");
            let range = |from: usize, to: usize| {
                let (from, to) = if backwards { (to, from) } else { (from, to) };
                DocRange::new(DocPos::new(0, from), DocPos::new(0, to))
            };
            let now = edit
                .update_fields(range(0, long.len()), "x", false)
                .unwrap();
            assert_eq!(page(&edit), 0, "{empty}");
            assert_eq!(edit.paragraph_text(0).unwrap(), "x1", "{empty}");
            assert_eq!(now, range(0, 2), "{empty}");
            assert!(edit.undo());
            assert_eq!(edit.paragraph_text(0).unwrap(), long, "{empty}");
            assert!(!edit.undo(), "{empty}");
        }
    }
}

/// A selection that begins at a field without a result has the result in it,
/// and a caret there goes after it.
#[test]
fn a_selection_takes_in_the_result_at_its_start() {
    let (one, two) = (r#"IF 1 = 1 "1" "x""#, r#"IF 1 = 1 "2" "x""#);
    for empty in without_result(two) {
        let bytes = file(&paragraph(empty.clone() + &stored(one, "12")));
        let mut edit = EditSession::open(&bytes).unwrap();
        let range = |from, to| DocRange::new(DocPos::new(0, from), DocPos::new(0, to));
        let now = edit.update_fields(range(0, 2), "", false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "21", "{empty}");
        assert_eq!(now, range(0, 2), "{empty}");
        let bytes = file(&paragraph(run("a") + &empty + &run("b")));
        let mut edit = EditSession::open(&bytes).unwrap();
        let now = edit.update_fields(range(1, 1), "", false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "a2b", "{empty}");
        assert_eq!(now, range(2, 2), "{empty}");
    }
}

/// The main part of the file this is saved as.
fn main_part(edit: &EditSession) -> String {
    use std::io::{Cursor, Read};
    let bytes = write_docx(edit.document()).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    let mut part = zip.by_name("word/document.xml").unwrap();
    part.read_to_string(&mut xml).unwrap();
    xml
}
/// This text, or no run at all.
fn text_run(text: &str) -> String {
    match text {
        "" => String::new(),
        _ => run(text),
    }
}
/// A part of the first paragraph.
fn part(from: usize, to: usize) -> DocRange {
    DocRange::new(DocPos::new(0, from), DocPos::new(0, to))
}

/// Text that reads as the old result did is not the old result.
#[test]
fn text_like_the_old_result_stays_out_of_the_field() {
    let code = r#"IF 1 = 1 "2" "x""#;
    let simple = format!(
        r#"<w:fldSimple w:instr="{}">{}</w:fldSimple>"#,
        code.replace('"', "&quot;"),
        run("3")
    );
    for field in [stored(code, "3"), simple] {
        for (left, right) in [("a", "b"), ("", "b"), ("a", ""), ("", "")] {
            for update_first in [true, false] {
                for (after, whole) in [(1, "23"), (0, "32")] {
                    let body = paragraph(text_run(left) + &field + &text_run(right));
                    let mut edit = EditSession::open(&file(&body)).unwrap();
                    let at = left.len();
                    if update_first {
                        edit.update_fields(part(0, at + 1), "", false).unwrap();
                    }
                    edit.insert_text(DocPos::new(0, at + after), "3", None, false)
                        .unwrap();
                    let line = format!("{left}{whole}{right}");
                    updated_both_ways(edit, &[&line], &["2"], &field);
                }
            }
        }
    }
}

/// A result that is deleted takes its field with it, also where the file had
/// none. The next update does not bring it back.
#[test]
fn a_deleted_result_takes_its_field_with_it() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        for (left, right) in [("a", "b"), ("", "b"), ("a", ""), ("", "")] {
            let body = paragraph(text_run(left) + &empty + &text_run(right));
            let mut edit = EditSession::open(&file(&body)).unwrap();
            let at = left.len();
            let end = at + right.len();
            edit.update_fields(part(0, end), "", false).unwrap();
            edit.delete_range(part(at, at + 1)).unwrap();
            let xml = main_part(&edit);
            assert!(!xml.contains("IF 1 = 1"), "{empty}: {xml}");
            let bytes = write_docx(edit.document()).unwrap();
            let mut again = EditSession::open(&bytes).unwrap();
            again.update_fields(part(0, end), "", false).unwrap();
            let caret = DocRange::collapsed(DocPos::new(0, at));
            assert_eq!(again.field_code(caret), None, "{empty}");
            let line = format!("{left}{right}");
            updated_both_ways(edit, &[&line], &[], &empty);
        }
    }
}

/// So does the deletion of the text around a field that shows nothing.
#[test]
fn a_field_without_a_result_goes_with_the_text_around_it() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        let body = paragraph(run("za") + &empty + &run("by"));
        let mut edit = EditSession::open(&file(&body)).unwrap();
        edit.delete_range(part(1, 3)).unwrap();
        assert!(!main_part(&edit).contains("IF 1 = 1"), "{empty}");
        updated_both_ways(edit, &["zy"], &[], &empty);
        let body = paragraph(run("a")) + &paragraph(run("b") + &empty) + &paragraph(run("c"));
        let mut edit = EditSession::open(&file(&body)).unwrap();
        let range = DocRange::new(DocPos::new(0, 1), DocPos::new(2, 0));
        edit.delete_range(range).unwrap();
        assert!(!main_part(&edit).contains("IF 1 = 1"), "{empty}");
        updated_both_ways(edit, &["ac"], &[], &empty);
    }
}

/// Text typed after other text was deleted there is where it was typed, and
/// text that replaces other text is where that was.
#[test]
fn a_field_without_a_result_keeps_its_place_among_new_text() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        let open = || {
            let body = paragraph(run("a") + &empty + &run("b"));
            EditSession::open(&file(&body)).unwrap()
        };
        let mut edit = open();
        edit.delete_range(part(1, 2)).unwrap();
        edit.insert_text(DocPos::new(0, 1), "c", None, false)
            .unwrap();
        updated_both_ways(edit, &["ac2"], &["2"], &empty);
        let mut edit = open();
        edit.replace_selection(part(1, 2), "c", None).unwrap();
        updated_both_ways(edit, &["a2c"], &["2"], &empty);
    }
}

/// It stays when its paragraph is joined to the one before.
#[test]
fn a_field_without_a_result_stays_when_paragraphs_are_joined() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        for (before, line) in [("b", "ab2c"), ("", "a2c")] {
            let second = text_run(before) + &empty + &run("c");
            let body = paragraph(run("a")) + &paragraph(second);
            let mut edit = EditSession::open(&file(&body)).unwrap();
            let range = DocRange::new(DocPos::new(0, 1), DocPos::new(1, 0));
            edit.delete_range(range).unwrap();
            updated_both_ways(edit, &[line], &["2"], &empty);
        }
    }
}

/// New text for a cell that has nothing but such a field goes before it.
#[test]
fn a_field_without_a_result_stays_in_a_cell_that_gets_text() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        let cells = [paragraph(empty.clone()), paragraph(run("y"))];
        let mut edit = EditSession::open(&file(&(tabled(&cells) + "<w:p/>"))).unwrap();
        edit.set_cell_text(0, 0, 0, "x").unwrap();
        let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        for mut edit in [edit, again] {
            let range = DocRange::new(DocPos::new(0, 0), DocPos::new(1, 0));
            edit.update_fields(range, "", false).unwrap();
            assert_eq!(all_text(&edit), ["x2", "y", ""], "{empty}");
        }
    }
}

/// A field the editor does not show, before a page break of its paragraph, was
/// not deleted: the file still has it when other text changes.
#[test]
fn a_field_that_is_not_shown_stays_in_the_file() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        let page = r#"<w:r><w:br w:type="page"/></w:r>"#;
        let body = paragraph(empty.clone() + page + &run("text"));
        let mut edit = EditSession::open(&file(&body)).unwrap();
        let last = edit.document().blocks.len() - 1;
        edit.insert_text(DocPos::new(last, 4), "s", None, false)
            .unwrap();
        let xml = main_part(&edit);
        assert_eq!(xml.matches("IF 1 = 1").count(), 1, "{empty}: {xml}");
    }
}

/// Text typed after a field at the end of a content control is in the control,
/// but not in the field.
#[test]
fn text_typed_after_a_field_stays_in_its_control() {
    let field = stored(r#"IF 1 = 1 "3" "x""#, "3");
    let control = format!("<w:sdt><w:sdtPr/><w:sdtContent>{field}</w:sdtContent></w:sdt>");
    let body = paragraph(control + &run("b"));
    let mut edit = EditSession::open(&file(&body)).unwrap();
    edit.insert_text(DocPos::new(0, 1), "c", None, false)
        .unwrap();
    let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
    for edit in [edit, again] {
        let Block::Paragraph(p) = &edit.document().blocks[0] else {
            panic!("a paragraph")
        };
        assert_eq!(edit.paragraph_text(0).unwrap(), "3cb");
        let typed = p.runs.iter().find(|r| r.text == "c").unwrap();
        assert_ne!(typed.format.control, 0);
        assert!(typed.format.field_code.is_none());
    }
}

/// This content in a content control.
fn controlled(content: &str) -> String {
    format!("<w:sdt><w:sdtPr/><w:sdtContent>{content}</w:sdtContent></w:sdt>")
}
/// A simple field with this content.
fn simple_field(code: &str, content: &str) -> String {
    let code = code.replace('"', "&quot;");
    format!(r#"<w:fldSimple w:instr="{code}">{content}</w:fldSimple>"#)
}

/// Text typed beside a field stays there and out of the field, also where one
/// content control is around all of it.
#[test]
fn text_typed_beside_a_field_in_one_control_keeps_its_place() {
    let (two, three) = (r#"IF 1 = 1 "2" "x""#, r#"IF 1 = 1 "3" "x""#);
    // Each field with its next result, and whether it shows one now.
    let mut fields: Vec<(String, &str, bool)> = vec![
        (stored(three, "3"), "3", true),
        (simple_field(three, &run("3")), "3", true),
        (stored(two, "3"), "2", true),
        (simple_field(two, &run("3")), "2", true),
    ];
    fields.extend(without_result(two).into_iter().map(|f| (f, "2", false)));
    for (field, result, shows) in fields {
        for update_first in [true, false] {
            for typed in ["c", "3"] {
                for after in [false, true] {
                    if after && !shows && !update_first {
                        // There is no place after it yet.
                        continue;
                    }
                    let body = paragraph(controlled(&(run("a") + &field + &run("b"))));
                    let mut edit = EditSession::open(&file(&body)).unwrap();
                    if update_first {
                        edit.update_fields(part(0, 2), "", false).unwrap();
                    }
                    let at = 1 + usize::from(after);
                    edit.insert_text(DocPos::new(0, at), typed, None, false)
                        .unwrap();
                    let line = match after {
                        true => format!("a{result}{typed}b"),
                        false => format!("a{typed}{result}b"),
                    };
                    let name = format!("{field} updated first: {update_first}");
                    let xml = main_part(&edit);
                    assert_eq!(xml.matches("<w:sdt>").count(), 1, "{name}: {xml}");
                    updated_both_ways(edit, &[&line], &[result], &name);
                }
            }
        }
    }
}

/// A field without a run, in something else without one, is written once.
#[test]
fn a_field_without_a_run_in_a_control_is_not_doubled() {
    let field = r#"<w:fldSimple w:instr="FILENAME"/>"#;
    let tag = format!(r#"<w:smartTag w:element="t">{field}</w:smartTag>"#);
    for (around, name) in [(controlled(field), "<w:sdt>"), (tag, "<w:smartTag ")] {
        let body = paragraph(run("a") + &around + &run("b"));
        let once = |edit: &EditSession, step: &str| {
            let xml = main_part(edit);
            assert_eq!(xml.matches("FILENAME").count(), 1, "{step}: {xml}");
            assert_eq!(xml.matches(name).count(), 1, "{step}: {xml}");
        };
        let mut edit = EditSession::open(&file(&body)).unwrap();
        edit.insert_text(DocPos::new(0, 2), "c", None, false)
            .unwrap();
        once(&edit, "edited");
        let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        for mut edit in [edit, again] {
            assert_eq!(edit.paragraph_text(0).unwrap(), "abc");
            edit.update_fields(part(0, 3), "x", false).unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), "axbc");
            once(&edit, "updated");
            let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
            assert_eq!(again.paragraph_text(0).unwrap(), "axbc");
        }
    }
}

/// A bookmark in a simple field stays when the result is deleted, and the
/// field does not stay around it.
#[test]
fn a_bookmark_stays_without_the_deleted_field_around_it() {
    let code = r#"IF 1 = 1 "2" "x""#;
    for result in ["", "3"] {
        for control in [false, true] {
            let marks = format!(
                r#"<w:bookmarkStart w:id="1" w:name="B"/>{}<w:bookmarkEnd w:id="1"/>"#,
                text_run(result)
            );
            let mut field = simple_field(code, &marks);
            if control {
                field = controlled(&field)
            }
            let body = paragraph(run("a") + &field + &run("b"));
            let mut edit = EditSession::open(&file(&body)).unwrap();
            let end = edit.paragraph_text(0).unwrap().len();
            edit.update_fields(part(0, end), "", false).unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), "a2b");
            let xml = main_part(&edit);
            assert_eq!(xml.matches("<w:fldSimple").count(), 1, "{xml}");
            edit.delete_range(part(1, 2)).unwrap();
            let xml = main_part(&edit);
            assert!(!xml.contains("fldSimple"), "{xml}");
            assert_eq!(xml.matches(r#"w:name="B""#).count(), 1, "{xml}");
            assert_eq!(xml.matches("<w:bookmarkEnd").count(), 1, "{xml}");
            let controls = usize::from(control);
            assert_eq!(xml.matches("<w:sdt>").count(), controls, "{xml}");
            updated_both_ways(edit, &["ab"], &[], &field);
        }
    }
}

/// A copy of a field without a result is a field of its own in the file.
#[test]
fn a_copy_of_a_field_without_a_result_is_saved() {
    for empty in without_result(r#"IF 1 = 1 "2" "x""#) {
        let body = paragraph(run("a") + &empty + &run("b")) + &paragraph(run("c"));
        let mut edit = EditSession::open(&file(&body)).unwrap();
        // The same run twice.
        let mut doc = edit.document().clone();
        let Block::Paragraph(p) = &mut doc.blocks[0] else {
            panic!("a paragraph")
        };
        let field = p.runs.iter().find(|r| r.text.is_empty()).unwrap().clone();
        p.runs.push(field);
        let twice = EditSession::open(&write_docx(&doc).unwrap()).unwrap();
        updated_both_ways(twice, &["a2b2", "c"], &["2", "2"], &empty);
        // Pasted, as text that is not of this file any more.
        let mut blocks = vec![edit.document().blocks[0].clone()];
        let Block::Paragraph(p) = &mut blocks[0] else {
            panic!("a paragraph")
        };
        for r in &mut p.runs {
            r.format.run = 0;
            r.format.control = 0;
            r.format.simple_field = 0;
            r.format.complex_field = 0;
        }
        let end = DocRange::collapsed(DocPos::new(1, 1));
        edit.paste_blocks(end, blocks).unwrap();
        updated_both_ways(edit, &["a2b", "ca2b"], &["2", "2"], &empty);
    }
}

/// Two fields with the same instruction side by side in one content control are
/// two fields: each gets its own result, in one step.
#[test]
fn equal_simple_fields_in_one_control_are_updated_each() {
    let two = |code: &str, content: &str| {
        let field = match content {
            "" => format!(r#"<w:fldSimple w:instr="{code}"/>"#),
            _ => simple_field(code, content),
        };
        paragraph(run("a") + &controlled(&field.repeat(2)) + &run("b"))
    };
    let pages = format!("{NEXT}{PLACE}");
    let there = r"PAGEREF There \h";
    for (code, rest, lines, results) in [
        ("SEQ Figure", "", vec!["a12b"], ["1", "2"]),
        (there, pages.as_str(), vec!["a22b", "place"], ["2", "2"]),
    ] {
        for stored in ["", "9"] {
            let name = format!("{code} {stored}");
            let bytes = file(&(two(code, &text_run(stored)) + rest));
            let mut edit = EditSession::open(&bytes).unwrap();
            let before = all_text(&edit);
            let first = format!("a{stored}{stored}b");
            assert_eq!(before[0], first, "{name}");
            edit.update_fields(part(0, first.len()), "", false).unwrap();
            assert_eq!(all_text(&edit), lines, "{name}");
            let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
            assert_eq!(all_text(&again), lines, "saved {name}");
            // Both of them go back at once.
            assert!(edit.undo(), "{name}");
            assert_eq!(all_text(&edit), before, "{name}");
            assert!(!edit.undo(), "{name}");
            updated_both_ways(edit, &lines, &results, &name);
        }
    }
    // The pages that are only read have both numbers too.
    let bytes = file(&(two(there, &run("9")) + &pages));
    let pages = nosos_core::layout(&nosos_core::parse(&bytes).unwrap()).unwrap();
    assert!(pages[0].text.contains("a22b"), "{}", pages[0].text);
}

/// A picture of one pixel, in a run.
const PICTURE: &str = r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="127000" cy="127000"/><wp:docPr id="1" name="Picture"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:embed="rIdPicture"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
/// A file with this text, and with the data of that picture.
fn illustrated(body: &str) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0,
        0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44,
        0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x89, 0x99,
        0x3d, 0x1d, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let relation = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdPicture" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#;
    let mut parts: Vec<(String, Vec<u8>)> = vec![
        ("word/_rels/document.xml.rels".into(), relation.into()),
        ("word/media/image1.png".into(), PNG.to_vec()),
    ];
    let mut plain = zip::ZipArchive::new(Cursor::new(file(body))).unwrap();
    for name in ["[Content_Types].xml", "_rels/.rels", "word/document.xml"] {
        let mut text = String::new();
        let mut part = plain.by_name(name).unwrap();
        part.read_to_string(&mut text).unwrap();
        let kind = r#"<Default Extension="png" ContentType="image/png"/></Types>"#;
        parts.push((name.into(), text.replace("</Types>", kind).into()))
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&data).unwrap()
    }
    zip.finish().unwrap().into_inner()
}

/// What is beside a picture in a control, a link or a tracked insertion is
/// saved once, and the picture stays.
#[test]
fn a_field_without_a_result_beside_a_picture_is_saved_once() {
    let field = r#"<w:fldSimple w:instr="FILENAME"/>"#;
    let link = |content: &str| format!(r#"<w:hyperlink w:anchor="There">{content}</w:hyperlink>"#);
    let inserted = |content: &str| {
        format!(r#"<w:ins w:id="7" w:author="A" w:date="2026-01-01T00:00:00Z">{content}</w:ins>"#)
    };
    // The text around the picture, which has none itself.
    let text = |edit: &EditSession| edit.paragraph_text(0).unwrap().replace('\u{fffc}', "");
    let once = |edit: &EditSession, step: &str| {
        let xml = main_part(edit);
        assert_eq!(xml.matches("<w:fldSimple").count(), 1, "{step}: {xml}");
        assert_eq!(xml.matches("FILENAME").count(), 1, "{step}: {xml}");
        assert_eq!(xml.matches("<w:drawing").count(), 1, "{step}: {xml}");
        let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        for edit in [edit, &again] {
            let Block::Paragraph(p) = &edit.document().blocks[0] else {
                panic!("a paragraph")
            };
            let pictures = p.runs.iter().filter_map(|r| r.picture.as_ref());
            let shown: Vec<bool> = pictures.map(|p| p.data.is_some()).collect();
            assert_eq!(shown, [true], "{step}: {xml}");
        }
        assert_eq!(text(&again), text(edit), "{step}: {xml}");
        again
    };
    let word = run("w");
    for (content, before, after) in [
        (format!("{PICTURE}{field}"), "cab", "caxb"),
        (format!("{field}{PICTURE}"), "cab", "caxb"),
        (format!("{PICTURE}{word}{field}"), "cawb", "cawxb"),
        (format!("{PICTURE}{field}{word}"), "cawb", "caxwb"),
    ] {
        for around in [controlled(&content), link(&content), inserted(&content)] {
            let body = paragraph(run("a") + &around + &run("b"));
            let bytes = illustrated(&body);
            // An edit elsewhere in the paragraph.
            let mut edit = EditSession::open(&bytes).unwrap();
            edit.insert_text(DocPos::new(0, 0), "c", None, false)
                .unwrap();
            assert_eq!(text(&edit), before, "{around}");
            let again = once(&edit, "edited");
            for mut edit in [edit, again] {
                let end = edit.paragraph_text(0).unwrap().len();
                edit.update_fields(part(0, end), "x", false).unwrap();
                assert_eq!(text(&edit), after, "{around}");
                once(&edit, "updated");
            }
        }
    }
}

/// A field without a result at the start of what a table is pasted over stays
/// in front of the table.
#[test]
fn a_field_without_a_result_stays_before_a_pasted_table() {
    let with_text = |text: &str| nosos_core::Paragraph {
        runs: vec![nosos_core::Run {
            text: text.into(),
            format: Default::default(),
            picture: None,
        }],
        ..Default::default()
    };
    let table = || {
        Block::Table(vec![vec![nosos_core::Cell {
            paragraphs: vec![with_text("cell")],
            span: 1,
            rows: 1,
            ..Default::default()
        }]])
    };
    // Nothing can be pasted as blocks into a paragraph with a simple field.
    let fields = without_result(r#"IF 1 = 1 "2" "x""#);
    for empty in fields.iter().filter(|f| f.contains("fldChar")) {
        let open = |body: String| EditSession::open(&file(&paragraph(body))).unwrap();
        let mut edit = open(empty.clone() + &run("abc"));
        edit.paste_blocks(part(0, 1), vec![table()]).unwrap();
        assert_eq!(all_text(&edit), ["", "cell", "bc"], "{empty}");
        updated_both_ways(edit, &["2", "cell", "bc"], &["2"], empty);
        // Beside text it stays there as before.
        let mut edit = open(run("a") + empty + &run("bc"));
        edit.paste_blocks(part(1, 2), vec![table()]).unwrap();
        updated_both_ways(edit, &["a2", "cell", "c"], &["2"], empty);
        // A pasted paragraph is joined to it, without an empty line.
        let mut edit = open(empty.clone() + &run("abc"));
        let text = Block::Paragraph(Box::new(with_text("new")));
        edit.paste_blocks(part(0, 1), vec![text]).unwrap();
        updated_both_ways(edit, &["2newbc"], &["2"], empty);
        // The number of a pasted item stays in front of all of its text.
        let mut edit = open(empty.clone() + &run("abc"));
        let mut item = with_text("new");
        item.format.list = "decimal".into();
        let item = Block::Paragraph(Box::new(item));
        edit.paste_blocks(part(0, 1), vec![item]).unwrap();
        edit.update_fields(part(0, 9), "", false).unwrap();
        let again = EditSession::open(&write_docx(edit.document()).unwrap()).unwrap();
        for edit in [edit, again] {
            let Block::Paragraph(p) = &edit.document().blocks[0] else {
                panic!("a paragraph")
            };
            let marks: Vec<bool> = p.runs.iter().map(|r| r.format.generated_marker).collect();
            assert!(
                marks[0] && !marks[1..].contains(&true),
                "{empty}: {marks:?}"
            );
            let own = p.runs[1..].iter().map(|r| r.text.as_str());
            assert_eq!(own.collect::<String>(), "2newbc", "{empty}");
        }
    }
}
