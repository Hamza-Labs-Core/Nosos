// SPDX-License-Identifier: MPL-2.0
//! The space around the lines of a paragraph, and where a page may end in it.
use super::{EditSession, UndoPayload};
use crate::{Block, Format, Result};
use std::sync::Arc;

/// The most space above or below a paragraph, and the highest line, in points.
pub const MAX_SPACE: f32 = 1000.;
/// The largest indent, in points: 22 inches, as in Word.
pub const MAX_INDENT: f32 = 1584.;
/// The least and the most lines that one line can take the room of.
pub const LINES: [f32; 2] = [0.1, 10.];

/// How far the lines of a paragraph are apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pitch {
    /// So many times the height the text asks for.
    Lines(f32),
    /// So many points, and more where the text is higher.
    AtLeast(f32),
    /// So many points, whatever the text asks for.
    Exactly(f32),
}

impl Pitch {
    /// The pitch a paragraph has. One that says nothing has single lines.
    pub fn of(f: &Format) -> Self {
        match f.spacing[2] {
            Some(points) if points >= 0. && f.line_rule_at_least => Self::AtLeast(points),
            Some(points) if points >= 0. => Self::Exactly(points),
            lines => Self::Lines(lines.map_or(1., |v| -v)),
        }
    }
    pub(super) fn apply_to(self, f: &mut Format) {
        let (Self::Lines(v) | Self::AtLeast(v) | Self::Exactly(v)) = self;
        if !v.is_finite() {
            return;
        }
        f.line_rule_at_least = matches!(self, Self::AtLeast(_));
        f.spacing[2] = Some(match self {
            Self::Lines(_) => -v.clamp(LINES[0], LINES[1]),
            _ => v.clamp(0., MAX_SPACE),
        })
    }
}

/// Give a paragraph its own space above (0) or below (1), in place of the
/// automatic one.
pub(super) fn set_space(f: &mut Format, side: usize, points: f32) {
    if points.is_finite() {
        f.spacing[side] = Some(points.clamp(0., MAX_SPACE));
        f.auto_spacing[side] = false
    }
}

/// How far a paragraph stands in from the margins, in points, or what of it to
/// change. The start is on the right in text that runs from right to left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Indents {
    /// The lines, or in a paragraph with a hanging indent the first one, where
    /// a list has its number.
    pub start: Option<f32>,
    pub end: Option<f32>,
    /// How much further in the first line starts, or, below zero, how much
    /// further in the others do.
    pub first: Option<f32>,
}

impl Indents {
    pub fn of(f: &Format) -> Self {
        let [left, right, first] = f.indent;
        Self {
            start: Some(left + first.min(0.)),
            end: Some(right),
            first: Some(first),
        }
    }
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    pub(super) fn apply_to(&self, f: &mut Format) {
        let fits = |v: f32| v.clamp(-MAX_INDENT, MAX_INDENT);
        let new = |v: Option<f32>| v.filter(|v| v.is_finite()).map(fits);
        let [left, _, old] = f.indent;
        if let Some(end) = new(self.end) {
            f.indent[1] = end
        }
        let first = new(self.first).unwrap_or(old);
        if new(self.start).is_some() || first != old {
            let start = new(self.start).unwrap_or(left + old.min(0.));
            f.indent[0] = fits(start - first.min(0.));
            f.indent[2] = first
        }
    }
}

impl EditSession {
    /// Give each of the paragraphs from `first` on its own alignment.
    pub fn align_paragraphs(&mut self, first: usize, aligns: &[Arc<str>]) -> Result<()> {
        self.ensure_editable()?;
        let blocks = first..first.saturating_add(aligns.len());
        let old_blocks = self.doc.blocks.get(blocks.clone());
        let old_blocks = old_blocks.ok_or("block index out of bounds")?.to_vec();
        let differs = |(block, align): (&Block, &Arc<str>)| matches!(block, Block::Paragraph(p) if p.format.align != *align);
        if !old_blocks.iter().zip(aligns).any(differs) {
            return Ok(());
        }
        self.break_typing_coalesce();
        for (block, align) in self.doc_mut().blocks[blocks].iter_mut().zip(aligns) {
            if let Block::Paragraph(p) = block {
                p.format.align = align.clone()
            }
        }
        self.record_change(
            UndoPayload::Blocks {
                start: first,
                old_blocks,
                new_len: aligns.len(),
                old_sections: None,
                old_text_bytes: self.text_bytes,
                old_word_count: self.word_count,
                markers: Vec::new(),
            },
            true,
        );
        Ok(())
    }
}

type Looks = (
    Option<Arc<[nosos_text::TabStop]>>,
    Option<Arc<crate::Frame>>,
    (Option<bool>, bool, Arc<str>, u8, Arc<str>, usize),
    ([f32; 3], [Option<f32>; 3], [bool; 2], bool),
    [bool; 4],
    [Option<bool>; 2],
);
/// All that a [`ParaFormatPatch`](super::ParaFormatPatch) can change.
pub(super) fn looks(f: &Format) -> Looks {
    (
        f.tab_stops.clone(),
        f.frame.clone(),
        (
            f.bidi,
            f.rtl,
            f.align.clone(),
            f.heading,
            f.list.clone(),
            f.level,
        ),
        (f.indent, f.spacing, f.auto_spacing, f.line_rule_at_least),
        [
            f.keep,
            f.keep_lines,
            f.page_break,
            f.widow_control.unwrap_or(true),
        ],
        [f.suppress_line_numbers, f.suppress_auto_hyphens],
    )
}
