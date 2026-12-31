// SPDX-License-Identifier: MPL-2.0
//! Where some words are in a text, and what takes their place.
use nosos_core::{Color, Format, Paragraph};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

mod pattern;
use pattern::Pattern;
pub(crate) use pattern::{BAD_PATTERN, LARGE_PATTERN, NO_GROUP};

/// How what the user typed is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Words,
    /// The wildcards of Word.
    Wildcards,
    Expression,
}

/// What the user looks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Query {
    /// The words, normalized unless the match is exact.
    words: String,
    /// Capitals, vowel marks, tatweel and the forms of alef count.
    exact: bool,
    /// Only whole words, not part of a longer one.
    whole: bool,
    /// What the words say when they are a pattern.
    pattern: Option<Pattern>,
    /// How the text has to look.
    look: Look,
}

/// The style a paragraph or some text has to have: those of one name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Worn {
    pub ids: Vec<Arc<str>>,
    /// The heading level of a file without that style.
    pub level: u8,
    /// It is the one of paragraphs that name none.
    pub plain: bool,
}

/// How text has to look to be found. What is not said does not count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Look {
    pub paragraph: Option<Worn>,
    pub character: Option<Worn>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    /// The name of the font, in small letters.
    pub font: Option<String>,
    /// In half points, as the file has it.
    pub size: Option<u32>,
    pub color: Option<Option<Color>>,
    pub highlight: Option<Option<Color>>,
}

impl Look {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// How many conditions there are.
    pub fn count(&self) -> usize {
        [
            self.paragraph.is_some(),
            self.character.is_some(),
            self.bold.is_some(),
            self.italic.is_some(),
            self.underline.is_some(),
            self.font.is_some(),
            self.size.is_some(),
            self.color.is_some(),
            self.highlight.is_some(),
        ]
        .iter()
        .filter(|said| **said)
        .count()
    }

    fn on_paragraph(&self, f: &Format) -> bool {
        self.paragraph.as_ref().is_none_or(|worn| {
            if f.style_id.is_empty() {
                let level = if f.heading <= 6 { f.heading } else { 0 };
                return if level == 0 {
                    worn.plain
                } else {
                    worn.level == level
                };
            }
            worn.ids.contains(&f.style_id)
        })
    }

    fn on_text(&self, f: &Format) -> bool {
        let is = |wanted: Option<bool>, has: bool| wanted.is_none_or(|wanted| wanted == has);
        // Arabic text has a weight, a size and a font of its own.
        let (bold, italic, size) = if f.rtl {
            (
                f.cs_bold.unwrap_or(f.bold),
                f.cs_italic.unwrap_or(f.italic),
                f.cs_size.or(f.size),
            )
        } else {
            (f.bold, f.italic, f.size)
        };
        let fonts = if f.rtl && !f.cs_font.is_empty() {
            [&f.cs_font, &f.cs_font]
        } else {
            [&f.font, &f.western_font]
        };
        is(self.bold, bold)
            && is(self.italic, italic)
            && is(self.underline, f.underline)
            && self.size.is_none_or(|wanted| {
                // Text that names no size has 12 points.
                wanted == (size.unwrap_or(12.) * 2.).round() as u32
            })
            && self
                .font
                .as_ref()
                .is_none_or(|wanted| fonts.iter().any(|font| font.to_lowercase() == *wanted))
            && self.color.is_none_or(|wanted| wanted == f.color)
            && self.highlight.is_none_or(|wanted| wanted == f.highlight)
            && self
                .character
                .as_ref()
                .is_none_or(|worn| worn.ids.contains(&f.char_style))
    }
}

/// A vowel mark or an accent, which belongs to the letter before it. The
/// joiners also belong to it, but they are no part of its spelling.
fn is_mark(c: char) -> bool {
    !matches!(c, '\u{200c}' | '\u{200d}')
        && !c.is_control()
        && UnicodeSegmentation::graphemes(format!("a{c}").as_str(), true).count() == 1
}

/// A sign that is drawn around the digits after it, as the end of an ayah is.
fn is_sign(c: char) -> bool {
    !c.is_control() && UnicodeSegmentation::graphemes(format!("{c}a").as_str(), true).count() == 1
}

/// The text without the places where a word may be divided, which nobody sees,
/// and where each byte of it comes from.
fn undivided(text: &str) -> (String, Vec<(usize, usize)>) {
    let mut out = String::new();
    let mut offsets = Vec::<(usize, usize)>::new();
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        if c != '\u{ad}' {
            out.push(c);
            offsets.resize(out.len(), (i, end))
        } else if let Some(pair) = offsets.last_mut() {
            pair.1 = end
        }
    }
    (out, offsets)
}

/// Leave out what begins or ends inside a word.
fn keep_words(text: &str, found: &mut Vec<Range<usize>>) {
    let mut bounds: Vec<usize> = text.split_word_bound_indices().map(|(i, _)| i).collect();
    bounds.push(text.len());
    let edge = |at| bounds.binary_search(&at).is_ok();
    found.retain(|r| edge(r.start) && edge(r.end));
}

/// Where a match of a pattern may begin and end in this text: not inside a
/// letter with its marks, nor inside an emoji that is joined from several, and
/// not inside a word when only `whole` words are looked for.
fn edges(text: &str, whole: bool) -> impl Fn(usize) -> bool + '_ {
    let marked = |starts: Vec<usize>| {
        let mut bounds = vec![false; text.len() + 1];
        bounds[text.len()] = true;
        for at in starts {
            bounds[at] = true
        }
        bounds
    };
    let letters =
        (!text.is_ascii()).then(|| marked(text.grapheme_indices(true).map(|(i, _)| i).collect()));
    let words = whole.then(|| marked(text.split_word_bound_indices().map(|(i, _)| i).collect()));
    move |at| {
        let letter = letters.as_ref().is_none_or(|bounds| {
            bounds[at]
                // This one parts two letters and belongs to neither, as in Persian.
                || text[at..].starts_with('\u{200c}')
                || text[..at].chars().next_back().is_some_and(is_sign)
        });
        letter && words.as_ref().is_none_or(|bounds| bounds[at])
    }
}

impl Query {
    pub fn new(words: &str, exact: bool, whole: bool) -> Option<Self> {
        let words = if exact {
            words.to_owned()
        } else {
            super::normalize(words).0
        };
        (!words.is_empty()).then_some(Self {
            words,
            exact,
            whole,
            pattern: None,
            look: Look::default(),
        })
    }

    /// What is looked for: words or a pattern, a look, or both. None when
    /// there is neither.
    pub fn read(
        words: &str,
        mode: Mode,
        exact: bool,
        whole: bool,
        look: Look,
    ) -> Result<Option<Self>, &'static str> {
        if words.is_empty() || mode == Mode::Words {
            let query = match Self::new(words, exact, whole) {
                Some(query) => Some(Self { look, ..query }),
                // Words of vowel marks alone say nothing unless they are exact.
                None if !words.is_empty() || look.is_empty() => None,
                None => Some(Self {
                    words: String::new(),
                    exact,
                    whole: false,
                    pattern: None,
                    look,
                }),
            };
            return Ok(query);
        }
        Ok(Some(Self {
            words: words.to_owned(),
            exact,
            whole,
            pattern: Some(Pattern::read(words, mode == Mode::Wildcards, exact, whole)?),
            look,
        }))
    }

    /// The look of the text counts, so text without one cannot be searched.
    pub fn has_look(&self) -> bool {
        !self.look.is_empty()
    }

    /// How many things the look of the text has to be.
    pub fn conditions(&self) -> usize {
        self.look.count()
    }

    /// A text was too long for the pattern, and its end was not searched.
    pub fn is_cut(&self) -> bool {
        self.pattern.as_ref().is_some_and(Pattern::is_cut)
    }

    /// Refuse a replacement with a group that is not in the pattern.
    pub fn fits(&self, with: &str) -> Result<(), &'static str> {
        self.pattern.as_ref().map_or(Ok(()), |p| p.fits(with))
    }

    /// Every place in a paragraph that has the words and the look.
    pub fn matches(&self, p: &Paragraph) -> Vec<Range<usize>> {
        let text = || -> String { p.runs.iter().map(|r| r.text.as_str()).collect() };
        if self.look.is_empty() {
            return self.ranges(&text());
        }
        if !self.look.on_paragraph(&p.format) {
            return vec![];
        }
        // The text that looks so, joined where it goes on.
        let mut good: Vec<Range<usize>> = vec![];
        let mut at = 0;
        for run in &p.runs {
            let start = at;
            at += run.text.len();
            let f = &run.format;
            let own = !f.generated_marker && f.note.is_none() && run.picture.is_none();
            if start == at || !own || !self.look.on_text(f) {
                continue;
            }
            match good.last_mut() {
                Some(last) if last.end == start => last.end = at,
                _ => good.push(start..at),
            }
        }
        if self.words.is_empty() || good.is_empty() {
            return good;
        }
        let mut found = self.ranges(&text());
        found.retain(|r| {
            let at = good.partition_point(|part| part.end < r.end);
            good.get(at)
                .is_some_and(|part| part.start <= r.start && r.end <= part.end)
        });
        found
    }

    /// Every place in `text`, in order, none reaching into the one before.
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        let len = self.words.len();
        if len == 0 {
            return vec![];
        }
        if let Some(pattern) = &self.pattern {
            return pattern.ranges(text);
        }
        let divided = text.contains('\u{ad}') && !self.words.contains('\u{ad}');
        let mut found: Vec<Range<usize>> = if self.exact && !divided {
            text.match_indices(&self.words)
                .map(|(i, _)| i..i + len)
                .collect()
        } else {
            let (text, map) = if self.exact {
                undivided(text)
            } else {
                super::normalize(text)
            };
            text.match_indices(&self.words)
                // One letter that stands for two, as ß does, is found whole.
                .filter(|(i, _)| {
                    let (first, last) = (*i, i + len - 1);
                    (first == 0 || map[first - 1].0 != map[first].0)
                        && map.get(last + 1).is_none_or(|next| next.0 != map[last].0)
                })
                .map(|(i, _)| map[i].0..map[i + len - 1].1)
                .collect()
        };
        if found.is_empty() {
            return found;
        }
        // An accent after the last letter makes another letter of it.
        if !self.words.chars().next_back().is_some_and(is_mark) {
            found.retain(|r| !text[r.end..].chars().next().is_some_and(is_mark));
        }
        if self.whole {
            keep_words(text, &mut found)
        }
        found
    }

    /// What takes the place of the match that is here in `text`. Unless the
    /// match is exact, small letters follow the capitals of what they replace,
    /// as in Word.
    pub fn replacement(&self, text: &str, range: Range<usize>, with: &str) -> String {
        if let Some(pattern) = &self.pattern {
            return pattern.replacement(text, range, with);
        }
        let found = text.get(range).unwrap_or_default();
        if self.exact || with.chars().any(char::is_uppercase) {
            return with.to_owned();
        }
        let mut letters = found.chars().filter(|c| c.is_alphabetic());
        if !letters.next().is_some_and(char::is_uppercase) {
            return with.to_owned();
        }
        let mut rest = letters.peekable();
        if rest.peek().is_some() && rest.all(char::is_uppercase) {
            return with.to_uppercase();
        }
        let mut with = with.chars();
        with.next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .chain(with)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nosos_core::Run;

    fn found<'a>(text: &'a str, words: &str, exact: bool, whole: bool) -> Vec<&'a str> {
        let query = Query::new(words, exact, whole).unwrap();
        query.ranges(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn a_word_that_may_be_divided_is_found_as_it_is_read() {
        let text = "Co\u{ad}operate, co\u{ad}op\u{ad}erate cooperate";
        for whole in [false, true] {
            assert_eq!(found(text, "cooperate", false, whole).len(), 3);
            assert_eq!(
                found(text, "cooperate", true, whole),
                ["co\u{ad}op\u{ad}erate", "cooperate"]
            );
        }
        assert_eq!(found("ور\u{ad}شة é", "ورشة", true, true), ["ور\u{ad}شة"]);
        // The place itself can be looked for.
        assert_eq!(found(text, "Co\u{ad}op", true, false), ["Co\u{ad}op"]);
    }

    #[test]
    fn arabic_matches_by_its_letters_unless_exact() {
        let text = "إلى أحمد واحمد وأَحْمَد وأحـمد";
        assert_eq!(
            found(text, "احمد", false, false),
            ["أحمد", "احمد", "أَحْمَد", "أحـمد"]
        );
        assert_eq!(found(text, "احمد", true, false), ["احمد"]);
        assert_eq!(found(text, "أحمد", true, false), ["أحمد"]);
        assert_eq!(found("كتبَ كتب", "كتب", true, false).len(), 1);
        // Marks and tatweel themselves are found only when exact.
        assert!(Query::new("ـ", false, false).is_none());
        assert_eq!(found("محـمد", "ـ", true, false), ["ـ"]);
        assert_eq!(found("مدّةَ", "ّ", true, false).len(), 1);
    }

    #[test]
    fn whole_words_and_capitals() {
        assert_eq!(found("Cat cats CAT", "cat", false, false).len(), 3);
        assert_eq!(found("Cat cats CAT", "cat", false, true), ["Cat", "CAT"]);
        assert_eq!(found("Cat cats CAT", "Cat", true, true), ["Cat"]);
        assert_eq!(found("كتاب الكتاب كتابان", "كتاب", false, true), ["كتاب"]);
        assert_eq!(found("كِتَاب، والكتاب", "كتاب", false, true), ["كِتَاب"]);
        assert_eq!(found("don't", "don", false, true), [""; 0]);
    }

    #[test]
    fn a_letter_is_found_whole() {
        assert_eq!(found("Straße", "s", false, false), ["S"]);
        assert_eq!(found("Straße", "ss", false, false), ["ß"]);
        assert_eq!(found("cafe\u{301}", "cafe", false, false), [""; 0]);
        assert_eq!(found("می\u{200c}خواهم", "می", false, false), ["می"]);
    }

    #[test]
    fn small_letters_follow_the_capitals() {
        let loose = Query::new("cat", false, false).unwrap();
        assert_eq!(all_of(&loose, "cat", "dog"), "dog");
        assert_eq!(all_of(&loose, "Cat", "dog"), "Dog");
        assert_eq!(all_of(&loose, "CAT", "dog"), "DOG");
        assert_eq!(all_of(&loose, "Cat", "McDog"), "McDog");
        assert_eq!(all_of(&loose, "قطة", "dog"), "dog");
        assert_eq!(all_of(&loose, "Cat", ""), "");
        // Only the match counts, not what is around it.
        assert_eq!(loose.replacement("A CAT IS", 2..5, "dog"), "DOG");
        assert_eq!(loose.replacement("A cat IS", 2..5, "dog"), "dog");
        let exact = Query::new("Cat", true, false).unwrap();
        assert_eq!(all_of(&exact, "Cat", "dog"), "dog");
    }

    /// What takes the place of a match that is all of its text.
    fn all_of(query: &Query, found: &str, with: &str) -> String {
        query.replacement(found, 0..found.len(), with)
    }
    fn read(words: &str, mode: Mode, exact: bool) -> Query {
        let query = Query::read(words, mode, exact, false, Look::default());
        query.unwrap_or_else(|e| panic!("{words}: {e}")).unwrap()
    }
    fn hits<'a>(text: &'a str, words: &str, mode: Mode) -> Vec<&'a str> {
        let found = read(words, mode, false).ranges(text);
        found.into_iter().map(|r| &text[r]).collect()
    }

    fn one(range: Range<usize>) -> Vec<Range<usize>> {
        std::iter::once(range).collect()
    }

    #[test]
    fn the_wildcards_of_word_are_read_as_word_reads_them() {
        let all: &[(&str, &str, &[&str])] = &[
            ("c?t", "cat Cut coat ct", &["cat", "Cut"]),
            ("s*d", "sad started", &["sad", "started"]),
            ("[bc]at", "bat cat rat", &["bat", "cat"]),
            ("[!bc]at", "bat cat rat", &["rat"]),
            ("[q-s]at", "bat cat rat", &["rat"]),
            ("10{2,3}", "10 100 1000 10000", &["100", "1000", "1000"]),
            ("10{2}", "10 100 1000", &["100", "100"]),
            ("10{2,}", "10 100 10000", &["100", "10000"]),
            ("lo@t", "loooot look lt", &["loooot"]),
            ("<pre*>", "prepare spread", &["prepare"]),
            ("<*ing>", "going ingot", &["going"]),
            (r"wh[ao]t\?", "What? whatever", &["What?"]),
            ("a^tb", "a\tb a b", &["a\tb"]),
            ("كت[اب]", "كتاب كتب كتم", &["كتا", "كتب"]),
            ("<كت*ب>", "كِتَاب مكتوب", &["كِتَاب"]),
        ];
        for &(words, text, all) in all {
            assert_eq!(hits(text, words, Mode::Wildcards), all, "{words}");
        }
        // Capitals count only when the match is exact.
        let exact = read("[a-c]at", Mode::Wildcards, true);
        assert_eq!(exact.ranges("Cat bat").len(), 1);
        let whole = Query::read("c?t", Mode::Wildcards, false, true, Look::default());
        assert_eq!(whole.unwrap().unwrap().ranges("cat scat").len(), 1);
    }

    #[test]
    fn a_group_goes_into_the_replacement() {
        let names = read("(<[a-z]@>) (<[a-z]@>)", Mode::Wildcards, false);
        let text = "Ann Lee, Bob Roe";
        let found = names.ranges(text);
        assert_eq!(found, [0..7, 9..16]);
        assert_eq!(names.replacement(text, 0..7, r"\2, \1"), "Lee, Ann");
        assert_eq!(names.replacement(text, 9..16, "[^&]^t^^"), "[Bob Roe]\t^");
        assert_eq!(all_of(&names, "Ann Lee", r"\2 costs $1"), "Lee costs $1");
        let arabic = read("(<*>) (<*>)", Mode::Wildcards, false);
        assert_eq!(all_of(&arabic, "أول ثانٍ", r"\2 \1"), "ثانٍ أول");

        let mail = read(r"(\w+)@(\w+)\.com", Mode::Expression, false);
        let text = "Ann@site.com";
        assert_eq!(mail.ranges(text), one(0..12));
        assert_eq!(
            all_of(&mail, text, r"$2: \1 $$ $&\t"),
            "site: Ann $ Ann@site.com\t"
        );
        // One that found nothing gives nothing.
        let either = read("(a)|(b)", Mode::Expression, false);
        assert_eq!(all_of(&either, "b", "[$1$2]"), "[b]");
    }

    #[test]
    fn a_replacement_only_asks_for_groups_that_are_there() {
        let cases: &[(&str, Mode, &[&str], &[&str])] = &[
            (
                "(foo)",
                Mode::Expression,
                &["$1", r"\1", "$0", "$&", "$$2", r"\\2", "2", "", "$x", "$"],
                &["$2", r"\2", "a $1 b $9", "$25"],
            ),
            ("foo", Mode::Expression, &["$0", "$&"], &["$1", r"\1"]),
            ("(?:foo)", Mode::Expression, &["$&"], &["$1"]),
            // One that a match can do without is there all the same.
            ("(a)|(b)", Mode::Expression, &["$1$2"], &["$3"]),
            ("(foo)?bar", Mode::Expression, &["$1"], &["$2"]),
            (
                "(<*>) (<*>)",
                Mode::Wildcards,
                &[r"\2 \1", "^&", "$3", r"\\3", "^3"],
                &[r"\3", r"\1\9"],
            ),
        ];
        for &(words, mode, good, bad) in cases {
            let query = read(words, mode, false);
            for with in good {
                assert_eq!(query.fits(with), Ok(()), "{words}: {with}");
            }
            for with in bad {
                assert_eq!(query.fits(with), Err(NO_GROUP), "{words}: {with}");
            }
        }
        // Words alone have no groups, and their replacement is read as it is.
        let words = Query::new("foo", false, false).unwrap();
        assert_eq!(words.fits(r"$2 \3"), Ok(()));
        // A group that is there and found nothing gives nothing.
        let without = read("(foo)?bar", Mode::Expression, false);
        assert_eq!(all_of(&without, "bar", "[$1]"), "[]");
        assert_eq!(all_of(&without, "foobar", "[$1]"), "[foo]");
    }

    #[test]
    fn a_pattern_finds_whole_letters_and_whole_emoji() {
        let at_desk = "👩\u{200d}💻";
        let family = "👨\u{200d}👩\u{200d}👧";
        let exact = |words: &str, mode, text: &str| read(words, mode, true).ranges(text);
        for (text, part) in [
            (at_desk, "👩"),
            (at_desk, "💻"),
            (at_desk, "👩\u{200d}"),
            (at_desk, "\u{200d}"),
            (at_desk, "\u{200d}💻"),
            (family, "👩"),
            (family, "👨\u{200d}👩"),
            (family, "👩\u{200d}👧"),
            // The colour of a hand, and half of a flag.
            ("👍🏽", "👍"),
            ("👍🏽", "🏽"),
            ("🇸🇦", "🇸"),
            ("🇸🇦", "🇦"),
            ("cafe\u{301}", "cafe"),
            ("cafe\u{301}", "\u{301}"),
            ("كَتب", "ك"),
            ("كَتب", "\u{64e}"),
            ("كَتب", "\u{64e}ت"),
            ("مدّةَ", "مد"),
            ("مدّةَ", "مدّة"),
        ] {
            for mode in [Mode::Wildcards, Mode::Expression] {
                let line = format!("a {text} b");
                assert!(exact(part, mode, &line).is_empty(), "{text}: {part}");
                // All of it is found.
                let whole = one(2..2 + text.len());
                assert_eq!(exact(text, mode, &line), whole, "{text}");
            }
        }
        // Neither does a character of any kind take a part of one.
        for text in [at_desk, family, "👍🏽", "e\u{301}", "بَ"] {
            assert!(exact("?", Mode::Wildcards, text).is_empty(), "{text}");
            assert!(exact(".", Mode::Expression, text).is_empty(), "{text}");
            assert_eq!(exact(".+", Mode::Expression, text), one(0..text.len()));
        }
        // What stands beside one is still found.
        let line = format!("x{at_desk}x cafe\u{301} cafe");
        assert_eq!(exact("x", Mode::Expression, &line).len(), 2);
        assert_eq!(hits(&line, "cafe", Mode::Expression), ["cafe"]);
        // Without a care for the vowel marks they go with their letter.
        assert_eq!(hits("كِتَاب", "كت", Mode::Expression), ["كِتَ"]);
        // These two stand between letters and are no part of one.
        let persian = "می\u{200c}خواهم";
        assert_eq!(hits(persian, "می", Mode::Expression), ["می"]);
        assert_eq!(hits(persian, "خواهم", Mode::Wildcards), ["خواهم"]);
        assert_eq!(hits("\u{6dd}12 a", r"\d+", Mode::Expression), ["12"]);
    }

    #[test]
    fn an_arabic_match_has_the_marks_of_its_last_letter() {
        for mode in [Mode::Wildcards, Mode::Expression] {
            assert_eq!(hits("قرأ كِتَابٌ جديدًا", "كتاب", mode), ["كِتَابٌ"]);
            assert_eq!(hits("كِتَاب", "كت", mode), ["كِتَ"]);
            assert_eq!(hits("كِتَاب", "ك", mode), ["كِ"]);
            assert_eq!(hits("كِتَاب", "ب", mode), ["ب"]);
            assert_eq!(hits("محـمد", "مح", mode), ["محـ"]);
            // An exact match is one with the same marks.
            let text = "كِتَاب كتاب";
            let marked = "كِتَاب";
            assert_eq!(read(marked, mode, true).ranges(text), one(0..marked.len()));
            let bare = one(marked.len() + 1..text.len());
            assert_eq!(read("كتاب", mode, true).ranges(text), bare);
        }
        // So has a group, wherever it stands in the match.
        let swap = read("(<*>) (<*>)", Mode::Wildcards, false);
        assert_eq!(all_of(&swap, "ثانٍ أول", r"\2 \1"), "أول ثانٍ");
        assert_eq!(all_of(&swap, "أول ثانٍ", r"\2 \1"), "ثانٍ أول");
        let parts = read("(كت)(اب)", Mode::Expression, false);
        assert_eq!(all_of(&parts, "كِتَابٌ", "[$1|$2]"), "[كِتَ|ابٌ]");
        assert_eq!(all_of(&parts, "كِتَابٌ", "<$&>"), "<كِتَابٌ>");
    }

    #[test]
    fn a_search_goes_on_beside_what_it_left_out() {
        let at_desk = "👩\u{200d}💻";
        let both = [Mode::Wildcards, Mode::Expression];
        for (mode, two) in both.into_iter().zip(["??", ".."]) {
            for before in [at_desk, "👍🏽", "x👍🏽", "ab\u{301}\u{302}"] {
                let line = format!("{before}ab");
                let query = read(two, mode, true);
                let at = before.len();
                assert_eq!(query.ranges(&line).last(), Some(&(at..at + 2)), "{line}");
                assert_eq!(hits(&line, two, mode).last(), Some(&"ab"), "{line}");
            }
            // The first one has three characters, and no two of them are a letter.
            let line = format!("{at_desk}ab");
            assert_eq!(hits(&line, two, mode), ["ab"]);
        }
        let line = format!("{at_desk}abc");
        assert_eq!(hits(&line, "...", Mode::Expression), [at_desk, "abc"]);
        // The longest way ends inside a letter, and another one does not.
        assert_eq!(hits("abe\u{301}", "abe?", Mode::Expression), ["ab"]);
        assert_eq!(hits(at_desk, ".+?", Mode::Expression), [at_desk]);
        // The groups are those of the match that was found.
        let query = read("(.)(.)", Mode::Expression, true);
        let line = format!("{at_desk}ab");
        let at = at_desk.len();
        assert_eq!(query.replacement(&line, at..at + 2, r"\2\1"), "ba");
        // It is the same with whole words.
        let whole = |words: &str, text: &str| {
            let query = Query::read(words, Mode::Expression, false, true, Look::default());
            query.unwrap().unwrap().ranges(text)
        };
        assert_eq!(whole("cat|cats", "scat cats"), one(5..9));
        assert_eq!(whole("..", "abc de"), one(4..6));
        assert_eq!(whole("a.b", "xa b a b"), one(5..8));
    }

    #[test]
    fn a_group_is_read_where_its_match_stands() {
        // By itself, this `foo` would be the first group and not the second.
        let foo = read("^(foo)|(foo)", Mode::Expression, false);
        assert_eq!(foo.ranges("afoo"), one(1..4));
        assert_eq!(foo.replacement("afoo", 1..4, "[$1|$2]"), "[|foo]");
        let text = "foo foo";
        assert_eq!(foo.ranges(text), [0..3, 4..7]);
        assert_eq!(foo.replacement(text, 0..3, "[$1|$2]"), "[foo|]");
        assert_eq!(foo.replacement(text, 4..7, "[$1|$2]"), "[|foo]");
        // The text before was another one.
        assert_eq!(foo.replacement("afoo", 1..4, "[$1|$2]"), "[|foo]");
        let last = read(r"(\w+)$|(\w+)", Mode::Expression, false);
        assert_eq!(last.replacement("one two", 0..3, "[$1|$2]"), "[|one]");
        assert_eq!(last.replacement("one two", 4..7, "[$1|$2]"), "[two|]");
        let edge = read(r"\b(كتاب)|(كتاب)", Mode::Expression, false);
        let text = "الكتاب كتاب";
        let found = edge.ranges(text);
        assert_eq!(found.len(), 2);
        let with = |at: usize| edge.replacement(text, found[at].clone(), "[$1|$2]");
        assert_eq!([with(0), with(1)], ["[|كتاب]", "[كتاب|]"]);
    }

    #[test]
    fn a_regular_expression_is_read() {
        let all: &[(&str, &str, &[&str])] = &[
            (r"\d+", "a12 ٣٤ b5", &["12", "٣٤", "5"]),
            (
                "colou?r|gr[ae]y",
                "Color colour gray grey",
                &["Color", "colour", "gray", "grey"],
            ),
            ("^a", "a ba a", &["a"]),
            ("a$", "a ba ca", &["a"]),
            (r"\bcat\b", "cat scat cat.", &["cat", "cat"]),
            (r"\Bcat", "cat scat", &["cat"]),
            ("(?:ab)+", "ababx ab", &["abab", "ab"]),
            ("a+?", "aa", &["a", "a"]),
            (r"[^\d\s]+", "ab 12 cd", &["ab", "cd"]),
            (r"x{2,3}", "x xx xxxx", &["xx", "xxx"]),
            (r"\(.\)", "(a) b", &["(a)"]),
            ("م(حم|جي)د", "محمد مجيد", &["محمد", "مجيد"]),
            // Nothing is no match.
            ("z*", "abc", &[]),
        ];
        for &(words, text, all) in all {
            assert_eq!(hits(text, words, Mode::Expression), all, "{words}");
        }
    }

    #[test]
    fn what_is_no_pattern_is_refused() {
        let error = |words: &str, mode| {
            let read = Query::read(words, mode, false, false, Look::default());
            read.expect_err(words)
        };
        for words in [
            "[abc", "(ab", "ab)", "]", "{2}", "@a", "<@", "a{3,2}", "a{,}", "a{2", r"\1", "^x",
            r"a\", "[c-a]",
        ] {
            assert_eq!(error(words, Mode::Wildcards), BAD_PATTERN, "{words}");
        }
        for words in [
            "(", ")", "*a", "[", "(?=a)", "(?<=a)", r"(a)\1", "[b-a]", "a{2,1}", r"\q", r"a\",
        ] {
            assert_eq!(error(words, Mode::Expression), BAD_PATTERN, "{words}");
        }
        for words in [
            "a".repeat(1001),
            "a{256}".into(),
            "((a{255}){255}){255}".into(),
            "(".repeat(40) + "a" + &")".repeat(40),
        ] {
            assert_eq!(error(&words, Mode::Expression), LARGE_PATTERN);
            assert_eq!(error(&words, Mode::Wildcards), LARGE_PATTERN);
        }
    }

    #[test]
    fn no_pattern_takes_more_than_its_share_of_time() {
        let started = std::time::Instant::now();
        let long = "a".repeat(5000) + "!";
        for words in [
            "(a+)+$",
            "(a*)*b",
            "(a|a)*b",
            "(a|aa)+$",
            "([a-z]+)*1",
            "(.*)*x",
            "(?:a?){200}a{200}b",
        ] {
            let query = read(words, Mode::Expression, false);
            assert!(query.ranges(&long).is_empty(), "{words}");
            assert!(!query.is_cut(), "{words}");
        }
        for words in ["*a*a*a*b", "(a@)@b", "(*)@b"] {
            let query = read(words, Mode::Wildcards, false);
            assert!(query.ranges(&long).is_empty(), "{words}");
        }
        // This one reads to the end of the text for each of its matches. It
        // stops, and says so.
        let costly = read("a.*?b|a", Mode::Expression, false);
        assert!(!costly.ranges(&"a".repeat(20_000)).is_empty());
        assert!(costly.is_cut());
        // Nothing, repeated 255 times, five times over.
        let nothing = "(?:".repeat(5) + &"){255}".repeat(5);
        let nothing = read(&nothing, Mode::Expression, false);
        assert!(nothing.ranges("abc").is_empty());
        assert!(started.elapsed().as_secs() < 20);
    }

    fn looks(runs: &[(&str, Format)]) -> Paragraph {
        let run = |(text, format): &(&str, Format)| Run {
            text: (*text).into(),
            format: format.clone(),
            picture: None,
        };
        Paragraph {
            runs: runs.iter().map(run).collect(),
            format: Format::default(),
        }
    }
    fn styled(words: &str, look: Look) -> Query {
        let query = Query::read(words, Mode::Words, false, false, look);
        query.unwrap().unwrap()
    }

    #[test]
    fn text_is_found_by_its_look_with_words_or_without() {
        let bold = Format {
            bold: true,
            ..Format::default()
        };
        let red = Format {
            color: Some([192, 0, 0]),
            ..bold.clone()
        };
        let arabic = Format {
            rtl: true,
            cs_bold: Some(true),
            cs_size: Some(14.),
            ..Format::default()
        };
        let p = looks(&[
            ("plain ", Format::default()),
            ("bo", bold.clone()),
            ("ld ", red),
            ("bold ", Format::default()),
            ("نص", arabic),
        ]);
        let wanted = Look {
            bold: Some(true),
            ..Look::default()
        };
        // Beside each other, two runs are one place.
        assert_eq!(styled("", wanted.clone()).matches(&p), [6..11, 16..20]);
        assert_eq!(styled("bold", wanted.clone()).matches(&p), one(6..10));
        assert!(styled("plain bold", wanted.clone()).matches(&p).is_empty());
        let not = Look {
            bold: Some(false),
            ..Look::default()
        };
        assert_eq!(styled("bold", not).matches(&p), one(11..15));
        let red = Look {
            color: Some(Some([192, 0, 0])),
            ..wanted.clone()
        };
        assert_eq!(red.count(), 2);
        assert_eq!(styled("", red).matches(&p), one(8..11));
        let large = Look {
            size: Some(28),
            ..Look::default()
        };
        assert_eq!(styled("", large).matches(&p), one(16..20));
        // Without words and without a look there is nothing to look for.
        let none = Query::read("", Mode::Words, false, false, Look::default());
        assert_eq!(none, Ok(None));
        let pattern = Query::read("[a-z]@d", Mode::Wildcards, false, false, wanted);
        assert_eq!(pattern.unwrap().unwrap().matches(&p), one(6..10));
    }

    #[test]
    fn text_is_found_by_the_style_of_its_paragraph() {
        let mut p = looks(&[("title", Format::default())]);
        let own = Look {
            paragraph: Some(Worn {
                ids: vec!["Heading1".into()],
                level: 1,
                plain: false,
            }),
            ..Look::default()
        };
        assert!(styled("title", own.clone()).matches(&p).is_empty());
        p.format.style_id = "Heading1".into();
        assert_eq!(styled("title", own.clone()).matches(&p), one(0..5));
        // A heading of a file that names no styles.
        p.format.style_id = "".into();
        p.format.heading = 1;
        assert_eq!(styled("", own).matches(&p), one(0..5));
    }
}
