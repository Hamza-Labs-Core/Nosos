// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::TextFrame;

impl EditSession {
    /// Word stores a drop capital in its own floating paragraph. Rejoin it
    /// before changing modes so a second application never drops another letter.
    pub fn set_text_frame(
        &mut self,
        block: usize,
        frame: Option<TextFrame>,
        word: bool,
    ) -> Result<()> {
        let at = |index: usize| match self.doc.blocks.get(index) {
            Some(Block::Paragraph(p)) => Some(p.as_ref()),
            _ => None,
        };
        let cap = |p: &Paragraph| p.format.text_frame.as_ref().is_some_and(|f| f.is_cap());
        let mut start = block;
        let mut p = at(block).ok_or("invalid text frame")?.clone();
        if p.format.text_frame.is_none() && block > 0 && at(block - 1).is_some_and(cap) {
            start -= 1;
            p = at(start).unwrap().clone();
        }
        let mut end = start + 1;
        if let Some(body) = at(end).filter(|q| cap(&p) && q.format.text_frame.is_none()) {
            let base = body.runs.first().map_or(&body.format, |r| &r.format);
            for r in &mut p.runs {
                r.format.size = base.size;
                r.format.cs_size = base.cs_size;
            }
            let page_break = p.format.page_break;
            p.format = body.format.clone();
            p.format.page_break |= page_break;
            p.runs.extend(body.runs.iter().cloned());
            end += 1;
        }
        if paragraph_text_bytes(&p) > MAX_PARAGRAPH_BYTES {
            return Err("inserted text exceeds size limit");
        }
        p.format.text_frame = None;
        let mut blocks = vec![];
        if let Some(frame) = frame {
            if frame.width > 31680
                || frame.height > 31680
                || frame.x.unsigned_abs() > 31680
                || frame.y.unsigned_abs() > 31680
                || frame.v_space > 31680
                || frame.h_space > 31680
                || !matches!(
                    frame.wrap.as_str(),
                    "" | "auto" | "around" | "none" | "tight" | "through" | "notBeside"
                )
                || !matches!(frame.drop_cap.as_str(), "" | "none" | "drop" | "margin")
            {
                return Err("invalid text frame");
            }
            tracing::debug!(
                drop_cap = frame.is_cap(),
                word,
                lines = frame.lines,
                "positioning paragraph"
            );
            if frame.is_cap() {
                if !(2..=10).contains(&frame.lines)
                    || p.format.graphics.is_some()
                    || p.format.undrawn
                    || p.runs.iter().any(|r| {
                        r.format.generated_marker
                            || r.format.control != 0
                            || r.format.complex_field != 0
                            || r.format.simple_field != 0
                            || r.format.object != 0
                    })
                {
                    return Err("invalid text frame");
                }
                let s: String = p.runs.iter().map(|r| r.text.as_str()).collect();
                let head = s.trim_start();
                if head.is_empty() {
                    return Err("invalid text frame");
                }
                let len = if word {
                    head.find(char::is_whitespace).unwrap_or(head.len())
                } else {
                    nosos_text::first_grapheme_len(head)
                };
                let (mut prefix, tail) = split_runs_at(&p, s.len() - head.len() + len);
                let mut format = p.format.clone();
                format.source = 0;
                let lines = frame.lines;
                format.text_frame = Some(Arc::new(frame));
                format.bookmarks = None;
                format.spacing = [None; 3];
                let size =
                    prefix.first().and_then(|r| r.format.size).unwrap_or(12.) * f32::from(lines);
                for r in &mut prefix {
                    r.format.size = Some(size.min(300.));
                    r.format.cs_size = r.format.size;
                }
                blocks.push(Block::Paragraph(Box::new(Paragraph {
                    format,
                    runs: prefix,
                })));
                p.format.page_break = false;
                p.runs = tail;
            } else {
                p.format.text_frame = Some(Arc::new(frame));
            }
        }
        blocks.push(Block::Paragraph(Box::new(p)));
        self.replace_blocks(start..end, blocks)
    }
}
