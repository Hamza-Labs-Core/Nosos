// SPDX-License-Identifier: MPL-2.0
//! Document metadata. Keep package-only fields and typed custom properties
//! intact unless their values change. Nothing here reads a system identity.
use crate::{
    package::{xml, Parts},
    write::{escape_xml_attr, escape_xml_text},
    Document, Result,
};
use roxmltree::Node;
use std::{collections::BTreeMap, fmt::Write};

const CORE: &str = "docProps/core.xml";
const APP: &str = "docProps/app.xml";
const CUSTOM: &str = "docProps/custom.xml";
const META: &str = "meta.xml";
const MAX: usize = 1024 * 1024;
const DC: &str = "http://purl.org/dc/elements/1.1/";
const CP: &str = "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
const EP: &str = "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties";
const USER: &str = "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties";
const VT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes";
const ODF: &str = "urn:oasis:names:tc:opendocument:xmlns:meta:1.0";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Properties {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
    pub comments: String,
    pub company: String,
    pub manager: String,
    pub last_modified_by: String,
    pub revision: String,
    /// Total editing minutes in Word, ISO 8601 duration in OpenDocument.
    pub editing_time: String,
    pub custom: BTreeMap<String, String>,
}

/// Metadata edits must not copy document text or the original package into
/// the undo journal. The field index is restored along with the values.
#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub properties: Properties,
    pub fields: BTreeMap<String, String>,
    pub edited: bool,
}
impl Snapshot {
    pub fn swap(&mut self, doc: &mut Document) {
        std::mem::swap(&mut self.properties, &mut doc.properties);
        std::mem::swap(&mut self.fields, &mut doc.field_properties);
        std::mem::swap(&mut self.edited, &mut doc.properties_edited);
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self
                .fields
                .iter()
                .chain(&self.properties.custom)
                .map(|(key, value)| 64 + key.capacity() + value.capacity())
                .sum::<usize>()
    }
}

fn name<'a>(node: Node<'a, '_>) -> &'a str {
    node.attributes()
        .find(|a| a.name() == "name")
        .map_or("", |a| a.value())
}

fn value<'a>(node: Node<'a, '_>) -> &'a str {
    if node.tag_name().name() == "property" {
        node.first_element_child()
            .and_then(|v| v.text())
            .unwrap_or_default()
    } else {
        node.text().unwrap_or_default()
    }
}

pub(crate) fn read(
    parts: &Parts,
    word: bool,
    fields: &mut BTreeMap<String, String>,
) -> Result<Properties> {
    tracing::trace!(word, "read document properties");
    let mut p = Properties::default();
    let paths: &[&str] = if word { &[CORE, APP, CUSTOM] } else { &[META] };
    for &path in paths {
        let Some(bytes) = parts.get(path) else {
            continue;
        };
        if bytes.len() > MAX {
            return Err("XML limit");
        }
        let tree = xml(bytes)?;
        let root = tree.root_element();
        let container = if path == META {
            root.children()
                .find(|n| n.tag_name().name() == "meta")
                .ok_or("invalid XML")?
        } else {
            root
        };
        for n in container.children().filter(Node::is_element) {
            let text = value(n);
            let tag = n.tag_name().name();
            // Other scalar properties (page count, dates, etc.) remain usable
            // in document fields. Never index the children of custom values.
            if !matches!(tag, "user-defined" | "property")
                && !text.trim().is_empty()
                && text.len() <= 4096
            {
                fields.insert(tag.to_lowercase(), text.to_owned());
            }
            match tag {
                "title" => p.title = text.into(),
                "subject" => p.subject = text.into(),
                "initial-creator" => p.author = text.into(),
                "creator" if path == META => p.last_modified_by = text.into(),
                "creator" => p.author = text.into(),
                "description" => p.comments = text.into(),
                "keywords" => p.keywords = text.into(),
                "keyword" => {
                    if !p.keywords.is_empty() {
                        p.keywords.push_str(", ")
                    }
                    p.keywords.push_str(text);
                }
                "lastModifiedBy" => p.last_modified_by = text.into(),
                "revision" | "editing-cycles" => p.revision = text.into(),
                "TotalTime" | "editing-duration" => p.editing_time = text.into(),
                "Company" => p.company = text.into(),
                "Manager" => p.manager = text.into(),
                "user-defined" | "property" if !name(n).is_empty() => {
                    p.custom.insert(name(n).into(), text.into());
                }
                _ => {}
            }
        }
    }
    if !word {
        if p.author.is_empty() {
            p.author.clone_from(&p.last_modified_by)
        }
        for (key, field) in [("Company", &mut p.company), ("Manager", &mut p.manager)] {
            if let Some(text) = p.custom.remove(key) {
                *field = text
            }
        }
    }
    p.index(fields);
    Ok(p)
}

impl Properties {
    pub fn remove_personal_details(&mut self) {
        self.author.clear();
        self.last_modified_by.clear();
        self.company.clear();
        self.manager.clear();
        self.revision.clear();
        self.editing_time.clear();
        self.custom.clear();
    }

    pub(crate) fn index(&self, fields: &mut BTreeMap<String, String>) {
        for (key, text) in self.custom.iter().map(|(k, v)| (k.as_str(), v)).chain([
            ("title", &self.title),
            ("author", &self.author),
            ("creator", &self.author),
            ("subject", &self.subject),
            ("keywords", &self.keywords),
            ("comments", &self.comments),
            ("description", &self.comments),
            ("company", &self.company),
            ("manager", &self.manager),
            ("lastsavedby", &self.last_modified_by),
            ("lastmodifiedby", &self.last_modified_by),
            ("revision", &self.revision),
            ("totaltime", &self.editing_time),
        ]) {
            if !text.is_empty() {
                fields.insert(key.to_lowercase(), text.clone());
            }
        }
    }
}

fn escaped(v: &str) -> String {
    let mut text = String::new();
    escape_xml_text(v, &mut text);
    text
}

/// Insert before the closing tag, including for an empty element with an
/// arbitrary namespace prefix. Keep the original opening tag and attributes.
fn insert(raw: &str, parent: Node<'_, '_>, added: &str) -> Result<String> {
    let range = parent.range();
    let element = &raw[range.clone()];
    let mut result = raw.to_owned();
    if element.ends_with("/>") {
        let tag = element[1..]
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .ok_or("invalid XML")?;
        result.replace_range(range.end - 2..range.end, &format!(">{added}</{tag}>"));
    } else {
        let offset = element.rfind("</").ok_or("invalid XML")?;
        result.insert_str(range.start + offset, added);
    }
    Ok(result)
}

fn metadata(path: &str, source: &[u8], p: &Properties) -> Result<Vec<u8>> {
    if source.len() > MAX {
        return Err("XML limit");
    }
    let raw = std::str::from_utf8(source).map_err(|_| "XML encoding")?;
    let tree = xml(source)?;
    let root = tree.root_element();
    let odt = path == META;
    let parent = if odt {
        root.children()
            .find(|n| n.tag_name().name() == "meta")
            .ok_or("invalid XML")?
    } else {
        root
    };
    let mut added = String::new();
    let mut remove = Vec::new();
    let mut custom = if odt || path == CUSTOM {
        p.custom.clone()
    } else {
        BTreeMap::new()
    };
    let mut pid = 1u32;
    if odt {
        for (key, text) in [("Company", &p.company), ("Manager", &p.manager)] {
            if !text.is_empty() {
                custom.insert(key.into(), text.clone());
            }
        }
    }
    let mut time = p.editing_time.clone();
    if odt && time.parse::<u64>().is_ok() {
        time = format!("PT{time}M");
    } else if path == APP && time.starts_with('P') {
        time = minutes(&time).map(|m| m.to_string()).unwrap_or_default();
    }
    let mut fields: Vec<(&str, &str, &str)> = vec![];
    if path == CORE || odt {
        fields.extend([
            ("title", DC, p.title.as_str()),
            ("subject", DC, p.subject.as_str()),
            ("description", DC, p.comments.as_str()),
        ]);
        if odt {
            fields.extend([
                ("initial-creator", ODF, p.author.as_str()),
                ("creator", DC, p.last_modified_by.as_str()),
                ("keyword", ODF, p.keywords.as_str()),
                ("editing-cycles", ODF, p.revision.as_str()),
                ("editing-duration", ODF, time.as_str()),
            ]);
        } else {
            fields.extend([
                ("creator", DC, p.author.as_str()),
                ("lastModifiedBy", CP, p.last_modified_by.as_str()),
                ("keywords", CP, p.keywords.as_str()),
                ("revision", CP, p.revision.as_str()),
            ]);
        }
    } else if path == APP {
        fields.extend([
            ("Company", EP, p.company.as_str()),
            ("Manager", EP, p.manager.as_str()),
            ("TotalTime", EP, time.as_str()),
        ]);
    }
    for n in parent.children().filter(Node::is_element) {
        let tag = n.tag_name().name();
        if matches!((path, tag), (CUSTOM, "property") | (META, "user-defined")) {
            let key = name(n);
            if custom.get(key).is_some_and(|v| v == value(n)) {
                // In particular, a number or a date stays typed.
                custom.remove(key);
                pid = pid.max(n.attribute("pid").and_then(|n| n.parse().ok()).unwrap_or(1));
                continue;
            }
            remove.push(n.range());
        } else if fields.iter().any(|(key, _, _)| *key == tag) {
            remove.push(n.range());
        }
    }
    for (key, ns, text) in fields {
        if !text.is_empty() {
            write!(added, r#"<{key} xmlns="{ns}">{}</{key}>"#, escaped(text)).unwrap();
        }
    }
    for (key, text) in custom {
        let mut attr = String::new();
        escape_xml_attr(&key, &mut attr);
        let text = escaped(&text);
        if odt {
            write!(added,r#"<meta:user-defined xmlns:meta="{ODF}" meta:name="{attr}" meta:value-type="string">{text}</meta:user-defined>"#).unwrap();
        } else {
            pid = pid.checked_add(1).ok_or("XML limit")?;
            write!(added,r#"<property xmlns="{USER}" xmlns:vt="{VT}" fmtid="{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}" pid="{pid}" name="{attr}"><vt:lpwstr>{text}</vt:lpwstr></property>"#).unwrap();
        }
    }
    let mut result = insert(raw, parent, &added)?;
    for range in remove.into_iter().rev() {
        result.replace_range(range, "");
    }
    if result.len() > MAX {
        return Err("XML limit");
    }
    Ok(result.into_bytes())
}

fn minutes(duration: &str) -> Option<u64> {
    let mut total = 0u64;
    let mut value = 0u64;
    for ch in duration.strip_prefix('P')?.chars() {
        if ch.is_ascii_digit() {
            value = value
                .checked_mul(10)?
                .checked_add(ch.to_digit(10)? as u64)?;
            continue;
        }
        let factor = match ch {
            'D' => 1440,
            'H' => 60,
            'M' => 1,
            'T' | 'S' => 0,
            _ => return None,
        };
        total = total.checked_add(value.checked_mul(factor)?)?;
        value = 0;
    }
    Some(total)
}

pub(crate) fn odt(parts: &mut Parts, doc: &Document) -> Result<()> {
    if doc.properties_edited
        || (doc.odt_origin.is_none() && doc.properties != Properties::default())
    {
        tracing::debug!("serialize ODT properties");
        let data = parts.get(META).ok_or("invalid XML")?;
        parts.insert(META.into(), metadata(META, data, &doc.properties)?.into());
    }
    Ok(())
}

const RELS: &str = "_rels/.rels";
const TYPES: &str = "[Content_Types].xml";

/// Add relationships and content types even for a document which has never
/// had properties. Never take over an existing relationship ID.
fn register(parts: &Parts, changes: &mut BTreeMap<String, Vec<u8>>, paths: &[&str]) -> Result<()> {
    for path in [RELS, TYPES] {
        let data = parts.get(path).ok_or("invalid XML")?;
        let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
        let tree = xml(data)?;
        let root = tree.root_element();
        let mut added = String::new();
        let mut index = 1;
        let used: std::collections::HashSet<_> =
            root.children().filter_map(|n| n.attribute("Id")).collect();
        for &part in paths {
            let (kind,rel)=match part {
                CORE=>("package.core-properties","http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties"),
                APP=>("officedocument.extended-properties","http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties"),
                _=>("officedocument.custom-properties","http://schemas.openxmlformats.org/officeDocument/2006/relationships/custom-properties"),
            };
            if path == TYPES {
                if !root.children().any(|n| {
                    n.attribute("PartName")
                        .is_some_and(|v| v.trim_start_matches('/') == part)
                }) {
                    write!(added,r#"<Override xmlns="http://schemas.openxmlformats.org/package/2006/content-types" PartName="/{part}" ContentType="application/vnd.openxmlformats-{kind}+xml"/>"#).unwrap();
                }
            } else if !root.children().any(|n| {
                n.attribute("Target")
                    .is_some_and(|v| v.trim_start_matches('/') == part)
            }) {
                while used.contains(format!("rIdProps{index}").as_str()) {
                    index += 1;
                }
                write!(added,r#"<Relationship xmlns="http://schemas.openxmlformats.org/package/2006/relationships" Id="rIdProps{index}" Type="{rel}" Target="{part}"/>"#).unwrap();
                index += 1;
            }
        }
        if !added.is_empty() {
            changes.insert(path.into(), insert(raw, root, &added)?.into_bytes());
        }
    }
    Ok(())
}

pub(crate) fn docx(bytes: Vec<u8>, doc: &Document) -> Result<Vec<u8>> {
    let p = &doc.properties;
    if !doc.properties_edited && (doc.origin.is_some() || p == &Properties::default()) {
        return Ok(bytes);
    }
    tracing::debug!("serialize DOCX properties");
    let parts = crate::package::unpack(&bytes)?;
    let mut changes = BTreeMap::new();
    let mut paths = vec![];
    for (path, root, ns) in [
        (CORE, "coreProperties", CP),
        (APP, "Properties", EP),
        (CUSTOM, "Properties", USER),
    ] {
        if path == CUSTOM && !parts.contains_key(path) && p.custom.is_empty() {
            continue;
        }
        let blank = format!(r#"<{root} xmlns="{ns}"/>"#);
        let source = parts.get(path).map_or(blank.as_bytes(), AsRef::as_ref);
        changes.insert(path.into(), metadata(path, source, p)?);
        paths.push(path);
    }
    register(&parts, &mut changes, &paths)?;
    let unsigned = crate::patch::has_signature(&bytes);
    if unsigned {
        crate::patch::unsign(&parts, &mut changes)?;
    }
    crate::patch::repack(&bytes, changes, unsigned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_typed_values_and_unknown_metadata_until_edited() {
        let raw=br#"<Properties xmlns="urn:test" xmlns:vt="urn:types"><property pid="9" name="Count"><vt:i4>42</vt:i4></property><other/></Properties>"#;
        let mut props = Properties {
            custom: [("Count".into(), "42".into()), ("Text".into(), "حرف".into())].into(),
            ..Default::default()
        };
        let saved = metadata(CUSTOM, raw, &props).unwrap();
        let text = std::str::from_utf8(&saved).unwrap();
        assert!(text.contains("<vt:i4>42</vt:i4>"));
        assert!(text.contains("pid=\"10\""));
        assert!(text.contains("<other/>"));
        props.remove_personal_details();
        let clean = metadata(CUSTOM, &saved, &props).unwrap();
        let root = xml(&clean).unwrap();
        assert_eq!(
            root.root_element()
                .first_element_child()
                .unwrap()
                .tag_name()
                .name(),
            "other"
        );
        assert_eq!(
            root.root_element()
                .children()
                .filter(Node::is_element)
                .count(),
            1
        );
    }

    #[test]
    fn damaged_property_parts_cannot_be_reported_as_scrubbed() {
        let parts = Parts::from([(CORE.into(), std::sync::Arc::from(b"<broken>".as_slice()))]);
        assert_eq!(read(&parts, true, &mut BTreeMap::new()), Err("invalid XML"));
        let mut edit = crate::edit::EditSession::from_document(Document {
            properties_unreadable: true,
            ..Default::default()
        });
        assert_eq!(edit.remove_personal_details(), Err("invalid XML"));
        assert!(!edit.is_dirty());
    }
}
