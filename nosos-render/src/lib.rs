// SPDX-License-Identifier: MPL-2.0
//! CPU rasterizer for Nosos display lists.
use nosos_core::{Color, Item, Page, PathCommand, Rect, Result};
use nosos_text::ttf_parser::{GlyphId, OutlineBuilder};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use tiny_skia::{
    FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, StrokeDash, Transform,
};
mod adjust;
pub use adjust::adjusted;
mod bitmaps;
mod vector;
pub use vector::{vector_picture, vector_size};
mod sign;
#[cfg(not(target_arch = "wasm32"))]
mod words;
pub use sign::sign;
#[cfg(not(target_arch = "wasm32"))]
pub use words::words;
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
/// Whether bold text is in a font of the computer without bold letters.
fn heavy(_font: nosos_text::Font) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return _font.heavy();
    #[cfg(target_arch = "wasm32")]
    false
}
fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], 255);
    p
}
/// The error of a picture that is sound but over a limit of the renderer.
const OVER: &str = "image budget";
#[cfg(test)]
std::thread_local! {static ATTEMPTS: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};}
/// Read the display orientation without transcoding the packaged image.
pub fn orientation(data: &[u8]) -> Option<image::metadata::Orientation> {
    use image::{metadata::Orientation, ImageDecoder};
    if !data.starts_with(&[0xff, 0xd8]) && !data.starts_with(b"\x89PNG") {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(48 << 20);
    reader.limits(limits);
    let turn = reader.into_decoder().ok()?.orientation().ok()?;
    (turn != Orientation::NoTransforms).then_some(turn)
}

fn decode(data: &[u8], remaining: &mut u64) -> Result<Pixmap> {
    let (w, h) = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|_| "image format")?
        .into_dimensions()
        .map_err(|_| "image dimensions")?;
    // A picture that is never decoded takes nothing from the pictures after it.
    // Allow wide originals without raising the total decoded pixel budget.
    if w > 8192 || h > 8192 || u64::from(w) * u64::from(h) > 4096 * 4096 {
        return Err(OVER);
    }
    let pixels = u64::from(w) * u64::from(h);
    *remaining = remaining.checked_sub(pixels).ok_or(OVER)?;
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|_| "image format")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(48 << 20);
    reader.limits(limits);
    #[cfg(test)]
    ATTEMPTS.with(|a| a.set(a.get() + 1));
    let img = match reader.decode() {
        Ok(mut img) => {
            if let Some(turn) = orientation(data) {
                img.apply_orientation(turn);
            }
            img.into_rgba8()
        }
        // A sound picture that needs more memory than the decoder may take
        // is content this renderer left out, not a damaged file. It was
        // turned away before any of it was decoded, so it gives back what it
        // was charged. A damaged picture stays charged: the decoder worked
        // on it until it failed.
        Err(image::ImageError::Limits(_)) => {
            *remaining += pixels;
            return Err(OVER);
        }
        Err(_) => return Err("invalid image"),
    };
    let mut map = Pixmap::new(img.width(), img.height()).ok_or("empty image")?;
    for (pixel, v) in map.pixels_mut().iter_mut().zip(img.pixels()) {
        *pixel = tiny_skia::ColorU8::from_rgba(v[0], v[1], v[2], v[3]).premultiply()
    }
    Ok(map)
}
/// Work allowed for one page, in units of roughly one filled pixel. Each kind
/// of item has its own allowance so that drawings cannot starve the text.
struct Budget {
    /// Rectangles, rules and placeholders.
    shapes: u64,
    /// Bitmaps, by composited pixel.
    bitmaps: u64,
    /// Glyphs, by covered pixel plus a fixed cost each.
    glyphs: u64,
}
/// Take `cost` from the allowance if it is there. An item that does not fit
/// is left out on its own: the allowance stays for the smaller ones after it.
fn spend(budget: &mut u64, cost: f32) -> bool {
    let cost = cost.max(0.) as u64;
    if *budget < cost {
        return false;
    }
    *budget -= cost;
    true
}
/// The part of `r` on a page of the given size, if any.
fn clip(r: Rect, width: f32, height: f32) -> Option<Rect> {
    let (x, y) = (r.x.max(0.), r.y.max(0.));
    let (w, h) = ((r.x + r.w).min(width) - x, (r.y + r.h).min(height) - y);
    (w > 0. && h > 0.).then_some(Rect { x, y, w, h })
}
/// The part of a segment inside the page, with a small margin for its width.
fn clip_segment(a: [f32; 2], b: [f32; 2], width: f32, height: f32) -> Option<[[f32; 2]; 2]> {
    let (mut t0, mut t1) = (0f32, 1f32);
    let d = [b[0] - a[0], b[1] - a[1]];
    for (p, q) in [
        (-d[0], a[0] + 2.),
        (d[0], width + 2. - a[0]),
        (-d[1], a[1] + 2.),
        (d[1], height + 2. - a[1]),
    ] {
        if p == 0. {
            if q < 0. {
                return None;
            }
        } else if p < 0. {
            t0 = t0.max(q / p)
        } else {
            t1 = t1.min(q / p)
        }
    }
    (t0 <= t1).then(|| {
        [
            [a[0] + d[0] * t0, a[1] + d[1] * t0],
            [a[0] + d[0] * t1, a[1] + d[1] * t1],
        ]
    })
}
struct Canvas {
    map: Pixmap,
    scale: f32,
    width: f32,
    height: f32,
    budget: Budget,
    /// Something on the page was left out to stay within the allowance.
    partial: bool,
}
impl Canvas {
    fn fill(&mut self, r: Rect, c: Color) {
        let Some(r) = clip(r, self.width, self.height) else {
            return;
        };
        if !spend(
            &mut self.budget.shapes,
            r.w * r.h * self.scale * self.scale + 64.,
        ) {
            self.partial = true;
            return;
        }
        if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
            let t = Transform::from_scale(self.scale, self.scale);
            self.map.fill_rect(rect, &paint(c), t, None)
        }
    }
    fn line(&mut self, a: [f32; 2], b: [f32; 2], c: Color, width: f32) {
        let Some([a, b]) = clip_segment(a, b, self.width, self.height) else {
            return;
        };
        let length = (b[0] - a[0]).hypot(b[1] - a[1]) * self.scale;
        if !spend(&mut self.budget.shapes, length * 4. + 64.) {
            self.partial = true;
            return;
        }
        let mut path = PathBuilder::new();
        path.move_to(a[0], a[1]);
        path.line_to(b[0], b[1]);
        if let Some(path) = path.finish() {
            let stroke = Stroke {
                width,
                ..Default::default()
            };
            let t = Transform::from_scale(self.scale, self.scale);
            self.map.stroke_path(&path, &paint(c), &stroke, t, None)
        }
    }
    fn placeholder(&mut self, r: Rect) {
        self.fill(r, [220, 224, 230]);
        let c = [140, 150, 160];
        self.line([r.x, r.y], [r.x + r.w, r.y + r.h], c, 1.);
        self.line([r.x + r.w, r.y], [r.x, r.y + r.h], c, 1.);
    }
    /// A quiet placeholder card for an object the engine cannot draw yet
    /// (such as a chart or SmartArt), keeping its space on the page.
    fn quiet_placeholder(&mut self, r: Rect, fill: Color, border: Color) {
        self.fill(r, fill);
        let x2 = r.x + r.w;
        let y2 = r.y + r.h;
        self.line([r.x, r.y], [x2, r.y], border, 0.75);
        self.line([x2, r.y], [x2, y2], border, 0.75);
        self.line([x2, y2], [r.x, y2], border, 0.75);
        self.line([r.x, y2], [r.x, r.y], border, 0.75);
    }
}
/// A rendered page, and whether all of it could be drawn.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Rendered {
    pub pixmap: Pixmap,
    /// Part of the page was left out to keep the work for one page bounded.
    /// The allowance grows with the pixel size, so the same page can be whole
    /// at one zoom and partial at another. A host must tell the reader; see
    /// [`PARTIAL_NOTICE`].
    pub partial: bool,
}
/// What to tell the reader while a partial page is in view, in English and
/// Arabic. It does not name the page: a host that shows it beside one page
/// can say which.
pub const PARTIAL_NOTICE: [&str; 2] = [
    "Part of a page in view couldn't be shown",
    "تعذّر عرض جزء من إحدى الصفحات الظاهرة",
];
/// Render a page, without the report of what was left out.
#[deprecated(note = "use `render_checked`, which says whether part of the page was left out")]
pub fn render(page: &Page, scale: f32) -> Result<Pixmap> {
    render_checked(page, scale, &AtomicBool::new(false)).map(|r| r.pixmap)
}
/// Render a page until `cancel` is set, then return `Err("cancelled")`,
/// without the report of what was left out.
#[deprecated(note = "use `render_checked`, which says whether part of the page was left out")]
pub fn render_with(page: &Page, scale: f32, cancel: &AtomicBool) -> Result<Pixmap> {
    render_checked(page, scale, cancel).map(|r| r.pixmap)
}
/// Render a page until `cancel` is set, then return `Err("cancelled")`.
///
/// The work for one page is bounded whatever the display list holds. Items
/// outside the page are skipped. An item that does not fit the allowance left
/// for its kind is left out, a picture with a placeholder in its place, and
/// the result says so in [`Rendered::partial`]. A page that layout produced
/// within its own limits fits at every scale, unless it holds a picture this
/// renderer does not decode: one over 4,096 pixels a side, or one that needs
/// more than 48 MiB to decode. Such a picture is a placeholder and the page
/// is partial.
pub fn render_checked(page: &Page, scale: f32, cancel: &AtomicBool) -> Result<Rendered> {
    render_paper(page, scale, cancel, false)
}

/// Theme changes apply to the workspace. Keep paper, fills, ink and decorations faithful.
pub fn render_paper(page: &Page, scale: f32, cancel: &AtomicBool, _dark: bool) -> Result<Rendered> {
    render_display(page, scale, cancel, [255; 3], |c, _| c, |c, _| c)
}

/// The contrast of two colours, from 1 to 21.
fn contrast(a: Color, b: Color) -> f32 {
    let [a, b] = [a, b].map(|c| {
        let [r, g, b] = c.map(|v| {
            let x = f32::from(v) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    });
    a.max(b) / a.min(b)
}
/// The color of text at a place, to be read on the fill that is there.
fn on_ground(grounds: &[(Rect, Color)], [x, y]: [f32; 2], color: Color) -> Color {
    let under = |r: &Rect| (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y);
    // The nearest ones only: text comes soon after its fill.
    let ground = grounds.iter().rev().take(256).find(|(r, _)| under(r));
    ground.map_or(color, |(_, ground)| readable(color, *ground))
}
/// Whether the blue laid over selected text hardly changes this colour.
pub fn selection_fades(ground: Color) -> bool {
    let blue = [38., 134., 235.];
    let mut over = ground;
    for i in 0..3 {
        over[i] = (f32::from(ground[i]) * 0.75 + blue[i] * 0.25) as u8
    }
    contrast(over, ground) < 1.25
}
/// A fill on a dark `page`, in the hue of `c`. The more a colour stands out
/// from white paper, the more it stands out from the dark page, up to twice
/// the page, which leaves room for light text of 4.5:1 on it.
pub fn dark_shading(page: Color, c: Color) -> Color {
    let least = c[0].min(c[1]).min(c[2]);
    let range = f32::from(c[0].max(c[1]).max(c[2]) - least);
    // A little of the raise is the same for all channels.
    let hue = c.map(|v| 4. + 20. * f32::from(v - least) / (range + 16.));
    let strength = contrast(c, [255; 3]).ln() / 21f32.ln();
    let target = 1.04 + 0.9 * strength.powf(0.6);
    let raised = |t: f32| {
        let mut out = page;
        for i in 0..3 {
            out[i] = (f32::from(page[i]) + hue[i] * t).min(255.).round() as u8
        }
        out
    };
    let (mut low, mut high) = (0f32, 64f32);
    for _ in 0..16 {
        let t = (low + high) / 2.;
        if contrast(raised(t), page) < target {
            low = t
        } else {
            high = t
        }
    }
    raised(high)
}
/// `ink`, made lighter where it cannot be read on a dark `ground`.
fn readable(ink: Color, ground: Color) -> Color {
    let mut out = ink;
    for step in 1..=16u16 {
        if contrast(out, ground) >= 4.6 {
            break;
        }
        out = ink.map(|v| (u16::from(v) + (255 - u16::from(v)) * step / 16) as u8);
    }
    out
}

/// Apply a display palette before rasterising glyphs and fills. Pictures,
/// layout and the output entry points always retain their source values.
pub fn render_display(
    page: &Page,
    scale: f32,
    cancel: &AtomicBool,
    paper: Color,
    ink: impl Fn(Color, bool) -> Color,
    shade: impl Fn(Color, bool) -> Color,
) -> Result<Rendered> {
    let w = (page.width * scale).ceil() as u32;
    let h = (page.height * scale).ceil() as u32;
    if w > 8192 || h > 8192 || w as u64 * h as u64 > 16_000_000 || !(0.01..=8.).contains(&scale) {
        return Err("raster limit");
    }
    let mut map = Pixmap::new(w, h).ok_or("invalid page")?;
    map.fill(tiny_skia::Color::from_rgba8(
        paper[0], paper[1], paper[2], 255,
    ));
    let pixels = w as u64 * h as u64;
    let mut canvas = Canvas {
        map,
        scale,
        width: page.width,
        height: page.height,
        budget: Budget {
            shapes: pixels * 8 + 2_000_000,
            // Layout allows four page areas of pictures on a page, and as many
            // again to the paragraph or row that opens it.
            bitmaps: pixels * 8 + pixels / 4 + 4096,
            // Layout allows 32,000 glyphs on a page, at 256 each before
            // their area, so a page it produced fits at a thumbnail scale.
            glyphs: pixels * 16 + 12_000_000,
        },
        partial: false,
    };
    let stopped = || cancel.load(Ordering::Relaxed);
    let mut remaining = 32_000_000u64;
    let mut images = std::collections::HashMap::new();
    // One outline for every repeat of a glyph, with its bounds in font units.
    let mut outlines = std::collections::HashMap::new();
    let mut drawn = 0usize;
    // White rules often erase the seams between cells. Paint them in the
    // page colour even over a tinted fill. Leave text and markers alone.
    // The white output path must preserve exact RGB values, including ivory.
    let paper_colour = |c: Color| paper != [255; 3] && c.iter().all(|&v| v >= 248);
    // Keep the displayed marker through underline/strike and the next glyph run.
    // White paper is also the print/export path and keeps exact source colours.
    let mut marker = None;
    let text_ink = |c, marker: Option<Color>| {
        let mapped = ink(c, marker.is_some());
        match marker {
            Some(bg) if paper != [255; 3] && contrast(mapped, bg) < 4.5 => {
                if contrast([0; 3], bg) > contrast([255; 3], bg) {
                    [0; 3]
                } else {
                    [255; 3]
                }
            }
            _ => mapped,
        }
    };
    // The fills so far, to know the ground of a piece of text.
    let mut grounds: Vec<(Rect, Color)> = vec![];
    for item in &page.items {
        if stopped() {
            return Err("cancelled");
        }
        match item {
            Item::Glyphs {
                turn,
                origin,
                glyphs,
                color,
            } => {
                let mut color = text_ink(*color, marker);
                if let Some(g) = glyphs.first().filter(|_| marker.is_none()) {
                    let at = [origin[0] + g.x + g.advance / 2., origin[1] - 1.];
                    color = on_ground(&grounds, at, color)
                }
                let p = paint(color);
                marker = None;
                for g in glyphs {
                    drawn += 1;
                    if drawn.is_multiple_of(512) && stopped() {
                        return Err("cancelled");
                    }
                    let face = g.font.try_face().ok_or("no fonts registered")?;
                    let key = (std::ptr::from_ref(face) as usize, g.id);
                    let outline = outlines.entry(key).or_insert_with(|| {
                        let mut outline = Outline(PathBuilder::new());
                        face.outline_glyph(GlyphId(g.id), &mut outline)?;
                        outline.0.finish()
                    });
                    let Some(path) = outline else { continue };
                    let k = g.size * g.fit * scale / face.units_per_em() as f32;
                    let lean = if g.slant { nosos_text::SLANT } else { 0. };
                    // A mark above the letters moves with them.
                    let (x, y) = (
                        (origin[0] + g.x - g.y * lean) * scale,
                        (origin[1] + g.y) * scale,
                    );
                    let (ox, oy) = (origin[0] * scale, origin[1] * scale);
                    use nosos_core::table::Turn;
                    let (x, y) = match turn {
                        Turn::Down => (ox - (y - oy), oy + (x - ox)),
                        Turn::Up => (ox + (y - oy), oy - (x - ox)),
                        Turn::Horizontal => (x, y),
                    };
                    // Skip a glyph that cannot touch the pixmap before any
                    // path work, and charge the rest by the area they cover.
                    let b = path.bounds();
                    let left = (x + (b.left() + b.top() * lean) * k).max(0.);
                    let right = (x + (b.right() + b.bottom() * lean) * k).min(w as f32);
                    let top = (y - b.bottom() * k).max(0.);
                    let bottom = (y - b.top() * k).min(h as f32);
                    let (left, right, top, bottom) = if *turn == Turn::Horizontal {
                        (left, right, top, bottom)
                    } else {
                        let radius = k * (b.width() + b.height() + b.left().abs() + b.top().abs());
                        (
                            (x - radius).max(0.),
                            (x + radius).min(w as f32),
                            (y - radius).max(0.),
                            (y + radius).min(h as f32),
                        )
                    };
                    if !(right > left && bottom > top) {
                        continue;
                    }
                    let cost = (right - left + 1.) * (bottom - top + 1.) + 256.;
                    if !spend(&mut canvas.budget.glyphs, cost) {
                        canvas.partial = true;
                        continue;
                    }
                    let transform = match turn {
                        Turn::Horizontal => {
                            Transform::from_row(k * g.width_factor, 0., k * lean, -k, x, y)
                        }
                        Turn::Down => {
                            Transform::from_row(0., k * g.width_factor, k, k * lean, x, y)
                        }
                        Turn::Up => {
                            Transform::from_row(0., -k * g.width_factor, -k, -k * lean, x, y)
                        }
                    };
                    canvas
                        .map
                        .fill_path(path, &p, FillRule::Winding, transform, None);
                    if heavy(g.font) && spend(&mut canvas.budget.glyphs, cost) {
                        // A line along the edge, for letters with no bold ones.
                        let edge = Stroke {
                            width: f32::from(face.units_per_em()) / 28.,
                            ..Stroke::default()
                        };
                        canvas.map.stroke_path(path, &p, &edge, transform, None)
                    }
                }
            }
            Item::Leader(gap, baseline, leader, c) => {
                let rule = if paper_colour(*c) {
                    paper
                } else {
                    text_ink(*c, marker)
                };
                let (length, step, at) = match leader {
                    nosos_text::TabLeader::Solid => {
                        let start = gap.start + 1.;
                        let end = gap.end;
                        if end > start {
                            canvas.line([start, *baseline], [end, *baseline], rule, 0.7);
                        }
                        continue;
                    }
                    nosos_text::TabLeader::Dot => (0.9, 3.4, baseline - 0.6),
                    nosos_text::TabLeader::Hyphen => (2.9, 4., baseline - 3.),
                };
                let mut pos = gap.start.max(0.) + 1.;
                let end = gap.end.min(canvas.width);
                // One or two isolated marks can read as punctuation between numbers.
                if pos + 2. * step + length > end {
                    continue;
                }
                while pos + length <= end {
                    canvas.line([pos, at], [pos + length, at], rule, 0.7);
                    pos += step;
                }
            }
            Item::Line(a, b, c) => {
                let rule = if paper_colour(*c) {
                    paper
                } else {
                    text_ink(*c, marker)
                };
                canvas.line(*a, *b, rule, 0.7);
            }
            Item::TextLine(a, b, c) => {
                let mut color = text_ink(*c, marker);
                if marker.is_none() {
                    color = on_ground(&grounds, [(a[0] + b[0]) / 2., a[1] - 3.], color)
                }
                canvas.line(*a, *b, color, 0.7);
            }
            Item::Highlight(r, c) => {
                let fill = shade(*c, true);
                marker = Some(fill);
                canvas.fill(*r, fill);
            }
            Item::Rect(r, c) => {
                let rule = r.w.min(r.h) <= 1.5;
                let color = if paper_colour(*c) {
                    paper
                } else if rule {
                    ink(*c, false)
                } else {
                    shade(*c, false)
                };
                if !rule && paper != [255; 3] {
                    grounds.push((*r, color))
                }
                canvas.fill(*r, color)
            }
            Item::Drawing(..) => {}
            Item::Adjusted(r, data, fx) => {
                if !spend(&mut canvas.budget.bitmaps, r.w * r.h * scale * scale) {
                    canvas.partial = true;
                    canvas.placeholder(*r);
                    continue;
                }
                match adjusted(data, fx, *r, scale, &mut remaining) {
                    Ok((bounds, image)) => {
                        let transform = Transform::from_row(
                            scale * bounds.w / image.width() as f32,
                            0.,
                            0.,
                            scale * bounds.h / image.height() as f32,
                            bounds.x * scale,
                            bounds.y * scale,
                        );
                        canvas.map.draw_pixmap(
                            0,
                            0,
                            image.as_ref(),
                            &PixmapPaint::default(),
                            transform,
                            None,
                        )
                    }
                    Err(e) => {
                        canvas.partial |= e == OVER;
                        canvas.placeholder(*r)
                    }
                }
            }
            Item::Image(r, Some(data)) => {
                // A bitmap off the page is never decoded.
                let Some(visible) = clip(*r, page.width, page.height) else {
                    continue;
                };
                // At most 128 different pictures are decoded for one page.
                // Every further use of one of them is free.
                let target = vector_size(data, r.w * scale, r.h * scale);
                let key = (data.as_ptr(), target);
                if images.len() < 128 || images.contains_key(&key) {
                    images.entry(key).or_insert_with(|| {
                        match target {
                            Some(size) => {
                                vector_picture(data, size, &mut remaining).map(std::sync::Arc::new)
                            }
                            None => bitmaps::bitmap(data, &mut remaining),
                        }
                        .map_err(|e| e == OVER)
                    });
                }
                let image = match images.get(&key) {
                    Some(Ok(image)) => image,
                    other => {
                        // A damaged picture is the document's own fault. One
                        // over a limit is content this renderer left out.
                        canvas.partial |= !matches!(other, Some(Err(false)));
                        canvas.placeholder(*r);
                        continue;
                    }
                };
                // Past the allowance this bitmap is left out and marked. The
                // allowance stays for the bitmaps after it.
                if !spend(
                    &mut canvas.budget.bitmaps,
                    visible.w * visible.h * scale * scale,
                ) {
                    canvas.partial = true;
                    canvas.placeholder(*r);
                    continue;
                }
                let transform = Transform::from_row(
                    scale * r.w / image.width() as f32,
                    0.,
                    0.,
                    scale * r.h / image.height() as f32,
                    r.x * scale,
                    r.y * scale,
                );
                canvas.map.draw_pixmap(
                    0,
                    0,
                    (**image).as_ref(),
                    &PixmapPaint {
                        quality: FilterQuality::Bilinear,
                        ..Default::default()
                    },
                    transform,
                    None,
                )
            }
            Item::Image(r, None) => canvas.placeholder(*r),
            Item::Placeholder(r) => {
                let fill = shade([242, 244, 247], false);
                let border = ink([196, 203, 212], false);
                canvas.quiet_placeholder(*r, fill, border);
            }
            Item::Path {
                commands,
                fill,
                stroke,
            } => {
                let mut pb = PathBuilder::new();
                for cmd in commands {
                    match *cmd {
                        PathCommand::MoveTo([x, y]) => pb.move_to(x, y),
                        PathCommand::LineTo([x, y]) => pb.line_to(x, y),
                        PathCommand::CubicTo([x1, y1], [x2, y2], [x3, y3]) => {
                            pb.cubic_to(x1, y1, x2, y2, x3, y3)
                        }
                        PathCommand::Close => pb.close(),
                    }
                }
                let Some(path) = pb.finish() else {
                    continue;
                };
                let b = path.bounds();
                let rect = Rect {
                    x: b.left(),
                    y: b.top(),
                    w: b.width().max(1.),
                    h: b.height().max(1.),
                };
                let Some(visible) = clip(rect, page.width, page.height) else {
                    continue;
                };
                let t = Transform::from_scale(scale, scale);
                if let Some(c) = fill {
                    let cost = visible.w * visible.h * scale * scale + 64.;
                    if spend(&mut canvas.budget.shapes, cost) {
                        let color = if paper_colour(*c) {
                            paper
                        } else {
                            shade(*c, false)
                        };
                        canvas
                            .map
                            .fill_path(&path, &paint(color), FillRule::Winding, t, None);
                    } else {
                        canvas.partial = true;
                    }
                }
                if let Some(s) = stroke {
                    let cost =
                        (visible.w + visible.h) * scale * 4. + commands.len() as f32 * 8. + 64.;
                    if spend(&mut canvas.budget.shapes, cost) {
                        let color = if paper_colour(s.color) {
                            paper
                        } else {
                            ink(s.color, false)
                        };
                        let axis_line = match commands.as_slice() {
                            [PathCommand::MoveTo(a), PathCommand::LineTo(b)]
                                if (a[1] - b[1]).abs() < 0.05 || (a[0] - b[0]).abs() < 0.05 =>
                            {
                                Some((*a, *b))
                            }
                            _ => None,
                        };
                        if let (Some((a, b)), false) = (axis_line, s.dash.is_empty()) {
                            // Snap axis-aligned dashed/dotted lines to device pixels so
                            // thin patterns (such as 0.5pt `1 1`) stay visibly dotted in
                            // their true colour at 1x, 2x, and any subpixel coordinate.
                            let p = paint(color);
                            let thick = (s.width * scale).round().max(1.0);
                            let horizontal = (a[1] - b[1]).abs() < 0.05;
                            let dashes: Vec<f32> = s
                                .dash
                                .iter()
                                .map(|&d| (d * scale).round().max(1.0))
                                .collect();
                            let (mut cur, end, fixed) = if horizontal {
                                let lo = (a[0].min(b[0]) * scale).round().max(0.0);
                                let hi = (a[0].max(b[0]) * scale).round().min(w as f32);
                                let y = (a[1] * scale - thick * 0.5).round();
                                (lo, hi, y)
                            } else {
                                let lo = (a[1].min(b[1]) * scale).round().max(0.0);
                                let hi = (a[1].max(b[1]) * scale).round().min(h as f32);
                                let x = (a[0] * scale - thick * 0.5).round();
                                (lo, hi, x)
                            };
                            let mut idx = 0usize;
                            while cur < end {
                                let step = dashes[idx % dashes.len()];
                                let next = (cur + step).min(end);
                                if idx.is_multiple_of(2) && next > cur {
                                    let seg = if horizontal {
                                        tiny_skia::Rect::from_xywh(cur, fixed, next - cur, thick)
                                    } else {
                                        tiny_skia::Rect::from_xywh(fixed, cur, thick, next - cur)
                                    };
                                    if let Some(seg) = seg {
                                        canvas.map.fill_rect(seg, &p, Transform::identity(), None);
                                    }
                                }
                                cur = next;
                                idx += 1;
                            }
                        } else {
                            let dash = if s.dash.is_empty() {
                                None
                            } else {
                                let min_pt = (1.0 / scale).max(0.1);
                                let scaled: Vec<f32> =
                                    s.dash.iter().map(|&d| d.max(min_pt)).collect();
                                StrokeDash::new(scaled, 0.)
                            };
                            let st = Stroke {
                                width: s.width.max(0.1),
                                dash,
                                ..Default::default()
                            };
                            canvas.map.stroke_path(&path, &paint(color), &st, t, None);
                        }
                    } else {
                        canvas.partial = true;
                    }
                }
            }
            Item::Link(..) => (),
        }
    }
    Ok(Rendered {
        pixmap: canvas.map,
        partial: canvas.partial,
    })
}

#[cfg(test)]
fn ensure_test_fonts() {
    #[cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]
    {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let registry = nosos_text::FontRegistry::default();
            let fonts =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nosos-text/fonts");
            for (name, file) in [
                ("Carlito", "Carlito-Regular.ttf"),
                ("Noto Naskh Arabic", "NotoNaskhArabic.ttf"),
            ] {
                let bytes = std::fs::read(fonts.join(file)).unwrap();
                registry.register(name, 400, false, &bytes, 0).unwrap();
            }
        });
    }
}

#[test]
fn damaged_blob_once() {
    ensure_test_fonts();
    let mut page = nosos_core::layout(&nosos_core::Document::default())
        .unwrap()
        .remove(0);
    let mut png = Pixmap::new(64, 64).unwrap().encode_png().unwrap();
    png.truncate(48);
    let blob: std::sync::Arc<[u8]> = png.into();
    for _ in 0..128 {
        page.items.push(Item::Image(
            Rect {
                x: 0.,
                y: 0.,
                w: 2.,
                h: 2.,
            },
            Some(blob.clone()),
        ))
    }
    let r = render_checked(&page, 0.1, &AtomicBool::new(false)).unwrap();
    assert_eq!(ATTEMPTS.with(|a| a.get()), 1);
    assert!(!r.partial, "a damaged picture is not content left out");
}

#[test]
fn charge_failed_decode() {
    let mut png = Pixmap::new(64, 64).unwrap().encode_png().unwrap();
    png.truncate(48);
    let mut budget = 4096;
    assert!(decode(&png, &mut budget).is_err());
    assert_eq!(budget, 0);
}

#[test]
fn oversized_picture_is_not_charged() {
    // Only the header is read: 5000 by 6000 pixels are never decoded.
    let mut png = Pixmap::new(8, 8).unwrap().encode_png().unwrap();
    png[16..20].copy_from_slice(&5000u32.to_be_bytes());
    png[20..24].copy_from_slice(&6000u32.to_be_bytes());
    // The header chunk carries a checksum of its type and its data.
    let mut crc = !0u32;
    for byte in &png[12..29] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            }
        }
    }
    png[29..33].copy_from_slice(&(!crc).to_be_bytes());
    let mut budget = 32_000_000;
    assert_eq!(decode(&png, &mut budget).err(), Some(OVER));
    assert_eq!(budget, 32_000_000);
}

#[test]
fn picture_over_the_decoder_limit_is_refunded() {
    // Sound, 4096 pixels a side, and more than the decoder may allocate.
    let mut png = Cursor::new(vec![]);
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(4096, 4096))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut budget = 32_000_000;
    assert_eq!(decode(png.get_ref(), &mut budget).err(), Some(OVER));
    assert_eq!(budget, 32_000_000, "a picture never decoded was charged");
}

#[test]
fn black_ink_on_white_table_fill_has_contrast_in_both_themes() {
    ensure_test_fonts();
    let mut edit = nosos_core::edit::EditSession::new_blank(false);
    edit.insert_table(0, 1, 1).unwrap();
    edit.set_cell_text(1, 0, 0, "Black ink").unwrap();
    let mut doc = edit.document().clone();
    let nosos_core::Block::Table(rows) = &mut doc.blocks[1] else {
        panic!()
    };
    let cell = &mut rows[0][0];
    cell.fill = Some([255; 3]);
    cell.sides = [None; 4];
    cell.paragraphs[0].runs[0].format.color = Some([0; 3]);
    let page = nosos_core::layout(&doc).unwrap().remove(0);
    let cancel = AtomicBool::new(false);
    let draw = |dark| render_paper(&page, 2., &cancel, dark).unwrap().pixmap;
    let light = draw(false);
    let dark = draw(true);
    // No borders or other content on this page. Only ink can produce dark pixels.
    for map in [&light, &dark] {
        assert!(map.pixels().iter().filter(|p| p.red() < 64).count() > 50);
        assert!(map.pixels().iter().filter(|p| p.red() == 255).count() > map.pixels().len() / 2);
    }
    assert!(light.data() == dark.data());
}

#[test]
fn solid_tab_leader_uses_highlight_contrast_only_on_display() {
    ensure_test_fonts();
    let edit = nosos_core::edit::EditSession::new_blank(false);
    let mut page = nosos_core::layout(edit.document()).unwrap().remove(0);
    page.width = 32.;
    page.height = 16.;
    page.items = vec![
        Item::Highlight(
            Rect {
                x: 0.,
                y: 0.,
                w: 32.,
                h: 16.,
            },
            [0; 3],
        ),
        Item::Leader(2.0..30.0, 8., nosos_text::TabLeader::Solid, [0; 3]),
    ];
    let stop = AtomicBool::new(false);
    let display = render_display(&page, 4., &stop, [45; 3], |c, _| c, |c, _| c).unwrap();
    let paper = render_checked(&page, 4., &stop).unwrap();
    assert!(display.pixmap.pixel(64, 32).unwrap().red() > 200);
    assert_eq!(paper.pixmap.pixel(64, 32).unwrap().red(), 0);
}

#[cfg(test)]
mod dark_page {
    use super::{contrast, dark_shading, readable, Color};

    const PAGES: [Color; 3] = [[57, 58, 60], [52, 61, 72], [64, 58, 55]];

    #[test]
    fn a_strong_fill_stays_stronger_than_a_light_one() {
        let sets: [&[Color]; 4] = [
            // A blue table: its bands, its lines, its header, and a deep one.
            &[
                [234, 241, 244],
                [208, 227, 236],
                [127, 175, 191],
                [47, 111, 143],
                [31, 59, 77],
            ],
            &[[216, 230, 234], [62, 124, 116]],
            &[[255, 242, 204], [255, 192, 0], [197, 90, 17]],
            &[[242; 3], [191; 3], [127; 3], [64; 3], [0; 3]],
        ];
        for page in PAGES {
            for set in sets {
                let out: Vec<f32> = set
                    .iter()
                    .map(|c| contrast(dark_shading(page, *c), page))
                    .collect();
                for w in out.windows(2) {
                    assert!(w[1] > w[0] + 0.03, "{page:?} {set:?} {out:?}");
                }
                assert!(out[0] > 1.03 && out[out.len() - 1] < 2.05, "{out:?}");
            }
            let [band, header] =
                [[208, 227, 236], [47, 111, 143]].map(|c| contrast(dark_shading(page, c), page));
            assert!(header > band + 0.3);
        }
    }

    #[test]
    fn text_on_every_fill_can_be_read() {
        for page in PAGES {
            for i in 0..512u16 {
                let part = |n: u16| ((i >> n & 7) * 36) as u8;
                let ground = dark_shading(page, [part(0), part(3), part(6)]);
                for ink in [[233, 230, 223], [160, 200, 230], [150, 120, 90]] {
                    let out = readable(ink, ground);
                    assert!(contrast(out, ground) >= 4.5, "{ground:?} {ink:?} {out:?}");
                }
            }
        }
    }
}
