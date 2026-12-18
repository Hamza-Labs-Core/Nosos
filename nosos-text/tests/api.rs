// SPDX-License-Identifier: MPL-2.0
mod common;
use nosos_text::*;
#[test]
fn contextual_digits() {
    common::setup();
    let text = "Room 10:30";
    let a = layout(
        text,
        &[],
        Options {
            eastern_digits: true,
            ..Default::default()
        },
    )
    .unwrap();
    let b = layout(text, &[], Options::default()).unwrap();
    assert_eq!(
        a[0].glyphs.iter().map(|g| g.id).collect::<Vec<_>>(),
        b[0].glyphs.iter().map(|g| g.id).collect::<Vec<_>>()
    );
}
#[test]
fn one_per_word() {
    common::setup();
    let s = "الشمس السلام السلام السلام السلام السلام السلام";
    for l in layout(
        s,
        &[],
        Options {
            width: 120.,
            justify: true,
            ..Default::default()
        },
    )
    .unwrap()
    {
        assert!(l.kashidas <= s[l.range.clone()].split_whitespace().count());
    }
}

#[test]
fn measure_and_metrics() {
    common::setup();
    let line = measure(
        "The quick brown fox",
        &[],
        Options {
            width: 42.,
            ellipsis: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(line.truncated && line.width <= 42.1);
    assert!(line.metrics.baseline > 0. && line.metrics.descent > 0.);
    assert!(line.glyphs.iter().all(|g| g.span.is_none()));
    let caret = line.hit(0.);
    assert_eq!(caret.affinity, Affinity::Downstream);
    assert!(line.visual_step(caret, true).unwrap().x > caret.x);
    let font = FontRegistry::default().resolve("monospace", 700, true);
    assert!(font.try_face().unwrap().is_monospaced());
    assert!(font.try_metrics(14.).unwrap().underline_thickness > 0.);
    assert!(font.metrics(14.).underline_thickness > 0.);
}
#[test]
fn persian_and_kashida_off() {
    common::setup();
    let opts = Options {
        language: Some("fa"),
        eastern_digits: true,
        kashida: false,
        justify: true,
        width: 100.,
        ..Default::default()
    };
    let lines = layout("123", &[], opts).unwrap();
    let expected = layout("۱۲۳", &[], opts).unwrap();
    assert_eq!(lines[0].glyphs[0].id, expected[0].glyphs[0].id);
    assert!(layout("سلام علیکم این یک آزمایش برای متن است", &[], opts)
        .unwrap()
        .iter()
        .all(|l| l.kashidas == 0));
}
