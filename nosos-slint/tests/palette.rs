// SPDX-License-Identifier: MPL-2.0
use nosos_slint::{
    nosos_core::{edit::EditSession, Block},
    EditorController, EditorWindow,
};
use slint::{ComponentHandle, Model};

#[test]
fn bilingual_commands_and_template_copy() {
    i_slint_backend_testing::init_no_event_loop();
    for rtl in [false, true] {
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(rtl);
        let editor = EditorController::new(EditSession::new_blank(rtl), None)
            .unwrap()
            .attach(&ui);
        ui.show().unwrap();
        let commands = ui.get_commands();
        assert!(commands.row_count() >= 195);
        for (id, title) in [
            (145, "Underline \u{b7} None"),
            (175, "Show hidden text"),
            (176, "Bookmarks\u{2026}"),
            (177, "Object: Square wrap"),
            (188, "Object: Send to back"),
            (190, "Text Highlight Color"),
            (191, "Clear Highlight"),
            (192, "Increase Indent"),
            (193, "Decrease Indent"),
            (194, "New from Template"),
        ] {
            assert_eq!(commands.row_data(id).unwrap().en, title);
        }
        for (i, row) in commands.iter().enumerate() {
            assert_eq!(row.id as usize, i);
            assert!(!row.ar.is_empty() && !row.en.is_empty());
        }
        let send = |name: &str, arg: &str| ui.invoke_dispatch(name.into(), arg.into());
        send("highlight-colors", "");
        assert_eq!(ui.get_dialog(), "highlight-colors");
        send("cancel", "");
        send("templates", "");
        assert_eq!(ui.get_dialog(), "templates");
        send("template", if rtl { "ar2" } else { "en2" });
        assert_eq!(ui.get_dialog(), "");
        assert!(ui.get_state().dirty && !ui.get_state().stored);
        assert!(editor
            .borrow()
            .session()
            .document()
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Table(_))));
        send("save", "");
        assert_eq!(ui.get_dialog(), "save");
        ui.hide().unwrap();
    }
}

#[test]
fn command_ids_index_their_actions_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    for arabic in [false, true] {
        ui.set_ui_rtl(arabic);
        let commands = ui.get_commands();
        for (index, command) in commands.iter().enumerate() {
            assert_eq!(command.id, index as i32, "{}", command.en);
        }
        let typing = commands.row_data(144).unwrap();
        assert_eq!(commands.row_data(145).unwrap().en, "Underline · None");
        assert_eq!(commands.row_data(175).unwrap().en, "Show hidden text");
        assert_eq!(commands.row_data(176).unwrap().en, "Bookmarks…");
        assert_eq!(commands.row_data(177).unwrap().en, "Object: Square wrap");
        assert_eq!(commands.row_data(188).unwrap().en, "Object: Send to back");
        let similar = commands.row_data(189).unwrap();
        assert_eq!(typing.en, "AutoCorrect and typing options…");
        assert_eq!(similar.en, "Select Similar Formatting");
        assert_eq!(similar.ar, "تحديد النص ذي التنسيق المماثل");
    }
}
