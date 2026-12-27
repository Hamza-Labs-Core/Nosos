// SPDX-License-Identifier: MPL-2.0
//! The editor and its file: Ctrl+S saves over it, what may not be saved over
//! is not, and unsaved work comes back after a crash.
use nosos_core::{
    edit::{DocPos, EditSession},
    write::write_docx,
};
use nosos_slint::{recovered, EditorController, EditorWindow};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, LogicalPosition, LogicalSize, SharedString,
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

/// A press and a release at a place of the window.
fn tap(ui: &EditorWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        ui.window().dispatch_event(event)
    }
}

/// The keys stay with the document after a click where nothing takes it. More
/// than one click: each one can move the keyboard to another place.
#[test]
fn clicks_on_empty_places_leave_the_keys_to_the_document() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("empty-places");
    let path = folder.join("report.docx");
    let (width, height) = (1360., 840.);
    for rtl in [false, true] {
        let side = |x: f32| if rtl { width - x } else { x };
        // The ribbon between its two groups, the words of the status bar, and
        // the gap after its buttons.
        let ribbon = (side(700.), 63.);
        let count = (side(60.), height - 16.);
        let gap = (side(340.), height - 16.);
        for (x, y) in [ribbon, count, gap] {
            fs::write(&path, document("text")).unwrap();
            let (ui, editor) = open(&path, false);
            ui.set_ui_rtl(rtl);
            ui.window().set_size(LogicalSize::new(width, height));
            ui.invoke_focus_editor();
            let now = || editor.borrow().session().full_text();
            for time in 0..4 {
                let what = format!("click {time} at {x}, {y}");
                let before = now();
                tap(&ui, x, y);
                key(&ui, "A");
                assert_eq!(now().len(), before.len() + 1, "typing, {what}");
                tap(&ui, x, y);
                held(&ui, &[Key::Control], "z");
                assert_eq!(now(), before, "Ctrl+Z, {what}");
                tap(&ui, x, y);
                key(&ui, "B");
                tap(&ui, x, y);
                save(&ui);
                assert!(!ui.get_state().dirty, "Ctrl+S, {what}");
                assert_eq!(text(&fs::read(&path).unwrap()), now(), "{what}");
                assert_eq!((ui.get_dialog(), ui.get_notice()), ("".into(), "".into()));
            }
            assert_eq!(now(), "BBBBtext");
            ui.hide().unwrap();
        }
    }
    fs::remove_dir_all(folder).unwrap();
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

/// Another window is saving the file: nothing is saved, and the question gives way to the
/// document and the reason.
#[cfg(unix)]
#[test]
fn a_save_that_fails_keeps_the_window_open() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("busy");
    let path = folder.join("a.docx");
    fs::write(&path, document("text")).unwrap();
    let (ui, _editor) = open(&path, false);
    key(&ui, "A");
    let other = fs::File::open(&path).unwrap();
    other.lock().unwrap();
    let step = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    step();
    assert!(ui.get_unsaved_open());
    // Save has the keyboard.
    key(&ui, Key::Return);
    step();
    assert!(!ui.get_unsaved_open());
    assert!(ui.window().is_visible() && ui.get_state().dirty);
    assert_eq!(ui.get_dialog(), "");
    assert!(!ui.get_notice().is_empty());
    assert_eq!(text(&fs::read(&path).unwrap()), "text");
    other.unlock().unwrap();
    // Save goes on with the document, and closes nothing.
    save(&ui);
    assert!(ui.window().is_visible() && !ui.get_state().dirty);
    assert_eq!(text(&fs::read(&path).unwrap()), "Atext");
    ui.hide().unwrap();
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
fn the_end_of_the_session_keeps_the_newest_words_at_once() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("session");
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
    let long = Duration::from_secs(60);
    let (ui, editor) = start();
    // Nothing is unsaved: no copy.
    assert!(EditorController::keep_now(&editor, &ui, long));
    assert_eq!(copies(&kept), 0);
    // No time passes for the regular copy, and nothing waits here.
    key(&ui, "A");
    assert!(EditorController::keep_now(&editor, &ui, long));
    assert_eq!(copies(&kept), 1);
    // Another program called the shutdown off, and the person goes on.
    key(&ui, "B");
    // It comes in the middle of a command: it neither waits nor fails.
    {
        let _busy = editor.borrow_mut();
        assert!(!EditorController::keep_now(&editor, &ui, long));
    }
    assert!(EditorController::keep_now(&editor, &ui, long));
    assert_eq!(copies(&kept), 1);
    // No question is open, and the file is as it was.
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(text(&fs::read(&path).unwrap()), "text");
    ui.hide().unwrap();
    drop((ui, editor));

    let (ui, editor) = start();
    assert_eq!(ui.get_dialog(), "recover");
    act(&ui, "restore", "");
    assert_eq!(editor.borrow().session().full_text(), "ABtext");
    save(&ui);
    assert_eq!(text(&fs::read(&path).unwrap()), "ABtext");
    assert_eq!(copies(&kept), 0);
    ui.hide().unwrap();
    drop((ui, editor));
    fs::remove_dir_all(folder).unwrap();
}

/// Where a desktop takes the display away, the window ends and nothing asks.
#[test]
fn a_window_that_ends_by_itself_leaves_a_last_copy() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("ended");
    let start = || {
        show(
            EditorController::new(EditSession::new_blank(false), None)
                .unwrap()
                .with_recovery(&folder),
        )
    };
    // Nothing is unsaved, or the user let it go.
    let (ui, editor) = start();
    editor.borrow_mut().closed();
    assert_eq!(copies(&folder), 0);
    drop((ui, editor));
    let (ui, editor) = start();
    ui.invoke_focus_editor();
    key(&ui, "A");
    act(&ui, "discard", "");
    // A shutdown can come before the app has ended.
    let long = Duration::from_secs(60);
    assert!(EditorController::keep_now(&editor, &ui, long));
    assert_eq!(copies(&folder), 0);
    editor.borrow_mut().closed();
    assert_eq!(copies(&folder), 0);
    drop((ui, editor));
    // No time passed for the regular copy.
    let (ui, editor) = start();
    ui.invoke_focus_editor();
    key(&ui, "B");
    editor.borrow_mut().closed();
    assert_eq!(copies(&folder), 1);
    ui.hide().unwrap();
    drop((ui, editor));
    let (ui, editor) = start();
    assert_eq!(ui.get_dialog(), "recover");
    // A new document is in no folder.
    assert_eq!(ui.get_recovered_folder(), "");
    act(&ui, "restore", "");
    assert_eq!(editor.borrow().session().full_text(), "B");
    act(&ui, "discard", "");
    drop((ui, editor));
    fs::remove_dir_all(folder).unwrap();
}

/// A drive that comes and goes: the notice comes back with each new failure.
#[test]
fn copies_that_fail_again_are_told_again() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("again");
    let kept = folder.join("recovery");
    let (ui, editor) = show(
        EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .with_recovery(&kept),
    );
    ui.invoke_focus_editor();
    let id = fs::read_dir(&kept).unwrap().next().unwrap().unwrap().path();
    // Something is where the note of the copy goes.
    let taken = id.with_extension("txt");
    let failed = || ui.get_notice().contains("No recovery copy can be kept");
    for word in ["A", "B"] {
        fs::create_dir(&taken).unwrap();
        key(&ui, word);
        assert!(!failed());
        until(failed);
        fs::remove_dir(&taken).unwrap();
        until(|| taken.is_file());
        fs::remove_file(&taken).unwrap();
    }
    act(&ui, "discard", "");
    drop((ui, editor));
    fs::remove_dir_all(folder).unwrap();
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
    let place = ui.get_recovered_folder();
    assert!(place.starts_with("Folder: ") && place.contains(folder.to_str().unwrap()));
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

/// The package in `bytes`, with its parts changed.
fn rezip(bytes: &[u8], change: impl FnOnce(&mut Vec<(String, String)>)) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, String)> = (0..archive.len())
        .map(|i| {
            let mut file = archive.by_index(i).unwrap();
            let mut data = String::new();
            file.read_to_string(&mut data).unwrap();
            (file.name().unwrap().into_owned(), data)
        })
        .collect();
    change(&mut parts);
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn edit_part(parts: &mut [(String, String)], name: &str, change: impl FnOnce(&str) -> String) {
    let part = parts.iter_mut().find(|(n, _)| n == name).unwrap();
    part.1 = change(&part.1);
}

#[test]
fn undone_back_to_the_saved_state_leaves_no_copy() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("undone");
    let kept = folder.join("recovery");
    let path = folder.join("a.docx");
    fs::write(&path, document("text")).unwrap();
    let bytes = fs::read(&path).unwrap();
    let edit = EditSession::open(&bytes).unwrap();
    let (ui, editor) = show(
        EditorController::for_file(edit, path.clone(), &bytes, false)
            .unwrap()
            .with_recovery(&kept),
    );
    key(&ui, "A");
    until(|| copies(&kept) == 1);
    // Undone, and the window closes at once: no round of copies comes first.
    held(&ui, &[Key::Control], "z");
    assert!(!ui.get_state().dirty);
    assert_eq!(copies(&kept), 0);
    ui.hide().unwrap();
    drop((ui, editor));
    assert!(recovered(&kept).is_empty());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_recovery_copy_that_cannot_be_kept_says_why() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("no-copy");
    // The place of the folder is taken by a file.
    let kept = folder.join("recovery");
    fs::write(&kept, "not a folder").unwrap();
    let path = folder.join("a.docx");
    fs::write(&path, document("text")).unwrap();
    let bytes = fs::read(&path).unwrap();
    let edit = EditSession::open(&bytes).unwrap();
    let (ui, _editor) = show(
        EditorController::for_file(edit, path.clone(), &bytes, false)
            .unwrap()
            .with_recovery(&kept),
    );
    let notice = ui.get_notice().to_string();
    assert!(
        notice.starts_with("No recovery copy can be kept"),
        "{notice}"
    );
    assert!(
        notice.contains("because the recovery folder cannot be written to"),
        "{notice}"
    );
    assert!(notice.contains(kept.to_str().unwrap()), "{notice}");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_signed_document_warns_before_the_first_edit_and_saves_without_its_signature() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("signed");
    let path = folder.join("signed.docx");
    let signature =
        "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature";
    let signed = rezip(&document("text"), |parts| {
        edit_part(parts, "_rels/.rels", |rels| {
            rels.replace(
                "</Relationships>",
                &format!(r#"<Relationship Id="rIdSig" Type="{signature}/origin" Target="_xmlsignatures/origin.sigs"/></Relationships>"#),
            )
        });
        edit_part(parts, "[Content_Types].xml", |types| {
            types.replace(
                "</Types>",
                r#"<Default Extension="sigs" ContentType="application/vnd.openxmlformats-package.digital-signature-origin"/><Override PartName="/_xmlsignatures/sig1.xml" ContentType="application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml"/></Types>"#,
            )
        });
        parts.push(("_xmlsignatures/origin.sigs".into(), String::new()));
        parts.push(("_xmlsignatures/sig1.xml".into(), "<Signature/>".into()));
    });
    fs::write(&path, &signed).unwrap();
    let (ui, editor) = open(&path, false);
    assert!(
        ui.get_notice().contains("digitally signed"),
        "{}",
        ui.get_notice()
    );
    // The first edit is not made: the user is told what it does.
    key(&ui, "A");
    assert!(!ui.get_state().dirty);
    assert!(
        ui.get_notice().contains("make it again"),
        "{}",
        ui.get_notice()
    );
    assert_eq!(editor.borrow().session().full_text(), "text");
    // Made again, it is.
    key(&ui, "A");
    assert!(ui.get_state().dirty);
    save(&ui);
    assert_eq!(ui.get_dialog(), "");
    let saved = fs::read(&path).unwrap();
    assert_eq!(text(&saved), "Atext");
    assert!(!nosos_core::is_signed(&saved));
    assert!(
        ui.get_notice().contains("signature was removed"),
        "{}",
        ui.get_notice()
    );
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn restricted_editing_opens_read_only() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("restricted");
    let path = folder.join("form.docx");
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let restricted = rezip(&document("text"), |parts| {
        let settings = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="{w}"><w:documentProtection w:edit="forms" w:enforcement="1"/></w:settings>"#
        );
        match parts.iter_mut().find(|(n, _)| n == "word/settings.xml") {
            Some(part) => part.1 = settings,
            None => parts.push(("word/settings.xml".into(), settings)),
        }
    });
    fs::write(&path, &restricted).unwrap();
    let (ui, editor) = open(&path, false);
    assert!(
        ui.get_notice().contains("Restrict editing"),
        "{}",
        ui.get_notice()
    );
    key(&ui, "A");
    assert!(!ui.get_state().dirty);
    assert_eq!(editor.borrow().session().full_text(), "text");
    assert!(ui.get_notice().contains("read-only"), "{}", ui.get_notice());
    save(&ui);
    assert!(fs::read(&path).unwrap() == restricted);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

/// The file refuses what was edited. The text is safe all the same: a copy is
/// offered, and the work stays open.
#[test]
fn a_refused_save_offers_a_copy() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("refused");
    let path = folder.join("report.docx");
    fs::write(&path, document("text")).unwrap();
    let mut doc = nosos_core::parse(&fs::read(&path).unwrap()).unwrap();
    // An end of a section that the file does not know of.
    doc.sections.push((1, Default::default()));
    let edit = EditSession::from_document(doc);
    let editor = EditorController::new(edit, Some(path.clone())).unwrap();
    let (ui, editor) = show(editor);
    act(&ui, "text", "A");
    act(&ui, "save-as", "");
    let copy = folder.join("copy.docx");
    act(&ui, "write", copy.to_str().unwrap());
    // Nothing was written yet: the question says why, and what is missing.
    assert_eq!(ui.get_dialog(), "save-copy");
    assert!(!copy.exists());
    let notice = ui.get_notice().to_string();
    assert!(notice.contains("could not be saved"), "{notice}");
    assert!(notice.contains("has all of your text"), "{notice}");
    assert!(notice.contains("styles"), "{notice}");
    // The file itself is not replaced, and the name has to be of a Word file.
    act(&ui, "write", path.to_str().unwrap());
    assert_eq!(ui.get_dialog(), "save-copy");
    assert_eq!(text(&fs::read(&path).unwrap()), "text");
    act(&ui, "write", folder.join("copy.txt").to_str().unwrap());
    assert_eq!(ui.get_dialog(), "save-copy");
    act(&ui, "write", copy.to_str().unwrap());
    assert_eq!(ui.get_dialog(), "");
    assert!(ui.get_notice().contains("The copy is saved"));
    assert_eq!(text(&fs::read(&copy).unwrap()), "Atext");
    // The changes are not in the document's own file, and that shows.
    assert!(ui.get_state().dirty);
    assert_eq!(editor.borrow().session().full_text(), "Atext");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn keyboard_save_as_odt_then_save_in_place() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("odt");
    let word = folder.join("letter.docx");
    let odt = folder.join("letter.odt");
    fs::write(&word, document("letter")).unwrap();
    let (ui, _editor) = open(&word, false);
    act(&ui, "save-as", "");
    act(&ui, "extension", "odt");
    assert!(ui.get_destination().ends_with(".odt"));
    act(&ui, "write", odt.to_str().unwrap());
    assert!(nosos_core::parse(&fs::read(&odt).unwrap())
        .unwrap()
        .odt_origin
        .is_some());
    ui.hide().unwrap();
    let (ui, _editor) = open(&odt, false);
    key(&ui, "A");
    save(&ui);
    assert!(!ui.get_state().dirty);
    assert_eq!(text(&fs::read(&odt).unwrap()), "Aletter");
    assert_eq!(text(&fs::read(&word).unwrap()), "letter");
    let converted = folder.join("converted.docx");
    held(&ui, &[Key::Control, Key::Shift], "S");
    assert_eq!(ui.get_dialog(), "save");
    act(&ui, "extension", "docx");
    assert!(ui.get_destination().ends_with(".docx"));
    act(&ui, "write", converted.to_str().unwrap());
    assert_eq!(ui.get_dialog(), "");
    let bytes = fs::read(&converted).unwrap();
    assert!(nosos_core::parse(&bytes).unwrap().origin.is_some());
    assert_eq!(text(&bytes), "Aletter");
    assert_eq!(text(&fs::read(&odt).unwrap()), "Aletter");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn encrypted_contract_retries_saves_and_removes_password() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = folder("password");
    let path = dir.join("contract.docx");
    let password = "عقد 123";
    let original = msoffice_crypto::encrypt_ooxml(&document("contract"), password).unwrap();
    fs::write(&path, &original).unwrap();
    let (ui, editor) = show(EditorController::from_file(&path, &original, false, false).unwrap());
    assert_eq!(ui.get_dialog(), "password-open");
    act(&ui, "password", "wrong");
    assert_eq!(ui.get_dialog(), "password-open");
    assert!(ui.get_notice().contains("Incorrect password"));
    assert_eq!(fs::read(&path).unwrap(), original);
    act(&ui, "password", password);
    assert_eq!(editor.borrow().session().full_text(), "contract");
    assert!(ui.get_security_status().contains("Encrypted"));
    act(&ui, "text", "X");
    save(&ui);
    let saved = fs::read(&path).unwrap();
    assert_eq!(
        text(&msoffice_crypto::decrypt_ooxml(&saved, password).unwrap()),
        "Xcontract"
    );
    held(&ui, &[Key::Alt], Key::F9);
    assert_eq!(ui.get_dialog(), "protect");
    act(&ui, "remove-password", "");
    assert!(ui.get_state().dirty);
    save(&ui);
    assert_eq!(text(&fs::read(&path).unwrap()), "Xcontract");
    ui.set_ui_rtl(true);
    act(&ui, "protect", "");
    act(&ui, "password", "");
    assert!(ui.get_notice().contains("كلمة مرور"));
    act(&ui, "password", "جديد");
    assert!(ui.get_security_status().contains("مشفّر"));
    save(&ui);
    assert_eq!(
        text(&msoffice_crypto::decrypt_ooxml(&fs::read(&path).unwrap(), "جديد").unwrap()),
        "Xcontract"
    );
    ui.hide().unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn setting_a_limit_is_a_saveable_change_and_unlock_restores_editing() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = folder("limit");
    let path = dir.join("contract.docx");
    fs::write(&path, document("text")).unwrap();
    let (ui, editor) = open(&path, false);
    for mode in ["readOnly", "comments", "trackedChanges", "forms", ""] {
        act(&ui, "protect", "");
        act(&ui, "limit", mode);
        assert_eq!(ui.get_can_comment(), mode == "comments");
        assert!(ui.get_state().dirty);
        save(&ui);
        let saved = fs::read(&path).unwrap();
        assert_eq!(
            EditSession::open(&saved)
                .unwrap()
                .document()
                .restriction()
                .unwrap_or_default(),
            mode
        );
        act(&ui, "text", "A");
        assert_eq!(
            editor.borrow().session().full_text(),
            if mode.is_empty() { "Atext" } else { "text" }
        );
    }
    ui.hide().unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn keyboard_save_as_rtf_then_save_in_place() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("rtf");
    let word = folder.join("letter.docx");
    let rtf = folder.join("letter.rtf");
    fs::write(&word, document("letter")).unwrap();
    let (ui, _editor) = open(&word, false);
    act(&ui, "save-as", "");
    act(&ui, "extension", "rtf");
    assert!(ui.get_destination().ends_with(".rtf"));
    act(&ui, "write", rtf.to_str().unwrap());
    assert!(fs::read(&rtf).unwrap().starts_with(b"{\\rtf1"));
    ui.hide().unwrap();
    let (ui, _editor) = open(&rtf, false);
    key(&ui, "A");
    save(&ui);
    assert!(!ui.get_state().dirty);
    assert_eq!(text(&fs::read(&rtf).unwrap()), "Aletter");
    assert_eq!(text(&fs::read(&word).unwrap()), "letter");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn templates_start_without_a_destination_and_ctrl_s_keeps_the_original() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("templates");
    for ext in ["dotx", "dotm"] {
        let path = folder.join(format!("form.{ext}"));
        let doc = nosos_core::parse(&document("form")).unwrap();
        let bytes = nosos_core::write::write_template(&doc, ext == "dotm").unwrap();
        fs::write(&path, &bytes).unwrap();
        let (ui, _editor) = open(&path, false);
        assert!(!ui.get_state().stored);
        key(&ui, "A");
        save(&ui);
        assert_eq!(ui.get_dialog(), "save");
        let copy = folder.join(format!("copy-{ext}.docx"));
        act(&ui, "write", copy.to_str().unwrap());
        assert_eq!(text(&fs::read(copy).unwrap()), "Aform");
        assert_eq!(fs::read(path).unwrap(), bytes);
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn keyboard_field_code_and_update() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = folder("keyboard-fields");
    let path = dir.join("letter.docx");
    fs::write(&path, document("body")).unwrap();
    let (ui, editor) = open(&path, false);
    act(&ui, "field", "");
    assert_eq!(ui.get_dialog(), "field");
    act(&ui, "field-insert", "FILENAME");
    assert!(editor
        .borrow()
        .session()
        .full_text()
        .contains("letter.docx"));
    held(&ui, &[Key::Shift], Key::F9);
    assert_eq!(ui.get_dialog(), "field-code");
    assert_eq!(ui.get_field_instruction(), "FILENAME");
    key(&ui, Key::Escape);
    key(&ui, Key::F9);
    assert_eq!(ui.get_dialog(), "");
    save(&ui);
    assert!(text(&fs::read(&path).unwrap()).contains("letter.docx"));
}

#[test]
fn protected_form_dialog_saves_an_answer_without_unlocking_the_body() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("fill-controls");
    let path = folder.join("fields.docx");
    let mut edit = EditSession::open(&document("Fixed")).unwrap();
    edit.insert_control("check", "Agree", "Confirm the terms", "")
        .unwrap();
    let bytes =
        nosos_core::set_restriction(&write_docx(edit.document()).unwrap(), "forms").unwrap();
    fs::write(&path, bytes).unwrap();
    let (ui, editor) = open(&path, false);
    held(&ui, &[Key::Alt], Key::F9);
    assert_eq!(ui.get_dialog(), "protect");
    act(&ui, "controls", "");
    assert_eq!(ui.get_control_hint(), "Confirm the terms");
    ui.set_control_checked(true);
    act(&ui, "control-save", "");
    assert!(ui.get_state().dirty);
    key(&ui, "X");
    assert!(!editor.borrow().session().full_text().contains('X'));
    save(&ui);
    let saved = EditSession::open(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.document().restriction(), Some("forms"));
    assert_eq!(saved.controls().unwrap()[0].value, "1");
    assert!(saved.full_text().starts_with("Fixed"));
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}
