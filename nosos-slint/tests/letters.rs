// SPDX-License-Identifier: MPL-2.0
//! Superscript, subscript and capitals in the window: by command and by
//! keyboard, for selected text and for what is typed next.
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Format, Script},
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{cell::RefCell, rc::Rc};

fn press(ui: &EditorWindow, held: &[Key], text: &str) {
    let send = |down: bool, text: SharedString| {
        ui.window().dispatch_event(if down {
            WindowEvent::KeyPressed { text }
        } else {
            WindowEvent::KeyReleased { text }
        })
    };
    for key in held {
        send(true, (*key).into())
    }
    send(true, text.into());
    send(false, text.into());
    for key in held {
        send(false, (*key).into())
    }
}
fn runs(editor: &Rc<RefCell<EditorController>>) -> Vec<(String, Format)> {
    let editor = editor.borrow();
    let Block::Paragraph(p) = &editor.session().document().blocks[0] else {
        panic!()
    };
    p.runs
        .iter()
        .map(|r| (r.text.clone(), r.format.clone()))
        .collect()
}

#[test]
fn text_goes_above_and_below_the_line_and_into_capitals() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    let send = |command: &str, value: &str| ui.invoke_dispatch(command.into(), value.into());
    // What is typed next, with the keys of Word.
    send("text", "m");
    press(&ui, &[Key::Control, Key::Shift], "+");
    assert!(ui.get_state().superscript && !ui.get_state().subscript);
    send("text", "2");
    press(&ui, &[Key::Control], "=");
    assert!(!ui.get_state().superscript && ui.get_state().subscript);
    send("text", "3");
    press(&ui, &[Key::Control], "=");
    assert!(!ui.get_state().superscript && !ui.get_state().subscript);
    send("text", " ok");
    let written = runs(&editor);
    let found: Vec<_> = written
        .iter()
        .map(|(text, f)| (text.as_str(), f.script))
        .collect();
    assert_eq!(
        found,
        [
            ("m", Script::None),
            ("2", Script::Above),
            ("3", Script::Below),
            (" ok", Script::None)
        ]
    );
    // Selected text, one step each.
    ui.invoke_select_offsets(4, 6);
    press(&ui, &[Key::Control, Key::Shift], "A");
    assert!(ui.get_state().caps && !ui.get_state().small_caps);
    press(&ui, &[Key::Control, Key::Shift], "K");
    assert_eq!(ui.get_dialog(), "", "Ctrl+Shift+K adds no link");
    assert!(!ui.get_state().caps && ui.get_state().small_caps);
    send("undo", "");
    ui.invoke_select_offsets(4, 6);
    assert!(ui.get_state().caps);
    // The same keys of an Arabic keyboard.
    press(&ui, &[Key::Control, Key::Shift], "\u{650}");
    assert!(!ui.get_state().caps);
    press(&ui, &[Key::Control, Key::Shift], "،");
    assert!(ui.get_state().small_caps);
    // Select all still does.
    press(&ui, &[Key::Control], "a");
    send("superscript", "");
    assert!(runs(&editor).iter().all(|(_, f)| f.script == Script::Above));
    send("undo", "");

    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    // For the check with the Open XML SDK, where CI asks.
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(std::path::Path::new(&folder).join("letters.docx"), &bytes).unwrap();
    }
    let again = EditSession::open(&bytes).unwrap();
    let Block::Paragraph(p) = &again.document().blocks[0] else {
        panic!()
    };
    let of = |text: &str| &p.runs.iter().find(|r| r.text == text).unwrap().format;
    assert_eq!(of("2").script, Script::Above);
    assert_eq!(of("3").script, Script::Below);
    assert!(of("ok").small_caps);
    ui.hide().unwrap();
}
