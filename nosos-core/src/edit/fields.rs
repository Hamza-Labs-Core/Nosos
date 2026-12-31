// SPDX-License-Identifier: MPL-2.0
//! Explicit field evaluation. Never execute a field or follow an external link.
use super::*;
use crate::{layout::PageReferences, DocumentLayout};
use chrono::{Datelike, Local, NaiveDate};
use std::collections::HashMap;

const INVALID: &str = "unsupported or unresolved document field";

fn date(d: NaiveDate, hijri: bool, ar: bool) -> String {
    const MONTHS: [&str; 12] = [
        "يناير",
        "فبراير",
        "مارس",
        "أبريل",
        "مايو",
        "يونيو",
        "يوليو",
        "أغسطس",
        "سبتمبر",
        "أكتوبر",
        "نوفمبر",
        "ديسمبر",
    ];
    const LUNAR: [&str; 12] = [
        "محرم",
        "صفر",
        "ربيع الأول",
        "ربيع الآخر",
        "جمادى الأولى",
        "جمادى الآخرة",
        "رجب",
        "شعبان",
        "رمضان",
        "شوال",
        "ذو القعدة",
        "ذو الحجة",
    ];
    if hijri {
        // Tabular Islamic civil calendar. Day zero is 16 July 622 Julian.
        let days = d.num_days_from_ce() - 227015;
        let y = (30 * days + 10646).div_euclid(10631);
        let mut day = days - 354 * (y - 1) - (3 + 11 * y).div_euclid(30);
        let mut m = 0;
        while m < 11 && day >= 30 - m % 2 {
            day -= 30 - m % 2;
            m += 1;
        }
        return digits(&format!("{} {} {y} هـ", day + 1, LUNAR[m as usize]), ar);
    }
    if ar {
        digits(
            &format!("{} {} {}", d.day(), MONTHS[d.month0() as usize], d.year()),
            true,
        )
    } else {
        d.format("%d %B %Y").to_string()
    }
}

pub(crate) fn tokens(code: &str) -> Option<Vec<String>> {
    let mut it = code.chars().peekable();
    let mut args = vec![];
    while let Some(c) = it.next() {
        if c.is_whitespace() {
            continue;
        }
        let mut arg = String::new();
        if c == '"' {
            loop {
                let ch = it.next()?;
                if ch == '"' {
                    break;
                }
                arg.push(ch)
            }
        } else {
            arg.push(c);
            while it.peek().is_some_and(|c| !c.is_whitespace()) {
                arg.push(it.next()?)
            }
        }
        args.push(arg);
    }
    Some(args)
}

struct Context<'a> {
    doc: &'a Document,
    file: &'a str,
    ar: bool,
    now: chrono::DateTime<Local>,
    sequence: HashMap<String, i64>,
    references: HashMap<String, usize>,
    styles: HashMap<String, usize>,
    /// What the field shows now, for its digits.
    previous: String,
    /// The pages, once a field asks for the number of one.
    pages: Option<Option<DocumentLayout>>,
    places: Option<PageReferences>,
}
impl<'a> Context<'a> {
    fn new(doc: &'a Document, file: &'a str, ar: bool) -> Self {
        let mut references = HashMap::new();
        let mut sources = HashMap::new();
        for (i, b) in doc.blocks.iter().enumerate() {
            if let Block::Paragraph(p) = b {
                sources.insert(p.format.source, i);
                for m in p
                    .format
                    .anchors
                    .iter()
                    .flat_map(|v| v.iter())
                    .filter(|m| m.start != Some(false))
                {
                    references.insert(m.name.to_lowercase(), i);
                }
                for name in p.format.bookmarks.as_deref().unwrap_or_default() {
                    references.insert(name.to_lowercase(), i);
                }
            }
        }
        for (name, source) in &doc.bookmarks {
            if doc.inline_names.contains(&name.to_lowercase()) {
                continue;
            }
            if let Some(i) = sources.get(source) {
                references.insert(name.to_lowercase(), *i);
            }
        }
        Self {
            doc,
            file,
            ar,
            now: Local::now(),
            sequence: HashMap::new(),
            references,
            styles: HashMap::new(),
            previous: String::new(),
            pages: None,
            places: None,
        }
    }
    /// The number of the page of a bookmark, on the pages as they are now.
    fn page(&mut self, code: &str) -> Option<String> {
        let doc = self.doc;
        let places = self.places.get_or_insert_with(|| PageReferences::new(doc));
        if !places.knows(code) {
            return None;
        }
        let pages = self.pages.get_or_insert_with(|| {
            let mut layout = DocumentLayout::new(doc, true).ok()?;
            let done = layout.ensure_all(doc);
            tracing::debug!(
                pages = layout.pages().len(),
                complete = done.is_ok(),
                "laid out for page references"
            );
            done.ok().map(|()| layout)
        });
        places.text(doc, pages.as_ref()?, code, &self.previous)
    }
    fn remember(&mut self, i: usize, p: &Paragraph) {
        let id = &p.format.style_id;
        if !id.is_empty() {
            self.styles.insert(id.to_lowercase(), i);
            if let Some(name) = self.doc.styles.as_ref().and_then(|s| s.name(id)) {
                self.styles.insert(name.to_lowercase(), i);
            }
        }
    }
    fn evaluate(&mut self, code: &str) -> Option<String> {
        let args = tokens(code)?;
        let key = args.first()?.to_ascii_uppercase();
        let arg = || args.get(1).map(|s| s.to_lowercase());
        let rtl = self.ar || args.iter().any(|s| s.eq_ignore_ascii_case("\\h"));
        let result = match key.as_str() {
            "DATE" => date(
                self.now.date_naive(),
                args.iter().any(|s| s.eq_ignore_ascii_case("\\h")),
                rtl,
            ),
            "TIME" => digits(&self.now.format("%H:%M").to_string(), rtl),
            "FILENAME" => self.file.to_owned(),
            "AUTHOR" => self
                .doc
                .field_properties
                .get("author")
                .cloned()
                .unwrap_or_else(|| author().to_string()),
            "TITLE" | "SUBJECT" | "KEYWORDS" | "COMMENTS" | "DOCPROPERTY" => {
                let name = if key == "DOCPROPERTY" {
                    arg()?
                } else {
                    key.to_lowercase()
                };
                self.doc
                    .field_properties
                    .get(&name)
                    .cloned()
                    .unwrap_or_default()
            }
            "SEQ" => {
                let n = self.sequence.entry(arg()?).or_default();
                match args.get(2).map(|v| v.to_ascii_lowercase()).as_deref() {
                    Some("\\r") => *n = args.get(3)?.parse().ok()?,
                    Some("\\c") => (),
                    _ => *n = n.checked_add(1)?,
                }
                digits(&n.to_string(), self.ar)
            }
            "REF" | "STYLEREF" => {
                let index = if key == "REF" {
                    self.references.get(&arg()?)?
                } else {
                    self.styles.get(&arg()?)?
                };
                let Block::Paragraph(p) = self.doc.blocks.get(*index)? else {
                    return None;
                };
                let mut text = String::new();
                let bounds = if key == "REF" {
                    self.doc.bookmark_runs.get(&arg()?)
                } else {
                    None
                };
                for r in &p.runs {
                    if bounds
                        .is_some_and(|&(start, end)| r.format.run <= start || r.format.run > end)
                    {
                        continue;
                    }
                    if text.len() + r.text.len() > 4096 {
                        return None;
                    }
                    text.push_str(&r.text);
                }
                text
            }
            "PAGEREF" => self.page(code)?,
            "IF" => {
                let a = args.get(1)?;
                let b = args.get(3)?;
                let cmp = match (a.parse::<i64>(), b.parse::<i64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    _ => a.to_lowercase().cmp(&b.to_lowercase()),
                };
                let yes = match args.get(2)?.as_str() {
                    "=" => cmp.is_eq(),
                    "<>" => !cmp.is_eq(),
                    "<" => cmp.is_lt(),
                    ">" => cmp.is_gt(),
                    "<=" => cmp.is_le(),
                    ">=" => cmp.is_ge(),
                    _ => return None,
                };
                args.get(if yes { 4 } else { 5 })?.clone()
            }
            _ => return None,
        };
        if result.len() > 4096 || result.chars().any(char::is_control) {
            return None;
        }
        Some(if result.is_empty() {
            "\u{200b}".into()
        } else {
            result
        })
    }
}

fn is_sequence(code: &str) -> bool {
    code.split_whitespace()
        .next()
        .is_some_and(|k| k.eq_ignore_ascii_case("SEQ"))
}

pub(crate) fn groups(p: &Paragraph) -> impl Iterator<Item = &[Run]> {
    p.runs.chunk_by(|a, b| {
        let (a, b) = (&a.format, &b.format);
        a.field_code.is_some()
            && a.field_code == b.field_code
            && a.object == b.object
            && a.control == b.control
            && a.complex_field == b.complex_field
    })
}

fn selected(range: DocRange, block: usize, start: usize, end: usize) -> bool {
    let (a, b) = range.ordered();
    let (left, right) = (DocPos::new(block, start), DocPos::new(block, end));
    if a == b {
        left <= a && a <= right
    } else {
        left < b && a < right
    }
}

impl EditSession {
    pub fn field_code(&self, range: DocRange) -> Option<String> {
        for (i, block) in self.doc.blocks.iter().enumerate() {
            let Block::Paragraph(p) = block else { continue };
            let mut at = 0;
            for group in groups(p) {
                let start = at;
                at += group.iter().map(|r| r.text.len()).sum::<usize>();
                if selected(range, i, start, at) {
                    let format = &group[0].format;
                    if let Some(code) = &format.field_code {
                        return Some(code.to_string());
                    }
                    if let Some(kind) = format.field {
                        return Some(
                            match kind {
                                crate::PageField::Page => "PAGE",
                                crate::PageField::NumPages => "NUMPAGES",
                                crate::PageField::SectionPages => "SECTIONPAGES",
                            }
                            .into(),
                        );
                    }
                }
            }
        }
        None
    }

    pub fn insert_document_field(
        &mut self,
        pos: DocPos,
        code: &str,
        file: &str,
        ar: bool,
    ) -> Result<DocPos> {
        let code = code.trim();
        if code.len() > 4096 || code.chars().any(char::is_control) {
            return Err(INVALID);
        }
        let mut ctx = Context::new(&self.doc, file, ar);
        for (i, block) in self
            .doc
            .blocks
            .iter()
            .enumerate()
            .take(pos.block.saturating_add(1))
        {
            let Block::Paragraph(p) = block else { continue };
            if i < pos.block {
                ctx.remember(i, p);
            }
            let mut at = 0;
            for group in groups(p) {
                at += group.iter().map(|r| r.text.len()).sum::<usize>();
                if i == pos.block && at > pos.offset {
                    break;
                }
                if let Some(prev) = group[0]
                    .format
                    .field_code
                    .as_deref()
                    .filter(|s| is_sequence(s))
                {
                    ctx.evaluate(prev);
                }
            }
        }
        ctx.previous = digits("1", ar);
        let result = ctx.evaluate(code).ok_or(INVALID)?;
        self.insert_cached_field(pos, None, Some(code.into()), &result)
    }

    /// One undo record for the whole selection. Preserve original run identities
    /// so package patching keeps complex instructions and their enclosing markup.
    pub fn update_fields(&mut self, range: DocRange, file: &str, ar: bool) -> Result<DocRange> {
        self.ensure_editable()?;
        let mut ctx = Context::new(&self.doc, file, ar);
        let mut fresh = vec![];
        let (mut bytes, mut words) = (self.text_bytes, self.word_count);
        let mut adjusted = range;
        let mut caret_found = false;
        for (i, block) in self.doc.blocks.iter().enumerate() {
            let Block::Paragraph(p) = block else { continue };
            let mut changes = vec![];
            let mut size = paragraph_text_bytes(p);
            let mut at = 0;
            let mut index = 0;
            for group in groups(p) {
                let start = at;
                let first = index;
                index += group.len();
                at += group.iter().map(|r| r.text.len()).sum::<usize>();
                let Some(code) = &group[0].format.field_code else {
                    continue;
                };
                let chosen = !caret_found && selected(range, i, start, at);
                caret_found |= chosen && range.is_collapsed();
                if !chosen && !is_sequence(code) {
                    continue;
                }
                ctx.previous = group.iter().map(|r| r.text.as_str()).collect();
                let Some(result) = ctx.evaluate(code) else {
                    continue;
                };
                if !chosen || group.iter().any(|r| r.picture.is_some()) || ctx.previous == result {
                    continue;
                }
                size = size - (at - start) + result.len();
                if size > MAX_PARAGRAPH_BYTES {
                    return Err("inserted text exceeds size limit");
                }
                changes.push((first..index, start..at, result));
            }
            ctx.remember(i, p);
            if changes.is_empty() {
                continue;
            }
            let mut next = (**p).clone();
            for (runs, span, result) in changes.into_iter().rev() {
                for pos in [&mut adjusted.anchor, &mut adjusted.focus] {
                    if pos.block == i && pos.offset > span.start {
                        pos.offset = pos.offset.max(span.end) - span.len() + result.len();
                    }
                }
                bytes = bytes - span.len() + result.len();
                if bytes > MAX_DOC_BYTES {
                    return Err("inserted text exceeds size limit");
                }
                cut_graphics(&mut next, span, result.len(), true);
                let mut run = next.runs[runs.start].clone();
                run.text = result;
                run.format.stands_in = true;
                next.runs.splice(runs, [run]);
            }
            words = words.saturating_sub(paragraph_word_count(p)) + paragraph_word_count(&next);
            fresh.push(((i, None), next));
        }
        if !fresh.is_empty() {
            self.put_paragraphs(fresh, bytes, words);
        }
        Ok(adjusted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arabic_calendars() {
        let day = NaiveDate::from_ymd_opt(2024, 7, 8).unwrap();
        assert_eq!(date(day, true, true), "١ محرم ١٤٤٦ هـ");
        assert_eq!(date(day, false, true), "٨ يوليو ٢٠٢٤");
    }
    #[test]
    fn compare_and_preserve() {
        let mut doc = Document::default();
        doc.field_properties.insert("case id".into(), "42".into());
        let mut ctx = Context::new(&doc, "", false);
        assert_eq!(
            ctx.evaluate(r#"DOCPROPERTY "Case ID""#).as_deref(),
            Some("42")
        );
        assert_eq!(
            ctx.evaluate(r#"IF 10 > 2 "yes indeed" "no""#).as_deref(),
            Some("yes indeed")
        );
        assert_eq!(ctx.evaluate("DDE external"), None);
        assert_eq!(ctx.evaluate("REF missing"), None);
    }
}
