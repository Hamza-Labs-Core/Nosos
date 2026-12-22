// SPDX-License-Identifier: MPL-2.0
//! Arabic 6-form plural helper (CLDR Arabic rules).

/// The six CLDR Arabic plural categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArabicPlural {
    /// Zero (`0`).
    Zero,
    /// Singular (`1`).
    One,
    /// Dual (`2`).
    Two,
    /// Few (`3..=10`, `103..=110`, …).
    Few,
    /// Many (`11..=99`, `111..=199`, …).
    Many,
    /// Other (`100..=102`, `200..=202`, `1000`, …).
    Other,
}

/// Returns the CLDR Arabic plural category for `n`.
pub const fn category(n: u64) -> ArabicPlural {
    match n {
        0 => ArabicPlural::Zero,
        1 => ArabicPlural::One,
        2 => ArabicPlural::Two,
        _ => match n % 100 {
            3..=10 => ArabicPlural::Few,
            11..=99 => ArabicPlural::Many,
            _ => ArabicPlural::Other,
        },
    }
}

/// Six Arabic templates for a counted phrase: zero, one, two, few (3–10),
/// many (11–99), and other (100+).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArabicForms<'a> {
    pub zero: &'a str,
    pub one: &'a str,
    pub two: &'a str,
    pub few: &'a str,
    pub many: &'a str,
    pub other: &'a str,
}

impl<'a> ArabicForms<'a> {
    /// Selects the template for `n`.
    pub const fn select(&self, n: u64) -> &'a str {
        match category(n) {
            ArabicPlural::Zero => self.zero,
            ArabicPlural::One => self.one,
            ArabicPlural::Two => self.two,
            ArabicPlural::Few => self.few,
            ArabicPlural::Many => self.many,
            ArabicPlural::Other => self.other,
        }
    }

    /// Formats `n` using the matching Arabic plural template with ASCII digits.
    pub fn format(&self, n: u64) -> String {
        let template = self.select(n);
        if template.contains("{n}") {
            template.replace("{n}", &n.to_string())
        } else {
            template.to_owned()
        }
    }
}

/// Formats a document word count in Arabic (all six plural forms) or English.
pub fn format_words(count: u64, arabic: bool) -> String {
    if !arabic {
        return if count == 1 {
            "1 word".to_owned()
        } else {
            format!("{count} words")
        };
    }
    const WORDS: ArabicForms<'static> = ArabicForms {
        zero: "0 كلمات",
        one: "كلمة واحدة",
        two: "كلمتان",
        few: "{n} كلمات",
        many: "{n} كلمة",
        other: "{n} كلمة",
    };
    WORDS.format(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_and_word_counts_cover_all_six_arabic_plural_forms() {
        assert_eq!(category(0), ArabicPlural::Zero);
        assert_eq!(category(1), ArabicPlural::One);
        assert_eq!(category(2), ArabicPlural::Two);
        assert_eq!(category(3), ArabicPlural::Few);
        assert_eq!(category(11), ArabicPlural::Many);
        assert_eq!(category(100), ArabicPlural::Other);
        assert_eq!(category(101), ArabicPlural::Other);
        assert_eq!(category(105), ArabicPlural::Few);
        assert_eq!(category(111), ArabicPlural::Many);

        assert_eq!(format_words(0, true), "0 كلمات");
        assert_eq!(format_words(1, true), "كلمة واحدة");
        assert_eq!(format_words(2, true), "كلمتان");
        assert_eq!(format_words(3, true), "3 كلمات");
        assert_eq!(format_words(11, true), "11 كلمة");
        assert_eq!(format_words(100, true), "100 كلمة");

        assert_eq!(format_words(0, false), "0 words");
        assert_eq!(format_words(1, false), "1 word");
        assert_eq!(format_words(2, false), "2 words");
        assert_eq!(format_words(3, false), "3 words");
        assert_eq!(format_words(11, false), "11 words");
        assert_eq!(format_words(100, false), "100 words");
    }
}
