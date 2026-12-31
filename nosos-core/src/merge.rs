// SPDX-License-Identifier: MPL-2.0
//! Recipient lists and the fields of the body, the headers and the footers.
//! Never store the list in the template.
mod aside;
use crate::{
    package, patch,
    write::{escape_xml_attr, escape_xml_text},
    Result,
};
use calamine::{open_workbook_auto_from_rs, Reader};
use std::{collections::BTreeMap, io::Cursor, ops::Range};

pub struct Recipients {
    pub headers: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Recipients {
    pub fn read(bytes: &[u8], extension: &str) -> Result<Self> {
        if bytes.len() > 8 << 20 {
            return Err("mail merge limit");
        }
        let mut rows = Vec::new();
        let mut cells = 0;
        let mut add = |row: Vec<String>| -> Result<()> {
            cells += row.len();
            if cells > 250_000
                || row.len() > 256
                || rows.len() > 10_000
                || row.iter().any(|s| s.len() > 32768)
            {
                return Err("mail merge limit");
            }
            if row.iter().any(|v| !v.trim().is_empty()) {
                rows.push(row)
            }
            Ok(())
        };
        match extension.to_ascii_lowercase().as_str() {
            "csv" | "tsv" => {
                let mut reader = csv::ReaderBuilder::new()
                    .has_headers(false)
                    .delimiter(if extension.eq_ignore_ascii_case("tsv") {
                        b'\t'
                    } else {
                        b','
                    })
                    .from_reader(bytes);
                for record in reader.records() {
                    add(record
                        .map_err(|_| "invalid recipient list")?
                        .iter()
                        .map(str::to_owned)
                        .collect())?
                }
            }
            "xlsx" | "ods" => {
                // Apply the same ZIP expansion and path budgets as the document reader.
                drop(package::unpack(bytes)?);
                let mut book = open_workbook_auto_from_rs(Cursor::new(bytes))
                    .map_err(|_| "invalid recipient list")?;
                let sheet = book
                    .worksheet_range_at(0)
                    .ok_or("invalid recipient list")?
                    .map_err(|_| "invalid recipient list")?;
                for row in sheet.rows() {
                    add(row.iter().map(ToString::to_string).collect())?
                }
            }
            _ => return Err("invalid recipient list"),
        }
        if rows.len() < 2 {
            return Err("invalid recipient list");
        }
        let headers: Vec<_> = rows.remove(0).iter().map(|s| s.trim().to_owned()).collect();
        for (i, h) in headers.iter().enumerate() {
            if matches!(h.as_str(), "NososGreeting" | "NososAddress")
                || h.is_empty()
                || h.len() > 128
                || h.contains(['"', '⟦', '⟧', '\\'])
                || h.chars().any(char::is_control)
                || headers[..i].iter().any(|k| k.eq_ignore_ascii_case(h))
            {
                return Err("invalid recipient list");
            }
        }
        Ok(Self { headers, rows })
    }
    pub fn matching(&self, filter: &str) -> Vec<usize> {
        let key = filter.trim().to_lowercase();
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.iter().any(|s| s.to_lowercase().contains(&key)))
            .map(|(i, _)| i)
            .collect()
    }
    fn column(&self, row: usize, names: &[&str]) -> Option<&str> {
        let i = self
            .headers
            .iter()
            .position(|h| names.iter().any(|n| h.eq_ignore_ascii_case(n)))?;
        self.rows.get(row)?.get(i).map(|s| s.trim())
    }
    /// Reuse the merge address field and fall back to the supplied columns
    /// when a list uses its own header names.
    pub fn addresses(&self, rows: &[usize], arabic: bool) -> Result<Vec<String>> {
        let mut remaining = crate::edit::MAX_DOC_BYTES;
        rows.iter()
            .map(|&row| {
                let fields = self.rows.get(row).ok_or("invalid recipient list")?;
                let mut value = self.value(row, "NososAddress", arabic)?;
                if value.is_empty() {
                    value = fields.join("\n");
                    value = crate::edit::digits(&value, arabic);
                }
                remaining = remaining
                    .checked_sub(value.len())
                    .ok_or("mail merge limit")?;
                Ok(value)
            })
            .collect()
    }
    pub fn email(&self, row: usize) -> Option<&str> {
        self.column(row, &["email", "e-mail", "البريد", "البريد الإلكتروني"])
    }
    pub fn value(&self, row: usize, key: &str, arabic: bool) -> Result<String> {
        let name = self.column(row, &["name", "full name", "الاسم", "اسم"]);
        let value = match key {
            "NososGreeting" => {
                let name = name.ok_or("unknown merge field")?;
                let gender = self
                    .column(row, &["gender", "sex", "الجنس", "النوع"])
                    .unwrap_or("")
                    .to_lowercase();
                if arabic {
                    match gender.as_str() {
                        "f" | "female" | "أنثى" | "انثى" => {
                            format!("السيدة {name} المحترمة،")
                        }
                        "m" | "male" | "ذكر" => format!("السيد {name} المحترم،"),
                        _ => format!("مرحبًا {name}،"),
                    }
                } else {
                    format!("Dear {name},")
                }
            }
            "NososAddress" => [
                name,
                self.column(row, &["address", "العنوان"]),
                self.column(row, &["city", "المدينة"]),
                self.column(row, &["zip", "postal code", "الرمز البريدي"]),
                self.column(row, &["country", "الدولة", "البلد"]),
            ]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
            _ => self
                .column(row, &[key])
                .ok_or("unknown merge field")?
                .to_owned(),
        };
        Ok(if arabic {
            value
                .chars()
                .map(|c| {
                    if c.is_ascii_digit() {
                        char::from_u32(c as u32 + 0x630).unwrap()
                    } else {
                        c
                    }
                })
                .collect()
        } else {
            value
        })
    }
}

const PART: &str = "word/document.xml";
fn replace(bytes: &[u8], xml: String) -> Result<Vec<u8>> {
    if xml.len() > 24 << 20 {
        return Err("mail merge limit");
    }
    package::xml(xml.as_bytes())?;
    patch::repack(
        bytes,
        BTreeMap::from([(PART.to_owned(), xml.into_bytes())]),
        false,
    )
}

fn run(text: &str, props: &str) -> String {
    let mut out = format!("<w:r>{props}");
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<w:br/>")
        }
        out.push_str("<w:t xml:space=\"preserve\">");
        escape_xml_text(line.trim_end_matches('\r'), &mut out);
        out.push_str("</w:t>");
    }
    out.push_str("</w:r>");
    out
}

pub fn marker(key: &str) -> String {
    format!("⟦MERGEFIELD {key}⟧")
}

/// Where a field of a template stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Body,
    Header,
    Footer,
}

/// The fields of a template, each with the places it is in, in the order of
/// their names.
pub fn discover(bytes: &[u8]) -> Result<Vec<(String, Vec<Place>)>> {
    let parts = package::unpack(bytes)?;
    let mut found = BTreeMap::<String, Vec<Place>>::new();
    let mut read = |path: &str, place: Place| -> Result<()> {
        let tree = package::xml(parts.get(path).ok_or("invalid merge template")?)?;
        for slot in slots(tree.root(), tree.input_text()) {
            let places = found.entry(slot.key).or_default();
            if !places.contains(&place) {
                places.push(place)
            }
        }
        Ok(())
    };
    read(PART, Place::Body)?;
    for side in aside::sides(&parts)? {
        let place = if side.header {
            Place::Header
        } else {
            Place::Footer
        };
        read(&side.path, place)?;
    }
    let count = |place| found.values().filter(|all| all.contains(&place)).count();
    tracing::debug!(
        body = count(Place::Body),
        headers = count(Place::Header),
        footers = count(Place::Footer),
        "found the fields of a template"
    );
    Ok(found.into_iter().collect())
}

/// Whether some text has a field in the notation of the editor.
pub(crate) fn has_marker(text: &str) -> bool {
    text.contains("⟦MERGEFIELD ")
}

/// Only the explicit editor notation becomes a field. Leave existing Word fields alone.
pub(crate) fn fields(bytes: Vec<u8>) -> Result<Vec<u8>> {
    let parts = package::unpack(&bytes)?;
    let mut changed = BTreeMap::new();
    let sides = aside::sides(&parts)?;
    let paths = std::iter::once(PART).chain(sides.iter().map(|side| side.path.as_str()));
    for path in paths {
        let data = parts.get(path).ok_or("invalid merge template")?;
        if let Some(xml) = marked_fields(data)? {
            if xml.len() > 24 << 20 {
                return Err("mail merge limit");
            }
            package::xml(xml.as_bytes())?;
            changed.insert(path.to_owned(), xml.into_bytes());
        }
    }
    if changed.is_empty() {
        return Ok(bytes);
    }
    patch::repack(&bytes, changed, false)
}

/// A part with fields in place of their markers, if it has any.
fn marked_fields(data: &[u8]) -> Result<Option<String>> {
    let tree = package::xml(data)?;
    let xml = tree.input_text();
    let mut out = String::new();
    let mut start = 0;
    for r in tree
        .descendants()
        .filter(|n| n.has_tag_name("r") && n.parent().is_some_and(|p| p.has_tag_name("p")))
    {
        if !r
            .children()
            .any(|t| t.has_tag_name("t") && t.text().is_some_and(has_marker))
        {
            continue;
        }
        let props = r
            .children()
            .find(|n| n.has_tag_name("rPr"))
            .map_or("", |p| &xml[p.range()]);
        let mut changed = false;
        let mut content = String::new();
        for t in r
            .children()
            .filter(|n| n.is_element() && !n.has_tag_name("rPr"))
        {
            if !t.has_tag_name("t") {
                content.push_str(&format!("<w:r>{props}{}</w:r>", &xml[t.range()]));
                continue;
            }
            let mut rest = t.text().unwrap_or("");
            while let Some((before, tail)) = rest.split_once("⟦MERGEFIELD ") {
                let Some((key, after)) = tail.split_once('⟧') else {
                    break;
                };
                if key.is_empty() || key.contains('"') {
                    break;
                }
                changed = true;
                if !before.is_empty() {
                    content.push_str(&run(before, props))
                }
                let mut attr = String::new();
                escape_xml_attr(key, &mut attr);
                content.push_str(&format!(
                    "<w:fldSimple w:instr=\" MERGEFIELD &quot;{attr}&quot; \">{}</w:fldSimple>",
                    run(&marker(key), props)
                ));
                rest = after;
            }
            if !rest.is_empty() {
                content.push_str(&run(rest, props))
            }
        }
        if changed && r.range().start >= start {
            out.push_str(&xml[start..r.range().start]);
            out.push_str(&content);
            start = r.range().end;
        }
    }
    if start == 0 {
        return Ok(None);
    }
    out.push_str(&xml[start..]);
    Ok(Some(out))
}

fn field(code: &str) -> Option<&str> {
    let (kind, tail) = code.trim().split_once(char::is_whitespace)?;
    if !kind.eq_ignore_ascii_case("MERGEFIELD") {
        return None;
    }
    let tail = tail.trim_start();
    if let Some(s) = tail.strip_prefix('"') {
        Some(s.split_once('"')?.0)
    } else {
        tail.split_whitespace().next()
    }
}

struct Slot {
    span: Range<usize>,
    key: String,
    props: String,
}

/// The simple and the multi-run complex fields under a node, in order.
fn slots(root: roxmltree::Node<'_, '_>, xml: &str) -> Vec<Slot> {
    let mut slots = vec![];
    for p in root.descendants().filter(|n| n.has_tag_name("p")) {
        let mut begin = None;
        let mut code = String::new();
        let mut props = "";
        for r in p.children().filter(|n| n.is_element()) {
            let style = r
                .descendants()
                .find(|n| n.has_tag_name("rPr"))
                .map_or("", |n| &xml[n.range()]);
            if r.has_tag_name("fldSimple") {
                if let Some(key) = r
                    .attributes()
                    .find(|a| a.name() == "instr")
                    .and_then(|a| field(a.value()))
                {
                    slots.push(Slot {
                        span: r.range(),
                        key: key.into(),
                        props: style.into(),
                    });
                }
            } else if r.has_tag_name("r") {
                for n in r.children() {
                    if n.has_tag_name("fldChar") {
                        match n
                            .attributes()
                            .find(|a| a.name() == "fldCharType")
                            .map(|a| a.value())
                        {
                            Some("begin") => {
                                begin = Some(r.range().start);
                                code.clear();
                                props = "";
                            }
                            Some("end") => {
                                if let (Some(a), Some(key)) = (begin.take(), field(&code)) {
                                    slots.push(Slot {
                                        span: a..r.range().end,
                                        key: key.into(),
                                        props: props.into(),
                                    });
                                }
                            }
                            _ => {}
                        }
                    } else if n.has_tag_name("instrText") {
                        code.push_str(n.text().unwrap_or(""))
                    } else if n.has_tag_name("t") && begin.is_some() {
                        props = style
                    }
                }
            }
        }
    }
    slots.sort_by_key(|s| s.span.start);
    slots
}

/// Resolve the fields once, then copy the letter for each recipient. Fields in
/// headers and footers give each letter a section of its own.
pub fn letters(bytes: &[u8], list: &Recipients, rows: &[usize], arabic: bool) -> Result<Vec<u8>> {
    if rows.is_empty() || rows.iter().any(|i| *i >= list.rows.len()) {
        return Err("invalid merge template");
    }
    let parts = package::unpack(bytes)?;
    if let Some(merged) = aside::letters(bytes, &parts, list, rows, arabic)? {
        return Ok(merged);
    }
    let tree = package::xml(parts.get(PART).ok_or("invalid merge template")?)?;
    let xml = tree.input_text();
    let body = tree
        .descendants()
        .find(|n| n.has_tag_name("body"))
        .ok_or("invalid merge template")?;
    let start = body
        .first_element_child()
        .ok_or("invalid merge template")?
        .range()
        .start;
    let last = body.last_element_child().ok_or("invalid merge template")?;
    let end = if last.has_tag_name("sectPr") {
        last.range().start
    } else {
        last.range().end
    };
    let slots = slots(body, xml);
    if slots.is_empty() {
        return Err("invalid merge template");
    }
    let mut out = xml[..start].to_owned();
    for (i, &row) in rows.iter().enumerate() {
        if i > 0 {
            out.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>")
        }
        let mut at = start;
        for s in &slots {
            out.push_str(xml.get(at..s.span.start).ok_or("invalid merge template")?);
            out.push_str(&run(&list.value(row, &s.key, arabic)?, &s.props));
            if out.len() > 24 << 20 {
                return Err("mail merge limit");
            }
            at = s.span.end;
        }
        out.push_str(xml.get(at..end).ok_or("invalid merge template")?);
    }
    out.push_str(&xml[end..]);
    replace(bytes, out)
}

/// The same letters as an OpenDocument text file.
pub fn letters_odt(
    bytes: &[u8],
    list: &Recipients,
    rows: &[usize],
    arabic: bool,
) -> Result<Vec<u8>> {
    let merged = crate::parse(&letters(bytes, list, rows, arabic)?)?;
    let out = crate::write::write_as(&merged, crate::DocumentFormat::OpenDocument)?;
    tracing::info!(letters = rows.len(), "mail merge written as OpenDocument");
    Ok(out)
}
