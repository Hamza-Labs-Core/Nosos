// SPDX-License-Identifier: MPL-2.0
//! Find and replace in the window, and in the file it saves.
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Document, Paragraph, Run},
    EditorController, EditorWindow, LookForm,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model, SharedString,
};
use std::{
    cell::RefCell,
    io::{Cursor, Read, Write},
    rc::Rc,
};

#[path = "../../nosos-core/tests/support/rich.rs"]
mod rich;

fn paragraph(text: &str) -> Paragraph {
    Paragraph {
        runs: vec![Run {
            text: text.into(),
            format: Default::default(),
            picture: None,
        }],
        format: Default::default(),
    }
}
fn document(paragraphs: &[&str]) -> Document {
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks = paragraphs
        .iter()
        .map(|text| Block::Paragraph(Box::new(paragraph(text))))
        .collect();
    doc
}
fn show(edit: EditSession) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    // Once for each test, which may show more than one window.
    thread_local!(static READY: () = i_slint_backend_testing::init_no_event_loop());
    READY.with(|_| ());
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let controller = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, controller)
}
fn send(ui: &EditorWindow, command: &str) {
    ui.invoke_dispatch(command.into(), "".into());
}
fn key(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn text(editor: &Rc<RefCell<EditorController>>) -> String {
    editor.borrow().session().full_text()
}

#[test]
fn one_match_after_another_by_keyboard() {
    let (ui, editor) = show(EditSession::from_document(document(&[
        "cat and Cat",
        "cats, CAT",
    ])));
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(&ui, "h");
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    assert!(ui.get_finding() && ui.get_replacing());
    key(&ui, "cat");
    assert_eq!(ui.get_find_text(), "cat");
    key(&ui, Key::Tab);
    ui.set_find_text("cat".into());
    ui.set_replace_text("dog".into());
    // The first press only goes to a match.
    send(&ui, "replace");
    assert_eq!(text(&editor), "cat and Cat\ncats, CAT");
    assert_eq!(ui.get_find_status(), "1 / 4");
    send(&ui, "replace");
    assert_eq!(text(&editor), "dog and Cat\ncats, CAT");
    // The next match is selected at once.
    assert_eq!(ui.get_find_status(), "1 / 3");
    send(&ui, "find-next");
    send(&ui, "replace");
    assert_eq!(text(&editor), "dog and Cat\ndogs, CAT");
    send(&ui, "undo");
    assert_eq!(text(&editor), "dog and Cat\ncats, CAT");
    send(&ui, "undo");
    assert_eq!(text(&editor), "cat and Cat\ncats, CAT");
    assert!(!ui.get_state().undo);
}

#[test]
fn all_matches_are_one_step_and_the_notice_counts_them() {
    let mut doc = document(&["cat Cat CAT cats", "أحمد وأَحْمَد"]);
    doc.header = vec![paragraph("a cat in the header")];
    let (ui, editor) = show(EditSession::from_document(doc));
    ui.set_finding(true);
    ui.set_find_text("cat".into());
    ui.set_replace_text("dog".into());
    ui.set_find_whole(true);
    send(&ui, "replace-all");
    assert!(text(&editor).starts_with("dog Dog DOG cats\n"));
    assert_eq!(
        ui.get_notice(),
        "3 matches were replaced. 1 match can't be edited here, such as text in a note or a comment, or text deleted in review."
    );
    send(&ui, "undo");
    assert!(text(&editor).starts_with("cat Cat CAT cats\n"));
    assert!(!ui.get_state().undo && ui.get_state().redo);
    ui.set_find_whole(false);
    ui.set_find_text("احمد".into());
    ui.set_replace_text("سعيد".into());
    ui.set_find_exact(true);
    send(&ui, "replace-all");
    assert_eq!(ui.get_notice(), "Nothing was replaced.");
    ui.set_find_exact(false);
    ui.set_ui_rtl(true);
    send(&ui, "replace-all");
    assert!(text(&editor).ends_with("\nسعيد وسعيد"));
    assert_eq!(ui.get_notice(), "استُبدلت نتيجتان.");
}

/// A Word file with what must survive around replaced text.
fn package(body: &str) -> Vec<u8> {
    let blank = write_docx(&document(&["x"])).unwrap();
    let mut source = zip::ZipArchive::new(Cursor::new(blank)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..source.len() {
        let mut part = source.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = vec![];
        part.read_to_end(&mut data).unwrap();
        if name == "word/document.xml" {
            data = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            )
            .into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap().into_inner()
}
/// Leave a saved file for the check with the Open XML SDK, where CI asks.
fn keep(name: &str, bytes: &[u8]) {
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            std::path::Path::new(&folder)
                .join(name)
                .with_extension("docx"),
            bytes,
        )
        .unwrap();
    }
}
fn body_of(bytes: &[u8]) -> String {
    let mut xml = String::new();
    zip::ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

#[test]
fn links_bookmarks_fields_and_cells_survive_in_the_saved_file() {
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let body = [
        "<w:p>",
        r#"<w:bookmarkStart w:id="1" w:name="place"/>"#,
        &run("the cat "),
        r#"<w:bookmarkEnd w:id="1"/>"#,
        r#"<w:hyperlink w:anchor="place" w:tooltip="Go"><w:r><w:rPr><w:b/><w:emboss/></w:rPr><w:t>cat link</w:t></w:r></w:hyperlink>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF place </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        &run("cat"),
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        "</w:p>",
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>"#,
        &format!("<w:p>{}</w:p>", run("one cat")),
        r#"<w:p><w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">second </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>cat</w:t></w:r></w:p>"#,
        "</w:tc></w:tr></w:tbl><w:p/>",
    ]
    .concat();
    let source = package(&body);
    let (ui, editor) = show(EditSession::open(&source).unwrap());
    ui.set_finding(true);
    ui.set_find_text("cat".into());
    ui.set_replace_text("lion".into());
    send(&ui, "replace-all");
    assert_eq!(ui.get_notice(), "5 matches were replaced.");
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    keep("replace", &saved);
    let xml = body_of(&saved);
    assert!(!xml.contains("cat"), "{xml}");
    for kept in [
        r#"<w:bookmarkStart w:id="1" w:name="place"/>"#,
        r#"<w:bookmarkEnd w:id="1"/>"#,
        r#"w:anchor="place""#,
        r#"w:tooltip="Go""#,
        "<w:emboss/>",
        " REF place </w:instrText>",
        r#"w:fldCharType="separate""#,
    ] {
        assert!(xml.contains(kept), "{kept} in {xml}");
    }
    // The new words are the result of the field, as the old ones were.
    let field = xml.split(r#""separate""#).nth(1).unwrap();
    assert!(
        field.split(r#""end""#).next().unwrap().contains("lion"),
        "{xml}"
    );
    let again = EditSession::open(&saved).unwrap();
    assert_eq!(again.full_text(), text(&editor));
    // Undone, the file is the one it was.
    send(&ui, "undo");
    let back = write_docx(editor.borrow().session().document()).unwrap();
    assert_eq!(body_of(&back), body_of(&source));
}

#[test]
fn a_field_and_a_bookmark_around_a_whole_match_stay() {
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let body = [
        "<w:p>",
        &run("cat"),
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF Name </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        &run("cat"),
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r><w:bookmarkStart w:id="1" w:name="Name"/>"#,
        &run("cat"),
        r#"<w:bookmarkEnd w:id="1"/></w:p>"#,
    ]
    .concat();
    let (ui, editor) = show(EditSession::open(&package(&body)).unwrap());
    ui.set_finding(true);
    ui.set_find_text("cat".into());
    ui.set_replace_text("lion".into());
    send(&ui, "replace-all");
    assert_eq!(text(&editor), "lionlionlion");
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    keep("replace-whole-field", &saved);
    let xml = body_of(&saved);
    let order: Vec<usize> = [
        ">lion<",
        r#""begin""#,
        "REF Name",
        r#""separate""#,
        ">lion<",
        r#""end""#,
        "bookmarkStart",
        ">lion<",
        "bookmarkEnd",
    ]
    .iter()
    .scan(0, |from, what| {
        let at = *from + xml[*from..].find(what)?;
        *from = at + 1;
        Some(at)
    })
    .collect();
    assert_eq!(order.len(), 9, "{xml}");
}

/// `package`, with one more relationship: rId900, an external hyperlink.
fn package_with_link(body: &str, target: &str) -> Vec<u8> {
    let source = package(body);
    let mut source = zip::ZipArchive::new(Cursor::new(source)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..source.len() {
        let mut part = source.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = vec![];
        part.read_to_end(&mut data).unwrap();
        if name == "word/_rels/document.xml.rels" {
            data = String::from_utf8(data)
                .unwrap()
                .replace(
                    "</Relationships>",
                    &format!(
                        r#"<Relationship Id="rId900" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="{target}" TargetMode="External"/></Relationships>"#
                    ),
                )
                .into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap().into_inner()
}
fn replaced(source: &[u8], find: &str, with: &str) -> String {
    let (ui, editor) = show(EditSession::open(source).unwrap());
    ui.set_finding(true);
    ui.set_find_text(find.into());
    ui.set_replace_text(with.into());
    send(&ui, "replace-all");
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    body_of(&saved)
}

#[test]
fn a_link_inside_the_document_stays_when_all_its_text_is_replaced() {
    let xml = replaced(
        &package(
            r#"<w:p><w:bookmarkStart w:id="1" w:name="place"/><w:bookmarkEnd w:id="1"/><w:r><w:t xml:space="preserve">see </w:t></w:r><w:hyperlink w:anchor="place" w:tooltip="Go"><w:r><w:t>cat</w:t></w:r></w:hyperlink><w:r><w:t xml:space="preserve"> now</w:t></w:r></w:p>"#,
        ),
        "cat",
        "lion",
    );
    assert!(xml.contains(r#"w:anchor="place""#), "{xml}");
    assert!(xml.contains(r#"w:tooltip="Go""#), "{xml}");
}

#[test]
fn a_link_to_a_file_stays_when_all_its_text_is_replaced() {
    for target in [
        "file:///C:/work/budget.xlsx",
        "budget.xlsx",
        "tel:+96512345",
    ] {
        let xml = replaced(
            &package_with_link(
                r#"<w:p><w:r><w:t xml:space="preserve">see </w:t></w:r><w:hyperlink xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rId900"><w:r><w:t>cat</w:t></w:r></w:hyperlink><w:r><w:t xml:space="preserve"> now</w:t></w:r></w:p>"#,
                target,
            ),
            "cat",
            "lion",
        );
        assert!(xml.contains("rId900"), "{target}: {xml}");
    }
}

#[test]
fn a_simple_field_keeps_the_text_replaced_in_it() {
    for words in ["cat", "cat corp"] {
        let xml = replaced(
            &package(&format!(
                r#"<w:p><w:r><w:t xml:space="preserve">by </w:t></w:r><w:fldSimple w:instr=" DOCPROPERTY Company "><w:r><w:t>{words}</w:t></w:r></w:fldSimple><w:r><w:t xml:space="preserve"> now</w:t></w:r></w:p>"#
            )),
            "cat",
            "lion",
        );
        let inside = xml
            .split("<w:fldSimple")
            .nth(1)
            .and_then(|x| x.split("</w:fldSimple>").next())
            .unwrap_or_default();
        assert!(inside.contains("lion"), "{words}: {xml}");
    }
}

#[test]
fn many_matches_in_one_paragraph_leave_other_fields_and_bookmarks_alone() {
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let many = "supplier, ".repeat(120);
    let body = [
        "<w:p>",
        &run(&many),
        r#"<w:bookmarkStart w:id="1" w:name="Price"/>"#,
        &run("ninety"),
        r#"<w:bookmarkEnd w:id="1"/>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF Price </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        &run("ninety"),
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        &run(&many),
        "</w:p>",
    ]
    .concat();
    let xml = replaced(&package(&body), "supplier", "xxxxxxxx");
    assert!(xml.contains(r#"w:name="Price""#), "{xml}");
    assert!(xml.contains(" REF Price "), "{xml}");
}

#[test]
fn patterns_put_their_groups_into_the_text_in_one_step() {
    const TEXT: &str = "Ann Lee, Bob Roe\n12 or ٣٤";
    let (ui, editor) = show(EditSession::from_document(document(&[
        "Ann Lee, Bob Roe",
        "12 or ٣٤",
    ])));
    ui.set_finding(true);
    ui.set_replacing(true);
    // The wildcards of Word.
    ui.set_find_mode(1);
    ui.set_find_text("(<[A-Z][a-z]@>) (<[A-Z][a-z]@>)".into());
    ui.set_replace_text(r"\2 \1".into());
    send(&ui, "replace");
    send(&ui, "replace");
    assert!(text(&editor).starts_with("Lee Ann, Bob Roe\n"));
    send(&ui, "undo");
    send(&ui, "replace-all");
    assert!(text(&editor).starts_with("Lee Ann, Roe Bob\n"));
    assert_eq!(ui.get_notice(), "2 matches were replaced.");
    send(&ui, "undo");
    assert_eq!(text(&editor), TEXT);
    assert!(!ui.get_state().undo && ui.get_state().redo);
    send(&ui, "redo");
    assert!(text(&editor).starts_with("Lee Ann, Roe Bob\n"));
    send(&ui, "undo");
    // Regular expressions.
    ui.set_find_mode(2);
    ui.set_find_text(r"\d+".into());
    ui.set_replace_text("<$&>".into());
    send(&ui, "replace-all");
    assert!(text(&editor).ends_with("\n<12> or <٣٤>"));
    send(&ui, "undo");
    // As words, the same letters mean only themselves.
    ui.set_find_mode(0);
    send(&ui, "replace-all");
    assert_eq!(ui.get_notice(), "Nothing was replaced.");
    assert_eq!(text(&editor), TEXT);
    assert!(!ui.get_state().undo);
}

#[test]
fn a_group_is_the_one_that_was_found_in_the_text() {
    const TEXT: &str = "<w:p><w:r><w:t>afoo</w:t></w:r></w:p>";
    let body = format!("{TEXT}{}", rich::HEADED);
    let file = rich::docx(&body, &[("header1", "header", "hdr", TEXT)]);
    let (ui, editor) = show(EditSession::open(&file).unwrap());
    ui.set_finding(true);
    ui.set_replacing(true);
    ui.set_find_mode(2);
    ui.set_find_text("^(foo)|(foo)".into());
    ui.set_replace_text("[$1|$2]".into());
    // The first press goes to the match.
    send(&ui, "replace");
    assert_eq!(text(&editor), "afoo");
    send(&ui, "replace");
    assert_eq!(text(&editor), "a[|foo]", "{}", ui.get_notice());
    send(&ui, "undo");
    assert_eq!(text(&editor), "afoo");
    send(&ui, "replace-all");
    assert_eq!(text(&editor), "a[|foo]");
    assert_eq!(ui.get_notice(), "2 matches were replaced.");
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    let saved = EditSession::open(&saved).unwrap();
    // The headers of a Word file are among its running stories.
    let headers = saved.document().running.values().flatten();
    let words = headers.flat_map(|p| &p.runs);
    let words: String = words.map(|run| run.text.as_str()).collect();
    assert_eq!(words, "a[|foo]");
}

#[test]
fn a_group_that_the_pattern_does_not_have_replaces_nothing() {
    let body = format!("<w:p><w:r><w:t>a foo foo</w:t></w:r></w:p>{}", rich::HEADED);
    let header = "<w:p><w:r><w:t>foo</w:t></w:r></w:p>";
    let file = rich::docx(&body, &[("header1", "header", "hdr", header)]);
    for (arabic, told) in [
        (false, "Nothing was replaced. The new text has the number"),
        (true, "لم يُستبدل شيء. في النص البديل رقم مجموعة"),
    ] {
        let (ui, editor) = show(EditSession::open(&file).unwrap());
        ui.set_ui_rtl(arabic);
        ui.set_finding(true);
        ui.set_replacing(true);
        let before = format!("{:?}", editor.borrow().session().document());
        for (mode, with) in [(1, r"\2"), (2, "$2"), (2, r"[$1] \3")] {
            ui.set_find_mode(mode);
            ui.set_find_text("(foo)".into());
            ui.set_replace_text(with.into());
            send(&ui, "find-next");
            for command in ["replace", "replace", "replace-all"] {
                ui.set_notice("".into());
                send(&ui, command);
                let notice = ui.get_notice();
                assert!(notice.starts_with(told), "{with}: {notice}");
                let now = format!("{:?}", editor.borrow().session().document());
                assert_eq!(now, before, "{with}");
                assert!(!ui.get_state().undo && !ui.get_state().redo);
            }
        }
        // One that is there and finds nothing gives nothing.
        ui.set_find_mode(2);
        ui.set_find_text("(x)?foo".into());
        ui.set_replace_text("[$1]".into());
        send(&ui, "replace-all");
        assert_eq!(text(&editor), "a [] []", "{}", ui.get_notice());
        send(&ui, "undo");
        assert_eq!(text(&editor), "a foo foo");
        ui.hide().unwrap();
    }
}

#[test]
fn a_search_that_stops_at_its_limit_replaces_nothing() {
    // Each of the letters is looked at again from every match before it.
    let long = "a ".repeat(400);
    for (arabic, told) in [
        (false, "Nothing was replaced. The pattern is too complex"),
        (true, "لم يُستبدل شيء. النمط معقد"),
    ] {
        for place in 0..4 {
            let second = if place == 0 { long.as_str() } else { "a" };
            let mut doc = document(&["a cat", second]);
            let aside = vec![paragraph(&long)];
            match place {
                1 => doc.header = aside,
                2 => doc.footer = aside,
                3 => doc.footnotes = aside,
                _ => {}
            }
            let (ui, editor) = show(EditSession::from_document(doc));
            ui.set_ui_rtl(arabic);
            let before = format!("{:?}", editor.borrow().session().document());
            ui.set_finding(true);
            ui.set_replacing(true);
            ui.set_find_mode(2);
            ui.set_find_text("a.*?b|a".into());
            ui.set_replace_text("x".into());
            // Also after the same search was made to go to a match.
            for first in ["", "find-next"] {
                if !first.is_empty() {
                    send(&ui, first);
                }
                ui.set_notice("".into());
                send(&ui, "replace-all");
                let notice = ui.get_notice();
                assert!(notice.starts_with(told), "{place}: {notice}");
                let now = format!("{:?}", editor.borrow().session().document());
                assert_eq!(now, before, "{place}");
                assert!(!ui.get_state().undo && !ui.get_state().redo);
            }
            // One that reads every text to its end does replace.
            ui.set_find_mode(0);
            ui.set_find_text("cat".into());
            send(&ui, "replace-all");
            assert!(text(&editor).starts_with("a x\n"), "{}", ui.get_notice());
            ui.hide().unwrap();
        }
    }
}

#[test]
fn text_in_a_locked_control_is_not_replaced() {
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let inner = format!(
        r#"<w:sdt><w:sdtPr><w:id w:val="6"/><w:text/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>"#,
        run("cat")
    );
    // The lock is one of the control around the one with the text.
    let held = format!(
        r#"<w:sdt><w:sdtPr><w:id w:val="5"/><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent>{inner}</w:sdtContent></w:sdt>"#
    );
    let body = format!("<w:p>{}{held}{}</w:p>", run("cat "), run(" cat"));
    let (ui, editor) = show(EditSession::open(&package(&body)).unwrap());
    ui.set_finding(true);
    ui.set_replacing(true);
    ui.set_find_text("cat".into());
    ui.set_replace_text("dog".into());
    send(&ui, "replace-all");
    assert_eq!(text(&editor), "dog cat dog");
    assert_eq!(
        ui.get_notice(),
        "2 matches were replaced. 1 match can't be edited here, such as text in a note or a comment, or text deleted in review."
    );
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    let again = EditSession::open(&saved).unwrap();
    let (controls, _) = again.content_controls(None).unwrap();
    assert_eq!(controls.len(), 2);
    assert!(controls.iter().all(|c| c.text == "cat"), "{controls:?}");
    // The one that is left is found, and said to be locked.
    for (arabic, told) in [
        (false, "This match can't be edited here"),
        (true, "لا يمكن تعديل هذه النتيجة هنا"),
    ] {
        ui.set_ui_rtl(arabic);
        send(&ui, "find-next");
        ui.set_notice("".into());
        send(&ui, "replace");
        assert!(ui.get_notice().starts_with(told), "{}", ui.get_notice());
        assert_eq!(text(&editor), "dog cat dog");
    }
}

#[test]
fn a_pattern_that_cannot_be_read_is_explained_in_both_languages() {
    let (ui, editor) = show(EditSession::from_document(document(&["a (b"])));
    ui.set_finding(true);
    for (arabic, bad, large) in [
        (
            false,
            "This search pattern can't be read.",
            "This search pattern is too long",
        ),
        (true, "تعذّرت قراءة نمط البحث.", "نمط البحث أطول"),
    ] {
        ui.set_ui_rtl(arabic);
        for mode in [1, 2] {
            ui.set_find_mode(mode);
            for (words, told) in [("(b", bad), ("a{999}", large)] {
                ui.set_find_text(words.into());
                for command in ["find-next", "replace", "replace-all"] {
                    ui.set_notice("".into());
                    send(&ui, command);
                    assert!(ui.get_notice().starts_with(told), "{}", ui.get_notice());
                }
            }
        }
    }
    assert_eq!(text(&editor), "a (b");
    assert!(!ui.get_state().undo);
}

#[test]
fn text_is_found_by_its_look_and_gets_another_in_the_header_too() {
    const BOLD: &str = r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">cat </w:t></w:r><w:r><w:t>cat</w:t></w:r></w:p>"#;
    let body = format!("{BOLD}{}", rich::HEADED);
    let file = rich::docx(&body, &[("header1", "header", "hdr", BOLD)]);
    let (ui, editor) = show(EditSession::open(&file).unwrap());
    ui.set_finding(true);
    ui.set_replacing(true);
    ui.set_find_text("cat".into());
    ui.set_replace_text("dog".into());
    ui.set_find_look(LookForm {
        bold: 1,
        ..Default::default()
    });
    ui.set_replace_look(LookForm {
        underline: 1,
        color: "C00000".into(),
        ..Default::default()
    });
    send(&ui, "replace-all");
    assert_eq!(text(&editor), "dog cat");
    assert!(ui.get_notice().starts_with("2 matches were replaced."));
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    let mut header = String::new();
    zip::ZipArchive::new(Cursor::new(&saved))
        .unwrap()
        .by_name("word/header1.xml")
        .unwrap()
        .read_to_string(&mut header)
        .unwrap();
    for part in [body_of(&saved), header] {
        assert!(part.contains("dog") && part.contains("<w:t>cat</w:t>"));
        assert!(part.contains(r#"w:val="single""#) && part.contains("C00000"));
    }
    keep("replace-look", &saved);
    send(&ui, "undo");
    assert_eq!(text(&editor), "cat cat");
    assert!(!ui.get_state().undo);
    // Without words, all text of that look gets the new one and stays.
    ui.set_find_text("".into());
    ui.set_replace_text("".into());
    send(&ui, "replace-all");
    assert_eq!(text(&editor), "cat cat");
    let editor = editor.borrow();
    let Block::Paragraph(p) = &editor.session().document().blocks[0] else {
        panic!("no paragraph");
    };
    let looks = p.runs.iter().map(|r| (r.format.bold, r.format.underline));
    let looks: Vec<(bool, bool)> = looks.collect();
    assert_eq!(looks, [(true, true), (false, false)]);
}

#[test]
fn a_style_is_found_by_its_name_in_the_language_of_the_window() {
    let (ui, editor) = show(EditSession::new_blank(false));
    ui.invoke_dispatch("text".into(), "title".into());
    ui.invoke_dispatch("style".into(), "+heading 1".into());
    ui.set_finding(true);
    ui.set_replacing(true);
    let style = |name: &str| LookForm {
        paragraph: name.into(),
        ..Default::default()
    };
    for (arabic, any, old, new) in [
        (false, "Any style", "Heading 1", "Heading 2"),
        (true, "أي نمط", "عنوان 2", "عنوان 1"),
    ] {
        ui.set_ui_rtl(arabic);
        send(&ui, "find-options");
        let names: Vec<SharedString> = ui.get_find_styles().iter().collect();
        assert_eq!(names[0], any);
        assert!(names.iter().any(|name| name == old));
        assert_eq!(ui.get_find_text_styles().row_data(0).unwrap(), any);
        ui.set_find_look(style(old));
        ui.set_replace_look(style(new));
        send(&ui, "replace-all");
        assert_eq!(ui.get_state().style_name, new, "{}", ui.get_notice());
        assert_eq!(text(&editor), "title");
        // There is none left.
        send(&ui, "replace-all");
        assert!(matches!(
            ui.get_notice().as_str(),
            "Nothing was replaced." | "لم يُستبدل شيء."
        ));
    }
    send(&ui, "undo");
    assert_eq!(ui.get_state().style_name, "عنوان 2");
    ui.set_find_look(style("No such style"));
    send(&ui, "find-next");
    assert!(!ui.get_notice().is_empty());
}
