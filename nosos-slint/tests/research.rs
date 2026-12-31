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
/// A window with its editor, in one of the two directions.
fn open(
    ar: bool,
) -> (
    EditorWindow,
    std::rc::Rc<std::cell::RefCell<EditorController>>,
) {
    // Once for each test, which may show more than one window.
    thread_local!(static READY: () = i_slint_backend_testing::init_no_event_loop());
    READY.with(|_| ());
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(ar);
    let editor = EditorController::new(EditSession::new_blank(ar), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.set_ui_rtl(ar);
    ui.invoke_focus_editor();
    (ui, editor)
}
#[test]
fn notes_of_several_paragraphs_are_edited_in_their_dialogs() {
    for (ar, foot, end) in [
        (false, "Footnote, one two", "Endnote, one two"),
        (true, "حاشية سفلية، one two", "حاشية ختامية، one two"),
    ] {
        let (ui, editor) = open(ar);
        dispatch(&ui, "text", "Text");
        dispatch(&ui, "footnote", "");
        assert_eq!(ui.get_dialog(), "footnote");
        dispatch(&ui, "footnote-save", "one\ntwo");
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
        let count = |end: bool| {
            let editor = editor.borrow();
            let doc = editor.session().document();
            let notes = if end { &doc.endnotes } else { &doc.footnotes };
            notes.len()
        };
        assert_eq!(count(false), 2);
        assert_eq!(ui.get_state().footnote_description, foot);
        dispatch(&ui, "footnote-edit", "");
        assert_eq!(ui.get_field_instruction(), "one\ntwo");
        assert!(!ui.get_note_is_end());
        // Enter makes a paragraph of its own.
        dispatch(&ui, "footnote-save", "one\nand\ntwo");
        assert_eq!(count(false), 3, "{}", ui.get_notice());
        dispatch(&ui, "undo", "");
        assert_eq!(count(false), 2);
        dispatch(&ui, "undo", "");
        assert_eq!(count(false), 0);

        dispatch(&ui, "research", "notes");
        let mut form = ui.get_research();
        form.note_kind = 1;
        ui.set_research(form);
        dispatch(&ui, "research-action", "note-type");
        let mut form = ui.get_research();
        form.title = "one\ntwo".into();
        ui.set_research(form);
        dispatch(&ui, "research-action", "note-insert");
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
        assert_eq!(count(true), 2);
        assert_eq!(ui.get_state().footnote_description, end);
        dispatch(&ui, "footnote-edit", "");
        assert!(ui.get_note_is_end());
        assert_eq!(ui.get_field_instruction(), "one\ntwo");
        press(&ui, Key::Escape);
        // The same note from the list of all of them.
        dispatch(&ui, "research", "notes");
        assert_eq!(ui.get_research().note_kind, 1);
        dispatch(&ui, "research-action", "note-edit");
        assert_eq!(ui.get_research().title, "one\ntwo");
        let mut form = ui.get_research();
        form.title = "one".into();
        ui.set_research(form);
        dispatch(&ui, "research-action", "note-save");
        assert_eq!(count(true), 1, "{}", ui.get_notice());
        dispatch(&ui, "undo", "");
        assert_eq!(count(true), 2);
        ui.hide().unwrap();
    }
}
#[test]
fn a_note_in_the_list_leads_to_its_mark() {
    for ar in [false, true] {
        let (ui, editor) = open(ar);
        dispatch(&ui, "text", "Text");
        dispatch(&ui, "footnote", "");
        dispatch(&ui, "footnote-save", "first");
        dispatch(&ui, "text", " more");
        dispatch(&ui, "footnote", "");
        dispatch(&ui, "footnote-save", "second");
        dispatch(&ui, "text", " end");
        let full = || editor.borrow().session().full_text();
        let before = full();
        for (choice, next) in [(0, " more"), (1, " end")] {
            dispatch(&ui, "research", "notes");
            let mut form = ui.get_research();
            assert_eq!(form.note_kind, 0);
            form.choice = choice;
            ui.set_research(form);
            dispatch(&ui, "research-action", "note-go");
            assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
            // The caret is right after the mark, and nothing was changed.
            assert_eq!(full(), before);
            dispatch(&ui, "text", "X");
            assert_eq!(full(), before.replace(next, &format!("X{next}")));
            dispatch(&ui, "undo", "");
            assert_eq!(full(), before);
        }
        ui.hide().unwrap();
    }
}
#[test]
fn a_source_is_shown_as_its_style_writes_it() {
    for (ar, author, title, cited, listed) in [
        (
            false,
            "Lee, Ann",
            "Rivers",
            "(Lee, 2020)",
            "Lee, A. (2020).",
        ),
        (
            true,
            "زيد، عمر",
            "الأنهار",
            "(زيد، 2020)",
            "عمر زيد. (2020).",
        ),
    ] {
        let (ui, editor) = open(ar);
        dispatch(&ui, "research", "sources");
        assert_eq!(ui.get_source_listed(), "");
        let mut form = ui.get_research();
        form.author = author.into();
        form.title = title.into();
        form.year = "2020".into();
        form.tag = "one".into();
        form.city = "Cairo".into();
        ui.set_research(form);
        ui.invoke_command("math-preview".into(), "source".into());
        assert_eq!(ui.get_source_cited(), cited);
        assert!(ui.get_source_listed().starts_with(listed));
        // Another style, before anything is saved.
        let mut form = ui.get_research();
        form.style = 3;
        ui.set_research(form);
        ui.invoke_command("math-preview".into(), "source".into());
        assert_eq!(ui.get_source_cited(), "[1]");
        assert!(!editor.borrow().session().can_undo());
        dispatch(&ui, "research-action", "source-save");
        assert_eq!(ui.get_research_choices().row_count(), 2);
        assert_eq!(ui.get_research().city, "Cairo", "{}", ui.get_notice());
        dispatch(&ui, "research-action", "cite");
        assert_eq!(editor.borrow().session().full_text(), "[1]");
        ui.hide().unwrap();
    }
}
#[test]
fn an_equation_of_the_new_forms_goes_through_the_dialog() {
    for ar in [false, true] {
        let (ui, editor) = open(ar);
        dispatch(&ui, "research", "equation");
        for formula in [r"\binom{n}{k}", r"\sqrt[3]{x}", r"\cases(x&x≥0@-x&x<0)"] {
            let mut form = ui.get_research();
            form.formula = formula.into();
            ui.set_research(form);
            ui.invoke_command("math-preview".into(), "".into());
            assert!(ui.get_math_preview().size().width > 0, "{formula}");
        }
        // One that is not complete shows what is missing and no picture.
        let mut form = ui.get_research();
        form.formula = r"\binom{n}".into();
        ui.set_research(form.clone());
        ui.invoke_command("math-preview".into(), "".into());
        assert_eq!(ui.get_math_preview().size().width, 0);
        form.formula = r"\binom{n}{k}".into();
        ui.set_research(form);
        dispatch(&ui, "research-action", "apply-equation");
        assert_eq!(editor.borrow().session().full_text(), "\u{fffc}");
        dispatch(&ui, "research", "equation");
        assert_eq!(ui.get_research().formula, r"\binom{n}{k}");
        press(&ui, Key::Escape);
        dispatch(&ui, "undo", "");
        assert_eq!(editor.borrow().session().full_text(), "");
        ui.hide().unwrap();
    }
}
