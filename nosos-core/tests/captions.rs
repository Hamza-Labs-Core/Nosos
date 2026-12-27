// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::{EditSession, TextMatch},
    write::{write_docx, write_odt},
};

#[test]
fn independent_sequences_and_undo() {
    let mut e = EditSession::new_blank(false);
    e.caption(0, false, "Figure").unwrap();
    e.caption(1, false, "Table").unwrap();
    e.caption(0, true, "Figure").unwrap();
    assert_eq!(e.paragraph_text(0).unwrap(), "Figure 1");
    assert_eq!(e.paragraph_text(2).unwrap(), "Figure 2");
    assert_eq!(e.paragraph_text(3).unwrap(), "Table 1");
    assert!(e.undo());
    assert_eq!(e.paragraph_text(1).unwrap(), "Figure 1");
    assert!(e.redo());
    assert!(e.caption(0, true, "bad \\r").is_err());
}

#[test]
fn live_links_and_lists_after_two_saves() {
    for save in [write_docx, write_odt] {
        let mut e = EditSession::new_blank(true);
        e.caption(0, false, "شكل").unwrap();
        let place = e
            .link_places()
            .into_iter()
            .find(|p| p.title == "شكل ١")
            .unwrap();
        e.set_link(
            &[TextMatch {
                at: (0, None),
                start: 0,
                end: 0,
            }],
            Some(&place.title),
            None,
            Some(&place),
        )
        .unwrap();
        e.figure_list(1, "شكل").unwrap();
        let mut e = EditSession::open(&save(e.document()).unwrap()).unwrap();
        e.caption(1, true, "شكل").unwrap();
        assert_eq!(e.paragraph_text(0).unwrap(), "شكل ٢");
        assert!(e.paragraph_text(3).unwrap().contains("شكل ٢"));
        let mut e = EditSession::open(&save(e.document()).unwrap()).unwrap();
        e.update_references().unwrap();
        assert_eq!(e.paragraph_text(0).unwrap(), "شكل ٢");
        assert!(e.link_at((0, None), 0).is_some());
    }
}

fn xml(bytes: &[u8], part: &str) -> String {
    use std::io::{Cursor, Read};
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    archive
        .by_name(part)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn fields_survive_an_edit_in_an_existing_package() {
    let bytes = write_docx(EditSession::new_blank(false).document()).unwrap();
    let mut e = EditSession::open(&bytes).unwrap();
    let end = e.caption(0, false, "Figure").unwrap();
    e.insert_text(end, " — Forecast", None, false).unwrap();
    e.figure_list(1, "Figure").unwrap();
    let place = e
        .link_places()
        .into_iter()
        .find(|p| p.title == "Figure 1")
        .unwrap();
    e.set_link(
        &[TextMatch {
            at: (0, None),
            start: 0,
            end: 0,
        }],
        Some(&place.title),
        None,
        Some(&place),
    )
    .unwrap();
    let bytes = write_docx(e.document()).unwrap();
    let source = xml(&bytes, "word/document.xml");
    for code in [
        "SEQ Figure",
        "REF _NososCaption",
        r"TOC \c",
        r"\h",
        "bookmarkStart",
        "bookmarkEnd",
    ] {
        assert!(source.contains(code), "{source}");
    }
    let mut e = EditSession::open(&bytes).unwrap();
    e.caption(1, true, "Figure").unwrap();
    let bytes = write_docx(e.document()).unwrap();
    let e = EditSession::open(&bytes).unwrap();
    assert_eq!(e.paragraph_text(0).unwrap(), "Figure 2");
    assert!(e.paragraph_text(3).unwrap().contains("Figure 2 — Forecast"));
    let odt = xml(&write_odt(e.document()).unwrap(), "content.xml");
    for tag in [
        "text:sequence ",
        "text:bookmark-ref ",
        "text:illustration-index ",
        "text:bookmark-start ",
    ] {
        assert!(odt.contains(tag), "{odt}");
    }
}

#[test]
fn list_filters_by_label_and_refreshes_descriptions() {
    let mut e = EditSession::new_blank(false);
    e.figure_list(0, "Plate").unwrap();
    assert_eq!(e.paragraph_text(1).unwrap(), "—");
    let end = e.caption(1, false, "Plate").unwrap();
    e.caption(2, false, "Table").unwrap();
    e.insert_text(end, " A", None, false).unwrap();
    e.update_references().unwrap();
    assert_eq!(e.paragraph_text(1).unwrap(), "Plate 1 A");
    let revision = e.revision();
    e.update_references().unwrap();
    assert_eq!(e.revision(), revision);
    assert!(e.undo());
    assert_eq!(e.paragraph_text(1).unwrap(), "Plate 1");
    assert!(e.redo());
    assert_eq!(e.paragraph_text(1).unwrap(), "Plate 1 A");
}

#[test]
fn caption_and_document_fields_share_instructions_and_numbering() {
    use nosos_core::edit::{DocPos, DocRange};
    let mut edit = EditSession::new_blank(false);
    let end = edit.caption(0, true, "Figure").unwrap();
    let caret = DocRange::collapsed(end);
    assert_eq!(
        edit.field_code(caret).as_deref(),
        Some(r"SEQ Figure \* ARABIC")
    );
    edit.insert_document_field(DocPos::new(1, 0), "SEQ Figure", "", false)
        .unwrap();
    assert_eq!(edit.paragraph_text(1).unwrap(), "2");
    edit.figure_list(1, "Figure").unwrap();
    for save in [write_docx, write_odt] {
        let bytes = save(edit.document()).unwrap();
        let mut reopened = EditSession::open(&bytes).unwrap();
        reopened.update_references().unwrap();
        assert_eq!(
            reopened.field_code(caret).as_deref(),
            Some(r"SEQ Figure \* ARABIC")
        );
        let docx = write_docx(reopened.document()).unwrap();
        let source = xml(&docx, "word/document.xml");
        assert_eq!(source.matches("SEQ Figure").count(), 2);
        assert_eq!(source.matches(r"TOC \c").count(), 1);
    }
}
