// SPDX-License-Identifier: MPL-2.0
//! Saving page setup, headers and footers.
//!
//! A header is a part of the package with paragraphs like those of the body,
//! so it is read, edited and saved as the body of a document of its own that
//! has the styles, lists and settings of the whole one. The text of the
//! document is saved first, and then what is here: the parts of the headers,
//! and the section properties that differ from what the file says.
use super::*;
mod decoration;
mod discussion;
pub use discussion::Comment;

use crate::numbering::W_NS;
pub(crate) use decoration::decorate;

/// A header or footer that was edited, or is new to the file.
#[derive(Clone, Debug)]
pub struct Story {
    pub(crate) base: Base,
    /// Its content, as the body of a document.
    pub doc: Document,
}
/// What a header or footer was made from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Base {
    /// A part of the package.
    Part(Arc<str>),
    /// An empty paragraph, right to left or not.
    Blank { rtl: bool },
}

const UNSAFE: &str = "the document uses markup that cannot be edited safely";
const SETUP: &str = "page setup changes cannot be saved into this file yet";
/// Names the relationships of the document that a header borrows.
const BORROWED: &str = "nososMain";

/// What a section holds, in the order the file format asks for.
const ORDER: [&str; 21] = [
    "headerReference",
    "footnotePr",
    "endnotePr",
    "type",
    "pgSz",
    "pgMar",
    "paperSrc",
    "pgBorders",
    "lnNumType",
    "pgNumType",
    "cols",
    "formProt",
    "vAlign",
    "noEndnote",
    "titlePg",
    "textDirection",
    "bidi",
    "rtlGutter",
    "docGrid",
    "printerSettings",
    "sectPrChange",
];
/// The settings that come before the one for even pages.
pub(super) const BEFORE_EVEN: [&str; 47] = [
    "writeProtection",
    "view",
    "zoom",
    "removePersonalInformation",
    "removeDateAndTime",
    "doNotDisplayPageBoundaries",
    "displayBackgroundShape",
    "printPostScriptOverText",
    "printFractionalCharacterWidth",
    "printFormsData",
    "embedTrueTypeFonts",
    "embedSystemFonts",
    "saveSubsetFonts",
    "saveFormsData",
    "mirrorMargins",
    "alignBordersAndEdges",
    "bordersDoNotSurroundHeader",
    "bordersDoNotSurroundFooter",
    "gutterAtTop",
    "hideSpellingErrors",
    "hideGrammaticalErrors",
    "activeWritingStyle",
    "proofState",
    "formsDesign",
    "attachedTemplate",
    "linkStyles",
    "stylePaneFormatFilter",
    "stylePaneSortMethod",
    "documentType",
    "mailMerge",
    "revisionView",
    "trackRevisions",
    "doNotTrackMoves",
    "doNotTrackFormatting",
    "documentProtection",
    "autoFormatOverride",
    "styleLockTheme",
    "styleLockQFSet",
    "defaultTabStop",
    "autoHyphenation",
    "consecutiveHyphenLimit",
    "hyphenationZone",
    "doNotHyphenateCaps",
    "showEnvelope",
    "summaryLength",
    "clickAndTypeStyle",
    "defaultTableStyle",
];

/// The package a header of `doc` is read from: its own, or the one a new
/// document is written into.
fn package(doc: &Document) -> Result<Arc<[u8]>> {
    match &doc.origin {
        Some(origin) => Ok(origin.0.clone()),
        None => Ok(crate::write::write_docx(&Document {
            blocks: vec![Block::Paragraph(Box::default())],
            directed_runs: true,
            ..Document::default()
        })?
        .into()),
    }
}

/// The parts of that package.
pub(crate) fn parts(doc: &Document) -> Result<Parts> {
    unpack(&package(doc)?)
}

/// Read a header or footer as a document.
pub(crate) fn read(parts: &Parts, base: &Base) -> Result<Document> {
    let (main, _) = enclosed(parts, base)?;
    let (mut doc, _) = parse_traced(&reachable(parts, main)?)?;
    if doc.incomplete() {
        return Err("cannot edit truncated document");
    }
    doc.footnotes.clear();
    doc.endnotes.clear();
    doc.comments.clear();
    doc.external.clear();
    if doc.blocks.is_empty() {
        doc.blocks.push(Block::Paragraph(Box::default()))
    }
    Ok(doc)
}

/// A package with these parts in the place of their own, and only what they
/// lead to: the text of the document, its pictures and its other headers are
/// not needed to read one.
fn reachable(parts: &Parts, mut own: BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>> {
    use zip::{write::SimpleFileOptions, CompressionMethod};
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut left: Vec<String> = own.keys().cloned().collect();
    // Controls that show data of the file are read with it.
    let bound = |data: &Vec<u8>| std::str::from_utf8(data).is_ok_and(|t| t.contains("dataBinding"));
    if own.values().any(bound) {
        left.extend(
            parts
                .keys()
                .filter(|p| p.starts_with("customXml/"))
                .cloned(),
        );
    }
    left.extend([TYPES.to_owned(), "_rels/.rels".to_owned()]);
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(name) = left.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let data: Arc<[u8]> = match own.remove(&name) {
            Some(data) => data.into(),
            None => match parts.get(&name) {
                Some(data) => data.clone(),
                None => continue,
            },
        };
        zip.start_file(&*name, stored)
            .map_err(|_| "failed to start zip entry")?;
        zip.write_all(&data)
            .map_err(|_| "failed to write zip entry")?;
        if name == "_rels/.rels" || !name.ends_with(".rels") {
            left.push(part_rels(&name));
            continue;
        }
        let folder = name.split_once("_rels/").map_or("", |(folder, _)| folder);
        for n in xml(&data)?
            .descendants()
            .filter(|n| name_is(*n, "Relationship"))
            .filter(|n| !attribute(*n, "TargetMode").eq_ignore_ascii_case("External"))
        {
            let target = attribute(n, "Target");
            left.push(match target.strip_prefix('/') {
                Some(target) => target.to_owned(),
                None => format!("{folder}{target}"),
            })
        }
    }
    let done = zip.finish().map_err(|_| "failed to finish zip archive")?;
    Ok(done.into_inner())
}
fn name_is(n: Node<'_>, tag: &str) -> bool {
    n.tag_name().name() == tag
}

fn main_path(parts: &Parts) -> Result<String> {
    Ok(main_part(parts)?.unwrap_or_else(|| "word/document.xml".to_owned()))
}
fn no_relationships() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"{REL_NS}\"></Relationships>"
    )
}
/// A name with its prefix, such as `w:hdr`, from the start of an element.
fn qualified(raw: &str) -> Result<(&str, &str)> {
    let name = raw[1..]
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
        .next()
        .unwrap_or_default();
    let (prefix, _) = name.split_once(':').ok_or(UNSAFE)?;
    Ok((name, prefix))
}

/// A page field without a result gets one, so that there is text to show, to
/// select and to delete.
fn with_results(raw: &str) -> Result<String> {
    let tree = xml(raw.as_bytes())?;
    let mut edits = vec![];
    // The instruction, whether it was separated, and whether it has a result.
    let mut open: Vec<(String, bool, bool)> = vec![];
    for n in tree.descendants().filter(|n| n.is_element()) {
        match name(n) {
            "fldSimple"
                if page_field(attribute(n, "instr"))
                    && !n.descendants().any(|t| name(t) == "t") =>
            {
                let own = &raw[n.range()];
                let (_, p) = qualified(own)?;
                edits.push((
                    n.range(),
                    format!(
                        "{}<{p}:r><{p}:t>1</{p}:t></{p}:r>{}",
                        start_tag(own),
                        end_tag(own)
                    ),
                ))
            }
            "fldChar" => match attribute(n, "fldCharType") {
                "begin" => open.push(Default::default()),
                "separate" => {
                    if let Some(field) = open.last_mut() {
                        field.1 = true
                    }
                }
                _ => {
                    let Some((instruction, separated, result)) = open.pop() else {
                        continue;
                    };
                    if page_field(&instruction) && !result {
                        let (_, p) = qualified(&raw[n.range()])?;
                        let separate = match separated {
                            true => String::new(),
                            false => format!("<{p}:fldChar {p}:fldCharType=\"separate\"/>"),
                        };
                        let at = n.range().start;
                        edits.push((at..at, format!("{separate}<{p}:t>1</{p}:t>")))
                    }
                }
            },
            "instrText" => {
                if let Some(field) = open.last_mut() {
                    field.0.push_str(n.text().unwrap_or_default())
                }
            }
            "t" => {
                if let Some(field) = open.last_mut() {
                    field.2 |= field.1 && !n.text().unwrap_or_default().is_empty()
                }
            }
            _ => (),
        }
    }
    Ok(splice(raw, edits))
}
fn page_field(instruction: &str) -> bool {
    crate::parse::page_field_kind(instruction).is_some()
}

/// The package with a header in the place of the body. Also gives the path of
/// the main part.
fn enclose(package: &[u8], parts: &Parts, base: &Base) -> Result<(Vec<u8>, String)> {
    let (changed, path) = enclosed(parts, base)?;
    Ok((repack(package, changed, false)?, path))
}
/// The namespace the text of a document is written in.
fn namespace_of(parts: &Parts, path: &str) -> Result<String> {
    let Some(data) = parts.get(path) else {
        return Ok(W_NS.to_owned());
    };
    let tree = xml(data)?;
    let namespace = tree.root_element().tag_name().namespace();
    Ok(namespace.unwrap_or(W_NS).to_owned())
}
/// The main part, and its relationships, with a header in the place of the
/// body.
fn enclosed(parts: &Parts, base: &Base) -> Result<(BTreeMap<String, Vec<u8>>, String)> {
    let path = main_path(parts)?;
    let (raw, rels) = match base {
        Base::Part(part) => {
            // Targets are relative to the folder of the part.
            if directory(part) != directory(&path) {
                return Err(UNSAFE);
            }
            let data = parts.get(&**part).ok_or("missing document")?;
            let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
            let rels = match parts.get(&part_rels(part)) {
                Some(data) => std::str::from_utf8(data)
                    .map_err(|_| "XML encoding")?
                    .to_owned(),
                None => no_relationships(),
            };
            (with_results(raw)?, rels)
        }
        Base::Blank { rtl } => {
            let bidi = if *rtl { "<w:bidi/>" } else { "" };
            // As close together as Word's own headers.
            let namespace = namespace_of(parts, &path)?;
            let raw = format!(
                "<w:hdr xmlns:w=\"{namespace}\"><w:p><w:pPr>{bidi}\
                 <w:spacing w:before=\"0\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/>\
                 </w:pPr></w:p></w:hdr>"
            );
            (raw, no_relationships())
        }
    };
    let tree = xml(raw.as_bytes())?;
    let root = &raw[tree.root_element().range()];
    let (own, prefix) = qualified(root)?;
    let head = element_head(root);
    let content = match root.rfind("</") {
        Some(end) if end >= head => &root[head..end],
        _ => "",
    };
    let attributes = &start_tag(root)[1 + own.len()..];
    let blank = if tree.root_element().children().any(|n| n.is_element()) {
        String::new()
    } else {
        format!("<{prefix}:p/>")
    };
    let main = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <{prefix}:document{attributes}<{prefix}:body>{content}{blank}</{prefix}:body></{prefix}:document>"
    );
    let mut borrowed = String::new();
    if let Some(data) = parts.get(&part_rels(&path)) {
        let shared = ["/styles", "/numbering", "/settings", "/theme", "/fontTable"];
        for (i, n) in xml(data)?
            .descendants()
            .filter(|n| name(*n) == "Relationship")
            .filter(|n| shared.iter().any(|s| attribute(*n, "Type").ends_with(s)))
            .enumerate()
        {
            let _ = write!(borrowed, "<{{}}Relationship Id=\"{BORROWED}{i}\"");
            for key in ["Type", "Target"] {
                let _ = write!(borrowed, " {key}=\"");
                let mut value = String::new();
                escape_xml_attr(attribute(n, key), &mut value);
                borrowed.push_str(&value.replace("{}", "%7B%7D"));
                borrowed.push('"')
            }
            borrowed.push_str("/>")
        }
    }
    let changed = BTreeMap::from([
        (path.clone(), main.into_bytes()),
        (
            part_rels(&path),
            append(rels.as_bytes(), &borrowed)?.into_bytes(),
        ),
    ]);
    Ok((changed, path))
}

/// Write a header or footer into the package under the name `target`.
/// `source` holds the parts it was read from.
fn store(
    package: &[u8],
    source: &Parts,
    target: &str,
    story: &Story,
    header: bool,
) -> Result<Vec<u8>> {
    let parts = unpack(package)?;
    // What it was read from, beside what the document holds by now.
    let mut now = parts.clone();
    if let Base::Part(part) = &story.base {
        for path in [part.to_string(), part_rels(part)] {
            match source.get(&path) {
                Some(data) => now.insert(path, data.clone()),
                None => now.remove(&path),
            };
        }
    }
    let (sub, path) = enclose(package, &now, &story.base)?;
    let (saved, _) = save_text(&story.doc, &Origin(sub.into()), true)?;
    let result = unpack(&saved)?;
    let main_rels = part_rels(&path);
    let mut changed: BTreeMap<String, Vec<u8>> = result
        .iter()
        .filter(|(name, data)| {
            **name != path && **name != main_rels && parts.get(*name) != Some(*data)
        })
        .map(|(name, data)| (name.clone(), data.to_vec()))
        .collect();
    let raw = result.get(&path).ok_or("missing document")?;
    let raw = std::str::from_utf8(raw).map_err(|_| "XML encoding")?;
    let tree = xml(raw.as_bytes())?;
    let root = &raw[tree.root_element().range()];
    let body = find(tree.root_element(), "body").ok_or("missing body")?;
    let body = &raw[body.range()];
    let (own, prefix) = qualified(root)?;
    let tag = if header { "hdr" } else { "ftr" };
    let content = match body.rfind("</") {
        Some(end) => &body[element_head(body)..end],
        None => "",
    };
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <{prefix}:{tag}{}{content}</{prefix}:{tag}>",
        &start_tag(root)[1 + own.len()..]
    );
    changed.insert(target.to_owned(), text.into_bytes());
    // The relationships that are its own, and those the document needs.
    let rels = result.get(&main_rels).ok_or("missing document")?;
    let rels = std::str::from_utf8(rels).map_err(|_| "XML encoding")?;
    let (mut gone, mut own, mut shared) = (vec![], 0, String::new());
    let mut taken: HashSet<String> = HashSet::new();
    if let Some(data) = parts.get(&main_rels) {
        let tree = xml(data)?;
        taken.extend(tree.descendants().map(|n| attribute(n, "Id").to_owned()))
    }
    for n in xml(rels.as_bytes())?
        .descendants()
        .filter(|n| name(*n) == "Relationship")
    {
        let kind = attribute(n, "Type");
        if attribute(n, "Id").starts_with(BORROWED) {
            gone.push((n.range(), String::new()))
        } else if kind.ends_with("/styles") || kind.ends_with("/numbering") {
            gone.push((n.range(), String::new()));
            let id = (1..)
                .map(|n| format!("rIdNososShared{n}"))
                .find(|id| !taken.contains(id))
                .ok_or(UNSAFE)?;
            taken.insert(id.clone());
            let _ = write!(
                shared,
                "<{{}}Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{}\"/>",
                attribute(n, "Target")
            );
        } else {
            own += 1
        }
    }
    if own > 0 || parts.contains_key(&part_rels(target)) {
        changed.insert(part_rels(target), splice(rels, gone).into_bytes());
    }
    if !shared.is_empty() {
        let blank = no_relationships();
        let data = parts.get(&main_rels).map_or(blank.as_bytes(), |d| d);
        changed.insert(main_rels, append(data, &shared)?.into_bytes());
    }
    if !parts.contains_key(target) {
        let kind = if header { "header" } else { "footer" };
        let data = match changed.get(TYPES) {
            Some(data) => data.clone(),
            None => parts.get(TYPES).ok_or("missing document")?.to_vec(),
        };
        let added = append(
            &data,
            &format!(
                "<{{}}Override PartName=\"/{target}\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml\"/>"
            ),
        )?;
        changed.insert(TYPES.into(), added.into_bytes());
    }
    repack(package, changed, false)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.06
}
fn twips(points: f32) -> i64 {
    (points as f64 * 20.).round() as i64
}
fn same_size(a: &Section, b: &Section) -> bool {
    near(a.width, b.width) && near(a.height, b.height)
}
fn same_margins(a: &Section, b: &Section) -> bool {
    a.margins.iter().zip(&b.margins).all(|(a, b)| near(*a, *b))
        && near(a.header_distance, b.header_distance)
        && near(a.footer_distance, b.footer_distance)
}
fn refs(s: &Section) -> [&Option<String>; 6] {
    let [a, b, c] = &s.headers;
    let [d, e, f] = &s.footers;
    [a, b, c, d, e, f]
}
/// Section properties that are written directly to sectPr. Header and footer
/// relationships are resolved separately, and even pages are a document setting.
fn same_layout(a: &Section, b: &Section) -> bool {
    a.first == b.first
        && a.rtl == b.rtl
        && a.same_columns(b)
        && a.direction == b.direction
        && a.line_numbers == b.line_numbers
        && a.same_numbering(b)
        && same_size(a, b)
        && same_margins(a, b)
}
/// Whether the pages of two sections look alike.
pub(super) fn same(a: &Section, b: &Section) -> bool {
    same_layout(a, b) && a.even == b.even && refs(a) == refs(b)
}

/// The properties of a section, from those the file has (`source`, which say
/// `have`) and what the document says now. `set` holds the relationships of
/// the headers and footers to name, or none where one is no longer named.
fn section_xml(
    prefix: &str,
    source: Option<(Node<'_>, &str)>,
    have: &Section,
    want: &Section,
    set: &[(usize, Option<String>)],
    relationships: (&str, Option<&str>),
) -> String {
    let p = prefix;
    let rank = |tag: &str| {
        let tag = if tag == "footerReference" {
            "headerReference"
        } else {
            tag
        };
        ORDER.iter().position(|o| *o == tag).unwrap_or(ORDER.len())
    };
    let mut content: Vec<(usize, String)> = source
        .into_iter()
        .flat_map(|(n, raw)| {
            let own = n.range().start;
            n.children()
                .filter(|c| c.is_element())
                .filter(move |c| {
                    !set.iter().any(|(slot, _)| {
                        name(*c) == slot_tag(*slot) && slot_type(attribute(*c, "type")) == slot % 3
                    })
                })
                .map(move |c| {
                    let r = c.range();
                    (rank(name(c)), raw[r.start - own..r.end - own].to_owned())
                })
        })
        .collect();
    let mut put = |tag: &str, xml: Option<String>| {
        let at = rank(tag);
        if at > 0 {
            content.retain(|(r, _)| *r != at)
        }
        if let Some(xml) = xml {
            let place = content.partition_point(|(r, _)| *r <= at);
            content.insert(place, (at, xml))
        }
    };
    let (r, undeclared) = relationships;
    for (slot, id) in set {
        if let Some(id) = id {
            let declare = undeclared.map_or(String::new(), |uri| format!(" xmlns:{r}=\"{uri}\""));
            let kind = ["default", "first", "even"][slot % 3];
            put(
                slot_tag(*slot),
                Some(format!(
                    "<{p}:{}{declare} {p}:type=\"{kind}\" {r}:id=\"{id}\"/>",
                    slot_tag(*slot)
                )),
            )
        }
    }
    if have.line_numbers != want.line_numbers || source.is_none() {
        put("lnNumType", want.line_numbers.map(|n| n.xml(p)));
    }
    if !have.same_columns(want) || source.is_none() {
        put("cols", want.columns_xml(p));
    }
    if source.is_none()
        || have.page_start != want.page_start
        || have.page_format != want.page_format
    {
        put("pgNumType", want.numbering_xml(p));
    }
    if source.is_none() || have.vertical != want.vertical {
        put("vAlign", want.alignment_xml(p));
    }
    if have.break_type() != want.break_type()
        || (source.is_none() && want.break_type() != "nextPage")
    {
        put(
            "type",
            Some(format!("<{p}:type {p}:val=\"{}\"/>", want.break_type())),
        )
    }
    if source.is_none() || !same_size(have, want) {
        let orient = if want.width > want.height {
            format!(" {p}:orient=\"landscape\"")
        } else {
            String::new()
        };
        put(
            "pgSz",
            Some(format!(
                "<{p}:pgSz {p}:w=\"{}\" {p}:h=\"{}\"{orient}/>",
                twips(want.width),
                twips(want.height)
            )),
        )
    }
    if source.is_none() || !same_margins(have, want) {
        let old = source.and_then(|(n, _)| find(n, "pgMar"));
        let mut gutter = old
            .and_then(|m| attribute(m, "gutter").parse::<f64>().ok())
            .map_or(0, |g| g.max(0.) as i64);
        let mirrored = source
            .and_then(|(n, _)| find(n, "rtlGutter"))
            .is_some_and(|n| !matches!(attribute(n, "val"), "0" | "false" | "off"));
        let mut sides = want.margins.map(twips);
        // The room for the binding is part of one side here.
        let side = &mut sides[if mirrored { 1 } else { 3 }];
        gutter = gutter.min(*side);
        *side -= gutter;
        // A negative margin is exact: a tall header does not push the text.
        for (i, key) in [(0, "top"), (2, "bottom")] {
            if old.is_some_and(|m| attribute(m, key).trim_start().starts_with('-')) {
                sides[i] = -sides[i]
            }
        }
        put(
            "pgMar",
            Some(format!(
                "<{p}:pgMar {p}:top=\"{}\" {p}:right=\"{}\" {p}:bottom=\"{}\" {p}:left=\"{}\" \
                 {p}:header=\"{}\" {p}:footer=\"{}\" {p}:gutter=\"{gutter}\"/>",
                sides[0],
                sides[1],
                sides[2],
                sides[3],
                twips(want.header_distance),
                twips(want.footer_distance)
            )),
        )
    }
    if have.first != want.first {
        put("titlePg", want.first.then(|| format!("<{p}:titlePg/>")))
    }
    if have.rtl != want.rtl {
        put(
            "bidi",
            want.rtl.map(|rtl| {
                if rtl {
                    format!("<{p}:bidi/>")
                } else {
                    format!("<{p}:bidi {p}:val=\"0\"/>")
                }
            }),
        )
    }
    let mut out = source.map_or_else(|| format!("<{p}:sectPr>"), |(_, raw)| start_tag(raw));
    for (_, xml) in content {
        out.push_str(&xml)
    }
    let _ = write!(out, "</{p}:sectPr>");
    out
}
/// Headers are the first three of the six places of a section, and in each
/// three the default comes first, then the first page, then even pages.
fn slot_tag(slot: usize) -> &'static str {
    if slot < 3 {
        "headerReference"
    } else {
        "footerReference"
    }
}
fn slot_type(kind: &str) -> usize {
    match kind {
        "first" => 1,
        "even" => 2,
        _ => 0,
    }
}

/// Change only the requested settings. Unknown compatibility switches and
/// vendor settings with the same element name must survive an edit.
fn line_settings(data: &[u8], read: &Document, doc: &Document) -> Result<String> {
    use nosos_text::CharacterSpacing;
    let raw = with_prefix(data)?;
    let tree = xml(raw.as_bytes())?;
    let root = tree.root_element();
    let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
    let mut order = BEFORE_EVEN.to_vec();
    order.extend([
        "evenAndOddHeaders",
        "bookFoldRevPrinting",
        "bookFoldPrinting",
        "bookFoldPrintingSheets",
        "drawingGridHorizontalSpacing",
        "drawingGridVerticalSpacing",
        "displayHorizontalDrawingGridEvery",
        "displayVerticalDrawingGridEvery",
        "doNotUseMarginsForDrawingGridOrigin",
        "drawingGridHorizontalOrigin",
        "drawingGridVerticalOrigin",
        "doNotShadeFormData",
        "noPunctuationKerning",
        "characterSpacingControl",
        "printTwoOnOne",
        "strictFirstAndLastChars",
        "noLineBreaksAfter",
        "noLineBreaksBefore",
        "savePreviewPicture",
        "doNotValidateAgainstSchema",
        "saveInvalidXml",
        "ignoreMixedContent",
        "alwaysShowPlaceholderText",
        "doNotDemarcateInvalidXml",
        "saveXmlDataOnly",
        "useXSLTWhenSaving",
        "saveThroughXslt",
        "showXMLTags",
        "alwaysMergeEmptyNamespace",
        "updateFields",
        "hdrShapeDefaults",
        "footnotePr",
        "endnotePr",
        "compat",
    ]);
    let (old, new) = (read.hyphenation, doc.hyphenation);
    let mut ops = vec![];
    if old.automatic != new.automatic {
        ops.push(new.automatic.map_or(Op::Remove("autoHyphenation"), |v| {
            Op::toggle("autoHyphenation", v)
        }));
    }
    for (tag, from, to) in [
        (
            "consecutiveHyphenLimit",
            old.limit.map(u32::from),
            new.limit.map(u32::from),
        ),
        ("hyphenationZone", old.zone, new.zone),
    ] {
        if from != to {
            ops.push(to.map_or(Op::Remove(tag), |v| Op::val(tag, &v.to_string())));
        }
    }
    let (a, b) = (read.compat, doc.compat);
    if a.character_spacing != b.character_spacing {
        let tag = "characterSpacingControl";
        ops.push(b.character_spacing.map_or(Op::Remove(tag), |v| {
            Op::val(
                tag,
                match v {
                    CharacterSpacing::Natural => "doNotCompress",
                    CharacterSpacing::Punctuation => "compressPunctuation",
                    CharacterSpacing::PunctuationAndKana => "compressPunctuationAndJapaneseKana",
                },
            )
        }));
    }
    let compat = find(root, "compat");
    let mut flags = vec![];
    for (tag, from, to) in [
        (
            "ulTrailSpace",
            a.underline_trailing_spaces,
            b.underline_trailing_spaces,
        ),
        (
            "doNotExpandShiftReturn",
            a.do_not_expand_shift_return,
            b.do_not_expand_shift_return,
        ),
        (
            "balanceSingleByteDoubleByteWidth",
            a.balance_widths,
            b.balance_widths,
        ),
        (
            "shapeLayoutLikeWW8",
            a.shape_layout_like_ww8,
            b.shape_layout_like_ww8,
        ),
    ] {
        if from != to {
            flags.push(Op::toggle(tag, to));
        }
    }
    if !flags.is_empty() || a.mode != b.mode {
        let mut fragment = property_list(
            &raw,
            ns,
            compat,
            "compat",
            &[
                "ulTrailSpace",
                "doNotExpandShiftReturn",
                "balanceSingleByteDoubleByteWidth",
                "shapeLayoutLikeWW8",
                "compatSetting",
            ],
            flags,
        );
        if a.mode != b.mode {
            let mode=b.mode.map_or_else(String::new,|n| format!(r#"<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{n}"/>"#));
            let existing = compat.and_then(|c| {
                c.children().find(|n| {
                    name(*n) == "compatSetting" && attribute(*n, "name") == "compatibilityMode"
                })
            });
            if let Some(n) = existing {
                fragment = fragment.replacen(&raw[n.range()], &mode, 1);
            } else if fragment.is_empty() {
                fragment = format!("<w:compat>{mode}</w:compat>");
            } else {
                let end = end_tag(&fragment);
                if let Some(pos) = fragment.rfind(&end) {
                    fragment.insert_str(pos, &mode);
                } else {
                    fragment = start_tag(&fragment) + &mode + &end;
                }
            }
        }
        ops.push(Op::Put("compat", fragment));
    }
    let mut body = property_list(&raw, ns, Some(root), "settings", &order, ops);
    if body.is_empty() {
        body = format!(r#"<w:settings xmlns:w="{ns}"/>"#);
    }
    Ok(splice(&raw, vec![(root.range(), body)]))
}

/// The settings with the one for different even pages turned on or off.
fn even_pages(data: &[u8], on: bool) -> Result<String> {
    let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
    let tree = xml(data)?;
    let root = tree.root_element();
    let own = &raw[root.range()];
    let (_, p) = qualified(own)?;
    let wanted = if on {
        format!("<{p}:evenAndOddHeaders/>")
    } else {
        String::new()
    };
    if let Some(n) = find(root, "evenAndOddHeaders") {
        return Ok(splice(raw, vec![(n.range(), wanted)]));
    }
    if !own.contains("</") {
        return append(data, &wanted);
    }
    let at = root
        .children()
        .rfind(|n| BEFORE_EVEN.contains(&name(*n)))
        .map_or(root.range().start + element_head(own), |n| n.range().end);
    Ok(splice(raw, vec![(at..at, wanted)]))
}

/// The text of the headers and footers a document shows.
fn shown(doc: &Document) -> BTreeMap<&str, String> {
    doc.sections
        .iter()
        .map(|(_, s)| s)
        .chain([&doc.section])
        .flat_map(refs)
        .flatten()
        .filter_map(|part| {
            let mut text = String::new();
            for p in doc.running.get(part)? {
                for r in p.runs.iter().filter(|r| !r.format.generated_marker) {
                    clean_text(&r.text, &mut text)
                }
                text.push('\n')
            }
            Some((part.as_str(), text))
        })
        .collect()
}

/// The edit that ends a section with this paragraph.
fn section_end(raw: &str, prefix: &str, p: Node<'_>, xml: &str) -> Result<(Range<usize>, String)> {
    let own = &raw[p.range()];
    Ok(match find(p, "pPr") {
        Some(props) => {
            let own = &raw[props.range()];
            if !own.contains("</") && !props.has_children() {
                (
                    props.range(),
                    format!("{}{xml}{}", start_tag(own), end_tag(own)),
                )
            } else {
                let place = find(props, "pPrChange").map_or_else(
                    || raw[..props.range().end].rfind("</"),
                    |n| Some(n.range().start),
                );
                let place = place.ok_or(SETUP)?;
                (place..place, xml.to_owned())
            }
        }
        None if p.has_children() => {
            let place = p.range().start + element_head(own);
            (place..place, format!("<{prefix}:pPr>{xml}</{prefix}:pPr>"))
        }
        None => (
            p.range(),
            format!(
                "{}<{prefix}:pPr>{xml}</{prefix}:pPr>{}",
                start_tag(own),
                end_tag(own)
            ),
        ),
    })
}

/// Make several paragraphs of one that holds page breaks, so that sections can
/// end between them. `blocks` are the ones it was read as, the first of them
/// number `from`.
fn split(
    raw: &str,
    prefix: &str,
    p: Node<'_>,
    blocks: &[Block],
    from: usize,
    ends: &[(Option<usize>, String)],
    edits: &mut Vec<(Range<usize>, String)>,
) -> Result<()> {
    let breaks: Vec<Node<'_>> = p
        .descendants()
        .filter(|n| name(*n) == "br" && attribute(*n, "type") == "page")
        .filter(|n| n.ancestors().find(|a| name(*a) == "p") == Some(p))
        .collect();
    let props = find(p, "pPr");
    // One that ends a section of the file already keeps that end last, with
    // what was changed about it.
    let own_end = props
        .and_then(|n| find(n, "sectPr"))
        .map(|n| match edits.iter().position(|(r, _)| *r == n.range()) {
            Some(i) => edits.remove(i).1,
            None => raw[n.range()].to_owned(),
        })
        .unwrap_or_default();
    if !own_end.is_empty() && ends.iter().any(|(block, _)| block.is_none()) {
        return Err(SETUP);
    }
    let with = |xml: &str| match props {
        Some(n) => {
            let own = &raw[n.range()];
            let mut out = start_tag(own);
            let (mut xml, mut before) = (Some(xml), None);
            for c in n.children().filter(|c| c.is_element()) {
                match name(c) {
                    "sectPr" => continue,
                    "pPrChange" => before = xml.take(),
                    _ => (),
                }
                out.push_str(before.take().unwrap_or_default());
                out.push_str(&raw[c.range()])
            }
            out.push_str(xml.unwrap_or_default());
            out + &end_tag(own)
        }
        None if xml.is_empty() => String::new(),
        None => format!("<{prefix}:pPr>{xml}</{prefix}:pPr>"),
    };
    // What the first part has, and where the others begin.
    let first = with(&ends[0].1);
    match props {
        Some(n) => edits.push((n.range(), first)),
        None => {
            let at = p.range().start + element_head(&raw[p.range()]);
            edits.push((at..at, first))
        }
    }
    for (i, (block, _)) in ends.iter().enumerate() {
        let Some(block) = block else { continue };
        let last = block.checked_sub(from).ok_or(SETUP)?;
        let is_break = |b: Option<&Block>| matches!(b, Some(Block::Break));
        let before = blocks
            .iter()
            .take(last + 1)
            .filter(|b| is_break(Some(b)))
            .count();
        let (node, at) = if is_break(blocks.get(last + 1)) {
            let node = breaks.get(before).ok_or(SETUP)?;
            (node, node.range().start)
        } else {
            let node = breaks
                .get(before.checked_sub(1).ok_or(SETUP)?)
                .ok_or(SETUP)?;
            (node, node.range().end)
        };
        let mut close = String::new();
        let mut open = String::new();
        for a in node
            .ancestors()
            .skip(1)
            .take_while(|a| *a != p)
            .filter(|a| a.is_element())
        {
            let own = &raw[a.range()];
            let run = name(a) == "r";
            if !run && !reopens(name(a)) {
                return Err(SETUP);
            }
            close.push_str(&end_tag(own));
            let look = find(a, "rPr").filter(|_| run);
            let look = look.map_or("", |n| &raw[n.range()]);
            open.insert_str(0, &format!("{}{look}", start_tag(own)))
        }
        let next = with(ends.get(i + 1).map_or(&own_end, |(_, xml)| xml));
        edits.push((
            at..at,
            format!("{close}</{prefix}:p><{prefix}:p>{next}{open}"),
        ))
    }
    Ok(())
}

/// The document without the sections that were made here and have nothing left
/// in them, when there are any: the file would show each as an empty page.
pub(crate) fn without_empty(doc: &Document) -> Option<Document> {
    let mut sections: Vec<(usize, Section)> = Vec::with_capacity(doc.sections.len());
    for same in doc.sections.chunk_by(|a, b| a.0 == b.0) {
        let from_file = same.iter().filter(|(_, s)| !s.added).count();
        if from_file == same.len() {
            sections.extend_from_slice(same);
            continue;
        }
        // The first of them has the text before this place.
        let keep = from_file.max(usize::from(same[0].0 > 0));
        sections.extend(same.iter().take(keep).cloned().map(|(end, mut s)| {
            s.added = from_file == 0;
            (end, s)
        }))
    }
    let mut last = None;
    while sections
        .last()
        .is_some_and(|(end, s)| s.added && *end >= doc.blocks.len())
    {
        last = sections.pop().map(|(_, s)| s)
    }
    if sections.len() == doc.sections.len() {
        return None;
    }
    let mut out = doc.clone();
    out.sections = sections;
    if let Some(mut last) = last {
        last.added = false;
        out.section = last
    }
    if out.origin.is_none() {
        // Headers that only those sections had go with them.
        let used: HashSet<String> = out
            .sections
            .iter()
            .map(|(_, s)| s)
            .chain([&out.section])
            .flat_map(refs)
            .flatten()
            .cloned()
            .collect();
        out.running.retain(|name, _| used.contains(name));
        out.stories.retain(|name, _| used.contains(name))
    }
    Some(out)
}

/// Write the page setup, the headers and the footers of `doc` into a package
/// that has its text.
pub(crate) fn finish(mut package: Vec<u8>, doc: &Document) -> Result<Vec<u8>> {
    let sections = || doc.sections.iter().map(|(_, s)| s).chain([&doc.section]);
    if !doc.stories.is_empty() {
        let source = unpack(&package)?;
        for (target, story) in &doc.stories {
            let slot = sections()
                .flat_map(|s| refs(s).into_iter().enumerate())
                .find(|(_, part)| part.as_ref() == Some(target))
                .map(|(slot, _)| slot);
            if let Some(slot) = slot {
                package = store(&package, &source, target, story, slot < 3)?
            }
        }
    }
    let parts = unpack(&package)?;
    let path = main_path(&parts)?;
    let (read, trace) = parse_traced(&package)?;
    let raw = std::str::from_utf8(parts.get(&path).ok_or("missing document")?)
        .map_err(|_| "XML encoding")?;
    let tree = xml(raw.as_bytes())?;
    let root = tree.root_element();
    let namespace = root.tag_name().namespace().ok_or(UNSAFE)?;
    let strict = namespace.starts_with("http://purl.oclc.org/");
    let kinds = if strict { STRICT } else { TRANSITIONAL };
    let body = find(root, "body").ok_or("missing body")?;
    let (_, prefix) = qualified(&raw[body.range()])?;
    let named = root.lookup_prefix(kinds);
    let r = match named {
        Some(prefix) => (prefix, None),
        None => ("r", Some(kinds)),
    };

    // Which part each relationship leads to.
    let main_rels = part_rels(&path);
    let mut targets: Vec<(String, String)> = vec![];
    let mut ids: HashSet<String> = HashSet::new();
    if let Some(data) = parts.get(&main_rels) {
        for n in xml(data)?
            .descendants()
            .filter(|n| name(*n) == "Relationship")
        {
            let target = attribute(n, "Target");
            let target = match target.strip_prefix('/') {
                Some(target) => target.to_owned(),
                None => format!("{}{target}", directory(&path)),
            };
            let id = attribute(n, "Id").to_owned();
            ids.insert(id.clone());
            let kind = attribute(n, "Type");
            if kind.ends_with("/header") || kind.ends_with("/footer") {
                targets.push((id, target))
            }
        }
    }
    let (mut new_rels, mut new_types) = (String::new(), String::new());

    // The properties of the sections in the file.
    let mut paragraphs = HashMap::new();
    for n in body.descendants().filter(|n| name(*n) == "p") {
        paragraphs.insert(n.range().start, n);
    }
    let paragraph = |number: u32| {
        let (range, _) = trace.paragraphs.get((number as usize).checked_sub(1)?)?;
        paragraphs.get(&range.start).copied()
    };
    let mut nodes = vec![];
    for number in &trace.sections {
        let n = paragraph(*number)
            .and_then(|p| find(find(p, "pPr")?, "sectPr"))
            .ok_or(SETUP)?;
        nodes.push(Some(n))
    }
    nodes.push(find(body, "sectPr"));
    let have: Vec<&Section> = read
        .sections
        .iter()
        .map(|(_, s)| s)
        .chain([&read.section])
        .collect();
    let want: Vec<&Section> = sections().collect();
    let count = want.len();
    let added = want.len().checked_sub(have.len()).ok_or(SETUP)?;
    if nodes.len() != have.len() || (added > 0 && want.iter().filter(|s| s.added).count() != added)
    {
        return Err(SETUP);
    }

    let mut edits: Vec<(Range<usize>, String)> = vec![];
    let mut carried: [Option<String>; 6] = Default::default();
    // The ends to put in each paragraph: after which of its blocks, if it
    // goes on after that.
    let mut ends: BTreeMap<u32, Vec<(Option<usize>, String)>> = BTreeMap::new();
    let mut at = 0;
    for (i, want) in want.iter().enumerate() {
        let fresh = added > 0 && want.added;
        let (node, old) = (nodes[at], have[at]);
        let mut own: [Option<String>; 6] = Default::default();
        for c in node.into_iter().flat_map(|n| n.children()) {
            let first = match name(c) {
                "headerReference" => 0,
                "footerReference" => 3,
                _ => continue,
            };
            let id = attribute(c, "id");
            own[first + slot_type(attribute(c, "type"))] = targets
                .iter()
                .find(|(known, _)| known == id)
                .map(|(_, part)| part.clone());
        }
        let mut set = vec![];
        for (slot, part) in refs(want).into_iter().enumerate() {
            let now = own[slot].as_ref().or(carried[slot].as_ref());
            if now == part.as_ref() {
                continue;
            }
            let Some(part) = part else {
                if carried[slot].is_some() {
                    return Err(SETUP);
                }
                set.push((slot, None));
                continue;
            };
            let id = match targets.iter().find(|(_, target)| target == part) {
                Some((id, _)) => id.clone(),
                None => {
                    let id = (1..)
                        .map(|n| format!("rIdNososPage{n}"))
                        .find(|id| !ids.contains(id))
                        .ok_or(SETUP)?;
                    ids.insert(id.clone());
                    let kind = if slot < 3 { "header" } else { "footer" };
                    let folder = directory(&path);
                    let target = match part.strip_prefix(&folder) {
                        Some(near) => near.to_owned(),
                        None => format!("/{part}"),
                    };
                    let _ = write!(
                        new_rels,
                        "<{{}}Relationship Id=\"{id}\" Type=\"{kinds}/{kind}\" Target=\"{target}\"/>"
                    );
                    targets.push((id.clone(), part.clone()));
                    id
                }
            };
            set.push((slot, Some(id)))
        }
        for (slot, part) in refs(want).into_iter().enumerate() {
            carried[slot].clone_from(part)
        }
        let alike = set.is_empty() && same_layout(old, want);
        let source = node.map(|n| (n, &raw[n.range()]));
        if !fresh {
            // Apps differ about a last section that has no properties, so in
            // a file that changes it gets them.
            let last = i + 1 == count && node.is_none() && (added > 0 || !edits.is_empty());
            if !alike || last {
                let xml = section_xml(prefix, source, old, want, &set, r);
                match node {
                    Some(n) => edits.push((n.range(), xml)),
                    None => {
                        let range = body.range();
                        let end = raw[..range.end].rfind("</").ok_or(SETUP)?;
                        edits.push((end..end, xml))
                    }
                }
            }
            at += 1;
            continue;
        }
        // A section that ends where the file has no end of one.
        let xml = section_xml(prefix, source, old, want, &set, r);
        let end = doc.sections.get(i).ok_or(SETUP)?.0;
        // The file has a paragraph more for each section that ends after a
        // table, or at the same place as another.
        let extra: usize = (0..end.saturating_sub(1))
            .map(|b| {
                let ends = doc
                    .sections
                    .iter()
                    .filter(|(e, s)| *e == b + 1 && !s.added)
                    .count();
                let table = matches!(doc.blocks.get(b), Some(Block::Table(_)));
                ends.saturating_sub(usize::from(!table))
            })
            .sum();
        let block = end.checked_sub(1).ok_or(SETUP)? + extra;
        let unit = trace
            .units
            .iter()
            .find(|u| u.blocks.contains(&block))
            .ok_or(SETUP)?;
        if unit.paragraph == 0 {
            if unit.blocks.end != block + 1 {
                return Err(SETUP);
            }
            let after = unit.range.end;
            edits.push((
                after..after,
                format!("<{prefix}:p><{prefix}:pPr>{xml}</{prefix}:pPr></{prefix}:p>"),
            ));
            continue;
        }
        let inside = (unit.blocks.end != block + 1).then_some(block);
        ends.entry(unit.paragraph).or_default().push((inside, xml));
    }
    for (number, ends) in ends {
        let p = paragraph(number).ok_or(SETUP)?;
        match &ends[..] {
            [(None, xml)] => edits.push(section_end(raw, prefix, p, xml)?),
            ends => {
                let unit = trace.units.iter().find(|u| u.paragraph == number);
                let from = unit.ok_or(SETUP)?.blocks.start;
                split(raw, prefix, p, &read.blocks[from..], from, ends, &mut edits)?
            }
        }
    }

    let mut changed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    if !edits.is_empty() {
        let main = splice(raw, edits);
        if main.len() > MAX_XML_ENTRY_BYTES {
            return Err("serialized document.xml exceeds reader 24 MiB part limit");
        }
        changed.insert(path.clone(), main.into_bytes());
    }
    let lines = doc.hyphenation != read.hyphenation || doc.compat != read.compat;
    if doc.section.even != read.section.even || lines {
        let existing = settings_part(&parts);
        let part = existing.map_or("word/settings.xml", |(path, _)| path.as_str());
        let blank = format!(r#"<w:settings xmlns:w="{namespace}"/>"#);
        let mut data = existing
            .map_or(blank.as_bytes(), |(_, d)| d.as_ref())
            .to_vec();
        if doc.section.even != read.section.even {
            data = even_pages(&data, doc.section.even)?.into_bytes();
        }
        if lines {
            data = line_settings(&data, &read, doc)?.into_bytes();
        }
        changed.insert(part.into(), data);
        if existing.is_none() {
            let _ = write!(
                    new_rels,
                    "<{{}}Relationship Id=\"rIdNososSettings\" Type=\"{kinds}/settings\" Target=\"/{part}\"/>"
                );
            let _ = write!(
                    new_types,
                    "<{{}}Override PartName=\"/{part}\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>"
                );
        }
    }
    if !new_rels.is_empty() {
        let blank = no_relationships();
        let data = parts.get(&main_rels).map_or(blank.as_bytes(), |d| d);
        changed.insert(main_rels, append(data, &new_rels)?.into_bytes());
    }
    if !new_types.is_empty() {
        let data = parts.get(TYPES).ok_or("missing document")?;
        changed.insert(TYPES.into(), append(data, &new_types)?.into_bytes());
    }
    // The signature was of the file as it was.
    let unsigned = has_signature(&package);
    if unsigned {
        unsign(&parts, &mut changed)?
    }
    if !changed.is_empty() {
        package = repack(&package, changed, unsigned)?;
    }
    // Read the result back. It must say what the edited document says.
    let reopened = crate::parse(&package)?;
    if reopened.incomplete() {
        return Err("serialized docx exceeds reader budgets");
    }
    let known = links_of(&read);
    let text = if added > 0 {
        outline(doc, true, &known)
    } else {
        outline(&read, false, &known)
    };
    let sections_now = reopened
        .sections
        .iter()
        .map(|(_, s)| s)
        .chain([&reopened.section]);
    if outline(&reopened, false, &known) != text
        || reopened.hyphenation != doc.hyphenation
        || reopened.compat != doc.compat
        || reopened.sections.len() != doc.sections.len()
        || sections_now.zip(sections()).any(|(a, b)| !same(a, b))
        || shown(&reopened) != shown(doc)
    {
        return Err("the saved file would not read back as the edited document");
    }
    Ok(package)
}

/// Apply an advisory Word editing limit. Never replace a password verifier.
pub fn set_restriction(package: &[u8], mode: &str) -> Result<Vec<u8>> {
    if !matches!(
        mode,
        "" | "comments" | "forms" | "readOnly" | "trackedChanges"
    ) {
        return Err("unsupported editing restriction");
    }
    let parts = unpack(package)?;
    let path = main_path(&parts)?;
    let tree = xml(parts.get(&path).ok_or("missing document")?)?;
    let ns = tree.root_element().tag_name().namespace().ok_or(UNSAFE)?;
    let kinds = if ns.starts_with("http://purl.oclc.org/") {
        STRICT
    } else {
        TRANSITIONAL
    };
    let mut changed = BTreeMap::new();
    let wanted = if mode.is_empty() {
        String::new()
    } else {
        format!(r#"<w:documentProtection xmlns:w="{ns}" w:edit="{mode}" w:enforcement="1"/>"#)
    };
    if let Some((part, data)) = settings_part(&parts) {
        let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
        let tree = xml(data)?;
        let root = tree.root_element();
        let mut nodes = root.children().filter(|n| name(*n) == "documentProtection");
        let text = if let Some(n) = nodes.next() {
            if nodes.next().is_some()
                || n.attributes()
                    .any(|a| !matches!(a.name(), "edit" | "enforcement"))
            {
                return Err("protected settings require Word");
            }
            splice(raw, vec![(n.range(), wanted)])
        } else if let Some(n) = root.children().find(|n| {
            n.is_element()
                && !BEFORE_EVEN
                    .iter()
                    .take_while(|tag| **tag != "documentProtection")
                    .any(|tag| *tag == name(*n))
        }) {
            let at = n.range().start;
            splice(raw, vec![(at..at, wanted)])
        } else {
            append(data, &wanted)?
        };
        changed.insert(part.clone(), text.into_bytes());
    } else {
        let rel = part_rels(&path);
        let blank = no_relationships();
        let data = parts.get(&rel).map_or(blank.as_bytes(), |d| d);
        if xml(data)?.descendants().any(|n| {
            attribute(n, "Id") == "rIdNososSettings" || attribute(n, "Type").ends_with("/settings")
        }) {
            return Err(UNSAFE);
        }
        changed.insert(rel,append(data,&format!(r#"<{{}}Relationship Id="rIdNososSettings" Type="{kinds}/settings" Target="/word/settings.xml"/>"#))?.into_bytes());
        changed.insert(TYPES.into(),append(parts.get(TYPES).ok_or("missing document")?,r#"<{}Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>"#)?.into_bytes());
        changed.insert(
            "word/settings.xml".into(),
            format!(r#"<w:settings xmlns:w="{ns}">{wanted}</w:settings>"#).into_bytes(),
        );
    }
    let unsigned = has_signature(package);
    if unsigned {
        unsign(&parts, &mut changed)?
    }
    let output = repack(package, changed, unsigned)?;
    if restriction(&output).unwrap_or_default() != mode {
        return Err(UNSAFE);
    }
    Ok(output)
}

/// Add a document comment at the first body paragraph. Leave existing
/// comments, references and their identifiers intact.
pub fn add_document_comment(package: &[u8], message: &str, author: &str) -> Result<Vec<u8>> {
    anchored(package, message, author, None)
}
fn anchored(
    package: &[u8],
    message: &str,
    author: &str,
    range: Option<crate::edit::DocRange>,
) -> Result<Vec<u8>> {
    if message.trim().is_empty() || message.len() > 65536 {
        return Err("invalid document comment");
    }
    let parts = unpack(package)?;
    let path = main_path(&parts)?;
    let data = parts.get(&path).ok_or("missing document")?;
    let tree = xml(data)?;
    let root = tree.root_element();
    let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
    let kinds = if ns.starts_with("http://purl.oclc.org/") {
        STRICT
    } else {
        TRANSITIONAL
    };
    let para = find(find(root, "body").ok_or(UNSAFE)?, "p").ok_or(UNSAFE)?;
    let mut changed = BTreeMap::new();
    let rel = part_rels(&path);
    let blank = no_relationships();
    let rels = parts.get(&rel).map_or(blank.as_bytes(), |d| d);
    let relationships = xml(rels)?;
    let existing = relationships
        .descendants()
        .find(|n| attribute(*n, "Type").ends_with("/comments"));
    let part = "word/comments.xml";
    let empty = format!(r#"<w:comments xmlns:w="{ns}"/>"#);
    let comments = match (existing, parts.get(part)) {
        (Some(n), Some(data))
            if attribute(n, "TargetMode") != "External"
                && (attribute(n, "Target") == "/word/comments.xml"
                    || (directory(&path) == "word/"
                        && attribute(n, "Target") == "comments.xml")) =>
        {
            &data[..]
        }
        (None, None) => {
            if relationships
                .descendants()
                .any(|n| attribute(n, "Id") == "rIdNososComments")
            {
                return Err(UNSAFE);
            }
            let relationship = format!(
                r#"<{{}}Relationship Id="rIdNososComments" Type="{kinds}/comments" Target="/word/comments.xml"/>"#
            );
            changed.insert(rel, append(rels, &relationship)?.into_bytes());
            let content_type = r#"<{}Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>"#;
            changed.insert(
                TYPES.into(),
                append(parts.get(TYPES).ok_or(UNSAFE)?, content_type)?.into_bytes(),
            );
            empty.as_bytes()
        }
        _ => return Err(UNSAFE),
    };
    let old = xml(comments)?;
    let id = old
        .descendants()
        .filter(|n| name(*n) == "comment")
        .map(|n| attribute(n, "id").parse::<i32>().map_err(|_| UNSAFE))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .max()
        .unwrap_or(-1)
        .checked_add(1)
        .ok_or(UNSAFE)?;
    let mut who = String::new();
    escape_xml_attr(author, &mut who);
    let mut words = String::new();
    escape_xml_text(message, &mut words);
    let date = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let note = format!(
        r#"<w:comment w:date="{date}" xmlns:w="{ns}" w:id="{id}" w:author="{who}"><w:p><w:r><w:t xml:space="preserve">{words}</w:t></w:r></w:p></w:comment>"#
    );
    changed.insert(
        part.into(),
        append(comments, &note.replace("{}", "&#123;&#125;"))?.into_bytes(),
    );
    let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
    let own = &raw[para.range()];
    let reference = format!(r#"<w:r xmlns:w="{ns}"><w:commentReference w:id="{id}"/></w:r>"#);
    let updated = if let Some(at) = own.rfind("</") {
        format!("{}{}{}", &own[..at], reference, &own[at..])
    } else {
        format!("{}{}{}", start_tag(own), reference, end_tag(own))
    };
    if let Some(range) = range {
        changed.insert(
            path,
            super::revisions::anchor(raw, root, range, id, &reference)?.into_bytes(),
        );
    } else {
        changed.insert(
            path,
            splice(raw, vec![(para.range(), updated)]).into_bytes(),
        );
    }
    let unsigned = has_signature(package);
    if unsigned {
        unsign(&parts, &mut changed)?
    }
    let result = repack(package, changed, unsigned)?;
    if crate::parse(&result)?.incomplete() {
        return Err(UNSAFE);
    }
    Ok(result)
}

pub(crate) fn tracking(package: &[u8], enabled: bool) -> Result<Vec<u8>> {
    let parts = unpack(package)?;
    let path = main_path(&parts)?;
    let tree = xml(parts.get(&path).ok_or("missing document")?)?;
    let ns = tree.root_element().tag_name().namespace().ok_or(UNSAFE)?;
    let kinds = if ns.starts_with("http://purl.oclc.org/") {
        STRICT
    } else {
        TRANSITIONAL
    };
    let mut changed = BTreeMap::new();
    let wanted = if !enabled {
        String::new()
    } else {
        format!(r#"<w:trackRevisions xmlns:w="{ns}"/>"#)
    };
    if let Some((part, data)) = settings_part(&parts) {
        let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
        let tree = xml(data)?;
        let root = tree.root_element();
        let mut nodes = root.children().filter(|n| name(*n) == "trackRevisions");
        let text = if let Some(n) = nodes.next() {
            if nodes.next().is_some() || n.attributes().any(|a| !matches!(a.name(), "val")) {
                return Err("protected settings require Word");
            }
            splice(raw, vec![(n.range(), wanted)])
        } else if let Some(n) = root.children().find(|n| {
            n.is_element()
                && !BEFORE_EVEN
                    .iter()
                    .take_while(|tag| **tag != "trackRevisions")
                    .any(|tag| *tag == name(*n))
        }) {
            let at = n.range().start;
            splice(raw, vec![(at..at, wanted)])
        } else {
            append(data, &wanted)?
        };
        changed.insert(part.clone(), text.into_bytes());
    } else {
        let rel = part_rels(&path);
        let blank = no_relationships();
        let data = parts.get(&rel).map_or(blank.as_bytes(), |d| d);
        if xml(data)?.descendants().any(|n| {
            attribute(n, "Id") == "rIdNososSettings" || attribute(n, "Type").ends_with("/settings")
        }) {
            return Err(UNSAFE);
        }
        changed.insert(rel,append(data,&format!(r#"<{{}}Relationship Id="rIdNososSettings" Type="{kinds}/settings" Target="/word/settings.xml"/>"#))?.into_bytes());
        changed.insert(TYPES.into(),append(parts.get(TYPES).ok_or("missing document")?,r#"<{}Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>"#)?.into_bytes());
        changed.insert(
            "word/settings.xml".into(),
            format!(r#"<w:settings xmlns:w="{ns}">{wanted}</w:settings>"#).into_bytes(),
        );
    }
    let unsigned = has_signature(package);
    if unsigned {
        unsign(&parts, &mut changed)?
    }
    let output = repack(package, changed, unsigned)?;
    Ok(output)
}

/// Only write the notes authored here, and of those only the paragraphs that
/// changed. Leave other notes, separator definitions, relationships and
/// embedded objects in their parts.
pub(crate) fn footnotes(package: Vec<u8>, doc: &Document) -> Result<Vec<u8>> {
    if !doc.footnotes.iter().any(|p| p.format.numbered_note) {
        return Ok(package);
    }
    let parts = unpack(&package)?;
    let path = main_path(&parts)?;
    let main = xml(parts.get(&path).ok_or(UNSAFE)?)?;
    let ns = main.root_element().tag_name().namespace().ok_or(UNSAFE)?;
    let kinds = if ns.starts_with("http://purl.oclc.org/") {
        STRICT
    } else {
        TRANSITIONAL
    };
    let part = "word/footnotes.xml";
    let mut changed = BTreeMap::new();
    let rtl = doc
        .footnotes
        .iter()
        .find(|p| p.format.numbered_note)
        .is_some_and(|p| p.format.bidi == Some(true));
    // No `w:jc`: in a paragraph with `w:bidi`, "right" is the far edge.
    let side = if rtl { "<w:bidi/>" } else { "" };
    let empty = format!(
        r#"<w:footnotes xmlns:w="{ns}"><w:footnote w:type="separator" w:id="-1"><w:p><w:pPr>{side}</w:pPr><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:pPr>{side}</w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let source = parts
        .get(part)
        .map_or(Ok(empty), |data| with_prefix(data))?;
    let (raw, said) = scholar::Said::of(&source)?;
    let tree = xml(raw.as_bytes())?;
    // The document as the package has it, when it takes a closer look.
    let mut before = None;
    let mut seen = HashSet::new();
    let mut edits = vec![];
    let mut additions = String::new();
    let mut existing = HashMap::new();
    for n in tree
        .root_element()
        .children()
        .filter(|n| name(*n) == "footnote")
    {
        existing.insert(attribute(n, "id"), n);
    }
    for note in doc.footnotes.iter().filter(|p| p.format.numbered_note) {
        let id = note.format.note.as_deref().ok_or(UNSAFE)?;
        let number = id.parse::<i32>().map_err(|_| UNSAFE)?;
        // The first paragraph has the number, and the others go with it.
        if !seen.insert(id) {
            continue;
        }
        let lines = crate::edit::notes::lines_of(doc, id);
        let mut value = String::new();
        if note.runs.first().is_some_and(|r| !r.text.is_empty()) {
            let bidi = if note.format.bidi == Some(true) {
                "<w:bidi/>"
            } else {
                ""
            };
            value = format!(r#"<w:footnote xmlns:w="{ns}" w:id="{number}">"#);
            for (i, line) in lines.iter().enumerate() {
                let _ = write!(
                    value,
                    r#"<w:p><w:pPr><w:pStyle w:val="NososFootnote"/>{bidi}</w:pPr>"#
                );
                if i == 0 {
                    value.push_str(r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r><w:r><w:tab/></w:r>"#);
                }
                if !line.is_empty() {
                    let _ = write!(
                        value,
                        r#"<w:r><w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr>{}</w:r>"#,
                        scholar::run_text(line)
                    );
                }
                value.push_str("</w:p>");
            }
            value.push_str("</w:footnote>");
        }
        if let Some(old) = existing.get(id) {
            if !old
                .descendants()
                .any(|n| name(n) == "pStyle" && attribute(n, "val") == "NososFootnote")
            {
                return Err(UNSAFE);
            }
            if value.is_empty() {
                // Its mark is gone. What cannot be taken out stays unused.
                if !old.descendants().any(scholar::is_object) {
                    edits.push((old.range(), value));
                }
                continue;
            }
            // Preserve Word's run formatting and other markup on an unrelated edit.
            if scholar::says(*old, &lines) {
                continue;
            }
            if before.is_none() {
                before = Some(crate::parse::parse_traced(&package)?.0);
            }
            let known = before.as_ref().ok_or(UNSAFE)?;
            let known = crate::edit::notes::lines_of(known, id);
            if known != lines {
                edits.extend(scholar::rewritten(*old, &known, &lines)?);
            }
        } else {
            additions.push_str(&value);
        }
    }
    if edits.is_empty() && additions.is_empty() {
        return Ok(package);
    }
    tracing::debug!(
        changes = edits.len(),
        added = !additions.is_empty(),
        "wrote the notes of the document"
    );
    let updated = splice(&raw, edits);
    let updated = append(updated.as_bytes(), &additions.replace("{}", "&#123;&#125;"))?;
    let updated = said.settle(updated, &parts, &mut changed)?;
    changed.insert(part.into(), updated.into_bytes());
    if !parts.contains_key(part) {
        let rel = part_rels(&path);
        let blank = no_relationships();
        let rels = parts.get(&rel).map_or(blank.as_bytes(), |d| d);
        if xml(rels)?.descendants().any(|n| {
            attribute(n, "Id") == "rIdNososNotes" || attribute(n, "Type").ends_with("/footnotes")
        }) {
            return Err(UNSAFE);
        }
        let relationship = format!(
            r#"<{{}}Relationship Id="rIdNososNotes" Type="{kinds}/footnotes" Target="/word/footnotes.xml"/>"#
        );
        changed.insert(rel, append(rels, &relationship)?.into_bytes());
        let content = r#"<{}Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/>"#;
        changed.insert(
            TYPES.into(),
            append(parts.get(TYPES).ok_or(UNSAFE)?, content)?.into_bytes(),
        );
    }
    repack(&package, changed, false)
}
