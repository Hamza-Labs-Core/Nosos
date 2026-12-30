// SPDX-License-Identifier: MPL-2.0
//! Documents of 20,000 to 30,000 paragraphs open, are laid out, edited and
//! saved in full, for as long as their parts are within the size limits.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, EditSession},
    layout, parse,
    write::{write_docx, write_odt},
    Block, Document, DocumentLayout, PageField, Paragraph, Run, TruncationKind,
};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

/// The most bytes one part of a package may have.
const PART: usize = 24 * 1024 * 1024;

fn pack(name: &str, xml: &str) -> Vec<u8> {
    assert!(xml.len() < PART, "the fixture itself is too large");
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
    )
    .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

fn word(count: usize, paragraph: fn(usize) -> String) -> Vec<u8> {
    let body: String = (0..count).map(paragraph).collect();
    pack(
        "word/document.xml",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
        ),
    )
}

/// About ninety nodes in under a thousand bytes, as Word writes text whose
/// formatting changes from word to word.
fn dense(i: usize) -> String {
    let runs: String = ["Row", " of", " many", " small", " runs", " with"]
        .iter()
        .map(|s| (*s).to_owned())
        .chain([format!(" number {i}")])
        .map(|text| {
            format!(
                r#"<w:r><w:rPr><w:b/><w:bCs/><w:i/><w:iCs/><w:noProof/><w:strike/><w:snapToGrid/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
            )
        })
        .collect();
    format!(
        "<w:p><w:pPr><w:widowControl/><w:kinsoku/><w:wordWrap/><w:overflowPunct/><w:topLinePunct/><w:autoSpaceDE/><w:autoSpaceDN/><w:adjustRightInd/><w:contextualSpacing/><w:mirrorIndents/><w:snapToGrid/></w:pPr>{runs}</w:p>"
    )
}

/// Few nodes, but the revision numbers and languages Word adds everywhere.
fn revised(i: usize) -> String {
    let run = |text: &str| {
        format!(
            r#"<w:r w:rsidRPr="00A1B2C3"><w:rPr><w:lang w:val="en-GB"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
        )
    };
    format!(
        r#"<w:p w:rsidR="00A1B2C3" w:rsidRDefault="00A1B2C3" w:rsidP="00D4E5F6"><w:pPr><w:spacing w:after="0"/><w:rPr><w:lang w:val="en-GB"/></w:rPr></w:pPr>{}{}</w:p>"#,
        run("An ordinary line of a report, "),
        run(&format!("number {i}"))
    )
}

fn open_document(count: usize) -> Vec<u8> {
    let body: String = (0..count)
        .map(|i| {
            let spans: String = (0..12)
                .map(|k| {
                    let style = 1 + k % 2;
                    format!(r#"<text:span text:style-name="T{style}">w{k} </text:span>"#)
                })
                .collect();
            format!(r#"<text:p text:style-name="P1">{spans}number {i}</text:p>"#)
        })
        .collect();
    pack(
        "content.xml",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" office:version="1.3"><office:automatic-styles><style:style style:name="P1" style:family="paragraph"/><style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style><style:style style:name="T2" style:family="text"><style:text-properties fo:font-style="italic"/></style:style></office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
        ),
    )
}

/// Open the file, change its first and last paragraph on their pages, save it
/// into its own package and read that back.
fn edits_and_saves(bytes: &[u8], count: usize, save: fn(&Document) -> nosos_core::Result<Vec<u8>>) {
    let doc = parse(bytes).unwrap();
    assert!(!doc.incomplete(), "{} of {count} read", doc.blocks.len());
    assert_eq!(doc.blocks.len(), count);

    let mut pages = DocumentLayout::new(&doc, true).unwrap();
    assert!(pages.ensure_page(&doc, 0).unwrap());
    assert!(!pages.is_finished());
    let mut edit = EditSession::from_document(doc);
    edit.insert_text(DocPos::new(0, 0), "FIRST ", None, false)
        .unwrap();
    pages
        .apply_edit(edit.document(), edit.last_change(), 0)
        .unwrap();
    assert!(!pages.layout_stopped());
    assert!(!pages.is_finished(), "one edit laid out the whole document");
    assert!(pages.pages()[0].text.starts_with("FIRST "));

    pages.ensure_all(edit.document()).unwrap();
    assert!(pages.is_finished() && !pages.layout_stopped());
    let last = count - 1;
    let (page, _) = pages.find_first_line_of_block(last).unwrap();
    let end = edit.paragraph_text(last).unwrap().len();
    edit.insert_text(DocPos::new(last, end), " LAST", None, false)
        .unwrap();
    pages
        .apply_edit(edit.document(), edit.last_change(), page)
        .unwrap();
    assert!(!pages.layout_stopped());
    let (page, _) = pages.find_line_for_cursor(last, None, end + 5).unwrap();
    let shown = &pages.pages()[page].text;
    assert!(shown.contains(&format!("number {last} LAST")));
    // Not held beside the file that is read back.
    drop(pages);

    let saved = save(edit.document()).unwrap();
    let text = edit.full_text();
    drop(edit);
    let again = parse(&saved).unwrap();
    assert!(!again.incomplete());
    assert_eq!(again.blocks.len(), count);
    let again = EditSession::from_document(again);
    assert!(again.full_text() == text, "the saved text is another one");
    assert!(again
        .paragraph_text(count - 1)
        .unwrap()
        .ends_with(&format!("number {} LAST", count - 1)));
}

#[test]
fn twenty_thousand_dense_word_paragraphs_open_edit_and_save() {
    edits_and_saves(&word(20_000, dense), 20_000, write_docx);
}

#[test]
fn thirty_thousand_word_paragraphs_with_revision_numbers_open_edit_and_save() {
    edits_and_saves(&word(30_000, revised), 30_000, write_docx);
}

#[test]
fn twenty_thousand_open_document_paragraphs_open_edit_and_save() {
    edits_and_saves(&open_document(20_000), 20_000, write_odt);
}

#[test]
fn a_new_file_of_dense_paragraphs_can_be_written() {
    let mut doc = parse(&word(20_000, dense)).unwrap();
    doc.origin = None;
    for save in [write_docx, write_odt] {
        let saved = save(&doc).unwrap();
        let again = parse(&saved).unwrap();
        assert!(!again.incomplete());
        assert_eq!(again.blocks.len(), 20_000);
    }
}

fn run(text: String) -> Run {
    Run {
        text,
        format: Default::default(),
        picture: None,
    }
}
fn paragraph(text: String) -> Paragraph {
    Paragraph {
        runs: vec![run(text)],
        format: Default::default(),
    }
}
fn blank() -> Document {
    EditSession::new_blank(false).document().clone()
}

#[test]
fn twenty_thousand_paragraphs_of_two_lines_are_laid_out_to_the_end() {
    let words = "library reading evening branch ".repeat(5);
    let mut doc = blank();
    doc.blocks = (0..20_000)
        .map(|i| Block::Paragraph(Box::new(paragraph(format!("{words}{i}")))))
        .collect();
    let pages = layout(&doc).unwrap();
    assert_eq!(
        pages[0].truncation,
        TruncationKind::None,
        "stops after {} pages",
        pages.len()
    );
    assert!(pages.last().unwrap().text.contains("branch 19999"));
}

/// The header is shaped on every page for its number. An ordinary one is not
/// too much for a document only because that has many pages.
#[test]
fn a_numbered_header_does_not_stop_a_long_document() {
    let mut doc = blank();
    doc.blocks.clear();
    for i in 0..1_200 {
        if i > 0 {
            doc.blocks.push(Block::Break);
        }
        let text = format!("page body {i}");
        doc.blocks.push(Block::Paragraph(Box::new(paragraph(text))));
    }
    let mut header = paragraph("confidential annual report ".repeat(26));
    let mut number = run("1".into());
    number.format.field = Some(PageField::Page);
    header.runs.push(number);
    doc.header = vec![header];
    let pages = layout(&doc).unwrap();
    assert_eq!(pages[0].truncation, TruncationKind::None);
    assert_eq!(pages.len(), 1_200);
}
