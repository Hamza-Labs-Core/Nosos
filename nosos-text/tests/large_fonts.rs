// SPDX-License-Identifier: MPL-2.0
//! Fonts that are too large to be used. The fonts are set once in a run, so all
//! of this is one test, with small limits and renamed copies of the bundled
//! fonts.
#![cfg(all(feature = "bundled-fonts", not(target_arch = "wasm32")))]
use nosos_text::{font_names, use_fonts_within, Font};

/// The font file with another family name of the same length.
fn renamed(file: &str, from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let mut data = std::fs::read(path.join(file)).unwrap();
    let wide = |s: &str| s.bytes().flat_map(|b| [0, b]).collect::<Vec<_>>();
    for (from, to) in [
        (from.as_bytes().to_vec(), to.as_bytes().to_vec()),
        (wide(from), wide(to)),
    ] {
        for at in 0..data.len() - from.len() {
            if data[at..].starts_with(&from) {
                data[at..at + from.len()].copy_from_slice(&to)
            }
        }
    }
    data
}

#[test]
fn a_font_that_is_too_large_is_told_from_one_that_is_not_here() {
    let mono = renamed(
        "LiberationMono-Regular.ttf",
        "Liberation Mono",
        "Liberation Nono",
    );
    let serif = renamed(
        "LiberationSerif-Regular.ttf",
        "Liberation Serif",
        "Liberation Verif",
    );
    let naskh = renamed(
        "NotoNaskhArabic.ttf",
        "Noto Naskh Arabic",
        "Nota Naskh Arabic",
    );
    let huge = renamed("Carlito-Regular.ttf", "Carlito", "Marlito");
    // The largest file is over the limit of one. Of the others two fit.
    let file = serif.len();
    let all = mono.len() + serif.len();
    assert!(huge.len() > file && naskh.len() < file);
    assert!(use_fonts_within(vec![mono, serif, naskh, huge], file, all));

    // Over the limit of one file: it is known by name only.
    assert!(font_names().iter().all(|font| font.name != "Marlito"));
    assert!(Font::too_large("Marlito") && Font::too_large(" marlito "));
    let plain = Font::resolve("Nowhere", false, false);
    assert_eq!(Font::resolve("Marlito", false, false), plain);
    assert_eq!(Font::stand_in("Marlito", false), Some("Carlito"));
    assert_eq!(Font::stand_in("Marlito", true), Some("Noto Naskh Arabic"));

    // Nothing is said of a font before there is no room for it.
    let [first, second, third] = ["Liberation Nono", "Liberation Verif", "Nota Naskh Arabic"];
    for name in [first, second] {
        assert_ne!(Font::resolve(name, false, false), plain, "{name}");
        assert!(!Font::too_large(name), "{name}");
        assert_eq!(Font::stand_in(name, false), None, "{name}");
    }
    assert!(!Font::too_large(third));
    assert_eq!(Font::stand_in(third, true), None);
    Font::resolve(third, false, false);
    assert!(Font::too_large(third) && Font::too_large("nota naskh arabic"));
    assert_eq!(Font::stand_in(third, true), Some("Noto Naskh Arabic"));
    // The ones in use stay in use.
    assert_ne!(Font::resolve(first, false, false), plain);
    assert!(!Font::too_large(first));

    // One that is not here is not too large, nor is a bundled one.
    for name in ["Nowhere", "Carlito", "Wingdings", ""] {
        assert!(!Font::too_large(name), "{name}");
    }
}
