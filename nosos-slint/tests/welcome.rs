// SPDX-License-Identifier: MPL-2.0
//! Started with no document, the viewer shows its welcome state: the name of
//! the app and an Open action, in Arabic and English. The document the host
//! opens takes its place in the same window.
use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use nosos_core::edit::EditSession;
use nosos_slint::Session;
use slint::{ComponentHandle, LogicalSize};
use std::{cell::RefCell, ops::ControlFlow, rc::Rc};

/// The visible button with exactly this accessible name.
fn button(window: &slint::Window, label: &str) -> Option<ItemRc> {
    let inner = WindowInner::from_pub(window);
    ItemRc::new_root(inner.component()).visit_descendants(|item| {
        let named = item.accessible_role() == AccessibleRole::Button
            && item
                .accessible_string_property(AccessibleStringProperty::Label)
                .is_some_and(|s| s == label);
        if named && item.is_visible() {
            ControlFlow::Break(item.clone())
        } else {
            ControlFlow::Continue(())
        }
    })
}

fn press(window: &slint::Window, label: &str) {
    button(window, label)
        .unwrap_or_else(|| panic!("no button named {label:?}"))
        .accessible_action(&AccessibilityAction::Default);
}

#[test]
fn the_welcome_state_opens_a_document() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = nosos_slint::welcome().unwrap();
    let asked = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = asked.clone();
    ui.on_open_file(move |path| seen.borrow_mut().push(path.into()));
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(990., 780.));
    // The chrome of the suite starts in Arabic: English first here.
    ui.set_rtl(false);
    assert!(ui.get_welcome());
    assert_eq!(ui.get_pages(), 0);

    // Without a file picker there is the path to type, and its button.
    assert!(button(ui.window(), "Open a document…").is_none());
    assert!(button(ui.window(), "Open").is_some());

    // With one, the button asks the host to pick: no path.
    ui.set_can_browse(true);
    press(ui.window(), "Open a document…");
    assert_eq!(*asked.borrow(), [""]);

    // While the host reads the document picked, the actions wait.
    ui.set_opening(true);
    press(ui.window(), "Open a document…");
    assert_eq!(*asked.borrow(), [""]);
    ui.set_opening(false);

    ui.set_rtl(true);
    assert!(button(ui.window(), "Open a document…").is_none());
    assert!(button(ui.window(), "فتح").is_some());
    press(ui.window(), "فتح مستند…");
    assert_eq!(*asked.borrow(), ["", ""]);

    // The document the host hands over takes the place of the welcome.
    let session = Session::from_edit_session(&EditSession::new_blank(false)).unwrap();
    nosos_slint::show(&ui, session);
    assert!(!ui.get_welcome());
    assert!(ui.get_pages() >= 1);
    assert!(button(ui.window(), "فتح مستند…").is_none());
    assert!(button(ui.window(), "فتح").is_none());
    ui.hide().unwrap();
}
