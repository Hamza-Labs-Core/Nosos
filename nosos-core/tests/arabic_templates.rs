// SPDX-License-Identifier: MPL-2.0
//! A document started from an Arabic template goes from right to left from its
//! first line: the built-in templates, and those of Word and OpenDocument.
use nosos_core::{
    edit::{DocPos, EditSession, StoryAt},
    layout_for_editing, parse, parse_as,
    write::{write_docx, write_template},
    Block, Document, DocumentFormat, Paragraph,
};
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const OFFICE: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0""#;

const ARABIC: [&[u8]; 6] = [
    include_bytes!("../../assets/templates/ar0.docx"),
    include_bytes!("../../assets/templates/ar1.docx"),
    include_bytes!("../../assets/templates/ar2.docx"),
    include_bytes!("../../assets/templates/ar3.docx"),
    include_bytes!("../../assets/templates/ar4.docx"),
    include_bytes!("../../assets/templates/ar5.docx"),
];
const ENGLISH: [&[u8]; 6] = [
    include_bytes!("../../assets/templates/en0.docx"),
    include_bytes!("../../assets/templates/en1.docx"),
    include_bytes!("../../assets/templates/en2.docx"),
    include_bytes!("../../assets/templates/en3.docx"),
    include_bytes!("../../assets/templates/en4.docx"),
    include_bytes!("../../assets/templates/en5.docx"),
];

fn paragraph(doc: &Document, index: usize) -> &Paragraph {
    match &doc.blocks[index] {
        Block::Paragraph(p) => p,
        other => panic!("expected a paragraph, not {other:?}"),
    }
}

/// Where each line of the body text outside tables starts and ends, and the
/// width of its page.
fn edges(doc: &Document) -> Vec<(f32, f32, f32)> {
    let (pages, lines) = layout_for_editing(doc).unwrap();
    lines
        .iter()
        .filter(|l| l.cell.is_none())
        .map(|l| {
            let line = &pages[l.page].lines[l.line];
            let left = line.bounds.x;
            (left, left + line.line.width, pages[l.page].width)
        })
        .collect()
}

fn part(package: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

/// The same package with other content in these parts.
fn with(package: &[u8], parts: &[(&str, String)]) -> Vec<u8> {
    let mut old = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let mut new = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..old.len() {
        let mut entry = old.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = vec![];
        match parts.iter().find(|(part, _)| *part == name) {
            Some((_, other)) => data.extend_from_slice(other.as_bytes()),
            None => {
                entry.read_to_end(&mut data).unwrap();
            }
        }
        new.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        new.write_all(&data).unwrap();
    }
    new.finish().unwrap().into_inner()
}

/// A Word template whose styles alone say that it is Arabic, as in many made
/// in Word: its section does not.
fn word_template(defaults: &str, normal: &str, body: &str) -> Vec<u8> {
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;
    let rels = |kind: &str, target: &str| {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/></Relationships>"#
        )
    };
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in [
        ("[Content_Types].xml", types.to_owned()),
        ("_rels/.rels", rels("officeDocument", "word/document.xml")),
        ("word/_rels/document.xml.rels", rels("styles", "styles.xml")),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:pPrDefault><w:pPr>{defaults}</w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr>{normal}</w:pPr></w:style><w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/><w:basedOn w:val="Normal"/></w:style></w:styles>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// An OpenDocument template as LibreOffice writes one for Arabic: the page
/// says the direction, and the text goes with the page. The layout of another
/// page, which goes from left to right, comes after it.
fn open_template(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document {OFFICE} office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text-template">
<office:styles><style:default-style style:family="paragraph"><style:paragraph-properties style:writing-mode="page"/></style:default-style><style:style style:name="Standard" style:family="paragraph"/><style:style style:name="Latin" style:family="paragraph"><style:paragraph-properties style:writing-mode="lr-tb"/></style:style><style:style style:name="Back" style:family="paragraph" style:parent-style-name="Latin"><style:paragraph-properties style:writing-mode="page"/></style:style></office:styles>
<office:automatic-styles><style:style style:name="Grid" style:family="table"><style:table-properties style:writing-mode="page"/></style:style><style:page-layout style:name="First"><style:page-layout-properties fo:page-width="595pt" fo:page-height="842pt" fo:margin="72pt" style:writing-mode="rl-tb"/></style:page-layout><style:page-layout style:name="Envelope"><style:page-layout-properties fo:page-width="595pt" fo:page-height="842pt" fo:margin="72pt" style:writing-mode="lr-tb"/></style:page-layout></office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="First"/><style:master-page style:name="Envelope" style:page-layout-name="Envelope"/></office:master-styles>
<office:body><office:text>{body}</office:text></office:body></office:document>"#
    )
}

const GRID: &str = r#"<table:table table:name="T" table:style-name="Grid"><table:table-column table:number-columns-repeated="2"/><table:table-row><table:table-cell><text:p text:style-name="Standard"/></table:table-cell><table:table-cell><text:p text:style-name="Standard"/></table:table-cell></table:table-row></table:table>"#;

#[test]
fn built_in_arabic_templates_start_at_the_right_edge() {
    for (i, bytes) in ARABIC.into_iter().enumerate() {
        let doc = parse(bytes).unwrap();
        assert_eq!(doc.section.rtl, Some(true), "ar{i}");
        for block in &doc.blocks {
            match block {
                Block::Paragraph(p) => assert_eq!(p.format.bidi, Some(true), "ar{i}"),
                Block::Table(rows) => {
                    for cell in rows.iter().flatten() {
                        assert!(cell.mirrored, "ar{i}");
                        assert!(cell.paragraphs.iter().all(|p| p.format.bidi == Some(true)));
                    }
                }
                Block::Break => {}
            }
        }
        let lines = edges(&doc);
        assert!(!lines.is_empty());
        for (_, right, page) in lines {
            assert!(
                (right - (page - 72.)).abs() < 1.,
                "ar{i}: a line ends at {right} on a page of {page}"
            );
        }
    }
}

#[test]
fn built_in_english_templates_start_at_the_left_edge() {
    for (i, bytes) in ENGLISH.into_iter().enumerate() {
        let doc = parse(bytes).unwrap();
        assert_eq!(doc.section.rtl, Some(false), "en{i}");
        for (left, _, _) in edges(&doc) {
            assert!((left - 72.).abs() < 1., "en{i}: a line starts at {left}");
        }
    }
}

/// In Word `right` is the far edge of a right-to-left paragraph, which is on
/// the left. The styles of an Arabic template must not ask for it.
#[test]
fn built_in_templates_leave_the_side_to_the_direction() {
    for bytes in ARABIC.into_iter().chain(ENGLISH) {
        for name in ["word/styles.xml", "word/document.xml"] {
            assert!(!part(bytes, name).contains("<w:jc"), "{name}");
        }
    }
}

/// A paragraph that names no style is one of the default style.
#[test]
fn an_unstyled_paragraph_of_a_built_in_template_has_its_direction() {
    for (all, rtl) in [(ARABIC, true), (ENGLISH, false)] {
        for bytes in all {
            let body = part(bytes, "word/document.xml").replacen("<w:body>", "<w:body><w:p/>", 1);
            let doc = parse(&with(bytes, &[("word/document.xml", body)])).unwrap();
            assert_eq!(paragraph(&doc, 0).format.bidi, Some(rtl));
        }
    }
}

#[test]
fn a_new_paragraph_in_a_built_in_arabic_template_goes_on_from_the_right() {
    for bytes in ARABIC {
        let mut edit = EditSession::open(bytes).unwrap();
        let end = DocPos::new(0, edit.full_text().lines().next().unwrap().len());
        let at = edit.split_paragraph(end).unwrap();
        assert_eq!(paragraph(edit.document(), at.block).format.bidi, Some(true));
        let doc = parse(&write_docx(edit.document()).unwrap()).unwrap();
        assert_eq!(paragraph(&doc, at.block).format.bidi, Some(true));
        let (_, right, page) = edges(&doc)[at.block];
        assert!((right - (page - 72.)).abs() < 1., "{right} on {page}");
    }
}

#[test]
fn an_empty_paragraph_of_a_word_template_has_the_direction_of_its_style() {
    for (defaults, normal, body) in [
        ("<w:bidi/>", "", "<w:p/>"),
        ("", "<w:bidi/>", "<w:p/>"),
        (
            "",
            "<w:bidi/>",
            r#"<w:p><w:pPr><w:pStyle w:val="Body"/></w:pPr></w:p>"#,
        ),
        ("", "", "<w:p><w:pPr><w:bidi/></w:pPr></w:p>"),
    ] {
        let doc = parse(&word_template(defaults, normal, body)).unwrap();
        assert_eq!(paragraph(&doc, 0).format.bidi, Some(true), "{body}");
        let (left, _, page) = edges(&doc)[0];
        assert!(left > page / 2., "the caret stands at {left} of {page}");
    }
}

/// As in a blank Arabic document, where the first text goes with the paragraph.
#[test]
fn the_first_text_in_an_empty_arabic_paragraph_goes_from_the_right() {
    let mut edit = EditSession::open(&word_template("", "<w:bidi/>", "<w:p/>")).unwrap();
    edit.insert_text(DocPos::new(0, 0), "(5) -", None, false)
        .unwrap();
    let typed = &paragraph(edit.document(), 0).runs[0].format;
    assert!(typed.rtl);

    let mut edit = EditSession::open(&word_template("", "", "<w:p/>")).unwrap();
    edit.insert_text(DocPos::new(0, 0), "(5) -", None, false)
        .unwrap();
    assert!(!paragraph(edit.document(), 0).runs[0].format.rtl);
}

/// Few Arabic documents say their direction of the section itself, so what is
/// added goes with the text beside it.
#[test]
fn what_is_added_beside_arabic_text_goes_from_the_right() {
    let source = word_template("", "<w:bidi/>", "<w:p/>");
    let open = || EditSession::open(&source).unwrap();
    assert_eq!(open().document().section.rtl, None);

    let mut edit = open();
    let at = edit.insert_page_break(0).unwrap();
    assert_eq!(paragraph(edit.document(), at).format.bidi, Some(true));

    let mut edit = open();
    let table = edit.insert_table(0, 1, 2).unwrap();
    let Block::Table(rows) = &edit.document().blocks[table] else {
        panic!("expected a table")
    };
    assert!(rows[0].iter().all(|c| c.mirrored));
    assert_eq!(rows[0][0].paragraphs[0].format.bidi, Some(true));
    // The paragraph that keeps two tables apart, and the one after a table.
    let second = edit.insert_table(table, 1, 1).unwrap();
    assert_eq!(
        paragraph(edit.document(), second - 1).format.bidi,
        Some(true)
    );
    let after = edit.exit_table(second).unwrap();
    assert_eq!(
        paragraph(edit.document(), after.block).format.bidi,
        Some(true)
    );
    let saved = parse(&write_docx(edit.document()).unwrap()).unwrap();
    for block in &saved.blocks {
        if let Block::Paragraph(p) = block {
            assert_eq!(p.format.bidi, Some(true));
        }
    }

    // Its first header too, before there is any text to go by.
    let first = StoryAt {
        section: 0,
        header: true,
        which: 0,
    };
    let (_, story) = open().open_story(first, 1, 1).unwrap();
    assert_eq!(paragraph(&story.doc, 0).format.bidi, Some(true));
}

#[test]
fn what_is_added_beside_english_text_goes_from_the_left() {
    let source = word_template("", "", "<w:p/>");
    let mut edit = EditSession::open(&source).unwrap();
    let at = edit.insert_page_break(0).unwrap();
    assert_ne!(paragraph(edit.document(), at).format.bidi, Some(true));
    let table = edit.insert_table(0, 1, 2).unwrap();
    let Block::Table(rows) = &edit.document().blocks[table] else {
        panic!("expected a table")
    };
    assert!(rows[0].iter().all(|c| !c.mirrored));
}

#[test]
fn a_blank_arabic_word_template_opens_from_the_right() {
    let blank = EditSession::new_blank(true);
    let doc = parse(&write_template(blank.document(), false).unwrap()).unwrap();
    assert_eq!(doc.section.rtl, Some(true));
    assert_eq!(paragraph(&doc, 0).format.bidi, Some(true));
    let (left, _, page) = edges(&doc)[0];
    assert!(left > page / 2.);
}

#[test]
fn a_blank_arabic_document_opens_from_the_right_in_every_open_format() {
    use nosos_core::write::write_as;
    let blank = EditSession::new_blank(true);
    for ext in ["odt", "ott", "fodt"] {
        let format = DocumentFormat::from_extension(ext).unwrap();
        let doc = parse_as(&write_as(blank.document(), format).unwrap(), ext).unwrap();
        assert_eq!(doc.section.rtl, Some(true), "{ext}");
        assert_eq!(paragraph(&doc, 0).format.bidi, Some(true), "{ext}");
        let (left, _, page) = edges(&doc)[0];
        assert!(left > page / 2., "{ext}");
    }
}

/// The text starts on the first master page, wherever the layouts of the
/// others stand in the file.
#[test]
fn an_arabic_open_template_starts_with_the_direction_of_its_first_page() {
    let source = open_template(&format!(r#"<text:p text:style-name="Standard"/>{GRID}"#));
    let flat = parse_as(source.as_bytes(), "fodt").unwrap();
    let packed = nosos_core::write::write_ott(&flat).unwrap();
    let packed = parse_as(&packed, "ott").unwrap();
    for doc in [&flat, &packed] {
        assert_eq!(doc.section.rtl, Some(true));
        let (left, _, page) = edges(doc)[0];
        assert!(left > page / 2., "the caret stands at {left} of {page}");
        // A table that goes with the page is mirrored as the page is.
        let Block::Table(rows) = &doc.blocks[1] else {
            panic!("expected a table")
        };
        assert!(rows[0].iter().all(|c| c.mirrored));
    }

    // What says that it goes from left to right does.
    let source = source.replace(
        r#"<style:table-properties style:writing-mode="page"/>"#,
        r#"<style:table-properties style:writing-mode="lr-tb"/>"#,
    );
    let doc = parse_as(source.as_bytes(), "fodt").unwrap();
    let Block::Table(rows) = &doc.blocks[1] else {
        panic!("expected a table")
    };
    assert!(rows[0].iter().all(|c| !c.mirrored));
}

/// `page` in a style takes the direction of the page again, over that of the
/// style it is based on.
#[test]
fn an_open_style_that_goes_with_the_page_does_not_keep_its_parents_direction() {
    let source = open_template(
        r#"<text:p text:style-name="Back"/><text:p text:style-name="Latin">a</text:p>"#,
    );
    let doc = parse_as(source.as_bytes(), "fodt").unwrap();
    assert_eq!(paragraph(&doc, 0).format.bidi, None);
    assert_eq!(paragraph(&doc, 1).format.bidi, Some(false));
    let (left, _, page) = edges(&doc)[0];
    assert!(left > page / 2., "the caret stands at {left} of {page}");
}

/// Word knows no text that goes with its page: without `w:bidi` a paragraph
/// goes from left to right there.
#[test]
fn an_arabic_open_template_saved_for_word_says_its_direction() {
    let source = open_template(&format!(
        r#"<text:p text:style-name="Standard"/>{GRID}<text:p text:style-name="Latin">a</text:p>"#
    ));
    let doc = parse_as(source.as_bytes(), "fodt").unwrap();
    let saved = parse(&write_docx(&doc).unwrap()).unwrap();
    assert_eq!(paragraph(&saved, 0).format.bidi, Some(true));
    let Block::Table(rows) = &saved.blocks[1] else {
        panic!("expected a table")
    };
    for cell in rows.iter().flatten() {
        assert!(cell.mirrored);
        assert_eq!(cell.paragraphs[0].format.bidi, Some(true));
    }
    assert_eq!(paragraph(&saved, 2).format.bidi, Some(false));
}

#[test]
fn a_new_footnote_in_a_built_in_arabic_template_starts_at_the_right() {
    for (bytes, rtl) in [(ARABIC[0], true), (ENGLISH[0], false)] {
        let mut edit = EditSession::open(bytes).unwrap();
        edit.footnote(DocPos::new(0, 0), "حاشية", false).unwrap();
        let saved = write_docx(edit.document()).unwrap();
        let notes = part(&saved, "word/footnotes.xml");
        assert_eq!(notes.contains("<w:bidi/>"), rtl, "{notes}");
        assert!(!notes.contains("<w:jc"), "{notes}");
    }
}
