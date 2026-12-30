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
fn content_text(text: &str) -> String {
    let mut out = String::new();
    crate::write::odt::words(text, &mut out);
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
                .map(crate::parse::odt_words)
                .collect::<Vec<_>>()
                .join("\n"),
            parent: ids.get(attribute(n, "parent-name")).copied(),
            resolved: matches!(attribute(n, "resolved"), "true" | "1"),
        })
        .collect())
}
type Edits = Vec<(Range<usize>, String)>;
fn change(
    edit: &mut EditSession,
    f: impl FnOnce(Node<'_>, &Parts, &str) -> Result<Edits>,
) -> Result<()> {
    let package = write_odt(edit.document())?;
    change_in(edit, &package, f)
}
/// Change the text of `package`, which is what the document is as a file.
fn change_in(
    edit: &mut EditSession,
    package: &[u8],
    f: impl FnOnce(Node<'_>, &Parts, &str) -> Result<Edits>,
) -> Result<()> {
    let parts = unpack(package)?;
    let data = parts.get("content.xml").ok_or(BAD)?;
    let tree = xml(data)?;
    let raw = std::str::from_utf8(data).map_err(|_| BAD)?;
    let mut edits = f(body(tree.root_element())?, &parts, raw)?;
    edits.sort_by_key(|e| e.0.start);
    if edits.is_empty() || edits.windows(2).any(|w| w[0].0.end > w[1].0.start) {
        return Err(BAD);
    }
    let bytes = repack(
        package,
        BTreeMap::from([("content.xml".into(), splice(raw, edits).into_bytes())]),
        false,
    )?;
    let mut next = crate::parse(&bytes)?;
    if edit.document().odt_origin.is_none() {
        // The package was only a way to make the change, and is no file of the
        // user.
        next.odt_origin = None
    }
    edit.commit_package(EditSession::from_document(next))
}
fn fresh(body: Node<'_>) -> String {
    // Style names outlive the revisions that introduced them. Reserve the
    // numeric prefix for every derived id, including deleted text fragments.
    let used: HashSet<usize> = body
        .document()
        .descendants()
        .flat_map(|n| [attribute(n, "name"), attribute(n, "id")])
        .filter_map(|v| v.strip_prefix("nosos"))
        .filter_map(|s| s.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .collect();
    let i = (1usize..).find(|i| !used.contains(i)).unwrap();
    format!("nosos{i}")
}
/// The element of each block, in the order the reader has them. There is none
/// for one in a list or an index, whose text is not all in the element.
fn blocks<'a>(n: Node<'a>, plain: bool, out: &mut Vec<Option<Node<'a>>>) {
    for x in n.children() {
        match name(x) {
            "p" | "h" | "table" => out.push(plain.then_some(x)),
            "section" => blocks(x, plain, out),
            "list" | "list-item" | "list-header" | "index-title" | "index-body" => {
                blocks(x, false, out)
            }
            "table-of-content" | "alphabetical-index" | "illustration-index" | "table-index"
            | "object-index" | "user-index" | "bibliography" => {
                if let Some(entries) = find(x, "index-body") {
                    blocks(entries, false, out)
                }
            }
            _ => (),
        }
    }
}
fn paragraph<'a>(body: Node<'a>, i: usize) -> Result<Node<'a>> {
    let mut all = vec![];
    blocks(body, true, &mut all);
    all.get(i)
        .copied()
        .flatten()
        .filter(|n| matches!(name(*n), "p" | "h"))
        .ok_or(BAD)
}
fn append_region(body: Node<'_>, raw: &str, regions: &str) -> Result<(Range<usize>, String)> {
    let n = find(body, "tracked-changes").ok_or(BAD)?;
    let own = &raw[n.range()];
    let updated = if let Some(i) = own.rfind("</") {
        format!("{}{regions}{}", &own[..i], &own[i..])
    } else {
        start_tag(own) + regions + &end_tag(own)
    };
    Ok((n.range(), updated))
}
fn attribute_value(s: &str) -> String {
    let mut out = String::new();
    escape_xml_attr(s, &mut out);
    out
}
const REVIEW: &str = r#"xmlns:nr="urn:nosos:review:1""#;
pub(super) fn paragraph_break(edit: &mut EditSession, pos: DocPos, split: bool) -> Result<DocPos> {
    change(edit, |body, parts, raw| {
        let p = paragraph(body, pos.block)?;
        let id = fresh(body);
        let (boundary, kind, payload) = if split {
            let marker = format!(r#"<text:change-start {NS} text:change-id="{id}"/>"#);
            let (range, content) =
                replace(body, parts, raw, DocRange::collapsed(pos), true, |_| {
                    marker.clone()
                })?;
            let mut close = String::new();
            let mut open = String::new();
            // The place is in a text, or right before or after a node. What is
            // around that node is around the place too, and not the node itself:
            // a range ends after the closing tag.
            let at = p.descendants().skip(1).find(|n| {
                let own = text_range(raw, *n)
                    .filter(|_| n.is_text())
                    .unwrap_or_else(|| n.range());
                (n.is_text() && own.start <= range.start && range.end <= own.end)
                    || (range.is_empty() && (own.start == range.start || own.end == range.start))
            });
            if let Some(t) = at {
                for wrapper in t.ancestors().skip(1).take_while(|n| *n != p) {
                    if !matches!(name(wrapper), "span" | "a") {
                        return Err(BAD);
                    }
                    close += &end_tag(&raw[wrapper.range()]);
                    open = start_tag(&raw[wrapper.range()]) + &open;
                }
            }
            let own = &raw[p.range()];
            let cut = format!(
                r#"{close}{marker}{}{}<text:change-end {NS} text:change-id="{id}"/>{open}"#,
                end_tag(own),
                start_tag(own)
            );
            (
                (range, content.replacen(&marker, &cut, 1)),
                "insertion",
                String::new(),
            )
        } else {
            let next = p
                .next_sibling_element()
                .filter(|n| name(*n) == name(p))
                .ok_or(BAD)?;
            // An end that was added cannot be deleted before that is decided:
            // the marks of the two changes would be in each other.
            let scopes = mark_scopes(body);
            let added = |n| matches!(mark(&scopes, n), Some((MarkScope::ParagraphBreak, true)));
            if open_before(body, next, &scopes) > 0 || p.descendants().any(added) {
                return Err(BAD);
            }
            let own = &raw[p.range()];
            let other = &raw[next.range()];
            let style = attribute_value(attribute(next, "style-name"));
            let start = p.range().start + own.rfind("</").ok_or(BAD)?;
            let end = next.range().start + start_tag(other).len();
            if other.ends_with("/>") {
                return Err(BAD);
            }
            (
                (
                    start..end,
                    format!(r#"<text:change {NS} text:change-id="{id}"/>"#),
                ),
                "deletion",
                format!(r#"<text:p/><text:p text:style-name="{style}"/>"#),
            )
        };
        let region = format!(
            r#"<text:changed-region {NS} {REVIEW} nr:paragraph-break="true" xml:id="{id}" text:id="{id}"><text:{kind}><office:change-info>{}</office:change-info>{payload}</text:{kind}></text:changed-region>"#,
            metadata()
        );
        Ok(vec![boundary, append_region(body, raw, &region)?])
    })?;
    Ok(if split {
        DocPos::new(pos.block + 1, 0)
    } else {
        pos
    })
}
const DRAWING: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
/// Whether the reader has a formula for this element, and nothing else of it.
fn is_equation(parts: &Parts, n: Node<'_>) -> bool {
    let object = find(n, "object").unwrap_or(n);
    let path = attribute(object, "href")
        .trim_start_matches("./")
        .trim_end_matches('/');
    let part = if name(object) == "object" && !path.is_empty() {
        parts.get(&format!("{path}/content.xml"))
    } else {
        None
    };
    let tree = part.and_then(|bytes| xml(bytes).ok());
    let root = tree
        .as_ref()
        .map_or(object, roxmltree::Document::root_element);
    let math = if name(root) == "math" {
        Some(root)
    } else {
        find(root, "math")
    };
    math.is_some_and(|m| crate::Equation::read(m, &crate::Format::default(), None).is_some())
}
/// The number the reader gives a note: footnotes and endnotes are counted
/// apart, and the words of a text box have none.
fn note_number(body: Node<'_>, n: Node<'_>) -> usize {
    let end = |x| attribute(x, "note-class") == "endnote";
    body.descendants()
        .take_while(|x| x.range().start < n.range().start)
        .filter(|x| name(*x) == "note" && end(*x) == end(n))
        .filter(|x| {
            !x.ancestors()
                .any(|a| matches!(name(a), "text-box" | "tracked-changes"))
        })
        .count()
        + 1
}
/// The spaces, the tab or the line break that this element is.
fn blank(t: Node<'_>) -> Option<String> {
    Some(match name(t) {
        "s" => " ".repeat(attribute(t, "c").parse::<usize>().unwrap_or(1).min(256)),
        "tab" => "\t".to_owned(),
        "line-break" => "\n".to_owned(),
        _ => return None,
    })
}
/// The bytes of text the reader has for a node with all that is in it. This is
/// `inline` in `parse.rs` for OpenDocument text, and has to agree with it.
fn inline_size(body: Node<'_>, parts: &Parts, n: Node<'_>) -> Result<usize> {
    const OBJECT: usize = '\u{fffc}'.len_utf8();
    if n.is_text() {
        return Ok(n.text().unwrap_or_default().len());
    }
    if let Some(text) = blank(n) {
        return Ok(text.len());
    }
    Ok(match name(n) {
        "math" | "frame" | "object" if is_equation(parts, n) => OBJECT,
        "math" | "object" | "oleObject" | "control" | "object-ole" | "plugin" | "applet"
        | "floating-frame" | "script" | "scripts" | "binary-data" | "tracked-changes"
        | "annotation-end" | "change-start" | "change-end" => 0,
        "desc" | "title" if n.parent_element().is_some_and(|p| name(p) == "frame") => 0,
        "image" | "text-box" => OBJECT,
        "rect" | "ellipse" if !matches!(attribute(n, "anchor-type"), "" | "as-char") => OBJECT,
        "annotation" => "[*]".len(),
        "note" => format!("[{}]", note_number(body, n)).len(),
        "change" => {
            let id = attribute(n, "change-id");
            let region = find(body, "tracked-changes")
                .and_then(|n| n.children().find(|x| attribute(*x, "id") == id))
                .ok_or(BAD)?;
            find(region, "deletion").map_or(0, |d| crate::parse::odt_words(d).len())
        }
        "page-number" | "page-count" if !n.has_children() => 1,
        _ => {
            let mut size = 0;
            for x in n.children() {
                size += inline_size(body, parts, x)?;
            }
            size
        }
    })
}
/// The bytes of an element that is one thing in the text, whatever is in it.
/// There are none for one whose words are words of the paragraph.
fn opaque_size(body: Node<'_>, parts: &Parts, t: Node<'_>) -> Result<Option<usize>> {
    let opaque = match name(t) {
        "a" => false,
        "math" | "frame" | "object" | "oleObject" | "control" | "object-ole" | "plugin"
        | "applet" | "floating-frame" | "script" | "scripts" | "binary-data"
        | "tracked-changes" | "annotation" | "annotation-end" | "note" | "change"
        | "change-start" | "change-end" | "bookmark" | "bookmark-start" | "bookmark-end"
        | "soft-page-break" | "image" | "text-box" | "rect" | "ellipse" => true,
        "page-number" | "page-count" => !t.has_children(),
        _ => t.tag_name().namespace() == Some(DRAWING),
    };
    if !opaque {
        return Ok(None);
    }
    inline_size(body, parts, t).map(Some)
}
/// Whether the range has a part of the `size` bytes at `offset`, or all of them.
fn overlaps(a: DocPos, b: DocPos, offset: usize, size: usize) -> bool {
    size > 0 && a.offset < offset + size && offset < b.offset
}
/// What the two marks of a change are around.
#[derive(Clone, Copy)]
enum MarkScope {
    /// Words that were added.
    Insertion,
    /// Words with a new look.
    Look,
    /// The end of a paragraph. The marks are the last thing in it and the first
    /// in the next one.
    ParagraphBreak,
    /// All that is in a paragraph with a new look.
    ParagraphLook,
}
fn mark_scopes<'a>(body: Node<'a>) -> HashMap<&'a str, MarkScope> {
    let regions = find(body, "tracked-changes");
    let regions = regions.into_iter().flat_map(|n| n.children());
    regions
        .filter(|n| name(*n) == "changed-region")
        .map(|n| {
            let scope = if attribute(n, "paragraph-break") == "true" {
                MarkScope::ParagraphBreak
            } else if attribute(n, "scope") == "paragraph" {
                MarkScope::ParagraphLook
            } else if find(n, "insertion").is_some() {
                MarkScope::Insertion
            } else {
                MarkScope::Look
            };
            (attribute(n, "id"), scope)
        })
        .collect()
}
/// The scope of a mark, and whether it is the first of the two.
fn mark(scopes: &HashMap<&str, MarkScope>, n: Node<'_>) -> Option<(MarkScope, bool)> {
    let first = match name(n) {
        "change-start" => true,
        "change-end" => false,
        _ => return None,
    };
    // The reader passes over a mark of no change.
    let scope = scopes.get(attribute(n, "change-id")).copied();
    Some((scope.unwrap_or(MarkScope::Look), first))
}
/// How many insertions are open after this node, from how many before it.
fn still_open(open: usize, mark: Option<(MarkScope, bool)>) -> usize {
    match mark {
        Some((MarkScope::Insertion, true)) => open + 1,
        Some((MarkScope::Insertion, false)) => open.saturating_sub(1),
        _ => open,
    }
}
/// How many insertions that started in other paragraphs are open in this one.
fn open_before(body: Node<'_>, p: Node<'_>, scopes: &HashMap<&str, MarkScope>) -> usize {
    body.descendants()
        .take_while(|n| n.range().start < p.range().start)
        .fold(0, |open, n| still_open(open, mark(scopes, n)))
}
/// Where a text is in the file. The reader joins text and CDATA beside it to
/// one node, whose own range is only that of the first piece.
fn text_range(raw: &str, t: Node<'_>) -> Option<Range<usize>> {
    let start = t.range().start;
    let end = if let Some(next) = t.next_sibling() {
        next.range().start
    } else {
        // The last tag of the parent is the one that closes it, whatever is in
        // the text.
        let own = t.parent()?.range();
        own.start + raw[own].rfind("</")?
    };
    (start <= end).then_some(start..end)
}
/// Change the text of a range. A place between two characters is outside of the
/// changes and comments that end or start there. With `apart`, it cannot be in
/// a tracked insertion either.
fn replace(
    body: Node<'_>,
    parts: &Parts,
    raw: &str,
    range: DocRange,
    apart: bool,
    make: impl FnOnce(&str) -> String,
) -> Result<(Range<usize>, String)> {
    let (a, b) = range.ordered();
    if a.block != b.block {
        return Err(BAD);
    }
    let p = paragraph(body, a.block)?;
    let scopes = mark_scopes(body);
    let mut open = open_before(body, p, &scopes);
    // The last place found for a range of no text. It is always beside a node,
    // so that no tag is cut.
    let mut place = None;
    let mut offset = 0;
    let mut skip_until = 0;
    for t in p.descendants().skip(1) {
        if t.range().start < skip_until {
            continue;
        }
        let here = a == b && a.offset == offset;
        let mark = mark(&scopes, t);
        if let Some((scope, first)) = mark {
            let before = match scope {
                MarkScope::Insertion | MarkScope::Look | MarkScope::ParagraphBreak => first,
                MarkScope::ParagraphLook => !first,
            };
            if here && before {
                place.get_or_insert(t.range().start);
                break;
            }
            open = still_open(open, mark);
            if here && matches!(scope, MarkScope::Insertion | MarkScope::Look) {
                place = Some(t.range().end);
            }
            continue;
        }
        if here && name(t) == "annotation-end" {
            place = Some(t.range().end);
            continue;
        }
        let whole = if let Some(text) = blank(t) {
            Some((text.len(), true))
        } else {
            // Nothing is put before what has no text, but for a deletion.
            opaque_size(body, parts, t)?.map(|size| (size, size > 0 || name(t) == "change"))
        };
        if let Some((size, stops)) = whole {
            skip_until = t.range().end;
            if here && stops {
                place.get_or_insert(t.range().start);
                break;
            }
            if overlaps(a, b, offset, size) {
                return Err(BAD);
            }
            offset += size;
            continue;
        }
        if !t.is_text() {
            continue;
        }
        if here {
            place.get_or_insert(t.range().start);
            break;
        }
        let text = t.text().unwrap_or("");
        let end = offset + text.len();
        let span = text_range(raw, t).ok_or(BAD)?;
        if a == b && a.offset == end {
            // A mark after this text can end what the text is in.
            place = Some(span.end);
        } else if offset <= a.offset && b.offset <= end {
            if apart && open > 0 {
                return Err(BAD);
            }
            let lo = a.offset - offset;
            let hi = b.offset - offset;
            let mid = text.get(lo..hi).ok_or(BAD)?;
            if &raw[span.start..span.end] == text {
                return Ok((span.start + lo..span.start + hi, make(mid)));
            }
            return Ok((
                span,
                escaped(&text[..lo]) + &make(mid) + &escaped(&text[hi..]),
            ));
        }
        offset = end
    }
    if a.offset != offset || a != b || (apart && open > 0) {
        return Err(BAD);
    }
    let own = &raw[p.range()];
    let last = own.rfind("</").map(|i| p.range().start + i);
    if let Some(at) = place.or(last) {
        return Ok((at..at, make("")));
    }
    Ok((p.range(), start_tag(own) + &make("") + &end_tag(own)))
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
    change(edit, |body, parts, raw| {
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
            return Ok(vec![replace(body, parts, raw, range, false, |mid| {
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
    change(edit, |body, _, raw| {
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
    change(edit, |body, parts, raw| {
        let id = fresh(body);
        let mut regions = String::new();
        let (_, b) = range.ordered();
        let mut edits = vec![];
        let mut inserted = String::new();
        if !text.is_empty() {
            regions += &format!(
                r#"<text:changed-region {NS} xml:id="{id}" text:id="{id}"><text:insertion><office:change-info>{}</office:change-info></text:insertion></text:changed-region>"#,
                metadata()
            );
            inserted = format!(
                r#"<text:change-start {NS} text:change-id="{id}"/>{}<text:change-end {NS} text:change-id="{id}"/>"#,
                content_text(text)
            );
        }
        if a == b {
            edits.push(replace(body, parts, raw, range, true, |_| inserted)?);
        } else {
            let p = paragraph(body, a.block)?;
            let scopes = mark_scopes(body);
            let mut open = open_before(body, p, &scopes);
            let mut offset = 0;
            let mut skip_until = 0;
            for t in p.descendants().skip(1) {
                if offset >= b.offset {
                    break;
                }
                if t.range().start < skip_until {
                    continue;
                }
                let mark = mark(&scopes, t);
                // Neither mark of an insertion is among the deleted words.
                if a.offset < offset && matches!(mark, Some((MarkScope::Insertion, _))) {
                    return Err(BAD);
                }
                open = still_open(open, mark);
                if let Some(size) = opaque_size(body, parts, t)? {
                    skip_until = t.range().end;
                    // A deleted break has no text, and still ends the words
                    // that can be deleted with one mark.
                    if overlaps(a, b, offset, size) || name(t) == "change" && offset > a.offset {
                        return Err(BAD);
                    }
                    offset += size;
                    continue;
                }
                let text = match blank(t) {
                    Some(text) => text,
                    None if t.is_text() => t.text().unwrap_or("").to_owned(),
                    None => continue,
                };
                let from = offset;
                offset += text.len();
                if offset <= a.offset {
                    continue;
                }
                let lo = a.offset.saturating_sub(from);
                let hi = b.offset.min(offset) - from;
                let mid = text.get(lo..hi).ok_or(BAD)?;
                if mid.is_empty() {
                    continue;
                }
                // No change is put in an insertion: rejecting that one takes
                // out all that is between its marks.
                if open > 0 {
                    return Err(BAD);
                }
                let key = format!("{id}del{}", edits.len());
                if raw.contains(&key) {
                    return Err(BAD);
                }
                regions += &format!(
                    r#"<text:changed-region {NS} xml:id="{key}" text:id="{key}"><text:deletion><office:change-info>{}</office:change-info><text:p>{}</text:p></text:deletion></text:changed-region>"#,
                    metadata(),
                    escaped(mid)
                );
                let marker = format!(r#"<text:change {NS} text:change-id="{key}"/>"#);
                let span = if t.is_text() {
                    text_range(raw, t).ok_or(BAD)?
                } else {
                    t.range()
                };
                edits.push((
                    span,
                    escaped(&text[..lo]) + &inserted + &marker + &escaped(&text[hi..]),
                ));
                inserted.clear();
            }
            if offset < b.offset || edits.is_empty() {
                return Err(BAD);
            }
        }
        edits.push(append_region(body, raw, &regions)?);
        Ok(edits)
    })?;
    Ok(DocPos::new(a.block, a.offset + text.len()))
}
pub(super) fn decide(edit: &mut EditSession, index: Option<usize>, accept: bool) -> Result<()> {
    let package = write_odt(edit.document())?;
    let target = if let Some(i) = index {
        // A text that is written anew has its changes in other places than the
        // file it came in.
        let entries =
            |doc: &Document| crate::review::Review::new(doc, crate::review::View::All).entries;
        let shown = entries(edit.document());
        let written = entries(&crate::parse(&package)?);
        let (old, new) = (shown.get(i).ok_or(BAD)?, written.get(i).ok_or(BAD)?);
        if shown.len() != written.len() || old.info.kind != new.info.kind {
            return Err(BAD);
        }
        Some(new.info.source)
    } else {
        None
    };
    change_in(edit, &package, |body, _, raw| {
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
            let structural = attribute(region, "paragraph-break") == "true";
            match (name(kind), refs.as_slice()) {
                ("insertion", [start, end]) if structural && !accept => {
                    let p = start.parent_element().ok_or(BAD)?;
                    let next = end.parent_element().ok_or(BAD)?;
                    if p.next_sibling_element() != Some(next)
                        || start.next_sibling().is_some()
                        || end.prev_sibling().is_some()
                    {
                        return Err(BAD);
                    }
                    edits.push((start.range().start..end.range().end, String::new()))
                }
                ("deletion", [at]) if structural && !accept => {
                    let p = at
                        .parent_element()
                        .filter(|n| matches!(name(*n), "p" | "h"))
                        .ok_or(BAD)?;
                    let style = kind.children().rfind(|n| name(*n) == "p").ok_or(BAD)?;
                    let value = attribute_value(attribute(style, "style-name"));
                    edits.push((
                        at.range(),
                        format!(
                            r#"{}<text:{} {NS} text:style-name="{value}">"#,
                            end_tag(&raw[p.range()]),
                            name(p)
                        ),
                    ));
                }
                ("format-change", [start, end]) => {
                    let scope = attribute(region, "scope");
                    if !accept {
                        match scope {
                            "paragraph" => {
                                let p = start.parent_element().ok_or(BAD)?;
                                let style = p
                                    .attributes()
                                    .find(|a| a.name() == "style-name")
                                    .ok_or(BAD)?;
                                edits.push((
                                    style.range_value(),
                                    attribute_value(attribute(region, "previous-style")),
                                ));
                            }
                            "text" => {
                                let span = start
                                    .next_sibling_element()
                                    .filter(|n| {
                                        name(*n) == "span" && n.next_sibling_element() == Some(*end)
                                    })
                                    .ok_or(BAD)?;
                                let own = &raw[span.range()];
                                edits.push((
                                    span.range().start..span.range().start + start_tag(own).len(),
                                    String::new(),
                                ));
                                edits.push((
                                    span.range().start + own.rfind("</").ok_or(BAD)?
                                        ..span.range().end,
                                    String::new(),
                                ));
                            }
                            _ => return Err(BAD),
                        }
                    }
                    edits.push((start.range(), String::new()));
                    edits.push((end.range(), String::new()));
                }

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
                    let words = crate::parse::odt_words(kind);
                    edits.push((
                        at.range(),
                        if accept {
                            String::new()
                        } else {
                            content_text(&words)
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

pub(crate) fn format(
    edit: &mut EditSession,
    range: DocRange,
    run: Option<&crate::edit::RunFormatPatch>,
    para: Option<&crate::edit::ParaFormatPatch>,
) -> Result<()> {
    use crate::write::odt::{paragraph_properties, text_properties};
    let (a, b) = range.ordered();
    let mut changes = vec![];
    for i in a.block..=b.block {
        let Some(Block::Paragraph(p)) = edit.document().blocks.get(i) else {
            return Err(BAD);
        };
        if let Some(patch) = para {
            let mut f = p.format.clone();
            patch.apply_to(&mut f);
            changes.push((
                i,
                0,
                0,
                paragraph_properties(&f, edit.document().section.rtl == Some(true)),
            ));
        } else if let Some(patch) = run {
            let mut offset = 0;
            for r in &p.runs {
                let end = offset + r.text.len();
                let lo = if i == a.block {
                    offset.max(a.offset)
                } else {
                    offset
                };
                let hi = if i == b.block { end.min(b.offset) } else { end };
                // A picture or a formula has no look of text to change.
                if lo < hi && r.format.object != 0 && r.text.contains('\u{fffc}') {
                    return Err(BAD);
                }
                if lo < hi && r.format.object == 0 && r.format.change != Some(Change::Deletion) {
                    let mut f = r.format.clone();
                    patch.apply_to(&mut f);
                    let props = text_properties(&f, &mut Default::default());
                    // The ODF writer emits spaces, tabs and line breaks as
                    // separate XML elements. Never span them with a text edit.
                    let selected = r.text.get(lo - offset..hi - offset).ok_or(BAD)?;
                    let mut from = lo;
                    for (index, c) in selected
                        .char_indices()
                        .filter(|(_, c)| matches!(c, ' ' | '\t' | '\n' | '\r'))
                    {
                        let until = lo + index;
                        if from < until {
                            changes.push((i, from, until, props.clone()));
                        }
                        from = until + c.len_utf8();
                    }
                    if from < hi {
                        changes.push((i, from, hi, props));
                    }
                }
                offset = end;
            }
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    change(edit, |body, parts, raw| {
        let root = body.document().root_element();
        let styles = find(root, "automatic-styles").ok_or(BAD)?;
        let mut definitions = String::new();
        let mut regions = String::new();
        let mut edits = vec![];
        let prefix = fresh(body);
        for (j, (i, lo, hi, props)) in changes.into_iter().enumerate() {
            let id = format!("{prefix}fmt{j}");
            if raw.contains(&id) {
                return Err(BAD);
            }
            let scope = if para.is_some() { "paragraph" } else { "text" };
            let start = format!(r#"<text:change-start {NS} text:change-id="{id}"/>"#);
            let end = format!(r#"<text:change-end {NS} text:change-id="{id}"/>"#);
            let mut old = String::new();
            if para.is_some() {
                let p = paragraph(body, i)?;
                let style = p
                    .attributes()
                    .find(|a| a.name() == "style-name")
                    .ok_or(BAD)?;
                old = attribute_value(style.value());
                let own = &raw[p.range()];
                let first = p.range().start + start_tag(own).len();
                let last = p.range().start + own.rfind("</").ok_or(BAD)?;
                edits.push((style.range_value(), id.clone()));
                edits.push((first..first, start));
                edits.push((last..last, end));
            } else {
                let selection = DocRange::new(DocPos::new(i, lo), DocPos::new(i, hi));
                edits.push(replace(body, parts, raw, selection, false, |mid| {
                    format!(
                        r#"{start}<text:span {NS} text:style-name="{id}">{}</text:span>{end}"#,
                        escaped(mid)
                    )
                })?);
            }
            definitions += &format!(
                r#"<style:style style:name="{id}" style:family="{scope}">{props}</style:style>"#
            );
            regions += &format!(
                r#"<text:changed-region {NS} {REVIEW} nr:scope="{scope}" nr:previous-style="{old}" xml:id="{id}" text:id="{id}"><text:format-change><office:change-info>{}</office:change-info></text:format-change></text:changed-region>"#,
                metadata()
            );
        }
        let at = styles.range().start + raw[styles.range()].rfind("</").ok_or(BAD)?;
        edits.push((at..at, definitions));
        edits.push(append_region(body, raw, &regions)?);
        Ok(edits)
    })
}
