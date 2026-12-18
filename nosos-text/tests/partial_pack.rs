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
        .filter(|g| text[g.byte..].starts_with('A'))
        .all(|g| g.font == carlito_regular));
    assert!(reg_line
        .glyphs
        .iter()
        .filter(|g| !text[g.byte..].starts_with(['A', ' ']))
        .all(|g| g.font == arabic_bold));

    // Registered Liberation Mono Bold (with no regular/bold-italic) must be retained, not fall back to Carlito.
    let mono_bold = db
        .register(
            "Liberation Mono",
            700,
            false,
            &font_bytes("LiberationMono-Bold.ttf"),
            0,
        )
        .unwrap();
    let mono_resolved = db.resolve("Liberation Mono", 700, true);
    assert_eq!(mono_resolved, mono_bold);
    assert!(mono_resolved.try_face().unwrap().is_monospaced());
    let mono_line = measure(
        text,
        &[Span {
            range: 0..text.len(),
            style: Style {
                font: mono_resolved,
                ..Style::default()
            },
        }],
        Options::default(),
    )
    .unwrap();
    assert!(mono_line
        .glyphs
        .iter()
        .filter(|g| text[g.byte..].starts_with('A'))
        .all(|g| g.font == mono_bold));
    assert!(mono_line
        .glyphs
        .iter()
        .filter(|g| !text[g.byte..].starts_with(['A', ' ']))
        .all(|g| g.font == arabic_bold));

    // Custom family with only regular registered still preserves requested bold weight for Arabic fallback,
    // while emitting the stable registered face ID for Latin glyphs.
    let custom_regular = db
        .register(
            "Custom Latin",
            400,
            false,
            &font_bytes("Carlito-Regular.ttf"),
            0,
        )
        .unwrap();
    let custom_bold = db.resolve("Custom Latin", 700, false);
    assert!(std::ptr::eq(
        custom_bold.try_face().unwrap(),
        custom_regular.try_face().unwrap(),
    ));
    let custom_line = measure(
        text,
        &[Span {
            range: 0..text.len(),
            style: Style {
                font: custom_bold,
                ..Style::default()
            },
        }],
        Options::default(),
    )
    .unwrap();
    assert!(custom_line
        .glyphs
        .iter()
        .filter(|g| text[g.byte..].starts_with('A'))
        .all(|g| g.font == custom_regular));
    assert!(custom_line
        .glyphs
        .iter()
        .filter(|g| !text[g.byte..].starts_with(['A', ' ']))
        .all(|g| g.font == arabic_bold));

    // Symbol and emoji families (single-weight built-ins) also preserve requested bold fallback weight.
    let emoji_regular = db
        .register("Noto Emoji", 400, false, &font_bytes("NotoEmoji.ttf"), 0)
        .unwrap();
    for emoji_bold in [
        db.resolve("Noto Emoji", 700, false),
        Font::resolve("Noto Emoji", true, false),
    ] {
        assert!(std::ptr::eq(
            emoji_bold.try_face().unwrap(),
            emoji_regular.try_face().unwrap(),
        ));
        let arabic_only = "مرحبا";
        let emoji_line = measure(
            arabic_only,
            &[Span {
                range: 0..arabic_only.len(),
                style: Style {
                    font: emoji_bold,
                    ..Style::default()
                },
            }],
            Options::default(),
        )
        .unwrap();
        assert!(!emoji_line.glyphs.is_empty());
        assert!(emoji_line.glyphs.iter().all(|g| g.font == arabic_bold));
    }

    // Registering Carlito Bold afterwards updates future layouts without mutating old glyphs.
    let carlito_bold = db
        .register("Carlito", 700, false, &font_bytes("Carlito-Bold.ttf"), 0)
        .unwrap();
    assert_ne!(carlito_bold, carlito_regular);
    assert!(latin_glyphs.iter().all(|g| g.font == carlito_regular));
    for bold_font in [bold_calibri, reg_bold] {
        let updated = measure(
            text,
            &[Span {
                range: 0..text.len(),
                style: Style {
                    font: bold_font,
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
}
