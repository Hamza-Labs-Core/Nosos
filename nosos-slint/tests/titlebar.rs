// SPDX-License-Identifier: MPL-2.0
//! Every control of the Maktab title bar, in the editor and the viewer,
//! clicked with pointer events sent to the window (never the system cursor),
//! in Arabic and English.
use i_slint_core::{accessibility::AccessibleStringProperty, items::ItemRc, window::WindowInner};
use nosos_core::edit::EditSession;
use nosos_slint::{EditorController, EditorWindow, KitText, ViewerWindow};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    CloseRequestResponse, ComponentHandle, LogicalPosition, LogicalSize, ModelRc, SharedString,
    VecModel,
};
use std::{cell::RefCell, ops::ControlFlow, rc::Rc, time::Duration};

const WIDTH: f32 = 1360.;
const HEIGHT: f32 = 840.;

type Log = Rc<RefCell<Vec<String>>>;

/// The middle of the visible element with this accessible label, in window
/// coordinates; popups (the switcher, the palette) included.
fn find(window: &slint::Window, label: &str) -> Option<(f32, f32)> {
    bounds(window, label).map(|(x, y, _)| (x, y))
}

fn bounds(window: &slint::Window, label: &str) -> Option<(f32, f32, f32)> {
    let inner = WindowInner::from_pub(window);
    let visit = |root: ItemRc| {
        root.visit_descendants(|item| {
            let named = item
                .accessible_string_property(AccessibleStringProperty::Label)
                .is_some_and(|s| s == label);
            if named && item.is_visible() {
                let at = item.geometry().center();
                let middle = item.map_to_native_window(at);
                ControlFlow::Break((middle.x, middle.y, item.geometry().width()))
            } else {
                ControlFlow::Continue(())
            }
        })
    };
    visit(ItemRc::new_root(inner.component())).or_else(|| {
        let popups: Vec<_> = inner
            .active_popups()
            .iter()
            .map(|popup| popup.component.clone())
            .collect();
        popups
            .into_iter()
            .find_map(|popup| visit(ItemRc::new_root(popup)))
    })
}

fn tap(window: &slint::Window, (x, y): (f32, f32)) {
    let position = LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}

fn click(window: &slint::Window, label: &str) {
    let at = find(window, label).unwrap_or_else(|| panic!("no control labelled {label:?}"));
    tap(window, at);
}

fn key(window: &slint::Window, text: impl Into<SharedString>) {
    let text = text.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}

fn type_text(window: &slint::Window, text: &str) {
    for c in text.chars() {
        key(window, c);
    }
}

fn ctrl_k(window: &slint::Window) {
    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(window, "k");
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

/// Records the window actions and the suite picks instead of running the
/// ones that would leave the test: no other app and no browser is started,
/// and a close request is answered by keeping the window.
macro_rules! record {
    ($ui:expr, $log:expr) => {{
        let (log, weak) = ($log.clone(), $ui.as_weak());
        $ui.on_chrome(move |action| {
            log.borrow_mut().push(action.to_string());
            maktab_kit::window::act(&weak.unwrap(), &action);
        });
        let log = $log.clone();
        $ui.on_launch(move |i| log.borrow_mut().push(format!("launch{i}")));
        let log = $log.clone();
        $ui.window().on_close_requested(move || {
            log.borrow_mut().push("close-requested".into());
            CloseRequestResponse::KeepWindowShown
        });
        // Every app found, so the switcher rows have their plain names.
        $ui.set_installed(ModelRc::new(VecModel::from(vec![true; 7])));
    }};
}

/// The window buttons: minimize, maximize and restore, and close through the
/// window's own close request.
fn window_buttons(window: &slint::Window, t: &KitText<'_>, log: &Log, rtl: bool) {
    click(window, &t.get_minimize());
    assert_eq!(take(log), ["minimize"], "rtl={rtl}");
    click(window, &t.get_maximize());
    assert_eq!(take(log), ["maximize"], "rtl={rtl}");
    assert!(window.is_maximized(), "maximize, rtl={rtl}");
    click(window, &t.get_restore());
    assert_eq!(take(log), ["maximize"], "rtl={rtl}");
    assert!(!window.is_maximized(), "restore, rtl={rtl}");
    click(window, &t.get_close());
    assert_eq!(take(log), ["close"], "rtl={rtl}");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    assert_eq!(take(log), ["close-requested"], "rtl={rtl}");
}

/// The app button opens the switcher; a pick goes to the launch callback.
fn switcher(window: &slint::Window, t: &KitText<'_>, log: &Log, rtl: bool) {
    click(
        window,
        &format!(
            "{} · {}",
            if rtl { "نصوص" } else { "Nosos" },
            t.get_switch_apps()
        ),
    );
    assert!(
        find(window, &t.get_switcher_title()).is_some(),
        "switcher open, rtl={rtl}"
    );
    click(window, if rtl { "جداول" } else { "Jadawel" });
    assert_eq!(take(log), ["launch2"], "switcher pick, rtl={rtl}");
}

/// Two quick clicks on empty bar space maximize, two more restore.
fn empty_bar(window: &slint::Window, t: &KitText<'_>, log: &Log, rtl: bool) {
    let (x, _, width) = bounds(window, &t.get_command_field_label()).expect("the command field");
    // Beside the command field, on the start side, where nothing else is.
    let half = width / 2.;
    let at = (if rtl { x + half + 6. } else { x - half - 6. }, 20.);
    tap(window, at);
    tap(window, at);
    assert_eq!(take(log), ["click", "click"], "rtl={rtl}");
    assert!(window.is_maximized(), "double click, rtl={rtl}");
    tap(window, at);
    tap(window, at);
    take(log);
    assert!(!window.is_maximized(), "double click again, rtl={rtl}");
    // Let the last click expire so it does not pair with the next one.
    std::thread::sleep(maktab_kit::window::DOUBLE_CLICK);
}

#[test]
fn every_editor_title_bar_control_answers_the_pointer() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
        .attach(&ui);
    let log = Log::default();
    record!(ui, log);
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(WIDTH, HEIGHT));
    let window = ui.window();
    for rtl in [true, false] {
        ui.set_ui_rtl(rtl);
        ui.invoke_focus_editor();
        take(&log);
        let t = ui.global::<KitText>();

        window_buttons(window, &t, &log, rtl);

        // The title shows the document's name.
        assert!(find(
            window,
            &format!("{}: {}", t.get_document_title(), ui.get_state().name)
        )
        .is_some());

        // Quick save asks where, as Ctrl+S does for a new document.
        click(window, &t.get_save_hint());
        assert_eq!(ui.get_dialog(), "save", "quick save, rtl={rtl}");
        ui.invoke_dispatch("cancel".into(), "".into());

        // Theme pill: the whole chrome and the pages switch.
        let dark = ui.get_dark();
        click(window, &t.get_theme_hint());
        assert_eq!(ui.get_dark(), !dark, "theme pill, rtl={rtl}");
        click(window, &t.get_theme_hint());
        assert_eq!(ui.get_dark(), dark);

        // Language pill.
        click(window, &t.get_language_hint());
        assert_eq!(ui.get_ui_rtl(), !rtl, "language pill, rtl={rtl}");
        ui.set_ui_rtl(rtl);
        let t = ui.global::<KitText>();

        // The command field opens the palette; typing filters; Return runs.
        let zoom = ui.get_state().zoom;
        click(window, &t.get_command_field_label());
        assert!(
            find(window, &t.get_type_command()).is_some(),
            "palette, rtl={rtl}"
        );
        type_text(
            window,
            if rtl {
                "تكبير العرض"
            } else {
                "zoom in"
            },
        );
        key(window, Key::Return);
        assert_eq!(ui.get_state().zoom, zoom + 10, "palette command, rtl={rtl}");
        assert!(
            find(window, &t.get_type_command()).is_none(),
            "palette closed"
        );

        // Ctrl+K from the document opens it too, but not over a dialog.
        ui.invoke_focus_editor();
        ctrl_k(window);
        assert!(
            find(window, &t.get_type_command()).is_some(),
            "Ctrl+K, rtl={rtl}"
        );
        key(window, Key::Escape);
        assert!(
            find(window, &t.get_type_command()).is_none(),
            "Escape, rtl={rtl}"
        );
        ui.invoke_dispatch("save".into(), "".into());
        ctrl_k(window);
        assert!(
            find(window, &t.get_type_command()).is_none(),
            "Ctrl+K over a dialog"
        );
        ui.invoke_dispatch("cancel".into(), "".into());

        // The palette also reaches the window and the suite.
        ui.invoke_focus_editor();
        ctrl_k(window);
        type_text(
            window,
            if rtl {
                "فتح بريد"
            } else {
                "open bareed"
            },
        );
        key(window, Key::Return);
        assert_eq!(take(&log), ["launch6"], "palette suite command, rtl={rtl}");

        switcher(window, &t, &log, rtl);
        empty_bar(window, &t, &log, rtl);
    }
}

#[test]
fn every_viewer_title_bar_control_answers_the_pointer() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = ViewerWindow::new().unwrap();
    nosos_slint::attach_chrome(&ui);
    let log = Log::default();
    record!(ui, log);
    let found = Log::default();
    let words = found.clone();
    ui.on_find(move |query, back| {
        words.borrow_mut().push(format!("{query}:{back}"));
        -1
    });
    ui.set_doc_title("تقرير.docx".into());
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(WIDTH, HEIGHT));
    let window = ui.window();
    for rtl in [true, false] {
        ui.set_rtl(rtl);
        take(&log);
        let t = ui.global::<KitText>();

        window_buttons(window, &t, &log, rtl);
        assert!(find(window, &format!("{}: تقرير.docx", t.get_document_title())).is_some());

        // The viewer neither saves nor switches language.
        assert!(find(window, &t.get_save_hint()).is_none());
        assert!(find(window, &t.get_language_hint()).is_none());

        let dark = ui.get_dark();
        click(window, &t.get_theme_hint());
        assert_eq!(ui.get_dark(), !dark, "theme pill, rtl={rtl}");
        click(window, &t.get_theme_hint());

        // The palette's first row finds the words typed in the document.
        click(window, &t.get_command_field_label());
        type_text(window, "abc");
        key(window, Key::Return);
        assert_eq!(take(&found), ["abc:false"], "find, rtl={rtl}");
        ctrl_k(window);
        type_text(
            window,
            if rtl {
                "النتيجة السابقة"
            } else {
                "previous match"
            },
        );
        // The search for the words typed comes first, as it always did.
        key(window, Key::DownArrow);
        key(window, Key::Return);
        assert_eq!(take(&found), ["abc:true"], "previous match, rtl={rtl}");

        switcher(window, &t, &log, rtl);
        empty_bar(window, &t, &log, rtl);
    }
}
