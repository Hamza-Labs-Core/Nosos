// SPDX-License-Identifier: MPL-2.0
//! Single-language compact info bar notices for viewer and editor windows.
use nosos_core::edit::EditSession;
use nosos_slint::{
    document_notice, truncated_notice, undrawn_notice, EditorController, EditorWindow, Session,
};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart""#;

fn docx(body: &str) -> Vec<u8> {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document {NS}><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>"#
    );
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    w.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    w.write_all(xml.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

fn has_arabic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c))
}

fn has_latin_word(s: &str) -> bool {
    s.split_whitespace()
        .any(|w| w != "SmartArt" && w.chars().any(|c| c.is_ascii_alphabetic()))
}

#[test]
fn viewer_separates_undrawn_objects_from_display_limits_in_one_language() {
    i_slint_backend_testing::init_no_event_loop();

    // 1. Document with an undrawn chart: info notice names charts, NOT a display limit.
    let chart = r#"<w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="1270000"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId1"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let session = Session::open(&docx(chart)).unwrap();
    assert!(!session.truncated);
    assert!(session.undrawn);

    let en = document_notice(&session, false);
    let ar = document_notice(&session, true);
    assert!(en.contains("charts"), "{en}");
    assert!(!en.contains("limit"), "{en}");
    assert!(
        !has_arabic(&en),
        "English notice must not contain Arabic: {en}"
    );
    assert!(ar.contains("المخططات"), "{ar}");
    assert!(
        !has_latin_word(&ar),
        "Arabic notice must not contain English words: {ar}"
    );

    let win = nosos_slint::window(session).unwrap();
    assert!(!win.get_document_truncated());
    win.set_rtl(false);
    assert_eq!(win.get_document_notice().as_str(), en);
    win.set_rtl(true);
    assert_eq!(win.get_document_notice().as_str(), ar);

    // 2. Truncated document: notice names pages shown and reassures file is unchanged.
    let wide_table = format!(
        "<w:p><w:r><w:t>kept</w:t></w:r></w:p><w:tbl><w:tr>{}</w:tr></w:tbl>",
        "<w:tc><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc>".repeat(66)
    );
    let session = Session::open(&docx(&wide_table)).unwrap();
    assert!(session.truncated);
    assert!(!session.pages()[0].text.contains("Display limit reached"));

    let en = document_notice(&session, false);
    let ar = document_notice(&session, true);
    assert!(
        en.contains("too large") && en.contains("hasn't been changed"),
        "{en}"
    );
    assert!(!has_arabic(&en), "{en}");
    assert!(has_arabic(&ar) && !has_latin_word(&ar), "{ar}");

    let multi_en = truncated_notice(180, false);
    let multi_ar = truncated_notice(180, true);
    assert!(multi_en.contains("1–180"), "{multi_en}");
    assert!(multi_ar.contains("1–180"), "{multi_ar}");
    assert!(!has_arabic(&multi_en) && !has_latin_word(&multi_ar));
}

#[test]
fn editor_opens_undrawn_chart_and_shows_single_language_notice() {
    i_slint_backend_testing::init_no_event_loop();
    let chart = r#"<w:p><w:r><w:t>Editable</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="1270000"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId1"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let edit = EditSession::open(&docx(chart)).unwrap();
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let _ctrl = EditorController::new(edit, None).unwrap().attach(&ui);
    let en = ui.get_notice().to_string();
    assert!(en.contains("charts") && !has_arabic(&en), "{en}");
    assert!(!en.contains("Undo") && !en.contains("تراجع"), "{en}");

    ui.invoke_dispatch("language".into(), "".into());
    let ar = ui.get_notice().to_string();
    assert!(ar.contains("المخططات") && !has_latin_word(&ar), "{ar}");
    assert!(!ar.contains("تراجع"), "{ar}");

    // Mixed kinds list naturally in both languages.
    let kinds = [
        nosos_core::UndrawnKind::Chart,
        nosos_core::UndrawnKind::Shape,
        nosos_core::UndrawnKind::SmartArt,
    ];
    let list_en = undrawn_notice(&kinds, true, false);
    let list_ar = undrawn_notice(&kinds, true, true);
    assert!(
        list_en.contains("charts, shapes, and SmartArt diagrams"),
        "{list_en}"
    );
    assert!(
        list_ar.contains("المخططات والأشكال ورسوم SmartArt"),
        "{list_ar}"
    );
}
