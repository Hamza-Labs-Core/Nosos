// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::patch::glossary;

impl EditSession {
    pub fn block_names(&self) -> Result<Vec<String>> {
        self.doc
            .origin
            .as_ref()
            .map_or_else(|| Ok(vec![]), |o| glossary::names(o.bytes()))
    }

    pub fn save_block(&mut self, name: &str, fragment: &Document) -> Result<()> {
        self.ensure_editable()?;
        let name = name.trim();
        if name.is_empty()
            || name.len() > 255
            || name.chars().any(char::is_control)
            || fragment.blocks.is_empty()
            || blocks_text_bytes(&fragment.blocks) > MAX_INSERT_BYTES
            || self.doc.odt_origin.is_some()
        {
            return Err("invalid building block");
        }
        let source = crate::write::write_docx(&self.doc)?;
        let bytes = glossary::add(&source, name, fragment)?;
        let next = Self::open(&bytes)?;
        if next.joined_text(true) != self.joined_text(true) {
            return Err("invalid building block");
        }
        tracing::info!(blocks = fragment.blocks.len(), "saved Word building block");
        self.commit_package(next)
    }

    pub fn named_block(&self, name: &str) -> Result<Vec<Block>> {
        let origin = self.doc.origin.as_ref().ok_or("invalid building block")?;
        let mut doc = glossary::read(origin.bytes(), name.trim())?;
        if doc.incomplete() || doc.blocks.is_empty() {
            return Err("invalid building block");
        }
        // Source positions in the glossary refer to another story. Never
        // mistake them for runs in the current body when patching the file.
        let mut blocks = std::mem::take(&mut doc.blocks);
        let detach = |p: &mut Paragraph| {
            p.format.list = list_kind(&doc, p).into();
            p.format.source = 0;
            p.format.control_locked = false;
            p.format.bookmarks = None;
            p.format.mark_revision = None;
            p.runs.retain(|r| !r.format.generated_marker);
            for r in &mut p.runs {
                let f = &mut r.format;
                f.source = 0;
                f.run = 0;
                f.inner = 0;
                f.control = 0;
                f.control_locked = false;
                f.complex_field = 0;
                f.simple_field = 0;
                f.anchors = None;
                f.commented = None;
            }
        };
        for b in &mut blocks {
            match b {
                Block::Paragraph(p) => detach(p),
                Block::Table(rows) => {
                    for cell in rows.iter_mut().flatten() {
                        cell.origin = Default::default();
                        cell.paragraphs.iter_mut().for_each(detach);
                    }
                }
                Block::Break => {
                    *b = Block::Paragraph(Box::new(Paragraph {
                        format: Format {
                            page_break: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    }))
                }
            }
        }
        tracing::debug!(blocks = blocks.len(), "loaded Word building block");
        Ok(blocks)
    }
}
