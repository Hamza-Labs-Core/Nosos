// SPDX-License-Identifier: MPL-2.0
//! Superscript, subscript and capitals in the window: by command and by
//! keyboard, for selected text and for what is typed next.
use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    items::ItemRc,
    window::WindowInner,
};
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Format, Script},
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::ops::ControlFlow;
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
fn text_is_raised_and_lowered_by_points() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    ui.set_inspector_open(true);
    let send = |command: &str, value: &str| ui.invoke_dispatch(command.into(), value.into());
    let shown = |label: &str| {
        let pick = named(&ui, label).unwrap();
        let value = pick.accessible_string_property(AccessibleStringProperty::Value);
        value.unwrap().to_string()
    };
    // What is typed next.
    send("text", "a");
    assert_eq!(shown("Text position"), "On the line");
    send("position", "3");
    send("text", "b");
    assert_eq!(shown("Text position"), "Raised 3 pt");
    send("position", "0");
    send("text", "سلام");
    // What is selected, one step at a time.
    ui.invoke_select_offsets(2, 10);
    send("lower", "");
    send("lower", "");
    assert_eq!(ui.get_state().raised, -2.);
    ui.set_ui_rtl(true);
    assert_eq!(shown("موضع النص من السطر"), "مخفوض نقطتين");
    ui.set_ui_rtl(false);
    send("undo", "");
    ui.invoke_select_offsets(2, 10);
    assert_eq!(ui.get_state().raised, -1.);
    // Nothing that is no number, and not off the page.
    for (value, raised) in [
        ("", -1.),
        ("NaN", -1.),
        ("4.3", 4.5),
        ("5000", 200.),
        ("-6", -6.),
    ] {
        send("position", value);
        assert_eq!(ui.get_state().raised, raised, "{value}");
    }
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    // For the check with the Open XML SDK, where CI asks.
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(std::path::Path::new(&folder).join("position.docx"), &bytes).unwrap();
    }
    let again = EditSession::open(&bytes).unwrap();
    for edit in [editor.borrow().session(), &again] {
        let Block::Paragraph(p) = &edit.document().blocks[0] else {
            panic!()
        };
        let runs: Vec<_> = p.runs.iter().map(|r| (&*r.text, r.format.raised)).collect();
        assert_eq!(runs, [("a", 0.), ("b", 3.), ("سلام", -6.)]);
    }
    ui.hide().unwrap();
}

#[test]
fn a_step_moves_every_part_of_a_mixed_selection() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.set_inspector_open(true);
    let send = |command: &str, value: &str| ui.invoke_dispatch(command.into(), value.into());
    send("text", "x");
    send("position", "6");
    send("text", "2");
    let heights = || {
        let runs = runs(&editor);
        runs.iter().map(|r| r.1.raised).collect::<Vec<_>>()
    };
    let shown = || {
        let pick = named(&ui, "Text position").unwrap();
        pick.accessible_string_property(AccessibleStringProperty::Value)
            .unwrap()
            .to_string()
    };
    ui.invoke_select_offsets(0, 2);
    assert_eq!(shown(), "—");
    send("raise", "");
    assert_eq!(heights(), [1., 7.]);
    send("undo", "");
    ui.invoke_select_offsets(0, 2);
    send("lower", "");
    assert_eq!(heights(), [-1., 5.]);
    // A part at one height shows it.
    ui.invoke_select_offsets(1, 2);
    assert_eq!(shown(), "Raised 5 pt");
    // One height for all, chosen from the list.
    ui.invoke_select_offsets(0, 2);
    let choose = |label: &str| {
        let item = named(&ui, label).unwrap_or_else(|| panic!("missing {label}"));
        item.accessible_action(&AccessibilityAction::Default)
    };
    choose("Text position");
    choose("Lowered 3 pt");
    assert!(heights().iter().all(|h| *h == -3.));
    assert_eq!(shown(), "Lowered 3 pt");
    ui.hide().unwrap();
}

/// The control with this name, also in an open list.
fn named(ui: &EditorWindow, label: &str) -> Option<ItemRc> {
    let window = WindowInner::from_pub(ui.window());
    let find = |root: ItemRc| {
        root.visit_descendants(|item| {
            let name = item.accessible_string_property(AccessibleStringProperty::Label);
            if name.is_some_and(|l| l == label) {
                ControlFlow::Break(item.clone())
            } else {
                ControlFlow::Continue(())
            }
        })
    };
    let popups = window.active_popups();
    let mut lists = popups.iter().map(|p| ItemRc::new_root(p.component.clone()));
    find(ItemRc::new_root(window.component())).or_else(|| lists.find_map(find))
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

#[test]
fn typography_and_case_work_from_the_keyboard_and_palette() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    let send = |cmd: &str, arg: &str| ui.invoke_dispatch(cmd.into(), arg.into());
    send("text", "hello سلام");
    ui.invoke_select_offsets(2, 2);
    press(&ui, &[Key::Shift], &SharedString::from(Key::F3));
    assert_eq!(
        editor.borrow().session().paragraph_text(0).unwrap(),
        "Hello سلام"
    );
    send("undo", "");
    assert_eq!(
        editor.borrow().session().paragraph_text(0).unwrap(),
        "hello سلام"
    );
    send("all", "");
    send("change-case", "upper");
    assert_eq!(
        editor.borrow().session().paragraph_text(0).unwrap(),
        "HELLO سلام"
    );
    for (cmd, arg) in [
        ("underline-style", "wave"),
        ("underline-color", "2686eb"),
        ("letter-spacing", "1.5"),
        ("text-scale", "125"),
        ("kerning", "12"),
        ("hidden", ""),
    ] {
        send(cmd, arg);
    }
    let written = runs(&editor);
    let f = &written[0].1;
    assert_eq!(f.underline_kind.as_deref(), Some("wave"));
    assert_eq!(f.underline_color, Some([38, 134, 235]));
    assert_eq!(
        (f.letter_spacing, f.text_scale, f.kern),
        (1.5, Some(125), Some(24))
    );
    assert!(f.hidden);
    send("show-hidden", "");
    assert!(ui.get_state().show_hidden);
    send("undo", "");
    assert!(!runs(&editor)[0].1.hidden);
    send("redo", "");
    assert!(runs(&editor)[0].1.hidden);
}
