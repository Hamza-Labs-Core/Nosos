// SPDX-License-Identifier: MPL-2.0
#![cfg(feature = "bundled-fonts")]
//! Synthetic tests for VML drawing, footer PAGE fields, VML save preservation,
//! quiet placeholders, and separated undrawn vs display-limit reporting.
use nosos_core::{
    edit::{DocPos, EditSession},
    layout, layout_for_editing, parse,
    write::write_docx,
    Item, UndrawnKind,
};
use std::io::{Cursor, Read, Write};
use std::sync::atomic::AtomicBool;
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:w10="urn:schemas-microsoft-com:office:word" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart""#;
const SECT: &str = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:left="720" w:right="720" w:top="720" w:bottom="1440"/>"#;

fn pack(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        w.start_file(
            *name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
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

#[test]
fn vml_groups_lines_shapes_rects_dashes_and_nested_coords_draw_without_undrawn_flag() {
    let body = concat!(
        // 1. Anchored v:group with coordorigin/coordsize, two horizontal v:lines, w10:wrap topAndBottom
        r##"<w:p><w:r><w:t>Heading</w:t></w:r><w:r><w:pict>"##,
        r##"<v:group id="g1" style="position:absolute;left:0;margin-left:36pt;margin-top:24pt;width:540pt;height:4pt;z-index:-10;mso-position-horizontal-relative:page" coordorigin="720,480" coordsize="10800,80">"##,
        r##"<v:line from="720,500" to="11520,500" strokecolor="#933634" strokeweight="1.5pt"/>"##,
        r##"<v:line from="720,550" to="11520,550" strokecolor="#933634"/>"##,
        r##"<w10:wrap type="topAndBottom" anchorx="page"/>"##,
        r##"</v:group></w:pict></w:r></w:p>"##,
        // 2. Anchored v:shape with zero-height coordsize, path, numeric dashstyle="1 1"
        r##"<w:p><w:r><w:pict>"##,
        r##"<v:shape id="s1" style="position:absolute;margin-left:36pt;margin-top:12pt;width:540pt;height:.1pt;mso-position-horizontal-relative:page" coordorigin="720,240" coordsize="10800,0" path="m720,240r10800,e" filled="f" strokecolor="#612322" strokeweight=".5pt">"##,
        r##"<v:stroke dashstyle="1 1"/><w10:wrap type="topAndBottom" anchorx="page"/>"##,
        r##"</v:shape></w:pict></w:r></w:p>"##,
        // 3. Inline v:group with w10:anchorlock and nested v:group + v:rect
        r##"<w:p><w:r><w:pict>"##,
        r##"<v:group id="g2" style="width:200pt;height:20pt" coordsize="2000,200">"##,
        r##"<v:group style="left:100;top:20;width:1000;height:160" coordsize="100,100">"##,
        r##"<v:rect style="left:0;top:0;width:100;height:100" fillcolor="#DDEEFF" strokecolor="#224466" strokeweight="1pt"/>"##,
        r##"</v:group>"##,
        r##"<v:line from="0,100" to="2000,100" strokecolor="#612322" strokeweight=".5pt"><v:stroke dashstyle="1 1"/></v:line>"##,
        r##"<w10:anchorlock/>"##,
        r##"</v:group></w:pict></w:r></w:p>"##,
        // 4. Top-level anchored v:line with pt coordinates
        r##"<w:p><w:r><w:pict>"##,
        r##"<v:line style="position:absolute;mso-position-horizontal-relative:page" from="36pt,10pt" to="576pt,10pt" strokecolor="#933634" strokeweight=".5pt"><v:stroke dashstyle="1 1"/><w10:wrap anchorx="page"/></v:line>"##,
        r##"</w:pict></w:r><w:r><w:t>After dividers</w:t></w:r></w:p>"##,
    );
    let bytes = pack(&[("word/document.xml", &word(body, SECT))]);
    let doc = parse(&bytes).unwrap();
    assert!(!doc.truncated, "VML must not mark document truncated");
    assert!(!doc.undrawn, "supported VML must not mark document undrawn");
    assert!(doc.undrawn_kinds.is_empty());

    let pages = layout(&doc).unwrap();
    assert!(!pages[0].truncated && !pages[0].undrawn);
    assert!(!pages[0].text.contains("Display limit reached"));

    let paths: Vec<_> = pages[0]
        .items
        .iter()
        .filter(|i| matches!(i, Item::Path { .. }))
        .collect();
    assert_eq!(paths.len(), 6, "expected 6 vector paths from VML elements");

    // Verify dashed stroke with numeric "1 1" at 0.5pt produced [0.5, 0.5] dash intervals.
    assert!(paths.iter().any(|i| matches!(
        i,
        Item::Path { stroke: Some(s), .. }
            if s.color == [0x61, 0x23, 0x22]
                && (s.width - 0.5).abs() < 0.01
                && s.dash == [0.5, 0.5]
    )));

    // Verify rendering actually draws burgundy pixels onto the page.
    let rendered = nosos_render::render_checked(&pages[0], 2.0, &AtomicBool::new(false)).unwrap();
    assert!(!rendered.partial);
    let has_burgundy =
        rendered.pixmap.pixels().iter().any(|p| {
            p.red() > p.green().saturating_add(40) && p.red() > p.blue().saturating_add(40)
        });
    assert!(
        has_burgundy,
        "expected VML burgundy dividers to be rasterized"
    );
}

#[test]
fn footer_vml_textbox_page_field_numbers_each_page_accurately() {
    let footer = format!(
        r##"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr {NS}><w:p><w:r><w:pict><v:shapetype id="_x0000_t202" coordsize="21600,21600" path="m,l,21600r21600,l21600,xe"/><v:shape id="s_page" type="#_x0000_t202" style="position:absolute;margin-left:550pt;margin-top:710pt;width:24pt;height:16pt;mso-position-horizontal-relative:page;mso-position-vertical-relative:page" filled="f" stroked="f"><v:textbox inset="0,0,0,0"><w:txbxContent><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>99</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:txbxContent></v:textbox><w10:wrap anchorx="page" anchory="page"/></v:shape></w:pict></w:r></w:p></w:ftr>"##
    );
    let body = concat!(
        r#"<w:p><w:r><w:t>Page one body</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Page two body</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Page three body</w:t></w:r></w:p>"#,
    );
    let sect = format!(r#"<w:footerReference w:type="default" r:id="f1"/>{SECT}"#);
    let bytes = pack(&[
        ("word/document.xml", &word(body, &sect)),
        (
            "word/_rels/document.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="f1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#,
        ),
        ("word/footer1.xml", &footer),
    ]);
    let doc = parse(&bytes).unwrap();
    assert!(!doc.truncated && !doc.undrawn);
    let pages = layout(&doc).unwrap();
    assert_eq!(pages.len(), 3);
    for (idx, page) in pages.iter().enumerate() {
        let expected = (idx + 1).to_string();
        assert!(
            !page.text.contains("99"),
            "page {} still showed cached field value 99: {:?}",
            idx + 1,
            page.text
        );
        let num_line = page
            .lines
            .iter()
            .find(|l| page.text[l.start..].trim_start().starts_with(&expected))
            .unwrap_or_else(|| panic!("page {} missing page number in {:?}", idx + 1, page.text));
        assert!(
            num_line.bounds.x >= 540.0 && num_line.bounds.y >= 700.0,
            "page number not placed at VML textbox coordinates: {:?}",
            num_line.bounds
        );
    }
}

#[test]
fn untouched_vml_is_preserved_verbatim_across_edits_and_save() {
    let pict_anchored = r##"<w:pict><v:group id="_x0000_s1" style="position:absolute;left:0;margin-left:36pt;margin-top:20pt;width:540pt;height:3pt;mso-position-horizontal-relative:page" coordorigin="720,400" coordsize="10800,60"><v:line from="720,410" to="11520,410" strokecolor="#933634" strokeweight="1.5pt"/><w10:wrap type="topAndBottom" anchorx="page"/></v:group></w:pict>"##;
    let pict_inline = r##"<w:pict><v:group id="_x0000_s2" style="width:540pt;height:.5pt" coordsize="10800,10"><v:line from="0,5" to="10800,5" strokecolor="#612322" strokeweight=".5pt"><v:stroke dashstyle="1 1"/></v:line><w10:anchorlock/></v:group></w:pict>"##;
    let body = format!(
        r#"<w:p><w:r>{pict_anchored}</w:r><w:r><w:t>Title</w:t></w:r></w:p><w:p><w:r>{pict_inline}</w:r></w:p><w:p><w:r><w:t>Body text</w:t></w:r></w:p>"#
    );
    let bytes = pack(&[("word/document.xml", &word(&body, SECT))]);

    // 1. Save unchanged -> exact byte-for-byte identical package.
    let session = EditSession::open(&bytes).unwrap();
    session.ensure_editable().unwrap();
    let (e_pages, _) = layout_for_editing(session.document()).unwrap();
    assert!(e_pages.iter().all(|p| !p.truncated));
    assert_eq!(write_docx(session.document()).unwrap(), bytes);

    // 2. Edit BOTH the paragraph holding the anchored VML and a separate paragraph.
    let mut session = EditSession::open(&bytes).unwrap();
    session
        .insert_text(DocPos::new(0, 5), " edited", None, false)
        .unwrap();
    session
        .insert_text(DocPos::new(2, 9), " updated", None, false)
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = part_xml(&saved, "word/document.xml");
    assert!(xml.contains("Title edited"), "{xml}");
    assert!(xml.contains("Body text updated"), "{xml}");
    assert!(
        xml.contains(pict_anchored),
        "anchored VML was modified or lost on save: {xml}"
    );
    assert!(
        xml.contains(pict_inline),
        "inline VML was modified or lost on save: {xml}"
    );
}

#[test]
fn undrawn_chart_gets_quiet_placeholder_keeps_editing_and_never_sets_truncated() {
    let chart = r#"<w:drawing><wp:inline><wp:extent cx="3810000" cy="2286000"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId1"/></a:graphicData></a:graphic></wp:inline></w:drawing>"#;
    let body = format!(
        r#"<w:p><w:r><w:t>Intro</w:t></w:r></w:p><w:p><w:r>{chart}</w:r></w:p><w:p><w:r><w:t>Outro</w:t></w:r></w:p>"#
    );
    let bytes = pack(&[("word/document.xml", &word(&body, SECT))]);
    let doc = parse(&bytes).unwrap();
    assert!(!doc.truncated, "undrawn chart must not set doc.truncated");
    assert!(doc.undrawn, "undrawn chart must set doc.undrawn");
    assert_eq!(doc.undrawn_kinds, [UndrawnKind::Chart]);

    let pages = layout(&doc).unwrap();
    assert!(!pages[0].truncated);
    assert!(pages[0].undrawn);
    assert!(!pages[0].text.contains("Display limit reached"));
    assert!(
        pages[0]
            .items
            .iter()
            .any(|i| matches!(i, Item::Placeholder(r) if r.w >= 299.0 && r.h >= 179.0)),
        "expected quiet placeholder sized to chart extent"
    );

    // Editing and saving stay allowed and preserve the chart verbatim.
    let mut session = EditSession::open(&bytes).unwrap();
    session.ensure_editable().unwrap();
    session
        .insert_text(DocPos::new(0, 5), " text", None, false)
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = part_xml(&saved, "word/document.xml");
    assert!(xml.contains("Intro text"));
    assert!(xml.contains("<c:chart r:id=\"rId1\"/>"));
}
