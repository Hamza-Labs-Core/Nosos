// SPDX-License-Identifier: MPL-2.0
//! The editor of a document started from an Arabic template: where the caret
//! stands, what the toolbar shows and how the text goes on.
use nosos_core::{
    edit::EditSession,
    write::{write_ott, write_template},
    Block,
};
use nosos_slint::{EditorController, EditorWindow};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::path::Path;

fn key(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

/// The caret stands at the starting edge, and the toolbar says so.
fn starts(ui: &EditorWindow, rtl: bool, what: &str) {
    let state = ui.get_state();
    assert_eq!(state.rtl, rtl, "{what}");
    assert_eq!(state.align, "start", "{what}");
    assert_eq!(
        state.x > state.w / 2.,
        rtl,
        "{what}: the caret stands at {} of {}",
        state.x,
        state.w
    );
}

#[test]
fn a_built_in_template_starts_in_its_own_direction() {
    i_slint_backend_testing::init_no_event_loop();
    for (language, rtl) in [("ar", true), ("en", false)] {
        for i in 0..6 {
            let id = format!("{language}{i}");
            // Whatever the language of the interface is.
            for interface in [false, true] {
                let ui = EditorWindow::new().unwrap();
                ui.set_ui_rtl(interface);
                let _editor = EditorController::from_template(&id).unwrap().attach(&ui);
                ui.show().unwrap();
                ui.invoke_focus_editor();
                starts(&ui, rtl, &id);
                // An empty paragraph before the title, and what is typed there.
                key(&ui, Key::Return);
                ui.invoke_dispatch("up".into(), "".into());
                starts(&ui, rtl, &id);
                ui.hide().unwrap();
            }
        }
    }
}

#[test]
fn a_blank_window_that_opens_an_arabic_template_turns_to_the_right() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let _editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    starts(&ui, false, "blank");
    ui.invoke_dispatch("template".into(), "ar0".into());
    starts(&ui, true, "ar0");
    ui.hide().unwrap();
}

#[test]
fn an_arabic_template_file_starts_and_goes_on_from_the_right() {
    i_slint_backend_testing::init_no_event_loop();
    let blank = EditSession::new_blank(true);
    for (name, bytes) in [
        (
            "blank.dotx",
            write_template(blank.document(), false).unwrap(),
        ),
        ("blank.ott", write_ott(blank.document()).unwrap()),
    ] {
        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::from_file(Path::new(name), &bytes, false, false)
            .unwrap()
            .attach(&ui);
        ui.show().unwrap();
        ui.invoke_focus_editor();
        starts(&ui, true, name);
        key(&ui, "5");
        {
            let editor = editor.borrow();
            let Block::Paragraph(p) = &editor.session().document().blocks[0] else {
                panic!("expected a paragraph")
            };
            assert!(p.runs[0].format.rtl, "{name}");
        }
        starts(&ui, true, name);
        key(&ui, Key::Return);
        starts(&ui, true, name);
        ui.hide().unwrap();
    }
}
