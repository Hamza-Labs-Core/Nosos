// SPDX-License-Identifier: MPL-2.0
//! Flat OpenDocument text, `.fodt`: the parts of an `.odt` package in one XML
//! file, with its pictures as base64. It is read by laying the parts out as a
//! package again, so that everything the package reader and its patcher know
//! (tracked changes, headers, styles) holds for both, and written by folding
//! the saved package into one file.
use crate::{
    package::{self, Parts},
    write::{escape_xml_attr, odt},
    Document, DocumentFormat, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use roxmltree::Node;
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    ops::Range,
    sync::Arc,
};

const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const XLINK: &str = "http://www.w3.org/1999/xlink";
/// What the pictures of one file may take beside its text.
const PICTURES: usize = 64 * 1024 * 1024;

/// A change to a source text: a range of it and what comes in its place.
type Edit = (Range<usize>, String);
/// A namespace prefix and its URI.
type Name<'a> = (Option<&'a str>, &'a str);

/// Whether a file is an OpenDocument file that is not in a package.
pub(crate) fn matches(bytes: &[u8]) -> bool {
    use quick_xml::events::Event;
    let bytes = without_mark(bytes);
    if !bytes.trim_ascii_start().starts_with(b"<") {
        return false;
    }
    let mut reader = quick_xml::Reader::from_reader(bytes);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                return e.local_name().as_ref() == b"document"
                    && e.attributes()
                        .take(64)
                        .flatten()
                        .any(|a| &*a.value == OFFICE.as_bytes())
            }
            Ok(Event::End(_) | Event::Eof) | Err(_) => return false,
            Ok(_) => (),
        }
    }
}

/// Read a flat file.
pub(crate) fn read(bytes: &[u8]) -> Result<Document> {
    let mut doc = crate::parse(&unfold(bytes)?)?;
    doc.format = DocumentFormat::FlatOpenDocument;
    tracing::info!(
        blocks = doc.blocks.len(),
        "read a flat OpenDocument text file"
    );
    Ok(doc)
}

/// Serialize a document as one flat OpenDocument file.
pub fn write_fodt(doc: &Document) -> Result<Vec<u8>> {
    let package = odt::write_odt(doc)?;
    let out = fold(&package::unpack(&package)?)?.into_bytes();
    if crate::parse(&unfold(&out)?)?.incomplete() {
        return Err("expanded size limit");
    }
    tracing::info!(
        blocks = doc.blocks.len(),
        "wrote a flat OpenDocument text file"
    );
    Ok(out)
}

fn without_mark(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

fn is(n: Node<'_, '_>, name: &str) -> bool {
    n.has_tag_name((OFFICE, name))
}

fn part<'a, 'input>(root: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    root.children().find(|n| is(*n, name))
}

/// The styles of one part that have no name for the user.
fn automatic<'a, 'input>(root: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    part(root, "automatic-styles")
        .into_iter()
        .flat_map(|n| n.children())
        .filter(|n| n.is_element())
        .collect()
}

/// The value of an attribute, whatever its namespace.
fn local<'a>(n: Node<'a, '_>, key: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name() == key)
        .map_or("", |a| a.value())
}

fn attr(value: &str) -> String {
    let mut out = String::new();
    escape_xml_attr(value, &mut out);
    out
}

/// The name of an element as the source spells it.
fn qname<'a>(raw: &'a str, n: Node<'_, '_>) -> &'a str {
    let rest = &raw[n.range().start + 1..];
    let end = rest.find([' ', '\t', '\r', '\n', '/', '>']);
    &rest[..end.unwrap_or(rest.len())]
}

/// Where the start tag of an element ends, and whether it is the whole element.
fn tag_end(raw: &str, n: Node<'_, '_>) -> (usize, bool) {
    let range = n.range();
    let mut quote = None;
    for (at, b) in raw.as_bytes()[range.clone()].iter().enumerate() {
        match (quote, b) {
            (Some(q), b) if q == b => quote = None,
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => {
                let at = range.start + at;
                let closed = raw.as_bytes()[at - 1] == b'/';
                return (at - usize::from(closed), closed);
            }
            _ => (),
        }
    }
    (range.end, false)
}

/// A part of the source with the changes that fall in it.
fn cut(raw: &str, edits: &[Edit], range: Range<usize>) -> String {
    let mut out = String::with_capacity(range.len());
    let mut at = range.start;
    let first = edits.partition_point(|(own, _)| own.start < range.start);
    let inside = edits[first..]
        .iter()
        .take_while(|(own, _)| own.end <= range.end);
    for (own, text) in inside {
        // One that lies in something that was already replaced.
        if own.start < at {
            continue;
        }
        out.push_str(&raw[at..own.start]);
        out.push_str(text);
        at = own.end;
    }
    out.push_str(&raw[at..range.end]);
    out
}

fn sort(edits: &mut [Edit]) {
    edits.sort_by_key(|(range, _)| (range.start, range.end))
}

/// The namespaces an element has, with their prefixes.
fn scope<'a>(n: Node<'a, '_>) -> Vec<Name<'a>> {
    n.namespaces()
        .map(|ns| (ns.name(), ns.uri()))
        .filter(|(name, _)| *name != Some("xml"))
        .collect()
}

fn declare(names: &[Name<'_>]) -> String {
    let mut out = String::new();
    for (name, uri) in names {
        let uri = attr(uri);
        let written = match name {
            Some(name) => write!(out, r#" xmlns:{name}="{uri}""#),
            None => write!(out, r#" xmlns="{uri}""#),
        };
        written.unwrap()
    }
    out
}

/// Take the link attributes off an element.
fn unlink(raw: &str, n: Node<'_, '_>, edits: &mut Vec<Edit>) {
    for a in n.attributes().filter(|a| a.namespace() == Some(XLINK)) {
        let range = a.range();
        let start = raw[..range.start].trim_ascii_end().len();
        edits.push((start..range.end, String::new()))
    }
}

/// The names of styles an element and everything in it uses.
fn references<'a>(n: Node<'a, '_>) -> Vec<&'a str> {
    let mut out = vec![];
    for n in n.descendants() {
        for a in n.attributes() {
            if names_a_style(n, a.name()) {
                out.extend(a.value().split_ascii_whitespace())
            }
        }
    }
    out
}

fn names_a_style(n: Node<'_, '_>, key: &str) -> bool {
    let known = key.ends_with("style-name")
        || matches!(
            key,
            "style-names" | "class-names" | "page-layout-name" | "leader-text-style"
        );
    // A master page names the page after it this way.
    known && !(key == "next-style-name" && n.tag_name().name() == "master-page")
}

/// Lay a flat file out as a package.
fn unfold(bytes: &[u8]) -> Result<Vec<u8>> {
    let bytes = without_mark(bytes);
    let mut budget = PICTURES + package::SHARED;
    if package::bounded_xml(bytes, &mut budget)?.1 {
        return Err("expanded size limit");
    }
    let tree = package::xml(bytes)?;
    let raw = tree.input_text();
    let root = tree.root_element();
    let kind = root.attribute((OFFICE, "mimetype")).unwrap_or(odt::MIME);
    if !is(root, "document") || kind.strip_suffix("-template").unwrap_or(kind) != odt::MIME {
        return Err("wrong root");
    }
    if part(root, "body").is_none() {
        return Err("missing body");
    }

    let mut parts = Parts::new();
    let mut edits: Vec<Edit> = vec![];
    let mut owners = HashSet::new();
    let mut pictures = 0;
    for data in root.descendants().filter(|n| is(*n, "binary-data")) {
        let Some(owner) = data.parent_element() else {
            continue;
        };
        let text = || {
            data.children()
                .filter(|n| n.is_text())
                .filter_map(|n| n.text())
                .flat_map(str::bytes)
                .filter(|b| !b.is_ascii_whitespace())
        };
        let length = text().count();
        if length == 0 || !owners.insert(owner.range().start) {
            continue;
        }
        // The limits of a package, before anything is copied or decoded.
        let size = length.div_ceil(4) * 3;
        pictures += size;
        if size > package::ENTRY {
            return Err("entry limit");
        }
        if pictures > PICTURES {
            return Err("expanded size limit");
        }
        let text: Vec<u8> = text().collect();
        let picture = STANDARD.decode(&text).map_err(|_| "invalid image")?;
        let extension = crate::drawing::kind(&picture).map_or("bin", |k| k.0);
        let name = format!("Pictures/flat{}.{extension}", parts.len() + 1);
        let (prefix, own) = match owner.lookup_prefix(XLINK) {
            Some(prefix) => (prefix, String::new()),
            None => ("xlink", declare(&[(Some("xlink"), XLINK)])),
        };
        unlink(raw, owner, &mut edits);
        let at = owner.range().start + 1 + qname(raw, owner).len();
        edits.push((
            at..at,
            format!(
                r#"{own} {prefix}:href="{name}" {prefix}:type="simple" {prefix}:show="embed" {prefix}:actuate="onLoad""#
            ),
        ));
        edits.push((data.range(), String::new()));
        parts.insert(name, picture.into());
    }
    sort(&mut edits);

    let styles = automatic(root);
    let layout = |n: &Node<'_, '_>| n.tag_name().name() == "page-layout";
    let kept = reached(part(root, "master-styles"), &styles);
    let gather = |keep: &dyn Fn(&Node<'_, '_>) -> bool| -> String {
        styles
            .iter()
            .filter(|n| keep(n))
            .map(|n| cut(raw, &edits, n.range()))
            .collect()
    };
    let copy = |name: &str| -> String {
        part(root, name).map_or_else(String::new, |n| cut(raw, &edits, n.range()))
    };
    let prefix = qname(raw, root).strip_suffix("document").unwrap_or("");
    let names = declare(&scope(root));
    let version = root
        .attributes()
        .find(|a| a.name() == "version")
        .map_or("", |a| &raw[a.range()]);
    let wrap = |name: &str, inner: String| -> Arc<[u8]> {
        format!(
            "{}<{prefix}document-{name}{names} {version}>{inner}</{prefix}document-{name}>",
            odt::XML
        )
        .into_bytes()
        .into()
    };
    let automatic =
        |inner: String| format!("<{prefix}automatic-styles>{inner}</{prefix}automatic-styles>");
    let faces = copy("font-face-decls");
    parts.insert(
        "content.xml".into(),
        wrap(
            "content",
            [
                copy("scripts"),
                faces.clone(),
                automatic(gather(&|n| !layout(n))),
                copy("body"),
            ]
            .concat(),
        ),
    );
    parts.insert(
        "styles.xml".into(),
        wrap(
            "styles",
            [
                faces,
                copy("styles"),
                automatic(gather(&|n| layout(n) || kept.contains(&n.range().start))),
                copy("master-styles"),
            ]
            .concat(),
        ),
    );
    for name in ["meta", "settings"] {
        if part(root, name).is_some() {
            parts.insert(format!("{name}.xml"), wrap(name, copy(name)));
        }
    }
    let manifest = odt::manifest(&parts, odt::MIME)?;
    parts.insert(odt::MANIFEST.into(), manifest.into_bytes().into());
    odt::pack(parts, odt::MIME)
}

/// Where the automatic styles start that the headers and footers use, by
/// themselves or through each other.
fn reached(masters: Option<Node<'_, '_>>, styles: &[Node<'_, '_>]) -> HashSet<usize> {
    let mut named: HashMap<&str, Vec<Node<'_, '_>>> = HashMap::new();
    for n in styles {
        named.entry(local(*n, "name")).or_default().push(*n)
    }
    let mut out = HashSet::new();
    let mut queue: Vec<_> = masters.into_iter().collect();
    while let Some(n) = queue.pop() {
        for name in references(n) {
            for found in named.remove(name).into_iter().flatten() {
                out.insert(found.range().start);
                queue.push(found)
            }
        }
    }
    out
}

/// What the package has for a link, as one file can have it.
enum Linked<'p> {
    Data(&'p [u8]),
    /// The XML of a formula, which stands in the file as it is.
    Formula(String),
}
/// What an element links to in the package. Nothing when it has no link, or
/// one that leads elsewhere.
fn linked<'p>(parts: &'p Parts, n: Node<'_, '_>) -> Result<Option<Linked<'p>>> {
    let link = n.attribute((XLINK, "href")).unwrap_or_default();
    let target = link.trim_start_matches("./").trim_end_matches('/');
    let kind = n.tag_name().name();
    if target.is_empty() || kind == "a" {
        return Ok(None);
    }
    if let Some(data) = parts.get(target) {
        let known = matches!(
            kind,
            "image"
                | "fill-image"
                | "background-image"
                | "list-level-style-image"
                | "object-ole"
                | "font-face-uri"
        );
        return if known {
            Ok(Some(Linked::Data(data)))
        } else {
            Err("an object cannot be saved into this file yet")
        };
    }
    let Some(data) = parts.get(&format!("{target}/content.xml")) else {
        return Ok(None);
    };
    // Another kind of object than a formula is a document of its own.
    let tree = package::xml(data).map_err(|_| "an object cannot be saved into this file yet")?;
    let formula = tree.root_element();
    if kind != "object" || formula.tag_name().name() != "math" {
        return Err("an object cannot be saved into this file yet");
    }
    Ok(Some(Linked::Formula(
        tree.input_text()[formula.range()].to_owned(),
    )))
}
/// Whether one file can have all that the parts of a package link to, with
/// `content` in the place of its text. It asks what [`embed`] does.
pub(crate) fn embeds_cleanly(parts: &Parts, content: Option<&str>) -> bool {
    let part = |name: &str| parts.get(name).map(|data| &**data);
    let text = content.map(str::as_bytes).or_else(|| part("content.xml"));
    let others = ["styles.xml", "meta.xml", "settings.xml"].map(part);
    // A part that cannot be read has an error of its own.
    !text
        .into_iter()
        .chain(others.into_iter().flatten())
        .any(|data| {
            package::xml(data)
                .is_ok_and(|tree| tree.descendants().any(|n| linked(parts, n).is_err()))
        })
}

/// Put what the elements of a part link to in the package into the part.
fn embed(parts: &Parts, root: Node<'_, '_>, edits: &mut Vec<Edit>) -> Result<()> {
    let raw = root.document().input_text();
    for n in root.descendants().filter(|n| n.is_element()) {
        let inner = match linked(parts, n)? {
            Some(Linked::Data(data)) => {
                let (prefix, own) = match n.lookup_prefix(OFFICE) {
                    Some(prefix) => (prefix, String::new()),
                    None => ("office", declare(&[(Some("office"), OFFICE)])),
                };
                let data = STANDARD.encode(data);
                format!("<{prefix}:binary-data{own}>{data}</{prefix}:binary-data>")
            }
            Some(Linked::Formula(xml)) => xml,
            None => continue,
        };
        unlink(raw, n, edits);
        let (end, closed) = tag_end(raw, n);
        edits.push(if closed {
            let name = qname(raw, n);
            (end..end + 2, format!(">{inner}</{name}>"))
        } else {
            (end + 1..end + 1, inner)
        })
    }
    Ok(())
}

/// Declare the namespaces that a part has for itself on an element of it.
fn bring(raw: &str, n: Node<'_, '_>, names: &[Name<'_>], edits: &mut Vec<Edit>) {
    if names.is_empty() {
        return;
    }
    let start = n.range().start;
    let tag = &raw[start..tag_end(raw, n).0];
    let missing: Vec<_> = names
        .iter()
        .copied()
        .filter(|(name, _)| match name {
            Some(name) => !tag.contains(&format!("xmlns:{name}=")),
            None => !tag.contains("xmlns="),
        })
        .collect();
    let at = start + 1 + qname(raw, n).len();
    edits.push((at..at, declare(&missing)))
}

/// What tells an automatic style from the others of its part.
fn identity<'a>(n: Node<'a, '_>) -> (&'a str, &'a str, &'a str) {
    (n.tag_name().name(), local(n, "family"), local(n, "name"))
}

/// New names for the automatic styles of the headers and footers that have
/// the name of another look in the body.
fn apart<'a>(
    body: Node<'a, '_>,
    pages: Node<'a, '_>,
    text: impl Fn(Node<'_, '_>, bool) -> String,
) -> HashMap<&'a str, String> {
    let known: HashMap<_, _> = automatic(body)
        .into_iter()
        .map(|n| (identity(n), text(n, false)))
        .collect();
    let own = automatic(pages);
    let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut clash = HashSet::new();
    let mut queue = vec![];
    for &n in &own {
        let name = local(n, "name");
        for used in references(n) {
            users.entry(used).or_default().push(name)
        }
        let differs = known
            .get(&identity(n))
            .is_some_and(|other| *other != text(n, true));
        if differs && clash.insert(name) {
            queue.push(name)
        }
    }
    // What uses a style that is renamed is no longer the same either.
    while let Some(name) = queue.pop() {
        for user in users.remove(name).into_iter().flatten() {
            if clash.insert(user) {
                queue.push(user)
            }
        }
    }
    let mut taken: HashSet<String> = [body, pages]
        .iter()
        .flat_map(|root| root.children())
        .filter(|n| !is(*n, "body"))
        .flat_map(|n| n.children())
        .map(|n| local(n, "name").to_owned())
        .collect();
    let mut out = HashMap::new();
    for n in own {
        let name = local(n, "name");
        if !clash.contains(name) || out.contains_key(name) {
            continue;
        }
        let mut serial = 1;
        let new = loop {
            let new = format!("{name}h{serial}");
            if taken.insert(new.clone()) {
                break new;
            }
            serial += 1
        };
        out.insert(name, new);
    }
    out
}

/// Give the styles of the headers and footers their new names, where they are
/// defined and where they are used.
fn rename(root: Node<'_, '_>, names: &HashMap<&str, String>, edits: &mut Vec<Edit>) {
    if names.is_empty() {
        return;
    }
    let definitions: HashSet<_> = automatic(root).iter().map(|n| n.range().start).collect();
    let sections = ["automatic-styles", "master-styles"];
    for section in sections.iter().filter_map(|name| part(root, name)) {
        for n in section.descendants().filter(|n| n.is_element()) {
            let defined = definitions.contains(&n.range().start);
            for a in n.attributes() {
                if !(defined && a.name() == "name" || names_a_style(n, a.name())) {
                    continue;
                }
                let used: Vec<_> = a.value().split_ascii_whitespace().collect();
                if used.iter().any(|name| names.contains_key(name)) {
                    let new: Vec<_> = used
                        .iter()
                        .map(|name| names.get(name).map_or(*name, String::as_str))
                        .collect();
                    edits.push((a.range_value(), attr(&new.join(" "))))
                }
            }
        }
    }
}

/// Put the parts of a package into one file.
fn fold(parts: &Parts) -> Result<String> {
    let trees = ["content.xml", "styles.xml", "meta.xml", "settings.xml"]
        .iter()
        .filter_map(|name| parts.get(*name))
        .map(|data| package::xml(data))
        .collect::<Result<Vec<_>>>()?;
    // The first part that uses a prefix has it for the whole file.
    let mut names: Vec<Name<'_>> = vec![(Some("office"), OFFICE)];
    let mut changes = vec![];
    for tree in &trees {
        let (raw, root) = (tree.input_text(), tree.root_element());
        let mut edits = vec![];
        embed(parts, root, &mut edits)?;
        let mut own = vec![];
        for name in scope(root) {
            let known = names.iter().find(|n| n.0 == name.0).copied();
            match known {
                Some(known) if known.1 == name.1 => (),
                None if name.0.is_some() => names.push(name),
                _ => own.push(name),
            }
        }
        for n in root.children().filter(|n| n.is_element()) {
            if is(n, "automatic-styles") || is(n, "font-face-decls") {
                for n in n.children().filter(|n| n.is_element()) {
                    bring(raw, n, &own, &mut edits)
                }
            } else {
                bring(raw, n, &own, &mut edits)
            }
        }
        sort(&mut edits);
        changes.push(edits)
    }

    // One name can stand for two looks in two parts of a package.
    let body = trees.first().ok_or("missing document")?.root_element();
    let pages = trees
        .iter()
        .position(|tree| is(tree.root_element(), "document-styles"));
    let mut renamed = HashMap::new();
    if let Some(at) = pages {
        let root = trees[at].root_element();
        renamed = apart(body, root, |n, page| {
            let at = if page { at } else { 0 };
            cut(trees[at].input_text(), &changes[at], n.range())
        });
        rename(root, &renamed, &mut changes[at]);
        sort(&mut changes[at])
    }

    let copy = |name: &str| -> String {
        trees
            .iter()
            .zip(&changes)
            .find_map(|(tree, edits)| {
                let n = part(tree.root_element(), name)?;
                Some(cut(tree.input_text(), edits, n.range()))
            })
            .unwrap_or_default()
    };
    // The entries of a section that both parts have, each of them once. Page
    // layouts come last, so that saving the file again changes nothing.
    let merge = |name: &str| -> String {
        let mut known = HashSet::new();
        let mut out = [String::new(), String::new()];
        for (at, (tree, edits)) in trees.iter().zip(&changes).enumerate() {
            let entries = part(tree.root_element(), name)
                .into_iter()
                .flat_map(|n| n.children())
                .filter(|n| n.is_element());
            for n in entries {
                let (tag, family, name) = identity(n);
                let new = renamed.get(name).filter(|_| pages == Some(at));
                if known.insert((tag, family, new.map_or(name, String::as_str))) {
                    out[usize::from(tag == "page-layout")].push_str(&cut(
                        tree.input_text(),
                        edits,
                        n.range(),
                    ))
                }
            }
        }
        out.concat()
    };
    let version = body.attribute((OFFICE, "version")).unwrap_or("1.3");
    let mut out = format!(
        r#"{}<office:document{} office:version="{}" office:mimetype="{}">"#,
        odt::XML,
        declare(&names),
        attr(version),
        odt::MIME
    );
    for section in [
        copy("meta"),
        copy("settings"),
        copy("scripts"),
        format!(
            "<office:font-face-decls>{}</office:font-face-decls>",
            merge("font-face-decls")
        ),
        copy("styles"),
        format!(
            "<office:automatic-styles>{}</office:automatic-styles>",
            merge("automatic-styles")
        ),
        copy("master-styles"),
        copy("body"),
    ] {
        out.push('\n');
        out.push_str(&section)
    }
    out.push_str("\n</office:document>\n");
    Ok(out)
}
