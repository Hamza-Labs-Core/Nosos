// SPDX-License-Identifier: MPL-2.0
//! UI integration tests for the in-app update banner and bilingual "Check for updates"
//! palette command in both `EditorWindow` and `ViewerWindow`.
use i_slint_core::{accessibility::AccessibleStringProperty, items::ItemRc, window::WindowInner};
use nosos_core::edit::EditSession;
use nosos_slint::{EditorController, EditorWindow, KitText, UpdatePhase, ViewerWindow};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, LogicalPosition, LogicalSize, SharedString,
};
use std::{cell::Cell, ops::ControlFlow, rc::Rc};

fn find(window: &slint::Window, label: &str) -> Option<(f32, f32)> {
    let inner = WindowInner::from_pub(window);
    let visit = |root: ItemRc| {
        root.visit_descendants(|item| {
            let named = item
                .accessible_string_property(AccessibleStringProperty::Label)
                .is_some_and(|s| s == label);
            if named && item.is_visible() {
                let at = item.geometry().center();
                let middle = item.map_to_native_window(at);
                ControlFlow::Break((middle.x, middle.y))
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

#[test]
fn editor_palette_and_update_banner_wire_check_install_and_dismiss() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let _controller = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(1360., 840.));

    let checks = Rc::new(Cell::new(0usize));
    let installs = Rc::new(Cell::new(0usize));
    let dismisses = Rc::new(Cell::new(0usize));

    let c = checks.clone();
    ui.on_check_updates(move || c.set(c.get() + 1));
    let i = installs.clone();
    ui.on_install_update(move || i.set(i.get() + 1));
    let d = dismisses.clone();
    ui.on_dismiss_update(move || d.set(d.get() + 1));

    // Banner starts hidden (idle).
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);

    // Command palette runs "Check for updates" in both English and Arabic.
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        let t = ui.global::<KitText>();
        let before = checks.get();
        click(ui.window(), &t.get_command_field_label());
        type_text(window_ref(&ui), &t.get_check_for_updates());
        key(window_ref(&ui), Key::Return);
        assert_eq!(
            checks.get(),
            before + 1,
            "palette check-for-updates command should fire (rtl={rtl})"
        );
    }

    // Banner buttons wire to install-update and dismiss-update cleanly.
    ui.set_ui_rtl(false);
    ui.set_update_phase(UpdatePhase::Available);
    ui.set_update_version("0.2.0".into());
    ui.set_update_message("Nosos 0.2.0 is available.".into());
    let t = ui.global::<KitText>();
    click(ui.window(), &t.get_update_now());
    assert_eq!(installs.get(), 1);
    click(ui.window(), &t.get_update_dismiss());
    assert_eq!(dismisses.get(), 1);

    // Error state exposes retry button wired to check-updates.
    ui.set_update_phase(UpdatePhase::Failed);
    ui.set_update_message("Update failed. Could not reach the update server.".into());
    let before = checks.get();
    click(ui.window(), &t.get_update_retry());
    assert_eq!(checks.get(), before + 1);
}

#[test]
fn viewer_palette_exposes_bilingual_check_for_updates() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = ViewerWindow::new().unwrap();
    nosos_slint::attach_chrome(&ui);
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(990., 780.));

    let checks = Rc::new(Cell::new(0usize));
    let c = checks.clone();
    ui.on_check_updates(move || c.set(c.get() + 1));

    for rtl in [false, true] {
        ui.set_rtl(rtl);
        let t = ui.global::<KitText>();
        let before = checks.get();
        click(ui.window(), &t.get_command_field_label());
        type_text(ui.window(), &t.get_check_for_updates());
        // Row 0 in ViewerWindow is "Find in document: <query>", so step down to "Check for updates".
        key(ui.window(), Key::DownArrow);
        key(ui.window(), Key::Return);
        assert_eq!(
            checks.get(),
            before + 1,
            "viewer palette check-for-updates command should fire (rtl={rtl})"
        );
    }
}

fn window_ref(ui: &EditorWindow) -> &slint::Window {
    ui.window()
}
