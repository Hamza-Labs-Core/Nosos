// SPDX-License-Identifier: MPL-2.0
//! Word counts use the same Arabic inflection as the kit and recovery UI.

pub use maktab_kit::plural::{category, ArabicForms, ArabicPlural};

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
