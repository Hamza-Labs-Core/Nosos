// SPDX-License-Identifier: MPL-2.0
//! Pictures as WordprocessingML writes them: new ones, and changes to the
//! ones a file has. What a change does not touch stays as it was written.
use crate::{write::escape_xml_attr, Picture, Side};
use crate::{AnchorRef, Float, WrapMode, WrapSide};
use roxmltree::Node;
use std::{fmt::Write as _, ops::Range};

const EMU: f32 = 12700.;
/// The space between a picture and the text beside it, in points.
pub(crate) const GAP: f32 = 9.;

/// The file extension and the content type of a picture this app can put in
/// a document.
pub(crate) fn kind(data: &[u8]) -> Option<(&'static str, &'static str)> {
    Some(match data {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => ("png", "image/png"),
        [0xff, 0xd8, 0xff, ..] => ("jpeg", "image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => ("gif", "image/gif"),
        [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => ("bmp", "image/bmp"),
        [0xd7, 0xcd, 0xc6, 0x9a, ..] | [1 | 2, 0, 9, 0, ..] => ("wmf", "image/x-wmf"),
        _ if data.get(40..44) == Some(b" EMF") => ("emf", "image/x-emf"),
        _ if data[..data.len().min(1024)]
            .windows(4)
            .any(|w| w == b"<svg") =>
        {
            ("svg", "image/svg+xml")
        }
        _ => return None,
    })
}

/// The width and the height of a picture in pixels, if its first bytes say.
pub(crate) fn pixels(data: &[u8]) -> Option<[f32; 2]> {
    let big = |at: usize| {
        let bytes = data.get(at..at + 4)?;
        Some(u32::from_be_bytes(bytes.try_into().ok()?))
    };
    let short = |at: usize| {
        Some(u32::from(u16::from_be_bytes([
            *data.get(at)?,
            *data.get(at + 1)?,
        ])))
    };
    let (width, height) = match kind(data)?.0 {
        "png" => (big(16)?, big(20)?),
        "gif" => (short(6)?.swap_bytes() >> 16, short(8)?.swap_bytes() >> 16),
        "bmp" => (
            big(18)?.swap_bytes(),
            // A picture that is stored from the top has a height below zero.
            (big(22)?.swap_bytes() as i32).unsigned_abs(),
        ),
        "jpeg" => {
            let mut at = 2;
            loop {
                let [0xff, mark] = *data.get(at..at + 2)? else {
                    return None;
                };
                match mark {
                    0xff => at += 1,
                    // Where the picture is described, but not its tables.
                    0xc0..=0xcf if !matches!(mark, 0xc4 | 0xc8 | 0xcc) => {
                        break (short(at + 7)?, short(at + 5)?)
                    }
                    _ => at += 2 + short(at + 2)? as usize,
                }
            }
        }
        _ => return None,
    };
    (width > 0 && height > 0).then_some([width as f32, height as f32])
}

fn emu(points: f32) -> i64 {
    ((points.clamp(0.1, 100_000.) * EMU).round() as i64).max(1)
}

/// The namespaces of drawings and of relationships.
struct Names {
    wp: &'static str,
    a: &'static str,
    pic: &'static str,
    r: &'static str,
}
fn names(strict: bool) -> Names {
    if strict {
        Names {
            wp: "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing",
            a: "http://purl.oclc.org/ooxml/drawingml/main",
            pic: "http://purl.oclc.org/ooxml/drawingml/picture",
            r: "http://purl.oclc.org/ooxml/officeDocument/relationships",
        }
    } else {
        Names {
            wp: "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
            a: "http://schemas.openxmlformats.org/drawingml/2006/main",
            pic: "http://schemas.openxmlformats.org/drawingml/2006/picture",
            r: "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
        }
    }
}

/// The start of a picture's container, up to its size. `p` is the prefix of
/// its elements, with the colon.
fn container(p: &str, declared: &str, picture: &Picture) -> String {
    if let Some(fl) = &picture.floating {
        let [t, r, b, l] = fl.distance.map(|d| (d * EMU).round() as i64);
        let z = fl.z;
        let behind = u8::from(fl.behind);
        let [h, v] = positions(p, picture, fl);
        return format!(
            r#"<{p}anchor{declared} distT="{t}" distR="{r}" distB="{b}" distL="{l}" relativeHeight="{z}" behindDoc="{behind}" simplePos="0" layoutInCell="1" locked="0" allowOverlap="1"><{p}simplePos x="0" y="0"/>{h}{v}"#
        );
    }
    let Some(side) = picture.side else {
        return format!("<{p}inline{declared} distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">");
    };
    let gap = emu(GAP);
    let side = match side {
        Side::Left => "left",
        Side::Right => "right",
    };
    let down = picture.anchor.map_or(0., |[_, y]| y);
    let down = (down.clamp(0., 100_000.) * EMU).round() as i64;
    format!(
        "<{p}anchor{declared} distT=\"0\" distB=\"0\" distL=\"{gap}\" distR=\"{gap}\" \
         simplePos=\"0\" relativeHeight=\"251658240\" behindDoc=\"0\" locked=\"0\" \
         layoutInCell=\"1\" allowOverlap=\"1\"><{p}simplePos x=\"0\" y=\"0\"/>\
         <{p}positionH relativeFrom=\"column\"><{p}align>{side}</{p}align></{p}positionH>\
         <{p}positionV relativeFrom=\"paragraph\"><{p}posOffset>{down}</{p}posOffset>\
         </{p}positionV>"
    )
}
fn positions(p: &str, picture: &Picture, fl: &Float) -> [String; 2] {
    let xy = picture.anchor.unwrap_or_default();
    [0, 1].map(|i| {
        let dir = ["positionH", "positionV"][i];
        let base = match [fl.horizontal, fl.vertical][i] {
            AnchorRef::Line => "line",
            AnchorRef::Page => "page",
            AnchorRef::Margin => "margin",
            AnchorRef::Paragraph => ["column", "paragraph"][i],
        };
        let value = if let Some(a) = &fl.align[i] {
            let mut safe = String::new();
            escape_xml_attr(a, &mut safe);
            format!("<{p}align>{safe}</{p}align>")
        } else {
            let offset = (xy[i] * EMU).round() as i64;
            format!("<{p}posOffset>{offset}</{p}posOffset>")
        };
        format!(r#"<{p}{dir} relativeFrom="{base}">{value}</{p}{dir}>"#)
    })
}

fn wrap(p: &str, picture: &Picture) -> String {
    if let Some(fl) = &picture.floating {
        let side = match fl.text {
            WrapSide::Both => "bothSides",
            WrapSide::Largest => "largest",
            WrapSide::Left => "left",
            WrapSide::Right => "right",
        };
        let tag = match fl.wrap {
            WrapMode::None => return format!("<{p}wrapNone/>"),
            WrapMode::TopAndBottom => return format!("<{p}wrapTopAndBottom/>"),
            WrapMode::Square => return format!(r#"<{p}wrapSquare wrapText="{side}"/>"#),
            WrapMode::Tight => "wrapTight",
            WrapMode::Through => "wrapThrough",
        };
        let mut out = format!(r#"<{p}{tag} wrapText="{side}"><{p}wrapPolygon edited="1">"#);
        let rect = [[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0., 0.]];
        let points: &[[f32; 2]] = if fl.polygon.len() < 3 {
            &rect[..]
        } else {
            &fl.polygon
        };
        for (i, point) in points.iter().enumerate() {
            let node = if i == 0 { "start" } else { "lineTo" };
            let [x, y] = point.map(|n| (n * 21600.).round() as i64);
            let _ = write!(out, r#"<{p}{node} x="{x}" y="{y}"/>"#);
        }
        return format!("{out}</{p}wrapPolygon></{p}{tag}>");
    }
    match picture.side {
        Some(_) => format!("<{p}wrapSquare wrapText=\"bothSides\"/>"),
        None => String::new(),
    }
}

/// A new picture, for the inside of a run.
pub(crate) fn new(picture: &Picture, relationship: &str, id: u32, strict: bool) -> String {
    let Names { wp, a, pic, r } = names(strict);
    let (w, h) = (emu(picture.width), emu(picture.height));
    let mut alt = String::new();
    escape_xml_attr(&picture.alt, &mut alt);
    let tag = if picture.side.is_some() || picture.floating.is_some() {
        "anchor"
    } else {
        "inline"
    };
    let ink = matches!(
        picture.art.as_deref(),
        Some(crate::artwork::Artwork::Ink(_))
    );
    let data=picture.art.as_deref().and_then(|art|crate::artwork::graphic_data(art,relationship,w,h,r)).unwrap_or_else(||{
        let rel=if ink{format!("{relationship}Svg")}else{relationship.to_string()};
        let fx=&picture.effects;
        let (blip,crop,frame,rotation)=(fx.blip(),fx.crop_xml(),fx.frame(),fx.rotation);
        format!(r#"<a:graphicData uri="{pic}"><pic:pic xmlns:pic="{pic}"><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip xmlns:r="{r}" r:embed="{rel}">{blip}</a:blip>{crop}<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm rot="{rotation}"><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm>{frame}</pic:spPr></pic:pic></a:graphicData>"#)
    });
    let open = container("wp:", &format!(r#" xmlns:wp="{wp}""#), picture);
    let wrap = wrap("wp:", picture);
    let drawing = format!(
        r#"<w:drawing>{open}<wp:extent cx="{w}" cy="{h}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{wrap}<wp:docPr id="{id}" name="Picture {id}" descr="{alt}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks xmlns:a="{a}" noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic xmlns:a="{a}">{data}</a:graphic></wp:{tag}></w:drawing>"#
    );
    if ink {
        crate::artwork::ink_choice(relationship, r, &drawing, &data, w, h)
    } else {
        drawing
    }
}

fn child<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.tag_name().name() == tag)
}
fn only<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    let mut all = n.descendants().filter(|c| c.tag_name().name() == tag);
    all.next().filter(|_| all.next().is_none())
}

/// Whether this `w:drawing` is one plain picture, which [`changed`] can write
/// anew. A group, a diagram or a drawing with a fallback is not.
pub(crate) fn plain(drawing: Node<'_, '_>) -> bool {
    let holder = child(drawing, "inline").or_else(|| child(drawing, "anchor"));
    let graphic = holder.and_then(|h| child(h, "graphic"));
    let picture = graphic
        .and_then(|g| child(g, "graphicData"))
        .and_then(|d| child(d, "pic"));
    drawing.tag_name().name() == "drawing"
        && drawing.children().filter(|c| c.is_element()).count() == 1
        && !drawing
            .ancestors()
            .any(|a| a.tag_name().name() == "AlternateContent")
        && holder.is_some_and(|h| child(h, "extent").is_some() && child(h, "docPr").is_some())
        && picture.is_some_and(|p| {
            only(p, "blip").is_some_and(|b| {
                b.attributes()
                    .any(|a| a.name() == "embed" && !a.value().is_empty())
                    && b.attributes().all(|a| a.name() != "link")
            }) && child(p, "spPr").is_some()
        })
}

/// Whether only a part of the image is shown.
pub(crate) fn cropped(drawing: Node<'_, '_>) -> bool {
    drawing
        .descendants()
        .filter(|n| n.tag_name().name() == "srcRect")
        .flat_map(|n| n.attributes())
        .any(|a| !matches!(a.value().trim(), "" | "0" | "0%"))
}

/// Where a picture that text wraps beside stands: at which side, and how far
/// below the top of its paragraph.
pub(crate) fn side(drawing: Node<'_, '_>) -> Option<(Side, f32)> {
    let anchor = child(drawing, "anchor")?;
    ["wrapSquare", "wrapTight", "wrapThrough"]
        .iter()
        .find_map(|w| child(anchor, w))?;
    let (across, down) = (child(anchor, "positionH")?, child(anchor, "positionV")?);
    let from = |n: Node<'_, '_>| n.attribute("relativeFrom").unwrap_or_default().to_owned();
    if !matches!(from(across).as_str(), "column" | "margin") || from(down) != "paragraph" {
        return None;
    }
    let side = match child(across, "align")?.text()?.trim() {
        "left" => Side::Left,
        "right" => Side::Right,
        _ => return None,
    };
    let offset = child(down, "posOffset")?
        .text()?
        .trim()
        .parse::<f32>()
        .ok()?;
    let offset = offset / EMU;
    (0. ..=1000.).contains(&offset).then_some((side, offset))
}

/// The name of an element as it is written, and its prefix with the colon.
fn written<'r>(raw: &'r str, n: Node<'_, '_>) -> (&'r str, &'r str) {
    let name = raw[n.range()].trim_start_matches('<');
    let end = name
        .find(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))
        .unwrap_or(name.len());
    let name = &name[..end];
    (name, name.find(':').map_or("", |at| &name[..at + 1]))
}

/// The namespace declarations in the start tag of an element.
fn declarations(raw: &str) -> String {
    let mut out = String::new();
    let mut reader = quick_xml::Reader::from_str(raw);
    if let Ok(quick_xml::events::Event::Start(tag)) = reader.read_event() {
        for a in tag.attributes().flatten() {
            let key = String::from_utf8_lossy(a.key.as_ref()).into_owned();
            if key == "xmlns" || key.starts_with("xmlns:") {
                let _ = write!(out, " {key}=\"{}\"", String::from_utf8_lossy(&a.value));
            }
        }
    }
    out
}

/// Set an attribute of an element that has no prefix.
fn attribute(raw: &str, n: Node<'_, '_>, key: &str, value: &str) -> (Range<usize>, String) {
    let mut text = String::new();
    escape_xml_attr(value, &mut text);
    match n
        .attributes()
        .find(|a| a.name() == key && a.namespace().is_none())
    {
        Some(a) => (a.range(), format!("{key}=\"{text}\"")),
        None => {
            let at = n.range().start + 1 + written(raw, n).0.len();
            (at..at, format!(" {key}=\"{text}\""))
        }
    }
}

/// The edits to the source that turn the drawing of `was` into `now`.
/// `relationship` leads to the new image, when that changed.
pub(crate) fn changed(
    raw: &str,
    drawing: Node<'_, '_>,
    was: &Picture,
    now: &Picture,
    relationship: Option<&str>,
    strict: bool,
) -> Option<Vec<(Range<usize>, String)>> {
    let holder = child(drawing, "inline").or_else(|| child(drawing, "anchor"))?;
    let extent = child(holder, "extent")?;
    let about = child(holder, "docPr")?;
    let graphic = child(holder, "graphic")?;
    let picture = only(graphic, "pic")
        .or_else(|| only(graphic, "wsp"))
        .or_else(|| only(graphic, "relIds"))
        .or_else(|| only(graphic, "chart"))?;
    let mut edits = vec![];
    if (was.width, was.height) != (now.width, now.height) {
        let mut sizes = vec![extent];
        sizes.extend(
            child(picture, "spPr")
                .and_then(|p| child(p, "xfrm"))
                .and_then(|x| child(x, "ext")),
        );
        for size in sizes {
            for (key, by, whole) in [
                ("cx", now.width / was.width, now.width),
                ("cy", now.height / was.height, now.height),
            ] {
                // A turned picture has another size inside its frame.
                let old = size.attribute(key).and_then(|v| v.parse::<f64>().ok());
                let new = match old.filter(|v| *v > 0. && size != extent) {
                    Some(old) => ((old * f64::from(by)).round() as i64).max(1),
                    None => emu(whole),
                };
                edits.push(attribute(raw, size, key, &new.to_string()))
            }
        }
    }
    if was.alt != now.alt {
        edits.push(attribute(raw, about, "descr", &now.alt))
    }
    if let Some(id) = relationship {
        let blip = only(picture, "blip")?;
        // What was inside, such as a drawing of the old picture in another
        // format, and the crop, were about the old picture.
        edits.push((
            blip.range(),
            format!(
                "<{} xmlns:r=\"{}\" r:embed=\"{id}\"/>",
                written(raw, blip).0,
                names(strict).r
            ),
        ));
        if let Some(crop) = blip.parent().and_then(|p| child(p, "srcRect")) {
            edits.push((crop.range(), String::new()))
        }
    }
    if let (Some(old), Some(fl)) = (&was.floating, &now.floating) {
        let (_, p) = written(raw, holder);
        if old.z != fl.z {
            edits.push(attribute(raw, holder, "relativeHeight", &fl.z.to_string()))
        }
        if old.behind != fl.behind {
            edits.push(attribute(
                raw,
                holder,
                "behindDoc",
                if fl.behind { "1" } else { "0" },
            ))
        }
        if old.wrap != fl.wrap || old.text != fl.text || old.polygon != fl.polygon {
            let node = holder
                .children()
                .find(|n| n.tag_name().name().starts_with("wrap"))?;
            edits.push((node.range(), wrap(p, now)));
        }
        if was.anchor != now.anchor
            || old.align != fl.align
            || old.horizontal != fl.horizontal
            || old.vertical != fl.vertical
        {
            edits.push(attribute(raw, holder, "simplePos", "0"));
            for (key, value) in ["positionH", "positionV"]
                .into_iter()
                .zip(positions(p, now, fl))
            {
                edits.push((child(holder, key)?.range(), value));
            }
        }
    } else if was.side != now.side || was.anchor != now.anchor || was.floating != now.floating {
        let (name, p) = written(raw, holder);
        let range = holder.range();
        let head = container(p, &declarations(&raw[range.clone()]), now);
        let tag = if now.side.is_some() || now.floating.is_some() {
            "anchor"
        } else {
            "inline"
        };
        edits.push((range.start..extent.range().start, head));
        let before = child(holder, "effectExtent").unwrap_or(extent).range().end;
        edits.push((before..about.range().start, wrap(p, now)));
        debug_assert!(raw[range.clone()].ends_with('>') && !name.is_empty());
        edits.push((graphic.range().end..range.end, format!("</{p}{tag}>")));
    }
    Some(edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAWING: &str = "<w:drawing xmlns:w=\"w\" xmlns:wp=\"p\" xmlns:a=\"a\" xmlns:r=\"r\">\
        <wp:inline xmlns:x='q' distT=\"1\" x:id=\"5\"><wp:extent cx=\"127000\" cy=\"254000\"/>\
        <wp:effectExtent l=\"0\"/><wp:docPr id=\"4\" name=\"n\"/><a:graphic><a:graphicData>\
        <pic:pic xmlns:pic=\"c\"><pic:blipFill><a:blip r:embed=\"rId4\"><a:lum/></a:blip>\
        <a:srcRect l=\"5\"/></pic:blipFill><pic:spPr><a:xfrm><a:ext cx=\"254000\" cy=\"127000\"/>\
        </a:xfrm></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>";

    fn edited(now: impl FnOnce(&mut Picture), relationship: Option<&str>) -> String {
        let tree = roxmltree::Document::parse(DRAWING).unwrap();
        assert!(plain(tree.root_element()) && cropped(tree.root_element()));
        let was = Picture {
            width: 10.,
            height: 20.,
            ..Default::default()
        };
        let mut next = was.clone();
        now(&mut next);
        let edits = changed(
            DRAWING,
            tree.root_element(),
            &was,
            &next,
            relationship,
            false,
        );
        let out = crate::patch::splice(DRAWING, edits.unwrap());
        roxmltree::Document::parse(&out).expect("well-formed");
        out
    }

    #[test]
    fn a_change_touches_only_what_it_is_about() {
        assert_eq!(edited(|_| (), None), DRAWING);
        let out = edited(|p| (p.width, p.height) = (20., 40.), None);
        assert!(
            out.contains("<wp:extent cx=\"254000\" cy=\"508000\"/>"),
            "{out}"
        );
        assert!(
            out.contains("<a:ext cx=\"508000\" cy=\"254000\"/>"),
            "{out}"
        );
        let out = edited(|p| p.alt = "a \"cat\" & <dog>".into(), None);
        let tree = roxmltree::Document::parse(&out).unwrap();
        assert_eq!(
            only(tree.root_element(), "docPr")
                .unwrap()
                .attribute("descr"),
            Some("a \"cat\" & <dog>")
        );
        let out = edited(|_| (), Some("rId9"));
        assert!(out.contains("r:embed=\"rId9\"/></pic:blipFill>"), "{out}");
    }

    #[test]
    fn a_picture_moves_between_the_line_and_the_side() {
        let out = edited(
            |p| (p.side, p.anchor) = (Some(Side::Right), Some([0., 3.])),
            None,
        );
        let tree = roxmltree::Document::parse(&out).unwrap();
        assert_eq!(side(tree.root_element()), Some((Side::Right, 3.)));
        assert!(out.contains("xmlns:x=\"q\""), "{out}");
        assert!(!out.contains("inline"), "{out}");
    }
}
