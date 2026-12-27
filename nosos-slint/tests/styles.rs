// SPDX-License-Identifier: MPL-2.0
//! The list of styles: every style of the document with its look, by keyboard
//! and by screen reader, in both languages.
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use maktab_kit::{settings, shared::Choices};
use nosos_slint::{
    nosos_core::{
        edit::{DocPos, EditSession},
        write::write_docx,
        Block, Paragraph,
    },
    EditorController, EditorWindow, StyleRow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    io::{Cursor, Read, Write},
    ops::ControlFlow,
    rc::Rc,
};

type Editor = Rc<RefCell<EditorController>>;

fn show(edit: EditSession, rtl: bool) -> (EditorWindow, Editor) {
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
fn with(ui: &EditorWindow, held: &[Key], text: &str) {
    let window = ui.window();
    for held in held {
        let text = (*held).into();
        window.dispatch_event(WindowEvent::KeyPressed { text })
    }
    key(ui, text);
    for held in held {
        let text = (*held).into();
        window.dispatch_event(WindowEvent::KeyReleased { text })
    }
}
fn rows(ui: &EditorWindow) -> Vec<StyleRow> {
    ui.get_style_rows().iter().collect()
}
fn names(ui: &EditorWindow) -> Vec<String> {
    rows(ui).iter().map(|row| row.name.to_string()).collect()
}
/// The names of the visible rows of the list, as a screen reader says them.
fn told(ui: &EditorWindow) -> Vec<String> {
    let mut found = vec![];
    let inner = WindowInner::from_pub(ui.window());
    ItemRc::new_root(inner.component()).visit_descendants(|item| {
        if item.is_visible() && item.accessible_role() == AccessibleRole::ListItem {
            let name = item.accessible_string_property(AccessibleStringProperty::Label);
            found.push(name.unwrap_or_default().to_string())
        }
        ControlFlow::<()>::Continue(())
    });
    found
}
fn paragraph(editor: &Editor, block: usize) -> Paragraph {
    match &editor.borrow().session().document().blocks[block] {
        Block::Paragraph(p) => (**p).clone(),
        _ => panic!("a paragraph"),
    }
}

#[test]
fn a_style_is_found_and_chosen_by_keyboard() {
    for (rtl, normal, quote, word) in [
        (false, "Normal", "Quote", "quote"),
        (true, "عادي", "اقتباس", "اقتباس"),
    ] {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "words", None, false)
            .unwrap();
        let (ui, editor) = show(edit, rtl);
        send(&ui, "refresh", "");
        assert_eq!(ui.get_state().style_name, normal);
        with(&ui, &[Key::Control, Key::Alt, Key::Shift], "s");
        assert_eq!(ui.get_dialog(), "styles");
        let all = names(&ui);
        assert_eq!(all[0], normal, "{all:?}");
        assert!(all.len() > 12 && all.iter().any(|n| n == quote), "{all:?}");
        // Each is drawn in its own look, and the one in use is marked.
        let list = rows(&ui);
        assert!(list.iter().all(|row| row.picture.size().width > 100));
        let now: Vec<_> = list.iter().map(|row| row.now).collect();
        assert!(now[0] && now.iter().filter(|now| **now).count() == 1);
        assert_eq!(ui.get_style_chosen(), 0);
        let heard = told(&ui);
        assert!(heard.iter().any(|n| n == normal), "{heard:?}");
        // The arrows go down the list and Escape leaves the text as it is.
        key(&ui, Key::DownArrow);
        assert_eq!(ui.get_style_chosen(), 1);
        key(&ui, Key::Escape);
        assert_eq!(ui.get_dialog(), "");
        assert_eq!(ui.get_state().style_name, normal);

        send(&ui, "styles", "");
        for letter in word.chars() {
            key(&ui, letter)
        }
        assert_eq!(names(&ui)[0], quote);
        key(&ui, Key::Return);
        assert_eq!((ui.get_dialog(), ui.get_notice()), ("".into(), "".into()));
        assert_eq!(ui.get_state().style_name, quote);
        assert!(ui.get_state().italic);
        let p = paragraph(&editor, 0);
        assert!(p.runs[0].format.italic && &*p.format.align == "center");
        // The keyboard is in the text again.
        send(&ui, "document-end", "");
        key(&ui, "!");
        assert_eq!(paragraph(&editor, 0).runs[0].text, "words!");
        send(&ui, "undo", "");
        send(&ui, "undo", "");
        assert_eq!(ui.get_state().style_name, normal);
        ui.hide().unwrap();
    }
}

#[test]
fn both_languages_find_a_style_and_none_is_said() {
    let (ui, _editor) = show(EditSession::new_blank(false), false);
    send(&ui, "styles", "");
    for (query, name) in [("اقتباس", "Quote"), ("عنوان 3", "Heading 3")] {
        ui.set_style_query(query.into());
        ui.invoke_command("styles-show".into(), "".into());
        assert_eq!(names(&ui)[0], name);
    }
    ui.set_style_query("nothing has this name".into());
    ui.invoke_command("styles-show".into(), "".into());
    assert!(names(&ui).is_empty());
    assert_eq!(ui.get_style_chosen(), -1);
    key(&ui, Key::Return);
    assert_eq!(ui.get_dialog(), "styles");
    ui.hide().unwrap();
}

#[test]
fn a_character_style_is_for_selected_text_or_what_is_typed_next() {
    let (ui, editor) = show(EditSession::new_blank(false), false);
    send(&ui, "text", "one ");
    send(&ui, "style", "+Strong");
    assert_eq!(ui.get_state().style_name, "Strong");
    send(&ui, "text", "two");
    let p = paragraph(&editor, 0);
    let bold: Vec<_> = p.runs.iter().map(|r| (&*r.text, r.format.bold)).collect();
    assert_eq!(bold, [("one ", false), ("two", true)]);
    ui.invoke_select_offsets(0, 3);
    send(&ui, "style", "+Emphasis");
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    let again = EditSession::open(&bytes).unwrap();
    let Block::Paragraph(p) = &again.document().blocks[0] else {
        panic!()
    };
    let look: Vec<_> = p
        .runs
        .iter()
        .map(|r| {
            (
                &*r.text,
                r.format.bold,
                r.format.italic,
                &*r.format.char_style,
            )
        })
        .collect();
    let expected = [
        ("one", false, true, "Emphasis"),
        (" ", false, false, ""),
        ("two", true, false, "Strong"),
    ];
    assert_eq!(look, expected);
    // Cleared at the caret: all of the paragraph.
    send(&ui, "end", "");
    send(&ui, "clear-format", "");
    let p = paragraph(&editor, 0);
    assert!(p.runs.iter().all(|r| !r.format.bold && !r.format.italic));
    assert_eq!(ui.get_state().style_name, "Normal");
    ui.hide().unwrap();
}

#[test]
fn headings_have_keys_and_several_styles_no_name() {
    let (ui, editor) = show(EditSession::new_blank(false), false);
    send(&ui, "text", "one");
    with(&ui, &[Key::Control, Key::Alt], "2");
    assert_eq!(ui.get_state().heading, 2);
    assert_eq!(ui.get_state().style_name, "Heading 2");
    send(&ui, "enter", "");
    send(&ui, "text", "two");
    assert_eq!(ui.get_state().style_name, "Normal");
    assert!(!paragraph(&editor, 1).runs[0].format.bold);
    send(&ui, "all", "");
    assert_eq!(ui.get_state().style_name, "");
    send(&ui, "styles", "");
    assert_eq!(ui.get_style_chosen(), -1);
    assert!(rows(&ui).iter().all(|row| !row.now));
    key(&ui, Key::Escape);
    with(&ui, &[Key::Control, Key::Alt], "0");
    assert_eq!(ui.get_state().style_name, "Normal");
    assert_eq!(paragraph(&editor, 0).format.heading, 0);
    ui.hide().unwrap();
}

/// The caret stays in the text when the mark of its item goes.
#[test]
fn an_item_and_a_cell_take_a_style_at_the_caret() {
    let (ui, editor) = show(EditSession::new_blank(false), false);
    send(&ui, "text", "item");
    send(&ui, "decimal", "");
    send(&ui, "left", "");
    send(&ui, "style", "+Quote");
    assert_eq!(ui.get_state().list, "");
    send(&ui, "text", "X");
    let p = paragraph(&editor, 0);
    assert_eq!(p.runs.iter().map(|r| &*r.text).collect::<String>(), "iteXm");
    send(&ui, "table", "");
    send(&ui, "text", "cell");
    send(&ui, "style", "+heading 1");
    assert_eq!(ui.get_notice(), "");
    assert_eq!(ui.get_state().style_name, "Heading 1");
    send(&ui, "enter", "");
    send(&ui, "text", "under");
    assert_eq!(ui.get_state().style_name, "Normal");
    send(&ui, "style", "+nothing");
    assert_eq!(ui.get_notice(), "This style is not in the document.");
    ui.hide().unwrap();
}

/// Word hides the headings that are not in use yet. They are in the list all
/// the same, and a search finds what else a file hides.
#[test]
fn hidden_styles_are_found_and_headings_are_always_there() {
    let mut new = EditSession::new_blank(false);
    new.insert_text(DocPos::new(0, 0), "one", None, false)
        .unwrap();
    let bytes = write_docx(new.document()).unwrap();
    let mut old = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..old.len() {
        let mut file = old.by_index(i).unwrap();
        let part = file.name().unwrap().into_owned();
        let mut xml = String::new();
        file.read_to_string(&mut xml).unwrap();
        if part == "word/styles.xml" {
            let name = r#"<w:name w:val="heading 2"/>"#;
            assert!(xml.contains(name), "{xml}");
            let hides = format!("{name}<w:semiHidden/><w:unhideWhenUsed/>");
            xml = xml.replace(name, &hides).replace("</w:styles>", r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Old"><w:name w:val="Old style"/><w:semiHidden/></w:style></w:styles>"#);
        }
        out.start_file(part, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(xml.as_bytes()).unwrap()
    }
    let bytes = out.finish().unwrap().into_inner();
    let (ui, _editor) = show(EditSession::open(&bytes).unwrap(), false);
    send(&ui, "styles", "");
    let all = names(&ui);
    assert!(all.iter().any(|n| n == "Heading 2"), "{all:?}");
    assert!(!all.iter().any(|n| n == "Old style"), "{all:?}");
    for (query, name) in [("heading 2", "Heading 2"), ("old", "Old style")] {
        ui.set_style_query(query.into());
        ui.invoke_command("styles-show".into(), "".into());
        assert!(names(&ui).iter().any(|n| n == name), "{:?}", names(&ui));
    }
    ui.hide().unwrap();
}

#[test]
fn document_design_is_keyboard_accessible_and_undoable() {
    for (rtl, label) in [(false, "Style set"), (true, "مجموعة الأنماط")] {
        let mut edit = EditSession::new_blank(rtl);
        edit.insert_text(DocPos::new(0, 0), "Hello مرحبا", None, false)
            .unwrap();
        let (ui, editor) = show(edit, rtl);
        send(&ui, "styles", "");
        key(&ui, Key::Tab);
        let mut heard = false;
        let inner = WindowInner::from_pub(ui.window());
        ItemRc::new_root(inner.component()).visit_descendants(|item| {
            if item.is_visible()
                && item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .is_some_and(|value| value.as_str() == label)
            {
                heard = true;
            }
            ControlFlow::<()>::Continue(())
        });
        assert!(heard);
        ui.set_design_style(2);
        ui.set_design_colors(3);
        ui.set_design_fonts(2);
        assert!(editor.borrow().session().document().theme_colors.is_empty());
        send(&ui, "design-apply", "");
        assert_eq!(ui.get_dialog(), "");
        assert!(!editor.borrow().session().document().theme_colors.is_empty());
        send(&ui, "undo", "");
        assert!(editor.borrow().session().document().theme_colors.is_empty());
        send(&ui, "redo", "");
        assert!(!editor.borrow().session().document().theme_colors.is_empty());
    }
}

#[test]
fn painter_shortcuts_and_accessible_modes() {
    for ar in [false, true] {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "one two", None, false)
            .unwrap();
        let (ui, editor) = show(edit, ar);
        send(&ui, "all", "");
        send(&ui, "bold", "");
        with(&ui, &[Key::Control, Key::Shift], "c");
        with(&ui, &[Key::Control], " ");
        assert!(!paragraph(&editor, 0).runs[0].format.bold);
        with(&ui, &[Key::Control, Key::Shift], "v");
        assert!(paragraph(&editor, 0).runs[0].format.bold);
        send(&ui, "center", "");
        with(&ui, &[Key::Control], "q");
        let p = paragraph(&editor, 0);
        assert_ne!(&*p.format.align, "center");
        assert!(p.runs[0].format.bold);
        send(&ui, "painter", "");
        assert!(ui.get_state().painting);
        let inner = WindowInner::from_pub(ui.window());
        let name = if ar {
            "نسخ التنسيق"
        } else {
            "Format Painter"
        };
        let notice = ui.get_notice();
        assert!(
            !notice.is_empty(),
            "arming the painter must announce its state"
        );
        let mut checked = false;
        let mut live = false;
        ItemRc::new_root(inner.component()).visit_descendants(|item| {
            let label = item
                .accessible_string_property(AccessibleStringProperty::Label)
                .unwrap_or_default();
            // Dialogs can repeat the same notice without being live regions.
            if item.accessible_role() == AccessibleRole::Button && label == name {
                checked |= item
                    .accessible_string_property(AccessibleStringProperty::Checked)
                    .is_some_and(|v| v == "true");
            }
            if item.accessible_role() == AccessibleRole::Text && label == notice {
                live |= item
                    .accessible_string_property(AccessibleStringProperty::LiveRegion)
                    .is_some();
            }
            ControlFlow::<()>::Continue(())
        });
        assert!(checked, "{name} must expose its checked state");
        assert!(live, "missing live region for {notice}");
        send(&ui, "paint", "");
        assert!(!ui.get_state().painting);
        // Slint delivers two clicks followed by double-clicked.
        for cmd in ["painter", "painter", "painter-lock"] {
            send(&ui, cmd, "");
        }
        for _ in 0..2 {
            send(&ui, "clear-characters", "");
            send(&ui, "paint", "");
            assert!(paragraph(&editor, 0).runs[0].format.bold);
            assert!(ui.get_state().paint_locked);
        }
        key(&ui, Key::Escape);
        assert!(!ui.get_state().painting);
        send(&ui, "painter-lock", "");
        send(&ui, "painter", "");
        assert!(!ui.get_state().painting);
        ui.hide().unwrap();
    }
}

#[test]
fn style_sheet_keyboard_labels_and_history_in_both_languages() {
    for (rtl, label, updated) in [
        (false, "Arabic font", "Style updated."),
        (true, "الخط العربي", "تم تحديث النمط."),
    ] {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "Text نص", None, false)
            .unwrap();
        let (ui, editor) = show(edit, rtl);
        send(&ui, "styles", "");
        key(&ui, Key::F2);
        assert_eq!(ui.get_dialog(), "style-edit");
        let mut heard = false;
        let inner = WindowInner::from_pub(ui.window());
        ItemRc::new_root(inner.component()).visit_descendants(|item| {
            if item.is_visible()
                && item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .is_some_and(|v| v.as_str() == label)
            {
                heard = true;
            }
            ControlFlow::<()>::Continue(())
        });
        assert!(heard);
        key(&ui, Key::Escape);
        assert_eq!(ui.get_dialog(), "");
        send(&ui, "styles", "");
        key(&ui, Key::Insert);
        assert_eq!(ui.get_dialog(), "style-edit");
        let mut f = ui.get_style_form();
        f.name = "Example مثال".into();
        f.arabic = "Amiri".into();
        f.cs_size = "١٨".into();
        f.size = "14".into();
        ui.set_style_form(f);
        key(&ui, Key::Return);
        assert_eq!(ui.get_dialog(), "");
        let has_style = || {
            editor
                .borrow()
                .session()
                .styles()
                .list()
                .unwrap()
                .iter()
                .any(|s| {
                    s.name.as_ref() == "Example مثال"
                        && s.look.cs_size == Some(18.)
                        && s.look.size == Some(14.)
                })
        };
        assert!(has_style());
        send(&ui, "undo", "");
        assert!(!has_style());
        send(&ui, "redo", "");
        assert!(has_style());
        send(&ui, "styles", "");
        with(&ui, &[Key::Control], "u");
        assert_eq!(ui.get_dialog(), "");
        assert_eq!(ui.get_notice(), updated);
        ui.hide().unwrap();
    }
}
