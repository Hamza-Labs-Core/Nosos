// SPDX-License-Identifier: MPL-2.0
//! The editor is the only window of the app. What reading a document needs is
//! in it: opening another one, search, links, every page, and documents that
//! cannot be edited.
use maktab_kit::files::{self, Answer};
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Cell, Document, Paragraph, Run},
    Desktop, EditorController, EditorWindow, PageView, RecentFiles,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model, SharedString,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

thread_local! {
    static PICK: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
}
fn desktop() -> Desktop {
    Desktop {
        pick: true,
        window: |path| {
            let name = path.map_or("new".into(), |path| {
                path.file_name().unwrap().to_string_lossy()
            });
            ASKED.with_borrow_mut(|asked| asked.push(name.into_owned()));
            true
        },
        browse: |url| {
            ASKED.with_borrow_mut(|asked| asked.push(url.to_owned()));
            true
        },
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
    files::stand_in(|_| match PICK.take() {
        files if files.is_empty() => Answer::Cancelled,
        files => Answer::Files(files),
    });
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
    ui.invoke_hit(
        ui.get_state().page,
        ui.get_state().w / 2.,
        heights[0].1 as f32 + 4.,
        false,
    );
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
        ui.invoke_link_at(state.page, state.x + 3., state.y + state.caret_height / 2.);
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
    PICK.set(vec![odd.clone()]);
    send(&ui, "open", "");
    assert_eq!(ui.get_state().name, "Untitled");
    assert!(ui.get_notice().contains("odd.docx"), "{}", ui.get_notice());
    PICK.set(vec![report.clone()]);
    send(&ui, "open", "");
    assert_eq!(ui.get_state().name, "report.docx");
    assert!(ui.get_state().stored && !ui.get_state().dirty);
    assert_eq!(ui.get_state().words, 2);
    assert_eq!(ui.get_notice(), "");
    // The window is in use now: the next document gets its own.
    PICK.set(vec![odd.clone()]);
    send(&ui, "open", "");
    assert_eq!(ASKED.take(), ["odd.docx"]);
    assert_eq!(ui.get_state().name, "report.docx");
    // The one that is open here does not open again.
    PICK.set(vec![report.clone()]);
    send(&ui, "open", "");
    assert!(ASKED.take().is_empty());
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

    // Several files at once from a new window: the first that is a document
    // opens here, the others beside it.
    let third = dir.join("third.docx");
    std::fs::write(&third, &bytes).unwrap();
    let (ui, editor) = show(EditorController::new(EditSession::new_blank(false), None).unwrap());
    PICK.set(vec![odd, report.clone(), third]);
    send(&ui, "open", "");
    assert_eq!(ui.get_state().name, "report.docx");
    assert_eq!(ASKED.take(), ["third.docx"]);
    // A computer without such a window: the user types the path.
    files::stand_in(|_| Answer::Unavailable);
    send(&ui, "open", "");
    assert_eq!(ui.get_dialog(), "open");
    send(&ui, "cancel", "");
    ui.hide().unwrap();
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
fn a_document_is_saved_where_the_system_window_says() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("nosos-place-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text = |name: &str| {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        let edit = EditSession::open(&bytes).unwrap();
        edit.paragraph_text(0).unwrap().to_owned()
    };
    let answer = |answer: Answer| {
        files::stand_in_save(move |save| {
            assert_eq!(save.kinds.len(), 9);
            assert_eq!(save.kinds[1].1, ["odt"]);
            assert_eq!(save.kinds[0].1, ["docx"]);
            ASKED.with_borrow_mut(|asked| asked.push(save.name.clone()));
            answer.clone()
        });
    };
    let to = |name: &str| Answer::Files(vec![dir.join(name)]);
    let (ui, editor) = show(EditorController::new(EditSession::new_blank(false), None).unwrap());
    send(&ui, "text", "one");
    // Nothing chosen, nothing written, and closing is off again.
    answer(Answer::Cancelled);
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::CloseRequested);
    assert_eq!(ui.get_dialog(), "close");
    send(&ui, "save-close", "");
    assert_eq!(ASKED.take(), ["Untitled.docx"]);
    assert_eq!((ui.get_dialog(), ui.get_notice()), Default::default());
    assert!(ui.get_state().dirty && ui.window().is_visible());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    // The ending is added, and the window goes on with the new file.
    answer(to("first"));
    send(&ui, "save", "");
    assert_eq!(ui.get_state().name, "first.docx");
    assert!(ui.window().is_visible() && !ui.get_state().dirty);
    assert_eq!(text("first.docx"), "one");
    ASKED.take();
    send(&ui, "text", " two");
    send(&ui, "save", "");
    assert!(ASKED.take().is_empty());
    assert_eq!(text("first.docx"), "one two");
    // The system asked before this one is replaced. The first stays.
    let other = write_docx(&document(vec![body("other")])).unwrap();
    std::fs::write(dir.join("other.docx"), &other).unwrap();
    send(&ui, "text", " three");
    answer(to("other.docx"));
    send(&ui, "save-as", "");
    assert_eq!(ui.get_state().name, "other.docx", "{}", ui.get_notice());
    assert_eq!(text("other.docx"), "one two three");
    assert_eq!(text("first.docx"), "one two");
    // Its own file, which another program wrote meanwhile, is not replaced.
    std::fs::write(dir.join("other.docx"), &other).unwrap();
    send(&ui, "text", " four");
    send(&ui, "save-as", "");
    assert!(ui.get_state().dirty && !ui.get_notice().is_empty());
    assert_eq!(text("other.docx"), "other");
    // A computer without such a window: the user types the path.
    answer(Answer::Unavailable);
    send(&ui, "save-as", "");
    assert_eq!(ui.get_dialog(), "save");
    send(&ui, "write", &dir.join("third.docx").to_string_lossy());
    assert_eq!(text("third.docx"), "one two three four");
    // Closing: the window goes once the file is written.
    send(&ui, "text", " five");
    answer(to("fourth.docx"));
    send(&ui, "save-as", "");
    assert!(ui.window().is_visible());
    ui.hide().unwrap();
    editor.borrow_mut().closed();
    drop((ui, editor));
    let (ui, _editor) = show(EditorController::new(EditSession::new_blank(false), None).unwrap());
    send(&ui, "text", "last");
    answer(to("last.docx"));
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::CloseRequested);
    send(&ui, "save-close", "");
    assert!(!ui.window().is_visible());
    assert_eq!(text("last.docx"), "last");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_system_window_asks_where_to_export() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("nosos-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let answer = |answer: Answer| {
        files::stand_in_save(move |save| {
            let endings: Vec<_> = save.kinds.iter().flat_map(|kind| &kind.1).collect();
            assert_eq!(
                endings,
                ["docx", "odt", "md", "txt", "fodt", "ott", "rtf", "dotx", "dotm", "html"]
            );
            answer.clone()
        });
    };
    let to = |name: &str| Answer::Files(vec![dir.join(name)]);
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let (ui, _editor) = show(EditorController::new(EditSession::new_blank(false), None).unwrap());
    send(&ui, "text", "one");
    answer(Answer::Cancelled);
    send(&ui, "export", "");
    assert_eq!((ui.get_dialog(), ui.get_notice()), Default::default());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    // The ending says the format. The work itself is still to be saved.
    for name in ["copy.txt", "copy.md", "copy.html"] {
        answer(to(name));
        send(&ui, "export", "");
        assert!(read(name).contains("one"), "{name}: {}", ui.get_notice());
        assert!(ui.get_state().dirty);
        assert_eq!(ui.get_state().name, "Untitled");
    }
    // The system asked before this one is replaced.
    send(&ui, "text", " two");
    answer(to("copy.txt"));
    send(&ui, "export", "");
    assert!(read("copy.txt").contains("one two"));
    // As a document it is the file being edited from then on.
    answer(to("copy"));
    send(&ui, "export", "");
    assert_eq!(ui.get_state().name, "copy.docx", "{}", ui.get_notice());
    assert!(!ui.get_state().dirty && ui.window().is_visible());
    // A computer without such a window: the user types the path, and a file
    // that is there stays.
    send(&ui, "text", " three");
    answer(Answer::Unavailable);
    send(&ui, "export", "");
    assert_eq!(ui.get_dialog(), "export");
    send(&ui, "write", &dir.join("copy.txt").to_string_lossy());
    assert_eq!(ui.get_dialog(), "export");
    assert!(!read("copy.txt").contains("three"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A virus scanner that looks at the file for a moment does not stop an export
/// over it.
#[cfg(windows)]
#[test]
fn an_export_waits_for_a_program_that_holds_the_file() {
    use std::os::windows::fs::OpenOptionsExt;
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("nosos-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("copy.txt");
    std::fs::write(&file, "old").unwrap();
    let (ui, _editor) = show(EditorController::new(EditSession::new_blank(false), None).unwrap());
    send(&ui, "text", "one");
    let chosen = file.clone();
    files::stand_in_save(move |_| Answer::Files(vec![chosen.clone()]));
    let mut options = std::fs::File::options();
    let held = options.read(true).share_mode(0).open(&file).unwrap();
    let scanner = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(held)
    });
    send(&ui, "export", "");
    scanner.join().unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("one"), "{}", ui.get_notice());
    std::fs::remove_dir_all(&dir).unwrap();
}

fn hold_control(ui: &EditorWindow, key: &str) {
    let control = SharedString::from(Key::Control);
    for event in [
        WindowEvent::KeyPressed {
            text: control.clone(),
        },
        WindowEvent::KeyPressed { text: key.into() },
        WindowEvent::KeyReleased { text: key.into() },
        WindowEvent::KeyReleased { text: control },
    ] {
        ui.window().dispatch_event(event);
    }
}

#[test]
fn new_opens_beside_and_the_shortcuts_work_on_an_arabic_keyboard() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, editor) = edit(document(vec![body("one")]));
    ui.invoke_focus_editor();
    send(&ui, "text", "zero ");
    let before = editor.borrow().session().full_text();
    // Latin and Arabic letters on the same key.
    for (key, arabic) in [("n", false), ("N", false), ("ى", true)] {
        ui.set_ui_rtl(arabic);
        hold_control(&ui, key);
        assert_eq!(ASKED.take(), ["new"], "{key}");
    }
    assert_eq!(editor.borrow().session().full_text(), before);
    assert!(ui.get_state().dirty);
    // From the command field, in both languages.
    let commands = ui.get_commands();
    let row = commands.iter().find(|c| c.id == 64).unwrap();
    assert_eq!(
        (row.en.as_str(), row.ar.as_str()),
        ("New document", "مستند جديد")
    );
    // The others.
    hold_control(&ui, "ئ");
    assert_eq!(editor.borrow().session().full_text(), "one");
    hold_control(&ui, "غ");
    assert_eq!(editor.borrow().session().full_text(), before);
    hold_control(&ui, "لا");
    assert!(ui.get_state().bold);
    hold_control(&ui, "ب");
    assert!(ui.get_finding());
    // From the search box as well, where the keyboard is now.
    hold_control(&ui, "ا");
    assert!(ui.get_replacing());
    send(&ui, "find-close", "");
    files::stand_in(|ask| {
        ASKED.with_borrow_mut(|asked| asked.push(ask.title.clone()));
        Answer::Cancelled
    });
    hold_control(&ui, "خ");
    assert_eq!(ASKED.take(), ["فتح مستند"]);
}

#[test]
fn formatting_marks_are_a_view_only_keyboard_toggle() {
    use maktab_kit::print::{preview::Preview, Cancel};
    use nosos_core::write::write_odt;

    i_slint_backend_testing::init_no_event_loop();
    let mut arabic = paragraph("أ\tب\nج");
    arabic.format.bidi = Some(true);
    let (ui, editor) = edit(document(vec![
        body("a b\u{a0}c\td"),
        Block::Paragraph(Box::new(arabic)),
    ]));
    ui.invoke_focus_editor();
    let snapshot = || {
        let controller = editor.borrow();
        let session = controller.session();
        let doc = session.document();
        let job = nosos_slint::print::to_pdf(doc.clone(), "Marks").unwrap();
        let pdf = Preview::open(Arc::new(job.pdf)).unwrap();
        let pixels = pdf.page(0, 1., &Cancel::default()).unwrap().rgba;
        (
            session.revision(),
            session.is_dirty(),
            write_docx(doc).unwrap(),
            write_odt(doc).unwrap(),
            pixels,
        )
    };
    let before = snapshot();
    assert!(!ui.get_show_formatting());
    assert_eq!(ui.get_formatting().row_count(), 0);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    hold_control(&ui, "*");
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    assert!(ui.get_show_formatting());
    let marks = ui.get_formatting();
    for (label, rtl) in [
        ("·", false),
        ("°", false),
        ("→", false),
        ("→", true),
        ("↵", true),
        ("¶", true),
        ("¶", false),
    ] {
        assert!(
            marks.iter().any(|m| m.label == label && m.rtl == rtl),
            "{label} {rtl}"
        );
    }
    assert_eq!(marks.iter().filter(|m| m.label == "¶").count(), 2);
    for rtl in [false, true] {
        let tab = marks
            .iter()
            .find(|m| m.label == "→" && m.rtl == rtl)
            .unwrap();
        let end = marks
            .iter()
            .find(|m| m.rtl == rtl && m.label == if rtl { "↵" } else { "¶" })
            .unwrap();
        assert_eq!(end.x < tab.x, rtl);
    }
    assert!(before == snapshot());
    send(&ui, "formatting-marks", "");
    assert!(!ui.get_show_formatting());
    assert_eq!(ui.get_formatting().row_count(), 0);
    assert!(before == snapshot());
}

#[test]
fn formatting_marks_reveal_hidden_runs_and_annotate_breaks() {
    i_slint_backend_testing::init_no_event_loop();
    let mut first = paragraph("left");
    let mut hidden = paragraph("unprinted").runs.remove(0);
    hidden.format.hidden = true;
    first.runs.push(hidden);
    first.format.page_break = true;
    let mut column = paragraph("\n").runs.remove(0);
    column.format.column_break = true;
    first.runs.push(column);
    first.runs.extend(paragraph("middle\u{b}").runs);
    first.runs.extend(paragraph("right").runs);
    let mut doc = document(vec![Block::Paragraph(Box::new(first)), body("next")]);
    let mut section = doc.section.clone();
    section.columns = Some(2);
    doc.sections.push((1, section));
    let (ui, editor) = edit(doc);
    assert!(!editor.borrow().session().full_text().contains("unprinted"));
    send(&ui, "formatting-marks", "");
    let marks = ui.get_formatting();
    assert!(ui.get_state().show_hidden);
    // The run is shaped once in the editor, never painted again as a label.
    assert!(!marks.iter().any(|m| m.label == "unprinted"));
    assert_eq!(
        marks.iter().filter(|m| m.label == "Column break").count(),
        2
    );
    for label in ["Page break", "Section break"] {
        assert!(marks.iter().any(|m| m.label == label), "{label}");
    }
    let revision = editor.borrow().session().revision();
    send(&ui, "show-hidden", "");
    assert!(!ui.get_state().show_hidden && !ui.get_show_formatting());
    send(&ui, "show-hidden", "");
    assert!(ui.get_state().show_hidden && !ui.get_show_formatting());
    send(&ui, "formatting-marks", "");
    assert!(ui.get_state().show_hidden && ui.get_show_formatting());
    send(&ui, "formatting-marks", "");
    assert!(!ui.get_state().show_hidden && !ui.get_show_formatting());
    assert_eq!(editor.borrow().session().revision(), revision);
}

#[test]
fn shifted_shortcuts_work_on_an_arabic_keyboard() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, editor) = edit(document(vec![body("one")]));
    ui.set_ui_rtl(true);
    ui.set_dark(true);
    ui.invoke_focus_editor();
    send(&ui, "text", "zero ");
    let typed = editor.borrow().session().full_text();
    let shifted = |key: &str| {
        let shift = SharedString::from(Key::Shift);
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: shift.clone(),
        });
        hold_control(&ui, key);
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: shift });
    };
    send(&ui, "undo", "");
    assert_ne!(editor.borrow().session().full_text(), typed);
    shifted("~");
    assert_eq!(editor.borrow().session().full_text(), typed);
    // The white page and the dark one, with the 9. The kit asks the system
    // which key types ")", and the keyboard here may be an English one.
    ui.global::<PageView>().on_is_nine(|text, _| text == ")");
    let page = || ui.global::<PageView>().get_active();
    let before = page();
    shifted(")");
    assert_ne!(page(), before);
    shifted(")");
    assert_eq!(page(), before);
    shifted("\u{64d}");
    assert_eq!(ui.get_dialog(), "save");
}

#[test]
fn an_answer_about_a_missing_file_goes_back_to_the_dialog() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, editor) = edit(document(vec![body("one")]));
    files::stand_in(|_| Answer::Unavailable);
    send(&ui, "open", "");
    assert_eq!(ui.get_dialog(), "open");
    // A slow disk answers only now.
    let recent = ui.global::<RecentFiles>();
    recent.set_missing("gone.docx".into());
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(60));
    let press = |key: SharedString| {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key });
    };
    press(Key::Escape.into());
    assert_eq!(recent.get_missing(), "");
    // What is typed now goes into the field, not into the page behind it.
    let before = editor.borrow().session().full_text();
    press("x".into());
    assert_eq!(ui.get_destination(), "x");
    assert_eq!(editor.borrow().session().full_text(), before);
}

#[test]
fn a_new_document_turns_with_the_language_until_it_is_used() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, editor) = show(EditorController::new(EditSession::new_blank(false), None).unwrap());
    let runs = |rtl: bool| {
        let state = ui.get_state();
        assert_eq!((state.rtl, state.dirty, state.undo), (rtl, false, false));
        let editor = editor.borrow();
        assert_eq!(editor.session().document().section.rtl == Some(true), rtl);
    };
    runs(false);
    for rtl in [true, false, true] {
        send(&ui, "language", "");
        assert_eq!(ui.get_ui_rtl(), rtl);
        runs(rtl);
    }
    // The theme does not turn it.
    send(&ui, "theme", "");
    runs(true);
    // Once something was typed it stays as it is, also when that is undone.
    send(&ui, "text", "a");
    send(&ui, "language", "");
    assert!(ui.get_state().rtl && ui.get_state().dirty);
    assert_eq!(editor.borrow().session().full_text(), "a");
    send(&ui, "undo", "");
    send(&ui, "language", "");
    send(&ui, "language", "");
    assert!(ui.get_state().rtl && ui.get_state().redo);
    // A document that was opened never turns.
    let (ui, _editor) = edit(document(vec![body("one")]));
    send(&ui, "language", "");
    assert!(!ui.get_state().rtl);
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
    ui.invoke_hit(ui.get_state().page, 100., 100., false);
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
        for command in [
            "text",
            "enter",
            "backspace",
            "delete",
            "bold",
            "bullet",
            "table",
            "break",
        ] {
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

/// Lets time pass until something has happened.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    for _ in 0..250 {
        if done() {
            return;
        }
        pass();
    }
    panic!("{what}");
}
fn pass() {
    std::thread::sleep(std::time::Duration::from_millis(20));
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(60));
}

/// Two recent files on a drive that answers once it is let, and a new window.
struct SlowDrive {
    folder: PathBuf,
    answers: Arc<AtomicBool>,
}
impl SlowDrive {
    fn new(name: &str) -> (Self, EditorWindow, Rc<RefCell<EditorController>>) {
        let folder = std::env::temp_dir().join(format!("nosos-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        // The list leaves out what is in the folder for temporary files.
        maktab_kit::recent::stand_in_temporary(folder.join("none"));
        let store = maktab_kit::recent::Store::at(folder.join("data"));
        let bytes = write_docx(&document(vec![body("from the drive")])).unwrap();
        for name in ["second.docx", "first.docx"] {
            let path = folder.join(name);
            std::fs::write(&path, &bytes).unwrap();
            store.opened(&path).unwrap();
        }
        let answers = Arc::new(AtomicBool::new(false));
        let drive = Self {
            folder,
            answers: answers.clone(),
        };
        files::stand_in_disk(move |_| {
            while !answers.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            true
        });
        let blank = EditorController::new(EditSession::new_blank(false), None).unwrap();
        let (ui, editor) = show(blank.with_recent(&drive.folder.join("data")));
        (drive, ui, editor)
    }
    fn answer(&self) {
        self.answers.store(true, Ordering::SeqCst)
    }
    fn sleep(&self) {
        self.answers.store(false, Ordering::SeqCst)
    }
}
impl Drop for SlowDrive {
    fn drop(&mut self) {
        self.answer();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn a_late_file_waits_until_the_dialog_is_closed() {
    i_slint_backend_testing::init_no_event_loop();
    let (drive, ui, _editor) = SlowDrive::new("late");
    let recent = ui.global::<RecentFiles>();
    let typed = |before: &str| {
        send(&ui, "paragraph", "");
        assert_eq!(ui.get_dialog(), "paragraph");
        let mut form = ui.get_paragraph_form();
        form.before = before.into();
        ui.set_paragraph_form(form);
    };
    let still = |before: &str, name: &str| {
        for _ in 0..12 {
            pass();
            assert_eq!(ui.get_dialog(), "paragraph");
            assert_eq!(ui.get_paragraph_form().before, before);
            assert_eq!(ui.get_state().name, name);
        }
    };
    recent.invoke_open(0);
    assert_eq!(recent.get_opening(), "first.docx");
    typed("12");
    drive.answer();
    wait_for("the drive did not answer", || {
        recent.get_opening().is_empty()
    });
    still("12", "Untitled");
    send(&ui, "cancel", "");
    wait_for("the file did not open", || {
        ui.get_state().name == "first.docx"
    });
    // The window is in use now: the other one opens beside it, and just as late.
    drive.sleep();
    recent.invoke_open(1);
    assert_eq!(recent.get_opening(), "second.docx");
    typed("7");
    drive.answer();
    wait_for("the drive did not answer", || {
        recent.get_opening().is_empty()
    });
    still("7", "first.docx");
    assert!(ASKED.take().is_empty());
    send(&ui, "cancel", "");
    wait_for("the file did not open", || {
        ASKED.with_borrow(|asked| !asked.is_empty())
    });
    assert_eq!(ASKED.take(), ["second.docx"]);
    assert_eq!(ui.get_state().name, "first.docx");
}

#[test]
fn a_new_document_ends_the_wait_for_a_slow_file() {
    i_slint_backend_testing::init_no_event_loop();
    let (drive, ui, _editor) = SlowDrive::new("new");
    let recent = ui.global::<RecentFiles>();
    recent.invoke_open(0);
    assert_eq!(recent.get_opening(), "first.docx");
    send(&ui, "new", "");
    assert_eq!(ASKED.take(), ["new"]);
    assert_eq!(recent.get_opening(), "");
    drive.answer();
    for _ in 0..15 {
        pass();
    }
    assert_eq!(ui.get_state().name, "Untitled");
    assert!(ASKED.take().is_empty());
}

#[test]
fn save_as_offers_document_formats_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    for arabic in [true, false] {
        let (ui, _editor) =
            show(EditorController::new(EditSession::new_blank(arabic), None).unwrap());
        ui.set_ui_rtl(arabic);
        files::stand_in_save(move |save| {
            for (ext, en, ar) in [
                ("rtf", "Rich Text Format", "نص منسق"),
                ("dotx", "Word template", "قالب Word"),
                (
                    "dotm",
                    "Word macro-enabled template",
                    "قالب Word يدعم وحدات الماكرو",
                ),
            ] {
                assert!(save
                    .kinds
                    .iter()
                    .any(|(label, extensions)| extensions.iter().any(|e| e == ext)
                        && label.contains(if arabic { ar } else { en })));
            }
            let (label, _) = save
                .kinds
                .iter()
                .find(|(_, extensions)| extensions.iter().any(|ext| ext == "odt"))
                .unwrap();
            assert!(label.contains(if arabic {
                "نص OpenDocument"
            } else {
                "OpenDocument Text"
            }));
            Answer::Cancelled
        });
        send(&ui, "save-as", "");
        ui.hide().unwrap();
    }
}

#[path = "../../nosos-core/tests/support/legacy.rs"]
mod legacy_fixture;

#[test]
fn keyboard_save_of_an_old_word_file_always_asks_for_a_copy() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("nosos-legacy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bytes = legacy_fixture::sample();
    for ext in ["doc", "docx", "dotx", "rtf"] {
        let path = dir.join(format!("original.{ext}"));
        std::fs::write(&path, &bytes).unwrap();
        let (ui, _editor) =
            show(EditorController::new(EditSession::new_blank(false), None).unwrap());
        files::stand_in(|ask| {
            assert!(ask.kinds[0].1.iter().any(|ext| ext == "doc"));
            Answer::Files(PICK.take())
        });
        PICK.set(vec![path.clone()]);
        ui.invoke_focus_editor();
        hold_control(&ui, "o");
        assert_eq!(ui.get_state().protection, "legacy", "{}", ui.get_notice());
        let dest = dir.join(format!("copy-{ext}.docx"));
        // Exercise the keyboard save in a freshly opened window, before
        // testing the separate refusal to overwrite the source.
        send(&ui, "text", "Edited ");
        assert!(ui.get_state().dirty, "{}", ui.get_notice());
        let chosen = dest.clone();
        files::stand_in_save(move |ask| {
            assert!(ask.name.ends_with(".docx"));
            assert_eq!(ask.kinds[0].1, ["docx"]);
            assert_eq!(ask.kinds[1].1, ["odt"]);
            Answer::Files(vec![chosen.clone()])
        });
        ui.invoke_focus_editor();
        hold_control(&ui, "s");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(
            ui.get_state().protection,
            "",
            "{ext}: {} ({})",
            ui.get_notice(),
            ui.get_dialog()
        );
        let saved = std::fs::read(&dest).unwrap();
        assert!(EditSession::open(&saved)
            .unwrap()
            .full_text()
            .contains("Edited "));
        if ext == "doc" {
            // The system picker adds a supported suffix to an unknown one.
            // Type the exact .doc path instead to test the format refusal.
            files::stand_in_save(|_| Answer::Unavailable);
            send(&ui, "save-as", "");
            assert_eq!(ui.get_dialog(), "save");
            send(&ui, "write", &path.to_string_lossy());
            assert_eq!(ui.get_dialog(), "save");
            assert!(ui.get_notice().contains(".docx"), "{}", ui.get_notice());
            send(&ui, "cancel", "");
        } else {
            // These suffixes are writable, so the picker passes the original
            // path through and the editor must refuse it by file identity.
            let original = path.clone();
            files::stand_in_save(move |_| Answer::Files(vec![original.clone()]));
            send(&ui, "save-as", "");
            assert!(
                ui.get_notice().contains("keep the original safe"),
                "{ext}: expected overwrite refusal, got {:?} for {}",
                ui.get_notice(),
                ui.get_state().name
            );
        }
        assert_eq!(
            ui.get_state().name.as_str(),
            dest.file_name().unwrap().to_str().unwrap()
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        ui.hide().unwrap();
        std::fs::remove_file(dest).unwrap();
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn encrypted_word_notice_is_localized() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, _editor) = show(
        EditorController::refused(
            false,
            Path::new("old.doc"),
            "encrypted legacy Word document",
        )
        .unwrap(),
    );
    assert!(ui.get_notice().contains("encrypted"));
    ui.set_ui_rtl(true);
    send(&ui, "refresh", "");
    assert!(ui.get_notice().contains("مشفّر"));
}

#[test]
fn views_and_comparison_do_not_edit_the_shared_document() {
    i_slint_backend_testing::init_no_event_loop();
    let mut doc = document(vec![body("سلام"), Block::Break, body("Hello")]);
    doc.section.rtl = Some(true);
    let (ui, editor) = edit(doc);
    let before = editor.borrow().session().revision();
    send(&ui, "view", "reading");
    assert!(ui.get_reading() && ui.get_book_rtl());
    assert!(ui.get_state().zoom >= 140);
    send(&ui, "reading-turn", "left");
    assert_eq!(ui.get_state().page, 1);
    for mode in ["web", "draft", "print"] {
        send(&ui, "view", mode);
        assert_eq!(ui.get_continuous(), mode != "print");
    }
    send(&ui, "split", "horizontal");
    assert_eq!(ui.get_split_mode(), 1);
    send(&ui, "split", "compare");
    send(&ui, "sync-scroll", "");
    assert!(ui.get_sync_scroll());
    assert_eq!(ui.get_split_mode(), 2);
    send(&ui, "split", "none");
    assert!(!ui.get_sync_scroll());
    let editor = editor.borrow();
    assert_eq!(before, editor.session().revision());
    assert!(matches!(
        editor.session().document().blocks[1],
        Block::Break
    ));
    assert!(!ui.get_state().dirty);
    ui.hide().unwrap();
}
