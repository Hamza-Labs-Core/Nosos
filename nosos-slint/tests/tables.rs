// SPDX-License-Identifier: MPL-2.0
//! Tables in the window: the size of a new one, and selecting, adding, deleting
//! and moving rows and columns with the pointer, the keys and the buttons.
use i_slint_core::{
    accessibility::AccessibleStringProperty, item_tree::ItemRc, items::AccessibleRole,
    window::WindowInner,
};
use nosos_slint::{
    nosos_core::{
        edit::EditSession,
        write::{export_text, write_docx, write_odt, ExportFormat},
        Block, Cell, Document, Paragraph,
    },
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString,
};
use std::{cell::RefCell, ops::ControlFlow, rc::Rc, time::Duration};

type Shown = (EditorWindow, Rc<RefCell<EditorController>>);

fn show(edit: EditSession) -> Shown {
    thread_local!(static READY: () = i_slint_backend_testing::init_no_event_loop());
    READY.with(|()| ());
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.show().unwrap();
    let size = LogicalSize::new(1360., 840.);
    ui.window().set_size(size);
    ui.window().dispatch_event(WindowEvent::Resized { size });
    ui.invoke_focus_editor();
    settle(&ui);
    (ui, editor)
}
fn settle(ui: &EditorWindow) {
    for _ in 0..400 {
        slint::platform::update_timers_and_animations();
        if !ui.get_drawing() {
            return;
        }
        ui.invoke_draw_next();
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the pages are never all drawn");
}
/// A document with a table of these rows, and the caret in its first cell.
fn with_table(rtl: bool, rows: &[&str]) -> Shown {
    let shown = show(EditSession::new_blank(rtl));
    let ui = &shown.0;
    let columns = rows[0].split(' ').count();
    send(ui, "table", &format!("{}x{columns}", rows.len()));
    let all = rows.iter().flat_map(|row| row.split(' '));
    for (i, text) in all.enumerate() {
        if i > 0 {
            send(ui, "next", "")
        }
        send(ui, "text", text)
    }
    let place = editor_table(&shown.1).0;
    send(ui, "block", &place.to_string());
    assert_eq!(texts(&shown.1), rows);
    shown
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into());
    assert_eq!(ui.get_notice(), "", "{command} {value}");
}
fn press(ui: &EditorWindow, held: &[Key], text: impl Into<SharedString>) {
    let text = text.into();
    let keys = held.iter().map(|key| SharedString::from(*key));
    let keys: Vec<_> = keys.chain([text]).collect();
    for text in keys.iter().cloned() {
        ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in keys.into_iter().rev() {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
}
fn table(doc: &Document) -> Option<(usize, &Vec<Vec<Cell>>)> {
    let mut blocks = doc.blocks.iter().enumerate();
    blocks.find_map(|(at, block)| match block {
        Block::Table(rows) => Some((at, rows)),
        _ => None,
    })
}
fn editor_table(editor: &RefCell<EditorController>) -> (usize, Vec<Vec<Cell>>) {
    let editor = editor.borrow();
    let (at, rows) = table(editor.session().document()).expect("a table");
    (at, rows.clone())
}
fn said(paragraphs: &[Paragraph]) -> String {
    let runs = paragraphs.iter().flat_map(|p| &p.runs);
    let text: String = runs.map(|r| r.text.as_str()).collect();
    if text.is_empty() {
        "-".into()
    } else {
        text
    }
}
/// Each row, with a space between two cells and `-` for an empty one.
fn texts(editor: &RefCell<EditorController>) -> Vec<String> {
    let row = |row: Vec<Cell>| {
        let cells = row.iter().map(|c| said(&c.paragraphs));
        cells.collect::<Vec<_>>().join(" ")
    };
    editor_table(editor).1.into_iter().map(row).collect()
}
/// Whether the page and the saved file say the same.
fn saved(editor: &RefCell<EditorController>) {
    let editor = editor.borrow();
    let doc = editor.session().document();
    let bytes = write_docx(doc).unwrap();
    let again = EditSession::open(&bytes).unwrap();
    let html = |doc: &Document| export_text(doc, ExportFormat::Html).unwrap();
    assert_eq!(html(again.document()), html(doc));
}
/// A right-to-left table of one row.
fn mirrored(cells: &[&str]) -> EditSession {
    let grid = r#"<w:gridCol w:w="2000"/>"#.repeat(cells.len());
    let cells = cells.iter().map(|text| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    });
    let cells: String = cells.collect();
    mirrored_row(&grid, &cells)
}
fn mirrored_row(grid: &str, cells: &str) -> EditSession {
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(zip, r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tblPr><w:bidiVisual/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid><w:tr>{cells}</w:tr></w:tbl><w:p/></w:body></w:document>"#).unwrap();
    EditSession::open(&zip.finish().unwrap().into_inner()).unwrap()
}
fn named(ui: &EditorWindow, role: AccessibleRole, label: &str) -> Option<ItemRc> {
    let root = ItemRc::new_root(WindowInner::from_pub(ui.window()).component());
    root.visit_descendants(|item| {
        let name = item.accessible_string_property(AccessibleStringProperty::Label);
        let is_it = item.accessible_role() == role && name.is_some_and(|n| n == label);
        if is_it && item.is_visible() {
            ControlFlow::Break(item.clone())
        } else {
            ControlFlow::Continue(())
        }
    })
}

#[test]
fn a_new_table_has_the_size_that_was_chosen() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "tables", "");
    assert_eq!(ui.get_dialog(), "table");
    // The squares have the keyboard: two of each at first.
    press(&ui, &[], Key::RightArrow);
    press(&ui, &[], Key::RightArrow);
    press(&ui, &[], Key::DownArrow);
    let squares = named(&ui, AccessibleRole::Slider, "Size of the table").unwrap();
    let value = squares.accessible_string_property(AccessibleStringProperty::Value);
    assert_eq!(value.unwrap(), "Rows: 3, columns: 4");
    press(&ui, &[], Key::Return);
    assert_eq!((ui.get_dialog(), ui.get_notice()), ("".into(), "".into()));
    assert_eq!(texts(&editor), ["- - - -"; 3]);
    // The caret is in its first cell, and the whole is one step.
    press(&ui, &[], "a");
    assert_eq!(texts(&editor)[0], "a - - -");
    send(&ui, "undo", "");
    send(&ui, "undo", "");
    assert!(table(editor.borrow().session().document()).is_none());
    // Any number, in Arabic digits too, but not one no table can have.
    for (size, rows) in [("12x15", 12), ("٣x٤", 3)] {
        send(&ui, "table", size);
        assert_eq!(texts(&editor).len(), rows);
        send(&ui, "undo", "");
    }
    for bad in ["0x2", "2x64", "x", "2", "-1x2", "99999999999999999999x1"] {
        ui.invoke_dispatch("tables".into(), "".into());
        ui.invoke_dispatch("table".into(), bad.into());
        assert!(ui.get_notice().contains("63"), "{bad}: {}", ui.get_notice());
        assert_eq!(ui.get_dialog(), "table");
        assert!(table(editor.borrow().session().document()).is_none());
        send(&ui, "cancel", "");
    }
    // Escape leaves without one.
    send(&ui, "tables", "");
    press(&ui, &[], Key::Escape);
    assert_eq!(ui.get_dialog(), "");
    assert!(table(editor.borrow().session().document()).is_none());
}

#[test]
fn the_squares_begin_at_the_right_in_arabic() {
    let (ui, editor) = show(EditSession::new_blank(true));
    ui.set_ui_rtl(true);
    send(&ui, "tables", "");
    press(&ui, &[], Key::LeftArrow);
    press(&ui, &[], Key::UpArrow);
    press(&ui, &[], Key::Return);
    assert_eq!(texts(&editor), ["- - -"]);
}

#[test]
fn rows_and_columns_are_added_and_deleted_in_one_step_each() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    let steps: [(&str, &[&str]); 7] = [
        ("table-row-above", &["- -", "a b", "c d"]),
        ("table-row-below", &["a b", "- -", "c d"]),
        ("table-column-left", &["- a b", "- c d"]),
        ("table-column-right", &["a - b", "c - d"]),
        ("table-delete-row", &["c d"]),
        ("table-delete-column", &["b", "d"]),
        ("table-move-down", &["c d", "a b"]),
    ];
    for (command, after) in steps {
        send(&ui, command, "");
        assert_eq!(texts(&editor), after, "{command}");
        saved(&editor);
        // The caret is in the table still, where the new cells are.
        assert!(ui.get_table().shown, "{command}");
        send(&ui, "undo", "");
        assert_eq!(texts(&editor), ["a b", "c d"], "{command}");
        send(&ui, "redo", "");
        assert_eq!(texts(&editor), after, "{command}");
        send(&ui, "undo", "");
    }
    // As many as are selected.
    send(&ui, "table-select-column", "");
    send(&ui, "table-row-below", "");
    assert_eq!(texts(&editor), ["a b", "c d", "- -", "- -"]);
    send(&ui, "undo", "");
    send(&ui, "table-delete", "");
    assert!(table(editor.borrow().session().document()).is_none());
    assert!(!ui.get_table().shown);
    send(&ui, "text", "after");
    send(&ui, "undo", "");
    send(&ui, "undo", "");
    assert_eq!(texts(&editor), ["a b", "c d"]);
}

#[test]
fn deleting_the_last_row_or_column_takes_the_table_away() {
    for command in ["table-delete-row", "table-delete-column"] {
        let (ui, editor) = with_table(false, &["a"]);
        send(&ui, command, "");
        assert!(table(editor.borrow().session().document()).is_none());
        send(&ui, "text", "on");
        assert!(editor.borrow().session().full_text().contains("on"));
        send(&ui, "undo", "");
        send(&ui, "undo", "");
        assert_eq!(texts(&editor), ["a"]);
    }
}

#[test]
fn tab_in_the_last_cell_adds_a_row() {
    let (ui, editor) = with_table(false, &["a b"]);
    press(&ui, &[], Key::Tab);
    assert_eq!(texts(&editor), ["a b"]);
    press(&ui, &[], Key::Tab);
    press(&ui, &[], "c");
    assert_eq!(texts(&editor), ["a b", "c -"]);
}

#[test]
fn left_and_right_are_those_of_the_screen() {
    let steps: [(&str, &str); 4] = [
        // As the file has them: the first is at the right.
        ("table-column-left", "a b - c"),
        ("table-column-right", "a - b c"),
        ("table-move-left", "a c b"),
        ("table-move-right", "b a c"),
    ];
    for arabic in [false, true] {
        let (ui, editor) = show(mirrored(&["a", "b", "c"]));
        ui.set_ui_rtl(arabic);
        send(&ui, "block", "0");
        send(&ui, "next", "");
        for (command, after) in steps {
            send(&ui, command, "");
            assert_eq!(texts(&editor), [after], "{command}");
            send(&ui, "undo", "");
            // The caret is in the middle cell again.
            assert!(ui.get_table().place.contains('2'), "{command}");
        }
        // The arrow goes to the cell that is there.
        send(&ui, "table-select-cell", "");
        press(&ui, &[Key::Shift], Key::LeftArrow);
        send(&ui, "delete", "");
        assert_eq!(texts(&editor), ["a - -"]);
    }
}

#[test]
fn cells_are_selected_with_the_keyboard() {
    let (ui, editor) = with_table(false, &["a b c", "d e f"]);
    let state = || ui.get_table();
    assert_eq!(state().place, "Table: row 1 of 2, column 1 of 3");
    assert!(state().shown && !state().selected);
    // All of the text, and then of the table.
    press(&ui, &[Key::Control], "a");
    assert!(!state().selected);
    press(&ui, &[Key::Control], "a");
    assert_eq!(state().place, "The whole table is selected");
    press(&ui, &[], Key::Escape);
    assert!(!state().selected);
    // From cell to cell.
    send(&ui, "table-select-cell", "");
    press(&ui, &[Key::Shift], Key::RightArrow);
    press(&ui, &[Key::Shift], Key::DownArrow);
    assert_eq!(state().place, "Selected cells: 2 by 2");
    assert_eq!(ui.get_marks().iter().filter(|m| m.w > 0.).count(), 4);
    // Delete takes the text only, as one step.
    press(&ui, &[], Key::Delete);
    assert_eq!(texts(&editor), ["- - c", "- - f"]);
    saved(&editor);
    send(&ui, "undo", "");
    assert_eq!(texts(&editor), ["a b c", "d e f"]);
    // The row of each selected cell, and then of one.
    send(&ui, "table-select-row", "");
    assert_eq!(state().place, "Selected rows: 2");
    // What is typed takes the place of all of it, as one step too.
    send(&ui, "block", "1");
    send(&ui, "table-select-row", "");
    assert_eq!(state().place, "Selected rows: 1");
    press(&ui, &[], "x");
    assert_eq!(texts(&editor)[0], "x - -");
    send(&ui, "undo", "");
    assert_eq!(texts(&editor), ["a b c", "d e f"]);
    // Backspace takes a whole column away.
    send(&ui, "block", "1");
    send(&ui, "table-select-column", "");
    press(&ui, &[], Key::Backspace);
    assert_eq!(texts(&editor), ["b c", "e f"]);
    // And nothing more while it is held.
    send(&ui, "end", "");
    send(&ui, "table-select-row", "");
    send(&ui, "backspace", "");
    send(&ui, "end", "");
    assert_eq!(texts(&editor), ["e f"]);
    send(&ui, "table-select-cell", "");
    send(&ui, "delete", "");
    send(&ui, "delete", " held");
    assert_eq!(texts(&editor), ["- f"]);
}

#[test]
fn the_keys_move_rows_and_columns() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    let held: &[Key] = if cfg!(target_os = "macos") {
        &[Key::Control, Key::Alt]
    } else {
        &[Key::Alt, Key::Shift]
    };
    for (key, after) in [
        (Key::DownArrow, ["c d", "a b"]),
        (Key::RightArrow, ["d c", "b a"]),
        (Key::UpArrow, ["b a", "d c"]),
        (Key::LeftArrow, ["a b", "c d"]),
        // There is nothing beyond.
        (Key::LeftArrow, ["a b", "c d"]),
    ] {
        press(&ui, held, key);
        assert_eq!(texts(&editor), after);
    }
    press(&ui, held, Key::Home);
    assert_eq!(ui.get_table().place, "Selected rows: 1");
    // The columns of the whole row are all of them, as in Word.
    press(&ui, held, Key::PageUp);
    assert_eq!(ui.get_table().place, "Selected columns: 2");
    press(&ui, &[], Key::Escape);
    press(&ui, held, Key::PageUp);
    assert_eq!(ui.get_table().place, "Selected columns: 1");
    // The caret moved with its cell all along.
    press(&ui, &[], Key::Escape);
    press(&ui, &[], "x");
    assert!(texts(&editor)[0].contains('x'));
}

#[test]
fn a_link_reaches_each_paragraph_in_selected_cells_in_one_step() {
    let (ui, editor) = with_table(false, &["one two", "three four"]);
    ui.invoke_select_offsets(1, 1);
    send(&ui, "enter", "");
    assert!(ui.get_table().place.contains("paragraph 2 of 2"));
    ui.set_ui_rtl(true);
    send(&ui, "refresh", "");
    assert!(ui.get_table().place.contains("الفقرة 2 من 2"));
    ui.set_ui_rtl(false);
    press(&ui, &[Key::Control], "a");
    assert_eq!(ui.get_table().place, "Selected cells: 1 by 1");
    send(&ui, "table-select-row", "");
    send(&ui, "link-edit", "");
    assert!(ui.get_link_text_fixed());
    ui.set_link_address("https://example.com/".into());
    send(&ui, "link-save", "");
    let linked = || {
        let rows = editor_table(&editor).1;
        assert_eq!(rows[0][0].paragraphs.len(), 2);
        let count = |row: &[Cell]| {
            row.iter()
                .flat_map(|c| &c.paragraphs)
                .filter(|p| {
                    p.runs
                        .iter()
                        .any(|r| r.format.link.as_deref() == Some("https://example.com/"))
                })
                .count()
        };
        (count(&rows[0]), count(&rows[1]))
    };
    assert_eq!(linked(), (3, 0));
    send(&ui, "undo", "");
    assert_eq!(linked(), (0, 0));
    send(&ui, "redo", "");
    assert_eq!(linked(), (3, 0));
    send(&ui, "table-select-row", "");
    send(&ui, "link-remove", "");
    assert_eq!(linked(), (0, 0));
}

#[test]
fn mixed_direction_cells_keep_their_formatting_after_two_saves() {
    let (ui, editor) = with_table(true, &["نص word"]);
    send(&ui, "rtl", "");
    send(&ui, "next", "");
    send(&ui, "ltr", "");
    send(&ui, "table-select-row", "");
    send(&ui, "to-right", "");
    send(&ui, "bold", "");
    let rows = editor_table(&editor).1;
    assert_eq!(rows[0][0].paragraphs[0].format.align.as_ref(), "start");
    assert_eq!(rows[0][1].paragraphs[0].format.align.as_ref(), "end");
    let doc = editor.borrow().session().document().clone();
    for odt in [true, false] {
        let mut current = doc.clone();
        for _ in 0..2 {
            let bytes = if odt {
                write_odt(&current)
            } else {
                write_docx(&current)
            }
            .unwrap();
            current = EditSession::open(&bytes).unwrap().document().clone();
            let (_, rows) = table(&current).unwrap();
            for (c, rtl) in [true, false].into_iter().enumerate() {
                let cell = &rows[0][c];
                assert!(cell.mirrored);
                let p = &cell.paragraphs[0];
                assert_eq!(p.format.bidi, Some(rtl));
                assert!(p.runs.iter().any(|r| r.format.bold));
            }
        }
    }
}

#[test]
fn a_look_reaches_all_selected_cells() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    send(&ui, "table-select-column", "");
    for (command, value) in [
        ("bold", ""),
        ("ink", "2686eb"),
        ("center", ""),
        ("bullet", ""),
    ] {
        let looks = || format!("{:?}", editor_table(&editor));
        let before = looks();
        send(&ui, command, value);
        assert!(ui.get_table().selected, "{command}");
        assert!(looks() != before, "{command}");
        send(&ui, "undo", "");
        assert!(looks() == before, "{command}: one step");
        send(&ui, "table-select-column", "");
    }
    send(&ui, "bold", "");
    send(&ui, "center", "");
    for row in editor_table(&editor).1 {
        let look = |cell: &Cell| {
            let p = &cell.paragraphs[0];
            (p.runs[0].format.bold, p.format.align.to_string())
        };
        assert_eq!(look(&row[0]), (true, "center".into()));
        assert!(!look(&row[1]).0 && look(&row[1]).1 != "center");
    }
    saved(&editor);
}

#[test]
fn the_buttons_have_names_and_do_what_they_say() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    for name in [
        "Add row above",
        "Add row below",
        "Add column left",
        "Add column right",
        "Select cell",
        "Select row",
        "Select column",
        "Select table",
        "Move row up",
        "Move row down",
        "Move column left",
        "Move column right",
        "Delete row",
        "Delete column",
        "Delete table",
    ] {
        assert!(named(&ui, AccessibleRole::Button, name).is_some(), "{name}");
    }
    let below = named(&ui, AccessibleRole::Button, "Add row below").unwrap();
    click(&ui, middle(&below));
    assert_eq!(texts(&editor), ["a b", "- -", "c d"]);
    // They are there only while the caret is in a table.
    send(&ui, "block", "0");
    assert!(named(&ui, AccessibleRole::Button, "Add row below").is_none());
    // Outside of one the commands say what is missing.
    ui.invoke_dispatch("table-row-below".into(), "".into());
    assert!(ui.get_notice().contains("cell of a table"));
    ui.set_ui_rtl(true);
    let place = editor_table(&editor).0;
    send(&ui, "block", &place.to_string());
    for name in ["إضافة عمود يسارًا", "حذف الجدول"] {
        assert!(named(&ui, AccessibleRole::Button, name).is_some(), "{name}");
    }
    let x = |name| middle(&named(&ui, AccessibleRole::Button, name).unwrap()).x;
    assert!(x("إضافة عمود يسارًا") < x("إضافة عمود يمينًا"));
}

fn middle(item: &ItemRc) -> LogicalPosition {
    let at = item.map_to_native_window(item.geometry().center());
    LogicalPosition::new(at.x, at.y)
}
fn click(ui: &EditorWindow, position: LogicalPosition) {
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        ui.window().dispatch_event(event);
    }
    settle(ui);
}

/// Points of the page of the caret, on the canvas and in the window. The page
/// beside it says where the canvas is.
struct Places {
    canvas: (f32, f32),
    window: (f32, f32),
    scale: f32,
}
impl Places {
    fn of(ui: &EditorWindow) -> Self {
        let next = ui.get_tiles().iter().find(|t| t.page == 1).unwrap();
        let tile = named(ui, AccessibleRole::Image, "Page 2").unwrap();
        let at = tile.map_to_native_window(tile.geometry().origin);
        let canvas = (ui.get_canvas().x + 1., 1.);
        Self {
            canvas,
            window: (canvas.0 + at.x - next.x, canvas.1 + at.y - next.y),
            scale: ui.get_state().zoom as f32 * 0.0124,
        }
    }
    fn grip(&self, ui: &EditorWindow, x: f32, y: f32) -> i32 {
        let (left, top) = self.canvas;
        let spot = ui.invoke_page_at(left + x * self.scale, top + y * self.scale);
        assert_eq!(spot.page, 0);
        spot.grip
    }
    fn at(&self, x: f32, y: f32) -> LogicalPosition {
        let (left, top) = self.window;
        LogicalPosition::new(left + x * self.scale, top + y * self.scale)
    }
}

#[test]
fn rows_and_columns_are_dragged_to_another_place() {
    let (ui, editor) = with_table(false, &["a b c", "d e f", "g h i"]);
    // A second page beside this one.
    send(&ui, "document-end", "");
    send(&ui, "break", "");
    send(&ui, "side-by-side", "");
    let start = editor_table(&editor).0.to_string();
    send(&ui, "block", &start);
    settle(&ui);
    let places = Places::of(&ui);
    let caret = |steps: usize| {
        send(&ui, "block", &start);
        for _ in 0..steps {
            send(&ui, "next", "")
        }
        let state = ui.get_state();
        (state.x, state.y + state.caret_height / 2.)
    };
    let ((x, y), (_, below), (last, _)) = (caret(0), caret(6), caret(2));
    // Beside the table a press selects the row, and above it the column.
    let beside = (1..60).map(|i| x - i as f32);
    let beside = beside.clone().find(|x| places.grip(&ui, *x, y) == 1);
    let beside = beside.expect("a place to select a row") - 3.;
    let above = (1..60).map(|i| y - i as f32);
    let above = above.clone().find(|y| places.grip(&ui, last, *y) == 2);
    let above = above.expect("a place to select a column") - 1.;
    assert_eq!(places.grip(&ui, x, y), 0);
    click(&ui, places.at(beside, y));
    assert_eq!(ui.get_table().place, "Selected rows: 1");
    assert_eq!(places.grip(&ui, x, y), 3);

    let window = ui.window();
    let button = PointerEventButton::Left;
    let hold = |from: (f32, f32), to: (f32, f32)| {
        let position = places.at(from.0, from.1);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        assert!(ui.get_table().moving);
        let position = places.at(to.0, to.1);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        position
    };
    // The first row goes under the last.
    let before = texts(&editor);
    let position = hold((x, y), (x, below + 8.));
    assert!(ui.get_table().dropping);
    assert_eq!(texts(&editor), before);
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    assert_eq!(texts(&editor), ["d e f", "g h i", "a b c"]);
    assert!(!ui.get_table().moving && ui.get_table().selected);
    saved(&editor);
    send(&ui, "undo", "");
    assert_eq!(texts(&editor), before);
    // Escape lets go without a change.
    click(&ui, places.at(beside, y));
    let position = hold((x, y), (x, below + 8.));
    press(&ui, &[], Key::Escape);
    assert!(!ui.get_table().moving);
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    assert_eq!(texts(&editor), before);
    // The last column goes to the front.
    click(&ui, places.at(last, above));
    assert_eq!(ui.get_table().place, "Selected columns: 1");
    let position = hold((last, y), (x, y));
    assert!(ui.get_table().dropping);
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    assert_eq!(texts(&editor), ["c a b", "f d e", "i g h"]);
    send(&ui, "undo", "");
    // A press without a drag puts the caret there.
    click(&ui, places.at(beside, y));
    click(&ui, places.at(x, y));
    assert!(!ui.get_table().selected);
    assert_eq!(ui.get_table().place, "Table: row 1 of 3, column 1 of 3");
    // From a cell to another one the drag selects cells.
    let position = places.at(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    let position = places.at(last, below);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    assert_eq!(ui.get_table().place, "Selected cells: 3 by 3");
}

#[test]
fn a_table_in_a_header_is_changed_there() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "header", "");
    send(&ui, "table", "2x2");
    send(&ui, "text", "x");
    send(&ui, "table-row-above", "");
    send(&ui, "table-delete-column", "");
    assert!(ui.get_table().shown);
    send(&ui, "undo", "");
    send(&ui, "undo", "");
    send(&ui, "margin-close", "");
    assert!(!ui.get_table().shown);
    let editor = editor.borrow();
    let bytes = write_docx(editor.session().document()).unwrap();
    EditSession::open(&bytes).unwrap();
}

/// `Title` right above a table of two rows and two columns, with no space
/// between, and a second page.
fn under_text() -> EditSession {
    let cell = |text: &str| format!("<w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>");
    let row = |a, b| format!("<w:tr>{}{}</w:tr>", cell(a), cell(b));
    opened(&format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{}{}</w:tbl><w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p/>"#,
        row("a", "b"),
        row("c", "d")
    ))
}
fn opened(body: &str) -> EditSession {
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(zip, r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#).unwrap();
    EditSession::open(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn a_press_on_text_right_above_a_table_is_for_the_text() {
    let (ui, editor) = show(under_text());
    send(&ui, "side-by-side", "");
    send(&ui, "block", "0");
    settle(&ui);
    let places = Places::of(&ui);
    let state = ui.get_state();
    let (x, bottom) = (state.x + 5., state.y + state.caret_height);
    for up in [0.5, 1., 2., 4., 6.] {
        assert_eq!(places.grip(&ui, x, bottom - up), 0, "{up}");
    }
    click(&ui, places.at(x, bottom - 2.));
    assert!(!ui.get_table().selected);
    press(&ui, &[], "x");
    assert_eq!(texts(&editor), ["a b", "c d"]);
    let text = editor.borrow().session().paragraph_text(0).unwrap();
    assert!(text.contains('x') && text.len() == 6, "{text}");
    // The top edge of the table itself still selects a column.
    let mut edge = (0..12).map(|i| bottom + i as f32 * 0.5);
    let edge = edge.find(|y| places.grip(&ui, x, *y) == 2);
    click(&ui, places.at(x, edge.expect("a place to select a column")));
    assert_eq!(ui.get_table().place, "Selected columns: 1");
}

#[test]
fn cutting_cells_loses_nothing() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    let mut doc = editor.borrow().session().document().clone();
    let place = table(&doc).unwrap().0;
    let Block::Table(rows) = &mut doc.blocks[place] else {
        panic!()
    };
    rows[0][1].paragraphs[0].runs[0].text = "\u{FFFC}".into();
    drop((ui, editor));
    let (ui, editor) = show(EditSession::from_document(doc));
    send(&ui, "block", &place.to_string());
    send(&ui, "table-select-row", "");
    let before = texts(&editor);
    ui.invoke_dispatch("cut".into(), "".into());
    assert!(ui.get_notice().contains("Nothing was cut"));
    assert_eq!(texts(&editor), before);
    // The clipboard is that of whoever runs this, but for a machine of CI.
    if std::env::var_os("CI").is_none() {
        return;
    }
    send(&ui, "block", &place.to_string());
    send(&ui, "down", "");
    send(&ui, "table-select-row", "");
    ui.invoke_dispatch("cut".into(), "".into());
    if ui.get_notice().is_empty() {
        assert_eq!(texts(&editor), before[..1].to_vec());
        send(&ui, "undo", "");
    }
    // Without a clipboard nothing goes.
    assert_eq!(texts(&editor), before);
}

#[test]
fn what_is_not_copied_is_not_cut() {
    let w = r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
    let chart = |size: &str| {
        format!(
            r#"<w:drawing {w}><wp:inline>{size}<wp:docPr id="1" name="Chart 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId9"/></a:graphicData></a:graphic></wp:inline></w:drawing>"#
        )
    };
    let things = [
        chart(r#"<wp:extent cx="1270000" cy="635000"/>"#),
        chart(""),
        r#"<w:object w:dxaOrig="1440" w:dyaOrig="1440"/>"#.into(),
        r#"<w:footnoteReference w:id="2"/>"#.into(),
        r#"</w:r><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x+1</m:t></m:r></m:oMath><w:r>"#.into(),
        r#"<w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t>"#.into(),
    ];
    let cell = |text: &str, more: &str| {
        format!("<w:tc><w:p><w:r><w:t>{text}</w:t></w:r><w:r>{more}</w:r></w:p></w:tc>")
    };
    let rows = things.iter().map(|thing| {
        let cells = cell("a", thing) + &cell("b", "");
        format!("<w:tr>{cells}</w:tr>")
    });
    let rows: String = rows.collect();
    let (ui, editor) = show(opened(&format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl><w:p/>"#
    )));
    // The window tells what it does not show all the while.
    let run = |command: &str, value: &str| ui.invoke_dispatch(command.into(), value.into());
    let before = texts(&editor);
    assert_eq!(before.len(), things.len());
    for (row, thing) in things.iter().enumerate() {
        run("block", "0");
        for _ in 0..row * 2 {
            press(&ui, &[], Key::Tab)
        }
        let place = format!("Table: row {} of {}, column 1 of 2", row + 1, things.len());
        assert_eq!(ui.get_table().place, place.as_str());
        for command in ["table-select-row", "table-select-cell"] {
            run(command, "");
            ui.invoke_dispatch("cut".into(), "".into());
            assert!(ui.get_notice().contains("Nothing was cut"), "{thing}");
            assert_eq!(texts(&editor), before);
        }
    }
    // A row beside such a one has none of it.
    run("block", "0");
    run("table-row-below", "");
    let (_, rows) = editor_table(&editor);
    assert!(rows[0][0].paragraphs[0].format.undrawn);
    assert!(!rows[1][0].paragraphs[0].format.undrawn);
}

#[test]
fn a_joined_paragraph_is_not_cut_with_an_object_in_it() {
    let object = r#"<w:p><w:r><w:object/></w:r><w:r><w:t>b</w:t></w:r></w:p>"#;
    let (ui, editor) = show(opened(&format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p>{object}</w:tc></w:tr><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#
    )));
    let run = |command: &str, value: &str| ui.invoke_dispatch(command.into(), value.into());
    let lines = || editor_table(&editor).1[0][0].paragraphs.len();
    run("block", "0");
    assert_eq!(lines(), 2);
    // Over the text of the first paragraph, to the start of the next one.
    press(&ui, &[], Key::RightArrow);
    press(&ui, &[], Key::RightArrow);
    press(&ui, &[], Key::Backspace);
    assert_eq!(lines(), 1);
    run("table-select-row", "");
    let before = texts(&editor);
    run("cut", "");
    assert!(ui.get_notice().contains("Nothing was cut"));
    assert_eq!(texts(&editor), before);
}

#[test]
fn fields_and_links_are_cut() {
    // The clipboard is that of whoever runs this, but for a machine of CI.
    if std::env::var_os("CI").is_none() {
        return;
    }
    let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let field = |code: &str| {
        format!(
            "{}<w:r><w:instrText>{code}</w:instrText></w:r>{}<w:r><w:t>7</w:t></w:r>{}",
            mark("begin"),
            mark("separate"),
            mark("end")
        )
    };
    let things = [
        r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>7</w:t></w:r></w:fldSimple>"#.to_string(),
        r#"<w:fldSimple w:instr=" AUTHOR "><w:r><w:t>7</w:t></w:r></w:fldSimple>"#.to_string(),
        field(" PAGE "),
        field(" AUTHOR "),
        r#"<w:hyperlink w:anchor="there"><w:r><w:t>7</w:t></w:r></w:hyperlink>"#.to_string(),
    ];
    for thing in things {
        let (ui, editor) = show(opened(&format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p>{thing}</w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
        )));
        let before = texts(&editor);
        send(&ui, "block", "0");
        send(&ui, "table-select-row", "");
        ui.invoke_dispatch("cut".into(), "".into());
        let notice = ui.get_notice();
        assert!(!notice.contains("Nothing was cut"), "{thing}");
        // Without a clipboard nothing goes.
        let left = if notice.is_empty() {
            &before[1..]
        } else {
            &before[..]
        };
        assert_eq!(texts(&editor), left.to_vec(), "{thing}: {notice}");
    }
}

/// Two rows of three columns: `a` is two columns wide, and `c` two rows high.
fn merged() -> EditSession {
    use std::io::{Cursor, Write};
    let cell = |look: &str, text: &str| {
        format!("<w:tc><w:tcPr>{look}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
    };
    let rows = [
        [
            cell(r#"<w:gridSpan w:val="2"/>"#, "a"),
            cell(r#"<w:vMerge w:val="restart"/>"#, "c"),
        ]
        .concat(),
        [
            cell("", "d"),
            cell("", "e"),
            "<w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>".into(),
        ]
        .concat(),
        [cell("", "g"), cell("", "h"), cell("", "i")].concat(),
    ];
    let rows: String = rows.iter().map(|r| format!("<w:tr>{r}</w:tr>")).collect();
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(zip, r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl><w:p/></w:body></w:document>"#).unwrap();
    EditSession::open(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn merged_cells_are_selected_and_moved_whole() {
    let (ui, editor) = show(merged());
    let before = texts(&editor);
    send(&ui, "block", "0");
    // To the right of "a" is "c", which has two rows.
    send(&ui, "table-select-cell", "");
    press(&ui, &[Key::Shift], Key::RightArrow);
    assert_eq!(ui.get_table().place, "Selected cells: 2 by 3");
    press(&ui, &[], Key::Escape);
    // Every command leaves a table that is saved as it is shown, and undone.
    for (steps_on, start) in ["a", "c", "d", "e", "g", "h", "i"].iter().enumerate() {
        for command in [
            "table-row-above",
            "table-row-below",
            "table-column-left",
            "table-column-right",
            "table-move-up",
            "table-move-down",
            "table-move-left",
            "table-move-right",
            "table-delete-row",
            "table-delete-column",
        ] {
            for select in ["", "table-select-row", "table-select-column"] {
                send(&ui, "block", "0");
                for _ in 0..steps_on {
                    send(&ui, "next", "")
                }
                if !select.is_empty() {
                    send(&ui, select, "")
                }
                let steps = editor.borrow().session().revision();
                send(&ui, command, "");
                if table(editor.borrow().session().document()).is_some() {
                    saved(&editor)
                }
                if editor.borrow().session().revision() != steps {
                    send(&ui, "undo", "")
                }
                assert_eq!(texts(&editor), before, "{start} {select} {command}");
            }
        }
    }
}

#[test]
fn a_long_table_over_many_pages_is_changed_as_a_whole() {
    let (ui, editor) = show(EditSession::new_blank(false));
    send(&ui, "table", "300x4");
    let pages = ui.get_state().pages;
    assert!(pages > 3);
    send(&ui, "text", "first");
    send(&ui, "table-select-column", "");
    send(&ui, "table-move-right", "");
    assert_eq!(texts(&editor)[0], "- first - -");
    send(&ui, "table-delete-column", "");
    assert_eq!(texts(&editor)[0], "- - -");
    saved(&editor);
    send(&ui, "undo", "");
    send(&ui, "table-select", "");
    send(&ui, "backspace", "");
    assert!(table(editor.borrow().session().document()).is_none());
    assert_eq!(ui.get_state().pages, 1);
    send(&ui, "undo", "");
    assert_eq!((texts(&editor).len(), ui.get_state().pages), (300, pages));
}

#[test]
fn keyboard_reaches_table_styles_and_named_cell_tools() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    press(&ui, &[], Key::F4);
    assert_eq!(ui.get_dialog(), "table-format");
    for label in [
        "Ocean",
        "First column",
        "Top left",
        "Pencil",
        "Eraser",
        "Right to left",
    ] {
        assert!(
            named(&ui, AccessibleRole::Button, label).is_some(),
            "{label}"
        );
    }
    press(&ui, &[], Key::Return);
    assert_eq!(ui.get_dialog(), "");
    assert!(editor_table(&editor).1[0][0].fill.is_some());
    send(&ui, "table-paint", "direction");
    assert!(editor_table(&editor).1[0][0].mirrored);
    send(&ui, "undo", "");
    assert!(!editor_table(&editor).1[0][0].mirrored);
}

#[test]
fn tab_enters_an_inner_table_and_announces_its_address() {
    let cells = r#"<w:tc><w:p><w:r><w:t>قبل</w:t></w:r></w:p><w:tbl><w:tblGrid><w:gridCol w:w="900"/><w:gridCol w:w="900"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p><w:p/></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>بعد</w:t></w:r></w:p></w:tc>"#;
    let (ui, editor) = show(mirrored_row(r#"<w:gridCol w:w="4000"/>"#, cells));
    send(&ui, "block", &editor_table(&editor).0.to_string());
    press(&ui, &[], Key::Tab);
    assert!(ui
        .get_table()
        .place
        .contains("inner table, row 1, column 1"));
    press(&ui, &[], Key::Tab);
    assert!(ui
        .get_table()
        .place
        .contains("inner table, row 1, column 2"));
    press(&ui, &[], "x");
    assert!(said(&editor_table(&editor).1[0][0].paragraphs).contains("xB"));
    press(&ui, &[], Key::Tab);
    assert!(!ui.get_table().place.contains("inner table"));
    press(&ui, &[Key::Shift], Key::Tab);
    assert!(ui
        .get_table()
        .place
        .contains("inner table, row 1, column 2"));
}

#[test]
fn keyboard_merge_and_named_dimensions() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    send(&ui, "table-select", "");
    press(&ui, &[], Key::F4);
    for label in [
        "Merge cells",
        "Split cells",
        "Column width",
        "Exact height",
        "Keep row together",
    ] {
        assert!(
            named(&ui, AccessibleRole::Button, label).is_some(),
            "{label}"
        );
    }
    // Wrap to Repeat header rows, then move up four rows to Merge cells.
    for _ in 0..5 {
        press(&ui, &[], Key::UpArrow);
    }
    press(&ui, &[], Key::Return);
    assert_eq!(editor_table(&editor).1[0][0].span, 2);
    assert!(ui.get_table().place.contains("merged cell"));
    send(&ui, "table-paint", "size-split=2x2");
    assert_eq!(editor_table(&editor).1[1].len(), 2);
}

#[test]
fn divider_drag_follows_reading_order_and_undoes_once() {
    for rtl in [false, true] {
        let (ui, editor) = with_table(rtl, &["a b", "c d"]);
        send(&ui, "document-end", "");
        send(&ui, "break", "");
        send(&ui, "side-by-side", "");
        send(&ui, "block", &editor_table(&editor).0.to_string());
        settle(&ui);
        let places = Places::of(&ui);
        let state = ui.get_state();
        let y = state.y + state.caret_height / 2.;
        let sign = if rtl { -1. } else { 1. };
        let x = (10..800)
            .map(|i| state.x + i as f32 * sign)
            .find(|x| places.grip(&ui, *x, y) == 4)
            .unwrap();
        let button = PointerEventButton::Left;
        let position = places.at(x, y);
        let window = ui.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        let position = places.at(x + sign * 15., y);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        assert!(ui.get_table().dropping);
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        let (_, rows) = editor_table(&editor);
        assert!(rows[0][0].width > rows[0][1].width);
        send(&ui, "undo", "");
        assert_eq!(editor_table(&editor).1[0][0].width, None);
        let bottom = (3..60)
            .map(|i| y + i as f32)
            .find(|b| places.grip(&ui, state.x, *b) == 5)
            .unwrap();
        let position = places.at(state.x, bottom);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        let position = places.at(state.x, bottom + 18.);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        assert!(matches!(
            editor_table(&editor).1[0][0].row_height,
            Some((_, true))
        ));
        send(&ui, "undo", "");
        assert!(editor_table(&editor).1[0][0].row_height.is_none());
    }
}

#[test]
fn repeat_header_is_one_keyboard_edit_and_copies_ignore_clicks() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    press(&ui, &[], Key::F4);
    assert!(named(&ui, AccessibleRole::Button, "Repeat header rows").is_some());
    press(&ui, &[], Key::LeftArrow);
    press(&ui, &[], Key::Return);
    assert!(editor_table(&editor).1[0][0].header_row);
    send(&ui, "undo", "");
    assert!(!editor_table(&editor).1[0][0].header_row);
    send(&ui, "redo", "");
    let bytes = write_docx(editor.borrow().session().document()).unwrap();
    let mut reopened = EditSession::open(&bytes).unwrap();
    let block = table(reopened.document()).unwrap().0;
    assert!(table(reopened.document()).unwrap().1[0][0].header_row);
    reopened.insert_rows(block, 1, 100, true).unwrap();
    let (pages, _) = nosos_core::layout_for_editing(reopened.document()).unwrap();
    let bounds = pages[1].repeated_header().unwrap();
    let (ui, editor) = show(reopened);
    send(&ui, "block", &block.to_string());
    ui.invoke_hit(1, bounds.x + 10., bounds.y + 5., false);
    ui.invoke_hit(1, bounds.x + 20., bounds.y + 5., true);
    send(&ui, "text", "X");
    assert!(texts(&editor)[0].contains('X'));
}

#[test]
fn table_look_and_layout_commands_are_individual_edits() {
    let (ui, editor) = with_table(false, &["a b", "c d"]);
    send(&ui, "table-paint", "last");
    assert!(editor_table(&editor).1[0][0].origin.options().last);
    send(&ui, "table-paint", "vertical-bands");
    send(&ui, "table-paint", "fixed");
    assert_eq!(
        editor_table(&editor).1[0][0].origin.fixed_layout,
        Some(true)
    );
    send(&ui, "undo", "");
    assert_ne!(
        editor_table(&editor).1[0][0].origin.fixed_layout,
        Some(true)
    );
    assert!(
        editor_table(&editor).1[0][0]
            .origin
            .options()
            .vertical_bands
    );
    send(&ui, "redo", "");
    assert_eq!(
        editor_table(&editor).1[0][0].origin.fixed_layout,
        Some(true)
    );
}
