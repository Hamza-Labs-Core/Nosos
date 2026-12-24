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
    send(&ui, "center", "");
    send(&ui, "heading", "2");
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
    // A list is refused in words, and nothing changes.
    let revision = editor.borrow().session().revision();
    for (rtl, words) in [(false, "table cell"), (true, "خلية جدول")] {
        ui.set_ui_rtl(rtl);
        send(&ui, "bullet", "");
        assert!(ui.get_notice().contains(words), "{}", ui.get_notice());
    }
    assert_eq!(editor.borrow().session().revision(), revision);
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
    // Several lines are refused in words.
    let revision = editor.borrow().session().revision();
    for (rtl, part) in [(false, "several lines"), (true, "عدة أسطر")] {
        ui.set_ui_rtl(rtl);
        send(&ui, "commit", "a\nb");
        assert!(ui.get_notice().contains(part), "{}", ui.get_notice());
    }
    assert_eq!(editor.borrow().session().revision(), revision);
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
