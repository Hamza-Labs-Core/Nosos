// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};
pub type Parts = BTreeMap<String, Arc<[u8]>>;
const MB: usize = 1024 * 1024;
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
        let name = file.name().map_err(|_| "invalid entry name")?.into_owned();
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
        parts.insert(name, data.into());
    }
    Ok(parts)
}
pub fn xml(data: &[u8]) -> Result<roxmltree::Document<'_>> {
    let s = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
    if s.contains("<!DOCTYPE") {
        return Err("DTD disabled");
    }
    let tree = roxmltree::Document::parse_with_options(
        s,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 100_000,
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
    let mut count = 0;
    loop {
        let at = reader.buffer_position() as usize;
        if count >= 96_000 {
            let mut prefix = data[..at].to_vec();
            for tag in stack.iter().rev() {
                prefix.extend_from_slice(b"</");
                prefix.extend_from_slice(tag);
                prefix.push(b'>')
            }
            return Ok((prefix.into(), true));
        }
        match reader.read_event().map_err(|_| "invalid XML")? {
            Event::DocType(_) => return Err("DTD disabled"),
            Event::Start(e) => {
                if stack.len() >= 64 {
                    return Err("XML depth");
                }
                stack.push(e.name().as_ref().to_owned())
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Eof => return Ok((data.into(), false)),
            _ => (),
        }
        count += 1
    }
}
