// SPDX-License-Identifier: MPL-2.0
use nosos_slint::EditorWindow;
use slint::Model;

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
        let count = commands.row_data(190).unwrap();
        assert_eq!(count.en, "Insert the number of pages in this section");
        assert_eq!(count.ar, "إدراج عدد صفحات المقطع");
        let setup = commands.row_data(191).unwrap();
        assert_eq!(setup.en, "Section break and page numbering…");
        assert_eq!(setup.ar, "فاصل مقطعي وترقيم الصفحات…");
    }
}
