// SPDX-License-Identifier: MPL-2.0
//! Text that is selected in a field can be read, in both themes.
use std::path::Path;

fn read(name: &str) -> String {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    std::fs::read_to_string(ui.join(name)).unwrap()
}

/// How bright a colour such as `#3d62b5` is, as WCAG 2 counts it.
fn luminance(hex: &str) -> f64 {
    let part = |i: usize| {
        let c = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
}

#[test]
fn selected_text_in_a_field_can_be_read() {
    let field = read("field.slint");
    // The colours for the dark theme and the light one.
    let colors = |property: &str| -> Vec<f64> {
        let line = field.lines().find(|l| l.contains(property)).unwrap();
        let hex = line.match_indices('#').map(|(i, _)| &line[i..i + 7]);
        hex.map(luminance).collect()
    };
    let ink = colors("selection-foreground-color:");
    let ground = colors("selection-background-color:");
    assert_eq!((ink.len(), ground.len()), (2, 2));
    for (a, b) in ink.iter().zip(&ground) {
        let contrast = (a.max(*b) + 0.05) / (a.min(*b) + 0.05);
        assert!(contrast >= 4.5, "{contrast}");
    }
}

#[test]
fn every_field_has_these_colours() {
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
