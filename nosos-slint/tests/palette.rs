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
    }
}

#[test]
fn palette_ids_index_the_actions_in_order() {
    let source = include_str!("../ui/editor.slint");
    let list = |name: &str| {
        source
            .split_once(name)
            .unwrap()
            .1
            .split_once("];")
            .unwrap()
            .0
    };
    let ids: Vec<_> = list("commands: [")
        .lines()
        .filter_map(|l| l.trim().strip_prefix("{ id: "))
        .map(|l| l.split_once(',').unwrap().0.parse::<usize>().unwrap())
        .collect();
    let actions: Vec<_> = list("actions: [")
        .lines()
        .filter_map(|l| l.trim().strip_prefix("{ id: \""))
        .map(|l| l.split_once('"').unwrap().0)
        .collect();
    assert_eq!(ids, (0..actions.len()).collect::<Vec<_>>());
    assert_eq!(actions[176], "bookmarks");
    assert_eq!(&actions[177..189], ["picture-float"; 12]);
    assert_eq!(actions[189], "select-similar");
    // The ribbon must dispatch the same actions as the palette.
    let references: Vec<_> = source
        .split_once("references-menu := PopupWindow")
        .unwrap()
        .1
        .split_once("for index[i] in [")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0
        .split(',')
        .map(|id| actions[id.trim().parse::<usize>().unwrap()])
        .collect();
    assert_eq!(
        references,
        ["toc", "toc-update", "footnote", "footnote-edit"]
    );
}
