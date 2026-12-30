// SPDX-License-Identifier: MPL-2.0
//! What an RTF file would not keep of a document is known before it is
//! written, and nothing is said of a document it keeps whole.
use nosos_core::{
    edit::EditSession,
    parse,
    rtf::{self, rtf_losses, RtfLoss},
    Block, Document, ListStyle, Paragraph, Script,
};
use std::io::{Cursor, Write};

#[path = "support/rich.rs"]
mod rich;

/// Nothing is lost.
const NONE: [RtfLoss; 0] = [];

fn first(doc: &mut Document) -> &mut Paragraph {
    let Some(Block::Paragraph(p)) = doc.blocks.first_mut() else {
        panic!("expected a paragraph")
    };
    p
}
fn cell(doc: &mut Document) -> &mut nosos_core::Cell {
    let table = doc.blocks.iter_mut().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    &mut table.unwrap()[0][0]
}

#[test]
fn a_report_loses_each_thing_that_rtf_has_no_place_for() {
    let doc = parse(&rich::report()).unwrap();
    assert_eq!(
        rtf_losses(&doc),
        [
            RtfLoss::Headers,
            RtfLoss::Fields,
            RtfLoss::Notes,
            RtfLoss::Comments,
            RtfLoss::Changes,
            RtfLoss::Drawings,
            RtfLoss::Equations,
        ]
    );
    // It is true of the file: read again, it has nothing left to lose.
    let read = parse(&rtf::write(&doc).unwrap()).unwrap();
    assert_eq!(rtf_losses(&read), NONE);
    let text = EditSession::from_document(read).full_text();
    assert!(!text.contains("canary"), "{text}");
}

#[test]
fn each_thing_is_named_alone() {
    use rich::*;
    for (body, parts, lost) in [
        (HEADED, &[HEADER_PART][..], RtfLoss::Headers),
        (PAGE, &[], RtfLoss::Fields),
        (CONTENTS, &[], RtfLoss::Fields),
        (REFERENCE, &[], RtfLoss::Fields),
        (FOOTNOTE, &[FOOTNOTES_PART], RtfLoss::Notes),
        (ENDNOTE, &[ENDNOTES_PART], RtfLoss::Notes),
        (COMMENT, &[COMMENTS_PART], RtfLoss::Comments),
        (CHANGES, &[], RtfLoss::Changes),
        (FLOATING, &[], RtfLoss::Drawings),
        (SHAPE, &[], RtfLoss::Drawings),
        (EQUATION, &[], RtfLoss::Equations),
    ] {
        let doc = parse(&docx(&format!("{PLAIN}{body}"), parts)).unwrap();
        assert_eq!(rtf_losses(&doc), [lost], "{body}");
    }
}

#[test]
fn what_is_made_in_the_editor_counts_as_well() {
    let look: [(fn(&mut Document), RtfLoss); 14] = [
        (|d| first(d).runs[0].format.control = 1, RtfLoss::Forms),
        (
            |d| first(d).runs[0].format.link = Some("https://example.org".into()),
            RtfLoss::Links,
        ),
        (|d| d.section.columns = Some(2), RtfLoss::Layout),
        (
            |d| std::mem::swap(&mut d.section.width, &mut d.section.height),
            RtfLoss::Layout,
        ),
        (|d| d.sections.push((1, d.section.clone())), RtfLoss::Layout),
        (|d| first(d).format.page_break = true, RtfLoss::Layout),
        (|d| first(d).format.heading = 1, RtfLoss::Headings),
        (
            |d| {
                let mut list = ListStyle::default();
                list.levels[0].format = "upperRoman".into();
                list.levels[0].text = "%1.".into();
                d.lists.insert("7".into(), list);
                first(d).format.list = "7".into()
            },
            RtfLoss::Lists,
        ),
        (|d| cell(d).fill = Some([9, 9, 9]), RtfLoss::Tables),
        (|d| cell(d).span = 2, RtfLoss::Tables),
        (|d| cell(d).mirrored = true, RtfLoss::Tables),
        (|d| first(d).runs[0].format.hidden = true, RtfLoss::Hidden),
        (|d| first(d).runs[0].format.caps = true, RtfLoss::Formatting),
        (
            |d| first(d).runs[0].format.script = Script::Above,
            RtfLoss::Formatting,
        ),
    ];
    let simple = parse(&rich::docx(rich::SIMPLE, &[])).unwrap();
    for (n, (change, lost)) in look.into_iter().enumerate() {
        let mut doc = simple.clone();
        change(&mut doc);
        assert_eq!(rtf_losses(&doc), [lost], "{n}");
        let read = parse(&rtf::write(&doc).unwrap()).unwrap();
        assert_eq!(rtf_losses(&read), NONE, "{n}");
    }
}

#[test]
fn macros_are_named() {
    let bytes = rich::docx(rich::PLAIN, &[]);
    let mut zip = zip::ZipWriter::new_append(Cursor::new(bytes)).unwrap();
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("word/vbaProject.bin", stored).unwrap();
    zip.write_all(b"opaque project").unwrap();
    let doc = parse(&zip.finish().unwrap().into_inner()).unwrap();
    assert_eq!(rtf_losses(&doc), [RtfLoss::Macros]);
}

#[test]
fn a_simple_document_loses_nothing() {
    let mut simple = parse(&rich::docx(rich::SIMPLE, &[])).unwrap();
    assert_eq!(rtf_losses(&simple), NONE);
    // A header with nothing in it is no loss, and neither is a Letter page.
    let mut empty = Paragraph::clone(first(&mut simple));
    empty.runs.clear();
    simple.header.push(empty);
    (simple.section.width, simple.section.height) = (612., 792.);
    assert_eq!(rtf_losses(&simple), NONE);
    for rtl in [false, true] {
        assert_eq!(rtf_losses(EditSession::new_blank(rtl).document()), NONE);
    }
    // Neither do lists, cells and pictures in the line, as RTF has them.
    let read = parse(br"{\rtf1\pard\ls1{\listtext\bullet\tab}item\par\pard\ls2{\listtext 1.\tab}number\par\trowd\cellx1440\cellx4320\pard\intbl A\cell\pard\intbl B\cell\row\pard{\pict\pngblip\picwgoal720\pichgoal360 89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c020000000b4944415478da6364f80f00010501012718e3660000000049454e44ae426082}\par}").unwrap();
    assert_eq!(rtf_losses(&read), NONE);
}
