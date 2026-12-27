// SPDX-License-Identifier: MPL-2.0
mod common;
use nosos_text::*;
#[test]
fn joining() {
    common::setup();
    let l = layout("سلام", &[], Options::default()).unwrap();
    assert!(l[0].glyphs.iter().all(|g| g.id != 0));
    assert!(l[0].carets.first().unwrap().byte > l[0].carets.last().unwrap().byte)
}
#[test]
fn justify() {
    common::setup();
    let s = "اللغة العربية جميلة والكتابة بها ممتعة في كل الأوقات";
    let l = layout(
        s,
        &[],
        Options {
            width: 100.,
            justify: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(l.len() > 1);
    assert!(l.iter().any(|l| l.kashidas > 0));
    assert!(l
        .iter()
        .flat_map(|l| &l.carets)
        .all(|c| s.is_char_boundary(c.byte)))
}
#[test]
fn digits() {
    common::setup();
    let a = layout(
        "123",
        &[],
        Options {
            eastern_digits: true,
            ..Default::default()
        },
    )
    .unwrap();
    let b = layout("١٢٣", &[], Options::default()).unwrap();
    assert_eq!(a[0].glyphs[0].id, b[0].glyphs[0].id);
    assert_eq!(a[0].range, 0..3)
}

/// One line in Calibri's stand-in, with a gap after each letter.
fn spaced(text: &str, gap: f32) -> Line {
    let style = Style {
        font: Font::resolve("Carlito", false, false),
        size: 24.,
        letter_spacing: gap,
        ..Default::default()
    };
    let span = Span {
        range: 0..text.len(),
        style,
    };
    layout(text, &[span], Options::default()).unwrap().remove(0)
}
#[test]
fn letters_with_a_gap_have_no_ligatures() {
    common::setup();
    let (plain, wide) = (spaced("titi", 0.), spaced("titi", 8.));
    assert_eq!(plain.glyphs.len(), 2);
    assert_eq!(wide.glyphs.len(), 4);
    let gaps = wide.width - plain.width;
    assert!((gaps - 32.).abs() < 3., "{gaps}");
    // Arabic letters stay joined.
    let shapes =
        |gap| -> Vec<u16> { spaced("سلام", gap).glyphs.iter().map(|g| g.id).collect() };
    assert_eq!(shapes(0.), shapes(-2.));
    assert_eq!(
        shapes(8.),
        spaced("\u{633}\u{640}\u{644}\u{627}\u{645}", 0.)
            .glyphs
            .iter()
            .map(|g| g.id)
            .collect::<Vec<_>>()
    );
}
#[test]
fn a_gap_comes_after_the_marks_of_a_letter() {
    common::setup();
    for gap in [8., -2.] {
        let (plain, wide) = (spaced("x\u{302}x", 0.), spaced("x\u{302}x", gap));
        let x = |line: &Line, i: usize| line.glyphs[i].x - line.glyphs[0].x;
        assert_eq!((plain.glyphs.len(), wide.glyphs.len()), (3, 3));
        assert!((x(&plain, 1) - x(&wide, 1)).abs() < 0.01, "{gap}");
        assert!((x(&wide, 2) - x(&plain, 2) - gap).abs() < 0.01, "{gap}");
    }
}

#[test]
fn shaper_caches_feature_choices_separately() {
    common::setup();
    let letters = |bits| {
        let span = Span {
            range: 0..4,
            style: Style {
                font: Font::resolve("Carlito", false, false),
                features: Features {
                    ligatures: Some(bits),
                    ..Default::default()
                },
                ..Default::default()
            },
        };
        measure("titi", &[span], Options::default())
            .unwrap()
            .glyphs
            .len()
    };
    assert_eq!([letters(15), letters(0), letters(15)], [2, 4, 2]);
}
