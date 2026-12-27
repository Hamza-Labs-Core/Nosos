// SPDX-License-Identifier: MPL-2.0
//! Offline vector pictures. Metafiles produce the same bounded SVG scene as
//! native SVG, so the print and screen paths share shaping and compositing.
use crate::{decode, OVER};
use nosos_core::Result;
use resvg::usvg::{self, roxmltree};
use std::sync::{Arc, Mutex};
use tiny_skia::{Pixmap, Transform};
mod meta;

fn xml(data: &[u8]) -> bool {
    data.strip_prefix(&[0xef, 0xbb, 0xbf])
        .unwrap_or(data)
        .iter()
        .take(256)
        .find(|b| !b.is_ascii_whitespace())
        == Some(&b'<')
}

/// None means the normal raster decoder owns this picture.
pub fn vector_size(data: &[u8], w: f32, h: f32) -> Option<(u32, u32)> {
    if !(xml(data)
        || data.get(40..44) == Some(b" EMF")
        || data.starts_with(&[0xd7, 0xcd, 0xc6, 0x9a])
        || matches!(data, [1 | 2, 0, 9, 0, ..]))
    {
        return None;
    }
    let scale = (2048. / w.max(h)).min(1.);
    Some((
        (w * scale).ceil().clamp(1., 2048.) as u32,
        (h * scale).ceil().clamp(1., 2048.) as u32,
    ))
}

/// Draw into a bounded, premultiplied RGBA surface at the requested resolution.
pub fn vector_picture(data: &[u8], (w, h): (u32, u32), remaining: &mut u64) -> Result<Pixmap> {
    if data.len() > 8 << 20 || w == 0 || h == 0 || w.max(h) > 2048 {
        return Err(OVER);
    }
    *remaining = remaining
        .checked_sub(u64::from(w) * u64::from(h))
        .ok_or(OVER)?;
    let scene;
    let svg = if xml(data) {
        std::str::from_utf8(data).map_err(|_| "invalid image")?
    } else {
        scene = meta::read(data).ok_or("invalid image")?;
        &scene
    };
    let doc = roxmltree::Document::parse_with_options(
        svg,
        roxmltree::ParsingOptions {
            nodes_limit: 16384,
            ..Default::default()
        },
    )
    .map_err(|_| "invalid image")?;
    if doc.root_element().tag_name().name() != "svg" {
        return Err("invalid image");
    }
    let mut work = 512 * 1024usize;
    let mut text = 16384usize;
    let mut layers = 0;
    let mut rasters = 0;
    let mut refs = 0;
    let mut ids = std::collections::HashMap::new();
    for n in doc.descendants().filter(|n| n.is_element()) {
        if let Some(id) = n.attribute("id") {
            if ids.insert(id, n).is_some() {
                return Err(OVER);
            }
        }
    }
    for n in doc.descendants() {
        if n.ancestors().take(34).count() > 32 {
            return Err(OVER);
        }
        if n.is_text() {
            text = text
                .checked_sub(n.text().unwrap_or("").trim().len())
                .ok_or(OVER)?;
        }
        // Disallow recursive references, filter surfaces and repeating tiles.
        match n.tag_name().name() {
            "pattern" | "filter" | "mask" | "marker" | "foreignObject" | "script" => {
                return Err(OVER)
            }
            "use" => {
                // Only bounded, local references to leaf geometry can expand.
                refs += 1;
                if refs > 256 {
                    return Err(OVER);
                }
                for a in n.attributes().filter(|a| a.name() == "href") {
                    let target = ids
                        .get(a.value().strip_prefix('#').ok_or(OVER)?)
                        .ok_or(OVER)?;
                    if !matches!(
                        target.tag_name().name(),
                        "path" | "rect" | "polygon" | "polyline" | "circle" | "ellipse" | "line"
                    ) || target.children().any(|c| c.is_element())
                    {
                        return Err(OVER);
                    }
                    work = work.checked_sub(target.range().len()).ok_or(OVER)?;
                }
            }
            "image" => {
                rasters += 1;
                if rasters > 32 {
                    return Err(OVER);
                }
            }
            _ => {}
        }
        for attr in n.attributes() {
            if attr.name() == "clip-path"
                && n.ancestors().any(|a| a.tag_name().name() == "clipPath")
            {
                return Err(OVER);
            }
            if attr.name() == "href" {
                if n.tag_name().name() != "image" && !attr.value().starts_with('#') {
                    return Err(OVER);
                }
                if matches!(
                    n.tag_name().name(),
                    "linearGradient" | "radialGradient" | "clipPath"
                ) {
                    return Err(OVER);
                }
                continue;
            }
            work = work.checked_sub(attr.value().len()).ok_or(OVER)?;
            if attr.name() == "clip-path"
                || attr.name() == "opacity"
                || attr.value().contains("clip-path:")
            {
                layers += 1;
            }
        }
    }
    if layers > 512 {
        return Err(OVER);
    }
    let mut opt = usvg::Options {
        font_family: "Liberation Sans".into(),
        ..Default::default()
    };
    // HarfRust and unicode-bidi in usvg shape whole text/tspan runs. Reuse
    // the document's fonts without scanning the host or loading remote fonts.
    if text < 16384 {
        for family in [
            "Liberation Sans",
            "Noto Naskh Arabic",
            "Carlito",
            "Liberation Serif",
            "Alexandria",
        ] {
            if let Some(face) = nosos_text::Font::resolve(family, false, false).try_face() {
                opt.fontdb_mut()
                    .load_font_data(face.raw_face().data.to_vec());
            }
        }
        opt.fontdb_mut().set_sans_serif_family("Liberation Sans");
        opt.fontdb_mut().set_serif_family("Liberation Serif");
    }
    let budget = Mutex::new(4_194_304);
    opt.image_href_resolver = usvg::ImageHrefResolver {
        resolve_string: Box::new(|_, _| None),
        resolve_data: Box::new(move |_, bytes, _| {
            let mut left = budget.lock().ok()?;
            let map = decode(&bytes, &mut left).ok()?;
            Some(usvg::ImageKind::PNG(Arc::new(map.encode_png().ok()?)))
        }),
    };
    let tree = usvg::Tree::from_xmltree(&doc, &opt).map_err(|_| "invalid image")?;
    let size = tree.size();
    if size.width().max(size.height()) > 1e7 || size.width().min(size.height()) < 0.001 {
        return Err(OVER);
    }
    let scale = [w as f32 / size.width(), h as f32 / size.height()];
    inspect(tree.root(), scale, &mut 128_000_000, 0)?;
    let mut map = Pixmap::new(w, h).ok_or(OVER)?;
    resvg::render(
        &tree,
        Transform::from_scale(w as f32 / size.width(), h as f32 / size.height()),
        &mut map.as_mut(),
    );
    Ok(map)
}

// Charge repeated overpainting and stroke expansion even if the output
// itself is tiny. Bound intermediate layer depth independently of XML depth.
fn inspect(group: &usvg::Group, scale: [f32; 2], left: &mut u64, depth: usize) -> Result<()> {
    if depth > 32 {
        return Err(OVER);
    }
    for node in group.children() {
        let bounds = node.abs_bounding_box();
        let extent = [
            bounds.left() * scale[0],
            bounds.right() * scale[0],
            bounds.top() * scale[1],
            bounds.bottom() * scale[1],
        ];
        if !extent.iter().all(|v| v.abs() <= 1e6) {
            return Err(OVER);
        }
        let area = (bounds.width() * scale[0]).clamp(1., 2048.)
            * (bounds.height() * scale[1]).clamp(1., 2048.);
        *left = left.checked_sub(area as u64).ok_or(OVER)?;
        match node {
            usvg::Node::Group(g) => {
                if let Some(clip) = g.clip_path() {
                    inspect(clip.root(), scale, left, depth + 1)?
                }
                inspect(g, scale, left, depth + 1)?
            }
            usvg::Node::Path(p) => {
                let points = p.data().points();
                if points.len() > 32768
                    || points
                        .iter()
                        .any(|p| !(p.x.abs() <= 1e7 && p.y.abs() <= 1e7))
                {
                    return Err(OVER);
                }
                if let Some(dashes) = p.stroke().and_then(|s| s.dasharray()) {
                    let total = dashes.iter().sum::<f32>();
                    let length = points
                        .windows(2)
                        .map(|p| (p[0].x - p[1].x).abs() + (p[0].y - p[1].y).abs())
                        .sum::<f32>();
                    if total <= 0. || length / total * dashes.len() as f32 > 65536. {
                        return Err(OVER);
                    }
                }
            }
            usvg::Node::Text(t) => inspect(t.flattened(), scale, left, depth + 1)?,
            usvg::Node::Image(_) => {}
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests;
