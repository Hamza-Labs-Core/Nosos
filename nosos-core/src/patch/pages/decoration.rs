// SPDX-License-Identifier: MPL-2.0
//! Patch only changed page elements after the normal story and section save.
use super::*;
use crate::{PageDesign, Watermark};

fn extend(
    parts: &Parts,
    changed: &mut BTreeMap<String, Vec<u8>>,
    path: &str,
    element: &str,
) -> Result<()> {
    let empty = no_relationships();
    let data = changed
        .get(path)
        .map(Vec::as_slice)
        .or_else(|| parts.get(path).map(AsRef::as_ref))
        .unwrap_or(empty.as_bytes());
    let next = append(data, element)?;
    changed.insert(path.into(), next.into_bytes());
    Ok(())
}

fn shape(mark: &Watermark, ns: &str, r: &str, id: &str) -> String {
    let pos="position:absolute;mso-position-horizontal:center;mso-position-horizontal-relative:page;mso-position-vertical:center;mso-position-vertical-relative:page;z-index:-251654144";
    let shape = match mark {
        Watermark::Text(t) => {
            let mut label = String::new();
            escape_xml_attr(t, &mut label);
            format!(
                r##"<v:shapetype id="_x0000_t136" coordsize="21600,21600" o:spt="136" path="m@7,l@8,m@5,21600l@6,21600e"><v:formulas><v:f eqn="sum #0 0 10800"/><v:f eqn="prod #0 2 1"/><v:f eqn="sum 21600 0 @1"/><v:f eqn="sum 0 0 @2"/><v:f eqn="sum 21600 0 @3"/><v:f eqn="if @0 @3 0"/><v:f eqn="if @0 21600 @1"/><v:f eqn="if @0 0 @2"/><v:f eqn="if @0 @4 21600"/></v:formulas><v:path textpathok="t"/><v:textpath on="t" fitshape="t"/></v:shapetype><v:shape id="PowerPlusWaterMarkObject108" type="#_x0000_t136" adj="10800" style="{pos};width:360pt;height:72pt;rotation:315" fillcolor="silver" stroked="f"><v:fill opacity=".5"/><v:textpath style="font-family:Arial;font-size:1pt" string="{label}"/></v:shape>"##
            )
        }
        Watermark::Picture(_) => format!(
            r##"<v:shapetype id="_x0000_t75" coordsize="21600,21600" o:spt="75" path="m,l,21600r21600,l21600,xe" filled="f" stroked="f"/><v:shape id="WordPictureWatermark108" type="#_x0000_t75" style="{pos};width:360pt;height:360pt"><v:imagedata r:id="{id}" o:title=""/></v:shape>"##
        ),
    };
    format!(
        r#"<w:p xmlns:w="{ns}" xmlns:r="{r}" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><w:r><w:pict>{shape}</w:pict></w:r></w:p>"#
    )
}

pub(crate) fn decorate(package: Vec<u8>, doc: &Document) -> Result<Vec<u8>> {
    let d = &doc.design;
    if d == &PageDesign::default() && doc.origin.is_none() {
        return Ok(package);
    }
    let (old, _) = parse_traced(&package)?;
    if old.design == *d {
        return Ok(package);
    }
    let parts = unpack(&package)?;
    let path = main_path(&parts)?;
    let raw = std::str::from_utf8(parts.get(&path).ok_or(UNSAFE)?).map_err(|_| "XML encoding")?;
    let tree = xml(raw.as_bytes())?;
    let root = tree.root_element();
    let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
    if ns != W_NS && ns != "http://purl.oclc.org/ooxml/wordprocessingml/main" {
        return Err(UNSAFE);
    }
    let r = if ns.starts_with("http://purl.oclc.org/") {
        STRICT
    } else {
        TRANSITIONAL
    };
    let body = find(root, "body").ok_or(UNSAFE)?;
    let mut edits = vec![];
    let mut changed = BTreeMap::new();
    if d.paper != old.design.paper {
        let at = body.range().start;
        let range = find(root, "background").map_or(at..at, |n| n.range());
        let value = d.paper.map_or_else(String::new, |c| {
            format!(
                r#"<w:background xmlns:w="{ns}" w:color="{}"/>"#,
                PageDesign::rgb(c)
            )
        });
        edits.push((range, value));
    }
    let update = d.watermark != old.design.watermark;
    let mut headers = std::collections::BTreeSet::new();
    let mut add = false;
    let mut border = String::new();
    if let Some(c) = d.border {
        let rgb = PageDesign::rgb(c);
        border = format!(r#"<w:pgBorders xmlns:w="{ns}" w:offsetFrom="page">"#);
        for side in ["top", "left", "bottom", "right"] {
            border.push_str(&format!(
                r#"<w:{side} w:val="single" w:sz="8" w:space="18" w:color="{rgb}"/>"#
            ));
        }
        border.push_str("</w:pgBorders>");
    }
    let sections = old.sections.iter().map(|(_, s)| s).chain([&old.section]);
    let mut nodes = body.descendants().filter(|n| {
        name_is(*n, "sectPr")
            && n.parent_element()
                .is_some_and(|p| matches!(name(p), "pPr" | "body"))
            && !n
                .ancestors()
                .skip(1)
                .any(|a| matches!(name(a), "sectPr" | "sectPrChange"))
    });
    for s in sections {
        let node = nodes.next();
        let mut refs = String::new();
        if update {
            for (i, kind) in ["default", "first", "even"].iter().enumerate() {
                if let Some(part) = &s.headers[i] {
                    headers.insert(part.clone());
                } else if d.watermark.is_some() && [true, s.first, s.even][i] {
                    add = true;
                    refs.push_str(&format!(r#"<w:headerReference xmlns:w="{ns}" xmlns:r="{r}" w:type="{kind}" r:id="rIdNososMarkHeader"/>"#));
                }
            }
        }
        let set_border = d.border != old.design.border;
        if refs.is_empty() && !set_border {
            continue;
        }
        if let Some(n) = node {
            let source = &raw[n.range()];
            let head = start_tag(source);
            let close = end_tag(source);
            let mut inside = String::new();
            let mut at = n.range().start + head.len();
            let mut inserted = false;
            for c in n.children().filter(|c| c.is_element()) {
                inside.push_str(&raw[at..c.range().start]);
                if set_border
                    && !inserted
                    && !matches!(
                        name(c),
                        "headerReference"
                            | "footerReference"
                            | "footnotePr"
                            | "endnotePr"
                            | "type"
                            | "pgSz"
                            | "pgMar"
                            | "paperSrc"
                    )
                {
                    inside.push_str(&border);
                    inserted = true;
                }
                if !set_border || !name_is(c, "pgBorders") {
                    inside.push_str(&raw[c.range()])
                }
                at = c.range().end;
            }
            if let Some(end) = source.rfind("</") {
                inside.push_str(&raw[at..n.range().start + end])
            }
            if set_border && !inserted {
                inside.push_str(&border)
            }
            edits.push((n.range(), format!("{head}{refs}{inside}{close}")));
        } else {
            let at = body.range().start + raw[body.range()].rfind("</").ok_or(UNSAFE)?;
            edits.push((
                at..at,
                format!(r#"<w:sectPr xmlns:w="{ns}">{refs}{border}</w:sectPr>"#),
            ));
        }
    }
    if add {
        let part = "word/headerNososMark.xml";
        let rel = part_rels(&path);
        if parts.contains_key(part)
            || parts
                .get(&rel)
                .is_some_and(|v| String::from_utf8_lossy(v).contains("rIdNososMarkHeader"))
        {
            return Err(UNSAFE);
        }
        extend(
            &parts,
            &mut changed,
            &rel,
            &format!(
                r#"<{{}}Relationship Id="rIdNososMarkHeader" Type="{r}/header" Target="/{part}"/>"#
            ),
        )?;
        extend(
            &parts,
            &mut changed,
            TYPES,
            &format!(
                r#"<{{}}Override PartName="/{part}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>"#
            ),
        )?;
        headers.insert(part.into());
    }
    let mut media = String::new();
    if update {
        if let Some(Watermark::Picture(data)) = &d.watermark {
            let (ext, mime) = crate::drawing::kind(data).ok_or(UNSAFE)?;
            let mut i = 0;
            loop {
                media = format!("word/media/NososMark{i}.{ext}");
                if !parts.contains_key(&media) {
                    break;
                }
                i += 1;
            }
            changed.insert(media.clone(), data.to_vec());
            extend(
                &parts,
                &mut changed,
                TYPES,
                &format!(r#"<{{}}Override PartName="/{media}" ContentType="{mime}"/>"#),
            )?;
        }
    }
    for part in headers {
        let blank = format!(r#"<w:hdr xmlns:w="{ns}"/>"#);
        let data = parts.get(&part).map_or(blank.as_bytes(), |v| v.as_ref());
        let tree = xml(data)?;
        if !name_is(tree.root_element(), "hdr") {
            return Err(UNSAFE);
        }
        let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
        let remove = tree
            .descendants()
            .filter(|n| {
                name_is(*n, "pict")
                    && !n.ancestors().skip(1).any(|a| name_is(a, "pict"))
                    && n.descendants().any(crate::parse::is_watermark)
            })
            .map(|n| {
                // Remove our otherwise empty wrapper too. Preserve mixed-content headers.
                let wrapper = n
                    .parent_element()
                    .filter(|run| name_is(*run, "r") && run.children().count() == 1)
                    .and_then(|run| run.parent_element())
                    .filter(|p| name_is(*p, "p") && p.children().count() == 1);
                (wrapper.unwrap_or(n).range(), String::new())
            })
            .collect();
        let mut content = splice(raw, remove);
        if let Some(mark) = &d.watermark {
            let rel = part_rels(&part);
            let mut id = String::new();
            if !media.is_empty() {
                let existing = parts
                    .get(&rel)
                    .map(|v| String::from_utf8_lossy(v))
                    .unwrap_or_default();
                let mut i = 0;
                loop {
                    id = format!("rIdNososMark{i}");
                    if !existing.contains(&id) {
                        break;
                    }
                    i += 1;
                }
                extend(
                    &parts,
                    &mut changed,
                    &rel,
                    &format!(r#"<{{}}Relationship Id="{id}" Type="{r}/image" Target="/{media}"/>"#),
                )?;
            }
            content = append(
                content.as_bytes(),
                &shape(mark, ns, r, &id).replace("{}", "&#123;&#125;"),
            )?;
        }
        if !xml(content.as_bytes())?
            .root_element()
            .children()
            .any(|n| n.is_element())
        {
            content = append(content.as_bytes(), &format!(r#"<w:p xmlns:w="{ns}"/>"#))?;
        }
        changed.insert(part, content.into_bytes());
    }
    changed.insert(path, splice(raw, edits).into_bytes());
    let unsigned = has_signature(&package);
    if unsigned {
        unsign(&parts, &mut changed)?
    }
    let output = repack(&package, changed, unsigned)?;
    let (reopened, _) = parse_traced(&output)?;
    if reopened.incomplete() || reopened.design != *d {
        return Err(UNSAFE);
    }
    Ok(output)
}
