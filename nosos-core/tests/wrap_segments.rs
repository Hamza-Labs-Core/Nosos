// SPDX-License-Identifier: MPL-2.0
//! Text goes into the hollows of an outline that it goes "through", and only
//! follows the left and right sides of one that it is "tight" around.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::EditSession, layout, AnchorRef, Block, Document, Float, Format, Item, Page, Paragraph,
    Picture, Rect, Run, WrapMode, WrapSide,
};
use std::sync::Arc;

const HEIGHT: f32 = 140.;
/// Where the bottom of the "U" begins.
const BASE: f32 = 0.6;

/// A "U" whose sides are as wide as this part of it.
fn letter(side: f32) -> Vec<[f32; 2]> {
    vec![
        [0., 0.],
        [side, 0.],
        [side, BASE],
        [1. - side, BASE],
        [1. - side, 0.],
        [1., 0.],
        [1., 1.],
        [0., 1.],
        [0., 0.],
    ]
}

fn document(wrap: WrapMode, text: WrapSide, rtl: bool, x: f32, width: f32, side: f32) -> Document {
    let run = |text: String, picture| Run {
        text,
        format: Format::default(),
        picture,
    };
    let picture = Picture {
        anchor: Some([x, 0.]),
        width,
        height: HEIGHT,
        floating: Some(Arc::new(Float {
            wrap,
            text,
            horizontal: AnchorRef::Paragraph,
            vertical: AnchorRef::Paragraph,
            polygon: letter(side).into(),
            ..Default::default()
        })),
        ..Default::default()
    };
    let words = if rtl { "كلمة " } else { "word " };
    let mut doc = EditSession::new_blank(rtl).document().clone();
    doc.section.width = 612.;
    doc.section.margins = [72.; 4];
    doc.blocks = vec![Block::Paragraph(Box::new(Paragraph {
        format: Format {
            bidi: Some(rtl),
            ..Default::default()
        },
        runs: vec![
            run("\u{fffc}".into(), Some(picture)),
            run(words.repeat(260), None),
        ],
    }))];
    doc
}

/// The widest picture of the page.
fn shape(page: &Page) -> Rect {
    let all = page.items.iter().filter_map(|i| match i {
        Item::Image(r, _) => Some(*r),
        _ => None,
    });
    let widest = all.max_by(|a, b| a.w.total_cmp(&b.w));
    widest.expect("the picture")
}
fn first(doc: &mut Document) -> &mut Paragraph {
    let Some(Block::Paragraph(p)) = doc.blocks.first_mut() else {
        panic!("a paragraph")
    };
    p
}

/// The lines beside the picture, together where they stand side by side.
fn beside(page: &Page) -> Vec<Vec<Rect>> {
    let shape = shape(page);
    let mut out: Vec<Vec<Rect>> = vec![];
    for line in &page.lines {
        let b = line.bounds;
        if b.y >= shape.y + shape.h - 0.1 {
            continue;
        }
        match out.last_mut() {
            Some(row) if (row[0].y - b.y).abs() < 0.1 => row.push(b),
            _ => out.push(vec![b]),
        }
    }
    out
}

#[test]
fn text_through_a_hollow_shape_has_three_parts_and_then_two() {
    for rtl in [false, true] {
        // 84 points at each side, and 200 in the middle.
        let doc = document(WrapMode::Through, WrapSide::Both, rtl, 84., 300., 1. / 6.);
        let pages = layout(&doc).unwrap();
        let shape = shape(&pages[0]);
        let base = shape.y + HEIGHT * BASE;
        let rows = beside(&pages[0]);
        let (mut open, mut solid) = (0, 0);
        for row in &rows {
            let bottom = row.iter().map(|b| b.y + b.h).fold(0., f32::max);
            // A line may be a little higher than its letters.
            if bottom < base - 8. {
                assert_eq!(row.len(), 3, "rtl {rtl}: {row:?}");
            } else if row[0].y > base {
                assert_eq!(row.len(), 2, "rtl {rtl}: {row:?}");
            }
            open += usize::from(row.len() == 3);
            solid += usize::from(row.len() == 2);
            // They are read from the side the text begins at.
            assert!(
                row.windows(2).all(|w| (w[0].x > w[1].x) == rtl),
                "rtl {rtl}: {row:?}"
            );
            let walls = [
                [shape.x, shape.x + 50.],
                [shape.x + shape.w - 50., shape.x + shape.w],
            ];
            for b in row {
                for [from, to] in walls {
                    assert!(
                        b.x + b.w <= from + 0.5 || b.x >= to - 0.5,
                        "rtl {rtl}: {b:?} is on {from}..{to}"
                    );
                }
            }
        }
        assert!(open >= 3 && solid >= 2, "rtl {rtl}: {open} {solid}");
        // No text is lost and none is twice.
        let text: String = pages.iter().map(|p| p.text.as_str()).collect();
        let word = if rtl { "كلمة" } else { "word" };
        assert_eq!(text.matches(word).count(), 260);
    }
}

#[test]
fn text_tight_around_a_hollow_shape_stays_at_its_sides() {
    for wrap in [WrapMode::Tight, WrapMode::Square] {
        let doc = document(wrap, WrapSide::Both, false, 84., 300., 1. / 6.);
        let pages = layout(&doc).unwrap();
        let shape = shape(&pages[0]);
        let rows = beside(&pages[0]);
        assert!(rows.len() >= 6, "{wrap:?}: {rows:?}");
        for b in rows.iter().flatten() {
            assert!(
                b.x + b.w <= shape.x + 0.5 || b.x >= shape.x + shape.w - 0.5,
                "{wrap:?}: {b:?}"
            );
        }
    }
}

#[test]
fn one_side_for_the_text_leaves_the_hollow_empty() {
    let doc = document(WrapMode::Through, WrapSide::Left, false, 84., 300., 1. / 6.);
    let pages = layout(&doc).unwrap();
    let shape = shape(&pages[0]);
    let rows = beside(&pages[0]);
    assert!(rows.len() >= 6, "{rows:?}");
    for row in rows {
        assert_eq!(row.len(), 1, "{row:?}");
        assert!(row[0].x + row[0].w <= shape.x + 0.5, "{row:?}");
    }
}

/// The shape is as wide as the column, so the only room is in the middle of
/// it. The text goes on under the solid part.
#[test]
fn a_shape_as_wide_as_the_column_is_filled_too() {
    for rtl in [false, true] {
        let doc = document(WrapMode::Through, WrapSide::Both, rtl, 0., 468., 0.2);
        let pages = layout(&doc).unwrap();
        let shape = shape(&pages[0]);
        let rows = beside(&pages[0]);
        assert!(rows.len() >= 3, "rtl {rtl}: {rows:?}");
        for row in rows {
            assert_eq!(row.len(), 1, "rtl {rtl}: {row:?}");
            let b = row[0];
            assert!(b.x >= shape.x + 0.2 * 468. - 0.5, "rtl {rtl}: {b:?}");
            assert!(b.x + b.w <= shape.x + 0.8 * 468. + 0.5, "rtl {rtl}: {b:?}");
            assert!(
                b.y + b.h <= shape.y + HEIGHT * BASE + 0.5,
                "rtl {rtl}: {b:?}"
            );
        }
        let doc = document(WrapMode::Tight, WrapSide::Both, rtl, 0., 468., 0.2);
        let pages = layout(&doc).unwrap();
        assert!(beside(&pages[0]).is_empty(), "rtl {rtl}");
    }
}

/// A small picture stands in the hollow of a shape that is as wide as the
/// column. The rest of the hollow has room for text beside it.
#[test]
fn text_goes_beside_a_picture_inside_the_hollow() {
    for height in [5., 40.] {
        let mut doc = document(WrapMode::Through, WrapSide::Both, false, 0., 468., 0.2);
        let p = first(&mut doc);
        let mut small = p.runs[0].clone();
        small.picture = Some(Picture {
            anchor: Some([100., 0.]),
            width: 60.,
            height,
            floating: Some(Arc::new(Float {
                wrap: WrapMode::Square,
                horizontal: AnchorRef::Paragraph,
                vertical: AnchorRef::Paragraph,
                ..Default::default()
            })),
            ..Default::default()
        });
        p.runs.insert(1, small);
        let pages = layout(&doc).unwrap();
        let shape = shape(&pages[0]);
        let rows = beside(&pages[0]);
        assert!(
            rows.iter().any(|r| r[0].y < shape.y + height - 0.5),
            "{height}: {rows:?}"
        );
        assert!(rows.len() >= 3, "{height}: {rows:?}");
        for row in &rows {
            assert_eq!(row.len(), 1, "{height}: {row:?}");
            let b = row[0];
            let from = if b.y < shape.y + height - 0.5 {
                160.
            } else {
                0.2 * 468.
            };
            assert!(b.x >= shape.x + from - 0.5, "{height}: {b:?}");
            assert!(b.x + b.w <= shape.x + 0.8 * 468. + 0.5, "{height}: {b:?}");
        }
    }
}

/// The distance to the text is another one at the left than at the right, and
/// is kept at each wall.
#[test]
fn each_wall_keeps_its_distances() {
    let mut doc = document(
        WrapMode::Through,
        WrapSide::Both,
        false,
        100.,
        280.,
        1. / 7.,
    );
    let picture = first(&mut doc).runs[0].picture.as_mut().unwrap();
    let float = Arc::make_mut(picture.floating.as_mut().unwrap());
    float.distance = [0., 5., 0., 20.];
    let pages = layout(&doc).unwrap();
    let shape = shape(&pages[0]);
    let rows = beside(&pages[0]);
    assert!(
        rows.iter().filter(|r| r.len() == 3).count() >= 3,
        "{rows:?}"
    );
    let walls = [
        [shape.x, shape.x + 40.],
        [shape.x + shape.w - 40., shape.x + shape.w],
    ];
    for b in rows.iter().flatten() {
        for [from, to] in walls {
            assert!(
                b.x + b.w <= from - 20. + 0.5 || b.x >= to + 5. - 0.5,
                "{b:?} is near {from}..{to}"
            );
        }
    }
}

/// The hollow is wide above and narrow below. A paragraph that starts far in
/// has no room below, and the next one, which does not, has.
#[test]
fn what_one_paragraph_passes_over_is_open_to_the_next() {
    let mut doc = document(WrapMode::Through, WrapSide::Both, false, 0., 468., 0.2);
    let height = 200.;
    let p = first(&mut doc);
    let mut next = p.clone();
    next.runs.remove(0);
    p.runs[1].text = "word".into();
    p.format.indent[0] = 250.;
    let picture = p.runs[0].picture.as_mut().unwrap();
    picture.height = height;
    let float = Arc::make_mut(picture.floating.as_mut().unwrap());
    float.polygon = vec![
        [0., 0.],
        [0.2, 0.],
        [0.2, 0.85],
        [0.64, 0.85],
        [0.64, 0.4],
        [0.8, 0.4],
        [0.8, 0.],
        [1., 0.],
        [1., 1.],
        [0., 1.],
        [0., 0.],
    ]
    .into();
    doc.blocks.push(Block::Paragraph(Box::new(next)));
    let pages = layout(&doc).unwrap();
    let shape = shape(&pages[0]);
    let lines = pages[0].lines.iter().map(|l| l.bounds);
    let below: Vec<_> = lines
        .filter(|b| b.y > shape.y + 0.4 * height && b.y + b.h < shape.y + 0.85 * height)
        .collect();
    assert!(below.len() >= 3, "{below:?}");
    for b in below {
        assert!(b.x >= shape.x + 0.2 * 468. - 0.5, "{b:?}");
        assert!(b.x + b.w <= shape.x + 0.64 * 468. + 0.5, "{b:?}");
    }
}
