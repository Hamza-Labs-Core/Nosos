// SPDX-License-Identifier: MPL-2.0
//! The editor is the only window of the app. What reading a document needs is
//! in it: opening another one, search, links, every page, and documents that
//! cannot be edited.
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Cell, Document, Paragraph, Run},
    Desktop, EditorController, EditorWindow,
};
use slint::{ComponentHandle, Model};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

thread_local! {
    static PICK: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
}
fn desktop() -> Desktop {
    Desktop {
        pick: Some(|_| PICK.take()),
        window: |path, arabic| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            ASKED.with_borrow_mut(|asked| asked.push(format!("{name} {arabic}")));
            true
        },
        browse: |url| {
            ASKED.with_borrow_mut(|asked| asked.push(url.to_owned()));
            true
        },
        save_pdf: |_, _| None,
        ..Desktop::default()
    }
}
fn paragraph(text: &str) -> Paragraph {
    Paragraph {
        runs: vec![Run {
            text: text.into(),
            format: Default::default(),
            picture: None,
        }],
        format: Default::default(),
    }
}
fn body(text: &str) -> Block {
    Block::Paragraph(Box::new(paragraph(text)))
}
fn document(blocks: Vec<Block>) -> Document {
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks = blocks;
    doc
}
fn show(controller: EditorController) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let controller = controller.with_desktop(desktop()).attach(&ui);
    ui.show().unwrap();
    (ui, controller)
}
fn edit(doc: Document) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    show(EditorController::new(EditSession::from_document(doc), None).unwrap())
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into());
}

#[test]
fn search_goes_through_paragraphs_and_cells_and_comes_round() {
    i_slint_backend_testing::init_no_event_loop();
    let table = Block::Table(vec![vec![Cell {
        span: 1,
        rows: 1,
        paragraphs: vec![paragraph("cell"), paragraph("في المدرسه")],
        ..Default::default()
    }]]);
    let (ui, editor) = edit(document(vec![
        body("مَدْرَسة ومدرسة"),
        table,
        body("no match"),
    ]));
    // Without words to look for, the search opens and waits for them.
    send(&ui, "find-next", "");
    assert!(ui.get_finding());
    ui.set_find_text("مدرسة".into());
    let mut at = vec![];
    for (command, status) in [
        ("find-next", "1 / 3"),
        ("find-next", "2 / 3"),
        ("find-next", "3 / 3"),
        ("find-next", "1 / 3"),
        ("find-previous", "3 / 3"),
        ("find-previous", "2 / 3"),
    ] {
        send(&ui, command, "");
        assert_eq!(ui.get_find_status(), status);
        at.push(ui.get_state().block);
    }
    assert_eq!(at, [0, 0, 1, 0, 1, 0]);
    // The match is selected: typing takes its place.
    send(&ui, "text", "X");
    let text = editor.borrow().session().paragraph_text(0).unwrap();
    assert_eq!(text, "مَدْرَسة وX");
    ui.set_find_text("nowhere".into());
    send(&ui, "find-next", "");
    assert_eq!(ui.get_find_status(), "0 / 0");
    send(&ui, "find-close", "");
    assert!(!ui.get_finding());
}

#[test]
fn search_follows_edits_and_undo() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, _editor) = edit(document(vec![body("word one"), body("word two")]));
    let find = |status: &str| {
        ui.set_find_text("word".into());
        send(&ui, "find-next", "");
        assert_eq!(ui.get_find_status(), status);
    };
    find("1 / 2");
    find("2 / 2");
    send(&ui, "text", "other");
    find("1 / 1");
    send(&ui, "undo", "");
    // Undo selects the second match again, so the search comes round.
    find("1 / 2");
    ui.set_find_text("one".into());
    send(&ui, "find-next", "");
    assert_eq!(ui.get_find_status(), "1 / 1");
}

#[test]
fn search_marks_headers_footers_notes_and_comments() {
    i_slint_backend_testing::init_no_event_loop();
    let noted = |text: &str, id: &str, mark: &str| {
        let mut p = paragraph(text);
        let mut reference = p.runs[0].clone();
        reference.text = mark.into();
        reference.format.note = Some(id.into());
        p.runs.push(reference);
        Block::Paragraph(Box::new(p))
    };
    let note = |text: &str, id: &str| {
        let mut p = paragraph(text);
        p.format.note = Some(id.into());
        p
    };
    let mut item = paragraph("item");
    item.format.list = "bullet".into();
    let mut doc = document(vec![
        noted("مدرسة first", "f1", "1"),
        Block::Paragraph(Box::new(item)),
        Block::Break,
        noted("second مدرسة", "e1", "2"),
    ]);
    doc.header = vec![paragraph("ترويسة المَدْرَسة")];
    doc.footer = vec![paragraph("تذييل المدرسه")];
    doc.footnotes = vec![note("حاشية مدرسة", "f1")];
    doc.endnotes = vec![note("ختام مدرسة", "e1")];
    doc.comments = vec![paragraph("تعليق على المدرسة")];
    let (ui, editor) = edit(doc);
    let marks = || {
        let marks = ui.get_marks();
        (0..marks.row_count())
            .filter_map(|i| marks.row_data(i))
            .collect::<Vec<_>>()
    };
    let session = || format!("{:?}", editor.borrow().session().document());
    let before = session();
    ui.set_find_text("مدرسة".into());
    // Header, body, note and footer of the first page, then of the second,
    // which has the comments too.
    // The caret starts in the body, so the header of its page comes last.
    let mut heights = vec![];
    for (status, page, in_body) in [
        ("2 / 9", 0, true),
        ("3 / 9", 0, false),
        ("4 / 9", 0, false),
        ("5 / 9", 1, false),
        ("6 / 9", 1, true),
        ("7 / 9", 1, false),
        ("8 / 9", 1, false),
        ("9 / 9", 1, false),
        ("1 / 9", 0, false),
        ("2 / 9", 0, true),
    ] {
        send(&ui, "find-next", "");
        let state = ui.get_state();
        assert_eq!((ui.get_find_status().as_str(), state.page), (status, page));
        assert_eq!(state.caret_height > 0., in_body, "{status}");
        let marks = marks();
        let found: Vec<_> = marks.iter().filter(|m| m.label.is_empty()).collect();
        assert_eq!(found.len(), 1, "{status}");
        assert!(found[0].w > 5. && found[0].h > 5.);
        // The page scrolls to the match, and its lists keep their bullets.
        assert_eq!(state.y, found[0].y);
        assert_eq!(marks.len() - found.len(), (page == 0) as usize, "{status}");
        heights.push((page, state.y as i32));
    }
    let on = |page| {
        let mut on: Vec<_> = heights
            .iter()
            .filter(|h| h.0 == page)
            .map(|h| h.1)
            .collect();
        on.dedup();
        on
    };
    assert!(on(1).is_sorted(), "{heights:?}");
    assert!(on(0)[3] < on(0)[0], "{heights:?}");

    // From the selected match in the body on to the note under it. Whatever is
    // typed, pasted over or erased there changes nothing, seen or not.
    send(&ui, "find-next", "");
    assert_eq!(ui.get_find_status(), "3 / 9");
    for (command, value) in [
        ("text", "X"),
        ("commit", "X"),
        ("backspace", ""),
        ("delete", ""),
        ("enter", ""),
        ("break", ""),
        ("table", ""),
    ] {
        send(&ui, command, value);
        assert!(session() == before, "{command}");
        // There is nothing before the caret for Backspace to refuse.
        let refused = ui.get_notice().contains("Click in the text");
        assert_eq!(refused, command != "backspace", "{command}");
        assert_eq!(ui.get_state().caret_height, 0., "{command}");
        assert_eq!(marks().len(), 2, "{command}");
    }
    ui.invoke_input_edited("X".into(), 1);
    assert!(session() == before);
    // Back to the body and on again: the place in the search is kept.
    send(&ui, "find-previous", "");
    assert_eq!(ui.get_find_status(), "2 / 9");
    assert!(ui.get_state().caret_height > 0.);
    send(&ui, "find-previous", "");
    assert_eq!(ui.get_find_status(), "1 / 9");

    // A click brings the caret back with nothing selected, and typing works.
    ui.invoke_hit(ui.get_state().w / 2., heights[0].1 as f32 + 4., false);
    assert!(ui.get_state().caret_height > 0.);
    assert_eq!(marks().len(), 1);
    send(&ui, "text", "X");
    assert_eq!(ui.get_notice(), "");
    let text = editor.borrow().session().paragraph_text(0).unwrap();
    assert_eq!(text.replacen('X', "", 1), "مدرسة first1");
    // Undo is not refused: it goes to where it changed something.
    send(&ui, "find-next", "");
    send(&ui, "find-previous", "");
    send(&ui, "find-previous", "");
    assert_eq!(ui.get_state().caret_height, 0., "{}", ui.get_find_status());
    send(&ui, "undo", "");
    assert!(session() == before);
    assert!(ui.get_state().caret_height > 0.);
}

#[test]
fn search_passes_over_the_numbers_of_lists() {
    i_slint_backend_testing::init_no_event_loop();
    let mut numbered = paragraph("1. ");
    numbered.runs[0].format.generated_marker = true;
    numbered.runs.extend(paragraph("body text 1").runs);
    let (ui, editor) = edit(document(vec![Block::Paragraph(Box::new(numbered))]));
    // Neither the number nor words that begin in it.
    ui.set_find_text("1. b".into());
    send(&ui, "find-next", "");
    assert_eq!(ui.get_find_status(), "0 / 0");
    ui.set_find_text("1".into());
    send(&ui, "find-next", "");
    assert_eq!(ui.get_find_status(), "1 / 1");
    send(&ui, "text", "Z");
    let text = editor.borrow().session().paragraph_text(0).unwrap();
    assert_eq!(text, "1. body text Z");
}

#[test]
fn a_link_opens_only_after_it_is_confirmed() {
    i_slint_backend_testing::init_no_event_loop();
    let link = |url: &str| {
        let mut p = paragraph("the library");
        p.runs[0].format.link = Some(url.into());
        Block::Paragraph(Box::new(p))
    };
    let (ui, _editor) = edit(document(vec![
        link("https://example.org/library"),
        link("javascript:alert(1)"),
        link("https://example.org/\u{202e}gro.elpmaxe"),
        body("plain"),
        link("mailto:a@b.c\" --attach \"C:/secret.txt"),
    ]));
    let click = || {
        let state = ui.get_state();
        ui.invoke_link_at(state.x + 3., state.y + state.caret_height / 2.);
    };
    click();
    assert_eq!(ui.get_dialog(), "link");
    assert_eq!(ui.get_destination(), "https://example.org/library");
    send(&ui, "cancel", "");
    assert!(ASKED.with_borrow(Vec::is_empty));
    // The same from the command list, for the link at the cursor.
    send(&ui, "link", "");
    assert_eq!(ui.get_dialog(), "link");
    send(&ui, "open-link", "");
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(ASKED.take(), ["https://example.org/library"]);
    for block in ["1", "2"] {
        send(&ui, "block", block);
        click();
        assert_eq!(ui.get_dialog(), "");
        assert!(!ui.get_notice().is_empty());
    }
    send(&ui, "block", "3");
    click();
    assert_eq!(ui.get_notice(), "");
    send(&ui, "link", "");
    assert!(ui.get_notice().contains("no link"));
    assert!(ASKED.with_borrow(Vec::is_empty));
    // What is shown is what is opened, and it is an address and no more.
    send(&ui, "block", "4");
    click();
    let shown = ui.get_destination();
    assert_eq!(shown, "mailto:a@b.c%22%20--attach%20%22C:/secret.txt");
    send(&ui, "open-link", "");
    assert_eq!(ASKED.take(), [shown.as_str()]);
}

#[test]
fn a_document_opens_in_an_untouched_window_and_beside_one_in_use() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("nosos-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let report = dir.join("report.docx");
    let odd = dir.join("odd.docx");
    let bytes = write_docx(&document(vec![body("one"), body("two")])).unwrap();
    std::fs::write(&report, &bytes).unwrap();
    std::fs::write(&odd, b"odd").unwrap();
    let recovery = dir.join("recovery");
    let (ui, editor) = show(
        EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .with_recovery(&recovery),
    );
    // Nothing picked, nothing done.
    send(&ui, "open", "");
    assert_eq!(ui.get_state().name, "Untitled");
    // A file that is no document: the window says so and stays usable.
    PICK.set(Some(odd.clone()));
    send(&ui, "open", "");
    assert_eq!(ui.get_state().name, "Untitled");
    assert!(ui.get_notice().contains("odd.docx"), "{}", ui.get_notice());
    PICK.set(Some(report.clone()));
    send(&ui, "open", "");
    assert_eq!(ui.get_state().name, "report.docx");
    assert!(ui.get_state().stored && !ui.get_state().dirty);
    assert_eq!(ui.get_state().words, 2);
    assert_eq!(ui.get_notice(), "");
    // The window is in use now: the next document gets its own.
    PICK.set(Some(odd));
    send(&ui, "open", "");
    assert_eq!(ASKED.take(), ["odd.docx false"]);
    assert_eq!(ui.get_state().name, "report.docx");
    // Editing, saving and closing go on as for a file opened at the start.
    send(&ui, "text", "zero ");
    send(&ui, "save", "");
    assert!(!ui.get_state().dirty, "{}", ui.get_notice());
    let saved = EditSession::open(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(saved.paragraph_text(0).unwrap(), "zero one");
    ui.hide().unwrap();
    editor.borrow_mut().closed();
    drop((ui, editor));

    // Without a picker of the system the user types the path.
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let _editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    send(&ui, "open", "");
    assert_eq!(ui.get_dialog(), "open");
    send(&ui, "write", &dir.join("none.docx").to_string_lossy());
    assert_eq!(ui.get_dialog(), "open");
    assert!(!ui.get_notice().is_empty());
    send(&ui, "write", &format!("\"{}\"", report.display()));
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(ui.get_state().name, "report.docx");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_page_without_text_can_be_looked_at() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, editor) = edit(document(vec![
        body("first"),
        Block::Break,
        Block::Break,
        body("last"),
    ]));
    assert_eq!(ui.get_state().pages, 3);
    send(&ui, "page", "1");
    assert_eq!((ui.get_state().page, ui.get_notice().as_str()), (1, ""));
    assert_eq!(ui.get_state().caret_height, 0.);
    ui.invoke_hit(100., 100., false);
    assert_eq!((ui.get_state().page, ui.get_notice().as_str()), (1, ""));
    send(&ui, "page", "2");
    assert_eq!(ui.get_state().page, 2);
    send(&ui, "page", "1");
    // Typing goes where the caret is, and shows it.
    send(&ui, "text", "X");
    assert_eq!(ui.get_state().page, 2);
    // It never replaces a selection on a page that is not shown.
    send(&ui, "home", "extend");
    send(&ui, "page", "1");
    send(&ui, "text", "Y");
    assert_eq!(ui.get_state().page, 1);
    assert!(!ui.get_notice().is_empty());
    let text = |block| editor.borrow().session().paragraph_text(block);
    assert_eq!(text(3).unwrap(), "Xlast");
}

#[test]
fn what_cannot_be_edited_is_shown_read_only_with_the_reason() {
    i_slint_backend_testing::init_no_event_loop();
    let mut cut = document(vec![body("first"), Block::Break, body("second")]);
    cut.truncated = true;
    let mut long = document(vec![body("first")]);
    long.blocks
        .extend(std::iter::repeat_n(Block::Break, 100_000));
    let mut empty = document(vec![]);
    empty.truncated = true;
    for (doc, english, arabic) in [
        (cut, "couldn't be read", "تعذّرت قراءة"),
        (long, "too long", "أطول"),
        (empty, "couldn't be read", "تعذّرت قراءة"),
    ] {
        let blocks = doc.blocks.len();
        let (ui, editor) = edit(doc);
        assert!(ui.get_state().read_only);
        assert!(ui.get_notice().contains(english), "{}", ui.get_notice());
        for command in ["text", "enter", "bold", "table", "break"] {
            send(&ui, command, "x");
            assert!(!ui.get_state().dirty, "{command}");
            assert!(ui.get_notice().contains(english), "{command}");
        }
        assert_eq!(editor.borrow().session().document().blocks.len(), blocks);
        if ui.get_state().pages > 1 {
            send(&ui, "page", "1");
            assert_eq!(ui.get_state().page, 1);
        }
        send(&ui, "language", "");
        assert!(ui.get_notice().contains(arabic), "{}", ui.get_notice());
        send(&ui, "language", "");
        // It closes without a question.
        ui.window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        assert_eq!(ui.get_dialog(), "");
    }
}

#[test]
fn the_page_fits_the_window() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, _editor) = edit(document(vec![body("text")]));
    ui.window().set_size(slint::PhysicalSize::new(1360, 840));
    send(&ui, "zoom", "10");
    let before = ui.get_state().zoom;
    send(&ui, "fit", "");
    let state = ui.get_state();
    assert_ne!(state.zoom, before);
    // The outline takes 224 of the 1360 pixels.
    let page = state.w * state.zoom as f32 * 0.0124;
    assert!((1000. ..=1136.).contains(&page), "{page}");
}

#[test]
fn a_missing_file_does_not_replace_the_blank_document() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, _editor) =
        show(EditorController::refused(true, Path::new("تقرير.docx"), "invalid zip").unwrap());
    ui.set_ui_rtl(true);
    send(&ui, "refresh", "");
    assert!(ui.get_notice().contains("تقرير.docx"));
    assert!(!ui.get_state().dirty && !ui.get_state().read_only);
    send(&ui, "text", "س");
    assert_eq!(ui.get_notice(), "");
}
