// SPDX-License-Identifier: MPL-2.0
//! Field codes remain executable by Word. Only the cached results are evaluated
//! here. Index and authority marks have no visible placeholder in the text.
use super::*;
use crate::parse::{field_tokens, Token};
use bibliography::{key, ITALIC};
use std::collections::BTreeSet;
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    Bibliography,
    Index(u8),
    Authorities,
}
impl Listing {
    fn instruction(self) -> Result<String> {
        Ok(match self {
            Self::Bibliography => "BIBLIOGRAPHY".into(),
            Self::Index(n @ 1..=4) => format!(r#"INDEX \c "{n}" \h "A""#),
            Self::Index(_) => return Err(BAD),
            Self::Authorities => r"TOA \h".into(),
        })
    }
    fn same(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }
}
fn quote(value: &str) -> Result<String> {
    if value.len() > 512 || value.chars().any(char::is_control) {
        return Err(BAD);
    }
    Ok(format!(
        "\"{}\"",
        value.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}
fn begin(code: &str, hidden: bool) -> String {
    let props = if hidden {
        "<w:rPr><w:vanish/></w:rPr>"
    } else {
        ""
    };
    format!(
        r#"<w:r>{props}<w:fldChar w:fldCharType="begin"/></w:r><w:r>{props}<w:instrText xml:space="preserve"> {} </w:instrText></w:r>"#,
        escaped_text(code)
    )
}
fn escaped_text(text: &str) -> String {
    let mut out = String::new();
    escape_xml_text(text, &mut out);
    out
}
const SEP: &str = r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
fn mark(code: &str) -> String {
    format!(
        r#"{}<w:r><w:rPr><w:vanish/></w:rPr><w:fldChar w:fldCharType="end"/></w:r>"#,
        begin(code, true)
    )
}
fn run(text: &str, heading: bool, rtl: bool) -> String {
    let strong = if heading { "<w:b/><w:bCs/>" } else { "" };
    let rtl = if rtl { "<w:rtl/>" } else { "" };
    format!(
        r#"<w:r><w:rPr>{strong}{rtl}</w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
        escaped_text(text)
    )
}
fn citation(source: &Source, style: CitationStyle, index: usize) -> String {
    let locale = if source.arabic() { 1025 } else { 1033 };
    let code = format!(r"CITATION {} \l {locale}", source.tag);
    let shown = run(&source.citation(style, index), false, source.arabic());
    let field = format!("{}{SEP}{shown}{END}", begin(&code, false));
    in_style(field, style)
}
/// The field of a citation, whose result stands above the line in some styles.
fn in_style(field: String, style: CitationStyle) -> String {
    if !style.raised() {
        return field;
    }
    let result = format!("{SEP}<w:r><w:rPr>");
    let raised = format!(r#"{result}<w:vertAlign w:val="superscript"/>"#);
    field.replacen(&result, &raised, 1)
}
struct Field<'a> {
    first: Node<'a>,
    last: Node<'a>,
    code: String,
    kind: String,
    args: Vec<Token>,
}
impl<'a> Field<'a> {
    fn new(first: Node<'a>, last: Node<'a>, code: String) -> Self {
        let args = field_tokens(&code);
        let kind = match args.first() {
            Some(Token::Text(t)) => t.to_uppercase(),
            _ => String::new(),
        };
        Self {
            first,
            last,
            kind,
            args,
            code,
        }
    }
    fn arg(&self, switch: Option<char>) -> Option<&str> {
        let index = match switch {
            None => 1,
            Some(k) => {
                1 + self
                    .args
                    .iter()
                    .position(|t| matches!(t,Token::Switch(c) if *c==k))?
            }
        };
        match self.args.get(index) {
            Some(Token::Text(s)) => Some(s),
            _ => None,
        }
    }
    fn listing(&self) -> Option<Listing> {
        match self.kind.as_str() {
            "INDEX" => Some(Listing::Index(
                self.arg(Some('c'))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1)
                    .clamp(1, 4),
            )),
            "BIBLIOGRAPHY" => Some(Listing::Bibliography),
            "TOA" => Some(Listing::Authorities),
            _ => None,
        }
    }
    // The first and last marker can share runs with other text in Word.
    // Replace a complete run only when both markers own theirs exclusively.
    fn isolated(&self) -> bool {
        if name(self.first) == "fldSimple" {
            return true;
        }
        let only_marker = |n: Node<'_>| {
            let mut children = n.children().filter(|c| c.is_element() && name(*c) != "rPr");
            name(n) == "r"
                && children.next().is_some_and(|c| name(c) == "fldChar")
                && children.next().is_none()
        };
        only_marker(self.first) && only_marker(self.last)
    }
    fn update_citation(&self, text: &str, rtl: bool) -> Result<(Range<usize>, String)> {
        if self.first.parent_element() != self.last.parent_element() {
            return Err(BAD);
        }
        if self.isolated() {
            let result = run(text, false, rtl);
            return Ok((
                self.span(),
                format!("{}{SEP}{result}{END}", begin(self.code.trim(), false)),
            ));
        }
        // Preserve the part of a shared run on either side of the field.
        let marker = |n: Node<'a>, value: &str| {
            n.children()
                .find(|c| name(*c) == "fldChar" && attribute(*c, "fldCharType") == value)
                .ok_or(BAD)
        };
        let first = marker(self.first, "begin")?;
        let last = marker(self.last, "end")?;
        let range = first.range().start..last.range().end;
        let head = start_tag(contents(self.last));
        let tail = end_tag(contents(self.first));
        let props = find(self.last, "rPr").map_or("", contents);
        let code = begin(self.code.trim(), false);
        let result = run(text, false, rtl);
        Ok((
            range,
            format!("{tail}{code}{SEP}{result}{END}{head}{props}"),
        ))
    }
    fn span(&self) -> Range<usize> {
        self.first.range().start..self.last.range().end
    }
}
fn scan(root: Node<'_>) -> Result<Vec<Field<'_>>> {
    let mut found = vec![];
    let mut stack: Vec<(Node<'_>, String, bool)> = vec![];
    for n in root
        .descendants()
        .filter(|n| matches!(name(*n), "fldSimple" | "fldChar" | "instrText"))
    {
        if n.ancestors().any(|a| matches!(name(a), "del" | "moveFrom")) {
            continue;
        }
        match name(n) {
            "fldSimple" if stack.is_empty() => {
                found.push(Field::new(n, n, attribute(n, "instr").into()))
            }
            "instrText" => {
                if let Some((_, s, false)) = stack.last_mut() {
                    s.push_str(n.text().unwrap_or_default());
                    if s.len() > 4096 {
                        return Err(BAD);
                    }
                }
            }
            "fldChar" => match attribute(n, "fldCharType") {
                "begin" => stack.push((n.parent_element().ok_or(BAD)?, String::new(), false)),
                "separate" => {
                    if let Some((_, _, flag)) = stack.last_mut() {
                        *flag = true;
                    }
                }
                "end" => {
                    if let Some((first, code, _)) = stack.pop() {
                        if stack.is_empty() {
                            found.push(Field::new(first, n.parent_element().ok_or(BAD)?, code));
                        }
                    }
                }
                _ => (),
            },
            _ => (),
        }
    }
    Ok(found)
}

type Pages = BTreeSet<usize>;
#[derive(Default)]
struct Marks {
    index: BTreeMap<(String, String, String), Pages>,
    legal: BTreeMap<(u8, String), Pages>,
    cited: HashMap<String, usize>,
}
impl Marks {
    fn collect(pkg: &Package<'_>, fields: &[Field<'_>]) -> Result<Self> {
        let mut out = Self::default();
        let mut pages = vec![];
        if fields
            .iter()
            .any(|f| matches!(f.kind.as_str(), "XE" | "TA"))
        {
            let (doc, trace) = parse_traced(pkg.bytes)?;
            let mut layout = crate::DocumentLayout::new(&doc, true)?;
            layout.ensure_all(&doc)?;
            // Trace positions, including zero-width XE/TA, survive paragraph
            // wrapping and explicit page breaks within the same w:p.
            for u in &trace.units {
                let mut block = u.blocks.start;
                let mut offset = 0;
                let page = layout
                    .find_first_line_of_block(block)
                    .map_or(1, |v| v.0 + 1);
                pages.push((u.range.start, page));
                let first = trace.leaves.partition_point(|v| v.at < u.range.start);
                for leaf in trace.leaves[first..]
                    .iter()
                    .take_while(|v| v.at < u.range.end)
                {
                    if leaf.text == "\u{c}" {
                        block += usize::from(offset != 0) + 1;
                        offset = 0;
                        continue;
                    }
                    offset += leaf.text.len();
                    if let Some((p, _)) =
                        layout.find_line_for_cursor(block, None, offset.saturating_sub(1))
                    {
                        pages.push((leaf.at, p + 1));
                    }
                }
            }
        }
        for f in fields {
            let at = pages.partition_point(|(at, _)| *at <= f.first.range().start);
            let page = pages.get(at.saturating_sub(1)).map_or(1, |p| p.1);
            match f.kind.as_str() {
                "CITATION" => {
                    if let Some(tag) = f.arg(None) {
                        let next = out.cited.len() + 1;
                        out.cited.entry(tag.to_lowercase()).or_insert(next);
                    }
                }
                "XE" => {
                    if let Some(term) = f.arg(None) {
                        let (word, sub) = term.split_once(':').unwrap_or((term, ""));
                        let cross = f.arg(Some('t')).unwrap_or_default();
                        out.index
                            .entry((word.into(), sub.into(), cross.into()))
                            .or_default()
                            .insert(page);
                    }
                }
                "TA" => {
                    if let Some(term) = f.arg(Some('l')).or_else(|| f.arg(Some('s'))) {
                        let category = f.arg(Some('c')).and_then(|v| v.parse().ok()).unwrap_or(1);
                        out.legal
                            .entry((category, term.into()))
                            .or_default()
                            .insert(page);
                    }
                }
                _ => (),
            }
        }
        Ok(out)
    }
}
fn numbers(pages: &Pages, ar: bool) -> String {
    pages
        .iter()
        .map(|i| crate::parse::number(*i, if ar { "hindiNumbers" } else { "decimal" }))
        .collect::<Vec<_>>()
        .join(if ar { "، " } else { ", " })
}
struct Line(String, bool, bool);
impl Line {
    fn new(text: String, heading: bool) -> Self {
        let rtl = text
            .chars()
            .find(|c| c.is_alphabetic())
            .is_some_and(crate::is_arabic);
        Self(text, heading, rtl)
    }
}
fn lines(
    list: Listing,
    marks: &Marks,
    sources: &[Source],
    style: CitationStyle,
    arabic: bool,
    category: Option<u8>,
) -> Vec<Line> {
    let mut out = vec![];
    match list {
        Listing::Bibliography => {
            let heading = match (style, arabic) {
                (CitationStyle::Mla, true) => "الأعمال المستشهد بها",
                (_, true) => "المراجع",
                (CitationStyle::Mla, false) => "Works Cited",
                (CitationStyle::Chicago, false) => "Bibliography",
                _ => "References",
            };
            out.push(Line::new(heading.into(), true));
            let mut refs: Vec<_> = sources
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    let number = if marks.cited.is_empty() {
                        i + 1
                    } else {
                        *marks.cited.get(&s.tag.to_lowercase())?
                    };
                    Some((number, s))
                })
                .collect();
            if style.numbered() {
                refs.sort_by_key(|v| v.0);
            } else {
                refs.sort_by_cached_key(|(_, s)| (key(&s.author), key(&s.year), key(&s.title)));
            }
            for (number, s) in refs {
                out.push(Line(s.entry(style, number), false, s.arabic()));
            }
        }
        Listing::Index(_) => {
            let mut entries: Vec<_> = marks.index.iter().collect();
            entries.sort_by_cached_key(|((word, sub, _), _)| (key(word), key(sub)));
            let mut heading = String::new();
            let mut previous = "";
            for ((word, sub, cross), pages) in entries {
                let letter = key(word)
                    .chars()
                    .find(|c| c.is_alphabetic())
                    .unwrap_or('#')
                    .to_uppercase()
                    .to_string();
                if letter != heading {
                    heading = letter;
                    out.push(Line::new(heading.clone(), true));
                }
                if !sub.is_empty() && previous != word {
                    out.push(Line::new(word.clone(), false));
                }
                let label = if sub.is_empty() {
                    word.clone()
                } else {
                    format!("    {sub}")
                };
                let result = if cross.is_empty() {
                    numbers(pages, word.chars().any(crate::is_arabic))
                } else {
                    cross.clone()
                };
                out.push(Line::new(format!("{label}    {result}"), false));
                previous = word;
            }
        }
        Listing::Authorities => {
            let mut entries: Vec<_> = marks.legal.iter().collect();
            entries.sort_by_cached_key(|((cat, title), _)| (*cat, key(title)));
            let mut prev = None;
            for ((cat, title), pages) in entries {
                if category.is_some_and(|c| c != *cat) {
                    continue;
                }
                if prev != Some(*cat) {
                    let (en, ar) = match cat {
                        1 => ("Cases", "القضايا"),
                        2 => ("Statutes", "التشريعات"),
                        4 => ("Rules", "القواعد"),
                        5 => ("Treatises", "المؤلفات القانونية"),
                        6 => ("Regulations", "اللوائح"),
                        7 => ("Constitutional provisions", "النصوص الدستورية"),
                        _ => ("Other authorities", "مراجع أخرى"),
                    };
                    out.push(Line::new(if arabic { ar } else { en }.into(), true));
                    prev = Some(*cat);
                }
                out.push(Line::new(
                    format!(
                        "{title}    {}",
                        numbers(pages, title.chars().any(crate::is_arabic))
                    ),
                    false,
                ));
            }
        }
    }
    if out.is_empty() {
        out.push(Line::new("—".into(), false));
    }
    out
}
fn section(s: &Section, columns: u8) -> String {
    let [top, right, bottom, left] = s.margins.map(|v| (v * 20.).round() as usize);
    let (w, h) = (
        (s.width * 20.).round() as usize,
        (s.height * 20.).round() as usize,
    );
    let bidi = if s.rtl == Some(true) { "<w:bidi/>" } else { "" };
    format!(
        r#"<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="{w}" w:h="{h}"/><w:pgMar w:top="{top}" w:right="{right}" w:bottom="{bottom}" w:left="{left}" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:num="{columns}" w:space="360"/>{bidi}</w:sectPr>"#
    )
}
/// The runs of a line, with the titles of works in italics.
fn line(text: &str, heading: bool, rtl: bool) -> String {
    let mut out = String::new();
    for (part, words) in text.split(ITALIC).enumerate() {
        let shown = run(words, heading, rtl);
        if part % 2 == 1 {
            out.push_str(&shown.replacen("<w:rPr>", "<w:rPr><w:i/><w:iCs/>", 1));
        } else if part == 0 || !words.is_empty() {
            out.push_str(&shown);
        }
    }
    out
}
fn block(code: &str, list: Listing, rows: &[Line], s: &Section, insert: bool) -> String {
    let mut out = String::new();
    if insert && matches!(list, Listing::Index(_)) {
        write!(
            out,
            "<w:p><w:pPr>{}</w:pPr></w:p>",
            section(s, s.columns.unwrap_or(1).min(45) as u8)
        )
        .unwrap();
    }
    for (i, Line(text, heading, rtl)) in rows.iter().enumerate() {
        out.push_str("<w:p><w:pPr>");
        if *rtl {
            out.push_str("<w:bidi/>");
        }
        if *heading {
            out.push_str(r#"<w:spacing w:before="120" w:after="60"/>"#);
        }
        if i + 1 == rows.len() {
            if let Listing::Index(columns) = list {
                out.push_str(&section(s, columns));
            }
        }
        out.push_str("</w:pPr>");
        if i == 0 {
            out.push_str(&begin(code, false));
            out.push_str(SEP);
        }
        out.push_str(&line(text, *heading, *rtl));
        if i + 1 == rows.len() {
            out.push_str(END);
        }
        out.push_str("</w:p>");
    }
    out
}

impl EditSession {
    pub fn mark_index(&mut self, pos: DocPos, word: &str, sub: &str, cross: &str) -> Result<()> {
        if word.trim().is_empty() {
            return Err(BAD);
        }
        let entry = if sub.is_empty() {
            word.into()
        } else {
            format!("{word}:{sub}")
        };
        let mut code = format!("XE {}", quote(&entry)?);
        if !cross.is_empty() {
            write!(code, " \\t {}", quote(cross)?).unwrap();
        }
        self.research(|pkg| pkg.inline(pos, mark(&code), false))
    }
    pub fn mark_authority(&mut self, pos: DocPos, title: &str, category: u8) -> Result<()> {
        if !(1..=16).contains(&category) || title.trim().is_empty() {
            return Err(BAD);
        }
        let q = quote(title)?;
        let code = format!(r#"TA \l {q} \s {q} \c {category}"#);
        self.research(|pkg| pkg.inline(pos, mark(&code), false))
    }
    pub fn cite(&mut self, pos: DocPos, tag: &str) -> Result<()> {
        self.research(|pkg| {
            let (sources, style) = bibliography::read(pkg.parts);
            let source = sources.iter().find(|s| s.tag == tag).ok_or(BIB)?;
            source.validate()?;
            let fields = scan(pkg.root)?;
            let mut tags = HashSet::new();
            let mut index = 1;
            for f in fields.iter().filter(|f| f.kind == "CITATION") {
                if let Some(used) = f.arg(None) {
                    if used == tag {
                        break;
                    }
                    if tags.insert(used) {
                        index += 1;
                    }
                }
            }
            pkg.inline(pos, citation(source, style, index), false)
        })
    }
    pub fn make_listing(&mut self, list: Listing) -> Result<()> {
        self.rebuild(Some(list))
    }
    pub fn refresh_listings(&mut self) -> Result<()> {
        self.rebuild(None)
    }
    fn rebuild(&mut self, wanted: Option<Listing>) -> Result<()> {
        let s = self.document().section.clone();
        let ar = s.rtl == Some(true);
        let requested = wanted.map(Listing::instruction).transpose()?;
        self.research(|pkg| {
            let fields = scan(pkg.root)?;
            let marks = Marks::collect(pkg, &fields)?;
            let (sources, style) = bibliography::read(pkg.parts);
            let mut inserted = false;
            let mut budget = MAX_XML_ENTRY_BYTES;
            for f in &fields {
                if f.kind == "CITATION" && wanted.is_none() {
                    let Some(tag) = f.arg(None) else { continue };
                    let Some(source) = sources.iter().find(|s| s.tag.eq_ignore_ascii_case(tag))
                    else {
                        continue;
                    };
                    let number = marks.cited[&tag.to_lowercase()];
                    // Keep Word's switches (locators, prefix, suffix and locale).
                    let (range, field) =
                        f.update_citation(&source.citation(style, number), source.arabic())?;
                    let field = in_style(field, style);
                    budget = budget.checked_sub(field.len()).ok_or("entry limit")?;
                    pkg.edits.push((range, field));
                    continue;
                }
                let Some(existing) = f.listing() else {
                    continue;
                };
                if wanted.is_some_and(|w| !existing.same(w)) {
                    continue;
                }
                if !f.isolated() {
                    return Err(BAD);
                }
                let list = wanted.unwrap_or(existing);
                let code = requested.as_deref().unwrap_or(f.code.trim());
                let rows = lines(
                    list,
                    &marks,
                    &sources,
                    style,
                    ar,
                    f.arg(Some('c')).and_then(|v| v.parse().ok()),
                );
                let first = f.first.parent_element().ok_or(BAD)?;
                let last = f.last.parent_element().ok_or(BAD)?;
                let whole = name(first) == "p"
                    && name(last) == "p"
                    && first.parent_element() == last.parent_element()
                    && first
                        .children()
                        .find(|c| c.is_element() && name(*c) != "pPr")
                        == Some(f.first)
                    && last.children().rfind(|c| c.is_element()) == Some(f.last);
                let (range, next) = if whole {
                    (
                        first.range().start..last.range().end,
                        block(code, list, &rows, &s, false),
                    )
                } else if first == last {
                    let result = rows
                        .iter()
                        .map(|Line(t, b, r)| line(t, *b, *r))
                        .collect::<Vec<_>>()
                        .join("<w:r><w:br/></w:r>");
                    (
                        f.span(),
                        format!("{}{SEP}{result}{END}", begin(code, false)),
                    )
                } else {
                    return Err(BAD);
                };
                budget = budget.checked_sub(next.len()).ok_or("entry limit")?;
                pkg.edits.push((range, next));
                inserted = true;
            }
            if let (Some(list), Some(code), false) = (wanted, requested, inserted) {
                let body = pkg.body()?;
                let at = find(body, "sectPr").map_or(close(body)?, |n| n.range().start);
                let rows = lines(list, &marks, &sources, style, ar, None);
                pkg.edits
                    .push((at..at, block(&code, list, &rows, &s, true)));
            }
            Ok(())
        })
    }
}

#[test]
fn refresh_preserves_surrounding_text_in_shared_word_runs() {
    let input = r#"<w:p xmlns:w="urn:word"><w:r><w:t>prefix</w:t><w:fldChar w:fldCharType="begin"/><w:instrText>CITATION tag \l 1033</w:instrText><w:fldChar w:fldCharType="separate"/><w:t>old</w:t><w:fldChar w:fldCharType="end"/><w:t>suffix</w:t></w:r></w:p>"#;
    let tree = xml(input.as_bytes()).unwrap();
    let fields = scan(tree.root_element()).unwrap();
    let updated = checked(
        input,
        vec![fields[0].update_citation("new", false).unwrap()],
    )
    .unwrap();
    let doc = xml(updated.as_bytes()).unwrap();
    let text = doc
        .descendants()
        .filter(|n| name(*n) == "t")
        .filter_map(|n| n.text())
        .collect::<String>();
    assert_eq!(text, "prefixnewsuffix");
    assert!(updated.contains(r"CITATION tag \l 1033"));
}
