// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::edit::{author, DocRange, EditSession};
use crate::write::write_docx;
const NOTES: &str = "word/comments.xml";
const EXT: &str = "word/commentsExtended.xml";
const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

#[derive(Default, Debug, Clone)]
pub struct Comment {
    pub reference: String,
    pub author: String,
    pub text: String,
    pub parent: Option<usize>,
    pub resolved: bool,
}
fn para_id<'a>(n: Node<'a>) -> &'a str {
    n.children()
        .filter(|n| name(*n) == "p")
        .next_back()
        .map_or("", |p| attribute(p, "paraId"))
}
fn notes<'a>(root: Node<'a>) -> Vec<Node<'a>> {
    root.children().filter(|n| name(*n) == "comment").collect()
}
fn comments(parts: &Parts) -> Result<Vec<Comment>> {
    let Some(data) = parts.get(NOTES) else {
        return Ok(vec![]);
    };
    let tree = xml(data)?;
    let ext = parts.get(EXT).map(|d| xml(d)).transpose()?;
    let list = notes(tree.root_element());
    let ids: HashMap<_, _> = list
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let id = para_id(*n);
            (!id.is_empty()).then_some((id, i))
        })
        .collect();
    let extra: HashMap<_, _> = ext
        .iter()
        .flat_map(|t| t.descendants())
        .filter(|n| name(*n) == "commentEx")
        .map(|n| (attribute(n, "paraId"), n))
        .collect();
    Ok(list
        .iter()
        .map(|&n| {
            let meta = extra.get(para_id(n));
            Comment {
                reference: format!("[{}]", attribute(n, "id")),
                author: attribute(n, "author").into(),
                text: n
                    .descendants()
                    .filter(|t| name(*t) == "t")
                    .filter_map(|t| t.text())
                    .collect(),
                parent: meta.and_then(|m| ids.get(attribute(*m, "paraIdParent")).copied()),
                resolved: meta
                    .is_some_and(|m| matches!(attribute(*m, "done"), "1" | "true" | "on")),
            }
        })
        .collect())
}
impl EditSession {
    pub fn comment_position(&self, notes: &[Comment], index: usize) -> Option<crate::edit::DocPos> {
        let note = notes.get(index)?;
        let mut seen = 0;
        for (block, b) in self.document().blocks.iter().enumerate() {
            let Block::Paragraph(p) = b else { continue };
            let mut offset = 0;
            for r in &p.runs {
                if r.format.comment_reference {
                    if (note.reference.is_empty() && seen == index) || r.text == note.reference {
                        return Some(crate::edit::DocPos::new(block, offset));
                    }
                    seen += 1;
                }
                offset += r.text.len();
            }
        }
        None
    }
    pub fn comments(&self) -> Result<Vec<Comment>> {
        if self.document().odt_origin.is_some() {
            return crate::patch::odt_review::notes(self.document());
        }
        comments(&unpack(&write_docx(self.document())?)?)
    }
    pub fn comment(
        &mut self,
        range: DocRange,
        index: usize,
        action: &str,
        message: &str,
    ) -> Result<()> {
        self.ensure_editable()?;
        if self.document().odt_origin.is_some() {
            return crate::patch::odt_review::comment(self, range, index, action, message);
        }
        let range = if action == "reply" {
            let notes = self.comments()?;
            DocRange::collapsed(self.comment_position(&notes, index).ok_or(UNSAFE)?)
        } else {
            range
        };
        let mut package = write_docx(self.document())?;
        if action == "add" || action == "reply" {
            package = anchored(&package, message, &author(), Some(range))?
        }
        if action != "add" {
            package = modify(&package, index, action, message)?
        }
        self.commit_package(Self::open(&package)?)
    }
}
fn modify(package: &[u8], index: usize, action: &str, message: &str) -> Result<Vec<u8>> {
    let parts = unpack(package)?;
    let path = main_path(&parts)?;
    let data = parts.get(NOTES).ok_or(UNSAFE)?;
    let tree = xml(data)?;
    let raw = std::str::from_utf8(data).map_err(|_| UNSAFE)?;
    let list = notes(tree.root_element());
    let n = *list.get(index).ok_or(UNSAFE)?;
    let mut changed = BTreeMap::new();
    let mut edits = vec![];
    let blank = format!(r#"<w15:commentsEx xmlns:w15="{W15}"/>"#);
    let extended = parts.get(EXT).map_or(blank.as_bytes(), |d| &d[..]);
    let ext = xml(extended)?;
    let exraw = std::str::from_utf8(extended).map_err(|_| UNSAFE)?;
    let mut exedits = vec![];
    let mut additions = String::new();
    match action {
        "edit" => {
            if message.trim().is_empty() || message.len() > 65536 {
                return Err("invalid document comment");
            }
            let mut words = String::new();
            escape_xml_text(message, &mut words);
            let ns = n.tag_name().namespace().ok_or(UNSAFE)?;
            for t in n.descendants().filter(|t| name(*t) == "t") {
                edits.push((
                    t.range(),
                    format!(r#"<w:t xmlns:w="{ns}" xml:space="preserve">{words}</w:t>"#),
                ));
                words.clear();
            }
            if edits.is_empty() {
                return Err(UNSAFE);
            }
        }
        "delete" => {
            let rows = comments(&parts)?;
            let mut gone = HashSet::from([index]);
            for (i, row) in rows.iter().enumerate() {
                if row.parent.is_some_and(|p| gone.contains(&p)) {
                    gone.insert(i);
                }
            }
            let mut ids = HashSet::new();
            let mut paras = HashSet::new();
            for i in gone {
                let node = list[i];
                ids.insert(attribute(node, "id"));
                paras.insert(para_id(node));
                edits.push((node.range(), String::new()));
            }
            for e in ext
                .descendants()
                .filter(|e| name(*e) == "commentEx" && paras.contains(attribute(*e, "paraId")))
            {
                exedits.push((e.range(), String::new()));
            }
            let body = parts.get(&path).ok_or(UNSAFE)?;
            let doc = xml(body)?;
            let refs = doc
                .descendants()
                .filter(|e| {
                    matches!(
                        name(*e),
                        "commentReference" | "commentRangeStart" | "commentRangeEnd"
                    ) && ids.contains(attribute(*e, "id"))
                })
                .map(|e| (e.range(), String::new()))
                .collect();
            changed.insert(
                path.clone(),
                splice(std::str::from_utf8(body).map_err(|_| UNSAFE)?, refs).into_bytes(),
            );
        }
        "resolve" | "reply" => {
            let mut used: HashSet<_> = tree
                .descendants()
                .map(|n| attribute(n, "paraId").to_owned())
                .collect();
            let mut next = 1u32;
            let mut ensure = |node: Node<'_>| -> Result<String> {
                let id = para_id(node);
                if !id.is_empty() {
                    return Ok(id.to_owned());
                }
                let p = node
                    .children()
                    .filter(|p| name(*p) == "p")
                    .next_back()
                    .ok_or(UNSAFE)?;
                let id = loop {
                    let v = format!("{next:08X}");
                    next += 1;
                    if used.insert(v.clone()) {
                        break v;
                    }
                };
                let at = p.range().start
                    + raw[p.range()]
                        .find([' ', '/', '>', '\t', '\n', '\r'])
                        .ok_or(UNSAFE)?;
                edits.push((at..at, format!(r#" xmlns:n14="{W14}" n14:paraId="{id}""#)));
                Ok(id)
            };
            let parent = ensure(n)?;
            if parent.len() != 8 || !parent.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(UNSAFE);
            }
            let (id, relation) = if action == "reply" {
                if index + 1 >= list.len() {
                    return Err(UNSAFE);
                }
                (
                    ensure(*list.last().ok_or(UNSAFE)?)?,
                    format!(r#" w15:paraIdParent="{parent}""#),
                )
            } else {
                (parent, String::new())
            };
            if let Some(e) = ext
                .descendants()
                .find(|e| name(*e) == "commentEx" && attribute(*e, "paraId") == id)
            {
                if let Some(a) = e.attributes().find(|a| a.name() == "done") {
                    exedits.push((
                        a.range_value(),
                        if matches!(a.value(), "1" | "true" | "on") {
                            "0"
                        } else {
                            "1"
                        }
                        .into(),
                    ));
                } else {
                    let at =
                        e.range().start + exraw[e.range()].find([' ', '/', '>']).ok_or(UNSAFE)?;
                    exedits.push((at..at, format!(r#" xmlns:n15="{W15}" n15:done="1""#)))
                }
            } else {
                let done = usize::from(action == "resolve");
                additions = format!(
                    r#"<w15:commentEx xmlns:w15="{W15}" w15:paraId="{id}"{relation} w15:done="{done}"/>"#
                );
            }
            if !parts.contains_key(EXT) {
                let rel = part_rels(&path);
                let rels = parts.get(&rel).ok_or(UNSAFE)?;
                if xml(rels)?.descendants().any(|n| {
                    attribute(n, "Id") == "rIdNososThreads"
                        || attribute(n, "Type").ends_with("/commentsExtended")
                }) {
                    return Err(UNSAFE);
                }
                changed.insert(rel,append(rels,r#"<{}Relationship Id="rIdNososThreads" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="/word/commentsExtended.xml"/>"#)?.into_bytes());
                changed.insert(TYPES.into(),append(parts.get(TYPES).ok_or(UNSAFE)?,r#"<{}Override PartName="/word/commentsExtended.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml"/>"#)?.into_bytes());
            }
        }
        _ => return Err(UNSAFE),
    }
    if !edits.is_empty() {
        changed.insert(NOTES.into(), splice(raw, edits).into_bytes());
    }
    if !exedits.is_empty() || !additions.is_empty() {
        let mut out = splice(exraw, exedits);
        if !additions.is_empty() {
            out = append(out.as_bytes(), &additions)?
        }
        changed.insert(EXT.into(), out.into_bytes());
    }
    let signed = has_signature(package);
    if signed {
        unsign(&parts, &mut changed)?
    }
    repack(package, changed, signed)
}
