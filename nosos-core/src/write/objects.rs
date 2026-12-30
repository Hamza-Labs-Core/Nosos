// SPDX-License-Identifier: MPL-2.0
//! Objects that are not drawn, such as some charts, in a file that is written
//! anew. One goes into a new file of its own format when all of it is in the
//! package, and nothing of it runs or leads outside. Every other one makes the
//! save fail, and never goes unsaid.
use crate::package::{self, Parts};
use crate::parse::{directory, part_rels};
use crate::{Block, Document, Paragraph, Result, Run};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

type Node<'a> = roxmltree::Node<'a, 'a>;
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// The most objects, bytes and steps from the text to a part of an object.
const MOST: usize = 256;
const BYTES: usize = package::PART;
const DEPTH: usize = 4;
/// Where the number of a drawing goes, which has to be its own in each file.
const NUMBER: &str = "nosos-drawing-number";
/// What stands for an object in the text.
const MARK: &str = "\u{fffc}";

/// An undrawn object with everything it needs from its package.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreservedObject {
    /// Its place in the source, which its placeholder has too.
    source: usize,
    /// It is of a Word file, and not of OpenDocument text.
    word: bool,
    /// The text shows a picture in its place, and not a placeholder.
    pictured: bool,
    xml: Arc<str>,
    /// The OpenDocument style of its frame.
    style: Arc<str>,
    links: Vec<Link>,
    /// Two objects with the same part share it.
    parts: Vec<Arc<Part>>,
}
#[derive(Clone, Debug, Default, PartialEq)]
struct Link {
    id: Arc<str>,
    kind: Arc<str>,
    path: Arc<str>,
}
#[derive(Clone, Debug, PartialEq)]
struct Part {
    path: Arc<str>,
    data: Arc<[u8]>,
    mime: Arc<str>,
    links: Vec<Link>,
}

fn tag<'a>(n: Node<'a>) -> &'a str {
    n.tag_name().name()
}
fn attr<'a>(n: Node<'a>, key: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name() == key)
        .map_or("", |a| a.value())
}
/// A part or a link that can run something.
fn active(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        ".bin", ".xlsm", ".xlsb", ".xltm", ".docm", ".dotm", ".pptm", ".exe", ".dll", ".ocx",
        ".js", ".vbs",
    ]
    .iter()
    .any(|end| name.ends_with(end))
        || [
            "vba",
            "activex",
            "macro",
            "oleobject",
            "script",
            "basic/",
            "/control",
        ]
        .iter()
        .any(|word| name.contains(word))
}
/// The part a link leads to, if it is one inside the package.
fn inside(folder: &str, target: &str) -> Option<String> {
    if target.is_empty() || target.len() > 512 || target.contains(['\\', ':', '?', '#', '%']) {
        return None;
    }
    let mut out: Vec<&str> = vec![];
    let full = package::part_path(folder, target);
    for step in full.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            step => out.push(step),
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}
/// The XML of an element that also stands alone, with some ranges of the whole
/// text replaced.
fn alone(n: Node<'_>, mut edits: Vec<(std::ops::Range<usize>, String)>) -> Option<String> {
    let raw = n.document().input_text();
    let whole = n.range();
    let own = &raw[whole.clone()];
    let name = own.find([' ', '\t', '\r', '\n', '/', '>'])?;
    let head = n.first_child().map_or(whole.end, |c| c.range().start);
    let head = &raw[whole.start..head];
    let mut names = String::new();
    for ns in n.namespaces() {
        if ns.uri().starts_with("http://purl.oclc.org/") {
            return None;
        }
        let key = match ns.name() {
            Some("xml") => continue,
            Some(prefix) => format!("xmlns:{prefix}"),
            None => "xmlns".to_owned(),
        };
        if head.contains(&format!("{key}=")) {
            continue;
        }
        let _ = write!(names, " {key}=\"");
        super::escape_xml_attr(ns.uri(), &mut names);
        names.push('"')
    }
    edits.push((whole.start + name..whole.start + name, names));
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(own.len() + 256);
    let mut at = whole.start;
    for (range, text) in edits {
        out.push_str(raw.get(at..range.start)?);
        out.push_str(&text);
        at = range.end
    }
    out.push_str(raw.get(at..whole.end)?);
    roxmltree::Document::parse(&out).ok()?;
    Some(out)
}

/// The types of the parts of a package, by path and by ending.
fn types(parts: &Parts, word: bool) -> (HashMap<String, Arc<str>>, HashMap<String, Arc<str>>) {
    let (list, path, kind) = if word {
        ("[Content_Types].xml", "PartName", "ContentType")
    } else {
        (super::odt::MANIFEST, "full-path", "media-type")
    };
    let (mut paths, mut endings) = (HashMap::new(), HashMap::new());
    let tree = parts.get(list).and_then(|data| package::xml(data).ok());
    for n in tree.iter().flat_map(|tree| tree.descendants()) {
        let mime: Arc<str> = attr(n, kind).into();
        match tag(n) {
            "Override" | "file-entry" => {
                let path = attr(n, path).trim_start_matches('/');
                paths.insert(path.to_owned(), mime);
            }
            "Default" => {
                endings.insert(attr(n, "Extension").to_ascii_lowercase(), mime);
            }
            _ => {}
        }
    }
    (paths, endings)
}

/// The elements that run something, or that hold what does.
fn runs(name: &str) -> bool {
    matches!(
        name,
        "script"
            | "event-listener"
            | "event-listeners"
            | "object-ole"
            | "plugin"
            | "applet"
            | "floating-frame"
    )
}
/// Whether a part outside of an object is a picture or the like, which the
/// object can take with it. XML there is of the file itself.
fn asset(path: &str) -> bool {
    let name = path.to_ascii_lowercase();
    let own = ["meta-inf/", "configurations", "scripts/", "basic/"];
    !(active(path)
        || name == "mimetype"
        || [".xml", ".rdf", ".rels"]
            .iter()
            .any(|end| name.ends_with(end))
        || own.iter().any(|folder| name.starts_with(folder)))
}

struct Collector<'p> {
    parts: &'p Parts,
    paths: HashMap<String, Arc<str>>,
    endings: HashMap<String, Arc<str>>,
    main: &'p str,
    /// The bytes that are left for objects.
    left: usize,
    /// The parts that were taken, by their path, or None for one that cannot
    /// be. Each is paid for once, whatever the number of objects that use it.
    taken: HashMap<String, Option<Arc<Part>>>,
    /// The same for the folders of OpenDocument objects.
    folders: HashMap<String, Option<Vec<Arc<Part>>>>,
}
impl Collector<'_> {
    fn pay(&mut self, bytes: usize) -> Option<()> {
        self.left = self.left.checked_sub(bytes)?;
        Some(())
    }
    fn pay_link(&mut self, id: &str, kind: &str, path: &str) -> Option<()> {
        self.pay(id.len() + kind.len() + path.len() + 64)
    }
    fn mime(&self, path: &str) -> Option<Arc<str>> {
        let ending = path.rsplit_once('.').map_or("", |(_, e)| e);
        self.paths
            .get(path)
            .or_else(|| self.endings.get(&ending.to_ascii_lowercase()))
            .cloned()
    }
    /// The links of a part. None when one is broken or leads outside.
    fn links(&mut self, path: &str) -> Option<Vec<Link>> {
        let parts = self.parts;
        let Some(data) = parts.get(&part_rels(path)) else {
            return Some(vec![]);
        };
        let tree = package::xml(data).ok()?;
        let mut out = vec![];
        for n in tree.root_element().children().filter(|n| n.is_element()) {
            let (id, kind) = (attr(n, "Id"), attr(n, "Type"));
            let external = !matches!(attr(n, "TargetMode"), "" | "Internal");
            if external || active(kind) {
                return None;
            }
            let target = inside(&directory(path), attr(n, "Target"))?;
            self.pay_link(id, kind, &target)?;
            out.push(Link {
                id: id.into(),
                kind: kind.into(),
                path: target.into(),
            })
        }
        Some(out)
    }
    /// A part, which another object may have too.
    fn part(&mut self, path: &str) -> Option<Arc<Part>> {
        if let Some(known) = self.taken.get(path) {
            return known.clone();
        }
        let part = self.read(path).map(Arc::new);
        self.taken.insert(path.to_owned(), part.clone());
        part
    }
    fn read(&mut self, path: &str) -> Option<Part> {
        let data = self.parts.get(path)?.clone();
        let word = self.main != "content.xml";
        // OpenDocument text need not say the type of a part.
        let mime = match self.mime(path) {
            Some(mime) => mime,
            None if word => return None,
            None => Arc::default(),
        };
        if path == self.main || active(path) || active(&mime) {
            return None;
        }
        self.pay(data.len() + path.len() + mime.len())?;
        Some(Part {
            path: path.into(),
            data,
            mime,
            links: if word { self.links(path)? } else { vec![] },
        })
    }
    /// Add a part, unless it is there. Its place in the list is paid for too.
    fn add(&mut self, part: Arc<Part>, out: &mut Vec<Arc<Part>>) -> Option<()> {
        if !out.iter().any(|p| p.path == part.path) {
            self.pay(std::mem::size_of::<Arc<Part>>())?;
            out.push(part)
        }
        Some(())
    }
    /// Take a part and all that it leads to.
    fn close(&mut self, path: &str, depth: usize, out: &mut Vec<Arc<Part>>) -> Option<()> {
        if out.iter().any(|p| *p.path == *path) {
            return Some(());
        }
        if depth > DEPTH {
            return None;
        }
        let part = self.part(path)?;
        self.add(part.clone(), out)?;
        for link in &part.links {
            self.close(&link.path, depth + 1, out)?
        }
        Some(())
    }
    /// A drawing of a Word file that is alone in a run of a paragraph.
    fn word(&mut self, n: Node<'_>, index: usize, links: &[Rel]) -> Option<PreservedObject> {
        let run = n.parent_element().filter(|r| tag(*r) == "r")?;
        run.parent_element().filter(|p| tag(*p) == "p")?;
        // Text of a shape would be read as text of the paragraph.
        let strange = |x: Node<'_>| {
            matches!(
                tag(x),
                "t" | "delText"
                    | "tab"
                    | "br"
                    | "txbxContent"
                    | "object"
                    | "oleObj"
                    | "oleObject"
                    | "OLEObject"
                    | "control"
            )
        };
        if !matches!(tag(n), "drawing" | "AlternateContent") || n.descendants().any(strange) {
            return None;
        }
        let mut edits = vec![];
        let mut out = PreservedObject {
            source: n.range().start,
            word: true,
            ..Default::default()
        };
        for x in n.descendants() {
            for a in x.attributes() {
                if a.namespace() == Some(R) {
                    let old = links.iter().find(|l| l.id == a.value())?;
                    let path = old.path.as_deref()?;
                    let known = out.links.iter().find(|l| *l.path == *path);
                    let id = match known.filter(|l| *l.kind == *old.kind) {
                        Some(link) => link.id.clone(),
                        None => {
                            let id = format!("rIdObj{}x{}", index + 1, out.links.len() + 1);
                            self.close(path, 1, &mut out.parts)?;
                            self.pay_link(&id, &old.kind, path)?;
                            out.links.push(Link {
                                id: id.as_str().into(),
                                kind: old.kind.as_str().into(),
                                path: path.into(),
                            });
                            id.into()
                        }
                    };
                    edits.push((a.range_value(), id.to_string()))
                } else if tag(x) == "docPr" && a.name() == "id" {
                    edits.push((a.range_value(), NUMBER.to_owned()))
                }
            }
        }
        out.xml = alone(n, edits)?.into();
        self.pay(out.xml.len())?;
        Some(out)
    }
    /// A frame of OpenDocument text with an object of its own package.
    fn frame(&mut self, n: Node<'_>, index: usize) -> Option<PreservedObject> {
        let plain = |a: &Node<'_>| tag(*a) == "span";
        let owner = n.ancestors().skip(1).find(|a| !plain(a))?;
        let aside = |a: Node<'_>| {
            matches!(
                tag(a),
                "note" | "annotation" | "text-box" | "tracked-changes" | "header" | "footer"
            )
        };
        let strange = |x: Node<'_>| tag(x) == "text-box" || runs(tag(x));
        if tag(n) != "frame"
            || !matches!(tag(owner), "p" | "h")
            || owner.ancestors().any(aside)
            || n.descendants().any(strange)
        {
            return None;
        }
        let mut out = PreservedObject {
            source: n.range().start,
            ..Default::default()
        };
        let mut objects = 0;
        for x in n.descendants().filter(|x| x.is_element()) {
            let Some(link) = x.attributes().find(|a| a.name() == "href") else {
                if tag(x) == "object" {
                    return None;
                }
                continue;
            };
            let path = inside("", link.value())?;
            let object = tag(x) == "object";
            if object {
                objects += 1;
                let folder = format!("{path}/");
                for part in self.folder(&folder)? {
                    self.add(part, &mut out.parts)?
                }
                // The folder has a type of its own, and no part.
                if let Some(mime) = self.paths.get(&folder).cloned() {
                    self.pay_link("", &mime, &folder)?;
                    out.links.push(Link {
                        path: folder.into(),
                        kind: mime,
                        ..Default::default()
                    })
                }
            } else {
                let part = self.part(&path).filter(|_| asset(&path))?;
                self.add(part, &mut out.parts)?;
                // Two pictures of one object are two pictures in the text.
                if tag(x) == "image" && std::mem::replace(&mut out.pictured, true) {
                    return None;
                }
            }
        }
        if objects != 1 {
            return None;
        }
        let mut edits = vec![];
        for a in n.attributes() {
            let name = format!("NososObject{}", index + 1);
            if a.name() == "text-style-name" {
                edits.push((a.range(), String::new()))
            } else if a.name() == "style-name" {
                let named = |s: &Node<'_>| {
                    tag(*s) == "style"
                        && attr(*s, "name") == a.value()
                        && s.parent_element()
                            .is_some_and(|p| tag(p) == "automatic-styles")
                };
                let style = n.document().descendants().find(named);
                let style = style.and_then(|s| {
                    let mut own = vec![];
                    for b in s.attributes() {
                        match b.name() {
                            "name" => own.push((b.range_value(), name.clone())),
                            "parent-style-name" => own.push((b.range(), String::new())),
                            _ => {}
                        }
                    }
                    alone(s, own)
                });
                if let Some(style) = style {
                    out.style = style.into();
                    edits.push((a.range_value(), name))
                } else {
                    edits.push((a.range(), String::new()))
                }
            }
        }
        out.xml = alone(n, edits)?.into();
        self.pay(out.xml.len() + out.style.len())?;
        Some(out)
    }
    /// All that an OpenDocument object needs: what is in its folder, and the
    /// pictures of the package that it uses.
    fn folder(&mut self, folder: &str) -> Option<Vec<Arc<Part>>> {
        if let Some(known) = self.folders.get(folder) {
            return known.clone();
        }
        let all = self.whole(folder);
        self.folders.insert(folder.to_owned(), all.clone());
        all
    }
    fn whole(&mut self, folder: &str) -> Option<Vec<Arc<Part>>> {
        let parts = self.parts;
        if !parts.contains_key(&format!("{folder}content.xml")) {
            return None;
        }
        let mut out = vec![];
        for (path, data) in parts.iter().filter(|(path, _)| path.starts_with(folder)) {
            let part = self.part(path)?;
            self.add(part, &mut out)?;
            if !path.to_ascii_lowercase().ends_with(".xml") {
                continue;
            }
            let tree = package::xml(data).ok()?;
            for n in tree.descendants().filter(|n| n.is_element()) {
                if runs(tag(n)) {
                    return None;
                }
                for a in n.attributes().filter(|a| a.name() == "href") {
                    // An empty one, or a place in the same part, needs nothing.
                    if a.value().is_empty() || a.value().starts_with('#') {
                        continue;
                    }
                    let target = inside(&directory(path), a.value())?;
                    if target.starts_with(folder) {
                        // An object in the object is a folder in the folder.
                        if !parts.contains_key(&target)
                            && !parts.contains_key(&format!("{target}/content.xml"))
                        {
                            return None;
                        }
                    } else if asset(&target) {
                        let part = self.part(&target)?;
                        self.add(part, &mut out)?
                    } else {
                        return None;
                    }
                }
            }
        }
        Some(out)
    }
}
/// A link of the main part as the file has it. One that leads outside has no
/// path, and does no harm while no object uses it.
struct Rel {
    id: String,
    kind: String,
    path: Option<String>,
}

/// The objects at these places of the main part that a new file can keep.
pub(crate) fn collect(
    tree: &roxmltree::Document<'_>,
    parts: &Parts,
    main: &str,
    places: &[usize],
) -> Vec<Arc<PreservedObject>> {
    let word = main != "content.xml";
    let places: HashSet<usize> = places.iter().copied().collect();
    if places.is_empty() || places.len() > MOST {
        return vec![];
    }
    let (paths, endings) = types(parts, word);
    let mut all = Collector {
        parts,
        paths,
        endings,
        main,
        left: BYTES,
        taken: HashMap::new(),
        folders: HashMap::new(),
    };
    let mut links = vec![];
    let rels = parts
        .get(&part_rels(main))
        .filter(|_| word)
        .and_then(|data| package::xml(data).ok());
    for n in rels.iter().flat_map(|tree| tree.descendants()) {
        let kind = attr(n, "Type");
        let own = matches!(attr(n, "TargetMode"), "" | "Internal") && !active(kind);
        let (id, path) = (attr(n, "Id"), inside(&directory(main), attr(n, "Target")));
        let path = path.filter(|_| own);
        let paid = all.pay_link(id, kind, path.as_deref().unwrap_or(""));
        if paid.is_none() {
            return vec![];
        }
        links.push(Rel {
            id: id.to_owned(),
            kind: kind.to_owned(),
            path,
        })
    }
    let mut out = vec![];
    for n in tree
        .descendants()
        .filter(|n| n.is_element() && places.contains(&n.range().start))
    {
        let object = if word {
            all.word(n, out.len(), &links)
        } else {
            all.frame(n, out.len())
        };
        out.extend(object.map(Arc::new))
    }
    tracing::debug!(
        found = places.len(),
        kept = out.len(),
        bytes = BYTES - all.left,
        "read undrawn objects"
    );
    out
}

/// The place in the source of the object that this run shows a picture of.
fn preview(r: &Run) -> Option<usize> {
    let on = r
        .format
        .commented
        .as_ref()
        .filter(|_| r.picture.is_some())?;
    (on.preview != 0).then_some(on.preview)
}
/// The objects a paragraph still has.
fn of<'d>(doc: &'d Document, p: &'d Paragraph) -> impl Iterator<Item = &'d Arc<PreservedObject>> {
    doc.preserved_objects.iter().filter(move |object| {
        let graphics = p.format.graphics.as_deref().unwrap_or_default();
        graphics
            .iter()
            .any(|g| g.placeholder.is_some() && g.source_id == object.source)
            || p.runs.iter().any(|r| preview(r) == Some(object.source))
    })
}
/// Whether a graphic is the placeholder of an object a new file can have.
pub(super) fn holds(doc: &Document, g: &crate::Graphic) -> bool {
    let mut all = doc.preserved_objects.iter();
    g.placeholder.is_some() && all.any(|o| o.source == g.source_id)
}
/// How many objects a new file gets, or None when it cannot have them all.
pub(super) fn kept(doc: &Document, word: bool) -> Option<usize> {
    let marked = doc.any_paragraph(|p| p.format.undrawn);
    if !doc.undrawn && !marked {
        return Some(0);
    }
    let all = &doc.preserved_objects;
    if doc.unpreserved_undrawn || all.is_empty() || all.iter().any(|o| o.word != word) {
        return None;
    }
    let mut live = BTreeSet::new();
    let (mut orphan, mut unmarked) = (false, false);
    for p in super::marks::paragraphs(doc, true) {
        let mut empty = true;
        for object in of(doc, p) {
            live.insert(object.source);
            empty = false
        }
        if p.format.undrawn && empty {
            orphan = true;
            // A picture of an object that is not here. One of the text's own
            // says nothing of objects.
            let strange = |source: usize| !all.iter().any(|o| o.source == source);
            unmarked |= p.runs.iter().filter_map(preview).any(strange)
        }
    }
    // The writer of OpenDocument text passes over cells that others cover.
    let places = |merged| {
        let all = super::marks::paragraphs(doc, merged);
        all.filter(|p| of(doc, p).next().is_some()).count()
    };
    if !word && places(true) != places(false) {
        return None;
    }
    // One the user deleted is gone. Its paragraph still says there was one, so
    // for one without a picture nothing tells it from one that was lost.
    let lost = |o: &Arc<PreservedObject>| {
        let gone = !live.contains(&o.source);
        gone && if o.pictured { unmarked } else { orphan }
    };
    (!all.iter().any(lost)).then_some(live.len())
}

/// The document with a run where each object goes, for the writers.
pub(super) fn place(doc: &Document) -> Option<Document> {
    if doc.preserved_objects.is_empty() || kept(doc, doc.preserved_objects[0].word) == Some(0) {
        return None;
    }
    let all: HashMap<usize, &Arc<PreservedObject>> = doc
        .preserved_objects
        .iter()
        .map(|o| (o.source, o))
        .collect();
    let mut done = HashSet::new();
    let run = |object: &Arc<PreservedObject>| Run {
        text: MARK.into(),
        format: crate::Format {
            commented: Some(Arc::new(crate::review::Commented {
                object: Some(object.clone()),
                ..Default::default()
            })),
            ..Default::default()
        },
        picture: None,
    };
    let mut settle = |p: &mut Paragraph| {
        for r in &mut p.runs {
            if let Some(object) = preview(r).and_then(|source| all.get(&source)) {
                if done.insert(object.source) {
                    let mut own = r.format.commented.as_deref().cloned().unwrap_or_default();
                    own.object = Some((*object).clone());
                    r.format.commented = Some(Arc::new(own));
                    r.picture = None
                }
            }
        }
        let graphics = p.format.graphics.take();
        let mut left = vec![];
        let mut added = vec![];
        for g in graphics.iter().flat_map(|all| all.iter()) {
            match all.get(&g.source_id).filter(|_| g.placeholder.is_some()) {
                Some(object) if done.insert(object.source) => {
                    added.push((g.text_offset, run(object)))
                }
                // Both halves of a paragraph with a page break have it.
                Some(_) => {}
                None => left.push(g.clone()),
            }
        }
        p.format.graphics = (!left.is_empty()).then(|| left.into());
        p.format.undrawn = false;
        added.sort_by_key(|(at, _)| *at);
        let mut changes = vec![];
        for (i, (at, run)) in added.into_iter().enumerate() {
            changes.push((at + 1, ((i + 1) * MARK.len()) as isize));
            let at = at + i * MARK.len();
            let place = split(&mut p.runs, at);
            p.runs.insert(place, run)
        }
        crate::edit::references::shift_anchors(p, &changes)
    };
    let mut out = doc.clone();
    for block in &mut out.blocks {
        match block {
            Block::Paragraph(p) => settle(p),
            Block::Table(rows) => rows
                .iter_mut()
                .flatten()
                .flat_map(|cell| &mut cell.paragraphs)
                .for_each(&mut settle),
            Block::Break => {}
        }
    }
    Some(out)
}
/// Keep the names of the parts of the placed objects from the pictures that
/// are written, which use the same one when they are the same.
pub(super) fn reserve(doc: &Document, pictures: &mut Parts) {
    for r in super::marks::paragraphs(doc, false).flat_map(|p| &p.runs) {
        for part in object(r).into_iter().flat_map(|o| &o.parts) {
            pictures
                .entry(part.path.to_string())
                .or_insert_with(|| part.data.clone());
        }
    }
}
/// Cut the run at this byte of the text, and give the place between.
pub(super) fn split(runs: &mut Vec<Run>, at: usize) -> usize {
    let mut from = 0;
    let mut place = 0;
    while let Some(run) = runs.get_mut(place).filter(|_| at > from) {
        let end = from + run.text.len();
        place += 1;
        if at < end {
            if !run.text.is_char_boundary(at - from) {
                return place;
            }
            let mut next = run.clone();
            next.text = run.text.split_off(at - from);
            runs.insert(place, next);
            return place;
        }
        from = end
    }
    place
}

/// The object this run stands for.
pub(super) fn object(r: &Run) -> Option<&Arc<PreservedObject>> {
    r.format.commented.as_ref()?.object.as_ref()
}
fn told(objects: usize, parts: usize) {
    tracing::info!(
        event = "document.save.preserve",
        objects,
        parts,
        "kept undrawn objects in a new file"
    )
}

/// What the objects of a new Word file need beside the text.
#[derive(Default)]
pub(super) struct Added {
    pub(super) links: String,
    pub(super) types: String,
    pub(super) parts: Vec<(String, Arc<[u8]>)>,
}
/// The XML of an object of a Word file. Each drawing in it gets a number.
pub(super) fn drawing(object: &PreservedObject, drawings: &mut u32) -> String {
    let mut out = String::with_capacity(object.xml.len());
    for (i, text) in object.xml.split(NUMBER).enumerate() {
        if i > 0 {
            *drawings += 1;
            let _ = write!(out, "{drawings}");
        }
        out.push_str(text)
    }
    out
}
/// The parts of the objects under names the package does not have. Two objects
/// can share a part.
pub(super) fn added(objects: &[Arc<PreservedObject>], taken: &[&str]) -> Added {
    let mut out = Added::default();
    if objects.is_empty() {
        return out;
    }
    let mut used: HashSet<String> = taken.iter().map(|p| p.to_ascii_lowercase()).collect();
    let mut names: BTreeMap<&str, String> = BTreeMap::new();
    let mut parts: Vec<&Part> = vec![];
    for part in objects.iter().flat_map(|o| &o.parts) {
        if names.contains_key(&*part.path) {
            continue;
        }
        let (stem, ending) = part.path.rsplit_once('.').unwrap_or((&*part.path, "xml"));
        let mut name = part.path.to_string();
        let mut n = 1;
        while !used.insert(name.to_ascii_lowercase()) {
            name = format!("{stem}-{n}.{ending}");
            n += 1
        }
        names.insert(&part.path, name);
        parts.push(part)
    }
    let link = |link: &Link, id: &str, out: &mut String| {
        out.push_str(r#"<Relationship Id=""#);
        super::escape_xml_attr(id, out);
        out.push_str(r#"" Type=""#);
        super::escape_xml_attr(&link.kind, out);
        out.push_str(r#"" Target="/"#);
        super::escape_xml_attr(&names[&*link.path], out);
        out.push_str(r#""/>"#)
    };
    for l in objects.iter().flat_map(|o| &o.links) {
        link(l, &l.id, &mut out.links)
    }
    for part in &parts {
        let name = &names[&*part.path];
        out.types.push_str(r#"<Override PartName="/"#);
        super::escape_xml_attr(name, &mut out.types);
        out.types.push_str(r#"" ContentType=""#);
        super::escape_xml_attr(&part.mime, &mut out.types);
        out.types.push_str(r#""/>"#);
        out.parts.push((name.clone(), part.data.clone()));
        if part.links.is_empty() {
            continue;
        }
        let mut rels = format!(r#"<Relationships xmlns="{}">"#, super::REL_NS);
        for l in &part.links {
            link(l, &l.id, &mut rels)
        }
        rels.push_str("</Relationships>");
        out.parts
            .push((part_rels(name), Arc::from(rels.into_bytes())))
    }
    told(objects.len(), parts.len());
    out
}
/// The element of an object of OpenDocument text, and the style it has.
pub(super) fn frame(object: &PreservedObject) -> (&str, &str) {
    (&object.xml, &object.style)
}
/// Take out of the package of a document what only its deleted objects had: their
/// folders, their pictures and what the manifest says of both. A part that
/// `content`, the new text, or another part still links to stays, and so does
/// all that such a part links to.
pub(super) fn prune(
    all: &[Arc<PreservedObject>],
    kept: &[Arc<PreservedObject>],
    parts: &mut Parts,
    pictures: &mut Parts,
    content: &str,
) {
    fn paths(o: &Arc<PreservedObject>) -> impl Iterator<Item = &str> {
        let folders = o.links.iter().map(|l| &*l.path);
        folders.chain(o.parts.iter().map(|p| &*p.path))
    }
    let live: HashSet<&str> = kept.iter().flat_map(paths).collect();
    let gone: HashSet<&str> = all
        .iter()
        .filter(|o| !kept.iter().any(|k| k.source == o.source))
        .flat_map(paths)
        .filter(|path| !live.contains(path))
        .collect();
    if gone.is_empty() {
        return;
    }
    let inner = |path: &str| {
        let mut folders = gone.iter().filter(|f| f.ends_with('/'));
        gone.contains(path) || folders.any(|f| path.starts_with(*f))
    };
    let within = |path: &str, link: &str| {
        let rest = path.strip_prefix(link);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let main = "content.xml";
    // Those of the deleted objects wait until something links to them.
    type Texts<'t> = Vec<(&'t str, &'t [u8])>;
    let (mut waiting, mut queue): (Texts<'_>, Texts<'_>) = parts
        .iter()
        .filter(|(path, _)| path.ends_with(".xml") && *path != main)
        .map(|(path, data)| (path.as_str(), &**data))
        .partition(|(path, _)| inner(path));
    queue.push((main, content.as_bytes()));
    let mut used: HashSet<String> = HashSet::new();
    while let Some((path, data)) = queue.pop() {
        let Ok(tree) = package::xml(data) else {
            continue;
        };
        let links = tree.descendants().flat_map(|n| n.attributes());
        for link in links.filter(|a| a.name() == "href") {
            let target = inside(&directory(path), link.value());
            let Some(target) = target.filter(|t| !used.contains(t)) else {
                continue;
            };
            waiting.retain(|part| {
                let found = within(part.0, &target);
                if found {
                    queue.push(*part)
                }
                !found
            });
            used.insert(target);
        }
    }
    let held = |path: &str| live.contains(path) || used.iter().any(|link| within(path, link));
    let dead = |path: &str| inner(path) && !held(path);
    parts.retain(|path, _| !dead(path));
    pictures.retain(|path, _| !dead(path));
    let Some(manifest) = parts.get(super::odt::MANIFEST).cloned() else {
        return;
    };
    let Ok(tree) = package::xml(&manifest) else {
        return;
    };
    let raw = tree.input_text();
    let mut text = String::with_capacity(raw.len());
    let mut at = 0;
    for n in tree.root_element().children() {
        if tag(n) == "file-entry" && dead(attr(n, "full-path")) {
            text.push_str(&raw[at..n.range().start]);
            at = n.range().end
        }
    }
    text.push_str(&raw[at..]);
    parts.insert(super::odt::MANIFEST.into(), Arc::from(text.into_bytes()));
}
/// Put the parts of the objects into a package, and their types into its
/// manifest.
pub(super) fn insert(objects: &[Arc<PreservedObject>], parts: &mut Parts) -> Result<()> {
    if objects.is_empty() {
        return Ok(());
    }
    let mut entries = String::new();
    let mut listed = HashSet::new();
    let known = types(parts, false).0;
    let mut entry = |path: &str, mime: &str| {
        if known.contains_key(path) || !listed.insert(path.to_owned()) {
            return;
        }
        entries.push_str(r#"<manifest:file-entry manifest:full-path=""#);
        super::escape_xml_attr(path, &mut entries);
        entries.push_str(r#"" manifest:media-type=""#);
        super::escape_xml_attr(mime, &mut entries);
        entries.push_str(r#""/>"#)
    };
    let mut count = 0;
    for object in objects {
        for folder in &object.links {
            entry(&folder.path, &folder.kind)
        }
        for part in &object.parts {
            let old = parts.insert(part.path.to_string(), part.data.clone());
            if old.is_some_and(|old| old != part.data) {
                return Err(super::odt::OBJECTS);
            }
            entry(&part.path, &part.mime);
            count += 1
        }
    }
    let manifest = match parts.get(super::odt::MANIFEST) {
        Some(data) => std::str::from_utf8(data)
            .map_err(|_| "XML encoding")?
            .to_owned(),
        None => format!(
            r#"{}<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3"></manifest:manifest>"#,
            super::odt::XML
        ),
    };
    // One with another prefix gets the usual types from the writer.
    if let Some(end) = manifest.rfind("</manifest:manifest>") {
        let whole = format!("{}{entries}{}", &manifest[..end], &manifest[end..]);
        parts.insert(super::odt::MANIFEST.into(), Arc::from(whole.into_bytes()));
    }
    told(objects.len(), count);
    Ok(())
}
