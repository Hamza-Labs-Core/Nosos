// SPDX-License-Identifier: MPL-2.0
use nosos_core::{edit::EditSession, Block};
use nosos_slint::{EditorController, EditorWindow};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};

fn key(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn shortcut(ui: &EditorWindow, letter: &str) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(ui, letter);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}

#[test]
fn keyboard_and_shell() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let controller = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    let action = |name: &str| ui.invoke_dispatch(name.into(), "".into());
    assert!(!ui.get_state().dirty);
    key(&ui, "a");
    key(&ui, Key::Return);
    key(&ui, "بِ");
    assert_eq!(controller.borrow().session().full_text(), "a\nبِ");
    key(&ui, Key::Backspace);
    key(&ui, Key::Backspace);
    assert_eq!(controller.borrow().session().full_text(), "a");
    assert!(ui.get_state().dirty && ui.get_state().undo);
    shortcut(&ui, "a");
    shortcut(&ui, "b");
    shortcut(&ui, "i");
    shortcut(&ui, "u");
    action("rtl");
    {
        let editor = controller.borrow();
        let Block::Paragraph(p) = &editor.session().document().blocks[0] else {
            panic!()
        };
        let f = &p.runs[0].format;
        assert!(f.bold && f.italic && f.underline);
        assert_eq!(p.format.bidi, Some(true));
    }
    action("table");
    key(&ui, "اسم");
    assert!(controller.borrow().session().full_text().contains("اسم"));
    shortcut(&ui, "z");
    assert!(ui.get_state().redo);
    assert!(!controller.borrow().session().full_text().contains("اسم"));
    shortcut(&ui, "y");
    assert!(controller.borrow().session().full_text().contains("اسم"));
    action("break");
    assert_eq!(ui.get_state().pages, 2);
    assert_eq!(ui.get_state().page, 1);
    let rtl = ui.get_ui_rtl();
    for name in ["nav", "inspector", "theme", "language"] {
        action(name);
    }
    assert!(!ui.get_nav_open() && !ui.get_inspector_open());
    assert!(ui.get_dark());
    assert_ne!(ui.get_ui_rtl(), rtl);
    ui.hide().unwrap();
}

#[test]
fn safe_save_and_export() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("nosos-editor-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("original.docx");
    let original = nosos_core::write::write_docx(EditSession::new_blank(false).document()).unwrap();
    std::fs::write(&source, &original).unwrap();
    let ui = EditorWindow::new().unwrap();
    let c = EditorController::new(EditSession::open(&original).unwrap(), Some(source.clone()))
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    key(&ui, "Hello");
    let write = |name: &str| {
        ui.invoke_dispatch(
            "write".into(),
            dir.join(name).to_string_lossy().as_ref().into(),
        )
    };
    write("original.docx");
    assert!(ui.get_state().dirty && !ui.get_notice().is_empty());
    assert_eq!(std::fs::read(&source).unwrap(), original);
    for name in ["copy.html", "copy.md", "copy.txt"] {
        write(name);
        assert!(std::fs::read_to_string(dir.join(name))
            .unwrap()
            .contains("Hello"));
        assert!(ui.get_state().dirty);
    }
    shortcut(&ui, "s");
    assert_eq!(ui.get_dialog(), "save");
    write("copy.docx");
    assert!(!ui.get_state().dirty);
    let saved = std::fs::read(dir.join("copy.docx")).unwrap();
    assert_eq!(
        EditSession::open(&saved).unwrap().full_text(),
        c.borrow().session().full_text()
    );
    ui.invoke_focus_editor();
    key(&ui, "!");
    write("copy.docx");
    assert!(ui.get_state().dirty && !ui.get_notice().is_empty());
    assert_eq!(std::fs::read(dir.join("copy.docx")).unwrap(), saved);
    ui.hide().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejected_replacement_keeps_document_and_selection() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let c = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.invoke_dispatch("text".into(), "keep".into());
    ui.invoke_dispatch("all".into(), "".into());
    ui.invoke_dispatch(
        "text".into(),
        "x".repeat(nosos_core::edit::MAX_INSERT_BYTES + 1).into(),
    );
    assert_eq!(c.borrow().session().full_text(), "keep");
    assert!(!ui.get_notice().is_empty());
    ui.invoke_dispatch("text".into(), "replace".into());
    assert_eq!(c.borrow().session().full_text(), "replace");
    ui.invoke_dispatch("undo".into(), "".into());
    assert_eq!(c.borrow().session().full_text(), "keep");
    let doc = nosos_core::Document {
        truncated: true,
        ..Default::default()
    };
    assert!(EditorController::new(EditSession::from_document(doc), None).is_err());
}

#[test]
fn hit_test_format_and_navigate_across_pages_and_table_cells() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let c = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    let send = |command: &str, value: &str| ui.invoke_dispatch(command.into(), value.into());
    send("text", "abc");
    let y = ui.get_state().y + 3.;
    ui.invoke_hit(0., y, false);
    send("delete", "");
    assert_eq!(c.borrow().session().full_text(), "bc");
    ui.invoke_hit(0., y, false);
    ui.invoke_hit(580., y, true);
    send("font", "Caladea");
    send("size", "16");
    send("ink", "2686eb");
    send("heading", "2");
    send("center", "");
    send("decimal", "");
    {
        let editor = c.borrow();
        let Block::Paragraph(p) = &editor.session().document().blocks[0] else {
            panic!()
        };
        let run = &p.runs[0].format;
        assert_eq!(&*run.font, "Caladea");
        assert_eq!(run.size, Some(16.));
        assert_eq!(run.color, Some([38, 134, 235]));
        assert_eq!(p.format.heading, 2);
        assert_eq!(&*p.format.align, "center");
        assert_eq!(&*p.format.list, "decimal");
    }
    send("bullet", "");
    assert_eq!(ui.get_state().list, "bullet");
    send("table", "");
    send("text", "one");
    send("next", "");
    send("text", "two");
    send("enter", "");
    send("text", "after");
    assert_eq!(c.borrow().session().full_text(), "bc\none\ttwo\n\t\nafter");
    send("break", "");
    send("text", "page two");
    assert_eq!(ui.get_state().page, 1);
    send("page", "0");
    assert_eq!(ui.get_state().page, 0);
    send("zoom", "10");
    assert_eq!(ui.get_state().zoom, 110);
    assert!(
        ui.invoke_thumbnail(0, false, ui.get_state().version)
            .size()
            .width
            > 0
    );
    send("block", "0");
    assert_eq!(ui.get_state().block, 0);
    assert!(ui.get_notice().is_empty());
}
