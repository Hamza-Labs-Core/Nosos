// SPDX-License-Identifier: MPL-2.0
//! Content controls that say that what is in them stays as it is. The lock of
//! a control is also one for the controls inside it. Text beside such a
//! control can be edited; text in it can not, whichever way the edit comes.
use super::*;
use std::ops::Range;

/// What an edit of locked text is refused with.
pub(crate) const LOCKED: &str = "the content control is locked";

/// Whether a control keeps some of this paragraph, or all of it, as it is.
pub(crate) fn is_locked(p: &Paragraph) -> bool {
    p.format.control_locked || p.runs.iter().any(|r| r.format.control_locked)
}

/// Whether a table has locked text in it.
pub(super) fn in_rows(rows: &[Vec<Cell>]) -> bool {
    rows.iter()
        .flatten()
        .flat_map(|c| &c.paragraphs)
        .any(is_locked)
}

/// Whether one of these blocks has locked text in it.
pub(super) fn in_blocks(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::Paragraph(p) => is_locked(p),
        Block::Table(rows) => in_rows(rows),
        Block::Break => false,
    })
}

/// Whether a change of this part of a paragraph is one of locked text. For an
/// empty part that is text put in there: at the edge of a control it is
/// beside it, and not in it.
pub(crate) fn touches(p: &Paragraph, part: Range<usize>) -> bool {
    if !is_locked(p) {
        return false;
    }
    if p.format.control_locked {
        return true;
    }
    if part.is_empty() {
        let (left, right) = split_runs_at(p, part.start);
        let edge = |r: Option<&Run>| {
            let f = &r?.format;
            f.control_locked.then_some(f.control)
        };
        let before = edge(left.last());
        return before.is_some() && before == edge(right.first());
    }
    let mut end = 0;
    p.runs.iter().any(|r| {
        let start = end;
        end += r.text.len();
        r.format.control_locked && start < part.end && part.start < end
    })
}

/// What is typed beside a locked control does not go into it.
pub(super) fn leave(f: &mut Format) {
    if f.control_locked {
        // With the run of the locked text it would be saved beside that text,
        // in the control.
        f.run = 0;
        f.control = 0;
        f.control_lines = false;
        f.control_fixed = false;
        f.control_in_link = false;
        f.control_locked = false;
    }
}

/// What a change of a table has to leave as it is.
pub(super) struct Held {
    /// The locked paragraphs, whatever their order.
    texts: Vec<String>,
    /// The text of every cell, when a control locks the table whole.
    whole: Option<Vec<Vec<String>>>,
}

impl Held {
    pub(super) fn of(rows: &[Vec<Cell>]) -> Self {
        let text = |p: &Paragraph| -> String { p.runs.iter().map(|r| r.text.as_str()).collect() };
        let mut all = rows.iter().flatten().flat_map(|c| &c.paragraphs).peekable();
        let whole = all.peek().is_some() && all.all(|p| p.format.control_locked);
        let cell = |c: &Cell| c.paragraphs.iter().map(text).collect::<Vec<_>>().join("\n");
        let all = rows.iter().flatten().flat_map(|c| &c.paragraphs);
        let mut texts: Vec<String> = all.filter(|p| is_locked(p)).map(text).collect();
        texts.sort();
        Self {
            texts,
            whole: whole.then(|| {
                let row = |row: &Vec<Cell>| row.iter().map(cell).collect();
                rows.iter().map(row).collect()
            }),
        }
    }

    /// Refuse a table that lost some of it. Rows with locked text may move
    /// when the lock is around that text alone.
    pub(super) fn is_in(&self, rows: &[Vec<Cell>]) -> Result<()> {
        if self.texts.is_empty() {
            return Ok(());
        }
        let after = Self::of(rows);
        let mut left = after.texts.iter();
        let kept = self
            .texts
            .iter()
            .all(|text| left.any(|other| other == text));
        if !kept || self.whole.is_some() && self.whole != after.whole {
            return Err(LOCKED);
        }
        Ok(())
    }
}

impl EditSession {
    /// Refuse a change between these places when it would be one of locked
    /// text. A place that is none is left to the change itself.
    pub(super) fn unlocked(&self, range: DocRange) -> Result<()> {
        let (a, b) = range.ordered();
        let (Ok(start), Ok(end)) = (self.clamp_pos(a), self.clamp_pos(b)) else {
            return Ok(());
        };
        let start = self.after_mark(self.clear_of_objects(start, a == b));
        let end = self.after_mark(self.clear_of_objects(end, true));
        let blocks = &self.doc.blocks[start.block..=end.block];
        let locked = match blocks {
            [Block::Paragraph(p)] => touches(p, start.offset..end.offset.max(start.offset)),
            [Block::Paragraph(first), middle @ .., Block::Paragraph(last)] => {
                // The two become one paragraph, so neither may be locked whole.
                let len = paragraph_text_bytes(first);
                first.format.control_locked
                    || last.format.control_locked
                    || start.offset < len && touches(first, start.offset..len)
                    || end.offset > 0 && touches(last, 0..end.offset)
                    || in_blocks(middle)
            }
            _ => false,
        };
        if locked {
            tracing::debug!(blocks = blocks.len(), "an edit of locked text was refused");
            return Err(LOCKED);
        }
        Ok(())
    }

    /// Refuse a new block before the block `at` when both beside it are in a
    /// locked control: it would be in there too.
    pub(super) fn unlocked_between(&self, at: usize) -> Result<()> {
        let locked = |i: usize| {
            let block = self.doc.blocks.get(i);
            matches!(block, Some(Block::Paragraph(p)) if p.format.control_locked)
        };
        if at > 0 && locked(at - 1) && locked(at) {
            return Err(LOCKED);
        }
        Ok(())
    }
}
