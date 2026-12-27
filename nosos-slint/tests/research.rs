// SPDX-License-Identifier: MPL-2.0
use nosos_core::edit::EditSession;
use nosos_slint::{EditorController, EditorWindow};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model, SharedString,
};

fn press(ui: &EditorWindow, key: impl Into<SharedString>) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn dispatch(ui: &EditorWindow, cmd: &str, arg: &str) {
    ui.invoke_dispatch(cmd.into(), arg.into());
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(605., 400.),
    });
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(10));
}

#[test]
fn gallery_is_keyboard_operable_in_both_directions() {
    i_slint_backend_testing::init_no_event_loop();
    for ar in [false, true] {
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(ar);
        let editor = EditorController::new(EditSession::new_blank(ar), None)
            .unwrap()
            .attach(&ui);
        ui.show().unwrap();
        ui.window().set_size(slint::PhysicalSize::new(1200, 800));
        ui.set_ui_rtl(ar);
        ui.invoke_focus_editor();
        dispatch(&ui, "research", "equation");
        assert_eq!(ui.get_dialog(), "research");
        press(&ui, Key::DownArrow);
        press(&ui, if ar { Key::LeftArrow } else { Key::RightArrow });
        assert_eq!(ui.get_research().gallery, 1);
        press(&ui, Key::Return);
        assert_eq!(ui.get_research().formula, r"\sqrt{x}");
        assert!(ui.get_math_preview().size().width > 0);
        assert!(!ui.get_math_description().is_empty());
        press(&ui, Key::Return);
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
        assert_eq!(editor.borrow().session().full_text(), "\u{fffc}");
        dispatch(&ui, "research", "equation");
        assert_eq!(ui.get_research().formula, r"\sqrt{x}");
        press(&ui, Key::Escape);
        assert_eq!(ui.get_dialog(), "");
        dispatch(&ui, "undo", "");
        assert_eq!(editor.borrow().session().full_text(), "");
        ui.hide().unwrap();
    }
}
#[test]
fn sources_and_notes_go_through_the_editor_journal() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    dispatch(&ui, "research", "sources");
    let mut form = ui.get_research();
    form.tag = "work".into();
    form.title = "النص".into();
    form.author = "أمين، سامي".into();
    form.year = "2021".into();
    ui.set_research(form);
    dispatch(&ui, "research-action", "source-save");
    assert_eq!(
        ui.get_research_choices().row_count(),
        2,
        "{}",
        ui.get_notice()
    );
    dispatch(&ui, "research-action", "cite");
    assert!(editor.borrow().session().full_text().contains("أمين، 2021"));
    dispatch(&ui, "research", "notes");
    let mut form = ui.get_research();
    form.title = "حاشية".into();
    form.number_style = 6;
    ui.set_research(form);
    dispatch(&ui, "research-action", "note-insert");
    assert_eq!(
        editor.borrow().session().document().footnotes.len(),
        1,
        "{}",
        ui.get_notice()
    );
    dispatch(&ui, "research", "notes");
    dispatch(&ui, "research-action", "note-one");
    assert_eq!(editor.borrow().session().document().endnotes.len(), 1);
    dispatch(&ui, "undo", "");
    assert_eq!(editor.borrow().session().document().footnotes.len(), 1);
    ui.hide().unwrap();
}
