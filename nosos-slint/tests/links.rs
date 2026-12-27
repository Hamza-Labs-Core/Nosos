// SPDX-License-Identifier: MPL-2.0
//! Links in the window: added, changed, removed and followed, and in the file
//! that is saved.
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Document, Format, Paragraph, Run},
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    io::{Cursor, Read, Write},
    rc::Rc,
};

fn document(lines: &[(&str, u8)]) -> Document {
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks = lines
        .iter()
        .map(|(text, heading)| {
            Block::Paragraph(Box::new(Paragraph {
                format: Format {
                    heading: *heading,
                    ..Default::default()
                },
                runs: vec![Run {
                    text: (*text).into(),
                    format: Format::default(),
                    picture: None,
                }],
            }))
        })
        .collect();
    doc
}
fn show(edit: EditSession) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop()
    }
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let controller = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, controller)
}
#[test]
fn go_to_and_outline_commands() {
    let (ui, _controller) = show(EditSession::from_document(document(&[
        ("Start", 0),
        ("One", 1),
        ("Child", 2),
        ("Body", 0),
        ("Two", 1),
    ])));
    with_control(&ui, "g");
    assert_eq!(ui.get_dialog(), "goto");
    ui.invoke_dispatch("goto-run".into(), "1:٣".into());
    assert_eq!(ui.get_state().block, 4);
    assert_eq!(ui.get_dialog(), "");
    send(&ui, "chapter-up");
    assert_eq!(ui.get_state().block, 1);
    assert_eq!(ui.get_outline().row_data(1).unwrap().title, "Two");
    send(&ui, "chapter-lower");
    assert_eq!(ui.get_state().heading, 2);
    send(&ui, "chapter-raise");
    assert_eq!(ui.get_state().heading, 1);
    send(&ui, "chapter-down");
    assert_eq!(ui.get_state().block, 4);
    send(&ui, "undo");
    assert_eq!(ui.get_outline().row_data(1).unwrap().title, "Two");
    send(&ui, "goto");
    ui.invoke_dispatch("goto-run".into(), "0:٠".into());
    assert_eq!(ui.get_dialog(), "goto");
    assert!(!ui.get_notice().is_empty());
    ui.invoke_dispatch("goto-run".into(), "0:۱".into());
    assert_eq!(ui.get_dialog(), "");
}
#[test]
fn arabic_go_to_accepts_enter_and_escape_and_drag_uses_block_ids() {
    let (ui, _controller) = show(EditSession::from_document(document(&[
        ("أ", 1),
        ("نص", 0),
        ("ب", 1),
    ])));
    ui.set_ui_rtl(true);
    with_control(&ui, "ل");
    assert_eq!(ui.get_dialog(), "goto");
    key(&ui, "١");
    key(&ui, Key::Return);
    assert_eq!(ui.get_dialog(), "");
    with_control(&ui, "g");
    key(&ui, Key::Escape);
    assert_eq!(ui.get_dialog(), "");
    ui.invoke_dispatch("chapter-drop".into(), "0:2".into());
    assert_eq!(ui.get_outline().row_data(0).unwrap().title, "ب");
    assert_eq!(ui.get_state().block, 1);
    ui.invoke_dispatch("chapter-drop".into(), "1:1".into());
    assert!(!ui.get_notice().is_empty());
    assert_eq!(ui.get_state().block, 1);
}
#[test]
fn accessibility_list_navigates_fixes_and_refreshes() {
    let (ui, _controller) = show(EditSession::from_document(document(&[
        ("Intro", 1),
        ("Details", 3),
    ])));
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(&ui, Key::F7);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    assert_eq!(ui.get_dialog(), "accessibility");
    assert_eq!(ui.get_access_items().row_count(), 1);
    assert!(ui
        .get_access_items()
        .row_data(0)
        .unwrap()
        .contains("Heading 2"));
    send(&ui, "access-go");
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(ui.get_state().heading, 3);
    send(&ui, "accessibility");
    send(&ui, "access-fix");
    assert_eq!(ui.get_access_items().row_count(), 0);
    send(&ui, "cancel");
    send(&ui, "undo");
    ui.set_ui_rtl(true);
    send(&ui, "accessibility");
    assert!(ui.get_access_items().row_data(0).unwrap().contains("عنوان"));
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
fn with_control(ui: &EditorWindow, text: &str) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(ui, text);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}
/// The text of a paragraph, piece by piece, with the link of each.
fn pieces(editor: &Rc<RefCell<EditorController>>, block: usize) -> Vec<(String, String)> {
    let editor = editor.borrow();
    let Block::Paragraph(p) = &editor.session().document().blocks[block] else {
        panic!("not a paragraph")
    };
    p.runs
        .iter()
        .map(|r| {
            let link = r.format.link.as_deref().unwrap_or_default();
            (r.text.clone(), link.to_owned())
        })
        .collect()
}
fn piece(text: &str, link: &str) -> (String, String) {
    (text.into(), link.into())
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut out = String::new();
    zip::ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name(name)
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}
/// Leave a saved file for the check with the Open XML SDK, where CI asks.
fn keep(name: &str, bytes: &[u8]) {
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join(name);
        std::fs::write(path.with_extension("docx"), bytes).unwrap();
    }
}

#[test]
fn a_link_is_added_changed_and_removed_by_keyboard() {
    let (ui, editor) = show(EditSession::from_document(document(&[("Read more", 0)])));
    ui.invoke_select_offsets(5, 9);
    with_control(&ui, "k");
    assert_eq!(ui.get_dialog(), "link-edit");
    assert_eq!(ui.get_link_text(), "more");
    assert!(!ui.get_link_exists());
    // Nothing typed, then something that is no address: the dialog stays.
    key(&ui, Key::Return);
    assert_eq!(ui.get_dialog(), "link-edit");
    assert!(ui.get_notice().contains("Type an address"));
    for bad in ["not an address", "file:///c:/x.txt", "javascript:alert(1)"] {
        ui.set_link_address(bad.into());
        send(&ui, "link-save");
        assert_eq!(ui.get_dialog(), "link-edit", "{bad}");
        assert!(!ui.get_state().dirty);
    }
    ui.set_link_address("".into());
    send(&ui, "refresh");
    key(&ui, "example.com");
    assert_eq!(ui.get_link_address(), "example.com");
    key(&ui, Key::Return);
    assert_eq!(ui.get_dialog(), "");
    let url = "https://example.com/";
    assert_eq!(pieces(&editor, 0), [piece("Read ", ""), piece("more", url)]);
    // What is typed after it is not in it.
    key(&ui, "!");
    assert_eq!(
        pieces(&editor, 0)[1..],
        [piece("more", url), piece("!", "")]
    );

    // The caret in it is enough to change all of it.
    ui.invoke_select_offsets(6, 6);
    with_control(&ui, "k");
    assert!(ui.get_link_exists());
    assert_eq!(ui.get_link_text(), "more");
    assert_eq!(ui.get_link_address(), url);
    ui.set_link_text("on".into());
    ui.set_link_address("someone@example.com".into());
    send(&ui, "link-save");
    let mail = "mailto:someone@example.com";
    assert_eq!(
        pieces(&editor, 0),
        [piece("Read ", ""), piece("on", mail), piece("!", "")]
    );
    send(&ui, "undo");
    assert_eq!(pieces(&editor, 0)[1], piece("more", url));
    ui.invoke_select_offsets(6, 6);
    send(&ui, "link-remove");
    // Whoever typed the "!" is known, so it stays a piece of its own.
    let plain = pieces(&editor, 0);
    assert!(plain.iter().all(|(_, link)| link.is_empty()), "{plain:?}");
    let text: String = plain.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(text, "Read more!");
    send(&ui, "link-remove");
    assert!(ui.get_notice().contains("no link"));
    send(&ui, "link-edit");
    key(&ui, Key::Escape);
    assert_eq!(ui.get_dialog(), "");
}

#[test]
fn a_link_leads_to_a_heading_and_survives_the_file() {
    let doc = document(&[
        ("Go to the end", 0),
        ("First part", 1),
        ("Text", 0),
        ("الجزء الأخير", 2),
    ]);
    // Through a file first, so that the save goes into its package.
    let source = write_docx(&doc).unwrap();
    let (ui, editor) = show(EditSession::open(&source).unwrap());
    ui.invoke_select_offsets(10, 13);
    send(&ui, "link-edit");
    let rows: Vec<_> = ui
        .get_link_places()
        .iter()
        .map(|row| (row.title.to_string(), row.level))
        .collect();
    assert_eq!(rows, [("First part".into(), 1), ("الجزء الأخير".into(), 2)]);
    ui.set_link_place(1);
    send(&ui, "link-save");
    assert_eq!(pieces(&editor, 0)[1], piece("end", "#_الجزء_الأخير"));
    ui.invoke_select_offsets(0, 2);
    send(&ui, "link-edit");
    ui.set_link_address("https://example.com/?a=1&b=2".into());
    send(&ui, "link-save");

    let saved = write_docx(editor.borrow().session().document()).unwrap();
    keep("links", &saved);
    let xml = part(&saved, "word/document.xml");
    assert!(
        xml.contains(r#"<w:hyperlink w:anchor="_الجزء_الأخير">"#),
        "{xml}"
    );
    assert_eq!(xml.matches(r#"w:name="_الجزء_الأخير""#).count(), 1);
    assert!(part(&saved, "word/_rels/document.xml.rels")
        .contains(r#"Target="https://example.com/?a=1&amp;b=2" TargetMode="External""#));

    // Opened again, the link still leads there, without a question.
    let (ui, editor) = show(EditSession::open(&saved).unwrap());
    assert_eq!(
        pieces(&editor, 0).last(),
        Some(&piece("end", "#_الجزء_الأخير"))
    );
    ui.invoke_select_offsets(11, 11);
    send(&ui, "link");
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(ui.get_state().block, 3);
    // The one to an address is shown and asked about first.
    send(&ui, "undo");
    ui.invoke_dispatch("block".into(), "0".into());
    ui.invoke_select_offsets(1, 1);
    send(&ui, "link");
    assert_eq!(ui.get_dialog(), "link");
    assert_eq!(ui.get_destination(), "https://example.com/?a=1&b=2");
    send(&ui, "cancel");

    // The same heading keeps its name, and a removed link leaves no trace.
    ui.invoke_select_offsets(11, 11);
    send(&ui, "link-edit");
    assert_eq!(ui.get_link_place(), 1);
    send(&ui, "link-remove");
    ui.invoke_select_offsets(1, 1);
    send(&ui, "link-remove");
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    keep("links-removed", &saved);
    let xml = part(&saved, "word/document.xml");
    assert!(!xml.contains("hyperlink"), "{xml}");
    assert!(xml.contains(r#"w:name="_الجزء_الأخير""#));
}

/// The package of a blank document with another body.
fn package(body: &str) -> Vec<u8> {
    let blank = write_docx(&document(&[("x", 0)])).unwrap();
    let mut source = zip::ZipArchive::new(Cursor::new(blank)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..source.len() {
        let mut entry = source.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = vec![];
        entry.read_to_end(&mut data).unwrap();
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

#[test]
fn bookmarks_tables_and_tracked_text_of_a_word_file() {
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let body = [
        r#"<w:bookmarkStart w:id="7" w:name="Between"/><w:bookmarkEnd w:id="7"/><w:p>"#,
        &run("plain "),
        r#"<w:ins w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z">"#,
        &run("added words"),
        r#"</w:ins></w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:bookmarkStart w:id="8" w:name="Cell"/>"#,
        &run("in a cell"),
        r#"<w:bookmarkEnd w:id="8"/></w:p></w:tc></w:tr></w:tbl><w:p><w:hyperlink w:anchor="cell" w:tooltip="Tip"><w:r><w:t>to the cell</w:t></w:r></w:hyperlink></w:p>"#,
    ]
    .concat();
    let source = package(&body);
    let (ui, editor) = show(EditSession::open(&source).unwrap());
    // Following a link changes nothing in the file.
    ui.invoke_dispatch("block".into(), "2".into());
    assert_eq!(pieces(&editor, 2), [piece("to the cell", "#cell")]);
    send(&ui, "link");
    assert_eq!(ui.get_notice(), "");
    assert_eq!(ui.get_state().block, 1);
    assert!(!ui.get_state().dirty);
    // The caret is in the cell now: a link goes there too.
    ui.invoke_select_offsets(5, 9);
    send(&ui, "link-edit");
    assert_eq!(ui.get_link_text(), "cell");
    assert_eq!(ui.get_link_places().row_count(), 2);
    ui.set_link_place(0);
    send(&ui, "link-save");
    assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
    // The cell can still be typed in, beside the link and inside it.
    ui.invoke_select_offsets(9, 9);
    key(&ui, "!");
    ui.invoke_select_offsets(7, 7);
    key(&ui, "x");
    assert_eq!(ui.get_notice(), "");
    let typed = editor.borrow().session().full_text();
    assert!(typed.contains("in a cexll!"), "{typed}");
    ui.invoke_select_offsets(0, 0);
    // A link on tracked text goes around the tracked change.
    ui.invoke_dispatch("block".into(), "0".into());
    ui.invoke_select_offsets(3, 11);
    send(&ui, "link-edit");
    ui.set_link_address("example.com".into());
    send(&ui, "link-save");
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    keep("links-tracked", &saved);
    let xml = part(&saved, "word/document.xml");
    let tree = xml.split("<w:ins ").count() - 1;
    assert_eq!(tree, 2, "{xml}");
    for inside in xml.split("<w:ins ").skip(1) {
        assert!(!inside
            .split("</w:ins>")
            .next()
            .unwrap()
            .contains("hyperlink"));
    }
    assert_eq!(xml.matches("w:author=\"A\"").count(), 2, "{xml}");
    assert!(xml.contains(r#"<w:hyperlink w:anchor="cell" w:tooltip="Tip">"#));
    let inside = xml
        .split(r#"<w:hyperlink w:anchor="Between">"#)
        .nth(1)
        .and_then(|x| x.split("</w:hyperlink>").next())
        .unwrap_or_default();
    assert!(inside.contains('x') && !inside.contains('!'), "{xml}");
    let again = EditSession::open(&saved).unwrap();
    assert_eq!(
        again.full_text(),
        editor.borrow().session().full_text(),
        "the text is the same"
    );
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

#[test]
fn new_words_for_a_link_to_a_file_keep_the_link() {
    let source = package_with_link(
        r#"<w:p><w:hyperlink xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rId900"><w:r><w:t>cat</w:t></w:r></w:hyperlink></w:p>"#,
        "file:///C:/work/budget.xlsx",
    );
    let (ui, editor) = show(EditSession::open(&source).unwrap());
    ui.invoke_select_offsets(1, 1);
    send(&ui, "link-edit");
    assert_eq!(ui.get_link_address(), "file:///C:/work/budget.xlsx");
    ui.set_link_text("lion".into());
    send(&ui, "link-save");
    assert_eq!(ui.get_dialog(), "");
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    let xml = part(&saved, "word/document.xml");
    assert!(xml.contains("rId900"), "{xml}");
}

#[test]
fn a_cell_with_a_link_accepts_typing() {
    let body = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:bookmarkStart w:id="8" w:name="Cell"/><w:bookmarkEnd w:id="8"/><w:r><w:t xml:space="preserve">see </w:t></w:r><w:hyperlink w:anchor="Cell" w:tooltip="Tip"><w:r><w:t>here</w:t></w:r></w:hyperlink></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    let (ui, editor) = show(EditSession::open(&package(body)).unwrap());
    ui.invoke_dispatch("block".into(), "0".into());
    ui.invoke_select_offsets(0, 0);
    key(&ui, "I");
    assert_eq!(ui.get_notice(), "");
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    let xml = part(&saved, "word/document.xml");
    assert!(xml.contains(r#"w:anchor="Cell" w:tooltip="Tip""#), "{xml}");
    assert!(EditSession::open(&saved)
        .unwrap()
        .full_text()
        .contains("Isee here"));
}

#[test]
fn caption_commands_and_link_picker_in_both_languages() {
    for (ar, label) in [(false, "Figure 1"), (true, "شكل ١")] {
        let (ui, editor) = show(EditSession::new_blank(ar));
        ui.set_ui_rtl(ar);
        ui.invoke_dispatch("caption".into(), "figure-below".into());
        assert_eq!(ui.get_state().block, 1);
        assert_eq!(editor.borrow().session().paragraph_text(1).unwrap(), label);
        ui.invoke_dispatch("block".into(), "0".into());
        send(&ui, "link-edit");
        assert_eq!(ui.get_link_places().row_data(0).unwrap().title, label);
        ui.set_link_place(0);
        send(&ui, "link-save");
        assert_eq!(editor.borrow().session().paragraph_text(0).unwrap(), label);
        ui.invoke_dispatch("figure-list".into(), "figure".into());
        assert_eq!(editor.borrow().session().paragraph_text(1).unwrap(), label);
        send(&ui, "references-update");
        assert!(!ui.get_notice().is_empty());
    }
}

#[test]
fn word_fields_resolve_forward_bookmarks_and_notes() {
    let body = r#"<w:p><w:fldSimple w:instr=" REF destination \h "><w:r><w:t>old</w:t></w:r></w:fldSimple></w:p>
 <w:p><w:bookmarkStart w:name="destination" w:id="4"/><w:r><w:t>New title</w:t></w:r><w:bookmarkEnd w:id="4"/></w:p>
 <w:p><w:r><w:footnoteReference w:id="2"/></w:r></w:p>
 <w:p/>"#;
    let mut edit = EditSession::open(&package(body)).unwrap();
    edit.update_references().unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "New title");
    let places = edit.link_places();
    assert!(places.iter().any(|p| p.title == "destination"));
    let note = places.iter().find(|p| p.title == "[2]").unwrap();
    edit.set_link(
        &[nosos_slint::nosos_core::edit::TextMatch {
            at: (3, None),
            start: 0,
            end: 0,
        }],
        Some(&note.title),
        None,
        Some(note),
    )
    .unwrap();
    let bytes = write_docx(edit.document()).unwrap();
    let source = part(&bytes, "word/document.xml");
    assert!(source.contains("NOTEREF _NososNote"), "{source}");
    let edit = EditSession::open(&bytes).unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "New title");
    assert_eq!(edit.link_target("_NososNote1"), Some((2, None)));
}

#[test]
fn a_default_heading_reference_tracks_edits_but_custom_words_stay_literal() {
    let mut edit = EditSession::from_document(document(&[("", 0), ("Title", 1), ("", 0)]));
    let dest = edit.link_places().remove(0);
    for (block, text) in [(0, "Title"), (2, "here")] {
        edit.set_link(
            &[nosos_slint::nosos_core::edit::TextMatch {
                at: (block, None),
                start: 0,
                end: 0,
            }],
            Some(text),
            None,
            Some(&dest),
        )
        .unwrap();
    }
    edit.insert_text(
        nosos_slint::nosos_core::edit::DocPos::new(1, 5),
        " revised",
        None,
        false,
    )
    .unwrap();
    edit.update_references().unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "Title revised");
    assert_eq!(edit.paragraph_text(2).unwrap(), "here");
}

#[test]
fn arabic_bookmarks_jump_inside_the_run_and_undo_as_one_change() {
    let (ui, editor) = show(EditSession::from_document(document(&[
        ("abcDEF", 0),
        ("elsewhere", 0),
    ])));
    ui.set_ui_rtl(true);
    ui.invoke_select_offsets(3, 3);
    send(&ui, "bookmarks");
    ui.set_link_text("باب".into());
    send(&ui, "bookmark-add");
    assert_eq!(
        editor.borrow().session().link_position("باب"),
        Some(((0, None), 3))
    );
    ui.invoke_dispatch("block".into(), "1".into());
    send(&ui, "bookmarks");
    send(&ui, "bookmarks-location");
    assert_eq!(ui.get_link_places().row_count(), 1);
    ui.set_link_place(0);
    send(&ui, "bookmark-go");
    assert_eq!(ui.get_state().block, 0);
    key(&ui, "!");
    assert!(editor.borrow().session().full_text().contains("abc!DEF"));
    send(&ui, "bookmarks");
    ui.set_link_place(0);
    send(&ui, "bookmark-delete");
    assert!(editor.borrow().session().link_position("باب").is_none());
    send(&ui, "undo");
    assert!(editor.borrow().session().link_position("باب").is_some());
    ui.hide().unwrap();
}

#[test]
fn word_field_and_missing_fragment_never_request_a_browser() {
    let bytes = package(
        r#"<w:p><w:fldSimple w:instr='HYPERLINK \l "Here"'><w:r><w:t>jump</w:t></w:r></w:fldSimple></w:p><w:p><w:r><w:t>abc</w:t></w:r><w:bookmarkStart w:id="1" w:name="Here"/><w:bookmarkEnd w:id="1"/><w:bookmarkStart w:id="2" w:name="_GoBack"/><w:bookmarkEnd w:id="2"/><w:r><w:t>def</w:t></w:r></w:p><w:p><w:hyperlink w:anchor="missing"><w:r><w:t>missing</w:t></w:r></w:hyperlink></w:p>"#,
    );
    let (ui, editor) = show(EditSession::open(&bytes).unwrap());
    assert_eq!(editor.borrow().session().link_places().len(), 1);
    send(&ui, "link");
    assert_eq!(ui.get_state().block, 1);
    assert_eq!(
        editor.borrow().session().link_position("Here"),
        Some(((1, None), 3))
    );
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    assert!(part(&saved, "word/document.xml").contains("_GoBack"));
    ui.invoke_dispatch("block".into(), "2".into());
    for ar in [false, true] {
        ui.set_ui_rtl(ar);
        send(&ui, "link");
        assert!(!ui.get_notice().is_empty());
        assert_eq!(ui.get_dialog(), "");
    }
    ui.hide().unwrap();
}

#[test]
fn nested_table_bookmarks_and_complex_field_fragments() {
    let bytes = package(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> HYPERLINK \l "Deep" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>visit</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:tbl><w:tr><w:tc><w:p/><w:tbl><w:tr><w:tc><w:p><w:r><w:t>قبل</w:t></w:r><w:bookmarkStart w:id="23" w:name="Deep"/><w:r><w:t>نص</w:t></w:r><w:bookmarkEnd w:id="23"/></w:p></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl>"#,
    );
    let edit = EditSession::open(&bytes).unwrap();
    assert_eq!(edit.link_at((0, None), 0).unwrap().1.as_ref(), "#Deep");
    assert_eq!(
        edit.link_position("deep"),
        Some(((1, Some((0, 0, 1))), "قبل".len()))
    );
    assert_eq!(edit.link_position("_top"), Some(((0, None), 0)));
}
