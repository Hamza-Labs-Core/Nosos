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

/// A word in two scripts is two words: `الPDF`. An apostrophe at the end is a
/// quotation mark.
fn split(start: usize, word: &str) -> Vec<Word<'_>> {
    let arabic = |c: char| ('\u{600}'..='\u{6ff}').contains(&c) || is_mark(c);
    let mut out = vec![];
    let mut from = 0;
    let mut last: Option<bool> = None;
    let mut push = |range: Range<usize>| {
        let text = &word[range.clone()];
        let trimmed = text.trim_matches(['\'', '\u{2019}', ':', '.', '\u{640}']);
        if !trimmed.is_empty() {
            let at = start + range.start + (trimmed.as_ptr() as usize - text.as_ptr() as usize);
            out.push(Word {
                range: at..at + trimmed.len(),
                text: trimmed,
            })
        }
    };
    if word.contains(|c: char| c.is_numeric()) {
        return out_of(start, word);
    }
    for (i, c) in word.char_indices() {
        if !c.is_alphabetic() || is_mark(c) {
            continue;
        }
        let now = arabic(c);
        if last.is_some_and(|last| last != now) {
            push(from..i);
            from = i;
        }
        last = Some(now);
    }
    push(from..word.len());
    out
}
fn out_of(start: usize, word: &str) -> Vec<Word<'_>> {
    vec![Word {
        range: start..start + word.len(),
        text: word,
    }]
}

fn is_checked(word: &str) -> bool {
    let mut letters = word.chars().filter(|c| c.is_alphabetic() && !is_mark(*c));
    let mut count = 0;
    let capitals = letters.all(|c| {
        count += 1;
        c.is_uppercase()
    });
    let more = word.chars().filter(|c| c.is_alphabetic() && !is_mark(*c));
    !capitals && more.count().max(count) > 1 && !word.chars().any(char::is_numeric)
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
