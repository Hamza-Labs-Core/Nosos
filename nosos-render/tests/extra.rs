// SPDX-License-Identifier: MPL-2.0
#![cfg(feature = "bundled-fonts")]
//! Additional regression tests for VML drawings, editing preservation,
//! truncation kinds, and dynamic PAGE fields after natural page breaks.
use nosos_core::{
    edit::{DocPos, EditSession},
    layout, parse,
    write::write_docx,
    Item,
};
use std::io::{Cursor, Read, Write};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:w10="urn:schemas-microsoft-com:office:word" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart""#;
const SECT: &str = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:left="720" w:right="720" w:top="720" w:bottom="1440"/>"#;

fn pack(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        w.start_file(
            *name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        w.write_all(data.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn word(body: &str, sect: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {NS}><w:body>{body}<w:sectPr>{sect}</w:sectPr></w:body></w:document>"#
    )
}

fn part_xml(bytes: &[u8], name: &str) -> String {
    let mut z = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn docx(body: &str) -> Vec<u8> {
    pack(&[("word/document.xml", &word(body, SECT))])
}

fn paths(d: &nosos_core::Document) -> usize {
    layout(d).unwrap()[0]
        .items
        .iter()
        .filter(|i| matches!(i, Item::Path { .. }))
        .count()
}

fn sample(shape: &str) -> Vec<u8> {
    docx(&format!(
        r#"<w:p><w:r><w:t>ABC</w:t><w:pict><v:{shape} style="width:20pt;height:20pt"/></w:pict><w:t>DEF</w:t></w:r></w:p>"#
    ))
}

#[test]
fn same_paragraph_exclusion() {
    let b = docx(
        r#"<w:p xmlns:v="urn:schemas-microsoft-com:vml" xmlns:w10="urn:schemas-microsoft-com:office:word"><w:r><w:pict><v:rect style="position:absolute;width:450pt;height:36pt;margin-top:0pt;mso-position-vertical-relative:text"><w10:wrap type="topAndBottom"/></v:rect></w:pict><w:t>Covered</w:t></w:r></w:p>"#,
    );
    let p = layout(&parse(&b).unwrap()).unwrap();
    let line = &p[0].lines[0];
    let y = p[0]
        .items
        .iter()
        .find_map(|i| {
            if let nosos_core::Item::Path { commands, .. } = i {
                if let nosos_core::PathCommand::MoveTo(pt) = commands[0] {
                    Some(pt[1])
                } else {
                    None
                }
            } else {
                None
            }
        })
        .unwrap();
    assert!(
        line.bounds.y >= y + 36. || line.bounds.y + line.bounds.h <= y,
        "line {:?} drawing y={y}",
        line.bounds
    );
}

#[test]
fn oval_drawn() {
    let b = docx(
        r#"<w:p><w:r><w:pict><v:group style="width:100pt;height:100pt"><v:rect style="width:20;height:20"/><v:oval style="width:100;height:100"/></v:group></w:pict></w:r></w:p>"#,
    );
    let d = parse(&b).unwrap();
    assert_eq!(paths(&d), 2);
    assert!(!d.undrawn);
}

#[test]
fn exact_and_adjacent() {
    for shape in ["oval", "rect", "curve"] {
        let b = sample(shape);
        let mut s = EditSession::open(&b).unwrap();
        assert_eq!(write_docx(s.document()).unwrap(), b);
        s.insert_text(DocPos::new(0, 3), "!", None, false).unwrap();
        let saved = write_docx(s.document()).unwrap();
        assert!(part_xml(&saved, "word/document.xml").contains(&format!("<v:{shape} ")));
    }
}

#[test]
fn insert_then_delete_before() {
    let b = sample("rect");
    let mut s = EditSession::open(&b).unwrap();
    s.insert_text(DocPos::new(0, 0), "12345", None, false)
        .unwrap();
    s.delete_range(nosos_core::edit::DocRange::new(
        DocPos::new(0, 2),
        DocPos::new(0, 4),
    ))
    .unwrap();
    let saved = write_docx(s.document()).unwrap();
    assert_eq!(
        (paths(s.document()), paths(&parse(&saved).unwrap())),
        (1, 1)
    );
}

#[test]
fn undrawn_kept() {
    let b = sample("curve");
    let mut s = EditSession::open(&b).unwrap();
    assert!(s.document().undrawn);
    s.delete_range(nosos_core::edit::DocRange::new(
        DocPos::new(0, 2),
        DocPos::new(0, 4),
    ))
    .unwrap();
    let Ok(saved) = write_docx(s.document()) else {
        return;
    };
    let xml = part_xml(&saved, "word/document.xml");
    assert!(xml.contains("<v:curve"), "{xml}");
}

#[test]
fn field_after_natural_break() {
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r>{}</w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>99</w:t></w:r></w:fldSimple></w:p>"#,
        "<w:t>Line</w:t><w:br/>".repeat(40)
    );
    let pages = layout(&parse(&docx(&body)).unwrap()).unwrap();
    assert_eq!(pages.len(), 2);
    assert!(pages[1].text.trim().ends_with('2'), "{:?}", pages[1].text);
}

#[test]
fn delete_real_drawing_after_insert() {
    let mut s = EditSession::open(&sample("rect")).unwrap();
    s.insert_text(DocPos::new(0, 0), "12345", None, false)
        .unwrap();
    s.delete_range(nosos_core::edit::DocRange::new(
        DocPos::new(0, 7),
        DocPos::new(0, 9),
    ))
    .unwrap();
    let saved = write_docx(s.document()).unwrap();
    assert_eq!(
        (paths(s.document()), paths(&parse(&saved).unwrap())),
        (0, 0)
    );
}

#[test]
fn reasons() {
    use nosos_core::TruncationKind::*;
    let clipped = format!(
        "<w:p><w:r><w:t>{}</w:t></w:r></w:p><w:p><w:r><w:t>kept</w:t></w:r></w:p>",
        "a".repeat(135000)
    );
    let incomplete = format!(
        "<w:p><w:r><w:t>kept</w:t></w:r></w:p><w:tbl><w:tr>{}</w:tr></w:tbl>",
        "<w:tc><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc>".repeat(66)
    );
    let stopped: String = (0..nosos_core::MAX_PAGES + 2)
        .map(|i| format!("<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>{i}</w:t></w:r></w:p>"))
        .collect();
    for (body, kind) in [
        (clipped, LocalOmission),
        (incomplete, IncompleteRead),
        (stopped, LayoutStopped),
    ] {
        let d = parse(&docx(&body)).unwrap();
        let p = layout(&d).unwrap();
        assert_eq!(p[0].truncation, kind);
        assert_eq!(write_docx(&d).is_err(), kind == IncompleteRead);
    }
}
