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
        for (id, en, ar) in [
            (190, "Add Comment", "إضافة تعليق"),
            (191, "Comments", "التعليقات"),
            (192, "Track Changes", "تعقّب التغييرات"),
            (193, "Accept Change", "قبول التغيير"),
            (194, "Reject Change", "رفض التغيير"),
            (195, "Accept All Changes", "قبول كل التغييرات"),
            (196, "Reject All Changes", "رفض كل التغييرات"),
        ] {
            let item = commands.row_data(id).unwrap();
            assert_eq!(item.en, en);
            assert_eq!(item.ar, ar);
        }
        let similar = commands.row_data(189).unwrap();
        assert_eq!(typing.en, "AutoCorrect and typing options…");
        assert_eq!(similar.en, "Select Similar Formatting");
        assert_eq!(similar.ar, "تحديد النص ذي التنسيق المماثل");
    }
}

#[test]
fn editor_actions_match_their_palette_rows() {
    let source = include_str!("../ui/editor.slint");
    let rows = source
        .split_once("commands: [")
        .unwrap()
        .1
        .split_once("];")
        .unwrap()
        .0;
    let actions = source
        .split_once(" actions: [")
        .unwrap()
        .1
        .split_once("];")
        .unwrap()
        .0;
    let ids: Vec<usize> = rows
        .lines()
        .filter_map(|s| s.trim().strip_prefix("{ id: "))
        .map(|s| s.split_once(',').unwrap().0.parse().unwrap())
        .collect();
    assert_eq!(ids, (0..ids.len()).collect::<Vec<_>>());
    let commands: Vec<_> = actions
        .lines()
        .filter_map(|line| line.trim().strip_prefix(r#"{ id: ""#))
        .map(|line| line.split_once('"').unwrap().0)
        .collect();
    assert_eq!(ids.len(), commands.len());
    assert_eq!(
        &commands[173..177],
        &["change-case", "hidden", "show-hidden", "bookmarks",]
    );
    assert_eq!(&commands[177..189], &["picture-float"; 12]);
    assert_eq!(
        &commands[189..197],
        &[
            "select-similar",
            "new-comment",
            "comments",
            "track-changes",
            "accept-change",
            "reject-change",
            "accept-all",
            "reject-all",
        ]
    );
    assert!(rows.contains("Ctrl+Alt+M") && rows.contains("Ctrl+Shift+E"));
}
