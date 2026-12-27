// SPDX-License-Identifier: MPL-2.0
//! Exercise the same key and dialog callbacks as a desktop window.
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx},
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model, SharedString,
};
use std::{cell::RefCell, rc::Rc, sync::Once};

fn show(rtl: bool) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    static INIT: Once = Once::new();
    INIT.call_once(i_slint_backend_testing::init_no_event_loop);
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(rtl);
    let editor = EditorController::new(EditSession::new_blank(rtl), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, editor)
}

fn send(ui: &EditorWindow, name: &str, arg: &str) {
    ui.invoke_dispatch(name.into(), arg.into())
}
fn press(ui: &EditorWindow, key: impl Into<SharedString>) {
    let text = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn type_in(ui: &EditorWindow, text: &str) {
    for c in text.chars() {
        press(ui, c.to_string().as_str());
    }
}
fn undo(ui: &EditorWindow) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    press(ui, "z");
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}

#[test]
fn corrections_in_the_editor() {
    for (literal, kind) in [
        ("- ", "bullet"),
        ("* ", "bullet"),
        ("1. ", "decimal"),
        ("١. ", "decimal"),
    ] {
        let (ui, e) = show(literal.starts_with('١'));
        type_in(&ui, literal);
        assert_eq!(ui.get_state().list, kind, "{}", ui.get_notice());
        assert!(!ui.get_notice().is_empty());
        undo(&ui);
        assert_eq!(e.borrow().session().full_text(), literal);
        assert!(ui.get_state().list.is_empty());
        undo(&ui);
        assert_eq!(e.borrow().session().full_text(), "");
    }
    for (rtl, source, expected, literal) in [
        (false, "\"hi\"", "“hi”", "“hi\""),
        (true, "\"نص\"", "«نص»", "«نص\""),
        (false, "'yes'", "‘yes’", "‘yes'"),
        (false, "a--b", "a–b", "a--b"),
        (false, "a---", "a—", "a---"),
        (false, "(tm)", "™", "(tm)"),
        (false, "1/2", "½", "1/2"),
    ] {
        let (ui, e) = show(rtl);
        type_in(&ui, source);
        assert_eq!(e.borrow().session().full_text(), expected);
        undo(&ui);
        assert_eq!(e.borrow().session().full_text(), literal);
        send(&ui, "redo", "");
        assert_eq!(e.borrow().session().full_text(), expected);
    }
    let (ui, e) = show(false);
    type_in(&ui, "---");
    press(&ui, Key::Return);
    undo(&ui);
    assert_eq!(e.borrow().session().full_text(), "---");
    for (word, enter) in [("https://example.org", false), ("user@example.org", true)] {
        let (ui, e) = show(false);
        type_in(&ui, word);
        if enter {
            press(&ui, Key::Return)
        } else {
            press(&ui, " ")
        }
        let saved = write_docx(e.borrow().session().document()).unwrap();
        let reopened = EditSession::open(&saved).unwrap();
        assert_eq!(reopened.link_at((0, None), 1).unwrap().0, 0..word.len());
        undo(&ui);
        assert!(e.borrow().session().link_at((0, None), 1).is_none());
        assert_eq!(
            e.borrow().session().paragraph_text(0).unwrap(),
            format!("{word}{}", if enter { "" } else { " " })
        );
    }
    let (ui, e) = show(false);
    send(&ui, "typing-options", "");
    assert_eq!(ui.get_dialog(), "typing-options");
    let mut form = ui.get_typing_form();
    assert!(!form.hamza);
    form.hamza = true;
    form.bullets = false;
    form.numbers = false;
    form.quotes = false;
    form.symbols = false;
    form.links = false;
    ui.set_typing_form(form);
    send(&ui, "typing-add", "brb\tbe right back");
    send(&ui, "typing-save", "");
    type_in(&ui, "brb ");
    assert_eq!(e.borrow().session().full_text(), "be right back ");
    press(&ui, Key::Backspace);
    assert_eq!(e.borrow().session().full_text(), "brb ");
    type_in(&ui, "الى ");
    assert_eq!(e.borrow().session().full_text(), "brb إلى ");
    send(&ui, "typing-options", "");
    let mut form = ui.get_typing_form();
    form.words = false;
    ui.set_typing_form(form);
    send(&ui, "typing-save", "");
    for literal in ["- ", "1. ", "\"brb\" ... brb https://example.org "] {
        press(&ui, Key::Return);
        type_in(&ui, literal);
        assert!(e.borrow().session().full_text().ends_with(literal));
        assert!(ui.get_state().list.is_empty());
    }
    assert!(e.borrow().session().link_at((3, None), 17).is_none());
    send(&ui, "typing-options", "");
    send(&ui, "typing-delete", "0");
    assert_eq!(ui.get_typing_pairs().row_count(), 0);
    press(&ui, Key::Escape);
    assert!(ui.get_dialog().is_empty());
}
