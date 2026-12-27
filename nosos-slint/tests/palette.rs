// SPDX-License-Identifier: MPL-2.0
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
    assert_eq!(
        &actions[176..181],
        [
            "bookmarks",
            "toc",
            "toc-update",
            "footnote",
            "footnote-edit"
        ]
    );
}
