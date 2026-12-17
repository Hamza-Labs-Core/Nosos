// SPDX-License-Identifier: MPL-2.0
//! Reversible rich-text document editing session (`EditSession`), addressing, and undo/redo journal.
use crate::{Block, Cell, Color, Document, Format, Paragraph, Result, Run, Section};
use std::collections::VecDeque;
use std::sync::Arc;

/// Maximum undo/redo snapshots retained per session.
pub const MAX_UNDO_STEPS: usize = 128;
/// Maximum total top-level blocks allowed in an edited document.
pub const MAX_BLOCKS: usize = 100_000;
/// Maximum bytes accepted in a single `insert_text` call.
pub const MAX_INSERT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum rows in a newly inserted table.
pub const MAX_TABLE_ROWS: usize = 200;
/// Maximum columns in a newly inserted table.
pub const MAX_TABLE_COLS: usize = 32;

/// Logical position within top-level paragraph blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DocPos {
    /// Index into `Document::blocks`.
    pub block: usize,
    /// UTF-8 byte offset within the concatenated text of `blocks[block]`.
    pub offset: usize,
}

impl DocPos {
    pub const fn new(block: usize, offset: usize) -> Self {
        Self { block, offset }
    }
}

/// Directional selection range (`anchor == focus` denotes a collapsed caret).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocRange {
    pub anchor: DocPos,
    pub focus: DocPos,
}

impl DocRange {
    pub const fn collapsed(pos: DocPos) -> Self {
        Self {
            anchor: pos,
            focus: pos,
        }
    }

    pub const fn new(anchor: DocPos, focus: DocPos) -> Self {
        Self { anchor, focus }
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }

    pub fn ordered(&self) -> (DocPos, DocPos) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }
}

/// Partial inline character-formatting update applied across a selection range.
#[derive(Clone, Debug, Default)]
pub struct RunFormatPatch {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub rtl: Option<bool>,
    pub font: Option<Arc<str>>,
    pub cs_font: Option<Arc<str>>,
    pub size: Option<f32>,
    pub color: Option<Option<Color>>,
    pub highlight: Option<Option<Color>>,
    pub link: Option<Option<Arc<str>>>,
}

impl RunFormatPatch {
    pub fn apply_to(&self, f: &mut Format) {
        if let Some(b) = self.bold {
            f.bold = b;
            f.cs_bold = Some(b);
            f.bold_set = true;
        }
        if let Some(i) = self.italic {
            f.italic = i;
            f.cs_italic = Some(i);
        }
        if let Some(u) = self.underline {
            f.underline = u;
        }
        if let Some(s) = self.strike {
            f.strike = s;
        }
        if let Some(r) = self.rtl {
            f.rtl = r;
        }
        if let Some(ref font) = self.font {
            f.font = Arc::clone(font);
            f.western_font = Arc::clone(font);
        }
        if let Some(ref cs) = self.cs_font {
            f.cs_font = Arc::clone(cs);
        }
        if let Some(sz) = self.size {
            if sz.is_finite() {
                let clamped = sz.clamp(4.0, 144.0);
                f.size = Some(clamped);
                f.cs_size = Some(clamped);
            }
        }
        if let Some(col) = self.color {
            f.color = col;
        }
        if let Some(hl) = self.highlight {
            f.highlight = hl;
        }
        if let Some(ref link) = self.link {
            f.link = link.clone();
        }
    }
}

/// Partial paragraph-formatting update applied across one or more paragraph blocks.
#[derive(Clone, Debug, Default)]
pub struct ParaFormatPatch {
    pub rtl: Option<bool>,
    pub align: Option<Arc<str>>,
    pub heading: Option<u8>,
    pub list: Option<Arc<str>>,
    pub level: Option<usize>,
    pub keep: Option<bool>,
    pub page_break: Option<bool>,
    pub indent: Option<[f32; 3]>,
    pub spacing: Option<[Option<f32>; 3]>,
}

impl ParaFormatPatch {
    pub fn apply_to(&self, f: &mut Format) {
        if let Some(rtl) = self.rtl {
            f.bidi = Some(rtl);
            f.rtl = rtl;
        }
        if let Some(ref align) = self.align {
            f.align = Arc::clone(align);
        }
        if let Some(h) = self.heading {
            f.heading = h.min(6);
        }
        if let Some(ref list) = self.list {
            f.list = Arc::clone(list);
        }
        if let Some(lvl) = self.level {
            f.level = lvl.min(8);
        }
        if let Some(k) = self.keep {
            f.keep = k;
        }
        if let Some(pb) = self.page_break {
            f.page_break = pb;
        }
        if let Some(ind) = self.indent {
            if ind.iter().all(|v| v.is_finite()) {
                f.indent = [
                    ind[0].clamp(-2000.0, 2000.0),
                    ind[1].clamp(-2000.0, 2000.0),
                    ind[2].clamp(-2000.0, 2000.0),
                ];
            }
        }
        if let Some(sp) = self.spacing {
            for (i, val) in sp.iter().enumerate() {
                if let Some(v) = val {
                    if v.is_finite() {
                        f.spacing[i] = Some(if i == 2 && *v < 0.0 {
                            v.clamp(-10.0, -0.1)
                        } else {
                            v.clamp(0.0, 1000.0)
                        });
                    }
                } else {
                    f.spacing[i] = None;
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct UndoEntry {
    doc: Document,
    revision: u64,
}

/// Interactive rich-text editing session wrapping a [`Document`] with bounded undo/redo history.
#[derive(Debug)]
pub struct EditSession {
    doc: Document,
    revision: u64,
    saved_revision: u64,
    undo_stack: VecDeque<UndoEntry>,
    redo_stack: VecDeque<UndoEntry>,
    last_typing_block: Option<usize>,
}

impl EditSession {
    /// Create a fresh blank document (A4 default) with one empty paragraph.
    pub fn new_blank(rtl: bool) -> Self {
        let p_fmt = Format {
            bidi: Some(rtl),
            rtl,
            ..Format::default()
        };
        let p = Paragraph {
            format: p_fmt,
            runs: Vec::new(),
        };
        let doc = Document {
            section: Section {
                width: 595.28,
                height: 841.89,
                margins: [72.0; 4],
                rtl: Some(rtl),
                ..Section::default()
            },
            blocks: vec![Block::Paragraph(Box::new(p))],
            directed_runs: true,
            ..Document::default()
        };
        Self::from_document(doc)
    }

    /// Open an existing `.docx`/`.odt` byte buffer for editing.
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let doc = crate::parse(bytes)?;
        Ok(Self::from_document(doc))
    }

    /// Wrap an already-parsed [`Document`] in an editing session.
    pub fn from_document(mut doc: Document) -> Self {
        if doc.blocks.is_empty() && !doc.truncated {
            doc.blocks.push(Block::Paragraph(Box::default()));
        }
        Self {
            doc,
            revision: 0,
            saved_revision: 0,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
            last_typing_block: None,
        }
    }

    /// Fail closed if the underlying document was truncated during bounded import.
    pub fn ensure_editable(&self) -> Result<()> {
        if self.doc.truncated {
            return Err("cannot edit truncated document");
        }
        Ok(())
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
        self.last_typing_block = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn block_count(&self) -> usize {
        self.doc.blocks.len()
    }

    /// Undo the most recent editing operation.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop_back() else {
            return false;
        };
        let current = UndoEntry {
            doc: self.doc.clone(),
            revision: self.revision,
        };
        if self.redo_stack.len() >= MAX_UNDO_STEPS {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(current);
        self.doc = prev.doc;
        self.revision = prev.revision;
        self.last_typing_block = None;
        true
    }

    /// Redo the most recently undone editing operation.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop_back() else {
            return false;
        };
        let current = UndoEntry {
            doc: self.doc.clone(),
            revision: self.revision,
        };
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(current);
        self.doc = next.doc;
        self.revision = next.revision;
        self.last_typing_block = None;
        true
    }

    fn push_undo_checkpoint(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(UndoEntry {
            doc: self.doc.clone(),
            revision: self.revision,
        });
        self.redo_stack.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Return the flat UTF-8 text of paragraph `block`, or `None` if `block` is not a paragraph.
    pub fn paragraph_text(&self, block: usize) -> Option<String> {
        match self.doc.blocks.get(block)? {
            Block::Paragraph(p) => Some(p.runs.iter().map(|r| r.text.as_str()).collect()),
            _ => None,
        }
    }

    /// Return plain text of the entire document joined by newlines.
    pub fn full_text(&self) -> String {
        let mut out = String::new();
        for (i, block) in self.doc.blocks.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            match block {
                Block::Paragraph(p) => {
                    for r in &p.runs {
                        out.push_str(&r.text);
                    }
                }
                Block::Table(rows) => {
                    for (ri, row) in rows.iter().enumerate() {
                        if ri > 0 {
                            out.push('\n');
                        }
                        for (ci, cell) in row.iter().enumerate() {
                            if ci > 0 {
                                out.push('\t');
                            }
                            for (pi, p) in cell.paragraphs.iter().enumerate() {
                                if pi > 0 {
                                    out.push(' ');
                                }
                                for r in &p.runs {
                                    out.push_str(&r.text);
                                }
                            }
                        }
                    }
                }
                Block::Break => out.push('\u{000C}'),
            }
        }
        out
    }

    /// Insert `text` at `pos` using `format` (or inheriting the surrounding run/paragraph format).
    /// When `coalesce_typing` is `true` and the previous edit was also typing in the same block,
    /// the insertion coalesces onto the current undo step.
    pub fn insert_text(
        &mut self,
        pos: DocPos,
        text: &str,
        format: Option<&Format>,
        coalesce_typing: bool,
    ) -> Result<DocPos> {
        self.ensure_editable()?;
        if text.len() > MAX_INSERT_BYTES {
            return Err("inserted text exceeds size limit");
        }
        if text.is_empty() {
            return self.clamp_pos(pos);
        }
        let clamped = self.clamp_pos(pos)?;
        let should_checkpoint =
            !(coalesce_typing && self.last_typing_block == Some(clamped.block) && !self.undo_stack.is_empty());
        if should_checkpoint {
            self.push_undo_checkpoint();
        } else {
            self.redo_stack.clear();
            self.revision = self.revision.wrapping_add(1);
        }

        let Block::Paragraph(ref mut para) = self.doc.blocks[clamped.block] else {
            return Err("position is not inside a paragraph");
        };
        let end_offset = insert_into_paragraph(para, clamped.offset, text, format);
        self.last_typing_block = if coalesce_typing {
            Some(clamped.block)
        } else {
            None
        };
        Ok(DocPos::new(clamped.block, end_offset))
    }

    /// Delete all text and intermediate blocks spanned by `range`, returning the collapsed caret.
    pub fn delete_range(&mut self, range: DocRange) -> Result<DocPos> {
        self.ensure_editable()?;
        let (raw_start, raw_end) = range.ordered();
        let start = self.clamp_pos(raw_start)?;
        let end = self.clamp_pos(raw_end)?;
        if start == end {
            return Ok(start);
        }
        self.push_undo_checkpoint();
        self.last_typing_block = None;

        if start.block == end.block {
            let Block::Paragraph(ref mut para) = self.doc.blocks[start.block] else {
                return Err("position is not inside a paragraph");
            };
            delete_in_paragraph(para, start.offset, end.offset);
            return Ok(start);
        }

        // Cross-paragraph deletion: keep prefix of `start.block` + suffix of `end.block`, remove middle.
        let tail_runs = match &mut self.doc.blocks[end.block] {
            Block::Paragraph(p) => {
                let (_, right) = split_runs_at(p, end.offset);
                right
            }
            _ => return Err("end position is not inside a paragraph"),
        };
        {
            let Block::Paragraph(ref mut p_start) = self.doc.blocks[start.block] else {
                return Err("start position is not inside a paragraph");
            };
            let (mut left, _) = split_runs_at(p_start, start.offset);
            left.extend(tail_runs);
            p_start.runs = coalesce_runs(left);
        }
        self.doc.blocks.drain((start.block + 1)..=end.block);
        Ok(start)
    }

    /// Split the paragraph at `pos` into two paragraphs (Enter key), returning the start of the new paragraph.
    pub fn split_paragraph(&mut self, pos: DocPos) -> Result<DocPos> {
        self.ensure_editable()?;
        if self.doc.blocks.len() >= MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        let clamped = self.clamp_pos(pos)?;
        self.push_undo_checkpoint();
        self.last_typing_block = None;

        let new_para = {
            let Block::Paragraph(ref mut para) = self.doc.blocks[clamped.block] else {
                return Err("position is not inside a paragraph");
            };
            let (left, right) = split_runs_at(para, clamped.offset);
            let at_end = right.is_empty();
            para.runs = coalesce_runs(left);
            let mut next_fmt = para.format.clone();
            next_fmt.page_break = false;
            if at_end && next_fmt.heading > 0 {
                // Pressing Enter at the end of a heading starts a body paragraph.
                next_fmt.heading = 0;
            }
            Paragraph {
                format: next_fmt,
                runs: coalesce_runs(right),
            }
        };
        let next_block = clamped.block + 1;
        self.doc
            .blocks
            .insert(next_block, Block::Paragraph(Box::new(new_para)));
        Ok(DocPos::new(next_block, 0))
    }

    /// Merge paragraph `block` onto the end of paragraph `block - 1` (Backspace at paragraph start).
    pub fn merge_with_previous(&mut self, block: usize) -> Result<DocPos> {
        self.ensure_editable()?;
        if block == 0 || block >= self.doc.blocks.len() {
            return Err("no previous block to merge with");
        }
        match (&self.doc.blocks[block - 1], &self.doc.blocks[block]) {
            (Block::Paragraph(_), Block::Paragraph(_)) => {}
            (Block::Break, Block::Paragraph(_)) => {
                // Backspace right after a page break deletes the page break.
                self.push_undo_checkpoint();
                self.last_typing_block = None;
                self.doc.blocks.remove(block - 1);
                return Ok(DocPos::new(block - 1, 0));
            }
            _ => return Err("adjacent block is not mergeable"),
        }
        self.push_undo_checkpoint();
        self.last_typing_block = None;

        let Block::Paragraph(removed) = self.doc.blocks.remove(block) else {
            return Err("target block is not a paragraph");
        };
        let Block::Paragraph(ref mut prev) = self.doc.blocks[block - 1] else {
            return Err("previous block is not a paragraph");
        };
        let join_offset: usize = prev.runs.iter().map(|r| r.text.len()).sum();
        prev.runs.extend(removed.runs);
        prev.runs = coalesce_runs(std::mem::take(&mut prev.runs));
        Ok(DocPos::new(block - 1, join_offset))
    }

    /// Apply an inline formatting patch across `range` (splitting runs cleanly at selection bounds).
    pub fn apply_run_format(&mut self, range: DocRange, patch: &RunFormatPatch) -> Result<()> {
        self.ensure_editable()?;
        let (raw_start, raw_end) = range.ordered();
        let start = self.clamp_pos(raw_start)?;
        let end = self.clamp_pos(raw_end)?;
        if start == end {
            return Ok(());
        }
        self.push_undo_checkpoint();
        self.last_typing_block = None;

        for (b_idx, block) in self
            .doc
            .blocks
            .iter_mut()
            .enumerate()
            .take(end.block + 1)
            .skip(start.block)
        {
            let Block::Paragraph(ref mut para) = block else {
                continue;
            };
            let para_len: usize = para.runs.iter().map(|r| r.text.len()).sum();
            let seg_start = if b_idx == start.block { start.offset } else { 0 };
            let seg_end = if b_idx == end.block {
                end.offset
            } else {
                para_len
            };
            if seg_start >= seg_end {
                continue;
            }
            let (left, mid_and_right) = split_runs_at(para, seg_start);
            let mut tmp = Paragraph {
                format: para.format.clone(),
                runs: mid_and_right,
            };
            let (mut mid, right) = split_runs_at(&tmp, seg_end - seg_start);
            for r in &mut mid {
                patch.apply_to(&mut r.format);
            }
            let mut rebuilt = left;
            rebuilt.extend(mid);
            rebuilt.extend(right);
            tmp.runs.clear();
            para.runs = coalesce_runs(rebuilt);
        }
        Ok(())
    }

    /// Apply a paragraph-level formatting patch to all paragraphs in `start_block..=end_block`.
    pub fn apply_paragraph_format(
        &mut self,
        start_block: usize,
        end_block: usize,
        patch: &ParaFormatPatch,
    ) -> Result<()> {
        self.ensure_editable()?;
        let (lo, hi) = if start_block <= end_block {
            (start_block, end_block)
        } else {
            (end_block, start_block)
        };
        if hi >= self.doc.blocks.len() {
            return Err("block index out of bounds");
        }
        self.push_undo_checkpoint();
        self.last_typing_block = None;

        for block in &mut self.doc.blocks[lo..=hi] {
            if let Block::Paragraph(ref mut para) = block {
                patch.apply_to(&mut para.format);
                if let Some(rtl) = patch.rtl {
                    for run in &mut para.runs {
                        run.format.bidi = Some(rtl);
                    }
                }
            }
        }
        Ok(())
    }

    /// Insert an explicit page break followed by an empty paragraph after `after_block`.
    pub fn insert_page_break(&mut self, after_block: usize) -> Result<usize> {
        self.ensure_editable()?;
        if after_block >= self.doc.blocks.len() {
            return Err("block index out of bounds");
        }
        if self.doc.blocks.len().saturating_add(2) > MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        self.push_undo_checkpoint();
        self.last_typing_block = None;

        let rtl = self.doc.section.rtl.unwrap_or(false);
        let p_fmt = Format {
            bidi: Some(rtl),
            rtl,
            ..Format::default()
        };
        let insert_at = after_block + 1;
        self.doc.blocks.insert(insert_at, Block::Break);
        self.doc.blocks.insert(
            insert_at + 1,
            Block::Paragraph(Box::new(Paragraph {
                format: p_fmt,
                runs: Vec::new(),
            })),
        );
        Ok(insert_at + 1)
    }

    /// Insert a new table with `rows` × `cols` empty cells after `after_block`, returning its block index.
    pub fn insert_table(&mut self, after_block: usize, rows: usize, cols: usize) -> Result<usize> {
        self.ensure_editable()?;
        if rows == 0 || cols == 0 || rows > MAX_TABLE_ROWS || cols > MAX_TABLE_COLS {
            return Err("invalid table dimensions");
        }
        if after_block >= self.doc.blocks.len() {
            return Err("block index out of bounds");
        }
        if self.doc.blocks.len().saturating_add(1) > MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        self.push_undo_checkpoint();
        self.last_typing_block = None;

        let rtl = self.doc.section.rtl.unwrap_or(false);
        let mut table_rows = Vec::with_capacity(rows);
        for _ in 0..rows {
            let mut row = Vec::with_capacity(cols);
            for c in 0..cols {
                let pf = Format {
                    bidi: Some(rtl),
                    rtl,
                    ..Format::default()
                };
                row.push(Cell {
                    column: c,
                    mirrored: rtl,
                    span: 1,
                    rows: 1,
                    border: Some([180, 180, 180]),
                    paragraphs: vec![Paragraph {
                        format: pf,
                        runs: Vec::new(),
                    }],
                    ..Cell::default()
                });
            }
            table_rows.push(row);
        }
        let idx = after_block + 1;
        self.doc.blocks.insert(idx, Block::Table(table_rows));
        Ok(idx)
    }

    /// Replace the text of cell `(row, col)` inside table block `block`.
    pub fn set_cell_text(&mut self, block: usize, row: usize, col: usize, text: &str) -> Result<()> {
        self.ensure_editable()?;
        if text.len() > MAX_INSERT_BYTES {
            return Err("cell text exceeds size limit");
        }
        let valid = matches!(
            self.doc.blocks.get(block),
            Some(Block::Table(rows)) if rows.get(row).and_then(|r| r.get(col)).is_some()
        );
        if !valid {
            return Err("table cell out of bounds");
        }
        self.push_undo_checkpoint();
        self.last_typing_block = None;

        if let Some(Block::Table(rows)) = self.doc.blocks.get_mut(block) {
            let cell = &mut rows[row][col];
            let fmt = cell
                .paragraphs
                .first()
                .map(|p| p.format.clone())
                .unwrap_or_default();
            let runs = if text.is_empty() {
                Vec::new()
            } else {
                vec![Run {
                    text: text.to_string(),
                    format: fmt.clone(),
                    picture: None,
                }]
            };
            cell.paragraphs = vec![Paragraph { format: fmt, runs }];
        }
        Ok(())
    }

    fn clamp_pos(&self, pos: DocPos) -> Result<DocPos> {
        let Some(block) = self.doc.blocks.get(pos.block) else {
            return Err("block index out of bounds");
        };
        let Block::Paragraph(para) = block else {
            return Err("position is not inside a paragraph");
        };
        let flat: String = para.runs.iter().map(|r| r.text.as_str()).collect();
        let mut off = pos.offset.min(flat.len());
        while off > 0 && !flat.is_char_boundary(off) {
            off -= 1;
        }
        Ok(DocPos::new(pos.block, off))
    }
}

fn insert_into_paragraph(
    para: &mut Paragraph,
    offset: usize,
    text: &str,
    explicit_fmt: Option<&Format>,
) -> usize {
    let (mut left, right) = split_runs_at(para, offset);
    let fmt = explicit_fmt
        .cloned()
        .or_else(|| left.last().map(|r| r.format.clone()))
        .or_else(|| right.first().map(|r| r.format.clone()))
        .unwrap_or_else(|| para.format.clone());
    left.push(Run {
        text: text.to_string(),
        format: fmt,
        picture: None,
    });
    left.extend(right);
    para.runs = coalesce_runs(left);
    offset + text.len()
}

fn delete_in_paragraph(para: &mut Paragraph, start: usize, end: usize) {
    let (mut left, _) = split_runs_at(para, start);
    let (_, right) = split_runs_at(para, end);
    left.extend(right);
    para.runs = coalesce_runs(left);
}

fn split_runs_at(para: &Paragraph, offset: usize) -> (Vec<Run>, Vec<Run>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut cursor = 0usize;
    for run in &para.runs {
        let len = run.text.len();
        let end = cursor + len;
        if end <= offset {
            left.push(run.clone());
        } else if cursor >= offset {
            right.push(run.clone());
        } else {
            let mut split_at = offset - cursor;
            while split_at > 0 && !run.text.is_char_boundary(split_at) {
                split_at -= 1;
            }
            if split_at > 0 {
                left.push(Run {
                    text: run.text[..split_at].to_string(),
                    format: run.format.clone(),
                    picture: run.picture.clone(),
                });
            }
            if split_at < len {
                right.push(Run {
                    text: run.text[split_at..].to_string(),
                    format: run.format.clone(),
                    picture: None,
                });
            }
        }
        cursor = end;
    }
    (left, right)
}

fn formats_match(a: &Format, b: &Format) -> bool {
    a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strike == b.strike
        && a.rtl == b.rtl
        && a.bidi == b.bidi
        && a.font == b.font
        && a.western_font == b.western_font
        && a.cs_font == b.cs_font
        && a.size == b.size
        && a.cs_size == b.cs_size
        && a.color == b.color
        && a.highlight == b.highlight
        && a.link == b.link
        && a.change == b.change
        && a.hidden == b.hidden
        && a.language == b.language
}

fn coalesce_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        if run.text.is_empty() && run.picture.is_none() {
            continue;
        }
        if let Some(prev) = out.last_mut() {
            if prev.picture.is_none() && run.picture.is_none() && formats_match(&prev.format, &run.format)
            {
                prev.text.push_str(&run.text);
                continue;
            }
        }
        out.push(run);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_session_typing_arabic_bidi_split_merge_and_undo_redo() {
        let mut s = EditSession::new_blank(true);
        assert!(!s.is_dirty());
        assert_eq!(s.document().section.rtl, Some(true));

        // Coalesced Arabic typing in paragraph 0.
        let p1 = s.insert_text(DocPos::new(0, 0), "مرحبا", None, true).unwrap();
        let p2 = s.insert_text(p1, " بالعالم", None, true).unwrap();
        assert_eq!(s.paragraph_text(0).as_deref(), Some("مرحبا بالعالم"));
        assert!(s.is_dirty());

        // Split mid-sentence into paragraph 1.
        let split_at = "مرحبا".len();
        let next_pos = s.split_paragraph(DocPos::new(0, split_at)).unwrap();
        assert_eq!(next_pos, DocPos::new(1, 0));
        assert_eq!(s.paragraph_text(0).as_deref(), Some("مرحبا"));
        assert_eq!(s.paragraph_text(1).as_deref(), Some(" بالعالم"));

        // Apply bold formatting to a slice of paragraph 1 (non-ASCII UTF-8 boundaries!).
        let bold_patch = RunFormatPatch {
            bold: Some(true),
            color: Some(Some([200, 20, 20])),
            ..Default::default()
        };
        s.apply_run_format(
            DocRange::new(DocPos::new(1, 1), DocPos::new(1, " بالعالم".len())),
            &bold_patch,
        )
        .unwrap();
        if let Block::Paragraph(p) = &s.document().blocks[1] {
            assert_eq!(p.runs.len(), 2);
            assert!(!p.runs[0].format.bold);
            assert!(p.runs[1].format.bold);
            assert_eq!(p.runs[1].format.color, Some([200, 20, 20]));
        } else {
            panic!("expected paragraph");
        }

        // Cross-paragraph deletion merges paragraph 0 & 1 cleanly.
        let collapsed = s
            .delete_range(DocRange::new(DocPos::new(0, 2), DocPos::new(1, 1)))
            .unwrap();
        assert_eq!(collapsed, DocPos::new(0, 2));
        assert_eq!(s.block_count(), 1);
        assert!(s.paragraph_text(0).unwrap().ends_with("بالعالم"));

        // Undo/redo restores exact state, and coalesced typing undoes in a single step.
        assert!(s.undo());
        assert_eq!(s.block_count(), 2);
        assert!(s.undo()); // undo bold
        assert!(s.undo()); // undo split
        assert_eq!(s.paragraph_text(0).as_deref(), Some("مرحبا بالعالم"));
        assert!(s.undo()); // undo coalesced typing in ONE step
        assert_eq!(s.paragraph_text(0).as_deref(), Some(""));
        assert!(!s.is_dirty());
        assert!(s.redo());
        assert_eq!(s.paragraph_text(0).as_deref(), Some("مرحبا بالعالم"));
        let _ = p2;
    }

    #[test]
    fn truncated_document_rejects_all_mutations() {
        let doc = Document {
            truncated: true,
            blocks: vec![Block::Paragraph(Box::default())],
            ..Document::default()
        };
        let mut s = EditSession::from_document(doc);
        assert!(s.insert_text(DocPos::new(0, 0), "x", None, false).is_err());
        assert!(s.split_paragraph(DocPos::new(0, 0)).is_err());
        assert!(s.insert_page_break(0).is_err());
        assert!(s.insert_table(0, 2, 2).is_err());
        assert!(!s.is_dirty());
        assert_eq!(s.revision(), 0);
    }

    #[test]
    fn heading_enter_resets_heading_and_table_and_page_break_work() {
        let mut s = EditSession::new_blank(false);
        s.apply_paragraph_format(
            0,
            0,
            &ParaFormatPatch {
                heading: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        let end = s.insert_text(DocPos::new(0, 0), "Title", None, false).unwrap();
        let body = s.split_paragraph(end).unwrap();
        assert_eq!(body, DocPos::new(1, 0));
        if let Block::Paragraph(p) = &s.document().blocks[1] {
            assert_eq!(p.format.heading, 0, "Enter at end of Heading 1 starts normal paragraph");
        }
        let tbl = s.insert_table(1, 2, 2).unwrap();
        s.set_cell_text(tbl, 0, 1, "Cell B1").unwrap();
        let after_br = s.insert_page_break(tbl).unwrap();
        assert_eq!(after_br, tbl + 2);
        assert!(s.full_text().contains("Cell B1"));
        // Backspace right after page break removes the break.
        let merged = s.merge_with_previous(after_br).unwrap();
        assert_eq!(merged, DocPos::new(tbl + 1, 0));
    }
}
