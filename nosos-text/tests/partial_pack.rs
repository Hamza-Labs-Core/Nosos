// SPDX-License-Identifier: MPL-2.0
#![cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]

use nosos_text::{measure, Font, FontRegistry, Options, Span, Style};

fn font_bytes(file: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fonts")
            .join(file),
    )
    .unwrap()
}

#[test]
fn partial_pack_preserves_bold_weight_for_arabic_fallback() {
    let db = FontRegistry::default();
    let carlito_regular = db
        .register("Carlito", 400, false, &font_bytes("Carlito-Regular.ttf"), 0)
        .unwrap();
    let arabic_regular = db
        .register(
            "Noto Naskh Arabic",
            400,
            false,
            &font_bytes("NotoNaskhArabic.ttf"),
            0,
        )
        .unwrap();
    let arabic_bold = db
        .register(
            "Noto Naskh Arabic",
            700,
            false,
            &font_bytes("NotoNaskhArabic.ttf"),
            0,
        )
        .unwrap();
    assert_ne!(arabic_bold, arabic_regular);

    // Bold Calibri run with Arabic while Carlito Bold is still unloaded.
    let text = "A مرحبا";
    let bold_calibri = Font::resolve("Calibri", true, false);
    let span = Span {
        range: 0..text.len(),
        style: Style {
            font: bold_calibri,
            ..Style::default()
        },
    };
    let line = measure(text, &[span], Options::default()).unwrap();
    let latin_glyphs: Vec<_> = line
        .glyphs
        .iter()
        .filter(|g| text[g.byte..].starts_with('A'))
        .collect();
    let arabic_glyphs: Vec<_> = line
        .glyphs
        .iter()
        .filter(|g| !text[g.byte..].starts_with(['A', ' ']))
        .collect();
    assert!(!latin_glyphs.is_empty());
    assert!(!arabic_glyphs.is_empty());
    // Emitted glyphs hold stable registered IDs, and Arabic uses bold weight 700.
    assert!(latin_glyphs.iter().all(|g| g.font == carlito_regular));
    assert!(arabic_glyphs.iter().all(|g| g.font == arabic_bold));

    // FontRegistry::resolve on a known built-in family also preserves requested weight.
    let reg_bold = db.resolve("Carlito", 700, false);
    let reg_span = Span {
        range: 0..text.len(),
        style: Style {
            font: reg_bold,
            ..Style::default()
        },
    };
    let reg_line = measure(text, &[reg_span], Options::default()).unwrap();
    assert!(reg_line
        .glyphs
        .iter()
        .filter(|g| !text[g.byte..].starts_with(['A', ' ']))
        .all(|g| g.font == arabic_bold));

    // Registering Carlito Bold afterwards updates future layouts without mutating old glyphs.
    let carlito_bold = db
        .register("Carlito", 700, false, &font_bytes("Carlito-Bold.ttf"), 0)
        .unwrap();
    assert_ne!(carlito_bold, carlito_regular);
    assert!(latin_glyphs.iter().all(|g| g.font == carlito_regular));
    let updated = measure(
        text,
        &[Span {
            range: 0..text.len(),
            style: Style {
                font: bold_calibri,
                ..Style::default()
            },
        }],
        Options::default(),
    )
    .unwrap();
    assert!(updated
        .glyphs
        .iter()
        .filter(|g| text[g.byte..].starts_with('A'))
        .all(|g| g.font == carlito_bold));
    assert!(updated
        .glyphs
        .iter()
        .filter(|g| !text[g.byte..].starts_with(['A', ' ']))
        .all(|g| g.font == arabic_bold));
}
