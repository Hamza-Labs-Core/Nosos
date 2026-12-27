// SPDX-License-Identifier: MPL-2.0
//! The document source list is a Word bibliography custom XML data store.
use super::*;
use std::fmt::Write as _;
const NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/bibliography";
const DS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/customXml";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CitationStyle {
    #[default]
    Apa,
    Mla,
    Chicago,
    Ieee,
}
impl CitationStyle {
    pub const ALL: [Self; 4] = [Self::Apa, Self::Mla, Self::Chicago, Self::Ieee];
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Apa => ("APA", "APASixthEditionOfficeOnline.xsl"),
            Self::Mla => ("MLA", "MLASeventhEditionOfficeOnline.xsl"),
            Self::Chicago => ("Chicago", "CHICAGOOfficeOnline.xsl"),
            Self::Ieee => ("IEEE", "IEEEOfficeOnline.xsl"),
        }
    }
}

/// Author names use BibTeX's "Last, First and Last, First" convention.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub tag: String,
    pub kind: String,
    pub author: String,
    pub title: String,
    pub year: String,
    pub publisher: String,
    pub journal: String,
    pub volume: String,
    pub issue: String,
    pub pages: String,
    pub url: String,
}
fn field(n: Node<'_>, k: &str) -> String {
    find(n, k).and_then(|v| v.text()).unwrap_or_default().into()
}
fn names(author: &str) -> impl Iterator<Item = (&str, &str)> {
    author
        .split(" and ")
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|name| {
            if let Some((last, first)) = name.split_once([',', '،']) {
                (last.trim(), first.trim())
            } else if let Some((first, last)) = name.rsplit_once(' ') {
                (last.trim(), first.trim())
            } else {
                (name, "")
            }
        })
}
fn join(values: &[String], ar: bool, ampersand: bool) -> String {
    let Some((last, others)) = values.split_last() else {
        return String::new();
    };
    if others.is_empty() {
        return last.clone();
    }
    let mut prefix = others.join(if ar { "، " } else { ", " });
    if others.len() > 1 {
        prefix.push(if ar { '،' } else { ',' });
    }
    let and = if ar {
        " و"
    } else if ampersand {
        " & "
    } else {
        " and "
    };
    format!("{prefix}{and}{last}")
}
pub(super) fn key(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| !matches!(c, 'ـ' | '\u{64b}'..='\u{65f}' | '\u{670}'))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' => 'ي',
            'ؤ' => 'و',
            'ئ' => 'ي',
            'ة' => 'ه',
            _ => c,
        })
        .collect()
}
impl Source {
    fn read(n: Node<'_>) -> Self {
        let author = find(n, "Author").and_then(|a| find(a, "Author"));
        let mut authors = vec![];
        if let Some(a) = author {
            for person in a.descendants().filter(|v| name(*v) == "Person") {
                let last = field(person, "Last");
                let first = field(person, "First");
                authors.push(if first.is_empty() {
                    last
                } else {
                    format!("{last}, {first}")
                });
            }
            if authors.is_empty() {
                authors.push(field(a, "Corporate"));
            }
        }
        Self {
            author: authors.join(" and "),
            tag: field(n, "Tag"),
            kind: field(n, "SourceType"),
            title: field(n, "Title"),
            year: field(n, "Year"),
            publisher: field(n, "Publisher"),
            journal: field(n, "JournalName"),
            volume: field(n, "Volume"),
            issue: field(n, "Issue"),
            pages: field(n, "Pages"),
            url: field(n, "URL"),
        }
    }
    pub(super) fn validate(&self) -> Result<()> {
        if self.tag.is_empty()
            || self.tag.len() > 128
            || self
                .tag
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\'))
            || self.title.trim().is_empty()
            || [
                &self.author,
                &self.title,
                &self.kind,
                &self.publisher,
                &self.journal,
                &self.year,
                &self.volume,
                &self.issue,
                &self.pages,
                &self.url,
            ]
            .into_iter()
            .any(|s| s.len() > 2048 || s.chars().any(char::is_control))
        {
            return Err("invalid bibliography");
        }
        Ok(())
    }
    fn xml(&self, old: Option<Node<'_>>) -> String {
        if let Some(n) = old {
            if Self::read(n) == *self && n.lookup_namespace_uri(Some("b")) == Some(NS) {
                return contents(n).to_owned();
            }
        }
        let kind = if self.kind.is_empty() {
            "Book"
        } else {
            &self.kind
        };
        let mut out = format!(
            "<b:Source><b:Tag>{}</b:Tag><b:SourceType>{}</b:SourceType>",
            escaped(&self.tag),
            escaped(kind)
        );
        if let Some(ident) = old.and_then(|n| find(n, "Guid")) {
            out.push_str(contents(ident));
        }
        // Keep middle names, corporate authors and additional contributor roles.
        if let Some(author) = old
            .filter(|n| Self::read(*n).author == self.author)
            .and_then(|n| find(n, "Author"))
        {
            out.push_str(contents(author));
        } else if !self.author.is_empty() {
            out.push_str("<b:Author><b:Author><b:NameList>");
            for (last, first) in names(&self.author) {
                write!(
                    out,
                    "<b:Person><b:Last>{}</b:Last><b:First>{}</b:First></b:Person>",
                    escaped(last),
                    escaped(first)
                )
                .unwrap();
            }
            out.push_str("</b:NameList></b:Author></b:Author>");
        }
        for (k, v) in [
            ("Title", &self.title),
            ("Year", &self.year),
            ("Publisher", &self.publisher),
            ("JournalName", &self.journal),
            ("Volume", &self.volume),
            ("Issue", &self.issue),
            ("Pages", &self.pages),
            ("URL", &self.url),
        ] {
            if !v.is_empty() {
                write!(out, "<b:{k}>{}</b:{k}>", escaped(v)).unwrap();
            }
        }
        if let Some(n) = old {
            for extra in n.children().filter(|c| {
                c.is_element()
                    && !matches!(
                        name(*c),
                        "Tag"
                            | "SourceType"
                            | "Guid"
                            | "Author"
                            | "Title"
                            | "Year"
                            | "Publisher"
                            | "JournalName"
                            | "Volume"
                            | "Issue"
                            | "Pages"
                            | "URL"
                    )
            }) {
                out.push_str(contents(extra));
            }
        }
        out + "</b:Source>"
    }
    pub(super) fn arabic(&self) -> bool {
        self.author
            .chars()
            .chain(self.title.chars())
            .find(|c| c.is_alphabetic())
            .is_some_and(crate::is_arabic)
    }
    pub(super) fn citation(&self, style: CitationStyle, index: usize) -> String {
        let ar = self.arabic();
        let last: Vec<_> = names(&self.author).map(|(s, _)| s.to_owned()).collect();
        let label = if last.is_empty() {
            self.title.clone()
        } else if last.len() >= 3 && (style != CitationStyle::Chicago || last.len() > 3) {
            format!("{} {}", last[0], if ar { "وآخرون" } else { "et al." })
        } else {
            join(&last, ar, style == CitationStyle::Apa)
        };
        let year = if self.year.is_empty() {
            if ar {
                "د.ت."
            } else {
                "n.d."
            }
        } else {
            &self.year
        };
        let comma = if ar { "،" } else { "," };
        match style {
            CitationStyle::Apa => format!("({label}{comma} {year})"),
            CitationStyle::Mla => format!("({label})"),
            CitationStyle::Chicago => format!("({label} {year})"),
            CitationStyle::Ieee => format!("[{index}]"),
        }
    }
    pub(super) fn entry(&self, style: CitationStyle, index: usize) -> String {
        let ar = self.arabic();
        let comma = if ar { "، " } else { ", " };
        let people: Vec<_> = names(&self.author)
            .enumerate()
            .map(|(i, (last, first))| {
                let given = if !ar && matches!(style, CitationStyle::Apa | CitationStyle::Ieee) {
                    first
                        .split_whitespace()
                        .filter_map(|w| w.chars().next())
                        .map(|c| format!("{c}."))
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    first.to_owned()
                };
                if first.is_empty() {
                    last.to_owned()
                } else if ar
                    || style == CitationStyle::Ieee
                    || (i > 0 && style != CitationStyle::Apa)
                {
                    format!("{given} {last}")
                } else {
                    format!("{last}{comma}{given}")
                }
            })
            .collect();
        let mut author = join(&people, ar, style == CitationStyle::Apa);
        if !author.is_empty() && !author.ends_with('.') {
            author.push('.');
        }
        let mut venue = self.journal.clone();
        if !self.volume.is_empty() {
            write!(venue, "{comma}{}", self.volume).unwrap();
        }
        if !self.issue.is_empty() {
            write!(venue, "({})", self.issue).unwrap();
        }
        let venue = [venue.as_str(), &self.publisher, &self.pages]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(comma);
        let year = if self.year.is_empty() {
            if ar {
                "د.ت."
            } else {
                "n.d."
            }
        } else {
            &self.year
        };
        let title = self.title.trim_end_matches('.');
        let mut out = match style {
            CitationStyle::Apa => format!("{author} ({year}). {title}. {venue}"),
            CitationStyle::Mla => format!(
                "{author} {title}. {venue}{}{year}",
                if venue.is_empty() { "" } else { comma }
            ),
            CitationStyle::Chicago => format!("{author} {year}. {title}. {venue}"),
            CitationStyle::Ieee => format!(
                "[{index}] {}{comma}“{title}”{comma}{venue}{}{year}",
                author.trim_end_matches('.'),
                if venue.is_empty() { "" } else { comma }
            ),
        }
        .trim()
        .to_owned();
        if !out.ends_with('.') {
            out.push('.');
        }
        if !self.url.is_empty() {
            write!(out, " {}", self.url).unwrap();
        }
        out
    }
}
fn store(parts: &Parts) -> Option<(&str, roxmltree::Document<'_>)> {
    parts
        .iter()
        .filter(|(p, _)| {
            p.starts_with("customXml/item")
                && !p.starts_with("customXml/itemProps")
                && p.ends_with(".xml")
        })
        .find_map(|(p, data)| {
            let doc = xml(data).ok()?;
            doc.root_element()
                .has_tag_name((NS, "Sources"))
                .then_some((p.as_str(), doc))
        })
}
pub(super) fn read(parts: &Parts) -> (Vec<Source>, CitationStyle) {
    let Some((_, tree)) = store(parts) else {
        return Default::default();
    };
    let root = tree.root_element();
    let names = format!(
        "{} {}",
        attribute(root, "SelectedStyle"),
        attribute(root, "StyleName")
    )
    .to_uppercase();
    let style = CitationStyle::ALL
        .into_iter()
        .find(|s| names.contains(&s.names().0.to_uppercase()))
        .unwrap_or_default();
    (
        root.children()
            .filter(|n| name(*n) == "Source")
            .map(Source::read)
            .collect(),
        style,
    )
}
fn new_store(pkg: &mut Package<'_>) -> Result<String> {
    let id = (1..=1024)
        .find(|i| {
            !pkg.parts.contains_key(&format!("customXml/item{i}.xml"))
                && !pkg
                    .parts
                    .contains_key(&format!("customXml/itemProps{i}.xml"))
                && !pkg
                    .parts
                    .contains_key(&format!("customXml/_rels/item{i}.xml.rels"))
        })
        .ok_or(BIB)?;
    let item = format!("customXml/item{id}.xml");
    let props = format!("customXml/itemProps{id}.xml");
    pkg.relate(pkg.path, "customXml", &format!("../{item}"))?;
    pkg.relate(&item, "customXmlProps", &format!("itemProps{id}.xml"))?;
    pkg.content_type(&props, "customXmlProperties")?;
    let properties = format!(
        r#"<ds:datastoreItem ds:itemID="{{4C6D5762-6C49-43EB-AE3B-{id:012X}}}" xmlns:ds="{DS}"><ds:schemaRefs><ds:schemaRef ds:uri="{NS}"/></ds:schemaRefs></ds:datastoreItem>"#
    );
    pkg.changed.insert(props, properties.into_bytes());
    Ok(item)
}

impl EditSession {
    pub fn sources(&self) -> Result<(Vec<Source>, CitationStyle)> {
        match &self.document().origin {
            Some(o) => Ok(read(&unpack(o.bytes())?)),
            None => Ok(Default::default()),
        }
    }
    pub fn save_sources(&mut self, sources: &[Source], style: CitationStyle) -> Result<()> {
        if sources.len() > 4096 {
            return Err(BIB);
        }
        let mut tags = HashSet::new();
        for s in sources {
            s.validate()?;
            if !tags.insert(s.tag.to_lowercase()) {
                return Err(BIB);
            }
        }
        self.research(|pkg| {
            let old = store(pkg.parts);
            let path = match &old {
                Some((path, _)) => path.to_string(),
                None => new_store(pkg)?,
            };
            let (label, file) = style.names();
            let mut extra = String::new();
            let mut previous = HashMap::new();
            if let Some((_, tree)) = &old {
                let root = tree.root_element();
                for ns in root
                    .namespaces()
                    .filter(|n| !matches!(n.name(), Some("b" | "xml")))
                {
                    let prefix = ns.name().map_or(String::new(), |p| format!(":{p}"));
                    write!(extra, r#" xmlns{prefix}="{}""#, escaped(ns.uri())).unwrap();
                }
                for n in root.children().filter(|n| name(*n) == "Source") {
                    previous.insert(field(n, "Tag"), n);
                }
            }
            let mut data = format!(r#"<b:Sources xmlns:b="{NS}"{extra}"#);
            write!(
                data,
                r#" SelectedStyle="\{file}" StyleName="{label}" Version="6">"#
            )
            .unwrap();
            for s in sources {
                data.push_str(&s.xml(previous.get(&s.tag).copied()));
                if data.len() > MAX_XML_ENTRY_BYTES {
                    return Err(BIB);
                }
            }
            data.push_str("</b:Sources>");
            xml(data.as_bytes())?;
            pkg.changed.insert(path, data.into_bytes());
            Ok(())
        })
    }
}

/// Consume quoted, nested-brace and bare BibTeX values without splitting on
/// commas within titles or author lists. Never evaluate TeX commands.
struct Bib<'a>(&'a str);
impl<'a> Bib<'a> {
    fn space(&mut self) {
        self.0 = self.0.trim_start();
        while self.0.starts_with('%') {
            self.0 = self.0.split_once('\n').map_or("", |(_, v)| v.trim_start());
        }
    }
    fn take(&mut self) -> Result<char> {
        let c = self.0.chars().next().ok_or(BIB)?;
        self.0 = &self.0[c.len_utf8()..];
        Ok(c)
    }
    fn before(&mut self, end: &[char]) -> Result<&'a str> {
        let i = self.0.find(end).ok_or(BIB)?;
        let (s, rest) = self.0.split_at(i);
        self.0 = rest;
        Ok(s.trim())
    }
    fn value(&mut self) -> Result<String> {
        self.space();
        if !self.0.starts_with(['"', '{']) {
            return Ok(self.before(&[',', '}', ')', '#'])?.to_owned());
        }
        let quote = self.take()? == '"';
        let mut level = usize::from(!quote);
        let mut out = String::new();
        loop {
            match self.take()? {
                '\\' => out.push(self.take()?),
                '{' => level += 1,
                '}' if level > 0 => {
                    level -= 1;
                    if level == 0 && !quote {
                        break;
                    }
                }
                '"' if quote && level == 0 => break,
                c => out.push(c),
            }
        }
        Ok(out.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}
pub fn bibtex(text: &str) -> Result<Vec<Source>> {
    if text.len() > 4 * 1024 * 1024 {
        return Err(BIB);
    }
    let mut input = Bib(text);
    let mut entries = vec![];
    while let Some((_, rest)) = input.0.split_once('@') {
        input.0 = rest;
        let kind = input.before(&['{', '('])?.to_lowercase();
        let end = if input.take()? == '{' { '}' } else { ')' };
        if matches!(kind.as_str(), "comment" | "string" | "preamble") {
            input.before(&[end])?;
            input.take()?;
            continue;
        }
        let tag = input.before(&[','])?.into();
        input.take()?;
        let mut source = Source {
            tag,
            kind: match kind.as_str() {
                "book" | "booklet" => "Book",
                "article" => "JournalArticle",
                "incollection" | "inbook" => "BookSection",
                "inproceedings" | "conference" | "proceedings" => "ConferenceProceedings",
                "techreport" | "phdthesis" | "mastersthesis" => "Report",
                "online" => "InternetSite",
                _ => "Misc",
            }
            .into(),
            ..Default::default()
        };
        loop {
            input.space();
            if input.0.starts_with(end) {
                input.take()?;
                break;
            }
            let field = input.before(&['='])?.to_lowercase();
            input.take()?;
            let mut value = input.value()?;
            input.space();
            while input.0.starts_with('#') {
                input.take()?;
                value.push_str(&input.value()?);
                input.space();
            }
            match field.as_str() {
                "title" => source.title = value,
                "author" => source.author = value,
                "year" => source.year = value,
                "publisher" | "institution" | "school" => source.publisher = value,
                "journal" | "booktitle" => source.journal = value,
                "volume" => source.volume = value,
                "number" => source.issue = value,
                "pages" => source.pages = value.replace("--", "–"),
                "url" => source.url = value,
                "doi" if source.url.is_empty() => source.url = format!("https://doi.org/{value}"),
                _ => (),
            }
            if input.0.starts_with(',') {
                input.take()?;
            } else if !input.0.starts_with(end) {
                return Err(BIB);
            }
        }
        source.validate()?;
        entries.push(source);
        if entries.len() > 4096 {
            return Err(BIB);
        }
    }
    if entries.is_empty() {
        return Err(BIB);
    }
    Ok(entries)
}

#[test]
fn import_escapes_and_multiline_titles() {
    let v = bibtex("@book(x, title={One, {Two}\n\\& Three}, year=2021)").unwrap();
    assert_eq!(v[0].title, "One, Two & Three");
    assert!(bibtex("@book{x,title={Oops}").is_err());
    assert_eq!(key("إِبـرة"), key("ابرة"));
}

#[test]
fn title_edits_keep_word_contributor_metadata() {
    let data = format!(
        r#"<b:Source xmlns:b="{NS}"><b:Tag>Book</b:Tag><b:SourceType>Book</b:SourceType><b:Guid>123</b:Guid><b:Author><b:Author><b:Corporate>Lab Press</b:Corporate></b:Author><b:Editor><b:NameList/></b:Editor></b:Author><b:Title>Old</b:Title><b:City>Boston</b:City></b:Source>"#
    );
    let tree = xml(data.as_bytes()).unwrap();
    let n = tree.root_element();
    let mut source = Source::read(n);
    source.title = "New".into();
    let saved = source.xml(Some(n));
    for expected in [
        "<b:Title>New",
        "<b:Corporate>Lab Press",
        "<b:Editor>",
        "<b:Guid>123",
        "<b:City>Boston",
    ] {
        assert!(saved.contains(expected), "{saved}");
    }
}
