// SPDX-License-Identifier: MPL-2.0
//! Text drawn in another size, height or case than it is written in:
//! superscript and subscript, raised and lowered text, capitals and signs. The
//! source text stays as it is, and so do the offsets into it.
use crate::Style;

/// Text above or below the line, in small letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Script {
    #[default]
    None,
    Above,
    Below,
}
impl Script {
    /// How large the letters are, for the size of the text.
    pub fn scale(self) -> f32 {
        match self {
            Self::None => 1.,
            _ => 0.65,
        }
    }
    /// How far they stand above the baseline, in ems of the text.
    pub fn lift(self) -> f32 {
        match self {
            Self::None => 0.,
            Self::Above => 0.35,
            Self::Below => -0.14,
        }
    }
}

/// How small letters are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Caps {
    /// As they are written.
    #[default]
    None,
    /// As capitals.
    All,
    /// As capitals in a smaller size.
    Small,
}

/// The size of a small capital, for that of a capital.
const SMALL: f32 = 0.8;

/// The capital of a letter, where it is one letter as well.
fn capital(c: char) -> char {
    let mut all = c.to_uppercase();
    match (all.next(), all.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

impl Style {
    /// The letter that is drawn for `c`.
    pub fn letter(&self, c: char) -> char {
        let c = match (self.symbols, c) {
            // A fixed hyphen looks like any other. Fonts seldom have it.
            (_, '\u{2011}') => return '-',
            (Some(symbols), c) => symbols.sign(c),
            (None, c) => c,
        };
        match self.caps {
            Caps::None => c,
            _ => capital(c),
        }
    }
    /// How large `text` is drawn, for the size of the style.
    pub fn scale(&self, text: &str) -> f32 {
        let small = self.caps == Caps::Small && text.chars().any(|c| capital(c) != c);
        self.script.scale() * if small { SMALL } else { 1. }
    }
    /// How far the letters stand above the baseline, in caller units.
    pub fn lift(&self) -> f32 {
        self.raised + self.script.lift() * self.size
    }
    /// Whether text of both styles is drawn at one size and height.
    pub(crate) fn level_with(&self, other: &Self) -> bool {
        self.features == other.features
            && self.text_scale == other.text_scale
            && self.kern == other.kern
            && self.size == other.size
            && self.script == other.script
            && self.raised == other.raised
    }
}
