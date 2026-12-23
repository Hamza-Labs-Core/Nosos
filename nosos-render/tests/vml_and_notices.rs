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

#[test]
fn body_page_and_footer_numpages_evaluate_dynamically_including_reflow() {
    let footer = format!(
        r##"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr {NS}><w:p><w:r><w:pict><v:shapetype id="_x0000_t202" coordsize="21600,21600" path="m,l,21600r21600,l21600,xe"/><v:shape id="s_page" type="#_x0000_t202" style="position:absolute;margin-left:550pt;margin-top:710pt;width:48pt;height:16pt;mso-position-horizontal-relative:page;mso-position-vertical-relative:page" filled="f" stroked="f"><v:textbox inset="0,0,0,0"><w:txbxContent><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>77</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> of </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> NUMPAGES </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>99</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:txbxContent></v:textbox><w10:wrap anchorx="page" anchory="page"/></v:shape></w:pict></w:r></w:p></w:ftr>"##
    );
    // Multi-run fldSimple in body must substitute once ("1", not "11" or "98").
    let body = concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>9</w:t></w:r><w:r><w:t>8</w:t></w:r></w:fldSimple><w:r><w:t xml:space="preserve"> of </w:t></w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>99</w:t></w:r></w:fldSimple></w:p>"#,
        r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t xml:space="preserve">Now on </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>55</w:t></w:r></w:fldSimple></w:p>"#,
        r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Last page</w:t></w:r></w:p>"#,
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
    let pages = layout(&doc).unwrap();
    assert_eq!(pages.len(), 3);
    assert!(pages[0].text.contains("Page 1 of 3"), "{:?}", pages[0].text);
    assert!(!pages[0].text.contains("98") && !pages[0].text.contains("99"));
    assert!(pages[1].text.contains("Now on 2"), "{:?}", pages[1].text);
    for (idx, p) in pages.iter().enumerate() {
        let expect = format!("{} of 3", idx + 1);
        assert!(
            p.text.contains(&expect),
            "page {} missing {expect:?}: {:?}",
            idx + 1,
            p.text
        );
        assert!(!p.text.contains("99") && !p.text.contains("77"));
    }
}

#[test]
fn vml_oval_roundrect_polyline_arc_draw_and_mixed_unsupported_group_is_reported() {
    let shapes = concat!(
        r##"<w:p><w:r><w:pict><v:group style="width:120pt;height:60pt" coordsize="120,60">"##,
        r##"<v:oval style="left:0;top:0;width:30;height:30" fillcolor="#933634"/>"##,
        r##"<v:roundrect style="left:35;top:0;width:30;height:30" arcsize="0.25" strokecolor="#612322"/>"##,
        r##"<v:polyline points="70,5 85,25 100,5" strokecolor="#612322"/>"##,
        r##"<v:arc style="left:90;top:20;width:25;height:25" startangle="0" endangle="180" strokecolor="#612322"/>"##,
        r##"</v:group></w:pict></w:r></w:p>"##,
    );
    let doc = parse(&pack(&[("word/document.xml", &word(shapes, SECT))])).unwrap();
    assert!(!doc.undrawn && !doc.truncated);
    let pages = layout(&doc).unwrap();
    let path_count = pages[0]
        .items
        .iter()
        .filter(|i| matches!(i, Item::Path { .. }))
        .count();
    assert_eq!(
        path_count, 4,
        "expected oval, roundrect, polyline, and arc paths"
    );

    // A mixed group containing a drawn rect AND two unsupported children must report each child.
    let mixed = r#"<w:p><w:r><w:pict><v:group style="width:100pt;height:100pt"><v:rect style="width:20;height:20"/><v:curve from="0,0" to="100,100"/><v:curve from="0,50" to="100,50"/></v:group></w:pict></w:r></w:p>"#;
    let doc_mixed = parse(&pack(&[("word/document.xml", &word(mixed, SECT))])).unwrap();
    assert!(
        doc_mixed.undrawn,
        "unsupported siblings inside v:group must be reported"
    );
    assert_eq!(doc_mixed.undrawn_counts, [(UndrawnKind::Shape, 2)]);
}

#[test]
fn table_cell_and_header_inline_drawings_are_rendered() {
    let hdr = format!(
        r##"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr {NS}><w:p><w:r><w:pict><v:rect style="width:20pt;height:20pt" strokecolor="#612322"/></w:pict></w:r></w:p></w:hdr>"##
    );
    let body = r##"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t><w:pict><v:rect style="width:20pt;height:20pt" strokecolor="#933634"/></w:pict></w:r></w:p></w:tc></w:tr></w:tbl>"##;
    let sect = format!(r#"<w:headerReference w:type="default" r:id="h1"/>{SECT}"#);
    let bytes = pack(&[
        ("word/document.xml", &word(body, &sect)),
        ("word/header1.xml", &hdr),
        (
            "word/_rels/document.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#,
        ),
    ]);
    let doc = parse(&bytes).unwrap();
    let pages = layout(&doc).unwrap();
    let path_count = pages[0]
        .items
        .iter()
        .filter(|i| matches!(i, Item::Path { .. }))
        .count();
    assert_eq!(
        path_count, 2,
        "expected both header inline rect and table cell rect"
    );
}

#[test]
fn delete_range_preserves_joined_drawing_and_deletes_enclosed_drawing_in_file_too() {
    // 1. Delete paragraph break between p0 and p1: p1's drawing stays on screen, across undo/redo, and in file.
    let body_join = r#"<w:p><w:r><w:t>AAA</w:t></w:r></w:p><w:p><w:r><w:pict><v:rect style="width:20pt;height:20pt"/></w:pict><w:t>BBB</w:t></w:r></w:p>"#;
    let bytes = pack(&[("word/document.xml", &word(body_join, SECT))]);
    let mut s = EditSession::open(&bytes).unwrap();
    s.delete_range(nosos_core::edit::DocRange::new(
        DocPos::new(0, 3),
        DocPos::new(1, 0),
    ))
    .unwrap();
    let path_count = |d: &nosos_core::Document| {
        layout(d).unwrap()[0]
            .items
            .iter()
            .filter(|i| matches!(i, Item::Path { .. }))
            .count()
    };
    assert_eq!(path_count(s.document()), 1);
    let saved = write_docx(s.document()).unwrap();
    assert_eq!(path_count(&parse(&saved).unwrap()), 1);
    assert!(s.undo());
    assert_eq!(path_count(s.document()), 1);
    assert!(s.redo());
    assert_eq!(path_count(s.document()), 1);

    // 2. Delete across an entire middle paragraph containing a drawing: gone on screen AND in saved file.
    let body_mid = r#"<w:p><w:r><w:t>AAA</w:t></w:r></w:p><w:p><w:r><w:pict><v:rect style="width:20pt;height:20pt"/></w:pict><w:t>MID</w:t></w:r></w:p><w:p><w:r><w:t>CCC</w:t></w:r></w:p>"#;
    let bytes2 = pack(&[("word/document.xml", &word(body_mid, SECT))]);
    let mut s2 = EditSession::open(&bytes2).unwrap();
    s2.delete_range(nosos_core::edit::DocRange::new(
        DocPos::new(0, 3),
        DocPos::new(2, 0),
    ))
    .unwrap();
    assert_eq!(path_count(s2.document()), 0);
    let saved2 = write_docx(s2.document()).unwrap();
    assert_eq!(path_count(&parse(&saved2).unwrap()), 0);
    assert!(s2.undo());
    assert_eq!(path_count(s2.document()), 1);
}

#[test]
fn dotted_lines_stay_visibly_dotted_in_true_colour_at_1x_and_2x_and_half_pixels() {
    // Include both integer-aligned (34pt) and half-pixel-aligned (34.25pt -> 68.5px at 2x) 0.5pt dotted rules.
    let body = concat!(
        r##"<w:p><w:r><w:pict><v:shape style="position:absolute;margin-left:34pt;margin-top:40pt;width:200pt;height:.1pt;mso-position-horizontal-relative:page;mso-position-vertical-relative:page" coordorigin="0,0" coordsize="4000,0" path="m0,0r4000,e" filled="f" strokecolor="#612322" strokeweight=".5pt"><v:stroke dashstyle="1 1"/></v:shape></w:pict></w:r></w:p>"##,
        r##"<w:p><w:r><w:pict><v:shape style="position:absolute;margin-left:34.25pt;margin-top:80.25pt;width:200pt;height:.1pt;mso-position-horizontal-relative:page;mso-position-vertical-relative:page" coordorigin="0,0" coordsize="4000,0" path="m0,0r4000,e" filled="f" strokecolor="#612322" strokeweight=".5pt"><v:stroke dashstyle="1 1"/></v:shape></w:pict></w:r></w:p>"##,
    );
    let doc = parse(&pack(&[("word/document.xml", &word(body, SECT))])).unwrap();
    let pages = layout(&doc).unwrap();
    for scale in [1.0f32, 2.0f32] {
        let rendered =
            nosos_render::render_checked(&pages[0], scale, &AtomicBool::new(false)).unwrap();
        let pix = &rendered.pixmap;
        for line_y_pt in [40.0f32, 80.25f32] {
            let y_center = (line_y_pt * scale).round() as u32;
            let mut found_dotted = false;
            for y in y_center.saturating_sub(2)..=(y_center + 2).min(pix.height() - 1) {
                let mut red_dots = 0usize;
                let mut white_gaps = 0usize;
                let x0 = (40.0 * scale) as u32;
                let x1 = (200.0 * scale) as u32;
                for x in x0..x1 {
                    let p = pix.pixel(x, y).unwrap();
                    if p.red() > p.green().saturating_add(40)
                        && p.red() > p.blue().saturating_add(40)
                    {
                        red_dots += 1;
                    } else if p.red() == 255 && p.green() == 255 && p.blue() == 255 {
                        white_gaps += 1;
                    }
                }
                if red_dots >= 20 && white_gaps >= 20 {
                    found_dotted = true;
                    break;
                }
            }
            assert!(
                found_dotted,
                "dotted line at y={line_y_pt}pt scale={scale} must have alternating dark-red dots and white gaps"
            );
        }
    }
}

#[test]
fn same_paragraph_top_and_bottom_drawing_pushes_own_text_clear() {
    let body = r#"<w:p><w:r><w:pict><v:rect style="position:absolute;width:450pt;height:36pt;margin-top:0pt;mso-position-vertical-relative:text"><w10:wrap type="topAndBottom"/></v:rect></w:pict><w:t>Covered</w:t></w:r></w:p>"#;
    let doc = parse(&pack(&[("word/document.xml", &word(body, SECT))])).unwrap();
    let pages = layout(&doc).unwrap();
    let line = &pages[0].lines[0];
    let y = pages[0]
        .items
        .iter()
        .find_map(|i| {
            if let Item::Path { commands, .. } = i {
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
        line.bounds.y >= y + 36.0 || line.bounds.y + line.bounds.h <= y,
        "line {:?} overlaps its own topAndBottom drawing at y={y}",
        line.bounds
    );
}

#[test]
fn externally_linked_vml_picture_is_never_loaded_and_is_reported() {
    let body = r#"<w:p><w:r><w:pict><v:shape style="width:50pt;height:20pt"><v:imagedata r:id="img"/></v:shape></w:pict></w:r></w:p>"#;
    let bytes = pack(&[
        ("word/document.xml", &word(body, SECT)),
        (
            "word/_rels/document.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="img" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="https://example.invalid/logo.png" TargetMode="External"/></Relationships>"#,
        ),
    ]);
    let doc = parse(&bytes).unwrap();
    assert!(!doc.truncated);
    assert!(doc.undrawn);
    assert_eq!(doc.undrawn_counts, [(UndrawnKind::LinkedPicture, 1)]);
    assert_eq!(doc.external.len(), 1);
    let pages = layout(&doc).unwrap();
    assert!(pages[0]
        .items
        .iter()
        .any(|i| matches!(i, Item::Image(_, None))));
    assert!(pages[0].undrawn);
}

#[test]
fn unsupported_vml_pict_is_preserved_when_surrounding_text_is_deleted() {
    let body = r#"<w:p><w:r><w:t>ABC</w:t><w:pict><v:curve style="width:20pt;height:20pt"/></w:pict><w:t>DEF</w:t></w:r></w:p>"#;
    let bytes = pack(&[("word/document.xml", &word(body, SECT))]);
    let mut session = EditSession::open(&bytes).unwrap();
    assert!(session.document().undrawn);
    session
        .delete_range(nosos_core::edit::DocRange::new(
            DocPos::new(0, 2),
            DocPos::new(0, 4),
        ))
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = part_xml(&saved, "word/document.xml");
    assert!(
        xml.contains("<v:curve"),
        "unsupported w:pict must never be dropped on save: {xml}"
    );
}

#[test]
fn inserting_text_before_drawing_shifts_offset_for_subsequent_deletes() {
    let body = r#"<w:p><w:r><w:t>ABC</w:t><w:pict><v:rect style="width:20pt;height:20pt"/></w:pict><w:t>DEF</w:t></w:r></w:p>"#;
    let bytes = pack(&[("word/document.xml", &word(body, SECT))]);
    let count_paths = |d: &nosos_core::Document| {
        layout(d).unwrap()[0]
            .items
            .iter()
            .filter(|i| matches!(i, Item::Path { .. }))
            .count()
    };

    // Case 1: Insert before drawing, then delete earlier text -> drawing stays in screen and file.
    let mut s1 = EditSession::open(&bytes).unwrap();
    s1.insert_text(DocPos::new(0, 0), "12345", None, false)
        .unwrap();
    s1.delete_range(nosos_core::edit::DocRange::new(
        DocPos::new(0, 2),
        DocPos::new(0, 4),
    ))
    .unwrap();
    let saved1 = write_docx(s1.document()).unwrap();
    assert_eq!(
        (
            count_paths(s1.document()),
            count_paths(&parse(&saved1).unwrap())
        ),
        (1, 1)
    );

    // Case 2: Insert before drawing, then delete the text enclosing the shifted drawing -> gone in both.
    let mut s2 = EditSession::open(&bytes).unwrap();
    s2.insert_text(DocPos::new(0, 0), "12345", None, false)
        .unwrap();
    s2.delete_range(nosos_core::edit::DocRange::new(
        DocPos::new(0, 7),
        DocPos::new(0, 9),
    ))
    .unwrap();
    let saved2 = write_docx(s2.document()).unwrap();
    assert_eq!(
        (
            count_paths(s2.document()),
            count_paths(&parse(&saved2).unwrap())
        ),
        (0, 0)
    );
}

#[test]
fn page_field_after_natural_break_in_paragraph_and_table_updates_to_new_page() {
    // 1. Multi-line paragraph overflowing naturally onto page 2 with PAGE at the end.
    let para_body = format!(
        r#"<w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r>{}</w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>99</w:t></w:r></w:fldSimple></w:p>"#,
        "<w:t>Line</w:t><w:br/>".repeat(45)
    );
    let pages =
        layout(&parse(&pack(&[("word/document.xml", &word(&para_body, SECT))])).unwrap()).unwrap();
    assert_eq!(pages.len(), 2);
    assert!(
        pages[1].text.trim().ends_with('2'),
        "paragraph PAGE field on page 2 should read 2, got {:?}",
        pages[1].text
    );

    // 2. Multi-row table overflowing onto page 2 with PAGE in every row.
    let tbl_rows: String = (0..45)
        .map(|i| {
            format!(
                r#"<w:tr><w:tc><w:p><w:r><w:t xml:space="preserve">Row {i} p</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>99</w:t></w:r></w:fldSimple></w:p></w:tc></w:tr>"#
            )
        })
        .collect();
    let tbl_body = format!("<w:tbl>{tbl_rows}</w:tbl>");
    let pages =
        layout(&parse(&pack(&[("word/document.xml", &word(&tbl_body, SECT))])).unwrap()).unwrap();
    assert!(pages.len() >= 2, "table should span at least 2 pages");
    assert!(
        pages[1].text.contains("p2") && !pages[1].text.contains("p1"),
        "table rows on page 2 must show page 2, got {:?}",
        pages[1].text
    );
}

#[test]
fn random_edits_keep_screen_and_saved_drawings_identical() {
    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n.max(1) as u64) as usize
        }
    }

    let body = concat!(
        r##"<w:p><w:r><w:t>Alpha </w:t><w:pict><v:rect style="width:18pt;height:12pt" fillcolor="#933634"/></w:pict><w:t> Beta</w:t></w:r></w:p>"##,
        r##"<w:p><w:r><w:t>Gamma </w:t><w:pict><v:oval style="width:22pt;height:14pt" strokecolor="#612322"/></w:pict><w:t> Delta</w:t></w:r></w:p>"##,
        r##"<w:p><w:r><w:t>Keep </w:t><w:pict><v:curve style="width:16pt;height:10pt"/></w:pict><w:t> Curve</w:t></w:r></w:p>"##,
        r##"<w:p><w:r><w:t>One </w:t><w:pict><v:line from="0,0" to="30pt,0" strokecolor="#333333"/></w:pict><w:t> Two</w:t></w:r></w:p>"##,
    );
    let bytes = pack(&[("word/document.xml", &word(body, SECT))]);

    // Extract rendered drawing signature: (page_idx, kind_tag, rounded_x, rounded_y)
    let drawing_sig = |doc: &nosos_core::Document| -> Vec<(usize, u8, i32, i32)> {
        let mut sig = Vec::new();
        for (pi, page) in layout(doc).unwrap().iter().enumerate() {
            for item in &page.items {
                match item {
                    Item::Path { commands, .. } => {
                        if let Some(nosos_core::PathCommand::MoveTo(pt)) = commands.first() {
                            sig.push((
                                pi,
                                commands.len().min(255) as u8,
                                (pt[0] * 10.0).round() as i32,
                                (pt[1] * 10.0).round() as i32,
                            ));
                        }
                    }
                    Item::Placeholder(r) => {
                        sig.push((
                            pi,
                            0,
                            (r.x * 10.0).round() as i32,
                            (r.y * 10.0).round() as i32,
                        ));
                    }
                    _ => {}
                }
            }
        }
        sig
    };

    for seed in 1..=60u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut session = EditSession::open(&bytes).unwrap();
        let mut log = Vec::new();

        for _ in 0..(2 + rng.next(7)) {
            let n = session.block_count();
            let b = rng.next(n);
            let Some(txt) = session.paragraph_text(b) else {
                continue;
            };
            let pick = |rng: &mut Rng, s: &str| {
                let c = rng.next(s.chars().count() + 1);
                s.char_indices().nth(c).map_or(s.len(), |(i, _)| i)
            };
            let a = pick(&mut rng, &txt);
            let op = rng.next(8);
            log.push((op, b, a));
            let _ = match op {
                0 | 1 => session
                    .insert_text(
                        DocPos::new(b, a),
                        ["x", "123", "hi "][rng.next(3)],
                        None,
                        false,
                    )
                    .map(|_| ()),
                2 => {
                    let b2 = rng.next(n);
                    let txt2 = session.paragraph_text(b2).unwrap_or_default();
                    let a2 = pick(&mut rng, &txt2);
                    session
                        .delete_range(nosos_core::edit::DocRange::new(
                            DocPos::new(b, a),
                            DocPos::new(b2, a2),
                        ))
                        .map(|_| ())
                }
                3 => {
                    let a2 = pick(&mut rng, &txt);
                    session
                        .replace_selection(
                            nosos_core::edit::DocRange::new(DocPos::new(b, a), DocPos::new(b, a2)),
                            ["Z", "p\nq", ""][rng.next(3)],
                            None,
                        )
                        .map(|_| ())
                }
                4 => session.split_paragraph(DocPos::new(b, a)).map(|_| ()),
                5 => session.merge_with_previous(b).map(|_| ()),
                6 => {
                    session.undo();
                    Ok(())
                }
                _ => {
                    session.redo();
                    Ok(())
                }
            };
        }

        let saved = write_docx(session.document()).unwrap();
        let xml = part_xml(&saved, "word/document.xml");
        assert!(
            xml.contains("<v:curve"),
            "seed {seed} {log:?}: unsupported v:curve was lost on save"
        );
        let reopened = parse(&saved).unwrap();
        let screen_sig = drawing_sig(session.document());
        let saved_sig = drawing_sig(&reopened);
        assert_eq!(
            screen_sig, saved_sig,
            "seed {seed} {log:?}: drawings on screen differ from saved+reopened"
        );
    }
}

#[test]
fn undrawn_xml_survives_surrounding_edits_verbatim() {
    use nosos_core::edit::DocRange;
    for raw in [
        r##"<w:pict><v:shape type="#missing"/></w:pict>"##,
        r##"<w:pict><v:shape type="#unknown" style="width:20pt;height:20pt"/></w:pict>"##,
        r#"<w:pict><v:rect style="width:20pt;height:20pt"/><v:curve/></w:pict>"#,
        r#"<w:drawing><wp:extent cx="200000" cy="200000"/><c:chart/></w:drawing>"#,
        r#"<w:drawing><a:relIds/></w:drawing>"#,
        r#"<w:drawing><a:graphic/></w:drawing>"#,
        r#"<w:object><o:OLEObject/></w:object>"#,
        r#"<mc:AlternateContent xmlns:mc="urn:mc"><mc:Choice Requires="x"><w:drawing/></mc:Choice><mc:Fallback><w:pict><v:curve style="width:20pt;height:20pt"/></w:pict></mc:Fallback></mc:AlternateContent>"#,
    ] {
        let body = format!("<w:p><w:r><w:t>ABC</w:t>{raw}<w:t>DEF</w:t></w:r></w:p>");
        let bytes = pack(&[("word/document.xml", &word(&body, SECT))]);
        let mut session = EditSession::open(&bytes).unwrap();
        assert!(session.document().undrawn, "{raw}");
        session
            .delete_range(DocRange::new(DocPos::new(0, 2), DocPos::new(0, 4)))
            .unwrap();
        let saved = write_docx(session.document()).unwrap();
        let xml = part_xml(&saved, "word/document.xml");
        assert_eq!(xml.matches(raw).count(), 1, "{xml}");
        assert!(parse(&saved).unwrap().undrawn);
        session
            .replace_selection(
                DocRange::new(DocPos::new(0, 0), DocPos::new(0, 4)),
                "x\ny",
                None,
            )
            .unwrap();
        let xml = part_xml(
            &write_docx(session.document()).unwrap(),
            "word/document.xml",
        );
        assert_eq!(xml.matches(raw).count(), 1, "{xml}");
    }
}

#[test]
fn removing_the_placeholder_itself_removes_only_its_source() {
    let raw = r#"<w:drawing><wp:extent cx="200000" cy="200000"/><c:chart/></w:drawing>"#;
    let hidden = r##"<w:pict><v:shape type="#missing"/></w:pict>"##;
    let body = format!("<w:p><w:r><w:t>ABC</w:t>{raw}{hidden}<w:t>DEF</w:t></w:r></w:p>");
    let bytes = pack(&[("word/document.xml", &word(&body, SECT))]);
    let mut doc = parse(&bytes).unwrap();
    let nosos_core::Block::Paragraph(p) = &mut doc.blocks[0] else {
        panic!()
    };
    let graphics = p.format.graphics.take().unwrap();
    assert_eq!(graphics.len(), 1);
    assert_eq!(graphics[0].placeholder, Some(UndrawnKind::Chart));
    let xml = part_xml(&write_docx(&doc).unwrap(), "word/document.xml");
    assert!(!xml.contains(raw), "{xml}");
    assert!(xml.contains(hidden), "{xml}");
}

#[test]
fn drawn_fallback_does_not_authorize_removing_the_alternate_choice() {
    let raw = r#"<mc:AlternateContent xmlns:mc="urn:mc"><mc:Choice Requires="wps"><w:drawing><a:graphic/></w:drawing></mc:Choice><mc:Fallback><w:pict><v:rect style="width:20pt;height:20pt"/></w:pict></mc:Fallback></mc:AlternateContent>"#;
    let body = format!("<w:p><w:r><w:t>ABC</w:t>{raw}<w:t>DEF</w:t></w:r></w:p>");
    let mut session =
        EditSession::open(&pack(&[("word/document.xml", &word(&body, SECT))])).unwrap();
    session
        .delete_range(nosos_core::edit::DocRange::new(
            DocPos::new(0, 2),
            DocPos::new(0, 4),
        ))
        .unwrap();
    let xml = part_xml(
        &write_docx(session.document()).unwrap(),
        "word/document.xml",
    );
    assert_eq!(xml.matches(raw).count(), 1, "{xml}");
}

/// "Page X of N" in the editor says how many pages there are, not the number
/// the file was last saved with.
#[test]
fn the_editor_counts_the_pages_in_headers() {
    use nosos_core::{edit::EditSession, Block, PageField, Paragraph, Run};
    let run = |text: &str, field| {
        let mut run = Run {
            text: text.into(),
            format: Default::default(),
            picture: None,
        };
        run.format.field = field;
        run
    };
    let paragraph = |runs| Paragraph {
        runs,
        format: Default::default(),
    };
    let body = |text| Block::Paragraph(Box::new(paragraph(vec![run(text, None)])));
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.header = vec![paragraph(vec![
        run("Page ", None),
        run("7", Some(PageField::Page)),
        run(" of ", None),
        run("9", Some(PageField::NumPages)),
    ])];
    doc.blocks = vec![
        body("one"),
        Block::Break,
        body("two"),
        Block::Break,
        body("three"),
    ];
    let (pages, lines) = layout_for_editing(&doc).unwrap();
    assert_eq!(pages.len(), 3);
    for (i, page) in pages.iter().enumerate() {
        let header = format!("Page {} of 3\n", i + 1);
        assert!(page.text.starts_with(&header), "{:?}", page.text);
    }
    assert_eq!(lines.len(), 3);
}
