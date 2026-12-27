// SPDX-License-Identifier: MPL-2.0
//! Spell checking, offline, for Arabic and English.
//!
//! The word lists are in the format of Hunspell and are in the program, packed.
//! `words/README.md` says where they are from and what their licenses are.
mod dictionary;
mod suggest;
mod words;

pub use dictionary::Dictionary;
pub use words::{letters, proofing_words, words, Word};

/// Where the word lists are from, and their licenses. To show with the program.
pub const NOTICES: &str = concat!(
    include_str!("../words/README.md"),
    "\n\n",
    include_str!("../words/en-US-LICENSE.txt"),
    "\n\n",
    include_str!("../words/en-GB-LICENSE.txt"),
    "\n\n",
    include_str!("../words/ar-AUTHORS.txt"),
    "\n\n",
    include_str!("../words/ar-COPYING.txt"),
    "\n\n",
    include_str!("../words/ar-MPL-1.1.txt"),
);

use flate2::read::GzDecoder;
use std::{io::Read, sync::OnceLock};

/// A language with a word list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    Arabic,
    /// As spelled in the United States.
    American,
    /// As spelled in Britain, with "-ise" and "-ize".
    British,
    /// English of another country, or of none that is known: a word is right
    /// when it is right in one of the two.
    English,
}

/// The languages a run of text names (`w:lang`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tags<'a> {
    /// For Latin text, such as `en-GB`.
    pub latin: Option<&'a str>,
    /// For Arabic and other complex text, such as `ar-SA`.
    pub complex: Option<&'a str>,
}

fn is_arabic(c: char) -> bool {
    matches!(c, '\u{620}'..='\u{64a}' | '\u{671}'..='\u{6d3}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

impl Language {
    /// The language to check a word in. None for a word in letters or in a
    /// language without a word list: it is left alone.
    pub fn of(word: &str, tags: Tags) -> Option<Self> {
        let mut letters = word.chars().filter(|c| c.is_alphabetic());
        let first = letters.next()?;
        if is_arabic(first) {
            let known = tags.complex.is_none_or(|tag| starts(tag, "ar"));
            return (known && letters.all(is_arabic)).then_some(Self::Arabic);
        }
        // Letters of English, with the accents of the words it borrowed.
        let latin = |c: char| c.is_ascii_alphabetic() || matches!(c, 'À'..='ɏ' | 'Ḁ'..='ỿ');
        if !latin(first) || !letters.all(latin) {
            return None;
        }
        match tags.latin {
            None => Some(Self::English),
            Some(tag) if !starts(tag, "en") => None,
            Some(tag) => Some(match tag.get(2..).map(str::to_ascii_lowercase).as_deref() {
                Some("-us" | "_us") => Self::American,
                Some("-gb" | "_gb") => Self::British,
                _ => Self::English,
            }),
        }
    }

    /// Whether the word is spelled right.
    pub fn knows(self, word: &str) -> bool {
        let word = &*letters(word);
        match self {
            Self::Arabic => arabic().knows(word),
            Self::American => american().knows(word),
            Self::British => {
                british().knows(word)
                    || word.to_ascii_lowercase().contains("iz") && american().knows(word)
            }
            Self::English => american().knows(word) || british().knows(word),
        }
    }

    /// Words that may have been meant, the likeliest first.
    pub fn suggest(self, word: &str, most: usize) -> Vec<String> {
        let word = &*letters(word);
        match self {
            Self::Arabic => arabic().suggest(word, most),
            Self::American | Self::English => american().suggest(word, most),
            Self::British => british().suggest(word, most),
        }
    }

    /// Unpack the word list, so that the first word does not wait for it. It
    /// takes a moment: this belongs on a thread of its own.
    pub fn load(self) {
        if self == Self::Arabic {
            arabic();
            return;
        }
        american();
        // The other two ask both lists.
        if self != Self::American {
            british();
        }
    }
    /// Whether [`Language::knows`] answers at once.
    pub fn is_loaded(self) -> bool {
        match self {
            Self::Arabic => ARABIC.get().is_some(),
            Self::American => AMERICAN.get().is_some(),
            Self::British | Self::English => AMERICAN.get().is_some() && BRITISH.get().is_some(),
        }
    }
}

/// Whether a tag such as `en-GB` is of a language such as `en`.
fn starts(tag: &str, language: &str) -> bool {
    let of = tag.split(['-', '_']).next().unwrap_or_default();
    of.eq_ignore_ascii_case(language)
}

static ARABIC: OnceLock<Dictionary> = OnceLock::new();
static AMERICAN: OnceLock<Dictionary> = OnceLock::new();
static BRITISH: OnceLock<Dictionary> = OnceLock::new();

/// Unpack a file of `words`. They are part of the program, so this can't fail
/// unless the program was built wrong; then there is nothing to check with.
fn unpack(packed: &[u8]) -> String {
    let mut text = String::new();
    match GzDecoder::new(packed).read_to_string(&mut text) {
        Ok(_) => text,
        Err(_) => String::new(),
    }
}
macro_rules! list {
    ($name:literal) => {
        Dictionary::new(
            &unpack(include_bytes!(concat!("../words/", $name, ".aff.gz"))),
            &unpack(include_bytes!(concat!("../words/", $name, ".dic.gz"))),
        )
    };
}
fn arabic() -> &'static Dictionary {
    ARABIC.get_or_init(|| list!("ar"))
}
fn american() -> &'static Dictionary {
    AMERICAN.get_or_init(|| list!("en-US"))
}
fn british() -> &'static Dictionary {
    BRITISH.get_or_init(|| list!("en-GB"))
}
