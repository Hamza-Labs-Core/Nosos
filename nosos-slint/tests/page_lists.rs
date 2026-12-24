// SPDX-License-Identifier: MPL-2.0
//! Lists made on the page are those of Word: with indents, and with marks that
//! are part of the text.
use nosos_slint::{
    nosos_core::{
        edit::{DocPos, DocRange, EditSession, RunFormatPatch},
        write::{export_text, write_docx, ExportFormat},
        Block, Document, Paragraph, ThemeColor,
    },
    EditorController, EditorWindow,
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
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
    ui.invoke_dispatch(command.into(), value.into());
    assert_eq!(ui.get_notice(), "", "{command}");
}
fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
    let found = doc.blocks.iter().filter_map(|b| match b {
        Block::Paragraph(p) => Some(&**p),
        _ => None,
    });
    found.collect()
}
/// The text of each paragraph, with one space after its mark.
fn lines(doc: &Document) -> Vec<String> {
    let text = |p: &&Paragraph| p.runs.iter().map(|r| &*r.text).collect::<String>();
    let words = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    paragraphs(doc).iter().map(|p| words(text(p))).collect()
}
fn now(editor: &Rc<RefCell<EditorController>>) -> Vec<String> {
    lines(editor.borrow().session().document())
}
/// The file as it is saved. CI checks the ones it keeps with the Open XML SDK.
fn saved(editor: &Rc<RefCell<EditorController>>, name: &str) -> EditSession {
    kept(editor.borrow().session().document(), name)
}
fn kept(doc: &Document, name: &str) -> EditSession {
    let bytes = write_docx(doc).unwrap();
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::path::Path::new(&folder).join(format!("page-lists-{name}.docx"));
        std::fs::write(file, &bytes).unwrap();
    }
    EditSession::open(&bytes).unwrap()
}

#[test]
fn a_list_on_the_page_has_its_marks_and_indents() {
    for (command, items) in [
        ("decimal", ["1. one", "2. two", "3. three"]),
        ("bullet", ["• one", "• two", "• three"]),
    ] {
        for rtl in [false, true] {
            let (ui, editor) = show(EditSession::new_blank(rtl));
            send(&ui, "text", "one");
            send(&ui, command, "");
            assert_eq!(ui.get_state().list, command);
            send(&ui, "enter", "");
            send(&ui, "text", "two");
            send(&ui, "commit", "\nthree");
            assert_eq!(now(&editor), items);
            let again = saved(&editor, &format!("{command}-{rtl}"));
            assert_eq!(lines(again.document()), items);
            for doc in [editor.borrow().session().document(), again.document()] {
                for p in paragraphs(doc) {
                    assert_eq!(p.format.indent, [36., 0., -18.]);
                }
            }
            // Enter in an item without text ends the list.
            send(&ui, "enter", "");
            send(&ui, "enter", "");
            send(&ui, "text", "after");
            assert_eq!(ui.get_state().list, "");
            assert_eq!(now(&editor)[3..], ["after"]);
            let session = editor.borrow().session().document().clone();
            assert_eq!(paragraphs(&session)[3].format.indent, [0.; 3]);
            while ui.get_state().undo {
                send(&ui, "undo", "");
            }
            assert_eq!(now(&editor), [""]);
        }
    }
}

#[test]
fn several_paragraphs_become_a_list_and_text_again() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "commit", "one\ntwo\nthree\nfour");
    send(&ui, "all", "");
    send(&ui, "decimal", "");
    let all = ["1. one", "2. two", "3. three", "4. four"];
    assert_eq!(now(&editor), all);
    // The selection stays, for the other button.
    send(&ui, "bullet", "");
    assert_eq!(now(&editor)[3], "• four");
    send(&ui, "undo", "");
    assert_eq!(now(&editor), all);
    // Backspace after a number takes the item out, and the others count on.
    send(&ui, "block", "1");
    send(&ui, "home", "");
    send(&ui, "backspace", "");
    assert_eq!(now(&editor), ["1. one", "two", "2. three", "3. four"]);
    // The button puts it back into the list it was in.
    send(&ui, "decimal", "");
    assert_eq!(now(&editor), all);
    let text = export_text(
        editor.borrow().session().document(),
        ExportFormat::PlainText,
    );
    assert!(text.unwrap().contains("4."));
    send(&ui, "all", "");
    send(&ui, "decimal", "");
    assert_eq!(now(&editor), ["one", "two", "three", "four"]);
}

/// What is deleted, typed over or pasted over leaves the numbers in order, on
/// the page as in the file, and undo brings all of them back.
#[test]
fn the_numbers_follow_a_change_of_the_selection() {
    let list = || {
        let (ui, editor) = show(EditSession::new_blank(false));
        send(&ui, "commit", "a\nb\nc\nd\ne");
        send(&ui, "all", "");
        send(&ui, "decimal", "");
        (ui, editor)
    };
    let all = ["1. a", "2. b", "3. c", "4. d", "5. e"];
    // From the end of the second item to the end of the fourth.
    let (ui, editor) = list();
    let select = |ui: &EditorWindow| {
        send(ui, "block", "1");
        send(ui, "end", "");
        send(ui, "down", "extend");
        send(ui, "down", "extend");
    };
    select(&ui);
    send(&ui, "delete", "");
    assert_eq!(now(&editor), ["1. a", "2. b", "3. e"]);
    assert_eq!(lines(saved(&editor, "cut").document()), now(&editor));
    send(&ui, "text", "x");
    assert_eq!(now(&editor)[1], "2. bx");
    send(&ui, "undo", "");
    send(&ui, "undo", "");
    assert_eq!(now(&editor), all);
    select(&ui);
    send(&ui, "text", "y");
    assert_eq!(now(&editor), ["1. a", "2. by", "3. e"]);
    send(&ui, "undo", "");
    assert_eq!(now(&editor), all);
    // All of it: the first item stays one.
    send(&ui, "all", "");
    send(&ui, "text", "x");
    assert_eq!(now(&editor), ["1. x"]);
    send(&ui, "all", "");
    send(&ui, "commit", "p\nq");
    assert_eq!(now(&editor), ["1. p", "2. q"]);
    send(&ui, "text", "r");
    assert_eq!(now(&editor), ["1. p", "2. qr"]);
    send(&ui, "all", "");
    send(&ui, "delete", "");
    assert_eq!(now(&editor), ["1."]);
    // Enter ends the list, as in any item without text.
    send(&ui, "enter", "");
    assert_eq!(
        (now(&editor), &*ui.get_state().list),
        (vec![String::new()], "")
    );
}

/// The same in a cell, where the number belongs to the item too.
#[test]
fn all_the_text_of_an_item_in_a_cell_gives_way_to_lines() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "table", "");
    send(&ui, "text", "old");
    send(&ui, "decimal", "");
    send(&ui, "all", "");
    send(&ui, "commit", "one\ntwo");
    let editor = editor.borrow();
    let blocks = &editor.session().document().blocks;
    let table = blocks.iter().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    let text = |p: &Paragraph| p.runs.iter().map(|r| &*r.text).collect::<String>();
    let words: Vec<_> = table.unwrap()[0][0].paragraphs.iter().map(text).collect();
    assert_eq!(words.len(), 2, "{words:?}");
    assert!(words[0].starts_with("1.") && words[0].ends_with("one"));
    assert!(words[1].starts_with("2.") && words[1].ends_with("two"));
}

/// The numbers get one digit less and one more again, with the caret after
/// them. Letters and digits of Arabic take more bytes, not more places.
#[test]
fn the_caret_stays_in_the_text_when_a_number_loses_a_digit() {
    for (format, ninth, tenth) in [
        ("decimal", "9.", "10."),
        ("lowerRoman", "ix.", "x."),
        ("hindiNumbers", "\u{0669}.", "\u{0661}\u{0660}."),
    ] {
        let mut edit = EditSession::new_blank(format == "hindiNumbers");
        let start = DocRange::collapsed(DocPos::new(0, 0));
        edit.replace_selection(start, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj", None)
            .unwrap();
        edit.set_list(0, 9, "decimal").unwrap();
        let mut doc = edit.document().clone();
        for list in doc.lists.values_mut() {
            list.levels[0].format = format.into()
        }
        let file = write_docx(&doc).unwrap();
        let (ui, editor) = show(EditSession::open(&file).unwrap());
        assert_eq!(now(&editor)[9], format!("{tenth} j"));
        send(&ui, "block", "0");
        send(&ui, "end", "");
        send(&ui, "down", "extend");
        send(&ui, "delete", "");
        assert_eq!(now(&editor)[8], format!("{ninth} j"));
        send(&ui, "undo", "");
        assert_eq!(now(&editor)[9], format!("{tenth} j"));
        send(&ui, "redo", "");
        assert_eq!(now(&editor)[8], format!("{ninth} j"));
        send(&ui, "block", "8");
        send(&ui, "end", "");
        send(&ui, "commit", "\nk");
        send(&ui, "text", "x");
        assert_eq!(now(&editor)[9], format!("{tenth} kx"));
        send(&ui, "home", "");
        send(&ui, "text", "y");
        assert_eq!(now(&editor)[9], format!("{tenth} ykx"));
        let again = saved(&editor, &format!("digits-{format}"));
        assert_eq!(lines(again.document()), now(&editor));
    }
}

/// Lines pasted over a selection that ends in the text of another paragraph
/// leave what is left of it as it was.
#[test]
fn the_rest_of_the_last_paragraph_keeps_its_kind() {
    let start = |items: (usize, usize)| {
        let mut edit = EditSession::new_blank(false);
        let start = DocRange::collapsed(DocPos::new(0, 0));
        edit.replace_selection(start, "ab\ncd\nef\ngh", None)
            .unwrap();
        edit.set_list(items.0, items.1, "decimal").unwrap();
        edit
    };
    let after = |edit: &EditSession, block: usize, letter: char| {
        let text = edit.paragraph_text(block).unwrap();
        DocPos::new(block, text.find(letter).unwrap() + 1)
    };
    // From plain text into an item.
    let mut edit = start((1, 3));
    let before = lines(edit.document());
    assert_eq!(before, ["ab", "1. cd", "2. ef", "3. gh"]);
    let range = DocRange::new(after(&edit, 0, 'a'), after(&edit, 1, 'c'));
    let at = edit.replace_selection(range, "x\ny\nz", None).unwrap();
    assert_eq!(
        lines(edit.document()),
        ["ax", "y", "1. zd", "2. ef", "3. gh"]
    );
    assert_eq!(at, after(&edit, 2, 'z'));
    let again = kept(edit.document(), "into-item");
    for doc in [edit.document(), again.document()] {
        let indents: Vec<_> = paragraphs(doc).iter().map(|p| p.format.indent[0]).collect();
        assert_eq!(indents, [0., 0., 36., 36., 36.]);
    }
    assert_eq!(lines(again.document()), lines(edit.document()));
    assert!(edit.undo());
    assert_eq!(lines(edit.document()), before);
    assert!(edit.redo());
    assert_eq!(lines(edit.document())[2], "1. zd");
    // From an item into plain text.
    let mut edit = start((0, 1));
    let before = lines(edit.document());
    assert_eq!(before, ["1. ab", "2. cd", "ef", "gh"]);
    let range = DocRange::new(after(&edit, 1, 'c'), after(&edit, 2, 'e'));
    let at = edit.replace_selection(range, "x\ny\nz", None).unwrap();
    assert_eq!(
        lines(edit.document()),
        ["1. ab", "2. cx", "3. y", "zf", "gh"]
    );
    assert_eq!(at, DocPos::new(3, 1));
    let again = kept(edit.document(), "out-of-item");
    assert_eq!(lines(again.document()), lines(edit.document()));
    assert!(edit.undo());
    assert_eq!(lines(edit.document()), before);
    // From inside one number to inside another: numbers are not text.
    for text in ["", "x", "x\ny"] {
        let mut edit = start((0, 3));
        let before = lines(edit.document());
        let range = DocRange::new(DocPos::new(1, 1), DocPos::new(3, 1));
        let at = if text.is_empty() {
            edit.delete_range(range).unwrap()
        } else {
            edit.replace_selection(range, text, None).unwrap()
        };
        let expected: &[&str] = match text {
            "" => &["1. ab", "2. gh"],
            "x" => &["1. ab", "2. xgh"],
            _ => &["1. ab", "2. x", "3. ygh"],
        };
        assert_eq!(lines(edit.document()), expected);
        let text = edit.paragraph_text(at.block).unwrap();
        assert_eq!(&text[at.offset..], "gh");
        assert!(edit.undo());
        assert_eq!(lines(edit.document()), before);
    }
}

/// Text becomes an item of the first level, also beside a deeper one.
#[test]
fn text_beside_a_deeper_item_becomes_one_of_the_first_level() {
    let mut edit = EditSession::new_blank(false);
    let start = DocRange::collapsed(DocPos::new(0, 0));
    edit.replace_selection(start, "a\nb\nc", None).unwrap();
    edit.set_list(0, 1, "decimal").unwrap();
    let mut doc = edit.document().clone();
    let Block::Paragraph(second) = &mut doc.blocks[1] else {
        panic!()
    };
    second.format.level = 1;
    let mut edit = kept(&doc, "levels");
    edit.set_list(2, 2, "decimal").unwrap();
    let doc = edit.document();
    let levels: Vec<_> = paragraphs(doc).iter().map(|p| p.format.level).collect();
    assert_eq!(levels, [0, 1, 0]);
    assert_eq!(lines(doc)[2], "2. c");
}

/// What was chosen for the next text stays when a cell takes no more of it.
#[test]
fn a_paste_that_is_refused_keeps_the_chosen_look() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "table", "");
    send(&ui, "bold", "");
    let long = format!("a\n{}", "b".repeat(200 * 1024));
    ui.invoke_dispatch("commit".into(), long.into());
    assert_ne!(ui.get_notice(), "");
    ui.invoke_dispatch("text".into(), "x".into());
    let editor = editor.borrow();
    let blocks = &editor.session().document().blocks;
    let table = blocks.iter().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    let runs = &table.unwrap()[0][0].paragraphs[0].runs;
    assert_eq!(runs.len(), 1);
    assert!(runs[0].text == "x" && runs[0].format.bold);
}

#[test]
fn a_mark_is_not_a_word() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "commit", "one two\nthree");
    assert_eq!(editor.borrow().session().word_count(), 3);
    send(&ui, "all", "");
    for command in ["decimal", "bullet"] {
        send(&ui, command, "");
        assert_eq!(editor.borrow().session().word_count(), 3);
    }
    let again = saved(&editor, "words");
    assert_eq!(again.word_count(), 3);
}

#[test]
fn a_list_made_in_a_header_is_in_the_file() {
    let (ui, editor) = show(EditSession::new_blank(false));
    // The text has a list of its own, of another kind.
    send(&ui, "text", "body");
    send(&ui, "bullet", "");
    send(&ui, "margin-at", "300 30");
    assert!(ui.get_margin().shown);
    send(&ui, "text", "one");
    send(&ui, "decimal", "");
    send(&ui, "enter", "");
    send(&ui, "text", "two");
    send(&ui, "margin-close", "");
    let header = |doc: &Document| {
        let name = doc.section.headers[0].as_ref().unwrap();
        let text = |p: &Paragraph| p.runs.iter().map(|r| &*r.text).collect::<String>();
        let words = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let found = doc.running[name].iter().map(|p| words(text(p)));
        found.collect::<Vec<_>>()
    };
    let again = saved(&editor, "header");
    for doc in [editor.borrow().session().document(), again.document()] {
        assert_eq!(header(doc), ["1. one", "2. two"]);
        assert_eq!(lines(doc), ["\u{2022} body"]);
    }
    // It goes on after the file is opened again.
    let (ui, editor) = show(again);
    send(&ui, "margin-at", "300 30");
    send(&ui, "down", "");
    send(&ui, "end", "");
    send(&ui, "enter", "");
    send(&ui, "text", "three");
    send(&ui, "margin-close", "");
    let again = saved(&editor, "header-again");
    assert_eq!(header(again.document()), ["1. one", "2. two", "3. three"]);
    assert_eq!(lines(again.document()), ["\u{2022} body"]);
}

/// The mark of an item has the color, size and weight of its text, on the page,
/// in the file, and in a file that is opened, changed and saved.
#[test]
fn a_mark_looks_like_its_text() {
    type Look = (Option<[u8; 3]>, Option<f32>, bool);
    let marks = |doc: &Document| -> Vec<Look> {
        let mark = |p: &&Paragraph| {
            let f = &p.runs[0].format;
            assert!(f.generated_marker);
            // A file says the usual size too.
            (f.color, f.size.or(Some(12.)), f.bold)
        };
        paragraphs(doc).iter().map(mark).collect()
    };
    let all = |edit: &EditSession, block: usize| {
        let end = edit.paragraph_text(block).unwrap().len();
        DocRange::new(DocPos::new(block, 0), DocPos::new(block, end))
    };
    let red = RunFormatPatch {
        color: Some(Some([200, 0, 0])),
        size: Some(20.),
        bold: Some(true),
        ..Default::default()
    };
    let mut edit = EditSession::new_blank(false);
    let start = DocRange::collapsed(DocPos::new(0, 0));
    edit.replace_selection(start, "one\ntwo\nthree", None)
        .unwrap();
    // Text with a look becomes an item, and an item gets a look.
    // Large text has a large mark.
    let large = RunFormatPatch {
        size_by: Some(300.),
        ..Default::default()
    };
    edit.apply_run_format(all(&edit, 0), &red).unwrap();
    edit.set_list(0, 2, "decimal").unwrap();
    let plain = marks(edit.document())[2];
    let look = (Some([200, 0, 0]), Some(20.), true);
    assert_eq!(marks(edit.document()), [look, plain, plain]);
    edit.apply_run_format(all(&edit, 1), &red).unwrap();
    assert_eq!(marks(edit.document()), [look, look, plain]);
    assert!(edit.undo());
    assert_eq!(marks(edit.document()), [look, plain, plain]);
    assert!(edit.redo());
    // A part of the text does not change the mark.
    let end = edit.paragraph_text(2).unwrap().len();
    let part = DocRange::new(DocPos::new(2, end - 2), DocPos::new(2, end));
    edit.apply_run_format(part, &red).unwrap();
    assert_eq!(marks(edit.document()), [look, look, plain]);
    // The next item goes on with it.
    let end = edit.paragraph_text(1).unwrap().len();
    edit.split_paragraph(DocPos::new(1, end)).unwrap();
    let expected = [look, look, look, plain];
    assert_eq!(marks(edit.document()), expected);
    let mut again = kept(edit.document(), "mark-look");
    assert_eq!(marks(again.document()), expected);
    // In the file that was opened: one item gets a look, one loses a part.
    again.apply_run_format(all(&again, 3), &red).unwrap();
    let light = RunFormatPatch {
        color: Some(None),
        bold: Some(false),
        ..Default::default()
    };
    again.apply_run_format(all(&again, 0), &light).unwrap();
    let expected = [(None, Some(20.), false), look, look, look];
    assert_eq!(marks(again.document()), expected);
    again.apply_run_format(all(&again, 3), &large).unwrap();
    let expected = [expected[0], look, look, (look.0, Some(320.), true)];
    assert_eq!(marks(again.document()), expected);
    let last = kept(again.document(), "mark-look-again");
    assert_eq!(marks(last.document()), expected);
    assert_eq!(lines(last.document()), lines(again.document()));
}

/// White text in a colored cell has a white mark, and the look chosen before
/// the first letter of an item is that of its mark.
#[test]
fn the_mark_in_a_cell_and_before_the_first_letter() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "decimal", "");
    send(&ui, "bold", "");
    send(&ui, "text", "a");
    let bold = |editor: &Rc<RefCell<EditorController>>| {
        let editor = editor.borrow();
        let doc = editor.session().document();
        paragraphs(doc)[0].runs[0].format.bold
    };
    assert!(bold(&editor));
    let mut edit = EditSession::new_blank(false);
    edit.insert_table(0, 1, 1).unwrap();
    let blocks = &edit.document().blocks;
    let table = blocks.iter().position(|b| matches!(b, Block::Table(_)));
    let table = table.unwrap();
    let at = (table, Some((0, 0, 0)));
    edit.replace_cell_text(at, 0..0, "white", None).unwrap();
    let white = RunFormatPatch {
        color: Some(Some([255; 3])),
        ..Default::default()
    };
    edit.format_cell_text(at, 0..5, &white).unwrap();
    edit.edit_cell(table, (0, 0), |cell| cell.set_list(0, 0, "bullet"))
        .unwrap();
    let again = kept(edit.document(), "mark-in-cell");
    for doc in [edit.document(), again.document()] {
        let Block::Table(rows) = &doc.blocks[table] else {
            panic!()
        };
        let mark = &rows[0][0].paragraphs[0].runs[0].format;
        assert!(mark.generated_marker);
        assert_eq!(mark.color, Some([255; 3]));
    }
}

/// A color of the theme keeps its name in the mark.
#[test]
fn a_mark_in_a_color_of_the_theme_says_so() {
    let color = ThemeColor {
        color: [68, 114, 196],
        name: "accent1",
        lighter: 0,
    };
    let mut edit = EditSession::new_blank(false);
    let start = DocRange::collapsed(DocPos::new(0, 0));
    edit.replace_selection(start, "one\ntwo", None).unwrap();
    edit.set_list(0, 1, "decimal").unwrap();
    // A file does not lose it when it is opened, changed and saved.
    let mut edit = kept(edit.document(), "mark-plain");
    let end = edit.paragraph_text(0).unwrap().len();
    let blue = RunFormatPatch {
        theme_color: Some(color),
        ..Default::default()
    };
    let all = DocRange::new(DocPos::new(0, 0), DocPos::new(0, end));
    edit.apply_run_format(all, &blue).unwrap();
    let again = kept(edit.document(), "mark-theme");
    for doc in [edit.document(), again.document()] {
        let mark = &paragraphs(doc)[0].runs[0].format;
        assert!(mark.generated_marker && mark.color.is_some());
        let name = mark.color_in_theme().unwrap();
        assert!(name.contains("accent1"), "{name}");
        assert_eq!(paragraphs(doc)[1].runs[0].format.color_in_theme(), None);
    }
}
