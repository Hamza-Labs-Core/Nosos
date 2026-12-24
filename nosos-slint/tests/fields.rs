// SPDX-License-Identifier: MPL-2.0
//! Every field is the kit's: its selection can be read in both themes, and its
//! arrows, Home and End go the right way in Arabic.
use std::path::Path;

fn read(name: &str) -> String {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    std::fs::read_to_string(ui.join(name)).unwrap()
}

#[test]
fn every_field_is_the_kits() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    for file in std::fs::read_dir(ui).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        if !name.ends_with(".slint") {
            continue;
        }
        for line in read(&name).lines() {
            // The one that takes the keys of the page shows no text.
            let plain = line.contains(":= TextInput {") && !line.contains("keys := ");
            assert!(!plain, "{name}: {line}");
        }
    }
}
