// SPDX-License-Identifier: MPL-2.0
//! The styles of one Word file and those of another, such as its template:
//! comparing them, copying them over with what they build on, renaming and
//! deleting them. Everything works on packages, so that what is not known here
//! of a style goes with it.
use super::*;
use crate::edit::EditSession;

const BAD: &str = "invalid style settings";
const TAKEN: &str = "style name already exists";
/// A list that another style defines, or one with pictures for bullets. More
/// than the list would have to come along for it to look the same.
const LINKED: &str = "the list of this style cannot be copied";
type Edits = Vec<(Range<usize>, String)>;
type Changes = BTreeMap<String, Vec<u8>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStyleKind {
    Paragraph,
    Character,
    Table,
    List,
}

/// A style as a file has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStyle {
    pub id: String,
    pub name: String,
    pub kind: FileStyleKind,
    /// Somebody made it, and it can be renamed and deleted.
    pub custom: bool,
    /// What it does to text.
    look: String,
}
impl FileStyle {
    /// The two files mean the same style.
    pub fn is_called_as(&self, other: &Self) -> bool {
        self.kind == other.kind && self.name.eq_ignore_ascii_case(&other.name)
    }
    /// The two do the same to text by themselves.
    pub fn looks_like(&self, other: &Self) -> bool {
        self.look == other.look
    }
}

fn styles<'a>(root: Node<'a>) -> impl Iterator<Item = Node<'a>> {
    root.children().filter(move |n| {
        name(*n) == "style" && n.tag_name().namespace() == root.tag_name().namespace()
    })
}
fn part<'a>(style: Node<'a>, key: &str) -> Option<Node<'a>> {
    style
        .children()
        .find(|c| name(*c) == key && c.tag_name().namespace() == style.tag_name().namespace())
}
fn value<'a>(style: Node<'a>, key: &str) -> &'a str {
    part(style, key).map_or("", |n| attribute(n, "val"))
}
fn kind(style: Node<'_>) -> Option<FileStyleKind> {
    Some(match attribute(style, "type") {
        "" | "paragraph" => FileStyleKind::Paragraph,
        "character" => FileStyleKind::Character,
        "table" => FileStyleKind::Table,
        "numbering" => FileStyleKind::List,
        _ => return None,
    })
}
fn is_custom(style: Node<'_>) -> bool {
    matches!(attribute(style, "customStyle"), "1" | "true" | "on")
}
fn is_default(style: Node<'_>) -> bool {
    matches!(attribute(style, "default"), "1" | "true" | "on")
}
/// What it is called, or its id when it has no name.
fn called<'a>(style: Node<'a>) -> &'a str {
    match value(style, "name") {
        "" => attribute(style, "styleId"),
        name => name,
    }
}
fn slice<'a>(n: Node<'a>) -> &'a str {
    &n.document().input_text()[n.range()]
}
fn describe(style: Node<'_>) -> Option<FileStyle> {
    let id = attribute(style, "styleId");
    if id.is_empty() {
        return None;
    }
    let mut look = String::new();
    for n in style.children().filter(|c| c.is_element()) {
        if matches!(
            name(n),
            "pPr" | "rPr" | "tblPr" | "trPr" | "tcPr" | "tblStylePr"
        ) {
            look.push_str(slice(n));
        }
    }
    Some(FileStyle {
        id: id.into(),
        name: called(style).into(),
        kind: kind(style)?,
        custom: is_custom(style),
        look,
    })
}

/// A Word file taken apart.
struct Files {
    parts: Parts,
    main: String,
}
impl Files {
    fn open(bytes: &[u8]) -> Result<Self> {
        let parts = unpack(bytes)?;
        let main = main_part(&parts)?.ok_or(BAD)?;
        if !parts.contains_key(&main) || !main.ends_with(".xml") {
            return Err(BAD);
        }
        Ok(Self { parts, main })
    }
    /// The part that the text has for something, such as its styles.
    fn related(&self, kind: &str) -> Option<String> {
        let rels = xml(self.parts.get(&part_rels(&self.main))?).ok()?;
        let suffix = format!("/{kind}");
        let found = rels.root_element().children().find(|n| {
            attribute(*n, "Type").ends_with(&suffix) && attribute(*n, "TargetMode") != "External"
        })?;
        let target = attribute(found, "Target");
        let path = target.strip_prefix('/').map_or_else(
            || format!("{}{target}", directory(&self.main)),
            str::to_owned,
        );
        (!path.contains("..") && self.parts.contains_key(&path)).then_some(path)
    }
    fn text(&self, kind: &str) -> Result<Option<String>> {
        let path = self.related(kind);
        path.and_then(|p| self.parts.get(&p))
            .map(|data| with_prefix(data))
            .transpose()
    }
    /// Give the part for something this text, also when there was none.
    fn put(&self, changed: &mut Changes, kind: &str, text: String) -> Result<String> {
        if text.len() > MAX_XML_ENTRY_BYTES {
            return Err("entry limit");
        }
        if let Some(path) = self.related(kind) {
            changed.insert(path.clone(), text.into_bytes());
            return Ok(path);
        }
        let path = format!("{}{kind}.xml", directory(&self.main));
        if self.parts.contains_key(&path) {
            return Err(BAD);
        }
        let rels = part_rels(&self.main);
        let kind_of = if self.strict()? { STRICT } else { TRANSITIONAL };
        self.extend(
            changed,
            &rels,
            &format!(r#"<{{}}Relationship Id="rIdNosos_{kind}" Type="{kind_of}/{kind}" Target="{kind}.xml"/>"#),
        )?;
        self.extend(
            changed,
            TYPES,
            &format!(r#"<{{}}Override PartName="/{path}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#),
        )?;
        changed.insert(path.clone(), text.into_bytes());
        Ok(path)
    }
    fn extend(&self, changed: &mut Changes, path: &str, elements: &str) -> Result<()> {
        let empty = format!(r#"<Relationships xmlns="{REL_NS}"/>"#);
        let now = changed
            .get(path)
            .map(Vec::as_slice)
            .or_else(|| self.parts.get(path).map(AsRef::as_ref))
            .unwrap_or(empty.as_bytes());
        let next = append(now, elements)?;
        changed.insert(path.to_owned(), next.into_bytes());
        Ok(())
    }
    fn namespace(&self) -> Result<String> {
        let tree = xml(self.parts.get(&self.main).ok_or(BAD)?)?;
        let own = tree.root_element().tag_name().namespace();
        own.map(str::to_owned).ok_or("invalid style settings")
    }
    fn strict(&self) -> Result<bool> {
        Ok(self.namespace()?.starts_with("http://purl."))
    }
    /// The whole file with these parts in it.
    fn write(&self, source: &[u8], mut changed: Changes) -> Result<Vec<u8>> {
        let unsigned = has_signature(source);
        if unsigned {
            unsign(&self.parts, &mut changed)?;
        }
        repack(source, changed, unsigned)
    }
}

/// The styles of a Word file or template, in the order it has them.
pub fn file_styles(bytes: &[u8]) -> Result<Vec<FileStyle>> {
    let Some(text) = Files::open(bytes)?.text("styles")? else {
        return Ok(vec![]);
    };
    let tree = xml(text.as_bytes())?;
    let all: Vec<_> = styles(tree.root_element()).filter_map(describe).collect();
    tracing::debug!(count = all.len(), "read the styles of a file");
    Ok(all)
}

/// The lists that copied styles number their paragraphs with.
#[derive(Default)]
struct Lists {
    abstracts: String,
    numbers: String,
    /// The number of a list there, and what it is here.
    known: HashMap<String, Option<String>>,
}
impl Lists {
    /// Take a list over. Nothing for one that the other file does not have.
    fn take(
        &mut self,
        id: &str,
        from: Option<Node<'_>>,
        into: Option<Node<'_>>,
        names: &HashMap<String, String>,
    ) -> Result<Option<String>> {
        if let Some(known) = self.known.get(id) {
            return Ok(known.clone());
        }
        let next = match from {
            Some(from) => self.taken(id, from, into, names)?,
            None => None,
        };
        self.known.insert(id.to_owned(), next.clone());
        Ok(next)
    }
    fn taken(
        &mut self,
        id: &str,
        from: Node<'_>,
        into: Option<Node<'_>>,
        names: &HashMap<String, String>,
    ) -> Result<Option<String>> {
        let find_in = |tag: &str, key: &str, id: &str| {
            let mut all = from.children().filter(|n| name(*n) == tag);
            all.find(|n| attribute(*n, key) == id)
        };
        let Some(number) = find_in("num", "numId", id) else {
            return Ok(None);
        };
        let Some(linked) = find(number, "abstractNumId") else {
            return Ok(None);
        };
        let id = attribute(linked, "val");
        let Some(list) = find_in("abstractNum", "abstractNumId", id) else {
            return Ok(None);
        };
        let beyond =
            |n: Node<'_>| matches!(name(n), "numStyleLink" | "styleLink" | "lvlPicBulletId");
        if list.descendants().chain(number.descendants()).any(beyond) {
            return Err("the list of this style cannot be copied");
        }
        let free = |tag: &str, key: &str| -> u64 {
            let ids = into.into_iter().flat_map(|root| root.children());
            let ids = ids.filter(|n| name(*n) == tag);
            ids.filter_map(|n| attribute(n, key).parse::<u64>().ok())
                .max()
                .map_or(1, |id| id + 1)
                + self.known.len() as u64
        };
        let abstract_id = free("abstractNum", "abstractNumId").to_string();
        let number_id = free("num", "numId").to_string();
        let mut edits = vec![];
        for n in list.descendants() {
            match name(n) {
                // Two lists with the same mark are one to Word.
                "nsid" => edits.push((n.range(), String::new())),
                "pStyle" => match names.get(attribute(n, "val")) {
                    Some(own) => edits.extend(changed_value(n, "val", own)),
                    None => edits.push((n.range(), String::new())),
                },
                _ => {}
            }
        }
        edits.extend(changed_value(list, "abstractNumId", &abstract_id));
        let own = whole(list, edits, into).ok_or(LINKED)?;
        let mut edits = vec![];
        edits.extend(changed_value(number, "numId", &number_id));
        edits.extend(changed_value(linked, "val", &abstract_id));
        for n in number.descendants() {
            if name(n) == "pStyle" {
                edits.push((n.range(), String::new()));
            }
        }
        let number = whole(number, edits, into).ok_or(LINKED)?;
        self.numbers.push_str(&number);
        self.abstracts.push_str(&own);
        Ok(Some(number_id))
    }
}
fn changed_value(n: Node<'_>, key: &str, text: &str) -> Option<(Range<usize>, String)> {
    let mut safe = String::new();
    escape_xml_attr(text, &mut safe);
    let own = n.attributes().find(|a| a.name() == key)?;
    Some((own.range_value(), safe))
}
/// An element with these edits, given in places of its file, and with the
/// namespaces that the file it goes to does not have.
fn whole(n: Node<'_>, mut edits: Edits, into: Option<Node<'_>>) -> Option<String> {
    let start = n.range().start;
    let raw = slice(n);
    // One without a prefix would be read as something else there.
    let tag = raw.find(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))?;
    if !raw[..tag].contains(':') {
        return None;
    }
    let mut declared = String::new();
    for ns in n.namespaces() {
        let Some(prefix) = ns.name().filter(|p| !matches!(*p, "w" | "xml")) else {
            continue;
        };
        let known = into.and_then(|root| root.lookup_namespace_uri(Some(prefix)));
        if raw.contains(&format!("{prefix}:")) && known != Some(ns.uri()) {
            let _ = write!(declared, r#" xmlns:{prefix}=""#);
            escape_xml_attr(ns.uri(), &mut declared);
            declared.push('"');
        }
    }
    for (range, _) in &mut edits {
        *range = range.start - start..range.end - start;
    }
    if !declared.is_empty() {
        edits.push((tag..tag, declared));
    }
    edits.sort_by_key(|e| (e.0.start, e.0.end));
    // What goes takes what was to change in it along.
    let mut kept: Edits = vec![];
    for edit in edits {
        if kept.last().is_none_or(|last| last.0.end <= edit.0.start) {
            kept.push(edit);
        }
    }
    Some(splice(raw, kept))
}

/// Styles of one file put in another, with those that they are based on, go on
/// to or are linked with. One of the same name there is replaced when that is
/// wanted, and otherwise refused; the ones they only need stay as they are
/// there. A list that another style defines, or one with pictures for bullets,
/// is refused. Gives the file and how many styles were written.
pub fn copy_styles(
    into: &[u8],
    from: &[u8],
    ids: &[String],
    replace: bool,
) -> Result<(Vec<u8>, usize)> {
    let (target, source) = (Files::open(into)?, Files::open(from)?);
    let text = source.text("styles")?.ok_or("invalid style settings")?;
    let tree = xml(text.as_bytes())?;
    let theirs: HashMap<&str, Node<'_>> = styles(tree.root_element())
        .map(|n| (attribute(n, "styleId"), n))
        .collect();
    let old = match target.text("styles")? {
        Some(text) => text,
        None => format!(r#"<w:styles xmlns:w="{}"/>"#, target.namespace()?),
    };
    let old_tree = xml(old.as_bytes())?;
    let root = old_tree.root_element();
    let ours: Vec<Node<'_>> = styles(root).collect();

    // Those that are asked for, and all that they need.
    let mut all: Vec<Node<'_>> = vec![];
    let mut seen = HashSet::new();
    let mut open: Vec<&str> = ids.iter().rev().map(String::as_str).collect();
    let wanted: HashSet<&str> = open.iter().copied().collect();
    while let Some(id) = open.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(style) = theirs.get(id).copied().filter(|n| kind(*n).is_some()) else {
            if wanted.contains(id) {
                return Err(BAD);
            }
            continue;
        };
        all.push(style);
        open.extend(
            ["link", "next", "basedOn"]
                .map(|key| value(style, key))
                .iter()
                .filter(|id| !id.is_empty()),
        );
    }
    if all.is_empty() {
        return Err(BAD);
    }

    // What each is called here: a file in another language has other ids.
    let mut names: HashMap<String, String> = HashMap::new();
    let mut taken: HashSet<String> = ours
        .iter()
        .map(|n| attribute(*n, "styleId").to_lowercase())
        .collect();
    let same = |style: Node<'_>| {
        ours.iter()
            .copied()
            .find(|n| kind(*n) == kind(style) && called(*n).eq_ignore_ascii_case(called(style)))
    };
    let mut written = vec![];
    for style in all {
        let id = attribute(style, "styleId");
        let there = same(style);
        let own = match there {
            Some(there) => attribute(there, "styleId").to_owned(),
            None => std::iter::once(id.to_owned())
                .chain((1..).map(|i| format!("{id}{i}")))
                .find(|id| !taken.contains(&id.to_lowercase()))
                .ok_or(BAD)?,
        };
        taken.insert(own.to_lowercase());
        names.insert(id.to_owned(), own);
        match (there, wanted.contains(id)) {
            (Some(_), true) if !replace => return Err(TAKEN),
            (Some(_), false) => {}
            _ => written.push((style, there)),
        }
    }

    let their_lists = source.text("numbering")?;
    let their_lists = their_lists
        .as_deref()
        .map(|t| xml(t.as_bytes()))
        .transpose()?;
    let own_lists = target.text("numbering")?;
    let own_tree = own_lists
        .as_deref()
        .map(|t| xml(t.as_bytes()))
        .transpose()?;
    let mut lists = Lists::default();
    let mut edits = vec![];
    let mut added = String::new();
    let count = written.len();
    for (style, there) in written {
        let mut own = vec![];
        own.extend(changed_value(
            style,
            "styleId",
            &names[attribute(style, "styleId")],
        ));
        // Which style is the usual one stays as it is.
        if let Some(a) = style.attributes().find(|a| a.name() == "default") {
            own.push((a.range(), String::new()));
        }
        if there.is_some_and(is_default) {
            let raw = slice(style);
            let head = raw[..element_head(raw)].trim_end_matches(['>', '/']);
            let at = style.range().start + head.len();
            own.push((at..at, r#" w:default="1""#.into()));
        }
        for key in ["basedOn", "next", "link"] {
            if let Some(n) = part(style, key) {
                match names.get(attribute(n, "val")) {
                    Some(id) => own.extend(changed_value(n, "val", id)),
                    None => own.push((n.range(), String::new())),
                }
            }
        }
        for properties in style.descendants().filter(|n| name(*n) == "numPr") {
            let Some(number) = find(properties, "numId") else {
                continue;
            };
            let id = attribute(number, "val");
            if id == "0" {
                continue;
            }
            let from = their_lists.as_ref().map(|t| t.root_element());
            let into = own_tree.as_ref().map(|t| t.root_element());
            match lists.take(id, from, into, &names)? {
                Some(id) => own.extend(changed_value(number, "val", &id)),
                None => own.push((properties.range(), String::new())),
            }
        }
        let element = whole(style, own, Some(root)).ok_or(BAD)?;
        match there {
            Some(there) => edits.push((there.range(), element)),
            None => added.push_str(&element),
        }
    }
    let mut next = splice(&old, edits);
    if !added.is_empty() {
        next = append(next.as_bytes(), &added.replace("{}", "{&#125;"))?;
    }
    sound(&next)?;
    let mut changed = Changes::new();
    if !lists.numbers.is_empty() {
        let empty = format!(r#"<w:numbering xmlns:w="{}"/>"#, target.namespace()?);
        let now = own_lists.as_deref().unwrap_or(&empty);
        let safe = |text: &str| text.replace("{}", "{&#125;");
        let next = insert_numbering(
            now.as_bytes(),
            &safe(&lists.abstracts),
            &safe(&lists.numbers),
        )?;
        target.put(&mut changed, "numbering", next)?;
    }
    target.put(&mut changed, "styles", next)?;
    tracing::info!(
        asked = wanted.len(),
        written = count,
        lists = lists.known.len(),
        replace,
        "copied styles between files"
    );
    Ok((target.write(into, changed)?, count))
}
/// No style is based on itself, however far around.
fn sound(text: &str) -> Result<()> {
    let tree = xml(text.as_bytes())?;
    let bases: HashMap<&str, &str> = styles(tree.root_element())
        .map(|n| (attribute(n, "styleId"), value(n, "basedOn")))
        .collect();
    for id in bases.keys() {
        let (mut at, mut steps) = (*id, 0);
        while let Some(base) = bases.get(at).filter(|base| !base.is_empty()) {
            (at, steps) = (*base, steps + 1);
            if steps > bases.len() {
                return Err("style inheritance cycle");
            }
        }
    }
    Ok(())
}

/// The style with this id, when it is one that somebody made.
fn made<'a>(root: Node<'a>, id: &str) -> Result<Node<'a>> {
    let style = styles(root)
        .find(|n| attribute(*n, "styleId") == id)
        .ok_or(BAD)?;
    if !is_custom(style) || is_default(style) {
        return Err("built-in styles cannot be renamed or deleted");
    }
    Ok(style)
}

/// The file with another name for one of its styles.
pub fn rename_style(bytes: &[u8], id: &str, to: &str) -> Result<Vec<u8>> {
    let to = to.trim();
    if to.is_empty() || to.chars().count() > 255 || to.chars().any(char::is_control) {
        return Err(BAD);
    }
    let files = Files::open(bytes)?;
    let text = files.text("styles")?.ok_or(BAD)?;
    let tree = xml(text.as_bytes())?;
    let root = tree.root_element();
    let style = made(root, id)?;
    if styles(root).any(|n| n != style && called(n).eq_ignore_ascii_case(to)) {
        return Err(TAKEN);
    }
    let edit = match part(style, "name") {
        Some(n) => changed_value(n, "val", to).ok_or(BAD)?,
        None => {
            let mut safe = String::new();
            escape_xml_attr(to, &mut safe);
            let own = format!(r#"<w:name w:val="{safe}"/>"#);
            let raw = slice(style);
            if raw.ends_with("/>") {
                // It has nothing in it yet, so it gets an end of its own.
                let all = format!("{}{own}{}", start_tag(raw), end_tag(raw));
                (style.range(), all)
            } else {
                let at = style.range().start + element_head(raw);
                (at..at, own)
            }
        }
    };
    let mut changed = Changes::new();
    files.put(&mut changed, "styles", splice(&text, vec![edit]))?;
    tracing::info!("renamed a style of a file");
    files.write(bytes, changed)
}

/// The file without one of its styles. Text that has it goes back to the
/// usual look, and styles based on it are based on what it was based on.
pub fn delete_style(bytes: &[u8], id: &str) -> Result<Vec<u8>> {
    let files = Files::open(bytes)?;
    let text = files.text("styles")?.ok_or(BAD)?;
    let tree = xml(text.as_bytes())?;
    let root = tree.root_element();
    let style = made(root, id)?;
    let base = value(style, "basedOn");
    let mut edits = vec![(style.range(), String::new())];
    for other in styles(root).filter(|n| *n != style) {
        for key in ["basedOn", "next", "link"] {
            let Some(n) = part(other, key).filter(|n| attribute(*n, "val") == id) else {
                continue;
            };
            if key == "basedOn" && !base.is_empty() {
                edits.extend(changed_value(n, "val", base));
            } else {
                edits.push((n.range(), String::new()));
            }
        }
    }
    let mut changed = Changes::new();
    let own = files.put(&mut changed, "styles", splice(&text, edits))?;
    let folder = directory(&files.main);
    let mut uses = 0usize;
    for (path, data) in &files.parts {
        // Building blocks have styles of their own.
        let inside = path.strip_prefix(&folder).is_some_and(|p| !p.contains('/'));
        if !inside || *path == own || !path.ends_with(".xml") {
            continue;
        }
        let Ok(tree) = xml(data) else { continue };
        let words = tree.root_element().tag_name().namespace();
        let gone: Edits = tree
            .descendants()
            .filter(|n| {
                matches!(
                    name(*n),
                    "pStyle" | "rStyle" | "tblStyle" | "clickAndTypeStyle"
                ) && n.tag_name().namespace() == words
                    && attribute(*n, "val") == id
            })
            .map(|n| (n.range(), String::new()))
            .collect();
        if !gone.is_empty() {
            uses += gone.len();
            changed.insert(path.clone(), splice(tree.input_text(), gone).into_bytes());
        }
    }
    tracing::info!(uses, "deleted a style of a file");
    files.write(bytes, changed)
}

/// The address that Word has for a file on this computer, and the other way.
fn address(path: &str) -> String {
    let mut out = String::from("file:///");
    for c in path.trim_start_matches('/').chars() {
        match c {
            ' ' => out.push_str("%20"),
            '%' => out.push_str("%25"),
            '#' => out.push_str("%23"),
            _ => out.push(c),
        }
    }
    out
}
fn path_of(address: &str) -> String {
    let Some(rest) = address.strip_prefix("file:///") else {
        return address.to_owned();
    };
    let plain = rest
        .replace("%20", " ")
        .replace("%23", "#")
        .replace("%25", "%");
    // A drive has a letter, and the rest of the systems have a root.
    if plain.as_bytes().get(1) == Some(&b':') || plain.starts_with('\\') {
        plain
    } else {
        format!("/{plain}")
    }
}

impl EditSession {
    fn organize(&mut self, edit: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> Result<()> {
        self.ensure_editable()?;
        let doc = self.document();
        if doc.odt_origin.is_some() || doc.restriction().is_some() {
            return Err("styles require DOCX");
        }
        let next = Self::open(&edit(&crate::write::write_docx(doc)?)?)?;
        if next.block_count() != self.block_count() {
            return Err("style would change document text");
        }
        self.commit_package(next)
    }

    /// The styles that the document is saved with.
    pub fn organized_styles(&self) -> Result<Vec<FileStyle>> {
        file_styles(&crate::write::write_docx(self.document())?)
    }

    /// Put styles of another file in the document. Gives how many came.
    pub fn take_styles(&mut self, from: &[u8], ids: &[String], replace: bool) -> Result<usize> {
        let mut count = 0;
        self.organize(|bytes| {
            let (next, written) = copy_styles(bytes, from, ids, replace)?;
            count = written;
            Ok(next)
        })?;
        Ok(count)
    }

    /// Another file with styles of the document in it.
    pub fn give_styles(&self, to: &[u8], ids: &[String], replace: bool) -> Result<Vec<u8>> {
        let own = crate::write::write_docx(self.document())?;
        Ok(copy_styles(to, &own, ids, replace)?.0)
    }

    pub fn rename_file_style(&mut self, id: &str, to: &str) -> Result<()> {
        self.organize(|bytes| rename_style(bytes, id, to))
    }

    pub fn delete_file_style(&mut self, id: &str) -> Result<()> {
        self.organize(|bytes| delete_style(bytes, id))
    }

    /// Where the template of the document is, as its file says.
    pub fn attached_template(&self) -> Option<String> {
        let origin = self.document().origin.as_ref()?;
        let files = Files::open(origin.bytes()).ok()?;
        let path = files.related("settings")?;
        let tree = xml(files.parts.get(&path)?).ok()?;
        let id = attribute(find(tree.root_element(), "attachedTemplate")?, "id");
        let rels = xml(files.parts.get(&part_rels(&path))?).ok()?;
        let mut all = rels.root_element().children();
        let own = all.find(|n| attribute(*n, "Id") == id)?;
        Some(path_of(attribute(own, "Target")))
    }

    /// Note this file as the template of the document, or none.
    pub fn attach_template(&mut self, path: Option<&str>) -> Result<()> {
        if path.is_some_and(|p| p.is_empty() || p.len() > 2048 || p.chars().any(char::is_control)) {
            return Err(BAD);
        }
        self.organize(|bytes| attached(bytes, path))?;
        tracing::info!(
            attached = path.is_some(),
            "changed the template of the document"
        );
        Ok(())
    }
}
fn attached(bytes: &[u8], path: Option<&str>) -> Result<Vec<u8>> {
    let files = Files::open(bytes)?;
    let text = match files.text("settings")? {
        Some(text) => text,
        None => format!(r#"<w:settings xmlns:w="{}"/>"#, files.namespace()?),
    };
    let tree = xml(text.as_bytes())?;
    let root = tree.root_element();
    let old = find(root, "attachedTemplate");
    let mut edits: Edits = old.iter().map(|n| (n.range(), String::new())).collect();
    let kind_of = if files.strict()? {
        STRICT
    } else {
        TRANSITIONAL
    };
    let id = "rIdNososTemplate";
    let element = format!(r#"<w:attachedTemplate xmlns:r="{kind_of}" r:id="{id}"/>"#);
    let raw = &text[root.range()];
    let mut next = None;
    if path.is_some() {
        let before = pages::BEFORE_EVEN
            .iter()
            .take_while(|k| **k != "attachedTemplate");
        let before: Vec<&&str> = before.collect();
        let last = root
            .children()
            .rfind(|c| before.iter().any(|k| **k == name(*c)));
        let head = root.range().start + element_head(raw);
        if raw.trim_end().ends_with("/>") {
            next = Some(append(text.as_bytes(), &element)?);
        } else {
            let at = last.map_or(head, |n| n.range().end);
            edits.insert(0, (at..at, element));
        }
    }
    let next = next.unwrap_or_else(|| splice(&text, edits));
    let mut changed = Changes::new();
    let own = files.put(&mut changed, "settings", next)?;
    let rels = part_rels(&own);
    // The address of the one before goes with it.
    if let (Some(old), Some(data)) = (old, files.parts.get(&rels)) {
        let tree = xml(data)?;
        let gone: Edits = tree
            .root_element()
            .children()
            .filter(|n| attribute(*n, "Id") == attribute(old, "id"))
            .map(|n| (n.range(), String::new()))
            .collect();
        let next = splice(tree.input_text(), gone);
        changed.insert(rels.clone(), next.into_bytes());
    }
    if let Some(path) = path {
        let mut target = String::new();
        escape_xml_attr(&address(path), &mut target);
        let target = target.replace("{}", "{&#125;");
        files.extend(
            &mut changed,
            &rels,
            &format!(
                r#"<{{}}Relationship Id="{id}" Type="{kind_of}/attachedTemplate" Target="{target}" TargetMode="External"/>"#
            ),
        )?;
    }
    files.write(bytes, changed)
}
