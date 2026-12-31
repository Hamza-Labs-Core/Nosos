// SPDX-License-Identifier: MPL-2.0
//! Fields in headers and footers. One letter fills them where they are.
//! Several letters are each a section of their own, with their own parts, so
//! that every page shows the recipient it is for.
use super::*;
use std::collections::{BTreeSet, HashMap};

type Node<'a> = roxmltree::Node<'a, 'a>;
type Edits = Vec<(Range<usize>, String)>;

const RELS: &str = "word/_rels/document.xml.rels";
const TYPES: &str = "[Content_Types].xml";
/// The reader takes no more parts than 1024 in a file.
const MAX_PARTS: usize = 1_000;
/// What comes after the numbering of pages in the setup of a section.
const AFTER_NUMBERS: [&str; 13] = [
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
    "footnoteColumns",
    "extLst",
];

/// A header or a footer of the template.
pub(super) struct Side {
    id: String,
    pub path: String,
    pub header: bool,
}

/// The value of an attribute, whatever its prefix.
fn attr<'a>(n: Node<'a>, name: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name() == name)
        .map_or("", |a| a.value())
}

/// The headers and footers the document has, each part once for each of its ids.
pub(super) fn sides(parts: &package::Parts) -> Result<Vec<Side>> {
    let Some(data) = parts.get(RELS) else {
        return Ok(vec![]);
    };
    let tree = package::xml(data)?;
    let mut all = vec![];
    for n in tree.root_element().children().filter(|n| n.is_element()) {
        let kind = attr(n, "Type").rsplit('/').next().unwrap_or("");
        if !matches!(kind, "header" | "footer") || attr(n, "TargetMode") == "External" {
            continue;
        }
        let path = package::part_path("word", attr(n, "Target"));
        if parts.contains_key(&path) {
            all.push(Side {
                id: attr(n, "Id").to_owned(),
                path,
                header: kind == "header",
            })
        }
    }
    Ok(all)
}

/// The text of a part with other text in some places.
fn edited(xml: &str, within: Range<usize>, mut edits: Edits) -> Result<String> {
    const BAD: &str = "invalid merge template";
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::new();
    let mut at = within.start;
    for (range, text) in edits {
        out.push_str(xml.get(at..range.start).ok_or(BAD)?);
        out.push_str(&text);
        at = range.end;
    }
    out.push_str(xml.get(at..within.end).ok_or(BAD)?);
    Ok(out)
}

fn filled(slots: &[Slot], list: &Recipients, row: usize, arabic: bool) -> Result<Edits> {
    slots
        .iter()
        .map(|s| {
            let text = run(&list.value(row, &s.key, arabic)?, &s.props);
            Ok((s.span.clone(), text))
        })
        .collect()
}

/// A header or a footer with fields, read once for all recipients.
struct Filled<'a> {
    side: &'a Side,
    slots: Vec<Slot>,
}
impl Filled<'_> {
    fn part(
        &self,
        parts: &package::Parts,
        list: &Recipients,
        row: usize,
        arabic: bool,
    ) -> Result<Vec<u8>> {
        let data = parts.get(&self.side.path).ok_or("invalid merge template")?;
        let xml = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
        let edits = filled(&self.slots, list, row, arabic)?;
        let out = edited(xml, 0..xml.len(), edits)?;
        package::xml(out.as_bytes())?;
        Ok(out.into_bytes())
    }
}

/// The element that says something of a part, for another part: the relation
/// or the content type, with these attributes changed.
fn copied(xml: &str, n: Node<'_>, values: &[(&str, &str)]) -> Result<String> {
    let mut edits = vec![];
    for (name, value) in values {
        let own = n
            .attributes()
            .find(|a| a.name() == *name)
            .ok_or("invalid merge template")?;
        let mut text = String::new();
        escape_xml_attr(value, &mut text);
        edits.push((own.range_value(), text));
    }
    edited(xml, n.range(), edits)
}

/// Where the setup of a section goes at the end of a letter: into its last
/// paragraph, or into one of its own when that cannot take it.
fn ending(body: Node<'_>, last_content: Option<Node<'_>>, xml: &str) -> (usize, [&'static str; 2]) {
    const OWN: [&str; 2] = [
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/>"#,
        "</w:pPr></w:p>",
    ];
    let end = last_content.map_or(body.range().end, |n| n.range().end);
    let Some(p) = last_content.filter(|n| n.has_tag_name("p") && n.has_children()) else {
        return (end, OWN);
    };
    let first = p.first_element_child();
    match first.filter(|n| n.has_tag_name("pPr")) {
        Some(props) => {
            let closed = xml[props.range()].trim_end().ends_with("/>");
            if closed || props.children().any(|n| n.has_tag_name("sectPr")) {
                return (end, OWN);
            }
            let change = props.children().find(|n| n.has_tag_name("pPrChange"));
            let at = change.map(|n| n.range().start).or_else(|| {
                let own = &xml[props.range()];
                own.rfind("</").map(|at| props.range().start + at)
            });
            at.map_or((end, OWN), |at| (at, ["", ""]))
        }
        None => match first {
            Some(first) => (first.range().start, ["<w:pPr>", "</w:pPr>"]),
            None => (end, OWN),
        },
    }
}

/// The letters of several recipients, or of one, when a header has a field.
pub(super) fn letters(
    bytes: &[u8],
    parts: &package::Parts,
    list: &Recipients,
    rows: &[usize],
    arabic: bool,
) -> Result<Option<Vec<u8>>> {
    const BAD: &str = "invalid merge template";
    let all = sides(parts)?;
    let mut with_fields = vec![];
    let mut seen = BTreeSet::new();
    for side in all.iter().filter(|side| seen.insert(side.path.as_str())) {
        let tree = package::xml(parts.get(&side.path).ok_or(BAD)?)?;
        let slots = slots(tree.root(), tree.input_text());
        if !slots.is_empty() {
            with_fields.push(Filled { side, slots })
        }
    }
    if with_fields.is_empty() {
        return Ok(None);
    }
    let tree = package::xml(parts.get(PART).ok_or(BAD)?)?;
    let xml = tree.input_text();
    let body = tree
        .descendants()
        .find(|n| n.has_tag_name("body"))
        .ok_or(BAD)?;
    let start = body.first_element_child().ok_or(BAD)?.range().start;
    let last = body.last_element_child().ok_or(BAD)?;
    let setup = Some(last).filter(|n| n.has_tag_name("sectPr"));
    let end = setup.map_or(last.range().end, |n| n.range().start);
    let content = match setup {
        Some(setup) => setup.prev_sibling_element(),
        None => Some(last),
    };
    let slots = slots(body, xml);
    let mut changed = BTreeMap::new();
    let [first, others @ ..] = rows else {
        return Err(BAD);
    };
    let first = *first;
    for own in &with_fields {
        changed.insert(own.side.path.clone(), own.part(parts, list, first, arabic)?);
    }
    if others.is_empty() {
        let out = edited(xml, 0..xml.len(), filled(&slots, list, first, arabic)?)?;
        package::xml(out.as_bytes())?;
        changed.insert(PART.to_owned(), out.into_bytes());
        tracing::info!(
            letters = 1,
            headers = with_fields.len(),
            "filled the fields of headers and footers"
        );
        return patch::repack(bytes, changed, false).map(Some);
    }
    if others.len() * with_fields.len() * 2 + parts.len() + 2 > MAX_PARTS {
        return Err("mail merge limit");
    }

    // The sections of the template, and what the first of them does not say.
    let sections: Vec<Node<'_>> = body
        .descendants()
        .filter(|n| {
            let within = |p: Node<'_>| p == body || p.has_tag_name("pPr");
            n.has_tag_name("sectPr") && n.parent().is_some_and(within)
        })
        .collect();
    let named = |section: Node<'_>| -> Vec<(bool, String)> {
        section
            .children()
            .filter(|n| n.has_tag_name("headerReference") || n.has_tag_name("footerReference"))
            .map(|n| {
                let kind = match attr(n, "type") {
                    "" => "default",
                    kind => kind,
                };
                (n.has_tag_name("headerReference"), kind.to_owned())
            })
            .collect()
    };
    let opening = *sections.first().ok_or(BAD)?;
    let own = named(opening);
    let mut missing: Vec<(bool, String)> = sections.iter().flat_map(|s| named(*s)).collect();
    missing.sort();
    missing.dedup();
    missing.retain(|kind| !own.contains(kind));

    let rels_tree = package::xml(parts.get(RELS).ok_or(BAD)?)?;
    let rels = rels_tree.input_text();
    let types_tree = package::xml(parts.get(TYPES).ok_or(BAD)?)?;
    let types = types_tree.input_text();
    let relation = |id: &str| {
        let mut all = rels_tree.root_element().children();
        all.find(|n| attr(*n, "Id") == id)
    };
    let kind_of = |path: &str| {
        let mut all = types_tree.root_element().children();
        all.find(|n| attr(*n, "PartName").strip_prefix('/') == Some(path))
    };
    let mut new_rels = String::new();
    let mut new_types = String::new();
    let mut ids: BTreeSet<String> = rels_tree
        .root_element()
        .children()
        .map(|n| attr(n, "Id").to_owned())
        .collect();
    let mut count = 0usize;
    // A free name for a part like `path`, and a free id for it.
    let mut free = |path: &str, changed: &BTreeMap<String, Vec<u8>>| -> (String, String) {
        let stem = path.strip_suffix(".xml").unwrap_or(path);
        loop {
            count += 1;
            let (part, id) = (format!("{stem}m{count}.xml"), format!("rIdMerge{count}"));
            if !parts.contains_key(&part) && !changed.contains_key(&part) && ids.insert(id.clone())
            {
                return (part, id);
            }
        }
    };
    let mut add = |side: &Side, part: &str, id: &str| -> Result<()> {
        let target = part.strip_prefix("word/").ok_or(BAD)?;
        let relation = relation(&side.id).ok_or(BAD)?;
        new_rels.push_str(&copied(rels, relation, &[("Id", id), ("Target", target)])?);
        let kind = kind_of(&side.path).ok_or(BAD)?;
        new_types.push_str(&copied(types, kind, &[("PartName", &format!("/{part}"))])?);
        Ok(())
    };
    // Pages without a header of their own would show that of the letter before.
    let mut blanks = String::new();
    let told = sections.iter().copied().find(|s| !named(*s).is_empty());
    let relations = relations_of(told.unwrap_or(opening));
    for (header, kind) in &missing {
        let Some(side) = all.iter().find(|side| side.header == *header) else {
            continue;
        };
        let (part, id) = free(&side.path, &changed);
        let tag = if *header { "hdr" } else { "ftr" };
        let blank = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{tag} xmlns:w="{W}"><w:p/></w:{tag}>"#,
            W = body
                .tag_name()
                .namespace()
                .unwrap_or(crate::numbering::W_NS)
        );
        changed.insert(part.clone(), blank.into_bytes());
        add(side, &part, &id)?;
        let which = if *header { "header" } else { "footer" };
        blanks.push_str(&format!(
            r#"<w:{which}Reference w:type="{kind}" r:id="{id}" xmlns:r="{relations}"/>"#
        ));
    }

    let references: Vec<(Range<usize>, String)> = sections
        .iter()
        .flat_map(|s| s.children())
        .filter(|n| n.has_tag_name("headerReference") || n.has_tag_name("footerReference"))
        .filter_map(|n| {
            let id = n.attributes().find(|a| a.name() == "id")?;
            Some((id.range_value(), id.value().to_owned()))
        })
        .collect();
    let (tail, around) = ending(body, content, xml);
    let mut out = xml[..start].to_owned();
    for (i, &row) in rows.iter().enumerate() {
        let mut edits = filled(&slots, list, row, arabic)?;
        if i > 0 {
            let mut now = HashMap::new();
            for own in &with_fields {
                let (part, id) = free(&own.side.path, &changed);
                changed.insert(part.clone(), own.part(parts, list, row, arabic)?);
                let (dir, file) = own.side.path.rsplit_once('/').ok_or(BAD)?;
                if let Some(data) = parts.get(&format!("{dir}/_rels/{file}.rels")) {
                    let file = part.rsplit('/').next().unwrap_or(&part);
                    changed.insert(format!("{dir}/_rels/{file}.rels"), data.to_vec());
                }
                add(own.side, &part, &id)?;
                now.insert(own.side.path.as_str(), id);
            }
            for (range, id) in &references {
                let side = all.iter().find(|side| side.id == *id);
                if let Some(id) = side.and_then(|side| now.get(side.path.as_str())) {
                    edits.push((range.clone(), id.clone()))
                }
            }
            edits.extend(begins_on_a_page(opening, xml, &blanks));
        }
        let within = |range: &Range<usize>| range.start < end;
        let (mut edits, setup_edits): (Edits, Edits) =
            edits.into_iter().partition(|(range, _)| within(range));
        let setup = match setup {
            Some(setup) => edited(xml, setup.range(), setup_edits)?,
            None => String::new(),
        };
        if i + 1 < rows.len() {
            let setup = if setup.is_empty() {
                "<w:sectPr/>"
            } else {
                &setup
            };
            edits.push((tail..tail, format!("{}{setup}{}", around[0], around[1])));
            out.push_str(&edited(xml, start..end, edits)?);
        } else {
            out.push_str(&edited(xml, start..end, edits)?);
            out.push_str(&setup);
        }
        if out.len() > 24 << 20 {
            return Err("mail merge limit");
        }
    }
    out.push_str(&xml[last.range().end..]);
    package::xml(out.as_bytes())?;
    changed.insert(PART.to_owned(), out.into_bytes());
    for (path, xml, new) in [(RELS, rels, new_rels), (TYPES, types, new_types)] {
        let at = xml.rfind("</").ok_or(BAD)?;
        let next = format!("{}{new}{}", &xml[..at], &xml[at..]);
        package::xml(next.as_bytes())?;
        changed.insert(path.to_owned(), next.into_bytes());
    }
    tracing::info!(
        letters = rows.len(),
        headers = with_fields.len(),
        parts = changed.len(),
        "each letter is a section with its own headers and footers"
    );
    patch::repack(bytes, changed, false).map(Some)
}

/// The namespace of relationships that this document uses.
fn relations_of(section: Node<'_>) -> &str {
    section
        .children()
        .flat_map(|n| n.attributes())
        .find(|a| a.name() == "id" && a.namespace().is_some())
        .and_then(|a| a.namespace())
        .unwrap_or("http://schemas.openxmlformats.org/officeDocument/2006/relationships")
}

/// A letter after another one begins on a page of its own, which is page 1,
/// and says for itself which of its headers are empty.
fn begins_on_a_page(section: Node<'_>, xml: &str, blanks: &str) -> Edits {
    let mut edits = vec![];
    let head = section.range().start;
    let own = &xml[section.range()];
    if own.ends_with("/>") {
        // It has nothing in it yet, so it gets an end of its own.
        let (begin, end) = (patch::start_tag(own), patch::end_tag(own));
        let all = format!(r#"{begin}{blanks}<w:pgNumType w:start="1"/>{end}"#);
        return vec![(section.range(), all)];
    }
    let last = own.rfind("</").map(|at| head + at);
    let children = || section.children().filter(|n| n.is_element());
    if !blanks.is_empty() {
        // The references come first of all.
        let first = children().next().map(|n| n.range().start);
        if let Some(at) = first.or(last) {
            edits.push((at..at, blanks.to_owned()))
        }
    }
    if let Some(kind) = children().find(|n| n.has_tag_name("type")) {
        let flows = ["continuous", "nextColumn"];
        let value = kind.attributes().find(|a| a.name() == "val");
        if let Some(value) = value.filter(|a| flows.contains(&a.value())) {
            edits.push((value.range_value(), "nextPage".into()))
        }
    }
    let numbers = children().find(|n| n.has_tag_name("pgNumType"));
    let fresh = match numbers {
        Some(n) if n.attributes().any(|a| a.name() == "start") => None,
        Some(n) => {
            let name = xml[n.range()]
                .find("pgNumType")
                .map(|at| at + "pgNumType".len());
            name.map(|at| (n.range().start + at, r#" w:start="1""#.to_owned()))
        }
        None => {
            let after = |n: &Node<'_>| AFTER_NUMBERS.contains(&n.tag_name().name());
            let at = children().find(after).map(|n| n.range().start);
            at.or(last)
                .map(|at| (at, r#"<w:pgNumType w:start="1"/>"#.to_owned()))
        }
    };
    edits.extend(fresh.map(|(at, text)| (at..at, text)));
    edits
}
