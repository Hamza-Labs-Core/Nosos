// SPDX-License-Identifier: MPL-2.0
//! The panels of fonts and colours and the size of text: any font of the
//! computer, any size, any colour, by keyboard and in both languages.
use i_slint_core::{
    accessibility::AccessibleStringProperty, items::ItemRc, lengths::LogicalRect,
    window::WindowInner,
};
use maktab_kit::{settings, shared::Choices};
use nosos_slint::{
    nosos_core::{
        edit::{DocPos, DocRange, EditSession, RunFormatPatch},
        write::write_docx,
        Block, Format,
    },
    EditorController, EditorWindow, FontRow,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, Model, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    ops::ControlFlow,
    path::Path,
    rc::Rc,
    sync::{Mutex, MutexGuard, Once},
};

/// What was chosen last is the same in every window: one test at a time.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}
/// Three fonts for the computer to have: bundled ones with other names. The
/// last one is too large to be used.
fn computer_fonts() -> Vec<Vec<u8>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nosos-text/fonts");
    let wide = |s: &str| s.bytes().flat_map(|b| [0, b]).collect::<Vec<_>>();
    [
        ("Carlito-Regular.ttf", "Carlito", "Marlito"),
        (
            "NotoNaskhArabic.ttf",
            "Noto Naskh Arabic",
            "Nota Naskh Arabic",
        ),
        ("Carlito-BoldItalic.ttf", "Carlito", "Enormus"),
    ]
    .map(|(file, from, to)| {
        let mut data = std::fs::read(folder.join(file)).unwrap();
        for (from, to) in [
            (from.as_bytes().to_vec(), to.as_bytes().to_vec()),
            (wide(from), wide(to)),
        ] {
            for at in 0..data.len() - from.len() {
                if data[at..].starts_with(&from) {
                    data[at..at + from.len()].copy_from_slice(&to)
                }
            }
        }
        data
    })
    .into()
}
fn show(edit: EditSession, rtl: bool) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // What is kept for the user goes to a folder of the tests.
        let folder =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fonts-{}", std::process::id()));
        for name in ["LOCALAPPDATA", "HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"] {
            std::env::set_var(name, &folder)
        }
        let fonts = computer_fonts();
        let most = fonts[0].len();
        assert!(nosos_text::use_fonts_within(fonts, most, 384 << 20));
    });
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop()
    }
    settings::start_in(None, Choices::default());
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.set_ui_rtl(rtl);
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
fn with_ctrl(ui: &EditorWindow, text: &str) {
    let ctrl = || SharedString::from(Key::Control);
    let window = ui.window();
    window.dispatch_event(WindowEvent::KeyPressed { text: ctrl() });
    key(ui, text);
    window.dispatch_event(WindowEvent::KeyReleased { text: ctrl() });
}
/// Press the middle of the visible element with this name.
fn press(ui: &EditorWindow, name: &str) {
    let place = places(ui, name)[0].0;
    let position = slint::LogicalPosition::new(
        place.min_x() + place.width() / 2.,
        place.min_y() + place.height() / 2.,
    );
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        ui.window().dispatch_event(event)
    }
}
/// Where the visible elements with this name are in the window, and what they say.
fn places(ui: &EditorWindow, name: &str) -> Vec<(LogicalRect, String)> {
    let mut found = vec![];
    let inner = WindowInner::from_pub(ui.window());
    ItemRc::new_root(inner.component()).visit_descendants(|item| {
        let says = |what| item.accessible_string_property(what).unwrap_or_default();
        if item.is_visible() && says(AccessibleStringProperty::Label) == name {
            let mut place = item.geometry();
            place.origin = item.map_to_window(place.origin);
            found.push((place, says(AccessibleStringProperty::Value).to_string()))
        }
        ControlFlow::<()>::Continue(())
    });
    found
}
fn rows(ui: &EditorWindow) -> Vec<FontRow> {
    ui.get_font_rows().iter().collect()
}
fn names(ui: &EditorWindow) -> Vec<String> {
    rows(ui).iter().map(|row| row.name.to_string()).collect()
}
fn formats(editor: &Rc<RefCell<EditorController>>) -> Vec<Format> {
    let editor = editor.borrow();
    match &editor.session().document().blocks[0] {
        Block::Paragraph(p) => p.runs.iter().map(|run| run.format.clone()).collect(),
        _ => panic!("a paragraph"),
    }
}

#[test]
fn a_font_of_the_computer_is_found_and_chosen_by_keyboard() {
    let _turn = turn();
    let (ui, editor) = show(EditSession::new_blank(false), false);
    send(&ui, "text", "words");
    with_ctrl(&ui, "a");
    with_ctrl(&ui, "d");
    assert_eq!(ui.get_dialog(), "fonts");
    let all = names(&ui);
    for name in [
        "Carlito",
        "Marlito",
        "Nota Naskh Arabic",
        "Noto Naskh Arabic",
    ] {
        assert!(all.iter().any(|n| n == name), "{name} in {all:?}");
    }
    // Letters go to the search. The name is drawn in the font.
    for letter in "marl".chars() {
        key(&ui, letter);
    }
    assert_eq!(names(&ui), ["Marlito"]);
    let row = &rows(&ui)[0];
    assert!(row.picture.size().width > 20 && row.sample.size().width == 0);
    assert!(!row.missing && !row.recent);
    key(&ui, Key::Return);
    assert_eq!(ui.get_dialog(), "");
    let state = ui.get_state();
    assert_eq!(
        (state.font.as_str(), state.font_shown.as_str()),
        ("Marlito", "")
    );
    assert_eq!(&*formats(&editor)[0].font, "Marlito");
    assert_eq!(&*formats(&editor)[0].cs_font, "Marlito");

    // It is on top now, and again among the others.
    send(&ui, "fonts", "");
    // The panel is alone, and shows the size of the text.
    assert!(places(&ui, "Cancel").is_empty());
    let size = places(&ui, "Size in points");
    assert_eq!(size.len(), 1);
    assert_eq!(size[0].1, ui.get_state().size.to_string());
    let list = rows(&ui);
    assert!(list[0].recent && list[0].name == "Marlito");
    assert_eq!(names(&ui).iter().filter(|n| *n == "Marlito").count(), 2);
    assert_eq!(list[ui.get_font_chosen() as usize].name, "Marlito");
    key(&ui, Key::Escape);
    assert_eq!(ui.get_dialog(), "");

    // Arabic text alone: only fonts with Arabic letters.
    send(&ui, "fonts", "");
    ui.set_font_script(2);
    ui.invoke_command("fonts-show".into(), "".into());
    let arabic = rows(&ui);
    assert!(arabic.iter().all(|row| row.name != "Marlito"));
    let nota = arabic.iter().find(|row| row.name == "Nota Naskh Arabic");
    assert!(nota.unwrap().sample.size().width > 5);
    send(&ui, "font-pick", "nota naskh arabic");
    let format = &formats(&editor)[0];
    assert_eq!(
        (&*format.font, &*format.cs_font),
        ("Marlito", "Nota Naskh Arabic")
    );
    ui.hide().unwrap();
}

/// A font this computer does not have is named, and the file keeps its name.
#[test]
fn a_missing_font_is_named_and_kept() {
    let _turn = turn();
    for rtl in [false, true] {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "words", None, false)
            .unwrap();
        let patch = RunFormatPatch {
            font: Some("Nowhere Sans".into()),
            cs_font: Some("Nowhere Sans".into()),
            ..Default::default()
        };
        let all = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 5));
        edit.apply_run_format(all, &patch).unwrap();
        let (ui, editor) = show(edit, rtl);
        let state = ui.get_state();
        assert_eq!(state.font, "Nowhere Sans");
        assert!(!state.font_shown.is_empty());
        send(&ui, "fonts", "");
        let missing = ui.get_font_missing();
        assert!(missing.contains("Nowhere Sans"), "{missing}");
        assert_eq!(missing.contains("ليس"), rtl, "{missing}");
        // Any name can be given to text that goes to another computer.
        ui.set_font_query("Elsewhere Serif".into());
        ui.invoke_command("fonts-show".into(), "".into());
        assert!(rows(&ui)[0].missing);
        key(&ui, Key::Escape);
        let bytes = write_docx(editor.borrow().session().document()).unwrap();
        let again = EditSession::open(&bytes).unwrap();
        let named = again.document().fonts();
        assert_eq!(
            named.iter().map(|n| &**n).collect::<Vec<_>>(),
            ["Nowhere Sans"]
        );

        // Without such a font the panel is shorter, by the lines that told it.
        let label = if rtl {
            "الحجم بالنقاط"
        } else {
            "Size in points"
        };
        let size_at = |ui: &EditorWindow| places(ui, label)[0].0.min_y();
        with_ctrl(&ui, "a");
        send(&ui, "fonts", "");
        let told = size_at(&ui);
        send(&ui, "font-pick", "Carlito");
        send(&ui, "fonts", "");
        assert_eq!(ui.get_font_missing(), "");
        assert!(size_at(&ui) < told - 40., "{told} {}", size_at(&ui));
        ui.hide().unwrap();
    }
}

/// Enter in the panel takes no font that nobody chose: not after a size, and
/// not for text of a font that is not here or of several fonts.
#[test]
fn enter_keeps_the_font_and_shows_the_size_that_was_taken() {
    let _turn = turn();
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "words كلمات", None, false)
        .unwrap();
    let font = |name: &str| RunFormatPatch {
        font: Some(name.into()),
        cs_font: Some(name.into()),
        ..Default::default()
    };
    let part = |to| DocRange::new(DocPos::new(0, 0), DocPos::new(0, to));
    let whole = "words كلمات".len();
    edit.apply_run_format(part(whole), &font("Nowhere Sans"))
        .unwrap();
    let mut mixed = edit.clone();
    mixed.apply_run_format(part(5), &font("Carlito")).unwrap();
    for (edit, several) in [(edit, false), (mixed, true)] {
        let (ui, editor) = show(edit, false);
        let fonts = || {
            let formats = formats(&editor);
            let named = formats.iter().map(|f| (f.font.clone(), f.cs_font.clone()));
            named.collect::<Vec<_>>()
        };
        let before = fonts();
        with_ctrl(&ui, "a");
        assert_eq!(ui.get_state().font_mixed, several);
        send(&ui, "fonts", "");
        assert_eq!(ui.get_font_chosen(), -1);
        assert_eq!(ui.get_font_current().is_empty(), several);
        key(&ui, Key::Return);
        assert_eq!(fonts(), before);

        press(&ui, "Size in points");
        with_ctrl(&ui, "a");
        for digit in "13.3".chars() {
            key(&ui, digit);
        }
        key(&ui, Key::Return);
        assert_eq!(ui.get_dialog(), "fonts");
        assert!(formats(&editor).iter().all(|f| f.size == Some(13.5)));
        assert_eq!(places(&ui, "Size in points")[0].1, "13.5");
        key(&ui, Key::Return);
        assert_eq!(fonts(), before);
        assert_eq!(places(&ui, "Size in points")[0].1, "13.5");

        // The arrows choose one, and Enter takes that.
        send(&ui, "cancel", "");
        send(&ui, "fonts", "");
        key(&ui, Key::DownArrow);
        assert_eq!(ui.get_font_chosen(), 0);
        ui.hide().unwrap();
    }
}

/// A font that is too large to be used is told from one that is not here, and
/// the file keeps its name too.
#[test]
fn a_font_that_is_too_large_is_named_and_kept() {
    let _turn = turn();
    for rtl in [false, true] {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "words", None, false)
            .unwrap();
        let patch = RunFormatPatch {
            font: Some("Enormus".into()),
            ..Default::default()
        };
        let all = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 5));
        edit.apply_run_format(all, &patch).unwrap();
        let (ui, editor) = show(edit, rtl);
        let state = ui.get_state();
        assert_eq!((&*state.font, &*state.font_shown), ("Enormus", "Carlito"));
        assert!(state.font_large);
        send(&ui, "fonts", "");
        let told = ui.get_font_missing();
        let why = if rtl {
            "أكبر من أن يُستخدم هنا: Enormus."
        } else {
            "Too large to use here: Enormus."
        };
        assert!(told.starts_with(why), "{told}");
        ui.set_font_query("enormus".into());
        ui.invoke_command("fonts-show".into(), "".into());
        assert!(rows(&ui)[0].large);
        key(&ui, Key::Escape);
        let bytes = write_docx(editor.borrow().session().document()).unwrap();
        let again = EditSession::open(&bytes).unwrap();
        let named = again.document().fonts();
        assert!(named.iter().any(|name| &**name == "Enormus"));
        ui.hide().unwrap();
    }
}

/// What is said to be the font of missing text is the one its letters are in.
#[test]
fn the_font_shown_goes_by_the_letters() {
    let _turn = turn();
    for (text, shown) in [("words", "Carlito"), ("كلمات", "Noto Naskh Arabic")] {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), text, None, false)
            .unwrap();
        let patch = RunFormatPatch {
            font: Some("Amiri".into()),
            cs_font: Some("Amiri".into()),
            ..Default::default()
        };
        let all = DocRange::new(DocPos::new(0, 0), DocPos::new(0, text.len()));
        edit.apply_run_format(all, &patch).unwrap();
        let (ui, _editor) = show(edit, false);
        assert_eq!(ui.get_state().font, "Amiri");
        assert_eq!(ui.get_state().font_shown, shown);
        ui.hide().unwrap();
    }
}

/// Enter in the panel of colours leaves automatic text and text of several
/// colours as they are.
#[test]
fn enter_keeps_the_colour() {
    let _turn = turn();
    let sample = include_bytes!("../../docs/Loom Yard.docx");
    let theme = EditSession::open(sample).unwrap();
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "words", None, false)
        .unwrap();
    let mut document = edit.document().clone();
    document.theme_colors = theme.document().theme_colors.clone();
    let mut edit = EditSession::from_document(document);
    let (ui, editor) = show(edit.clone(), false);
    with_ctrl(&ui, "a");
    send(&ui, "colors", "");
    assert!(ui.get_ink_theme_rows() > 0);
    assert_eq!(ui.get_ink_chosen(), -1);
    key(&ui, Key::Return);
    assert_eq!(ui.get_dialog(), "");
    assert!(formats(&editor).iter().all(|f| f.color.is_none()));
    ui.hide().unwrap();

    let red = RunFormatPatch {
        color: Some(Some([0xc0, 0, 0])),
        ..Default::default()
    };
    let start = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 2));
    edit.apply_run_format(start, &red).unwrap();
    let (ui, editor) = show(edit, false);
    with_ctrl(&ui, "a");
    send(&ui, "colors", "");
    assert_eq!(ui.get_ink_chosen(), -2);
    key(&ui, Key::Return);
    let colors: Vec<_> = formats(&editor).iter().map(|f| f.color).collect();
    assert_eq!(colors, [Some([0xc0, 0, 0]), None]);
    ui.hide().unwrap();
}

#[test]
fn any_size_is_typed_and_the_keys_change_it_by_a_point() {
    let _turn = turn();
    let (ui, editor) = show(EditSession::new_blank(false), false);
    send(&ui, "text", "words");
    with_ctrl(&ui, "a");
    for (typed, size) in [("13,5", 13.5), ("1638", 1638.), ("1", 1.), ("٣٠", 30.)] {
        send(&ui, "size", typed);
        assert_eq!(ui.get_state().size, size, "{typed}: {}", ui.get_notice());
    }
    for typed in ["1639", "0", "large", ""] {
        send(&ui, "size", typed);
        assert_eq!(ui.get_state().size, 30., "{typed}");
        assert!(ui.get_notice().contains("1638"), "{}", ui.get_notice());
    }
    with_ctrl(&ui, "]");
    assert_eq!(ui.get_state().size, 31.);
    with_ctrl(&ui, "[");
    with_ctrl(&ui, "[");
    assert_eq!(ui.get_state().size, 29.);
    // The same keys of an Arabic keyboard.
    with_ctrl(&ui, "د");
    assert_eq!(ui.get_state().size, 30.);
    with_ctrl(&ui, "ج");
    assert_eq!(ui.get_state().size, 29.);

    // In the panel, for Arabic text alone. It stays open for the font.
    send(&ui, "fonts", "");
    ui.set_font_script(2);
    send(&ui, "font-size", "40");
    assert_eq!(ui.get_dialog(), "fonts");
    assert_eq!(ui.get_font_size(), "40");
    let format = &formats(&editor)[0];
    assert_eq!((format.size, format.cs_size), (Some(29.), Some(40.)));
    key(&ui, Key::Escape);

    // Pieces of two sizes have none in the box.
    send(&ui, "all", "");
    assert!(!ui.get_state().size_mixed);
    let half = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 2));
    let patch = RunFormatPatch {
        size: Some(8.),
        font: Some("Marlito".into()),
        ..Default::default()
    };
    let mut edit = editor.borrow().session().clone();
    edit.apply_run_format(half, &patch).unwrap();
    let (other, _other) = show(edit, false);
    with_ctrl(&other, "a");
    let state = other.get_state();
    assert!(state.size_mixed && state.font_mixed);
    ui.hide().unwrap();
    other.hide().unwrap();
}

#[test]
fn any_colour_is_typed_and_is_among_the_last_ones_after_that() {
    let _turn = turn();
    let (ui, editor) = show(EditSession::new_blank(false), false);
    send(&ui, "text", "words");
    with_ctrl(&ui, "a");
    send(&ui, "colors", "");
    assert_eq!(ui.get_dialog(), "colors");
    let before = ui.get_ink_tiles().row_count();
    assert_eq!(before % 10, 0);
    send(&ui, "ink", "nothing");
    assert_eq!(ui.get_dialog(), "colors");
    assert!(ui.get_notice().contains("#2F5496"), "{}", ui.get_notice());
    send(&ui, "ink", "#1A2B3C");
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(formats(&editor)[0].color, Some([0x1a, 0x2b, 0x3c]));
    assert_eq!(
        ui.get_ink_now(),
        slint::Color::from_rgb_u8(0x1a, 0x2b, 0x3c)
    );

    send(&ui, "colors", "");
    let tiles: Vec<_> = ui.get_ink_tiles().iter().collect();
    assert_eq!(tiles.len(), before + 1);
    // Everything is inside the panel: the colours, and under them the mixer.
    let [panel, last, mixer, hue] =
        ["Text color", "#1A2B3C", "Depth and brightness", "Hue"].map(|name| {
            let mut all = places(&ui, name);
            // The button that opened it has the same name.
            all.sort_by(|a, b| b.0.size.height.total_cmp(&a.0.size.height));
            all.first().unwrap_or_else(|| panic!("no {name}")).0
        });
    assert!(last.min_y() > panel.min_y() && last.max_y() <= mixer.min_y());
    assert!(mixer.max_y() < hue.min_y() && hue.max_y() < panel.max_y());
    assert!(tiles[before].now && tiles[before].name == "#1A2B3C");
    assert_eq!(ui.get_ink_chosen() as usize, before);
    // The keyboard starts there, and goes to the one above it.
    key(&ui, Key::UpArrow);
    key(&ui, Key::Return);
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(formats(&editor)[0].color, Some([0xc0, 0, 0]));
    send(&ui, "colors", "");
    send(&ui, "ink-auto", "");
    assert_eq!(formats(&editor)[0].color, None);

    // The names are in the language of the window.
    let (ui, _editor) = show(EditSession::new_blank(true), true);
    send(&ui, "colors", "");
    let tiles = ui.get_ink_tiles();
    assert!(tiles.iter().any(|tile| tile.name == "أحمر"));
    ui.hide().unwrap();
}
