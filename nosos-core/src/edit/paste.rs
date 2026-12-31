// SPDX-License-Identifier: MPL-2.0
//! Insert a clipboard fragment through the same history and section splice as typing.
use super::*;

impl EditSession {
    fn prepare_fragment(&mut self, blocks: &mut [Block]) -> Result<()> {
        self.ensure_editable()?;
        if blocks.is_empty()
            || blocks.len() > MAX_BLOCKS
            || blocks_text_bytes(blocks) > MAX_INSERT_BYTES
        {
            return Err("inserted text exceeds size limit");
        }
        let mut object = pictures::next_object(&self.doc);
        let mut kinds: [Option<Arc<str>>; 2] = [None, None];
        let mut prepare = |p: &mut Paragraph| {
            if matches!(&*p.format.list, "decimal" | "bullet") {
                let bullet = &*p.format.list == "bullet";
                let id = kinds[usize::from(bullet)]
                    .get_or_insert_with(|| self.new_list(lists::style(bullet)));
                p.format.list = id.clone();
                if let Some(mark) = styles::new_mark(&p.format, &self.doc.lists) {
                    p.runs.insert(0, mark)
                }
            }
            // A copy of locked text is not in the control that locks it.
            p.format.control_locked = false;
            for run in &mut p.runs {
                run.format.control_locked = false;
                if run.picture.is_some()
                    || run.format.field.is_some()
                    || run.format.field_code.is_some()
                {
                    run.format.object = object;
                    object = object.saturating_add(1)
                }
            }
        };
        for b in blocks {
            match b {
                Block::Paragraph(p) => prepare(p),
                Block::Table(rows) => {
                    if rows.is_empty()
                        || rows.len() > MAX_TABLE_ROWS
                        || rows
                            .iter()
                            .any(|r| r.is_empty() || r.len() > MAX_TABLE_COLS)
                        || rows.iter().map(Vec::len).sum::<usize>() > MAX_NEW_CELLS
                    {
                        return Err("invalid table dimensions");
                    }
                    for cell in rows.iter_mut().flatten() {
                        for p in &mut cell.paragraphs {
                            prepare(p)
                        }
                    }
                }
                Block::Break => return Err("invalid selection"),
            }
        }
        Ok(())
    }

    /// Paste a rectangular range without changing the destination grid.
    pub fn paste_cells(
        &mut self,
        block: usize,
        row: usize,
        col: usize,
        rows: Vec<Vec<Cell>>,
    ) -> Result<()> {
        let target = self.table(block).ok_or("expected table")?;
        let mut removed = 0;
        for (i, line) in rows.iter().enumerate() {
            let dest = target
                .get(row.saturating_add(i))
                .and_then(|r| r.get(col..col.saturating_add(line.len())))
                .ok_or("paste outside table")?;
            for cell in dest {
                if cell.continuation || cell.span > 1 || cell.rows > 1 {
                    return Err("paste outside table");
                }
                removed += cell
                    .paragraphs
                    .iter()
                    .map(paragraph_text_bytes)
                    .sum::<usize>();
            }
        }
        let mut fragment = [Block::Table(rows)];
        if self.text_bytes.saturating_sub(removed) + blocks_text_bytes(&fragment) > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        self.prepare_fragment(&mut fragment)?;
        let [Block::Table(rows)] = fragment else {
            unreachable!()
        };
        self.change_table(block, move |target| {
            for (i, line) in rows.into_iter().enumerate() {
                for (j, cell) in line.into_iter().enumerate() {
                    target[row + i][col + j].paragraphs = cell.paragraphs;
                }
            }
        })
    }

    /// Join the outer paragraphs to the text on either side of the selection.
    pub fn paste_blocks(&mut self, range: DocRange, blocks: Vec<Block>) -> Result<DocPos> {
        self.paste_fragment(range, blocks, false)
    }

    pub(super) fn paste_fragment(
        &mut self,
        range: DocRange,
        mut blocks: Vec<Block>,
        file: bool,
    ) -> Result<DocPos> {
        let (a, b) = range.ordered();
        let start = self.after_mark(self.clear_of_objects(self.clamp_pos(a)?, a == b));
        let end = self.after_mark(self.clear_of_objects(self.clamp_pos(b)?, true));
        let (Block::Paragraph(head), Block::Paragraph(tail)) =
            (&self.doc.blocks[start.block], &self.doc.blocks[end.block])
        else {
            return Err("invalid selection");
        };
        self.unlocked(range)?;
        for block in &self.doc.blocks[start.block..=end.block] {
            let Block::Paragraph(p) = block else {
                return Err("paste as text here");
            };
            if p.format.graphics.is_some() || p.runs.iter().any(|r| r.format.control != 0) {
                return Err("paste as text here");
            }
        }
        let left = split_runs(head, start.offset, start != end).0;
        let right = split_runs_at(tail, end.offset).1;
        // A field without a result is no text beside what is pasted.
        let [leads, follows] = [&left, &right].map(|runs| !runs.iter().all(waits));
        let head_format = head.format.clone();
        let tail_format = tail.format.clone();
        self.prepare_fragment(&mut blocks)?;
        // A pasted file owns its paragraph styles and writing direction. Keep
        // both halves of an existing paragraph in the destination's style.
        if file && follows {
            blocks.push(Block::Paragraph(Box::new(Paragraph {
                format: tail_format.clone(),
                runs: vec![],
            })));
        }
        if file && leads {
            blocks.insert(0, Block::Paragraph(Box::default()));
        }
        if leads && !matches!(blocks.first(),Some(Block::Paragraph(p)) if p.format.list.is_empty())
        {
            blocks.insert(0, Block::Paragraph(Box::default()))
        }
        // One in front of a table needs a paragraph to stay in.
        let holds = !left.is_empty() && !matches!(blocks.first(), Some(Block::Paragraph(_)));
        if holds {
            blocks.insert(0, Block::Paragraph(Box::default()))
        }
        tracing::debug!(
            blocks = blocks.len(),
            leads,
            follows,
            holds,
            "pasting blocks"
        );
        let single = blocks.len() == 1;
        if let Some(Block::Paragraph(p)) = blocks.first_mut() {
            if leads
                || holds
                || (!file
                    && single
                    && p.format.list.is_empty()
                    && (follows || p.format.bidi.is_none()))
            {
                p.format = head_format;
            } else {
                p.format.source = head_format.source
            }
            // The number of a list item stays in front of all of its text.
            let marks = p.runs.iter().take_while(|r| r.format.generated_marker);
            let at = marks.count();
            p.runs.splice(at..at, left);
        }
        if !matches!(blocks.last(), Some(Block::Paragraph(_))) {
            blocks.push(Block::Paragraph(Box::new(Paragraph {
                format: tail_format,
                runs: vec![],
            })))
        }
        let last = blocks.len() - 1;
        let Block::Paragraph(p) = &mut blocks[last] else {
            unreachable!()
        };
        let pos = DocPos::new(start.block + last, paragraph_text_bytes(p));
        p.runs.extend(right);
        if self.block_count() - (end.block - start.block + 1) + blocks.len() > MAX_BLOCKS
            || self
                .text_bytes
                .saturating_sub(blocks_text_bytes(&self.doc.blocks[start.block..=end.block]))
                + blocks_text_bytes(&blocks)
                > MAX_DOC_BYTES
            || blocks.iter().any(
                |b| matches!(b,Block::Paragraph(p) if paragraph_text_bytes(p)>MAX_PARAGRAPH_BYTES),
            )
        {
            return Err("document text exceeds size limit");
        }
        let lists = lists_of(&blocks);
        self.splice_selection(start, end, blocks, pos, None, lists)
    }
}
