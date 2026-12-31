// SPDX-License-Identifier: MPL-2.0
//! What Nosos does with the parts of Word files, in its window: styles of a
//! template, content controls, and letters with fields in their headers.
use nosos_slint::{
    nosos_core::{
        edit::EditSession, organizer::file_styles, parse, scholar::ContentControl, Paragraph,
    },
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model, ModelRc, SharedString,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

#[path = "../../nosos-core/tests/support/rich.rs"]
mod rich;

type Editor = Rc<RefCell<EditorController>>;

fn show(edit: EditSession, ar: bool) -> (EditorWindow, Editor) {
    // Once for each test, which may show more than one window.
    thread_local!(static READY: () = i_slint_backend_testing::init_no_event_loop());
    READY.with(|_| ());
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(ar);
    let editor = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.show().unwrap();
    ui.set_ui_rtl(ar);
    ui.invoke_focus_editor();
    (ui, editor)
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into());
}
fn press(ui: &EditorWindow, key: impl Into<SharedString>) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn text(editor: &Editor) -> String {
    editor.borrow().session().full_text()
}
fn rows(model: ModelRc<SharedString>) -> Vec<String> {
    model.iter().map(|row| row.to_string()).collect()
}
/// An empty folder of its own.
fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("nosos-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

const OWN: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:sz w:val="22"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Own"><w:name w:val="Own"/><w:basedOn w:val="Normal"/><w:rPr><w:b/></w:rPr></w:style>"#;
const TEMPLATE: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:sz w:val="22"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Own"><w:name w:val="Own"/><w:basedOn w:val="Normal"/><w:rPr><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Base"><w:name w:val="Base"/><w:basedOn w:val="Normal"/></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Clause"><w:name w:val="Clause"/><w:basedOn w:val="Base"/><w:rPr><w:color w:val="1F4E79"/></w:rPr></w:style>"#;
const STYLED: &str =
    r#"<w:p><w:pPr><w:pStyle w:val="Own"/></w:pPr><w:r><w:t>text</w:t></w:r></w:p>"#;

fn styled() -> EditSession {
    let bytes = rich::docx(STYLED, &[("styles", "styles", "styles", OWN)]);
    EditSession::open(&bytes).unwrap()
}
fn template(folder: &Path) -> PathBuf {
    let path = folder.join("letter.dotx");
    let bytes = rich::docx("<w:p/>", &[("styles", "styles", "styles", TEMPLATE)]);
    std::fs::write(&path, bytes).unwrap();
    path
}
/// The names of the styles of a file, in its order.
fn names(bytes: &[u8]) -> Vec<String> {
    let all = file_styles(bytes).unwrap();
    all.into_iter().map(|style| style.name).collect()
}
fn own_names(editor: &Editor) -> Vec<String> {
    let all = editor.borrow().session().organized_styles().unwrap();
    all.into_iter().map(|style| style.name).collect()
}
fn organize(ui: &EditorWindow, action: &str) {
    send(ui, "organizer-action", action);
}
/// Choose a row of one of the lists.
fn choose(ui: &EditorWindow, other: bool, name: &str) {
    let list = if other {
        ui.get_other_styles()
    } else {
        ui.get_own_styles()
    };
    let start = format!("{name} · ");
    let at = rows(list).iter().position(|row| row.starts_with(&start));
    let at = at.expect(name) as i32;
    let mut form = ui.get_organizer();
    (form.own, form.other) = if other { (-1, at) } else { (at, -1) };
    ui.set_organizer(form);
    organize(ui, "select");
}
fn open_template(ui: &EditorWindow, path: &Path) {
    let mut form = ui.get_organizer();
    form.path = path.to_str().unwrap().into();
    ui.set_organizer(form);
    organize(ui, "open");
}

#[test]
fn styles_are_compared_and_copied_both_ways() {
    for (ar, same, different, only, about, copied) in [
        (
            false,
            "the same",
            "different",
            "only here",
            "Paragraph style · custom · only here",
            "Style copied.",
        ),
        (
            true,
            "متطابق",
            "مختلف",
            "هنا فقط",
            "نمط فقرة · مخصص · هنا فقط",
            "نُسخ النمط.",
        ),
    ] {
        let folder = folder(&format!("organizer-{ar}"));
        let path = template(&folder);
        let (ui, editor) = show(styled(), ar);
        send(&ui, "organizer", "");
        assert_eq!(ui.get_dialog(), "organizer", "{}", ui.get_notice());
        // Before a file is open there is nothing to compare with.
        assert_eq!(rows(ui.get_own_styles()), ["Normal", "Own"]);
        assert!(!ui.get_organizer().open);
        open_template(&ui, &path);
        assert!(ui.get_organizer().open, "{}", ui.get_notice());
        assert_eq!(
            rows(ui.get_own_styles()),
            [format!("Normal · {same}"), format!("Own · {different}")]
        );
        assert_eq!(
            rows(ui.get_other_styles()),
            [
                format!("Normal · {same}"),
                format!("Own · {different}"),
                format!("Base · {only}"),
                format!("Clause · {only}"),
            ]
        );

        // A style comes with the one that it is based on, as one step.
        choose(&ui, true, "Clause");
        assert_eq!(ui.get_style_about(), about);
        organize(&ui, "copy");
        assert_eq!(ui.get_notice(), copied);
        let own = own_names(&editor);
        assert!(own.contains(&"Clause".into()) && own.contains(&"Base".into()));
        assert!(rows(ui.get_own_styles()).contains(&format!("Clause · {same}")));
        assert_eq!(text(&editor), "text");

        // One of the same name only when it is asked for.
        choose(&ui, false, "Own");
        organize(&ui, "copy");
        assert_ne!(ui.get_notice(), copied);
        assert!(rows(ui.get_own_styles()).contains(&format!("Own · {different}")));
        choose(&ui, false, "Own");
        let mut form = ui.get_organizer();
        form.replace = true;
        ui.set_organizer(form);
        organize(&ui, "copy");
        assert_eq!(ui.get_notice(), copied);
        // This side is the file, which is changed at once.
        assert!(rows(ui.get_own_styles()).contains(&format!("Own · {same}")));
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(names(&saved), ["Normal", "Own", "Base", "Clause"]);
        assert!(EditSession::open(&saved).is_ok());

        send(&ui, "cancel", "");
        assert_eq!(ui.get_dialog(), "");
        send(&ui, "undo", "");
        assert_eq!(own_names(&editor), ["Normal", "Own"]);
        send(&ui, "redo", "");
        assert!(own_names(&editor).contains(&"Clause".into()));
        ui.hide().unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[test]
fn a_template_is_attached_and_its_styles_renamed_and_deleted() {
    for (ar, bad, built_in, renamed, deleted) in [
        (
            false,
            "This file can't be read.",
            "Word's built-in styles can't be renamed or deleted.",
            "Style renamed.",
            "Style deleted.",
        ),
        (
            true,
            "تعذّرت قراءة الملف.",
            "الأنماط المضمّنة في Word لا تُعاد تسميتها ولا تُحذف.",
            "تغيّر اسم النمط.",
            "حُذف النمط.",
        ),
    ] {
        let folder = folder(&format!("template-{ar}"));
        let path = template(&folder);
        let (ui, editor) = show(styled(), ar);
        send(&ui, "organizer", "");
        std::fs::write(folder.join("bad.docx"), "no file of Word").unwrap();
        for name in ["bad.docx", "none.dotx", "letter.txt"] {
            open_template(&ui, &folder.join(name));
            assert!(ui.get_notice().starts_with(bad), "{}", ui.get_notice());
            assert!(!ui.get_organizer().open);
        }
        open_template(&ui, &path);
        assert!(!ui.get_organizer().attached);
        organize(&ui, "attach");
        assert!(ui.get_organizer().attached, "{}", ui.get_notice());
        let attached = editor.borrow().session().attached_template();
        assert_eq!(attached.as_deref(), path.to_str());
        // It is open at once the next time.
        send(&ui, "cancel", "");
        send(&ui, "organizer", "");
        assert!(ui.get_organizer().open && ui.get_organizer().attached);
        organize(&ui, "detach");
        assert!(!ui.get_organizer().attached);
        assert_eq!(editor.borrow().session().attached_template(), None);

        let rename = |to: &str| {
            let mut form = ui.get_organizer();
            form.name = to.into();
            ui.set_organizer(form);
            organize(&ui, "rename");
        };
        choose(&ui, false, "Normal");
        rename("Mine");
        assert_eq!(ui.get_notice(), built_in);
        choose(&ui, false, "Own");
        rename("نص خاص");
        assert_eq!(ui.get_notice(), renamed);
        assert_eq!(own_names(&editor), ["Normal", "نص خاص"]);
        choose(&ui, false, "نص خاص");
        organize(&ui, "delete");
        assert_eq!(ui.get_notice(), deleted);
        assert_eq!(own_names(&editor), ["Normal"]);
        assert_eq!(text(&editor), "text");
        // The same in the other file.
        choose(&ui, true, "Clause");
        rename("Term");
        assert_eq!(ui.get_notice(), renamed);
        choose(&ui, true, "Base");
        organize(&ui, "delete");
        assert_eq!(ui.get_notice(), deleted);
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(names(&saved), ["Normal", "Own", "Term"]);
        send(&ui, "cancel", "");
        send(&ui, "undo", "");
        send(&ui, "undo", "");
        assert_eq!(own_names(&editor), ["Normal", "Own"]);
        ui.hide().unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[test]
fn another_path_closes_the_file_that_was_open() {
    for (ar, told) in [
        (false, "Open the other file first"),
        (true, "افتح الملف الآخر أولًا"),
    ] {
        let folder = folder(&format!("organizer-path-{ar}"));
        let path = template(&folder);
        let before = std::fs::read(&path).unwrap();
        let second = folder.join("second.dotx");
        std::fs::write(&second, &before).unwrap();
        let (ui, editor) = show(styled(), ar);
        ui.window().set_size(slint::PhysicalSize::new(1200, 800));
        send(&ui, "organizer", "");
        open_template(&ui, &path);
        assert!(ui.get_organizer().open, "{}", ui.get_notice());

        // The dialog is there once the window was drawn or touched.
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(605., 40.),
        });
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(10));
        // A letter typed into the path, which is before the first list.
        let shown = ui.get_organizer().path;
        for _ in 0..6 {
            press(&ui, Key::Backtab);
            press(&ui, "z");
            if ui.get_organizer().path != shown {
                break;
            }
        }
        assert_ne!(ui.get_organizer().path, shown);
        let form = ui.get_organizer();
        assert!(!form.open && !form.attached && form.other == -1);
        assert!(rows(ui.get_other_styles()).is_empty());
        // The own styles are compared with nothing any more.
        assert_eq!(rows(ui.get_own_styles()), ["Normal", "Own"]);

        // The path can also change without a letter typed there.
        for action in ["copy", "copy-all", "rename", "delete", "attach"] {
            open_template(&ui, &path);
            choose(&ui, true, "Clause");
            let mut form = ui.get_organizer();
            form.path = second.to_str().unwrap().into();
            form.name = "Term".into();
            ui.set_organizer(form);
            ui.set_notice("".into());
            organize(&ui, action);
            let notice = ui.get_notice();
            assert!(notice.starts_with(told), "{action}: {notice}");
            assert!(!ui.get_organizer().open, "{action}");
            for file in [&path, &second] {
                assert_eq!(std::fs::read(file).unwrap(), before, "{action}");
            }
            assert_eq!(own_names(&editor), ["Normal", "Own"], "{action}");
            let attached = editor.borrow().session().attached_template();
            assert_eq!(attached, None, "{action}");
        }

        // Opened again, the file of the path is the one that is changed.
        open_template(&ui, &second);
        choose(&ui, true, "Clause");
        let mut form = ui.get_organizer();
        form.name = "Term".into();
        ui.set_organizer(form);
        organize(&ui, "rename");
        let saved = std::fs::read(&second).unwrap();
        assert_eq!(names(&saved), ["Normal", "Own", "Base", "Term"]);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        ui.hide().unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }
}

fn controls(editor: &Editor) -> Vec<ContentControl> {
    let editor = editor.borrow();
    editor.session().content_controls(None).unwrap().0
}
/// Open the dialog of the content controls with one of them chosen.
fn open_control(ui: &EditorWindow, choice: i32) {
    send(ui, "content-control", "");
    assert_eq!(ui.get_dialog(), "content-control", "{}", ui.get_notice());
    let mut form = ui.get_content_form();
    form.choice = choice;
    ui.set_content_form(form);
    send(ui, "content-action", "select");
    assert_eq!(ui.get_content_form().choice, choice);
}

#[test]
fn a_content_control_is_made_filled_and_locked() {
    for (ar, new, name, prompt, locked) in [
        (
            false,
            "New control",
            "Plain text · Client",
            "Click or tap",
            "This content control is locked.",
        ),
        (
            true,
            "عنصر تحكم جديد",
            "نص عادي · Client",
            "انقر",
            "عنصر التحكم مقفل.",
        ),
    ] {
        let (ui, editor) = show(EditSession::new_blank(ar), ar);
        open_control(&ui, 0);
        assert_eq!(rows(ui.get_content_names()), [new]);
        let mut form = ui.get_content_form();
        form.kind = 1;
        form.title = " Client ".into();
        form.tag = "client".into();
        ui.set_content_form(form);
        send(&ui, "content-action", "apply");
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
        assert!(text(&editor).starts_with(prompt), "{}", text(&editor));
        assert!(controls(&editor)[0].prompt);

        open_control(&ui, 1);
        assert_eq!(rows(ui.get_content_names()), [new, name]);
        let mut form = ui.get_content_form();
        assert_eq!((form.kind, form.tag.as_str()), (1, "client"));
        assert!(form.prompt);
        form.text = "شركة A".into();
        form.prompt = false;
        ui.set_content_form(form);
        send(&ui, "content-action", "apply");
        assert_eq!(text(&editor), "شركة A", "{}", ui.get_notice());
        send(&ui, "undo", "");
        assert!(text(&editor).starts_with(prompt));
        send(&ui, "redo", "");
        assert_eq!(text(&editor), "شركة A");

        // A lock holds until it is taken off.
        open_control(&ui, 1);
        let mut form = ui.get_content_form();
        form.fixed = true;
        ui.set_content_form(form);
        send(&ui, "content-action", "apply");
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
        open_control(&ui, 1);
        let mut form = ui.get_content_form();
        assert!(form.fixed);
        form.text = "B".into();
        ui.set_content_form(form.clone());
        send(&ui, "content-action", "apply");
        assert_eq!(ui.get_dialog(), "content-control");
        assert!(ui.get_notice().starts_with(locked), "{}", ui.get_notice());
        assert_eq!(text(&editor), "شركة A");
        form.fixed = false;
        ui.set_content_form(form);
        send(&ui, "content-action", "apply");
        assert_eq!(text(&editor), "B", "{}", ui.get_notice());

        open_control(&ui, 1);
        send(&ui, "content-action", "unwrap");
        assert_eq!(text(&editor), "B", "{}", ui.get_notice());
        assert!(controls(&editor).is_empty());
        ui.hide().unwrap();
    }
}

#[test]
fn locked_text_is_not_typed_over() {
    // The lock is one of the control around the one with the text.
    const HELD: &str = r#"<w:p><w:sdt><w:sdtPr><w:alias w:val="Outer"/><w:id w:val="5"/><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent><w:sdt><w:sdtPr><w:id w:val="6"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>held</w:t></w:r></w:sdtContent></w:sdt></w:sdtContent></w:sdt></w:p>"#;
    for (ar, told) in [
        (false, "This content control is locked."),
        (true, "عنصر التحكم مقفل."),
    ] {
        let edit = EditSession::open(&rich::docx(HELD, &[])).unwrap();
        let (ui, editor) = show(edit, ar);
        for (command, value) in [
            ("text", "x"),
            ("commit", "x"),
            ("enter", ""),
            ("backspace", ""),
            ("delete", ""),
        ] {
            send(&ui, "all", "");
            ui.set_notice("".into());
            send(&ui, command, value);
            let notice = ui.get_notice();
            assert!(notice.starts_with(told), "{command}: {notice}");
            assert_eq!(text(&editor), "held", "{command}");
        }
        assert!(!ui.get_state().undo);
        ui.hide().unwrap();
        // In front of the control there is room.
        let edit = EditSession::open(&rich::docx(HELD, &[])).unwrap();
        let (ui, editor) = show(edit, ar);
        send(&ui, "text", "a");
        assert_eq!(text(&editor), "aheld", "{}", ui.get_notice());
        assert!(controls(&editor).iter().all(|c| c.text == "held"));
        ui.hide().unwrap();
    }
}

#[test]
fn a_repeating_section_gets_items_in_its_dialog() {
    for (ar, line) in [(false, "Line"), (true, "سطر")] {
        let (ui, editor) = show(EditSession::new_blank(ar), ar);
        send(&ui, "text", line);
        open_control(&ui, 0);
        let mut form = ui.get_content_form();
        form.kind = 3;
        ui.set_content_form(form);
        send(&ui, "content-action", "apply");
        assert_eq!(text(&editor), line, "{}", ui.get_notice());
        assert_eq!(controls(&editor)[0].items, 1);
        open_control(&ui, 1);
        // The dialog stays open for more of them.
        send(&ui, "content-action", "item-copy");
        assert_eq!(ui.get_dialog(), "content-control", "{}", ui.get_notice());
        let form = ui.get_content_form();
        assert_eq!((form.items, form.item), (2, 2));
        assert_eq!(text(&editor), format!("{line}\n{line}"));
        send(&ui, "content-action", "item-add");
        assert_eq!(ui.get_content_form().items, 3);
        assert_eq!(text(&editor), format!("{line}\n{line}\n"));
        send(&ui, "content-action", "item-remove");
        assert_eq!(ui.get_content_form().items, 2);
        assert_eq!(text(&editor), format!("{line}\n{line}"));
        send(&ui, "cancel", "");
        send(&ui, "undo", "");
        assert_eq!(controls(&editor)[0].items, 3);
        ui.hide().unwrap();
    }
}

#[test]
fn an_item_with_a_lock_in_it_is_not_removed_in_the_dialog() {
    for (ar, told) in [
        (false, "This content control is locked."),
        (true, "عنصر التحكم مقفل."),
    ] {
        let item = |id: usize, lock: &str, text: &str| {
            format!(
                r#"<w:sdt><w:sdtPr><w:id w:val="{id}"/><w15:repeatingSectionItem/></w:sdtPr><w:sdtContent><w:p><w:sdt><w:sdtPr><w:id w:val="{id}0"/>{lock}<w:text/></w:sdtPr><w:sdtContent><w:r><w:t>{text}</w:t></w:r></w:sdtContent></w:sdt></w:p></w:sdtContent></w:sdt>"#
            )
        };
        let body = format!(
            r#"<w:sdt xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"><w:sdtPr><w:id w:val="5"/><w15:repeatingSection/></w:sdtPr><w:sdtContent>{}{}{}</w:sdtContent></w:sdt><w:p/>"#,
            item(6, "", "one"),
            item(7, r#"<w:lock w:val="sdtLocked"/>"#, "two"),
            item(8, "", "three"),
        );
        let edit = EditSession::open(&rich::docx(&body, &[])).unwrap();
        let (ui, editor) = show(edit, ar);
        open_control(&ui, 1);
        let mut form = ui.get_content_form();
        assert_eq!(form.items, 3, "{}", ui.get_notice());
        assert_eq!(form.held.iter().collect::<Vec<_>>(), [false, true, false]);
        form.item = 2;
        ui.set_content_form(form);
        let before = text(&editor);
        send(&ui, "content-action", "item-remove");
        assert!(ui.get_notice().starts_with(told), "{}", ui.get_notice());
        assert_eq!(text(&editor), before);
        assert!(!ui.get_state().undo);
        // The one after it has no lock.
        let mut form = ui.get_content_form();
        form.item = 3;
        ui.set_content_form(form);
        send(&ui, "content-action", "item-remove");
        assert_eq!(controls(&editor)[0].items, 2, "{}", ui.get_notice());
        assert!(!text(&editor).contains("three"));
        let held = ui.get_content_form().held;
        assert_eq!(held.iter().collect::<Vec<_>>(), [false, true]);
        ui.hide().unwrap();
    }
}

const FIELD: &str = r#"<w:p><w:r><w:t xml:space="preserve">Dear </w:t></w:r><w:fldSimple w:instr=" MERGEFIELD City "><w:r><w:t>«City»</w:t></w:r></w:fldSimple></w:p>"#;
const HEADER: &str = r#"<w:p><w:r><w:t xml:space="preserve">To </w:t></w:r><w:fldSimple w:instr=" MERGEFIELD Name "><w:r><w:t>«Name»</w:t></w:r></w:fldSimple></w:p>"#;

const SETUP: &str = r#"<w:sectPr><w:headerReference w:type="default" r:id="header1"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#;

fn letter() -> EditSession {
    let bytes = rich::docx(
        &format!("{FIELD}{}", SETUP),
        &[("header1", "header", "hdr", HEADER)],
    );
    EditSession::open(&bytes).unwrap()
}
fn joined(paragraphs: &[Paragraph]) -> String {
    let runs = paragraphs.iter().flat_map(|p| &p.runs);
    runs.map(|run| run.text.as_str()).collect()
}

#[test]
fn letters_show_the_fields_of_their_headers() {
    for (ar, fields, aside, missing, done) in [
        (
            false,
            "Fields: City (text) · Name (header)",
            "— Header and footer —",
            "Name (header) ✕ not in the list",
            "Saved",
        ),
        (
            true,
            "الحقول: City (النص) · Name (الترويسة)",
            "— الترويسة والتذييل —",
            "Name (الترويسة) ✕ ليس في القائمة",
            "تم الحفظ",
        ),
    ] {
        let folder = folder(&format!("letters-{ar}"));
        let (ui, editor) = show(letter(), ar);
        let command = |action: &str| ui.invoke_command("mail-merge".into(), action.into());
        let load = |name: &str, rows: &str| {
            let path = folder.join(name);
            std::fs::write(&path, rows).unwrap();
            ui.set_merge_source(path.to_str().unwrap().into());
            command("load");
        };
        command("");
        load("people.csv", "Name,City\nAnn,Cairo\nليلى,دمشق");
        command("");
        assert_eq!(ui.get_merge_fields(), fields, "{}", ui.get_merge_status());
        let preview = ui.get_merge_preview();
        assert!(preview.contains("Dear Cairo"), "{preview}");
        assert!(preview.ends_with(&format!("{aside}\nTo Ann")), "{preview}");
        command("next");
        assert!(ui.get_merge_preview().ends_with("\nTo ليلى"));

        ui.set_merge_output(folder.join("out").to_str().unwrap().into());
        for kind in ["odt", "docx"] {
            command(kind);
            assert_eq!(ui.get_merge_status(), done);
            let bytes = std::fs::read(folder.join("out").with_extension(kind)).unwrap();
            let doc = parse(&bytes).unwrap();
            let own = joined(&doc.header);
            let all = doc.running.values().fold(own, |all, p| all + &joined(p));
            assert!(all.contains("To Ann") && all.contains("To ليلى"), "{all}");
            let words = EditSession::from_document(doc).full_text();
            assert!(words.contains("Dear Cairo") && words.contains("Dear دمشق"));
        }
        // The template is as it was.
        assert_eq!(text(&editor), "Dear «City»");
        assert!(!ui.get_state().undo);

        // A field that the list has no column for is told apart.
        load("places.csv", "City\nCairo");
        command("");
        let fields = ui.get_merge_fields();
        assert!(fields.contains(missing), "{fields}");
        assert_ne!(ui.get_merge_status(), "");
        ui.hide().unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }
}

macro_rules! guide {
    ($name:literal) => {
        [
            include_str!(concat!("../../docs/guide/en/", $name)),
            include_str!(concat!("../../docs/guide/ar/", $name)),
        ]
    };
}

#[test]
fn both_guides_tell_of_the_same_new_things() {
    let write = guide!("03-write-and-format.md");
    let find = guide!("05-find-in-the-document.md");
    let export = guide!("07-export.md");
    let keys = guide!("09-keyboard-shortcuts.md");
    let limits = guide!("10-not-supported-yet.md");
    for (pages, english, arabic) in [
        (&find, "**Search options**", "**خيارات البحث**"),
        (&find, "**Wildcards**", "**أحرف بدل**"),
        (&find, "**Regex**", "**تعبير نمطي**"),
        (&find, "**Formatting to find**", "**تنسيق ما تبحث عنه**"),
        (&find, "**Formatting to apply**", "**تنسيق البديل**"),
        (
            &find,
            "**Clear text formatting first**",
            "**إزالة تنسيق النص أولًا**",
        ),
        (&find, r"`\2, \1`", r"`\2، \1`"),
        (&write, "**Style organizer…**", "**منظّم الأنماط…**"),
        (&write, "**Attach as template**", "**إرفاق كقالب للمستند**"),
        (&write, "**Go to reference**", "**الانتقال إلى المرجع**"),
        (&write, "**Content controls…**", "**عناصر تحكم المحتوى…**"),
        (&write, "**Repeating section**", "**مقطع متكرر**"),
        (&write, "**Ignore rule**", "**تجاهل القاعدة**"),
        (&write, "Vancouver, ISO 690", "Vancouver أو ISO 690"),
        (&write, r"`\binom{n}{k}`", r"`\binom{n}{k}`"),
        (&write, "<kbd>Ctrl+Enter</kbd>", "<kbd>Ctrl+Enter</kbd>"),
        (&keys, "<kbd>Ctrl+Enter</kbd>", "<kbd>Ctrl+Enter</kbd>"),
        (&export, "headers and footers", "الترويسات والتذييلات"),
        (&export, "**ODT**", "**ODT**"),
        (&limits, "**Content controls", "**عناصر تحكم المحتوى"),
        (&limits, "**Equations", "**المعادلات"),
    ] {
        assert!(pages[0].contains(english), "{english}");
        assert!(pages[1].contains(arabic), "{arabic}");
    }
    // The two have the same sections and tables.
    for (page, pages) in [write, find, export, keys, limits].iter().enumerate() {
        for start in ["#", "|", "- "] {
            let [en, ar] = pages.map(|p| p.lines().filter(|l| l.starts_with(start)).count());
            assert_eq!(en, ar, "{start} in {page}");
        }
    }
}
