// SPDX-License-Identifier: MPL-2.0
use super::*;

const MISSING: &str = "invalid destination";
const INVALID: &str = "invalid chapter move";

fn ordinal(input: &str) -> Option<usize> {
    input
        .trim()
        .chars()
        .try_fold(0usize, |n, c| {
            let d = match c {
                '٠'..='٩' => c as u32 - '٠' as u32,
                '۰'..='۹' => c as u32 - '۰' as u32,
                _ => c.to_digit(10)?,
            };
            n.checked_mul(10)?.checked_add(d as usize)
        })?
        .checked_sub(1)
}

fn heading(b: &Block) -> Option<u8> {
    match b {
        Block::Paragraph(p) if p.format.heading > 0 => Some(p.format.heading),
        _ => None,
    }
}

fn destination(edit: &EditSession, kind: &str, n: usize) -> Option<Place> {
    let doc = edit.document();
    let blocks = doc.blocks.iter().enumerate();
    let i = match kind {
        "1" => blocks.filter(|(_, b)| heading(b).is_some()).nth(n)?.0,
        "2" => {
            let start = if n == 0 {
                0
            } else {
                doc.sections.get(n - 1)?.0
            };
            let end = doc.sections.get(n).map_or(doc.blocks.len(), |s| s.0);
            (start..end).find(|&i| {
                matches!(
                    doc.blocks.get(i),
                    Some(Block::Paragraph(_) | Block::Table(_))
                )
            })?
        }
        "3" => {
            let ((block, cell), offset) = edit.comment_at(n)?;
            return Some((block, cell, offset));
        }
        "5" => {
            let (block, cell) = edit
                .link_places()
                .into_iter()
                .filter(|p| p.level == 0)
                .nth(n)?
                .at;
            return Some((block, cell, 0));
        }
        "4" => {
            blocks
                .filter(|(_, b)| matches!(b, Block::Table(_)))
                .nth(n)?
                .0
        }
        _ => return None,
    };
    Some((i, None, 0))
}

impl EditorController {
    pub(super) fn navigate_number(&mut self, ui: &EditorWindow, arg: &str) -> Result<()> {
        let (kind, input) = arg.split_once(':').ok_or(MISSING)?;
        let n = ordinal(input).ok_or(MISSING)?;
        if kind == "0" {
            if n >= self.layout.pages().len() {
                return Err(MISSING);
            }
            self.command(ui, "page", &n.to_string())?;
        } else {
            let (block, cell, offset) = destination(&self.edit, kind, n).ok_or(MISSING)?;
            if matches!(kind, "3" | "5") {
                let (page, line) = self
                    .layout
                    .find_line_for_cursor(block, cell, offset)
                    .ok_or(MISSING)?;
                self.go(page, line, offset, None, false)?;
            } else {
                self.command(ui, "block", &block.to_string())?;
            }
        }
        ui.set_dialog("".into());
        tracing::debug!("Navigated to numbered destination");
        Ok(())
    }

    pub(super) fn chapter(&mut self, cmd: &str, arg: &str) -> Result<()> {
        let blocks = &self.edit.document().blocks;
        let (at, drop) = if cmd == "chapter-drop" {
            let (a, b) = arg.split_once(':').ok_or(INVALID)?;
            (
                a.parse::<usize>().map_err(|_| INVALID)?,
                Some(b.parse::<usize>().map_err(|_| INVALID)?),
            )
        } else {
            let at = if arg.is_empty() {
                (0..=self.cursor.range.focus.block)
                    .rev()
                    .find(|&i| heading(&blocks[i]).is_some())
                    .ok_or(INVALID)?
            } else {
                arg.parse().map_err(|_| INVALID)?
            };
            (at, None)
        };
        let level = blocks.get(at).and_then(heading).ok_or(INVALID)?;
        let dest = if matches!(cmd, "chapter-raise" | "chapter-lower") {
            let next = if cmd == "chapter-raise" {
                level - 1
            } else {
                level.saturating_add(1)
            };
            if !(1..=6).contains(&next) {
                return Err(INVALID);
            }
            let key = self.edit.styles().heading(next);
            self.edit.apply_style(
                DocRange::collapsed(DocPos::new(at, self.marker_len(at))),
                &key,
            )?;
            at
        } else {
            let target = drop
                .or_else(|| self.edit.adjacent_chapter(at, cmd == "chapter-down"))
                .ok_or(INVALID)?;
            self.edit.move_chapter(at, target)?
        };
        self.cursor = Cursor::at(DocPos::new(dest, self.marker_len(dest)));
        tracing::debug!("Edited outline heading");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn positive_checked_numbers() {
        for s in ["45", " ٤٥ ", "۴۵", "4٥"] {
            assert_eq!(ordinal(s), Some(44));
        }
        for s in ["", "٠", "-1", "+1", "1.5", "1 2", "184467440737095516160"] {
            assert_eq!(ordinal(s), None);
        }
    }
    #[test]
    fn numbered_body_targets() {
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks.push(Block::Table(vec![]));
        doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
            format: Format {
                source: 7,
                heading: 2,
                ..Default::default()
            },
            runs: vec![nosos_core::Run {
                text: "[2]".into(),
                picture: None,
                format: Format {
                    comment_reference: true,
                    ..Default::default()
                },
            }],
        })));
        doc.sections.push((1, doc.section.clone()));
        doc.bookmarks.push(("place".into(), 7));
        let edit = EditSession::from_document(doc.clone());
        for (kind, n, i) in [
            ("1", 0, 2),
            ("2", 0, 0),
            ("2", 1, 1),
            ("3", 0, 2),
            ("4", 0, 1),
            ("5", 0, 2),
        ] {
            assert_eq!(destination(&edit, kind, n), Some((i, None, 0)));
            assert_eq!(destination(&edit, kind, 9), None);
        }
        let Block::Paragraph(mut p) = doc.blocks.pop().unwrap() else {
            unreachable!()
        };
        p.runs.insert(
            0,
            nosos_core::Run {
                text: "قبل".into(),
                format: Format::default(),
                picture: None,
            },
        );
        let Block::Table(rows) = &mut doc.blocks[1] else {
            unreachable!()
        };
        rows.push(vec![nosos_core::Cell {
            paragraphs: vec![*p],
            ..Default::default()
        }]);
        let edit = EditSession::from_document(doc);
        assert_eq!(
            destination(&edit, "3", 0),
            Some((1, Some((0, 0, 0)), "قبل".len()))
        );
        assert_eq!(destination(&edit, "5", 0), Some((1, Some((0, 0, 0)), 0)));
    }
}
