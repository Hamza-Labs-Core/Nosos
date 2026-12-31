// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::edit::{author, DocPos, DocRange, EditSession};
use crate::write::write_docx;
mod table_changes;
const UNSAFE: &str = "the document uses markup that cannot be edited safely";

pub(super) fn save_part(
    package: &[u8],
    parts: &Parts,
    path: String,
    raw: String,
) -> Result<Vec<u8>> {
    let mut changed = BTreeMap::from([(path, raw.into_bytes())]);
    let signed = has_signature(package);
    if signed {
        unsign(parts, &mut changed)?
    }
    repack(package, changed, signed)
}
fn body_edit(
    package: &[u8],
    apply: impl FnOnce(&str, Node<'_>) -> Result<String>,
) -> Result<Vec<u8>> {
    let parts = unpack(package)?;
    let path = main_part(&parts)?.unwrap_or_else(|| "word/document.xml".into());
    let data = parts.get(&path).ok_or(UNSAFE)?;
    let tree = xml(data)?;
    let raw = std::str::from_utf8(data).map_err(|_| UNSAFE)?;
    let out = apply(raw, tree.root_element())?;
    save_part(package, &parts, path, out)
}
fn text_run(ns: &str, props: &str, text: &str, deleted: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut words = String::new();
    let tag = if deleted { "delText" } else { "t" };
    for (i, part) in text.split('\t').enumerate() {
        if i > 0 {
            words += &format!(r#"</w:{tag}><w:tab/><w:{tag} xml:space="preserve">"#);
        }
        escape_xml_text(part, &mut words);
    }
    format!(r#"<w:r xmlns:w="{ns}">{props}<w:{tag} xml:space="preserve">{words}</w:{tag}></w:r>"#)
}
fn stamp(root: Node<'_>) -> Result<String> {
    let mut who = String::new();
    escape_xml_attr(&author(), &mut who);
    let date = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let id = root
        .descendants()
        .filter_map(|n| attribute(n, "id").parse::<i32>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(UNSAFE)?;
    Ok(format!(r#"w:id="{id}" w:author="{who}" w:date="{date}""#))
}
pub(super) fn anchor(
    raw: &str,
    root: Node<'_>,
    range: DocRange,
    id: i32,
    reference: &str,
) -> Result<String> {
    let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
    let start = format!(r#"<w:commentRangeStart xmlns:w="{ns}" w:id="{id}"/>"#);
    let end = format!(r#"<w:commentRangeEnd xmlns:w="{ns}" w:id="{id}"/>{reference}"#);
    rewrite(raw, root, range, &start, &end, false)
}

// Split only plain text runs touched by a boundary. Refuse ambiguous offsets
// inside fields, drawings and existing revisions instead of dropping markup.
fn rewrite(
    raw: &str,
    root: Node<'_>,
    range: DocRange,
    left: &str,
    right: &str,
    track: bool,
) -> Result<String> {
    let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
    let (a, b) = range.ordered();
    let body = find(root, "body").ok_or(UNSAFE)?;
    let mut edits = vec![];
    let mut first = false;
    let mut last = false;
    let mut next_id = root
        .descendants()
        .filter_map(|n| attribute(n, "id").parse::<i32>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(UNSAFE)?;
    let stamp = stamp(root)?;
    for (i, p) in body
        .children()
        .filter(|n| matches!(name(*n), "p" | "tbl"))
        .enumerate()
    {
        if i < a.block || i > b.block {
            continue;
        }
        if name(p) != "p" || (track && a.block != b.block) {
            return Err(UNSAFE);
        }
        let mut offset = 0;
        // Hyperlinks can contain tracked runs. Keep the relationship and
        // edit their run children in place.
        for r in p.children().filter(|n| n.is_element()).flat_map(|n| {
            if name(n) == "hyperlink" {
                n.children().filter(|x| x.is_element()).collect::<Vec<_>>()
            } else {
                vec![n]
            }
        }) {
            if matches!(
                name(r),
                "pPr" | "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd"
            ) {
                continue;
            }
            let text = if let Some(c) = find(r, "commentReference") {
                format!("[{}]", attribute(c, "id"))
            } else {
                r.descendants()
                    .filter_map(|n| match name(n) {
                        "t" | "delText" => n.text(),
                        "tab" => Some("\t"),
                        _ => None,
                    })
                    .collect::<String>()
            };
            if r.descendants()
                .any(|n| matches!(name(n), "br" | "drawing" | "fldChar" | "sym"))
            {
                return Err(UNSAFE);
            }
            if text.is_empty() {
                continue;
            }
            let from = offset;
            offset += text.len();
            let at_start = !first && i == a.block && (from..=offset).contains(&a.offset);
            let at_end = !last && i == b.block && (from..=offset).contains(&b.offset);
            let del = track && from < b.offset && offset > a.offset;
            if !at_start && !at_end && !del {
                continue;
            }
            let lo = if i == a.block {
                a.offset.saturating_sub(from).min(text.len())
            } else {
                0
            };
            let hi = if i == b.block {
                b.offset.saturating_sub(from).min(text.len())
            } else {
                text.len()
            };
            if !text.is_char_boundary(lo) || !text.is_char_boundary(hi) {
                return Err(UNSAFE);
            }
            let mut before = String::new();
            if at_start {
                before.push_str(left);
                first = true
            }
            let mut after = String::new();
            if at_end {
                after.push_str(right);
                last = true
            }
            if !del && lo == hi && (lo == 0 || lo == text.len()) {
                let at = if lo == 0 {
                    r.range().start
                } else {
                    r.range().end
                };
                edits.push((at..at, before + &after));
                continue;
            }
            if track && del && name(r) == "ins" && attribute(r, "author") == author().as_ref() {
                let run = find(r, "r").ok_or(UNSAFE)?;
                if r.children().filter(|n| n.is_element()).count() != 1
                    || run
                        .children()
                        .any(|n| n.is_element() && !matches!(name(n), "rPr" | "t" | "tab"))
                {
                    return Err(UNSAFE);
                }
                let props = find(run, "rPr").map_or("", |n| &raw[n.range()]);
                let kept = text[..lo].to_owned() + &text[hi..];
                let mut out = before;
                if !kept.is_empty() {
                    let own = &raw[r.range()];
                    out += &(start_tag(own) + &text_run(ns, props, &kept, false) + &end_tag(own));
                }
                edits.push((r.range(), out));
                continue;
            }
            if name(r) != "r"
                || r.children()
                    .any(|n| n.is_element() && !matches!(name(n), "rPr" | "t" | "tab"))
            {
                return Err(UNSAFE);
            }
            let props = find(r, "rPr").map_or("", |n| &raw[n.range()]);
            let mut out = text_run(ns, props, &text[..lo], false) + &before;
            let mid = text_run(ns, props, &text[lo..hi], del);
            if del && !mid.is_empty() {
                next_id = next_id.checked_add(1).ok_or(UNSAFE)?;
                let stamp = format!(
                    "w:id=\"{next_id}\" {}",
                    stamp.split_once(' ').ok_or(UNSAFE)?.1
                );
                out += &format!(r#"<w:del xmlns:w="{ns}" {stamp}>{mid}</w:del>"#)
            } else {
                out += &mid
            }
            out += &after;
            out += &text_run(ns, props, &text[hi..], false);
            edits.push((r.range(), out));
        }
        if offset == 0 {
            let mut extra = String::new();
            if i == a.block && a.offset == 0 {
                extra += left;
                first = true
            }
            if i == b.block && b.offset == 0 {
                extra += right;
                last = true
            }
            let own = &raw[p.range()];
            let updated = if let Some(at) = own.rfind("</") {
                format!("{}{extra}{}", &own[..at], &own[at..])
            } else {
                start_tag(own) + &extra + &end_tag(own)
            };
            edits.push((p.range(), updated));
        }
    }
    if !first || !last {
        return Err(UNSAFE);
    }
    Ok(splice(raw, edits))
}

impl EditSession {
    pub fn set_tracking(&mut self, on: bool) -> Result<()> {
        self.ensure_editable()?;
        if self.document().track_changes == on {
            return Ok(());
        }
        if self.document().reviewed_as_odt() {
            return odt_review::tracking(self, on);
        }
        let bytes = pages::tracking(&write_docx(self.document())?, on)?;
        self.commit_package(Self::open(&bytes)?)
    }
    pub(crate) fn record_text(&mut self, range: DocRange, text: &str) -> Result<DocPos> {
        let (a, b) = range.ordered();
        if b.block >= self.block_count() {
            return Err(UNSAFE);
        }
        if range.is_collapsed() && matches!(text, "\n" | "\r" | "\r\n") {
            return self.record_break(a, true);
        }
        if text.is_empty()
            && a.block.checked_add(1) == Some(b.block)
            && b.offset == 0
            && self
                .paragraph_text(a.block)
                .is_some_and(|s| s.len() == a.offset)
        {
            return self.record_break(a, false);
        }
        if a.block != b.block || text.contains(['\n', '\r']) {
            // Apply the fragments to an isolated package. Only the final document
            // enters history, even when a late boundary cannot be represented.
            let mut work = Self::from_document(self.document().clone());
            for i in (a.block..=b.block).rev() {
                let end = if i == b.block {
                    b.offset
                } else {
                    work.paragraph_text(i).ok_or(UNSAFE)?.len()
                };
                let start = if i == a.block { a.offset } else { 0 };
                if end > start {
                    work.record_text(
                        DocRange::new(DocPos::new(i, start), DocPos::new(i, end)),
                        "",
                    )?;
                }
                if i < b.block {
                    let at = work.paragraph_text(i).ok_or(UNSAFE)?.len();
                    work.record_break(DocPos::new(i, at), false)?;
                }
            }
            let mut pos = a;
            for (i, line) in text
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .split('\n')
                .enumerate()
            {
                if i > 0 {
                    pos = work.record_break(pos, true)?;
                }
                if !line.is_empty() {
                    pos = work.record_text(DocRange::collapsed(pos), line)?;
                }
            }
            self.commit_package(work)?;
            return Ok(pos);
        }

        if self.document().reviewed_as_odt() {
            return odt_review::record(self, range, text);
        }
        let bytes = body_edit(&write_docx(self.document())?, |raw, root| {
            let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
            let mut inserted = String::new();
            if !text.is_empty() {
                let props = stamp(root)?;
                let run = text_run(ns, "", text, false);
                inserted = format!(r#"<w:ins xmlns:w="{ns}" {props}>{run}</w:ins>"#);
            }
            rewrite(raw, root, range, &inserted, "", true)
        })?;
        self.commit_package(Self::open(&bytes)?)?;
        Ok(DocPos::new(a.block, a.offset + text.len()))
    }
    pub fn decide_changes(&mut self, index: Option<usize>, accept: bool) -> Result<()> {
        self.ensure_editable()?;
        if self.document().reviewed_as_odt() {
            return odt_review::decide(self, index, accept);
        }
        let bytes = write_docx(self.document())?;
        let parsed = crate::parse(&bytes)?;
        let target = if let Some(i) = index {
            Some(
                crate::review::Review::new(&parsed, crate::review::View::All)
                    .entries
                    .get(i)
                    .ok_or(UNSAFE)?
                    .info
                    .source,
            )
        } else {
            None
        };
        let result = body_edit(&bytes, |raw, root| {
            let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
            let mut tables = table_changes::decide(raw, root, ns, target, accept)?;
            tracing::info!(
                accept,
                all = target.is_none(),
                edits = tables.edits.len(),
                reshaped = tables.reshaped(),
                "deciding tracked changes of tables"
            );
            let mut edits = std::mem::take(&mut tables.edits);
            // Match both halves of a move by range name. Word assigns
            // different numeric ids to the source and destination.
            let mut moves = HashSet::new();
            if let Some(at) = target {
                if let Some(selected) = root
                    .descendants()
                    .find(|n| n.range().start == at && matches!(name(*n), "moveFrom" | "moveTo"))
                {
                    let mut ranges = Vec::new();
                    let mut open = HashMap::new();
                    for n in root
                        .descendants()
                        .filter(|n| n.tag_name().namespace() == Some(ns))
                    {
                        let id = attribute(n, "id");
                        match name(n) {
                            "moveFromRangeStart" | "moveToRangeStart" => {
                                open.insert(id, n);
                            }
                            "moveFromRangeEnd" | "moveToRangeEnd" => {
                                if let Some(start) = open.remove(id) {
                                    ranges.push((
                                        attribute(start, "name"),
                                        start.range().start..n.range().end,
                                    ));
                                }
                            }
                            _ => (),
                        }
                    }
                    let key = ranges
                        .iter()
                        .find(|(_, range)| range.contains(&selected.range().start))
                        .map(|(k, _)| *k)
                        .filter(|k| !k.is_empty())
                        .ok_or(UNSAFE)?;
                    let pair: Vec<_> = ranges.iter().filter(|(k, _)| *k == key).collect();
                    if pair.len() != 2 {
                        return Err(UNSAFE);
                    }
                    for n in root.descendants().filter(|n| {
                        matches!(
                            name(*n),
                            "moveFrom"
                                | "moveTo"
                                | "moveFromRangeStart"
                                | "moveToRangeStart"
                                | "moveFromRangeEnd"
                                | "moveToRangeEnd"
                        )
                    }) {
                        if pair
                            .iter()
                            .any(|(_, range)| range.contains(&n.range().start))
                        {
                            moves.insert(n.range().start);
                        }
                    }
                }
            }
            for n in root.descendants().filter(|n| {
                n.tag_name().namespace() == Some(ns)
                    && target
                        .is_none_or(|at| n.range().start == at || moves.contains(&n.range().start))
            }) {
                if tables.takes(n.range().start) || table_changes::of_row(n) {
                    continue;
                }
                match name(n) {
                    "ins" | "del" | "moveFrom" | "moveTo" => {
                        if let Some(props) = n.parent().filter(|p| name(*p) == "rPr") {
                            let p = props
                                .parent()
                                .filter(|p| name(*p) == "pPr")
                                .and_then(|p| p.parent())
                                .filter(|p| name(*p) == "p")
                                .ok_or(UNSAFE)?;
                            edits.push((n.range(), String::new()));
                            if matches!(name(n), "ins" | "moveTo") != accept {
                                let next = p.next_sibling_element();
                                let Some(next) = next.filter(|p| name(*p) == "p") else {
                                    // The last paragraph of a cell stays: a
                                    // cell has at least one.
                                    if p.parent().is_some_and(|c| name(c) == "tc") {
                                        continue;
                                    }
                                    return Err(UNSAFE);
                                };
                                let end =
                                    p.range().start + raw[p.range()].rfind("</").ok_or(UNSAFE)?;
                                let start =
                                    next.range().start + start_tag(&raw[next.range()]).len();
                                if raw[next.range()].ends_with("/>") {
                                    return Err(UNSAFE);
                                }
                                edits.push((end..start, String::new()));
                                if let Some(pr) = find(next, "pPr") {
                                    edits.push((pr.range(), String::new()));
                                }
                            }
                            continue;
                        }
                        if matches!(name(n), "ins" | "moveTo") != accept {
                            edits.push((n.range(), String::new()));
                            continue;
                        }
                        let own = &raw[n.range()];
                        let Some(end) = own.rfind("</") else {
                            return Err(UNSAFE);
                        };
                        edits.push((
                            n.range().start..n.range().start + start_tag(own).len(),
                            String::new(),
                        ));
                        edits.push((n.range().start + end..n.range().end, String::new()));
                        if !accept {
                            for t in n.descendants().filter(|t| name(*t) == "delText") {
                                let mut words = String::new();
                                escape_xml_text(t.text().unwrap_or(""), &mut words);
                                edits.push((
                                    t.range(),
                                    format!(
                                        r#"<w:t xmlns:w="{ns}" xml:space="preserve">{words}</w:t>"#
                                    ),
                                ));
                            }
                        }
                    }
                    "rPrChange" | "pPrChange" => {
                        if accept {
                            edits.push((n.range(), String::new()))
                        } else {
                            let p = n.parent().ok_or(UNSAFE)?;
                            let old = find(n, name(p)).ok_or(UNSAFE)?;
                            edits.push((p.range(), raw[old.range()].to_owned()))
                        }
                    }
                    "moveFromRangeStart" | "moveToRangeStart" | "moveFromRangeEnd"
                    | "moveToRangeEnd" => edits.push((n.range(), String::new())),
                    _ => (),
                }
            }
            let edits = outermost(edits);
            if edits.is_empty() {
                return Err(UNSAFE);
            }
            tables.finish(raw, root, ns, edits)
        })?;
        self.commit_package(Self::open(&result)?)
    }
}

fn block_at<'a>(root: Node<'a>, index: usize) -> Result<Node<'a>> {
    find(root, "body")
        .and_then(|b| {
            b.children()
                .filter(|n| matches!(name(*n), "p" | "tbl"))
                .nth(index)
        })
        .filter(|n| name(*n) == "p")
        .ok_or(UNSAFE)
}
fn append_child(raw: &str, n: Node<'_>, child: &str) -> String {
    let own = &raw[n.range()];
    if let Some(at) = own.rfind("</") {
        format!("{}{child}{}", &own[..at], &own[at..])
    } else {
        start_tag(own) + child + &end_tag(own)
    }
}
fn set_props(raw: &str, n: Node<'_>, tag: &str, props: String) -> (Range<usize>, String) {
    if let Some(old) = find(n, tag) {
        return (old.range(), props);
    }
    let own = &raw[n.range()];
    if own.ends_with("/>") {
        return (n.range(), append_child(raw, n, &props));
    }
    let at = n.range().start + start_tag(own).len();
    (at..at, props)
}
impl EditSession {
    pub(crate) fn record_break(&mut self, pos: DocPos, split: bool) -> Result<DocPos> {
        self.ensure_editable()?;
        if self.document().reviewed_as_odt() {
            return odt_review::paragraph_break(self, pos, split);
        }
        let mut doc = self.document().clone();
        doc.track_changes = false;
        let mut trial = Self::from_document(doc);
        let next = if split {
            trial.split_paragraph(pos)?
        } else {
            pos
        };
        let bytes = body_edit(&write_docx(trial.document())?, |raw, root| {
            let p = block_at(root, pos.block)?;
            block_at(root, pos.block + 1)?;
            let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
            let kind = if split { "ins" } else { "del" };
            let mark = format!(r#"<w:{kind} xmlns:w="{ns}" {}/>"#, stamp(root)?);
            let props = find(p, "pPr");
            let updated = if let Some(r) = props.and_then(|p| find(p, "rPr")) {
                if r.children().any(|n| matches!(name(n), "ins" | "del")) {
                    return Err(UNSAFE);
                }
                // The schema wants the change before the look of the mark.
                let own = &raw[r.range()];
                if own.ends_with("/>") {
                    (r.range(), append_child(raw, r, &mark))
                } else {
                    let at = r.range().start + start_tag(own).len();
                    (at..at, mark)
                }
            } else {
                let run = format!(r#"<w:rPr xmlns:w="{ns}">{mark}</w:rPr>"#);
                if let Some(pr) = props {
                    if let Some(after) = pr
                        .children()
                        .find(|n| matches!(name(*n), "sectPr" | "pPrChange"))
                    {
                        let at = after.range().start;
                        (at..at, run)
                    } else {
                        (pr.range(), append_child(raw, pr, &run))
                    }
                } else {
                    set_props(
                        raw,
                        p,
                        "pPr",
                        format!(r#"<w:pPr xmlns:w="{ns}">{run}</w:pPr>"#),
                    )
                }
            };
            Ok(splice(raw, vec![updated]))
        })?;
        self.commit_package(Self::open(&bytes)?)?;
        Ok(next)
    }
    pub(crate) fn record_format(
        &mut self,
        lo: usize,
        hi: usize,
        paragraph: bool,
        apply: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let bytes = write_docx(self.document())?;
        let source = unpack(&bytes)?;
        let path = main_part(&source)?.unwrap_or_else(|| "word/document.xml".into());
        let old = source.get(&path).ok_or(UNSAFE)?;
        let tree = xml(old)?;
        let original = std::str::from_utf8(old).map_err(|_| UNSAFE)?;
        let mut doc = self.document().clone();
        doc.track_changes = false;
        let mut trial = Self::from_document(doc);
        apply(&mut trial)?;
        if !trial.is_dirty() {
            return Ok(());
        }
        let bytes = body_edit(&write_docx(trial.document())?, |raw, root| {
            let ns = root.tag_name().namespace().ok_or(UNSAFE)?;
            let tag = if paragraph { "pPr" } else { "rPr" };
            let change = format!("{tag}Change");
            let attrs = stamp(root)?;
            let mut id = root
                .descendants()
                .filter_map(|n| attribute(n, "id").parse::<i32>().ok())
                .max()
                .unwrap_or(0);
            let mut edits = vec![];
            for i in lo..=hi {
                let before = block_at(tree.root_element(), i)?;
                let after = block_at(root, i)?;
                let mut pairs = vec![];
                if paragraph {
                    pairs.push((before, after))
                } else {
                    let mut prior = before.descendants().filter(|n| name(*n) == "r");
                    let mut offset = 0;
                    let len = |r: Node<'_>| {
                        r.descendants()
                            .filter(|n| matches!(name(*n), "t" | "delText"))
                            .filter_map(|n| n.text())
                            .map(str::len)
                            .sum::<usize>()
                    };
                    let mut current = None;
                    for r in after.descendants().filter(|n| name(*n) == "r") {
                        let size = len(r);
                        if size == 0 {
                            continue;
                        }
                        while offset == 0 {
                            let old = prior.next().ok_or(UNSAFE)?;
                            offset = len(old);
                            current = Some(old)
                        }
                        offset = offset.checked_sub(size).ok_or(UNSAFE)?;
                        pairs.push((current.ok_or(UNSAFE)?, r))
                    }
                }
                for (a, b) in pairs {
                    let prev = find(a, tag).map_or("", |n| &original[n.range()]);
                    let now = find(b, tag);
                    if prev == now.map_or("", |n| &raw[n.range()]) {
                        continue;
                    }
                    if now.is_some_and(|pr| find(pr, &change).is_some()) {
                        return Err(UNSAFE);
                    }
                    let old = if prev.is_empty() {
                        format!("<w:{tag}/>")
                    } else {
                        prev.to_owned()
                    };
                    id = id.checked_add(1).ok_or(UNSAFE)?;
                    let attrs = format!("w:id=\"{id}\" {}", attrs.split_once(' ').ok_or(UNSAFE)?.1);
                    let rev = format!(r#"<w:{change} xmlns:w="{ns}" {attrs}>{old}</w:{change}>"#);
                    let updated = if let Some(pr) = now {
                        append_child(raw, pr, &rev)
                    } else {
                        format!(r#"<w:{tag} xmlns:w="{ns}">{rev}</w:{tag}>"#)
                    };
                    edits.push(set_props(raw, b, tag, updated));
                }
            }
            if edits.is_empty() {
                return Err(UNSAFE);
            }
            Ok(splice(raw, edits))
        })?;
        self.commit_package(Self::open(&bytes)?)
    }
}
