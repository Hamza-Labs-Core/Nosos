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
/// Writes a field with this code and this result.
type Field<'a> = &'a dyn Fn(&str, &str) -> String;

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
    file_with(body, None)
}
fn file_with(body: &str, styles: Option<&str>) -> (EditorWindow, Editor) {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(
        zip,
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml"><w:body>{body}</w:body></w:document>"#
    )
    .unwrap();
    if let Some(styles) = styles {
        zip.start_file("word/styles.xml", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(
            zip,
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{styles}</w:styles>"#
        )
        .unwrap();
    }
    show(EditSession::open(&zip.finish().unwrap().into_inner()).unwrap())
}
fn p(text: &str) -> String {
    format!("<w:p>{}</w:p>", r(text))
}
fn r(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}
/// A field as Word writes it: marks between the runs of a paragraph.
fn complex(code: &str, result: &str) -> String {
    let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    [
        mark("begin"),
        format!(r#"<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>"#),
        mark("separate"),
        result.into(),
        mark("end"),
    ]
    .concat()
}
/// A table of these cells in one row.
fn row(cells: &[String]) -> String {
    let cell = |text: &String| {
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{text}</w:tc>"#)
    };
    let columns = r#"<w:gridCol w:w="3000"/>"#.repeat(cells.len());
    let cells: String = cells.iter().map(cell).collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{columns}</w:tblGrid><w:tr>{cells}</w:tr></w:tbl>"#
    )
}
/// The first paragraph, or the first one of the table there.
fn first(editor: &Editor) -> Paragraph {
    match &editor.borrow().session().document().blocks[0] {
        Block::Paragraph(p) => (**p).clone(),
        Block::Table(rows) => rows[0][0].paragraphs[0].clone(),
        _ => panic!("no text"),
    }
}
fn first_text(editor: &Editor) -> String {
    first(editor).runs.iter().map(|r| r.text.as_str()).collect()
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into())
}
fn caret(ui: &EditorWindow, at: usize) {
    ui.invoke_select_offsets(at as i32, at as i32)
}
fn plain(ui: &EditorWindow, key: Key) {
    hold(ui, key, 0)
}
/// The key is held, and lets go after `times` more.
fn hold(ui: &EditorWindow, key: Key, times: usize) {
    let text = SharedString::from(key);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    for _ in 0..times {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}
/// The key with Ctrl, or with Option on a Mac.
fn by_word(ui: &EditorWindow, key: Key) {
    by_word_held(ui, key, 0)
}
fn by_word_held(ui: &EditorWindow, key: Key, times: usize) {
    let held = SharedString::from(if cfg!(target_os = "macos") {
        Key::Alt
    } else {
        Key::Control
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: held.clone() });
    hold(ui, key, times);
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
    let simple = |code: &str, result: &str| {
        format!(r#"<w:fldSimple w:instr=" {code} ">{result}</w:fldSimple>"#)
    };
    let kinds: [Field; 2] = [&simple, &complex];
    for kind in kinds {
        let field = |code: &str, words: &str| {
            let field = kind(code, &r(words));
            format!("<w:p>{}{field}{}</w:p>", r("by "), r(" now"))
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
        assert!(!xml(&editor).contains("AUTHOR"));
        send(&ui, "undo", "");
        assert_eq!(text(&editor), "by Sara  now");
        assert!(xml(&editor).contains("AUTHOR"));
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
}

#[test]
fn the_last_letter_of_a_field_is_selected_before_it_goes() {
    let simple = |code: &str, result: &str| {
        format!(r#"<w:fldSimple w:instr=" {code} ">{result}</w:fldSimple>"#)
    };
    let form = |code: &str, result: &str| {
        format!(
            r#"<w:sdt><w:sdtPr><w:alias w:val="{code}"/></w:sdtPr><w:sdtContent>{result}</w:sdtContent></w:sdt>"#
        )
    };
    // A form field stays in the file without its text.
    let kinds: [(Field, bool); 3] = [(&simple, false), (&complex, false), (&form, true)];
    for (kind, stays) in kinds {
        let line = |code: &str, result: &str| {
            let field = kind(code, &r(result));
            format!("<w:p>{}{field}{}</w:p>", r("by "), r(" now"))
        };
        for (key, at, left) in [(Key::Backspace, 5, "S"), (Key::Delete, 3, "A")] {
            let left = format!("by {left} now");
            let (ui, editor) = file(&line("AUTHOR", "SA"));
            caret(&ui, at);
            // The second press selects the letter that is left.
            for _ in 0..2 {
                plain(&ui, key);
                assert_eq!(text(&editor), left);
                assert!(xml(&editor).contains("AUTHOR"));
            }
            plain(&ui, key);
            assert_eq!(text(&editor), "by  now");
            assert_eq!(xml(&editor).contains("AUTHOR"), stays);
            // One step brings back the letter and the field.
            send(&ui, "undo", "");
            assert_eq!(text(&editor), left);
            assert!(xml(&editor).contains("AUTHOR"));
        }
    }
    // The number of the page goes at once, as before: it is all there is.
    for kind in [&simple as Field, &complex] {
        let (ui, editor) = file(&format!("<w:p>{}{}</w:p>", r("by "), kind("PAGE", &r("1"))));
        send(&ui, "end", "");
        plain(&ui, Key::Backspace);
        assert_eq!(text(&editor), "by ");
    }
    // In a cell too.
    let field = complex("AUTHOR", &r("S"));
    let (ui, editor) = file(&[row(&[format!("<w:p>{field}</w:p>")]), p("after")].concat());
    send(&ui, "block", "0");
    caret(&ui, 1);
    plain(&ui, Key::Backspace);
    assert_eq!(first_text(&editor), "S");
    plain(&ui, Key::Backspace);
    assert_eq!(first_text(&editor), "");
    assert!(!xml(&editor).contains("AUTHOR"));
}

#[test]
fn a_held_key_stops_at_what_it_selected() {
    let field = complex(r"REF _Toc1 \h", &r("Results"));
    let body = format!("<w:p>{}{field}{}</w:p>", r("see "), r("."));
    for (is_by_word, key, at, left) in [
        (false, Key::Backspace, 11, "see R."),
        (false, Key::Delete, 4, "see s."),
        (true, Key::Backspace, 11, "see Results."),
        (true, Key::Delete, 4, "see Results."),
    ] {
        let hold = if is_by_word { by_word_held } else { hold };
        let (ui, editor) = file(&body);
        caret(&ui, at);
        hold(&ui, key, 20);
        assert_eq!(text(&editor), left);
        assert!(xml(&editor).contains("REF _Toc1"));
        hold(&ui, key, 0);
        assert_eq!(text(&editor), "see .");
        assert!(!xml(&editor).contains("fldChar"));
    }
    // What the user selected goes, and the key goes on from there.
    let (ui, editor) = file(&body);
    ui.invoke_select_offsets(7, 11);
    hold(&ui, Key::Backspace, 1);
    assert_eq!(text(&editor), "see Re.");
}

#[test]
fn an_arabic_letter_at_the_end_of_a_field_goes_with_its_marks() {
    let field = complex("REF _Toc1", &r("كَتَبَ"));
    let (ui, editor) = file(&format!("<w:p>{}{field}{}</w:p>", r("انظر "), r(" هنا")));
    caret(&ui, "انظر كَتَبَ".len());
    // The third press selects the last letter.
    for left in ["انظر كَتَ هنا", "انظر كَ هنا", "انظر كَ هنا"] {
        plain(&ui, Key::Backspace);
        assert_eq!(text(&editor), left);
        assert!(xml(&editor).contains("REF _Toc1"));
    }
    plain(&ui, Key::Backspace);
    assert_eq!(text(&editor), "انظر  هنا");
    assert!(!xml(&editor).contains("REF _Toc1"));
}

#[test]
fn a_reference_is_selected_before_it_goes() {
    let see = |result: &str| {
        let field = complex(r"REF _Toc1 \h", result);
        format!("<w:p>{}{field}{}</w:p>", r("see "), r("."))
    };
    for (key, at) in [(Key::Backspace, 11), (Key::Delete, 4)] {
        let (ui, editor) = file(&see(&r("Results")));
        caret(&ui, at);
        by_word(&ui, key);
        assert_eq!(text(&editor), "see Results.");
        assert!(!ui.get_state().dirty);
        assert!(xml(&editor).contains("REF _Toc1"));
        by_word(&ui, key);
        assert_eq!(text(&editor), "see .");
        assert!(!xml(&editor).contains("REF _Toc1"));
        assert!(!xml(&editor).contains("fldChar"));
        send(&ui, "undo", "");
        assert_eq!(text(&editor), "see Results.");
        assert!(xml(&editor).contains("REF _Toc1"));
    }
    // What was typed in it does not hold the field when its own text goes.
    let (ui, editor) = file(&see(&r("Results")));
    caret(&ui, 7);
    send(&ui, "text", "x ");
    assert_eq!(text(&editor), "see Resx ults.");
    caret(&ui, 13);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see Resx .");
    assert!(xml(&editor).contains("REF _Toc1"));
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see Resx .");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see .");
    // A field inside the result of another one.
    let inner = complex("PAGEREF _Toc1", &r("12"));
    let (ui, editor) = file(&see(&[r("Results "), inner].concat()));
    caret(&ui, 14);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see Results 12.");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see Results .");
    let now = xml(&editor);
    assert!(now.contains(" REF _Toc1") && !now.contains("PAGEREF"));
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see Results .");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see .");
    assert!(!xml(&editor).contains("fldChar"));
}

#[test]
fn a_field_of_several_paragraphs_stays_when_one_of_them_is_emptied() {
    let field = complex(
        r"TOC \o",
        &[r("One"), "</w:p><w:p>".into(), r("Two")].concat(),
    );
    let (ui, editor) = file(&format!("<w:p>{field}</w:p>"));
    let texts = || editor.borrow().session().full_text();
    let before = texts();
    for (block, len) in [("0", 3), ("1", 3)] {
        send(&ui, "block", block);
        caret(&ui, len);
        // The field does not go, so there is nothing to ask.
        by_word(&ui, Key::Backspace);
        let now = xml(&editor);
        assert!(now.contains("TOC"));
        assert_eq!(now.matches("<w:fldChar ").count(), 3);
    }
    assert_eq!(texts().trim(), "");
    send(&ui, "undo", "");
    send(&ui, "undo", "");
    assert_eq!(texts(), before);
}

#[test]
fn a_shape_between_the_words_stays() {
    let shape = r#"<w:r><w:pict><v:rect style="position:absolute;margin-left:200pt;margin-top:40pt;width:90pt;height:30pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict></w:r>"#;
    let line = format!("<w:p>{}{shape}{}</w:p>", r("one"), r(" two"));
    for body in [
        [line.clone(), p("after")].concat(),
        [row(&[line, p("beside")]), p("after")].concat(),
    ] {
        let shapes = |editor: &Editor| -> Vec<(usize, bool)> {
            let format = first(editor).format;
            let shapes = format.graphics.iter().flat_map(|all| all.iter());
            shapes
                .map(|g| (g.text_offset, g.preserve_on_text_edit))
                .collect()
        };
        let saved = |editor: &Editor| {
            let now = xml(editor);
            (now.contains("<w:pict>"), now.contains("boxed"))
        };
        let (ui, editor) = file(&body);
        send(&ui, "block", "0");
        // Nosos draws all of this one.
        assert_eq!(shapes(&editor), [(3, false)]);
        caret(&ui, 4);
        by_word(&ui, Key::Backspace);
        assert_eq!(first_text(&editor), "two");
        assert_eq!(shapes(&editor), [(0, false)]);
        assert_eq!(saved(&editor), (true, true));
        send(&ui, "undo", "");
        assert_eq!(first_text(&editor), "one two");
        assert_eq!(shapes(&editor), [(3, false)]);
        assert_eq!(saved(&editor), (true, true));
        // It goes with what the user selected.
        ui.invoke_select_offsets(0, 4);
        by_word(&ui, Key::Backspace);
        assert_eq!(first_text(&editor), "two");
        assert!(shapes(&editor).is_empty());
        assert_eq!(saved(&editor), (false, false));
    }
}

#[test]
fn a_paragraph_given_a_style_keeps_its_field_and_its_style() {
    let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:pPr><w:ind w:left="720"/></w:pPr><w:rPr><w:i/></w:rPr></w:style><w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>"#;
    let field = complex("REF _Toc1", &r("Results"));
    let body = format!("<w:p>{}{field}{}</w:p>", r("see "), r(" and more"));
    let (ui, editor) = file_with(&body, Some(styles));
    send(&ui, "style", "=Quote");
    // A part of the result has a look of its own.
    ui.invoke_select_offsets(4, 7);
    send(&ui, "style", "=Strong");
    assert_eq!(ui.get_notice(), "");
    let saved = || {
        let now = xml(&editor);
        let style = now.contains(r#"<w:pStyle w:val="Quote"/>"#);
        (style, now.contains("REF _Toc1"))
    };
    assert_eq!(saved(), (true, true));
    caret(&ui, 20);
    // The third press only selects the field.
    for (left, has_field) in [
        ("see Results and ", true),
        ("see Results ", true),
        ("see Results ", true),
        ("see ", false),
    ] {
        by_word(&ui, Key::Backspace);
        assert_eq!(text(&editor), left);
        assert_eq!(saved(), (true, has_field));
    }
    send(&ui, "undo", "");
    assert_eq!(text(&editor), "see Results ");
    assert_eq!(saved(), (true, true));
}

#[test]
fn a_link_goes_word_by_word() {
    let link = format!(
        r#"<w:hyperlink w:anchor="there">{}</w:hyperlink>"#,
        r("the report")
    );
    let (ui, editor) = file(&format!("<w:p>{}{link}{}</w:p>", r("see "), r(" now")));
    caret(&ui, 14);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see the  now");
    assert!(xml(&editor).contains(r#"w:anchor="there""#));
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "see  now");
    // The words beside it are no part of it.
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), " now");
    for _ in 0..3 {
        send(&ui, "undo", "");
    }
    assert_eq!(text(&editor), "see the report now");
    assert!(xml(&editor).contains(r#"w:anchor="there""#));
}

#[test]
fn what_was_deleted_in_review_is_stepped_over() {
    let deleted = r#"<w:del w:id="7" w:author="A"><w:r><w:delText xml:space="preserve">two </w:delText></w:r></w:del>"#;
    let body = format!("<w:p>{}{deleted}{}</w:p>", r("one "), r("three"));
    let (ui, editor) = file(&body);
    caret(&ui, 13);
    for left in ["one two ", "one two ", "two "] {
        by_word(&ui, Key::Backspace);
        assert_eq!(text(&editor), left);
    }
    assert!(xml(&editor).contains("delText"));
    // The mark of a note: selected, stepped over, and then the next word.
    let mark = r#"<w:del w:id="7" w:author="A"><w:r><w:footnoteReference w:id="1"/></w:r></w:del>"#;
    for back in [true, false] {
        let (ui, editor) = file(&format!("<w:p>{}{mark}{}</w:p>", r("one"), r("two")));
        let before = text(&editor);
        let (key, at, left) = if back {
            (Key::Backspace, before.len() - 3, &before[3..])
        } else {
            (Key::Delete, 3, &before[..before.len() - 3])
        };
        caret(&ui, at);
        by_word(&ui, key);
        by_word(&ui, key);
        assert_eq!(text(&editor), before);
        assert!(!ui.get_state().dirty);
        by_word(&ui, key);
        assert_eq!(text(&editor), left);
    }
}

#[test]
fn an_emoji_goes_by_itself() {
    let (ui, editor) = line(vec![words("hi 😀")]);
    send(&ui, "end", "");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "hi ");
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "");
}

#[test]
fn the_mark_of_a_list_in_a_cell_goes_after_its_words() {
    let (ui, editor) = file(&[row(&[p("one two"), p("beside")]), p("after")].concat());
    send(&ui, "block", "0");
    send(&ui, "decimal", "");
    assert_eq!(ui.get_state().list, "decimal");
    send(&ui, "end", "");
    by_word(&ui, Key::Backspace);
    by_word(&ui, Key::Backspace);
    assert_eq!(ui.get_state().list, "decimal");
    assert_eq!(first_text(&editor).trim(), "1.");
    by_word(&ui, Key::Backspace);
    assert_eq!(ui.get_state().list, "");
    assert_eq!(first_text(&editor), "");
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
    let table = row(&[[p("one two"), p("three")].concat(), p("four")]);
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

#[test]
fn last_complex_grapheme_requires_confirmation_in_both_directions() {
    for (key, at) in [(Key::Delete, 0), (Key::Backspace, 1)] {
        let (ui, editor) = file(&format!("<w:p>{}</w:p>", complex("AUTHOR", &r("A"))));
        caret(&ui, at);
        let before = xml(&editor);
        plain(&ui, key);
        assert_eq!(xml(&editor), before);
        assert_eq!(text(&editor), "A");
    }
}

#[test]
fn empty_bookmark_is_still_a_destination() {
    let (ui, editor) = file(&format!(
        r#"<w:p><w:bookmarkStart w:id="7" w:name="Here"/>{}<w:bookmarkEnd w:id="7"/></w:p>"#,
        r("x")
    ));
    caret(&ui, 1);
    plain(&ui, Key::Backspace);
    assert_eq!(text(&editor), "");
    let saved = xml(&editor);
    assert!(
        saved.contains("Here") && saved.contains("bookmarkStart") && saved.contains("bookmarkEnd")
    );
}

#[test]
fn joined_result_needs_confirmation() {
    let content = format!("{}</w:p><w:p>{}", r("a"), r("b"));
    let (ui, editor) = file(&format!("<w:p>{}</w:p>", complex("AUTHOR", &content)));
    send(&ui, "block", "1");
    caret(&ui, 0);
    plain(&ui, Key::Backspace);
    assert_eq!(text(&editor), "ab");
    caret(&ui, 2);
    by_word(&ui, Key::Backspace);
    assert_eq!(text(&editor), "ab");
    assert!(xml(&editor).contains("AUTHOR"));
}

#[test]
fn typed_result_keeps_its_field() {
    let (ui, editor) = file(&format!("<w:p>{}</w:p>", complex("AUTHOR", &r("ab"))));
    caret(&ui, 1);
    send(&ui, "text", "x");
    caret(&ui, 3);
    plain(&ui, Key::Backspace);
    caret(&ui, 0);
    plain(&ui, Key::Delete);
    assert_eq!(text(&editor), "x");
    plain(&ui, Key::Delete);
    assert_eq!(text(&editor), "x");
    assert!(xml(&editor).contains("AUTHOR"));
}

#[test]
fn simple_result_is_independent_of_its_form() {
    let (ui, editor) = file(&format!(
        r#"<w:p><w:sdt><w:sdtPr/><w:sdtContent>{}<w:fldSimple w:instr="AUTHOR">{}</w:fldSimple></w:sdtContent></w:sdt></w:p>"#,
        r("other "),
        r("x")
    ));
    caret(&ui, 7);
    plain(&ui, Key::Backspace);
    assert_eq!(text(&editor), "other x");
    assert!(xml(&editor).contains("fldSimple"));
}

#[test]
fn note_alone_in_a_result_does_not_take_the_field() {
    let mark = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
    let (ui, editor) = file(&format!("<w:p>{}</w:p>", complex("AUTHOR", mark)));
    let before = xml(&editor);
    caret(&ui, 0);
    plain(&ui, Key::Delete);
    assert_eq!(xml(&editor), before);
    assert!(before.contains("footnoteReference") && before.contains("AUTHOR"));
}

#[test]
fn similar_formatting_checks_every_range_before_deleting_any() {
    let mark = format!(
        r#"<w:p><w:bookmarkStart w:id="7" w:name="Here"/>{}<w:bookmarkEnd w:id="7"/></w:p>"#,
        r("one")
    );
    let field = complex("AUTHOR", &r("two"));
    for key in [Key::Backspace, Key::Delete] {
        let (ui, editor) = file(&format!("{mark}<w:p>{field}</w:p>"));
        caret(&ui, 1);
        send(&ui, "select-similar", "");
        let before = xml(&editor);
        hold(&ui, key, 4);
        assert_eq!(xml(&editor), before);
        assert_eq!(text(&editor), "one");
        plain(&ui, key);
        let saved = xml(&editor);
        assert!(saved.contains("Here") && saved.contains("bookmarkEnd"));
        assert!(!saved.contains("AUTHOR"));
        assert_eq!(text(&editor), "");
        send(&ui, "undo", "");
        assert_eq!(xml(&editor), before);
        plain(&ui, key);
        assert_eq!(xml(&editor), before);
    }
}
