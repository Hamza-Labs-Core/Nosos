// SPDX-License-Identifier: MPL-2.0
//! The dialog for the space around the lines of paragraphs, and what a file
//! gets from it.
use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use maktab_kit::{
    settings,
    shared::{Choices, Language},
};
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Document, Format},
    EditorController, EditorWindow, ParagraphForm,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    io::{Cursor, Read, Write},
    ops::ControlFlow,
    rc::Rc,
};

fn show(edit: EditSession, rtl: bool) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop()
    }
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(rtl);
    let controller = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, controller)
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into())
}
fn press(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
fn with_ctrl(ui: &EditorWindow, text: &str) {
    let ctrl: SharedString = Key::Control.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    press(ui, text);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: ctrl });
}
/// Open the dialog, change the form, and apply it.
fn set(ui: &EditorWindow, change: impl FnOnce(&mut ParagraphForm)) {
    send(ui, "paragraph", "");
    assert_eq!(ui.get_dialog(), "paragraph", "{}", ui.get_notice());
    let mut form = ui.get_paragraph_form();
    change(&mut form);
    ui.set_paragraph_form(form);
    send(ui, "paragraph-save", "");
}
/// Take one of the choices, as a screen reader does.
fn choose(ui: &EditorWindow, label: &str) {
    let root = ItemRc::new_root(WindowInner::from_pub(ui.window()).component());
    let choice = root.visit_descendants(|item| {
        let name = item.accessible_string_property(AccessibleStringProperty::Label);
        let named = name.is_some_and(|name| name == label);
        if named && item.accessible_role() == AccessibleRole::RadioButton && item.is_visible() {
            ControlFlow::Break(item.clone())
        } else {
            ControlFlow::Continue(())
        }
    });
    let choice = choice.expect(label);
    choice.accessible_action(&AccessibilityAction::Default);
}
fn package(styles: &str, body: &str) -> Vec<u8> {
    const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, xml) in [
        ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#.to_owned()),
        ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned()),
        ("word/_rels/document.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#.to_owned()),
        ("word/styles.xml", format!("<w:styles {NS}>{styles}</w:styles>")),
        ("word/document.xml", format!("<w:document {NS}><w:body>{body}</w:body></w:document>")),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap()
    }
    zip.finish().unwrap().into_inner()
}
/// The file as it is saved. CI checks the ones it keeps with the Open XML SDK.
fn saved(editor: &Rc<RefCell<EditorController>>, name: &str) -> (Document, String) {
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::path::Path::new(&folder).join(format!("paragraphs-{name}.docx"));
        std::fs::write(file, &bytes).unwrap();
    }
    let mut xml = String::new();
    zip::ZipArchive::new(Cursor::new(&bytes))
        .unwrap()
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let doc = EditSession::open(&bytes).unwrap().document().clone();
    (doc, xml)
}
fn formats(doc: &Document) -> Vec<&Format> {
    let paragraphs = doc.blocks.iter().filter_map(|b| match b {
        Block::Paragraph(p) => Some(&p.format),
        _ => None,
    });
    paragraphs.collect()
}

#[test]
fn a_paragraph_takes_its_spacing_from_the_dialog() {
    for rtl in [false, true] {
        let (ui, editor) = show(EditSession::new_blank(rtl), rtl);
        send(&ui, "text", "one");
        send(&ui, "paragraph", "");
        let form = ui.get_paragraph_form();
        assert_eq!((form.rule, &*form.line, &*form.before), (0, "1.15", "0"));
        assert_eq!(
            (form.next, form.together, form.page, form.alone),
            (0, 0, 0, 1)
        );
        assert!(form.paged);
        // Another rule brings a number that suits it, and back.
        ui.invoke_command("paragraph-rule".into(), "2".into());
        let form = ui.get_paragraph_form();
        assert_eq!((form.rule, &*form.line), (2, "15"));
        ui.invoke_command("paragraph-rule".into(), "0".into());
        assert_eq!(&*ui.get_paragraph_form().line, "1.15");
        send(&ui, "cancel", "");
        assert_eq!(ui.get_dialog(), "");
        assert_eq!(
            formats(editor.borrow().session().document())[0].spacing[2],
            Some(-1.15)
        );

        set(&ui, |form| {
            form.rule = 1;
            form.line = "١٨٫٥".into();
            form.before = "12".into();
            form.after = "6.5".into();
            (form.next, form.together, form.page, form.alone) = (1, 1, 1, 0);
        });
        assert_eq!((&*ui.get_dialog(), &*ui.get_notice()), ("", ""));
        assert!(ui.get_state().spacing_points);
        assert_eq!(ui.get_state().spacing, 18.5);
        let name = if rtl { "new-ar" } else { "new-en" };
        let (doc, xml) = saved(&editor, name);
        for doc in [editor.borrow().session().document(), &doc] {
            let f = formats(doc)[0];
            assert_eq!(f.spacing, [Some(12.), Some(6.5), Some(18.5)]);
            assert!(f.line_rule_at_least && f.keep && f.keep_lines && f.page_break);
            assert_eq!(f.widow_control, Some(false));
        }
        assert!(xml.contains(r#"w:lineRule="atLeast""#), "{xml}");
        // All of it is one step, and nothing touched is no step.
        let revision = editor.borrow().session().revision();
        set(&ui, |_| ());
        assert_eq!(editor.borrow().session().revision(), revision);
        send(&ui, "undo", "");
        let editor = editor.borrow();
        let f = formats(editor.session().document())[0];
        assert!(f.spacing[2] == Some(-1.15) && !f.keep && !f.keep_lines && !f.page_break);
    }
}

#[test]
fn what_is_refused_stays_in_the_dialog() {
    let (ui, editor) = show(EditSession::new_blank(false), false);
    let revision = editor.borrow().session().revision();
    set(&ui, |form| form.line = "wide".into());
    assert_eq!(ui.get_dialog(), "paragraph");
    assert!(ui.get_notice().contains("number of lines"));
    let mut form = ui.get_paragraph_form();
    form.line = "1".into();
    form.start = "60".into();
    ui.set_paragraph_form(form.clone());
    send(&ui, "paragraph-save", "");
    assert!(ui.get_notice().contains("indent"), "{}", ui.get_notice());
    form.start = "0".into();
    form.before = "2000".into();
    ui.set_paragraph_form(form);
    ui.set_ui_rtl(true);
    send(&ui, "paragraph-save", "");
    assert!(ui.get_notice().contains("بالنقاط"), "{}", ui.get_notice());
    assert_eq!(ui.get_dialog(), "paragraph");
    assert_eq!(editor.borrow().session().revision(), revision);
    // The keyboard is in the first field, and Escape leaves.
    press(&ui, Key::Escape);
    assert_eq!(ui.get_dialog(), "");
}

/// Three paragraphs that differ: each keeps what was not touched.
#[test]
fn several_paragraphs_keep_what_differs() {
    let body = r#"<w:p><w:pPr><w:keepNext/><w:spacing w:before="100" w:after="200" w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="300" w:beforeAutospacing="1" w:after="200" w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>three</w:t></w:r></w:p>"#;
    let open = || show(EditSession::open(&package("", body)).unwrap(), false);
    let (ui, editor) = open();
    send(&ui, "all", "");
    send(&ui, "paragraph", "");
    let form = ui.get_paragraph_form();
    assert_eq!((form.rule, &*form.line), (-1, ""));
    assert_eq!((&*form.before, &*form.after, form.next), ("", "", 2));
    send(&ui, "cancel", "");
    set(&ui, |form| form.after = "9".into());
    assert_eq!(ui.get_notice(), "");
    let (doc, xml) = saved(&editor, "several");
    let spacing: Vec<_> = formats(&doc).iter().map(|f| f.spacing).collect();
    assert_eq!(
        spacing,
        [
            [Some(5.), Some(9.), Some(-1.5)],
            [Some(15.), Some(9.), Some(20.)],
            [None, Some(9.), None]
        ]
    );
    assert!(formats(&doc)[0].keep && !formats(&doc)[1].keep);
    assert!(xml.contains(r#"w:beforeAutospacing="1""#), "{xml}");
    // So does the choice of the format panel.
    let (ui, editor) = open();
    send(&ui, "all", "");
    send(&ui, "spacing", "2");
    let editor = editor.borrow();
    let spacing: Vec<_> = formats(editor.session().document())
        .iter()
        .map(|f| f.spacing)
        .collect();
    assert_eq!(
        spacing,
        [
            [Some(5.), Some(10.), Some(-2.)],
            [Some(15.), Some(10.), Some(-2.)],
            [None, None, Some(-2.)]
        ]
    );
}

/// What a style asks for is turned off in the paragraph, and all the rest of
/// the paragraph stays as it was written.
#[test]
fn a_file_says_what_goes_against_its_style() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="Kept"><w:name w:val="Kept"/><w:pPr><w:keepNext/><w:keepLines/><w:widowControl w:val="0"/><w:spacing w:beforeAutospacing="1" w:before="100" w:line="300" w:lineRule="exact"/></w:pPr></w:style>"#;
    let other = r#"<w:p><w:pPr><w:pStyle w:val="Kept"/></w:pPr><w:r><w:t>other</w:t></w:r></w:p>"#;
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Kept"/><w:suppressLineNumbers/><w:spacing w:after="40"/><w:mirrorIndents/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>{other}"#
    );
    let (ui, editor) = show(EditSession::open(&package(styles, &body)).unwrap(), false);
    send(&ui, "paragraph", "");
    let form = ui.get_paragraph_form();
    assert_eq!((form.rule, &*form.line, &*form.before), (2, "15", "Auto"));
    assert_eq!((form.next, form.together, form.alone), (1, 1, 0));
    send(&ui, "cancel", "");
    // Five points is the number that was under the automatic space.
    set(&ui, |form| {
        form.before = "5".into();
        form.rule = 1;
        (form.next, form.together, form.alone) = (0, 0, 1);
    });
    assert_eq!(ui.get_notice(), "");
    let (doc, xml) = saved(&editor, "style");
    let f = formats(&doc)[0];
    assert!(!f.keep && !f.keep_lines && f.widow_control == Some(true));
    assert_eq!((f.auto_spacing, f.line_rule_at_least), ([false; 2], true));
    assert_eq!(f.spacing, [Some(5.), Some(2.), Some(15.)]);
    for kept in [other, "<w:suppressLineNumbers/>", "<w:mirrorIndents/>"] {
        assert!(xml.contains(kept), "{kept}: {xml}");
    }
}

/// The style of text from a web page asks for automatic space. A number stays
/// in its place also when it is changed again.
#[test]
fn a_second_change_of_the_space_counts_too() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="Web"><w:name w:val="Normal (Web)"/><w:pPr><w:spacing w:before="100" w:beforeAutospacing="1" w:after="100" w:afterAutospacing="1"/></w:pPr></w:style>"#;
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Web"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#;
    let mut bytes = package(styles, body);
    for points in [5., 8.] {
        let (ui, editor) = show(EditSession::open(&bytes).unwrap(), false);
        set(&ui, |form| {
            form.before = format!("{points}").into();
            form.after = format!("{points}").into();
        });
        assert_eq!(ui.get_notice(), "");
        let (doc, xml) = saved(&editor, &format!("web-{points}"));
        let f = formats(&doc)[0];
        assert_eq!(f.auto_spacing, [false; 2], "{xml}");
        assert_eq!(f.spacing[..2], [Some(points); 2]);
        bytes = write_docx(editor.borrow().session().document()).unwrap();
    }
}

/// What is typed after a choice of the line spacing is the whole number.
#[test]
fn a_choice_of_the_line_spacing_takes_the_number_typed_next() {
    for (rtl, label) in [(false, "Exactly"), (true, "بالضبط")] {
        let (ui, _editor) = show(EditSession::new_blank(rtl), rtl);
        send(&ui, "paragraph", "");
        choose(&ui, label);
        assert_eq!(ui.get_paragraph_form().rule, 2);
        press(&ui, "1");
        press(&ui, "8");
        assert_eq!(ui.get_paragraph_form().line, "18");
        press(&ui, Key::Return);
        assert_eq!((&*ui.get_dialog(), &*ui.get_notice()), ("", ""));
        assert_eq!(ui.get_state().spacing, 18.);
    }
}

/// The points in so many centimeters, as a file has them.
fn cm(value: f32) -> f32 {
    (value * 72. / 2.54 * 20.).round() / 20.
}
fn near(found: [f32; 3], wanted: [f32; 3]) {
    let differs = found.iter().zip(wanted).any(|(a, b)| (a - b).abs() > 0.01);
    assert!(!differs, "{found:?} is not {wanted:?}")
}

#[test]
fn a_paragraph_takes_its_indents_from_the_dialog() {
    for (rtl, first, hanging, none) in [
        (false, "First line", "Hanging", "None"),
        (true, "السطر الأول", "معلقة", "بلا"),
    ] {
        let (ui, editor) = show(EditSession::new_blank(rtl), rtl);
        send(&ui, "text", "one");
        send(&ui, "paragraph", "");
        let form = ui.get_paragraph_form();
        assert_eq!((&*form.start, &*form.end), ("0", "0"));
        assert_eq!((form.special, &*form.by), (0, "0"));
        // A choice brings a size, and takes the one that is typed next.
        choose(&ui, first);
        let form = ui.get_paragraph_form();
        assert_eq!((form.special, &*form.by), (1, "1.27"));
        press(&ui, "2");
        choose(&ui, hanging);
        let mut form = ui.get_paragraph_form();
        assert_eq!((form.special, &*form.by), (2, "2"));
        (form.start, form.end) = ("1".into(), "-0.5".into());
        ui.set_paragraph_form(form);
        send(&ui, "paragraph-save", "");
        assert_eq!((&*ui.get_dialog(), &*ui.get_notice()), ("", ""));
        let (doc, xml) = saved(&editor, if rtl { "indents-ar" } else { "indents" });
        // The first line is at the start, and the others are further in.
        near(formats(&doc)[0].indent, [cm(3.), cm(-0.5), cm(-2.)]);
        assert!(xml.contains("w:hanging"), "{xml}");
        send(&ui, "paragraph", "");
        let form = ui.get_paragraph_form();
        assert_eq!((&*form.start, &*form.end), ("1", "-0.5"));
        choose(&ui, none);
        send(&ui, "paragraph-save", "");
        let (doc, _) = saved(&editor, "no-indents");
        near(formats(&doc)[0].indent, [cm(1.), cm(-0.5), 0.]);
        send(&ui, "undo", "");
        send(&ui, "undo", "");
        let editor = editor.borrow();
        assert_eq!(formats(editor.session().document())[0].indent, [0.; 3]);
    }
}

/// Only the indent that was changed is written, over the one of the style.
#[test]
fn an_indent_that_was_not_touched_stays_as_the_file_has_it() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="In"><w:name w:val="In"/><w:pPr><w:ind w:left="720" w:right="300" w:hanging="360"/></w:pPr></w:style>"#;
    let body = r#"<w:p><w:pPr><w:pStyle w:val="In"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:pPr><w:ind w:firstLine="201" w:end="111"/></w:pPr><w:r><w:t>two</w:t></w:r></w:p>"#;
    let (ui, editor) = show(EditSession::open(&package(styles, body)).unwrap(), false);
    send(&ui, "all", "");
    send(&ui, "paragraph", "");
    let form = ui.get_paragraph_form();
    assert_eq!((&*form.start, &*form.end), ("", ""));
    assert_eq!((form.special, &*form.by), (-1, ""));
    send(&ui, "cancel", "");
    set(&ui, |form| form.start = "2".into());
    assert_eq!(ui.get_notice(), "");
    let (doc, xml) = saved(&editor, "indents-style");
    near(formats(&doc)[0].indent, [cm(2.) + 18., 15., -18.]);
    near(formats(&doc)[1].indent, [cm(2.), 5.55, 10.05]);
    assert_eq!(xml.matches("w:hanging").count(), 0, "{xml}");
    assert_eq!(xml.matches("w:right").count(), 0, "{xml}");
    assert!(xml.contains(r#"w:firstLine="201""#), "{xml}");
    assert!(xml.contains(r#"w:end="111""#), "{xml}");
    // Against the style, "none" is said in the file.
    let (ui, editor) = show(EditSession::open(&package(styles, body)).unwrap(), false);
    set(&ui, |form| (form.special, form.end) = (0, "0".into()));
    let (doc, _) = saved(&editor, "indents-against-style");
    near(formats(&doc)[0].indent, [18., 0., 0.]);
}

/// The number of a list item stays where it is while its text moves, and an
/// item without indents has none when the file is opened again.
#[test]
fn a_list_item_keeps_its_number_in_place() {
    let (ui, editor) = show(EditSession::new_blank(false), false);
    send(&ui, "table", "");
    send(&ui, "text", "cell");
    send(&ui, "decimal", "");
    assert_eq!(ui.get_notice(), "");
    let indent = |doc: &Document| {
        let mut tables = doc.blocks.iter().filter_map(|b| match b {
            Block::Table(rows) => Some(rows),
            _ => None,
        });
        tables.next().unwrap()[0][0].paragraphs[0].format.indent
    };
    send(&ui, "paragraph", "");
    let form = ui.get_paragraph_form();
    assert!(form.start.starts_with("0.6") && form.special == 2);
    send(&ui, "cancel", "");
    set(&ui, |form| form.by = "2".into());
    let (doc, _) = saved(&editor, "indents-list");
    near(indent(&doc), [18. + cm(2.), 0., cm(-2.)]);
    set(&ui, |form| {
        (form.start, form.special, form.by) = ("0".into(), 0, "0".into())
    });
    assert_eq!(ui.get_notice(), "");
    let (doc, xml) = saved(&editor, "indents-list-none");
    near(indent(&doc), [0.; 3]);
    assert!(xml.contains("w:numPr"), "{xml}");
}

/// A heading of a file without that style is on the page with the text under
/// it at once, and again when the file is opened.
#[test]
fn a_new_heading_is_kept_with_the_next_paragraph() {
    let body = r#"<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p>"#;
    let own = r#"<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style>"#;
    for (name, styles) in [("none", ""), ("own", own)] {
        let bytes = package(styles, body);
        let (ui, editor) = show(EditSession::open(&bytes).unwrap(), false);
        for (level, keep) in [("2", true), ("0", false), ("2", true)] {
            send(&ui, "heading", level);
            let (doc, xml) = saved(&editor, &format!("heading-{name}-{level}"));
            for doc in [editor.borrow().session().document(), &doc] {
                let f = formats(doc)[0];
                assert_eq!((f.heading.to_string(), f.keep), (level.into(), keep));
            }
            // Only a style that says nothing of it leaves it to the paragraph.
            let written = xml.contains("<w:keepNext");
            assert_eq!(written, keep && name == "own", "{xml}");
        }
        // Back to plain text, from a file.
        let bytes = write_docx(editor.borrow().session().document()).unwrap();
        let (ui, editor) = show(EditSession::open(&bytes).unwrap(), false);
        send(&ui, "heading", "0");
        let (doc, _) = saved(&editor, &format!("heading-{name}-back"));
        assert!(!formats(&doc)[0].keep && formats(&doc)[0].heading == 0);
        // The text that is typed under a heading is not kept with what follows.
        send(&ui, "undo", "");
        send(&ui, "end", "");
        send(&ui, "enter", "");
        send(&ui, "text", "under");
        let (doc, _) = saved(&editor, &format!("heading-{name}-under"));
        let found: Vec<_> = formats(&doc).iter().map(|f| (f.heading, f.keep)).collect();
        assert_eq!(found, [(2, true), (0, false), (0, false)]);
    }
}

/// The style of a heading in a new document asks for it too.
#[test]
fn a_heading_of_a_new_document_says_whether_it_is_kept() {
    for keep in [true, false] {
        let (ui, editor) = show(EditSession::new_blank(false), false);
        send(&ui, "text", "one");
        send(&ui, "heading", "2");
        if !keep {
            set(&ui, |form| form.next = 0);
        }
        let (doc, xml) = saved(&editor, &format!("new-heading-{keep}"));
        let f = formats(&doc)[0];
        assert_eq!((f.heading, f.keep), (2, keep), "{xml}");
    }
}

#[test]
fn a_cell_has_spacing_but_no_page_choices() {
    let (ui, editor) = show(EditSession::new_blank(false), false);
    send(&ui, "table", "");
    send(&ui, "text", "cell");
    send(&ui, "paragraph", "");
    assert!(!ui.get_paragraph_form().paged);
    send(&ui, "cancel", "");
    set(&ui, |form| {
        form.rule = 2;
        form.line = "20".into();
        form.before = "4".into();
    });
    assert_eq!(ui.get_notice(), "");
    let (doc, _) = saved(&editor, "cell");
    let table = doc.blocks.iter().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    let cells: Vec<_> = table.unwrap().iter().flatten().collect();
    let spacing = |i: usize| cells[i].paragraphs[0].format.spacing;
    assert_eq!((spacing(0)[0], spacing(0)[2]), (Some(4.), Some(20.)));
    assert_ne!(spacing(1)[2], Some(20.));
    send(&ui, "table-select-row", "");
    send(&ui, "paragraph", "");
    let mixed = ui.get_paragraph_form();
    assert_eq!(mixed.before, "");
    assert_eq!(mixed.rule, -1);
    assert!(!mixed.paged);
}

/// Left is left, whichever way the text runs, on a Latin and an Arabic
/// keyboard.
#[test]
fn the_keyboard_aligns_paragraphs() {
    let (ui, _editor) = show(EditSession::new_blank(false), false);
    send(&ui, "text", "one");
    for (direction, left, right) in [("ltr", "start", "end-align"), ("rtl", "end-align", "start")] {
        send(&ui, direction, "");
        for keys in [["e", "l", "r", "j"], ["ث", "م", "ق", "ت"]] {
            for (key, align) in keys.into_iter().zip(["center", left, right, "justify"]) {
                with_ctrl(&ui, key);
                assert_eq!(ui.get_state().align, align, "{direction} {key}");
            }
        }
    }
}

/// Of several paragraphs, each goes to the side that was asked, whichever way
/// it runs, and one step takes it back.
#[test]
fn paragraphs_that_run_both_ways_go_to_one_side() {
    let body = r#"<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>اثنان</w:t></w:r></w:p>"#;
    let (ui, editor) = show(EditSession::open(&package("", body)).unwrap(), false);
    let aligns = || -> Vec<String> {
        let editor = editor.borrow();
        let formats = formats(editor.session().document());
        formats.iter().map(|f| f.align.to_string()).collect()
    };
    let before = aligns();
    for (key, sides) in [("l", ["start", "end"]), ("r", ["end", "start"])] {
        send(&ui, "all", "");
        with_ctrl(&ui, key);
        assert_eq!(aligns(), sides, "{key}");
        saved(&editor, &format!("side-{key}"));
        send(&ui, "undo", "");
        assert_eq!(aligns(), before);
    }
}

/// Another Maktab app changes the language while the window is open: what was
/// not touched is still not touched.
#[test]
fn the_word_for_automatic_space_follows_the_language() {
    let body = r#"<w:p><w:pPr><w:spacing w:before="100" w:beforeAutospacing="1"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>"#;
    let choose = |language| {
        settings::change(Choices {
            language: Some(language),
            ..Choices::default()
        })
    };
    show(EditSession::new_blank(false), false);
    settings::start_in(None, Choices::default());
    choose(Language::English);
    let (ui, editor) = show(EditSession::open(&package("", body)).unwrap(), false);
    send(&ui, "paragraph", "");
    assert_eq!(ui.get_paragraph_form().before, "Auto");
    choose(Language::Arabic);
    assert_eq!(ui.get_paragraph_form().before, "تلقائي");
    let revision = editor.borrow().session().revision();
    send(&ui, "paragraph-save", "");
    assert_eq!((&*ui.get_dialog(), &*ui.get_notice()), ("", ""));
    assert_eq!(editor.borrow().session().revision(), revision);
}

#[test]
fn line_settings_accept_keyboard_and_accessibility_actions() {
    for rtl in [false, true] {
        let (ui, editor) = show(EditSession::new_blank(rtl), rtl);
        send(&ui, "text", "representation");
        send(&ui, "line-settings", "");
        assert_eq!(ui.get_dialog(), "line-settings");
        choose(
            &ui,
            if rtl {
                "ترقيم متصل"
            } else {
                "Continuous"
            },
        );
        choose(
            &ui,
            if rtl {
                "واصلة تلقائية"
            } else {
                "Automatic hyphenation"
            },
        );
        let mut form = ui.get_line_form();
        form.first = "٤".into();
        form.interval = "2".into();
        ui.set_line_form(form);
        press(&ui, Key::Return);
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
        let editor = editor.borrow();
        let doc = editor.session().document();
        let numbers = doc.section.line_numbers.unwrap();
        assert_eq!((numbers.start, numbers.count_by), (3, 2));
        assert_eq!(doc.hyphenation.automatic, Some(true));
    }
}

#[test]
fn ruler_releases_are_individual_undo_steps() {
    use slint::Model;
    for rtl in [false, true] {
        let (ui, _editor) = show(EditSession::new_blank(rtl), rtl);
        send(&ui, "rulers", "");
        send(&ui, "ruler-edit", "set|٧٢|3|1");
        let data = ui.get_ruler();
        assert_eq!(data.rtl, rtl);
        let stop = data.tabs.row_data(0).unwrap();
        assert_eq!((stop.position, stop.kind, stop.leader), (72., 3, 1));
        send(&ui, "ruler-edit", "set|108|2|3|72");
        assert_eq!(ui.get_ruler().tabs.row_count(), 1);
        send(&ui, "undo", "");
        assert_eq!(ui.get_ruler().tabs.row_data(0).unwrap().position, 72.);
        send(&ui, "redo", "");
        assert_eq!(ui.get_ruler().tabs.row_data(0).unwrap().position, 108.);
        send(&ui, "ruler-edit", "all");
        assert_eq!(ui.get_ruler().tabs.row_count(), 0);
        send(&ui, "ruler-edit", "first|18");
        send(&ui, "ruler-edit", "hanging|36");
        let data = ui.get_ruler();
        assert_eq!((data.start, data.first), (36., -18.));
        send(&ui, "ruler-preview", "top|90");
        assert_eq!(ui.get_ruler().top, data.top);
        assert!(ui.get_ruler_preview().size().width > 0);
        send(&ui, "ruler-preview", "");
        assert_eq!(ui.get_ruler_preview().size().width, 0);
        send(&ui, "ruler-edit", "top|90");
        assert_eq!(ui.get_ruler().top, 90.);
        send(&ui, "undo", "");
        assert_eq!(ui.get_ruler().top, data.top);
        send(&ui, "tabs", "");
        assert_eq!(ui.get_dialog(), "tabs");
        press(&ui, Key::Escape);
        assert_eq!(ui.get_dialog(), "");
    }
}
