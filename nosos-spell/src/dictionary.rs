// SPDX-License-Identifier: MPL-2.0
//! A word list and the rules for the forms of its words.
//!
//! The `.dic` file has a word on each line, with the names of the rules that
//! hold for it: `create/XKVNGADS`. The `.aff` file has the rules: what to take
//! off the word, what to add and which endings it is for. This reads the part
//! of the format that the lists in `words` use.
use std::collections::HashMap;

/// The name of a rule: one letter, or two.
pub(crate) type Flag = u16;

/// A word of the list: where it is in the text, and its rules.
struct Entry {
    start: u32,
    len: u8,
    flags: u16,
}

/// One character of the condition of a rule.
enum Class {
    Any,
    In(Vec<char>),
    Not(Vec<char>),
}

/// One way to make a form: "y" off, "ies" on, for words that end in a
/// consonant and "y".
pub(crate) struct Affix {
    pub flag: Flag,
    /// It may stand with one at the other end of the word.
    pub cross: bool,
    pub strip: String,
    pub add: String,
    when: Vec<Class>,
    /// The rules that hold for the form it makes.
    pub next: u16,
}

/// Affixes by the letter of theirs that is at the end of the word.
#[derive(Default)]
pub(crate) struct Affixes {
    pub all: Vec<Affix>,
    by_letter: HashMap<char, Vec<u16>>,
    empty: Vec<u16>,
}

#[derive(Default)]
pub struct Dictionary {
    text: String,
    entries: Vec<Entry>,
    /// Where an entry is, plus one, by the hash of its word.
    table: Vec<u32>,
    flags: Vec<Vec<Flag>>,
    pub(crate) suffixes: Affixes,
    pub(crate) prefixes: Affixes,
    /// Marks that make no difference, such as Arabic vowels.
    ignore: Vec<char>,
    /// Other ways to write a letter.
    pub(crate) convert: Vec<(String, String)>,
    /// Mistakes people make, and what was meant.
    pub(crate) replace: Vec<(String, String)>,
    /// Letters that are taken for each other.
    pub(crate) alike: Vec<Vec<char>>,
    /// The letters of the language, the most used first.
    pub(crate) letters: Vec<char>,
    /// Words that are right but not to be suggested.
    quiet: Option<Flag>,
    /// Words that are only parts of others.
    part: Option<Flag>,
}

fn hash(word: &str) -> u64 {
    let mut h = 0u64;
    for b in word.bytes() {
        h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95)
    }
    h ^ (h >> 32)
}

impl Class {
    fn read(text: &str) -> Vec<Self> {
        let mut classes = vec![];
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            classes.push(match c {
                '.' => Self::Any,
                '[' => {
                    let set: Vec<char> = chars.by_ref().take_while(|c| *c != ']').collect();
                    match set.split_first() {
                        Some(('^', rest)) => Self::Not(rest.to_vec()),
                        _ => Self::In(set),
                    }
                }
                c => Self::In(vec![c]),
            })
        }
        classes
    }
    fn holds(&self, c: char) -> bool {
        match self {
            Self::Any => true,
            Self::In(set) => set.contains(&c),
            Self::Not(set) => !set.contains(&c),
        }
    }
}

impl Affix {
    /// Whether the rule is for this word, by its end (or its beginning).
    pub fn suits(&self, word: &str, suffix: bool) -> bool {
        if suffix {
            let mut chars = word.chars().rev();
            let mut when = self.when.iter().rev();
            when.all(|class| match (class, chars.next()) {
                (Class::Any, _) => true,
                (class, c) => c.is_some_and(|c| class.holds(c)),
            })
        } else {
            let mut chars = word.chars();
            self.when.iter().all(|class| match (class, chars.next()) {
                (Class::Any, _) => true,
                (class, c) => c.is_some_and(|c| class.holds(c)),
            })
        }
    }
}

impl Affixes {
    fn push(&mut self, affix: Affix, suffix: bool) {
        let mut chars = affix.add.chars();
        let at = if suffix {
            chars.next_back()
        } else {
            chars.next()
        };
        // The lists have a few thousand rules at most.
        let Ok(i) = u16::try_from(self.all.len()) else {
            return;
        };
        match at {
            Some(c) => self.by_letter.entry(c).or_default().push(i),
            None => self.empty.push(i),
        }
        self.all.push(affix);
    }
    /// The affixes this word may have.
    fn on<'a>(&'a self, word: &str, suffix: bool) -> impl Iterator<Item = &'a Affix> + 'a {
        let mut chars = word.chars();
        let at = if suffix {
            chars.next_back()
        } else {
            chars.next()
        };
        let some = at.and_then(|c| self.by_letter.get(&c));
        let some = some.map_or(&[][..], |v| v);
        some.iter()
            .chain(&self.empty)
            .map(|i| &self.all[usize::from(*i)])
    }
}

impl Dictionary {
    /// Read a word list and its rules.
    pub fn new(rules: &str, list: &str) -> Self {
        let mut new = Self::default();
        let mut known = HashMap::new();
        let names = new.read_rules(rules, &mut known);
        new.read_list(list, names, &mut known);
        new
    }

    /// Read the rules. Gives whether names have two letters, and whether sets
    /// of them have numbers.
    fn read_rules(&mut self, rules: &str, known: &mut HashMap<String, u16>) -> (bool, bool) {
        let mut long = false;
        let mut aliases = false;
        // The rules of each name say once whether they stand with others.
        let mut cross = HashMap::new();
        self.flag_set("", false, known);
        let ignore = rules.lines().find_map(|l| l.strip_prefix("IGNORE"));
        self.ignore = ignore.unwrap_or_default().trim().chars().collect();
        for line in rules.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let Some((name, rest)) = fields.split_first() else {
                continue;
            };
            match (*name, rest) {
                ("FLAG", ["long", ..]) => long = true,
                ("AF", [flags, ..]) => {
                    if aliases {
                        let flags = flags_of(flags, long);
                        self.flags.push(flags);
                    }
                    // The first line is how many there are.
                    aliases = true;
                }
                ("NOSUGGEST", [flag, ..]) => self.quiet = flags_of(flag, long).pop(),
                ("ONLYINCOMPOUND", [flag, ..]) => self.part = flags_of(flag, long).pop(),
                ("TRY", [letters, ..]) => {
                    self.letters = letters
                        .chars()
                        .filter(|c| c.is_alphabetic() && !c.is_uppercase())
                        .filter(|c| !self.ignore.contains(c))
                        .collect()
                }
                ("MAP", [set, ..]) if set.chars().any(char::is_alphabetic) => {
                    self.alike.push(set.chars().collect())
                }
                ("REP", [from, to, ..]) => {
                    self.replace.push((from.to_string(), to.replace('_', " ")))
                }
                ("ICONV", [from, to, ..]) => self.convert.push((from.to_string(), to.to_string())),
                ("SFX" | "PFX", [flag, yes @ ("Y" | "N"), count, ..])
                    if count.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    cross.insert(flag.to_string(), *yes == "Y");
                }
                ("SFX" | "PFX", [flag, strip, add, rest @ ..]) => {
                    let suffix = *name == "SFX";
                    let when = rest.first().filter(|w| !w.starts_with('#'));
                    let (add, next) = add.split_once('/').unwrap_or((add, ""));
                    let next = if next.is_empty() {
                        0
                    } else if let (true, Ok(i)) = (aliases, next.parse()) {
                        i
                    } else {
                        self.flag_set(next, long, known)
                    };
                    let text = |s: &str| {
                        if s == "0" {
                            String::new()
                        } else {
                            self.plain(s)
                        }
                    };
                    let Some(name) = flags_of(flag, long).pop() else {
                        continue;
                    };
                    let affix = Affix {
                        flag: name,
                        cross: cross.get(*flag).copied().unwrap_or(false),
                        strip: text(strip),
                        add: text(add),
                        when: when.map_or(vec![], |w| Class::read(w)),
                        next,
                    };
                    if suffix {
                        self.suffixes.push(affix, true)
                    } else {
                        self.prefixes.push(affix, false)
                    }
                }
                _ => {}
            }
        }
        // Rules that stand for sets are by number, so the set must be there.
        let sets = self.flags.len();
        for affix in self.suffixes.all.iter_mut().chain(&mut self.prefixes.all) {
            if usize::from(affix.next) >= sets {
                affix.next = 0
            }
        }
        (long, aliases)
    }

    fn read_list(
        &mut self,
        list: &str,
        (long, aliases): (bool, bool),
        known: &mut HashMap<String, u16>,
    ) {
        self.text.reserve(list.len());
        for line in list.lines().skip(1) {
            let line = line.split('\t').next().unwrap_or_default().trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (word, flags) = line.split_once('/').unwrap_or((line, ""));
            let flags = match flags.parse::<u16>() {
                Ok(i) if aliases && usize::from(i) < self.flags.len() => i,
                _ if flags.is_empty() => 0,
                _ => self.flag_set(flags, long, known),
            };
            let start = self.text.len();
            let ignore = &self.ignore;
            self.text
                .extend(word.chars().filter(|c| !ignore.contains(c)));
            let (Ok(start), Ok(len)) =
                (u32::try_from(start), u8::try_from(self.text.len() - start))
            else {
                self.text.truncate(start);
                continue;
            };
            if len > 0 {
                self.entries.push(Entry { start, len, flags })
            }
        }
        let size = (self.entries.len() * 2).next_power_of_two().max(8);
        self.table = vec![0; size];
        for i in 0..self.entries.len() {
            let mut at = hash(self.word(i)) as usize & (size - 1);
            while self.table[at] != 0 {
                at = (at + 1) & (size - 1)
            }
            self.table[at] = i as u32 + 1;
        }
    }

    /// The number of a set of rules, so that each is kept once.
    fn flag_set(&mut self, text: &str, long: bool, known: &mut HashMap<String, u16>) -> u16 {
        if let Some(i) = known.get(text) {
            return *i;
        }
        let Ok(i) = u16::try_from(self.flags.len()) else {
            return 0;
        };
        self.flags.push(flags_of(text, long));
        known.insert(text.to_owned(), i);
        i
    }

    fn word(&self, entry: usize) -> &str {
        let e = &self.entries[entry];
        let start = e.start as usize;
        &self.text[start..start + usize::from(e.len)]
    }
    pub(crate) fn has(&self, set: u16, flag: Flag) -> bool {
        self.flags[usize::from(set)].contains(&flag)
    }
    /// The words of the list, with their rules.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, u16)> {
        (0..self.entries.len()).map(|i| (self.word(i), self.entries[i].flags))
    }

    /// Whether the list has this very word, with rules that pass.
    fn stem(&self, word: &str, pass: impl Fn(u16) -> bool) -> bool {
        if self.table.is_empty() {
            return false;
        }
        let mask = self.table.len() - 1;
        let mut at = hash(word) as usize & mask;
        while self.table[at] != 0 {
            let i = self.table[at] as usize - 1;
            if self.word(i) == word && pass(self.entries[i].flags) {
                return true;
            }
            at = (at + 1) & mask
        }
        false
    }

    /// The words this one can be a form of, with the rule that makes it.
    fn without<'a>(&'a self, word: &str, suffix: bool) -> Vec<(String, &'a Affix)> {
        let affixes = if suffix {
            &self.suffixes
        } else {
            &self.prefixes
        };
        affixes
            .on(word, suffix)
            .filter_map(|affix| {
                let rest = if suffix {
                    word.strip_suffix(&*affix.add)?
                } else {
                    word.strip_prefix(&*affix.add)?
                };
                if rest.is_empty() {
                    return None;
                }
                let stem = if suffix {
                    format!("{rest}{}", affix.strip)
                } else {
                    format!("{}{rest}", affix.strip)
                };
                affix.suits(&stem, suffix).then_some((stem, affix))
            })
            .collect()
    }

    /// Whether this is a word of the list or a form of one, as it is written.
    pub(crate) fn is_word(&self, word: &str) -> bool {
        let part = |set| self.part.is_some_and(|part| self.has(set, part));
        if self.stem(word, |set| !part(set)) {
            return true;
        }
        let endings = self.without(word, true);
        for (stem, s) in &endings {
            if self.stem(stem, |set| self.has(set, s.flag) && !part(set)) {
                return true;
            }
            // Two endings, one after the other.
            for (stem, first) in self.without(stem, true) {
                if self.has(first.next, s.flag) && self.stem(&stem, |set| self.has(set, first.flag))
                {
                    return true;
                }
            }
        }
        for (rest, p) in self.without(word, false) {
            if self.stem(&rest, |set| self.has(set, p.flag) && !part(set)) {
                return true;
            }
            if !p.cross {
                continue;
            }
            for (stem, s) in self.without(&rest, true) {
                if !s.cross {
                    continue;
                }
                let lets = self.has(s.next, p.flag);
                if self.stem(&stem, |set| {
                    (self.has(set, s.flag) || self.has(p.next, s.flag))
                        && (lets || self.has(set, p.flag))
                }) {
                    return true;
                }
                for (stem, first) in self.without(&stem, true) {
                    if !self.has(first.next, s.flag) {
                        continue;
                    }
                    let lets = lets || self.has(first.next, p.flag);
                    if self.stem(&stem, |set| {
                        self.has(set, first.flag) && (lets || self.has(set, p.flag))
                    }) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Whether the word is right but not to be suggested.
    pub(crate) fn is_quiet(&self, word: &str) -> bool {
        let quiet = |set| self.quiet.is_some_and(|q| self.has(set, q));
        self.stem(word, quiet)
            || (self.without(word, true).iter()).any(|(stem, _)| self.stem(stem, quiet))
    }

    /// Text without the marks that make no difference.
    pub(crate) fn plain(&self, text: &str) -> String {
        text.chars().filter(|c| !self.ignore.contains(c)).collect()
    }
    /// A word as the list writes its letters.
    pub(crate) fn normal(&self, word: &str) -> String {
        let mut word = self.plain(word);
        for (from, to) in &self.convert {
            if word.contains(&**from) {
                word = word.replace(&**from, to)
            }
        }
        word
    }

    /// Whether a word is spelled right. A word at the start of a sentence or in
    /// capitals is looked for in small letters too.
    pub fn knows(&self, word: &str) -> bool {
        let word = self.normal(word);
        word.is_empty()
            || self.is_word(&word)
            || match Case::of(&word) {
                Case::Title => self.is_word(&word.to_lowercase()),
                Case::Upper => {
                    let small = word.to_lowercase();
                    self.is_word(&small) || self.is_word(&title(&small))
                }
                Case::Other => false,
            }
    }
}

fn flags_of(text: &str, long: bool) -> Vec<Flag> {
    let bytes = text.as_bytes();
    if long {
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_be_bytes(*b))
            .collect()
    } else {
        bytes.iter().map(|b| u16::from(*b)).collect()
    }
}

/// How a word uses capitals.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    Title,
    Upper,
    Other,
}
impl Case {
    pub fn of(word: &str) -> Self {
        let mut letters = word.chars().filter(|c| c.is_alphabetic());
        if !letters.next().is_some_and(char::is_uppercase) {
            return Self::Other;
        }
        let (mut small, mut large) = (false, false);
        for c in letters {
            small |= c.is_lowercase();
            large |= c.is_uppercase();
        }
        match (small, large) {
            (false, true) => Self::Upper,
            (_, false) => Self::Title,
            _ => Self::Other,
        }
    }
    /// Write a word the same way.
    pub fn give(self, word: &str) -> String {
        match self {
            Self::Title => title(word),
            Self::Upper => word.to_uppercase(),
            Self::Other => word.to_owned(),
        }
    }
}
pub(crate) fn title(word: &str) -> String {
    let mut chars = word.chars();
    let first = chars.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(chars).collect()
}
