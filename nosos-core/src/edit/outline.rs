// SPDX-License-Identifier: MPL-2.0
use super::*;

const INVALID: &str = "invalid chapter move";

impl EditSession {
    fn heading_at(&self, index: usize) -> Option<u8> {
        match self.doc.blocks.get(index)? {
            Block::Paragraph(p) if p.format.heading > 0 => Some(p.format.heading),
            _ => None,
        }
    }

    fn chapter_end(&self, start: usize, level: u8) -> usize {
        (start + 1..self.block_count())
            .find(|&i| self.heading_at(i).is_some_and(|h| h <= level))
            .unwrap_or(self.block_count())
    }

    /// The previous or next sibling, without crossing a parent heading.
    pub fn adjacent_chapter(&self, start: usize, down: bool) -> Option<usize> {
        let level = self.heading_at(start)?;
        let other = if down {
            self.chapter_end(start, level)
        } else {
            (0..start)
                .rev()
                .find(|&i| self.heading_at(i).is_some_and(|h| h <= level))?
        };
        (self.heading_at(other) == Some(level)).then_some(other)
    }

    /// Drop above an earlier heading or below a later heading and its children.
    /// Rotate whole blocks, retaining the source identities used by DOCX saves.
    pub fn move_chapter(&mut self, start: usize, target: usize) -> Result<usize> {
        self.ensure_editable()?;
        let level = self.heading_at(start).ok_or(INVALID)?;
        let other = self.heading_at(target).ok_or(INVALID)?;
        let end = self.chapter_end(start, level);
        if (start..end).contains(&target) {
            return Err(INVALID);
        }
        let (lo, hi, dest) = if target < start {
            (target, end, target)
        } else {
            let hi = self.chapter_end(target, other);
            (start, hi, hi - (end - start))
        };
        let old_blocks = self.doc.blocks[lo..hi].to_vec();
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let list_ids = lists_of(&old_blocks);
        self.last_typing_pos = None;
        self.last_typing_explicit_fmt = None;
        let blocks = &mut self.doc_mut().blocks[lo..hi];
        if target < start {
            blocks.rotate_right(end - start)
        } else {
            blocks.rotate_left(end - start)
        }
        let markers = relabel_list_markers(self.doc_mut(), &list_ids, lo..hi);
        if !list_ids.is_empty() {
            self.text_bytes = document_text_bytes(&self.doc);
            self.word_count = document_word_count(&self.doc);
        }
        self.record_change(
            UndoPayload::Blocks {
                start: lo,
                old_blocks,
                new_len: hi - lo,
                old_sections: None,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn siblings_include_descendants_and_reject_self_drops() {
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks = [1, 2, 0, 2, 1, 0]
            .into_iter()
            .map(|heading| {
                Block::Paragraph(Box::new(Paragraph {
                    format: Format {
                        heading,
                        ..Default::default()
                    },
                    runs: vec![],
                }))
            })
            .collect();
        let mut s = EditSession::from_document(doc);
        assert_eq!(s.adjacent_chapter(1, false), None);
        assert_eq!(s.adjacent_chapter(3, false), Some(1));
        assert_eq!(s.adjacent_chapter(0, true), Some(4));
        assert!(s.move_chapter(0, 3).is_err());
        assert!(s.move_chapter(2, 0).is_err());
        assert_eq!(s.move_chapter(0, 4), Ok(2));
        assert_eq!(s.heading_at(3), Some(2));
        assert!(s.undo());
        assert_eq!(s.heading_at(1), Some(2));
        assert!(s.redo());
        assert_eq!(s.move_chapter(2, 0), Ok(0));
        assert_eq!(s.heading_at(1), Some(2));
    }
}
