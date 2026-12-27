// SPDX-License-Identifier: MPL-2.0
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, DocRange, EditSession, ParaFormatPatch},
    layout,
    write::{write_docx, write_odt},
    Item,
};
use std::{
    io::{Cursor, Read},
    sync::atomic::AtomicBool,
};

fn part(bytes: &[u8], name: &str) -> String {
    let mut text = String::new();
    zip::ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn contents_paginate_link_and_refresh_in_both_formats() {
    for rtl in [true, false] {
        let mut e = EditSession::new_blank(rtl);
        e.insert_text(DocPos::new(0, 0), "Chapter", None, false)
            .unwrap();
        e.apply_paragraph_format(
            0,
            0,
            &ParaFormatPatch {
                heading: Some(2),
                page_break: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        e.set_bookmark("Part", Some(((0, None), 3))).unwrap();
        e.table_of_contents(0, true).unwrap();
        assert_eq!(e.link_position("Part"), Some(((2, None), 3)));
        assert_eq!(
            e.paragraph_text(0).unwrap(),
            if rtl {
                "المحتويات"
            } else {
                "Contents"
            }
        );
        assert!(e
            .paragraph_text(1)
            .unwrap()
            .ends_with(if rtl { "\t٢" } else { "\t2" }));
        let pages = layout(e.document()).unwrap();
        assert!(pages[0].items.iter().any(|i| matches!(i, Item::Leader(..))));
        assert!(pages[0]
            .items
            .iter()
            .any(|i| matches!(i,Item::Link(_,url) if url.starts_with("#_NososToc"))));
        nosos_render::render_checked(&pages[0], 1., &AtomicBool::new(false)).unwrap();
        let word = write_docx(e.document()).unwrap();
        let xml = part(&word, "word/document.xml");
        assert!(
            xml.contains(r#"TOC \o "1-3" \h \z \u"#)
                && xml.contains("bookmarkStart")
                && xml.contains("hyperlink")
        );
        let odt = write_odt(e.document()).unwrap();
        assert!(part(&odt, "content.xml").contains("text:table-of-content"));
        for bytes in [&word, &odt] {
            let mut reopened = EditSession::open(bytes).unwrap();
            reopened
                .insert_text(DocPos::new(2, 0), "New ", None, false)
                .unwrap();
            reopened.table_of_contents(0, false).unwrap();
            assert!(reopened.paragraph_text(1).unwrap().contains("New Chapter"));
            assert_eq!(reopened.link_position("Part"), Some(((2, None), 7)));
            assert_eq!(reopened.link_target("_NososToc1"), Some((2, None)));
        }
    }
}

#[test]
fn notes_follow_their_citations_and_survive_undo_and_export() {
    let mut e = EditSession::new_blank(true);
    let first = DocPos::new(0, 0);
    e.insert_text(first, "AB", None, false).unwrap();
    e.footnote(DocPos::new(0, 2), "later", false).unwrap();
    e.footnote(first, "earlier", false).unwrap();
    assert_eq!(e.paragraph_text(0).unwrap(), "١AB٢");
    let pages = layout(e.document()).unwrap();
    assert!(pages[0].text.contains("earlier") && pages[0].text.contains("later"));
    nosos_render::render_checked(&pages[0], 1., &AtomicBool::new(false)).unwrap();
    e.delete_range(DocRange::new(first, DocPos::new(0, "١".len())))
        .unwrap();
    assert_eq!(e.paragraph_text(0).unwrap(), "AB١");
    assert!(e.undo());
    assert_eq!(e.paragraph_text(0).unwrap(), "١AB٢");
    assert!(e.redo());
    let word = write_docx(e.document()).unwrap();
    assert!(part(&word, "word/document.xml").contains("footnoteReference"));
    let notes = part(&word, "word/footnotes.xml");
    assert!(notes.contains("later") && !notes.contains("earlier") && notes.contains("w:separator"));
    let odt = write_odt(e.document()).unwrap();
    assert!(part(&odt, "content.xml").contains(r#"text:note-class="footnote""#));
    for save in [write_docx, write_odt] {
        let bytes = save(e.document()).unwrap();
        let mut reopened = EditSession::open(&bytes).unwrap();
        let at = DocPos::new(0, 2);
        assert_eq!(reopened.footnote_at(at).unwrap().1, "later");
        reopened.footnote(at, "edited", true).unwrap();
        let saved = save(reopened.document()).unwrap();
        assert_eq!(
            EditSession::open(&saved)
                .unwrap()
                .footnote_at(at)
                .unwrap()
                .1,
            "edited"
        );
    }
}

#[test]
fn bookmark_after_arabic_note_tracks_displayed_citation_width() {
    let mut edit = EditSession::new_blank(true);
    edit.insert_text(DocPos::new(0, 0), "ABC", None, false)
        .unwrap();
    edit.set_bookmark("Part", Some(((0, None), 2))).unwrap();
    edit.footnote(DocPos::new(0, 1), "Note", false).unwrap();
    for save in [write_docx, write_odt] {
        let reopened = EditSession::open(&save(edit.document()).unwrap()).unwrap();
        assert_eq!(
            reopened.link_position("Part"),
            Some(((0, None), "A١B".len()))
        );
    }
}
