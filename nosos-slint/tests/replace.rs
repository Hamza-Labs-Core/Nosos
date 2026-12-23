// SPDX-License-Identifier: MPL-2.0
//! Find and replace in the window, and in the file it saves.
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Document, Paragraph, Run},
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{
    cell::RefCell,
    io::{Cursor, Read, Write},
    rc::Rc,
};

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
        "3 matches were replaced. 1 match can't be edited here, such as text in a header, a note or a comment, or text deleted in review."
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
