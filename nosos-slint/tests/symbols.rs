// SPDX-License-Identifier: MPL-2.0
//! The window of symbols and Alt+X: a character is found by its name or code in
//! both languages, inserted by keyboard, and among the recent ones after that.
use maktab_kit::{
    settings,
    shared::{Choices, Language},
};
use nosos_slint::{
    nosos_core::{
        edit::{fonts, DocPos, DocRange, EditSession, RunFormatPatch},
        write::write_docx,
        Block, SymbolFont,
    },
    EditorController, EditorWindow, SymbolTile,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    sync::{Mutex, MutexGuard, Once},
};

/// The recent characters are the same in every window: one test at a time.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}
fn show(edit: EditSession) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    // What is kept for the user goes to a folder of the tests.
    static FOLDER: Once = Once::new();
    FOLDER.call_once(|| {
        let folder =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("symbols-{}", std::process::id()));
        for name in ["LOCALAPPDATA", "HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"] {
            std::env::set_var(name, &folder)
        }
    });
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop()
    }
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, editor)
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into());
}
fn key(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    let window = ui.window();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}
fn with_alt(ui: &EditorWindow, text: &str) {
    let alt = || SharedString::from(Key::Alt);
    let window = ui.window();
    window.dispatch_event(WindowEvent::KeyPressed { text: alt() });
    key(ui, text);
    window.dispatch_event(WindowEvent::KeyReleased { text: alt() });
}
fn text(editor: &Rc<RefCell<EditorController>>) -> String {
    editor.borrow().session().paragraph_text(0).unwrap()
}
fn tiles(ui: &EditorWindow) -> Vec<SymbolTile> {
    ui.get_symbol_tiles().iter().collect()
}

#[test]
fn a_symbol_is_found_by_its_name_and_inserted_by_keyboard() {
    let _turn = turn();
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "text", "done ");
    send(&ui, "symbols", "");
    assert_eq!(ui.get_dialog(), "symbols");
    // Letters go to the search field, and not into the document.
    for letter in "check mark".chars() {
        key(&ui, letter);
    }
    assert_eq!(ui.get_symbol_query(), "check mark");
    let first = &tiles(&ui)[0];
    assert_eq!(
        (first.code.as_str(), first.name.as_str()),
        ("2713", "Check mark")
    );
    assert!(first.picture.size().width >= 40);
    key(&ui, Key::Return);
    assert_eq!(
        (ui.get_dialog().as_str(), text(&editor).as_str()),
        ("", "done ✓")
    );
    // The keyboard is back in the text.
    key(&ui, "!");
    assert_eq!(text(&editor), "done ✓!");

    // It is the first of the recent ones. The arrows go through the list.
    send(&ui, "symbols", "");
    assert_eq!(
        (ui.get_symbol_group(), ui.get_symbol_query().as_str()),
        (0, "")
    );
    assert_eq!(tiles(&ui)[0].code, "2713");
    ui.set_symbol_group(1);
    ui.invoke_command("symbols-show".into(), "".into());
    let list = tiles(&ui);
    assert!(list.len() > 20);
    key(&ui, Key::DownArrow);
    key(&ui, Key::RightArrow);
    key(&ui, Key::DownArrow);
    assert_eq!(ui.get_symbol_chosen(), 11);
    key(&ui, " ");
    let sign = u32::from_str_radix(&list[11].code, 16).unwrap();
    let sign = char::from_u32(sign).unwrap();
    assert_eq!(text(&editor), format!("done ✓!{sign}"));
    send(&ui, "undo", "");
    assert_eq!(text(&editor), "done ✓!");

    // Nothing is inserted by leaving, and nothing found has nothing to insert.
    send(&ui, "symbols", "");
    for letter in "qqqq".chars() {
        key(&ui, letter);
    }
    assert!(tiles(&ui).is_empty());
    key(&ui, Key::Return);
    assert_eq!(ui.get_dialog(), "symbols");
    key(&ui, Key::Escape);
    assert_eq!(
        (ui.get_dialog().as_str(), text(&editor).as_str()),
        ("", "done ✓!")
    );
    ui.hide().unwrap();
}

/// Another Maktab app changes the language while the window is open: its words
/// follow at once, and the recent characters are not lost.
#[test]
fn a_change_of_language_keeps_the_recent_characters() {
    let _turn = turn();
    let language = |language| Choices {
        language: Some(language),
        ..Choices::default()
    };
    settings::start_in(None, language(Language::English));
    let (first, _first) = show(EditSession::new_blank(false));
    send(&first, "symbol-insert", "2713");
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "symbols", "");
    ui.set_symbol_group(1);
    ui.invoke_command("symbols-show".into(), "".into());
    let english = tiles(&ui);
    ui.set_symbol_chosen(3);
    settings::change(language(Language::Arabic));
    let arabic = tiles(&ui);
    assert_eq!(arabic[3].code, english[3].code);
    assert_ne!(arabic[3].name, english[3].name);
    assert_eq!(ui.get_symbol_groups().row_data(0).unwrap(), "الأخيرة");
    assert_eq!((ui.get_symbol_group(), ui.get_symbol_chosen()), (1, 3));
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(500));
    send(&ui, "symbol-insert", "2714");
    assert_eq!(text(&editor), "✔");
    let (next, _next) = show(EditSession::new_blank(false));
    send(&next, "symbols", "");
    let recent: Vec<_> = tiles(&next).into_iter().map(|tile| tile.code).collect();
    assert_eq!(recent[..2], ["2714", "2713"]);
}

#[test]
fn arabic_names_find_arabic_signs_and_the_arrows_follow_the_page() {
    let _turn = turn();
    let (ui, editor) = show(EditSession::new_blank(true));
    ui.set_ui_rtl(true);
    send(&ui, "symbols", "");
    for letter in "شدة".chars() {
        key(&ui, letter);
    }
    let first = &tiles(&ui)[0];
    assert_eq!((first.code.as_str(), first.name.as_str()), ("0651", "شدة"));
    key(&ui, Key::Escape);
    send(&ui, "symbols", "");
    ui.set_symbol_group(1);
    ui.invoke_command("symbols-show".into(), "".into());
    key(&ui, Key::DownArrow);
    key(&ui, Key::LeftArrow);
    assert_eq!(ui.get_symbol_chosen(), 1);
    key(&ui, Key::RightArrow);
    assert_eq!(ui.get_symbol_chosen(), 0);
    // From the first row up to the field.
    key(&ui, Key::UpArrow);
    key(&ui, "﴾");
    assert_eq!(ui.get_symbol_query(), "﴾");
    key(&ui, Key::Return);
    assert_eq!(text(&editor), "﴾");
    ui.hide().unwrap();
}

#[test]
fn every_group_has_its_characters_and_their_pictures() {
    let _turn = turn();
    let (ui, _editor) = show(EditSession::new_blank(false));
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        send(&ui, "symbols", "");
        let groups = ui.get_symbol_groups().row_count();
        assert_eq!(groups, 11);
        for group in 1..groups {
            ui.set_symbol_group(group as i32);
            ui.invoke_command("symbols-show".into(), "".into());
            let list = tiles(&ui);
            assert!(!list.is_empty());
            for tile in list {
                let drawn = tile.picture.size().width > 0;
                assert!(!tile.name.is_empty());
                assert!(
                    drawn != !tile.mark.is_empty(),
                    "{} {}",
                    tile.code,
                    tile.name
                );
            }
        }
        send(&ui, "cancel", "");
    }
    ui.hide().unwrap();
}

#[test]
fn alt_x_turns_a_code_into_its_character_and_back() {
    let _turn = turn();
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "text", "tick 2713");
    with_alt(&ui, "x");
    assert_eq!(text(&editor), "tick ✓");
    with_alt(&ui, "X");
    assert_eq!(text(&editor), "tick 2713");
    // The same key of an Arabic keyboard, and what a Mac writes with Option.
    with_alt(&ui, "ء");
    assert_eq!(text(&editor), "tick ✓");
    with_alt(&ui, "≈");
    assert_eq!(text(&editor), "tick 2713");
    // One step to undo.
    send(&ui, "undo", "");
    assert_eq!(text(&editor), "tick ✓");
    // The number of a list is no code.
    let (list, items) = show(EditSession::new_blank(false));
    send(&list, "text", "a");
    send(&list, "decimal", "");
    with_alt(&list, "x");
    assert!(text(&items).ends_with("0061"), "{}", text(&items));
    let before = text(&items);
    send(&list, "home", "");
    with_alt(&list, "x");
    assert_eq!(text(&items), before);
    list.hide().unwrap();
    // What is selected has to be the code or the character.
    ui.invoke_select_offsets(0, 4);
    with_alt(&ui, "x");
    assert_eq!(text(&editor), "tick ✓");
    assert!(
        ui.get_notice().contains("character code"),
        "{}",
        ui.get_notice()
    );
    ui.hide().unwrap();
}

#[test]
fn a_symbol_in_text_of_a_symbol_font_is_the_one_that_was_chosen() {
    let _turn = turn();
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "JJ00B1", None, false)
        .unwrap();
    let signs = RunFormatPatch {
        font: Some("Wingdings".into()),
        ..Default::default()
    };
    edit.apply_run_format(DocRange::new(DocPos::new(0, 0), DocPos::new(0, 6)), &signs)
        .unwrap();
    let (ui, editor) = show(edit);
    send(&ui, "end", "");
    // By its code, from the window, and in place of what is selected.
    with_alt(&ui, "x");
    send(&ui, "symbol-insert", "00A9");
    ui.invoke_select_offsets(0, 1);
    send(&ui, "symbol-insert", "00E9");
    assert_eq!(text(&editor), "éJ±©");
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    for edit in [
        editor.borrow().session(),
        &EditSession::open(&bytes).unwrap(),
    ] {
        let Block::Paragraph(p) = &edit.document().blocks[0] else {
            panic!()
        };
        for run in &p.runs {
            let signs = SymbolFont::named(fonts(&run.format)[0]).is_some();
            assert_eq!(signs, run.text == "J", "{}", run.text);
        }
    }
    ui.hide().unwrap();
}

#[test]
fn symbols_that_were_inserted_are_in_the_saved_file() {
    let _turn = turn();
    let (ui, editor) = show(EditSession::new_blank(false));
    for code in ["2713", "2011", "00AD", "00A0", "1F600", "FD3E"] {
        send(&ui, "symbol-insert", code);
    }
    let written = "✓\u{2011}\u{ad}\u{a0}😀﴾";
    assert_eq!(text(&editor), written);
    // No character is put in for a code that has none.
    for bad in ["", "D800", "zz", "0007", "110000"] {
        send(&ui, "symbol-insert", bad);
        assert_eq!(text(&editor), written, "{bad}");
    }
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    // For the check with the Open XML SDK, where CI asks.
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(Path::new(&folder).join("symbols.docx"), &bytes).unwrap();
    }
    let again = EditSession::open(&bytes).unwrap();
    assert_eq!(again.paragraph_text(0).unwrap(), written);
    ui.hide().unwrap();
}
