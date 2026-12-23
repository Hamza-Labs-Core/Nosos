// SPDX-License-Identifier: MPL-2.0
//! Reading a document by scrolling: its pages one after the other or side by
//! side, the page the status bar names, and a selection over two pages.
use i_slint_core::{
    accessibility::AccessibleStringProperty, item_tree::ItemRc, items::AccessibleRole,
    window::WindowInner,
};
use nosos_slint::{
    nosos_core::{edit::EditSession, write::write_docx, Block, Document, Paragraph, Run},
    EditorController, EditorWindow,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

/// The middle of the pages in the window of these tests.
const PAGES: (f32, f32) = (760., 450.);

fn page(words: &str, rtl: bool) -> Block {
    let mut paragraph = Paragraph {
        runs: vec![Run {
            text: words.into(),
            format: Default::default(),
            picture: None,
        }],
        ..Default::default()
    };
    paragraph.format.bidi = Some(rtl);
    Block::Paragraph(Box::new(paragraph))
}
/// A document with one line of text on every page.
fn document(pages: usize, rtl: bool) -> Document {
    let mut doc = EditSession::new_blank(rtl).document().clone();
    doc.blocks = (0..pages)
        .flat_map(|i| {
            let words = if rtl { "صفحة" } else { "page" };
            let text = page(&format!("{words} {}", i + 1), rtl);
            [Some(text), (i + 1 < pages).then_some(Block::Break)]
        })
        .flatten()
        .collect();
    doc
}
/// Where the page beside that of the caret is in the window.
fn beside(ui: &EditorWindow, label: &str) -> LogicalPosition {
    use std::ops::ControlFlow;
    let root = ItemRc::new_root(WindowInner::from_pub(ui.window()).component());
    let found = root.visit_descendants(|item| {
        let name = item.accessible_string_property(AccessibleStringProperty::Label);
        if item.accessible_role() == AccessibleRole::Image && name.is_some_and(|n| n == label) {
            ControlFlow::Break(item.clone())
        } else {
            ControlFlow::Continue(())
        }
    });
    let item = found.unwrap_or_else(|| panic!("missing {label}"));
    let at = item.map_to_window(item.geometry().origin);
    LogicalPosition::new(at.x, at.y)
}
fn show(doc: Document) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    ready();
    open(EditorController::new(EditSession::from_document(doc), None).unwrap())
}
fn ready() {
    thread_local!(static READY: () = i_slint_backend_testing::init_no_event_loop());
    READY.with(|()| ());
}
fn open(editor: EditorController) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    open_with(editor, false)
}
fn open_with(
    editor: EditorController,
    spelling: bool,
) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = editor.with_spelling(spelling).attach(&ui);
    ui.show().unwrap();
    resize(&ui, 1_360., 840.);
    ui.invoke_focus_editor();
    settle(&ui);
    (ui, editor)
}
fn resize(ui: &EditorWindow, width: f32, height: f32) {
    let size = LogicalSize::new(width, height);
    ui.window().set_size(size);
    ui.window().dispatch_event(WindowEvent::Resized { size });
    settle(ui);
}
/// Let the window follow, and draw what is in view.
fn settle(ui: &EditorWindow) {
    for _ in 0..400 {
        slint::platform::update_timers_and_animations();
        if !ui.get_drawing() {
            return;
        }
        ui.invoke_draw_next();
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the pages are never all drawn");
}
/// What follows from a change is done once the window rests.
fn rest(ui: &EditorWindow) {
    for _ in 0..4 {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
        settle(ui);
    }
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into());
    settle(ui);
}
fn key(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    let window = ui.window();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    settle(ui);
}
fn wheel(ui: &EditorWindow, by: f32) {
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(PAGES.0, PAGES.1),
        delta_x: 0.,
        delta_y: by,
    });
    settle(ui);
}
fn tiles(ui: &EditorWindow) -> Vec<nosos_slint::PageTile> {
    ui.get_tiles().iter().collect()
}

#[test]
fn pages_follow_each_other_while_scrolling() {
    let (ui, editor) = show(document(40, false));
    let before = write_docx(editor.borrow().session().document()).unwrap();
    assert_eq!((ui.get_state().page, ui.get_view_page()), (0, 0));
    let height = ui.get_state().h * 1.24 + 2. + 20.;
    // The next page is in view before the first one is gone, and drawn.
    wheel(&ui, -height / 2.);
    let next = tiles(&ui).into_iter().find(|t| t.page == 1).unwrap();
    assert!(next.image.size().width > 0);
    assert_eq!(next.y, height.ceil());
    // Far down the status bar names the page there. The caret stays.
    wheel(&ui, -height * 9.5);
    assert_eq!(ui.get_view_page(), 10);
    assert_eq!(ui.get_state().page, 0);
    let there = tiles(&ui);
    assert!(there.iter().any(|t| t.page == 10) && there.iter().all(|t| t.page > 5));
    assert!(there.iter().all(|t| t.image.size().width > 0));
    // Page Down goes on from what is in view.
    key(&ui, Key::PageDown);
    assert_eq!((ui.get_state().page, ui.get_view_page()), (11, 11));
    assert_eq!(ui.get_reading_y(), 0.);
    // Typing goes to the caret, and comes back to it.
    wheel(&ui, 1e6);
    assert_eq!((ui.get_state().page, ui.get_view_page()), (11, 0));
    key(&ui, "x");
    assert_eq!((ui.get_state().page, ui.get_view_page()), (11, 11));
    send(&ui, "undo", "");
    // The ends of the document.
    send(&ui, "document-end", "");
    assert_eq!((ui.get_state().page, ui.get_view_page()), (39, 39));
    send(&ui, "document-start", "");
    assert_eq!((ui.get_state().page, ui.get_view_page()), (0, 0));
    assert_eq!(ui.get_reading_y(), 0.);
    // Looking at a document does not change it.
    let after = write_docx(editor.borrow().session().document()).unwrap();
    assert!(before == after);
}

#[test]
fn commands_leave_the_view_where_it_was_scrolled() {
    let (ui, _editor) = show(document(40, false));
    let height = ui.get_state().h * 1.24 + 22.;
    wheel(&ui, -height * 10.);
    for (command, value) in [("zoom-to", "90"), ("copy", ""), ("side-by-side", "")] {
        let before = ui.get_view_page();
        assert!(before >= 9, "{before} before {command}");
        send(&ui, command, value);
        let after = ui.get_view_page();
        assert!(
            (after - before).abs() <= 1,
            "{command}: {before} to {after}"
        );
        assert_eq!(ui.get_state().page, 0);
    }
    // A key that moves the caret comes back to it, also when it cannot move.
    key(&ui, Key::LeftArrow);
    assert_eq!((ui.get_state().page, ui.get_view_page()), (0, 0));
}

#[test]
fn a_click_after_find_stays_on_its_page() {
    let (ui, _editor) = show(document(40, false));
    let height = ui.get_state().h * 1.24 + 22.;
    send(&ui, "find", "");
    assert!(!ui.get_editor_has_focus());
    wheel(&ui, -height * 10.);
    let position = LogicalPosition::new(PAGES.0, PAGES.1);
    let button = PointerEventButton::Left;
    let window = ui.window();
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    settle(&ui);
    assert!(ui.get_editor_has_focus());
    let page = ui.get_state().page;
    assert!(page >= 9, "{page}");
    // Nothing goes on scrolling after it.
    for _ in 0..100 {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
        slint::platform::update_timers_and_animations();
    }
    settle(&ui);
    assert_eq!((ui.get_state().page, ui.get_view_page()), (page, page));
}

#[test]
fn text_that_is_composed_comes_into_view() {
    use i_slint_core::input::{InternalKeyEvent, KeyEventType};
    let (ui, editor) = show(document(40, false));
    let height = ui.get_state().h * 1.24 + 22.;
    wheel(&ui, -height * 10.);
    assert!(ui.get_view_page() >= 9);
    let mut event = InternalKeyEvent {
        event_type: KeyEventType::UpdateComposition,
        preedit_text: "ka".into(),
        ..Default::default()
    };
    ui.window()
        .dispatch_event(WindowEvent::internal(event.clone()));
    rest(&ui);
    assert!(ui.get_has_composition());
    assert_eq!(ui.get_view_page(), 0);
    event.event_type = KeyEventType::CommitComposition;
    event.preedit_text = Default::default();
    event.key_event.text = "か".into();
    ui.window().dispatch_event(WindowEvent::internal(event));
    rest(&ui);
    assert!(editor.borrow().session().full_text().contains('か'));
    assert_eq!(ui.get_view_page(), 0);
}

#[test]
fn the_card_of_a_misspelled_word_comes_into_view() {
    ready();
    nosos_slint::nosos_spell::Language::English.load();
    let mut doc = document(40, false);
    doc.blocks[0] = page("recieve", false);
    let session = EditSession::open(&write_docx(&doc).unwrap()).unwrap();
    let editor = EditorController::new(session, None).unwrap();
    let (ui, _editor) = open_with(editor, true);
    let height = ui.get_state().h * 1.24 + 22.;
    for _ in 0..2 {
        wheel(&ui, -height * 10.);
        assert!(ui.get_view_page() >= 9);
        // The same word again, too: it is selected already then.
        key(&ui, Key::Menu);
        rest(&ui);
        assert!(ui.get_spelling().shown);
        assert_eq!(ui.get_view_page(), 0);
        send(&ui, "spelling-close", "");
    }
}

#[test]
fn enter_in_the_search_goes_back_to_the_only_match() {
    let (ui, _editor) = show(document(40, false));
    send(&ui, "find", "");
    ui.set_find_text("page 37".into());
    for _ in 0..2 {
        key(&ui, Key::Return);
        rest(&ui);
        assert_eq!((ui.get_state().page, ui.get_view_page()), (36, 36));
        assert!(!ui.get_editor_has_focus());
        wheel(&ui, 1e6);
        assert_eq!(ui.get_view_page(), 0);
    }
}

#[test]
fn a_save_leaves_the_view_where_it_was_scrolled() {
    ready();
    let folder = std::env::temp_dir().join(format!("nosos-flow-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("long.docx");
    let bytes = write_docx(&document(40, false)).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    let session = EditSession::open(&bytes).unwrap();
    let editor = EditorController::for_file(session, file.clone(), &bytes, false).unwrap();
    let (ui, _editor) = open(editor);
    key(&ui, "x");
    assert!(ui.get_state().dirty);
    let height = ui.get_state().h * 1.24 + 22.;
    wheel(&ui, -height * 10.);
    let before = ui.get_view_page();
    assert!(before >= 9, "{before}");
    send(&ui, "save", "");
    assert!(!ui.get_state().dirty, "{}", ui.get_notice());
    assert!(std::fs::read(&file).unwrap() != bytes);
    assert_eq!(ui.get_view_page(), before);
    ui.hide().unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn pages_side_by_side_start_at_the_side_of_the_text() {
    for rtl in [false, true] {
        let (ui, editor) = show(document(9, rtl));
        let before = write_docx(editor.borrow().session().document()).unwrap();
        send(&ui, "side-by-side", "");
        // Two fit always: the pages get smaller for it.
        let canvas = ui.get_canvas();
        assert!(canvas.side && canvas.columns == 2, "{canvas:?}");
        assert!(ui.get_state().zoom < 100);
        let second = tiles(&ui).into_iter().find(|t| t.page == 1).unwrap();
        assert_eq!(second.y, canvas.y);
        assert_eq!(second.x < canvas.x, rtl);
        // Page Down goes to the next row.
        key(&ui, Key::PageDown);
        assert_eq!(ui.get_state().page, 2);
        // More fit when the pages are smaller, and what is in view stays there.
        send(&ui, "page", "6");
        send(&ui, "zoom-to", "30");
        assert!(ui.get_canvas().columns > 2);
        assert_eq!(ui.get_view_page(), 6);
        // A narrow window has one under the other.
        send(&ui, "zoom-to", "100");
        resize(&ui, 900., 700.);
        assert_eq!((ui.get_canvas().columns, ui.get_view_page()), (1, 6));
        // Off again.
        send(&ui, "side-by-side", "");
        assert!(!ui.get_canvas().side);
        let after = write_docx(editor.borrow().session().document()).unwrap();
        assert!(before == after);
    }
    // The zoom comes back with the pages one under the other.
    let (ui, _editor) = show(document(3, false));
    send(&ui, "side-by-side", "");
    send(&ui, "side-by-side", "");
    assert_eq!((ui.get_state().zoom, ui.get_canvas().columns), (100, 1));
}

#[test]
fn text_is_selected_over_two_pages() {
    let (ui, editor) = show(document(4, false));
    send(&ui, "side-by-side", "");
    let state = ui.get_state();
    let scale = state.zoom as f32 * 0.0124;
    let next = tiles(&ui).into_iter().find(|t| t.page == 1).unwrap();
    // Where the two pages are in the window.
    let beside = beside(&ui, "Page 2");
    let (window, button) = (ui.window(), PointerEventButton::Left);
    let line = |page: f32| {
        let left = beside.x + page - next.x + 1. + (state.x + 2.) * scale;
        let top = beside.y + 1. + (state.y + state.caret_height / 2.) * scale;
        LogicalPosition::new(left, top)
    };
    let position = line(ui.get_canvas().x);
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    assert_eq!(ui.get_state().page, 0);
    let mut position = line(next.x);
    position.x += 200. * scale;
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    settle(&ui);
    // The caret is on the second page, and both have a part of the selection.
    assert_eq!(ui.get_state().page, 1);
    assert_eq!(
        ui.get_marks().iter().filter(|m| m.label.is_empty()).count(),
        1
    );
    assert_eq!(
        ui.get_tile_marks()
            .iter()
            .filter(|m| m.label.is_empty())
            .count(),
        1
    );
    send(&ui, "delete", "");
    assert_eq!(ui.get_state().pages, 3);
    let text = editor.borrow().session().full_text();
    assert!(
        !text.contains("page 2") && text.contains("page 3"),
        "{text}"
    );
    send(&ui, "undo", "");
    assert_eq!(ui.get_state().pages, 4);
}

#[test]
fn a_click_on_another_page_goes_there() {
    let (ui, _editor) = show(document(6, false));
    let state = ui.get_state();
    ui.invoke_hit(2, state.x + 400., state.y + 5., false);
    assert_eq!(ui.get_state().page, 2);
    // Its picture was on the canvas, and the first page takes its place there.
    settle(&ui);
    assert!(tiles(&ui).iter().all(|t| t.page != 2));
    ui.invoke_hit(0, state.x, state.y + 5., true);
    assert_eq!(ui.get_state().page, 0);
    assert!(!tiles(&ui).is_empty() && !ui.get_marks().iter().any(|m| m.w < 0.));
    // With a header open, the text of the other pages waits.
    send(&ui, "margin-at", "300 30 1");
    assert!(ui.get_margin().shown);
    assert_eq!(ui.get_state().page, 1);
    ui.invoke_hit(3, state.x, state.y, false);
    assert_eq!(ui.get_state().page, 1);
    key(&ui, "T");
    // A double click in the text of another page goes back to it.
    send(&ui, "margin-at", "300 400 3");
    assert!(!ui.get_margin().shown);
    assert_eq!(ui.get_state().page, 3);
    settle(&ui);
}

#[test]
fn every_page_on_the_canvas_has_its_place() {
    let (ui, _editor) = show(document(5, false));
    let state = ui.get_state();
    let height = state.h * 1.24 + 2.;
    let spot = ui.invoke_page_at(0., height / 2.);
    assert!(spot.inside && spot.page == 0);
    assert!((spot.x - state.w / 2.).abs() < 0.5 && (spot.y - state.h / 2.).abs() < 0.5);
    let spot = ui.invoke_page_at(0., height + 1.);
    assert!(!spot.inside && spot.page == 0);
    let spot = ui.invoke_page_at(-5_000., height + 60.);
    assert!(!spot.inside && spot.page == 1);
    let spot = ui.invoke_page_at(0., 1e9);
    assert!(!spot.inside && spot.page == 4);
}
