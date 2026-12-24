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
}
