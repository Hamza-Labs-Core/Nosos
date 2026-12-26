// SPDX-License-Identifier: MPL-2.0
//! The question about unsaved changes as the user meets it: with a pointer that is too
//! fast, long names, another language while it is open, and a save that fails.
use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use maktab_kit::{
    files::{self, Answer},
    session::Unsaved,
};
use nosos_core::{
    edit::{DocPos, EditSession},
    write::write_docx,
    Block,
};
use nosos_slint::{Desktop, EditorController, EditorWindow, PrintState};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, LogicalPosition, LogicalSize, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

type Editor = Rc<RefCell<EditorController>>;

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
}

/// A folder that is not the system's temporary one, whose files are taken for
/// copies that do not last.
fn folder(name: &str) -> PathBuf {
    let path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

/// A window on this file, with a change that is not saved.
fn changed(path: &Path) -> (EditorWindow, Editor) {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "text", None, false)
        .unwrap();
    let bytes = write_docx(edit.document()).unwrap();
    fs::write(path, &bytes).unwrap();
    let edit = EditSession::open(&bytes).unwrap();
    show(EditorController::for_file(edit, path.to_owned(), &bytes, false).unwrap())
}

fn show(editor: EditorController) -> (EditorWindow, Editor) {
    // Before the first window of a test: without it, that one starts the event
    // loop of the system.
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = editor.attach(&ui);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui.invoke_focus_editor();
    press(&ui, "A");
    assert!(ui.get_state().dirty);
    (ui, editor)
}

fn close(ui: &EditorWindow) {
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
    assert!(ui.get_unsaved_open() && ui.window().is_visible());
    // It is on screen, not only asked for.
    assert!(accessible(ui, "Save", AccessibleRole::Button).is_some());
    wait(1);
}

/// The last item with this name and role. The element search of the test backend finds
/// nothing in a release build, so this reads what a screen reader gets.
fn accessible(ui: &EditorWindow, label: &str, role: AccessibleRole) -> Option<ItemRc> {
    let mut found = None;
    let window = WindowInner::from_pub(ui.window());
    ItemRc::new_root(window.component()).visit_descendants(|item| {
        if item.accessible_role() == role
            && item
                .accessible_string_property(AccessibleStringProperty::Label)
                .is_some_and(|name| name == label)
        {
            found = Some(item.clone());
        }
        ControlFlow::<()>::Continue(())
    });
    found
}

fn press(ui: &EditorWindow, key: impl Into<SharedString>) {
    let text = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    wait(1);
}

/// The middle of an answer. The title bar has a Save too, which is an icon.
fn answer(ui: &EditorWindow, label: &str) -> LogicalPosition {
    let button = accessible(ui, label, AccessibleRole::Button)
        .unwrap_or_else(|| panic!("no answer {label:?}"));
    let middle = button.map_to_window(button.geometry().center());
    LogicalPosition::new(middle.x, middle.y)
}

fn click(ui: &EditorWindow, position: LogicalPosition) {
    let button = PointerEventButton::Left;
    ui.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    wait(1);
}

/// The box with this title, if it shows.
fn question(ui: &EditorWindow, title: &str) -> Option<ItemRc> {
    accessible(ui, title, AccessibleRole::Groupbox)
}

#[test]
fn a_double_click_on_close_answers_nothing() {
    let folder = folder("double-click");
    let (ui, editor) = changed(&folder.join("plan.docx"));
    let mut words = "Atext".to_owned();
    for place in ["Save", "Keep editing", "Discard changes", ""] {
        close(&ui);
        // The second click lands on whatever came up under the pointer.
        let place = if place.is_empty() {
            LogicalPosition::new(4., 820.)
        } else {
            answer(&ui, place)
        };
        click(&ui, place);
        assert!(ui.get_unsaved_open() && ui.window().is_visible());
        press(&ui, Key::Escape);
        assert!(!ui.get_unsaved_open() && ui.get_dialog().is_empty());
        // The keyboard is back in the document.
        press(&ui, "B");
        words.insert(1, 'B');
        assert_eq!(editor.borrow().session().full_text(), words);
    }
    close(&ui);
    wait(600);
    click(&ui, answer(&ui, "Discard changes"));
    assert!(!ui.window().is_visible());
    fs::remove_dir_all(folder).unwrap();
}

/// Asked to close once more, the window does not take that for an answer. For a print job,
/// tests/print.rs has the same.
#[test]
fn closing_again_answers_nothing() {
    let folder = folder("again");
    let path = folder.join("plan.docx");
    let (ui, editor) = changed(&path);
    let before = fs::read(&path).unwrap();
    for _ in 0..3 {
        close(&ui);
        wait(1500);
        assert!(ui.get_unsaved_open() && ui.get_state().dirty);
    }
    press(&ui, Key::Escape);
    assert!(!ui.get_unsaved_open() && ui.window().is_visible());
    // The keyboard is back in the document.
    press(&ui, "B");
    assert_eq!(editor.borrow().session().full_text(), "ABtext");
    assert_eq!(fs::read(&path).unwrap(), before);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

/// The window can close while a menu is open, with Alt+F4 or from the taskbar.
#[test]
fn an_open_menu_closes_before_the_question_comes() {
    let folder = folder("menu");
    let (ui, editor) = changed(&folder.join("plan.docx"));
    // Only the dark theme has the page menu.
    ui.set_dark(true);
    let menus = || {
        WindowInner::from_pub(ui.window())
            .active_popups()
            .iter()
            .count()
    };
    let mut words = "Atext".to_owned();
    for menu in ["Page view", "the command field"] {
        if menu == "Page view" {
            accessible(&ui, menu, AccessibleRole::Button)
                .unwrap()
                .accessible_action(&AccessibilityAction::Default);
        } else {
            ui.invoke_open_palette();
        }
        wait(1);
        assert_eq!(menus(), 1, "{menu}");
        close(&ui);
        assert_eq!(menus(), 0, "{menu} is over the question");
        press(&ui, Key::Escape);
        assert!(!ui.get_unsaved_open() && ui.window().is_visible());
        // The keyboard is back in the document.
        press(&ui, "B");
        words.insert(1, 'B');
        assert_eq!(editor.borrow().session().full_text(), words);
    }
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_held_key_answers_nothing_and_find_gets_the_keyboard_back() {
    let folder = folder("held");
    let (ui, editor) = changed(&folder.join("plan.docx"));
    ui.invoke_dispatch("find".into(), "".into());
    press(&ui, "x");
    assert_eq!(ui.get_find_text(), "x");
    close(&ui);
    for key in [Key::Return, Key::Escape] {
        let text = SharedString::from(key);
        for _ in 0..3 {
            ui.window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
        }
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        wait(1);
        assert!(ui.get_unsaved_open() && ui.window().is_visible());
    }
    press(&ui, Key::Escape);
    press(&ui, "y");
    assert!(ui.get_find_text().contains('y'));
    assert_eq!(editor.borrow().session().full_text(), "Atext");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_question_names_the_file_also_when_the_name_is_long() {
    let folder = folder("names");
    let long = "a very long name of a document ".repeat(3);
    for name in [
        format!("{long}2026.docx"),
        format!("{}.docx", "خطة المبيعات والفروع ".repeat(4).trim()),
        "خطة 2026 (final).docx".into(),
    ] {
        let (ui, _editor) = changed(&folder.join(&name));
        let short = maktab_kit::names::short(&name);
        assert!(short.ends_with(".docx"));
        close(&ui);
        let title = format!("Save changes to “\u{2068}{short}\u{2069}” before closing?");
        let shown = question(&ui, &title).unwrap_or_else(|| panic!("no question {title:?}"));
        let place = shown.geometry();
        let (at, end) = (
            shown.map_to_window(place.origin),
            shown.map_to_window(place.max()),
        );
        assert!(at.x >= 0. && end.x <= 1360. && at.x < end.x);
        press(&ui, Key::Escape);
        assert!(ui.get_state().dirty && !ui.get_unsaved_open());
        ui.hide().unwrap();
    }
    // A document without a file has no name to give.
    let (ui, _editor) = show(EditorController::new(EditSession::new_blank(false), None).unwrap());
    close(&ui);
    assert!(question(&ui, "Save your changes before closing?").is_some());
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_language_can_change_while_the_question_is_open() {
    let folder = folder("language");
    let (ui, editor) = changed(&folder.join("plan.docx"));
    close(&ui);
    ui.set_ui_rtl(true);
    wait(1);
    let title = "أتريد حفظ التغييرات في «\u{2068}plan.docx\u{2069}» قبل الإغلاق؟";
    assert!(question(&ui, title).is_some());
    // The keyboard is still in the question, and on Keep editing now.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert!(!ui.get_unsaved_open() && ui.window().is_visible());
    press(&ui, "B");
    assert_eq!(editor.borrow().session().full_text(), "ABtext");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

/// A window on this file with nothing to save.
fn clean(path: &Path) -> (EditorWindow, Editor) {
    let (ui, editor) = changed(path);
    ui.invoke_dispatch("save".into(), "".into());
    wait(1);
    assert!(!ui.get_state().dirty, "{}", ui.get_notice());
    (ui, editor)
}

/// Close it, without a look at what comes.
fn ask_to_close(ui: &EditorWindow) {
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait(1);
}

/// The first paragraph.
fn first(editor: &Editor) -> nosos_core::Paragraph {
    match &editor.borrow().session().document().blocks[0] {
        Block::Paragraph(first) => (**first).clone(),
        _ => panic!("not a paragraph"),
    }
}

const APPLIED: &str = "This includes what you entered or chose but had not applied yet.";

/// Whether a screen reader reads this in the question.
fn question_says(ui: &EditorWindow, words: &str) -> bool {
    let save = accessible(ui, "Save", AccessibleRole::Button).unwrap();
    save.accessible_string_property(AccessibleStringProperty::Description)
        .is_some_and(|read| read.contains(words))
}

/// The name of the author is in the settings, not in the document. It is never
/// kept without the user's own answer.
#[test]
fn a_changed_author_name_keeps_the_window_and_is_not_kept() {
    let folder = folder("author");
    let kept = || nosos_slint::settings_folder().map(|folder| nosos_slint::author(&folder));
    let before = kept();
    for rtl in [false, true] {
        let (ui, _editor) = clean(&folder.join("plan.docx"));
        ui.set_ui_rtl(rtl);
        ui.invoke_dispatch("author".into(), "".into());
        wait(1);
        assert_eq!(ui.get_dialog(), "author", "{}", ui.get_notice());
        press(&ui, "Z");
        press(&ui, "q");
        for _ in 0..2 {
            ask_to_close(&ui);
            assert!(ui.window().is_visible() && !ui.get_unsaved_open());
            assert_eq!(ui.get_dialog(), "author");
            assert!(ui.get_destination().contains("Zq"));
            let words = ["Choose Save or Cancel", "اختر «حفظ» أو «إلغاء»"];
            assert!(ui.get_notice().contains(words[usize::from(rtl)]));
        }
        assert_eq!(kept(), before);
        ui.invoke_dispatch("cancel".into(), "".into());
        ask_to_close(&ui);
        assert!(!ui.window().is_visible());
        assert_eq!(kept(), before);
    }
    fs::remove_dir_all(folder).unwrap();
}

/// A width counts for the picture it was typed for, and for no other one.
#[test]
fn a_typed_width_stays_with_its_picture() {
    let folder = folder("widths");
    let image = folder.join("blue.png");
    image::RgbImage::from_pixel(80, 40, image::Rgb([40, 120, 200]))
        .save(&image)
        .unwrap();
    for other in [false, true] {
        let (ui, editor) = changed(&folder.join("pictures.docx"));
        let drop = || ui.invoke_dispatch("drop".into(), image.to_string_lossy().as_ref().into());
        drop();
        let one = ui.get_picture();
        ui.invoke_dispatch("document-end".into(), "".into());
        ui.invoke_dispatch("enter".into(), "".into());
        drop();
        let two = ui.get_picture();
        assert!(one.shown && two.shown && one.place != two.place);
        assert_eq!(one.width, two.width);
        ui.invoke_dispatch("save".into(), "".into());
        wait(1);
        assert!(!ui.get_state().dirty && ui.get_picture().shown);
        let label = "Picture width in centimeters";
        let field = accessible(&ui, label, AccessibleRole::TextInput).unwrap();
        let middle = field.map_to_window(field.geometry().center());
        click(&ui, LogicalPosition::new(middle.x, middle.y));
        press(&ui, Key::End);
        for _ in 0..4 {
            press(&ui, Key::Backspace);
        }
        press(&ui, "1");
        assert_eq!(ui.get_unsent_value(), "1");
        if other {
            ui.invoke_hit(ui.get_state().page, one.x + 5., one.y + 5., false);
            wait(1);
            assert_eq!(ui.get_picture().place, one.place);
            assert_eq!(ui.get_unsent(), "");
        }
        ask_to_close(&ui);
        assert_eq!(ui.get_unsaved_open(), !other);
        let document = editor.borrow().session().document().clone();
        let widths: Vec<f32> = (document.blocks.iter())
            .filter_map(|block| match block {
                Block::Paragraph(p) => Some(p.runs.iter().filter_map(|r| r.picture.as_ref())),
                _ => None,
            })
            .flatten()
            .map(|picture| picture.width)
            .collect();
        assert_eq!(widths.len(), 2);
        let changed = (widths[0] - widths[1]).abs() > 1.;
        assert_eq!(changed, !other, "{widths:?}");
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

/// Another program in front does not drop what is typed in a field.
#[test]
fn a_size_counts_when_another_program_is_in_front() {
    let folder = folder("away");
    let (ui, editor) = clean(&folder.join("size.docx"));
    ui.invoke_dispatch("all".into(), "".into());
    let field = accessible(&ui, "Font size", AccessibleRole::TextInput).unwrap();
    let middle = field.map_to_window(field.geometry().center());
    click(&ui, LogicalPosition::new(middle.x, middle.y));
    press(&ui, "3");
    press(&ui, "1");
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    wait(1);
    close(&ui);
    let sizes: Vec<_> = first(&editor).runs.iter().map(|r| r.format.size).collect();
    assert!(sizes.iter().all(|size| *size == Some(31.)), "{sizes:?}");
    assert!(question_says(&ui, APPLIED));
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

/// The values of a dialog that has not been confirmed count as changes.
#[test]
fn a_dialog_that_was_changed_is_asked_about() {
    let folder = folder("dialogs");
    for dialog in ["link-edit", "page-setup", "paragraph"] {
        let path = folder.join(format!("{dialog}.docx"));
        // Only looked at: nothing to ask about.
        let (ui, editor) = clean(&path);
        ui.invoke_dispatch(dialog.into(), "".into());
        wait(1);
        assert_eq!(ui.get_dialog(), dialog);
        ask_to_close(&ui);
        assert!(!ui.get_unsaved_open() && !ui.window().is_visible());
        assert_eq!(editor.borrow().session().full_text(), "Atext");

        let (ui, editor) = clean(&path);
        ui.invoke_dispatch(dialog.into(), "".into());
        wait(1);
        match dialog {
            "link-edit" => {
                ui.set_link_text("site".into());
                ui.set_link_address("example.com".into());
            }
            "page-setup" => {
                let mut form = ui.get_page_form();
                form.top = "3".into();
                ui.set_page_form(form);
            }
            _ => {
                let mut form = ui.get_paragraph_form();
                form.before = "12".into();
                ui.set_paragraph_form(form);
            }
        }
        close(&ui);
        assert!(ui.get_state().dirty);
        assert!(ui.get_brought_in() && question_says(&ui, APPLIED));
        press(&ui, Key::Escape);
        assert!(ui.window().is_visible() && ui.get_dialog().is_empty());
        close(&ui);
        assert!(!question_says(&ui, APPLIED), "it is no news any more");
        press(&ui, Key::Escape);
        let document = editor.borrow().session().document().clone();
        match dialog {
            "link-edit" => assert!(first(&editor).runs.iter().any(|run| {
                let link = run.format.link.as_deref();
                run.text == "site" && link.is_some_and(|link| link.contains("example.com"))
            })),
            "page-setup" => assert!((document.section.margins[0] - 85.04).abs() < 0.1),
            _ => assert_eq!(first(&editor).format.spacing[0], Some(12.)),
        }
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_dialog_that_cannot_be_used_keeps_the_window_and_says_why() {
    let folder = folder("refused");
    let (ui, editor) = clean(&folder.join("plan.docx"));
    ui.invoke_dispatch("page-setup".into(), "".into());
    let mut form = ui.get_page_form();
    form.top = "wide".into();
    ui.set_page_form(form.clone());
    for _ in 0..2 {
        ask_to_close(&ui);
        assert!(ui.window().is_visible() && !ui.get_unsaved_open());
        assert_eq!(ui.get_dialog(), "page-setup");
        assert_eq!(ui.get_page_form().top, "wide");
        assert!(ui.get_notice().contains("centimeters"));
    }
    form.top = "3".into();
    ui.set_page_form(form);
    close(&ui);
    assert!(ui.get_state().dirty);
    wait(600);
    click(&ui, answer(&ui, "Discard changes"));
    assert!(!ui.window().is_visible());
    drop(editor);
    fs::remove_dir_all(folder).unwrap();
}

/// Click the field with this name.
fn click_field(ui: &EditorWindow, label: &str) {
    let field = accessible(ui, label, AccessibleRole::TextInput)
        .unwrap_or_else(|| panic!("no field {label:?}"));
    let middle = field.map_to_window(field.geometry().center());
    click(ui, LogicalPosition::new(middle.x, middle.y));
}

/// Empty the field that has the keyboard, wherever the caret is in it. Without
/// the settings the Kit does not move the caret here, and on a Mac the field
/// itself does nothing with End.
fn clear(ui: &EditorWindow) {
    for key in [Key::Backspace, Key::Delete] {
        for _ in 0..8 {
            press(ui, key);
        }
    }
}

#[test]
fn a_typed_color_is_asked_about() {
    let folder = folder("color");
    for types in [false, true] {
        let (ui, editor) = clean(&folder.join("color.docx"));
        ui.invoke_dispatch("all".into(), "".into());
        ui.invoke_dispatch("colors".into(), "".into());
        wait(1);
        assert_eq!(ui.get_dialog(), "colors");
        click_field(&ui, "Color code, such as #2F5496");
        if types {
            clear(&ui);
            for digit in "c00000".chars() {
                press(&ui, digit);
            }
            assert_eq!(ui.get_unsent(), "ink");
            assert_eq!(ui.get_unsent_value(), "c00000");
        }
        ask_to_close(&ui);
        assert_eq!(ui.get_unsaved_open(), types);
        assert_eq!(ui.window().is_visible(), types);
        let colors: Vec<_> = first(&editor).runs.iter().map(|r| r.format.color).collect();
        let red = colors.iter().all(|color| *color == Some([0xc0, 0, 0]));
        assert_eq!(red, types, "{colors:?}");
        if types {
            assert!(question_says(&ui, APPLIED));
        }
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

/// The description of a picture, typed or still with the input method.
#[test]
fn a_description_is_asked_about_also_when_it_is_composed() {
    use i_slint_core::input::{InternalKeyEvent, KeyEventType};
    let folder = folder("describe");
    let image = folder.join("blue.png");
    image::RgbImage::from_pixel(80, 40, image::Rgb([40, 120, 200]))
        .save(&image)
        .unwrap();
    for (composes, words) in [(false, "sky"), (true, "空")] {
        let (ui, editor) = changed(&folder.join("picture.docx"));
        ui.invoke_dispatch("drop".into(), image.to_string_lossy().as_ref().into());
        ui.invoke_dispatch("save".into(), "".into());
        wait(1);
        assert!(!ui.get_state().dirty && ui.get_picture().shown);
        ui.invoke_dispatch("picture-describe".into(), "".into());
        wait(1);
        assert_eq!(ui.get_dialog(), "picture-describe");
        // What a new picture is called by itself goes.
        for _ in 0..ui.get_destination().chars().count() {
            press(&ui, Key::End);
            press(&ui, Key::Backspace);
        }
        if composes {
            let event = InternalKeyEvent {
                event_type: KeyEventType::UpdateComposition,
                preedit_text: words.into(),
                ..Default::default()
            };
            ui.window().dispatch_event(WindowEvent::internal(event));
            assert_eq!(ui.get_destination(), "", "it is not in the field yet");
        } else {
            for letter in words.chars() {
                press(&ui, letter);
            }
        }
        close(&ui);
        assert!(question_says(&ui, APPLIED));
        let document = editor.borrow().session().document().clone();
        let pictures = document.blocks.iter().filter_map(|block| match block {
            Block::Paragraph(p) => p.runs.iter().find_map(|r| r.picture.clone()),
            _ => None,
        });
        let said: Vec<String> = pictures.map(|picture| picture.alt.to_string()).collect();
        assert_eq!(said, [words]);
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

/// What the end of the session hears: whether something is unsaved, and whether the window
/// is on its way to close. The copy comes first, as there.
fn heard(ui: &EditorWindow, editor: &Editor) -> (Unsaved, bool) {
    EditorController::keep_now(editor, ui, Duration::from_secs(3));
    (
        EditorController::unsaved(editor, ui),
        EditorController::is_closing(editor, ui),
    )
}

/// tests/session_end of the app has the messages of the system for some of these.
#[test]
fn the_end_of_the_session_hears_what_is_unsaved() {
    const CHANGES: Unsaved = Unsaved::of(true, false);
    const RUNS: Unsaved = Unsaved::of(false, true);
    let folder = folder("heard");
    let (ui, editor) = clean(&folder.join("plan.docx"));
    assert_eq!(heard(&ui, &editor), (Unsaved::NOTHING, false));
    // A box that is only looked at has nothing, and one with a value that can
    // not be used has something.
    ui.invoke_dispatch("page-setup".into(), "".into());
    assert_eq!(heard(&ui, &editor), (Unsaved::NOTHING, false));
    let mut form = ui.get_page_form();
    form.top = "wide".into();
    ui.set_page_form(form);
    assert_eq!(heard(&ui, &editor), (CHANGES, false));
    assert!(!ui.get_state().dirty && ui.get_dialog() == "page-setup");
    ui.invoke_dispatch("cancel".into(), "".into());
    assert_eq!(heard(&ui, &editor), (Unsaved::NOTHING, false));
    // A job on its way to the printer.
    ui.global::<PrintState>().set_open(true);
    ui.global::<PrintState>().set_printing(true);
    assert_eq!(heard(&ui, &editor), (RUNS, true));
    ui.global::<PrintState>().set_printing(false);
    ui.global::<PrintState>().set_open(false);
    // Changes, and then the question about them.
    ui.invoke_focus_editor();
    press(&ui, "B");
    assert_eq!(heard(&ui, &editor), (CHANGES, false));
    close(&ui);
    assert_eq!(heard(&ui, &editor), (CHANGES, true));
    press(&ui, Key::Escape);
    assert_eq!(heard(&ui, &editor), (CHANGES, false));
    // While a command runs, nobody can tell.
    let command = editor.borrow_mut();
    assert_eq!(heard(&ui, &editor), (CHANGES, false));
    drop(command);
    // What the copy brought into the document is news in the question after it.
    ui.invoke_dispatch("page-setup".into(), "".into());
    let mut form = ui.get_page_form();
    form.top = "3".into();
    ui.set_page_form(form);
    assert_eq!(heard(&ui, &editor), (CHANGES, false));
    close(&ui);
    assert!(question_says(&ui, APPLIED));
    press(&ui, Key::Escape);
    close(&ui);
    assert!(!question_says(&ui, APPLIED));
    press(&ui, Key::Escape);
    // The question is over once the window agreed to an update.
    ui.set_update_installing(true);
    assert_eq!(heard(&ui, &editor), (Unsaved::NOTHING, false));
    ui.set_update_installing(false);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

/// The copy for a shutdown tries a value that cannot be used, and the request to
/// close comes after it. The value and the reason stay, however often that happens.
#[test]
fn a_refused_field_stays_after_the_copy_for_a_shutdown() {
    const CHANGES: Unsaved = Unsaved::of(true, false);
    let folder = folder("refused-fields");
    let image = folder.join("blue.png");
    image::RgbImage::from_pixel(80, 40, image::Rgb([40, 120, 200]))
        .save(&image)
        .unwrap();
    for (field, label, typed) in [
        ("size", "Font size", "x"),
        ("font-size", "Size in points", "x"),
        ("picture-centimeters", "Picture width in centimeters", "x"),
        ("ink", "Color code, such as #2F5496", "c0"),
    ] {
        let (ui, editor) = clean(&folder.join(format!("{field}.docx")));
        match field {
            "font-size" => ui.invoke_dispatch("fonts".into(), "".into()),
            "ink" => ui.invoke_dispatch("colors".into(), "".into()),
            "picture-centimeters" => {
                ui.invoke_dispatch("drop".into(), image.to_string_lossy().as_ref().into());
                ui.invoke_dispatch("save".into(), "".into());
                assert!(ui.get_picture().shown, "{}", ui.get_notice());
            }
            _ => {}
        }
        wait(1);
        assert!(!ui.get_state().dirty, "{field}");
        click_field(&ui, label);
        clear(&ui);
        for letter in typed.chars() {
            press(&ui, letter);
        }
        let waits = || (ui.get_unsent(), ui.get_unsent_value());
        assert_eq!(waits(), (field.into(), typed.into()));
        for _ in 0..3 {
            assert_eq!(heard(&ui, &editor), (CHANGES, false), "{field}");
            ask_to_close(&ui);
            assert!(ui.window().is_visible(), "{field} closed the window");
            assert!(!ui.get_unsaved_open() && !ui.get_state().dirty, "{field}");
            assert!(!ui.get_notice().is_empty(), "{field} has no reason");
            assert_eq!(waits(), (field.into(), typed.into()));
        }
        // The user gives the value up, and there is nothing left to ask about.
        press(&ui, Key::Escape);
        assert_eq!(heard(&ui, &editor), (Unsaved::NOTHING, false), "{field}");
        ask_to_close(&ui);
        assert!(!ui.window().is_visible(), "{field}");
    }
    fs::remove_dir_all(folder).unwrap();
}

/// What the copy for a shutdown brought in was saved. The next question is about
/// something else.
#[test]
fn what_was_brought_in_and_saved_is_no_news() {
    let folder = folder("brought");
    let (ui, editor) = clean(&folder.join("plan.docx"));
    ui.invoke_dispatch("page-setup".into(), "".into());
    let mut form = ui.get_page_form();
    form.top = "3".into();
    ui.set_page_form(form);
    assert_eq!(heard(&ui, &editor), (Unsaved::of(true, false), false));
    ui.invoke_dispatch("save".into(), "".into());
    wait(1);
    assert!(!ui.get_state().dirty, "{}", ui.get_notice());
    ui.invoke_focus_editor();
    press(&ui, "B");
    close(&ui);
    assert!(!question_says(&ui, APPLIED));
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

/// The system's window asks where to save, for the answer Save or by itself.
#[test]
fn the_end_of_the_session_hears_of_an_open_save_as() {
    let desktop = Desktop {
        pick: true,
        ..Desktop::default()
    };
    let (ui, editor) = show(
        EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .with_desktop(desktop),
    );
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (weak, held, list) = (ui.as_weak(), editor.clone(), seen.clone());
    files::stand_in_save(move |_| {
        list.borrow_mut().push(heard(&weak.unwrap(), &held));
        Answer::Cancelled
    });
    ui.invoke_dispatch("save-as".into(), "".into());
    close(&ui);
    wait(600);
    click(&ui, answer(&ui, "Save"));
    let both = Unsaved::of(true, true);
    assert_eq!(*seen.borrow(), [(both, false), (both, true)]);
    // Cancelled, the window stays, with its changes.
    assert!(ui.window().is_visible());
    assert_eq!(heard(&ui, &editor), (Unsaved::of(true, false), false));
    ui.hide().unwrap();
}

/// A field that waits for Enter.
#[test]
fn a_value_that_waits_for_enter_is_asked_about() {
    let folder = folder("fields");
    for types in [false, true] {
        let (ui, editor) = clean(&folder.join("size.docx"));
        ui.invoke_dispatch("all".into(), "".into());
        let field = accessible(&ui, "Font size", AccessibleRole::TextInput).unwrap();
        let middle = field.map_to_window(field.geometry().center());
        click(&ui, LogicalPosition::new(middle.x, middle.y));
        if types {
            press(&ui, "3");
            press(&ui, "1");
        }
        // The button in the title bar.
        ui.invoke_dispatch("window-close".into(), "".into());
        wait(1);
        assert_eq!(ui.get_unsaved_open(), types);
        assert_eq!(ui.window().is_visible(), types);
        let sizes: Vec<_> = first(&editor).runs.iter().map(|r| r.format.size).collect();
        assert_eq!(sizes.iter().all(|size| *size == Some(31.)), types);
        ui.hide().unwrap();
    }
    for sets in [false, true] {
        let (ui, editor) = clean(&folder.join("table.docx"));
        ui.invoke_dispatch("tables".into(), "".into());
        wait(1);
        if sets {
            press(&ui, Key::DownArrow);
        }
        ask_to_close(&ui);
        assert_eq!(ui.get_unsaved_open(), sets);
        assert_eq!(ui.window().is_visible(), sets);
        let blocks = editor.borrow().session().document().blocks.clone();
        let tables = blocks.iter().filter(|b| matches!(b, Block::Table(_)));
        assert_eq!(tables.count(), usize::from(sets));
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

/// Another window is saving the file. The update waits, and the question comes back with
/// the reason.
#[cfg(unix)]
#[test]
fn an_update_asks_again_after_a_save_that_failed() {
    let folder = folder("update-asks-again");
    let path = folder.join("plan.docx");
    let (ui, _editor) = changed(&path);
    let other = fs::File::open(&path).unwrap();
    other.lock().unwrap();
    ui.set_asking_update(true);
    ui.invoke_ask_unsaved();
    wait(1);
    press(&ui, Key::Return);
    assert!(ui.get_unsaved_open() && ui.get_state().dirty);
    assert!(!ui.get_notice().is_empty());
    other.unlock().unwrap();
    press(&ui, Key::Return);
    assert!(!ui.get_unsaved_open() && !ui.get_state().dirty);
    // Closing for the update is up to the updater.
    assert!(ui.window().is_visible() && ui.get_dialog().is_empty());
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}
