// SPDX-License-Identifier: MPL-2.0
//! Ctrl+S never drops another name of the file, what other programs keep on
//! it, or the version an interrupted save left. The writer itself, with edits
//! of other programs at every step, is tested in Maktab-Kit.
use maktab_kit::store::simulate_interrupted;
use nosos_core::{
    edit::{DocPos, EditSession},
    write::write_docx,
};
use nosos_slint::{EditorController, EditorWindow};
use slint::{platform::Key, platform::WindowEvent, ComponentHandle, SharedString};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

/// Not the system's temporary folder: files there are taken for copies.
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
fn text(path: &Path) -> String {
    EditSession::open(&fs::read(path).unwrap())
        .unwrap()
        .full_text()
}
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}
fn open(path: &Path, arabic: bool) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    let bytes = fs::read(path).unwrap();
    let edit = EditSession::open(&bytes).unwrap();
    let editor = EditorController::for_file(edit, path.to_owned(), &bytes, false).unwrap();
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(arabic);
    let editor = editor.attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, editor)
}
fn press(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn save(ui: &EditorWindow) {
    let control = SharedString::from(Key::Control);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    press(ui, "s");
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
}

#[test]
fn a_file_with_two_names_is_saved_as_a_copy() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("two-names");
    let (path, second) = (folder.join("a.docx"), folder.join("b.docx"));
    let original = document("text");
    fs::write(&path, &original).unwrap();
    fs::hard_link(&path, &second).unwrap();
    for arabic in [false, true] {
        let (ui, _editor) = open(&path, arabic);
        press(&ui, "A");
        save(&ui);
        // Both names still hold the old file, and nothing is left beside it.
        assert_eq!(ui.get_dialog(), "save");
        let told = if arabic {
            "روابط أخرى"
        } else {
            "other links"
        };
        assert!(ui.get_notice().contains(told), "{}", ui.get_notice());
        assert!(ui.get_state().dirty);
        assert!(fs::read(&path).unwrap() == original);
        assert!(fs::read(&second).unwrap() == original);
        assert_eq!(names(&folder), ["a.docx", "b.docx"]);
        ui.hide().unwrap();
    }
    // The copy it offers has a single name, and is saved over from then on.
    let (ui, _editor) = open(&path, false);
    press(&ui, "A");
    save(&ui);
    let copy = ui.get_destination();
    ui.invoke_dispatch("write".into(), copy.clone());
    ui.invoke_focus_editor();
    press(&ui, "B");
    save(&ui);
    assert_eq!((ui.get_dialog(), ui.get_notice()), ("".into(), "".into()));
    assert_eq!(text(Path::new(copy.as_str())), "ABtext");
    assert!(fs::read(&second).unwrap() == original);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

/// Where a file was downloaded from, for one, is kept in a stream.
#[cfg(windows)]
#[test]
fn streams_and_the_hidden_mark_stay() {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 2;
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("marks");
    let path = folder.join("a.docx");
    fs::write(&path, document("text")).unwrap();
    let stream = folder.join("a.docx:tag");
    fs::write(&stream, "tag").unwrap();
    let hid = std::process::Command::new("attrib")
        .arg("+h")
        .arg(&path)
        .status()
        .unwrap();
    assert!(hid.success());
    let (ui, _editor) = open(&path, false);
    press(&ui, "A");
    save(&ui);
    assert_eq!((ui.get_dialog(), ui.get_notice()), ("".into(), "".into()));
    assert_eq!(text(&path), "Atext");
    assert_eq!(fs::read(&stream).unwrap(), b"tag");
    assert_ne!(fs::metadata(&path).unwrap().file_attributes() & HIDDEN, 0);
    assert_eq!(names(&folder), ["a.docx"]);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn an_interrupted_save_is_told_of_once() {
    i_slint_backend_testing::init_no_event_loop();
    for (arabic, label) in [(false, "recovered"), (true, "نسخة مستردة")] {
        let folder = folder(if arabic { "cut-ar" } else { "cut-en" });
        let path = folder.join("a.docx");
        fs::write(&path, document("text")).unwrap();
        simulate_interrupted(&path, &document("text"), &document("other")).unwrap();
        let (ui, _editor) = open(&path, arabic);
        let name = format!("a ({label}).docx");
        assert!(ui.get_notice().contains(&name), "{}", ui.get_notice());
        assert_eq!(text(&folder.join(&name)), "other");
        // Telling of it changes neither the file nor the document.
        assert!(!ui.get_state().dirty);
        assert_eq!(text(&path), "text");
        ui.hide().unwrap();
        let (ui, _editor) = open(&path, arabic);
        assert_eq!(ui.get_notice(), "");
        assert_eq!(text(&folder.join(&name)), "other");
        ui.hide().unwrap();
        fs::remove_dir_all(folder).unwrap();
    }
}

#[test]
fn an_interrupted_save_waits_for_what_an_update_has_to_tell() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("cut-update");
    let path = folder.join("a.docx");
    fs::write(&path, document("text")).unwrap();
    simulate_interrupted(&path, &document("text"), &document("other")).unwrap();
    let recovered = folder.join("a (recovered).docx");
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = EditorController::reopened(&path, "", false).unwrap();
    let _editor = editor.some_not_reopened().attach(&ui);
    ui.show().unwrap();
    let notice = ui.get_notice();
    assert!(notice.contains("could not be reopened"), "{notice}");
    // The other version is still there, and is told of the next time.
    assert!(!recovered.exists());
    ui.hide().unwrap();
    let (ui, _editor) = open(&path, false);
    assert!(ui.get_notice().contains("a (recovered).docx"));
    assert_eq!(text(&recovered), "other");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}
