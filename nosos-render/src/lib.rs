// SPDX-License-Identifier: MPL-2.0
//! CPU rasterizer for Nosos display lists.
use nosos_core::{Color, Item, Page, Rect, Result};
use nosos_text::ttf_parser::{GlyphId, OutlineBuilder};
use std::io::Cursor;
use tiny_skia::{
    FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform,
};
struct Outline(PathBuilder);
impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y)
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(a, b, x, y)
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.cubic_to(a, b, c, d, x, y)
    }
    fn close(&mut self) {
        self.0.close()
    }
}
fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], 255);
    p
}
fn decode(data: &[u8]) -> Result<Pixmap> {
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|_| "image format")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(48 << 20);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|_| "invalid or oversized image")?
        .into_rgba8();
    let mut map = Pixmap::new(img.width(), img.height()).ok_or("empty image")?;
    for (pixel, v) in map.pixels_mut().iter_mut().zip(img.pixels()) {
        *pixel = tiny_skia::ColorU8::from_rgba(v[0], v[1], v[2], v[3]).premultiply()
    }
    Ok(map)
}
fn fill(map: &mut Pixmap, r: Rect, p: &Paint<'_>, t: Transform) {
    if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
        map.fill_rect(rect, p, t, None)
    }
}
pub fn render(page: &Page, scale: f32) -> Result<Pixmap> {
    let w = (page.width * scale).ceil() as u32;
    let h = (page.height * scale).ceil() as u32;
    if w > 8192 || h > 8192 || w as u64 * h as u64 > 16_000_000 || !(0.01..=8.).contains(&scale) {
        return Err("raster limit");
    }
    let mut map = Pixmap::new(w, h).ok_or("invalid page")?;
    map.fill(tiny_skia::Color::WHITE);
    let t = Transform::from_scale(scale, scale);
    let mut decoded = 0;
    let mut count = 0;
    for item in &page.items {
        match item {
            Item::Glyphs {
                origin,
                glyphs,
                color,
            } => {
                let p = paint(*color);
                for g in glyphs {
                    let face = g.font.face();
                    let k = g.size * scale / face.units_per_em() as f32;
                    let mut outline = Outline(PathBuilder::new());
                    if face.outline_glyph(GlyphId(g.id), &mut outline).is_some() {
                        if let Some(path) = outline.0.finish() {
                            let transform = Transform::from_row(
                                k,
                                0.,
                                0.,
                                -k,
                                (origin[0] + g.x) * scale,
                                (origin[1] + g.y) * scale,
                            );
                            map.fill_path(&path, &p, FillRule::Winding, transform, None)
                        }
                    }
                }
            }
            Item::Line(a, b, c) => {
                let mut path = PathBuilder::new();
                path.move_to(a[0], a[1]);
                path.line_to(b[0], b[1]);
                if let Some(path) = path.finish() {
                    map.stroke_path(
                        &path,
                        &paint(*c),
                        &Stroke {
                            width: 0.7,
                            ..Default::default()
                        },
                        t,
                        None,
                    )
                }
            }
            Item::Rect(r, c) => fill(&mut map, *r, &paint(*c), t),
            Item::Image(r, Some(data)) => {
                count += 1;
                let Some(image) = (count <= 128 && decoded < 32_000_000)
                    .then(|| decode(data).ok())
                    .flatten()
                else {
                    placeholder(&mut map, *r, t);
                    continue;
                };
                decoded += image.width() as usize * image.height() as usize;
                let transform = Transform::from_row(
                    scale * r.w / image.width() as f32,
                    0.,
                    0.,
                    scale * r.h / image.height() as f32,
                    r.x * scale,
                    r.y * scale,
                );
                map.draw_pixmap(
                    0,
                    0,
                    image.as_ref(),
                    &PixmapPaint {
                        quality: FilterQuality::Bilinear,
                        ..Default::default()
                    },
                    transform,
                    None,
                )
            }
            Item::Image(r, None) => {
                placeholder(&mut map, *r, t);
            }
            Item::Link(..) => (),
        }
    }
    Ok(map)
}

fn placeholder(map: &mut Pixmap, r: Rect, t: Transform) {
    fill(map, r, &paint([220, 224, 230]), t);
    let mut path = PathBuilder::new();
    path.move_to(r.x, r.y);
    path.line_to(r.x + r.w, r.y + r.h);
    path.move_to(r.x + r.w, r.y);
    path.line_to(r.x, r.y + r.h);
    if let Some(path) = path.finish() {
        map.stroke_path(&path, &paint([140, 150, 160]), &Stroke::default(), t, None)
    }
}
