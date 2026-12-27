// SPDX-License-Identifier: MPL-2.0
//! The pinned print Canvas only exposes URI annotations. Use its clipping
//! and page transforms, then replace our own fixed-size actions in the
//! generated PDF. Never process a user-supplied PDF or rewrite a stream.
use super::*;
use maktab_kit::print::setup::Scale;
use std::collections::HashMap;

pub(super) struct Target {
    pub marker: String,
    sheet: usize,
    y: f32,
}
pub(super) type Targets = HashMap<String, Target>;

pub(super) fn targets(doc: &Document, layout: &DocumentLayout, setup: &Setup) -> Result<Targets> {
    let marks = doc.bookmark_positions();
    let selected = setup.selected(layout.pages().len())?;
    let mut targets = Targets::new();
    for item in layout.pages().iter().flat_map(|p| &p.items) {
        let Item::Link(_, url) = item else { continue };
        let Some(name) = url.strip_prefix('#') else {
            continue;
        };
        if targets.contains_key(url.as_ref()) {
            continue;
        }
        let Some(&((block, cell), offset)) = marks.get(&name.to_lowercase()) else {
            continue;
        };
        let Some((page, line)) = layout.find_line_for_cursor(block, cell, offset) else {
            continue;
        };
        let Some(sheet) = selected.iter().position(|i| *i == page) else {
            continue;
        };
        let p = &layout.pages()[page];
        let top = p.lines[layout.page_lines(page)[line].line].bounds.y;
        let (w, h) = setup.sheet((p.width, p.height));
        let scale = match setup.scale {
            Scale::Fit => (w / p.width).min(h / p.height),
            Scale::Width => w / p.width,
            Scale::Actual => 1.,
            Scale::Percent(v) => {
                f32::from(v.clamp(*Scale::RANGE.start(), *Scale::RANGE.end())) / 100.
            }
        };
        let margin = (h - p.height * scale) / 2.;
        let margin = if matches!(setup.scale, Scale::Fit) {
            margin
        } else {
            margin.min(0.)
        };
        let y = (h - margin - top * scale).clamp(0., h);
        let marker = format!(
            "https://NOSOS.INVALID/internal-destination/{:020}",
            targets.len()
        );
        targets.insert(url.to_string(), Target { marker, sheet, y });
    }
    Ok(targets)
}

fn find(data: &[u8], key: &[u8]) -> Option<usize> {
    data.windows(key.len()).position(|s| s == key)
}

/// PDF delimiters separate tokens even when the writer omits whitespace.
/// Return the byte range of the key and the following value prefix.
fn pair(data: &[u8], key: &[u8], value: &[u8]) -> Option<std::ops::Range<usize>> {
    // In particular, /Subtype precedes the /S action key.
    data.windows(key.len())
        .enumerate()
        .find_map(|(start, bytes)| {
            if bytes != key {
                return None;
            }
            let rest = data[start + key.len()..].trim_ascii_start();
            rest.starts_with(value)
                .then_some(start..data.len() - rest.len() + value.len())
        })
}

/// Krilla emits a classic cross-reference table, one flat page tree and
/// indirect link annotations. Keep every object offset and length unchanged.
pub(super) fn resolve(pdf: &mut [u8], targets: &Targets) -> bool {
    let Some(changes) = actions(pdf, targets) else {
        return false;
    };
    for (range, action) in changes {
        let dest = &mut pdf[range];
        dest.fill(b' ');
        dest[..action.len()].copy_from_slice(action.as_bytes());
    }
    find(pdf, b"https://NOSOS.INVALID/internal-destination/").is_none()
}

type Changes = Vec<(std::ops::Range<usize>, String)>;
fn actions(pdf: &[u8], targets: &Targets) -> Option<Changes> {
    let tail = std::str::from_utf8(pdf.get(pdf.len().saturating_sub(40)..)?).ok()?;
    let xref = tail
        .rsplit_once("startxref")?
        .1
        .split_whitespace()
        .next()?
        .parse::<usize>()
        .ok()?;
    let entries = pdf.get(xref..)?.strip_prefix(b"xref\n0 ")?;
    let header = find(entries, b"\n")?;
    let count = std::str::from_utf8(&entries[..header])
        .ok()?
        .parse::<usize>()
        .ok()?;
    let entries = entries.get(header + 1..)?.get(..count.checked_mul(20)?)?;
    let mut objects = vec![xref];
    for entry in entries.as_chunks::<20>().0.iter() {
        if entry[17] == b'n' {
            objects.push(
                std::str::from_utf8(&entry[..10])
                    .ok()?
                    .parse::<usize>()
                    .ok()?,
            );
        }
    }
    objects.sort_unstable();
    let mut pages = vec![];
    let mut annotations = vec![];
    for span in objects.windows(2) {
        let obj = pdf.get(span[0]..span[1])?;
        let head = &obj[..obj.len().min(128)];
        if pair(head, b"/Type", b"/Pages").is_some() {
            let kids = &obj[pair(obj, b"/Kids", b"[")?.end..];
            let kids = std::str::from_utf8(&kids[..find(kids, b"]")?]).ok()?;
            let mut words = kids.split_whitespace();
            while let Some(id) = words.next() {
                pages.push(id.parse::<usize>().ok()?);
                if words.next() != Some("0") || words.next() != Some("R") {
                    return None;
                }
            }
        } else if pair(head, b"/Type", b"/Annot").is_some() {
            annotations.push((span[0], obj));
        }
    }
    let lookup: HashMap<_, _> = targets.values().map(|t| (t.marker.as_str(), t)).collect();
    let mut changes = vec![];
    for (base, obj) in annotations {
        let Some(action_type) = pair(obj, b"/S", b"/URI") else {
            continue;
        };
        let Some(address) = pair(&obj[action_type.end..], b"/URI", b"(") else {
            continue;
        };
        let start = action_type.start;
        let uri = action_type.end + address.end;
        let end = uri + find(&obj[uri..], b")")?;
        let Some(target) = std::str::from_utf8(&obj[uri..end])
            .ok()
            .and_then(|u| lookup.get(u))
        else {
            continue;
        };
        let action = format!(
            "/S /GoTo /D [{} 0 R /XYZ null {:.2} null]",
            pages.get(target.sheet)?,
            target.y
        );
        if action.len() > end + 1 - start {
            return None;
        }
        changes.push((base + start..base + end + 1, action));
    }
    if changes.is_empty() {
        return None;
    }
    Some(changes)
}

#[test]
fn compact_and_spaced_actions_keep_object_offsets() {
    let marker = "https://NOSOS.INVALID/internal-destination/00000000000000000000";
    let targets = Targets::from([(
        "#Here".into(),
        Target {
            marker: marker.into(),
            sheet: 0,
            y: 123.,
        },
    )]);
    for gap in ["", " "] {
        let mut pdf = String::from("%PDF-1.7\n");
        let mut entries = String::from("0000000000 65535 f\r\n");
        for (i, body) in [
            format!("/Type{gap}/Pages/Kids{gap}[2 0 R]"),
            format!("/Type{gap}/Page"),
            format!("/Type{gap}/Annot/Subtype{gap}/Link/A<</S{gap}/URI/URI{gap}({marker})>>"),
        ]
        .iter()
        .enumerate()
        {
            entries.push_str(&format!("{:010} 00000 n\r\n", pdf.len()));
            pdf.push_str(&format!("{} 0 obj<<{body}>>endobj\n", i + 1));
        }
        let xref = pdf.len();
        pdf.push_str(&format!(
            "xref\n0 4\n{entries}trailer\n<<>>\nstartxref\n{xref}\n%%EOF"
        ));
        let mut bytes = pdf.into_bytes();
        assert!(resolve(&mut bytes, &targets));
        assert!(bytes[xref..].starts_with(b"xref"));
        assert!(String::from_utf8(bytes)
            .unwrap()
            .contains("/S /GoTo /D [2 0 R /XYZ null 123.00 null]"));
    }
}
