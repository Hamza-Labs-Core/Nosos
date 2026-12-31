// SPDX-License-Identifier: MPL-2.0
use nosos_core::edit::EditSession;
use nosos_slint::{EditorController, EditorWindow};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model,
};

fn key(ui: &EditorWindow, key: impl Into<slint::SharedString>) {
    let text: slint::SharedString = key.into();
    for event in [
        WindowEvent::KeyPressed { text: text.clone() },
        WindowEvent::KeyReleased { text },
    ] {
        ui.window().dispatch_event(event)
    }
}

#[test]
fn review_by_keyboard_in_both_directions() {
    i_slint_backend_testing::init_no_event_loop();
    for ar in [false, true] {
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(ar);
        let edit = EditorController::new(EditSession::new_blank(ar), None)
            .unwrap()
            .with_spelling(false)
            .attach(&ui);
        ui.show().unwrap();
        ui.invoke_focus_editor();
        let send = |cmd: &str, arg: &str| ui.invoke_dispatch(cmd.into(), arg.into());
        send(
            "text",
            if ar {
                "سريع سريع"
            } else {
                "quick quick"
            },
        );
        send("all", "");
        send("text-language", "");
        let mut form = ui.get_languages();
        form.latin = "en-GB".into();
        form.complex = "ar-EG".into();
        form.east = "ja-JP".into();
        ui.set_languages(form);
        send("language-save", "");
        send("text-language", "");
        assert_eq!(ui.get_languages().complex, "ar-EG");
        key(&ui, Key::Escape);
        assert_eq!(ui.get_dialog(), "");
        send("word-count", "");
        assert_eq!(ui.get_totals().words, 2);
        assert_eq!(ui.get_selected_counts().words, 2);
        key(&ui, Key::Escape);
        send("grammar", "");
        assert_eq!(ui.get_dialog(), "grammar");
        key(&ui, Key::Return);
        assert_eq!(
            edit.borrow().session().full_text(),
            if ar { "سريع" } else { "quick" }
        );
        send("thesaurus", "");
        let choices = ui.get_suggestions();
        assert!(choices.row_count() >= 2);
        key(&ui, Key::Return);
        assert_eq!(
            edit.borrow().session().full_text(),
            choices.row_data(0).unwrap().as_str()
        );
        send("properties", "");
        key(&ui, "Report تقرير");
        key(&ui, Key::Tab);
        key(&ui, "مؤلف A");
        let mut data = ui.get_metadata();
        assert_eq!(data.title, "Report تقرير");
        assert_eq!(data.author, "مؤلف A");
        data.custom = "مرجع=ID 3".into();
        ui.set_metadata(data);
        send("properties-save", "");
        send("properties", "");
        assert_eq!(ui.get_metadata().author, "مؤلف A");
        send("remove-personal", "");
        assert!(edit
            .borrow()
            .session()
            .document()
            .properties
            .author
            .is_empty());
        assert_eq!(
            edit.borrow().session().document().properties.title,
            "Report تقرير"
        );
        assert!(edit
            .borrow()
            .session()
            .document()
            .properties
            .custom
            .is_empty());
        send("undo", "");
        assert_eq!(
            edit.borrow().session().document().properties.author,
            "مؤلف A"
        );
        ui.hide().unwrap();
    }
}

#[test]
fn a_suggestion_or_its_rule_can_be_ignored() {
    i_slint_backend_testing::init_no_event_loop();
    for (ar, text, rule, all) in [
        (
            false,
            "He have it. She have it. We saw the the end.",
            "Subject and verb agreement",
            ["have", "have", " the"],
        ),
        (
            true,
            "ذهب الى البيت. رجع الى البيت. رأى الباب الباب.",
            "كتابة الهمزة",
            ["الى", "الى", " الباب"],
        ),
    ] {
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(ar);
        let edit = EditorController::new(EditSession::new_blank(ar), None)
            .unwrap()
            .with_spelling(false)
            .attach(&ui);
        ui.show().unwrap();
        ui.set_ui_rtl(ar);
        ui.invoke_focus_editor();
        let send = |cmd: &str| ui.invoke_dispatch(cmd.into(), "".into());
        ui.invoke_dispatch("text".into(), text.into());
        send("grammar");
        assert_eq!(ui.get_dialog(), "grammar");
        assert_eq!(ui.get_review_word(), all[0]);
        assert_eq!(ui.get_review_rule(), rule);
        // The same words under the same rule are not shown again.
        send("suggestion-ignore");
        assert_eq!(ui.get_review_word(), all[2]);
        send("suggestion-ignore-rule");
        assert_eq!(ui.get_dialog(), "");
        assert!(!ui.get_notice().is_empty());
        // Nothing was changed.
        assert_eq!(edit.borrow().session().full_text(), text);
        send("grammar");
        assert_eq!(ui.get_dialog(), "");
        ui.hide().unwrap();
    }
}
