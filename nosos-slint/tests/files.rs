// SPDX-License-Identifier: MPL-2.0
//! The editor and its file: Ctrl+S saves over it, what may not be saved over
//! is not, and unsaved work comes back after a crash.
use nosos_core::{
    edit::{DocPos, EditSession},
    write::write_docx,
};
use nosos_slint::{recovered, EditorController, EditorWindow};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

fn key(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn held(ui: &EditorWindow, modifiers: &[Key], letter: impl Into<SharedString>) {
    for m in modifiers {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: (*m).into() });
    }
    key(ui, letter);
    for m in modifiers {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: (*m).into() });
    }
}
fn save(ui: &EditorWindow) {
    held(ui, &[Key::Control], "s")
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
fn document(text: &str) -> Vec<u8> {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), text, None, false)
        .unwrap();
    write_docx(edit.document()).unwrap()
}
fn text(bytes: &[u8]) -> String {
    EditSession::open(bytes).unwrap().full_text()
}
type Editor = Rc<RefCell<EditorController>>;
fn open(path: &Path, copy: bool) -> (EditorWindow, Editor) {
    let bytes = fs::read(path).unwrap();
    let edit = EditSession::open(&bytes).unwrap();
    let editor = EditorController::for_file(edit, path.to_owned(), &bytes, copy).unwrap();
    show(editor)
}
fn show(editor: EditorController) -> (EditorWindow, Editor) {
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = editor.attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, editor)
}
fn act(ui: &EditorWindow, name: &str, value: &str) {
    ui.invoke_dispatch(name.into(), value.into())
}

#[test]
fn ctrl_s_saves_over_the_file_and_goes_on() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("save");
    let path = folder.join("عقد.docx");
    fs::write(&path, document("text")).unwrap();
    let (ui, editor) = open(&path, false);
    assert_eq!(ui.get_state().protection, "");
    for letter in ["A", "B"] {
        key(&ui, letter);
        assert!(ui.get_state().dirty);
        save(&ui);
        assert_eq!((ui.get_dialog(), ui.get_notice()), ("".into(), "".into()));
        assert!(!ui.get_state().dirty && ui.get_state().stored);
        let saved = fs::read(&path).unwrap();
        assert_eq!(text(&saved), editor.borrow().session().full_text());
    }
    assert_eq!(text(&fs::read(&path).unwrap()), "ABtext");
    // Nothing to save: the file is not written again.
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    save(&ui);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
    // A new name, by either shortcut. Saving then goes on there.
    for modifiers in [&[Key::Control, Key::Shift][..], &[]] {
        held(
            &ui,
            modifiers,
            if modifiers.is_empty() {
                SharedString::from(Key::F12)
            } else {
                "S".into()
            },
        );
        assert_eq!(ui.get_dialog(), "save");
        assert!(ui.get_destination().contains("عقد-edited.docx"));
        act(&ui, "cancel", "");
    }
    let other = folder.join("second.docx");
    act(&ui, "save-as", "");
    act(&ui, "write", other.to_str().unwrap());
    ui.invoke_focus_editor();
    key(&ui, "C");
    save(&ui);
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(text(&fs::read(&other).unwrap()), "ABCtext");
    assert_eq!(text(&fs::read(&path).unwrap()), "ABtext");
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_file_changed_by_something_else_is_not_saved_over() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("conflict");
    let path = folder.join("a.docx");
    fs::write(&path, document("mine")).unwrap();
    let (ui, _editor) = open(&path, false);
    key(&ui, "A");
    let theirs = document("theirs");
    fs::write(&path, &theirs).unwrap();
    save(&ui);
    assert_eq!(ui.get_dialog(), "save");
    assert!(ui.get_notice().contains("changed on disk"));
    assert!(ui.get_state().dirty);
    assert!(fs::read(&path).unwrap() == theirs);
    // Under a new name both versions are kept.
    let destination = ui.get_destination();
    act(&ui, "write", &destination);
    assert!(!ui.get_state().dirty && ui.get_dialog() == "");
    assert_eq!(text(&fs::read(destination.as_str()).unwrap()), "Amine");
    assert!(fs::read(&path).unwrap() == theirs);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn attachments_read_only_files_and_other_formats_go_to_save_as() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("protected");
    let original = document("text");
    // The caller says that it is an attachment.
    let given = folder.join("given.docx");
    fs::write(&given, &original).unwrap();
    // It is where mail programs put them.
    let passing = std::env::temp_dir().join(format!("nosos-mail-{}.docx", std::process::id()));
    fs::write(&passing, &original).unwrap();
    // The name is not that of a Word file.
    let other = folder.join("text.odt");
    fs::write(&other, &original).unwrap();
    // The system lets nobody write it.
    let locked = folder.join("locked.docx");
    fs::write(&locked, &original).unwrap();
    let open_permissions = fs::metadata(&locked).unwrap().permissions();
    let mut permissions = open_permissions.clone();
    permissions.set_readonly(true);
    fs::set_permissions(&locked, permissions).unwrap();
    for (path, copy, protection) in [
        (&given, true, "copy"),
        (&passing, false, "copy"),
        (&other, false, "format"),
        (&locked, false, "read-only"),
    ] {
        let (ui, _editor) = open(path, copy);
        assert_eq!(ui.get_state().protection, protection);
        key(&ui, "A");
        save(&ui);
        assert_eq!(ui.get_dialog(), "save", "{protection}");
        assert!(fs::read(path).unwrap() == original, "{protection}");
        // A passing copy is not saved beside itself, where it would go too.
        let offered = PathBuf::from(ui.get_destination().as_str());
        assert!(offered.extension().unwrap() == "docx");
        assert_ne!(&offered, path);
        if *path == passing {
            assert!(!offered.starts_with(std::env::temp_dir()), "{offered:?}");
        }
        // Once it has a file of its own, that one is saved over.
        let own = folder.join(format!("own-{protection}-{copy}.docx"));
        act(&ui, "write", own.to_str().unwrap());
        assert_eq!(ui.get_state().protection, "");
        ui.invoke_focus_editor();
        key(&ui, "B");
        save(&ui);
        assert_eq!(ui.get_dialog(), "");
        assert_eq!(text(&fs::read(&own).unwrap()), "ABtext");
        ui.hide().unwrap();
    }
    fs::set_permissions(&locked, open_permissions).unwrap();
    fs::remove_file(passing).unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn closing_offers_to_save_first() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("close");
    let path = folder.join("a.docx");
    fs::write(&path, document("text")).unwrap();
    let (ui, _editor) = open(&path, false);
    key(&ui, "A");
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert_eq!(ui.get_dialog(), "close");
    assert!(ui.window().is_visible());
    act(&ui, "save-close", "");
    assert!(!ui.window().is_visible());
    assert_eq!(text(&fs::read(&path).unwrap()), "Atext");
    // A document with no file asks for a name, and closes once it has one.
    let editor = EditorController::new(EditSession::new_blank(false), None).unwrap();
    let (ui, _editor) = show(editor);
    key(&ui, "B");
    act(&ui, "save-close", "");
    assert_eq!(ui.get_dialog(), "save");
    assert!(ui.window().is_visible());
    let new = folder.join("new.docx");
    act(&ui, "write", new.to_str().unwrap());
    assert!(!ui.window().is_visible());
    assert_eq!(text(&fs::read(&new).unwrap()), "B");
    fs::remove_dir_all(folder).unwrap();
}

/// Lets the recovery copy be due, and waits for the worker that writes it.
fn until(done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(60), "no copy");
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(11));
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn copies(folder: &Path) -> usize {
    fs::read_dir(folder).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.ends_with(".docx") && !name.starts_with('.')
            })
            .count()
    })
}

#[test]
fn unsaved_work_comes_back_after_a_crash() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("crash");
    let kept = folder.join("recovery");
    let path = folder.join("a.docx");
    fs::write(&path, document("text")).unwrap();
    let start = || {
        let bytes = fs::read(&path).unwrap();
        let edit = EditSession::open(&bytes).unwrap();
        show(
            EditorController::for_file(edit, path.clone(), &bytes, false)
                .unwrap()
                .with_recovery(&kept),
        )
    };
    let (ui, editor) = start();
    assert_eq!(ui.get_dialog(), "");
    // Without changes there is no copy.
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(30));
    assert_eq!(copies(&kept), 0);
    key(&ui, "A");
    until(|| copies(&kept) == 1);
    // Saving removes it, and a later change makes a new one.
    save(&ui);
    assert_eq!(copies(&kept), 0);
    key(&ui, "B");
    until(|| copies(&kept) == 1);
    // The app ends with the change unsaved.
    ui.hide().unwrap();
    drop((ui, editor));

    // Another document does not offer it; this one does.
    let other = folder.join("b.docx");
    fs::write(&other, document("other")).unwrap();
    {
        let bytes = fs::read(&other).unwrap();
        let edit = EditSession::open(&bytes).unwrap();
        let (ui, _editor) = show(
            EditorController::for_file(edit, other, &bytes, false)
                .unwrap()
                .with_recovery(&kept),
        );
        assert_eq!(ui.get_dialog(), "");
        ui.hide().unwrap();
    }
    let (ui, editor) = start();
    assert_eq!(ui.get_dialog(), "recover");
    assert!(ui.get_recovered().contains("a.docx"));
    assert_eq!(editor.borrow().session().full_text(), "Atext");
    // Left for later, it is offered again.
    act(&ui, "cancel", "");
    ui.hide().unwrap();
    drop((ui, editor));
    let (ui, editor) = start();
    act(&ui, "restore", "");
    assert_eq!((ui.get_dialog(), ui.get_notice()), ("".into(), "".into()));
    assert_eq!(editor.borrow().session().full_text(), "ABtext");
    assert!(ui.get_state().dirty);
    // It saves over its file, and the copy is gone.
    save(&ui);
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(text(&fs::read(&path).unwrap()), "ABtext");
    assert_eq!(copies(&kept), 0);

    // Restored work does not undo what the file became meanwhile.
    key(&ui, "C");
    until(|| copies(&kept) == 1);
    ui.hide().unwrap();
    drop((ui, editor));
    let theirs = document("theirs");
    fs::write(&path, &theirs).unwrap();
    let (ui, editor) = start();
    act(&ui, "restore", "");
    save(&ui);
    assert_eq!(ui.get_dialog(), "save");
    assert!(fs::read(&path).unwrap() == theirs);
    // Discarding the changes discards the copy.
    act(&ui, "discard", "");
    assert_eq!(copies(&kept), 0);
    drop((ui, editor));
    assert!(recovered(&kept).is_empty());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_start_with_no_document_offers_all_work_that_was_left() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("left");
    let start = || {
        show(
            EditorController::new(EditSession::new_blank(false), None)
                .unwrap()
                .with_recovery(&folder),
        )
    };
    // Two windows at once, each with its own copy.
    let windows = [start(), start()];
    for (i, (ui, _)) in windows.iter().enumerate() {
        ui.invoke_focus_editor();
        key(ui, ["1", "2"][i]);
    }
    until(|| copies(&folder) == 2);
    // While they are open their work is their own.
    assert!(recovered(&folder).is_empty());
    for (ui, _) in &windows {
        ui.hide().unwrap();
    }
    drop(windows);
    let (ui, editor) = start();
    assert_eq!(ui.get_dialog(), "recover");
    act(&ui, "forget", "");
    assert_eq!(copies(&folder), 1);
    assert_eq!(ui.get_dialog(), "recover");
    act(&ui, "restore", "");
    assert!(ui.get_state().dirty);
    assert!(["1", "2"].contains(&editor.borrow().session().full_text().as_str()));
    act(&ui, "discard", "");
    drop((ui, editor));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    fs::remove_dir_all(folder).unwrap();
}
