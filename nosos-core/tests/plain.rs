// SPDX-License-Identifier: MPL-2.0
//! The safety net under saving: a document its own file refuses is still
//! written, as a new file.
use nosos_core::{
    edit::{DocPos, EditSession, PageField, StoryAt, EVERY},
    parse,
    plain::{plain_copy, Lost},
    write::write_docx,
    Block, Document, Section,
};

/// A document from a file, with something in it the file cannot take.
fn refused(edit: &EditSession) -> Document {
    let bytes = write_docx(edit.document()).unwrap();
    let mut doc = parse(&bytes).unwrap();
    let end = doc.blocks.len();
    // An end of a section that the file does not know of.
    doc.sections.push((end, Section::default()));
    assert!(write_docx(&doc).is_err());
    doc
}
fn text(doc: &Document) -> String {
    EditSession::from_document(doc.clone()).full_text()
}

#[test]
fn the_text_the_tables_and_the_headers_are_kept() {
    let mut edit = EditSession::new_blank(true);
    edit.insert_text(DocPos::new(0, 0), "تقرير سنوي", None, false)
        .unwrap();
    edit.insert_table(0, 2, 2).unwrap();
    let place = StoryAt {
        section: 0,
        header: false,
        which: EVERY,
    };
    let (name, story) = edit.open_story(place, 1, 1).unwrap();
    let mut own = EditSession::from_document(story.doc.clone());
    own.insert_text(DocPos::new(0, 0), "صفحة ", None, false)
        .unwrap();
    own.insert_page_field(DocPos::new(0, "صفحة ".len()), PageField::Page, "1")
        .unwrap();
    edit.put_story(place, name, &story, own.document().clone())
        .unwrap();
    let doc = refused(&edit);
    let copy = plain_copy(&doc).unwrap();
    assert_eq!(copy.lost, [Lost::Styles]);
    let read = parse(&copy.bytes).unwrap();
    assert!(text(&read).contains("تقرير سنوي"));
    assert!(read.blocks.iter().any(|b| matches!(b, Block::Table(_))));
    let footer = read.section.footers[0].as_ref().unwrap();
    let runs = || read.running[footer].iter().flat_map(|p| &p.runs);
    let shown: String = runs().map(|r| r.text.as_str()).collect();
    assert_eq!(shown, "صفحة 1");
    assert!(runs().any(|r| r.format.field == Some(PageField::Page)));
    // It is a file like any other: it is edited and saved.
    let mut edit = EditSession::from_document(read);
    edit.insert_text(DocPos::new(0, 0), "نسخة ", None, false)
        .unwrap();
    write_docx(edit.document()).unwrap();
}

#[test]
fn what_is_left_out_is_named() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "Body", None, false)
        .unwrap();
    let mut doc = refused(&edit);
    doc.has_revisions = true;
    doc.undrawn = true;
    let note = |text: &str| {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), text, None, false)
            .unwrap();
        match &edit.document().blocks[0] {
            Block::Paragraph(p) => (**p).clone(),
            _ => unreachable!(),
        }
    };
    doc.footnotes.push(note("A note"));
    doc.comments.push(note("A comment"));
    let copy = plain_copy(&doc).unwrap();
    assert_eq!(
        copy.lost,
        [Lost::Notes, Lost::Changes, Lost::Drawings, Lost::Styles]
    );
    let read = text(&parse(&copy.bytes).unwrap());
    for part in ["Body", "A note", "A comment"] {
        assert!(read.contains(part), "{read}");
    }
    for lost in copy.lost {
        assert_eq!(Lost::from_name(lost.name()), Some(lost));
    }
    // Part of the text was never read: a copy would pass for all of it.
    doc.truncated = true;
    assert!(plain_copy(&doc).is_err());
}
