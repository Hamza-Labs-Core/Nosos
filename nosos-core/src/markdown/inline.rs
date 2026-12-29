// SPDX-License-Identifier: MPL-2.0
//! The marks inside a paragraph of Markdown. Every scan ahead is bound, or
//! remembered when it finds nothing, so that the work grows with the length
//! of the text alone.
use super::block::{label, Refs};
use crate::{write::is_safe_external_link, Picture};
use std::{collections::HashMap, sync::Arc};

pub(super) const BOLD: usize = 0;
pub(super) const ITALIC: usize = 1;
pub(super) const STRIKE: usize = 2;
pub(super) const UNDERLINE: usize = 3;
pub(super) const ABOVE: usize = 4;
pub(super) const BELOW: usize = 5;
pub(super) type Looks = [bool; 6];
/// The tags that have a look of their own here.
const TAGS: [(&str, usize); 3] = [("u", UNDERLINE), ("sup", ABOVE), ("sub", BELOW)];

/// The longest tag that is read as one.
const TAG: usize = 8192;
/// The longest bare address that becomes a link.
const ADDRESS: usize = 2048;
/// Brackets inside the address of a link.
const NESTED: usize = 32;
const NONE: usize = usize::MAX;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Text,
    Code,
    /// Text that stays as it is written, marks and all.
    Raw,
    Picture(Box<Picture>),
}

/// A piece of a paragraph with one look.
#[derive(Clone, Debug)]
pub(super) struct Span {
    pub text: String,
    pub kind: Kind,
    pub looks: Looks,
    pub link: Option<Arc<str>>,
}

/// Whether a character counts as a sign beside a mark: not a letter, not a
/// digit, not space, and not one of those that belong to the letter before.
pub(super) fn is_sign(c: char) -> bool {
    c.is_ascii_punctuation()
        || !c.is_ascii()
            && !c.is_alphanumeric()
            && !c.is_whitespace()
            && !matches!(c, '\u{300}'..='\u{36f}' | '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}')
}

const ENTITIES: [(&str, &str); 33] = [
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "\u{a0}"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("hellip", "…"),
    ("mdash", "—"),
    ("ndash", "–"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("laquo", "«"),
    ("raquo", "»"),
    ("bull", "•"),
    ("middot", "·"),
    ("times", "×"),
    ("divide", "÷"),
    ("plusmn", "±"),
    ("deg", "°"),
    ("euro", "€"),
    ("pound", "£"),
    ("sect", "§"),
    ("para", "¶"),
    ("shy", "\u{ad}"),
    ("zwnj", "\u{200c}"),
    ("zwj", "\u{200d}"),
    ("lrm", "\u{200e}"),
    ("rlm", "\u{200f}"),
];

/// The entity at the start of a text: what it stands for, or nothing for a
/// name that is not known here, and its length.
pub(super) fn entity(text: &str) -> Option<(Option<String>, usize)> {
    let rest = text.strip_prefix('&')?;
    let length = rest
        .bytes()
        .take(33)
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'#')
        .count();
    if length == 0 || rest.as_bytes().get(length) != Some(&b';') {
        return None;
    }
    let name = &rest[..length];
    let end = length + 2;
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) if (1..=6).contains(&hex.len()) => u32::from_str_radix(hex, 16).ok()?,
            None if (1..=7).contains(&number.len()) => number.parse().ok()?,
            _ => return None,
        };
        let c = char::from_u32(code)
            .filter(|c| *c != '\0')
            .unwrap_or('\u{fffd}');
        // Signs that no document can hold.
        let c = if c.is_control() && !matches!(c, '\t' | '\n') {
            '\u{fffd}'
        } else {
            c
        };
        return Some((Some(c.into()), end));
    }
    if name.contains('#') || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let known = ENTITIES.iter().find(|(own, _)| *own == name);
    Some((known.map(|(_, text)| (*text).to_owned()), end))
}

/// The text of an address, without its escapes.
pub(super) fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['\\', '&']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let next = rest[1..].chars().next();
        if rest.starts_with('\\') {
            if let Some(c) = next.filter(char::is_ascii_punctuation) {
                out.push(c);
                rest = &rest[2..];
                continue;
            }
        } else if let Some((Some(text), length)) = entity(rest) {
            out.push_str(&text);
            rest = &rest[length..];
            continue;
        }
        out.push_str(&rest[..1]);
        rest = &rest[1..]
    }
    out.push_str(rest);
    out
}

/// The address of a link as it is written, and the length it takes.
pub(super) fn destination(text: &str) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let mut escaped = false;
    if bytes.first() == Some(&b'<') {
        for (at, b) in bytes.iter().enumerate().skip(1) {
            match b {
                b'\n' => return None,
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'<' => return None,
                b'>' => return Some((&text[1..at], at + 1)),
                _ => (),
            }
        }
        return None;
    }
    let mut open = 0;
    let mut end = bytes.len();
    for (at, b) in bytes.iter().enumerate() {
        match b {
            0..=b' ' | 0x7f => {
                end = at;
                break;
            }
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'(' => {
                open += 1;
                if open > NESTED {
                    return None;
                }
            }
            b')' if open == 0 => {
                end = at;
                break;
            }
            b')' => open -= 1,
            _ => (),
        }
    }
    (end > 0 && open == 0).then_some((&text[..end], end))
}

/// The length of the title of a link, with its quotes.
pub(super) fn title(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let end = match bytes.first()? {
        b'(' => b')',
        b @ (b'"' | b'\'') => *b,
        _ => return None,
    };
    let mut escaped = false;
    for (at, b) in bytes.iter().enumerate().skip(1) {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b if *b == end => return Some(at + 1),
            b'(' if end == b')' => return None,
            _ => (),
        }
    }
    None
}

/// The length of the tag at the start of a text, as in `<a href="x">` and
/// `</a>`.
pub(super) fn tag(text: &str) -> Option<usize> {
    let bytes = &text.as_bytes()[..text.len().min(TAG)];
    let at = |i: usize| bytes.get(i).copied();
    let space = |mut i: usize| {
        while matches!(at(i), Some(b' ' | b'\t' | b'\n')) {
            i += 1
        }
        i
    };
    if at(0) != Some(b'<') {
        return None;
    }
    let closing = at(1) == Some(b'/');
    let mut i = 1 + usize::from(closing);
    if !at(i)?.is_ascii_alphabetic() {
        return None;
    }
    while at(i).is_some_and(|b| b.is_ascii_alphanumeric() || b == b'-') {
        i += 1
    }
    if closing {
        i = space(i);
        return (at(i) == Some(b'>')).then_some(i + 1);
    }
    loop {
        let next = space(i);
        match at(next)? {
            b'>' => return Some(next + 1),
            b'/' => return (at(next + 1) == Some(b'>')).then_some(next + 2),
            b if next > i && (b.is_ascii_alphabetic() || matches!(b, b'_' | b':')) => i = next,
            _ => return None,
        }
        while at(i)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'-'))
        {
            i += 1
        }
        let equals = space(i);
        if at(equals) != Some(b'=') {
            continue;
        }
        i = space(equals + 1);
        match at(i)? {
            quote @ (b'"' | b'\'') => {
                i += 1;
                while at(i)? != quote {
                    i += 1
                }
                i += 1
            }
            _ => {
                let from = i;
                while at(i).is_some_and(|b| {
                    b > b' ' && !matches!(b, b'"' | b'\'' | b'=' | b'<' | b'>' | b'`')
                }) {
                    i += 1
                }
                if i == from {
                    return None;
                }
            }
        }
    }
}

/// The address between `<` and `>`, and what a link to it leads to.
fn address(text: &str) -> Option<(&str, String)> {
    let end = text.find(|c: char| c == '>' || c == '<' || c.is_whitespace() || c.is_control())?;
    let inside = text[..end].to_owned();
    if !text[end..].starts_with('>') {
        return None;
    }
    let scheme = inside
        .bytes()
        .take(33)
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
        .count();
    if (2..=32).contains(&scheme)
        && inside.as_bytes().get(scheme) == Some(&b':')
        && inside.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        return Some((&text[..end], inside));
    }
    let (name, host) = inside.split_once('@')?;
    let sound = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_{|}~-".contains(&b))
        && !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    sound.then(|| (&text[..end], format!("mailto:{inside}")))
}

/// A run of marks that can open or close a look.
struct Delimiter {
    item: usize,
    sign: u8,
    /// How many there were, and how many are left.
    count: usize,
    left: usize,
    open: bool,
    close: bool,
}

/// An open bracket, and how much there was of everything when it was read.
struct Bracket {
    item: usize,
    /// Where it starts in the text, and where what is in it does.
    start: usize,
    inside: usize,
    image: bool,
    active: bool,
    delimiters: usize,
    changes: usize,
    links: usize,
    tags: usize,
}

struct Reader<'a> {
    text: &'a str,
    refs: &'a Refs,
    /// Makes a picture of the address of one, if it can.
    picture: &'a mut dyn FnMut(&str) -> Option<Picture>,
    plain: String,
    items: Vec<(String, Kind)>,
    delimiters: Vec<Delimiter>,
    brackets: Vec<Bracket>,
    /// Where looks start and end, by item.
    changes: Vec<(usize, usize, i32)>,
    links: Vec<(usize, usize, Arc<str>)>,
    tags: Vec<(usize, usize)>,
    /// The endings that do not come any more.
    missing: Vec<&'static str>,
}

/// The pieces of a paragraph.
pub(super) fn read(
    text: &str,
    refs: &Refs,
    picture: &mut dyn FnMut(&str) -> Option<Picture>,
) -> Vec<Span> {
    let mut reader = Reader {
        text,
        refs,
        picture,
        plain: String::new(),
        items: vec![],
        delimiters: vec![],
        brackets: vec![],
        changes: vec![],
        links: vec![],
        tags: vec![],
        missing: vec![],
    };
    reader.scan();
    reader.flush();
    reader.emphasis(0);
    reader.spans()
}

impl Reader<'_> {
    fn flush(&mut self) {
        if !self.plain.is_empty() {
            let text = std::mem::take(&mut self.plain);
            self.items.push((text, Kind::Text))
        }
    }

    fn push(&mut self, text: String, kind: Kind) {
        self.flush();
        self.items.push((text, kind))
    }

    fn scan(&mut self) {
        // The runs of backticks, by their length.
        let mut ticks: HashMap<usize, Vec<usize>> = HashMap::new();
        let bytes = self.text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let length = run(bytes, i);
            if bytes[i] == b'`' {
                ticks.entry(length).or_default().push(i)
            }
            i += length
        }
        let text = self.text;
        let mut i = 0;
        while i < bytes.len() {
            let rest = &text[i..];
            match bytes[i] {
                b'\\' => {
                    let next = rest[1..].chars().next();
                    if next == Some('\n') {
                        self.line(true);
                        i += 2
                    } else if let Some(c) = next.filter(char::is_ascii_punctuation) {
                        self.plain.push(c);
                        i += 2
                    } else {
                        self.plain.push('\\');
                        i += 1
                    }
                }
                b'\n' => {
                    let hard = self.plain.ends_with("  ");
                    self.line(hard);
                    i += 1
                }
                b'`' => {
                    let length = run(bytes, i);
                    let after = ticks
                        .get(&length)
                        .and_then(|same| same.get(same.partition_point(|at| *at <= i)));
                    if let Some(&end) = after {
                        let code = text[i + length..end].replace('\n', " ");
                        let padded = code.len() > 2
                            && code.starts_with(' ')
                            && code.ends_with(' ')
                            && !code.trim_matches(' ').is_empty();
                        let code = if padded {
                            code[1..code.len() - 1].to_owned()
                        } else {
                            code
                        };
                        self.push(code, Kind::Code);
                        i = end + length
                    } else {
                        self.plain.push_str(&rest[..length]);
                        i += length
                    }
                }
                sign @ (b'*' | b'_' | b'~') => {
                    let length = run(bytes, i);
                    self.delimiter(sign, i, length);
                    i += length
                }
                b'[' => {
                    self.bracket(i, false);
                    i += 1
                }
                b'!' if bytes.get(i + 1) == Some(&b'[') => {
                    self.bracket(i, true);
                    i += 2
                }
                b']' => i = self.close(i),
                b'<' => {
                    if let Some((own, url)) = address(&rest[1..]) {
                        let end = i + own.len() + 2;
                        if is_safe_external_link(&url) {
                            self.push(own.to_owned(), Kind::Text);
                            let at = self.items.len();
                            self.links.push((at - 1, at, url.into()))
                        } else {
                            self.push(text[i..end].to_owned(), Kind::Raw)
                        }
                        i = end
                    } else if let Some(length) = self.html(rest) {
                        self.tag(&rest[..length]);
                        i += length
                    } else {
                        self.plain.push('<');
                        i += 1
                    }
                }
                b'&' => match entity(rest) {
                    Some((Some(own), length)) => {
                        // A line end that is spelled out is no line end.
                        self.plain.push_str(&own.replace('\n', " "));
                        i += length
                    }
                    Some((None, length)) => {
                        self.push(rest[..length].to_owned(), Kind::Raw);
                        i += length
                    }
                    None => {
                        self.plain.push('&');
                        i += 1
                    }
                },
                _ => {
                    let special = |c: char| {
                        matches!(
                            c,
                            '\\' | '\n' | '`' | '*' | '_' | '~' | '[' | '!' | ']' | '<' | '&'
                        )
                    };
                    let first = rest.chars().next().map_or(1, char::len_utf8);
                    let end = rest[first..]
                        .find(special)
                        .map_or(rest.len(), |at| at + first);
                    self.plain.push_str(&rest[..end]);
                    i += end
                }
            }
        }
    }

    /// The end of a line: a space, or a new line if it is a hard one.
    fn line(&mut self, hard: bool) {
        let end = self.plain.trim_end_matches(' ').len();
        self.plain.truncate(end);
        self.plain.push(if hard { '\n' } else { ' ' })
    }

    fn delimiter(&mut self, sign: u8, at: usize, count: usize) {
        let end = at + count;
        let before = self.text[..at].chars().next_back();
        let after = self.text[end..].chars().next();
        let run = self.text[at..end].to_owned();
        if sign == b'~' && count > 2 {
            self.plain.push_str(&run);
            return;
        }
        let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let mark = |c: Option<char>| c.is_some_and(is_sign);
        let left = !space(after) && (!mark(after) || space(before) || mark(before));
        let right = !space(before) && (!mark(before) || space(after) || mark(after));
        let (open, close) = if sign == b'_' {
            (
                left && (!right || mark(before)),
                right && (!left || mark(after)),
            )
        } else {
            (left, right)
        };
        if !open && !close {
            self.plain.push_str(&run);
            return;
        }
        self.push(run, Kind::Text);
        self.delimiters.push(Delimiter {
            item: self.items.len() - 1,
            sign,
            count,
            left: count,
            open,
            close,
        })
    }

    /// Match the marks from `bottom` on, as CommonMark does.
    fn emphasis(&mut self, bottom: usize) {
        let marks = &mut self.delimiters[bottom..];
        let count = marks.len();
        let mut previous: Vec<usize> = (0..count).map(|i| i.wrapping_sub(1)).collect();
        let mut next: Vec<usize> = (1..=count)
            .map(|i| if i == count { NONE } else { i })
            .collect();
        // Below these there is nothing that opens for a mark of the kind.
        let mut lowest = [0; 18];
        let mut i = if count == 0 { NONE } else { 0 };
        while i != NONE {
            if !marks[i].close {
                i = next[i];
                continue;
            }
            let sign = match marks[i].sign {
                b'*' => 0,
                b'_' => 1,
                _ => 2,
            };
            let kind = sign * 6 + usize::from(marks[i].open) * 3 + marks[i].count % 3;
            let mut o = previous[i];
            while o != NONE && o >= lowest[kind] {
                let (a, b) = (&marks[o], &marks[i]);
                let fits = if b.sign == b'~' {
                    a.left == b.left
                } else {
                    !(a.close || b.open)
                        || (a.count + b.count) % 3 != 0
                        || (a.count % 3 == 0 && b.count % 3 == 0)
                };
                if a.sign == b.sign && a.open && fits {
                    break;
                }
                o = previous[o]
            }
            if o == NONE || o < lowest[kind] {
                lowest[kind] = i;
                let after = next[i];
                if !marks[i].open {
                    unlink(&mut previous, &mut next, i)
                }
                i = after;
                continue;
            }
            let (used, look) = match (marks[i].sign, marks[o].left.min(marks[i].left)) {
                (b'~', left) => (left, STRIKE),
                (_, 1) => (1, ITALIC),
                _ => (2, BOLD),
            };
            self.changes.push((marks[o].item + 1, look, 1));
            self.changes.push((marks[i].item, look, -1));
            marks[o].left -= used;
            marks[i].left -= used;
            next[o] = i;
            previous[i] = o;
            if marks[o].left == 0 {
                unlink(&mut previous, &mut next, o)
            }
            if marks[i].left == 0 {
                let after = next[i];
                unlink(&mut previous, &mut next, i);
                i = after
            }
        }
        for mark in marks.iter() {
            self.items[mark.item].0.truncate(mark.left)
        }
        self.delimiters.truncate(bottom)
    }

    fn bracket(&mut self, start: usize, image: bool) {
        self.push(if image { "![" } else { "[" }.into(), Kind::Text);
        self.brackets.push(Bracket {
            item: self.items.len() - 1,
            start,
            inside: start + 1 + usize::from(image),
            image,
            active: true,
            delimiters: self.delimiters.len(),
            changes: self.changes.len(),
            links: self.links.len(),
            tags: self.tags.len(),
        })
    }

    /// A closing bracket at `at`. Gives where to go on.
    fn close(&mut self, at: usize) -> usize {
        let Some(open) = self.brackets.pop() else {
            self.plain.push(']');
            return at + 1;
        };
        let found = open
            .active
            .then(|| self.target(&self.text[open.inside..at], at + 1))
            .flatten()
            .or_else(|| {
                // The mark of a note stays as it is written.
                let note = self.text[open.inside..at].strip_prefix('^')?;
                (!open.image && !note.is_empty() && !note.contains(char::is_whitespace))
                    .then(|| (String::new(), at + 1))
            });
        let Some((url, end)) = found else {
            self.plain.push(']');
            return at + 1;
        };
        self.flush();
        if !open.image {
            // No link is inside another.
            for other in self.brackets.iter_mut().rev().filter(|b| !b.image) {
                if !std::mem::replace(&mut other.active, false) {
                    break;
                }
            }
        }
        let empty = self.items.len() == open.item + 1;
        if !open.image && !empty && is_safe_external_link(&url) {
            self.emphasis(open.delimiters);
            self.items[open.item].0.clear();
            self.links
                .push((open.item, self.items.len(), url.as_str().into()));
            return end;
        }
        let picture = if open.image {
            (self.picture)(&url)
        } else {
            None
        };
        let alt: String = self.items[open.item + 1..]
            .iter()
            .filter(|(_, kind)| matches!(kind, Kind::Text | Kind::Code))
            .map(|(text, _)| text.as_str())
            .collect();
        self.items.truncate(open.item);
        self.delimiters.truncate(open.delimiters);
        self.changes.truncate(open.changes);
        self.links.truncate(open.links);
        self.tags.truncate(open.tags);
        self.items.push(match picture {
            Some(mut picture) => {
                picture.alt = alt.replace('\n', " ").into();
                ("\u{fffc}".into(), Kind::Picture(Box::new(picture)))
            }
            // An address that is not safe, or not in the file, is not
            // followed: what was written stays, as text.
            None => (self.text[open.start..end].to_owned(), Kind::Raw),
        });
        end
    }

    /// Where a link leads whose text is `inside`, and where it ends.
    fn target(&self, inside: &str, at: usize) -> Option<(String, usize)> {
        let rest = &self.text[at..];
        if let Some((url, length)) = rest.strip_prefix('(').and_then(direct) {
            return Some((url, at + 1 + length));
        }
        let named = rest
            .strip_prefix('[')
            .and_then(|rest| {
                let mut limit = rest.len().min(1000);
                while !rest.is_char_boundary(limit) {
                    limit -= 1
                }
                let rest = &rest[..limit];
                rest.find(']').map(|end| &rest[..end])
            })
            .filter(|name| !name.contains('['));
        let (name, end) = match named {
            Some("") => (inside, at + 2),
            Some(name) => (name, at + name.len() + 2),
            None => (inside, at),
        };
        if self.refs.is_empty() {
            return None;
        }
        self.refs.get(&label(name)?).map(|url| (url.clone(), end))
    }

    /// Where the tag or the comment at the start of a text ends.
    fn html(&mut self, text: &str) -> Option<usize> {
        for (start, end) in [("<!--", "-->"), ("<?", "?>"), ("<![CDATA[", "]]>")] {
            let Some(rest) = text.strip_prefix(start) else {
                continue;
            };
            if self.missing.contains(&end) {
                return None;
            }
            let found = rest.find(end).map(|at| start.len() + at + end.len());
            if found.is_none() {
                self.missing.push(end)
            }
            return found;
        }
        if text[1..].starts_with('!') && text[2..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            if self.missing.contains(&">") {
                return None;
            }
            let found = text.find('>').map(|at| at + 1);
            if found.is_none() {
                self.missing.push(">")
            }
            return found;
        }
        tag(text)
    }

    /// A tag that means a look or a new line here. Any other stays text.
    fn tag(&mut self, text: &str) {
        let name = text.trim_matches(['<', '>', '/', ' ']).to_ascii_lowercase();
        if name == "br" && !text.starts_with("</") {
            return self.line(true);
        }
        self.push(text.to_owned(), Kind::Raw);
        let at = self.items.len() - 1;
        let Some((_, look)) = TAGS.iter().find(|(tag, _)| *tag == name) else {
            return;
        };
        if !text.starts_with("</") {
            if !text.contains('/') && self.tags.len() < 256 {
                self.tags.push((at, *look))
            }
            return;
        }
        // The tags of an open link stay inside of it.
        let bottom = self.brackets.last().map_or(0, |b| b.tags);
        let open = self.tags[bottom..].iter().rposition(|(_, l)| l == look);
        if let Some(open) = open {
            let (from, _) = self.tags[bottom + open];
            self.tags.truncate(bottom + open);
            self.changes.push((from + 1, *look, 1));
            self.changes.push((at, *look, -1));
            for item in [from, at] {
                self.items[item] = (String::new(), Kind::Text)
            }
        }
    }

    fn spans(self) -> Vec<Span> {
        let mut steps = vec![[0; 6]; self.items.len() + 1];
        for (item, look, step) in self.changes {
            steps[item][look] += step
        }
        let mut links: Vec<Option<Arc<str>>> = vec![None; self.items.len()];
        for (from, to, url) in self.links {
            for link in &mut links[from..to] {
                *link = Some(url.clone())
            }
        }
        let mut out: Vec<Span> = vec![];
        let mut now = [0; 6];
        for (((text, kind), link), step) in self.items.into_iter().zip(links).zip(steps) {
            for (now, step) in now.iter_mut().zip(step) {
                *now += step
            }
            if text.is_empty() {
                continue;
            }
            let looks = now.map(|count| count > 0);
            match out.last_mut() {
                Some(last)
                    if kind == Kind::Text
                        && last.kind == kind
                        && last.looks == looks
                        && last.link == link =>
                {
                    last.text.push_str(&text)
                }
                _ => out.push(Span {
                    text,
                    kind,
                    looks,
                    link,
                }),
            }
        }
        out.into_iter().flat_map(with_addresses).collect()
    }
}

fn unlink(previous: &mut [usize], next: &mut [usize], i: usize) {
    let (before, after) = (previous[i], next[i]);
    if before != NONE {
        next[before] = after
    }
    if after != NONE {
        previous[after] = before
    }
}

/// How often the byte at `at` is repeated.
fn run(bytes: &[u8], at: usize) -> usize {
    bytes[at..].iter().take_while(|b| **b == bytes[at]).count()
}

/// The address and the title of a link after its bracket: the address, and
/// the length up to the closing bracket.
fn direct(text: &str) -> Option<(String, usize)> {
    let space = |at: usize| at + text[at..].len() - text[at..].trim_start().len();
    let mut at = space(0);
    let mut url = "";
    if let Some((own, length)) = destination(&text[at..]) {
        url = own;
        at += length
    }
    let gap = space(at);
    if gap > at {
        at = gap;
        if let Some(length) = title(&text[at..]) {
            at = space(at + length)
        }
    }
    text[at..].starts_with(')').then(|| (unescape(url), at + 1))
}

/// Text with its bare addresses as links, as GitHub shows them.
fn with_addresses(span: Span) -> Vec<Span> {
    if span.kind != Kind::Text || span.link.is_some() {
        return vec![span];
    }
    let mut out = vec![];
    let mut done = 0;
    let mut from = 0;
    let text = &span.text;
    let looks = span.looks;
    let piece = |text: &str, link: Option<Arc<str>>| Span {
        text: text.to_owned(),
        kind: Kind::Text,
        looks,
        link,
    };
    while let Some(at) = text[from..].find(['h', 'H', 'w', 'W']).map(|at| at + from) {
        from = at + 1;
        let rest = &text[at..];
        let has = |start: &str| {
            rest.get(..start.len())
                .is_some_and(|own| own.eq_ignore_ascii_case(start))
        };
        let Some(start) = ["https://", "http://", "www."].into_iter().find(|s| has(s)) else {
            continue;
        };
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| !c.is_whitespace() && !matches!(c, '*' | '_' | '~' | '(')) {
            continue;
        }
        let mut limit = rest.len().min(ADDRESS);
        while !rest.is_char_boundary(limit) {
            limit -= 1
        }
        let end = rest[..limit].find(|c: char| c.is_whitespace() || c == '<');
        let Some(end) = end.or_else(|| (limit == rest.len()).then_some(limit)) else {
            continue;
        };
        let mut own = &rest[..end];
        // Signs that end a sentence are not of the address.
        loop {
            let shorter =
                own.trim_end_matches(['?', '!', '.', ',', ':', ';', '*', '_', '~', '\'', '"']);
            let shorter = match shorter.strip_suffix(')') {
                Some(less) if shorter.matches(')').count() > shorter.matches('(').count() => less,
                _ => shorter,
            };
            if shorter.len() == own.len() {
                break;
            }
            own = shorter
        }
        let host = own.get(start.len()..).unwrap_or_default();
        if !host.starts_with(char::is_alphanumeric) {
            continue;
        }
        let url = if start == "www." {
            format!("http://{own}")
        } else {
            own.to_owned()
        };
        if !is_safe_external_link(&url) {
            continue;
        }
        if at > done {
            out.push(piece(&text[done..at], None))
        }
        out.push(piece(own, Some(url.into())));
        done = at + own.len();
        from = done
    }
    if done == 0 {
        return vec![span];
    }
    if done < text.len() {
        out.push(piece(&text[done..], None))
    }
    out
}
