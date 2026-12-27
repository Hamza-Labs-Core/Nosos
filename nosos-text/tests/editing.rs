// SPDX-License-Identifier: MPL-2.0
mod common;
use nosos_text::*;

#[test]
fn logical_selection_survives_visual_reordering() {
    common::setup();
    let text = "April أبريل 2026";
    let line = &layout(text, &[], Options::default()).unwrap()[0];
    let start = text.find('أ').unwrap();
    let end = text.find(" 2").unwrap();
    let stops: Vec<_> = line.carets.iter().filter(|c| c.byte == start).collect();
    assert_eq!(stops.len(), 2);
    assert_ne!(stops[0].x, stops[1].x);
    assert!(!line.selection(start..end).is_empty());
    assert!(line.selection(start..start).is_empty());
    for c in &line.carets {
        assert!(text.is_char_boundary(line.hit(c.x).byte))
    }
}

#[test]
fn combining_marks_have_no_interior_caret() {
    common::setup();
    let text = "مُهَنْدِس";
    let lines = layout(text, &[], Options::default()).unwrap();
    assert!(!lines[0].carets.iter().any(|c| c.byte == 'م'.len_utf8()));
}

#[test]
fn bad_spans_and_long_paragraphs_fail() {
    common::setup();
    let span = Span {
        range: 0..1,
        style: Style::default(),
    };
    assert!(layout("ع", &[span], Options::default()).is_err());
    assert!(layout(&"x".repeat(32769), &[], Options::default()).is_err());
    assert!(layout(
        "X",
        &[],
        Options {
            width: f32::NAN,
            ..Default::default()
        }
    )
    .is_err());
}

#[test]
fn dictionary_breaks_keep_source_ranges() {
    common::setup();
    let text = "representation";
    let lines = layout(
        text,
        &[],
        Options {
            width: 43.,
            hyphenate: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(lines.len() > 1);
    let dash = layout("-", &[], Options::default()).unwrap()[0].glyphs[0].id;
    assert_eq!(lines[0].glyphs.last().unwrap().id, dash);
    assert_eq!(
        lines
            .iter()
            .map(|l| &text[l.range.clone()])
            .collect::<String>(),
        text
    );
}

#[test]
fn horizontal_scaling_keeps_joined_clusters_and_vertical_metrics() {
    common::setup();
    for text in ["office", "السَّلَام"] {
        let shape = |scale| {
            measure(
                text,
                &[Span {
                    range: 0..text.len(),
                    style: Style {
                        text_scale: Some(scale),
                        ..Default::default()
                    },
                }],
                Options::default(),
            )
            .unwrap()
        };
        let normal = shape(100);
        for scale in [50, 125, 600] {
            let scaled = shape(scale);
            let factor = f32::from(scale) / 100.;
            assert_eq!(normal.metrics, scaled.metrics);
            assert!((scaled.width - factor * normal.width).abs() < 0.01);
            assert_eq!(normal.glyphs.len(), scaled.glyphs.len());
            for (a, b) in normal.glyphs.iter().zip(&scaled.glyphs) {
                assert_eq!((a.id, a.byte, a.y), (b.id, b.byte, b.y));
                assert!((a.x * factor - b.x).abs() < 0.01);
            }
        }
    }
}

#[test]
fn cjk_boundaries_and_manual_breaks_use_the_same_width_as_shaping() {
    common::setup();
    let width = |text, de, dn| {
        measure(
            text,
            &[],
            Options {
                auto_space_de: de,
                auto_space_dn: dn,
                ..Default::default()
            },
        )
        .unwrap()
        .width
    };
    for (sample, letters) in [("漢A字", true), ("漢3字", false)] {
        let plain = width(sample, false, false);
        assert!(width(sample, letters, !letters) > plain);
        assert_eq!(width(sample, !letters, letters), plain);
        let lines = layout(
            sample,
            &[],
            Options {
                width: plain + 0.1,
                auto_space_de: true,
                auto_space_dn: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(lines.len() > 1);
    }
    let manual = |expand| {
        layout(
            "one two\nthree",
            &[],
            Options {
                width: 180.,
                justify: true,
                expand_shift_return: expand,
                ..Default::default()
            },
        )
        .unwrap()[0]
            .width
    };
    assert!(manual(true) > manual(false) + 50.);
}

#[test]
fn arabic_soft_hyphens_never_draw_and_automatic_breaks_respect_limits() {
    common::setup();
    let dash = measure("-", &[], Options::default()).unwrap().glyphs[0].id;
    let has_dash = |l: &Line| l.glyphs.iter().any(|g| g.id == dash);
    for width in 16..85 {
        let lines = layout(
            "كتا\u{ad}بةالعربية",
            &[],
            Options {
                width: width as f32,
                hyphenate: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!lines.iter().any(has_dash));
    }
    let limited = layout(
        "representation representation representation",
        &[],
        Options {
            width: 43.,
            hyphenate: true,
            consecutive_hyphen_limit: 1,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(has_dash(&limited[0]));
    assert!(limited
        .windows(2)
        .all(|pair| !has_dash(&pair[0]) || !has_dash(&pair[1])));
    let text = "a representation";
    let first = |zone| {
        layout(
            text,
            &[],
            Options {
                width: 58.,
                hyphenate: true,
                hyphenation_zone: zone,
                ..Default::default()
            },
        )
        .unwrap()
        .remove(0)
    };
    assert!(has_dash(&first(0.)));
    assert!(!has_dash(&first(60.)));
}

#[test]
fn soft_hyphen_is_hidden_until_a_break_and_matches_a_literal_dash() {
    common::setup();
    // Carlito has the visible dash but no glyph for the soft hyphen itself.
    let word = "re\u{ad}presentation";
    let wide = measure(word, &[], Options::default()).unwrap();
    assert!(wide.glyphs.iter().all(|g| g.byte != 2 || g.advance == 0.));
    let lines = layout(
        word,
        &[],
        Options {
            width: 43.,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(&word[lines[0].range.clone()], "re\u{ad}");
    assert_eq!(lines[1].range.start, lines[0].range.end);
    let dash = lines[0].glyphs.last().unwrap();
    let visible = measure("re-", &[], Options::default()).unwrap();
    let expected = visible.glyphs.last().unwrap();
    assert_eq!(
        (dash.font, dash.id, dash.byte),
        (expected.font, expected.id, 2)
    );
    assert!(dash.advance > 0.);
    assert!((lines[0].width - visible.width).abs() < 0.01);
}

#[test]
fn language_dictionaries_and_optional_breaks_are_independent() {
    common::setup();
    let dash = measure("-", &[], Options::default()).unwrap().glyphs[0].id;
    for (word, language, automatic) in [
        ("Silbentrennung", "de-DE", true),
        ("représentation", "fr-FR", true),
        ("re\u{ad}presentation", "en-GB", false),
    ] {
        let shown = layout(
            word,
            &[],
            Options {
                width: 43.,
                language: Some(language),
                hyphenate: automatic,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            shown
                .iter()
                .any(|l| l.glyphs.last().is_some_and(|g| g.id == dash)),
            "{word}"
        );
        let source = shown
            .iter()
            .map(|l| &word[l.range.clone()])
            .collect::<String>();
        assert_eq!(source, word);
    }
}
