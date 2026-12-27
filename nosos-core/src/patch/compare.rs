// SPDX-License-Identifier: MPL-2.0
//! Compare Word stories, retaining the revised package's layout and resources.
//! The matching key never replaces the spelling that is written into the file.
use super::*;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub combine: bool,
    pub ignore_marks: bool,
    pub ignore_tatweel: bool,
    pub body: bool,
    pub tables: bool,
    pub notes: bool,
    pub headers_footers: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            combine: false,
            ignore_marks: false,
            ignore_tatweel: false,
            body: true,
            tables: true,
            notes: true,
            headers_footers: true,
        }
    }
}
impl Options {
    fn key(self, s: &str) -> String {
        s.chars()
            .filter(|c| {
                !(self.ignore_marks && matches!(c, '\u{064b}'..='\u{065f}' | '\u{0670}')
                    || self.ignore_tatweel && *c == '\u{0640}')
            })
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp<'a> {
    deleted: bool,
    author: &'a str,
    date: &'a str,
}

struct Writer {
    options: Options,
    author: Arc<str>,
    date: String,
    next: u32,
    revisions: usize,
    remaining: usize,
}

impl Writer {
    fn start(&mut self, stamp: Stamp<'_>, out: &mut String) -> Result<()> {
        let kind = if stamp.deleted { "del" } else { "ins" };
        self.next = self.next.checked_add(1).ok_or("comparison limit")?;
        self.revisions += 1;
        let _ = write!(out, r#"<w:{kind} w:id="{}" w:author=""#, self.next);
        escape_xml_attr(
            if stamp.author.is_empty() {
                &self.author
            } else {
                stamp.author
            },
            out,
        );
        out.push_str(r#"" w:date=""#);
        escape_xml_attr(
            if stamp.date.is_empty() {
                &self.date
            } else {
                stamp.date
            },
            out,
        );
        out.push_str(r#"">"#);
        Ok(())
    }
}

fn raw<'a>(n: Node<'a>) -> &'a str {
    &n.document().input_text()[n.range()]
}

#[derive(Default)]
struct Text<'a> {
    text: String,
    // Run ends and their properties. A Word run is not a word boundary.
    runs: Vec<(usize, &'a str)>,
    stamp: Option<Stamp<'a>>,
}
struct Word<'a> {
    key: String,
    stamp: Option<Stamp<'a>>,
    fragments: Vec<(&'a str, String)>,
    markup: Option<String>,
}
#[derive(Default)]
struct Words<'a> {
    pending: Text<'a>,
    items: Vec<Word<'a>>,
}
impl<'a> Words<'a> {
    fn flush(&mut self, opts: Options) -> Result<()> {
        let Text { text, runs, stamp } = std::mem::take(&mut self.pending);
        let mut run = 0;
        for (mut at, word) in text.split_word_bound_indices() {
            if self.items.len() >= 150_000 {
                return Err("comparison limit");
            }
            let end = at + word.len();
            let mut fragments = vec![];
            while at < end {
                let (stop, props) = runs[run];
                let to = end.min(stop);
                if to > at {
                    fragments.push((props, text[at..to].to_owned()));
                }
                if stop == to {
                    run += 1
                }
                at = to;
            }
            self.items.push(Word {
                key: opts.key(word),
                stamp,
                fragments,
                markup: None,
            });
        }
        Ok(())
    }
    fn markup(&mut self, opts: Options, xml: String) -> Result<()> {
        self.flush(opts)?;
        self.items.push(Word {
            key: String::new(),
            stamp: None,
            fragments: vec![],
            markup: Some(xml),
        });
        Ok(())
    }
    fn read(&mut self, n: Node<'a>, stamp: Option<Stamp<'a>>, opts: Options) -> Result<()> {
        for child in n.children().filter(|n| n.is_element()) {
            match name(child) {
                "pPr" => (),
                "ins" | "del" | "moveTo" | "moveFrom" => {
                    let deleted = matches!(name(child), "del" | "moveFrom");
                    if opts.combine || !deleted {
                        let change = opts.combine.then(|| Stamp {
                            deleted,
                            author: attribute(child, "author"),
                            date: attribute(child, "date"),
                        });
                        self.read(child, change, opts)?;
                    }
                }
                "r" => {
                    let props = find(child, "rPr").map_or("", raw);
                    for leaf in child
                        .children()
                        .filter(|l| l.is_element() && name(*l) != "rPr")
                    {
                        if matches!(name(leaf), "t" | "delText") {
                            if self.pending.stamp != stamp {
                                self.flush(opts)?;
                            }
                            self.pending.stamp = stamp;
                            self.pending.text.push_str(leaf.text().unwrap_or_default());
                            self.pending.runs.push((self.pending.text.len(), props));
                        } else {
                            self.markup(opts, format!("<w:r>{props}{}</w:r>", raw(leaf)))?;
                        }
                    }
                }
                "hyperlink" | "smartTag" | "sdt" | "sdtContent" | "fldSimple" | "customXml"
                | "dir" | "bdo" => {
                    self.markup(opts, start_tag(raw(child)))?;
                    self.read(child, stamp, opts)?;
                    self.markup(opts, end_tag(raw(child)))?;
                }
                _ => self.markup(opts, raw(child).to_owned())?,
            }
        }
        Ok(())
    }
    fn of(p: Option<Node<'a>>, opts: Options) -> Result<Vec<Word<'a>>> {
        let mut words = Self::default();
        if let Some(p) = p {
            words.read(p, None, opts)?
        }
        words.flush(opts)?;
        Ok(words.items)
    }
}

// Group adjacent fragments with the same provenance into one revision. A
// revision is never nested inside another, even for two edits of the same word.
#[derive(Default)]
struct ParagraphXml<'a> {
    xml: String,
    open: Option<Stamp<'a>>,
    props: &'a str,
    text: String,
}
impl<'a> ParagraphXml<'a> {
    fn flush(&mut self) -> Result<()> {
        if !self.text.is_empty() {
            let tag = if self.open.is_some_and(|s| s.deleted) {
                "delText"
            } else {
                "t"
            };
            let _ = write!(
                self.xml,
                r#"<w:r>{}<w:{tag} xml:space="preserve">"#,
                self.props
            );
            escape_xml_text(&self.text, &mut self.xml);
            let _ = write!(self.xml, "</w:{tag}></w:r>");
            self.text.clear();
        }
        if self.xml.len() > MAX_XML_ENTRY_BYTES {
            return Err("comparison limit");
        }
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        self.flush()?;
        if let Some(s) = self.open.take() {
            self.xml
                .push_str(if s.deleted { "</w:del>" } else { "</w:ins>" })
        }
        Ok(())
    }
    fn push(
        &mut self,
        writer: &mut Writer,
        word: &Word<'a>,
        stamp: Option<Stamp<'a>>,
        foreign: bool,
    ) -> Result<()> {
        if let Some(markup) = &word.markup {
            if !foreign {
                self.close()?;
                self.xml.push_str(markup)
            }
            return Ok(());
        }
        if self.open != stamp {
            self.close()?;
            if let Some(s) = stamp {
                writer.start(s, &mut self.xml)?
            }
            self.open = stamp;
        }
        for &(props, ref text) in &word.fragments {
            // Foreign styles and relationship IDs belong to the other package.
            let props = if foreign { "" } else { props };
            if props != self.props {
                self.flush()?;
                self.props = props;
            }
            self.text.push_str(text);
        }
        Ok(())
    }
}

/// On large unrelated spans, replace the span in linear space. Never grow a
/// quadratic diff matrix for a document supplied by another person.
fn alignment<T>(a: &[T], b: &[T], equal: impl Fn(&T, &T) -> bool) -> Vec<Option<usize>> {
    let mut matched = vec![None; b.len()];
    if !align_by(a, b, 0, 0, &mut matched, &equal) {
        let head = a.iter().zip(b).take_while(|(x, y)| equal(x, y)).count();
        for (i, slot) in matched.iter_mut().enumerate().take(head) {
            *slot = Some(i)
        }
        let tail = a[head..]
            .iter()
            .rev()
            .zip(b[head..].iter().rev())
            .take_while(|(x, y)| equal(x, y))
            .count();
        for i in 0..tail {
            matched[b.len() - 1 - i] = Some(a.len() - 1 - i)
        }
    }
    matched
}

impl Writer {
    fn paragraph(&mut self, a: Option<Node<'_>>, b: Option<Node<'_>>) -> Result<String> {
        // Preserve an unchanged paragraph exactly, including run boundaries,
        // language tags and drawings with their own namespace declarations.
        if let (Some(left), Some(right)) = (a, b) {
            if self.signature(left) == self.signature(right)
                && ![left, right].into_iter().any(|p| {
                    p.descendants()
                        .any(|n| matches!(name(n), "ins" | "del" | "moveFrom" | "moveTo"))
                })
            {
                return Ok(raw(right).to_owned());
            }
        }
        let old = Words::of(a, self.options)?;
        let new = Words::of(b, self.options)?;
        let inserted = |w: &Word<'_>| w.stamp.is_some_and(|s| !s.deleted);
        let matched = alignment(&old, &new, |x, y| {
            x.markup.is_some() == y.markup.is_some() && x.key == y.key && inserted(x) == inserted(y)
        });
        let mut out = ParagraphXml {
            xml: b.map_or_else(|| "<w:p>".to_owned(), |p| start_tag(raw(p))),
            ..Default::default()
        };
        if let Some(pr) = b.and_then(|p| find(p, "pPr")) {
            out.xml.push_str(raw(pr))
        }
        let change = |deleted| {
            Some(Stamp {
                deleted,
                author: "",
                date: "",
            })
        };
        let (mut at, mut from) = (0, 0);
        for (j, i) in matched
            .iter()
            .enumerate()
            .filter_map(|(j, i)| i.map(|i| (j, i)))
            .chain(std::iter::once((new.len(), old.len())))
        {
            // Emit both unmatched spans before their common anchor. The
            // original reviewer's insertion stays an insertion in Combine.
            for word in &old[at..i] {
                out.push(self, word, word.stamp.or_else(|| change(true)), true)?
            }
            for word in &new[from..j] {
                out.push(self, word, word.stamp.or_else(|| change(false)), false)?
            }
            if let Some(word) = new.get(j) {
                out.push(self, word, word.stamp.or(old[i].stamp), false)?;
            }
            at = i + 1;
            from = j + 1;
        }
        out.close()?;
        out.xml
            .push_str(&b.map_or_else(|| "</w:p>".to_owned(), |p| end_tag(raw(p))));
        self.remaining = self
            .remaining
            .checked_sub(out.xml.len())
            .ok_or("comparison limit")?;
        Ok(out.xml)
    }
}

fn structural(n: Node<'_>) -> bool {
    matches!(
        name(n),
        "p" | "tbl" | "tr" | "tc" | "sdt" | "sdtContent" | "footnote" | "endnote"
    )
}

impl Writer {
    fn signature(&self, n: Node<'_>) -> String {
        if matches!(name(n), "footnote" | "endnote") {
            return format!("{}:{}", name(n), attribute(n, "id"));
        }
        let mut key = String::from(name(n));
        for t in n
            .descendants()
            .filter(|t| matches!(name(*t), "t" | "delText"))
        {
            if t.ancestors().any(|a| {
                matches!(
                    (self.options.combine, name(a)),
                    (true, "ins" | "moveTo") | (false, "del" | "moveFrom")
                )
            }) {
                continue;
            }
            key.push_str(&self.options.key(t.text().unwrap_or_default()));
        }
        key
    }

    fn block(&mut self, a: Option<Node<'_>>, b: Option<Node<'_>>) -> Result<String> {
        let n = b.or(a).ok_or("invalid XML")?;
        let in_table = n.ancestors().any(|v| name(v) == "tbl");
        if (in_table && !self.options.tables)
            || (name(n) == "p"
                && !in_table
                && !self.options.body
                && n.ancestors().any(|v| name(v) == "body"))
        {
            return Ok(b.map_or_else(String::new, |p| raw(p).to_owned()));
        }
        if name(n) == "p" {
            return self.paragraph(a, b);
        }
        fn children(node: Option<Node<'_>>) -> Vec<Node<'_>> {
            node.into_iter()
                .flat_map(|v| v.children())
                .filter(|v| structural(*v))
                .collect::<Vec<_>>()
        }
        let left = children(a);
        let right = children(b);
        let keys =
            |nodes: &[Node<'_>]| nodes.iter().map(|n| self.signature(*n)).collect::<Vec<_>>();
        let mut matched = alignment(&keys(&left), &keys(&right), String::eq);
        // Pair replacement paragraphs within the gap between unchanged
        // neighbours. Added rows cannot shift the diff of all subsequent rows.
        let (mut x, mut y) = (0, 0);
        for j in 0..=right.len() {
            let i = if j == right.len() {
                left.len()
            } else if let Some(i) = matched[j] {
                i
            } else {
                continue;
            };
            for (slot, target) in matched[y..j].iter_mut().zip(&right[y..j]) {
                if x < i
                    && name(left[x]) == name(*target)
                    && !matches!(name(*target), "footnote" | "endnote")
                {
                    *slot = Some(x);
                    x += 1;
                }
            }
            (x, y) = (i + 1, j + 1);
        }

        let mut out = if let Some(n) = b {
            start_tag(raw(n))
        } else {
            match name(n) {
                "tbl" => "<w:tbl><w:tblPr/><w:tblGrid/>".to_owned(),
                "footnote" | "endnote" => {
                    let id = attribute(n, "id")
                        .parse::<i32>()
                        .map_err(|_| "invalid XML")?;
                    format!(r#"<w:{} w:id="{id}">"#, name(n))
                }
                "sdt" | "sdtContent" => String::new(),
                tag => format!("<w:{tag}>"),
            }
        };
        let mut at = 0;
        let mut matches = matched.into_iter();
        let mut tail = String::new();
        for child in b
            .into_iter()
            .flat_map(|v| v.children())
            .filter(|v| v.is_element())
        {
            if !structural(child) {
                if name(child) == "sectPr" {
                    tail.push_str(raw(child))
                } else {
                    out.push_str(raw(child))
                }
                continue;
            }
            let index = matches.next().ok_or("invalid XML")?;
            let before = index.map(|i| left[i]);
            if let Some(i) = index {
                for &deleted in &left[at..i] {
                    out.push_str(&self.block(Some(deleted), None)?)
                }
                at = i + 1;
            }
            out.push_str(&self.block(before, Some(child))?);
        }
        for &deleted in &left[at..] {
            out.push_str(&self.block(Some(deleted), None)?)
        }
        out.push_str(&tail);
        if let Some(n) = b {
            out.push_str(&end_tag(raw(n)))
        } else if !matches!(name(n), "sdt" | "sdtContent") {
            let _ = write!(out, "</w:{}>", name(n));
        }
        if out.len() > MAX_XML_ENTRY_BYTES {
            return Err("comparison limit");
        }
        Ok(out)
    }
}

fn story(root: Node<'_>) -> Result<Node<'_>> {
    if name(root) == "document" {
        find(root, "body").ok_or("invalid XML")
    } else {
        Ok(root)
    }
}
fn stories(parts: &Parts, opts: Options) -> Result<BTreeMap<String, String>> {
    let main = main_part(parts)?.unwrap_or_else(|| "word/document.xml".to_owned());
    if !parts.contains_key(&main) {
        return Err("comparison requires Word documents");
    }
    let mut result = BTreeMap::from([("body".into(), main.clone())]);
    let mut related = HashMap::new();
    if let Some(bytes) = parts.get(&part_rels(&main)) {
        let rels = xml(bytes)?;
        for n in rels
            .root_element()
            .children()
            .filter(|n| name(*n) == "Relationship")
        {
            if attribute(n, "TargetMode").eq_ignore_ascii_case("External") {
                continue;
            }
            let path = attribute(n, "Target");
            let path = if path.starts_with('/') {
                path.trim_start_matches('/').to_owned()
            } else {
                format!("{}{path}", directory(&main))
            };
            if parts.contains_key(&path) {
                related.insert(attribute(n, "Id").to_string(), path);
            }
        }
    }
    let body = xml(&parts[&main])?;
    if name(body.root_element()) != "document" {
        return Err("comparison requires Word documents");
    }
    let mut used = HashSet::new();
    if opts.headers_footers {
        for (i, section) in body
            .descendants()
            .filter(|n| name(*n) == "sectPr")
            .enumerate()
        {
            for r in section
                .children()
                .filter(|n| matches!(name(*n), "headerReference" | "footerReference"))
            {
                if let Some(path) = related.get(attribute(r, "id")) {
                    if used.insert(path.clone()) {
                        result.insert(
                            format!("{i}:{}:{}", name(r), attribute(r, "type")),
                            path.clone(),
                        );
                    }
                }
            }
        }
    }
    let folder = directory(&main);
    for key in parts.keys() {
        let Some(file) = key.strip_prefix(folder.as_str()) else {
            continue;
        };
        if file.contains('/') || !file.ends_with(".xml") || used.contains(key) {
            continue;
        }
        if opts.notes && matches!(file, "footnotes.xml" | "endnotes.xml")
            || opts.headers_footers && (file.starts_with("header") || file.starts_with("footer"))
        {
            result.insert(file.to_owned(), key.clone());
        }
    }
    Ok(result)
}

/// Give a removed header, footer or notes part a place for its deletions.
/// Create only Word markup, never copy a relationship from the other file.
fn removed_stories(
    old: &BTreeMap<String, String>,
    new: &mut BTreeMap<String, String>,
    parts: &mut Parts,
    changes: &mut BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    if old.keys().all(|key| new.contains_key(key)) {
        return Ok(());
    }
    let main = new["body"].clone();
    let mut refs: BTreeMap<usize, String> = BTreeMap::new();
    let rels = part_rels(&main);
    let mut links = String::new();
    let mut types = String::new();
    let blank = format!(r#"<Relationships xmlns="{REL_NS}"/>"#);
    let original_rels = parts.get(&rels).cloned();
    let relationships = original_rels.as_deref().unwrap_or(blank.as_bytes());
    let existing = xml(relationships)?;
    let taken: HashSet<_> = existing
        .descendants()
        .map(|n| attribute(n, "Id").to_owned())
        .collect();
    let mut serial = 0;
    let dir = directory(&main);
    let body = with_prefix(&parts[&main])?;
    let doc = xml(body.as_bytes())?;
    let ns = doc
        .root_element()
        .tag_name()
        .namespace()
        .ok_or("invalid XML")?;
    let rel_ns = if ns == crate::numbering::W_NS {
        TRANSITIONAL
    } else {
        STRICT
    };
    for (key, path) in old {
        if new.contains_key(key) || new.values().any(|v| v == path) {
            continue;
        }
        let mut fields = key.split(':');
        let section = fields.next().and_then(|s| s.parse::<usize>().ok());
        let kind = match fields.next() {
            Some("headerReference") => "header",
            Some("footerReference") => "footer",
            _ if key == "footnotes.xml" => "footnotes",
            _ if key == "endnotes.xml" => "endnotes",
            _ if key.starts_with("header") => "header",
            _ if key.starts_with("footer") => "footer",
            _ => continue,
        };
        let (id, file) = loop {
            serial += 1;
            let id = format!("rIdReview{serial}");
            let file = if kind.ends_with("notes") {
                format!("{kind}.xml")
            } else {
                format!("{kind}Review{serial}.xml")
            };
            if !taken.contains(&id) && !parts.contains_key(&format!("{dir}{file}")) {
                break (id, file);
            }
            if kind.ends_with("notes") && parts.contains_key(&format!("{dir}{file}")) {
                return Err("invalid XML");
            }
        };
        let part = format!("{dir}{file}");
        let root = match kind {
            "header" => "hdr",
            "footer" => "ftr",
            _ => kind,
        };
        if !kind.ends_with("notes") {
            let variant = match fields.next() {
                Some("first") => "first",
                Some("even") => "even",
                _ => "default",
            };
            let entries = refs.entry(section.unwrap_or_default()).or_default();
            let _ = write!(
                entries,
                r#"<w:{kind}Reference xmlns:r="{rel_ns}" w:type="{variant}" r:id="{id}"/>"#
            );
        }
        let _ = write!(
            links,
            r#"<{{}}Relationship Id="{id}" Type="{rel_ns}/{kind}" Target="{file}"/>"#
        );
        let mut escaped = String::new();
        escape_xml_attr(&part, &mut escaped);
        let _ = write!(
            types,
            r#"<{{}}Override PartName="/{escaped}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
        );
        let empty = format!(r#"<w:{root} xmlns:w="{ns}"/>"#);
        parts.insert(part.clone(), empty.into_bytes().into());
        new.insert(key.clone(), part);
    }
    if !links.is_empty() {
        changes.insert(rels, append(relationships, &links)?.into_bytes());
        if let Some(data) = parts.get(TYPES) {
            changes.insert(TYPES.into(), append(data, &types)?.into_bytes());
        }
    }
    if !refs.is_empty() {
        let mut edits = vec![];
        for (i, n) in doc
            .descendants()
            .filter(|n| name(*n) == "sectPr")
            .enumerate()
        {
            if let Some(entries) = refs.remove(&i) {
                let mut content = start_tag(raw(n));
                content.push_str(&entries);
                for child in n.children().filter(|v| v.is_element()) {
                    content.push_str(raw(child))
                }
                content.push_str(&end_tag(raw(n)));
                edits.push((n.range(), content));
            }
        }
        if !refs.is_empty() {
            let b = story(doc.root_element())?;
            let extra: String = refs.into_values().collect();
            let section = format!("<w:sectPr>{extra}</w:sectPr>");
            if let Some(last) = b.last_element_child() {
                let at = last.range().end;
                edits.push((at..at, section));
            } else {
                edits.push((
                    b.range(),
                    format!("{}{section}{}", start_tag(raw(b)), end_tag(raw(b))),
                ));
            }
        }
        parts.insert(main, splice(&body, edits).into_bytes().into());
    }
    Ok(())
}

/// A separate, macro-free DOCX with normal WordprocessingML revisions.
/// Match running stories by section and kind, independent of relationship IDs.
pub fn compare(original: &[u8], revised: &[u8], options: Options) -> Result<Vec<u8>> {
    let old = unpack(original)?;
    let old_paths = stories(&old, options)?;
    let clean = automation::clean(revised)?;
    let mut new = unpack(&clean)?;
    let mut new_paths = stories(&new, options)?;
    let mut writer = Writer {
        options,
        author: crate::edit::author(),
        date: now().unwrap_or_else(|| "1970-01-01T00:00:00Z".into()),
        next: 0,
        revisions: 0,
        remaining: 64 * 1024 * 1024,
    };
    let mut changes = BTreeMap::new();
    removed_stories(&old_paths, &mut new_paths, &mut new, &mut changes)?;
    for (key, path) in new_paths {
        let previous = old_paths
            .get(&key)
            .and_then(|key| old.get(key))
            .or_else(|| old.get(&path));
        let prior = previous.map(|v| xml(v)).transpose()?;
        let a = prior
            .as_ref()
            .map(|d| story(d.root_element()))
            .transpose()?;
        let raw = with_prefix(&new[&path])?;
        let tree = xml(raw.as_bytes())?;
        let b = story(tree.root_element())?;
        // Leave IDs already used by bookmarks, property revisions and
        // unselected stories alone.
        for id in tree
            .descendants()
            .flat_map(|n| n.attributes())
            .filter(|a| a.name() == "id")
            .filter_map(|a| a.value().parse::<u32>().ok())
        {
            writer.next = writer.next.max(id);
        }
        let updated = writer.block(a, Some(b))?;
        let output = splice(&raw, vec![(b.range(), updated)]);
        xml(output.as_bytes())?;
        changes.insert(path, output.into_bytes());
    }
    let out = repack(&clean, changes, true)?;
    if crate::parse(&out)?.incomplete() {
        return Err("comparison limit");
    }
    tracing::info!(
        combine = options.combine,
        revisions = writer.revisions,
        "Word comparison completed"
    );
    Ok(out)
}
