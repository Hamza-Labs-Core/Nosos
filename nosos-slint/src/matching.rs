// SPDX-License-Identifier: MPL-2.0
//! Where some words are in a text, and what takes their place.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// What the user looks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Query {
    /// The words, normalized unless the match is exact.
    words: String,
    /// Capitals, vowel marks, tatweel and the forms of alef count.
    exact: bool,
    /// Only whole words, not part of a longer one.
    whole: bool,
}

/// A vowel mark or an accent, which belongs to the letter before it. The
/// joiners also belong to it, but they are no part of its spelling.
fn is_mark(c: char) -> bool {
    !matches!(c, '\u{200c}' | '\u{200d}')
        && !c.is_control()
        && UnicodeSegmentation::graphemes(format!("a{c}").as_str(), true).count() == 1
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
        })
    }

    /// Every place in `text`, in order, none reaching into the one before.
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        let len = self.words.len();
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
            let mut bounds: Vec<usize> = text.split_word_bound_indices().map(|(i, _)| i).collect();
            bounds.push(text.len());
            let edge = |at| bounds.binary_search(&at).is_ok();
            found.retain(|r| edge(r.start) && edge(r.end));
        }
        found
    }

    /// What takes the place of `found`. Unless the match is exact, small
    /// letters follow the capitals of what they replace, as in Word.
    pub fn replacement(&self, found: &str, with: &str) -> String {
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
        assert_eq!(loose.replacement("cat", "dog"), "dog");
        assert_eq!(loose.replacement("Cat", "dog"), "Dog");
        assert_eq!(loose.replacement("CAT", "dog"), "DOG");
        assert_eq!(loose.replacement("Cat", "McDog"), "McDog");
        assert_eq!(loose.replacement("قطة", "dog"), "dog");
        assert_eq!(loose.replacement("Cat", ""), "");
        let exact = Query::new("Cat", true, false).unwrap();
        assert_eq!(exact.replacement("Cat", "dog"), "dog");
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
        assert_eq!(names.replacement(&text[0..7], r"\2, \1"), "Lee, Ann");
        assert_eq!(names.replacement(&text[9..16], "[^&]^t^^"), "[Bob Roe]\t^");
        assert_eq!(names.replacement("Ann Lee", r"\3 costs $1"), " costs $1");
        let arabic = read("(<*>) (<*>)", Mode::Wildcards, false);
        assert_eq!(arabic.replacement("أول ثانٍ", r"\2 \1"), "ثانٍ أول");

        let mail = read(r"(\w+)@(\w+)\.com", Mode::Expression, false);
        let text = "Ann@site.com";
        assert_eq!(mail.ranges(text), one(0..12));
        assert_eq!(
            mail.replacement(text, r"$2: \1 $$ $&\t"),
            "site: Ann $ Ann@site.com\t"
        );
        // One that found nothing gives nothing.
        let either = read("(a)|(b)", Mode::Expression, false);
        assert_eq!(either.replacement("b", "[$1$2]"), "[b]");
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
