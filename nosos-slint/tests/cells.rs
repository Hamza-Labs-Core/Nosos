// SPDX-License-Identifier: MPL-2.0
//! The text in a table cell is formatted as any other, and saved so.
use nosos_slint::{
    nosos_core::{
        edit::EditSession,
        write::{export_text, write_docx, ExportFormat},
        Block, Document, Paragraph, Run,
    },
    EditorController, EditorWindow,
};
use slint::{ComponentHandle, Model};
use std::{
    cell::Cell,
    cell::RefCell,
    io::{Cursor, Read, Write},
    rc::Rc,
};

fn show(edit: EditSession) -> (EditorWindow, Rc<RefCell<EditorController>>) {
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
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into())
}
/// The paragraphs of the first cell of the first table.
fn cell(doc: &Document) -> &[Paragraph] {
    let table = doc.blocks.iter().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    &table.unwrap()[0][0].paragraphs
}
fn package(body: &str) -> Vec<u8> {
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
    zip.finish().unwrap().into_inner()
}
fn xml(bytes: &[u8]) -> String {
    let mut out = String::new();
    zip::ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}
/// The text of each run and whether it is bold.
fn bold(runs: &[Run]) -> Vec<(&str, bool)> {
    runs.iter().map(|r| (&*r.text, r.format.bold)).collect()
}

#[test]
fn text_in_a_cell_takes_every_look() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "table", "");
    send(&ui, "text", "one ");
    // What is typed next.
    send(&ui, "italic", "");
    send(&ui, "text", "نص");
    send(&ui, "italic", "");
    ui.invoke_select_offsets(0, 3);
    for (command, value) in [
        ("bold", ""),
        ("underline", ""),
        ("font", "Caladea"),
        ("size", "16"),
        ("ink", "2686eb"),
        ("position", "3"),
        ("raise", ""),
    ] {
        send(&ui, command, value);
        assert_eq!(ui.get_notice(), "", "{command}");
    }
    let state = ui.get_state();
    assert!(state.bold && state.underline && !state.italic);
    assert_eq!(
        (&*state.font, state.size, state.raised),
        ("Caladea", 16., 4.)
    );
    // The paragraph.
    send(&ui, "heading", "2");
    send(&ui, "center", "");
    send(&ui, "spacing", "1.5");
    send(&ui, "rtl", "");
    assert_eq!(ui.get_notice(), "");
    let state = ui.get_state();
    assert_eq!(
        (&*state.align, state.heading, state.rtl),
        ("center", 2, true)
    );
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    // For the check with the Open XML SDK, where CI asks.
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(std::path::Path::new(&folder).join("cells.docx"), &bytes).unwrap();
    }
    let again = EditSession::open(&bytes).unwrap();
    for edit in [editor.borrow().session(), &again] {
        let p = &cell(edit.document())[0];
        assert_eq!((&*p.format.align, p.format.heading), ("center", 2));
        assert_eq!(p.format.bidi, Some(true));
        assert_eq!(p.format.spacing[2], Some(-1.5));
        let first = &p.runs[0];
        assert_eq!(first.text, "one");
        assert!(first.format.bold && first.format.underline);
        assert_eq!(&*first.format.western_font, "Caladea");
        assert_eq!((first.format.size, first.format.raised), (Some(16.), 4.));
        assert_eq!(first.format.color, Some([0x26, 0x86, 0xeb]));
        let last = p.runs.last().unwrap();
        assert!(last.text == "نص" && last.format.italic && last.format.raised == 0.);
    }
    // The other cells are as they were.
    let editor = editor.borrow();
    let Some(Block::Table(rows)) = editor.session().document().blocks.get(1) else {
        panic!()
    };
    assert!(rows[0][1].paragraphs.iter().all(|p| p.format.heading == 0));
}

#[test]
fn each_change_in_a_cell_is_one_step_to_undo() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "table", "");
    send(&ui, "text", "abc");
    ui.invoke_select_offsets(1, 2);
    send(&ui, "bold", "");
    let runs = || cell(editor.borrow().session().document())[0].runs.clone();
    assert_eq!(bold(&runs()), [("a", false), ("b", true), ("c", false)]);
    send(&ui, "center", "");
    let align = || {
        cell(editor.borrow().session().document())[0]
            .format
            .align
            .to_string()
    };
    assert_eq!(align(), "center");
    send(&ui, "undo", "");
    assert_ne!(align(), "center");
    assert_eq!(bold(&runs()).len(), 3);
    send(&ui, "undo", "");
    assert_eq!(bold(&runs()), [("abc", false)]);
    send(&ui, "redo", "");
    assert_eq!(bold(&runs()), [("a", false), ("b", true), ("c", false)]);
    // A part of each kind in the selection.
    ui.invoke_select_offsets(1, 2);
    send(&ui, "raise", "");
    ui.invoke_select_offsets(0, 3);
    assert!(ui.get_state().raised_mixed);
    send(&ui, "raise", "");
    let raised: Vec<_> = runs().iter().map(|r| r.format.raised).collect();
    assert_eq!(raised, [1., 2., 1.]);
}

#[test]
fn a_formatted_cell_of_a_file_keeps_all_that_nosos_does_not_know() {
    let table = r#"<w:tblPr><w:tblStyle w:val="Grid"/><w:tblW w:w="0" w:type="auto"/><w:tblLook w:val="04A0"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>"#;
    let props =
        r#"<w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:noWrap/><w:vAlign w:val="center"/></w:tcPr>"#;
    let first =
        r#"<w:p><w:pPr><w:widowControl w:val="0"/></w:pPr><w:r><w:t>first</w:t></w:r></w:p>"#;
    let look = r#"<w:lang w:val="fr-FR"/>"#;
    let second = format!(
        r#"<w:p><w:pPr><w:widowControl w:val="0"/></w:pPr><w:proofErr w:type="spellStart"/><w:r><w:rPr>{look}</w:rPr><w:t>second</w:t></w:r></w:p>"#
    );
    let other = format!(r#"<w:tc>{props}<w:p><w:r><w:t>other</w:t></w:r></w:p></w:tc>"#);
    let body = format!(
        "<w:tbl>{table}<w:tr><w:tc>{props}{first}{second}</w:tc>{other}</w:tr></w:tbl><w:p/>"
    );
    let source = package(&body);
    let mut edit = EditSession::open(&source).unwrap();
    // The second paragraph of the cell.
    let at = (0, Some((0, 0, 1)));
    let patch = nosos_slint::nosos_core::edit::RunFormatPatch {
        bold: Some(true),
        ..Default::default()
    };
    edit.format_cell_text(at, 0..3, &patch).unwrap();
    // Nothing new is nothing to undo.
    let revision = edit.revision();
    edit.format_cell_text(at, 0..3, &patch).unwrap();
    edit.format_cell_text(at, 2..2, &patch).unwrap();
    assert_eq!(edit.revision(), revision);
    assert!(edit.format_cell_text(at, 0..99, &patch).is_err());
    assert!(edit
        .format_cell_text((0, Some((0, 5, 0))), 0..1, &patch)
        .is_err());
    let saved = write_docx(edit.document()).unwrap();
    let written = xml(&saved);
    for kept in [
        table,
        props,
        first,
        &other,
        r#"<w:proofErr w:type="spellStart"/>"#,
    ] {
        assert!(written.contains(kept), "{kept}: {written}");
    }
    assert_eq!(written.matches(look).count(), 2, "{written}");
    let again = EditSession::open(&saved).unwrap();
    let paragraphs = cell(again.document());
    assert_eq!(bold(&paragraphs[0].runs), [("first", false)]);
    assert_eq!(bold(&paragraphs[1].runs), [("sec", true), ("ond", false)]);
    assert!(edit.undo());
    assert!(write_docx(edit.document()).unwrap() == source);
}

/// A table of one cell with these paragraphs, on this colour.
fn one_cell(paragraphs: &str, fill: &str) -> Vec<u8> {
    package(&format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{fill}"/></w:tcPr>{paragraphs}</w:tc></w:tr></w:tbl><w:p/>"#
    ))
}
fn words(editor: &Rc<RefCell<EditorController>>) -> Vec<String> {
    let editor = editor.borrow();
    let text = |p: &Paragraph| p.runs.iter().map(|r| r.text.as_str()).collect();
    cell(editor.session().document()).iter().map(text).collect()
}

#[test]
fn typing_works_in_every_paragraph_of_a_cell() {
    let source = one_cell(
        "<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p>",
        "auto",
    );
    let (ui, editor) = show(EditSession::open(&source).unwrap());
    let says = |notice: &str| assert_eq!(ui.get_notice(), notice);
    send(&ui, "block", "0");
    send(&ui, "end", "");
    // Bold for what is typed next.
    send(&ui, "bold", "");
    assert!(ui.get_state().bold);
    send(&ui, "text", " نص");
    send(&ui, "text", "x");
    says("");
    assert_eq!(words(&editor), ["one نصx", "two"]);
    send(&ui, "right", "");
    send(&ui, "text", "to ");
    send(&ui, "delete", "");
    says("");
    assert_eq!(words(&editor), ["one نصx", "to wo"]);
    send(&ui, "backspace", "");
    assert_eq!(words(&editor), ["one نصx", "towo"]);
    let saved = write_docx(editor.borrow().session().document()).unwrap();
    let again = EditSession::open(&saved).unwrap();
    let runs = &cell(again.document())[0].runs;
    let is_bold = |r: &&Run| r.format.bold || r.format.cs_bold == Some(true);
    let bold: String = runs.iter().filter(is_bold).map(|r| &*r.text).collect();
    assert_eq!(bold.trim(), "نصx");
    assert_eq!(runs[0].text.trim(), "one");
    assert!(!runs[0].format.bold);
    // Each line is a paragraph.
    send(&ui, "commit", "a\nb");
    says("");
    assert_eq!(words(&editor), ["one نصx", "toa", "bwo"]);
    send(&ui, "undo", "");
    for _ in 0..5 {
        send(&ui, "undo", "");
    }
    assert_eq!(words(&editor), ["one", "two"]);
}

#[test]
fn a_selection_shows_on_the_colour_of_a_cell() {
    for (fill, deep) in [
        ("auto", false),
        ("DDEEFF", false),
        ("1F3864", false),
        ("2F6F8F", true),
        ("2686EB", true),
        ("5B9BD5", true),
    ] {
        let source = one_cell("<w:p><w:r><w:t>one two</w:t></w:r></w:p>", fill);
        let (ui, _editor) = show(EditSession::open(&source).unwrap());
        send(&ui, "block", "0");
        ui.invoke_select_offsets(0, 3);
        let marks: Vec<_> = ui.get_marks().iter().collect();
        assert_eq!(marks.len(), 1, "{fill}");
        assert_eq!(marks[0].deep, deep, "{fill}");
    }
}

#[test]
fn markdown_keeps_the_looks_of_a_cell() {
    let look = |look: &str, text: &str| {
        format!(r#"<w:r><w:rPr>{look}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let paragraph = [
        look("<w:b/>", "bold "),
        look("<w:i/>", "italic"),
        look("", " a|b "),
        look("<w:strike/>", "old"),
    ];
    let source = one_cell(
        &format!(
            "<w:p>{}</w:p><w:p>{}</w:p>",
            paragraph.concat(),
            look("<w:b/>", "next")
        ),
        "auto",
    );
    let edit = EditSession::open(&source).unwrap();
    let text = export_text(edit.document(), ExportFormat::Markdown).unwrap();
    assert!(
        text.contains(r"| **bold** *italic* a\|b ~~old~~ **next** |"),
        "{text}"
    );
}

/// The file as it is saved, and as it is read again. CI checks the ones it
/// keeps with the Open XML SDK.
fn saved(editor: &Rc<RefCell<EditorController>>, name: &str) -> (EditSession, String) {
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::path::Path::new(&folder).join(format!("cell-lists-{name}.docx"));
        std::fs::write(file, &bytes).unwrap();
    }
    (EditSession::open(&bytes).unwrap(), xml(&bytes))
}

#[test]
fn enter_makes_a_paragraph_in_the_cell() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "table", "");
    // There is a paragraph after the table, and one step takes both away.
    let blocks = || editor.borrow().session().block_count();
    assert_eq!(blocks(), 3);
    send(&ui, "undo", "");
    assert_eq!(blocks(), 1);
    send(&ui, "redo", "");
    send(&ui, "block", "1");
    send(&ui, "text", "one two");
    ui.invoke_select_offsets(3, 4);
    send(&ui, "enter", "");
    send(&ui, "text", "نص ");
    assert_eq!(ui.get_notice(), "");
    assert_eq!(words(&editor), ["one", "نص two"]);
    let (again, _) = saved(&editor, "enter");
    let texts = |doc: &Document| cell(doc).len();
    assert_eq!(texts(again.document()), 2);
    // And back, from either side.
    send(&ui, "home", "");
    send(&ui, "backspace", "");
    assert_eq!(words(&editor), ["oneنص two"]);
    send(&ui, "undo", "");
    send(&ui, "block", "1");
    send(&ui, "end", "");
    send(&ui, "delete", "");
    assert_eq!(words(&editor), ["oneنص two"]);
    // At the start and the end of a cell there is nothing to join.
    send(&ui, "home", "");
    let revision = editor.borrow().session().revision();
    send(&ui, "backspace", "");
    send(&ui, "end", "");
    send(&ui, "delete", "");
    assert_eq!(editor.borrow().session().revision(), revision);
    assert_eq!(blocks(), 3);
}

#[test]
fn a_list_in_a_cell_is_made_as_on_the_page() {
    for (command, marks) in [("decimal", ["1.", "2.", "3."]), ("bullet", ["•"; 3])] {
        let (ui, editor) = show(EditSession::new_blank(false));
        send(&ui, "table", "");
        send(&ui, "text", "one");
        send(&ui, command, "");
        assert_eq!(ui.get_notice(), "");
        assert_eq!(ui.get_state().list, command);
        // The caret is where it was in the text.
        send(&ui, "enter", "");
        send(&ui, "text", "two");
        send(&ui, "commit", "\nthree");
        assert_eq!(ui.get_notice(), "");
        let check = |words: &[String], marks: &[&str], texts: &[&str]| {
            assert_eq!(words.len(), texts.len(), "{words:?}");
            for (i, word) in words.iter().enumerate() {
                assert!(word.starts_with(marks[i]), "{words:?}");
                assert!(word.ends_with(texts[i]), "{words:?}");
            }
        };
        check(&words(&editor), &marks, &["one", "two", "three"]);
        let (again, written) = saved(&editor, command);
        assert_eq!(written.matches("<w:numPr>").count(), 3, "{written}");
        let again = Rc::new(RefCell::new(EditorController::new(again, None).unwrap()));
        check(&words(&again), &marks, &["one", "two", "three"]);
        let indents = |editor: &Rc<RefCell<EditorController>>| {
            cell(editor.borrow().session().document())[0].format.indent
        };
        assert_eq!(indents(&again), indents(&editor));
        assert_eq!(indents(&editor), [36., 0., -18.]);
        // Enter twice ends the list.
        send(&ui, "enter", "");
        send(&ui, "enter", "");
        send(&ui, "text", "after");
        assert_eq!(ui.get_state().list, "");
        assert_eq!(words(&editor).last().unwrap(), "after");
        // Backspace after the number takes it away, and the numbers go on.
        send(&ui, "block", "1");
        send(&ui, "home", "");
        send(&ui, "backspace", "");
        let now = words(&editor);
        assert_eq!(now[0], "one");
        check(&now[1..3], &marks, &["two", "three"]);
        // The same button puts it back.
        send(&ui, command, "");
        check(&words(&editor)[..3], &marks, &["one", "two", "three"]);
        send(&ui, command, "");
        assert_eq!(words(&editor)[0], "one");
        saved(&editor, &format!("{command}-after"));
        while editor.borrow().session().can_undo() {
            send(&ui, "undo", "");
        }
        assert_eq!(editor.borrow().session().block_count(), 1);
    }
}

/// A file with a table of 12 rows, each with an empty item of one list, and the
/// block the table is.
fn numbered(format: &str) -> (Vec<u8>, usize) {
    let mut edit = EditSession::new_blank(false);
    edit.insert_table(0, 12, 1).unwrap();
    let block = edit.block_count();
    let block = (0..block).find(|i| matches!(edit.document().blocks[*i], Block::Table(_)));
    let block = block.unwrap();
    edit.edit_cell(block, (0, 0), |cell| cell.set_list(0, 0, "decimal"))
        .unwrap();
    let mut doc = edit.document().clone();
    let item = cell(&doc)[0].clone();
    for list in doc.lists.values_mut() {
        list.levels[0].format = format.into()
    }
    let Block::Table(rows) = &mut doc.blocks[block] else {
        panic!()
    };
    for row in rows {
        row[0].paragraphs = vec![item.clone()]
    }
    (write_docx(&doc).unwrap(), block)
}

/// A list with an item in each row counts on over the table, so the number of
/// an item can be shorter or longer than the one it has in its cell alone.
/// What is typed after each change is where the caret is.
#[test]
fn the_caret_stays_in_the_text_when_the_numbers_change() {
    let back = [("enter", ""), ("backspace", ""), ("backspace", "")];
    type Steps = Vec<(&'static str, &'static str)>;
    let cases: [(&str, usize, Steps, &[&str]); 9] = [
        // Joined with Backspace.
        (
            "decimal",
            9,
            [&[("text", "one")][..], &back].concat(),
            &["10.  onex"],
        ),
        (
            "lowerRoman",
            2,
            [
                &[
                    ("text", "a"),
                    ("enter", ""),
                    ("text", "b"),
                    ("enter", ""),
                    ("text", "c"),
                ][..],
                &back,
            ]
            .concat(),
            &["iii.  a", "iv.  b", "v.  cx"],
        ),
        // Joined with Delete at the end of the first.
        (
            "decimal",
            9,
            vec![
                ("text", "one"),
                ("enter", ""),
                ("text", "two"),
                ("up", ""),
                ("end", ""),
                ("delete", ""),
            ],
            &["10.  onextwo"],
        ),
        // Joined, undone and done again.
        (
            "decimal",
            9,
            [&[("text", "one")][..], &back, &[("undo", ""), ("redo", "")]].concat(),
            &["10.  onex"],
        ),
        (
            "decimal",
            9,
            [&[("text", "one")][..], &back, &[("undo", ""), ("undo", "")]].concat(),
            &["10.  one", "11.  x"],
        ),
        // A selection that is replaced by Enter, by lines, and by nothing.
        (
            "decimal",
            9,
            vec![("text", "one two"), ("word-left", "extend"), ("enter", "")],
            &["10.  one ", "11.  x"],
        ),
        (
            "decimal",
            9,
            vec![("text", "one"), ("home", "extend"), ("commit", "a\nb")],
            &["10.  a", "11.  bx"],
        ),
        (
            "decimal",
            9,
            vec![("text", "one"), ("home", "extend"), ("delete", "")],
            &["10.  x"],
        ),
        // Another kind of list.
        (
            "decimal",
            9,
            vec![("text", "one"), ("bullet", "")],
            &["•  onex"],
        ),
    ];
    for (format, row, steps, expected) in cases {
        let (bytes, block) = numbered(format);
        let (ui, editor) = show(EditSession::open(&bytes).unwrap());
        send(&ui, "block", &block.to_string());
        for _ in 0..row {
            send(&ui, "down", "");
        }
        for (command, value) in steps.iter().chain([&("text", "x")]) {
            send(&ui, command, value);
            assert_eq!(ui.get_notice(), "", "{command} in {steps:?}");
        }
        let editor = editor.borrow();
        let Block::Table(rows) = &editor.session().document().blocks[block] else {
            panic!()
        };
        let words = |p: &Paragraph| p.runs.iter().map(|r| &*r.text).collect::<String>();
        let words: Vec<_> = rows[row][0].paragraphs.iter().map(words).collect();
        assert_eq!(words, expected, "{steps:?}");
    }
}

#[test]
fn the_caret_stays_in_the_text_when_the_number_is_shorter() {
    let (bytes, block) = numbered("lowerRoman");
    for (row, number, next) in [(3, "iv.", "v."), (8, "ix.", "x.")] {
        let (ui, editor) = show(EditSession::open(&bytes).unwrap());
        send(&ui, "block", &block.to_string());
        for _ in 0..row {
            send(&ui, "down", "");
        }
        send(&ui, "text", "one");
        send(&ui, "enter", "");
        send(&ui, "text", "x");
        assert_eq!(ui.get_notice(), "");
        let editor = editor.borrow();
        let Block::Table(rows) = &editor.session().document().blocks[block] else {
            panic!()
        };
        let words = |p: &Paragraph| p.runs.iter().map(|r| &*r.text).collect::<String>();
        let words: Vec<_> = rows[row][0].paragraphs.iter().map(words).collect();
        assert_eq!(words.len(), 2, "{words:?}");
        assert!(words[0].starts_with(number) && words[0].ends_with("one"));
        assert!(
            words[1].starts_with(next) && words[1].ends_with('x'),
            "{words:?}"
        );
    }
}

#[test]
fn a_list_in_a_cell_runs_from_right_to_left() {
    let (ui, editor) = show(EditSession::new_blank(true));
    send(&ui, "table", "");
    send(&ui, "text", "أول");
    send(&ui, "decimal", "");
    send(&ui, "enter", "");
    send(&ui, "text", "ثان");
    assert_eq!(ui.get_notice(), "");
    let (again, _) = saved(&editor, "rtl");
    for doc in [editor.borrow().session().document(), again.document()] {
        let paragraphs = cell(doc);
        assert_eq!(paragraphs.len(), 2);
        assert!(paragraphs.iter().all(|p| p.format.bidi == Some(true)));
        assert!(paragraphs[1].runs[0].text.starts_with("2."));
    }
}

#[test]
fn a_file_that_ends_with_a_table_can_go_on() {
    let source = one_cell("<w:p><w:r><w:t>one</w:t></w:r></w:p>", "auto");
    let mut edit = EditSession::open(&source).unwrap();
    // The paragraph after the table goes.
    let mut doc = edit.document().clone();
    doc.blocks.truncate(edit.block_count().min(1));
    edit = EditSession::from_document(doc);
    let (ui, editor) = show(edit);
    send(&ui, "block", "0");
    send(&ui, "down", "");
    send(&ui, "text", "after");
    assert_eq!(ui.get_notice(), "");
    let text = editor.borrow().session().full_text();
    assert_eq!(text, "one\nafter");
}

#[test]
fn the_arrows_go_up_and_down_a_column() {
    for rtl in [false, true] {
        let (ui, editor) = show(EditSession::new_blank(rtl));
        send(&ui, "text", "above");
        send(&ui, "table", "");
        for text in ["a", "b", "c", "d"] {
            send(&ui, "text", text);
            send(&ui, "enter", "");
            send(&ui, "text", text);
            // In the last cell it would add a row.
            if text != "d" {
                send(&ui, "next", "")
            }
        }
        let run = |keys: &[&str], mark: &str| {
            for key in keys {
                send(&ui, key, "");
            }
            send(&ui, "text", mark);
            let editor = editor.borrow();
            let text = editor.session().full_text();
            let place = text
                .split(['\n', '\t'])
                .position(|part| part.contains(mark));
            drop(editor);
            send(&ui, "undo", "");
            place
        };
        send(&ui, "block", "1");
        let all = editor.borrow().session().full_text();
        // From the first line of the first cell, to its second line, and on
        // to the cell under it, not to the one beside it.
        let below = run(&["down", "down"], "X").unwrap();
        let text = all.split(['\n', '\t']).nth(below).unwrap();
        assert!(text.contains('c'), "{all:?} {below}");
        // Out of the table, and back into it from below.
        let after = run(&["down", "down"], "Y").unwrap();
        assert_eq!(after + 1, all.split(['\n', '\t']).count());
        let inside = run(&["up"], "Z").unwrap();
        assert!(inside < after);
        assert_eq!(ui.get_notice(), "");
    }
}

/// A field with this instruction and the result it had in the file.
fn field(code: &str, result: &str) -> String {
    let mark = |kind| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    format!(
        r#"<w:p>{}<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>{}<w:r><w:t>{result}</w:t></w:r>{}</w:p>"#,
        mark("begin"),
        mark("separate"),
        mark("end")
    )
}

#[test]
fn fields_in_a_cell_are_shown_and_updated() {
    let code = r#"IF 1 = 1 "new" "other""#;
    let (ui, editor) = show(EditSession::open(&one_cell(&field(code, "old"), "auto")).unwrap());
    send(&ui, "block", "0");
    ui.invoke_select_offsets(0, 3);
    send(&ui, "field-code", "");
    assert_eq!(ui.get_notice(), "");
    assert_eq!(ui.get_dialog(), "field-code");
    assert_eq!(ui.get_field_instruction(), code);
    send(&ui, "field-update", "");
    assert_eq!(ui.get_notice(), "");
    assert_eq!(words(&editor), ["new"]);
    send(&ui, "undo", "");
    assert_eq!(words(&editor), ["old"]);
}

/// The whole document is selected, and it begins with a table.
#[test]
fn all_fields_are_updated_with_those_in_tables() {
    let code = r#"IF 1 = 1 "new" "other""#;
    let table =
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:tcPr/>"#;
    let body = format!("{table}{0}</w:tc></w:tr></w:tbl>{0}", field(code, "old"));
    let (ui, editor) = show(EditSession::open(&package(&body)).unwrap());
    send(&ui, "block", "1");
    send(&ui, "all", "");
    send(&ui, "field-update", "");
    // It went well, so this still says what is selected.
    assert_eq!(ui.get_notice(), "Paragraphs selected across tables: 2");
    assert_eq!(words(&editor), ["new"]);
    assert_eq!(editor.borrow().session().paragraph_text(1).unwrap(), "new");
    send(&ui, "undo", "");
    assert_eq!(words(&editor), ["old"]);
    assert_eq!(editor.borrow().session().paragraph_text(1).unwrap(), "old");
}
