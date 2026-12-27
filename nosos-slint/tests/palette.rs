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
    ui.show().unwrap();
    for arabic in [false, true] {
        ui.set_ui_rtl(arabic);
        let commands = ui.get_commands();
        assert!(commands.row_count() >= 207);
        for (index, command) in commands.iter().enumerate() {
            assert!(!command.ar.is_empty() && !command.en.is_empty());
            assert_eq!(command.id, index as i32, "{}", command.en);
        }
        for (index, en, ar) in [
            (190, "Table: Header row", "الجدول: صف العنوان"),
            (191, "Table: Total row", "الجدول: صف المجموع"),
            (192, "Table: Banded rows", "الجدول: صفوف متناوبة"),
            (193, "Table: First column", "الجدول: العمود الأول"),
            (194, "Table: Last column", "الجدول: العمود الأخير"),
            (195, "Table: Banded columns", "الجدول: أعمدة متناوبة"),
            (196, "Table: Fixed layout", "الجدول: تخطيط ثابت"),
            (197, "Table: AutoFit", "الجدول: احتواء تلقائي"),
            (198, "Show or hide rulers", "إظهار المساطر أو إخفاؤها"),
            (
                199,
                "Tabs, indents and margins…",
                "علامات الجدولة والمسافات البادئة والهوامش…",
            ),
            (
                200,
                "Insert the number of pages in this section",
                "إدراج عدد صفحات المقطع",
            ),
            (
                201,
                "Section break and page numbering…",
                "فاصل مقطعي وترقيم الصفحات…",
            ),
            (202, "Text Highlight Color", "لون تمييز النص"),
            (203, "Clear Highlight", "مسح تمييز النص"),
            (204, "Increase Indent", "زيادة المسافة البادئة"),
            (205, "Decrease Indent", "إنقاص المسافة البادئة"),
            (206, "New from Template", "جديد من قالب"),
        ] {
            let item = commands.row_data(index).unwrap();
            assert_eq!(item.en, en);
            assert_eq!(item.ar, ar);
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
