// SPDX-License-Identifier: MPL-2.0
//! The wildcards of Word and regular expressions. A pattern becomes a small
//! program that reads the text once with all of its choices side by side, so
//! no pattern can take time that grows faster than the text.
use super::{edges, is_mark, undivided};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    sync::Arc,
};

/// The pattern cannot be read.
pub(crate) const BAD_PATTERN: &str = "invalid search pattern";
/// The pattern asks for too many repetitions to be searched.
pub(crate) const LARGE_PATTERN: &str = "search pattern is too complex";
/// The replacement asks for a group that the pattern does not have.
pub(crate) const NO_GROUP: &str = "the search pattern has no such group";

/// Characters in what the user types.
const MAX_PATTERN: usize = 1_000;
/// Instructions of a program, once its repetitions are written out.
const MAX_PROGRAM: usize = 2_000;
/// Word takes no more repetitions than this either.
const MAX_REPEAT: u32 = 255;
/// Groups in groups.
const MAX_DEPTH: usize = 32;
/// Steps for one text, whatever its length.
const MAX_STEPS: u64 = 40_000_000;
/// The whole match and nine groups, each with a start and an end.
const SLOTS: usize = 20;
const UNSET: u32 = u32::MAX;

type Slots = [u32; SLOTS];
type Letters = Arc<[Letter]>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Digit,
    Word,
    Space,
}

/// A set of characters, or all but those.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Set {
    not: bool,
    ranges: Vec<(char, char)>,
    /// A kind of characters, or with `false` all others.
    kinds: Vec<(Kind, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    TextStart,
    TextEnd,
    WordStart,
    WordEnd,
    Word,
    NotWord,
}

#[derive(Clone, Debug)]
enum Node {
    One(Set),
    All(Vec<Node>),
    Any(Vec<Node>),
    Repeat {
        node: Box<Node>,
        least: u32,
        most: Option<u32>,
        greedy: bool,
    },
    Group(Box<Node>, usize),
    Edge(Edge),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    One(Set),
    /// Both ways, the first one before the other.
    Split(usize, usize),
    Jump(usize),
    Save(usize),
    Edge(Edge),
    Found,
}

/// A pattern that is ready to be searched for.
#[derive(Clone, Debug)]
pub(super) struct Pattern {
    program: Vec<Step>,
    exact: bool,
    /// The places where a word may be divided count.
    divided: bool,
    wildcards: bool,
    /// Only whole words are found.
    whole: bool,
    /// How many groups it has.
    groups: usize,
    /// A text was too long for this pattern, and only a part of it was read.
    cut: Cell<bool>,
    /// The text that was replaced in last, for the next match in it.
    last: RefCell<Option<(String, Letters)>>,
}

impl PartialEq for Pattern {
    /// What was searched before makes no other pattern of it.
    fn eq(&self, other: &Self) -> bool {
        self.program == other.program
            && self.exact == other.exact
            && self.divided == other.divided
            && self.wildcards == other.wildcards
            && self.whole == other.whole
    }
}
impl Eq for Pattern {}

/// A piece of what takes the place of a match.
enum Piece {
    Letter(char),
    /// What this group found. The first one has the number one, and zero is
    /// all of the match.
    Group(usize),
}

/// A character of the text as it is compared, as it is written, and where.
#[derive(Debug)]
struct Letter {
    is: char,
    raw: char,
    from: usize,
    to: usize,
    /// A match may begin with it, and may end with it.
    opens: bool,
    closes: bool,
}

impl Kind {
    fn has(self, c: char) -> bool {
        match self {
            Self::Digit => matches!(c, '0'..='9' | '٠'..='٩' | '۰'..='۹'),
            Self::Word => in_word(c),
            Self::Space => c.is_whitespace(),
        }
    }
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == 'ـ' || (!c.is_ascii() && is_mark(c))
}

impl Set {
    fn only(c: char) -> Self {
        Self {
            ranges: vec![(c, c)],
            ..Self::default()
        }
    }
    fn of(kind: Kind, is: bool) -> Self {
        Self {
            kinds: vec![(kind, is)],
            ..Self::default()
        }
    }
    /// Any character but the end of a line.
    fn any() -> Self {
        Self {
            not: true,
            ranges: vec![('\n', '\n')],
            ..Self::default()
        }
    }
    fn has(&self, c: char) -> bool {
        self.ranges.iter().any(|(a, b)| (*a..=*b).contains(&c))
            || self.kinds.iter().any(|(kind, is)| kind.has(c) == *is)
    }
    /// Unless the match is exact a letter is in the set when it is as it is
    /// written, in small letters or in capitals.
    fn takes(&self, letter: &Letter, exact: bool) -> bool {
        let here = self.has(letter.is)
            || (!exact
                && (self.has(letter.raw)
                    || letter.is.to_uppercase().any(|c| self.has(c))
                    || letter.raw.to_lowercase().any(|c| self.has(c))));
        here != self.not
    }
}

/// Reads what the user typed.
struct Reader<'a> {
    left: std::iter::Peekable<std::str::Chars<'a>>,
    exact: bool,
    groups: usize,
    depth: usize,
}

type Read<T> = Result<T, &'static str>;

impl Reader<'_> {
    fn take(&mut self, c: char) -> bool {
        self.left.next_if_eq(&c).is_some()
    }

    /// A letter of the pattern, as the text is compared. One that is only a
    /// mark is nothing then.
    fn letter(&self, c: char) -> Node {
        if self.exact {
            return Node::One(Set::only(c));
        }
        let same = crate::normalize(c.encode_utf8(&mut [0; 4])).0;
        let mut letters: Vec<Node> = same.chars().map(|c| Node::One(Set::only(c))).collect();
        if letters.len() == 1 {
            letters.swap_remove(0)
        } else {
            Node::All(letters)
        }
    }

    fn number(&mut self) -> Read<Option<u32>> {
        let mut value = None;
        while let Some(c) = self.left.next_if(|c| Kind::Digit.has(*c)) {
            // The digits of Arabic have the value in the last four bits.
            let digit = c as u32 % 16;
            value = Some(value.unwrap_or(0) * 10 + digit);
            if value > Some(MAX_REPEAT) {
                return Err(LARGE_PATTERN);
            }
        }
        Ok(value)
    }

    /// `{n}`, `{n,}` or `{n,m}` after its first brace.
    fn times(&mut self) -> Read<(u32, Option<u32>)> {
        let least = self.number()?;
        let several = self.left.next_if(|c| matches!(c, ',' | ';' | '،' | '؛'));
        let most = if several.is_some() {
            self.number()?
        } else {
            least
        };
        let least = match (least, several.is_some()) {
            (Some(least), _) => least,
            (None, true) if most.is_some() => 0,
            _ => return Err(BAD_PATTERN),
        };
        if !self.take('}') || most.is_some_and(|most| most < least) {
            return Err(BAD_PATTERN);
        }
        Ok((least, most))
    }

    fn deeper<T>(&mut self, read: impl FnOnce(&mut Self) -> Read<T>) -> Read<T> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(LARGE_PATTERN);
        }
        let read = read(self);
        self.depth -= 1;
        read
    }

    fn repeat(node: Option<Node>, least: u32, most: Option<u32>, greedy: bool) -> Read<Node> {
        match node {
            Some(node) if !matches!(node, Node::Edge(_)) => Ok(Node::Repeat {
                node: Box::new(node),
                least,
                most,
                greedy,
            }),
            // There is nothing to repeat.
            _ => Err(BAD_PATTERN),
        }
    }

    /// What `[` begins. Word negates with `!`, a regular expression with `^`.
    fn set(&mut self, not: char) -> Read<Node> {
        let mut set = Set {
            not: self.take(not),
            ..Set::default()
        };
        let mut first = true;
        loop {
            let c = self.left.next().ok_or(BAD_PATTERN)?;
            if c == ']' && !first {
                return Ok(Node::One(set));
            }
            first = false;
            let from = if c == '\\' {
                let c = self.left.next().ok_or(BAD_PATTERN)?;
                match class(c) {
                    Some((kind, is)) if not == '^' => {
                        set.kinds.push((kind, is));
                        continue;
                    }
                    _ => escaped(c, not == '^')?,
                }
            } else {
                c
            };
            let mut to = from;
            if self.take('-') {
                if self.left.peek() == Some(&']') {
                    set.ranges.push(('-', '-'))
                } else {
                    let c = self.left.next().ok_or(BAD_PATTERN)?;
                    to = if c == '\\' {
                        escaped(self.left.next().ok_or(BAD_PATTERN)?, not == '^')?
                    } else {
                        c
                    };
                }
            }
            if to < from {
                return Err(BAD_PATTERN);
            }
            set.ranges.push((from, to));
        }
    }

    /// The patterns of Word, to the end or to the end of a group.
    fn wildcards(&mut self) -> Read<Node> {
        let mut all: Vec<Node> = vec![];
        while let Some(c) = self.left.next_if(|c| self.depth == 0 || *c != ')') {
            let node = match c {
                '?' => Node::One(Set::any()),
                '*' => Self::repeat(Some(Node::One(Set::any())), 0, None, false)?,
                '@' => Self::repeat(all.pop(), 1, None, false)?,
                '{' => {
                    let (least, most) = self.times()?;
                    Self::repeat(all.pop(), least, most, true)?
                }
                '<' => Node::Edge(Edge::WordStart),
                '>' => Node::Edge(Edge::WordEnd),
                '[' => self.set('!')?,
                '(' => self.group(Self::wildcards)?,
                ')' | ']' | '}' => return Err(BAD_PATTERN),
                '^' => match self.left.next().ok_or(BAD_PATTERN)? {
                    't' => self.letter('\t'),
                    'l' => self.letter('\n'),
                    '^' => self.letter('^'),
                    's' => self.letter('\u{a0}'),
                    '~' => self.letter('\u{2011}'),
                    _ => return Err(BAD_PATTERN),
                },
                '\\' => {
                    let c = self.left.next().ok_or(BAD_PATTERN)?;
                    self.letter(escaped(c, false)?)
                }
                c => self.letter(c),
            };
            all.push(node);
        }
        Ok(Node::All(all))
    }

    fn group(&mut self, read: fn(&mut Self) -> Read<Node>) -> Read<Node> {
        self.groups += 1;
        let number = self.groups;
        let node = self.deeper(read)?;
        if !self.take(')') {
            return Err(BAD_PATTERN);
        }
        Ok(Node::Group(Box::new(node), number))
    }

    /// A regular expression, to the end or to the end of a group.
    fn expression(&mut self) -> Read<Node> {
        let mut ways = vec![];
        loop {
            let mut all: Vec<Node> = vec![];
            while let Some(c) = self
                .left
                .next_if(|c| *c != '|' && (self.depth == 0 || *c != ')'))
            {
                let times = match c {
                    '*' => Some((0, None)),
                    '+' => Some((1, None)),
                    '?' => Some((0, Some(1))),
                    '{' => Some(self.times()?),
                    _ => None,
                };
                if let Some((least, most)) = times {
                    let greedy = !self.take('?');
                    let node = Self::repeat(all.pop(), least, most, greedy)?;
                    all.push(node);
                    continue;
                }
                all.push(match c {
                    '.' => Node::One(Set::any()),
                    '^' => Node::Edge(Edge::TextStart),
                    '$' => Node::Edge(Edge::TextEnd),
                    '[' => self.set('^')?,
                    '(' if self.take('?') => {
                        // Only a group without a number. A look around would
                        // cost more than one pass over the text.
                        if !self.take(':') {
                            return Err(BAD_PATTERN);
                        }
                        let node = self.deeper(Self::expression)?;
                        if !self.take(')') {
                            return Err(BAD_PATTERN);
                        }
                        node
                    }
                    '(' => self.group(Self::expression)?,
                    ')' | ']' | '}' => return Err(BAD_PATTERN),
                    '\\' => match self.left.next().ok_or(BAD_PATTERN)? {
                        'b' => Node::Edge(Edge::Word),
                        'B' => Node::Edge(Edge::NotWord),
                        c => match class(c) {
                            Some((kind, is)) => Node::One(Set::of(kind, is)),
                            None => self.letter(escaped(c, true)?),
                        },
                    },
                    c => self.letter(c),
                });
            }
            ways.push(Node::All(all));
            if !self.take('|') {
                break;
            }
        }
        Ok(if ways.len() == 1 {
            ways.swap_remove(0)
        } else {
            Node::Any(ways)
        })
    }
}

fn class(c: char) -> Option<(Kind, bool)> {
    Some(match c {
        'd' => (Kind::Digit, true),
        'D' => (Kind::Digit, false),
        'w' => (Kind::Word, true),
        'W' => (Kind::Word, false),
        's' => (Kind::Space, true),
        'S' => (Kind::Space, false),
        _ => return None,
    })
}

/// The character after a backslash. A number would be what a group found,
/// which only a replacement can use.
fn escaped(c: char, expression: bool) -> Read<char> {
    match c {
        't' if expression => Ok('\t'),
        'n' if expression => Ok('\n'),
        c if c.is_alphanumeric() => Err(BAD_PATTERN),
        c => Ok(c),
    }
}

/// Write out a pattern as steps.
fn write(node: &Node, out: &mut Vec<Step>) -> Read<()> {
    if out.len() >= MAX_PROGRAM {
        return Err(LARGE_PATTERN);
    }
    match node {
        Node::One(set) => out.push(Step::One(set.clone())),
        Node::Edge(edge) => out.push(Step::Edge(*edge)),
        Node::All(all) => {
            for node in all {
                write(node, out)?
            }
        }
        Node::Group(node, number) => {
            let slot = number * 2;
            let kept = slot < SLOTS;
            if kept {
                out.push(Step::Save(slot))
            }
            write(node, out)?;
            if kept {
                out.push(Step::Save(slot + 1))
            }
        }
        Node::Any(ways) => {
            let mut ends = vec![];
            for (i, way) in ways.iter().enumerate() {
                if i + 1 == ways.len() {
                    write(way, out)?;
                    break;
                }
                let split = out.len();
                out.push(Step::Split(split + 1, 0));
                write(way, out)?;
                ends.push(out.len());
                out.push(Step::Jump(0));
                out[split] = Step::Split(split + 1, out.len());
            }
            let end = out.len();
            for at in ends {
                out[at] = Step::Jump(end)
            }
        }
        Node::Repeat {
            node,
            least,
            most,
            greedy,
        } => {
            let choice = |stay: usize, leave: usize| {
                if *greedy {
                    Step::Split(stay, leave)
                } else {
                    Step::Split(leave, stay)
                }
            };
            for _ in 0..*least {
                let before = out.len();
                write(node, out)?;
                if out.len() == before {
                    // Nothing, however often: `(?:){255}` in another of it
                    // would be written for hours.
                    break;
                }
            }
            match most {
                None => {
                    let split = out.len();
                    out.push(Step::Jump(0));
                    write(node, out)?;
                    out.push(Step::Jump(split));
                    out[split] = choice(split + 1, out.len());
                }
                Some(most) => {
                    let mut splits = vec![];
                    for _ in *least..*most {
                        splits.push(out.len());
                        out.push(Step::Jump(0));
                        write(node, out)?;
                    }
                    let end = out.len();
                    for split in splits {
                        out[split] = choice(split + 1, end)
                    }
                }
            }
        }
    }
    Ok(())
}

/// The ways through the program that go on, the best one first.
struct Ways {
    all: Vec<(usize, Slots)>,
    /// The turn each step was last reached in.
    seen: Vec<u64>,
    turn: u64,
}
impl Ways {
    fn new(len: usize) -> Self {
        Self {
            all: Vec::with_capacity(len),
            seen: vec![0; len],
            turn: 1,
        }
    }
    fn clear(&mut self) {
        self.all.clear();
        self.turn += 1;
    }
}

struct Search<'a> {
    program: &'a [Step],
    text: &'a [Letter],
    exact: bool,
    left: u64,
    stack: Vec<(usize, Slots)>,
}

impl Search<'_> {
    fn holds(&self, edge: Edge, at: usize) -> bool {
        let word = |at: Option<usize>| {
            at.and_then(|at| self.text.get(at))
                .is_some_and(|l| in_word(l.raw))
        };
        let (before, after) = (word(at.checked_sub(1)), word(Some(at)));
        match edge {
            Edge::TextStart => at == 0,
            Edge::TextEnd => at == self.text.len(),
            Edge::WordStart => !before && after,
            Edge::WordEnd => before && !after,
            Edge::Word => before != after,
            Edge::NotWord => before == after,
        }
    }

    /// Go from this step to all that read a character next.
    fn reach(&mut self, ways: &mut Ways, step: usize, at: usize, slots: Slots) {
        self.stack.push((step, slots));
        while let Some((step, mut slots)) = self.stack.pop() {
            if std::mem::replace(&mut ways.seen[step], ways.turn) == ways.turn {
                continue;
            }
            self.left = self.left.saturating_sub(1);
            match &self.program[step] {
                Step::Jump(to) => self.stack.push((*to, slots)),
                Step::Split(first, other) => {
                    self.stack.push((*other, slots));
                    self.stack.push((*first, slots));
                }
                Step::Save(slot) => {
                    slots[*slot] = at as u32;
                    self.stack.push((step + 1, slots));
                }
                Step::Edge(edge) => {
                    if self.holds(*edge, at) {
                        self.stack.push((step + 1, slots))
                    }
                }
                Step::One(_) | Step::Found => ways.all.push((step, slots)),
            }
        }
    }

    /// The first match from here on. What is before is still there to see for
    /// an edge.
    fn next(&mut self, ways: &mut [Ways; 2], from: usize) -> Option<Slots> {
        let mut best = None;
        let [now, then] = ways;
        now.clear();
        for at in from..=self.text.len() {
            if best.is_none() && self.text.get(at).is_none_or(|l| l.opens) {
                let mut slots = [UNSET; SLOTS];
                slots[0] = at as u32;
                self.reach(now, 0, at, slots);
            }
            if now.all.is_empty() && best.is_some() {
                break;
            }
            if self.left == 0 {
                break;
            }
            then.clear();
            for &(step, mut slots) in &now.all {
                match &self.program[step] {
                    Step::One(set) => {
                        let letter = self.text.get(at);
                        if letter.is_some_and(|l| set.takes(l, self.exact)) {
                            self.reach(then, step + 1, at + 1, slots)
                        }
                    }
                    // It would end inside a letter. Another way may not.
                    _ if at > slots[0] as usize && !self.text[at - 1].closes => (),
                    _ => {
                        slots[1] = at as u32;
                        best = Some(slots);
                        // The others come after this one.
                        break;
                    }
                }
            }
            std::mem::swap(now, then);
        }
        best
    }
}

impl Pattern {
    pub fn read(typed: &str, wildcards: bool, exact: bool, whole: bool) -> Read<Self> {
        if typed.chars().count() > MAX_PATTERN {
            return Err(LARGE_PATTERN);
        }
        let mut reader = Reader {
            left: typed.chars().peekable(),
            exact,
            groups: 0,
            depth: 0,
        };
        let node = if wildcards {
            reader.wildcards()?
        } else {
            reader.expression()?
        };
        if reader.left.next().is_some() {
            return Err(BAD_PATTERN);
        }
        let mut program = vec![];
        write(&node, &mut program)?;
        program.push(Step::Found);
        tracing::debug!(
            wildcards,
            exact,
            steps = program.len(),
            groups = reader.groups,
            "search pattern read"
        );
        Ok(Self {
            program,
            exact,
            divided: typed.contains('\u{ad}'),
            wildcards,
            whole,
            groups: reader.groups,
            cut: Cell::new(false),
            last: RefCell::new(None),
        })
    }

    pub fn is_cut(&self) -> bool {
        self.cut.get()
    }

    fn letters(&self, text: &str) -> Vec<Letter> {
        let (compared, map) = if !self.exact {
            crate::normalize(text)
        } else if self.divided {
            let whole = |(i, c): (usize, char)| vec![(i, i + c.len_utf8()); c.len_utf8()];
            (
                text.to_owned(),
                text.char_indices().flat_map(whole).collect(),
            )
        } else {
            undivided(text)
        };
        let edge = edges(text, self.whole);
        let mut letters: Vec<Letter> = compared
            .char_indices()
            .map(|(i, is)| {
                // Marks that are left out go with the last byte of their letter.
                let (from, to) = (map[i].0, map[i + is.len_utf8() - 1].1);
                Letter {
                    is,
                    raw: text[from..].chars().next().unwrap_or(is),
                    from,
                    to,
                    opens: edge(from),
                    closes: edge(to),
                }
            })
            .collect();
        // One letter that stands for two, as ß does, is found whole.
        for i in 1..letters.len() {
            if letters[i - 1].from == letters[i].from {
                letters[i - 1].closes = false;
                letters[i].opens = false;
            }
        }
        letters
    }

    fn search<'a>(&'a self, text: &'a [Letter]) -> Search<'a> {
        let work = (text.len() as u64 + 1) * self.program.len() as u64;
        Search {
            program: &self.program,
            text,
            exact: self.exact,
            left: (work * 8 + 10_000).min(MAX_STEPS),
            stack: vec![],
        }
    }

    /// Every match in `text` that has something in it, in order.
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        let letters = self.letters(text);
        let mut search = self.search(&letters);
        let len = self.program.len();
        let mut ways = [Ways::new(len), Ways::new(len)];
        let mut found = vec![];
        let mut from = 0;
        while from < letters.len() {
            let Some(slots) = search.next(&mut ways, from) else {
                break;
            };
            let (start, end) = (slots[0] as usize, slots[1] as usize);
            if start == end {
                from = end + 1;
                continue;
            }
            from = end;
            found.push(letters[start].from..letters[end - 1].to);
        }
        if search.left == 0 {
            self.cut.set(true);
            tracing::warn!(
                letters = letters.len(),
                steps = len,
                found = found.len(),
                "search stopped at its limit"
            );
        }
        found
    }

    /// The letters of a text that has more than one match to replace.
    fn letters_again(&self, text: &str) -> Letters {
        let mut last = self.last.borrow_mut();
        if let Some((_, letters)) = last.as_ref().filter(|(own, _)| own == text) {
            return letters.clone();
        }
        let letters: Letters = self.letters(text).into();
        *last = Some((text.to_owned(), letters.clone()));
        letters
    }

    /// What a replacement says, piece by piece.
    fn pieces(&self, with: &str) -> Vec<Piece> {
        let digit = |c: char| c.to_digit(10).map(|n| n as usize);
        let mut all = vec![];
        let mut left = with.chars().peekable();
        while let Some(c) = left.next() {
            let next = left.peek().copied();
            let number = next.and_then(digit).filter(|n| *n > 0 || !self.wildcards);
            let piece = match (c, next) {
                ('\\', _) | ('$', _) if number.is_some() && (c == '\\' || !self.wildcards) => {
                    Piece::Group(number.unwrap_or(0))
                }
                ('\\', Some('t')) if !self.wildcards => Piece::Letter('\t'),
                ('\\', Some(own)) if !own.is_alphanumeric() => Piece::Letter(own),
                ('$', Some('$')) if !self.wildcards => Piece::Letter('$'),
                ('$' | '^', Some('&')) if (c == '^') == self.wildcards => Piece::Group(0),
                ('^', Some('t')) if self.wildcards => Piece::Letter('\t'),
                ('^', Some('^')) if self.wildcards => Piece::Letter('^'),
                ('^', Some('s')) if self.wildcards => Piece::Letter('\u{a0}'),
                _ => {
                    all.push(Piece::Letter(c));
                    continue;
                }
            };
            all.push(piece);
            left.next();
        }
        all
    }

    /// Refuse a replacement with a group that is not in the pattern. With
    /// nothing in its place the text of every match would be lost.
    pub fn fits(&self, with: &str) -> Read<()> {
        let missing = |piece: &Piece| matches!(piece, Piece::Group(n) if *n > self.groups);
        if self.pieces(with).iter().any(missing) {
            tracing::debug!(
                groups = self.groups,
                "a replacement asks for a group that is not there"
            );
            return Err(NO_GROUP);
        }
        Ok(())
    }

    /// What `with` makes of the match that is here in `text`, with the text of
    /// its groups. The pattern reads the match where it stands: alone, it
    /// could be found another way, as `foo` of `afoo` is by `^(foo)|(foo)`.
    pub fn replacement(&self, text: &str, range: Range<usize>, with: &str) -> String {
        if !with.contains(['\\', '^', '$']) {
            return with.to_owned();
        }
        let found = text.get(range.clone()).unwrap_or_default();
        let letters = self.letters_again(text);
        let len = self.program.len();
        let mut ways = [Ways::new(len), Ways::new(len)];
        let from = letters.partition_point(|l| l.from < range.start);
        let slots = self
            .search(&letters)
            .next(&mut ways, from)
            .filter(|slots| slots[0] as usize == from)
            .unwrap_or([UNSET; SLOTS]);
        let group = |number: usize| {
            let (start, end) = (slots[number * 2] as usize, slots[number * 2 + 1] as usize);
            if number == 0 {
                return found;
            }
            // A group that found nothing gives nothing.
            match (letters.get(start), end.checked_sub(1)) {
                (Some(first), Some(last)) if start < end => letters
                    .get(last)
                    .and_then(|last| text.get(first.from..last.to))
                    .unwrap_or_default(),
                _ => "",
            }
        };
        let mut out = String::new();
        for piece in self.pieces(with) {
            match piece {
                Piece::Letter(c) => out.push(c),
                Piece::Group(number) => out.push_str(group(number)),
            }
        }
        out
    }
}
