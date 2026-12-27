// SPDX-License-Identifier: MPL-2.0
//! Common screen and print sampler. Rotation is about the centre of the
//! cropped frame, so neither a corner nor the border is clipped at 45 degrees.
use super::*;
use nosos_core::artwork::{Effects, Recolor};
use std::sync::Arc;

fn tone(rgb: Color, fx: &Effects) -> Color {
    let v = rgb.map(|n| {
        ((n as f32 - 127.5) * (1. + fx.contrast as f32 / 100000.)
            + 127.5
            + 255. * fx.brightness as f32 / 100000.)
            .clamp(0., 255.)
    });
    let y = (0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2]) / 255.;
    let (a, b) = match fx.recolor {
        Recolor::Original => return v.map(|n| n as u8),
        Recolor::Gray => ([0; 3], [255; 3]),
        Recolor::Sepia => ([58, 35, 17], [255, 241, 197]),
        Recolor::Washout => ([185; 3], [255; 3]),
        Recolor::Duotone(a, b) => (a, b),
    };
    std::array::from_fn(|i| (a[i] as f32 * (1. - y) + b[i] as f32 * y).round() as u8)
}
pub fn adjusted(
    data: &Arc<[u8]>,
    fx: &Effects,
    r: Rect,
    scale: f32,
    remaining: &mut u64,
) -> Result<(Rect, Pixmap)> {
    let (sin, cos) = (fx.rotation as f32 / 60000.).to_radians().sin_cos();
    let w = r.w * cos.abs() + r.h * sin.abs();
    let h = r.h * cos.abs() + r.w * sin.abs();
    let bounds = Rect {
        x: r.x + (r.w - w) / 2.,
        y: r.y + (r.h - h) / 2.,
        w,
        h,
    };
    let scale = scale.min(4096. / w.max(h));
    let (width, height) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
    *remaining = remaining
        .checked_sub(u64::from(width) * u64::from(height))
        .ok_or(OVER)?;
    let image = match vector_size(data, r.w * scale, r.h * scale) {
        Some(size) => Arc::new(vector_picture(data, size, remaining)?),
        None => bitmaps::bitmap(data, remaining)?,
    };
    let mut out = Pixmap::new(width, height).ok_or(OVER)?;
    let [l, t, right, bottom] = fx.crop.map(|n| n as f32 / 100000.);
    let radius = if fx.rounded { r.w.min(r.h) / 7. } else { 0. };
    for (i, px) in out.pixels_mut().iter_mut().enumerate() {
        let x = ((i as u32 % width) as f32 + 0.5) * w / width as f32 - w / 2.;
        let y = ((i as u32 / width) as f32 + 0.5) * h / height as f32 - h / 2.;
        let (u, v) = (x * cos + y * sin, y * cos - x * sin);
        let dx = u.abs() - r.w / 2. + radius;
        let dy = v.abs() - r.h / 2. + radius;
        let distance = radius - dx.max(0.).hypot(dy.max(0.)) - dx.max(dy).min(0.);
        if distance < 0. {
            continue;
        }
        if let Some(([r, g, b], _)) = fx.border.filter(|(_, width)| distance < *width) {
            *px = tiny_skia::ColorU8::from_rgba(r, g, b, 255).premultiply();
            continue;
        }
        let sx = l + (u / r.w + 0.5) * (1. - l - right);
        let sy = t + (v / r.h + 0.5) * (1. - t - bottom);
        if !(0. ..1.).contains(&sx) || !(0. ..1.).contains(&sy) {
            continue;
        }
        let Some(pixel) = image.pixel(
            (sx * image.width() as f32) as u32,
            (sy * image.height() as f32) as u32,
        ) else {
            continue;
        };
        let pixel = pixel.demultiply();
        let [r, g, b] = tone([pixel.red(), pixel.green(), pixel.blue()], fx);
        *px = tiny_skia::ColorU8::from_rgba(r, g, b, pixel.alpha()).premultiply();
    }
    Ok((bounds, out))
}

#[test]
fn crop_then_rotate_uses_the_original_right_half() {
    let mut image = image::RgbImage::from_pixel(20, 10, image::Rgb([255, 0, 0]));
    for x in 10..20 {
        for y in 0..10 {
            image.put_pixel(x, y, image::Rgb([0, 255, 0]))
        }
    }
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    let source = Arc::from(out.into_inner());
    let fx = Effects {
        crop: [50000, 0, 0, 0],
        rotation: 5400000,
        rounded: true,
        border: Some(([0, 0, 255], 1.)),
        ..Default::default()
    };
    let (rect, map) = adjusted(
        &source,
        &fx,
        Rect {
            x: 0.,
            y: 0.,
            w: 20.,
            h: 10.,
        },
        2.,
        &mut 10000,
    )
    .unwrap();
    assert!((rect.w - 10.).abs() < 0.01);
    assert_eq!(map.pixel(10, 20).unwrap().green(), 255);
    assert_eq!(map.pixel(0, 20).unwrap().blue(), 255);
    assert_eq!(map.pixel(0, 0).unwrap().alpha(), 0);
}
