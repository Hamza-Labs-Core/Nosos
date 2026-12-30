// SPDX-License-Identifier: MPL-2.0
//! Leave source ranges alone unless their endpoints have moved or the user
//! changed them. Insert new boundaries between runs, splitting text as needed.
use super::*;
use crate::edit::links::paragraphs;

type Positions = BTreeMap<String, Vec<(usize, usize, Option<bool>)>>;
fn index(doc: &Document) -> Positions {
    let mut result = BTreeMap::new();
    for (i, (_, p)) in paragraphs(doc).enumerate() {
        let prefix: usize = p
            .runs
            .iter()
            .take_while(|r| r.format.generated_marker)
            .map(|r| r.text.len())
            .sum();
        for m in p.format.anchors.iter().flat_map(|v| v.iter()) {
            result
                .entry(m.name.to_string())
                .or_insert_with(Vec::new)
                .push((i, m.offset.saturating_sub(prefix), m.start));
        }
    }
    result
}

pub(super) fn unchanged(old: &Document, doc: &Document) -> bool {
    paragraphs(old)
        .map(|(_, p)| &p.format.anchors)
        .eq(paragraphs(doc).map(|(_, p)| &p.format.anchors))
}

pub(crate) fn sync(
    raw: String,
    old: Option<(&Document, &roxmltree::Document<'_>)>,
    doc: &Document,
) -> Result<String> {
    let before = old.map(|(d, _)| index(d)).unwrap_or_default();
    let after = index(doc);
    // The table patcher carries a boundary out of a deleted cell when
    // its partner survives. The paragraph model then has just one end.
    // Leave that pair in the patched XML. Explicit removal drops both
    // ends, and replacing a range creates a point (start == None).
    let changed = |key: &str| {
        let was = before.get(key);
        let now = after.get(key);
        was != now
            && !matches!(
                (was.map(Vec::as_slice), now.map(Vec::as_slice)),
                (
                    Some([(_, _, Some(true)), (_, _, Some(false))]),
                    Some([(_, _, Some(_))])
                )
            )
    };
    if before == after {
        return Ok(raw);
    }
    let tree = xml(raw.as_bytes())?;
    let mut highest = 0;
    // A text edit may move either end of a range. Retain both original
    // tags, including their ID and extension attributes. Reserve IDs even
    // when the paragraph patch has already dropped the original tags.
    let mut starts = HashMap::new();
    let mut ends = HashMap::new();
    if let Some((_, source)) = old {
        for node in source
            .descendants()
            .filter(|n| matches!(name(*n), "bookmarkStart" | "bookmarkEnd"))
        {
            let id = attribute(node, "id");
            highest = highest.max(id.parse::<u64>().unwrap_or_default());
            let tag = &source.input_text()[node.range()];
            if name(node) == "bookmarkStart" {
                starts.insert(attribute(node, "name"), (id, tag));
            } else {
                ends.insert(id, tag);
            }
        }
    }
    let mut removed = HashSet::new();
    let mut edits = vec![];
    let mut nodes = vec![];
    for n in tree.descendants().filter(|n| n.is_element()) {
        match name(n) {
            "bookmarkStart" => {
                let id = attribute(n, "id");
                highest = highest.max(id.parse::<u64>().unwrap_or_default());
                let key = attribute(n, "name");
                if before.contains_key(key) && changed(key) {
                    removed.insert(id);
                    edits.push((n.range(), String::new()));
                }
            }
            "p" if !n.ancestors().skip(1).any(|a| name(a) == "p") => nodes.push(n),
            _ => (),
        }
    }
    for n in tree
        .descendants()
        .filter(|n| name(*n) == "bookmarkEnd" && removed.contains(attribute(*n, "id")))
    {
        edits.push((n.range(), String::new()));
    }
    let mut by_para: BTreeMap<usize, BTreeMap<usize, String>> = BTreeMap::new();
    for (key, points) in &after {
        if !changed(key) {
            continue;
        }
        let mut begin = String::new();
        let mut end = String::new();
        if let Some(&(id, tag)) = starts.get(key.as_str()) {
            begin.push_str(tag);
            if let Some(tag) = ends.get(id) {
                end.push_str(tag);
            } else {
                end.push_str("<w:bookmarkEnd w:id=\"");
                escape_xml_attr(id, &mut end);
                end.push_str("\"/>");
            }
        } else {
            highest = highest.checked_add(1).ok_or("invalid selection")?;
            crate::write::bookmark_xml(key, highest, &mut begin, &mut end);
        }
        for &(i, offset, start) in points {
            let at = by_para.entry(i).or_default().entry(offset).or_default();
            if start != Some(false) {
                at.push_str(&begin)
            }
            if start != Some(true) || points.len() == 1 {
                at.push_str(&end)
            }
        }
    }

    let mut skipped = 0;
    let mut block = 0;
    for (i, (at, paragraph)) in paragraphs(doc).enumerate() {
        if !by_para.contains_key(&i) {
            continue;
        }
        // Explicit page breaks are standalone Word paragraphs.
        skipped += doc.blocks[block..at.0]
            .iter()
            .filter(|b| matches!(b, Block::Break))
            .count();
        block = at.0;
        let p = *nodes.get(i + skipped).ok_or("invalid selection")?;
        let mut points = by_para.remove(&i).unwrap_or_default();
        let mut notes = paragraph.runs.iter().filter(|r| r.format.note.is_some());
        let mut offset = 0;
        for t in p.descendants().filter(|n| {
            matches!(
                name(*n),
                "t" | "delText"
                    | "tab"
                    | "br"
                    | "drawing"
                    | "pict"
                    | "sym"
                    | "footnoteReference"
                    | "endnoteReference"
            )
        }) {
            if points.is_empty() {
                break;
            }
            let Some(run) = t.parent().filter(|n| name(*n) == "r") else {
                continue;
            };
            let text = match name(t) {
                "t" | "delText" => t.text().unwrap_or_default(),
                "footnoteReference" | "endnoteReference" => {
                    notes.next().ok_or("invalid selection")?.text.as_str()
                }
                "drawing" | "pict" => "\u{fffc}",
                _ => " ",
            };
            let limit = offset + text.len();
            if let Some(mark) = points.remove(&offset) {
                let pos = t.range().start;
                if t.prev_siblings()
                    .skip(1)
                    .any(|n| n.is_element() && name(n) != "rPr")
                {
                    let source = &raw[run.range()];
                    let props = find(run, "rPr").map_or("", |n| &raw[n.range()]);
                    edits.push((
                        pos..pos,
                        end_tag(source) + &mark + &start_tag(source) + props,
                    ));
                } else {
                    let pos = run.range().start;
                    edits.push((pos..pos, mark));
                }
            }
            if points
                .first_key_value()
                .is_some_and(|(&pos, _)| pos < limit)
            {
                let run_xml = &raw[run.range()];
                let text_xml = &raw[t.range()];
                let props = find(run, "rPr").map_or("", |n| &raw[n.range()]);
                let mut replacement = String::new();
                let mut from = 0;
                while let Some((&pos, _)) = points.first_key_value() {
                    if pos >= limit {
                        break;
                    }
                    let cut = pos - offset;
                    escape_xml_text(
                        text.get(from..cut).ok_or("invalid selection")?,
                        &mut replacement,
                    );
                    replacement += &end_tag(text_xml);
                    replacement += &end_tag(run_xml);
                    replacement += &points.remove(&pos).unwrap_or_default();
                    replacement += &start_tag(run_xml);
                    replacement += props;
                    replacement += &start_tag(text_xml);
                    from = cut;
                }
                escape_xml_text(&text[from..], &mut replacement);
                let content = t.first_child().ok_or("invalid selection")?;
                if content.next_sibling().is_some() {
                    return Err("invalid selection");
                }
                edits.push((content.range(), replacement));
            }
            offset = limit;
        }
        if !points.is_empty() {
            let tail = points.into_values().collect::<String>();
            let full = &raw[p.range()];
            if full.ends_with("/>") {
                edits.push((p.range(), start_tag(full) + &tail + &end_tag(full)));
            } else {
                let pos = p.range().end - end_tag(full).len();
                edits.push((pos..pos, tail));
            }
        }
    }
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let updated = splice(&raw, edits);
    xml(updated.as_bytes())?;
    Ok(updated)
}
