// SPDX-License-Identifier: MPL-2.0
//! Single-language compact info bar notices for viewer and editor windows.
use nosos_core::{edit::EditSession, TruncationKind, UndrawnKind};
use nosos_slint::{
    document_notice, truncated_notice, truncation_notice, undrawn_notice, EditorController,
    EditorWindow, Session,
};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart""#;

fn docx(body: &str) -> Vec<u8> {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document {NS}><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>"#
    );
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    w.start_file(
        "word/document.xml",
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )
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
fn viewer_separates_undrawn_objects_and_three_truncation_cases_in_one_language() {
    i_slint_backend_testing::init_no_event_loop();

    // 1. Single undrawn chart: counted accurately in EN and AR, NOT a display limit.
    let chart = r#"<w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="1270000"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId1"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let session = Session::open(&docx(chart)).unwrap();
    assert!(!session.truncated);
    assert_eq!(session.truncation, TruncationKind::None);
    assert!(session.undrawn);
    assert_eq!(session.undrawn_counts, [(UndrawnKind::Chart, 1)]);

    let en = document_notice(&session, false);
    let ar = document_notice(&session, true);
    assert!(en.contains("1 chart isn't shown"), "{en}");
    assert!(!en.contains("limit"), "{en}");
    assert!(!has_arabic(&en), "{en}");
    assert!(ar.contains("مخطط واحد"), "{ar}");
    assert!(!has_latin_word(&ar), "{ar}");

    let win = nosos_slint::window(session).unwrap();
    assert!(!win.get_document_truncated());
    win.set_rtl(false);
    assert_eq!(win.get_document_notice().as_str(), en);
    win.set_rtl(true);
    assert_eq!(win.get_document_notice().as_str(), ar);

    // 2. Local omission (oversized paragraph skipped while the rest of the page is shown):
    // must NOT claim the whole document is too large or only pages 1..N are shown, and must NOT block saving.
    let local_omission = format!(
        "<w:p><w:r><w:t>{}</w:t></w:r></w:p><w:p><w:r><w:t>kept</w:t></w:r></w:p>",
        "a".repeat(135_000)
    );
    let doc_local = nosos_core::parse(&docx(&local_omission)).unwrap();
    assert!(
        !doc_local.incomplete(),
        "local omission must not block saving"
    );
    let session = Session::from_document(&doc_local).unwrap();
    assert_eq!(session.truncation, TruncationKind::LocalOmission);
    let local_en = document_notice(&session, false);
    let local_ar = document_notice(&session, true);
    assert!(
        local_en.contains("Some content couldn't be displayed"),
        "{local_en}"
    );
    assert!(
        !local_en.contains("too large") && !local_en.contains("pages 1"),
        "{local_en}"
    );
    assert!(!has_arabic(&local_en), "{local_en}");
    assert!(local_ar.contains("تعذّر عرض جزء من المحتوى"), "{local_ar}");
    assert!(!has_latin_word(&local_ar), "{local_ar}");

    // 3. Incomplete file read (>64-column table): blocks saving and says file wasn't read in full.
    let wide_table = format!(
        "<w:p><w:r><w:t>kept</w:t></w:r></w:p><w:tbl><w:tr>{}</w:tr></w:tbl>",
        "<w:tc><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc>".repeat(66)
    );
    let doc_unread = nosos_core::parse(&docx(&wide_table)).unwrap();
    assert!(doc_unread.incomplete(), "incomplete read must block saving");
    let session = Session::from_document(&doc_unread).unwrap();
    assert_eq!(session.truncation, TruncationKind::IncompleteRead);
    assert!(!session.pages()[0].text.contains("Display limit reached"));

    let en = document_notice(&session, false);
    let ar = document_notice(&session, true);
    assert!(
        en.contains("wasn't read in full") && en.contains("saving is disabled"),
        "{en}"
    );
    assert!(!has_arabic(&en), "{en}");
    assert!(
        ar.contains("لم يُقرأ") && ar.contains("تُعرض الصفحة 1 فقط"),
        "{ar}"
    );
    assert!(!has_latin_word(&ar), "{ar}");

    // 4. Layout stopped early: exact 1, 2, and 3+ page wording in EN and AR.
    let p1_ar = truncated_notice(1, true);
    let p2_ar = truncated_notice(2, true);
    let p180_ar = truncated_notice(180, true);
    assert!(
        p1_ar.contains("تُعرض الصفحة 1 فقط") && !has_latin_word(&p1_ar),
        "{p1_ar}"
    );
    assert!(
        p2_ar.contains("تُعرض الصفحتان 1 و2 فقط") && !has_latin_word(&p2_ar),
        "{p2_ar}"
    );
    assert!(
        p180_ar.contains("تُعرض الصفحات 1–180 فقط") && !has_latin_word(&p180_ar),
        "{p180_ar}"
    );

    let p1_en = truncated_notice(1, false);
    let p2_en = truncated_notice(2, false);
    let p180_en = truncated_notice(180, false);
    assert!(
        p1_en.contains("page 1 only") && !has_arabic(&p1_en),
        "{p1_en}"
    );
    assert!(
        p2_en.contains("pages 1–2") && !has_arabic(&p2_en),
        "{p2_en}"
    );
    assert!(
        p180_en.contains("pages 1–180") && !has_arabic(&p180_en),
        "{p180_en}"
    );

    let unread_2_ar = truncation_notice(TruncationKind::IncompleteRead, 2, true);
    assert!(
        unread_2_ar.contains("تُعرض الصفحتان 1 و2 فقط") && !has_latin_word(&unread_2_ar),
        "{unread_2_ar}"
    );
}

#[test]
fn editor_opens_undrawn_charts_and_uses_exact_counts_and_arabic_plurals() {
    i_slint_backend_testing::init_no_event_loop();
    let chart = r#"<w:p><w:r><w:t>Editable</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="1270000"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId1"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let edit = EditSession::open(&docx(chart)).unwrap();
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let _ctrl = EditorController::new(edit, None).unwrap().attach(&ui);
    let en = ui.get_notice().to_string();
    assert!(
        en.contains("1 chart isn't shown") && !has_arabic(&en),
        "{en}"
    );
    assert!(!en.contains("Undo") && !en.contains("تراجع"), "{en}");

    ui.invoke_dispatch("language".into(), "".into());
    let ar = ui.get_notice().to_string();
    assert!(ar.contains("مخطط واحد") && !has_latin_word(&ar), "{ar}");
    assert!(!ar.contains("تراجع"), "{ar}");

    // Arabic number forms: 1, 2, 3..10, 11+, and ASCII digits 123.
    assert!(
        undrawn_notice(&[(UndrawnKind::Chart, 1)], false, false).contains("1 chart isn't shown")
    );
    assert!(
        undrawn_notice(&[(UndrawnKind::Chart, 3)], false, false).contains("3 charts aren't shown")
    );
    assert!(undrawn_notice(&[(UndrawnKind::Chart, 1)], false, true).contains("مخطط واحد"));
    assert!(undrawn_notice(&[(UndrawnKind::Chart, 2)], false, true).contains("مخططان"));
    assert!(undrawn_notice(&[(UndrawnKind::Chart, 3)], false, true).contains("3 مخططات"));
    assert!(undrawn_notice(&[(UndrawnKind::Chart, 11)], false, true).contains("11 مخططًا"));

    // Linked picture notice: exact EN and AR feminine plural forms.
    let lp1_en = undrawn_notice(&[(UndrawnKind::LinkedPicture, 1)], false, false);
    let lp3_en = undrawn_notice(&[(UndrawnKind::LinkedPicture, 3)], false, false);
    let lp1_ar = undrawn_notice(&[(UndrawnKind::LinkedPicture, 1)], false, true);
    let lp2_ar = undrawn_notice(&[(UndrawnKind::LinkedPicture, 2)], false, true);
    let lp3_ar = undrawn_notice(&[(UndrawnKind::LinkedPicture, 3)], false, true);
    let lp11_ar = undrawn_notice(&[(UndrawnKind::LinkedPicture, 11)], false, true);
    assert!(
        lp1_en.contains("1 linked picture isn't shown")
            && lp1_en.contains("Its link stays in the document")
            && !has_arabic(&lp1_en),
        "{lp1_en}"
    );
    assert!(
        lp3_en.contains("3 linked pictures aren't shown")
            && lp3_en.contains("Their links stay in the document")
            && !has_arabic(&lp3_en),
        "{lp3_en}"
    );
    assert!(
        lp1_ar.contains("صورة مرتبطة واحدة غير معروضة")
            && lp1_ar.contains("رابطها")
            && !has_latin_word(&lp1_ar),
        "{lp1_ar}"
    );
    assert!(
        lp2_ar.contains("صورتان مرتبطتان غير معروضتان")
            && lp2_ar.contains("رابطاهما")
            && !has_latin_word(&lp2_ar),
        "{lp2_ar}"
    );
    assert!(
        lp3_ar.contains("3 صور مرتبطة غير معروضة")
            && lp3_ar.contains("روابطها")
            && !has_latin_word(&lp3_ar),
        "{lp3_ar}"
    );
    assert!(
        lp11_ar.contains("11 صورة مرتبطة غير معروضة")
            && lp11_ar.contains("روابطها")
            && !has_latin_word(&lp11_ar),
        "{lp11_ar}"
    );

    // Mixed kinds list naturally in both languages.
    let counts = [
        (UndrawnKind::Chart, 1),
        (UndrawnKind::Shape, 2),
        (UndrawnKind::SmartArt, 3),
    ];
    let list_en = undrawn_notice(&counts, true, false);
    let list_ar = undrawn_notice(&counts, true, true);
    assert!(
        list_en.contains("1 chart, 2 shapes, and 3 SmartArt diagrams aren't shown"),
        "{list_en}"
    );
    assert!(
        list_ar.contains("مخطط واحد وشكلان و3 رسوم SmartArt"),
        "{list_ar}"
    );
    assert!(!has_arabic(&list_en) && !has_latin_word(&list_ar));
}

#[test]
fn notices_all_truncation_kinds_and_counts() {
    use nosos_core::TruncationKind::*;
    for k in [LocalOmission, LayoutStopped, IncompleteRead] {
        for n in [1, 2, 3] {
            let ar = truncation_notice(k, n, true);
            let en = truncation_notice(k, n, false);
            assert!(!ar.is_empty() && !en.is_empty());
        }
    }
    assert!(truncated_notice(2, true).contains("الصفحتان"));
    for n in [1, 2, 3, 11, 100] {
        for k in [UndrawnKind::Chart, UndrawnKind::LinkedPicture] {
            assert!(!undrawn_notice(&[(k, n)], true, true).is_empty());
            assert!(!undrawn_notice(&[(k, n)], false, false).is_empty());
        }
    }
}

#[test]
fn mixed_notices_keep_only_the_picture_links() {
    for editing in [true, false] {
        for arabic in [true, false] {
            for charts in [1, 2, 3, 11] {
                for pictures in [1, 2, 3, 11] {
                    let chart = (UndrawnKind::Chart, charts);
                    let linked = (UndrawnKind::LinkedPicture, pictures);
                    let msg = undrawn_notice(&[linked, chart], editing, arabic);
                    let link = match (arabic, pictures) {
                        (true, 1) => "رابطها",
                        (true, 2) => "رابطاهما",
                        (true, _) => "روابطها",
                        (false, 1) => "Its link stays",
                        (false, _) => "Their links stay",
                    };
                    assert!(msg.contains(link), "{msg}");
                    assert!(msg.starts_with(&undrawn_notice(&[chart], editing, arabic)));
                    assert!(!msg.contains(['٠', '١', '٢', '٣', '٤', '٥', '٦', '٧', '٨', '٩']));
                }
            }
        }
    }
}
