// SPDX-License-Identifier: MPL-2.0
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
    assert_eq!(ids.len(), actions.matches("{ id: ").count());
    assert!(rows.contains("Ctrl+Alt+M") && rows.contains("Ctrl+Shift+E"));
}
