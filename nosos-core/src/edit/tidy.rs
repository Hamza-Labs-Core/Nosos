// SPDX-License-Identifier: MPL-2.0
//! Cleaning up text: vowel marks, tatweel, spaces and Arabic punctuation.
//! Each tool follows fixed rules and changes only the characters it is for.
//! Letters stay as they are, and so does the formatting of all of them.
use super::pages::Replaced;
use super::replace::paragraph_at;
use super::*;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

/// What can be done to a text, without a choice to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextTool {
    /// Write the vowel marks of common words that can only be read one way.
    AddTashkeel,
    RemoveTashkeel,
    /// Take out the lines that only stretch a word.
    RemoveTatweel,
    /// One space between words, and none at the ends of a line.
    Spaces,
    /// Arabic commas, semicolons and question marks after Arabic words.
    Punctuation,
}

/// Common words with the marks that are the same in each of their readings.
/// A letter whose mark depends on the sentence has none here, such as the end
/// of «ذلك». A word with two readings is not in the list: «من», «ثم», «كل».
#[rustfmt::skip]
const COMMON: &[&str] = &[
    "فِي", "إِلَى", "عَلى", "عَن", "مَعَ", "مُنْذُ", "حَتَّى", "لَدَى",
    "وَفِي", "وَإِلَى", "وَعَلى",
    "فِيهِ", "فِيهَا", "عَلَيْهِ", "عَلَيْهَا", "إِلَيْهِ", "إِلَيْهَا", "لَدَيْهِ", "لَدَيْهَا",
    "عَنْهُ", "عَنْهَا", "بِهِ", "بِهَا", "لَهُ", "لَهَا", "لَنَا",
    "هَذَا", "هَذِهِ", "هَذَانِ", "هَؤُلَاءِ", "ذَلِك", "تِلْك", "أُولَئِك",
    "وَهَذَا", "وَهَذِهِ", "بِهَذَا", "بِهَذِهِ", "وَذَلِك", "كَذَلِك", "لِذَلِك", "بِذَلِك",
    "الَّذِي", "الَّتِي", "الَّذِينَ", "وَالَّذِي", "وَالَّتِي", "وَالَّذِينَ", "اللَّذَانِ", "اللَّتَانِ",
    "هُوَ", "هِيَ", "وَهُوَ", "وَهِيَ", "فَهُوَ", "فَهِيَ", "نَحْنُ", "أَنْتُم", "أَنْتُمَا",
    "كَانَ", "كَانَت", "كَانُوا", "وَكَانَ", "وَكَانَت", "لَيْسَ", "لَيْسَت",
    "إِنَّهُ", "إِنَّهَا", "إِنَّهُم", "إِنَّمَا", "أَنَّهَا", "لَكِن", "وَلَكِن", "لَكِنَّهُ", "لَكِنَّهَا",
    "لِأَن", "لِأَنَّهُ", "لِأَنَّهَا",
    "لَا", "وَلَا", "مَا", "وَمَا", "يَا", "أَو", "هَل", "لَن", "قَد", "لَقَد", "سَوْفَ",
    "حَيْثُ", "أَيْنَ", "مَتَى", "مَاذَا", "لِمَاذَا", "هُنَا", "هُنَاك",
    "عِنْدَمَا", "بَيْنَمَا", "كَمَا", "مِمَّا", "خِلَال", "تَحْت", "أَمَام", "وَرَاء",
    "أَيْضًا", "دَائِمًا", "غَالِبًا", "فَقَط",
];

/// Vowel marks, tanwin, shadda, sukun and the small alef. A hamza or a madda
/// written as a mark belongs to its letter, and is none of these.
fn is_tashkeel(c: char) -> bool {
    matches!(c, '\u{64b}'..='\u{652}' | '\u{656}'..='\u{65e}' | '\u{670}' | '\u{8f0}'..='\u{8f2}')
}

/// Everything written over or under an Arabic letter.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}'
        | '\u{6d6}'..='\u{6dc}' | '\u{6df}'..='\u{6e8}' | '\u{6ea}'..='\u{6ed}'
        | '\u{8d3}'..='\u{8e1}' | '\u{8e3}'..='\u{8ff}')
}

fn is_letter(c: char) -> bool {
    crate::is_arabic(c)
        && c.is_alphabetic()
        && !is_mark(c)
        && !matches!(c, TATWEEL | '\u{6e5}' | '\u{6e6}')
}

const TATWEEL: char = '\u{640}';

fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{2028}' | '\u{2029}')
}

/// A range of the text, and what takes its place.
type Change = (Range<usize>, String);

impl TextTool {
    /// Every tool, with the name it has in commands and in files.
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::AddTashkeel, "tashkeel-add"),
        (Self::RemoveTashkeel, "tashkeel-remove"),
        (Self::RemoveTatweel, "tatweel-remove"),
        (Self::Spaces, "spaces"),
        (Self::Punctuation, "punctuation"),
    ];

    pub fn named(name: &str) -> Option<Self> {
        let known = Self::ALL.iter().find(|(_, own)| *own == name);
        known.map(|(tool, _)| *tool)
    }

    /// What it changes in this part of a paragraph, in order. `start` is where
    /// the text begins, after the number of a list.
    fn changes(self, text: &str, start: usize, part: Range<usize>) -> Vec<Change> {
        match self {
            Self::AddTashkeel => marked(text, part),
            Self::RemoveTashkeel => {
                let marks = text[part.clone()].char_indices();
                marks
                    .filter(|(_, c)| is_tashkeel(*c))
                    .map(|(i, c)| (part.start + i..part.start + i + c.len_utf8(), String::new()))
                    .collect()
            }
            Self::RemoveTatweel => unstretched(text, part),
            Self::Spaces => spaced(text, start, part),
            Self::Punctuation => punctuated(text, part),
        }
    }
}

/// The letters of common words, each with its marks. A word that has a mark
/// already was looked after by its writer, and stays.
fn marked(text: &str, part: Range<usize>) -> Vec<Change> {
    static WORDS: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    let words = WORDS.get_or_init(|| {
        let bare = |word: &str| -> String { word.chars().filter(|c| !is_tashkeel(*c)).collect() };
        COMMON.iter().map(|word| (bare(word), *word)).collect()
    });
    let of_word = |c: char| is_letter(c) || is_mark(c) || c == TATWEEL;
    let mut changes = vec![];
    let mut at = 0;
    while let Some(from) = text[at..].find(of_word).map(|i| at + i) {
        let to = text[from..]
            .find(|c: char| !of_word(c))
            .map_or(text.len(), |i| from + i);
        at = to;
        // A letter of another script or a digit beside it makes it a part of
        // something else.
        let beside = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let whole = !beside(text[..from].chars().next_back()) && !beside(text[to..].chars().next());
        if !whole || from < part.start || to > part.end {
            continue;
        }
        let Some(word) = words.get(&text[from..to]) else {
            continue;
        };
        let mut place = from;
        let mut letters = word.chars().peekable();
        while let Some(letter) = letters.next() {
            let end = place + letter.len_utf8();
            let mut with = String::from(letter);
            while let Some(mark) = letters.next_if(|c| is_tashkeel(*c)) {
                with.push(mark)
            }
            if with.len() > letter.len_utf8() {
                changes.push((place..end, with));
            }
            place = end;
        }
    }
    changes
}

/// Tatweel between two letters of a word. One at the end of a word can mean
/// something, as in «١٤٤٨ هـ», and so can one at the start, as in «ـها».
fn unstretched(text: &str, part: Range<usize>) -> Vec<Change> {
    let joins = |c: &char| *c != TATWEEL && !is_mark(*c);
    let mut changes = vec![];
    for (i, c) in text[part.clone()].char_indices() {
        let from = part.start + i;
        let to = from + c.len_utf8();
        if c == TATWEEL
            && text[..from]
                .chars()
                .rev()
                .find(joins)
                .is_some_and(is_letter)
            && text[to..].chars().find(joins).is_some_and(is_letter)
        {
            changes.push((from..to, String::new()));
        }
    }
    changes
}

fn spaced(text: &str, start: usize, part: Range<usize>) -> Vec<Change> {
    let mut changes = vec![];
    let mut at = start;
    while let Some(from) = text[at..].find(' ').map(|i| at + i) {
        let to = text[from..]
            .find(|c: char| c != ' ')
            .map_or(text.len(), |i| from + i);
        at = to;
        let (first, last) = (from.max(part.start), to.min(part.end));
        if first >= last {
            continue;
        }
        let before = text[start..from].chars().next_back();
        let at_edge =
            before.is_none_or(is_line_end) || text[to..].chars().next().is_none_or(is_line_end);
        // One stays between words. When only some of them are selected, that
        // is one outside of the selection.
        let stays = usize::from(!at_edge && first == from && last == to);
        if first + stays < last {
            changes.push((first + stays..last, String::new()));
        }
    }
    changes
}

fn punctuated(text: &str, part: Range<usize>) -> Vec<Change> {
    let mut changes: Vec<Change> = vec![];
    for (i, c) in text[part.clone()].char_indices() {
        let sign = match c {
            ',' | '\u{60c}' => '\u{60c}',
            ';' | '\u{61b}' => '\u{61b}',
            '?' | '\u{61f}' => '\u{61f}',
            _ => continue,
        };
        let from = part.start + i;
        let to = from + c.len_utf8();
        let next = text[to..].chars().next();
        // The word before says which writing this is.
        let mut before = text[..from].chars().rev().filter(|c| !is_mark(*c));
        let arabic = before.find(|c| c.is_alphabetic()).is_some_and(is_letter);
        // A number such as 1,000 or an address goes on right after it.
        let goes_on = next.is_some_and(|c| c.is_ascii_alphanumeric() || c.is_numeric());
        if !arabic || goes_on {
            continue;
        }
        let word = text[..from].trim_end_matches(' ');
        let gap = word.len().max(part.start);
        let after_line = word.chars().next_back().is_none_or(is_line_end);
        if gap < from && !after_line {
            changes.push((gap..from, String::new()));
        }
        let mut new = String::from(sign);
        if next.is_some_and(is_letter) {
            new.push(' ');
        }
        if new != text[from..to] {
            changes.push((from..to, new));
        }
    }
    changes
}

impl EditSession {
    /// Use a tool on these parts of the text, as one step to undo. What cannot
    /// be written over stays, such as a list number or a page number. Gives
    /// the pieces that were changed, each with its new range.
    pub fn tidy_text(&mut self, parts: &[TextMatch], tool: TextTool) -> Result<Replaced> {
        self.ensure_editable()?;
        let mut changes: Vec<(TextMatch, String)> = vec![];
        for part in parts {
            let para = paragraph_at(&self.doc, part.at).ok_or("invalid selection")?;
            let text: String = para.runs.iter().map(|r| r.text.as_str()).collect();
            if part.start > part.end || text.get(part.start..part.end).is_none() {
                return Err("invalid selection");
            }
            let marks = para.runs.iter().take_while(|r| r.format.generated_marker);
            let start = marks.map(|r| r.text.len()).sum();
            let found = tool.changes(&text, start, part.start..part.end);
            changes.extend(found.into_iter().map(|(range, new)| {
                let piece = TextMatch {
                    at: part.at,
                    start: range.start,
                    end: range.end,
                };
                (piece, new)
            }));
        }
        let changes: Vec<_> = changes.iter().map(|(m, new)| (m, new.as_str())).collect();
        self.write_matches(changes, |_, _, new| new.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text after a tool was used on all of it.
    fn after(tool: TextTool, text: &str) -> String {
        part(tool, text, 0..text.len())
    }
    fn part(tool: TextTool, text: &str, part: Range<usize>) -> String {
        let mut out = String::new();
        let mut at = 0;
        for (range, new) in tool.changes(text, 0, part) {
            assert!(range.start >= at, "changes are in order: {text}");
            out += &text[at..range.start];
            out += &new;
            at = range.end;
        }
        out + &text[at..]
    }

    #[test]
    fn the_list_of_words_only_adds_marks() {
        let mut seen = std::collections::HashSet::new();
        for word in COMMON {
            let bare: String = word.chars().filter(|c| !is_tashkeel(*c)).collect();
            assert!(bare.chars().all(is_letter), "{word}");
            assert!(bare.len() < word.len(), "{word}");
            assert!(!word.starts_with(is_tashkeel), "{word}");
            assert!(seen.insert(bare.clone()), "{word} is there twice");
            assert_eq!(after(TextTool::AddTashkeel, &bare), *word);
            // At most a shadda and a vowel, in the order they are typed in.
            let marks: Vec<_> = word.split(|c: char| !is_tashkeel(c)).collect();
            for marks in marks {
                let marks: Vec<char> = marks.chars().collect();
                assert!(
                    marks.len() < 2 || marks.len() == 2 && marks[0] == '\u{651}',
                    "{word}"
                );
            }
        }
    }

    #[test]
    fn marks_are_added_to_whole_bare_words_only() {
        let add = |text| after(TextTool::AddTashkeel, text);
        assert_eq!(add("ذهب إلى البيت، وهو هنا"), "ذهب إِلَى البيت، وَهُوَ هُنَا");
        // A word with two readings, and one inside a longer word.
        assert_eq!(add("من ثم كل فيل"), "من ثم كل فيل");
        // What was marked by hand, in whole or in part.
        assert_eq!(add("فى في فيِ هُو"), "فى فِي فيِ هُو");
        assert_eq!(add("في2 xفي"), "في2 xفي");
        // Twice is the same as once.
        assert_eq!(add(&add("هذا الذي كان")), add("هذا الذي كان"));
        // Half a word is not a word.
        let text = "إلى إلى";
        assert_eq!(part(TextTool::AddTashkeel, text, 0..9), "إِلَى إلى");
    }

    #[test]
    fn marks_go_and_letters_stay() {
        let remove = |text| after(TextTool::RemoveTashkeel, text);
        assert_eq!(remove("السَّلامُ عَلَيْكُمْ"), "السلام عليكم");
        assert_eq!(remove("هٰذا كتابًا"), "هذا كتابا");
        // A hamza written as a mark is part of its letter.
        assert_eq!(remove("ا\u{654}َمر a\u{301}"), "ا\u{654}مر a\u{301}");
    }

    #[test]
    fn tatweel_goes_only_from_inside_a_word() {
        let remove = |text| after(TextTool::RemoveTatweel, text);
        assert_eq!(remove("العـــربية بـِسم"), "العربية بِسم");
        assert_eq!(remove("١٤٤٨ هـ، ـها ـ"), "١٤٤٨ هـ، ـها ـ");
    }

    #[test]
    fn spaces_between_words_and_at_the_ends() {
        let tidy = |text| after(TextTool::Spaces, text);
        assert_eq!(tidy("  one   two  "), "one two");
        assert_eq!(tidy("one  \n  two\tthree"), "one\ntwo\tthree");
        assert_eq!(tidy("one two"), "one two");
        assert_eq!(tidy("   "), "");
        // The space outside of the selection is the one that stays.
        assert_eq!(part(TextTool::Spaces, "a   b", 2..4), "a b");
        assert_eq!(part(TextTool::Spaces, "a   b", 0..2), "a  b");
    }

    #[test]
    fn punctuation_follows_the_word_before_it() {
        let tidy = |text| after(TextTool::Punctuation, text);
        assert_eq!(tidy("مرحبا ,كيف حالك ?"), "مرحبا، كيف حالك؟");
        assert_eq!(tidy("أولًا; ثانيًا ؛ ثالثًا"), "أولًا؛ ثانيًا؛ ثالثًا");
        assert_eq!(tidy("سنة 2026, ثم"), "سنة 2026، ثم");
        // Other languages, numbers and addresses.
        for same in [
            "Hello, world? Yes;",
            "نحو 1,000 و١,٥",
            "انظر https://a.b/?q=1",
            ", ؟",
        ] {
            assert_eq!(tidy(same), same);
        }
    }

    fn session(runs: &[(&str, bool)]) -> EditSession {
        let runs = runs.iter().map(|(text, bold)| Run {
            text: (*text).into(),
            format: Format {
                bold: *bold,
                ..Default::default()
            },
            picture: None,
        });
        EditSession::from_document(Document {
            blocks: vec![Block::Paragraph(Box::new(Paragraph {
                runs: runs.collect(),
                format: Default::default(),
            }))],
            ..Default::default()
        })
    }
    fn whole(s: &EditSession) -> TextMatch {
        TextMatch {
            at: (0, None),
            start: 0,
            end: s.paragraph_text(0).unwrap().len(),
        }
    }

    /// The marks take the look of their letters, also where the look changes
    /// in the middle of a word, and one undo takes all of them out.
    #[test]
    fn a_tool_keeps_the_formatting_and_is_one_step() {
        let mut s = session(&[("وهو إ", false), ("لى هنا", true)]);
        let before = s.revision();
        let done = s.tidy_text(&[whole(&s)], TextTool::AddTashkeel).unwrap();
        assert_eq!(done.len(), 7);
        assert_eq!(s.full_text(), "وَهُوَ إِلَى هُنَا");
        let Block::Paragraph(p) = &s.document().blocks[0] else {
            panic!()
        };
        let bold: String = p
            .runs
            .iter()
            .filter(|r| r.format.bold)
            .map(|r| &*r.text)
            .collect();
        assert_eq!(bold, "لَى هُنَا");
        assert!(s.undo());
        assert_eq!(
            (s.full_text(), s.revision()),
            ("وهو إلى هنا".into(), before)
        );
        // Nothing to do is no step.
        assert!(s
            .tidy_text(&[whole(&s)], TextTool::Spaces)
            .unwrap()
            .is_empty());
        assert_eq!(s.revision(), before);
        let outside = TextMatch {
            end: 900,
            ..whole(&s)
        };
        assert!(s.tidy_text(&[outside], TextTool::Spaces).is_err());
    }

    /// Several changes of a transaction, one of which joins its own parts, are
    /// one step, and taking the transaction back leaves nothing of them.
    #[test]
    fn a_group_is_one_step_or_none() {
        let mut s = session(&[("a  b", false)]);
        assert!(!s.begin_group(), "without a transaction");
        for keep in [true, false] {
            let before = (s.full_text(), s.revision());
            s.begin_transaction();
            assert!(s.begin_group() && !s.begin_group());
            s.tidy_text(&[whole(&s)], TextTool::Spaces).unwrap();
            let all = whole(&s);
            s.replace_matches(&[all], |old| old.to_uppercase()).unwrap();
            s.join_steps();
            s.end_group();
            assert_eq!(s.full_text(), "A B");
            if keep {
                s.commit_transaction();
                assert!(s.undo());
                assert!(!s.can_undo());
            } else {
                s.rollback_transaction();
            }
            assert_eq!((s.full_text(), s.revision()), before);
        }
    }

    #[test]
    fn a_name_is_of_one_tool() {
        for (tool, name) in TextTool::ALL {
            assert_eq!(TextTool::named(name), Some(tool));
        }
        assert_eq!(TextTool::named("run"), None);
    }
}
