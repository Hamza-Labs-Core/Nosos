// SPDX-License-Identifier: MPL-2.0
//! Document designs. Change definitions, leaving direct formatting and references intact.
use super::*;

const DRAW: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const BAD: &str = "unsupported document design";
const PALETTES: [[&str; 6]; 3] = [
    ["24559A", "D07527", "53804A", "704C99", "278294", "AB4664"],
    ["146657", "B3532D", "749445", "495D94", "B08D30", "86528A"],
    ["853855", "446A92", "A16C26", "547D68", "785D99", "347F88"],
];
const FONTS: [[&str; 4]; 3] = [
    ["Calibri", "Calibri", "Tahoma", "Arial"],
    [
        "Cambria",
        "Georgia",
        "Traditional Arabic",
        "Traditional Arabic",
    ],
    ["Arial", "Arial", "Arial", "Arial"],
];

pub(crate) fn cover_accent(index: usize) -> crate::Color {
    let rgb = PALETTES[index / 2][index % 2];
    [0, 2, 4].map(|i| u8::from_str_radix(&rgb[i..i + 2], 16).unwrap())
}

fn colours(p: u8) -> String {
    let mut out = format!(r#"<a:clrScheme xmlns:a="{DRAW}" name="Nosos {p}">"#);
    let accents = PALETTES[usize::from(p.max(1) - 1)];
    for (tag, rgb) in [
        "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5",
        "accent6", "hlink", "folHlink",
    ]
    .into_iter()
    .zip(
        ["000000", "FFFFFF", "253348", "EDF1F5"]
            .into_iter()
            .chain(accents)
            .chain([accents[0], accents[3]]),
    ) {
        out.push_str(&format!(r#"<a:{tag}><a:srgbClr val="{rgb}"/></a:{tag}>"#));
    }
    out + "</a:clrScheme>"
}

fn fonts(f: u8, old: Option<Node<'_>>, raw: &str) -> String {
    let faces = FONTS[usize::from(f.max(1) - 1)];
    let mut out = format!(r#"<a:fontScheme xmlns:a="{DRAW}" name="Nosos {f}">"#);
    for (i, tag) in ["majorFont", "minorFont"].into_iter().enumerate() {
        let prev = old.and_then(|n| find(n, tag));
        let arabic = faces[i + 2];
        let latin = faces[i];
        out.push_str(&format!(r#"<a:{tag}><a:latin typeface="{latin}"/>"#));
        out.push_str(
            prev.and_then(|n| find(n, "ea"))
                .map_or(r#"<a:ea typeface=""/>"#, |n| &raw[n.range()]),
        );
        out.push_str(&format!(
            r#"<a:cs typeface="{arabic}"/><a:font script="Arab" typeface="{arabic}"/>"#
        ));
        for n in prev.into_iter().flat_map(|n| n.children()).filter(|n| {
            (name(*n) == "font" && attribute(*n, "script") != "Arab") || name(*n) == "extLst"
        }) {
            out.push_str(&raw[n.range()]);
        }
        out.push_str(&format!("</a:{tag}>"));
    }
    if let Some(ext) = old.and_then(|n| find(n, "extLst")) {
        out.push_str(&raw[ext.range()]);
    }
    out + "</a:fontScheme>"
}

fn theme(data: Option<&[u8]>, p: u8, f: u8) -> Result<String> {
    if let Some(bytes) = data {
        let tree = xml(bytes)?;
        let raw = tree.input_text();
        let elements = find(tree.root_element(), "themeElements").ok_or(BAD)?;
        let mut edits = vec![];
        if p != 0 {
            let node = find(elements, "clrScheme").ok_or(BAD)?;
            let mut scheme = colours(p);
            if let Some(ext) = find(node, "extLst") {
                scheme.insert_str(scheme.len() - "</a:clrScheme>".len(), &raw[ext.range()]);
            }
            edits.push((node.range(), scheme));
        }
        if f != 0 {
            let node = find(elements, "fontScheme").ok_or(BAD)?;
            edits.push((node.range(), fonts(f, Some(node), raw)));
        }
        return Ok(splice(raw, edits));
    }
    // DrawingML requires three entries in each of the four format lists.
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let fills = fill.repeat(3);
    let lines = format!(r#"<a:ln w="9525">{fill}</a:ln>"#).repeat(3);
    let effects = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    Ok(format!(
        r#"<a:theme xmlns:a="{DRAW}" name="Nosos"><a:themeElements>{}{}<a:fmtScheme name="Nosos"><a:fillStyleLst>{fills}</a:fillStyleLst><a:lnStyleLst>{lines}</a:lnStyleLst><a:effectStyleLst>{effects}</a:effectStyleLst><a:bgFillStyleLst>{fills}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#,
        colours(p),
        fonts(f, None, "")
    ))
}

fn styles(bytes: &[u8], s: u8, p: u8, f: u8) -> Result<String> {
    let raw = with_prefix(bytes)?;
    let tree = xml(raw.as_bytes())?;
    let mut edits = vec![];
    for node in tree
        .root_element()
        .children()
        .filter(|n| name(*n) == "style")
    {
        let id = attribute(node, "styleId").to_ascii_lowercase();
        let label = find(node, "name")
            .map_or("", |n| attribute(n, "val"))
            .to_ascii_lowercase()
            .replace(' ', "");
        let level = [&id, &label].into_iter().find_map(|v| {
            v.strip_prefix("heading")?
                .parse::<usize>()
                .ok()
                .filter(|v| (1..=9).contains(v))
        });
        let title = label == "title" || id == "title";
        let heading = level.is_some() || title;
        let body = label == "normal"
            || id == "normal"
            || (attribute(node, "type") == "paragraph"
                && matches!(attribute(node, "default"), "1" | "true"));
        if !heading && !body {
            continue;
        }
        let target = find(node, "rPr");
        let mut props = Vec::new();
        if f != 0 {
            let role = if heading { "major" } else { "minor" };
            let mut fonts = format!(
                r#"<w:rFonts w:asciiTheme="{role}HAnsi" w:hAnsiTheme="{role}HAnsi" w:cstheme="{role}Bidi""#
            );
            if let Some(old) = target.and_then(|n| find(n, "rFonts")) {
                for key in ["eastAsia", "eastAsiaTheme", "hint"] {
                    let value = attribute(old, key);
                    if !value.is_empty() {
                        fonts.push_str(&format!(r#" w:{key}=""#));
                        escape_xml_attr(value, &mut fonts);
                        fonts.push('"');
                    }
                }
            }
            props.push(("rFonts", fonts + "/>"));
        }
        if s != 0 {
            let sizes = [
                [24, 40, 32, 28, 26, 24, 22],
                [22, 32, 28, 26, 24, 22, 22],
                [26, 52, 40, 34, 30, 28, 26],
            ][usize::from(s - 1)];
            let size = sizes[level.unwrap_or(usize::from(title)).min(6)];
            if heading {
                let bold = if s == 2 { 0 } else { 1 };
                for tag in ["b", "bCs"] {
                    props.push((tag, format!(r#"<w:{tag} w:val="{bold}"/>"#)));
                }
            }
            for tag in ["sz", "szCs"] {
                props.push((tag, format!(r#"<w:{tag} w:val="{size}"/>"#)));
            }
        }
        if heading
            && p != 0
            && target
                .and_then(|n| find(n, "color"))
                .is_none_or(|n| attribute(n, "themeColor").is_empty())
        {
            let rgb = PALETTES[usize::from(p - 1)][0];
            props.push((
                "color",
                format!(r#"<w:color w:val="{rgb}" w:themeColor="accent1"/>"#),
            ));
        }
        if props.is_empty() {
            continue;
        }
        let replaced = props.len();
        for child in target.into_iter().flat_map(|n| n.children()) {
            if !props[..replaced].iter().any(|(tag, _)| *tag == name(child)) {
                props.push((name(child), raw[child.range()].to_owned()));
            }
        }
        props.sort_by_key(|(tag, _)| RPR.iter().position(|t| t == tag).unwrap_or(usize::MAX));
        let container = target.unwrap_or(node);
        let source = &raw[container.range()];
        let mut replacement = start_tag(source);
        if target.is_none() {
            for child in node.children() {
                replacement.push_str(&raw[child.range()]);
            }
            replacement.push_str("<w:rPr>");
        }
        for (_, value) in props {
            replacement.push_str(&value);
        }
        if target.is_none() {
            replacement.push_str("</w:rPr>");
        }
        replacement.push_str(&end_tag(source));
        edits.push((container.range(), replacement));
    }
    Ok(splice(&raw, edits))
}

pub(crate) fn apply(doc: &Document, s: u8, p: u8, f: u8) -> Result<Document> {
    transform(doc, p, f, |data| styles(data, s, p, f))
}

pub(super) fn transform(
    doc: &Document,
    p: u8,
    f: u8,
    edit: impl Fn(&[u8]) -> Result<String>,
) -> Result<Document> {
    let source = crate::write::write_docx(doc)?;
    let parts = unpack(&source)?;
    let main = main_part(&parts)?.unwrap_or_else(|| "word/document.xml".into());
    let directory = directory(&main);
    let rel_path = part_rels(&main);
    let empty = format!(r#"<Relationships xmlns="{REL_NS}"/>"#);
    let data = parts
        .get(&rel_path)
        .map_or(empty.as_bytes(), |b| b.as_ref());
    let rels = xml(data)?;
    let mut links = String::new();
    let mut overrides = String::new();
    let mut changed = BTreeMap::new();
    let unsigned = has_signature(&source);
    if unsigned {
        unsign(&parts, &mut changed)?;
    }
    for (kind, file, content) in [
        ("styles", "styles.xml", "wordprocessingml.styles"),
        ("theme", "theme/theme1.xml", "theme"),
    ] {
        if kind == "theme" && p == 0 && f == 0 {
            continue;
        }
        let suffix = format!("/{kind}");
        let rel = rels
            .root_element()
            .children()
            .find(|n| attribute(*n, "Type").ends_with(&suffix));
        let path = if let Some(n) = rel {
            let target = attribute(n, "Target");
            if attribute(n, "TargetMode") == "External" || target.contains("..") {
                return Err(BAD);
            }
            target
                .strip_prefix('/')
                .map_or_else(|| format!("{directory}{target}"), str::to_owned)
        } else {
            let id = format!("rNosos{kind}");
            let path = format!("{directory}{file}");
            if parts.contains_key(&path)
                || rels
                    .root_element()
                    .children()
                    .any(|n| attribute(n, "Id") == id)
            {
                return Err(BAD);
            }
            links.push_str(&format!(
                r#"<{{}}Relationship Id="{id}" Type="{TRANSITIONAL}/{kind}" Target="{file}"/>"#
            ));
            overrides.push_str(&format!(r#"<{{}}Override PartName="/{path}" ContentType="application/vnd.openxmlformats-officedocument.{content}+xml"/>"#));
            path
        };
        let old = parts.get(&path).map(AsRef::as_ref);
        let text = if kind == "theme" {
            theme(old, p, f)?
        } else {
            edit(old.unwrap_or(crate::write::new_styles_xml().as_bytes()))?
        };
        changed.insert(path, text.into_bytes());
    }
    if !links.is_empty() {
        changed.insert(rel_path, append(data, &links)?.into_bytes());
        let types = changed
            .get(TYPES)
            .map(Vec::as_slice)
            .or_else(|| parts.get(TYPES).map(AsRef::as_ref))
            .ok_or(BAD)?;
        let updated = append(types, &overrides)?;
        changed.insert(TYPES.into(), updated.into_bytes());
    }
    crate::parse(&repack(&source, changed, unsigned)?)
}
