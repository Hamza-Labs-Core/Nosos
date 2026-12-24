// SPDX-License-Identifier: MPL-2.0
//! Lists made on the page are those of Word: with indents, and with marks that
//! are part of the text.
use nosos_slint::{
    nosos_core::{
        edit::EditSession,
        write::{export_text, write_docx, ExportFormat},
        Block, Document, Paragraph,
    },
    EditorController, EditorWindow,
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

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
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into());
    assert_eq!(ui.get_notice(), "", "{command}");
}
fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
    let found = doc.blocks.iter().filter_map(|b| match b {
        Block::Paragraph(p) => Some(&**p),
        _ => None,
    });
    found.collect()
}
/// The text of each paragraph, with one space after its mark.
fn lines(doc: &Document) -> Vec<String> {
    let text = |p: &&Paragraph| p.runs.iter().map(|r| &*r.text).collect::<String>();
    let words = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    paragraphs(doc).iter().map(|p| words(text(p))).collect()
}
fn now(editor: &Rc<RefCell<EditorController>>) -> Vec<String> {
    lines(editor.borrow().session().document())
}
/// The file as it is saved. CI checks the ones it keeps with the Open XML SDK.
fn saved(editor: &Rc<RefCell<EditorController>>, name: &str) -> EditSession {
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::path::Path::new(&folder).join(format!("page-lists-{name}.docx"));
        std::fs::write(file, &bytes).unwrap();
    }
    EditSession::open(&bytes).unwrap()
}

#[test]
fn a_list_on_the_page_has_its_marks_and_indents() {
    for (command, items) in [
        ("decimal", ["1. one", "2. two", "3. three"]),
        ("bullet", ["• one", "• two", "• three"]),
    ] {
        for rtl in [false, true] {
            let (ui, editor) = show(EditSession::new_blank(rtl));
            send(&ui, "text", "one");
            send(&ui, command, "");
            assert_eq!(ui.get_state().list, command);
            send(&ui, "enter", "");
            send(&ui, "text", "two");
            send(&ui, "commit", "\nthree");
            assert_eq!(now(&editor), items);
            let again = saved(&editor, &format!("{command}-{rtl}"));
            assert_eq!(lines(again.document()), items);
            for doc in [editor.borrow().session().document(), again.document()] {
                for p in paragraphs(doc) {
                    assert_eq!(p.format.indent, [36., 0., -18.]);
                }
            }
            // Enter in an item without text ends the list.
            send(&ui, "enter", "");
            send(&ui, "enter", "");
            send(&ui, "text", "after");
            assert_eq!(ui.get_state().list, "");
            assert_eq!(now(&editor)[3..], ["after"]);
            let session = editor.borrow().session().document().clone();
            assert_eq!(paragraphs(&session)[3].format.indent, [0.; 3]);
            while ui.get_state().undo {
                send(&ui, "undo", "");
            }
            assert_eq!(now(&editor), [""]);
        }
    }
}

#[test]
fn several_paragraphs_become_a_list_and_text_again() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "commit", "one\ntwo\nthree\nfour");
    send(&ui, "all", "");
    send(&ui, "decimal", "");
    let all = ["1. one", "2. two", "3. three", "4. four"];
    assert_eq!(now(&editor), all);
    // The selection stays, for the other button.
    send(&ui, "bullet", "");
    assert_eq!(now(&editor)[3], "• four");
    send(&ui, "undo", "");
    assert_eq!(now(&editor), all);
    // Backspace after a number takes the item out, and the others count on.
    send(&ui, "block", "1");
    send(&ui, "home", "");
    send(&ui, "backspace", "");
    assert_eq!(now(&editor), ["1. one", "two", "2. three", "3. four"]);
    // The button puts it back into the list it was in.
    send(&ui, "decimal", "");
    assert_eq!(now(&editor), all);
    let text = export_text(
        editor.borrow().session().document(),
        ExportFormat::PlainText,
    );
    assert!(text.unwrap().contains("4."));
    send(&ui, "all", "");
    send(&ui, "decimal", "");
    assert_eq!(now(&editor), ["one", "two", "three", "four"]);
}
