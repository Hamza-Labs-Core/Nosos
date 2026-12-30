// SPDX-License-Identifier: MPL-2.0
//! An RTF file has no place for some of a document. Every way to save one
//! names what would go before it writes, and Cancel leaves the file alone.
use maktab_kit::files::{self, Answer};
use nosos_core::edit::EditSession;
use nosos_slint::{Desktop, EditorController, EditorWindow};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

#[path = "../../nosos-core/tests/support/rich.rs"]
mod rich;

type Editor = Rc<RefCell<EditorController>>;

/// Not the system's temporary folder: files there can be copies that do not
/// last.
fn folder(name: &str) -> PathBuf {
    let path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rtf-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}
fn show(editor: EditorController, arabic: bool) -> (EditorWindow, Editor) {
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(arabic);
    let editor = editor.attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, editor)
}
fn controller(path: &Path) -> EditorController {
    EditorController::from_file(path, &fs::read(path).unwrap(), false, false).unwrap()
}
fn act(ui: &EditorWindow, name: &str, value: &str) {
    ui.invoke_dispatch(name.into(), value.into())
}
fn press(ui: &EditorWindow, key: Key) {
    let text = SharedString::from(key);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn save_as(ui: &EditorWindow, command: &str, path: &Path) {
    act(ui, command, "");
    act(ui, "extension", "rtf");
    act(ui, "write", path.to_str().unwrap());
}
fn text(path: &Path) -> String {
    let bytes = fs::read(path).unwrap();
    assert!(bytes.starts_with(b"{\\rtf1"));
    EditSession::open(&bytes).unwrap().full_text()
}
fn saved(ui: &EditorWindow) {
    assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
    assert!(!ui.get_state().dirty, "{}", ui.get_notice());
}

const EN: [&str; 7] = [
    "headers and footers",
    "page numbers",
    "footnotes and endnotes",
    "comments",
    "tracked changes",
    "drawings",
    "equations",
];
const AR: [&str; 7] = [
    "الترويسات والتذييلات",
    "أرقام الصفحات",
    "الحواشي السفلية والختامية",
    "التعليقات",
    "التغييرات المتعقّبة",
    "الرسوم",
    "المعادلات",
];

#[test]
fn a_typed_name_is_not_written_before_the_answer() {
    i_slint_backend_testing::init_no_event_loop();
    for arabic in [false, true] {
        for command in ["save-as", "export"] {
            let folder = folder(&format!("typed-{command}-{arabic}"));
            let word = folder.join("report.docx");
            let bytes = rich::report();
            fs::write(&word, &bytes).unwrap();
            let (ui, _editor) = show(controller(&word), arabic);
            let rtf = folder.join("report.rtf");
            save_as(&ui, command, &rtf);
            assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
            assert!(!rtf.exists());
            let notice = ui.get_notice();
            for name in if arabic { AR } else { EN } {
                assert!(notice.contains(name), "no {name} in {notice}");
            }
            act(&ui, "cancel", "");
            assert_eq!(ui.get_dialog(), "");
            assert!(!rtf.exists());
            // Cancel said no to that save alone: the next one asks again.
            save_as(&ui, command, &rtf);
            assert_eq!(ui.get_dialog(), "rtf-loss");
            assert!(!rtf.exists());
            act(&ui, "write", "");
            saved(&ui);
            assert!(text(&rtf).contains("letter"));
            assert_eq!(ui.get_state().name, "report.rtf");
            assert_eq!(fs::read(&word).unwrap(), bytes);
            ui.hide().unwrap();
            fs::remove_dir_all(folder).unwrap();
        }
    }
}

#[test]
fn a_typed_name_of_a_file_that_is_there_never_replaces_it() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("typed-there");
    let word = folder.join("report.docx");
    fs::write(&word, rich::report()).unwrap();
    let rtf = folder.join("report.rtf");
    fs::write(&rtf, "theirs").unwrap();
    let (ui, _editor) = show(controller(&word), false);
    save_as(&ui, "save-as", &rtf);
    act(&ui, "write", "");
    // Back in the box where another name can be typed.
    assert_eq!(ui.get_dialog(), "save");
    assert!(ui.get_notice().contains("already exists"));
    assert_eq!(fs::read(&rtf).unwrap(), b"theirs");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_file_chosen_to_be_replaced_stays_until_the_answer() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("chosen");
    let word = folder.join("report.docx");
    fs::write(&word, rich::report()).unwrap();
    let rtf = folder.join("old.rtf");
    fs::write(&rtf, "{\\rtf1 before}").unwrap();
    for command in ["save-as", "export"] {
        let editor = controller(&word).with_desktop(Desktop {
            pick: true,
            ..Desktop::default()
        });
        let (ui, _editor) = show(editor, false);
        let chosen = rtf.clone();
        files::stand_in_save(move |_| Answer::Files(vec![chosen.clone()]));
        let before = fs::read(&rtf).unwrap();
        act(&ui, command, "");
        assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
        assert_eq!(fs::read(&rtf).unwrap(), before);
        act(&ui, "cancel", "");
        assert_eq!(fs::read(&rtf).unwrap(), before);
        // What another program wrote while the question was open stays too.
        act(&ui, command, "");
        fs::write(&rtf, "theirs").unwrap();
        act(&ui, "write", "");
        assert_eq!(ui.get_dialog(), "");
        assert!(!ui.get_notice().is_empty());
        assert_eq!(fs::read(&rtf).unwrap(), b"theirs");
        act(&ui, command, "");
        assert_eq!(ui.get_dialog(), "rtf-loss");
        act(&ui, "write", "");
        saved(&ui);
        assert!(text(&rtf).contains("letter"));
        // A name that is new is asked about in the same way.
        let new = folder.join(format!("new-{command}.rtf"));
        let chosen = new.clone();
        files::stand_in_save(move |_| Answer::Files(vec![chosen.clone()]));
        act(&ui, command, "");
        assert_eq!(ui.get_dialog(), "rtf-loss");
        assert!(!new.exists());
        act(&ui, "write", "");
        saved(&ui);
        assert!(text(&new).contains("letter"));
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

/// A window on an RTF file, with a table that has lines put into it.
fn edited(path: &Path) -> (EditorWindow, Editor, Vec<u8>) {
    let before = b"{\\rtf1 letter}".to_vec();
    fs::write(path, &before).unwrap();
    let (ui, editor) = show(controller(path), false);
    act(&ui, "table", "");
    act(&ui, "text", "cell");
    assert!(ui.get_state().dirty, "{}", ui.get_notice());
    (ui, editor, before)
}

#[test]
fn save_over_an_rtf_file_asks_before_it_loses_what_was_added() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("in-place");
    let rtf = folder.join("letter.rtf");
    let (ui, _editor, before) = edited(&rtf);
    act(&ui, "save", "");
    assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
    assert!(ui.get_notice().contains("table borders"));
    // The keyboard starts on Cancel, and Escape is Cancel too.
    for key in [Key::Return, Key::Escape] {
        press(&ui, key);
        assert_eq!(ui.get_dialog(), "");
        assert!(ui.get_state().dirty);
        assert_eq!(fs::read(&rtf).unwrap(), before);
        act(&ui, "save", "");
        assert_eq!(ui.get_dialog(), "rtf-loss");
    }
    act(&ui, "write", "");
    saved(&ui);
    assert!(text(&rtf).contains("cell"));
    // The answer holds for this file until there is something else to lose.
    act(&ui, "text", "more");
    act(&ui, "save", "");
    saved(&ui);
    assert!(text(&rtf).contains("cellmore"));
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn save_and_close_waits_for_the_answer() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("close");
    let rtf = folder.join("letter.rtf");
    let (ui, _editor, before) = edited(&rtf);
    act(&ui, "save-close", "");
    assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
    act(&ui, "cancel", "");
    assert!(ui.window().is_visible() && ui.get_state().dirty);
    assert_eq!(fs::read(&rtf).unwrap(), before);
    act(&ui, "save-close", "");
    assert_eq!(fs::read(&rtf).unwrap(), before);
    act(&ui, "write", "");
    assert!(!ui.window().is_visible());
    assert!(text(&rtf).contains("cell"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_simple_document_is_saved_without_a_question() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("simple");
    let word = folder.join("letter.docx");
    fs::write(&word, rich::docx(rich::SIMPLE, &[])).unwrap();
    for arabic in [false, true] {
        let (ui, _editor) = show(controller(&word), arabic);
        let rtf = folder.join(format!("letter-{arabic}.rtf"));
        save_as(&ui, "save-as", &rtf);
        saved(&ui);
        assert_eq!(ui.get_notice(), "");
        let read = text(&rtf);
        assert!(read.contains("letter") && read.contains("رسالة قصيرة") && read.contains("two"));
        act(&ui, "text", "A");
        act(&ui, "save", "");
        saved(&ui);
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}
