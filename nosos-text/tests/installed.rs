// SPDX-License-Identifier: MPL-2.0
//! Text in the fonts of the computer. The fonts are set once in a run, so all
//! of this is one test: renamed copies of the bundled fonts stand for the ones
//! a computer has.
#![cfg(all(feature = "bundled-fonts", not(target_arch = "wasm32")))]
use nosos_text::{
    font_names, measure, show_words, use_fonts, Font, FontName, Options, Span, Style,
};

/// The font file with another family name of the same length.
fn renamed(file: &str, from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let mut data = std::fs::read(path.join(file)).unwrap();
    let wide = |s: &str| s.bytes().flat_map(|b| [0, b]).collect::<Vec<_>>();
    let mut changed = 0;
    for (from, to) in [
        (from.as_bytes().to_vec(), to.as_bytes().to_vec()),
        (wide(from), wide(to)),
    ] {
        let mut at = 0;
        while at + from.len() <= data.len() {
            if data[at..].starts_with(&from) {
                data[at..at + from.len()].copy_from_slice(&to);
                changed += 1
            }
            at += 1
        }
    }
    assert!(changed > 0);
    data
}
fn width(text: &str, font: Font) -> f32 {
    let style = Style {
        font,
        ..Style::default()
    };
    let span = Span {
        range: 0..text.len(),
        style,
    };
    measure(text, &[span], Options::default()).unwrap().width
}

#[test]
fn text_is_drawn_in_the_fonts_of_the_computer() {
    let before = Font::resolve("Marlito", false, false);
    assert!(use_fonts(vec![
        renamed("Carlito-Regular.ttf", "Carlito", "Marlito"),
        renamed("Carlito-Bold.ttf", "Carlito", "Marlito"),
        renamed(
            "LiberationMono-Regular.ttf",
            "Liberation Mono",
            "Liberation Nono"
        ),
        renamed(
            "NotoNaskhArabic.ttf",
            "Noto Naskh Arabic",
            "Nota Naskh Arabic"
        ),
        // One with a bundled name does not take its place.
        renamed(
            "LiberationMono-Bold.ttf",
            "Liberation Mono",
            "Liberation Sans"
        ),
        b"no font at all".to_vec(),
    ]));
    assert!(!use_fonts(vec![]), "the fonts are set once");

    let names = font_names();
    let has = |name: &str, arabic| {
        let name = name.to_owned();
        names.iter().filter(|f| f.name == name).count() == 1
            && names.contains(&FontName { name, arabic })
    };
    assert!(has("Marlito", false) && has("Carlito", false), "{names:?}");
    assert!(has("Liberation Nono", false), "{names:?}");
    assert!(has("Liberation Sans", false), "{names:?}");
    assert!(has("Nota Naskh Arabic", true), "{names:?}");
    let sorted = names.windows(2).all(|two| two[0].name < two[1].name);
    assert!(sorted, "{names:?}");

    // The font of that name is used, however the name is written.
    let regular = Font::resolve("Marlito", false, false);
    assert_ne!(regular, before);
    assert_ne!(regular, Font::resolve("Carlito", false, false));
    assert_eq!(regular, Font::resolve("marlito", false, false));
    assert_eq!(regular, Font::resolve("Marlito", false, false));
    let plain = width("Words in it", Font::resolve("Carlito", false, false));
    assert_eq!(width("Words in it", regular), plain);
    assert_eq!(
        Font::resolve("Liberation Sans", true, false),
        Font::resolve("Arial", true, false)
    );

    // Bold is a face of its own, or the weight of one file, or drawn heavier.
    let bold = Font::resolve("Marlito", true, false);
    assert_ne!(bold, regular);
    assert!(!bold.heavy() && !regular.heavy());
    assert_ne!(width("Words in it", bold), plain);
    let mono = Font::resolve("Liberation Nono", true, false);
    assert!(mono.heavy());
    assert!(!Font::resolve("Liberation Nono", false, false).heavy());
    let naskh = Font::resolve("Nota Naskh Arabic", true, false);
    assert!(!naskh.heavy());
    assert_ne!(naskh, Font::resolve("Nota Naskh Arabic", false, false));
    // Letters a font lacks come from another one, as they always did.
    assert!(width("مرحبا", regular) > 0.);

    // What is not here is shown in a bundled font.
    assert_eq!(Font::stand_in("Marlito", false), None);
    assert_eq!(Font::stand_in("Carlito", false), None);
    assert_eq!(Font::stand_in("Wingdings", false), None);
    assert_eq!(Font::stand_in("Calibri", false), Some("Carlito"));
    assert_eq!(Font::stand_in("Arial", false), Some("Liberation Sans"));
    assert_eq!(Font::stand_in("Amiri", false), Some("Carlito"));
    for name in ["Amiri", "Calibri", "Arial"] {
        assert_eq!(Font::stand_in(name, true), Some("Noto Naskh Arabic"));
    }
    assert_eq!(Font::stand_in("Nota Naskh Arabic", true), None);

    // The names of a list are drawn in their fonts.
    for name in ["Marlito", "Carlito"] {
        let mut glyphs = 0;
        let wide = show_words(name, name, |_, _, _, _| glyphs += 1);
        assert!(wide.is_some_and(|w| w > 1.) && glyphs >= 6, "{name}");
    }
    assert!(show_words("Nota Naskh Arabic", "أبجد", |_, _, _, _| {}).is_some());
    for (name, words) in [("Marlito", "أبجد"), ("Nowhere", "a"), ("Wingdings", "a")] {
        assert_eq!(show_words(name, words, |_, _, _, _| {}), None, "{name}");
    }
}
