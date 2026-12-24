// SPDX-License-Identifier: MPL-2.0
//! Ctrl with Backspace or Delete, on a Mac Option: a word goes, and what is not
//! text never goes unseen. The words themselves are tested in `editor/caret.rs`.
use nosos_slint::{
    nosos_core::{
        edit::EditSession, write::write_docx, Block, Document, Format, Paragraph, Picture, Run,
    },
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    io::{Cursor, Read, Write},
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
fn run(text: &str, format: Format, picture: Option<Picture>) -> Run {
    Run {
        text: text.into(),
        format,
        picture,
    }
}
fn words(text: &str) -> Run {
    run(text, Format::default(), None)
}
fn picture(anchor: Option<[f32; 2]>) -> Run {
    let mut data = Cursor::new(vec![]);
    image::RgbImage::from_pixel(20, 20, image::Rgb([40, 120, 200]))
        .write_to(&mut data, image::ImageFormat::Png)
        .unwrap();
    let picture = Picture {
        data: Some(data.into_inner().into()),
        width: 20.,
        height: 20.,
        anchor,
        ..Default::default()
    };
    run("\u{fffc}", Format::default(), Some(picture))
}
/// A paragraph of these runs in a window.
fn line(runs: Vec<Run>) -> (EditorWindow, Editor) {
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks = vec![Block::Paragraph(Box::new(Paragraph {
        runs,
        format: Format::default(),
    }))];
    show(EditSession::from_document(doc))
}
/// A file with this body.
fn file(body: &str) -> (EditorWindow, Editor) {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(
        zip,
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    )
    .unwrap();
    show(EditSession::open(&zip.finish().unwrap().into_inner()).unwrap())
}
fn p(text: &str) -> String {
    format!("<w:p>{}</w:p>", r(text))
}
fn r(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into())
}
fn caret(ui: &EditorWindow, at: usize) {
    ui.invoke_select_offsets(at as i32, at as i32)
}
fn plain(ui: &EditorWindow, key: Key) {
    let text = SharedString::from(key);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
/// The key with Ctrl, or with Option on a Mac.
fn by_word(ui: &EditorWindow, key: Key) {
    let held = SharedString::from(if cfg!(target_os = "macos") {
        Key::Alt
    } else {
        Key::Control
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: held.clone() });
    plain(ui, key);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: held });
}
fn text(editor: &Editor) -> String {
    editor.borrow().session().paragraph_text(0).unwrap()
}
fn xml(editor: &Editor) -> String {
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    let mut out = String::new();
    zip::ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}

#[test]
fn the_keys_delete_a_word_and_alone_a_letter() {
    let (ui, editor) = line(vec![words("one two three")]);
    send(&ui, "end", "");
    plain(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one two thre");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one two ");
    caret(&ui, 0);
    plain(&ui, Key::Delete);
    assert_eq!(text(&editor), "ne two ");
    by_word(&ui, Key::Delete);
    // On a Mac it goes to the end of the word, elsewhere to the next one.
    let left = if cfg!(target_os = "macos") {
        " two "
    } else {
        "two "
    };
    assert_eq!(text(&editor), left);
    send(&ui, "undo", "");
    assert_eq!(text(&editor), "ne two ");
    // Inside a word, a part of it.
    caret(&ui, 5);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "ne o ");
}

#[test]
fn a_selection_goes_and_nothing_else() {
    for key in [Key::Backspace, Key::Delete] {
        let (ui, editor) = line(vec![words("one two three")]);
        ui.invoke_select_offsets(5, 6);
        by_word(&ui, key);
        assert_eq!(text(&editor), "one to three");
        send(&ui, "undo", "");
        assert_eq!(text(&editor), "one two three");
    }
}

#[test]
fn at_the_edge_of_a_paragraph_two_become_one() {
    let texts = |editor: &Editor| editor.borrow().session().full_text();
    for back in [true, false] {
        let (ui, editor) = file(&[p("one two"), p("three four")].concat());
        let before = texts(&editor);
        if back {
            send(&ui, "block", "1");
            caret(&ui, 0);
            by_word(&ui, Key::Backspace);
        } else {
            caret(&ui, 7);
            by_word(&ui, Key::Delete);
        }
        assert_eq!(text(&editor), "one twothree four");
        send(&ui, "undo", "");
        assert_eq!(texts(&editor), before);
    }
    // There is nothing before the first one and after the last one.
    let (ui, editor) = file(&p("one two"));
    caret(&ui, 0);
    by_word(&ui, Key::Backspace);
    caret(&ui, 7);
    by_word(&ui, Key::Delete);
    assert_eq!(text(&editor), "one two");
    assert!(!ui.get_state().dirty);
}

#[test]
fn a_picture_is_selected_before_it_goes() {
    let runs = || vec![words("one "), picture(None), words(" two")];
    let (ui, editor) = line(runs());
    send(&ui, "end", "");
    by_word(&ui, Key::Backspace);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one \u{fffc}");
    assert!(!ui.get_picture().shown);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one \u{fffc}");
    assert!(ui.get_picture().shown);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one ");
    send(&ui, "undo", "");
    assert_eq!(text(&editor), "one \u{fffc}");
    // Towards the end.
    let (ui, editor) = line(runs());
    caret(&ui, 4);
    by_word(&ui, Key::Delete);
    assert_eq!(text(&editor), "one \u{fffc} two");
    assert!(ui.get_picture().shown);
    by_word(&ui, Key::Delete);
    assert_eq!(text(&editor), "one  two");
}

#[test]
fn a_picture_that_floats_stays() {
    let (ui, editor) = line(vec![
        words("one "),
        picture(Some([60., 300.])),
        words("two"),
    ]);
    send(&ui, "end", "");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one \u{fffc}");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "\u{fffc}");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "\u{fffc}");
}

#[test]
fn the_mark_of_a_note_is_selected_before_it_goes() {
    let note = Format {
        note: Some("f1".into()),
        ..Default::default()
    };
    // The number of the note is not a part of the word it stands at.
    let (ui, editor) = line(vec![words("one two"), run("1", note, None), words(" end")]);
    caret(&ui, 8);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one two1 end");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one two end");
    send(&ui, "undo", "");
    caret(&ui, 7);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "one 1 end");
    by_word(&ui, Key::Delete);
    assert_eq!(text(&editor), "one 1 end");
    by_word(&ui, Key::Delete);
    assert_eq!(text(&editor), "one  end");
}

#[test]
fn a_field_is_selected_before_all_of_it_goes() {
    let field = |code: &str, words: &str| {
        format!(
            r#"<w:p>{}<w:fldSimple w:instr=" {code} ">{}</w:fldSimple>{}</w:p>"#,
            r("by "),
            r(words),
            r(" now")
        )
    };
    let (ui, editor) = file(&field("AUTHOR", "Sara Ali"));
    caret(&ui, 11);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "by Sara  now");
    assert!(xml(&editor).contains("AUTHOR"));
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "by Sara  now");
    assert!(xml(&editor).contains("AUTHOR"));
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "by  now");
    // The number of the page is not text at all.
    let (ui, editor) = file(&field("PAGE", "1"));
    let before = text(&editor);
    caret(&ui, 3);
    by_word(&ui, Key::Delete);
    assert_eq!(text(&editor), before);
    by_word(&ui, Key::Delete);
    assert_eq!(text(&editor), "by  now");
    assert!(!xml(&editor).contains("PAGE"));
}

#[test]
fn the_mark_of_a_list_goes_after_its_words() {
    let (ui, editor) = line(vec![words("one two")]);
    send(&ui, "decimal", "");
    send(&ui, "end", "");
    by_word(&ui, Key::Backspace);
    by_word(&ui, Key::Backspace);
    // The words are gone, the item is still there.
    assert_eq!(ui.get_state().list, "decimal");
    assert_eq!(text(&editor).trim(), "1.");
    by_word(&ui, Key::Backspace);
    assert_eq!(ui.get_state().list, "");
    assert_eq!(text(&editor), "");
    send(&ui, "undo", "");
    assert_eq!(ui.get_state().list, "decimal");
}

#[test]
fn a_table_and_its_cells_stay() {
    let cell = |text: String| {
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{text}</w:tc>"#)
    };
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>"#,
        cell([p("one two"), p("three")].concat()),
        cell(p("four"))
    );
    let (ui, editor) = file(&format!("{table}{}", p("after it")));
    let cells = |doc: &Document| -> Vec<Vec<String>> {
        let Block::Table(rows) = &doc.blocks[0] else {
            panic!("no table")
        };
        let text = |p: &Paragraph| p.runs.iter().map(|r| r.text.as_str()).collect();
        let cells = rows[0].iter();
        cells
            .map(|c| c.paragraphs.iter().map(text).collect())
            .collect()
    };
    let now = || cells(editor.borrow().session().document());
    let before = now();
    // Backspace at the start of a table and after it, Delete at the end of a
    // cell.
    send(&ui, "block", "0");
    caret(&ui, 0);
    by_word(&ui, Key::Backspace);
    assert_eq!(now(), before);
    send(&ui, "block", "1");
    caret(&ui, 0);
    by_word(&ui, Key::Backspace);
    assert_eq!(now(), before);
    assert_eq!(editor.borrow().session().document().blocks.len(), 2);
    // In a cell the words go, and its paragraphs become one.
    send(&ui, "block", "0");
    caret(&ui, 7);
    by_word(&ui, Key::Backspace);
    assert_eq!(now(), [vec!["one ", "three"], vec!["four"]]);
    by_word(&ui, Key::Delete);
    assert_eq!(now(), [vec!["one three"], vec!["four"]]);
    by_word(&ui, Key::Delete);
    assert_eq!(now(), [vec!["one "], vec!["four"]]);
    by_word(&ui, Key::Delete);
    assert_eq!(now(), [vec!["one "], vec!["four"]]);
}
