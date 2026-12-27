// SPDX-License-Identifier: MPL-2.0
//! Use the ordinary bounded Word reader and writer for the selected story.
//! Unselected Word docParts, metadata and relationships stay in the package.
use super::*;

const PATH: &str = "word/glossary/document.xml";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const BAD: &str = "invalid building block";

fn entries<'a>(root: Node<'a>) -> impl Iterator<Item = (&'a str, Node<'a>)> {
    root.children()
        .filter(|n| name(*n) == "docPart")
        .filter_map(|n| {
            let props = find(n, "docPartPr")?;
            let key = attribute(find(props, "name")?, "val");
            Some((key, find(n, "docPartBody")?))
        })
}

pub(crate) fn names(bytes: &[u8]) -> Result<Vec<String>> {
    let parts = unpack(bytes)?;
    let Some(data) = parts.get(PATH) else {
        return Ok(vec![]);
    };
    let tree = xml(data)?;
    let root = find(tree.root_element(), "docParts").ok_or(BAD)?;
    Ok(entries(root).map(|(key, _)| key.to_owned()).collect())
}

pub(crate) fn read(bytes: &[u8], key: &str) -> Result<Document> {
    let parts = unpack(bytes)?;
    let data = parts.get(PATH).ok_or(BAD)?;
    let raw = std::str::from_utf8(data).map_err(|_| BAD)?;
    let tree = xml(data)?;
    let root = find(tree.root_element(), "docParts").ok_or(BAD)?;
    let (_, body) = entries(root).find(|(k, _)| *k == key).ok_or(BAD)?;
    let mut ns = String::new();
    for decl in body.namespaces() {
        ns.push_str(" xmlns");
        if let Some(prefix) = decl.name() {
            ns.push(':');
            ns.push_str(prefix);
        }
        ns.push_str("=\"");
        escape_xml_attr(decl.uri(), &mut ns);
        ns.push('"');
    }
    let mut content = String::new();
    for node in body
        .children()
        .filter(|n| n.is_element() && name(*n) != "sectPr")
    {
        content.push_str(&raw[node.range()]);
    }
    let doc = format!(r#"<document xmlns="{W}"><body{ns}>{content}</body></document>"#);
    let links = format!(
        r#"<Relationships xmlns="{REL_NS}"><Relationship Id="rId1" Type="{TRANSITIONAL}/officeDocument" Target="{PATH}"/></Relationships>"#
    );
    let changed = BTreeMap::from([
        (PATH.into(), doc.into_bytes()),
        ("_rels/.rels".into(), links.into_bytes()),
    ]);
    crate::parse(&repack(bytes, changed, false)?)
}

pub(crate) fn add(bytes: &[u8], key: &str, fragment: &Document) -> Result<Vec<u8>> {
    let parts = unpack(bytes)?;
    let mut changed = BTreeMap::new();
    let unsigned = has_signature(bytes);
    if unsigned {
        unsign(&parts, &mut changed)?;
    }
    let empty = format!(r#"<w:glossaryDocument xmlns:w="{W}"><w:docParts/></w:glossaryDocument>"#);
    let data = parts.get(PATH).map_or(empty.as_bytes(), AsRef::as_ref);
    let raw = std::str::from_utf8(data).map_err(|_| BAD)?;
    let tree = xml(data)?;
    let root = find(tree.root_element(), "docParts").ok_or(BAD)?;
    if entries(root).any(|(k, _)| k == key) {
        return Err(BAD);
    }
    let mut overrides = String::new();
    let empty_rels = format!(r#"<Relationships xmlns="{REL_NS}"/>"#);
    let main = main_part(&parts)?.unwrap_or_else(|| "word/document.xml".into());
    let rel_path = part_rels(&main);
    let rels = parts
        .get(&rel_path)
        .map_or(empty_rels.as_bytes(), AsRef::as_ref);
    let rel_tree = xml(rels)?;
    if !rel_tree
        .descendants()
        .any(|n| attribute(n, "Type").ends_with("/glossaryDocument"))
    {
        if rel_tree
            .descendants()
            .any(|n| attribute(n, "Id") == "rNososGlossary")
        {
            return Err(BAD);
        }
        let link = format!(
            r#"<{{}}Relationship Id="rNososGlossary" Type="{TRANSITIONAL}/glossaryDocument" Target="/{PATH}"/>"#
        );
        changed.insert(rel_path, append(rels, &link)?.into_bytes());
    }
    if !parts.contains_key(PATH) {
        overrides.push_str(&format!(r#"<{{}}Override PartName="/{PATH}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.glossary+xml"/>"#));
    }
    let clip = unpack(&crate::write::write_docx(fragment)?)?;
    let source = clip.get("word/document.xml").ok_or(BAD)?;
    let body = std::str::from_utf8(source).map_err(|_| BAD)?;
    let doc = xml(source)?;
    let mut content = String::new();
    for node in find(doc.root_element(), "body")
        .ok_or(BAD)?
        .children()
        .filter(|n| n.is_element() && name(*n) != "sectPr")
    {
        content.push_str(&body[node.range()]);
    }
    // Rebase hyperlinks and drawings onto the glossary's own relationship
    // part. IDs in the fragment package are local to its document.
    let path = part_rels(PATH);
    let old = parts
        .get(&path)
        .map_or(empty_rels.as_bytes(), AsRef::as_ref);
    let links = xml(old)?;
    let mut additions = String::new();
    let mut serial = links.root_element().children().count();
    for rel in xml(clip.get("word/_rels/document.xml.rels").ok_or(BAD)?)?
        .root_element()
        .children()
        .filter(|n| n.is_element())
    {
        let kind = attribute(rel, "Type");
        if !kind.ends_with("/image") && !kind.ends_with("/hyperlink") {
            continue;
        }
        let id = loop {
            serial += 1;
            let candidate = format!("rNososBlock{serial}");
            if !links.descendants().any(|n| attribute(n, "Id") == candidate) {
                break candidate;
            }
        };
        for attr in ["id", "embed", "link"] {
            content = content.replace(
                &format!("r:{attr}=\"{}\"", attribute(rel, "Id")),
                &format!("r:{attr}=\"{id}\""),
            );
        }
        let target = attribute(rel, "Target");
        let mut to = String::new();
        if kind.ends_with("/image") {
            let image = clip.get(&format!("word/{target}")).ok_or(BAD)?;
            let (ext, mime) = crate::drawing::kind(image).ok_or(BAD)?;
            to = format!("media/{id}.{ext}");
            let dest = format!("word/glossary/{to}");
            if parts.contains_key(&dest) {
                return Err(BAD);
            }
            overrides.push_str(&format!(
                r#"<{{}}Override PartName="/{dest}" ContentType="{mime}"/>"#
            ));
            changed.insert(dest, image.to_vec());
        } else {
            escape_xml_attr(target, &mut to);
            to.push_str("\" TargetMode=\"External");
        }
        additions.push_str(&format!(
            r#"<{{}}Relationship Id="{id}" Type="{kind}" Target="{to}"/>"#
        ));
    }
    if !additions.is_empty() {
        changed.insert(path, append(old, &additions)?.into_bytes());
    }
    if !overrides.is_empty() {
        let types = changed
            .get(TYPES)
            .map(Vec::as_slice)
            .or_else(|| parts.get(TYPES).map(AsRef::as_ref))
            .ok_or(BAD)?;
        changed.insert(TYPES.into(), append(types, &overrides)?.into_bytes());
    }
    let mut label = String::new();
    escape_xml_attr(key, &mut label);
    let entry = format!(
        r#"<w:docPart xmlns:w="{W}" xmlns:r="{TRANSITIONAL}"><w:docPartPr><w:name w:val="{label}"/><w:category><w:name w:val="General"/><w:gallery w:val="autoTxt"/></w:category><w:types><w:type w:val="autoExp"/></w:types></w:docPartPr><w:docPartBody>{content}</w:docPartBody></w:docPart>"#
    );
    let inner = &raw[root.range()];
    let replacement = if let Some(i) = inner.rfind("</") {
        format!("{}{entry}{}", &inner[..i], &inner[i..])
    } else {
        format!("{}{entry}{}", start_tag(inner), end_tag(inner))
    };
    changed.insert(
        PATH.into(),
        splice(raw, vec![(root.range(), replacement)]).into_bytes(),
    );
    repack(bytes, changed, unsigned)
}
