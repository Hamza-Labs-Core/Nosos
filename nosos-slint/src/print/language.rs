// SPDX-License-Identifier: MPL-2.0
//! The language a PDF says its text is in, which a screen reader goes by. The
//! file tells it for each piece of text.
use super::*;
use std::collections::BTreeMap;

/// Languages that are written in Arabic letters.
const ARABIC: [&str; 14] = [
    "ar", "fa", "ur", "ps", "ckb", "ku", "sd", "ug", "pnb", "pa", "ks", "az", "ms", "prs",
];

/// The language of most of the text. None where nothing tells.
pub(super) fn of(document: &Document, pages: &[Page]) -> Option<String> {
    let arabic = mostly_arabic(pages);
    let mut letters: BTreeMap<&str, usize> = BTreeMap::new();
    for run in runs(document).filter(|run| !run.format.hidden) {
        let Some(proofing) = run.format.proofing.as_deref() else {
            continue;
        };
        let mut found = [0; 3];
        for c in run.text.chars().filter(|c| c.is_alphabetic()) {
            if is_arabic(c) == arabic {
                found[slot(c)] += 1;
            }
        }
        let tags = [&proofing.latin, &proofing.complex, &proofing.east_asia];
        for (tag, found) in tags.into_iter().zip(found) {
            let tag = tag.as_deref().filter(|tag| fits(tag, arabic));
            if let Some(tag) = tag.filter(|_| found > 0) {
                *letters.entry(tag).or_default() += found;
            }
        }
    }
    let most = letters.into_iter().max_by_key(|(_, count)| *count);
    // Latin letters are the letters of many languages.
    most.map(|(tag, _)| tag.to_owned())
        .or_else(|| arabic.then(|| "ar".into()))
}

fn runs(document: &Document) -> impl Iterator<Item = &nosos_core::Run> {
    document.blocks.iter().flat_map(|block| {
        let (own, cells) = match block {
            Block::Paragraph(p) => (Some(&**p), None),
            Block::Table(rows) => (None, Some(rows.iter().flatten())),
            Block::Break => (None, None),
        };
        let cells = cells.into_iter().flatten();
        own.into_iter()
            .chain(cells.flat_map(|cell| &cell.paragraphs))
            .flat_map(|p| &p.runs)
    })
}

/// Which of the three languages of a text a letter is in, as in Word.
fn slot(c: char) -> usize {
    match c {
        '\u{590}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{fb1d}'..='\u{fdff}' => 1,
        '\u{fe70}'..='\u{fefc}' => 1,
        '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' => 2,
        '\u{20000}'..='\u{3ffff}' => 2,
        _ => 0,
    }
}

fn is_arabic(c: char) -> bool {
    matches!(c, '\u{600}'..='\u{6ff}' | '\u{750}'..='\u{77f}' | '\u{8a0}'..='\u{8ff}'
        | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// Whether it is a language tag, and one for these letters.
fn fits(tag: &str, arabic: bool) -> bool {
    let mut parts = tag.split('-');
    let language = parts.next().unwrap_or_default();
    let word = |part: &str, length: std::ops::RangeInclusive<usize>| {
        length.contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    tag.len() <= 35
        && word(language, 2..=3)
        && language.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| word(part, 1..=8))
        && (!arabic || ARABIC.iter().any(|tag| language.eq_ignore_ascii_case(tag)))
}

#[test]
fn only_language_tags_for_the_letters_count() {
    for tag in ["fa-IR", "ar", "ur-PK", "ckb-Arab-IQ"] {
        assert!(fits(tag, true), "{tag}");
    }
    for tag in ["he-IL", "en-US"] {
        assert!(!fits(tag, true) && fits(tag, false), "{tag}");
    }
    for tag in [
        "",
        "-",
        "x",
        "fa_IR",
        "fa IR",
        "fa-",
        "0xfa",
        "(ar)",
        "fa-123456789",
    ] {
        assert!(!fits(tag, true) && !fits(tag, false), "{tag:?}");
    }
}
