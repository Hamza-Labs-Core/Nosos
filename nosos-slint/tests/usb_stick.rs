// SPDX-License-Identifier: MPL-2.0
//! New documents, exports and Ctrl+S on a USB stick, through the window.
use nosos_core::edit::EditSession;
use nosos_slint::{EditorController, EditorWindow};
use slint::ComponentHandle;
use std::fs;
use std::path::{Path, PathBuf};

/// CI runs this again with STICK_DIR on real exFAT and FAT32 drives.
fn folder() -> PathBuf {
    let stick = std::env::var_os("STICK_DIR").map(PathBuf::from);
    let place = stick
        .clone()
        .unwrap_or_else(|| env!("CARGO_TARGET_TMPDIR").into());
    let folder = place.join(format!("usb-stick-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    if stick.is_some() {
        let one = folder.join("one");
        fs::write(&one, "one").unwrap();
        let link = fs::hard_link(&one, folder.join("two"));
        assert!(link.is_err(), "a drive with hard links proves nothing");
        fs::remove_file(one).unwrap();
    }
    folder
}

/// What is in the folder, without the files where macOS keeps its marks.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.starts_with("._"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_document_is_saved_and_exported() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder();
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    let send = |command: &str, text: &str| ui.invoke_dispatch(command.into(), text.into());
    let text = |file: &Path| {
        let bytes = fs::read(file).unwrap();
        EditSession::open(&bytes).unwrap().full_text()
    };
    send("text", "one");
    let file = folder.join("letter.docx");
    ui.set_dialog("save".into());
    send("write", file.to_str().unwrap());
    assert!(!ui.get_state().dirty, "{}", ui.get_notice());
    assert_eq!(text(&file), "one");
    for name in ["copy.html", "copy.md", "copy.txt"] {
        ui.set_dialog("export".into());
        send("write", folder.join(name).to_str().unwrap());
        let copy = fs::read_to_string(folder.join(name));
        assert!(copy.is_ok_and(|copy| copy.contains("one")), "{name}");
    }
    let all = ["copy.html", "copy.md", "copy.txt", "letter.docx"];
    assert_eq!(names(&folder), all);
    if cfg!(target_os = "macos") && std::env::var_os("STICK_DIR").is_some() {
        // Saving over a file there needs the Maktab Kit after 0.9.35. Remove
        // this with it.
        fs::remove_dir_all(folder).unwrap();
        return;
    }
    // Ctrl+S goes on in the new file.
    send("text", " two");
    assert!(ui.get_state().dirty);
    send("save", "");
    assert!(!ui.get_state().dirty, "{}", ui.get_notice());
    assert_eq!(text(&file), editor.borrow().session().full_text());
    assert_eq!(names(&folder), all);
    fs::remove_dir_all(folder).unwrap();
}
