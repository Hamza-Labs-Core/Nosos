// SPDX-License-Identifier: MPL-2.0
//! Headers, footers, page numbers and page setup in the window, and in the
//! file that is saved.
use nosos_slint::{
    nosos_core::{
        edit::EditSession, write::write_docx, Block, Document, PageField, Paragraph, Run,
    },
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Editor = Rc<RefCell<EditorController>>;

fn show(edit: EditSession) -> (EditorWindow, Editor) {
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop()
    }
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let controller = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, controller)
}
fn text(words: &str) -> Block {
    Block::Paragraph(Box::new(Paragraph {
        runs: vec![Run {
            text: words.into(),
            format: Default::default(),
            picture: None,
        }],
        format: Default::default(),
    }))
}
/// A document of a few pages, from a file.
fn report() -> EditSession {
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks = (1..=60)
        .map(|n| {
            text(&format!(
                "Paragraph {n}. {}",
                "The room opens at nine. ".repeat(8)
            ))
        })
        .collect();
    EditSession::open(&write_docx(&doc).unwrap()).unwrap()
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into());
}
fn key(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
/// The text of the headers (or footers) the last section names: for all
/// pages, the first and even ones.
fn margins(doc: &Document, header: bool) -> [String; 3] {
    let s = &doc.section;
    let set = if header { &s.headers } else { &s.footers };
    [0, 1, 2].map(|i| {
        let part = set[i].as_ref().and_then(|part| doc.running.get(part));
        let runs = part.into_iter().flatten().flat_map(|p| &p.runs);
        runs.map(|r| r.text.as_str()).collect()
    })
}
fn now(editor: &Editor, header: bool) -> [String; 3] {
    margins(editor.borrow().session().document(), header)
}
/// Save, for the check with the Open XML SDK where CI asks, and open again.
fn reopened(editor: &Editor, name: &str) -> Document {
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join(name);
        std::fs::write(path.with_extension("docx"), &bytes).unwrap();
    }
    EditSession::open(&bytes).unwrap().document().clone()
}

#[test]
fn a_header_is_written_on_the_page_and_is_one_step() {
    let (ui, editor) = show(report());
    send(&ui, "page", "1");
    let words = ui.get_state().words;
    send(&ui, "margin-at", "300 30");
    assert_eq!(ui.get_notice(), "");
    let margin = ui.get_margin();
    assert!(margin.shown && margin.header && margin.which == 0 && !margin.later);
    let state = ui.get_state();
    assert_eq!((state.page, state.words), (1, words));
    assert!(state.pages > 2 && !state.dirty);
    assert!(state.y < 72., "{state:?}");

    for letter in ["R", "e", "p"] {
        send(&ui, "text", letter);
    }
    send(&ui, "bold", "");
    send(&ui, "text", "ort");
    assert!(ui.get_state().dirty);
    // It undoes its own steps while it is open.
    send(&ui, "undo", "");
    assert!(ui.get_margin().shown);
    send(&ui, "redo", "");
    send(&ui, "break", "");
    assert!(
        ui.get_notice().contains("page break"),
        "{}",
        ui.get_notice()
    );
    key(&ui, Key::Escape);
    assert!(!ui.get_margin().shown);
    assert_eq!(ui.get_state().page, 1);
    assert_eq!(now(&editor, true)[0], "Report");
    send(&ui, "undo", "");
    assert_eq!(now(&editor, true)[0], "");
    assert!(!ui.get_state().dirty);
    send(&ui, "redo", "");
    let doc = reopened(&editor, "window-header");
    assert_eq!(margins(&doc, true)[0], "Report");

    // A double click in the text closes it, and one in the text alone does
    // nothing.
    send(&ui, "margin-at", "300 30");
    assert!(ui.get_margin().shown);
    send(&ui, "margin-at", "300 400");
    assert!(!ui.get_margin().shown);
    send(&ui, "margin-at", "300 400");
    assert!(!ui.get_margin().shown);
    // Nothing was typed, so there is nothing to undo.
    send(&ui, "undo", "");
    assert_eq!(now(&editor, true)[0], "");
}

#[test]
fn page_numbers_go_in_the_footer_in_the_digits_chosen() {
    let (ui, editor) = show(report());
    send(&ui, "page", "2");
    send(&ui, "page-number", "");
    assert_eq!(ui.get_notice(), "");
    let margin = ui.get_margin();
    assert!(margin.shown && !margin.header && !margin.arabic);
    send(&ui, "text", " / ");
    send(&ui, "page-count", "");
    send(&ui, "page-digits", "");
    assert!(ui.get_margin().arabic);
    let pages = ui.get_state().pages;
    send(&ui, "margin-close", "");
    let arabic = |n: i32| nosos_slint::nosos_core::edit::digits(&n.to_string(), true);
    assert_eq!(now(&editor, false)[0], format!("٣ / {}", arabic(pages)));
    let doc = reopened(&editor, "window-numbers");
    let part = doc.section.footers[0].as_ref().unwrap();
    let paragraph = &doc.running[part][0];
    assert_eq!(&*paragraph.format.align, "center");
    let fields: Vec<_> = paragraph
        .runs
        .iter()
        .filter_map(|r| r.format.field)
        .collect();
    assert_eq!(fields, [PageField::Page, PageField::NumPages]);

    // The next one goes beside them, in the same digits.
    send(&ui, "footer", "");
    assert!(ui.get_margin().arabic);
    send(&ui, "page-digits", "");
    send(&ui, "margin-close", "");
    assert_eq!(now(&editor, false)[0], format!("3 / {pages}"));
}

#[test]
fn first_and_even_pages_have_their_own() {
    let (ui, editor) = show(report());
    send(&ui, "header", "");
    send(&ui, "text", "All");
    send(&ui, "margin-first", "");
    let margin = ui.get_margin();
    assert!(margin.shown && margin.first && margin.which == 1);
    send(&ui, "text", "Cover");
    send(&ui, "page", "1");
    assert!(!ui.get_margin().shown);
    send(&ui, "margin-even", "");
    let margin = ui.get_margin();
    assert!(margin.shown && margin.even && margin.which == 2);
    send(&ui, "text", "Even");
    // Asking for a name to save under takes the open header with it.
    send(&ui, "save-as", "");
    assert_eq!(ui.get_dialog(), "save");
    send(&ui, "cancel", "");
    assert!(!ui.get_margin().shown);
    let doc = reopened(&editor, "window-first-even");
    assert_eq!(margins(&doc, true), ["All", "Cover", "Even"]);
    assert!(doc.section.first && doc.section.even);
}

#[test]
fn a_tall_header_moves_the_body_and_one_too_tall_is_refused() {
    let (ui, editor) = show(report());
    let pages = ui.get_state().pages;
    send(&ui, "header", "");
    let edge = ui.get_margin().edge;
    for _ in 0..12 {
        send(&ui, "enter", "");
    }
    assert_eq!(ui.get_notice(), "");
    assert!(ui.get_margin().edge > edge + 60.);
    assert!(ui.get_state().pages > pages);
    for _ in 0..60 {
        send(&ui, "enter", "");
    }
    assert!(ui.get_notice().contains("too tall"), "{}", ui.get_notice());
    send(&ui, "text", "End");
    send(&ui, "margin-close", "");
    assert_eq!(now(&editor, true)[0], "End");
    send(&ui, "undo", "");
    assert_eq!(ui.get_state().pages, pages);
}

/// One line of large text is no reason to refuse a header: it opens, and the
/// text of the document is still there.
#[test]
fn a_header_of_large_text_is_changed_in_its_place() {
    let (ui, editor) = show(report());
    send(&ui, "header", "");
    send(&ui, "text", "Big");
    send(&ui, "all", "");
    send(&ui, "size", "320");
    assert_eq!(ui.get_notice(), "");
    assert!(ui.get_margin().shown);
    assert_eq!(ui.get_state().size, 320.);
    send(&ui, "margin-close", "");
    assert_eq!(now(&editor, true)[0], "Big");
    send(&ui, "header", "");
    assert_eq!(ui.get_notice(), "");
    assert!(ui.get_margin().shown);
    send(&ui, "document-end", "");
    send(&ui, "text", "ger");
    send(&ui, "margin-close", "");
    assert_eq!(now(&editor, true)[0], "Bigger");
}

#[test]
fn the_pages_are_set_up_in_a_dialog() {
    let (ui, editor) = show(report());
    send(&ui, "page-setup", "");
    assert_eq!(ui.get_dialog(), "page-setup");
    let form = ui.get_page_form();
    assert!(!form.wide && !form.sections && !form.split && form.scope == 0);
    let mut form = form;
    form.top = "wide".into();
    ui.set_page_form(form.clone());
    send(&ui, "page-setup-save", "");
    assert_eq!(ui.get_dialog(), "page-setup");
    assert!(ui.get_notice().contains("centimeters"));
    form.top = "28".into();
    ui.set_page_form(form.clone());
    send(&ui, "page-setup-save", "");
    assert!(ui.get_notice().contains("no room"), "{}", ui.get_notice());
    form.top = "٣".into();
    ui.set_page_form(form);
    ui.invoke_command("page-paper".into(), "0".into());
    let form = ui.get_page_form();
    assert_eq!((form.paper, form.width.as_str()), (0, "21"));
    send(&ui, "page-setup-save", "");
    assert_eq!(ui.get_dialog(), "");
    let section = editor.borrow().session().document().section.clone();
    assert!((section.margins[0] - 85.04).abs() < 0.1);
    assert!((section.width - 595.3).abs() < 0.1);

    // From the third page on, on its side.
    send(&ui, "page", "2");
    let block = ui.get_state().block;
    send(&ui, "page-setup", "");
    ui.invoke_command("page-turn".into(), "wide".into());
    let mut form = ui.get_page_form();
    assert!(form.wide && form.split && form.width == "29.7");
    form.scope = 2;
    ui.set_page_form(form);
    send(&ui, "page-setup-save", "");
    assert_eq!(ui.get_notice(), "");
    let doc = reopened(&editor, "window-setup");
    assert_eq!(doc.sections.len(), 1);
    assert_eq!(doc.sections[0].0 as i32, block);
    assert!(doc.section.width > doc.section.height);
    assert!(doc.sections[0].1.width < doc.sections[0].1.height);
    // The header of the section goes on as before, until it is its own.
    send(&ui, "header", "");
    let margin = ui.get_margin();
    assert!(margin.later && margin.linked);
    send(&ui, "margin-linked", "");
    assert!(!ui.get_margin().linked);
    send(&ui, "text", "Annex");
    send(&ui, "margin-close", "");
    let doc = reopened(&editor, "window-section-header");
    assert_eq!(margins(&doc, true)[0], "Annex");
    assert_ne!(doc.section.headers[0], doc.sections[0].1.headers[0]);
}

#[test]
fn a_document_that_is_only_shown_keeps_its_margins() {
    let source = {
        let (ui, editor) = show(report());
        send(&ui, "header", "");
        send(&ui, "text", "Kept");
        send(&ui, "margin-close", "");
        let bytes = write_docx(editor.borrow().session().document()).unwrap();
        bytes
    };
    let (ui, _editor) = show(EditSession::open(&source).unwrap());
    // What the search finds in a header is only marked, as before.
    ui.set_find_text("Kept".into());
    send(&ui, "find-next", "");
    assert!(!ui.get_margin().shown);
    send(&ui, "header", "");
    assert!(ui.get_margin().shown);
    // The next search goes over the document again, not only the header.
    ui.set_find_text("Paragraph 60".into());
    send(&ui, "find-next", "");
    assert!(!ui.get_margin().shown);
    assert_eq!(ui.get_state().page, ui.get_state().pages - 1);
}

#[test]
fn words_are_deleted_in_a_header_and_a_footer_too() {
    let (ui, editor) = show(report());
    let body = editor.borrow().session().full_text();
    for part in ["header", "footer"] {
        send(&ui, part, "");
        send(&ui, "text", "one two");
        send(&ui, "backspace", "word");
        send(&ui, "text", "three");
        send(&ui, "home", "");
        send(&ui, "delete", "word");
        send(&ui, "margin-close", "");
        // On a Mac it goes to the end of the word, elsewhere to the next one.
        let left = now(&editor, part == "header")[0].clone();
        assert_eq!(left.trim_start(), "three", "{part}");
    }
    assert_eq!(editor.borrow().session().full_text(), body);
}

#[test]
fn replace_all_goes_over_the_headers_in_the_same_step() {
    let (ui, editor) = show(report());
    send(&ui, "header", "");
    send(&ui, "text", "The room, and the room again");
    send(&ui, "margin-close", "");
    ui.set_finding(true);
    ui.set_find_text("room".into());
    ui.set_replace_text("hall".into());
    send(&ui, "replace-all", "");
    assert_eq!(ui.get_notice(), "482 matches were replaced.");
    assert_eq!(now(&editor, true)[0], "The hall, and the hall again");
    let doc = reopened(&editor, "window-header-replaced");
    assert_eq!(margins(&doc, true)[0], "The hall, and the hall again");
    let first = |editor: &Editor| editor.borrow().session().paragraph_text(0).unwrap();
    assert!(first(&editor).contains("The hall opens"));
    // All of it is one step.
    send(&ui, "undo", "");
    assert_eq!(now(&editor, true)[0], "The room, and the room again");
    assert!(first(&editor).contains("The room opens"));
    send(&ui, "redo", "");
    assert_eq!(now(&editor, true)[0], "The hall, and the hall again");
    assert!(first(&editor).contains("The hall opens"));
    send(&ui, "undo", "");
    send(&ui, "undo", "");
    assert_eq!(now(&editor, true)[0], "");
}

#[test]
fn page_design_validates_before_commit_and_prints() {
    let (ui, editor) = show(report());
    send(&ui, "page-setup", "");
    let mut form = ui.get_page_form();
    form.page_color = "bad".into();
    form.watermark = "مسودة".into();
    ui.set_page_form(form.clone());
    send(&ui, "page-setup-save", "");
    assert_eq!(ui.get_dialog(), "page-setup");
    assert!(editor
        .borrow()
        .session()
        .document()
        .design
        .watermark
        .is_none());
    form.page_color = "#FFEEDD".into();
    form.border_color = "112233".into();
    ui.set_page_form(form);
    send(&ui, "page-setup-save", "");
    assert_eq!(ui.get_dialog(), "");
    let doc = editor.borrow().session().document().clone();
    assert_eq!(doc.design.paper, Some([255, 238, 221]));
    assert_eq!(doc.design.border, Some([17, 34, 51]));
    let job = nosos_slint::print::to_pdf(doc, "Proof").unwrap();
    assert!(job.pdf.starts_with(b"%PDF"));
    send(&ui, "page-setup", "");
    assert_eq!(ui.get_page_form().watermark, "مسودة");
}
