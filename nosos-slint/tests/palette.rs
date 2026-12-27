// SPDX-License-Identifier: MPL-2.0
use nosos_slint::EditorWindow;
use slint::{ComponentHandle, Model};

#[test]
fn command_ids_match_dispatch_indices_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    ui.show().unwrap();
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        let commands = ui.get_commands();
        assert!(commands.row_count() >= 185);
        for (row, item) in commands.iter().enumerate() {
            assert_eq!(item.id, row as i32);
            assert!(!item.ar.is_empty() && !item.en.is_empty());
        }
    }
}
