// SPDX-License-Identifier: MPL-2.0
//! DOCX transactions for notes, research fields and Office Math. Resolve
//! offsets against the just-saved package. Never keep ranges across edits.
use super::{
    append, attribute, element_head, end_tag, find, has_signature, name, repack, splice, start_tag,
    unsign, with_prefix, Node, REL_NS, STRICT, TRANSITIONAL, TYPES,
};
use crate::edit::{locks, DocPos, EditSession};
use crate::numbering::W_NS;
use crate::{
    package::{unpack, xml, Parts},
    parse::{main_part, parse_traced, part_rels, Trace},
    write::{escape_xml_attr, escape_xml_text, MAX_XML_ENTRY_BYTES},
    Block, Document, Format, Paragraph, Result, Section,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
};

mod bibliography;
mod content;
mod fields;
pub(crate) mod math;
mod notes;
pub use bibliography::{bibtex, CitationStyle, Source, SourceKind};
pub(crate) use content::{answered, rebound};
pub use content::{ContentControl, ContentKind};
pub use fields::Listing;
pub use math::{equation_preview, equation_xml};
pub use notes::NoteOptions;
pub(crate) use notes::{default_notes, is_object, read_notes, renumber, rewritten, run_text, says};

const BAD: &str = "invalid reference or equation";
const BIB: &str = "invalid bibliography";
type Changes = BTreeMap<String, Vec<u8>>;
type Edits = Vec<(Range<usize>, String)>;

fn escaped(text: &str) -> String {
    let mut out = String::new();
    escape_xml_attr(text, &mut out);
    out
}
fn contents<'a>(node: Node<'a>) -> &'a str {
    &node.document().input_text()[node.range()]
}
fn close(node: Node<'_>) -> Result<usize> {
    Ok(node.range().start + contents(node).rfind("</").ok_or(BAD)?)
}
fn checked(raw: &str, mut edits: Edits) -> Result<String> {
    edits.sort_by_key(|e| e.0.start);
    let mut end = 0;
    let mut size = raw.len();
    for (range, next) in &edits {
        if range.start < end || raw.get(range.clone()).is_none() {
            return Err("invalid reference or equation");
        }
        end = range.end;
        size = size - range.len() + next.len();
        if size > MAX_XML_ENTRY_BYTES {
            return Err("entry limit");
        }
    }
    Ok(splice(raw, edits))
}
struct Package<'a> {
    parts: &'a Parts,
    path: &'a str,
    root: Node<'a>,
    bytes: &'a [u8],
    changed: Changes,
    edits: Edits,
}
impl Package<'_> {
    fn word(&self) -> &str {
        self.root.tag_name().namespace().unwrap_or(W_NS)
    }
    fn body(&self) -> Result<Node<'_>> {
        find(self.root, "body").ok_or(BAD)
    }
    fn data(&self, path: &str) -> Option<&[u8]> {
        self.changed
            .get(path)
            .map(Vec::as_slice)
            .or_else(|| self.parts.get(path).map(AsRef::as_ref))
    }
    fn relate(&mut self, from: &str, kind: &str, target: &str) -> Result<()> {
        let path = part_rels(from);
        let empty = format!(r#"<Relationships xmlns="{REL_NS}"/>"#);
        let data = self.data(&path).unwrap_or(empty.as_bytes());
        let tree = xml(data)?;
        let mut ids = HashSet::new();
        for r in tree
            .root_element()
            .children()
            .filter(|n| name(*n) == "Relationship")
        {
            if attribute(r, "Type").ends_with(&format!("/{kind}"))
                && attribute(r, "Target") == target
            {
                return Ok(());
            }
            ids.insert(attribute(r, "Id"));
        }
        let id = (1..=ids.len() + 1)
            .map(|i| format!("rIdNosos{i}"))
            .find(|id| !ids.contains(id.as_str()))
            .ok_or(BAD)?;
        let ns = if self.word().starts_with("http://purl.") {
            STRICT
        } else {
            TRANSITIONAL
        };
        let next = append(
            data,
            &format!(
                r#"<{{}}Relationship Id="{id}" Type="{ns}/{kind}" Target="{}"/>"#,
                escaped(target)
            ),
        )?;
        self.changed.insert(path, next.into_bytes());
        Ok(())
    }
    fn content_type(&mut self, path: &str, kind: &str) -> Result<()> {
        let data = self.data(TYPES).ok_or(BAD)?;
        if xml(data)?
            .descendants()
            .any(|n| attribute(n, "PartName").strip_prefix('/') == Some(path))
        {
            return Ok(());
        }
        let next = append(
            data,
            &format!(
                r#"<{{}}Override PartName="/{}" ContentType="application/vnd.openxmlformats-officedocument.{kind}+xml"/>"#,
                escaped(path)
            ),
        )?;
        self.changed.insert(TYPES.into(), next.into_bytes());
        Ok(())
    }
    fn word_part(&mut self, kind: &str, text: String) -> Result<()> {
        let path = format!("word/{kind}.xml");
        if !self.parts.contains_key(&path) {
            self.relate(self.path, kind, &format!("{kind}.xml"))?;
            self.content_type(&path, &format!("wordprocessingml.{kind}"))?;
        }
        self.changed.insert(path, text.into_bytes());
        Ok(())
    }

    /// Split a single text leaf at a UTF-8 boundary. Retain run properties on
    /// both sides, and leave unrelated drawings, bookmarks and revisions intact.
    fn inline(&mut self, pos: DocPos, fragment: String, replace_math: bool) -> Result<()> {
        let (doc, trace) = parse_traced(self.bytes)?;
        let unit = trace
            .units
            .iter()
            .find(|u| u.blocks.contains(&pos.block) && u.paragraph != 0)
            .ok_or(BAD)?;
        // An equation that is there already is looked at by itself. Without
        // one, a new equation is put in like all else.
        let held = matches!(doc.blocks.get(pos.block), Some(Block::Paragraph(p))
            if locks::touches(p, pos.offset..pos.offset));
        if held && !replace_math {
            return Err(locks::LOCKED);
        }
        let p = self
            .root
            .descendants()
            .find(|n| name(*n) == "p" && n.range() == unit.range)
            .ok_or(BAD)?;
        let mut offset = pos.offset;
        for block in &doc.blocks[unit.blocks.start..pos.block] {
            offset += match block {
                Block::Paragraph(p) => p.runs.iter().map(|r| r.text.len()).sum::<usize>(),
                Block::Break => 1,
                _ => return Err(BAD),
            };
        }
        let mut leaves = trace.leaves.iter().filter(|l| unit.range.contains(&l.at));
        if let Some(leaf) = leaves.next() {
            let Block::Paragraph(para) = doc.blocks.get(pos.block).ok_or(BAD)? else {
                return Err(BAD);
            };
            if let Some(first) = para.runs.first().filter(|r| r.format.generated_marker) {
                offset = offset.saturating_sub(first.text.len());
            }
            let mut at = 0;
            for l in std::iter::once(leaf).chain(leaves) {
                let start = at;
                at += l.text.len();
                if offset > at || (offset == at && !replace_math) {
                    continue;
                }
                if offset < start {
                    return Err(BAD);
                }
                let n = p
                    .descendants()
                    .find(|n| n.is_element() && n.range().start == l.at)
                    .ok_or(BAD)?;
                if replace_math
                    && l.format.equation.is_some()
                    && matches!(name(n), "oMath" | "oMathPara")
                {
                    if l.format.control_locked || n.ancestors().any(crate::parse::keeps_content) {
                        return Err(locks::LOCKED);
                    }
                    self.edits.push((n.range(), fragment));
                    return Ok(());
                }
                if offset == at {
                    continue;
                }
                if held {
                    return Err(locks::LOCKED);
                }
                let owner = n
                    .ancestors()
                    .find(|a| a.parent_element() == Some(p))
                    .ok_or(BAD)?;
                if offset == start {
                    let i = owner.range().start;
                    self.edits.push((i..i, fragment));
                    return Ok(());
                }
                if name(owner) != "r"
                    || name(n) != "t"
                    || l.format.complex_field != 0
                    || !l.text.is_char_boundary(offset - start)
                {
                    return Err(BAD);
                }
                let (left, right) = l.text.split_at(offset - start);
                let rpr = find(owner, "rPr").map_or("", contents);
                let raw = contents(owner);
                let change = format!(
                    r#"<w:t xml:space="preserve">{}</w:t>{}{fragment}{}{rpr}<w:t xml:space="preserve">{}</w:t>"#,
                    escaped(left),
                    end_tag(raw),
                    start_tag(raw),
                    escaped(right)
                );
                self.edits.push((n.range(), change));
                return Ok(());
            }
            if offset != at {
                return Err(BAD);
            }
        } else if offset != 0 {
            return Err(BAD);
        }
        if held {
            return Err(locks::LOCKED);
        }
        if contents(p).ends_with("/>") {
            self.edits.push((
                p.range(),
                format!(
                    "{}{fragment}{}",
                    start_tag(contents(p)),
                    end_tag(contents(p))
                ),
            ));
        } else {
            let i = close(p)?;
            self.edits.push((i..i, fragment));
        }
        Ok(())
    }
}

impl EditSession {
    fn research(&mut self, apply: impl FnOnce(&mut Package<'_>) -> Result<()>) -> Result<()> {
        self.ensure_editable()?;
        if self.document().reviewed_as_odt() || self.document().restriction().is_some() {
            return Err(BAD);
        }
        let bytes = crate::write::write_docx(self.document())?;
        let parts = unpack(&bytes)?;
        let path = main_part(&parts)?.unwrap_or_else(|| "word/document.xml".into());
        let (part_name, data) = parts.get_key_value(&path).ok_or(BAD)?;
        let tree = xml(data)?;
        let mut pkg = Package {
            parts: &parts,
            path: part_name,
            root: tree.root_element(),
            bytes: &bytes,
            changed: Changes::new(),
            edits: vec![],
        };
        apply(&mut pkg)?;
        if !pkg.edits.is_empty() {
            // Add the conventional prefix without invalidating source offsets.
            if pkg.root.lookup_namespace_uri(Some("w")).is_none() {
                let start = pkg.root.range().start;
                let at = start + element_head(contents(pkg.root)) - 1;
                pkg.edits
                    .push((at..at, format!(r#" xmlns:w="{}""#, escaped(pkg.word()))));
            }
            let main = checked(tree.input_text(), pkg.edits)?;
            pkg.changed.insert(path, main.into_bytes());
        }
        if pkg.changed.is_empty() {
            return Ok(());
        }
        let unsigned = has_signature(&bytes);
        if unsigned {
            unsign(&parts, &mut pkg.changed)?;
        }
        let next = Self::open(&repack(&bytes, pkg.changed, unsigned)?)?;
        self.commit_package(next)
    }
}
