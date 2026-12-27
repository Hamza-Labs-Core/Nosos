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
