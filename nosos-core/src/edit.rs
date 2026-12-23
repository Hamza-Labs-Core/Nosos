// SPDX-License-Identifier: MPL-2.0
//! Reversible rich-text document editing session (`EditSession`), addressing, and undo/redo journal.
use crate::{Block, Cell, Color, Document, Format, Paragraph, Result, Run, Section};
use std::collections::VecDeque;
use std::sync::Arc;

/// Floating pictures used to keep a document out of the editor. They no longer
/// do, and nothing returns this. It stays for hosts that still name it.
pub const FLOATING_PICTURE_ERROR: &str =
    "Documents with floating pictures can only be opened in the viewer.";

/// Maximum undo/redo snapshots retained per session.
pub const MAX_UNDO_STEPS: usize = 128;
/// Maximum cumulative memory retained across undo + redo history (16 MiB).
pub const MAX_HISTORY_BYTES: usize = 16 * 1024 * 1024;
/// Maximum total top-level blocks allowed in an edited document.
pub const MAX_BLOCKS: usize = 100_000;
/// Maximum UTF-8 bytes permitted in a single paragraph (matches `layout.rs` 128 KiB cap).
pub const MAX_PARAGRAPH_BYTES: usize = 128 * 1024;
/// Maximum aggregate text bytes allowed across an edited document (4 MiB, safely under the 8 MiB
/// XML part cap in `package.rs`).
pub const MAX_DOC_BYTES: usize = 4 * 1024 * 1024;
/// Maximum bytes accepted in a single `insert_text` call.
pub const MAX_INSERT_BYTES: usize = MAX_PARAGRAPH_BYTES;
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
    pub fn is_empty(&self) -> bool {
        self.bold.is_none()
            && self.italic.is_none()
            && self.underline.is_none()
            && self.strike.is_none()
            && self.rtl.is_none()
            && self.font.is_none()
            && self.cs_font.is_none()
            && self.size.is_none()
            && self.color.is_none()
            && self.highlight.is_none()
            && self.link.is_none()
    }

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
    pub fn is_empty(&self) -> bool {
        self.rtl.is_none()
            && self.align.is_none()
            && self.heading.is_none()
            && self.list.is_none()
            && self.level.is_none()
            && self.keep.is_none()
            && self.page_break.is_none()
            && self.indent.is_none()
            && self.spacing.is_none()
    }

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
    doc: Arc<Document>,
    revision: u64,
    approx_bytes: usize,
}

/// A link change covers part of a form field that sits inside a link.
pub const PART_OF_LINKED_FIELD: &str = "the link can change only on all of a form field inside it";

/// The name tracked changes made here are recorded under, as Word records
/// its user's name. The host sets it once, before any edit is saved.
static AUTHOR: std::sync::RwLock<Option<Arc<str>>> = std::sync::RwLock::new(None);

/// The name of changes whose author gave none, as Word writes it.
pub const NO_AUTHOR: &str = "Author";

/// Record tracked changes made from now on under `name`, the one the user
/// chose. A blank name records them under [`NO_AUTHOR`].
pub fn set_author(name: &str) {
    let name = name.trim();
    let name = (!name.is_empty()).then(|| Arc::from(name));
    *AUTHOR
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = name;
}

/// The name tracked changes made here are recorded under.
pub fn author() -> Arc<str> {
    AUTHOR
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| Arc::from(NO_AUTHOR))
}

/// Interactive rich-text editing session wrapping a [`Document`] with bounded undo/redo history.
/// Clones share immutable document snapshots, including the current revision. This
/// allows a caller to validate an edit before committing it even with no undo budget.
#[derive(Clone, Debug)]
pub struct EditSession {
    doc: Arc<Document>,
    revision: u64,
    next_revision: u64,
    saved_revision: u64,
    undo_stack: VecDeque<UndoEntry>,
    redo_stack: VecDeque<UndoEntry>,
    history_bytes: usize,
    last_typing_pos: Option<DocPos>,
    last_typing_explicit_fmt: Option<Format>,
}

/// Eight points after each paragraph and 1.15 times the natural line height.
pub(crate) const NEW_DOCUMENT_SPACING: [Option<f32>; 3] = [None, Some(8.), Some(-1.15)];

impl EditSession {
    /// Create a fresh blank document (A4 default) with one empty paragraph.
    pub fn new_blank(rtl: bool) -> Self {
        let p_fmt = Format {
            spacing: NEW_DOCUMENT_SPACING,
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
            doc: Arc::new(doc),
            revision: 0,
            next_revision: 1,
            saved_revision: 0,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
            history_bytes: 0,
            last_typing_pos: None,
            last_typing_explicit_fmt: None,
        }
    }

    /// Fail closed if the underlying document was truncated during bounded import.
    pub fn ensure_editable(&self) -> Result<()> {
        if self.doc.incomplete() {
            return Err("cannot edit truncated document");
        }
        Ok(())
    }

    fn doc_mut(&mut self) -> &mut Document {
        Arc::make_mut(&mut self.doc)
    }

    /// Revisions still reachable by undo or redo, for associated editor state.
    pub fn checkpoint_revisions(&self) -> impl Iterator<Item = u64> + '_ {
        self.undo_stack
            .iter()
            .chain(&self.redo_stack)
            .map(|entry| entry.revision)
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Break consecutive typing coalescing (e.g. after cursor navigation or selection change).
    pub fn break_typing_coalesce(&mut self) {
        self.last_typing_pos = None;
        self.last_typing_explicit_fmt = None;
    }

    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
        self.last_typing_pos = None;
    }

    /// The document is not in any file as it is, such as one restored after a crash.
    pub fn mark_unsaved(&mut self) {
        self.saved_revision = u64::MAX;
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
        self.history_bytes = self.history_bytes.saturating_sub(prev.approx_bytes);
        let cur_bytes = approx_document_bytes(&self.doc);
        let current = UndoEntry {
            doc: self.doc.clone(),
            revision: self.revision,
            approx_bytes: cur_bytes,
        };
        self.history_bytes = self.history_bytes.saturating_add(cur_bytes);
        self.redo_stack.push_back(current);
        self.doc = prev.doc;
        self.revision = prev.revision;
        self.last_typing_pos = None;
        self.trim_history();
        true
    }

    /// Redo the most recently undone editing operation.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop_back() else {
            return false;
        };
        self.history_bytes = self.history_bytes.saturating_sub(next.approx_bytes);
        let cur_bytes = approx_document_bytes(&self.doc);
        let current = UndoEntry {
            doc: self.doc.clone(),
            revision: self.revision,
            approx_bytes: cur_bytes,
        };
        self.history_bytes = self.history_bytes.saturating_add(cur_bytes);
        self.undo_stack.push_back(current);
        self.doc = next.doc;
        self.revision = next.revision;
        self.last_typing_pos = None;
        self.trim_history();
        true
    }

    fn alloc_revision(&mut self) -> u64 {
        let rev = self.next_revision;
        self.next_revision = self.next_revision.saturating_add(1);
        rev
    }

    fn clear_redo(&mut self) {
        for evicted in self.redo_stack.drain(..) {
            self.history_bytes = self.history_bytes.saturating_sub(evicted.approx_bytes);
        }
    }

    fn trim_history(&mut self) {
        while self.undo_stack.len() > MAX_UNDO_STEPS {
            if let Some(evicted) = self.undo_stack.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.approx_bytes);
            }
        }
        while self.redo_stack.len() > MAX_UNDO_STEPS {
            if let Some(evicted) = self.redo_stack.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.approx_bytes);
            }
        }
        while self.history_bytes > MAX_HISTORY_BYTES {
            if let Some(evicted) = self.redo_stack.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.approx_bytes);
            } else if let Some(evicted) = self.undo_stack.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.approx_bytes);
            } else {
                break;
            }
        }
    }

    fn push_undo_checkpoint(&mut self) {
        self.clear_redo();
        let bytes = approx_document_bytes(&self.doc);
        if bytes <= MAX_HISTORY_BYTES {
            self.history_bytes = self.history_bytes.saturating_add(bytes);
            self.undo_stack.push_back(UndoEntry {
                doc: self.doc.clone(),
                revision: self.revision,
                approx_bytes: bytes,
            });
            self.trim_history();
        } else {
            // Do not retain stale pre-gap snapshots that would make undo jump across skipped edits.
            self.undo_stack.clear();
            self.history_bytes = 0;
        }
        self.revision = self.alloc_revision();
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
        let clamped = self.clear_of_objects(self.clamp_pos(pos)?, true);
        let current_para_bytes = match self.doc.blocks.get(clamped.block) {
            Some(Block::Paragraph(p)) => paragraph_text_bytes(p),
            _ => return Err("position is not inside a paragraph"),
        };
        if current_para_bytes.saturating_add(text.len()) > MAX_PARAGRAPH_BYTES {
            return Err("paragraph text exceeds 128 KiB layout limit");
        }
        if document_text_bytes(&self.doc).saturating_add(text.len()) > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        let coalescible_grapheme =
            nosos_text::is_single_grapheme(text) && !text.contains(['\n', '\r']);
        let same_explicit_fmt = match (&self.last_typing_explicit_fmt, format) {
            (None, None) => true,
            (Some(a), Some(b)) => formats_match(a, b),
            _ => false,
        };
        let should_checkpoint = !(coalesce_typing
            && coalescible_grapheme
            && same_explicit_fmt
            && self.last_typing_pos == Some(clamped)
            && !self.undo_stack.is_empty());
        if should_checkpoint {
            self.push_undo_checkpoint();
        } else {
            self.clear_redo();
            self.revision = self.alloc_revision();
        }

        let Block::Paragraph(ref mut para) = self.doc_mut().blocks[clamped.block] else {
            return Err("position is not inside a paragraph");
        };
        let end_offset = insert_into_paragraph(para, clamped.offset, text, format);
        let next_pos = DocPos::new(clamped.block, end_offset);
        if coalesce_typing && coalescible_grapheme {
            self.last_typing_pos = Some(next_pos);
            self.last_typing_explicit_fmt = format.cloned();
        } else {
            self.last_typing_pos = None;
            self.last_typing_explicit_fmt = None;
        }
        Ok(next_pos)
    }

    /// Replace a selection, including paragraph breaks, as one undo step.
    /// Validate on a private copy so a rejected paste cannot delete the selection.
    pub fn replace_selection(
        &mut self,
        range: DocRange,
        text: &str,
        format: Option<&Format>,
    ) -> Result<DocPos> {
        self.ensure_editable()?;
        if text.len() > MAX_INSERT_BYTES {
            return Err("inserted text exceeds size limit");
        }
        let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut staged = Self::from_document((*self.doc).clone());
        let (raw_start, raw_end) = range.ordered();
        let mut start = staged.clamp_pos(raw_start)?;
        let end = staged.clear_of_objects(staged.clamp_pos(raw_end)?, true);
        // An object is replaced whole. A caret inside one moves past it.
        start = staged.clear_of_objects(start, raw_start == raw_end);
        // Inside a form field, lines become line breaks, or spaces where the
        // field holds one line: a paragraph break cannot be written there.
        let mut in_field = false;
        if text.contains('\n') {
            if let (Some(Block::Paragraph(head)), Some(Block::Paragraph(tail))) = (
                staged.doc.blocks.get(start.block),
                staged.doc.blocks.get(end.block),
            ) {
                let (mut left, mid_right) = split_runs_at(head, start.offset);
                let right = split_runs_at(tail, end.offset).1;
                // The first line takes a format as the rest of this does,
                // and with it the field it is typed in.
                if !text.starts_with('\n') {
                    let typed = format
                        .cloned()
                        .map(|f| authored(f, &head.format))
                        .unwrap_or_else(|| {
                            inherited(
                                [
                                    (start != end).then(|| mid_right.first()).flatten(),
                                    left.last(),
                                    mid_right.first(),
                                    (start.block == end.block).then(|| right.first()).flatten(),
                                ],
                                &head.format,
                            )
                        });
                    left.push(Run {
                        text: "x".into(),
                        format: typed,
                        picture: None,
                    })
                }
                if let Some(lines) = control_across(&left, &right) {
                    in_field = true;
                    if !lines {
                        text = text.replace('\n', " ")
                    }
                }
            }
        }
        // A line break in the text of a run is a line break, not a paragraph.
        let breaks = if in_field {
            0
        } else {
            text.matches('\n').count()
        };
        let deletions = staged.kept_deletions(start, end);
        let removed_blocks = end.block - start.block;
        let has_removal = start != end;
        let removed_bytes = if start.block == end.block {
            end.offset.saturating_sub(start.offset)
        } else {
            let start_para_bytes = match staged.doc.blocks.get(start.block) {
                Some(Block::Paragraph(p)) => paragraph_text_bytes(p),
                _ => return Err("position is not inside a paragraph"),
            };
            let mut total = start_para_bytes.saturating_sub(start.offset);
            for b in &staged.doc.blocks[start.block + 1..end.block] {
                total = total.saturating_add(match b {
                    Block::Paragraph(p) => paragraph_text_bytes(p),
                    Block::Table(rows) => rows
                        .iter()
                        .flat_map(|r| r.iter())
                        .flat_map(|c| c.paragraphs.iter())
                        .map(paragraph_text_bytes)
                        .fold(0usize, usize::saturating_add),
                    Block::Break => 0,
                });
            }
            total.saturating_add(end.offset)
        };
        let tail_para_bytes = match staged.doc.blocks.get(end.block) {
            Some(Block::Paragraph(p)) => paragraph_text_bytes(p),
            _ => return Err("end position is not inside a paragraph"),
        };
        let tail_bytes = tail_para_bytes.saturating_sub(end.offset);

        let net_blocks = staged
            .block_count()
            .saturating_sub(removed_blocks)
            .saturating_add(breaks);
        if net_blocks > MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        if document_text_bytes(&staged.doc)
            .saturating_sub(removed_bytes)
            .saturating_add(text.len() - breaks)
            > MAX_DOC_BYTES
        {
            return Err("document text exceeds size limit");
        }

        let pos = if !has_removal && text.is_empty() {
            start
        } else if breaks == 0 {
            if start
                .offset
                .saturating_add(text.len())
                .saturating_add(tail_bytes)
                > MAX_PARAGRAPH_BYTES
            {
                return Err("paragraph text exceeds 128 KiB layout limit");
            }
            let (mut head_fmt, mut left, mid_right) = {
                let Block::Paragraph(ref para) = staged.doc.blocks[start.block] else {
                    return Err("position is not inside a paragraph");
                };
                let (left, mid_right) = split_runs_at(para, start.offset);
                (para.format.clone(), left, mid_right)
            };
            let (right, tail_graphics) = {
                let Block::Paragraph(ref para) = staged.doc.blocks[end.block] else {
                    return Err("end position is not inside a paragraph");
                };
                (
                    split_runs_at(para, end.offset).1,
                    para.format.graphics.clone(),
                )
            };
            let del_len: usize = deletions.iter().map(|r| r.text.len()).sum();
            let shift_after = text.len() + del_len;
            if start.block == end.block {
                if let Some(existing) = head_fmt.graphics.as_deref() {
                    let removed = end.offset.saturating_sub(start.offset);
                    let kept: Vec<crate::Graphic> = existing
                        .iter()
                        .filter(|g| {
                            g.preserve_on_text_edit
                                || !(g.text_offset > start.offset && g.text_offset < end.offset)
                        })
                        .cloned()
                        .map(|mut g| {
                            if g.text_offset > end.offset
                                || (g.text_offset == end.offset
                                    && (end.offset > start.offset
                                        || (!text.is_empty() && start.offset > 0)))
                            {
                                g.text_offset = g.text_offset.saturating_sub(removed) + shift_after;
                            } else if g.text_offset > start.offset {
                                g.text_offset = start.offset + shift_after;
                            }
                            g
                        })
                        .collect();
                    head_fmt.graphics = (!kept.is_empty()).then(|| Arc::from(kept));
                }
            } else {
                let middle_graphics: Vec<crate::Graphic> = staged.doc.blocks
                    [start.block + 1..end.block]
                    .iter()
                    .filter_map(|b| match b {
                        Block::Paragraph(p) => p.format.graphics.as_deref(),
                        _ => None,
                    })
                    .flatten()
                    .filter(|g| g.preserve_on_text_edit)
                    .cloned()
                    .collect();
                let mut merged_graphics: Vec<crate::Graphic> = head_fmt
                    .graphics
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .filter(|g| g.preserve_on_text_edit || g.text_offset <= start.offset)
                    .cloned()
                    .map(|mut g| {
                        if g.text_offset > start.offset {
                            g.text_offset = start.offset + shift_after;
                        }
                        g
                    })
                    .collect();
                for mut g in middle_graphics {
                    g.text_offset = start.offset + shift_after;
                    merged_graphics.push(g);
                }
                if let Some(extra) = tail_graphics.as_deref() {
                    for g in extra {
                        if g.preserve_on_text_edit || g.text_offset >= end.offset {
                            let mut g = g.clone();
                            g.text_offset = start.offset
                                + shift_after
                                + g.text_offset.saturating_sub(end.offset);
                            merged_graphics.push(g);
                        }
                    }
                }
                head_fmt.graphics =
                    (!merged_graphics.is_empty()).then(|| Arc::from(merged_graphics));
            }
            if !text.is_empty() {
                let fmt = format
                    .cloned()
                    .map(|f| authored(f, &head_fmt))
                    .unwrap_or_else(|| {
                        inherited(
                            [
                                has_removal.then(|| mid_right.first()).flatten(),
                                left.last(),
                                mid_right.first(),
                                right.first(),
                            ],
                            &head_fmt,
                        )
                    });
                left.push(Run {
                    text: text.clone(),
                    format: fmt,
                    picture: None,
                });
            }
            left.extend(deletions);
            left.extend(right);
            let merged = Block::Paragraph(Box::new(Paragraph {
                format: head_fmt,
                runs: coalesce_runs(left),
            }));
            staged
                .doc_mut()
                .blocks
                .splice(start.block..=end.block, std::iter::once(merged));
            if removed_blocks > 0 {
                rebase_sections_remove(
                    &mut staged.doc_mut().sections,
                    start.block + 1,
                    removed_blocks,
                );
            }
            staged.revision = staged.alloc_revision();
            DocPos::new(start.block, start.offset + text.len())
        } else {
            let mut parts = text.split('\n');
            let first = parts.next().unwrap_or_default();
            let last = parts.next_back().unwrap_or_default();
            if start.offset.saturating_add(first.len()) > MAX_PARAGRAPH_BYTES
                || last.len().saturating_add(tail_bytes) > MAX_PARAGRAPH_BYTES
            {
                return Err("paragraph text exceeds 128 KiB layout limit");
            }
            // Split both boundary paragraphs against their original grapheme boundaries
            // before constructing the replacement paragraphs so cross-paragraph and
            // multiline edits never temporarily merge regional indicators or combining marks.
            let (mut head_fmt, first_runs, mid_right) = {
                let Block::Paragraph(ref para) = staged.doc.blocks[start.block] else {
                    return Err("position is not inside a paragraph");
                };
                let (left, mid_right) = split_runs_at(para, start.offset);
                (para.format.clone(), left, mid_right)
            };
            let (tail_runs, tail_graphics) = {
                let Block::Paragraph(ref para) = staged.doc.blocks[end.block] else {
                    return Err("end position is not inside a paragraph");
                };
                (
                    split_runs_at(para, end.offset).1,
                    para.format.graphics.clone(),
                )
            };

            let mut next_para_fmt = head_fmt.clone();
            next_para_fmt.page_break = false;
            next_para_fmt.graphics = None;
            if tail_runs.is_empty() && next_para_fmt.heading > 0 {
                // Splitting at the end of a heading starts a body paragraph.
                next_para_fmt.heading = 0;
            }
            let middle_graphics: Vec<crate::Graphic> = if end.block > start.block + 1 {
                staged.doc.blocks[start.block + 1..end.block]
                    .iter()
                    .filter_map(|b| match b {
                        Block::Paragraph(p) => p.format.graphics.as_deref(),
                        _ => None,
                    })
                    .flatten()
                    .filter(|g| g.preserve_on_text_edit)
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            let mut head_graphics: Vec<crate::Graphic> = Vec::new();
            let mut end_graphics: Vec<crate::Graphic> = Vec::new();
            if let Some(existing) = head_fmt.graphics.as_deref() {
                for g in existing {
                    let stays_head = g.text_offset < start.offset
                        || (has_removal && g.text_offset == start.offset);
                    if stays_head {
                        head_graphics.push(g.clone());
                    } else if start.block == end.block {
                        if g.preserve_on_text_edit || g.text_offset >= end.offset {
                            let mut moved = g.clone();
                            moved.text_offset =
                                last.len() + moved.text_offset.saturating_sub(end.offset);
                            end_graphics.push(moved);
                        }
                    } else if g.preserve_on_text_edit {
                        let mut moved = g.clone();
                        moved.text_offset = last.len();
                        end_graphics.push(moved);
                    }
                }
            }
            for mut g in middle_graphics {
                g.text_offset = last.len();
                end_graphics.push(g);
            }
            if start.block != end.block {
                if let Some(extra) = tail_graphics.as_deref() {
                    for g in extra {
                        if g.preserve_on_text_edit || g.text_offset >= end.offset {
                            let mut moved = g.clone();
                            moved.text_offset =
                                last.len() + moved.text_offset.saturating_sub(end.offset);
                            end_graphics.push(moved);
                        }
                    }
                }
            }
            head_fmt.graphics = (!head_graphics.is_empty()).then(|| Arc::from(head_graphics));
            let mut end_para_fmt = next_para_fmt.clone();
            end_para_fmt.graphics = (!end_graphics.is_empty()).then(|| Arc::from(end_graphics));

            let head_run_fmt = format
                .cloned()
                .map(|f| authored(f, &head_fmt))
                .unwrap_or_else(|| {
                    inherited(
                        [
                            has_removal.then(|| mid_right.first()).flatten(),
                            first_runs.last(),
                            mid_right.first(),
                            (start.block == end.block)
                                .then(|| tail_runs.first())
                                .flatten(),
                        ],
                        &head_fmt,
                    )
                });

            let unlinked = |f: &Format| {
                let mut fmt = authored(f.clone(), &head_fmt);
                // Never propagate an inherited hyperlink from a pending typing format
                // across a paragraph break into a new paragraph.
                fmt.link = None;
                fmt
            };
            let tail_run_fmt = match format {
                Some(f) => unlinked(f),
                None => inherited([tail_runs.first()], &next_para_fmt),
            };
            let mid_run_fmt = match format {
                Some(f) => unlinked(f),
                None => authored(next_para_fmt.clone(), &next_para_fmt),
            };

            let mut head_runs = first_runs;
            if !first.is_empty() {
                head_runs.push(Run {
                    text: first.to_string(),
                    format: head_run_fmt,
                    picture: None,
                });
            }
            head_runs.extend(deletions);
            let mut new_blocks: Vec<Block> = Vec::with_capacity(breaks + 1);
            new_blocks.push(Block::Paragraph(Box::new(Paragraph {
                format: head_fmt,
                runs: coalesce_runs(head_runs),
            })));
            for part in parts {
                if part.len() > MAX_PARAGRAPH_BYTES {
                    return Err("paragraph text exceeds 128 KiB layout limit");
                }
                let runs = if part.is_empty() {
                    Vec::new()
                } else {
                    vec![Run {
                        text: part.to_string(),
                        format: mid_run_fmt.clone(),
                        picture: None,
                    }]
                };
                new_blocks.push(Block::Paragraph(Box::new(Paragraph {
                    format: next_para_fmt.clone(),
                    runs,
                })));
            }
            let mut end_runs = Vec::new();
            if !last.is_empty() {
                end_runs.push(Run {
                    text: last.to_string(),
                    format: tail_run_fmt,
                    picture: None,
                });
            }
            end_runs.extend(tail_runs);
            new_blocks.push(Block::Paragraph(Box::new(Paragraph {
                format: end_para_fmt,
                runs: coalesce_runs(end_runs),
            })));
            staged
                .doc_mut()
                .blocks
                .splice(start.block..=end.block, new_blocks);
            if removed_blocks > 0 {
                rebase_sections_remove(
                    &mut staged.doc_mut().sections,
                    start.block + 1,
                    removed_blocks,
                );
            }
            rebase_sections_insert(&mut staged.doc_mut().sections, start.block + 1, breaks);
            staged.revision = staged.alloc_revision();
            DocPos::new(start.block + breaks, last.len())
        };
        if staged.revision != 0 {
            self.push_undo_checkpoint();
            self.last_typing_pos = None;
            self.doc = staged.doc;
        }
        Ok(pos)
    }

    /// Add an editable paragraph immediately after a table.
    pub fn exit_table(&mut self, block: usize) -> Result<DocPos> {
        self.ensure_editable()?;
        if !matches!(self.doc.blocks.get(block), Some(Block::Table(_))) {
            return Err("expected table");
        }
        if self.doc.blocks.len() >= MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        self.push_undo_checkpoint();
        self.last_typing_pos = None;
        let rtl = self.section_rtl_at(block);
        let mut p = Paragraph::default();
        p.format.bidi = Some(rtl);
        p.format.rtl = rtl;
        self.doc_mut()
            .blocks
            .insert(block + 1, Block::Paragraph(Box::new(p)));
        rebase_sections_insert(&mut self.doc_mut().sections, block + 1, 1);
        Ok(DocPos::new(block + 1, 0))
    }

    /// Delete all text and intermediate blocks spanned by `range`, returning the collapsed caret.
    pub fn delete_range(&mut self, range: DocRange) -> Result<DocPos> {
        self.ensure_editable()?;
        let (raw_start, raw_end) = range.ordered();
        if raw_start == raw_end {
            return self.clamp_pos(raw_start);
        }
        let start = self.clear_of_objects(self.clamp_pos(raw_start)?, false);
        let end = self.clear_of_objects(self.clamp_pos(raw_end)?, true);
        if start == end {
            return Ok(start);
        }
        // Text a tracked change already deleted stays until the change is
        // accepted, as in Word.
        let deletions = self.kept_deletions(start, end);
        if start.block == end.block
            && deletions.iter().map(|r| r.text.len()).sum::<usize>() == end.offset - start.offset
        {
            return Ok(start);
        }
        if start.block != end.block {
            let end_para_len = match self.doc.blocks.get(end.block) {
                Some(Block::Paragraph(p)) => paragraph_text_bytes(p),
                _ => return Err("end position is not inside a paragraph"),
            };
            let merged_len = start
                .offset
                .saturating_add(end_para_len.saturating_sub(end.offset))
                .saturating_add(deletions.iter().map(|r| r.text.len()).sum());
            if merged_len > MAX_PARAGRAPH_BYTES {
                return Err("merged paragraph exceeds 128 KiB layout limit");
            }
        }
        self.push_undo_checkpoint();
        self.last_typing_pos = None;

        if start.block == end.block {
            let Block::Paragraph(ref mut para) = self.doc_mut().blocks[start.block] else {
                return Err("position is not inside a paragraph");
            };
            if let Some(existing) = para.format.graphics.as_deref() {
                let del_len = deletions.iter().map(|r| r.text.len()).sum::<usize>();
                let removed = end.offset.saturating_sub(start.offset);
                let kept: Vec<crate::Graphic> = existing
                    .iter()
                    .filter(|g| {
                        g.preserve_on_text_edit
                            || !(g.text_offset > start.offset && g.text_offset < end.offset)
                    })
                    .cloned()
                    .map(|mut g| {
                        if g.text_offset >= end.offset {
                            g.text_offset = g.text_offset.saturating_sub(removed) + del_len;
                        } else if g.text_offset > start.offset {
                            g.text_offset = start.offset + del_len;
                        }
                        g
                    })
                    .collect();
                para.format.graphics = (!kept.is_empty()).then(|| Arc::from(kept));
            }
            delete_in_paragraph(para, start.offset, end.offset, deletions);
            return Ok(start);
        }

        // Cross-paragraph deletion: keep prefix of `start.block` + suffix of `end.block`, remove middle.
        let (tail_runs, tail_graphics) = match &self.doc.blocks[end.block] {
            Block::Paragraph(p) => {
                let (_, right) = split_runs_at(p, end.offset);
                (right, p.format.graphics.clone())
            }
            _ => return Err("end position is not inside a paragraph"),
        };
        let middle_graphics: Vec<crate::Graphic> = self.doc.blocks[start.block + 1..end.block]
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => p.format.graphics.as_deref(),
                _ => None,
            })
            .flatten()
            .filter(|g| g.preserve_on_text_edit)
            .cloned()
            .collect();
        {
            let Block::Paragraph(ref mut p_start) = self.doc_mut().blocks[start.block] else {
                return Err("start position is not inside a paragraph");
            };
            let del_len: usize = deletions.iter().map(|r| r.text.len()).sum();
            let mut merged_graphics: Vec<crate::Graphic> = p_start
                .format
                .graphics
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .filter(|g| g.preserve_on_text_edit || g.text_offset <= start.offset)
                .cloned()
                .map(|mut g| {
                    if g.text_offset > start.offset {
                        g.text_offset = start.offset + del_len;
                    }
                    g
                })
                .collect();
            for mut g in middle_graphics {
                g.text_offset = start.offset + del_len;
                merged_graphics.push(g);
            }
            if let Some(extra) = tail_graphics.as_deref() {
                for g in extra {
                    if g.preserve_on_text_edit || g.text_offset >= end.offset {
                        let mut g = g.clone();
                        g.text_offset =
                            start.offset + del_len + g.text_offset.saturating_sub(end.offset);
                        merged_graphics.push(g);
                    }
                }
            }
            p_start.format.graphics =
                (!merged_graphics.is_empty()).then(|| Arc::from(merged_graphics));
            let (mut left, _) = split_runs_at(p_start, start.offset);
            left.extend(deletions);
            left.extend(tail_runs);
            p_start.runs = coalesce_runs(left);
        }
        let remove_start = start.block + 1;
        let remove_count = end.block - start.block;
        self.doc_mut().blocks.drain(remove_start..=end.block);
        rebase_sections_remove(&mut self.doc_mut().sections, remove_start, remove_count);
        Ok(start)
    }

    /// Split the paragraph at `pos` into two paragraphs (Enter key), returning the start of the new paragraph.
    pub fn split_paragraph(&mut self, pos: DocPos) -> Result<DocPos> {
        self.ensure_editable()?;
        if self.doc.blocks.len() >= MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        let mut clamped = self.clear_of_objects(self.clamp_pos(pos)?, true);
        // A paragraph break cannot be written inside a form field. Enter there
        // adds a line break, or does nothing in a field of one line, as in Word.
        if let Some(Block::Paragraph(para)) = self.doc.blocks.get(clamped.block) {
            let (left, right) = split_runs_at(para, clamped.offset.max(marker_len(para)));
            match control_across(&left, &right) {
                Some(true) => return self.insert_text(clamped, "\n", None, false),
                Some(false) => return Ok(clamped),
                None => (),
            }
        }
        self.push_undo_checkpoint();
        self.last_typing_pos = None;

        let (new_para, list) = {
            let Block::Paragraph(ref mut para) = self.doc_mut().blocks[clamped.block] else {
                return Err("position is not inside a paragraph");
            };
            // The marker is not text: a split inside it splits after it.
            let marker = marker_len(para);
            clamped.offset = clamped.offset.max(marker);
            let (left, right) = split_runs_at(para, clamped.offset);
            let at_end = right.is_empty();
            para.runs = coalesce_runs(left);
            let mut next_fmt = para.format.clone();
            next_fmt.page_break = false;
            next_fmt.graphics = None;
            if let Some(existing) = para.format.graphics.as_deref() {
                let mut left_g = Vec::new();
                let mut right_g = Vec::new();
                for g in existing {
                    let stays_left = g.text_offset < clamped.offset
                        || (g.text_offset == clamped.offset && at_end);
                    if stays_left {
                        left_g.push(g.clone());
                    } else {
                        let mut moved = g.clone();
                        moved.text_offset = moved.text_offset.saturating_sub(clamped.offset);
                        right_g.push(moved);
                    }
                }
                para.format.graphics = (!left_g.is_empty()).then(|| Arc::from(left_g));
                next_fmt.graphics = (!right_g.is_empty()).then(|| Arc::from(right_g));
            }
            if at_end && next_fmt.heading > 0 {
                // Pressing Enter at the end of a heading starts a body paragraph.
                next_fmt.heading = 0;
            }
            let mut runs = coalesce_runs(right);
            // Enter in a list item starts the next item, numbered, as in Word.
            let list = (marker > 0).then(|| para.format.list.clone());
            if list.is_some() {
                if let Some(first) = para.runs.iter().find(|r| r.format.generated_marker) {
                    let m_len = first.text.len();
                    if let Some(rg) = next_fmt.graphics.as_deref() {
                        let shifted: Vec<crate::Graphic> = rg
                            .iter()
                            .cloned()
                            .map(|mut g| {
                                g.text_offset = g.text_offset.saturating_add(m_len);
                                g
                            })
                            .collect();
                        next_fmt.graphics = Some(Arc::from(shifted));
                    }
                    runs.insert(0, first.clone());
                }
            }
            (
                Paragraph {
                    format: next_fmt,
                    runs,
                },
                list,
            )
        };
        let next_block = clamped.block + 1;
        self.doc_mut()
            .blocks
            .insert(next_block, Block::Paragraph(Box::new(new_para)));
        rebase_sections_insert(&mut self.doc_mut().sections, next_block, 1);
        let mut offset = 0;
        if let Some(list) = list {
            relabel_list_markers(self.doc_mut(), &[list]);
            if let Block::Paragraph(ref para) = self.doc.blocks[next_block] {
                offset = marker_len(para);
            }
        }
        Ok(DocPos::new(next_block, offset))
    }

    /// Merge paragraph `block` onto the end of paragraph `block - 1` (Backspace at paragraph start).
    pub fn merge_with_previous(&mut self, block: usize) -> Result<DocPos> {
        self.ensure_editable()?;
        if block == 0 || block >= self.doc.blocks.len() {
            return Err("no previous block to merge with");
        }
        match (&self.doc.blocks[block - 1], &self.doc.blocks[block]) {
            (Block::Paragraph(prev), Block::Paragraph(cur)) => {
                if paragraph_text_bytes(prev).saturating_add(paragraph_text_bytes(cur))
                    > MAX_PARAGRAPH_BYTES
                {
                    return Err("merged paragraph exceeds 128 KiB layout limit");
                }
            }
            (Block::Break, Block::Paragraph(_)) => {
                // Backspace right after a page break deletes the page break.
                self.push_undo_checkpoint();
                self.last_typing_pos = None;
                self.doc_mut().blocks.remove(block - 1);
                rebase_sections_remove(&mut self.doc_mut().sections, block - 1, 1);
                return Ok(DocPos::new(block - 1, 0));
            }
            _ => return Err("adjacent block is not mergeable"),
        }
        self.push_undo_checkpoint();
        self.last_typing_pos = None;

        let Block::Paragraph(removed) = self.doc_mut().blocks.remove(block) else {
            return Err("target block is not a paragraph");
        };
        rebase_sections_remove(&mut self.doc_mut().sections, block, 1);
        let Block::Paragraph(ref mut prev) = self.doc_mut().blocks[block - 1] else {
            return Err("previous block is not a paragraph");
        };
        let join_offset: usize = prev.runs.iter().map(|r| r.text.len()).sum();
        // The joined paragraph's marker goes with it: its text is the item's now.
        let lists = [prev.format.list.clone(), removed.format.list.clone()];
        if let Some(extra) = removed.format.graphics.as_deref() {
            let base: usize = prev.runs.iter().map(|r| r.text.len()).sum();
            let mut all = prev
                .format
                .graphics
                .as_deref()
                .map_or_else(Vec::new, <[crate::Graphic]>::to_vec);
            for g in extra {
                let mut g = g.clone();
                g.text_offset += base;
                all.push(g);
            }
            prev.format.graphics = Some(Arc::from(all));
        }
        prev.runs.extend(
            removed
                .runs
                .into_iter()
                .filter(|r| !r.format.generated_marker),
        );
        prev.runs = coalesce_runs(std::mem::take(&mut prev.runs));
        // Items after it count one fewer.
        relabel_list_markers(self.doc_mut(), &lists);
        Ok(DocPos::new(block - 1, join_offset))
    }

    /// Apply an inline formatting patch across `range` (splitting runs cleanly at selection bounds).
    pub fn apply_run_format(&mut self, range: DocRange, patch: &RunFormatPatch) -> Result<()> {
        self.ensure_editable()?;
        let (raw_start, raw_end) = range.ordered();
        if raw_start == raw_end || patch.is_empty() {
            return Ok(());
        }
        let start = self.clear_of_objects(self.clamp_pos(raw_start)?, false);
        let end = self.clear_of_objects(self.clamp_pos(raw_end)?, true);
        if start == end {
            return Ok(());
        }
        if patch.link.is_some() {
            self.check_linked_fields(start, end)?
        }
        // Skip checkpoint & dirtying when applying `patch` produces zero observable change.
        let mut any_change = false;
        for (b_idx, block) in self
            .doc
            .blocks
            .iter()
            .enumerate()
            .take(end.block + 1)
            .skip(start.block)
        {
            let Block::Paragraph(para) = block else {
                continue;
            };
            let para_len: usize = para.runs.iter().map(|r| r.text.len()).sum();
            let seg_start = if b_idx == start.block {
                start.offset
            } else {
                0
            };
            let seg_end = if b_idx == end.block {
                end.offset
            } else {
                para_len
            };
            if seg_start >= seg_end {
                continue;
            }
            let (_, mid_and_right) = split_runs_at(para, seg_start);
            let tmp = Paragraph {
                format: para.format.clone(),
                runs: mid_and_right,
            };
            let (mid, _) = split_runs_at(&tmp, seg_end - seg_start);
            for r in &mid {
                let mut after = r.format.clone();
                patch.apply_to(&mut after);
                if !formats_match(&r.format, &after) {
                    any_change = true;
                    break;
                }
            }
            if any_change {
                break;
            }
        }
        if !any_change {
            return Ok(());
        }
        self.push_undo_checkpoint();
        self.last_typing_pos = None;
        self.last_typing_explicit_fmt = None;

        for (b_idx, block) in self
            .doc_mut()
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
            let seg_start = if b_idx == start.block {
                start.offset
            } else {
                0
            };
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

    fn section_rtl_at(&self, block_idx: usize) -> bool {
        self.doc
            .sections
            .iter()
            .find(|(end, _)| block_idx < *end)
            .map(|(_, s)| s.rtl)
            .unwrap_or(self.doc.section.rtl)
            .unwrap_or(false)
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
        if patch.is_empty() {
            return Ok(());
        }
        let mut any_change = false;
        for block in &self.doc.blocks[lo..=hi] {
            if let Block::Paragraph(para) = block {
                let mut after = para.format.clone();
                patch.apply_to(&mut after);
                if after.bidi != para.format.bidi
                    || after.rtl != para.format.rtl
                    || after.align != para.format.align
                    || after.heading != para.format.heading
                    || after.list != para.format.list
                    || after.level != para.format.level
                    || after.keep != para.format.keep
                    || after.page_break != para.format.page_break
                    || after.indent != para.format.indent
                    || after.spacing != para.format.spacing
                {
                    any_change = true;
                    break;
                }
                if let Some(rtl) = patch.rtl {
                    if para.runs.iter().any(|r| r.format.bidi != Some(rtl)) {
                        any_change = true;
                        break;
                    }
                }
            }
        }
        if !any_change {
            return Ok(());
        }
        self.push_undo_checkpoint();
        self.last_typing_pos = None;
        self.last_typing_explicit_fmt = None;

        // A list item that changes level, or leaves its list, renumbers the items
        // around it: the lists before and after the change are labelled again.
        let mut lists: Vec<Arc<str>> = Vec::new();
        if patch.level.is_some() || patch.list.is_some() {
            for block in &self.doc.blocks[lo..=hi] {
                if let Block::Paragraph(para) = block {
                    lists.push(para.format.list.clone());
                }
            }
            lists.extend(patch.list.clone());
        }

        for block in &mut self.doc_mut().blocks[lo..=hi] {
            if let Block::Paragraph(ref mut para) = block {
                patch.apply_to(&mut para.format);
                if let Some(ref list) = patch.list {
                    // Authored list styles get a live marker from the editor. An old
                    // generated marker would otherwise show the imported style instead.
                    if matches!(list.as_ref(), "" | "0" | "bullet" | "decimal") {
                        para.runs.retain(|r| !r.format.generated_marker);
                    }
                }
                if let Some(rtl) = patch.rtl {
                    for run in &mut para.runs {
                        run.format.bidi = Some(rtl);
                    }
                }
            }
        }
        if !lists.is_empty() {
            relabel_list_markers(self.doc_mut(), &lists);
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
        self.last_typing_pos = None;

        let rtl = self.section_rtl_at(after_block);
        let p_fmt = Format {
            bidi: Some(rtl),
            rtl,
            ..Format::default()
        };
        let insert_at = after_block + 1;
        self.doc_mut().blocks.insert(insert_at, Block::Break);
        self.doc_mut().blocks.insert(
            insert_at + 1,
            Block::Paragraph(Box::new(Paragraph {
                format: p_fmt,
                runs: Vec::new(),
            })),
        );
        rebase_sections_insert(&mut self.doc_mut().sections, insert_at, 2);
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
        self.last_typing_pos = None;

        let rtl = self.section_rtl_at(after_block);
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
                    sides: [Some([180, 180, 180]); 4],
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
        self.doc_mut().blocks.insert(idx, Block::Table(table_rows));
        rebase_sections_insert(&mut self.doc_mut().sections, idx, 1);
        Ok(idx)
    }

    /// Replace the text of cell `(row, col)` inside table block `block`.
    pub fn set_cell_text(
        &mut self,
        block: usize,
        row: usize,
        col: usize,
        text: &str,
    ) -> Result<()> {
        self.ensure_editable()?;
        if text.len() > MAX_PARAGRAPH_BYTES {
            return Err("cell text exceeds 128 KiB layout limit");
        }
        let old_cell_bytes = match self.doc.blocks.get(block) {
            Some(Block::Table(rows)) => match rows.get(row).and_then(|r| r.get(col)) {
                Some(cell) => {
                    if cell.paragraphs.iter().flat_map(|p| &p.runs).any(|r| {
                        r.format.object != 0 || r.format.change == Some(crate::Change::Deletion)
                    }) {
                        return Err("the cell holds a picture, a note or a comment");
                    }
                    cell.paragraphs
                        .iter()
                        .map(paragraph_text_bytes)
                        .fold(0usize, usize::saturating_add)
                }
                None => return Err("table cell out of bounds"),
            },
            _ => return Err("table cell out of bounds"),
        };
        let next_doc_bytes = document_text_bytes(&self.doc)
            .saturating_sub(old_cell_bytes)
            .saturating_add(text.len());
        if next_doc_bytes > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        self.push_undo_checkpoint();
        self.last_typing_pos = None;

        if let Some(Block::Table(rows)) = self.doc_mut().blocks.get_mut(block) {
            let cell = &mut rows[row][col];
            let mut fmt = cell
                .paragraphs
                .first()
                .map(|p| p.format.clone())
                .unwrap_or_default();
            fmt.generated_marker = false;
            let runs = if text.is_empty() {
                Vec::new()
            } else if let Some(para) = cell.paragraphs.first().filter(|p| {
                cell.paragraphs.len() == 1
                    && !p.runs.is_empty()
                    && p.runs
                        .iter()
                        .all(|r| !r.format.generated_marker && r.picture.is_none())
            }) {
                let old: String = para.runs.iter().map(|r| r.text.as_str()).collect();
                let prefix = old
                    .char_indices()
                    .zip(text.char_indices())
                    .take_while(|((_, a), (_, b))| a == b)
                    .last()
                    .map_or(0, |((i, c), _)| i + c.len_utf8());
                let suffix: usize = old[prefix..]
                    .chars()
                    .rev()
                    .zip(text[prefix..].chars().rev())
                    .take_while(|(a, b)| a == b)
                    .map(|(c, _)| c.len_utf8())
                    .sum();
                let end = old.len() - suffix;
                let inserted = &text[prefix..text.len() - suffix];
                let (mut left, mid_right) = split_runs_at(para, prefix);
                let (_, right) = split_runs_at(para, end);
                if !inserted.is_empty() {
                    let run_fmt = inherited(
                        [
                            (prefix != end).then(|| mid_right.first()).flatten(),
                            left.last(),
                            mid_right.first(),
                            right.first(),
                        ],
                        &fmt,
                    );
                    left.push(Run {
                        text: inserted.to_string(),
                        format: run_fmt,
                        picture: None,
                    });
                }
                left.extend(right);
                coalesce_runs(left)
            } else {
                let mut run_fmt = fmt.clone();
                run_fmt.change_author = Some(author());
                vec![Run {
                    text: text.to_string(),
                    format: run_fmt,
                    picture: None,
                }]
            };
            cell.paragraphs = vec![Paragraph { format: fmt, runs }];
        }
        Ok(())
    }

    /// A link around a form field is written around all of the field, so a
    /// link change is refused where it covers part of one.
    fn check_linked_fields(&self, start: DocPos, end: DocPos) -> Result<()> {
        for block in start.block..=end.block {
            let Some(Block::Paragraph(para)) = self.doc.blocks.get(block) else {
                continue;
            };
            let from = if block == start.block {
                start.offset
            } else {
                0
            };
            let to = if block == end.block {
                end.offset
            } else {
                usize::MAX
            };
            let (mut covered, mut left) = (vec![], vec![]);
            let mut at = 0;
            for run in &para.runs {
                let next = at + run.text.len();
                let f = &run.format;
                if f.control != 0 && f.control_in_link {
                    if next > from && at < to {
                        covered.push(f.control)
                    }
                    if at < from || next > to {
                        left.push(f.control)
                    }
                }
                at = next;
            }
            if covered.iter().any(|c| left.contains(c)) {
                return Err(PART_OF_LINKED_FIELD);
            }
        }
        Ok(())
    }

    /// Move a position inside an object, such as a note mark, to its end or
    /// its start, so that no edit leaves half of one.
    fn clear_of_objects(&self, pos: DocPos, end: bool) -> DocPos {
        let Some(Block::Paragraph(para)) = self.doc.blocks.get(pos.block) else {
            return pos;
        };
        let mut at = 0;
        for group in para
            .runs
            .chunk_by(|a, b| a.format.object != 0 && a.format.object == b.format.object)
        {
            let next = at + group.iter().map(|r| r.text.len()).sum::<usize>();
            if group[0].format.object != 0 && at < pos.offset && pos.offset < next {
                return DocPos::new(pos.block, if end { next } else { at });
            }
            at = next;
        }
        pos
    }

    /// The text between two positions that a tracked change deleted.
    fn kept_deletions(&self, start: DocPos, end: DocPos) -> Vec<Run> {
        if !self.doc.has_revisions {
            return vec![];
        }
        let mut out = vec![];
        for block in start.block..=end.block {
            let Some(Block::Paragraph(para)) = self.doc.blocks.get(block) else {
                continue;
            };
            let from = if block == start.block {
                start.offset
            } else {
                0
            };
            let to = if block == end.block {
                end.offset
            } else {
                usize::MAX
            };
            let (_, rest) = split_runs_at(para, from);
            let rest = Paragraph {
                runs: rest,
                ..Paragraph::default()
            };
            out.extend(
                split_runs_at(&rest, to.saturating_sub(from))
                    .0
                    .into_iter()
                    .filter(|r| r.format.change == Some(crate::Change::Deletion)),
            )
        }
        out
    }

    fn clamp_pos(&self, pos: DocPos) -> Result<DocPos> {
        let Some(block) = self.doc.blocks.get(pos.block) else {
            return Err("block index out of bounds");
        };
        let Block::Paragraph(para) = block else {
            return Err("position is not inside a paragraph");
        };
        let flat: String = para.runs.iter().map(|r| r.text.as_str()).collect();
        let off = nosos_text::clamp_grapheme_boundary(&flat, pos.offset);
        Ok(DocPos::new(pos.block, off))
    }
}

fn paragraph_text_bytes(p: &Paragraph) -> usize {
    p.runs
        .iter()
        .map(|r| r.text.len())
        .fold(0usize, usize::saturating_add)
}

fn document_text_bytes(doc: &Document) -> usize {
    doc.blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => paragraph_text_bytes(p),
            Block::Table(rows) => rows
                .iter()
                .flat_map(|r| r.iter())
                .flat_map(|c| c.paragraphs.iter())
                .map(paragraph_text_bytes)
                .fold(0usize, usize::saturating_add),
            Block::Break => 0,
        })
        .fold(0usize, usize::saturating_add)
}

fn approx_format_heap_bytes(f: &Format) -> usize {
    f.cs_font
        .len()
        .saturating_add(f.western_font.len())
        .saturating_add(f.font.len())
        .saturating_add(f.align.len())
        .saturating_add(f.list.len())
        .saturating_add(f.note.as_ref().map_or(0, |s| s.len()))
        .saturating_add(f.link.as_ref().map_or(0, |s| s.len()))
}

fn approx_para_bytes(p: &Paragraph) -> usize {
    let mut bytes =
        std::mem::size_of::<Paragraph>().saturating_add(approx_format_heap_bytes(&p.format));
    for r in &p.runs {
        bytes = bytes
            .saturating_add(std::mem::size_of::<Run>())
            .saturating_add(r.text.capacity().max(r.text.len()))
            .saturating_add(approx_format_heap_bytes(&r.format));
        if let Some(ref pic) = r.picture {
            bytes = bytes
                .saturating_add(pic.source.len())
                .saturating_add(pic.data.as_ref().map_or(0, |d| d.len()));
        }
    }
    bytes
}

fn approx_section_bytes(s: &Section) -> usize {
    let mut total = std::mem::size_of::<Section>();
    for text in s.headers.iter().chain(s.footers.iter()).flatten() {
        total = total.saturating_add(text.len());
    }
    total
}

pub(crate) fn approx_document_bytes(doc: &Document) -> usize {
    let mut total =
        std::mem::size_of::<Document>().saturating_add(approx_section_bytes(&doc.section));
    for b in &doc.blocks {
        total = total.saturating_add(std::mem::size_of::<Block>());
        match b {
            Block::Paragraph(p) => total = total.saturating_add(approx_para_bytes(p)),
            Block::Table(rows) => {
                total = total
                    .saturating_add(rows.len().saturating_mul(std::mem::size_of::<Vec<Cell>>()));
                for r in rows {
                    for c in r {
                        total = total.saturating_add(std::mem::size_of::<Cell>());
                        for p in &c.paragraphs {
                            total = total.saturating_add(approx_para_bytes(p));
                        }
                    }
                }
            }
            Block::Break => {}
        }
    }
    for list in [
        &doc.header,
        &doc.footer,
        &doc.footnotes,
        &doc.endnotes,
        &doc.comments,
    ] {
        for p in list {
            total = total.saturating_add(approx_para_bytes(p));
        }
    }
    for (k, paras) in &doc.running {
        total = total.saturating_add(64usize.saturating_add(k.len()));
        for p in paras {
            total = total.saturating_add(approx_para_bytes(p));
        }
    }
    for (_, sec) in &doc.sections {
        total = total
            .saturating_add(std::mem::size_of::<usize>())
            .saturating_add(approx_section_bytes(sec));
    }
    for ext in &doc.external {
        total = total.saturating_add(32usize.saturating_add(ext.len()));
    }
    total
}

fn rebase_sections_insert(sections: &mut [(usize, Section)], insert_at: usize, count: usize) {
    for (end, _) in sections.iter_mut() {
        if *end >= insert_at {
            *end = end.saturating_add(count);
        }
    }
}

fn rebase_sections_remove(sections: &mut Vec<(usize, Section)>, remove_start: usize, count: usize) {
    let remove_end = remove_start.saturating_add(count);
    for (end, _) in sections.iter_mut() {
        if *end >= remove_end {
            *end -= count;
        } else if *end > remove_start {
            *end = remove_start;
        }
    }
    sections.retain(|(end, _)| *end > 0);
}

fn insert_into_paragraph(
    para: &mut Paragraph,
    offset: usize,
    text: &str,
    explicit_fmt: Option<&Format>,
) -> usize {
    let (mut left, right) = split_runs_at(para, offset);
    let fmt = match explicit_fmt {
        Some(f) => authored(f.clone(), &para.format),
        None => inherited([left.last(), right.first()], &para.format),
    };
    left.push(Run {
        text: text.to_string(),
        format: fmt,
        picture: None,
    });
    left.extend(right);
    para.runs = coalesce_runs(left);
    if !text.is_empty() {
        if let Some(existing) = para.format.graphics.as_deref() {
            let shift = text.len();
            let updated: Vec<crate::Graphic> = existing
                .iter()
                .cloned()
                .map(|mut g| {
                    if (offset == 0 && g.text_offset > 0) || (offset > 0 && g.text_offset >= offset)
                    {
                        g.text_offset = g.text_offset.saturating_add(shift);
                    }
                    g
                })
                .collect();
            para.format.graphics = Some(Arc::from(updated));
        }
    }
    offset + text.len()
}

/// Whether text typed beside this run may take its format: not from an object,
/// and not from text a tracked change deleted.
fn lends_format(f: &Format) -> bool {
    f.object == 0 && f.note.is_none() && f.change != Some(crate::Change::Deletion)
}

/// The format of typed text given a format to use. What marks the text as
/// something other than typed text goes: a list marker, an object, a deletion.
fn authored(mut f: Format, paragraph: &Format) -> Format {
    if !lends_format(&f) {
        let (bold, italic, underline) = (f.bold, f.italic, f.underline);
        let deleted = f.change == Some(crate::Change::Deletion);
        let plain = paragraph.clone();
        f = Format {
            bold,
            italic,
            underline,
            cs_bold: f.cs_bold,
            cs_italic: f.cs_italic,
            bold_set: f.bold_set,
            font: f.font,
            western_font: f.western_font,
            cs_font: f.cs_font,
            rtl: f.rtl,
            // Text typed in a form field stays in it.
            control: f.control,
            control_lines: f.control_lines,
            control_in_link: f.control_in_link,
            size: if deleted { f.size } else { plain.size },
            ..plain
        };
    }
    f.generated_marker = false;
    f.change_author = Some(author());
    f
}

/// The format typed text takes from its neighbours, the first that lends one,
/// or else the paragraph's own.
fn inherited<const N: usize>(neighbours: [Option<&Run>; N], paragraph: &Format) -> Format {
    let mut f = neighbours
        .into_iter()
        .flatten()
        .map(|r| &r.format)
        .find(|f| lends_format(f))
        .unwrap_or(paragraph)
        .clone();
    f.generated_marker = false;
    f.change_author = Some(author());
    f
}

/// The form field that text on both sides of a paragraph break would belong
/// to, and whether Enter adds a line break in it.
fn control_across(left: &[Run], right: &[Run]) -> Option<bool> {
    let before: Vec<u32> = left
        .iter()
        .map(|r| r.format.control)
        .filter(|c| *c != 0)
        .collect();
    right
        .iter()
        .find(|r| r.format.control != 0 && before.contains(&r.format.control))
        .map(|r| r.format.control_lines)
}

fn delete_in_paragraph(para: &mut Paragraph, start: usize, end: usize, kept: Vec<Run>) {
    let (mut left, _) = split_runs_at(para, start);
    let (_, right) = split_runs_at(para, end);
    left.extend(kept);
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
            // `offset` is already validated against paragraph-wide grapheme boundaries.
            // Do not re-run grapheme clamping on the isolated run substring (which could
            // mis-pair regional indicators split across adjacent runs).
            let split_at = run.text.floor_char_boundary(offset - cursor);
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

pub(crate) fn formats_match(a: &Format, b: &Format) -> bool {
    a.object == b.object
        && a.bold == b.bold
        && a.cs_bold == b.cs_bold
        && a.bold_set == b.bold_set
        && a.italic == b.italic
        && a.cs_italic == b.cs_italic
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
        && a.change_author == b.change_author
        && a.hidden == b.hidden
        && a.language == b.language
        && a.note == b.note
        && a.run == b.run
        && a.control == b.control
        && a.generated_marker == b.generated_marker
        && a.field == b.field
        && a.letter_spacing.to_bits() == b.letter_spacing.to_bits()
}

pub(crate) fn coalesce_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        if run.text.is_empty() && run.picture.is_none() {
            continue;
        }
        if let Some(prev) = out.last_mut() {
            if prev.picture.is_none()
                && run.picture.is_none()
                && formats_match(&prev.format, &run.format)
            {
                prev.text.push_str(&run.text);
                continue;
            }
        }
        out.push(run);
    }
    out
}

/// Bytes of the list marker the reader drew at the start of a paragraph.
fn marker_len(para: &Paragraph) -> usize {
    para.runs
        .iter()
        .take_while(|r| r.format.generated_marker)
        .map(|r| r.text.len())
        .sum()
}

/// Label the list markers the reader drew for `lists` again, in document order,
/// from each list's own levels, exactly as the reader labels them on open: an
/// item's number counts on at its level and starts again under each item of a
/// shallower one. Lists the document does not define keep their markers.
fn relabel_list_markers(doc: &mut Document, lists: &[Arc<str>]) {
    let Document {
        blocks,
        lists: styles,
        ..
    } = doc;
    // Lists that share a count with a changed one are numbered again with it.
    let counters: Vec<Arc<str>> = lists
        .iter()
        .filter_map(|list| styles.get(list).map(|style| style.count_key(list)))
        .collect();
    let mut counts: std::collections::HashMap<Arc<str>, [usize; 9]> =
        std::collections::HashMap::new();
    let mut relabel = |para: &mut Paragraph| {
        let Some(style) = styles.get(&para.format.list) else {
            return;
        };
        let key = style.count_key(&para.format.list);
        if !counters.contains(&key) {
            return;
        }
        let count = counts.entry(key).or_default();
        let (label, _) = style.next_label(count, para.format.level);
        if let Some(marker) = para.runs.iter_mut().find(|r| r.format.generated_marker) {
            if marker.text != label {
                marker.text = label;
            }
        }
    };
    for block in blocks.iter_mut() {
        match block {
            Block::Paragraph(para) => relabel(para),
            Block::Table(rows) => {
                for cell in rows.iter_mut().flatten() {
                    for para in &mut cell.paragraphs {
                        relabel(para);
                    }
                }
            }
            Block::Break => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_session_typing_arabic_bidi_split_merge_and_undo_redo() {
        let mut s = EditSession::new_blank(true);
        assert!(!s.is_dirty());
        assert_eq!(s.document().section.rtl, Some(true));

        // Coalesced single-grapheme Arabic typing in paragraph 0.
        let mut p2 = DocPos::new(0, 0);
        for ch in "مرحبا بالعالم".chars() {
            let mut buf = [0u8; 4];
            let s_ch = ch.encode_utf8(&mut buf);
            p2 = s.insert_text(p2, s_ch, None, true).unwrap();
        }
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
    fn multiline_replacement_is_a_single_checkpoint() {
        let mut s = EditSession::new_blank(false);
        s.insert_text(DocPos::default(), "abcdef", None, false)
            .unwrap();
        let range = DocRange::new(DocPos::new(0, 4), DocPos::new(0, 2));
        let end = s.replace_selection(range, "X\r\nوسط\n\nY", None).unwrap();
        assert_eq!(end, DocPos::new(3, 1));
        assert_eq!(s.full_text(), "abX\nوسط\n\nYef");
        assert!(s.undo());
        assert_eq!(s.full_text(), "abcdef");
        assert!(s
            .replace_selection(range, &"x".repeat(MAX_INSERT_BYTES), None)
            .is_err());
        assert_eq!(s.full_text(), "abcdef");
        assert!(s.redo());
        assert_eq!(s.full_text(), "abX\nوسط\n\nYef");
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
        let end = s
            .insert_text(DocPos::new(0, 0), "Title", None, false)
            .unwrap();
        let body = s.split_paragraph(end).unwrap();
        assert_eq!(body, DocPos::new(1, 0));
        if let Block::Paragraph(p) = &s.document().blocks[1] {
            assert_eq!(
                p.format.heading, 0,
                "Enter at end of Heading 1 starts normal paragraph"
            );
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
