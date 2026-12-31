// SPDX-License-Identifier: MPL-2.0
//! Markdown out of a document. A document that came from a Markdown file
//! takes from it, word for word, each part that was not edited.
use super::{
    build, format, inline,
    inline::{is_sign, Looks, ABOVE, BELOW, BOLD, ITALIC, STRIKE, UNDERLINE},
    is_code_font, role_named, Role, LOOSE, RAW_TEXT,
};
use crate::{
    drawing, edit::list_kind, write::is_safe_external_link, Block, Cell, Change, Document,
    Paragraph, Result, Run, Script,
};
use base64::Engine as _;
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    sync::Arc,
};

/// The marks before and after text with a look, in the order of the looks.
const MARKS: [(&str, &str); 6] = [
    ("**", "**"),
    ("*", "*"),
    ("~~", "~~"),
    ("<u>", "</u>"),
    ("<sup>", "</sup>"),
    ("<sub>", "</sub>"),
];
/// A line end in text that is kept as it is. No document holds it.
const SOFT: char = '\u{1}';
/// The end of a line in a paragraph, and in the cell of a table.
const BREAK: &str = "\\\n";
const TAG: &str = "<br>";

/// The document as a Markdown file.
pub fn write_markdown(doc: &Document) -> Result<Vec<u8>> {
    if doc.incomplete() {
        return Err("refusing to serialize truncated document");
    }
    let parts = parts(doc);
    let mut text = join(&parts);
    let mut kept = false;
    let file = doc.text_file.as_deref();
    if let Some(source) = file.and_then(|f| f.source.as_ref()) {
        match restored(&parts, &text, source.bytes()) {
            Restored::Same => {
                tracing::info!(parts = parts.len(), "wrote an unchanged Markdown file");
                return Ok(source.bytes().to_vec());
            }
            Restored::Text(own) => {
                text = own;
                kept = true
            }
            Restored::Nothing => (),
        }
    }
    tracing::info!(
        parts = parts.len(),
        bytes = text.len(),
        kept,
        "wrote a Markdown file"
    );
    Ok(file.cloned().unwrap_or_default().encode(&text))
}

/// A block of the file, and the blocks of the document in it.
struct Part {
    blocks: Range<usize>,
    text: String,
}

fn join(parts: &[Part]) -> String {
    let mut out = String::new();
    for part in parts {
        if !out.is_empty() {
            out.push_str("\n\n")
        }
        out.push_str(&part.text)
    }
    if !out.is_empty() {
        out.push('\n')
    }
    out
}

enum Restored {
    /// Nothing was edited.
    Same,
    Text(String),
    /// The old text does not fit any more.
    Nothing,
}

/// The old text with the parts in it that were edited, and with what the
/// document does not show, such as the addresses that links name.
fn restored(parts: &[Part], fresh: &str, source: &[u8]) -> Restored {
    let Ok((old, _)) = format::decode(source) else {
        return Restored::Nothing;
    };
    let Ok((doc, places)) = build(&old) else {
        return Restored::Nothing;
    };
    let old_parts = self::parts(&doc);
    // One block here can be several there, and the other way around.
    let mut groups: Vec<(Range<usize>, String)> = vec![];
    let mut texts = old_parts.iter().peekable();
    let mut places = places.into_iter().peekable();
    while let Some((mut bytes, mut blocks)) = places.next() {
        let mut own: Vec<&str> = vec![];
        loop {
            if let Some(text) = texts.next_if(|t| t.blocks.start < blocks.end) {
                blocks.end = blocks.end.max(text.blocks.end);
                own.push(&text.text)
            } else if let Some((more, place)) = places.next_if(|(_, b)| b.start < blocks.end) {
                bytes.end = more.end;
                blocks.end = blocks.end.max(place.end)
            } else {
                break;
            }
        }
        // One that shows nothing counts as the space between two others.
        if !own.is_empty() {
            groups.push((bytes, own.join("\n\n")))
        }
    }
    let matched = matches(parts, &groups);
    if parts.len() == groups.len() && matched.iter().enumerate().all(|(i, m)| *m == Some(i)) {
        return Restored::Same;
    }
    // The text between the groups, before the first and after the last.
    let gap = |i: usize| {
        let start = i.checked_sub(1).map_or(0, |i| groups[i].0.end);
        let end = groups.get(i).map_or(old.len(), |g| g.0.start);
        &old[start..end]
    };
    // The next group that is still there, for each part.
    let mut coming = vec![groups.len(); parts.len()];
    let mut later = groups.len();
    for (coming, own) in coming.iter_mut().zip(&matched).rev() {
        later = own.unwrap_or(later);
        *coming = later
    }
    let mut out = String::new();
    let mut next = 0;
    let mut follows = true;
    for (i, part) in parts.iter().enumerate() {
        // An edited part takes the place of the one it was.
        let own = matched[i].or_else(|| (next < coming[i]).then_some(next));
        let same = matched[i].is_some();
        let space = own.filter(|own| *own == next).map(gap);
        match space {
            Some(space) if i == 0 || follows && same || space.matches('\n').count() > 1 => {
                out.push_str(space)
            }
            _ => {
                let between = next..own.map_or(next, |own| own + 1);
                for space in between.map(gap).filter(|s| !s.trim().is_empty()) {
                    blank(&mut out);
                    out.push_str(space.trim_matches('\n'))
                }
                blank(&mut out)
            }
        }
        match own {
            Some(own) if same => out.push_str(&old[groups[own].0.clone()]),
            _ => out.push_str(&part.text),
        }
        next = own.map_or(next, |own| own + 1);
        follows = same
    }
    if next == groups.len() {
        out.push_str(gap(next))
    } else {
        for space in (next..=groups.len()).map(gap) {
            if !space.trim().is_empty() {
                blank(&mut out);
                out.push_str(space.trim_matches('\n'))
            }
        }
        if !out.is_empty() {
            out.push('\n')
        }
    }
    // It has to say the same as the text that was written anew.
    let says = |text: &str| build(text).map(|(doc, _)| join(&self::parts(&doc)));
    match (says(&out), says(fresh)) {
        (Ok(own), Ok(anew)) if own == anew => Restored::Text(out),
        _ => {
            tracing::warn!("the Markdown file is written anew");
            Restored::Nothing
        }
    }
}

/// End the text with one blank line, if there is any.
fn blank(out: &mut String) {
    let end = out.trim_end_matches('\n').len();
    out.truncate(end);
    if !out.is_empty() {
        out.push_str("\n\n")
    }
}

/// The old group that each part is the same as, in their order.
fn matches(parts: &[Part], groups: &[(Range<usize>, String)]) -> Vec<Option<usize>> {
    let mut out = vec![None; parts.len()];
    let most = parts.len().min(groups.len());
    let same = |a: usize, b: usize| parts[a].text == groups[b].1;
    let first = (0..most).take_while(|i| same(*i, *i)).count();
    let last = (0..most - first)
        .take_while(|i| same(parts.len() - 1 - i, groups.len() - 1 - i))
        .count();
    for (i, own) in out.iter_mut().enumerate().take(first) {
        *own = Some(i)
    }
    for i in 0..last {
        out[parts.len() - 1 - i] = Some(groups.len() - 1 - i)
    }
    let mut known: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for (i, (_, text)) in groups
        .iter()
        .enumerate()
        .take(groups.len() - last)
        .skip(first)
    {
        known.entry(text.as_str()).or_default().push_back(i)
    }
    let mut next = first;
    let middle = parts.len() - last;
    for (part, own) in parts.iter().zip(&mut out).take(middle).skip(first) {
        let Some(places) = known.get_mut(part.text.as_str()) else {
            continue;
        };
        while places.front().is_some_and(|at| *at < next) {
            places.pop_front();
        }
        if let Some(at) = places.pop_front() {
            *own = Some(at);
            next = at + 1
        }
    }
    out
}

/// A quote or an item that is open.
enum Open {
    Quote,
    Item {
        list: Arc<str>,
        level: usize,
        left: f32,
        numbered: bool,
        sign: char,
        number: usize,
        width: usize,
    },
}

/// A block to write.
struct Entry<'a> {
    blocks: Range<usize>,
    quote: usize,
    left: f32,
    item: Option<Item<'a>>,
    lines: Vec<String>,
}
struct Item<'a> {
    list: &'a Arc<str>,
    level: usize,
    number: Option<usize>,
    loose: bool,
}

struct Reader<'a> {
    doc: &'a Document,
    /// What the styles that were seen mean.
    roles: HashMap<Arc<str>, Option<(usize, Role)>>,
}

/// The parts of a document that stand alone in the file.
fn parts(doc: &Document) -> Vec<Part> {
    let mut reader = Reader {
        doc,
        roles: HashMap::new(),
    };
    let mut out: Vec<Part> = vec![];
    let mut open: Vec<Open> = vec![];
    // Whether the last line is an item, and whether it has text.
    let mut last = None;
    for entry in reader.entries() {
        let (mut keep, mut quotes) = (0, 0);
        for container in &open {
            let inside = match container {
                Open::Quote => {
                    quotes += 1;
                    quotes <= entry.quote
                }
                Open::Item { level, left, .. } => match &entry.item {
                    Some(item) => item.level > *level,
                    None => entry.left >= left - 1.,
                },
            };
            if !inside {
                break;
            }
            keep += 1
        }
        let quotes = open[..keep]
            .iter()
            .filter(|c| matches!(c, Open::Quote))
            .count();
        let mut before = open.split_off(keep).into_iter().next();
        let around: String = open.iter().map(indent).collect();
        let mut goes_on = false;
        let mut tight = false;
        let mut first = String::new();
        for _ in quotes..entry.quote {
            open.push(Open::Quote);
            first.push_str("> ");
            before = None
        }
        if let Some(item) = &entry.item {
            let numbered = item.number.is_some();
            let mut sign = if numbered { '.' } else { '-' };
            let mut number = item.number.unwrap_or(1);
            if let Some(Open::Item {
                list,
                numbered: same,
                sign: old,
                number: count,
                ..
            }) = before
            {
                // An item of another kind starts another list by itself.
                if same == numbered {
                    goes_on = list == *item.list;
                    if goes_on {
                        sign = old;
                        number = count.saturating_add(1)
                    } else {
                        // Another sign is what tells two lists apart.
                        sign = match old {
                            '.' => ')',
                            ')' => '.',
                            '-' => '*',
                            _ => '-',
                        }
                    }
                }
            }
            let number = number.min(999_999_999);
            let mark = if numbered {
                format!("{number}{sign} ")
            } else {
                format!("{sign} ")
            };
            let text = entry.lines.iter().any(|l| !l.is_empty());
            // A list right under the text of its item. Only one that starts
            // at one can stand there without a blank line.
            let under = matches!(last, Some(true)) && keep > 0 && !goes_on;
            tight = !item.loose && (goes_on || under && text && (!numbered || number == 1));
            open.push(Open::Item {
                list: item.list.clone(),
                level: item.level,
                left: entry.left,
                numbered,
                sign,
                number,
                width: mark.len(),
            });
            first.push_str(&mark);
        }
        // What follows an item without text is right under it.
        tight |= matches!(last, Some(false)) && keep > 0 && !goes_on;
        let continues = keep > 0 || goes_on;
        let rest: String = open.iter().map(indent).collect();
        let mut text = String::new();
        if continues {
            text.push('\n');
            if !tight {
                text.push_str(around.trim_end());
                text.push('\n')
            }
        }
        for (i, line) in entry.lines.iter().enumerate() {
            let start = if i == 0 {
                format!("{around}{first}")
            } else {
                text.push('\n');
                rest.clone()
            };
            if line.is_empty() {
                text.push_str(start.trim_end())
            } else {
                text.push_str(&start);
                text.push_str(line)
            }
        }
        last = entry
            .item
            .as_ref()
            .map(|_| entry.lines.iter().any(|l| !l.is_empty()));
        match out.last_mut().filter(|_| continues) {
            Some(part) => {
                part.text.push_str(&text);
                part.blocks.end = entry.blocks.end
            }
            None => out.push(Part {
                blocks: entry.blocks,
                text,
            }),
        }
    }
    out.extend(notes(doc));
    out
}

/// What stands before the lines after the first in a quote or an item.
fn indent(open: &Open) -> String {
    match open {
        Open::Quote => "> ".into(),
        Open::Item { width, .. } => " ".repeat(*width),
    }
}

/// The texts of the notes that the document has marks for.
fn notes(doc: &Document) -> Option<Part> {
    let mut lines: Vec<String> = vec![];
    let mut known: Vec<Arc<str>> = vec![];
    for p in doc.footnotes.iter().chain(&doc.endnotes) {
        let Some(id) = &p.format.note else { continue };
        // The first run is the label. A note without it was deleted, and the
        // later paragraphs of one have none.
        if !known.contains(id) && p.runs.first().is_none_or(|r| r.text.is_empty()) {
            continue;
        }
        let words = inline(doc, p.runs.iter().skip(1), false, TAG);
        if known.contains(id) {
            if !words.is_empty() {
                lines.push(String::new());
                lines.push(format!("    {words}"))
            }
        } else {
            known.push(id.clone());
            if !lines.is_empty() {
                lines.push(String::new())
            }
            lines.push(format!("[^{}]: {words}", note_name(id)))
        }
    }
    let end = doc.blocks.len();
    (!lines.is_empty()).then(|| Part {
        blocks: end..end,
        text: lines.join("\n"),
    })
}

fn note_name(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect()
}

impl<'a> Reader<'a> {
    fn entries(&mut self) -> Vec<Entry<'a>> {
        let doc = self.doc;
        let mut out: Vec<Entry<'a>> = vec![];
        let mut i = 0;
        while i < doc.blocks.len() {
            let start = i;
            i += 1;
            let mut entry = Entry {
                blocks: start..i,
                quote: 0,
                left: 0.,
                item: None,
                lines: vec![],
            };
            let p = match &doc.blocks[start] {
                Block::Break => {
                    entry.lines.push("---".into());
                    out.push(entry);
                    continue;
                }
                Block::Table(rows) => {
                    entry.lines = table(doc, rows);
                    if !entry.lines.is_empty() {
                        out.push(entry)
                    }
                    continue;
                }
                Block::Paragraph(p) => p,
            };
            let (quote, role) = self.role(p);
            entry.quote = quote;
            entry.left = p.format.indent[0];
            entry.item = item(doc, p);
            match role {
                Role::Rule if entry.item.is_none() => entry.lines.push("---".into()),
                Role::Code(_) | Role::Raw if entry.item.is_none() => {
                    let mut lines = plain(p);
                    while let Some(Block::Paragraph(next)) = doc.blocks.get(i) {
                        if next.format.style_id != p.format.style_id
                            || next.format.indent[0] != p.format.indent[0]
                            || item(doc, next).is_some()
                            || self.role(next) != (quote, role.clone())
                        {
                            break;
                        }
                        lines.extend(plain(next));
                        i += 1
                    }
                    entry.blocks.end = i;
                    entry.lines = if let Role::Code(language) = &role {
                        fenced(language, lines)
                    } else {
                        let first = lines.iter().position(|l| !l.trim().is_empty());
                        let end = lines.iter().rposition(|l| !l.trim().is_empty());
                        let (Some(first), Some(end)) = (first, end) else {
                            continue;
                        };
                        lines[first..=end].to_vec()
                    }
                }
                Role::Heading(level) => {
                    let mut words = inline(doc, own_runs(p), true, " ");
                    if words.ends_with('#') {
                        words.insert(words.len() - 1, '\\')
                    }
                    let line = format!("{} {words}", "#".repeat(usize::from(level)));
                    entry.lines.push(line.trim_end().to_owned())
                }
                _ => {
                    let words = inline(doc, own_runs(p), false, BREAK);
                    // An empty paragraph has no place between others.
                    if words.is_empty() && entry.item.is_none() {
                        continue;
                    }
                    let mut lines: Vec<String> = words.split('\n').map(str::to_owned).collect();
                    let task = [("☐", "[ ]"), ("☑", "[x]"), ("☒", "[x]")];
                    let task = task.into_iter().find_map(|(sign, mark)| {
                        let rest = lines[0].strip_prefix(sign)?;
                        (entry.item.is_some() && (rest.is_empty() || rest.starts_with(' ')))
                            .then(|| format!("{mark}{rest}"))
                    });
                    for (i, line) in lines.iter_mut().enumerate() {
                        guard(line, i == 0)
                    }
                    if let Some(task) = task {
                        lines[0] = task
                    }
                    entry.lines = lines
                }
            }
            out.push(entry)
        }
        out
    }

    /// What a paragraph is, by the name of its style or else by its look, as
    /// other programs write the same.
    fn role(&mut self, p: &Paragraph) -> (usize, Role) {
        let f = &p.format;
        let named = if f.style_id.is_empty() {
            None
        } else if let Some(known) = self.roles.get(&f.style_id) {
            known.clone()
        } else {
            let name = self.doc.styles.as_ref().and_then(|s| s.name(&f.style_id));
            let known = role_named(&spelled(name.unwrap_or(&f.style_id)));
            self.roles.insert(f.style_id.clone(), known.clone());
            known
        };
        if let Some((quote, role)) = named {
            return match f.heading {
                // A heading in a quote.
                level @ 1..=6 if role == Role::Text => (quote, Role::Heading(level)),
                _ => (quote, role),
            };
        }
        if f.heading > 0 {
            return (0, Role::Heading(f.heading.min(6)));
        }
        let Some(frame) = &f.frame else {
            return (0, Role::Text);
        };
        let [top, right, bottom, left, _] = frame.borders.map(|b| b.is_some());
        let words = || p.runs.iter().filter(|r| !r.format.generated_marker);
        if words().all(|r| r.text.is_empty()) && !left && !right && (top || bottom) {
            return (0, Role::Rule);
        }
        if frame.fill.is_some()
            && words().next().is_some()
            && words().all(|r| r.picture.is_none() && is_code_font(&r.format.font))
        {
            return (0, Role::Code(String::new()));
        }
        (
            usize::from(left != right && !top && !bottom && f.list.is_empty()),
            Role::Text,
        )
    }
}

/// The name in an ODF style, where `_20_` stands for a space.
fn spelled(name: &str) -> String {
    let mut out = String::new();
    let mut rest = name;
    while let Some(at) = rest.find('_') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let sign = rest
            .split_once('_')
            .filter(|(code, _)| (2..=4).contains(&code.len()))
            .and_then(|(code, after)| {
                Some((char::from_u32(u32::from_str_radix(code, 16).ok()?)?, after))
            });
        match sign {
            Some((c, after)) => {
                out.push(c);
                rest = after
            }
            None => out.push('_'),
        }
    }
    out + rest
}

fn item<'a>(doc: &Document, p: &'a Paragraph) -> Option<Item<'a>> {
    let numbered = match list_kind(doc, p) {
        "" => return None,
        kind => kind != "bullet",
    };
    let f = &p.format;
    Some(Item {
        list: &f.list,
        level: f.level.min(8),
        number: numbered.then(|| {
            p.runs
                .iter()
                .find(|r| r.format.generated_marker)
                .and_then(|r| number(&r.text))
                .unwrap_or(1)
        }),
        loose: f.spacing[1] == Some(LOOSE),
    })
}

/// The last number in the mark of an item, in the digits of any of the
/// scripts that the app numbers in.
fn number(mark: &str) -> Option<usize> {
    let digit = |c: char| match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        '\u{660}'..='\u{669}' => Some(c as u32 - 0x660),
        '\u{6f0}'..='\u{6f9}' => Some(c as u32 - 0x6f0),
        _ => None,
    };
    let last = mark
        .split(|c| digit(c).is_none())
        .rfind(|part| !part.is_empty())?;
    last.chars().take(9).try_fold(0, |all, c| {
        Some(all * 10 + usize::try_from(digit(c)?).ok()?)
    })
}

/// The runs that are text of the paragraph, not a mark of its list.
fn own_runs(p: &Paragraph) -> impl Iterator<Item = &Run> {
    p.runs.iter().filter(|r| !r.format.generated_marker)
}

fn shown(r: &Run) -> bool {
    !r.format.hidden && !r.format.comment_reference && r.format.change != Some(Change::Deletion)
}

/// The lines of a paragraph as they are.
fn plain(p: &Paragraph) -> Vec<String> {
    let text: String = own_runs(p)
        .filter(|r| shown(r))
        .map(crate::layout::signs)
        .collect();
    clean(&text).split('\n').map(str::to_owned).collect()
}

/// Text without the marks of objects and what no text file can hold.
fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\r' | '\u{b}' | '\u{c}' => Some('\n'),
            '\n' | '\t' => Some(c),
            '\u{fffc}' => None,
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

fn fenced(language: &str, mut lines: Vec<String>) -> Vec<String> {
    let sign = if language.contains('`') { '~' } else { '`' };
    let most = lines
        .iter()
        .map(|l| l.trim_start().chars().take_while(|c| *c == sign).count())
        .max()
        .unwrap_or(0);
    let fence = sign.to_string().repeat(most.max(2) + 1);
    lines.insert(0, format!("{fence}{language}"));
    lines.push(fence);
    lines
}

/// Keep the start of a line from reading as the start of a block.
fn guard(line: &mut String, first: bool) {
    let Some(sign) = line.chars().next() else {
        return;
    };
    if matches!(sign, ' ' | '\t') {
        let code = if sign == ' ' { "&#32;" } else { "&#9;" };
        line.replace_range(..1, code);
        return;
    }
    let text = line.trim_end();
    let ends = |rest: &str| rest.is_empty() || rest.starts_with([' ', '\t']);
    let hashes = text.bytes().take_while(|b| *b == b'#').count();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let only = |signs: &[char]| text.chars().all(|c| signs.contains(&c));
    if (1..=9).contains(&digits) {
        let rest = &text[digits..];
        if rest.starts_with(['.', ')']) && ends(&rest[1..]) {
            line.insert(digits, '\\')
        }
    } else if sign == '>'
        || (1..=6).contains(&hashes) && ends(&text[hashes..])
        || matches!(sign, '-' | '+') && ends(&text[1..])
        || only(&['=']) && !first
        || only(&['-', ' ', '\t'])
        || text == "+++"
        || !first && text.contains('-') && only(&['|', ':', '-', ' ', '\t'])
    {
        line.insert(0, '\\')
    }
}

/// The lines of a table.
fn table(doc: &Document, rows: &[Vec<Cell>]) -> Vec<String> {
    let width = |row: &Vec<Cell>| {
        row.iter()
            .map(|c| (c.column + c.span.max(1)).max(1))
            .max()
            .unwrap_or(0)
            .max(row.len())
    };
    let columns = rows.iter().map(width).max().unwrap_or(0).min(1000);
    if columns == 0 {
        return vec![];
    }
    // The side of the text of a column on the page: that of all of its cells
    // under the head, or else that of the head.
    let mut sides: Vec<Option<&str>> = vec![None; columns];
    let mut mixed = vec![false; columns];
    let mut out = vec![];
    for (at, row) in rows.iter().enumerate() {
        let mut cells = vec![String::new(); columns];
        for (place, cell) in row.iter().enumerate() {
            let place = if cell.column < columns && cell.column >= place {
                cell.column
            } else {
                place
            };
            if cell.continuation || cell.continues {
                continue;
            }
            if let Some(p) = cell.paragraphs.first() {
                let rtl = p.format.bidi.unwrap_or(p.format.rtl);
                let side = match (&*p.format.align, rtl) {
                    ("center", _) => ":---:",
                    ("physical-left", _) | ("left" | "start", false) | ("right" | "end", true) => {
                        ":---"
                    }
                    ("physical-right", _) | ("right" | "end", false) | ("left" | "start", true) => {
                        "---:"
                    }
                    _ => "---",
                };
                match sides[place] {
                    Some(known) if at > 1 => mixed[place] |= known != side,
                    _ => sides[place] = Some(side),
                }
            }
            let texts: Vec<String> = cell
                .paragraphs
                .iter()
                .map(|p| {
                    // In the head, bold goes without saying.
                    inline(doc, p.runs.iter(), at == 0, TAG)
                })
                .collect();
            cells[place] = texts.join("<br>").replace('|', "\\|").trim().to_owned()
        }
        out.push(format!("| {} |", cells.join(" | ")))
    }
    let sides: Vec<&str> = sides
        .into_iter()
        .zip(mixed)
        .map(|(side, mixed)| side.filter(|_| !mixed).unwrap_or("---"))
        .collect();
    out.insert(1, format!("| {} |", sides.join(" | ")));
    out
}

/// A piece of a line with one look.
#[derive(Clone)]
struct Piece {
    text: String,
    /// It has marks already, and they stay as they are.
    done: bool,
    looks: Looks,
    link: Option<Arc<str>>,
}

/// The text of some runs with its marks. `bold` is set where bold goes
/// without saying, and `end` is what ends a line: where there can be one line
/// only, it is a tag or a space.
fn inline<'a>(
    doc: &Document,
    runs: impl Iterator<Item = &'a Run>,
    bold: bool,
    end: &str,
) -> String {
    let mut pieces: Vec<Piece> = vec![];
    // Code is marked once its runs are joined.
    let mut code = vec![];
    for r in runs.filter(|r| shown(r)) {
        let f = &r.format;
        let link = f.link.clone().filter(|url| is_safe_external_link(url));
        let looks = {
            let mut looks = [false; 6];
            looks[BOLD] = f.bold && !bold;
            looks[ITALIC] = f.italic;
            looks[STRIKE] = f.strike || f.double_strike;
            looks[UNDERLINE] = f.underline && f.link.is_none();
            looks[ABOVE] = f.script == Script::Above;
            looks[BELOW] = f.script == Script::Below;
            looks
        };
        // In another file the style has another key, but its name.
        let raw = !f.char_style.is_empty()
            && (&*f.char_style == RAW_TEXT.0
                || doc
                    .styles
                    .as_ref()
                    .and_then(|s| s.name(&f.char_style))
                    .is_some_and(|name| name.starts_with(RAW_TEXT.1)));
        let (text, done, is_code) = if let Some(id) = &f.note {
            let mark = format!("[^{}]", note_name(id));
            pieces.push(Piece {
                text: mark,
                done: true,
                looks: [false; 6],
                link: None,
            });
            code.push(false);
            continue;
        } else if let Some(picture) = &r.picture {
            let alt = escaped(&clean(&picture.alt).replace('\n', " "), true, true);
            match picture.data.as_deref().zip(
                picture
                    .data
                    .as_deref()
                    .and_then(|data| Some(drawing::kind(data)?.1)),
            ) {
                Some((data, kind)) => {
                    let data = base64::engine::general_purpose::STANDARD.encode(data);
                    (format!("![{alt}](data:{kind};base64,{data})"), true, false)
                }
                None => (alt, true, false),
            }
        } else if let Some(equation) = &f.equation {
            (equation.speech(f.rtl).to_owned(), false, false)
        } else {
            let text = clean(&crate::layout::signs(r));
            if raw {
                (text.replace('\n', &SOFT.to_string()), true, false)
            } else {
                (text, false, is_code_font(&f.font))
            }
        };
        if text.is_empty() {
            continue;
        }
        match pieces.last_mut().zip(code.last()) {
            Some((last, was_code))
                if !done
                    && !last.done
                    && *was_code == is_code
                    && last.looks == looks
                    && last.link == link =>
            {
                last.text.push_str(&text)
            }
            _ => {
                pieces.push(Piece {
                    text,
                    done,
                    looks,
                    link,
                });
                code.push(is_code)
            }
        }
    }
    let tildes = pieces
        .iter()
        .filter(|p| !p.done)
        .map(|p| p.text.matches('~').count())
        .sum::<usize>()
        > 1;
    for (piece, code) in pieces.iter_mut().zip(code) {
        if code && !piece.text.trim().is_empty() {
            piece.text = code_span(&piece.text);
            piece.done = true
        }
    }
    let text = marked(linked(pieces, tildes), tildes, false);
    // Space at the end of a line says nothing.
    let lines: Vec<&str> = text
        .trim_end_matches([' ', '\t', '\n'])
        .split('\n')
        .map(|line| line.trim_end_matches([' ', '\t']))
        .collect();
    let soft = if end == BREAK { "\n" } else { " " };
    lines.join(end).replace(SOFT, soft)
}

fn code_span(text: &str) -> String {
    let text = text.replace('\n', " ");
    let mut most = 0;
    let mut now = 0;
    for b in text.bytes() {
        now = if b == b'`' { now + 1 } else { 0 };
        most = most.max(now)
    }
    let fence = "`".repeat(most + 1);
    let ticks = text.starts_with('`') || text.ends_with('`');
    let spaces = text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty();
    let space = if ticks || spaces { " " } else { "" };
    format!("{fence}{space}{text}{space}{fence}")
}

/// The pieces with each link as one, its marks done.
fn linked(pieces: Vec<Piece>, tildes: bool) -> Vec<Piece> {
    let mut out = vec![];
    let mut pieces = pieces.into_iter().peekable();
    while let Some(piece) = pieces.next() {
        let Some(link) = piece.link.clone() else {
            out.push(piece);
            continue;
        };
        let mut inside = vec![piece];
        while let Some(more) = pieces.next_if(|p| p.link.as_ref() == Some(&link)) {
            inside.push(more)
        }
        // Space at the ends of a link is not of it.
        let mut looks = [true; 6];
        for piece in &inside {
            for (all, own) in looks.iter_mut().zip(piece.looks) {
                *all &= own
            }
        }
        for piece in &mut inside {
            for (own, all) in piece.looks.iter_mut().zip(looks) {
                *own &= !all
            }
        }
        let bare = match &inside[..] {
            [only] if !only.done => {
                let text = only.text.trim();
                let same = text == &*link || link.strip_prefix("mailto:") == Some(text);
                let sound = !text.contains(|c: char| {
                    c.is_whitespace() || c.is_control() || matches!(c, '<' | '>')
                });
                (same && sound).then(|| format!("<{text}>"))
            }
            _ => None,
        };
        let text = bare.unwrap_or_else(|| {
            let words = marked(inside, tildes, true).replace('\n', " ");
            let start = words.len() - words.trim_start().len();
            let (space, words) = words.split_at(start);
            let own = words.trim_end();
            if own.is_empty() {
                return format!("{space}{words}");
            }
            let after = &words[own.len()..];
            format!("{space}[{own}]({}){after}", address(&link))
        });
        out.push(Piece {
            text,
            done: true,
            looks,
            link: None,
        })
    }
    out
}

/// The address of a link as it is written.
fn address(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    let wrapped = url.contains(['(', ')', ' ']) || url.is_empty();
    for (at, c) in url.char_indices() {
        let sign = match c {
            '\\' | '<' | '>' => true,
            '&' => inline::entity(&url[at..]).is_some(),
            _ => false,
        };
        if sign {
            out.push('\\')
        }
        out.push(c)
    }
    if wrapped {
        format!("<{out}>")
    } else {
        out
    }
}

/// Text in which no sign is a mark. In a link its brackets count too.
fn escaped(text: &str, link: bool, tildes: bool) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut before = None;
    for (at, c) in text.char_indices() {
        let after = text[at + c.len_utf8()..].chars().next();
        let letters = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let spaces = |c: Option<char>| c.is_some_and(char::is_whitespace);
        let mark = match c {
            '\\' => after.is_none_or(|c| c.is_ascii_punctuation() || c == '\n'),
            '`' | '[' => true,
            ']' => link,
            '*' => !(spaces(before) && spaces(after)),
            '_' => !(letters(before) && letters(after)),
            '~' => tildes,
            '<' => after.is_none_or(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')),
            '&' => inline::entity(&text[at..]).is_some(),
            _ => false,
        };
        if mark {
            out.push('\\')
        }
        out.push(c);
        before = Some(c)
    }
    out
}

/// The pieces in one text. A mark closes only where its look ends, and never
/// beside a space, where Markdown would not take it for a mark.
fn marked(pieces: Vec<Piece>, tildes: bool, link: bool) -> String {
    let pieces: Vec<(String, bool, Looks)> = pieces
        .into_iter()
        .map(|p| {
            let text = if p.done {
                p.text
            } else {
                escaped(&p.text, link, tildes)
            };
            (text, p.done, p.looks)
        })
        .collect();
    let empty = |text: &str| text.trim().is_empty();
    let mut out = String::new();
    // The marks that are open, the outermost first.
    let mut open: Vec<usize> = vec![];
    let mut space = String::new();
    for (i, (piece, done, looks)) in pieces.iter().enumerate() {
        if empty(piece) {
            space.push_str(piece);
            continue;
        }
        let text = piece.trim_start();
        space.push_str(&piece[..piece.len() - text.len()]);
        let mut closing = String::new();
        while open.iter().any(|m| !looks[*m]) {
            closing.push_str(open.pop().map_or("", |m| MARKS[m].1))
        }
        // What lasts longest goes outside.
        let lasts = |m: &usize| {
            pieces[i..]
                .iter()
                .take_while(|(text, _, looks)| looks[*m] || empty(text))
                .count()
        };
        let mut fresh: Vec<usize> = (0..MARKS.len())
            .filter(|m| looks[*m] && !open.contains(m))
            .collect();
        fresh.sort_by_key(|m| std::cmp::Reverse(lasts(m)));
        let opening: String = fresh.iter().map(|m| MARKS[*m].0).collect();
        open.extend(fresh);
        let end = text.trim_end();
        let next = end.chars().next();
        let mut spelled = false;
        if space.is_empty() {
            spelled = join_marks(&mut out, &closing, &opening, next)
        } else {
            join_marks(&mut out, &closing, "", Some(' '));
            out.push_str(&space);
            join_marks(&mut out, "", &opening, next);
        }
        if *done && end.starts_with('[') && out.ends_with('!') {
            // This is not the sign of a picture.
            out.insert(out.len() - 1, '\\')
        }
        match next.filter(|_| spelled && !done) {
            Some(c) => {
                out.push_str(&format!("&#{};", u32::from(c)));
                out.push_str(&end[c.len_utf8()..])
            }
            None => out.push_str(end),
        }
        space = text[end.len()..].to_owned()
    }
    let closing: String = open.into_iter().rev().map(|m| MARKS[m].1).collect();
    out.push_str(&closing);
    out + &space
}

/// Add marks to a text. Between a letter and a sign a mark counts only for
/// the side of the letter. Where that is the wrong one, the letter is spelled
/// out as a number, which starts and ends in a sign. Gives whether that has to
/// be done with the letter after the marks.
fn join_marks(out: &mut String, closing: &str, opening: &str, next: Option<char>) -> bool {
    let before = out.chars().next_back();
    let marks: Vec<char> = closing.chars().chain(opening.chars()).collect();
    let letter = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace() && !is_sign(c));
    let sign = |c: Option<char>| c.is_some_and(is_sign);
    let (mut spell_before, mut spell_after) = (false, false);
    let mut at = 0;
    while at < marks.len() {
        let length = marks[at..].iter().take_while(|c| **c == marks[at]).count();
        let end = at + length;
        if matches!(marks[at], '*' | '~') {
            let a = at.checked_sub(1).map_or(before, |i| Some(marks[i]));
            let b = marks.get(end).copied().or(next);
            // The letters of a tag are never right beside a mark.
            spell_before |= end > closing.len() && letter(a) && sign(b);
            spell_after |= at < closing.len() && sign(a) && letter(b)
        }
        at = end
    }
    if let Some(c) = before.filter(|_| spell_before) {
        out.truncate(out.len() - c.len_utf8());
        out.push_str(&format!("&#{};", u32::from(c)))
    }
    out.push_str(closing);
    out.push_str(opening);
    spell_after
}
