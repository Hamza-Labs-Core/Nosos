// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};
pub type Parts = BTreeMap<String, Arc<[u8]>>;
/// Resolve an internal relationship against the owning part's directory.
/// A target beginning with a slash is relative to the package root.
pub(crate) fn part_path(dir: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') {
        absolute.to_owned()
    } else if dir.is_empty() || dir.ends_with('/') {
        format!("{dir}{target}")
    } else {
        format!("{dir}/{target}")
    }
}

const MB: usize = 1024 * 1024;
/// The most bytes of one part.
pub(crate) const ENTRY: usize = 24 * MB;
/// Nodes in one parsed part. Twenty thousand paragraphs with a hundred nodes
/// each stay below this. The memory they take is bounded by [`MAIN`].
const NODES: usize = 2_400_000;
/// The most bytes of a file that is read as text and not as a package.
pub(crate) const INPUT: usize = 56 * MB;
pub fn unpack(bytes: &[u8]) -> Result<Parts> {
    if bytes.len() > 64 * MB {
        return Err("expanded size limit");
    }
    if bytes.len() < 22 {
        return Err("invalid package size");
    }
    // Restrict to ordinary single-disk ZIP. Check the directory before allocating an index.
    let end = bytes
        .windows(4)
        .rposition(|s| s == b"PK\x05\x06")
        .ok_or("missing directory")?;
    let trailer = bytes
        .get(end..)
        .filter(|t| t.len() >= 22)
        .ok_or("truncated directory")?;
    let short = |i: usize| u16::from_le_bytes([trailer[i], trailer[i + 1]]) as usize;
    let count = short(10);
    if count > 1024
        || count != short(8)
        || short(4) != 0
        || short(6) != 0
        || short(20) + 22 != trailer.len()
    {
        return Err("directory limit");
    }
    let offset = u32::from_le_bytes(trailer[16..20].try_into().map_err(|_| "offset")?) as usize;
    let mut pos = offset;
    for _ in 0..count {
        let h = bytes
            .get(pos..)
            .filter(|h| h.len() >= 46 && h.starts_with(b"PK\x01\x02"))
            .ok_or("bad central header")?;
        pos += 46
            + [28, 30, 32]
                .iter()
                .map(|&i| u16::from_le_bytes([h[i], h[i + 1]]) as usize)
                .sum::<usize>();
    }
    if pos != end {
        return Err("unsupported directory");
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "invalid zip")?;
    if archive.len() != count {
        return Err("duplicate entry");
    }
    let mut parts = Parts::new();
    let mut total = 0;
    for i in 0..count {
        let mut file = archive.by_index(i).map_err(|_| "invalid entry")?;
        let mut name = file.name().map_err(|_| "invalid entry name")?.into_owned();
        if name.len() > 512
            || name.is_empty()
            || name.starts_with('/')
            || name.contains(['\\', ':', '\0'])
            || name.split('/').any(|p| p == ".." || p == ".")
            || file.is_symlink()
            || file.enclosed_name().is_none()
        {
            return Err("unsafe entry");
        }
        let size = file.size();
        if size > ENTRY as u64 || size > file.compressed_size().saturating_mul(200) {
            return Err("entry limit");
        }
        total += size;
        if total > 64 * MB as u64 {
            return Err("expanded size limit");
        }
        let mut data = Vec::new();
        file.by_ref()
            .take(size + 1)
            .read_to_end(&mut data)
            .map_err(|_| "corrupt entry")?;
        if data.len() as u64 != size {
            return Err("size mismatch");
        }
        if name
            .get(name.len().saturating_sub(5)..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".rels"))
        {
            name.truncate(name.len() - 5);
            name.push_str(".rels");
        }
        if parts.insert(name, data.into()).is_some() {
            return Err("duplicate entry");
        }
    }
    Ok(parts)
}
pub fn xml(data: &[u8]) -> Result<roxmltree::Document<'_>> {
    let s = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
    let tree = roxmltree::Document::parse_with_options(
        s,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: NODES as u32,
            ..Default::default()
        },
    )
    .map_err(|_| "invalid XML")?;
    for n in tree.descendants() {
        if n.ancestors().nth(65).is_some() || n.attributes().len() > 64 {
            return Err("XML limit");
        }
    }
    Ok(tree)
}

/// The most estimated memory for a part that is parsed, read and dropped on
/// its own: a header, the notes, the comments, a relationship part.
pub const PART: usize = 16 * MB;
/// Estimated memory for the main document part: as many nodes as it may have
/// of the markup Word writes, or fewer with more attributes.
pub const MAIN: usize = 176 * MB;
/// Estimated memory for every parsed part alive at one time: the main part,
/// the parts that stay parsed beside it (styles, settings, numbering and its
/// relationships), and the one part being read on its own.
pub const SHARED: usize = MAIN + 16 * MB;
/// The share of [`SHARED`] kept back for the part being read on its own, so
/// that a large body and large styles cannot leave nothing for the notes.
pub const RESERVE: usize = 8 * MB;
/// Estimated memory for all the parts that stay parsed beside the main one. A
/// small body does not leave them what it did not take.
pub const AUX: usize = 32 * MB;

/// Bound the DOM without dropping the entire body. Close open elements at a token
/// boundary, and keep the normal strict XML parser for the retained prefix.
///
/// `budget` is the estimated memory the parsed part may take. What the part
/// uses is taken off it, so parts that are held in memory together are given
/// one budget between them rather than a full allowance each.
pub fn bounded_xml<'a>(
    data: &'a [u8],
    budget: &mut usize,
) -> Result<(std::borrow::Cow<'a, [u8]>, bool)> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(data);
    let mut stack: Vec<Vec<u8>> = vec![];
    // Estimate what the strict parser allocates for the retained prefix, and
    // stay under its node limit, which rejects rather than cuts. It reserves
    // one attribute record for every `=` in the text, wherever the sign is,
    // and one node record for every `<`; an element that declares a
    // namespace copies the whole scope it inherits. Ordinary Word markup
    // spends about a hundred nodes on a short paragraph, so the nodes are most
    // of what a long report takes. The cut is made in front of the token
    // that does not fit, since one text or comment can be the whole part.
    // Keep scanning after the cutoff to retain a trailing direct body/sectPr.
    //
    // These are the sizes of the records of roxmltree on a 64-bit machine.
    const NODE: usize = 72;
    const ATTRIBUTE: usize = 72;
    const SCOPE: usize = 8;
    let count = |source: &[u8], byte: u8| source.iter().filter(|b| **b == byte).count();
    let limit = *budget;
    let mut work = 0usize;
    let mut nodes = 0usize;
    let mut prefix = None;
    let mut section = None;
    let mut tail = None;
    // Namespaces in scope for each open element.
    let mut scopes: Vec<usize> = vec![];
    let mut rooted = false;
    let mut after_text = false;
    loop {
        let at = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|_| "invalid XML")?;
        let end = reader.buffer_position() as usize;
        let source = data.get(at..end).unwrap_or_default();
        let mut cost = end - at + ATTRIBUTE * count(source, b'=');
        let mut scope = scopes.last().copied().unwrap_or(1);
        let mut node = 0;
        // A text with `&amp;` in it comes in pieces, and is one node.
        let text = matches!(event, Event::Text(_) | Event::GeneralRef(_));
        let more = std::mem::replace(&mut after_text, text) && text;
        match &event {
            Event::DocType(_) => return Err("DTD disabled"),
            Event::Start(e) | Event::Empty(e) => {
                let mut attrs = 0;
                let mut declared = 0;
                for a in e.attributes().take(65) {
                    attrs += 1;
                    let key = a.as_ref().map_or(&b""[..], |a| a.key.as_ref());
                    if key == b"xmlns" || key.starts_with(b"xmlns:") {
                        declared += 1
                    }
                }
                if attrs > 64 || stack.len() >= 64 {
                    return Err("XML limit");
                }
                if declared > 0 {
                    scope += declared;
                    cost += scope * SCOPE
                }
                cost += NODE;
                node = 1
            }
            Event::End(_) | Event::Eof => (),
            _ => {
                // A comment or a CDATA section can be full of `<`.
                node = usize::from(!more);
                cost += NODE * count(source, b'<').max(node)
            }
        }
        if prefix.is_none() && (work + cost > limit || nodes + node > NODES - 8192) {
            if !rooted {
                // Not even the root element fits what is left of the budget.
                tracing::warn!(bytes = data.len(), limit, "no room for an XML part");
                return Ok((std::borrow::Cow::Borrowed(&b"<x/>"[..]), true));
            }
            let mut bytes = data[..at].to_vec();
            for tag in stack.iter().rev().take(stack.len().saturating_sub(2)) {
                close(&mut bytes, tag)
            }
            prefix = Some((bytes, stack[..stack.len().min(2)].to_vec()));
            *budget = limit.saturating_sub(work);
            tracing::warn!(
                bytes = data.len(),
                kept = at,
                nodes,
                estimate = work,
                limit,
                "an XML part is larger than the reader takes"
            );
        }
        work += cost;
        nodes += node;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                rooted = true;
                if prefix.is_some()
                    && stack.len() == 2
                    && stack[1].rsplit(|b| *b == b':').next() == Some(b"body")
                    && e.local_name().as_ref() == b"sectPr"
                {
                    section = Some((at, work));
                }
                if matches!(event, Event::Start(_)) {
                    stack.push(e.name().as_ref().to_owned());
                    scopes.push(scope)
                }
            }
            Event::End(_) => {
                stack.pop();
                scopes.pop();
            }
            Event::Eof => break,
            _ => (),
        }
        if stack.len() == 2 {
            if let Some((start, cost)) = section.take() {
                if work - cost + end - start <= 512 * 1024 {
                    tail = Some(&data[start..end])
                }
            }
        }
    }
    if prefix.is_none() {
        *budget = limit.saturating_sub(work)
    }
    fn close(data: &mut Vec<u8>, tag: &[u8]) {
        data.extend_from_slice(b"</");
        data.extend_from_slice(tag);
        data.push(b'>')
    }
    if let Some((mut bytes, tags)) = prefix {
        if let Some(section) = tail {
            bytes.extend_from_slice(section)
        }
        for tag in tags.iter().rev() {
            close(&mut bytes, tag)
        }
        Ok((bytes.into(), true))
    } else {
        Ok((data.into(), false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(body: &str) -> Vec<u8> {
        format!("<document><body>{body}<sectPr/></body></document>").into_bytes()
    }
    /// The retained text, how many nodes it has, whether it was cut and what
    /// it took of the budget of the main part.
    fn bounded(data: &[u8]) -> (usize, usize, bool, usize) {
        let mut budget = MAIN;
        let (kept, cut) = bounded_xml(data, &mut budget).unwrap();
        let tree = xml(&kept).unwrap();
        assert!(tree.descendants().any(|n| n.has_tag_name("sectPr")));
        (kept.len(), tree.descendants().count(), cut, MAIN - budget)
    }

    #[test]
    fn a_part_with_too_many_nodes_is_cut_within_the_limit() {
        let data = part(&"<a/>".repeat(NODES + 1));
        assert!(data.len() < ENTRY);
        let (_, nodes, cut, spent) = bounded(&data);
        assert!(cut);
        assert!(nodes > NODES - 10_000 && nodes < NODES, "{nodes}");
        assert!(spent <= MAIN);
    }

    #[test]
    fn a_part_that_takes_too_much_memory_is_cut_below_the_node_limit() {
        // Every sign asks the strict parser for one attribute record.
        let data = part(&format!("<t>{}</t>", "=".repeat(1000)).repeat(20_000));
        assert!(data.len() < ENTRY);
        let (kept, nodes, cut, spent) = bounded(&data);
        assert!(cut && nodes < NODES / 10);
        assert!(kept * 72 <= MAIN && spent <= MAIN, "{kept}");
    }

    #[test]
    fn pieces_of_one_text_are_one_node() {
        let plain = part(&"<t>a and b</t>".repeat(1000));
        let pieces = part(&"<t>a&amp;b&lt;c</t>".repeat(1000));
        let (_, plain_nodes, _, plain_cost) = bounded(&plain);
        let (_, nodes, _, cost) = bounded(&pieces);
        assert_eq!(nodes, plain_nodes);
        assert_eq!(cost - plain_cost, pieces.len() - plain.len());
    }
}
