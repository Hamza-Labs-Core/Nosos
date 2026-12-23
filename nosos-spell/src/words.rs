// SPDX-License-Identifier: MPL-2.0
//! The words of a text that are worth checking.
use std::ops::Range;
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

/// The words of a text. Left out, as in Word: web and mail addresses, paths,
/// words with digits in them, words in capitals and single letters.
pub fn words(text: &str) -> impl Iterator<Item = Word<'_>> {
    pieces(text)
        .filter(|(_, piece)| !is_address(piece))
        .flat_map(|(start, piece)| {
            piece
                .unicode_word_indices()
                .flat_map(move |(at, word)| split(start + at, word))
        })
        .filter(|w| is_checked(w.text))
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
        let left = text.trim_start_matches(['\'', '\u{2019}', '\u{640}']);
        let at = start + range.end - left.len();
        let text = left.trim_end_matches(['\'', '\u{2019}', '\u{640}']);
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
            let arabic = ('\u{600}'..='\u{6ff}').contains(&c);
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
    letters().count() > 1 && !letters().all(char::is_uppercase) && !word.contains(char::is_numeric)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(found("قالَ: «الكتابُ» 12 والـPDF"), ["قالَ", "الكتابُ", "وال"]);
    }
}
