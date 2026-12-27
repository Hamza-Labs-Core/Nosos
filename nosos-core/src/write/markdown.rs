// SPDX-License-Identifier: MPL-2.0
//! The marks of Markdown around bold, italic and struck text.
use super::markdown_words;
use crate::Run;

const MARKS: [&str; 3] = ["**", "*", "~~"];

/// Which of the marks a run is in.
fn looks(r: &Run, bold: bool) -> [bool; 3] {
    let f = &r.format;
    [f.bold && bold, f.italic, f.strike || f.double_strike]
}

/// The text of a paragraph with its marks. A mark closes only where its look
/// ends, and never beside a space, where Markdown would not take it for a mark.
/// In a heading, bold goes without saying.
pub(super) fn paragraph<'a>(runs: impl Iterator<Item = &'a Run>, bold: bool, out: &mut String) {
    let runs: Vec<(String, [bool; 3])> = runs
        .filter(|r| !r.format.hidden && !r.text.is_empty())
        .map(|r| {
            let mut words = String::new();
            markdown_words(r, &mut words);
            (words, looks(r, bold))
        })
        .collect();
    let blank = |words: &str| words.trim().is_empty();
    // The marks that are open, the outermost first.
    let mut open: Vec<usize> = vec![];
    let mut space = String::new();
    for (i, (words, look)) in runs.iter().enumerate() {
        if blank(words) {
            space.push_str(words);
            continue;
        }
        let text = words.trim_start();
        space.push_str(&words[..words.len() - text.len()]);
        while open.iter().any(|m| !look[*m]) {
            out.push_str(open.pop().map_or("", |m| MARKS[m]))
        }
        out.push_str(&space);
        // What lasts longest goes outside.
        let lasts = |m: &usize| {
            runs[i..]
                .iter()
                .take_while(|(words, look)| look[*m] || blank(words))
                .count()
        };
        let mut fresh: Vec<usize> = (0..3).filter(|m| look[*m] && !open.contains(m)).collect();
        fresh.sort_by_key(|m| std::cmp::Reverse(lasts(m)));
        for m in fresh {
            out.push_str(MARKS[m]);
            open.push(m)
        }
        let end = text.trim_end();
        out.push_str(end);
        space = text[end.len()..].to_owned();
    }
    for m in open.into_iter().rev() {
        out.push_str(MARKS[m])
    }
    out.push_str(&space);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs, each with the letters of its looks: b, i and s.
    fn marked(runs: &[(&str, &str)]) -> String {
        let runs: Vec<Run> = runs
            .iter()
            .map(|(text, looks)| {
                let mut run = Run {
                    text: (*text).into(),
                    format: Default::default(),
                    picture: None,
                };
                run.format.bold = looks.contains('b');
                run.format.italic = looks.contains('i');
                run.format.strike = looks.contains('s');
                run
            })
            .collect();
        let mut out = String::new();
        paragraph(runs.iter(), true, &mut out);
        out
    }

    #[test]
    fn marks_stand_at_the_words() {
        for (runs, expected) in [
            (
                &[("one", ""), (" two ", "b"), ("three", "")][..],
                "one **two** three",
            ),
            // Two runs of one look, as where a second person typed.
            (&[("on", "b"), ("e", "b")], "**one**"),
            (&[("one", "b"), (" ", ""), ("two", "b")], "**one two**"),
            (&[("one ", "b"), ("two", "bi")], "**one *two***"),
            (&[("one", "bi"), (" two", "b")], "***one* two**"),
            (&[("one", "bi"), (" two", "i")], "***one** two*"),
            (&[("one", "b"), (" two", "s")], "**one** ~~two~~"),
            (&[("عربي ", "i"), ("a*b", "bis")], "*عربي **~~a\\*b~~***"),
            (&[("  ", "b")], "  "),
            (&[], ""),
        ] {
            assert_eq!(marked(runs), expected);
        }
    }
}
