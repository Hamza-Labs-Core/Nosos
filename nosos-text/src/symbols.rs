// SPDX-License-Identifier: MPL-2.0
//! Text set in Wingdings, Webdings and Symbol. A file keeps the characters of
//! those fonts. They are drawn as the Unicode characters they look like, so
//! that none of the fonts has to be there.
mod tables;

/// A font whose letters are signs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolFont {
    Wingdings,
    Wingdings2,
    Wingdings3,
    Webdings,
    Symbol,
}
impl SymbolFont {
    pub fn named(name: &str) -> Option<Self> {
        let name = name.trim();
        [
            ("Wingdings", Self::Wingdings),
            ("Wingdings 2", Self::Wingdings2),
            ("Wingdings 3", Self::Wingdings3),
            ("Webdings", Self::Webdings),
            ("Symbol", Self::Symbol),
        ]
        .into_iter()
        .find_map(|(known, font)| known.eq_ignore_ascii_case(name).then_some(font))
    }
    /// The Unicode character that looks like the one the font has at `code`.
    /// Files write it as a byte or, in the private use area, as F000 and it.
    pub fn character(self, code: u32) -> Option<char> {
        let low = if is_private(code) {
            code - 0xf000
        } else {
            code
        };
        let table = match self {
            Self::Wingdings => &tables::WINGDINGS,
            Self::Wingdings2 => &tables::WINGDINGS_2,
            Self::Wingdings3 => &tables::WINGDINGS_3,
            Self::Webdings => &tables::WEBDINGS,
            Self::Symbol => &tables::SYMBOL,
        };
        let at = usize::try_from(low).ok()?.checked_sub(0x20)?;
        table.get(at).copied().filter(|c| *c != '\0')
    }
}
/// The part of the private use area symbol fonts have their characters in.
fn is_private(code: u32) -> bool {
    (0xf020..=0xf0ff).contains(&code)
}

/// Text to be drawn in a symbol font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Symbols {
    pub font: SymbolFont,
    /// Letters are signs as well, not only private use characters: the text
    /// itself is set in the font.
    pub letters: bool,
}
impl Symbols {
    pub(crate) fn sign(self, c: char) -> char {
        let code = c as u32;
        // A fixed space and an optional hyphen are what they are in any font.
        let letter = self.letters && matches!(code, 0x21..=0x9f | 0xa1..=0xac | 0xae..=0xff);
        if !letter && !is_private(code) || c.is_control() {
            return c;
        }
        self.font.character(code).unwrap_or('□')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_of_symbol_fonts_are_the_signs_they_look_like() {
        for (font, code, sign) in [
            ("Wingdings", 0xf0fc, '✔'),
            ("wingdings", 0x4a, '☺'),
            ("Wingdings 2", 0xf052, '☑'),
            ("Wingdings 3", 0x70, '▲'),
            ("Webdings", 0xf059, '🎔'),
            ("Symbol", 0x61, 'α'),
            ("Symbol", 0xf0a5, '∞'),
        ] {
            let found = SymbolFont::named(font).and_then(|f| f.character(code));
            assert_eq!(found, Some(sign), "{font} {code:x}");
        }
        assert_eq!(SymbolFont::named("Arial"), None);
        for code in [0, 0x1f, 0x100, 0xf000, 0xf100, u32::MAX] {
            assert_eq!(SymbolFont::Wingdings.character(code), None);
        }
    }

    #[test]
    fn only_what_is_set_in_the_font_changes() {
        let mut look = Symbols {
            font: SymbolFont::Symbol,
            letters: true,
        };
        assert_eq!(look.sign('a'), 'α');
        // Text of another script, a fixed space and a line break stay.
        for c in ['ب', '\u{a0}', '\u{ad}', '\n', ' ', '✔'] {
            assert_eq!(look.sign(c), c);
        }
        look.letters = false;
        assert_eq!((look.sign('a'), look.sign('\u{f061}')), ('a', 'α'));
    }
}
