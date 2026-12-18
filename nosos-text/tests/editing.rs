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
