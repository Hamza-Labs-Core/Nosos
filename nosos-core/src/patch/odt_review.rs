// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    edit::{author, DocPos, DocRange, EditSession},
    write::write_odt,
    Comment,
};
const BAD: &str = "the document uses markup that cannot be edited safely";
const NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0""#;
fn escaped(s: &str) -> String {
    let mut out = String::new();
    escape_xml_text(s, &mut out);
    out
}
fn metadata() -> String {
    let who = escaped(&author());
    let date = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    format!("<dc:creator>{who}</dc:creator><dc:date>{date}</dc:date>")
}
fn annotations<'a>(body: Node<'a>) -> Vec<Node<'a>> {
    body.descendants()
        .filter(|n| name(*n) == "annotation")
        .collect()
}
fn body<'a>(root: Node<'a>) -> Result<Node<'a>> {
    find(find(root, "body").ok_or(BAD)?, "text").ok_or(BAD)
}
pub(super) fn notes(doc: &Document) -> Result<Vec<Comment>> {
    let parts = unpack(&write_odt(doc)?)?;
    let tree = xml(parts.get("content.xml").ok_or(BAD)?)?;
    let list = annotations(body(tree.root_element())?);
    let ids: HashMap<_, _> = list
        .iter()
        .enumerate()
        .filter(|(_, n)| !attribute(**n, "name").is_empty())
        .map(|(i, n)| (attribute(*n, "name"), i))
        .collect();
    Ok(list
        .iter()
        .map(|&n| Comment {
            reference: String::new(),
            author: find(n, "creator")
                .and_then(|n| n.text())
                .unwrap_or("")
                .into(),
            text: n
                .children()
                .filter(|p| name(*p) == "p")
                .flat_map(|p| p.descendants())
                .filter(|t| t.is_text())
                .filter_map(|t| t.text())
                .collect(),
            parent: ids.get(attribute(n, "parent-name")).copied(),
            resolved: matches!(attribute(n, "resolved"), "true" | "1"),
        })
        .collect())
}
type Edits = Vec<(Range<usize>, String)>;
fn change(edit: &mut EditSession, f: impl FnOnce(Node<'_>, &str) -> Result<Edits>) -> Result<()> {
    let package = write_odt(edit.document())?;
    let parts = unpack(&package)?;
    let data = parts.get("content.xml").ok_or(BAD)?;
    let tree = xml(data)?;
    let raw = std::str::from_utf8(data).map_err(|_| BAD)?;
    let mut edits = f(body(tree.root_element())?, raw)?;
    edits.sort_by_key(|e| e.0.start);
    if edits.is_empty() || edits.windows(2).any(|w| w[0].0.end > w[1].0.start) {
        return Err(BAD);
    }
    let bytes = repack(
        &package,
        BTreeMap::from([("content.xml".into(), splice(raw, edits).into_bytes())]),
        false,
    )?;
    edit.commit_package(EditSession::open(&bytes)?)
}
fn fresh(body: Node<'_>) -> String {
    let used: HashSet<_> = body
        .descendants()
        .flat_map(|n| [attribute(n, "name"), attribute(n, "id")])
        .collect();
    (1..)
        .map(|i| format!("nosos{i}"))
        .find(|id| !used.contains(id.as_str()) && !used.contains(format!("{id}d").as_str()))
        .unwrap()
}
fn replace(
    body: Node<'_>,
    raw: &str,
    range: DocRange,
    make: impl FnOnce(&str) -> String,
) -> Result<(Range<usize>, String)> {
    let (a, b) = range.ordered();
    if a.block != b.block {
        return Err(BAD);
    }
    let p = body
        .children()
        .filter(|n| matches!(name(*n), "p" | "h" | "table"))
        .nth(a.block)
        .ok_or(BAD)?;
    if name(p) == "table" {
        return Err(BAD);
    }
    let mut offset = 0;
    for t in p.descendants().skip(1) {
        if t.ancestors().skip(1).any(|n| name(n) == "annotation") {
            continue;
        }
        if name(t) == "annotation" {
            offset += 3;
            continue;
        }
        if matches!(name(t), "s" | "tab" | "line-break" | "change" | "note") {
            return Err(BAD);
        }
        if !t.is_text() {
            continue;
        }
        let text = t.text().unwrap_or("");
        if offset <= a.offset && b.offset <= offset + text.len() {
            let lo = a.offset - offset;
            let hi = b.offset - offset;
            let mid = text.get(lo..hi).ok_or(BAD)?;
            return Ok((
                t.range(),
                escaped(&text[..lo]) + &make(mid) + &escaped(&text[hi..]),
            ));
        }
        offset += text.len()
    }
    if a.offset == offset && a == b {
        let own = &raw[p.range()];
        if let Some(i) = own.rfind("</") {
            let at = p.range().start + i;
            return Ok((at..at, make("")));
        }
        return Ok((p.range(), start_tag(own) + &make("") + &end_tag(own)));
    }
    Err(BAD)
}
pub(super) fn comment(
    edit: &mut EditSession,
    range: DocRange,
    index: usize,
    action: &str,
    message: &str,
) -> Result<()> {
    if matches!(action, "add" | "reply" | "edit")
        && (message.trim().is_empty() || message.len() > 65536)
    {
        return Err("invalid document comment");
    }
    change(edit, |body, raw| {
        let list = annotations(body);
        let words = escaped(message);
        let id = fresh(body);
        let note = |relation: &str| {
            format!(
                r#"<office:annotation {NS} office:name="{id}"{relation}>{}<text:p>{words}</text:p></office:annotation>"#,
                metadata()
            )
        };
        if action == "add" {
            return Ok(vec![replace(body, raw, range, |mid| {
                format!(
                    r#"{}{}<office:annotation-end {NS} office:name="{id}"/>"#,
                    note(""),
                    escaped(mid)
                )
            })?]);
        }
        let n = *list.get(index).ok_or(BAD)?;
        let key = attribute(n, "name");
        match action {
            "reply" if !key.is_empty() => {
                let mut parent = String::new();
                escape_xml_attr(key, &mut parent);
                let at = n.range().end;
                Ok(vec![(
                    at..at,
                    note(&format!(r#" loext:parent-name="{parent}""#)),
                )])
            }
            "edit" => {
                let mut edits = vec![];
                for p in n.children().filter(|p| name(*p) == "p") {
                    let new = if edits.is_empty() {
                        format!("<text:p {NS}>{words}</text:p>")
                    } else {
                        String::new()
                    };
                    edits.push((p.range(), new))
                }
                Ok(edits)
            }
            "resolve" => {
                if let Some(a) = n.attributes().find(|a| a.name() == "resolved") {
                    return Ok(vec![(
                        a.range_value(),
                        (!matches!(a.value(), "true" | "1")).to_string(),
                    )]);
                }
                let at =
                    n.range().start + raw[n.range()].find([' ', '>', '\n', '\t']).ok_or(BAD)?;
                Ok(vec![(at..at,r#" xmlns:nr="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0" nr:resolved="true""#.into())])
            }
            "delete" => {
                let mut edits = vec![(n.range(), String::new())];
                if !key.is_empty() {
                    for x in body.descendants().filter(|x| {
                        (name(*x) == "annotation-end" && attribute(*x, "name") == key)
                            || (name(*x) == "annotation" && attribute(*x, "parent-name") == key)
                    }) {
                        edits.push((x.range(), String::new()))
                    }
                }
                Ok(edits)
            }
            _ => Err(BAD),
        }
    })
}
pub(super) fn tracking(edit: &mut EditSession, on: bool) -> Result<()> {
    change(edit, |body, raw| {
        if let Some(n) = find(body, "tracked-changes") {
            if let Some(a) = n.attributes().find(|a| a.name() == "track-changes") {
                return Ok(vec![(a.range_value(), on.to_string())]);
            }
            let at = n.range().start
                + raw[n.range()]
                    .find([' ', '/', '>', '\n', '\t'])
                    .ok_or(BAD)?;
            return Ok(vec![(
                at..at,
                format!(
                    r#" xmlns:nr="urn:oasis:names:tc:opendocument:xmlns:text:1.0" nr:track-changes="{on}""#
                ),
            )]);
        }
        let at = body.range().start + start_tag(&raw[body.range()]).len();
        Ok(vec![(
            at..at,
            format!(r#"<text:tracked-changes {NS} text:track-changes="{on}"/>"#),
        )])
    })
}
pub(super) fn record(edit: &mut EditSession, range: DocRange, text: &str) -> Result<DocPos> {
    let (a, _) = range.ordered();
    change(edit, |body, raw| {
        let id = fresh(body);
        let mut regions = String::new();
        let leaf = replace(body, raw, range, |mid| {
            let mut out = String::new();
            if !text.is_empty() {
                regions += &format!(
                    r#"<text:changed-region {NS} text:id="{id}"><text:insertion><office:change-info>{}</office:change-info></text:insertion></text:changed-region>"#,
                    metadata()
                );
                out += &format!(
                    r#"<text:change-start {NS} text:change-id="{id}"/>{}<text:change-end {NS} text:change-id="{id}"/>"#,
                    escaped(text)
                );
            }
            if !mid.is_empty() {
                regions += &format!(
                    r#"<text:changed-region {NS} text:id="{id}d"><text:deletion><office:change-info>{}</office:change-info><text:p>{}</text:p></text:deletion></text:changed-region>"#,
                    metadata(),
                    escaped(mid)
                );
                out += &format!(r#"<text:change {NS} text:change-id="{id}d"/>"#)
            }
            out
        })?;
        let n = find(body, "tracked-changes").ok_or(BAD)?;
        let own = &raw[n.range()];
        let updated = if let Some(i) = own.rfind("</") {
            format!("{}{regions}{}", &own[..i], &own[i..])
        } else {
            start_tag(own) + &regions + &end_tag(own)
        };
        Ok(vec![(n.range(), updated), leaf])
    })?;
    Ok(DocPos::new(a.block, a.offset + text.len()))
}
pub(super) fn decide(edit: &mut EditSession, index: Option<usize>, accept: bool) -> Result<()> {
    let target = if let Some(i) = index {
        Some(
            crate::review::Review::new(edit.document(), crate::review::View::All)
                .entries
                .get(i)
                .ok_or(BAD)?
                .info
                .source,
        )
    } else {
        None
    };
    change(edit, |body, _| {
        let mut edits = vec![];
        let mut marks: HashMap<&str, Vec<Node<'_>>> = HashMap::new();
        for n in body
            .descendants()
            .filter(|n| matches!(name(*n), "change" | "change-start" | "change-end"))
        {
            marks.entry(attribute(n, "change-id")).or_default().push(n)
        }
        for region in body.descendants().filter(|n| name(*n) == "changed-region") {
            let kind = region.children().find(|n| n.is_element()).ok_or(BAD)?;
            if target.is_some_and(|at| at != kind.range().start) {
                continue;
            }
            let refs = marks.get(attribute(region, "id")).ok_or(BAD)?;
            match (name(kind), refs.as_slice()) {
                ("insertion", [start, end])
                    if name(*start) == "change-start" && name(*end) == "change-end" =>
                {
                    if accept {
                        edits.push((start.range(), String::new()));
                        edits.push((end.range(), String::new()))
                    } else if start.parent() == end.parent() {
                        edits.push((start.range().start..end.range().end, String::new()))
                    } else {
                        return Err(BAD);
                    }
                }
                ("deletion", [at]) => {
                    let words = kind
                        .children()
                        .filter(|p| name(*p) == "p")
                        .flat_map(|p| p.descendants())
                        .filter(|n| n.is_text())
                        .filter_map(|n| n.text())
                        .collect::<String>();
                    edits.push((
                        at.range(),
                        if accept {
                            String::new()
                        } else {
                            escaped(&words)
                        },
                    ))
                }
                _ => return Err(BAD),
            }
            edits.push((region.range(), String::new()))
        }
        Ok(edits)
    })
}
