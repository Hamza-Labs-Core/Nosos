// SPDX-License-Identifier: MPL-2.0
//! The parts of DOCX numbering kept for saving as they were read: list level
//! properties, abstract list properties and picture bullets. Level and list
//! properties are rebuilt from an allow-list, in schema order, so a model built
//! by hand can put only known WordprocessingML back into a file.
use crate::{PictureBullet, PictureImage};
use roxmltree::Node;

pub(crate) const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub(crate) const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The level properties kept from the source, in schema order. Start, number
/// format, restart, legal numbering and label text are saved from the model.
pub(crate) const BEFORE_TEXT: [&str; 2] = ["pStyle", "suff"];
pub(crate) const AFTER_TEXT: [&str; 5] = ["lvlPicBulletId", "legacy", "lvlJc", "pPr", "rPr"];
/// The abstract list's properties before its levels, in schema order.
pub(crate) const HEAD: [&str; 6] = [
    "nsid",
    "multiLevelType",
    "tmpl",
    "name",
    "styleLink",
    "numStyleLink",
];
/// Paragraph formatting a level may carry, in schema order: no paragraph
/// style, numbering, section or revision.
const PARAGRAPH: [&str; 27] = [
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "widowControl",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "outlineLvl",
];
/// Run formatting a level's label may carry, in schema order: no character
/// style or revision.
const RUN: [&str; 38] = [
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
];
const BORDERS: [&str; 6] = ["top", "left", "bottom", "right", "between", "bar"];

fn is_w(n: Node<'_, '_>, tag: &str) -> bool {
    n.is_element() && n.tag_name().namespace() == Some(W_NS) && n.tag_name().name() == tag
}
fn w_child<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is_w(*c, tag))
}
pub(crate) fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

/// One kept element, from the most specific of `sources` that has it: its
/// WordprocessingML attributes and, for paragraph and run formatting, each
/// allowed property from the first source that sets it.
fn element(tag: &str, sources: &[Node<'_, '_>], out: &mut String) {
    let Some(&first) = sources.first() else {
        return;
    };
    let mut inner = String::new();
    let container = match tag {
        "pPr" => {
            merged(&PARAGRAPH, sources, &mut inner);
            true
        }
        "rPr" => {
            merged(&RUN, sources, &mut inner);
            true
        }
        "pBdr" => {
            merged(&BORDERS, sources, &mut inner);
            true
        }
        "tabs" => {
            for tab in first.children().filter(|c| is_w(*c, "tab")).take(64) {
                element("tab", &[tab], &mut inner);
            }
            true
        }
        _ => false,
    };
    if container && inner.is_empty() {
        return;
    }
    out.push_str("<w:");
    out.push_str(tag);
    for a in first.attributes().filter(|a| a.namespace() == Some(W_NS)) {
        out.push_str(" w:");
        out.push_str(a.name());
        out.push_str("=\"");
        escape(a.value(), out);
        out.push('"');
    }
    if inner.is_empty() {
        out.push_str("/>");
    } else {
        out.push('>');
        out.push_str(&inner);
        out.push_str("</w:");
        out.push_str(tag);
        out.push('>');
    }
}
fn merged(tags: &[&str], sources: &[Node<'_, '_>], out: &mut String) {
    for tag in tags {
        let found: Vec<_> = sources.iter().filter_map(|s| w_child(*s, tag)).collect();
        element(tag, &found, out);
    }
}

/// A level's kept properties, before and after its label text, each from the
/// first of `levels` (an override's level, then the abstract list's) that has it.
pub(crate) fn level_xml(levels: &[Node<'_, '_>]) -> (String, String) {
    let (mut before, mut after) = (String::new(), String::new());
    merged(&BEFORE_TEXT, levels, &mut before);
    merged(&AFTER_TEXT, levels, &mut after);
    (before, after)
}
/// An abstract list's kept properties before its levels.
pub(crate) fn head_xml(abstract_num: Node<'_, '_>) -> String {
    let mut out = String::new();
    merged(&HEAD, &[abstract_num], &mut out);
    out
}
/// Kept XML rebuilt for saving, one piece per allowed tag in `tags`, each at
/// most once and only as the allow-list has it. XML that does not parse keeps
/// nothing.
pub(crate) fn rebuilt(xml: &str, tags: &[&str]) -> Vec<String> {
    let mut pieces = vec![String::new(); tags.len()];
    if xml.is_empty() {
        return pieces;
    }
    let wrapped = format!("<w:kept xmlns:w=\"{W_NS}\">{xml}</w:kept>");
    let Ok(tree) = roxmltree::Document::parse(&wrapped) else {
        return pieces;
    };
    let root = tree.root_element();
    for (tag, piece) in tags.iter().zip(&mut pieces) {
        if let Some(found) = w_child(root, tag) {
            element(tag, &[found], piece);
        }
    }
    pieces
}

/// Use typed level properties for new or edited definitions without emitting
/// duplicates alongside retained properties. Preserve start/end spellings.
pub(crate) fn marker_properties(level: &crate::ListLevel, after: &mut [String]) {
    use crate::MarkerAlignment;
    let jc = &mut after[2];
    let wanted = match level.alignment {
        MarkerAlignment::Start if jc.is_empty() => None,
        MarkerAlignment::Start if jc.contains("\"start\"") => Some("start"),
        MarkerAlignment::Start => Some("left"),
        MarkerAlignment::Center => Some("center"),
        MarkerAlignment::End if jc.contains("\"end\"") => Some("end"),
        MarkerAlignment::End => Some("right"),
    };
    if let Some(value) = wanted {
        *jc = format!(r#"<w:lvlJc w:val="{value}"/>"#);
    }
    if let Some(scale) = level.text_scale {
        let inner = after[4]
            .split_once('>')
            .and_then(|(_, s)| s.strip_suffix("</w:rPr>"))
            .unwrap_or_default();
        let mut pieces = rebuilt(inner, &RUN);
        if let Some(index) = RUN.iter().position(|name| *name == "w") {
            pieces[index] = format!(r#"<w:w w:val="{}"/>"#, scale.clamp(1, 600));
        }
        after[4] = format!("<w:rPr>{}</w:rPr>", pieces.concat());
    }
}

fn ncname(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}
/// The content type an image is saved with, by its file extension.
pub(crate) fn image_type(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "emf" => "image/x-emf",
        "wmf" => "image/x-wmf",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}
/// A package path an image may be saved at: a file of a known image type
/// directly in `word/media/`.
pub(crate) fn media_path(path: &str) -> bool {
    path.strip_prefix("word/media/")
        .is_some_and(|name| ncname(name) && image_type(name).is_some())
}

/// The picture bullets of a numbering part, with the images its relationships
/// name. A bullet whose images are missing, outside the package or of an unknown
/// type is left out, and its levels draw a plain bullet.
pub(crate) fn picture_bullets(
    numbering: Node<'_, '_>,
    rels: Option<Node<'_, '_>>,
    parts: &crate::package::Parts,
) -> Vec<PictureBullet> {
    let input = numbering.document().input_text();
    let mut out = vec![];
    'bullets: for bullet in numbering
        .children()
        .filter(|c| is_w(*c, "numPicBullet"))
        .take(256)
    {
        let Some(id) = bullet.attribute((W_NS, "numPicBulletId")) else {
            continue;
        };
        let mut namespaces = vec![];
        for ns in bullet.namespaces() {
            let prefix = ns.name().unwrap_or("");
            match prefix {
                "xml" => continue,
                "w" if ns.uri() == W_NS => continue,
                "w" | "xmlns" => continue 'bullets,
                _ => namespaces.push((prefix.into(), ns.uri().into())),
            }
        }
        let mut images: Vec<PictureImage> = vec![];
        for rid in bullet
            .descendants()
            .flat_map(|d| d.attributes())
            .filter(|a| a.namespace() == Some(R_NS))
            .map(|a| a.value())
        {
            if images.iter().any(|image| &*image.rel == rid) {
                continue;
            }
            let Some(rel) = rels.and_then(|rels| {
                rels.children().find(|r| {
                    r.tag_name().name() == "Relationship" && r.attribute("Id") == Some(rid)
                })
            }) else {
                continue 'bullets;
            };
            let target = rel.attribute("Target").unwrap_or("");
            let path = match target.strip_prefix('/') {
                Some(path) => path.to_string(),
                None => format!("word/{target}"),
            };
            let image = rel.attribute("Type").unwrap_or("").ends_with("/image")
                && !rel
                    .attribute("TargetMode")
                    .unwrap_or("")
                    .eq_ignore_ascii_case("External");
            match parts.get(&path) {
                Some(bytes) if image && media_path(&path) && ncname(rid) => {
                    images.push(PictureImage {
                        rel: rid.into(),
                        path: path.into(),
                        bytes: bytes.clone(),
                    })
                }
                _ => continue 'bullets,
            }
        }
        out.push(PictureBullet {
            id: id.into(),
            xml: input[bullet.range()].into(),
            namespaces,
            images,
        });
    }
    out
}

/// A picture bullet's XML for saving, while it is still one `w:numPicBullet`
/// with the id it claims, whose relationships are all its own images, under
/// the namespace declarations `declared` holds (the `w` one included).
pub(crate) fn picture_xml(bullet: &PictureBullet, declared: &str) -> Option<String> {
    if bullet.id.is_empty() || bullet.id.len() > 9 || !bullet.id.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let wrapped = format!("<w:numbering {declared}>{}</w:numbering>", bullet.xml);
    let tree = roxmltree::Document::parse(&wrapped).ok()?;
    let root = tree.root_element();
    let mut children = root
        .children()
        .filter(|c| !c.is_text() || !c.text().unwrap_or("").trim().is_empty());
    let only = children.next()?;
    if children.next().is_some()
        || !is_w(only, "numPicBullet")
        || only.attribute((W_NS, "numPicBulletId")) != Some(&*bullet.id)
    {
        return None;
    }
    let own = only
        .descendants()
        .flat_map(|d| d.attributes())
        .filter(|a| a.namespace() == Some(R_NS))
        .all(|a| bullet.images.iter().any(|image| &*image.rel == a.value()));
    own.then(|| bullet.xml.to_string())
}
/// Whether a namespace a picture bullet declares can go on the numbering root.
pub(crate) fn declarable(prefix: &str, uri: &str) -> bool {
    (prefix.is_empty() || (ncname(prefix) && !matches!(prefix, "w" | "xml" | "xmlns")))
        && !uri.is_empty()
        && uri.len() <= 512
}
