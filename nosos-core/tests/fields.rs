// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::{DocPos, DocRange, EditSession},
    write::write_docx,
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
