// SPDX-License-Identifier: MPL-2.0
//! An RTF file has no place for some of a document. Every way to save one
//! names what would go before it writes, and Cancel leaves the file alone.
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use maktab_kit::files::{self, Answer};
use nosos_core::edit::EditSession;
use nosos_slint::{Desktop, EditorController, EditorWindow, KitText};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, LogicalSize, SharedString,
};
use std::{
    cell::RefCell,
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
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
fn press(ui: &EditorWindow, key: impl Into<SharedString>) {
    let text = key.into();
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
            let told = ui.get_rtf_loss_text();
            for name in if arabic { AR } else { EN } {
                assert!(told.contains(name), "no {name} in {told}");
            }
            assert!(told.contains(".docx") && !told.contains(".docm"), "{told}");
            assert_eq!(ui.get_notice(), "");
            act(&ui, "cancel", "");
            assert_eq!(ui.get_dialog(), "");
            assert_eq!(ui.get_rtf_loss_text(), "");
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
    assert!(ui.get_rtf_loss_text().contains("table borders"));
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

#[test]
fn an_rtf_file_that_was_not_read_in_full_is_not_saved_over_in_silence() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("unread");
    let path = folder.join("theirs.rtf");
    for (body, en, ar) in [
        (r"{\header canary}", EN[0], AR[0]),
        (r"{\field{\*\fldinst PAGE }{\fldrslt 1}}", EN[1], AR[1]),
        (
            r"{\shp{\*\shpinst{\sp{\sn shapeType}{\sv 1}}}}",
            EN[5],
            AR[5],
        ),
        (r"{\object\objemb{\*\objdata 0105}}", EN[5], AR[5]),
    ] {
        for arabic in [false, true] {
            let before = rich::rtf(body).into_bytes();
            fs::write(&path, &before).unwrap();
            let (ui, _editor) = show(controller(&path), arabic);
            act(&ui, "text", "A");
            act(&ui, "save", "");
            assert_eq!(ui.get_dialog(), "rtf-loss", "{body}: {}", ui.get_notice());
            let told = ui.get_rtf_loss_text();
            assert!(told.contains(if arabic { ar } else { en }), "{told}");
            // No format brings back what was not read: the file has to stay.
            let keep = if arabic {
                "الملف الأصلي"
            } else {
                "original file"
            };
            assert!(told.contains(keep), "{told}");
            assert_eq!(fs::read(&path).unwrap(), before);
            act(&ui, "cancel", "");
            assert!(ui.get_state().dirty);
            assert_eq!(fs::read(&path).unwrap(), before);
            act(&ui, "save", "");
            act(&ui, "write", "");
            saved(&ui);
            let text = text(&path);
            assert!(text.contains("Aletter") && !text.contains("canary"));
            ui.hide().unwrap();
        }
    }
    // What Word puts into every file is no reason to ask.
    fs::write(&path, rich::rtf(rich::WORD_RTF)).unwrap();
    let (ui, _editor) = show(controller(&path), false);
    act(&ui, "text", "A");
    act(&ui, "save", "");
    saved(&ui);
    assert!(text(&path).contains("Aletter"));
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

/// What was not read belongs to the file it is in. Once the document is in
/// another, or over it, there is no more of it to lose.
#[test]
fn a_document_that_left_its_rtf_file_has_no_more_to_lose() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("left");
    let path = folder.join("theirs.rtf");
    for over in [false, true] {
        fs::write(&path, rich::rtf(r"{\header canary}")).unwrap();
        let (ui, _editor) = show(controller(&path), false);
        act(&ui, "text", "A");
        act(&ui, "track-changes", "");
        if over {
            act(&ui, "save", "");
            assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
            assert!(ui.get_rtf_loss_text().contains(EN[0]));
            act(&ui, "write", "");
        } else {
            let word = folder.join("copy.docx");
            act(&ui, "save-as", "");
            act(&ui, "extension", "docx");
            act(&ui, "write", word.to_str().unwrap());
            assert!(word.exists(), "{}", ui.get_notice());
        }
        saved(&ui);
        let copy = folder.join(format!("copy-{over}.rtf"));
        save_as(&ui, "save-as", &copy);
        saved(&ui);
        assert!(text(&copy).contains("Aletter"));
        // What is taken back does not bring it with it.
        act(&ui, "undo", "");
        assert!(ui.get_state().dirty);
        let copy = folder.join(format!("undone-{over}.rtf"));
        save_as(&ui, "save-as", &copy);
        saved(&ui);
        assert!(text(&copy).contains("letter"));
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn hidden_text_of_an_rtf_file_does_not_show_up_in_silence() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("hidden");
    let path = folder.join("theirs.rtf");
    for (arabic, name) in [(false, "hidden text"), (true, "النص المخفي")] {
        let before = rich::rtf(r"{\v secret}").into_bytes();
        fs::write(&path, &before).unwrap();
        let (ui, _editor) = show(controller(&path), arabic);
        act(&ui, "text", "A");
        act(&ui, "save", "");
        assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
        let told = ui.get_rtf_loss_text();
        assert!(told.contains(name), "{told}");
        assert_eq!(fs::read(&path).unwrap(), before);
        act(&ui, "write", "");
        saved(&ui);
        assert!(text(&path).contains("Aletter"));
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_question_names_bullets_and_header_rows() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("names");
    let word = folder.join("list.docx");
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="✓"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let body = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p><w:tbl><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>name</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    let parts = [("numbering", "numbering", "numbering", numbering)];
    fs::write(&word, rich::docx(body, &parts)).unwrap();
    for (arabic, names) in [
        (
            false,
            [
                "custom list numbering and bullets",
                "table borders, shading, merged cells, repeating header rows and right-to-left columns",
            ],
        ),
        (
            true,
            [
                "ترقيم القوائم والرموز النقطية المخصّصة",
                "حدود الجداول وتظليلها وخلاياها المدمجة وتكرار صفوف العنوان وترتيب أعمدتها من اليمين",
            ],
        ),
    ] {
        let (ui, _editor) = show(controller(&word), arabic);
        save_as(&ui, "save-as", &folder.join("list.rtf"));
        assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
        let told = ui.get_rtf_loss_text();
        for name in names {
            assert!(told.contains(name), "no {name} in {told}");
        }
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

/// The copy for a crash is a Word file, which does not say what was not read
/// from the RTF file it belongs to.
#[test]
fn work_that_comes_back_after_a_crash_asks_as_well() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("crash");
    let kept = folder.join("recovery");
    let path = folder.join("theirs.rtf");
    let before = rich::rtf(r"{\header canary}").into_bytes();
    fs::write(&path, &before).unwrap();
    let start = || show(controller(&path).with_recovery(&kept), false);
    let (ui, editor) = start();
    act(&ui, "text", "A");
    let long = Duration::from_secs(60);
    assert!(EditorController::keep_now(&editor, &ui, long));
    ui.hide().unwrap();
    drop((ui, editor));
    let (ui, _editor) = start();
    assert_eq!(ui.get_dialog(), "recover");
    act(&ui, "restore", "");
    assert_eq!(ui.get_dialog(), "");
    act(&ui, "save", "");
    assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
    assert!(ui.get_rtf_loss_text().contains(EN[0]));
    assert_eq!(fs::read(&path).unwrap(), before);
    act(&ui, "write", "");
    saved(&ui);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_question_keeps_its_words_and_follows_the_language() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("words");
    let rtf = folder.join("letter.rtf");
    fs::write(&rtf, "{\\rtf1 letter}").unwrap();
    let editor = controller(&rtf).with_recovery(&folder.join("recovery"));
    let (ui, _editor) = show(editor, false);
    act(&ui, "table", "");
    act(&ui, "save", "");
    assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
    let english = ui.get_rtf_loss_text();
    assert!(english.contains("table borders"));
    // The window is told again of everything by a timer that keeps copies, by
    // what reads aloud, and by a look that changes.
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(11));
    assert_eq!(ui.get_rtf_loss_text(), english);
    for command in ["speech-poll", "refresh", "language"] {
        ui.invoke_command(command.into(), "".into());
        assert_eq!(ui.get_dialog(), "rtf-loss", "{command}");
        assert_eq!(ui.get_rtf_loss_text(), english, "{command}");
    }
    act(&ui, "language", "");
    assert!(ui.get_ui_rtl());
    assert_eq!(ui.get_dialog(), "rtf-loss");
    assert!(ui.get_rtf_loss_text().contains("حدود الجداول"));
    act(&ui, "language", "");
    assert_eq!(ui.get_rtf_loss_text(), english);
    act(&ui, "write", "");
    saved(&ui);
    assert_eq!(ui.get_rtf_loss_text(), "");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_document_with_macros_is_better_kept_as_docm() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("macros");
    let word = folder.join("report.docm");
    fs::write(&word, rich::with_macros(rich::report())).unwrap();
    for arabic in [false, true] {
        let (ui, _editor) = show(controller(&word), arabic);
        save_as(&ui, "save-as", &folder.join("report.rtf"));
        assert_eq!(ui.get_dialog(), "rtf-loss", "{}", ui.get_notice());
        let told = ui.get_rtf_loss_text();
        let name = if arabic { "\u{200e}.docm" } else { ".docm" };
        assert!(told.contains(name) && !told.contains(".docx"), "{told}");
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

/// The last item on screen with this name and role: a dialog is over the rest.
fn shown(ui: &EditorWindow, label: &str, role: AccessibleRole) -> Option<ItemRc> {
    let mut found = None;
    let window = WindowInner::from_pub(ui.window());
    ItemRc::new_root(window.component()).visit_descendants(|item| {
        if item.accessible_role() == role
            && item.is_visible()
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
/// The left, top, right and bottom of an item in the window.
fn edges(item: &ItemRc) -> [f32; 4] {
    let place = item.geometry();
    let (from, to) = (
        item.map_to_window(place.origin),
        item.map_to_window(place.max()),
    );
    [from.x, from.y, to.x, to.y]
}
fn dialog(ui: &EditorWindow, arabic: bool) -> [ItemRc; 3] {
    let title = if arabic {
        "هل تريد الحفظ بصيغة RTF رغم ما سيُفقد؟"
    } else {
        "Save as RTF and lose some of the document?"
    };
    let names = if arabic {
        ["إلغاء", "حفظ على أي حال"]
    } else {
        ["Cancel", "Save anyway"]
    };
    [
        shown(ui, title, AccessibleRole::Groupbox).expect("no question"),
        shown(ui, names[0], AccessibleRole::Button).expect("no Cancel"),
        shown(ui, names[1], AccessibleRole::Button).expect("no Save anyway"),
    ]
}

#[test]
fn the_keyboard_stays_in_the_question() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("keys");
    let rtf = folder.join("letter.rtf");
    use Key::{Backtab, DownArrow, LeftArrow, PageDown, RightArrow, Tab, UpArrow};
    for (keys, saves) in [
        (&[Tab][..], true),
        (&[Backtab], true),
        (&[Tab, Tab], false),
        (&[Backtab, Tab], false),
        (&[Tab, Tab, Tab], true),
        (&[LeftArrow], true),
        (&[RightArrow], true),
        (&[RightArrow, LeftArrow], false),
        (&[DownArrow, PageDown, UpArrow], false),
    ] {
        for arabic in [false, true] {
            let answer = SharedString::from(if arabic { Key::Space } else { Key::Return });
            let (ui, editor, before) = edited(&rtf);
            ui.set_ui_rtl(arabic);
            act(&ui, "save", "");
            assert_eq!(ui.get_dialog(), "rtf-loss");
            for key in keys {
                press(&ui, *key);
            }
            // Nothing typed and no shortcut reaches the document.
            let words = editor.borrow().session().full_text();
            press(&ui, "x");
            let control = SharedString::from(Key::Control);
            for key in ["s", "z", "a"] {
                let window = ui.window();
                window.dispatch_event(WindowEvent::KeyPressed {
                    text: control.clone(),
                });
                press(&ui, key);
                window.dispatch_event(WindowEvent::KeyReleased {
                    text: control.clone(),
                });
            }
            press(&ui, Key::Delete);
            assert_eq!(editor.borrow().session().full_text(), words);
            assert_eq!(ui.get_dialog(), "rtf-loss");
            // Something outside gives the keyboard to the document.
            ui.invoke_focus_editor();
            press(&ui, "x");
            assert_eq!(editor.borrow().session().full_text(), words);
            for key in keys {
                press(&ui, *key);
            }
            press(&ui, answer);
            assert_eq!(ui.get_dialog(), "");
            assert_eq!(!ui.get_state().dirty, saves, "{}", ui.get_notice());
            assert_eq!(fs::read(&rtf).unwrap() != before, saves);
            // And now it is back in the page.
            press(&ui, "y");
            let after = editor.borrow().session().full_text();
            assert_eq!(after.len(), words.len() + 1);
            ui.hide().unwrap();
        }
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_title_bar_does_not_save_behind_the_question() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("title-bar");
    let rtf = folder.join("letter.rtf");
    let (ui, _editor, before) = edited(&rtf);
    let label = ui.global::<KitText>().get_save();
    let can_save = || {
        let button = shown(&ui, &label, AccessibleRole::Button).expect("no Save");
        let enabled = button.accessible_string_property(AccessibleStringProperty::Enabled);
        enabled.is_some_and(|enabled| enabled == "true")
    };
    assert!(can_save());
    act(&ui, "save", "");
    assert_eq!(ui.get_dialog(), "rtf-loss");
    assert!(!can_save());
    assert_eq!(fs::read(&rtf).unwrap(), before);
    act(&ui, "cancel", "");
    assert!(can_save());
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_buttons_are_mirrored_in_arabic() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("mirrored");
    let (ui, _editor, _) = edited(&folder.join("letter.rtf"));
    ui.window().set_size(LogicalSize::new(1360., 840.));
    act(&ui, "save", "");
    let [boxed, cancel, save] = dialog(&ui, false).map(|item| edges(&item));
    assert!(cancel[2] < save[0], "{cancel:?} {save:?}");
    let gap = boxed[2] - save[2];
    assert!((0. ..40.).contains(&gap), "{gap}");
    act(&ui, "language", "");
    let [boxed, cancel, save] = dialog(&ui, true).map(|item| edges(&item));
    assert!(save[2] < cancel[0], "{cancel:?} {save:?}");
    assert!((save[0] - boxed[0] - gap).abs() < 1., "{boxed:?} {save:?}");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_long_list_scrolls_over_the_buttons() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("long");
    let word = folder.join("report.docx");
    fs::write(&word, rich::report()).unwrap();
    for arabic in [false, true] {
        let (ui, _editor) = show(controller(&word), arabic);
        // Lower than the window can be, so that few words are enough.
        ui.window().set_size(LogicalSize::new(900., 220.));
        save_as(&ui, "save-as", &folder.join("report.rtf"));
        let [boxed, cancel, save] = dialog(&ui, arabic).map(|item| edges(&item));
        assert!(boxed[1] >= 40. && boxed[3] <= 220., "{boxed:?}");
        assert!(cancel[3] <= boxed[3] && save[3] <= boxed[3]);
        let words = || {
            let text = ui.get_rtf_loss_text();
            edges(&shown(&ui, &text, AccessibleRole::Text).expect("no words"))
        };
        // The text has the height it needs, more than there is room for.
        let start = words();
        assert!(start[3] > cancel[1], "{start:?} {cancel:?}");
        assert!(start[1] >= boxed[1]);
        press(&ui, Key::DownArrow);
        assert!(words()[1] < start[1]);
        press(&ui, Key::UpArrow);
        assert_eq!(words(), start);
        for _ in 0..40 {
            press(&ui, Key::PageDown);
        }
        // The end of it is over the buttons, which stay where they were.
        assert!(words()[3] <= cancel[1] + 1., "{:?} {cancel:?}", words());
        assert_eq!(dialog(&ui, arabic).map(|item| edges(&item))[1], cancel);
        // Another time it starts from the top.
        press(&ui, Key::Escape);
        save_as(&ui, "save-as", &folder.join("report.rtf"));
        assert_eq!(words(), start);
        for _ in 0..40 {
            press(&ui, Key::PageDown);
        }
        for _ in 0..40 {
            press(&ui, Key::PageUp);
        }
        assert_eq!(words(), start);
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}
