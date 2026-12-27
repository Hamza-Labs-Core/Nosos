// SPDX-License-Identifier: MPL-2.0
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, DocRange, EditSession},
    layout, layout_for_editing, parse,
    write::write_docx,
    Block, DocumentLayout, TruncationKind, MAX_PAGES,
};
use std::io::{Cursor, Write};
use std::time::Instant;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

fn pack_docx(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in parts {
        w.start_file(*name, opt).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn minimal_png() -> Vec<u8> {
    let mut pix = tiny_skia::Pixmap::new(8, 8).unwrap();
    pix.fill(tiny_skia::Color::from_rgba8(24, 96, 168, 255));
    pix.encode_png().unwrap()
}

fn paragraph_docx(count: usize) -> Vec<u8> {
    let mut xml = String::with_capacity(2_000_000);
    xml.push_str(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    for i in 0..count {
        xml.push_str("<w:p><w:r><w:t>Paragraph ");
        xml.push_str(&i.to_string());
        xml.push_str(" sample body text.</w:t></w:r></w:p>");
    }
    xml.push_str(
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#,
    );
    let ct = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    pack_docx(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels),
        ("word/document.xml", xml.as_bytes()),
    ])
}

fn build_arabic_pages_docx(target_pages: usize) -> Vec<u8> {
    let png = minimal_png();
    let mut xml = String::with_capacity(target_pages * 5_800);
    xml.push_str(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>"#,
    );
    for p in 0..target_pages {
        if p > 0 {
            xml.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#);
        }
        xml.push_str(&format!(
            r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>الفصل {p}: نص عربي طويل لاختبار تنسيق المستندات الكبيرة دون انقطاع أو تباطؤ أثناء الكتابة والتنقل بين الصفحات.</w:t></w:r></w:p>"#,
        ));
        for k in 0..6 {
            xml.push_str(&format!(
                r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>فقرة رقم {k} في الصفحة {p}: يحتوي هذا المستند على نصوص عربية متصلة وجداول وصور مدمجة للتحقق من فتح المستند حتى الصفحة الأخيرة وحفظ التعديلات بأمان.</w:t></w:r></w:p>"#,
            ));
        }
        if p.is_multiple_of(20) {
            xml.push_str(&format!(
                r#"<w:tbl><w:tblPr><w:bidiVisual/></w:tblPr><w:tr><w:tc><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>البند {p}</w:t></w:r></w:p></w:tc><w:tc><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>القيمة 100</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#
            ));
        }
        if p.is_multiple_of(50) {
            xml.push_str(
                r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="457200" cy="457200"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="rIdImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            );
        }
    }
    xml.push_str(
        r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>نهاية المستند الكامل</w:t></w:r></w:p>"#,
    );
    xml.push_str(
        r#"<w:sectPr><w:bidi/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#,
    );
    let ct = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/img1.png"/></Relationships>"#;
    pack_docx(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels),
        ("word/document.xml", xml.as_bytes()),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/media/img1.png", &png),
    ])
}

#[test]
fn twenty_thousand_paragraph_docx_opens_edits_and_saves_losslessly() {
    let bytes = paragraph_docx(20_000);
    let doc = parse(&bytes).unwrap();
    assert!(!doc.truncated, "20,000-paragraph doc must parse in full");
    assert_eq!(doc.blocks.len(), 20_000);

    // Lazy first-page layout does not lay out the whole document upfront.
    let mut engine = DocumentLayout::new(&doc, true).unwrap();
    assert!(engine.ensure_page(&doc, 0).unwrap());
    assert!(!engine.is_finished());
    assert!(engine.pages().len() < 10);

    // Completing layout reaches the final paragraph with zero truncation.
    engine.ensure_all(&doc).unwrap();
    assert!(!engine.layout_stopped());
    assert_eq!(engine.truncation(&doc), TruncationKind::None);
    let last_text = &engine.pages().last().unwrap().text;
    assert!(
        last_text.contains("Paragraph 19999"),
        "last page missing final paragraph: {last_text:?}"
    );

    // Edit start and end paragraphs via EditSession (O(1) delta undo + incremental relayout).
    let mut session = EditSession::from_document(doc);
    let words_before = session.word_count();
    session
        .insert_text(DocPos::new(0, 0), "START ", None, true)
        .unwrap();
    assert_eq!(session.word_count(), words_before + 1);
    engine
        .apply_edit(session.document(), session.last_change(), 0)
        .unwrap();
    assert!(engine.pages()[0].text.starts_with("START Paragraph 0"));

    session
        .insert_text(DocPos::new(19_999, 0), "END ", None, false)
        .unwrap();
    assert_eq!(session.word_count(), words_before + 2);
    assert!(session.can_undo());

    engine
        .apply_edit(
            session.document(),
            session.last_change(),
            engine.pages().len() - 1,
        )
        .unwrap();
    engine.ensure_all(session.document()).unwrap();
    assert!(engine
        .pages()
        .last()
        .unwrap()
        .text
        .contains("END Paragraph 19999"));
    let (page, line) = engine.find_line_for_cursor(19_999, None, 4).unwrap();
    assert_eq!(engine.page_lines(page)[line].block, 19_999);
    // Save and reopen: nothing missing.
    let saved = write_docx(session.document()).unwrap();
    let reopened = parse(&saved).unwrap();
    assert!(!reopened.truncated);
    assert_eq!(reopened.blocks.len(), 20_000);
    let reopened_session = EditSession::from_document(reopened);
    assert_eq!(session.full_text(), reopened_session.full_text());
    assert!(reopened_session
        .paragraph_text(0)
        .unwrap()
        .starts_with("START Paragraph 0"));
    assert!(reopened_session
        .paragraph_text(19_999)
        .unwrap()
        .starts_with("END Paragraph 19999"));
}

#[test]
fn thousand_page_arabic_docx_with_tables_and_pictures_opens_edits_and_saves() {
    let bytes = build_arabic_pages_docx(1_000);
    let t_parse = Instant::now();
    let doc = parse(&bytes).unwrap();
    let parse_ms = t_parse.elapsed();
    assert!(!doc.truncated, "1,000-page Arabic doc must parse in full");

    let t_first = Instant::now();
    let mut engine = DocumentLayout::new(&doc, true).unwrap();
    assert!(engine.ensure_page(&doc, 0).unwrap());
    let first_page_ms = t_first.elapsed();
    assert!(!engine.is_finished());

    let t_all = Instant::now();
    engine.ensure_all(&doc).unwrap();
    let all_pages_ms = t_all.elapsed();
    assert!(!engine.layout_stopped());
    assert!(
        engine.pages().len() >= 1_000,
        "expected >= 1000 pages, got {}",
        engine.pages().len()
    );
    let last_text = &engine.pages().last().unwrap().text;
    assert!(
        last_text.contains("نهاية المستند الكامل"),
        "last page missing Arabic end marker"
    );

    // Render first and last pages cleanly.
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let p_first = nosos_render::render_checked(&engine.pages()[0], 1.0, &cancel)
        .unwrap()
        .pixmap;
    let p_last = nosos_render::render_checked(engine.pages().last().unwrap(), 1.0, &cancel)
        .unwrap()
        .pixmap;
    assert!(p_first.width() > 0 && p_last.width() > 0);

    // Incremental typing on page 0 must be fast and keep undo working.
    let mut session = EditSession::from_document(doc);
    let t_type = Instant::now();
    for ch in ["ت", "ع", "د", "ي", "ل", " "] {
        let len = session.paragraph_text(0).unwrap().len();
        session
            .insert_text(DocPos::new(0, len), ch, None, true)
            .unwrap();
        engine
            .apply_edit(session.document(), session.last_change(), 0)
            .unwrap();
    }
    let type_6_chars = t_type.elapsed();
    assert!(session.can_undo());
    eprintln!(
        "1000p Arabic: parse={parse_ms:?} first_page={first_page_ms:?} all_pages={all_pages_ms:?} (pages={}) type_6_chars={type_6_chars:?}",
        engine.pages().len()
    );

    // Save and reopen without data loss.
    let saved = write_docx(session.document()).unwrap();
    let reopened = parse(&saved).unwrap();
    assert!(!reopened.truncated);
    let last_block = reopened.blocks.len() - 1;
    let rs = EditSession::from_document(reopened);
    assert_eq!(rs.full_text(), session.full_text());
    let pictures = |s: &EditSession| {
        s.document()
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => p.runs.iter().find_map(|r| r.picture.as_ref()?.data.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let originals = pictures(&session);
    assert_eq!(originals.len(), 20);
    assert_eq!(pictures(&rs), originals);
    assert!(rs.paragraph_text(0).unwrap().ends_with("تعديل "));
    assert_eq!(
        rs.paragraph_text(last_block).as_deref(),
        Some("نهاية المستند الكامل")
    );
}

#[test]
fn incremental_relayout_matches_full_layout_across_edits_and_undo_redo() {
    let bytes = build_arabic_pages_docx(8);
    let doc = parse(&bytes).unwrap();
    let mut session = EditSession::from_document(doc);
    let mut engine = DocumentLayout::new(session.document(), true).unwrap();
    engine.ensure_all(session.document()).unwrap();

    let assert_matches_full = |engine: &mut DocumentLayout, session: &EditSession, step: &str| {
        engine.ensure_all(session.document()).unwrap();
        let (full_pages, full_lines) = layout_for_editing(session.document()).unwrap();
        assert_eq!(
            engine.pages().len(),
            full_pages.len(),
            "{step}: page count mismatch"
        );
        for (pi, (inc, full)) in engine.pages().iter().zip(full_pages.iter()).enumerate() {
            assert_eq!(inc.text, full.text, "{step}: page {pi} text mismatch");
            assert_eq!(
                inc.lines.len(),
                full.lines.len(),
                "{step}: page {pi} line count mismatch"
            );
            for (li, (a, b)) in inc.lines.iter().zip(full.lines.iter()).enumerate() {
                assert!(
                    (a.bounds.x - b.bounds.x).abs() < 0.01
                        && (a.bounds.y - b.bounds.y).abs() < 0.01,
                    "{step}: page {pi} line {li} bounds mismatch: {:?} vs {:?}",
                    a.bounds,
                    b.bounds
                );
            }
        }
        assert_eq!(
            engine.all_lines().len(),
            full_lines.len(),
            "{step}: BodyLine count mismatch"
        );
        assert_eq!(
            session.word_count(),
            session.full_text().split_whitespace().count(),
            "{step}: incremental word_count mismatch"
        );
    };

    // 1. Insert text on page 0 (in-place convergence).
    session
        .insert_text(DocPos::new(0, 0), "مقدمة ", None, true)
        .unwrap();
    engine
        .apply_edit(session.document(), session.last_change(), 0)
        .unwrap();
    assert_matches_full(&mut engine, &session, "insert page 0");

    // 2. Split paragraph mid-document (block count +1).
    let pos = session.split_paragraph(DocPos::new(2, 4)).unwrap();
    engine
        .apply_edit(session.document(), session.last_change(), 0)
        .unwrap();
    assert_matches_full(&mut engine, &session, "split paragraph");

    // 3. Multi-paragraph paste with newlines.
    session
        .replace_selection(
            DocRange::collapsed(pos),
            "سطر أول\nسطر ثاني\nسطر ثالث",
            None,
        )
        .unwrap();
    engine
        .apply_edit(session.document(), session.last_change(), 1)
        .unwrap();
    assert_matches_full(&mut engine, &session, "multiline paste");

    // 4. Delete across paragraphs.
    session
        .delete_range(DocRange::new(DocPos::new(2, 0), DocPos::new(4, 2)))
        .unwrap();
    engine
        .apply_edit(session.document(), session.last_change(), 0)
        .unwrap();
    assert_matches_full(&mut engine, &session, "delete range");

    // 5. Merge with previous.
    session.merge_with_previous(3).unwrap();
    engine
        .apply_edit(session.document(), session.last_change(), 0)
        .unwrap();
    assert_matches_full(&mut engine, &session, "merge with previous");

    // 6. Undo all the way back and redo forward.
    let mut step = 0;
    while session.undo() {
        step += 1;
        engine
            .apply_edit(session.document(), session.last_change(), 0)
            .unwrap();
        assert_matches_full(&mut engine, &session, &format!("undo {step}"));
    }
    while session.redo() {
        step += 1;
        engine
            .apply_edit(session.document(), session.last_change(), 0)
            .unwrap();
        assert_matches_full(&mut engine, &session, &format!("redo {step}"));
    }
}

#[test]
fn page_limit_stops_safely_for_hostile_page_break_bomb() {
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks
        .extend(std::iter::repeat_n(Block::Break, MAX_PAGES + 50));
    let pages = layout(&doc).unwrap();
    assert_eq!(pages.len(), MAX_PAGES);
    assert!(pages[0].truncated);
    assert_eq!(pages[0].truncation, TruncationKind::LayoutStopped);
}

#[test]
fn multipage_paragraph_cursor_lookup_finds_all_pages() {
    let mut session = EditSession::new_blank(false);
    let long_para = "word ".repeat(3_500);
    session
        .insert_text(DocPos::new(0, 0), &long_para, None, false)
        .unwrap();
    let mut engine = DocumentLayout::new(session.document(), true).unwrap();
    engine.ensure_all(session.document()).unwrap();
    assert!(
        engine.pages().len() >= 3,
        "expected >= 3 pages for long paragraph, got {}",
        engine.pages().len()
    );
    assert_eq!(engine.find_first_line_of_block(0), Some((0, 0)));
    let mid_page = engine.pages().len() / 2;
    let mid_start = engine.pages()[mid_page].lines[0].line.range.start;
    assert_eq!(
        engine.find_line_for_cursor(0, None, mid_start),
        Some((mid_page, 0))
    );
    let last_page = engine.pages().len() - 1;
    let last_start = engine.pages()[last_page].lines[0].line.range.start;
    assert_eq!(
        engine.find_line_for_cursor(0, None, last_start),
        Some((last_page, 0))
    );
}

#[test]
fn numbered_list_split_merge_undo_redo_keeps_markers_in_sync() {
    let numbering = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#;
    let document = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Second</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Third</w:t></w:r></w:p></w:body></w:document>"#;
    let ct = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#;
    let bytes = pack_docx(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels),
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/numbering.xml", numbering),
    ]);
    let mut s = EditSession::open(&bytes).unwrap();
    let mut engine = DocumentLayout::new(s.document(), true).unwrap();
    engine.ensure_all(s.document()).unwrap();

    let markers = |s: &EditSession| -> Vec<String> {
        (0..s.block_count())
            .filter_map(|i| s.paragraph_text(i))
            .collect()
    };
    assert_eq!(markers(&s), vec!["1.  First", "2.  Second", "3.  Third"]);

    let split_pos = s.paragraph_text(0).unwrap().len();
    s.split_paragraph(DocPos::new(0, split_pos)).unwrap();
    check_reflow(&s, &mut engine, "list");
    assert_eq!(
        markers(&s),
        vec!["1.  First", "2.  ", "3.  Second", "4.  Third"]
    );

    assert!(s.undo());
    check_reflow(&s, &mut engine, "list");
    assert_eq!(markers(&s), vec!["1.  First", "2.  Second", "3.  Third"]);

    assert!(s.redo());
    check_reflow(&s, &mut engine, "list");
    assert_eq!(
        markers(&s),
        vec!["1.  First", "2.  ", "3.  Second", "4.  Third"]
    );

    s.merge_with_previous(2).unwrap();
    check_reflow(&s, &mut engine, "list");
    assert_eq!(markers(&s), vec!["1.  First", "2.  Second", "3.  Third"]);
    assert!(s.undo());
    check_reflow(&s, &mut engine, "list");
    assert_eq!(
        markers(&s),
        vec!["1.  First", "2.  ", "3.  Second", "4.  Third"]
    );
    assert!(s.redo());
    check_reflow(&s, &mut engine, "list");
    assert_eq!(markers(&s), vec!["1.  First", "2.  Second", "3.  Third"]);
}

fn formatted_paragraphs() -> Vec<u8> {
    // Groups of three share a border and a between-rule. Put groups both
    // across natural page boundaries and next to explicit page breaks.
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    for i in 0..120 {
        let border = if i % 4 != 3 {
            r#"<w:pBdr><w:top w:val="single" w:sz="8" w:color="224466"/><w:bottom w:val="single" w:sz="8" w:color="224466"/><w:between w:val="single" w:sz="8" w:color="557799"/></w:pBdr><w:shd w:fill="DDEEFF"/>"#
        } else {
            ""
        };
        let page_break = if i % 31 == 30 {
            "<w:pageBreakBefore/>"
        } else {
            ""
        };
        xml.push_str(&format!(r#"<w:p><w:pPr>{page_break}{border}
            <w:tabs><w:tab w:val="left" w:pos="1600" w:leader="dot"/><w:tab w:val="right" w:pos="4400" w:leader="hyphen"/><w:tab w:val="bar" w:pos="4700"/></w:tabs>
            <w:spacing w:before="120" w:after="80" w:line="200" w:lineRule="exact"/>
            </w:pPr><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>A{i}</w:t><w:tab/><w:tab/><w:t>42</w:t></w:r></w:p>"#));
    }
    xml.push_str(r#"<w:sectPr><w:pgSz w:w="8000" w:h="5600"/><w:pgMar w:top="800" w:right="800" w:bottom="800" w:left="800"/></w:sectPr></w:body></w:document>"#);
    pack_docx(&[("word/document.xml", xml.as_bytes())])
}

#[test]
fn random_edits_match_fresh_pages_and_caret_maps() {
    compare_random_edits(&paragraph_docx(320));
}

#[test]
fn random_edits_preserve_exact_spacing_leaders_and_adjacent_paragraph_properties() {
    let bytes = formatted_paragraphs();
    let doc = parse(&bytes).unwrap();
    let (pages, _) = layout_for_editing(&doc).unwrap();
    assert!(pages.len() > 4);
    let first = &pages[0].lines[0];
    assert_eq!(first.bounds.h, 10.);
    assert_eq!(first.bounds.y, 47.);
    // 10 pt line, 6 pt of space (the larger of 4 after and 6 before) and 1 pt
    // of rule.
    assert_eq!(pages[0].lines[1].bounds.y, 64.);
    // At the top of a page a paragraph with borders has its 1 pt of rule, also
    // when it goes on with the box of the one before. The space above is left
    // out there, but below a forced break Word keeps what the 4 pt after the
    // paragraph before it leave of the 6.
    let number = |page: &nosos_core::Page| -> usize {
        page.text[1..].split('\t').next().unwrap().parse().unwrap()
    };
    for page in &pages[1..] {
        let i = number(page);
        let rule = if i % 4 == 3 { 0. } else { 1. };
        let space = if i % 31 == 30 { 2. } else { 0. };
        assert_eq!(page.lines[0].bounds.y, 40. + space + rule, "A{i}");
    }
    let starts = |test: fn(usize) -> bool| pages[1..].iter().any(|p| test(number(p)));
    assert!(starts(|i| i % 31 == 30));
    assert!(starts(|i| i % 31 != 30 && i % 4 == 3));
    assert!(starts(|i| i % 31 != 30 && matches!(i % 4, 1 | 2)));
    assert!(pages[0]
        .items
        .iter()
        .any(|item| matches!(item, nosos_core::Item::Leader(..))));
    assert!(pages[0]
        .items
        .iter()
        .any(|item| matches!(item, nosos_core::Item::Line(..))));
    compare_random_edits(&bytes);
}

#[test]
fn editing_between_matching_paragraph_borders_preserves_the_join_rules() {
    let bytes = formatted_paragraphs();
    let mut session = EditSession::open(&bytes).unwrap();
    let mut engine = DocumentLayout::new(session.document(), true).unwrap();
    engine.ensure_all(session.document()).unwrap();
    // The middle paragraph of a group straddling a natural page boundary.
    let block = (1..engine.pages().len())
        .map(|page| engine.page_lines(page)[0].block)
        .find(|block| matches!(block % 4, 1 | 2) && block % 31 != 30)
        .unwrap();
    let middle = block - block % 4 + 1;
    session
        .insert_text(DocPos::new(middle, 0), "new words ", None, false)
        .unwrap();
    engine
        .apply_edit(session.document(), session.last_change(), 0)
        .unwrap();
    engine.ensure_all(session.document()).unwrap();
    let (fresh, lines) = layout_for_editing(session.document()).unwrap();
    assert_eq!(engine.pages(), fresh);
    assert_eq!(engine.all_lines(), lines);

    // Paragraph borders and shading are preserved as source properties even
    // when the renderer does not paint them. Check each neighbour separately.
    let properties = |data: &[u8]| {
        let mut archive = zip::ZipArchive::new(Cursor::new(data)).unwrap();
        let xml = std::io::read_to_string(archive.by_name("word/document.xml").unwrap()).unwrap();
        xml.split("<w:pPr>")
            .skip(1)
            .map(|part| part.split("</w:pPr>").next().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let original = properties(&bytes);
    let saved = properties(&write_docx(session.document()).unwrap());
    for index in middle - 1..=middle + 1 {
        assert!(original[index].contains("<w:between "));
        assert!(original[index].contains("<w:shd "));
        assert_eq!(original[index], saved[index]);
    }
}

fn compare_random_edits(bytes: &[u8]) {
    // Fixed seed for reproducibility. Alternate between nearby and distant edits,
    // including edits beyond the initial page and changes that shift page breaks.
    let mut seed = 0x3785_62adu32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    let mut session = EditSession::open(bytes).unwrap();
    let mut engine = DocumentLayout::new(session.document(), true).unwrap();
    engine.ensure_page(session.document(), 0).unwrap();
    for step in 0..80 {
        let b = next() % session.block_count();
        let text = session.paragraph_text(b).unwrap();
        let mut offsets: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
        offsets.push(text.len());
        let i = next() % offsets.len();
        let at = DocPos::new(b, offsets[i]);
        match next() % 8 {
            0 if session.can_undo() => {
                assert!(session.undo());
            }
            1 if session.can_redo() => {
                assert!(session.redo());
            }
            2 => {
                session.split_paragraph(at).unwrap();
            }
            3 if b > 0 => {
                session.merge_with_previous(b).unwrap();
            }
            4 if i > 0 => {
                session
                    .delete_range(DocRange::new(DocPos::new(b, offsets[i - 1]), at))
                    .unwrap();
            }
            5 => {
                session
                    .replace_selection(DocRange::collapsed(at), "سطر أول\nsecond line", None)
                    .unwrap();
            }
            _ => {
                let insert = "نص mixed ".repeat(1 + next() % 30);
                session.insert_text(at, &insert, None, false).unwrap();
            }
        }
        engine
            .apply_edit(session.document(), session.last_change(), next() % 3)
            .unwrap();
        engine.ensure_all(session.document()).unwrap();
        let (fresh, lines) = layout_for_editing(session.document()).unwrap();
        assert_eq!(engine.pages().len(), fresh.len(), "step {step}");
        for (page, (actual, expected)) in engine.pages().iter().zip(&fresh).enumerate() {
            assert_eq!(actual, expected, "step {step}, block {b}, page {page}");
        }
        assert_eq!(engine.all_lines(), lines, "step {step}");
        assert_eq!(
            session.word_count(),
            session.full_text().split_whitespace().count()
        );
    }
}

#[test]
fn page_fields_and_notes_follow_repagination() {
    use nosos_core::{Format, PageField, Paragraph, Run};
    let mut doc = parse(&paragraph_docx(160)).unwrap();
    let run = |text: &str, field| Run {
        text: text.to_owned(),
        format: Format {
            field,
            ..Format::default()
        },
        picture: None,
    };
    doc.header.push(Paragraph {
        runs: vec![
            run("0", Some(PageField::Page)),
            run("/", None),
            run("0", Some(PageField::NumPages)),
        ],
        ..Paragraph::default()
    });
    let mut note = Paragraph {
        runs: vec![run("note body", None)],
        ..Paragraph::default()
    };
    note.format.note = Some("9".into());
    doc.footnotes.push(note);
    let Block::Paragraph(p) = &mut doc.blocks[99] else {
        unreachable!()
    };
    let mut reference = run("[9]", None);
    reference.format.note = Some("9".into());
    p.runs.push(reference);
    let mut session = EditSession::from_document(doc);
    let mut engine = DocumentLayout::new(session.document(), true).unwrap();
    engine.ensure_all(session.document()).unwrap();
    let original = engine.pages().len();
    session
        .replace_selection(
            DocRange::collapsed(DocPos::new(0, 0)),
            &"new line\n".repeat(100),
            None,
        )
        .unwrap();
    engine
        .apply_edit(session.document(), session.last_change(), 0)
        .unwrap();
    engine.ensure_all(session.document()).unwrap();
    let (fresh, lines) = layout_for_editing(session.document()).unwrap();
    assert_eq!(engine.pages(), fresh);
    assert_eq!(engine.all_lines(), lines);
    let pages = engine.pages();
    assert!(pages.len() > original);
    for (i, page) in pages.iter().enumerate() {
        assert!(
            page.text.starts_with(&format!("{}/{}", i + 1, pages.len())),
            "{}",
            page.text
        );
        assert_eq!(page.text.contains("[9]"), page.text.contains("note body"));
    }
    assert_eq!(
        pages
            .iter()
            .filter(|p| p.text.contains("note body"))
            .count(),
        1
    );
}

#[test]
fn editing_a_table_spanning_pages_keeps_every_cell_addressable() {
    let rows: String = (0..150)
        .map(|i| format!("<w:tr><w:tc><w:p><w:r><w:t>row {i}</w:t></w:r></w:p></w:tc></w:tr>"))
        .collect();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>{rows}</w:tbl></w:body></w:document>"#
    );
    let bytes = pack_docx(&[("word/document.xml", xml.as_bytes())]);
    let mut session = EditSession::open(&bytes).unwrap();
    let mut engine = DocumentLayout::new(session.document(), true).unwrap();
    engine.ensure_page(session.document(), 0).unwrap();
    session.set_cell_text(0, 120, 0, "تعديل").unwrap();
    engine
        .apply_edit(session.document(), session.last_change(), 0)
        .unwrap();
    engine.ensure_all(session.document()).unwrap();
    assert!(engine.pages().len() > 1);
    for row in 0..150 {
        let (page, idx) = engine
            .find_line_for_cursor(0, Some((row, 0, 0)), 0)
            .unwrap();
        assert_eq!(engine.page_lines(page)[idx].cell.unwrap().0, row);
        if row == 120 {
            assert!(engine.pages()[page].text.contains("تعديل"));
        }
    }
    let (fresh, lines) = layout_for_editing(session.document()).unwrap();
    assert_eq!(engine.pages(), fresh);
    assert_eq!(lines, engine.all_lines());
}

#[test]
fn moving_a_text_box_updates_its_page_field() {
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml"><w:body>
    <w:p><w:r><w:t>Before</w:t></w:r></w:p>
    <w:p><w:r><w:br w:type="page"/></w:r></w:p>
    <w:p><w:r><w:t>After</w:t><w:pict><v:rect style="position:absolute;width:150pt;height:40pt"><v:textbox inset="0,0,0,0"><w:txbxContent><w:p><w:r><w:t>Box</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>99</w:t></w:r></w:fldSimple></w:p></w:txbxContent></v:textbox></v:rect></w:pict></w:r></w:p>
    </w:body></w:document>"#;
    let mut s = EditSession::open(&pack_docx(&[("word/document.xml", xml.as_bytes())])).unwrap();
    let mut e = DocumentLayout::new(s.document(), true).unwrap();
    e.ensure_all(s.document()).unwrap();
    s.insert_page_break(0).unwrap();
    e.apply_edit(s.document(), s.last_change(), 0).unwrap();
    e.ensure_all(s.document()).unwrap();
    assert!(e.pages()[2].text.contains("Box3"));
    let (fresh, lines) = layout_for_editing(s.document()).unwrap();
    assert_eq!(e.pages(), fresh);
    assert_eq!(e.all_lines(), lines);
}

#[test]
fn continuous_section_after_a_break_keeps_the_original_page_margin() {
    let body = (0..60)
        .map(|i| format!("<w:p><w:r><w:t>After {i}</w:t></w:r></w:p>"))
        .collect::<String>();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
    <w:p><w:r><w:t>Before</w:t></w:r></w:p>
    <w:p><w:pPr><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="2160" w:bottom="1440" w:left="1440" w:right="1440"/></w:sectPr></w:pPr><w:r><w:br w:type="page"/></w:r></w:p>
    {body}<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="720" w:bottom="1440" w:left="1440" w:right="1440"/></w:sectPr></w:body></w:document>"#
    );
    let mut s = EditSession::open(&pack_docx(&[("word/document.xml", xml.as_bytes())])).unwrap();
    let mut e = DocumentLayout::new(s.document(), true).unwrap();
    e.ensure_all(s.document()).unwrap();
    s.insert_text(DocPos::new(4, 0), "x", None, false).unwrap();
    e.apply_edit(s.document(), s.last_change(), 1).unwrap();
    e.ensure_all(s.document()).unwrap();
    assert_eq!(e.pages()[1].lines[0].bounds.y, 108.);
    let (fresh, lines) = layout_for_editing(s.document()).unwrap();
    assert_eq!(e.pages(), fresh);
    assert_eq!(e.all_lines(), lines);
}

#[test]
fn a_single_paragraph_or_table_row_can_span_many_pages() {
    let mut lines = String::new();
    for i in 0..12_100 {
        if i % 4 == 0 {
            lines.push_str(&format!("<w:t>{i}</w:t>"));
        }
        lines.push_str("<w:br/>");
    }
    let text = (0..9_000).map(|i| format!("w{i:05} ")).collect::<String>();
    let cell = format!("<w:tc><w:p><w:r><w:t>{text}END</w:t></w:r></w:p></w:tc>");
    for (body, expected_lines) in [
        (
            format!("<w:p><w:r>{lines}<w:t>TAIL</w:t></w:r></w:p>"),
            12_101,
        ),
        (
            format!(
                "<w:tbl><w:tr>{cell}{cell}</w:tr></w:tbl><w:p><w:r><w:t>TAIL</w:t></w:r></w:p>"
            ),
            3_601,
        ),
    ] {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
        );
        let doc = parse(&pack_docx(&[("word/document.xml", xml.as_bytes())])).unwrap();
        assert!(!doc.truncated);
        let (pages, editable) = layout_for_editing(&doc).unwrap();
        assert_eq!(editable.len(), expected_lines);
        assert_eq!(pages[0].truncation, TruncationKind::None);
        assert!(pages.last().unwrap().text.contains("TAIL"));
    }
}

fn check_reflow(s: &EditSession, e: &mut DocumentLayout, label: &str) {
    let d = s.document();
    e.apply_edit(d, s.last_change(), 0).unwrap();
    e.ensure_all(d).unwrap();
    let (fresh, lines) = layout_for_editing(d).unwrap();
    assert_eq!(e.pages().len(), fresh.len(), "{label}");
    for (i, (p, q)) in e.pages().iter().zip(&fresh).enumerate() {
        assert!(
            p == q,
            "{label} page {i} {:?} vs {:?}",
            p.text.lines().next(),
            q.text.lines().next()
        );
        if let Some(line) = p.lines.last() {
            let b = line.bounds;
            assert_eq!(
                p.hit(b.x + 3., b.y + b.h / 2.),
                q.hit(b.x + 3., b.y + b.h / 2.)
            );
            assert_eq!(
                p.selection(line.start..p.text.len()),
                q.selection(line.start..q.text.len())
            );
        }
    }
    assert_eq!(e.all_lines(), lines, "{label} caret maps");
    for i in [0, 1, s.block_count() / 2, s.block_count() - 1] {
        if let Some(t) = s.paragraph_text(i) {
            let (p, k) = e.find_line_for_cursor(i, None, t.len()).expect("cursor");
            assert_eq!(e.page_lines(p)[k].block, i);
        }
    }
}
#[test]
fn edits_across_section_sizes_match_fresh_layout() {
    use nosos_core::edit::ParaFormatPatch;
    let mut d = parse(&paragraph_docx(420)).unwrap();
    let mut a = d.section.clone();
    a.height = 350.;
    a.width = 340.;
    let mut b = a.clone();
    b.width = 500.;
    b.height = 475.;
    d.sections = vec![(123, a), (254, b)];
    for (i, x) in d.blocks.iter_mut().enumerate() {
        if let Block::Paragraph(p) = x {
            p.format.keep = i.is_multiple_of(5);
            p.format.spacing = [Some((i % 19) as f32), Some(4.), None];
            p.format.page_break = i % 79 == 1;
            if i % 10 == 1 {
                p.runs[0].text.push_str(" مرحبا 123 test ");
            }
        }
    }
    if let Block::Paragraph(p) = &d.blocks[0] {
        d.header.push((**p).clone());
        d.footer.push((**p).clone());
    }
    let mut s = EditSession::from_document(d);
    let mut e = DocumentLayout::new(s.document(), true).unwrap();
    e.ensure_all(s.document()).unwrap();
    s.apply_paragraph_format(
        3,
        320,
        &ParaFormatPatch {
            heading: Some(2),
            keep: Some(true),
            spacing: Some([Some(13.), Some(4.), Some(22.)]),
            ..Default::default()
        },
    )
    .unwrap();
    check_reflow(&s, &mut e, "style");
    for i in [419, 253, 122, 100, 20, 0] {
        s.insert_page_break(i).unwrap();
        check_reflow(&s, &mut e, &format!("break {i}"));
    }
    while s.undo() {
        check_reflow(&s, &mut e, "undo");
    }
    while s.redo() {
        check_reflow(&s, &mut e, "redo");
    }
}

#[test]
fn editing_near_an_embedded_object_preserves_its_bytes() {
    use std::io::Read;
    let obj = r#"<w:p><w:r><w:object><o:OLEObject Type="Embed" ProgID="Excel.Sheet.12" r:id="rId5"/></w:object></w:r></w:p>"#;
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:o="urn:schemas-microsoft-com:office:office"><w:body><w:p><w:r><w:t>start</w:t></w:r></w:p>{obj}<w:p><w:r><w:t>end</w:t></w:r></w:p></w:body></w:document>"#
    );
    let data = pack_docx(&[
        ("word/document.xml", xml.as_bytes()),
        ("word/embeddings/test.bin", b"test object"),
    ]);
    let mut s = EditSession::open(&data).unwrap();
    s.insert_text(DocPos::new(0, 0), "extra ", None, false)
        .unwrap();
    let saved = write_docx(s.document()).unwrap();
    let mut z = zip::ZipArchive::new(Cursor::new(&saved)).unwrap();
    let mut out = String::new();
    z.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    assert!(out.contains(obj));
    out.clear();
    z.by_name("word/embeddings/test.bin")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    assert_eq!(out, "test object");
    assert_eq!(
        EditSession::open(&saved).unwrap().full_text(),
        s.full_text()
    );
}

#[test]
fn a_continuous_section_keeps_the_previous_page_width() {
    let mut d = parse(&paragraph_docx(60)).unwrap();
    d.blocks.insert(1, Block::Break);
    let mut a = d.section.clone();
    a.width = 340.;
    a.height = 520.;
    d.sections = vec![(2, a)];
    d.section.continuous = true;
    let mut s = EditSession::from_document(d);
    let mut e = DocumentLayout::new(s.document(), true).unwrap();
    e.ensure_all(s.document()).unwrap();
    s.insert_text(DocPos::new(4, 0), "typed", None, false)
        .unwrap();
    e.apply_edit(s.document(), s.last_change(), 1).unwrap();
    e.ensure_all(s.document()).unwrap();
    let (f, _) = layout_for_editing(s.document()).unwrap();
    assert_eq!(e.pages()[1].width, 340.);
    assert_eq!(e.pages(), f);
}
#[test]
fn edits_around_floating_pictures_across_section_widths() {
    let mut d = parse(&paragraph_docx(600)).unwrap();
    for i in 1..80 {
        let mut sec = d.section.clone();
        sec.width = 320. + (i as f32) * 2.;
        sec.height = 400. + ((i % 6) as f32) * 20.;
        d.sections.push((i * 7, sec));
    }
    for i in (0..600).step_by(7) {
        let Block::Paragraph(p) = &mut d.blocks[i] else {
            unreachable!()
        };
        let mut pic = p.runs[0].clone();
        pic.text = "\u{fffc}".into();
        pic.picture = Some(nosos_core::Picture {
            anchor: Some([94., 140.]),
            data: Some(minimal_png().into()),
            source: "picture".into(),
            width: 24.,
            height: 24.,
            ..Default::default()
        });
        p.runs.push(pic);
        let mut next = p.runs[0].clone();
        next.text = "بعد الصورة 123".into();
        p.runs.push(next);
    }
    let mut s = EditSession::from_document(d);
    let mut e = DocumentLayout::new(s.document(), true).unwrap();
    e.ensure_all(s.document()).unwrap();
    for i in [595, 350, 0] {
        let end = s.paragraph_text(i).unwrap().len();
        s.insert_text(DocPos::new(i, end), " edit", None, false)
            .unwrap();
        check_reflow(&s, &mut e, "after picture");
        s.insert_text(DocPos::new(i, 0), "قبل ", None, false)
            .unwrap();
        check_reflow(&s, &mut e, "before picture");
        s.split_paragraph(DocPos::new(i, 9)).unwrap();
        check_reflow(&s, &mut e, "split before picture");
    }
    while s.undo() {
        check_reflow(&s, &mut e, "undo anchors");
    }
}

#[test]
fn invoice_and_dense_rtl_tabs_match_fresh_layout() {
    let invoice = pack_docx(&[("word/document.xml", include_bytes!("tabs/document.xml"))]);
    let mut body = String::new();
    for i in 0..160 {
        let kind = ["right", "center", "decimal"][i % 3];
        let leader = ["dot", "hyphen"][i % 2];
        body.push_str(&format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="{kind}" w:pos="1600" w:leader="{leader}"/></w:tabs><w:bidi/><w:spacing w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>556600 {i}</w:t><w:tab/><w:t>9876543210.1234567890</w:t></w:r></w:p>"#
        ));
    }
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    let dense = pack_docx(&[("word/document.xml", xml.as_bytes())]);
    for bytes in [invoice, dense] {
        let mut session = EditSession::open(&bytes).unwrap();
        let mut engine = DocumentLayout::new(session.document(), true).unwrap();
        engine.ensure_all(session.document()).unwrap();
        for block in [0, 4, session.block_count() - 1] {
            session
                .insert_text(DocPos::new(block, 0), "نص ", None, false)
                .unwrap();
            check_reflow(&session, &mut engine, "insert before tabs");
        }
        while session.undo() {
            check_reflow(&session, &mut engine, "undo tab edit");
        }
        while session.redo() {
            check_reflow(&session, &mut engine, "redo tab edit");
        }
    }
}

/// Each Arabic word took two pieces of its paragraph, its own and that of the
/// space, so from some 8,000 words on the paragraph had no lines at all: it
/// was not drawn, and there was no place for a caret.
#[test]
fn a_very_long_arabic_paragraph_is_drawn_in_full() {
    for word in ["كتاب ", "كتاب. ", "كتاب كتاب كتاب 12 "] {
        let text = word.repeat(120_000 / word.len()) + "نهاية";
        let letters: Vec<bool> = text.chars().map(char::is_alphabetic).collect();
        let changes = letters.windows(2).filter(|two| two[0] != two[1]).count();
        assert!(changes > 16_384, "{changes}");
        let body = format!("<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>");
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr><w:tc>{body}</w:tc></w:tr></w:tbl>{body}</w:body></w:document>"#
        );
        let doc = parse(&pack_docx(&[("word/document.xml", xml.as_bytes())])).unwrap();
        let (pages, editable) = layout_for_editing(&doc).unwrap();
        assert!(pages
            .iter()
            .all(|page| page.truncation == TruncationKind::None));
        for block in [0, 1] {
            // All of the text is in some line, but for spaces a line ends with.
            let mut end = 0;
            for src in editable.iter().filter(|src| src.block == block) {
                let line = &pages[src.page].lines[src.line].line;
                assert!(text[end..line.range.start].trim().is_empty());
                assert!(!line.glyphs.is_empty() && !line.truncated);
                end = line.range.end;
            }
            assert_eq!(end, text.len(), "{word}, block {block}");
        }
    }
}

#[test]
fn skipped_columns_align_cell_hits_carets_and_selections_in_both_directions() {
    for rtl in [false, true] {
        let direction = if rtl { "<w:bidiVisual/>" } else { "" };
        let bidi = if rtl { "<w:bidi/>" } else { "" };
        let text = if rtl {
            "\u{633}\u{644}\u{627}\u{645}"
        } else {
            "test"
        };
        let cell = |width| {
            format!(
                r#"<w:tc><w:tcPr><w:tcW w:type="dxa" w:w="{width}"/></w:tcPr><w:p><w:pPr>{bidi}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
            )
        };
        for grid in [
            "",
            r#"<w:tblGrid><w:gridCol w:w="1200"/><w:gridCol w:w="2000"/><w:gridCol w:w="2800"/></w:tblGrid>"#,
        ] {
            let fallback = if grid.is_empty() {
                r#"<w:wBefore w:type="dxa" w:w="1200"/><w:wAfter w:type="dxa" w:w="2800"/>"#
            } else {
                ""
            };
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:tbl><w:tblPr>{direction}<w:tblW w:type="dxa" w:w="6000"/></w:tblPr>{grid}
                <w:tr>{}{}{}</w:tr>
                <w:tr><w:trPr><w:gridBefore w:val="1"/><w:gridAfter w:val="1"/>{fallback}</w:trPr>{}</w:tr>
                </w:tbl></w:body></w:document>"#,
                cell(1200),
                cell(2000),
                cell(2800),
                cell(2000)
            );
            let doc = parse(&pack_docx(&[("word/document.xml", xml.as_bytes())])).unwrap();
            let mut engine = DocumentLayout::new(&doc, true).unwrap();
            engine.ensure_all(&doc).unwrap();
            let source = |r, c| {
                let (page, i) = engine.find_line_for_cursor(0, Some((r, c, 0)), 0).unwrap();
                engine.page_lines(page)[i]
            };
            let expected = source(0, 1).cell.unwrap().3;
            let src = source(1, 0);
            let area = src.cell.unwrap().3;
            assert!((area.x - expected.x).abs() < 0.01);
            assert!((area.w - 100.).abs() < 0.01);
            let page = &engine.pages()[src.page];
            let line = &page.lines[src.line];
            let selected = page.selection(line.start..line.start + text.len());
            assert!(!selected.is_empty());
            for rect in selected {
                assert!(rect.x >= area.x && rect.x + rect.w <= area.x + area.w);
                let hit = page.hit(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
                assert!((line.start..=line.start + text.len()).contains(&hit.byte));
                assert!((area.x..=area.x + area.w).contains(&hit.x));
            }

            // The second row omits the resized column. Its remaining cell
            // must still line up with the middle column of the first row.
            let mut edit = EditSession::from_document(doc);
            edit.size_cells(0, 0..1, 0..1, nosos_core::table::Sizing::Width(90.))
                .unwrap();
            let check = |doc: &nosos_core::Document| {
                let mut layout = DocumentLayout::new(doc, true).unwrap();
                layout.ensure_all(doc).unwrap();
                let bounds = |r, c| {
                    let (page, i) = layout.find_line_for_cursor(0, Some((r, c, 0)), 0).unwrap();
                    layout.page_lines(page)[i].cell.unwrap().3
                };
                let middle = bounds(0, 1);
                let single = bounds(1, 0);
                assert!((middle.x - single.x).abs() < 0.01);
                assert!((middle.w - single.w).abs() < 0.01);
            };
            check(edit.document());
            assert!(edit.undo());
            check(edit.document());
            assert!(edit.redo());
            check(edit.document());
        }
    }
}

#[test]
fn rtl_letterhead_renders_grid_fills_rules_and_a_logo_on_each_page() {
    let main = br#"<w:document xmlns:w="urn:w" xmlns:r="urn:r"><w:body><w:p><w:r><w:t>First</w:t><w:br w:type="page"/><w:t>Second</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr></w:body></w:document>"#;
    let rels = br#"<Relationships><Relationship Id="h" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#;
    let image_rels = br#"<Relationships><Relationship Id="logo" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/logo.png"/></Relationships>"#;
    let header = br#"<w:hdr xmlns:w="urn:w" xmlns:r="urn:r" xmlns:wp="urn:wp" xmlns:a="urn:a" xmlns:pic="urn:pic">
<w:tbl><w:tblPr><w:bidiVisual/><w:tblBorders><w:top w:val="double" w:sz="16" w:color="00AA00"/></w:tblBorders></w:tblPr>
<w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="6000"/></w:tblGrid>
<w:tr><w:trPr><w:trHeight w:val="1800" w:hRule="exact"/></w:trPr>
<w:tc><w:tcPr><w:shd w:fill="AA0022"/></w:tcPr><w:p><w:r><w:drawing><wp:inline><wp:extent cx="254000" cy="254000"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="logo"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:tc>
<w:tc><w:tcPr><w:shd w:fill="FFCC00"/></w:tcPr><w:p><w:r><w:t>Company</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:hdr>"#;
    let bytes = pack_docx(&[
        ("word/document.xml", main),
        ("word/_rels/document.xml.rels", rels),
        ("word/header1.xml", header),
        ("word/_rels/header1.xml.rels", image_rels),
        ("word/media/logo.png", &minimal_png()),
    ]);
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    assert_eq!(pages.len(), 2);
    for page in pages {
        let rect = |color| {
            page.items
                .iter()
                .find_map(|item| match item {
                    nosos_core::Item::Rect(r, c) if *c == color => Some(*r),
                    _ => None,
                })
                .unwrap()
        };
        let red = rect([170, 0, 34]);
        let gold = rect([255, 204, 0]);
        assert!(red.x > gold.x && (gold.w - 2. * red.w).abs() < 0.1);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let rendered = nosos_render::render_checked(&page, 2., &cancel).unwrap();
        assert!(!rendered.partial);
        let pix = rendered.pixmap;
        let count = |rgb: [u8; 3]| {
            pix.pixels()
                .iter()
                .filter(|p| [p.red(), p.green(), p.blue()] == rgb)
                .count()
        };
        assert!(count([170, 0, 34]) > 5000);
        assert!(count([255, 204, 0]) > 10000);
        assert!(count([0, 170, 0]) > 500);
        assert!(count([24, 96, 168]) > 100);
    }
}
