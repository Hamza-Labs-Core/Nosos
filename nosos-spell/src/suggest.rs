// SPDX-License-Identifier: MPL-2.0
//! Words that may have been meant.
use crate::dictionary::{title, Case, Dictionary};

/// The rows of the keyboard: keys beside each other are hit for each other.
const KEYS: [&str; 6] = [
    "qwertyuiop",
    "asdfghjkl",
    "zxcvbnm",
    "ضصثقفغعهخحجد",
    "شسيبلاتنمكط",
    "ئءؤرىةوزظ",
];

fn beside(a: char, b: char) -> bool {
    KEYS.iter().any(|row| {
        let place = |c| row.chars().position(|k| k == c);
        matches!((place(a), place(b)), (Some(a), Some(b)) if a.abs_diff(b) == 1)
    })
}

/// Letters that sound alike and are written for each other.
const SOUNDS: [&str; 14] = [
    "سصث",
    "تط",
    "دض",
    "ضظ",
    "ذزظ",
    "كق",
    "حه",
    "أاإآء",
    "ىي",
    "ةه",
    "ck",
    "sc",
    "sz",
    "iy",
];
/// The letters of Arabic, the most used first. The list has them in the order
/// of the keyboard.
const ARABIC: &str = "ايلنمورتبةدعسفهكقأحجشطصخىذإئضغثزءؤظآ";

fn sound(a: char, b: char) -> bool {
    SOUNDS.iter().any(|set| set.contains(a) && set.contains(b))
}

/// What was found so far.
struct Found<'a> {
    list: &'a Dictionary,
    typed: &'a str,
    words: Vec<String>,
}
impl Found<'_> {
    /// Take the word if it is one, with a capital if it needs one.
    fn take(&mut self, word: &str) {
        if word.is_empty() || word == self.typed || self.words.iter().any(|w| w == word) {
            return;
        }
        if word.contains(' ') {
            if word.split(' ').all(|w| self.good(w)) {
                self.words.push(word.into())
            }
        } else if self.good(word) {
            self.words.push(word.into())
        } else {
            let name = title(word);
            if name != word && !self.words.contains(&name) && self.good(&name) {
                self.words.push(name)
            }
        }
    }
    fn good(&self, word: &str) -> bool {
        !word.is_empty() && self.list.is_word(word) && !self.list.is_quiet(word)
    }
}

/// How many letters are added, left out, changed or in the other's place
/// between two words. More than `most` is not counted.
fn distance(a: &[char], b: &[char], most: usize) -> usize {
    if a.len().abs_diff(b.len()) > most {
        return most + 1;
    }
    let mut before: Vec<usize> = vec![];
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let same = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (last[j - 1] + same).min(last[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(before[j - 2] + 1)
            }
            row.push(best)
        }
        if row.iter().all(|d| *d > most) {
            return most + 1;
        }
        before = std::mem::replace(&mut last, row);
    }
    last[b.len()].min(most + 1)
}

impl Dictionary {
    /// Words that may have been meant, the likeliest first.
    pub fn suggest(&self, word: &str, most: usize) -> Vec<String> {
        let word = self.normal(word);
        // A very long word is no slip of a finger.
        if word.is_empty() || word.chars().count() > 40 {
            return vec![];
        }
        let case = Case::of(&word);
        let small = match case {
            Case::Other => word,
            _ => word.to_lowercase(),
        };
        let mut found = Found {
            list: self,
            typed: &small,
            words: vec![],
        };
        for word in self.slips(&small) {
            found.take(&word)
        }
        self.letters_off(&small, &mut found);
        if found.words.is_empty() {
            for near in self.slips(&small) {
                for word in self.slips(&near) {
                    found.take(&word)
                }
            }
        }
        // Two words without the space between them.
        for (i, _) in small.char_indices().skip(1) {
            let (a, b) = small.split_at(i);
            let long = |s: &str| s.chars().count() > 1 || matches!(s, "a" | "i");
            if long(a) && long(b) {
                found.take(&format!("{a} {b}"))
            }
        }
        if found.words.len() < 2 {
            self.nearest(&small, &mut found)
        }
        let mut words: Vec<String> = vec![];
        for word in found.words {
            let word = case.give(&word);
            if !words.contains(&word) {
                words.push(word)
            }
        }
        words.truncate(most);
        words
    }

    /// The word with one of the usual mistakes put right.
    fn slips(&self, word: &str) -> Vec<String> {
        let mut out = vec![title(word), word.to_uppercase()];
        for (from, to) in &self.replace {
            let (start, end) = (from.starts_with('^'), from.ends_with('$'));
            let from = from.trim_start_matches('^').trim_end_matches('$');
            if from.is_empty() {
                continue;
            }
            for (i, _) in word.match_indices(from) {
                if start && i > 0 || end && i + from.len() < word.len() {
                    continue;
                }
                out.push(format!("{}{to}{}", &word[..i], &word[i + from.len()..]))
            }
        }
        let chars: Vec<char> = word.chars().collect();
        let with = |change: &dyn Fn(&mut Vec<char>)| {
            let mut chars = chars.clone();
            change(&mut chars);
            chars.into_iter().collect::<String>()
        };
        for i in 1..chars.len() {
            out.push(with(&|c| c.swap(i - 1, i)))
        }
        for (i, c) in chars.iter().enumerate() {
            for set in self.alike.iter().filter(|set| set.contains(c)) {
                for other in set.iter().filter(|o| *o != c) {
                    out.push(with(&|c| c[i] = *other))
                }
            }
        }
        // One letter too many, first where it is there twice.
        for twice in [true, false] {
            for i in 0..chars.len() {
                if (i > 0 && chars[i] == chars[i - 1]) == twice && chars.len() > 1 {
                    out.push(with(&|c| {
                        c.remove(i);
                    }))
                }
            }
        }
        out
    }

    /// Words with another letter in one place, or one more.
    fn letters_off(&self, word: &str, found: &mut Found) {
        let chars: Vec<char> = word.chars().collect();
        let mut tries: Vec<(usize, usize, char, bool)> = vec![];
        let mut letters = self.letters.clone();
        letters.sort_by_key(|c| ARABIC.chars().position(|a| a == *c));
        for (rank, letter) in letters.iter().enumerate() {
            for i in 0..=chars.len() {
                // A letter left out where it stands twice is the likeliest.
                let twice = i > 0 && chars[i - 1] == *letter;
                tries.push((if twice { 0 } else { rank + 6 }, i, *letter, true));
                if i < chars.len() && chars[i] != *letter {
                    let key = if beside(chars[i], *letter) { 0 } else { 14 };
                    // The first letter is seldom wrong.
                    let first = if i == 0 { 20 } else { 0 };
                    let rank = if sound(chars[i], *letter) {
                        3
                    } else {
                        rank + key + first
                    };
                    tries.push((rank, i, *letter, false))
                }
            }
        }
        tries.sort_by_key(|(rank, ..)| *rank);
        for (_, i, letter, more) in tries {
            let mut c = chars.clone();
            if more {
                c.insert(i, letter)
            } else {
                c[i] = letter
            }
            found.take(&c.into_iter().collect::<String>())
        }
    }

    /// The words of the list, and their forms, that are nearest.
    fn nearest(&self, word: &str, found: &mut Found) {
        let chars: Vec<char> = word.chars().collect();
        let most = (chars.len() / 3).clamp(1, 3);
        let mut near: Vec<(usize, String)> = vec![];
        for (stem, set) in self.entries() {
            let stem_chars: Vec<char> = stem.chars().collect();
            // The first letter, or the second, is as it was typed.
            if !(0..2).any(|i| stem_chars.get(i).is_some_and(|c| chars.get(i) == Some(c))) {
                continue;
            }
            let far = distance(&chars, &stem_chars, most);
            if far <= most {
                near.push((far, stem.into()))
            }
            // A form of it can only be nearer when the beginning is near.
            let shared = chars.len().min(stem_chars.len()).saturating_sub(1);
            if stem_chars.len() >= chars.len() + 2
                || distance(&chars[..shared], &stem_chars[..shared], most) > most
            {
                continue;
            }
            for s in &self.suffixes.all {
                if !self.has(set, s.flag) || !s.suits(stem, true) {
                    continue;
                }
                let Some(rest) = stem.strip_suffix(&*s.strip) else {
                    continue;
                };
                let form = format!("{rest}{}", s.add);
                let far = distance(&chars, &form.chars().collect::<Vec<_>>(), most);
                if far <= most {
                    near.push((far, form))
                }
            }
        }
        near.sort_by_key(|(far, _)| *far);
        near.truncate(12);
        for (_, word) in near {
            found.take(&word)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_apart_are_counted() {
        let far = |a: &str, b: &str| {
            let chars = |s: &str| s.chars().collect::<Vec<_>>();
            distance(&chars(a), &chars(b), 3)
        };
        assert_eq!(far("word", "word"), 0);
        assert_eq!(far("wrod", "word"), 1);
        assert_eq!(far("wrd", "word"), 1);
        assert_eq!(far("كتب", "كتاب"), 1);
        assert_eq!(far("word", "nothing"), 4);
    }
}
