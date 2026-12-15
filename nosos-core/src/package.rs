// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};
pub type Parts = BTreeMap<String, Arc<[u8]>>;
const MB: usize = 1024 * 1024;
/// Nodes in one parsed part.
const NODES: usize = 300_000;
pub fn unpack(bytes: &[u8]) -> Result<Parts> {
    if bytes.len() > 32 * MB || bytes.len() < 22 {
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
        if size > 8 * MB as u64 || size > file.compressed_size().saturating_mul(200) {
            return Err("entry limit");
        }
        total += size;
        if total > 32 * MB as u64 {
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

/// Bound the DOM without dropping the entire body. Close open elements at a token
/// boundary, and keep the normal strict XML parser for the retained prefix.
pub fn bounded_xml(data: &[u8]) -> Result<(std::borrow::Cow<'_, [u8]>, bool)> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(data);
    let mut stack: Vec<Vec<u8>> = vec![];
    // Budget source bytes plus estimated DOM and attribute storage, and stay
    // under the node limit of the strict parser, which rejects rather than
    // cuts. Ordinary Word markup spends about a hundred nodes on a short
    // paragraph, so the node count is what a long report reaches first. Keep
    // scanning after the cutoff to retain a trailing direct body/sectPr.
    let mut work = 0usize;
    let mut nodes = 0usize;
    let mut prefix = None;
    let mut section = None;
    let mut tail = None;
    loop {
        let at = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|_| "invalid XML")?;
        let end = reader.buffer_position() as usize;
        work += end - at;
        match &event {
            Event::DocType(_) => return Err("DTD disabled"),
            Event::Start(e) | Event::Empty(e) => {
                let attrs = e.attributes().take(65).count();
                if attrs > 64 || stack.len() >= 64 {
                    return Err("XML limit");
                }
                work += 96 + attrs * 64;
                nodes += 1;
                if prefix.is_some()
                    && stack.len() == 2
                    && stack[1].rsplit(|b| *b == b':').next() == Some(b"body")
                    && e.local_name().as_ref() == b"sectPr"
                {
                    section = Some((at, work));
                }
                if matches!(event, Event::Start(_)) {
                    stack.push(e.name().as_ref().to_owned())
                }
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Eof => break,
            _ => {
                work += 96;
                nodes += 1
            }
        }
        if stack.len() == 2 {
            if let Some((start, cost)) = section.take() {
                if work - cost + end - start <= 512 * 1024 {
                    tail = Some(&data[start..end])
                }
            }
        }
        if prefix.is_none() && (work > 48 * MB || nodes > NODES - 8192) && !stack.is_empty() {
            let mut bytes = data[..end].to_vec();
            for tag in stack.iter().rev().take(stack.len().saturating_sub(2)) {
                close(&mut bytes, tag)
            }
            prefix = Some((bytes, stack[..stack.len().min(2)].to_vec()));
        }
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
