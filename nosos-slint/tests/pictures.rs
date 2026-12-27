// SPDX-License-Identifier: MPL-2.0
//! Pictures in the window: put in, chosen, sized, placed, described, replaced
//! and deleted, and in the file that is saved.
use maktab_kit::files::{self, Answer};
use nosos_slint::{
    nosos_core::{
        edit::EditSession,
        write::{write_docx, write_odt},
        Block, Document, Picture, Run, Side,
    },
    Desktop, EditorController, EditorWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{
    cell::{Cell, RefCell},
    io::Cursor,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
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
fn text(words: &str) -> Block {
    Block::Paragraph(Box::new(nosos_slint::nosos_core::Paragraph {
        runs: vec![Run {
            text: words.into(),
            format: Default::default(),
            picture: None,
        }],
        format: Default::default(),
    }))
}
fn document(blocks: Vec<Block>) -> Document {
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks = blocks;
    doc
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
/// A file with a picture of this size in it, gone with the test.
struct File(PathBuf);
impl File {
    fn new(name: &str, bytes: &[u8]) -> Self {
        // The tests run side by side: the same name in two of them is two files.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let (test, file) = (std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(format!("nosos-{test}-{file}-{name}"));
        std::fs::write(&path, bytes).unwrap();
        Self(path)
    }
    fn picture(name: &str, width: u32, height: u32) -> Self {
        let mut out = Cursor::new(vec![]);
        image::RgbImage::from_pixel(width, height, image::Rgb([40, 120, 200]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        Self::new(name, out.get_ref())
    }
    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}
impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn pictures(doc: &Document) -> Vec<Picture> {
    doc.blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(p.runs.iter().filter_map(|r| r.picture.clone())),
            _ => None,
        })
        .flatten()
        .collect()
}
fn saved(editor: &Rc<RefCell<EditorController>>, name: &str) -> Vec<u8> {
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    // For the check with the Open XML SDK, where CI asks.
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join(name);
        std::fs::write(path.with_extension("docx"), &bytes).unwrap();
    }
    bytes
}

#[test]
fn a_picture_is_put_in_changed_and_saved() {
    let words = "The reading room opens at nine in the morning. ".repeat(30);
    let doc = document(vec![text(&words), text("Second")]);
    // Through a file first, so that the save goes into its package.
    let source = write_docx(&doc).unwrap();
    let (ui, editor) = show(EditSession::open(&source).unwrap());
    let file = File::picture("blue.png", 200, 100);
    ui.invoke_select_offsets(4, 4);
    send(&ui, "drop", file.path());
    assert_eq!(ui.get_notice(), "");
    let shown = ui.get_picture();
    assert!(shown.shown && !shown.locked && shown.body);
    assert_eq!(
        (shown.side.as_str(), shown.width.as_str()),
        ("inline", "5.3")
    );
    assert!((shown.w - 150.).abs() < 0.5 && (shown.h - 75.).abs() < 0.5);

    // To the right, with the text beside it.
    send(&ui, "picture-right", "");
    let shown = ui.get_picture();
    assert_eq!(shown.side, "right");
    let doc_width = {
        let editor = editor.borrow();
        let section = &editor.session().document().section;
        section.width - section.margins[1]
    };
    assert!((shown.x + shown.w - doc_width).abs() < 0.5, "{shown:?}");
    send(&ui, "picture-centimeters", "٤٫٠");
    assert_eq!(ui.get_picture().width, "4.0");
    send(&ui, "picture-centimeters", "wide");
    assert!(ui.get_notice().contains("centimeters"));
    // The corner was dragged half as far again.
    send(
        &ui,
        "picture-width",
        &(ui.get_picture().w * 1.5).to_string(),
    );
    assert_eq!(ui.get_picture().width, "6.0");
    let ratio = ui.get_picture().w / ui.get_picture().h;
    assert!((ratio - 2.).abs() < 0.01);

    send(&ui, "picture-describe", "");
    assert_eq!(ui.get_dialog(), "picture-describe");
    send(&ui, "write", "A blue <field> & \"sky\"");
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(ui.get_picture().description, "A blue <field> & \"sky\"");

    let bytes = saved(&editor, "picture-right");
    let (ui, editor) = show(EditSession::open(&bytes).unwrap());
    let again = pictures(editor.borrow().session().document());
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].side, Some(Side::Right));
    assert_eq!(&*again[0].alt, "A blue <field> & \"sky\"");
    assert!(!again[0].locked);
    assert!((again[0].width - 6. * 72. / 2.54).abs() < 0.1);

    // Chosen with a click, replaced, put back in the line and saved again.
    let x = doc_width - 20.;
    ui.invoke_hit(ui.get_state().page, x, shown.y + 10., false);
    assert!(ui.get_picture().shown);
    let tall = File::picture("tall.png", 100, 200);
    send(&ui, "picture-replace", "");
    assert_eq!(ui.get_dialog(), "picture-replace");
    send(&ui, "write", tall.path());
    assert_eq!((ui.get_dialog(), ui.get_notice()), ("".into(), "".into()));
    let shown = ui.get_picture();
    assert_eq!(
        (shown.side.as_str(), shown.width.as_str()),
        ("right", "6.0")
    );
    assert!((shown.h / shown.w - 2.).abs() < 0.01);
    send(&ui, "picture-inline", "");
    let bytes = saved(&editor, "picture-inline");
    let again = pictures(EditSession::open(&bytes).unwrap().document());
    assert_eq!((again[0].side, again[0].anchor), (None, None));
    assert_eq!(
        again[0].data.as_deref().unwrap(),
        std::fs::read(&tall.0).unwrap()
    );

    // Gone, and nothing else with it.
    send(&ui, "picture-delete", "");
    assert!(!ui.get_picture().shown);
    let bytes = saved(&editor, "picture-deleted");
    let doc = EditSession::open(&bytes).unwrap();
    assert!(pictures(doc.document()).is_empty());
    assert_eq!(doc.paragraph_text(0).unwrap(), words);
    for _ in 0..3 {
        send(&ui, "undo", "");
    }
    assert!(!ui.get_state().dirty);
}

#[test]
fn a_picture_behind_the_text_goes_beside_its_paragraph() {
    let mut doc = document(vec![text("First"), text("Second"), text("Third")]);
    let data = std::fs::read(&File::picture("behind.png", 40, 20).0).unwrap();
    if let Block::Paragraph(p) = &mut doc.blocks[2] {
        p.runs.insert(
            0,
            Run {
                text: "\u{fffc}".into(),
                format: Default::default(),
                picture: Some(Picture {
                    data: Some(data.into()),
                    anchor: Some([60., 500.]),
                    width: 40.,
                    height: 20.,
                    cropped: true,
                    ..Default::default()
                }),
            },
        )
    }
    let (ui, editor) = show(EditSession::from_document(doc));
    ui.invoke_dispatch("block".into(), "2".into());
    ui.invoke_select_offsets(0, 3);
    assert!(ui.get_picture().shown);
    send(&ui, "picture-left", "");
    let shown = ui.get_picture();
    assert_eq!(shown.side, "left");
    assert!(shown.y < 250., "{shown:?}");
    // A picture in the place of a cropped one says what became of the crop.
    let file = File::picture("whole.png", 60, 30);
    send(&ui, "picture-replace", "");
    send(&ui, "write", file.path());
    assert!(ui.get_notice().contains("cropped"), "{}", ui.get_notice());
    let now = pictures(editor.borrow().session().document());
    assert!(!now[0].cropped && now[0].side == Some(Side::Left));
}

#[test]
fn keys_treat_a_picture_as_one_letter_that_is_not_typed_over() {
    let (ui, editor) = show(EditSession::from_document(document(vec![text("ab")])));
    let file = File::picture("small.png", 20, 20);
    ui.invoke_select_offsets(1, 1);
    send(&ui, "drop", file.path());
    let full = || editor.borrow().session().paragraph_text(0).unwrap();
    assert_eq!(full(), "a\u{fffc}b");
    key(&ui, "x");
    assert_eq!(full(), "a\u{fffc}xb");
    assert!(!ui.get_picture().shown);
    // Shift and an arrow choose it, and Escape leaves it.
    ui.invoke_select_offsets(1, 1);
    send(&ui, "right", "extend");
    assert!(ui.get_picture().shown);
    key(&ui, Key::Escape);
    assert!(!ui.get_picture().shown);
    ui.invoke_select_offsets(1, 4);
    key(&ui, Key::Delete);
    assert_eq!(full(), "axb");
    send(&ui, "undo", "");
    assert_eq!(full(), "a\u{fffc}xb");
    assert!(ui.get_picture().shown);
    key(&ui, Key::Backspace);
    assert_eq!(full(), "axb");
    for command in ["picture-right", "picture-describe", "picture-replace"] {
        send(&ui, command, "");
        assert!(ui.get_notice().contains("Click a picture"), "{command}");
        assert_eq!(ui.get_dialog(), "");
    }
}

#[test]
fn what_cannot_go_in_is_refused_and_says_why() {
    let (ui, _editor) = show(EditSession::from_document(document(vec![text("ab")])));
    let words = File::new("words.png", b"these are words");
    send(&ui, "drop", words.path());
    assert!(ui.get_notice().contains("couldn't be read"));
    send(&ui, "drop", "/no/such/file.png");
    assert!(ui.get_notice().contains("Couldn't read the file"));
    assert!(!ui.get_state().dirty);
    // Without a picker of the system the path is typed.
    send(&ui, "picture", "");
    assert_eq!(ui.get_dialog(), "picture");
    let file = File::picture("typed.png", 30, 30);
    send(&ui, "write", &format!("\"{}\"", file.path()));
    assert!(ui.get_picture().shown);
    send(&ui, "undo", "");
    assert!(!ui.get_state().dirty);
    send(&ui, "table", "");
    send(&ui, "picture", "");
    assert_eq!(ui.get_dialog(), "picture");
    send(&ui, "write", file.path());
    assert!(ui.get_picture().shown && !ui.get_picture().body);
    send(&ui, "undo", "");
    assert!(!ui.get_picture().shown);
    send(&ui, "drop", file.path());
    assert!(ui.get_picture().shown && !ui.get_picture().body);
}

#[test]
fn inline_picture_in_a_second_cell_paragraph_survives_both_formats() {
    let mut source = EditSession::new_blank(true);
    let block = source.insert_table(0, 1, 2).unwrap();
    source.set_cell_text(block, 0, 0, "أول").unwrap();
    let bytes = write_docx(source.document()).unwrap();
    let (ui, editor) = show(EditSession::open(&bytes).unwrap());
    send(&ui, "block", &block.to_string());
    ui.invoke_select_offsets(6, 6);
    send(&ui, "enter", "");
    assert!(ui.get_table().place.contains("paragraph 2 of 2"));
    let file = File::picture("cell.png", 1000, 120);
    send(&ui, "drop", file.path());
    let picture = ui.get_picture();
    assert!(picture.shown && !picture.body && picture.w < 750.);
    send(&ui, "picture-describe", "");
    send(&ui, "write", "صورة");
    send(&ui, "undo", "");
    send(&ui, "redo", "");
    let controller = editor.borrow();
    let doc = controller.session().document();
    for bytes in [write_docx(doc).unwrap(), write_odt(doc).unwrap()] {
        let reopened = EditSession::open(&bytes).unwrap();
        let rows = reopened
            .document()
            .blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(rows) => Some(rows),
                _ => None,
            })
            .unwrap();
        let cell = &rows[0][0];
        assert!(cell.mirrored);
        assert_eq!(cell.paragraphs.len(), 2);
        assert_eq!(
            cell.paragraphs[0]
                .runs
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>(),
            "أول"
        );
        let image = cell.paragraphs[1]
            .runs
            .iter()
            .find_map(|r| r.picture.as_ref())
            .unwrap();
        assert_eq!(image.alt.as_ref(), "صورة");
        assert!(image.data.is_some() && image.side.is_none());
    }
}

#[test]
fn a_drop_changes_nothing_behind_the_question_about_unsaved_changes() {
    let (ui, editor) = show(EditSession::from_document(document(vec![text("ab")])));
    let file = File::picture("late.png", 20, 20);
    key(&ui, "x");
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::CloseRequested);
    assert_eq!(ui.get_dialog(), "close");
    send(&ui, "drop", file.path());
    assert_eq!(ui.get_dialog(), "close");
    assert!(pictures(editor.borrow().session().document()).is_empty());
    send(&ui, "cancel", "");
    send(&ui, "drop", file.path());
    assert_eq!(pictures(editor.borrow().session().document()).len(), 1);
}

#[test]
fn a_picture_is_chosen_in_the_system_window() {
    let (ui, editor) = show(EditSession::from_document(document(vec![text("ab")])));
    drop((ui, editor));
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(true);
    let editor =
        EditorController::new(EditSession::from_document(document(vec![text("ab")])), None)
            .unwrap()
            .with_desktop(Desktop {
                pick: true,
                ..Desktop::default()
            })
            .attach(&ui);
    ui.show().unwrap();
    let answers = Rc::new(RefCell::new(vec![]));
    let next = answers.clone();
    files::stand_in(move |ask| {
        assert_eq!(ask.title, "اختيار صورة");
        assert!(!ask.many && ask.folder.is_none());
        assert!(ask.kinds[0].1.contains(&"png".to_owned()));
        next.borrow_mut().pop().unwrap()
    });
    let answer = |answer| answers.borrow_mut().push(answer);
    let count = || pictures(editor.borrow().session().document()).len();
    // Nothing chosen, nothing done.
    answer(Answer::Cancelled);
    send(&ui, "picture", "");
    assert_eq!((count(), ui.get_dialog().as_str()), (0, ""));
    let small = File::picture("small.png", 30, 30);
    let wide = File::picture("wide.png", 60, 30);
    answer(Answer::Files(vec![small.0.clone()]));
    send(&ui, "picture", "");
    assert_eq!((count(), ui.get_dialog().as_str()), (1, ""));
    assert!(ui.get_picture().shown);
    // The new one takes the place of the one that is chosen.
    let data = || {
        pictures(editor.borrow().session().document())[0]
            .data
            .clone()
    };
    let before = data();
    answer(Answer::Files(vec![wide.0.clone()]));
    send(&ui, "picture-replace", "");
    assert_eq!(count(), 1);
    assert_ne!(data(), before);
    // A computer without such a window: the user types the path.
    answer(Answer::Unavailable);
    send(&ui, "picture", "");
    assert_eq!(ui.get_dialog(), "picture");
    send(&ui, "write", small.path());
    assert_eq!((count(), ui.get_dialog().as_str()), (2, ""));
    // The same picker inserts an inline picture in the cell.
    send(&ui, "table", "");
    answer(Answer::Files(vec![small.0.clone()]));
    send(&ui, "picture", "");
    assert!(ui.get_picture().shown && !ui.get_picture().body);
    assert_eq!(count(), 2); // Body pictures are untouched.
    assert_eq!(ui.get_notice(), "");
}

#[test]
fn floating_picture_moves_by_key_and_reports_position_and_wrap() {
    let doc = document(vec![text(&"Read here. ".repeat(90))]);
    let (ui, editor) = show(EditSession::from_document(doc));
    let file = File::picture("move.png", 60, 40);
    send(&ui, "drop", file.path());
    send(&ui, "picture-float", "square");
    assert_eq!(ui.get_notice(), "Square wrap");
    send(&ui, "picture-float", "fixed");
    let before = ui.get_picture();
    assert!(before.shown && before.floating);
    key(&ui, Key::RightArrow);
    assert_eq!(ui.get_picture().x, before.x + 1.);
    send(&ui, "picture-move", "13,17");
    let current = pictures(editor.borrow().session().document());
    assert_eq!(current[0].anchor, Some([before.x + 14., before.y + 17.]));
    send(&ui, "undo", "");
    let current = pictures(editor.borrow().session().document());
    assert_eq!(current[0].anchor, Some([before.x + 1., before.y]));
}

#[test]
fn drawing_palette_modal_edit_keyboard_and_ink_announcements() {
    for rtl in [true, false] {
        let (ui, editor) = show(EditSession::new_blank(rtl));
        ui.set_ui_rtl(rtl);
        for mode in ["chart", "shape", "box"] {
            send(&ui, "art-open", mode);
            assert_eq!(ui.get_dialog(), "art");
            let mut f = ui.get_art_form();
            f.rtl = rtl;
            f.words = if mode == "chart" {
                "أ;ب\nفريق;١;٣"
            } else {
                "نص Test"
            }
            .into();
            ui.set_art_form(f);
            send(&ui, "art-apply", "");
            assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
            assert!(ui.get_picture().shown);
            key(&ui, Key::F2);
            assert!(ui.get_art_form().editing);
            send(&ui, "cancel", "");
        }
        let bytes = write_docx(editor.borrow().session().document()).unwrap();
        assert_eq!(
            pictures(EditSession::open(&bytes).unwrap().document()).len(),
            3
        );
        send(&ui, "art-next", "");
        assert!(ui.get_picture().shown);
        assert!(!ui.get_notice().is_empty());
    }
}
#[test]
fn pen_highlighter_eraser_and_arrow_keys_in_both_directions() {
    use nosos_slint::nosos_core::artwork::Artwork;
    for rtl in [false, true] {
        let (ui, editor) = show(EditSession::new_blank(rtl));
        ui.set_ui_rtl(rtl);
        for tool in ["pen", "highlighter"] {
            send(&ui, "art-open", tool);
            send(&ui, "art-apply", "");
            assert!(!ui.get_notice().is_empty());
            send(&ui, "pen-stroke", "0 100 85 130 85 155 90");
            let pics = pictures(editor.borrow().session().document());
            assert!(
                matches!(pics[0].art.as_deref(),Some(Artwork::Ink(strokes)) if strokes[0].highlighter==(tool=="highlighter"))
            );
            let bytes = write_docx(editor.borrow().session().document()).unwrap();
            let doc = EditSession::open(&bytes).unwrap();
            assert_eq!(pictures(doc.document())[0].art, pics[0].art);
            send(&ui, "pen-erase", "");
            send(&ui, "pen-stroke", "0 130 85 131 85");
            assert!(pictures(editor.borrow().session().document()).is_empty());
            send(&ui, "undo", "");
            send(&ui, "art-next", "ink");
            let before = ui.get_picture();
            assert!(before.shown && before.floating);
            key(&ui, Key::RightArrow);
            assert!((ui.get_picture().x - before.x - 1.).abs() < 0.1);
            key(&ui, Key::Delete);
            assert!(pictures(editor.borrow().session().document()).is_empty());
        }
    }
}
#[test]
fn picture_effects_reset_and_explicit_compression_confirmation() {
    let (ui, editor) = show(EditSession::new_blank(false));
    let file = File::picture("large.png", 2100, 400);
    send(&ui, "drop", file.path());
    let picture = || pictures(editor.borrow().session().document()).remove(0);
    let original = picture().data.unwrap();
    send(&ui, "art-open", "photo");
    let mut form = ui.get_art_form();
    assert!(form.preview.size().width > 0);
    form.crop_start = "20".into();
    form.brightness = "5".into();
    form.rounded = true;
    ui.set_art_form(form);
    send(&ui, "art-apply", "");
    assert!(picture().cropped && picture().effects.rounded);
    assert_eq!(picture().data.as_ref(), Some(&original));
    send(&ui, "art-reset", "");
    assert_eq!(picture().effects, Default::default());
    send(&ui, "art-open", "compress");
    send(&ui, "cancel", "");
    assert_eq!(picture().data.as_ref(), Some(&original));
    send(&ui, "art-open", "compress");
    send(&ui, "art-apply", "");
    assert!(picture().data.unwrap().len() < original.len());
    send(&ui, "undo", "");
    assert_eq!(picture().data.as_ref(), Some(&original));
}
