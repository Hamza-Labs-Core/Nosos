// SPDX-License-Identifier: MPL-2.0
//! Counts for the body and logical UTF-8 selections, including table cells.
use super::{EditSession, Paragraph, ParagraphAt, TextMatch};
use crate::DocumentLayout;
use std::{collections::BTreeMap, ops::Range};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    pub words: usize,
    pub characters: usize,
    pub without_spaces: usize,
    pub paragraphs: usize,
    pub pages: usize,
}

impl Counts {
    fn span(&mut self, para: &Paragraph, part: Range<usize>) {
        let mut offset = 0;
        let mut inside = false;
        for run in &para.runs {
            let start = offset;
            offset += run.text.len();
            if run.format.generated_marker || offset <= part.start || start >= part.end {
                continue;
            }
            let Some(text) = run
                .text
                .get(part.start.saturating_sub(start)..part.end.min(offset) - start)
            else {
                continue;
            };
            for ch in text.chars() {
                self.characters += 1;
                let word = !ch.is_whitespace();
                self.without_spaces += usize::from(word);
                self.words += usize::from(word && !inside);
                inside = word;
            }
        }
    }
}

impl EditSession {
    /// Layout must have reached the last page. Pass sorted, disjoint ranges,
    /// as used for replacement. Paragraph breaks are not counted as letters.
    pub fn counts(&self, layout: &DocumentLayout, selected: &[TextMatch]) -> (Counts, Counts) {
        tracing::debug!(
            selection = !selected.is_empty(),
            "calculate document counts"
        );
        let mut ranges: BTreeMap<ParagraphAt, Vec<Range<usize>>> = BTreeMap::new();
        for m in selected.iter().filter(|m| m.start < m.end) {
            ranges.entry(m.at).or_default().push(m.start..m.end);
        }
        let mut total = Counts {
            pages: layout.pages().len(),
            ..Counts::default()
        };
        let mut selection = Counts::default();
        for (at, p) in self.selection_paragraphs() {
            total.paragraphs += 1;
            total.span(p, 0..usize::MAX);
            if let Some(parts) = ranges.get(&at) {
                selection.paragraphs += 1;
                for part in parts {
                    selection.span(p, part.clone());
                }
            }
        }
        for (page, sheet) in layout.pages().iter().enumerate() {
            if layout.page_lines(page).iter().any(|src| {
                let at = (src.block, src.cell.map(|(r, c, i, _)| (r, c, i)));
                let line = &sheet.lines[src.line].line.range;
                ranges.get(&at).is_some_and(|parts| {
                    parts
                        .iter()
                        .any(|part| part.start < line.end && part.end > line.start)
                })
            }) {
                selection.pages += 1;
            }
        }
        (total, selection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::DocPos;
    #[test]
    fn counts_arabic_and_disjoint_spans_once_per_page_and_paragraph() {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "one نص two", None, false)
            .unwrap();
        let mut layout = DocumentLayout::new(edit.document(), true).unwrap();
        layout.ensure_all(edit.document()).unwrap();
        let span = |start, end| TextMatch {
            at: (0, None),
            start,
            end,
        };
        let (total, selected) = edit.counts(&layout, &[span(0, 3), span(4, 8)]);
        assert_eq!(
            total,
            Counts {
                words: 3,
                characters: 10,
                without_spaces: 8,
                paragraphs: 1,
                pages: 1
            }
        );
        assert_eq!(
            selected,
            Counts {
                words: 2,
                characters: 5,
                without_spaces: 5,
                paragraphs: 1,
                pages: 1
            }
        );
        assert_eq!(edit.counts(&layout, &[]).1, Counts::default());
    }
}
