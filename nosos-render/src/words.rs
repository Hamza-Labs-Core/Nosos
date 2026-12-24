// SPDX-License-Identifier: MPL-2.0
//! A few words in a font, as a list of fonts shows them.
use super::{paint, Outline};
use nosos_text::show_words;
use tiny_skia::{FillRule, Path, PathBuilder, Pixmap, Transform};

/// The words in the font of that name, black on nothing, as high as `height`
/// and at most as wide as `width`. `None` when the font lacks a letter of them
/// or cannot be drawn: the words are then better shown in another font.
pub fn words(font: &str, words: &str, width: u32, height: u32) -> Option<Pixmap> {
    if !(8..=512).contains(&height) || !(8..=4096).contains(&width) {
        return None;
    }
    let mut paths: Vec<Path> = vec![];
    show_words(font, words, |face, glyph, x, up| {
        let mut outline = Outline(PathBuilder::new());
        if face.outline_glyph(glyph, &mut outline).is_none() {
            return;
        }
        let k = 1. / f32::from(face.units_per_em());
        let place = Transform::from_row(k, 0., 0., -k, x, -up);
        paths.extend(outline.0.finish().and_then(|path| path.transform(place)));
    })?;
    let bounds = paths.iter().map(Path::bounds);
    let [left, top, right, bottom] = bounds.fold([f32::MAX, 0., f32::MIN, 0.], |all, b| {
        [
            all[0].min(b.left()),
            all[1].min(b.top()),
            all[2].max(b.right()),
            all[3].max(b.bottom()),
        ]
    });
    if right <= left || bottom <= top {
        return None;
    }
    let (wide, high) = (width as f32 - 2., height as f32 - 2.);
    let size = (high * 0.55)
        .min(wide / (right - left))
        .min(high / (bottom - top));
    // On a line all rows share, unless a letter would reach over an edge.
    let line = (height as f32 * 0.66).clamp(1. - top * size, 1. + high - bottom * size);
    let mut map = Pixmap::new(((right - left) * size).ceil() as u32 + 2, height)?;
    let place = Transform::from_row(size, 0., 0., size, 1. - left * size, line);
    for path in &paths {
        map.fill_path(path, &paint([0; 3]), FillRule::Winding, place, None)
    }
    Some(map)
}
