// SPDX-License-Identifier: MPL-2.0
//! Replace, for one match and for all of them.
use super::*;
use maktab_kit::plural::ArabicForms;
use nosos_core::edit::TextMatch;

/// Matches were replaced. The notice says how many.
pub(super) const REPLACED: &str = "matches were replaced";
/// This match is on the page but cannot be written over.
pub(super) const KEPT: &str = "this match cannot be replaced";

/// How many matches a step over all of them changed and left.
#[derive(Clone, Copy, Default)]
pub(super) struct Outcome {
    pub done: usize,
    pub kept: usize,
}

impl Outcome {
    pub fn told(self, arabic: bool) -> String {
        let (done, kept) = (self.done, self.kept);
        if arabic {
            const DONE: ArabicForms<'static> = ArabicForms {
                zero: "لم يُستبدل شيء.",
                one: "استُبدلت نتيجة واحدة.",
                two: "استُبدلت نتيجتان.",
                few: "استُبدلت {n} نتائج.",
                many: "استُبدلت {n} نتيجة.",
                other: "استُبدلت {n} نتيجة.",
            };
            const KEPT: ArabicForms<'static> = ArabicForms {
                zero: "",
                one: " بقيت نتيجة واحدة لا يمكن تعديلها هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
                two: " بقيت نتيجتان لا يمكن تعديلهما هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
                few: " بقيت {n} نتائج لا يمكن تعديلها هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
                many: " بقيت {n} نتيجة لا يمكن تعديلها هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
                other: " بقيت {n} نتيجة لا يمكن تعديلها هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
            };
            return DONE.format(done as u64) + &KEPT.format(kept as u64);
        }
        let done = match done {
            0 => "Nothing was replaced.".to_owned(),
            1 => "1 match was replaced.".to_owned(),
            n => format!("{n} matches were replaced."),
        };
        let kept = match kept {
            0 => String::new(),
            1 => " 1 match can't be edited here, such as text in a note or a comment, or text deleted in review.".to_owned(),
            n => format!(" {n} matches can't be edited here, such as text in a note or a comment, or text deleted in review."),
        };
        done + &kept
    }
}

impl EditorController {
    /// A match as the document knows it, when it is in the body.
    fn in_document(((_, part, (block, cell, start)), end): &(Spot, usize)) -> Option<TextMatch> {
        (*part == 1).then_some(TextMatch {
            at: (*block, *cell),
            start: *start,
            end: *end,
        })
    }

    /// Replace the match that is selected, if one is.
    pub(super) fn replace_one(&mut self, ui: &EditorWindow) -> Result<()> {
        let Some(query) = self.query(ui, &ui.get_find_text()) else {
            return Ok(());
        };
        if self.viewed.as_ref().is_some_and(|(_, r)| !r.is_empty()) {
            self.hint = Some(KEPT);
            return Ok(());
        }
        let (start, end) = self.cursor.range.ordered();
        let selected = TextMatch {
            at: (start.block, self.cursor.cell),
            start: start.offset,
            end: end.offset,
        };
        let found = self.found(&query);
        let on_match = start.block == end.block
            && found
                .hits
                .iter()
                .any(|hit| Self::in_document(hit).as_ref() == Some(&selected));
        self.found = Some(found);
        if !on_match {
            return Ok(());
        }
        if !self.edit.can_replace(&selected) {
            self.hint = Some(KEPT);
            return Ok(());
        }
        let with = ui.get_replace_text();
        let done = self
            .edit
            .replace_matches(&[selected], |old| query.replacement(old, &with))?;
        if let Some((_, range)) = done.first() {
            // The search goes on after what was put in.
            self.caret_at(DocPos::new(start.block, range.end));
        }
        Ok(())
    }

    /// Replace every match in the document, as one step to undo.
    pub(super) fn replace_all(&mut self, ui: &EditorWindow) -> Result<()> {
        let Some(query) = self.query(ui, &ui.get_find_text()) else {
            return Ok(());
        };
        let found = self.found(&query);
        let matches: Vec<TextMatch> = found.hits.iter().filter_map(Self::in_document).collect();
        let with = ui.get_replace_text();
        let count = |paragraphs: &[Paragraph]| {
            let texts = paragraphs.iter().map(|p| {
                let runs = p.runs.iter().map(|r| r.text.as_str());
                query.ranges(&runs.collect::<String>()).len()
            });
            texts.sum::<usize>()
        };
        let in_header = |doc: &Document| {
            let mut all = vec![];
            for (i, block) in doc.blocks.iter().enumerate() {
                let mut find = |cell, p: &Paragraph| {
                    let text: String = p.runs.iter().map(|r| r.text.as_str()).collect();
                    all.extend(query.ranges(&text).into_iter().map(|r| TextMatch {
                        at: (i, cell),
                        start: r.start,
                        end: r.end,
                    }))
                };
                match block {
                    Block::Paragraph(p) => find(None, p),
                    Block::Table(rows) => {
                        for (r, row) in rows.iter().enumerate() {
                            for (c, cell) in row.iter().enumerate() {
                                for (n, p) in cell.paragraphs.iter().enumerate() {
                                    find(Some((r, c, n)), p)
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            all
        };
        // The notes and comments stay, and so do the headers of an OpenDocument
        // file.
        let doc = self.edit.document();
        let aside = [
            &doc.footnotes,
            &doc.endnotes,
            &doc.comments,
            &doc.header,
            &doc.footer,
        ];
        let aside: usize = aside.map(|part| count(part)).iter().sum();
        let (done, [headers, changed]) =
            self.edit
                .replace_everywhere(&matches, in_header, |old| query.replacement(old, &with))?;
        // The caret stays beside the letters it was beside.
        let pos = self.cursor.range.focus;
        let here = (pos.block, self.cursor.cell);
        let mut offset = pos.offset;
        for (old, new) in done.iter().filter(|(old, _)| old.at == here) {
            if old.end <= pos.offset {
                offset = new.end + (pos.offset - old.end);
            } else if old.start < pos.offset {
                offset = new.end;
            }
        }
        if !done.is_empty() {
            self.viewed = None;
            self.caret_at(DocPos::new(pos.block, offset));
        }
        ui.set_find_status("".into());
        self.outcome = Outcome {
            done: done.len() + changed,
            kept: matches.len() - done.len() + headers - changed + aside,
        };
        self.hint = Some(REPLACED);
        Ok(())
    }

    pub(super) fn caret_at(&mut self, pos: DocPos) {
        self.cursor.range = DocRange::collapsed(pos);
        self.cursor.cells = None;
        self.cursor.forget();
        self.typing = None;
    }
}
