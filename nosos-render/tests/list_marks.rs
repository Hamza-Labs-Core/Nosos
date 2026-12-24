// SPDX-License-Identifier: MPL-2.0
//! Where the signs of the number of a list item stand, as Word draws them.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{edit::*, layout, parse, write::write_docx, Document, Item};
use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const P: &str = "http://schemas.openxmlformats.org/package/2006";
const TYPES: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Page,
    Cell,
    Header,
}

/// A file with one item, whose number looks like `label` in this format.
fn file(
    place: Place,
    rtl: bool,
    (format, label, level): (&str, &str, usize),
    text: &str,
) -> Vec<u8> {
    let arabic = text.chars().any(|c| c >= '\u{600}');
    let item = format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr><w:bidi w:val="{}"/></w:pPr><w:r><w:rPr><w:rtl w:val="{}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#,
        u8::from(rtl),
        u8::from(arabic),
    );
    let mut header = String::from("<w:p/>");
    let mut body = String::new();
    match place {
        Place::Page => body = item,
        Place::Cell => {
            body = format!(
                r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/></w:tcPr>{item}</w:tc></w:tr></w:tbl><w:p/>"#
            )
        }
        Place::Header => header = item,
    }
    let levels: String = (0..=level)
        .map(|i| {
            format!(
                r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{label}"/><w:pPr><w:ind w:left="720" w:hanging="720"/></w:pPr></w:lvl>"#
            )
        })
        .collect();
    let part = |name: &str, kind: &str| {
        format!(r#"<Override PartName="/word/{name}.xml" ContentType="{TYPES}.{kind}+xml"/>"#)
    };
    let link = |id: &str, kind: &str, target: &str| {
        format!(r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#)
    };
    let links =
        |all: String| format!(r#"<Relationships xmlns="{P}/relationships">{all}</Relationships>"#);
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{P}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}{}{}</Types>"#,
                part("document", "document.main"),
                part("numbering", "numbering"),
                part("header1", "header"),
            ),
        ),
        (
            "_rels/.rels",
            links(link("r1", "officeDocument", "word/document.xml")),
        ),
        (
            "word/_rels/document.xml.rels",
            links(link("r1", "numbering", "numbering.xml") + &link("r2", "header", "header1.xml")),
        ),
        (
            "word/numbering.xml",
            format!(
                r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="1">{levels}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
            ),
        ),
        (
            "word/header1.xml",
            format!(r#"<w:hdr xmlns:w="{W}">{header}</w:hdr>"#),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}<w:sectPr><w:headerReference w:type="default" r:id="r2"/></w:sectPr></w:body></w:document>"#
            ),
        ),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, data) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap()
    }
    zip.finish().unwrap().into_inner()
}

/// Where each letter of the only line with text is drawn, by its place in the
/// text.
fn places(doc: &Document) -> Vec<(usize, f32)> {
    let mut out = vec![];
    for item in &layout(doc).unwrap()[0].items {
        if let Item::Glyphs { origin, glyphs, .. } = item {
            out.extend(glyphs.iter().map(|g| (g.byte, origin[0] + g.x)))
        }
    }
    out.sort_by_key(|p| p.0);
    out
}

/// The last sign of `mark` is on the side of the text, for a paragraph of
/// this direction, and the number itself is on the other side.
fn check(doc: &Document, mark: &str, rtl: bool, what: &str) {
    let all = places(doc);
    let sign = mark.char_indices().next_back().unwrap().0;
    let at = |byte: usize| {
        let found = all.iter().find(|p| p.0 == byte);
        found
            .unwrap_or_else(|| panic!("{what}: no letter at {byte} in {all:?}"))
            .1
    };
    let text: Vec<f32> = all
        .iter()
        .filter(|p| p.0 > mark.len())
        .map(|p| p.1)
        .collect();
    assert!(!text.is_empty(), "{what}: {all:?}");
    for (byte, _) in mark.char_indices().filter(|c| c.0 < sign) {
        assert_eq!(at(sign) < at(byte), rtl, "{what}: {all:?}");
    }
    for x in text {
        assert_eq!(x < at(sign), rtl, "{what}: {all:?}");
    }
}

#[test]
fn the_sign_after_a_number_is_on_the_side_of_the_text() {
    let marks = [
        (("decimal", "%1.", 0), "1."),
        (("decimal", "%1)", 0), "1)"),
        (("arabicAbjad", "%1.", 0), "أ."),
        (("lowerLetter", "%1.", 0), "a."),
        (("decimal", "%1.%2.", 1), "1.1."),
    ];
    for place in [Place::Page, Place::Cell, Place::Header] {
        for rtl in [true, false] {
            for (label, mark) in marks {
                for text in ["بند أول", "First 2"] {
                    let what = format!("{place:?} rtl={rtl} {mark} {text}");
                    let bytes = file(place, rtl, label, text);
                    let doc = parse(&bytes).unwrap();
                    check(&doc, mark, rtl, &what);
                }
            }
        }
    }
}

/// So does the number of a list that is made here, and saved.
#[test]
fn a_new_list_has_its_signs_on_the_side_of_the_text() {
    for rtl in [true, false] {
        for text in ["بند أول", "First 2"] {
            let mut edit = EditSession::new_blank(rtl);
            let start = DocRange::collapsed(DocPos::new(0, 0));
            edit.replace_selection(start, text, None).unwrap();
            edit.set_list(0, 0, "decimal").unwrap();
            let file = parse(&write_docx(edit.document()).unwrap()).unwrap();
            for doc in [edit.document(), &file] {
                check(doc, "1.", rtl, &format!("rtl={rtl} {text}"));
            }
        }
    }
}
