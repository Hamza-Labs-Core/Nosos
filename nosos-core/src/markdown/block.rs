// SPDX-License-Identifier: MPL-2.0
//! The blocks of a Markdown text: CommonMark, with the tables of GitHub. The
//! work is bound by the length of the text times the depth of its quotes and
//! lists, and that depth is bound too.
use super::inline::{destination, title, unescape};
use crate::{
    edit::{MAX_BLOCKS, MAX_TABLE_COLS},
    Result,
};
use std::{collections::HashMap, ops::Range};

/// How deep quotes and lists are read. What is deeper stays text.
const DEPTH: usize = 16;
/// The longest name of a link, in bytes, as CommonMark has it.
const LABEL: usize = 999;

/// The addresses that links name, by the names.
pub(super) type Refs = HashMap<String, String>;

/// One line, or what is left of it inside a quote or a list.
#[derive(Clone, Copy)]
pub(super) struct Line<'a> {
    /// The column it starts in, which says how wide its tabs are.
    col: usize,
    /// Spaces before `rest`: what is left of a tab that was cut.
    pad: usize,
    rest: &'a str,
}

impl<'a> Line<'a> {
    fn new(rest: &'a str) -> Self {
        Self {
            col: 0,
            pad: 0,
            rest,
        }
    }

    /// How far its text is indented, in columns.
    fn indent(&self) -> usize {
        let mut col = self.col + self.pad;
        for b in self.rest.bytes() {
            match b {
                b' ' => col += 1,
                b'\t' => col += 4 - col % 4,
                _ => break,
            }
        }
        col - self.col
    }

    fn text(&self) -> &'a str {
        self.rest.trim_start_matches([' ', '\t'])
    }

    fn blank(&self) -> bool {
        self.text().is_empty()
    }

    /// Without so many columns of indent, or as many as there are.
    fn strip(self, columns: usize) -> Self {
        let mut line = self;
        let cut = line.pad.min(columns);
        line.pad -= cut;
        line.col += cut;
        let mut left = columns - cut;
        while left > 0 {
            match line.rest.as_bytes().first() {
                Some(b' ') => {
                    line.col += 1;
                    left -= 1
                }
                Some(b'\t') => {
                    let width = 4 - line.col % 4;
                    line.pad = width.saturating_sub(left);
                    line.col += width.min(left);
                    left = left.saturating_sub(width)
                }
                _ => break,
            }
            line.rest = &line.rest[1..]
        }
        line
    }

    /// Without its indent and so many bytes of its text.
    fn skip(self, bytes: usize) -> Self {
        let line = self.strip(self.indent());
        Self {
            col: line.col + bytes,
            pad: 0,
            rest: &line.rest[bytes..],
        }
    }

    /// After the sign of a quote.
    fn quoted(self) -> Self {
        self.skip(1).strip(1)
    }

    fn content(&self) -> String {
        format!("{}{}", " ".repeat(self.pad), self.rest)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Align {
    #[default]
    None,
    Left,
    Center,
    Right,
}

pub(super) struct List {
    /// The first number, for a list of numbers.
    pub start: Option<usize>,
    /// Space stands between its items.
    pub loose: bool,
    pub items: Vec<Vec<Node>>,
}

pub(super) enum Node {
    Text(String),
    Heading(u8, String),
    /// Code, with what its fence says of it.
    Code(String, Vec<String>),
    /// Lines that are kept as they are: HTML, front matter, notes.
    Raw(Vec<String>),
    Rule,
    Quote(Vec<Node>),
    List(List),
    Table(Vec<Align>, Vec<Vec<String>>),
}

/// The mark of a list item.
struct Marker<'a> {
    sign: u8,
    number: Option<usize>,
    /// Where the text of the item starts.
    width: usize,
    rest: Line<'a>,
}

fn marker<'a>(line: &Line<'a>) -> Option<Marker<'a>> {
    let indent = line.indent();
    let text = line.text().as_bytes();
    if indent >= 4 {
        return None;
    }
    let (sign, number, bytes) = match text.first()? {
        b @ (b'-' | b'+' | b'*') => (*b, None, 1),
        b'0'..=b'9' => {
            let digits = text.iter().take_while(|b| b.is_ascii_digit()).count();
            let sign = *text.get(digits)?;
            if digits > 9 || !matches!(sign, b'.' | b')') {
                return None;
            }
            let number = line.text()[..digits].parse().ok()?;
            (sign, Some(number), digits + 1)
        }
        _ => return None,
    };
    let rest = line.skip(bytes);
    let space = rest.indent();
    if space == 0 && !rest.rest.is_empty() {
        return None;
    }
    // More than four spaces start code in the item.
    let space = if rest.blank() || space > 4 { 1 } else { space };
    Some(Marker {
        sign,
        number,
        width: indent + bytes + space,
        rest: rest.strip(space),
    })
}

fn is_rule(text: &str) -> bool {
    let Some(sign @ (b'-' | b'*' | b'_')) = text.bytes().next() else {
        return false;
    };
    let signs = text.bytes().filter(|b| *b == sign).count();
    signs >= 3 && text.bytes().all(|b| b == sign || matches!(b, b' ' | b'\t'))
}

fn heading(text: &str) -> Option<(u8, &str)> {
    let level = text.bytes().take_while(|b| *b == b'#').count();
    let rest = &text[level..];
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    let rest = rest.trim_matches([' ', '\t']);
    let open = rest.trim_end_matches('#');
    // Signs at the end belong to the heading only after a space.
    let rest = if open.is_empty() || open.ends_with([' ', '\t']) {
        open.trim_end_matches([' ', '\t'])
    } else {
        rest
    };
    Some((level as u8, rest))
}

/// The line under a heading.
fn underline(text: &str) -> Option<u8> {
    let text = text.trim_end_matches([' ', '\t']);
    let all = |sign: u8| !text.is_empty() && text.bytes().all(|b| b == sign);
    if all(b'=') {
        Some(1)
    } else {
        all(b'-').then_some(2)
    }
}

/// The sign and the length of the fence of some code, and what follows it.
fn fence(text: &str) -> Option<(u8, usize, &str)> {
    let sign @ (b'`' | b'~') = text.bytes().next()? else {
        return None;
    };
    let length = text.bytes().take_while(|b| *b == sign).count();
    let info = text[length..].trim_matches([' ', '\t']);
    (length >= 3 && !(sign == b'`' && info.contains('`'))).then_some((sign, length, info))
}

fn closes(line: &Line<'_>, (sign, length): (u8, usize)) -> bool {
    line.indent() < 4
        && fence(line.text())
            .is_some_and(|(own, long, info)| own == sign && long >= length && info.is_empty())
}

/// What ends a block of HTML.
enum End {
    Blank,
    Text(&'static [&'static str]),
}

const RAW_TAGS: [&str; 4] = ["script", "pre", "style", "textarea"];
const RAW_ENDS: [&str; 4] = ["</script>", "</pre>", "</style>", "</textarea>"];
/// The tags that start a block of HTML wherever they stand.
const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

/// The block of HTML that a line starts. One that is only a tag of another
/// kind does not end the paragraph before it.
fn html(text: &str, alone: bool) -> Option<End> {
    let rest = text.strip_prefix('<')?;
    if rest.starts_with("!--") {
        return Some(End::Text(&["-->"]));
    }
    if rest.starts_with('?') {
        return Some(End::Text(&["?>"]));
    }
    if rest.starts_with("![CDATA[") {
        return Some(End::Text(&["]]>"]));
    }
    if rest.starts_with('!') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Some(End::Text(&[">"]));
    }
    let closing = rest.starts_with('/');
    let name = rest.trim_start_matches('/');
    let length = name
        .bytes()
        .take(16)
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    let (name, after) = name.split_at(length);
    let name = name.to_ascii_lowercase();
    let ended = after.is_empty() || after.starts_with([' ', '\t', '>']);
    if !closing && ended && RAW_TAGS.contains(&&*name) {
        return Some(End::Text(&RAW_ENDS));
    }
    if (ended || after.starts_with("/>")) && BLOCK_TAGS.contains(&&*name) {
        return Some(End::Blank);
    }
    let tag = super::inline::tag(text)?;
    (alone && text[tag..].trim().is_empty()).then_some(End::Blank)
}

/// Whether a line starts a block that ends the paragraph before it. In the
/// same paragraph a list has to start with text, and with the number one.
fn starts(line: &Line<'_>, same: bool) -> bool {
    let text = line.text();
    line.indent() < 4
        && (text.starts_with('>')
            || heading(text).is_some()
            || fence(text).is_some()
            || is_rule(text)
            || html(text, false).is_some()
            || marker(line).is_some_and(|m| {
                !same || !m.rest.blank() && m.number.is_none_or(|number| number == 1)
            }))
}

/// Follows the lines of a quote or an item, to know whether a line without
/// its mark still belongs to a paragraph there.
#[derive(Default)]
struct Follow {
    open: bool,
    fence: Option<(u8, usize)>,
}

impl Follow {
    fn see(&mut self, line: Line<'_>) {
        if let Some(fence) = self.fence {
            if closes(&line, fence) {
                self.fence = None
            }
            self.open = false;
            return;
        }
        let mut line = line;
        for _ in 0..DEPTH {
            if line.blank() || (line.indent() >= 4 && !self.open) {
                self.open = false;
                return;
            }
            if line.indent() < 4 && line.text().starts_with('>') {
                line = line.quoted();
                self.open = false
            } else if let Some(m) = marker(&line).filter(|_| !is_rule(line.text())) {
                line = m.rest;
                self.open = false
            } else {
                break;
            }
        }
        let text = line.text();
        self.fence = fence(text).map(|(sign, length, _)| (sign, length));
        self.open = self.fence.is_none()
            && heading(text).is_none()
            && !is_rule(text)
            && html(text, false).is_none()
    }
}

/// The cells of a row of a table.
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let mut out = vec![String::new()];
    let mut chars = line.strip_prefix('|').unwrap_or(line).chars();
    let mut closed = false;
    while let Some(c) = chars.next() {
        closed = false;
        let cell = out.last_mut().expect("there is a cell");
        match c {
            '\\' => match chars.next() {
                Some('|') => cell.push('|'),
                Some(next) => cell.extend(['\\', next]),
                None => cell.push('\\'),
            },
            '|' => {
                out.push(String::new());
                closed = true
            }
            c => cell.push(c),
        }
    }
    if closed {
        out.pop();
    }
    for cell in &mut out {
        *cell = cell.trim().to_owned()
    }
    out
}

/// What the line under the head of a table says of its columns.
fn columns(line: &str) -> Option<Vec<Align>> {
    if !line.contains('|') || !line.contains('-') {
        return None;
    }
    if !line
        .bytes()
        .all(|b| matches!(b, b'|' | b':' | b'-' | b' ' | b'\t'))
    {
        return None;
    }
    cells(line)
        .iter()
        .map(|cell| {
            let (left, right) = (cell.starts_with(':'), cell.ends_with(':'));
            let line = cell.trim_matches(':');
            let sound = !line.is_empty()
                && line.bytes().all(|b| b == b'-')
                && cell.len() - line.len() == usize::from(left) + usize::from(right);
            sound.then_some(match (left, right) {
                (true, true) => Align::Center,
                (true, false) => Align::Left,
                (false, true) => Align::Right,
                (false, false) => Align::None,
            })
        })
        .collect()
}

/// The table that starts here with its head.
fn table(lines: &[Line<'_>], at: usize) -> Option<Vec<Align>> {
    let (head, under) = (lines[at], lines.get(at + 1)?);
    if head.indent() >= 4 || under.indent() >= 4 {
        return None;
    }
    let columns = columns(under.text())?;
    (columns.len() <= MAX_TABLE_COLS && cells(head.text()).len() == columns.len())
        .then_some(columns)
}

/// A note of GitHub, `[^name]: text`, which is kept as it is.
fn is_note(text: &str) -> bool {
    text.strip_prefix("[^")
        .and_then(|rest| rest.split_once("]:"))
        .is_some_and(|(name, _)| {
            !name.is_empty() && !name.contains(|c: char| c.is_whitespace() || c == ']')
        })
}

/// The name of a link as links are told by it.
pub(super) fn label(name: &str) -> Option<String> {
    if name.len() > LABEL {
        return None;
    }
    let words: Vec<&str> = name.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" ").to_lowercase())
}

/// Reads blocks, and collects the addresses that links name.
#[derive(Default)]
pub(super) struct Blocks {
    pub refs: Refs,
    count: usize,
}

impl Blocks {
    /// A whole file: its blocks, each with the place it has in the text.
    pub fn file(&mut self, text: &str) -> Result<Vec<(Node, Range<usize>)>> {
        let mut at = 0;
        let mut places = vec![];
        let mut lines = vec![];
        for line in text.split('\n') {
            places.push(at..at + line.len());
            lines.push(Line::new(line));
            at += line.len() + 1
        }
        let place = |lines: Range<usize>| places[lines.start].start..places[lines.end - 1].end;
        let mut out = vec![];
        let matter = front_matter(&lines);
        if matter > 0 {
            let raw = lines[..matter].iter().map(Line::content).collect();
            out.push((Node::Raw(raw), place(0..matter)))
        }
        for (node, range) in self.read(&lines[matter..], 0, &mut false)? {
            out.push((node, place(range.start + matter..range.end + matter)))
        }
        Ok(out)
    }

    fn charge(&mut self, blocks: usize) -> Result<()> {
        self.count += blocks;
        if self.count > MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        Ok(())
    }

    /// The blocks in some lines. `spaced` is set when blank lines stand
    /// between them.
    fn read(
        &mut self,
        lines: &[Line<'_>],
        depth: usize,
        spaced: &mut bool,
    ) -> Result<Vec<(Node, Range<usize>)>> {
        let mut out: Vec<(Node, Range<usize>)> = vec![];
        let mut i = 0;
        while i < lines.len() {
            if lines[i].blank() {
                i += 1;
                continue;
            }
            self.charge(1)?;
            *spaced |= i > 0 && lines[i - 1].blank() && !out.is_empty();
            let start = i;
            let node = self.block(lines, &mut i, depth)?;
            out.extend(node.map(|node| (node, start..i)))
        }
        Ok(out)
    }

    /// The block at `i`, which moves behind it. None for a definition.
    fn block(&mut self, lines: &[Line<'_>], i: &mut usize, depth: usize) -> Result<Option<Node>> {
        let start = *i;
        let line = lines[start];
        let text = line.text();
        *i += 1;
        if line.indent() >= 4 {
            let mut at = *i;
            while at < lines.len() && (lines[at].blank() || lines[at].indent() >= 4) {
                at += 1;
                if !lines[at - 1].blank() {
                    *i = at
                }
            }
            let code = lines[start..*i].iter().map(|l| l.strip(4).content());
            return Ok(Some(Node::Code(String::new(), code.collect())));
        }
        if let Some((sign, length, info)) = fence(text) {
            let indent = line.indent();
            let mut code = vec![];
            while let Some(line) = lines.get(*i) {
                *i += 1;
                if closes(line, (sign, length)) {
                    break;
                }
                code.push(line.strip(indent).content())
            }
            return Ok(Some(Node::Code(info.to_owned(), code)));
        }
        if let Some((level, text)) = heading(text) {
            return Ok(Some(Node::Heading(level, text.to_owned())));
        }
        if is_rule(text) {
            return Ok(Some(Node::Rule));
        }
        if depth < DEPTH && text.starts_with('>') {
            *i = start;
            return self.quote(lines, i, depth).map(Some);
        }
        if depth < DEPTH && marker(&line).is_some() {
            *i = start;
            return self.list(lines, i, depth).map(Some);
        }
        if let Some(end) = html(text, true) {
            match end {
                End::Blank => {
                    while lines.get(*i).is_some_and(|l| !l.blank()) {
                        *i += 1
                    }
                }
                End::Text(ends) => {
                    let ended = |line: &Line<'_>| {
                        let text = line.rest.to_ascii_lowercase();
                        ends.iter().any(|end| text.contains(end))
                    };
                    let first = lines[start..].iter().position(ended);
                    *i = first.map_or(lines.len(), |at| start + at + 1);
                    while *i > start + 1 && lines[*i - 1].blank() {
                        *i -= 1
                    }
                }
            }
            return Ok(Some(raw(&lines[start..*i])));
        }
        if is_note(text) {
            let mut at = *i;
            while at < lines.len() && (lines[at].blank() || lines[at].indent() >= 4 || at == *i) {
                at += 1;
                if !lines[at - 1].blank() {
                    if lines[at - 1].indent() < 4 && starts(&lines[at - 1], true) {
                        break;
                    }
                    *i = at
                }
            }
            return Ok(Some(raw(&lines[start..*i])));
        }
        if let Some(columns) = table(lines, start) {
            *i += 1;
            while lines
                .get(*i)
                .is_some_and(|l| !l.blank() && !starts(l, false))
            {
                *i += 1
            }
            // Only a table that stands alone can become one here.
            if depth > 0 {
                return Ok(Some(raw(&lines[start..*i])));
            }
            self.charge((*i - start) * columns.len())?;
            let rows = (start..*i)
                .filter(|row| *row != start + 1)
                .map(|row| {
                    let mut row = cells(lines[row].text());
                    row.resize(columns.len(), String::new());
                    row
                })
                .collect();
            return Ok(Some(Node::Table(columns, rows)));
        }
        let mut words = vec![text];
        let mut level = None;
        while let Some(line) = lines.get(*i).filter(|l| !l.blank()) {
            if line.indent() < 4 {
                level = underline(line.text());
                if level.is_some() {
                    *i += 1;
                    break;
                }
                if starts(line, true) || table(lines, *i).is_some() {
                    break;
                }
            }
            words.push(line.text());
            *i += 1
        }
        let words = words.join("\n");
        let own = words[self.definitions(&words)..].trim_matches([' ', '\t', '\n']);
        Ok(match level {
            _ if own.is_empty() => None,
            Some(level) => Some(Node::Heading(level, own.to_owned())),
            None => Some(Node::Text(own.to_owned())),
        })
    }

    fn quote(&mut self, lines: &[Line<'_>], i: &mut usize, depth: usize) -> Result<Node> {
        let mut inner = vec![];
        let mut follow = Follow::default();
        while let Some(&line) = lines.get(*i) {
            let line = if line.indent() < 4 && line.text().starts_with('>') {
                let line = line.quoted();
                follow.see(line);
                line
            } else if !line.blank() && follow.open && !starts(&line, false) {
                line.strip(line.indent())
            } else {
                break;
            };
            inner.push(line);
            *i += 1
        }
        let nodes = self.read(&inner, depth + 1, &mut false)?;
        Ok(Node::Quote(nodes.into_iter().map(|(n, _)| n).collect()))
    }

    fn list(&mut self, lines: &[Line<'_>], i: &mut usize, depth: usize) -> Result<Node> {
        let mut list = List {
            start: None,
            loose: false,
            items: vec![],
        };
        let mut sign = None;
        let mut blanks = 0;
        while let Some(m) = lines
            .get(*i)
            .filter(|l| !is_rule(l.text()) || sign.is_none())
            .and_then(marker)
            .filter(|m| sign.is_none_or(|sign| sign == m.sign))
        {
            self.charge(1)?;
            if sign.is_none() {
                sign = Some(m.sign);
                list.start = m.number
            }
            list.loose |= blanks > 0;
            blanks = 0;
            let mut inner = vec![m.rest];
            let mut follow = Follow::default();
            follow.see(m.rest);
            *i += 1;
            while let Some(&line) = lines.get(*i) {
                if line.blank() {
                    blanks += 1
                } else if line.indent() >= m.width
                    && !(inner.len() == 1 && m.rest.blank() && blanks > 0)
                {
                    let from = *i - blanks;
                    inner.extend(lines[from..*i].iter().map(|l| l.strip(m.width)));
                    blanks = 0;
                    let line = line.strip(m.width);
                    follow.see(line);
                    inner.push(line)
                } else if blanks == 0 && follow.open && !starts(&line, false) {
                    inner.push(line.strip(line.indent()))
                } else {
                    break;
                }
                *i += 1
            }
            let nodes = self.read(&inner, depth + 1, &mut list.loose)?;
            list.items.push(nodes.into_iter().map(|(n, _)| n).collect())
        }
        *i -= blanks;
        Ok(Node::List(list))
    }

    /// The length of the definitions of links at the start of a paragraph.
    fn definitions(&mut self, text: &str) -> usize {
        let mut at = 0;
        while let Some((name, url, length)) = definition(&text[at..]) {
            // The first of two with one name counts.
            self.refs.entry(name).or_insert(url);
            at += length
        }
        at
    }
}

fn raw(lines: &[Line<'_>]) -> Node {
    Node::Raw(lines.iter().map(Line::content).collect())
}

/// The lines of the settings at the start of a file, between two rules.
fn front_matter(lines: &[Line<'_>]) -> usize {
    let fence = lines[0].rest.trim_end();
    let second = lines.get(1).is_some_and(|l| !l.blank());
    if !matches!(fence, "---" | "+++") || !second {
        return 0;
    }
    lines
        .iter()
        .skip(1)
        .position(|l| {
            let text = l.rest.trim_end();
            text == fence || fence == "---" && text == "..."
        })
        .map_or(0, |at| at + 2)
}

/// `[name]: address "title"`: the name, the address and its length.
fn definition(text: &str) -> Option<(String, String, usize)> {
    let inside = text.strip_prefix('[')?;
    let mut end = None;
    let mut escaped = false;
    for (at, b) in inside.bytes().enumerate().take(LABEL + 1) {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'[' => return None,
            b']' => {
                end = Some(at);
                break;
            }
            _ => (),
        }
    }
    let end = end?;
    let name = label(&inside[..end])?;
    let rest = inside[end + 1..].strip_prefix(':')?;
    let space = |s: &str| s.len() - s.trim_start().len();
    let mut at = text.len() - rest.len();
    at += space(rest);
    let (url, length) = destination(&text[at..])?;
    at += length;
    // The rest of the line has to be empty, or a title.
    let line = |from: usize| {
        let rest = &text[from..];
        let end = rest.find('\n').map_or(rest.len(), |at| at + 1);
        rest[..end].trim().is_empty().then_some(from + end)
    };
    let gap = space(&text[at..]);
    let titled = (gap > 0)
        .then(|| title(&text[at + gap..]))
        .flatten()
        .and_then(|length| line(at + gap + length));
    let end = titled.or_else(|| line(at))?;
    Some((name, unescape(url), end))
}
