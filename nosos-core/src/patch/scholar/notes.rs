// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteOptions {
    pub format: &'static str,
    pub start: usize,
    pub restart: &'static str,
    pub position: &'static str,
}
impl NoteOptions {
    pub const FORMATS: [&'static str; 9] = [
        "decimal",
        "lowerRoman",
        "upperRoman",
        "lowerLetter",
        "upperLetter",
        "chicago",
        "hindiNumbers",
        "arabicAbjad",
        "arabicAlpha",
    ];
    pub const RESTARTS: [&'static str; 3] = ["continuous", "eachSect", "eachPage"];
    pub fn new(format: &str, start: usize, restart: &str, position: &str) -> Result<Self> {
        if !(1..=32767).contains(&start) {
            return Err(BAD);
        }
        Ok(Self {
            format: Self::FORMATS
                .into_iter()
                .find(|&k| k == format)
                .ok_or(BAD)?,
            start,
            restart: Self::RESTARTS
                .into_iter()
                .find(|&r| r == restart)
                .ok_or(BAD)?,
            position: ["pageBottom", "beneathText", "sectEnd", "docEnd"]
                .into_iter()
                .find(|&p| p == position)
                .ok_or(BAD)?,
        })
    }
    pub fn label(&self, n: usize) -> String {
        if self.format == "chicago" {
            let i = n.saturating_sub(1);
            return ["*", "†", "‡", "§"][i % 4].repeat((1 + i / 4).min(32));
        }
        crate::parse::number(n, self.format)
    }
}
pub(crate) fn default_notes() -> [NoteOptions; 2] {
    [
        NoteOptions {
            format: "decimal",
            start: 1,
            restart: "continuous",
            position: "pageBottom",
        },
        NoteOptions {
            format: "lowerRoman",
            start: 1,
            restart: "continuous",
            position: "docEnd",
        },
    ]
}
fn tag(end: bool) -> &'static str {
    if end {
        "endnote"
    } else {
        "footnote"
    }
}
pub(crate) fn read_notes(n: Node<'_>, mut options: [NoteOptions; 2]) -> [NoteOptions; 2] {
    for (i, opt) in options.iter_mut().enumerate() {
        let Some(pr) = find(n, &format!("{}Pr", tag(i == 1))) else {
            continue;
        };
        let val = |key| find(pr, key).map(|v| attribute(v, "val"));
        if let Some(next) = NoteOptions::FORMATS
            .into_iter()
            .find(|&k| Some(k) == val("numFmt"))
        {
            opt.format = next;
        }
        if let Some(next) = NoteOptions::RESTARTS
            .into_iter()
            .find(|&k| Some(k) == val("numRestart"))
        {
            opt.restart = next;
        }
        if let Some(next) = ["pageBottom", "beneathText", "sectEnd", "docEnd"]
            .into_iter()
            .find(|&k| Some(k) == val("pos"))
        {
            opt.position = next;
        }
        if let Some(start) = val("numStart")
            .and_then(|s| s.parse().ok())
            .filter(|n| (1..=32767).contains(n))
        {
            opt.start = start;
        }
    }
    options
}

/// A note's id joins the two stories. Its ordinal is the position of its
/// reference in reading order, independent of that id and the part's order.
pub(crate) fn renumber(doc: &mut Document, trace: &mut Trace) {
    if doc.footnotes.is_empty() && doc.endnotes.is_empty() {
        return;
    }
    let page_restart = doc
        .sections
        .iter()
        .map(|(_, s)| s)
        .chain([&doc.section])
        .any(|s| s.notes.iter().any(|o| o.restart == "eachPage"));
    let arabic = crate::edit::references::arabic_notes(doc);
    let mut labels = HashMap::new();
    // Lay out again with the actual marks when a page boundary affects counting.
    for pass in 0..if page_restart { 3 } else { 1 } {
        let layout = if pass == 0 {
            None
        } else {
            crate::DocumentLayout::new(doc, true)
                .and_then(|mut l| {
                    l.ensure_all(doc)?;
                    Ok(l)
                })
                .ok()
        };
        let mut previous = [None; 2];
        let mut counts = [0; 2];
        let mut next = HashMap::new();
        for ((block, cell), para) in crate::edit::links::paragraphs(doc) {
            let section = doc.sections.partition_point(|(end, _)| *end <= block);
            let s = doc.sections.get(section).map_or(&doc.section, |(_, s)| s);
            let mut at = 0;
            for run in &para.runs {
                let deleted = run.format.change == Some(crate::Change::Deletion);
                if let Some(id) = run.format.note.as_ref().filter(|_| !deleted) {
                    let kind = usize::from(id.starts_with("end:"));
                    let opt = &s.notes[kind];
                    let group = match opt.restart {
                        "eachPage" => layout
                            .as_ref()
                            .and_then(|l| l.find_line_for_cursor(block, cell, at))
                            .map_or(0, |v| v.0),
                        "eachSect" => section,
                        _ => 0,
                    };
                    if previous[kind].is_none()
                        || (opt.restart != "continuous" && previous[kind] != Some(group))
                    {
                        counts[kind] = opt.start;
                    }
                    previous[kind] = Some(group);
                    let label =
                        crate::edit::references::note_label(opt, counts[kind], arabic.contains(id));
                    next.insert(id.clone(), label);
                    counts[kind] += 1;
                }
                at += run.text.len();
            }
        }
        if labels == next {
            break;
        }
        labels = next;
        let update = |p: &mut Paragraph| {
            let (mut end, mut shift) = (0, 0isize);
            let mut changes = vec![];
            for r in &mut p.runs {
                end += r.text.len();
                if let Some(label) = r.format.note.as_ref().and_then(|id| labels.get(id)) {
                    if label.len() != r.text.len() {
                        shift += label.len() as isize - r.text.len() as isize;
                        changes.push((end, shift));
                    }
                    r.text.clone_from(label);
                }
            }
            crate::edit::references::shift_anchors(p, &changes);
        };
        for block in &mut doc.blocks {
            match block {
                Block::Paragraph(p) => update(p),
                Block::Table(rows) => rows
                    .iter_mut()
                    .flatten()
                    .flat_map(|c| &mut c.paragraphs)
                    .for_each(update),
                Block::Break => (),
            }
        }
        let mut seen = HashSet::new();
        for p in doc.footnotes.iter_mut().chain(&mut doc.endnotes) {
            if let Some(id) = &p.format.note {
                if let (Some(label), Some(r)) = (labels.get(id), p.runs.first_mut()) {
                    r.text = if seen.insert(id.clone()) {
                        format!("{label} ")
                    } else {
                        String::new()
                    };
                }
            }
        }
    }
    for leaf in &mut trace.leaves {
        if let Some(label) = leaf.format.note.as_ref().and_then(|id| labels.get(id)) {
            leaf.text.clone_from(label);
        }
    }
}

fn options_xml(root: Node<'_>, end: bool, opt: &NoteOptions, edits: &mut Edits) -> Result<()> {
    let key = format!("{}Pr", tag(end));
    let old = find(root, &key);
    let extras = old
        .into_iter()
        .flat_map(|p| p.children())
        .filter(|c| {
            c.is_element() && !matches!(name(*c), "pos" | "numFmt" | "numStart" | "numRestart")
        })
        .map(contents)
        .collect::<String>();
    let pr = format!(
        r#"<w:{key}><w:pos w:val="{}"/><w:numFmt w:val="{}"/><w:numStart w:val="{}"/><w:numRestart w:val="{}"/>{extras}</w:{key}>"#,
        opt.position, opt.format, opt.start, opt.restart
    );
    if let Some(old) = old {
        edits.push((old.range(), pr));
    } else if contents(root).ends_with("/>") {
        edits.push((
            root.range(),
            format!(
                "{}{pr}{}",
                start_tag(contents(root)),
                end_tag(contents(root))
            ),
        ));
    } else {
        let after = root.children().find(|c| {
            c.is_element()
                && if name(root) == "settings" {
                    matches!(
                        name(*c),
                        "endnotePr"
                            | "compat"
                            | "docVars"
                            | "rsids"
                            | "mathPr"
                            | "attachedSchema"
                            | "themeFontLang"
                            | "clrSchemeMapping"
                            | "doNotIncludeSubdocsInStats"
                            | "doNotAutoCompressPictures"
                            | "forceUpgrade"
                            | "captions"
                            | "readModeInkLockDown"
                            | "smartTagType"
                            | "schemaLibrary"
                            | "shapeDefaults"
                            | "decimalSymbol"
                            | "listSeparator"
                            | "docId"
                            | "defaultImageDpi"
                    )
                } else {
                    !(matches!(name(*c), "headerReference" | "footerReference")
                        || end && name(*c) == "footnotePr")
                }
        });
        let at = after.map_or(close(root)?, |n| n.range().start);
        edits.push((at..at, pr));
    }
    Ok(())
}

fn reference(kind: &str, id: usize) -> String {
    format!(
        r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{kind}Reference w:id="{id}"/></w:r>"#
    )
}
fn existing(pkg: &Package<'_>, kind: &str) -> Result<(String, usize)> {
    let part = format!("word/{kind}s.xml");
    let data = if let Some(bytes) = pkg.parts.get(&part) {
        with_prefix(bytes)?
    } else {
        format!(r#"<w:{kind}s xmlns:w="{}"/>"#, pkg.word())
    };
    let next = xml(data.as_bytes())?
        .root_element()
        .children()
        .filter_map(|n| attribute(n, "id").parse::<usize>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(BAD)?;
    Ok((data, next))
}
fn append_notes(raw: &str, added: &str) -> Result<String> {
    let tree = xml(raw.as_bytes())?;
    let root = tree.root_element();
    if contents(root).ends_with("/>") {
        Ok(format!(
            "{}{added}{}",
            start_tag(contents(root)),
            end_tag(contents(root))
        ))
    } else {
        let at = close(root)?;
        checked(raw, vec![(at..at, added.to_owned())])
    }
}

impl EditSession {
    pub fn set_note_options(&mut self, end: bool, opt: NoteOptions) -> Result<()> {
        let opt = NoteOptions::new(opt.format, opt.start, opt.restart, opt.position)?;
        if end != matches!(opt.position, "sectEnd" | "docEnd") {
            return Err(BAD);
        }
        self.research(|pkg| {
            let settings = if let Some(s) = pkg.parts.get("word/settings.xml") {
                with_prefix(s)?
            } else {
                format!(r#"<w:settings xmlns:w="{}"/>"#, pkg.word())
            };
            let tree = xml(settings.as_bytes())?;
            let mut edits = vec![];
            options_xml(tree.root_element(), end, &opt, &mut edits)?;
            pkg.word_part("settings", checked(&settings, edits)?)?;
            for sect in pkg.root.descendants().filter(|n| {
                name(*n) == "sectPr" && !n.ancestors().any(|a| name(a) == "sectPrChange")
            }) {
                if find(sect, &format!("{}Pr", tag(end))).is_some() {
                    options_xml(sect, end, &opt, &mut pkg.edits)?;
                }
            }
            Ok(())
        })
    }
    pub fn insert_note(&mut self, pos: DocPos, end: bool, text: &str) -> Result<()> {
        if text.trim().is_empty() || text.len() > 65536 {
            return Err(BAD);
        }
        self.research(|pkg| {
            let kind = tag(end);
            let (raw, id) = existing(pkg, kind)?;
            let bidi = if text.chars().any(crate::is_arabic) {
                "<w:pPr><w:bidi/></w:pPr>"
            } else {
                ""
            };
            let note = format!(
                concat!(
                    r#"<w:{0} w:id="{1}"><w:p>{2}<w:r><w:rPr>"#,
                    r#"<w:vertAlign w:val="superscript"/></w:rPr><w:{0}Ref/></w:r>"#,
                    r#"<w:r><w:t xml:space="preserve"> {3}</w:t></w:r></w:p></w:{0}>"#
                ),
                kind,
                id,
                bidi,
                escaped(text)
            );
            pkg.word_part(&format!("{kind}s"), append_notes(&raw, &note)?)?;
            pkg.inline(pos, reference(kind, id), false)
        })
    }
    /// Move the original XML, including tables, styles and hyperlinks.
    /// Word allocates ids independently in the two note parts.
    pub fn convert_notes(&mut self, from_end: bool, only: Option<&str>) -> Result<()> {
        self.research(|pkg| {
            let from = tag(from_end);
            let to = tag(!from_end);
            let (src, _) = existing(pkg, from)?;
            let (dst, mut next) = existing(pkg, to)?;
            let tree = xml(src.as_bytes())?;
            let mut moved = HashMap::new();
            let mut remove = vec![];
            let mut add = String::new();
            let mut rels = NoteLinks::new(pkg, from, to)?;
            let ref_tag = format!("{from}Ref");
            for n in tree
                .root_element()
                .children()
                .filter(|n| name(*n) == from && matches!(attribute(*n, "type"), "" | "normal"))
            {
                let id = attribute(n, "id");
                if only.is_some_and(|v| v.trim_start_matches("end:") != id) {
                    continue;
                }
                if moved.insert(id, next).is_some() {
                    return Err(BAD);
                }
                let mut body = String::new();
                for c in n.children().filter(|n| n.is_element()) {
                    let base = c.range().start;
                    let mut edits = vec![];
                    for node in c.descendants().filter(|n| n.is_element()) {
                        if name(node) == ref_tag {
                            edits.push((
                                node.range().start - base..node.range().end - base,
                                format!("<w:{to}Ref/>"),
                            ));
                        }
                        for a in node
                            .attributes()
                            .filter(|a| matches!(a.namespace(), Some(TRANSITIONAL | STRICT)))
                        {
                            let value = rels.transfer(a.value())?;
                            let r = a.range_value();
                            edits.push((r.start - base..r.end - base, value));
                        }
                    }
                    body.push_str(&checked(contents(c), edits)?);
                }
                let mut ns = String::new();
                for namespace in n
                    .namespaces()
                    .filter(|ns| ns.name() != Some("w") && ns.name() != Some("xml"))
                {
                    let prefix = namespace.name().map_or(String::new(), |p| format!(":{p}"));
                    write!(ns, r#" xmlns{prefix}="{}""#, escaped(namespace.uri())).unwrap();
                }
                write!(add, r#"<w:{to}{ns} w:id="{next}">{body}</w:{to}>"#).unwrap();
                remove.push((n.range(), String::new()));
                next = next.checked_add(1).ok_or(BAD)?;
            }
            if moved.is_empty() {
                return Err(BAD);
            }
            let key = format!("{from}Reference");
            for n in pkg.root.descendants().filter(|n| name(*n) == key) {
                if let Some(id) = moved.get(attribute(n, "id")) {
                    pkg.edits
                        .push((n.range(), format!(r#"<w:{to}Reference w:id="{id}"/>"#)));
                }
            }
            if !rels.added.is_empty() {
                pkg.changed.insert(
                    rels.target,
                    append(rels.base.as_bytes(), &rels.added)?.into_bytes(),
                );
            }
            pkg.word_part(&format!("{from}s"), checked(&src, remove)?)?;
            pkg.word_part(&format!("{to}s"), append_notes(&dst, &add)?)
        })
    }
}

struct NoteLinks {
    target: String,
    base: String,
    source: HashMap<String, String>,
    added: String,
    mapped: HashMap<String, String>,
}
impl NoteLinks {
    fn new(pkg: &Package<'_>, from: &str, to: &str) -> Result<Self> {
        let target = part_rels(&format!("word/{to}s.xml"));
        let base = pkg.parts.get(&target).map_or_else(
            || format!(r#"<Relationships xmlns="{REL_NS}"/>"#),
            |b| String::from_utf8_lossy(b).into_owned(),
        );
        let mut source = HashMap::new();
        if let Some(data) = pkg.parts.get(&part_rels(&format!("word/{from}s.xml"))) {
            for n in xml(data)?
                .root_element()
                .children()
                .filter(|n| name(*n) == "Relationship")
            {
                let mode = if attribute(n, "TargetMode") == "External" {
                    r#" TargetMode="External""#
                } else {
                    ""
                };
                source.insert(
                    attribute(n, "Id").to_owned(),
                    format!(
                        r#" Type="{}" Target="{}"{mode}/>"#,
                        escaped(attribute(n, "Type")),
                        escaped(attribute(n, "Target"))
                    ),
                );
            }
        }
        Ok(Self {
            target,
            base,
            source,
            added: String::new(),
            mapped: HashMap::new(),
        })
    }
    fn transfer(&mut self, original: &str) -> Result<String> {
        if let Some(id) = self.mapped.get(original) {
            return Ok(id.clone());
        }
        let mut i = self.mapped.len();
        let id = loop {
            let id = format!("rIdNote{i}x");
            if !self.base.contains(&id) && !self.added.contains(&id) {
                break id;
            }
            i += 1;
        };
        write!(
            self.added,
            r#"<{{}}Relationship Id="{id}"{}"#,
            self.source.get(original).ok_or(BAD)?
        )
        .unwrap();
        self.mapped.insert(original.into(), id.clone());
        Ok(id)
    }
}
