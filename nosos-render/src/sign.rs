// SPDX-License-Identifier: MPL-2.0
//! One character by itself, as the list of symbols shows it.
use super::{paint, Outline};
use nosos_text::{measure, ttf_parser::GlyphId, Font, Options, Span, Style};
use tiny_skia::{FillRule, Path, PathBuilder, Pixmap, Rect, Transform};

/// The text in the middle of a square, black on nothing. It stands on the line
/// that all of them share, and is made smaller when it is too large for that.
/// `None` when there is nothing to see.
pub fn sign(text: &str, side: u32) -> Option<Pixmap> {
    if !(8..=512).contains(&side) || text.len() > 64 {
        return None;
    }
    let room = side as f32;
    let style = Style {
        font: Font::resolve("Calibri", false, false),
        size: room * 0.58,
        ..Default::default()
    };
    let span = Span {
        range: 0..text.len(),
        style,
    };
    let options = Options {
        width: 1e6,
        ..Default::default()
    };
    let line = measure(text, &[span], options).ok()?;
    let mut paths: Vec<Path> = vec![];
    for glyph in &line.glyphs {
        let face = glyph.font.try_face()?;
        let mut outline = Outline(PathBuilder::new());
        if face
            .outline_glyph(GlyphId(glyph.id), &mut outline)
            .is_none()
        {
            continue;
        }
        let k = glyph.size * glyph.fit / f32::from(face.units_per_em());
        let place = Transform::from_row(k * glyph.width_factor, 0., 0., -k, glyph.x, glyph.y);
        paths.extend(outline.0.finish().and_then(|path| path.transform(place)));
    }
    let all = paths.iter().map(Path::bounds).reduce(|a, b| {
        let (left, top) = (a.left().min(b.left()), a.top().min(b.top()));
        let (right, bottom) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
        Rect::from_ltrb(left, top, right, bottom).unwrap_or(a)
    })?;
    let edge = room * 0.1;
    let most = room - 2. * edge;
    let fit = (most / all.width().max(all.height()).max(1.)).min(1.);
    // From the line, unless it would reach over an edge.
    let (top, bottom) = (all.top() * fit, all.bottom() * fit);
    let down = (room * 0.68).clamp(edge - top, (room - edge - bottom).max(edge - top));
    let across = (room - all.width() * fit) / 2. - all.left() * fit;
    let mut map = Pixmap::new(side, side)?;
    let place = Transform::from_row(fit, 0., 0., fit, across, down);
    for path in &paths {
        map.fill_path(path, &paint([0; 3]), FillRule::Winding, place, None)
    }
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_is_whole_inside_its_square() {
        super::super::ensure_test_fonts();
        for text in ["✔", "∀", "﷽", "◌\u{651}", "_", "Å", "😀", ","] {
            let map = sign(text, 40).unwrap_or_else(|| panic!("nothing for {text}"));
            let ink = |x: u32, y: u32| map.pixel(x, y).is_some_and(|p| p.alpha() > 0);
            assert!((0..40).any(|x| (0..40).any(|y| ink(x, y))), "{text}");
            for i in 0..40 {
                for (x, y) in [(i, 0), (i, 39), (0, i), (39, i)] {
                    assert!(!ink(x, y), "{text} reaches {x}, {y}");
                }
            }
        }
        assert!(sign(" ", 40).is_none() && sign("", 40).is_none());
        assert!(sign("a", 0).is_none() && sign("a", 1_000_000).is_none());
    }
}
