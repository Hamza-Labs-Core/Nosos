// SPDX-License-Identifier: MPL-2.0
//! The question about unsaved changes as the user meets it: with a pointer that is too
//! fast, long names, another language while it is open, and a save that fails.
use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use nosos_core::{
    edit::{DocPos, EditSession},
    write::write_docx,
};
use nosos_slint::{EditorController, EditorWindow};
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
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "text", None, false)
        .unwrap();
    let bytes = write_docx(edit.document()).unwrap();
    fs::write(path, &bytes).unwrap();
    let edit = EditSession::open(&bytes).unwrap();
    show(EditorController::for_file(edit, path.to_owned(), &bytes, false).unwrap())
}

fn show(editor: EditorController) -> (EditorWindow, Editor) {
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
