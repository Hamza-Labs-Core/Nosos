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
