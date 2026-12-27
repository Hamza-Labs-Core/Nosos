// SPDX-License-Identifier: MPL-2.0
//! The words of a text that are worth checking.
use icu_normalizer::ComposingNormalizerBorrowed;
use std::{borrow::Cow, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

/// A word, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word<'a> {
    pub range: Range<usize>,
    pub text: &'a str,
}

/// Marks that belong to the word before them, such as Arabic vowels.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{6d6}'..='\u{6ed}' | '\u{640}')
}

/// Characters nobody sees: they say where a word may break, how its letters
/// join and which way it runs.
fn is_silent(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// A word by its letters: without the characters nobody sees, and with letters
/// that were written in pieces or in the shapes of old files as they are typed.
pub fn letters(word: &str) -> Cow<'_, str> {
    let shaped = |c| matches!(c, '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}');
    let piece = |c| matches!(c, '\u{300}'..='\u{36f}' | '\u{653}'..='\u{655}');
    let mut out = Cow::Borrowed(word);
    if word.contains(is_silent) {
        out = word
            .chars()
            .filter(|c| !is_silent(*c))
            .collect::<String>()
            .into()
    }
    if out.contains(shaped) {
        out = ComposingNormalizerBorrowed::new_nfkc()
            .normalize(&out)
            .into_owned()
            .into()
    } else if out.contains(piece) {
        out = ComposingNormalizerBorrowed::new_nfc()
            .normalize(&out)
            .into_owned()
            .into()
    }
    out
}

/// The words of a text. Left out, as in Word: web and mail addresses, paths,
/// words with digits in them, words in capitals and single letters.
pub fn words(text: &str) -> impl Iterator<Item = Word<'_>> {
    proofing_words(text, false)
}

/// Grammar needs pronouns such as "I" and the thesaurus accepts capitals.
/// The same address exclusions and script boundaries still apply.
pub fn proofing_words(text: &str, include_short_and_caps: bool) -> impl Iterator<Item = Word<'_>> {
    pieces(text)
        .filter(|(_, piece)| !is_address(piece))
        .flat_map(|(start, piece)| {
            piece
                .unicode_word_indices()
                .flat_map(move |(at, word)| split(start + at, word))
        })
        .filter(move |w| {
            !w.text.contains(char::is_numeric) && (include_short_and_caps || is_checked(w.text))
        })
}

/// The text between spaces.
fn pieces(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let start = text.as_ptr() as usize;
    text.split(char::is_whitespace)
        .filter(|p| !p.is_empty())
        .map(move |p| (p.as_ptr() as usize - start, p))
}

fn is_address(piece: &str) -> bool {
    let inside = |c: char| {
        let ends = |p: &str| p.chars().next_back().is_some_and(char::is_alphanumeric);
        let starts = |p: &str| p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
        piece
            .match_indices(c)
            .any(|(i, found)| ends(&piece[..i]) && starts(&piece[i + found.len()..]))
    };
    piece.contains("://")
        || piece.contains('\\')
        || piece.contains('@')
        || piece.contains('_')
        || piece.starts_with("www.")
        // `example.com` and `report.docx`, not `end.The`.
        || inside('.') && !piece.split('.').skip(1).any(|p| p.starts_with(char::is_uppercase))
}

/// A word in two scripts is two words, as `الPDF` is, and so are words with a
/// dot or a colon between them. An apostrophe at the end is a quotation mark.
fn split(start: usize, word: &str) -> Vec<Word<'_>> {
    let mut out = vec![];
    let mut push = |range: Range<usize>| {
        let text = &word[range.clone()];
        let edge = |c| matches!(c, '\'' | '\u{2019}' | '\u{640}') || is_silent(c);
        let left = text.trim_start_matches(edge);
        let at = start + range.end - left.len();
        let text = left.trim_end_matches(edge);
        if !text.is_empty() {
            out.push(Word {
                range: at..at + text.len(),
                text,
            })
        }
    };
    // A number, or a name such as `A4`, stays whole and is left out later.
    if word.contains(char::is_numeric) {
        push(0..word.len());
        return out;
    }
    let mut from = 0;
    let mut last = None;
    for (i, c) in word.char_indices() {
        if matches!(c, '.' | ':') {
            push(from..i);
            from = i + 1;
            last = None;
        } else if c.is_alphabetic() && !is_mark(c) {
            let arabic = matches!(c, '\u{600}'..='\u{6ff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}');
            if last.is_some_and(|last| last != arabic) {
                push(from..i);
                from = i;
            }
            last = Some(arabic);
        }
    }
    push(from..word.len());
    out
}

fn is_checked(word: &str) -> bool {
    let letters = || word.chars().filter(|c| c.is_alphabetic() && !is_mark(*c));
    letters().count() > 1 && !letters().all(char::is_uppercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_its_letters() {
        for (written, word) in [
            ("كتاب", "كتاب"),
            ("كتا\u{200c}ب\u{200f}", "كتاب"),
            ("co\u{ad}operate", "cooperate"),
            // The shapes of letters, as in text from an old PDF file.
            ("\u{fedb}\u{fe98}\u{fe8e}\u{fe8f}", "كتاب"),
            ("\u{fefb}", "لا"),
            // An alef and a hamza above it, and a letter and its accent.
            ("ا\u{654}حمد", "أحمد"),
            ("cafe\u{301}", "café"),
        ] {
            assert_eq!(letters(written), word)
        }
    }

    fn found(text: &str) -> Vec<&str> {
        let words: Vec<Word> = words(text).collect();
        for word in &words {
            assert_eq!(&text[word.range.clone()], word.text)
        }
        words.into_iter().map(|w| w.text).collect()
    }

    #[test]
    fn only_words_are_checked() {
        assert_eq!(
            found("The mill's “looms” (new), end.The 3rd A4 NATO a"),
            ["The", "mill's", "looms", "new", "end", "The"]
        );
        assert_eq!(
            found("See www.example.com, me@example.com or C:\\a b.docx"),
            ["See", "or"]
        );
        assert_eq!(
            found("the dogs' well-known"),
            ["the", "dogs", "well", "known"]
        );
        // What nobody sees is no part of a word at its ends.
        assert_eq!(
            found("\u{200f}كتاب\u{200f} co\u{ad}operate\u{200e}"),
            ["كتاب", "co\u{ad}operate"]
        );
        assert_eq!(found("قالَ: «الكتابُ» 12 والـPDF"), ["قالَ", "الكتابُ", "وال"]);
    }
}
