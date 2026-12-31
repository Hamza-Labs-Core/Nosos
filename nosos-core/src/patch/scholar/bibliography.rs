// SPDX-License-Identifier: MPL-2.0
//! The document source list is a Word bibliography custom XML data store.
use super::*;
use std::fmt::Write as _;
mod entry;
pub(super) use entry::ITALIC;
const NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/bibliography";
const DS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/customXml";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CitationStyle {
    #[default]
    Apa,
    Mla,
    Chicago,
    Ieee,
    Harvard,
    Vancouver,
    Iso690,
    Nature,
}
impl CitationStyle {
    pub const ALL: [Self; 8] = [
        Self::Apa,
        Self::Mla,
        Self::Chicago,
        Self::Ieee,
        Self::Harvard,
        Self::Vancouver,
        Self::Iso690,
        Self::Nature,
    ];
    /// The name in the file, and the style sheet that Word knows it by.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Apa => ("APA", "APASixthEditionOfficeOnline.xsl"),
            Self::Mla => ("MLA", "MLASeventhEditionOfficeOnline.xsl"),
            Self::Chicago => ("Chicago", "CHICAGOOfficeOnline.xsl"),
            Self::Ieee => ("IEEE", "IEEEOfficeOnline.xsl"),
            Self::Harvard => ("Harvard", "HarvardAnglia2008OfficeOnline.xsl"),
            Self::Vancouver => ("Vancouver", "Vancouver.XSL"),
            Self::Iso690 => ("ISO 690", "ISO690.XSL"),
            Self::Nature => ("Nature", "Nature.XSL"),
        }
    }
    /// The sources have numbers, in the order they are cited in.
    pub(super) fn numbered(self) -> bool {
        matches!(self, Self::Ieee | Self::Vancouver | Self::Nature)
    }
    /// The number stands above the line.
    pub(super) fn raised(self) -> bool {
        self == Self::Nature
    }
}

/// What a source is. Word has a type of its own for most of them. A thesis is
/// a report that says which one it is, and a standard says so too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceKind {
    #[default]
    Book,
    Article,
    Report,
    Website,
    Other,
    BookSection,
    Conference,
    Thesis,
    Patent,
    Standard,
}
impl SourceKind {
    /// The first five are where they were before there were more.
    pub const ALL: [Self; 10] = [
        Self::Book,
        Self::Article,
        Self::Report,
        Self::Website,
        Self::Other,
        Self::BookSection,
        Self::Conference,
        Self::Thesis,
        Self::Patent,
        Self::Standard,
    ];
    const STANDARD: &'static str = "Standard";

    pub fn of(source: &Source) -> Self {
        match source.kind.as_str() {
            "" | "Book" => Self::Book,
            "BookSection" => Self::BookSection,
            "JournalArticle" | "ArticleInAPeriodical" => Self::Article,
            "ConferenceProceedings" => Self::Conference,
            "Report" if !source.genre.is_empty() => Self::Thesis,
            "Report" => Self::Report,
            "InternetSite" | "DocumentFromInternetSite" => Self::Website,
            "Patent" => Self::Patent,
            _ if source.genre == Self::STANDARD => Self::Standard,
            _ => Self::Other,
        }
    }

    /// Make this source one of this kind. One that is keeps its type of Word,
    /// which can say more.
    pub fn give(self, source: &mut Source) {
        if Self::of(source) == self && !source.kind.is_empty() {
            return;
        }
        source.kind = match self {
            Self::Book => "Book",
            Self::BookSection => "BookSection",
            Self::Article => "JournalArticle",
            Self::Conference => "ConferenceProceedings",
            Self::Report | Self::Thesis => "Report",
            Self::Website => "InternetSite",
            Self::Patent => "Patent",
            Self::Standard | Self::Other => "Misc",
        }
        .into();
        source.genre = match self {
            Self::Standard => Self::STANDARD.into(),
            Self::Thesis if source.arabic() => "أطروحة دكتوراه".into(),
            Self::Thesis => "Doctoral dissertation".into(),
            _ => String::new(),
        };
    }
}

/// The elements that can name the larger work a source is in.
const CONTAINERS: [&str; 6] = [
    "JournalName",
    "BookTitle",
    "ConferenceName",
    "InternetSiteTitle",
    "PublicationTitle",
    "PeriodicalTitle",
];
const PUBLISHERS: [&str; 2] = ["Publisher", "Institution"];
const NUMBERS: [&str; 2] = ["StandardNumber", "PatentNumber"];
const GENRES: [&str; 2] = ["ThesisType", "Type"];

/// The element of a source that has a value, of several that can: the usual one
/// of its type first.
fn held(n: Node<'_>, usual: &'static str, all: &[&'static str]) -> Option<&'static str> {
    std::iter::once(usual)
        .chain(all.iter().copied())
        .find(|k| !field(n, k).is_empty())
}
fn usual_names(kind: &str) -> [&'static str; 4] {
    let container = match kind {
        "BookSection" => "BookTitle",
        "ConferenceProceedings" => "ConferenceName",
        "InternetSite" | "DocumentFromInternetSite" => "InternetSiteTitle",
        "ArticleInAPeriodical" => "PeriodicalTitle",
        "Misc" => "PublicationTitle",
        _ => "JournalName",
    };
    let publisher = PUBLISHERS[usize::from(kind == "Report")];
    let number = NUMBERS[usize::from(kind == "Patent")];
    let genre = GENRES[usize::from(kind != "Report")];
    [container, publisher, number, genre]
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
    /// Written as the author is.
    pub editor: String,
    pub edition: String,
    pub city: String,
    pub month: String,
    pub day: String,
    /// The day a page was read, as year-month-day.
    pub accessed: String,
    pub doi: String,
    /// Of a patent, a standard or a report.
    pub number: String,
    /// Which thesis a report is, or "Standard".
    pub genre: String,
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
    /// The people with a role, such as `Author` or `Editor`.
    fn people(n: Node<'_>, role: &str) -> String {
        let mut people = vec![];
        if let Some(a) = find(n, "Author").and_then(|a| find(a, role)) {
            for person in a.descendants().filter(|v| name(*v) == "Person") {
                let last = field(person, "Last");
                let first = field(person, "First");
                people.push(if first.is_empty() {
                    last
                } else {
                    format!("{last}, {first}")
                });
            }
            if people.is_empty() {
                people.push(field(a, "Corporate"));
            }
        }
        people.join(" and ")
    }
    fn read(n: Node<'_>) -> Self {
        let kind = field(n, "SourceType");
        let [container, publisher, number, genre] = usual_names(&kind);
        let value = |usual, all: &[&'static str]| {
            held(n, usual, all).map_or_else(String::new, |k| field(n, k))
        };
        let mut accessed = field(n, "YearAccessed");
        for part in ["MonthAccessed", "DayAccessed"] {
            let part = field(n, part);
            if accessed.is_empty() || part.is_empty() {
                break;
            }
            write!(accessed, "-{part}").unwrap();
        }
        Self {
            author: Self::people(n, "Author"),
            editor: Self::people(n, "Editor"),
            tag: field(n, "Tag"),
            title: field(n, "Title"),
            year: field(n, "Year"),
            month: field(n, "Month"),
            day: field(n, "Day"),
            publisher: value(publisher, &PUBLISHERS),
            journal: value(container, &CONTAINERS),
            number: value(number, &NUMBERS),
            genre: value(genre, &GENRES),
            volume: field(n, "Volume"),
            issue: field(n, "Issue"),
            pages: field(n, "Pages"),
            url: field(n, "URL"),
            edition: field(n, "Edition"),
            city: field(n, "City"),
            doi: field(n, "DOI"),
            accessed,
            kind,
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
                &self.editor,
                &self.edition,
                &self.city,
                &self.month,
                &self.day,
                &self.accessed,
                &self.doi,
                &self.number,
                &self.genre,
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
        out.push_str(&self.contributors(old));
        let [container, publisher, number, genre] = usual_names(kind);
        // A value stays in the element it was read from while the type is the
        // same.
        let own = |usual: &'static str, all: &[&'static str]| {
            old.filter(|n| field(*n, "SourceType") == kind)
                .and_then(|n| held(n, usual, all))
                .unwrap_or(usual)
        };
        let mut day = self.accessed.splitn(3, '-');
        let [year_read, month_read, day_read] = [(); 3].map(|()| day.next().unwrap_or(""));
        let values: [(&str, &str); 18] = [
            ("Title", self.title.as_str()),
            ("Year", &self.year),
            ("Month", &self.month),
            ("Day", &self.day),
            ("City", &self.city),
            (own(publisher, &PUBLISHERS), &self.publisher),
            (own(container, &CONTAINERS), &self.journal),
            ("Volume", &self.volume),
            ("Issue", &self.issue),
            ("Edition", &self.edition),
            ("Pages", &self.pages),
            (own(number, &NUMBERS), &self.number),
            (own(genre, &GENRES), &self.genre),
            ("YearAccessed", year_read),
            ("MonthAccessed", month_read),
            ("DayAccessed", day_read),
            ("URL", &self.url),
            ("DOI", &self.doi),
        ];
        for (k, v) in values {
            if !v.is_empty() {
                write!(out, "<b:{k}>{}</b:{k}>", escaped(v)).unwrap();
            }
        }
        if let Some(n) = old {
            // The elements these values were read from.
            let [container, publisher, number, genre] = usual_names(&field(n, "SourceType"));
            let read = [
                held(n, container, &CONTAINERS),
                held(n, publisher, &PUBLISHERS),
                held(n, number, &NUMBERS),
                held(n, genre, &GENRES),
            ];
            for extra in n.children().filter(|c| {
                let k = name(*c);
                c.is_element()
                    && !matches!(k, "Tag" | "SourceType" | "Guid" | "Author")
                    && !values.iter().any(|(own, _)| *own == k)
                    && !read.contains(&Some(k))
            }) {
                out.push_str(contents(extra));
            }
        }
        out + "</b:Source>"
    }
    /// The people of a source. Middle names, corporate authors and other roles
    /// stay as the file has them.
    fn contributors(&self, old: Option<Node<'_>>) -> String {
        let before = old.map(Self::read).unwrap_or_default();
        let kept = old.and_then(|n| find(n, "Author"));
        if let Some(kept) = kept {
            if before.author == self.author && before.editor == self.editor {
                return contents(kept).to_owned();
            }
        }
        let mut out = String::new();
        for (role, now, then) in [
            ("Author", &self.author, &before.author),
            ("Editor", &self.editor, &before.editor),
        ] {
            if let Some(same) = kept.filter(|_| now == then).and_then(|n| find(n, role)) {
                out.push_str(contents(same));
                continue;
            }
            if now.is_empty() {
                continue;
            }
            write!(out, "<b:{role}><b:NameList>").unwrap();
            for (last, first) in names(now) {
                write!(
                    out,
                    "<b:Person><b:Last>{}</b:Last><b:First>{}</b:First></b:Person>",
                    escaped(last),
                    escaped(first)
                )
                .unwrap();
            }
            write!(out, "</b:NameList></b:{role}>").unwrap();
        }
        for other in kept.into_iter().flat_map(|n| n.children()) {
            if other.is_element() && !matches!(name(other), "Author" | "Editor") {
                out.push_str(contents(other));
            }
        }
        if out.is_empty() {
            out
        } else {
            format!("<b:Author>{out}</b:Author>")
        }
    }
    /// What this source looks like in a style, in the text and in the list,
    /// for somebody who is writing it down.
    pub fn preview(&self, style: CitationStyle, index: usize) -> (String, String) {
        let listed = self.entry(style, index).replace(ITALIC, "");
        (self.citation(style, index), listed)
    }
    pub(super) fn arabic(&self) -> bool {
        self.author
            .chars()
            .chain(self.title.chars())
            .find(|c| c.is_alphabetic())
            .is_some_and(crate::is_arabic)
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
            tracing::info!(count = sources.len(), ?style, "saved the source list");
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
                "techreport" | "phdthesis" | "mastersthesis" | "thesis" | "report" => "Report",
                "online" | "electronic" | "www" => "InternetSite",
                "patent" => "Patent",
                _ => "Misc",
            }
            .into(),
            genre: match kind.as_str() {
                "phdthesis" | "thesis" => "Doctoral dissertation",
                "mastersthesis" => "Master’s thesis",
                "standard" => SourceKind::STANDARD,
                _ => "",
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
                "journal" | "journaltitle" | "booktitle" | "organization" => source.journal = value,
                "volume" => source.volume = value,
                // The number of an article is its issue.
                "number" if kind == "article" => source.issue = value,
                "number" => source.number = value,
                "issue" => source.issue = value,
                "editor" => source.editor = value,
                "edition" => source.edition = value,
                "address" | "location" => source.city = value,
                "month" => source.month = value,
                "day" => source.day = value,
                "type" if matches!(kind.as_str(), "thesis" | "phdthesis" | "mastersthesis") => {
                    source.genre = value
                }
                "urldate" => source.accessed = value,
                "pages" => source.pages = value.replace("--", "–"),
                "url" => source.url = value,
                "doi" => source.doi = value,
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
    tracing::info!(count = entries.len(), "read sources from BibTeX");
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
