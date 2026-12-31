// SPDX-License-Identifier: MPL-2.0
//! Reversible rich-text document editing session (`EditSession`), addressing, and undo/redo journal.
use crate::{
    mark, Block, Border, BorderStyle, Cell, Color, Document, Format, Paragraph, Result, Run,
    Script, Section, SymbolFont,
};
use std::collections::VecDeque;
use std::sync::Arc;

mod blocks;
mod covers;
mod frames;
pub(crate) mod tools;
pub use tools::{SortKey, SortKind};
mod accessibility;
mod outline;
pub use accessibility::{Finding, Problem};
mod captions;
pub(crate) mod notes;
pub(crate) mod references;
pub(crate) use captions::note_index;
mod cells;
mod counts;
pub use counts::Counts;
pub(crate) mod links;
pub(crate) mod lists;
mod paste;
pub use lists::{list_kind, ListEdit};
mod signs;
pub use signs::signs_in;
pub(crate) mod fields;
pub use fields::TextPart;
mod insert_file;
pub(crate) mod locks;
mod pages;
mod paragraphs;
mod pictures;
mod replace;
mod styles;
pub use crate::patch::definition::StyleDefinition;
pub use styles::{Clear, Formatting};
mod tables;
pub use links::{LinkPlace, NOT_LINKABLE};
pub(crate) use pages::like;
pub use pages::{digits, paragraphs, PageSetup, StoryAt, EVEN, EVERY, FIRST, NO_ROOM};
pub use paragraphs::{Indents, Pitch, LINES, MAX_INDENT, MAX_SPACE};
pub use pictures::{
    MAX_ONE_PICTURE, MAX_PICTURE_BYTES, NOT_A_PICTURE, NO_PICTURE_HERE, PICTURE_LOCKED,
};
pub use replace::{ChangeCase, ParagraphAt, TextMatch};
pub use tables::UNEVEN;
mod tidy;
pub use tidy::TextTool;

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
/// Maximum aggregate text bytes allowed across an edited document (16 MiB, safely under the 24 MiB
/// XML part cap in `package.rs`).
pub const MAX_DOC_BYTES: usize = 16 * 1024 * 1024;
/// Maximum bytes accepted in a single `insert_text` call.
pub const MAX_INSERT_BYTES: usize = MAX_PARAGRAPH_BYTES;
/// Maximum rows in a newly inserted table.
pub const MAX_TABLE_ROWS: usize = 500;
/// Maximum columns in a newly inserted table, as in Word.
pub const MAX_TABLE_COLS: usize = 63;
/// Maximum cells in a newly inserted table.
pub const MAX_NEW_CELLS: usize = 10_000;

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

/// The size of text that names none.
const DEFAULT_SIZE: f32 = 12.;

/// Partial inline character-formatting update applied across a selection range.
#[derive(Clone, Debug, Default)]
pub struct RunFormatPatch {
    /// Only specified script tags are replaced. Other scripts keep their languages.
    pub proofing: Option<crate::Proofing>,
    pub typography: Option<crate::typography::Change>,
    pub border: Option<Option<Border>>,
    pub shade: Option<Option<Color>>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub underline_kind: Option<Option<Arc<str>>>,
    pub underline_color: Option<Option<Color>>,
    pub text_scale: Option<u16>,
    pub kern: Option<u16>,
    pub hidden: Option<bool>,
    pub letter_spacing: Option<f32>,

    /// One line through the text. It takes the place of two.
    pub strike: Option<bool>,
    pub script: Option<Script>,
    /// How far the text is above the line, or below 0 under it, in points.
    pub raised: Option<f32>,
    /// How far each piece of text goes up from where it is, in points.
    pub raised_by: Option<f32>,
    /// Capitals and small capitals take each other's place.
    pub caps: Option<bool>,
    pub small_caps: Option<bool>,
    pub rtl: Option<bool>,
    pub font: Option<Arc<str>>,
    pub cs_font: Option<Arc<str>>,
    pub size: Option<f32>,
    /// The size of Latin text alone, and of Arabic text alone.
    pub latin_size: Option<f32>,
    pub cs_size: Option<f32>,
    /// How many points each piece of text gets larger, or smaller below 0.
    pub size_by: Option<f32>,
    /// A colour of its own, or `None` for automatic. It takes the place of a
    /// colour of the theme.
    pub color: Option<Option<Color>>,
    /// A colour of the theme, which goes before `color`.
    pub theme_color: Option<crate::ThemeColor>,
    pub highlight: Option<Option<Color>>,
    pub link: Option<Option<Arc<str>>>,
}

impl RunFormatPatch {
    pub fn is_empty(&self) -> bool {
        self.typography.is_none()
            && self.proofing.is_none()
            && self.border.is_none()
            && self.shade.is_none()
            && self.bold.is_none()
            && self.italic.is_none()
            && self.underline.is_none()
            && self.underline_kind.is_none()
            && self.underline_color.is_none()
            && self.text_scale.is_none()
            && self.kern.is_none()
            && self.hidden.is_none()
            && self.letter_spacing.is_none()
            && self.strike.is_none()
            && self.script.is_none()
            && self.raised.is_none()
            && self.raised_by.is_none()
            && self.caps.is_none()
            && self.small_caps.is_none()
            && self.rtl.is_none()
            && self.font.is_none()
            && self.cs_font.is_none()
            && self.size.is_none()
            && self.latin_size.is_none()
            && self.cs_size.is_none()
            && self.size_by.is_none()
            && self.theme_color.is_none()
            && self.color.is_none()
            && self.highlight.is_none()
            && self.link.is_none()
    }

    pub fn apply_to(&self, f: &mut Format) {
        if let Some(update) = &self.proofing {
            let proof = Arc::make_mut(f.proofing.get_or_insert_default());
            if let Some(tag) = &update.latin {
                proof.latin = Some(tag.clone());
            }
            if let Some(tag) = &update.east_asia {
                proof.east_asia = Some(tag.clone());
            }
            if let Some(tag) = &update.complex {
                proof.complex = Some(tag.clone());
                f.language = crate::parse::language(tag);
            }
            proof.off = update.off;
        }
        if let Some(change) = self.typography {
            change.apply(f);
        }
        if let Some(b) = self.bold {
            f.bold = b;
            f.cs_bold = Some(b);
            f.bold_set = true;
        }
        if let Some(i) = self.italic {
            f.italic = i;
            f.cs_italic = Some(i);
        }
        if let Some(kind) = &self.underline_kind {
            f.underline_kind.clone_from(kind);
        }
        if let Some(color) = self.underline_color {
            f.underline_color = color;
        }
        if let Some(scale) = self.text_scale {
            f.text_scale = Some(scale.clamp(1, 600));
        }
        if let Some(kern) = self.kern {
            f.kern = Some(kern);
        }
        if let Some(hidden) = self.hidden {
            f.hidden = hidden;
        }
        if let Some(gap) = self.letter_spacing.filter(|g| g.is_finite()) {
            f.letter_spacing = (gap.clamp(-100., 100.) * 20.).round() / 20.;
        }
        if let Some(u) = self.underline {
            f.underline = u;
        }
        if let Some(s) = self.strike {
            f.strike = s;
            f.double_strike = false;
        }
        if let Some(script) = self.script {
            f.script = script;
        }
        if self.raised.is_some() || self.raised_by.is_some() {
            let raised = self.raised.unwrap_or(f.raised) + self.raised_by.unwrap_or(0.);
            if raised.is_finite() {
                // The file has half points.
                f.raised = ((raised * 2.).round() / 2.).clamp(-200., 200.);
            }
        }
        if let Some(caps) = self.caps {
            f.caps = caps;
            f.small_caps &= !caps;
        }
        if let Some(small) = self.small_caps {
            f.small_caps = small;
            f.caps &= !small;
        }
        if let Some(r) = self.rtl {
            f.rtl = r;
        }
        if let Some(ref font) = self.font {
            // Arabic text without a font of its own has that of Latin text,
            // and keeps it when only the Latin text gets another one.
            if self.cs_font.is_none() && f.cs_font.is_empty() {
                let old = [&f.font, &f.western_font];
                if let Some(old) = old.into_iter().find(|name| !name.is_empty()) {
                    f.cs_font = Arc::clone(old)
                }
            }
            f.font = Arc::clone(font);
            f.western_font = Arc::clone(font);
        }
        if let Some(ref cs) = self.cs_font {
            f.cs_font = Arc::clone(cs);
        }
        // The file has half points.
        let fits = |size: f32| {
            let size = size.is_finite().then_some(size)?;
            Some(((size * 2.).round() / 2.).clamp(crate::SIZES[0], crate::SIZES[1]))
        };
        if let Some(size) = self.latin_size.or(self.size).and_then(fits) {
            // Arabic text without a size of its own has that of Latin text.
            if self.size.is_none() && f.cs_size.is_none() {
                f.cs_size = Some(f.size.unwrap_or(DEFAULT_SIZE))
            }
            f.size = Some(size)
        }
        if let Some(size) = self.cs_size.or(self.size).and_then(fits) {
            f.cs_size = Some(size)
        }
        if let Some(by) = self.size_by {
            let latin = f.size.unwrap_or(DEFAULT_SIZE);
            f.cs_size = fits(f.cs_size.unwrap_or(latin) + by).or(f.cs_size);
            f.size = fits(latin + by).or(f.size);
        }
        if let Some(col) = self.color {
            f.color = col;
            if f.theme.as_ref().is_some_and(|t| t.color.is_some()) {
                Arc::make_mut(f.theme.get_or_insert_default()).color = None
            }
        }
        if let Some(color) = &self.theme_color {
            f.color = Some(color.color);
            Arc::make_mut(f.theme.get_or_insert_default()).color =
                Some((color.color, color.attributes()))
        }
        if let Some(b) = self.border {
            f.run_border = b
        }
        if let Some(shade) = self.shade {
            f.shade = shade;
            f.pattern = None;
            if let Some(theme) = &mut f.theme {
                Arc::make_mut(theme).shade = None
            }
        }
        if let Some(hl) = self.highlight {
            f.highlight = hl;
        }
        if let Some(ref link) = self.link {
            f.link = link.clone();
        }
    }
}

/// A single operation applied separately to each selected paragraph.
#[derive(Clone, Copy, Debug)]
pub enum TabEdit {
    Set {
        previous: Option<f32>,
        stop: nosos_text::TabStop,
    },
    Clear(f32),
    ClearAll,
}

impl TabEdit {
    fn apply(self, f: &mut Format) {
        let mut stops = f.tab_stops.as_deref().unwrap_or_default().to_vec();
        let mut clears = f.tab_clears.to_vec();
        let twips = |v: f32| (v * 20.).round() as i32;
        let remove = match self {
            Self::Set { previous, .. } => previous,
            Self::Clear(pos) => Some(pos),
            Self::ClearAll => None,
        };
        stops.retain(|s| {
            if matches!(self, Self::ClearAll)
                || remove.is_some_and(|v| twips(v) == twips(s.position))
            {
                clears.push(twips(s.position));
                false
            } else {
                true
            }
        });
        if let Self::Set { mut stop, .. } = self {
            let pos = twips(stop.position.clamp(0., 2000.));
            stop.position = pos as f32 / 20.;
            clears.retain(|&v| v != pos);
            stops.retain(|s| twips(s.position) != pos);
            stops.push(stop);
            stops.sort_by(|a, b| a.position.total_cmp(&b.position));
        }
        clears.sort_unstable();
        clears.dedup();
        f.tab_clears = clears.into();
        f.tab_stops = (!stops.is_empty()).then(|| stops.into());
    }
}

/// Partial paragraph-formatting update applied across one or more paragraph blocks.
#[derive(Clone, Debug, Default)]
pub struct ParaFormatPatch {
    pub suppress_line_numbers: Option<bool>,
    pub suppress_auto_hyphens: Option<bool>,
    pub tab: Option<TabEdit>,
    pub borders: [Option<Option<Border>>; 5],
    pub fill: Option<Option<Color>>,
    pub rtl: Option<bool>,
    pub align: Option<Arc<str>>,
    pub heading: Option<u8>,
    pub list: Option<Arc<str>>,
    pub level: Option<usize>,
    pub keep: Option<bool>,
    pub page_break: Option<bool>,
    pub indent: Option<[f32; 3]>,
    /// The indents one by one. Each leaves the others as they are, unlike
    /// `indent`.
    pub indents: Indents,
    /// Relative change at the logical start edge, in points.
    pub start_by: Option<f32>,
    pub spacing: Option<[Option<f32>; 3]>,
    /// The space above and below the paragraph, in points. Each leaves the
    /// other as it is, unlike `spacing`.
    pub before: Option<f32>,
    pub after: Option<f32>,
    pub line: Option<Pitch>,
    /// All lines of the paragraph are on one page.
    pub keep_lines: Option<bool>,
    /// The first or last line does not stand alone on a page.
    pub widow_control: Option<bool>,
}

impl ParaFormatPatch {
    pub fn is_empty(&self) -> bool {
        self.tab.is_none()
            && self.fill.is_none()
            && self.borders.iter().all(Option::is_none)
            && self.rtl.is_none()
            && self.align.is_none()
            && self.heading.is_none()
            && self.list.is_none()
            && self.level.is_none()
            && self.keep.is_none()
            && self.page_break.is_none()
            && self.indent.is_none()
            && self.indents.is_empty()
            && self.start_by.is_none()
            && self.spacing.is_none()
            && self.before.is_none()
            && self.after.is_none()
            && self.line.is_none()
            && self.suppress_line_numbers.is_none()
            && self.suppress_auto_hyphens.is_none()
            && self.keep_lines.is_none()
            && self.widow_control.is_none()
    }

    pub fn apply_to(&self, f: &mut Format) {
        if let Some(rtl) = self.rtl {
            f.bidi = Some(rtl);
            f.rtl = rtl;
        }
        if self.fill.is_some() || self.borders.iter().any(Option::is_some) {
            let frame = Arc::make_mut(f.frame.get_or_insert_default());
            if let Some(fill) = self.fill {
                frame.fill = fill;
                frame.pattern = None;
            }
            for (line, change) in frame.borders.iter_mut().zip(self.borders) {
                if let Some(value) = change {
                    *line = value
                }
            }
            if *frame == crate::Frame::default() {
                f.frame = None
            }
        }
        if let Some(ref align) = self.align {
            f.align = Arc::clone(align);
        }
        if let Some(h) = self.heading {
            // A heading stays with the text under it, as its style says.
            if f.heading != h.min(6) {
                f.keep = h > 0
            }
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
        self.indents.apply_to(f);
        if let Some(delta) = self.start_by.filter(|d| d.is_finite()) {
            let start = f.indent[0] + f.indent[2].min(0.);
            Indents {
                start: Some((start + delta).clamp(0., MAX_INDENT)),
                ..Default::default()
            }
            .apply_to(f);
            f.indent_set[0] = true;
        }
        if let Some(tab) = self.tab {
            tab.apply(f);
        }
        if let Some(sp) = self.spacing {
            let old = f.spacing;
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
                // A value that was set goes before the automatic one.
                if i < 2 && f.spacing[i] != old[i] {
                    f.auto_spacing[i] = false
                }
            }
        }
        for (side, points) in [self.before, self.after].into_iter().enumerate() {
            if let Some(points) = points {
                paragraphs::set_space(f, side, points)
            }
        }
        if let Some(line) = self.line {
            line.apply_to(f)
        }
        if let Some(on) = self.suppress_line_numbers {
            f.suppress_line_numbers = Some(on);
        }
        if let Some(on) = self.suppress_auto_hyphens {
            f.suppress_auto_hyphens = Some(on);
        }
        if let Some(on) = self.keep_lines {
            f.keep_lines = on
        }
        if let Some(on) = self.widow_control {
            f.widow_control = Some(on)
        }
    }
}

/// Block-level summary of the most recent mutation, undo, or redo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditChange {
    /// First block index affected.
    pub start_block: usize,
    /// Number of blocks that stood at `start_block` before the change.
    pub old_len: usize,
    /// Number of blocks that now stand at `start_block` after the change.
    pub new_len: usize,
}

type CellDelta = (usize, usize, Vec<Paragraph>);

type MarkerDelta = (usize, Option<(usize, usize, usize)>, String);

#[derive(Clone, Debug)]
enum UndoPayload {
    Design(Box<Document>),
    Properties(Box<crate::properties::Snapshot>),
    Blocks {
        start: usize,
        old_blocks: Vec<Block>,
        new_len: usize,
        old_sections: Option<Vec<(usize, Section)>>,
        old_text_bytes: usize,
        old_word_count: usize,
        markers: Vec<MarkerDelta>,
    },
    /// Only the paragraph streams replaced in a table with unchanged geometry.
    Cells {
        block: usize,
        old: Vec<CellDelta>,
        old_text_bytes: usize,
        old_word_count: usize,
        markers: Vec<MarkerDelta>,
    },
    /// Some paragraphs, wherever they are, without a change in their number.
    Paragraphs {
        old: Vec<(ParagraphAt, Paragraph)>,
        old_text_bytes: usize,
        old_word_count: usize,
    },
    /// The page setup, the headers and the footers.
    Pages(Box<pages::Pages>),
    /// Several changes that are one step, in the order they were made.
    Group(Vec<UndoPayload>),
}

impl UndoPayload {
    fn markers(&self) -> Option<&[MarkerDelta]> {
        match self {
            UndoPayload::Blocks { markers, .. } | UndoPayload::Cells { markers, .. } => {
                Some(markers)
            }
            UndoPayload::Properties(_)
            | UndoPayload::Design(_)
            | UndoPayload::Paragraphs { .. }
            | UndoPayload::Pages(_)
            | UndoPayload::Group(_) => None,
        }
    }

    fn approx_bytes(&self) -> usize {
        match self {
            UndoPayload::Blocks {
                old_blocks,
                old_sections,
                markers,
                ..
            } => {
                let mut total = std::mem::size_of::<UndoPayload>();
                for b in old_blocks {
                    total = total.saturating_add(approx_block_bytes(b));
                }
                if let Some(secs) = old_sections {
                    for (_, s) in secs {
                        total = total.saturating_add(approx_section_bytes(s));
                    }
                }
                for (_, _, s) in markers {
                    total = total.saturating_add(32 + s.len());
                }
                total
            }
            UndoPayload::Cells { old, markers, .. } => {
                let mut bytes = std::mem::size_of::<UndoPayload>()
                    + old.capacity() * std::mem::size_of::<CellDelta>()
                    + markers.capacity() * std::mem::size_of::<MarkerDelta>();
                for (_, _, paragraphs) in old {
                    bytes += (paragraphs.capacity() - paragraphs.len())
                        * std::mem::size_of::<Paragraph>();
                    for p in paragraphs {
                        bytes = bytes.saturating_add(approx_para_bytes(p));
                    }
                }
                markers
                    .iter()
                    .fold(bytes, |n, (_, _, label)| n.saturating_add(label.capacity()))
            }
            // At most what the document itself holds. Counted as no more than
            // half of the history, so that this step can always be undone.
            UndoPayload::Paragraphs { old, .. } => old
                .iter()
                .map(|(_, p)| approx_para_bytes(p))
                .fold(std::mem::size_of::<UndoPayload>(), usize::saturating_add)
                .min(MAX_HISTORY_BYTES / 2),
            UndoPayload::Design(doc) => approx_document_bytes(doc)
                .saturating_add(doc.origin.as_ref().map_or(0, |origin| origin.bytes().len()))
                .min(MAX_HISTORY_BYTES / 2),
            UndoPayload::Properties(state) => state.bytes(),
            UndoPayload::Pages(pages) => pages.approx_bytes(),
            UndoPayload::Group(group) => group
                .iter()
                .map(UndoPayload::approx_bytes)
                .fold(0, usize::saturating_add),
        }
    }
}

#[derive(Clone, Debug)]
struct UndoEntry {
    payload: UndoPayload,
    revision: u64,
    approx_bytes: usize,
}

#[derive(Clone, Debug)]
struct TxnState {
    revision: u64,
    next_revision: u64,
    saved_revision: u64,
    last_typing_pos: Option<DocPos>,
    last_typing_explicit_fmt: Option<Format>,
    last_change: Option<EditChange>,
    history_bytes: usize,
    undo_pushed: usize,
    undo_evicted: Vec<UndoEntry>,
    saved_redo: Option<VecDeque<UndoEntry>>,
    saved_undo: Option<VecDeque<UndoEntry>>,
    inverse: Vec<UndoPayload>,
    group: Option<Vec<UndoPayload>>,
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

/// Interactive rich-text editing session wrapping a [`Document`] with bounded
/// block-delta undo/redo history and O(touched blocks) rollback transactions.
#[derive(Clone, Debug)]
pub struct EditSession {
    doc: Document,
    text_bytes: usize,
    word_count: usize,
    revision: u64,
    next_revision: u64,
    saved_revision: u64,
    undo_stack: VecDeque<UndoEntry>,
    redo_stack: VecDeque<UndoEntry>,
    history_bytes: usize,
    last_typing_pos: Option<DocPos>,
    last_typing_explicit_fmt: Option<Format>,
    last_change: Option<EditChange>,
    txn: Option<TxnState>,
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

    /// Apply a gallery combination as one undo step. Zero keeps that category.
    pub fn apply_design(&mut self, style: u8, palette: u8, fonts: u8) -> Result<()> {
        self.ensure_editable()?;
        if [style, palette, fonts] == [0; 3] {
            return Ok(());
        }
        if self.doc.odt_origin.is_some() || [style, palette, fonts].into_iter().any(|v| v > 3) {
            return Err("unsupported document design");
        }
        // Reuse the importer for inheritance, conditional table formatting and
        // colour transforms. Commit only once the complete package reads back.
        let next = Self::from_document(crate::patch::design::apply(
            &self.doc, style, palette, fonts,
        )?);
        next.ensure_editable()?;
        if next.block_count() != self.block_count()
            || next.joined_text(true) != self.joined_text(true)
        {
            return Err("unsupported document design");
        }
        self.commit_package(next)
    }

    /// A single undo step, independent of the author's tracked-change name.
    pub fn set_properties(&mut self, properties: crate::properties::Properties) -> Result<()> {
        self.ensure_editable()?;
        if self.doc.properties_unreadable {
            return Err("invalid XML");
        }
        if self.doc.properties == properties {
            return Ok(());
        }
        self.break_typing_coalesce();
        let mut next = crate::properties::Snapshot {
            properties,
            fields: self.doc.field_properties.clone(),
            edited: true,
        };
        for key in self.doc.properties.custom.keys() {
            next.fields.remove(&key.to_lowercase());
        }
        for key in [
            "title",
            "subject",
            "keywords",
            "keyword",
            "comments",
            "description",
            "author",
            "creator",
            "initial-creator",
            "lastmodifiedby",
            "lastsavedby",
            "manager",
            "company",
            "revision",
            "totaltime",
            "editing-cycles",
            "editing-duration",
        ] {
            next.fields.remove(key);
        }
        next.properties.index(&mut next.fields);
        next.swap(&mut self.doc);
        self.record_change(UndoPayload::Properties(Box::new(next)), true);
        Ok(())
    }

    pub fn remove_personal_details(&mut self) -> Result<()> {
        let mut next = self.doc.properties.clone();
        next.remove_personal_details();
        self.set_properties(next)
    }

    pub fn controls(&self) -> Result<Vec<crate::controls::Control>> {
        crate::controls::read(&self.doc)
    }

    pub fn fill_control(&mut self, index: usize, value: &str) -> Result<()> {
        self.ensure_editable()?;
        let next = crate::controls::change(&self.doc, Some((index, value)), None)?;
        self.commit_package(Self::from_document(next))
    }

    pub fn insert_control(
        &mut self,
        kind: &str,
        title: &str,
        hint: &str,
        options: &str,
    ) -> Result<()> {
        self.ensure_editable()?;
        let next = crate::controls::change(&self.doc, None, Some((kind, title, hint, options)))?;
        self.commit_package(Self::from_document(next))
    }

    pub(crate) fn commit_package(&mut self, next: Self) -> Result<()> {
        next.ensure_editable()?;
        self.break_typing_coalesce();
        self.word_count = next.word_count;
        self.text_bytes = next.text_bytes;
        let mut doc = next.doc;
        // The change went by way of a package. The file it is saved in is
        // still the one it was.
        doc.format = self.doc.format;
        doc.text_file = self.doc.text_file.clone();
        doc.rtf_unread = self.doc.rtf_unread.clone();
        let previous = std::mem::replace(&mut self.doc, doc);
        self.record_change(UndoPayload::Design(Box::new(previous)), true);
        Ok(())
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
        let text_bytes = document_text_bytes(&doc);
        let word_count = document_word_count(&doc);
        Self {
            doc,
            text_bytes,
            word_count,
            revision: 0,
            next_revision: 1,
            saved_revision: 0,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
            history_bytes: 0,
            last_typing_pos: None,
            last_typing_explicit_fmt: None,
            last_change: None,
            txn: None,
        }
    }

    /// Fail closed if the underlying document was truncated during bounded import.
    pub fn ensure_editable(&self) -> Result<()> {
        if self.doc.incomplete() {
            return Err("cannot edit truncated document");
        }
        Ok(())
    }

    /// Cached total word count of the document, maintained incrementally in O(1).
    pub fn word_count(&self) -> usize {
        self.word_count
    }

    /// Block range touched by the latest edit, undo, or redo.
    pub fn last_change(&self) -> Option<EditChange> {
        self.last_change
    }

    /// Begin a lightweight transaction that can be rolled back in O(touched blocks)
    /// without cloning the whole document.
    pub fn begin_transaction(&mut self) {
        self.txn = Some(TxnState {
            revision: self.revision,
            next_revision: self.next_revision,
            saved_revision: self.saved_revision,
            last_typing_pos: self.last_typing_pos,
            last_typing_explicit_fmt: self.last_typing_explicit_fmt.clone(),
            last_change: self.last_change,
            history_bytes: self.history_bytes,
            undo_pushed: 0,
            undo_evicted: Vec::new(),
            saved_redo: None,
            saved_undo: None,
            inverse: Vec::new(),
            group: None,
        });
    }

    /// Commit an active transaction, discarding rollback metadata.
    pub fn commit_transaction(&mut self) {
        self.txn = None;
    }

    /// Roll back all mutations performed since [`begin_transaction`](Self::begin_transaction),
    /// restoring the document, undo stack, redo stack, and revision identically.
    pub fn rollback_transaction(&mut self) {
        let Some(txn) = self.txn.take() else {
            return;
        };
        for payload in txn.inverse.into_iter().rev() {
            let _ = apply_undo_payload(
                &mut self.doc,
                &mut self.text_bytes,
                &mut self.word_count,
                payload,
            );
        }
        // What was pushed and evicted was counted until the copy was taken, so
        // the copy still holds it. One pushed here may be among the evicted:
        // put those back before taking the pushed ones off.
        if let Some(undo) = txn.saved_undo {
            self.undo_stack = undo;
        }
        for evicted in txn.undo_evicted.into_iter().rev() {
            self.undo_stack.push_front(evicted);
        }
        for _ in 0..txn.undo_pushed {
            self.undo_stack.pop_back();
        }
        if let Some(redo) = txn.saved_redo {
            self.redo_stack = redo;
        }
        self.revision = txn.revision;
        self.next_revision = txn.next_revision;
        self.saved_revision = txn.saved_revision;
        self.last_typing_pos = txn.last_typing_pos;
        self.last_typing_explicit_fmt = txn.last_typing_explicit_fmt;
        self.last_change = txn.last_change;
        self.refresh_note_numbers();
        self.history_bytes = txn.history_bytes;
    }

    fn doc_mut(&mut self) -> &mut Document {
        &mut self.doc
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

    pub(crate) fn into_document(self) -> Document {
        self.doc
    }

    /// The format the next save is in, once the document was saved as another
    /// kind of file.
    pub fn set_format(&mut self, format: crate::DocumentFormat) {
        self.doc.format = format
    }

    /// The document belongs to an RTF file, though it was read from a copy of
    /// another kind: `rtf` is what that file holds. What is not read from it is
    /// told of again before a save ([`rtf_losses`](crate::rtf::rtf_losses)).
    pub fn belongs_to_rtf(&mut self, rtf: &[u8]) {
        if let Ok(own) = crate::rtf::read(rtf) {
            self.doc.rtf_unread = own.rtf_unread
        }
    }

    /// The document was written to a file, which has all that is in it. What
    /// was not read from the RTF file it came from is no longer there to lose.
    pub fn clear_rtf_unread(&mut self) {
        self.doc.rtf_unread.clear();
    }

    /// Open a Markdown file for editing.
    pub fn open_markdown(bytes: &[u8]) -> Result<Self> {
        Ok(Self::from_document(crate::parse_markdown(bytes)?))
    }

    /// Open a file by what it holds, and by its extension where the content
    /// does not say what it is.
    pub fn open_as(bytes: &[u8], extension: &str) -> Result<Self> {
        Ok(Self::from_document(crate::parse_as(bytes, extension)?))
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
        if self.undo_stack.is_empty() {
            return false;
        }
        if let Some(txn) = &mut self.txn {
            if txn.saved_undo.is_none() {
                txn.saved_undo = Some(self.undo_stack.clone());
            }
            if txn.saved_redo.is_none() {
                txn.saved_redo = Some(self.redo_stack.clone());
            }
        }
        let Some(prev) = self.undo_stack.pop_back() else {
            return false;
        };
        self.history_bytes = self.history_bytes.saturating_sub(prev.approx_bytes);
        let (inverse, change) = apply_undo_payload(
            &mut self.doc,
            &mut self.text_bytes,
            &mut self.word_count,
            prev.payload,
        );
        if let Some(txn) = &mut self.txn {
            txn.inverse.push(inverse.clone());
        }
        let cur_bytes = inverse.approx_bytes();
        let current = UndoEntry {
            payload: inverse,
            revision: self.revision,
            approx_bytes: cur_bytes,
        };
        self.history_bytes = self.history_bytes.saturating_add(cur_bytes);
        self.redo_stack.push_back(current);
        self.revision = prev.revision;
        self.last_typing_pos = None;
        self.last_change = change;
        self.refresh_note_numbers();
        self.trim_history();
        true
    }

    /// Redo the most recently undone editing operation.
    pub fn redo(&mut self) -> bool {
        if self.redo_stack.is_empty() {
            return false;
        }
        if let Some(txn) = &mut self.txn {
            if txn.saved_undo.is_none() {
                txn.saved_undo = Some(self.undo_stack.clone());
            }
            if txn.saved_redo.is_none() {
                txn.saved_redo = Some(self.redo_stack.clone());
            }
        }
        let Some(next) = self.redo_stack.pop_back() else {
            return false;
        };
        self.history_bytes = self.history_bytes.saturating_sub(next.approx_bytes);
        let (inverse, change) = apply_undo_payload(
            &mut self.doc,
            &mut self.text_bytes,
            &mut self.word_count,
            next.payload,
        );
        if let Some(txn) = &mut self.txn {
            txn.inverse.push(inverse.clone());
        }
        let cur_bytes = inverse.approx_bytes();
        let current = UndoEntry {
            payload: inverse,
            revision: self.revision,
            approx_bytes: cur_bytes,
        };
        self.history_bytes = self.history_bytes.saturating_add(cur_bytes);
        self.undo_stack.push_back(current);
        self.revision = next.revision;
        self.last_typing_pos = None;
        self.last_change = change;
        self.refresh_note_numbers();
        self.trim_history();
        true
    }

    fn alloc_revision(&mut self) -> u64 {
        let rev = self.next_revision;
        self.next_revision = self.next_revision.saturating_add(1);
        rev
    }

    fn clear_redo(&mut self) {
        if self.redo_stack.is_empty() {
            return;
        }
        if let Some(txn) = &mut self.txn {
            if txn.saved_redo.is_none() {
                let old = std::mem::take(&mut self.redo_stack);
                for evicted in &old {
                    self.history_bytes = self.history_bytes.saturating_sub(evicted.approx_bytes);
                }
                txn.saved_redo = Some(old);
                return;
            }
        }
        for evicted in self.redo_stack.drain(..) {
            self.history_bytes = self.history_bytes.saturating_sub(evicted.approx_bytes);
        }
    }

    fn trim_history(&mut self) {
        while self.undo_stack.len() > MAX_UNDO_STEPS {
            if let Some(evicted) = self.undo_stack.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.approx_bytes);
                if let Some(txn) = &mut self.txn {
                    if txn.saved_undo.is_none() {
                        txn.undo_evicted.push(evicted);
                    }
                }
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
                if let Some(txn) = &mut self.txn {
                    if txn.saved_undo.is_none() {
                        txn.undo_evicted.push(evicted);
                    }
                }
            } else {
                break;
            }
        }
    }

    /// Journal all selected pieces as one flat entry, before applying the
    /// history limits. The enclosing editor transaction can still roll it back.
    pub fn edit_together(&mut self, apply: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        let own = self.txn.is_none();
        if own {
            self.begin_transaction();
        }
        let grouped = self.begin_group();
        let result = apply(self);
        if grouped {
            self.end_group();
        }
        if own {
            if result.is_ok() {
                self.commit_transaction();
            } else {
                self.rollback_transaction();
            }
        }
        result
    }

    /// What changes from here to [`end_group`](Self::end_group) is one step to
    /// undo. The transaction that is open takes all of it back if it has to.
    /// False without one, and in a group that is open already.
    pub fn begin_group(&mut self) -> bool {
        match &mut self.txn {
            Some(txn) if txn.group.is_none() => txn.group = Some(Vec::new()),
            _ => return false,
        }
        self.break_typing_coalesce();
        true
    }

    pub fn end_group(&mut self) {
        if let Some(group) = self.txn.as_mut().and_then(|t| t.group.take()) {
            if !group.is_empty() {
                self.record_change(UndoPayload::Group(group), true);
            }
        }
    }

    /// Body and cell paragraphs in document order, including RTL tables.
    pub fn selection_paragraphs(&self) -> impl Iterator<Item = (ParagraphAt, &Paragraph)> {
        links::paragraphs(&self.doc)
    }

    fn record_change(&mut self, payload: UndoPayload, checkpoint: bool) {
        if let Some(group) = self.txn.as_mut().and_then(|t| t.group.as_mut()) {
            group.push(payload);
            return;
        }
        let change = change_from_payload(&payload);
        self.last_change = change;
        self.refresh_note_numbers();
        if checkpoint {
            self.clear_redo();
            let bytes = payload.approx_bytes();
            if let Some(txn) = &mut self.txn {
                txn.inverse.push(payload.clone());
            }
            if bytes <= MAX_HISTORY_BYTES {
                self.history_bytes = self.history_bytes.saturating_add(bytes);
                self.undo_stack.push_back(UndoEntry {
                    payload,
                    revision: self.revision,
                    approx_bytes: bytes,
                });
                if let Some(txn) = &mut self.txn {
                    if txn.saved_undo.is_none() {
                        txn.undo_pushed += 1;
                    }
                }
                self.trim_history();
            } else {
                if let Some(txn) = &mut self.txn {
                    if txn.saved_undo.is_none() {
                        txn.saved_undo = Some(self.undo_stack.clone());
                    }
                }
                self.undo_stack.clear();
                self.history_bytes = 0;
            }
            self.revision = self.alloc_revision();
        } else {
            self.clear_redo();
            if let Some(txn) = &mut self.txn {
                txn.inverse.push(payload);
            }
            self.revision = self.alloc_revision();
        }
    }

    /// Make one step of the last two.
    pub fn join_steps(&mut self) {
        // In a group they are one step already, and not on the stack yet.
        if self.txn.as_ref().is_some_and(|t| t.group.is_some()) {
            return;
        }
        // Neither was too large to keep, or there is nothing to join.
        if self.undo_stack.len() < 2 {
            return;
        }
        let (Some(second), Some(first)) = (self.undo_stack.pop_back(), self.undo_stack.pop_back())
        else {
            return;
        };
        self.undo_stack.push_back(UndoEntry {
            payload: UndoPayload::Group(vec![first.payload, second.payload]),
            revision: first.revision,
            approx_bytes: first.approx_bytes.saturating_add(second.approx_bytes),
        });
        if let Some(txn) = &mut self.txn {
            if txn.saved_undo.is_none() {
                txn.undo_pushed = txn.undo_pushed.saturating_sub(1)
            }
        }
        self.last_change = None;
    }

    /// Return the flat UTF-8 text of paragraph `block`, or `None` if `block` is not a paragraph.
    pub fn paragraph_text(&self, block: usize) -> Option<String> {
        match self.doc.blocks.get(block)? {
            Block::Paragraph(p) => Some(p.runs.iter().map(|r| r.text.as_str()).collect()),
            _ => None,
        }
    }

    /// Return visible plain text of the entire document joined by newlines.
    pub fn full_text(&self) -> String {
        self.joined_text(false)
    }

    // Package edits must preserve even the text omitted from plain output.
    fn joined_text(&self, include_hidden: bool) -> String {
        let mut out = String::new();
        for (i, block) in self.doc.blocks.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            match block {
                Block::Paragraph(p) => {
                    for r in p.runs.iter().filter(|r| include_hidden || !r.format.hidden) {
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
                                for r in
                                    p.runs.iter().filter(|r| include_hidden || !r.format.hidden)
                                {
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
        self.unlocked(DocRange::collapsed(pos))?;
        if self.doc.track_changes {
            return self.record_text(DocRange::collapsed(pos), text);
        }
        let clamped = self.clear_of_objects(self.clamp_pos(pos)?, true);
        let current_para_bytes = match self.doc.blocks.get(clamped.block) {
            Some(Block::Paragraph(p)) => paragraph_text_bytes(p),
            _ => return Err("position is not inside a paragraph"),
        };
        if current_para_bytes.saturating_add(text.len()) > MAX_PARAGRAPH_BYTES {
            return Err("paragraph text exceeds 128 KiB layout limit");
        }
        if self.text_bytes.saturating_add(text.len()) > MAX_DOC_BYTES {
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
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_block_bytes = block_text_bytes(&self.doc.blocks[clamped.block]);
        let old_block_words = block_word_count(&self.doc.blocks[clamped.block]);
        let old_blocks = if should_checkpoint || self.txn.is_some() {
            vec![self.doc.blocks[clamped.block].clone()]
        } else {
            Vec::new()
        };

        let Document { blocks, lists, .. } = self.doc_mut();
        let Block::Paragraph(ref mut para) = blocks[clamped.block] else {
            return Err("position is not inside a paragraph");
        };
        let first_text = !mark::has_text(&para.runs);
        let end_offset = insert_into_paragraph(para, clamped.offset, text, format);
        if first_text && mark::has_text(&para.runs) {
            mark::dress(para, lists, None)
        }
        let new_block_bytes = block_text_bytes(&self.doc.blocks[clamped.block]);
        let new_block_words = block_word_count(&self.doc.blocks[clamped.block]);
        self.text_bytes = self
            .text_bytes
            .saturating_sub(old_block_bytes)
            .saturating_add(new_block_bytes);
        self.word_count = self
            .word_count
            .saturating_sub(old_block_words)
            .saturating_add(new_block_words);
        let payload = UndoPayload::Blocks {
            start: clamped.block,
            old_blocks,
            new_len: 1,
            old_sections: None,
            old_text_bytes,
            old_word_count,
            markers: Vec::new(),
        };
        self.record_change(payload, should_checkpoint);
        self.last_change = Some(EditChange {
            start_block: clamped.block,
            old_len: 1,
            new_len: 1,
        });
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
    /// Validates everything before mutating so a rejected paste cannot delete the selection.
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
        self.unlocked(range)?;
        if self.doc.track_changes {
            return self.record_text(range, text);
        }
        let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
        let (raw_start, raw_end) = range.ordered();
        let mut start = self.clamp_pos(raw_start)?;
        let end = self.clear_of_objects(self.clamp_pos(raw_end)?, true);
        // An object is replaced whole. A caret inside one moves past it.
        start = self.clear_of_objects(start, raw_start == raw_end);
        let [start, end] = [start, end].map(|pos| self.after_mark(pos));
        // Inside a form field, lines become line breaks, or spaces where the
        // field holds one line: a paragraph break cannot be written there.
        let mut in_field = false;
        if text.contains('\n') {
            if let (Some(Block::Paragraph(head)), Some(Block::Paragraph(tail))) = (
                self.doc.blocks.get(start.block),
                self.doc.blocks.get(end.block),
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
                                (&left, &mid_right),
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
        let deletions = self.kept_deletions(start, end);
        let removed_blocks = end.block - start.block;
        let has_removal = start != end;
        let removed_bytes = if start.block == end.block {
            end.offset.saturating_sub(start.offset)
        } else {
            let start_para_bytes = match self.doc.blocks.get(start.block) {
                Some(Block::Paragraph(p)) => paragraph_text_bytes(p),
                _ => return Err("position is not inside a paragraph"),
            };
            let mut total = start_para_bytes.saturating_sub(start.offset);
            for b in &self.doc.blocks[start.block + 1..end.block] {
                total = total.saturating_add(block_text_bytes(b));
            }
            total.saturating_add(end.offset)
        };
        let tail_para_bytes = match self.doc.blocks.get(end.block) {
            Some(Block::Paragraph(p)) => paragraph_text_bytes(p),
            _ => return Err("end position is not inside a paragraph"),
        };
        let tail_bytes = tail_para_bytes.saturating_sub(end.offset);

        let net_blocks = self
            .block_count()
            .saturating_sub(removed_blocks)
            .saturating_add(breaks);
        if net_blocks > MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        if self
            .text_bytes
            .saturating_sub(removed_bytes)
            .saturating_add(text.len() - breaks)
            > MAX_DOC_BYTES
        {
            return Err("document text exceeds size limit");
        }

        if !has_removal && text.is_empty() {
            return Ok(start);
        }

        let mut listed = None;
        let (replacement_blocks, pos) = if breaks == 0 {
            if start
                .offset
                .saturating_add(text.len())
                .saturating_add(tail_bytes)
                > MAX_PARAGRAPH_BYTES
            {
                return Err("paragraph text exceeds 128 KiB layout limit");
            }
            let (mut head_fmt, mut left, mid_right) = {
                let Block::Paragraph(ref para) = self.doc.blocks[start.block] else {
                    return Err("position is not inside a paragraph");
                };
                let (left, mid_right) = split_runs(para, start.offset, has_removal);
                (para.format.clone(), left, mid_right)
            };
            let (right, tail_graphics) = {
                let Block::Paragraph(ref para) = self.doc.blocks[end.block] else {
                    return Err("end position is not inside a paragraph");
                };
                (
                    split_runs_at(para, end.offset).1,
                    para.format.graphics.clone(),
                )
            };
            let del_len: usize = deletions.iter().map(|r| r.text.len()).sum();
            let shift_after = text.len() + del_len;
            let new_text = self.mark_follows(start, end, format);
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
                head_fmt.undrawn = undrawn_in(&self.doc.blocks[start.block..=end.block]);
                let middle_graphics: Vec<crate::Graphic> = self.doc.blocks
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
                            (&left, &right),
                            &head_fmt,
                        )
                    });
                left.push(Run {
                    text: text.clone(),
                    format: inside_result(fmt, &left, &right),
                    picture: None,
                });
            }
            left.extend(deletions);
            left.extend(right);
            let mut merged = Paragraph {
                format: head_fmt,
                runs: coalesce_runs(left),
            };
            if new_text && mark::has_text(&merged.runs) {
                mark::dress(&mut merged, &self.doc.lists, None)
            }
            (
                vec![Block::Paragraph(Box::new(merged))],
                DocPos::new(start.block, start.offset + text.len()),
            )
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
            let (mut head_fmt, mut first_runs, mid_right) = {
                let Block::Paragraph(ref para) = self.doc.blocks[start.block] else {
                    return Err("position is not inside a paragraph");
                };
                let (left, mid_right) = split_runs(para, start.offset, has_removal);
                (para.format.clone(), left, mid_right)
            };
            let (mut tail_runs, tail_graphics) = {
                let Block::Paragraph(ref para) = self.doc.blocks[end.block] else {
                    return Err("end position is not inside a paragraph");
                };
                (
                    split_runs_at(para, end.offset).1,
                    para.format.graphics.clone(),
                )
            };

            // A field without a result is no text that goes to the last line.
            let at_end = tail_runs.iter().all(waits);
            if at_end && !has_removal && first.is_empty() {
                first_runs.append(&mut tail_runs)
            }
            let mut next_para_fmt = head_fmt.clone();
            next_para_fmt.page_break = false;
            next_para_fmt.graphics = None;
            let styled = at_end.then(|| self.start_style(&next_para_fmt)).flatten();
            let is_styled = styled.is_some();
            let mut styled_mark = None;
            if let Some((styled, mark)) = styled {
                next_para_fmt = styled;
                styled_mark = mark
            } else if at_end && next_para_fmt.heading > 0 && !next_para_fmt.restyled {
                // Splitting at the end of a heading starts a body paragraph.
                next_para_fmt.heading = 0;
                next_para_fmt.keep = false;
                body_mark(&mut next_para_fmt)
            }
            let middle_graphics: Vec<crate::Graphic> = if end.block > start.block + 1 {
                self.doc.blocks[start.block + 1..end.block]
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
            // Text left of the last paragraph stays in a paragraph of its own
            // kind: an item stays an item, and plain text stays plain.
            let own_tail = start.block != end.block && !at_end;
            let mut end_para_fmt = match &self.doc.blocks[end.block] {
                Block::Paragraph(para) if own_tail => para.format.clone(),
                _ => next_para_fmt.clone(),
            };
            end_para_fmt.undrawn = undrawn_in(&self.doc.blocks[start.block..=end.block]);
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
                        (&first_runs, &tail_runs),
                        &head_fmt,
                    )
                });

            let unlinked = |f: &Format, para: &Format| {
                let mut fmt = authored(f.clone(), para);
                // Never propagate an inherited hyperlink from a pending typing format
                // across a paragraph break into a new paragraph.
                fmt.link = None;
                fmt
            };
            let tail_run_fmt = match format {
                Some(f) => unlinked(f, if own_tail { &end_para_fmt } else { &head_fmt }),
                None => inherited([tail_runs.first()], (&[], &tail_runs), &end_para_fmt),
            };
            let mid_run_fmt = match format {
                Some(f) => unlinked(f, &head_fmt),
                None => inherited([], (&[], &[]), &next_para_fmt),
            };

            // Each line pasted into a list is an item of it, as with Enter.
            let mark = first_runs.iter().find(|r| r.format.generated_marker);
            let mark = if is_styled {
                styled_mark
            } else {
                mark.cloned()
            };
            let end_mark = match &self.doc.blocks[end.block] {
                Block::Paragraph(para) if own_tail => {
                    para.runs.iter().find(|r| r.format.generated_marker)
                }
                _ => mark.as_ref(),
            };
            let end_mark = end_mark.cloned();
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
            for (i, block) in new_blocks.iter_mut().enumerate().skip(1) {
                let mark = if i == breaks { &end_mark } else { &mark };
                if let (Some(mark), Block::Paragraph(para)) = (mark, block) {
                    shift_graphics(para, 0, mark.text.len());
                    para.runs.insert(0, mark.clone());
                    listed = Some(para.format.list.clone())
                }
            }
            // The first text of an item gives its mark a look, on each line.
            if self.mark_follows(start, end, format) {
                let lines = new_blocks.len() - usize::from(own_tail);
                for block in &mut new_blocks[..lines] {
                    if let Block::Paragraph(para) = block {
                        if mark::has_text(&para.runs) {
                            mark::dress(para, &self.doc.lists, None)
                        }
                    }
                }
            }
            (new_blocks, DocPos::new(start.block + breaks, last.len()))
        };

        self.splice_selection(start, end, replacement_blocks, pos, listed, Vec::new())
    }

    fn splice_selection(
        &mut self,
        start: DocPos,
        end: DocPos,
        mut replacement_blocks: Vec<Block>,
        mut pos: DocPos,
        listed: Option<Arc<str>>,
        mut lists: Vec<Arc<str>>,
    ) -> Result<DocPos> {
        let removed_blocks = end.block - start.block;
        let breaks = replacement_blocks.len() - 1;
        if removed_blocks > 0 || !lists.is_empty() || self.mark_at(start.block) != 0 {
            lists.extend(lists_of(&self.doc.blocks[start.block..=end.block]));
        }
        let new_len = replacement_blocks.len();
        let old = &self.doc.blocks[start.block..=end.block];
        let tail = match old.last() {
            Some(Block::Paragraph(p)) => paragraph_text_bytes(p).saturating_sub(end.offset),
            _ => 0,
        };
        let after = match replacement_blocks.last() {
            Some(Block::Paragraph(p)) => paragraph_text_bytes(p).saturating_sub(tail),
            _ => 0,
        };
        let (left, right) = rebase_anchors(old, start.offset, end.offset, after, breaks > 0);
        for (i, b) in replacement_blocks.iter_mut().enumerate() {
            if let Block::Paragraph(p) = b {
                p.format.anchors = if i == 0 {
                    left.clone()
                } else if i == breaks {
                    right.clone()
                } else {
                    None
                };
            }
        }
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_range_bytes = blocks_text_bytes(&self.doc.blocks[start.block..=end.block]);
        let old_range_words = blocks_word_count(&self.doc.blocks[start.block..=end.block]);
        let new_range_bytes = blocks_text_bytes(&replacement_blocks);
        let new_range_words = blocks_word_count(&replacement_blocks);
        let sections_changed = (removed_blocks > 0 || breaks > 0) && !self.doc.sections.is_empty();
        let old_sections = sections_changed.then(|| self.doc.sections.clone());
        let old_blocks: Vec<Block> = self
            .doc
            .blocks
            .splice(start.block..=end.block, replacement_blocks)
            .collect();
        if removed_blocks > 0 {
            rebase_sections_remove(&mut self.doc.sections, start.block + 1, removed_blocks);
        }
        if breaks > 0 {
            rebase_sections_insert(&mut self.doc.sections, start.block + 1, breaks);
        }
        self.text_bytes = self
            .text_bytes
            .saturating_sub(old_range_bytes)
            .saturating_add(new_range_bytes);
        self.word_count = self
            .word_count
            .saturating_sub(old_range_words)
            .saturating_add(new_range_words);
        self.last_typing_pos = None;
        let mut markers = Vec::new();
        let added = listed.is_some();
        lists.extend(listed);
        if !lists.is_empty() {
            let new = start.block..start.block + new_len;
            let before = if added { 0 } else { self.mark_at(pos.block) };
            markers = relabel_list_markers(self.doc_mut(), &lists, new);
            pos.offset = pos.offset - before + self.mark_at(pos.block);
            self.text_bytes = document_text_bytes(&self.doc);
            self.word_count = document_word_count(&self.doc);
        }
        self.record_change(
            UndoPayload::Blocks {
                start: start.block,
                old_blocks,
                new_len,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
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
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_sections = (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
        self.last_typing_pos = None;
        let rtl = self.rtl_beside(block);
        let mut p = Paragraph::default();
        p.format.bidi = Some(rtl);
        p.format.rtl = rtl;
        self.doc_mut()
            .blocks
            .insert(block + 1, Block::Paragraph(Box::new(p)));
        rebase_sections_insert(&mut self.doc_mut().sections, block + 1, 1);
        self.record_change(
            UndoPayload::Blocks {
                start: block + 1,
                old_blocks: Vec::new(),
                new_len: 1,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers: Vec::new(),
            },
            true,
        );
        Ok(DocPos::new(block + 1, 0))
    }

    /// Delete all text and intermediate blocks spanned by `range`, returning the collapsed caret.
    pub fn delete_range(&mut self, range: DocRange) -> Result<DocPos> {
        self.delete_between(range, false)
    }

    /// Delete words of one paragraph that nobody selected. A drawing between
    /// them stays, at the place where they were.
    pub fn delete_words(&mut self, range: DocRange) -> Result<DocPos> {
        self.delete_between(range, true)
    }

    fn delete_between(&mut self, range: DocRange, keep_drawings: bool) -> Result<DocPos> {
        self.ensure_editable()?;
        if !range.is_collapsed() {
            self.unlocked(range)?;
            if self.doc.track_changes {
                return self.record_text(range, "");
            }
        }
        let (raw_start, raw_end) = range.ordered();
        if raw_start == raw_end {
            return self.clamp_pos(raw_start);
        }
        let start = self.clear_of_objects(self.clamp_pos(raw_start)?, false);
        let end = self.clear_of_objects(self.clamp_pos(raw_end)?, true);
        let [mut start, end] = [start, end].map(|pos| self.after_mark(pos));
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
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_blocks = self.doc.blocks[start.block..=end.block].to_vec();
        let old_range_bytes = blocks_text_bytes(&old_blocks);
        let old_range_words = blocks_word_count(&old_blocks);
        let old_sections = (start.block != end.block && !self.doc.sections.is_empty())
            .then(|| self.doc.sections.clone());
        self.last_typing_pos = None;

        if start.block == end.block {
            let Block::Paragraph(ref mut para) = self.doc_mut().blocks[start.block] else {
                return Err("position is not inside a paragraph");
            };
            let del_len = deletions.iter().map(|r| r.text.len()).sum::<usize>();
            cut_graphics(para, start.offset..end.offset, del_len, keep_drawings);
            delete_in_paragraph(para, start.offset, end.offset, deletions);
            let new_bytes = block_text_bytes(&self.doc.blocks[start.block]);
            let new_words = block_word_count(&self.doc.blocks[start.block]);
            self.text_bytes = self
                .text_bytes
                .saturating_sub(old_range_bytes)
                .saturating_add(new_bytes);
            self.word_count = self
                .word_count
                .saturating_sub(old_range_words)
                .saturating_add(new_words);
            self.record_change(
                UndoPayload::Blocks {
                    start: start.block,
                    old_blocks,
                    new_len: 1,
                    old_sections: None,
                    old_text_bytes,
                    old_word_count,
                    markers: Vec::new(),
                },
                true,
            );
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
        let new_text = self.mark_follows(start, end, None);
        let undrawn = undrawn_in(&self.doc.blocks[start.block..=end.block]);
        let (anchors, _) = rebase_anchors(
            &self.doc.blocks[start.block..=end.block],
            start.offset,
            end.offset,
            start.offset,
            false,
        );
        {
            let Document { blocks, lists, .. } = self.doc_mut();
            let Block::Paragraph(ref mut p_start) = blocks[start.block] else {
                return Err("start position is not inside a paragraph");
            };
            p_start.format.undrawn = undrawn;
            p_start.format.anchors = anchors;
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
            let (mut left, _) = split_runs(p_start, start.offset, true);
            left.extend(deletions);
            left.extend(tail_runs);
            p_start.runs = coalesce_runs(left);
            if new_text && mark::has_text(&p_start.runs) {
                mark::dress(p_start, lists, None)
            }
        }
        let remove_start = start.block + 1;
        let remove_count = end.block - start.block;
        self.doc_mut().blocks.drain(remove_start..=end.block);
        rebase_sections_remove(&mut self.doc_mut().sections, remove_start, remove_count);
        let new_bytes = block_text_bytes(&self.doc.blocks[start.block]);
        let new_words = block_word_count(&self.doc.blocks[start.block]);
        self.text_bytes = self
            .text_bytes
            .saturating_sub(old_range_bytes)
            .saturating_add(new_bytes);
        self.word_count = self
            .word_count
            .saturating_sub(old_range_words)
            .saturating_add(new_words);
        // The items after the ones that went count on from here.
        let mut markers = Vec::new();
        let lists = lists_of(&old_blocks);
        if !lists.is_empty() {
            let before = self.mark_at(start.block);
            let new = start.block..start.block + 1;
            markers = relabel_list_markers(self.doc_mut(), &lists, new);
            start.offset = start.offset - before + self.mark_at(start.block);
            self.text_bytes = document_text_bytes(&self.doc);
            self.word_count = document_word_count(&self.doc);
        }
        self.record_change(
            UndoPayload::Blocks {
                start: start.block,
                old_blocks,
                new_len: 1,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
        Ok(start)
    }

    /// Whether the mark of the item at `start` takes the look of the text that
    /// comes in place of what is between these places: the first text it has,
    /// that of another paragraph, or text in a format chosen for it, where no
    /// text of its own stays.
    fn mark_follows(&self, start: DocPos, end: DocPos, format: Option<&Format>) -> bool {
        let Some(Block::Paragraph(para)) = self.doc.blocks.get(start.block) else {
            return false;
        };
        let (left, rest) = split_runs_at(para, start.offset);
        let joined = start.block != end.block;
        let stays =
            mark::has_text(&left) || !joined && mark::has_text(&split_runs_at(para, end.offset).1);
        !stays && (joined || format.is_some() || !mark::has_text(&rest))
    }

    /// How long the number or bullet at the start of a paragraph is.
    fn mark_at(&self, block: usize) -> usize {
        match self.doc.blocks.get(block) {
            Some(Block::Paragraph(p)) => marker_len(p),
            _ => 0,
        }
    }

    /// The same place, or the start of the text where it is in the number of a
    /// list: that belongs to the paragraph and not to its text.
    fn after_mark(&self, pos: DocPos) -> DocPos {
        DocPos::new(pos.block, pos.offset.max(self.mark_at(pos.block)))
    }

    /// Split the paragraph at `pos` into two paragraphs (Enter key), returning the start of the new paragraph.
    pub fn split_paragraph(&mut self, pos: DocPos) -> Result<DocPos> {
        self.ensure_editable()?;
        self.unlocked(DocRange::collapsed(pos))?;
        if self.doc.track_changes {
            return self.record_break(pos, true);
        }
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
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_blocks = vec![self.doc.blocks[clamped.block].clone()];
        let old_range_bytes = blocks_text_bytes(&old_blocks);
        let old_range_words = blocks_word_count(&old_blocks);
        let old_sections = (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
        self.last_typing_pos = None;
        // A style says which one comes after it.
        let styled = match &self.doc.blocks[clamped.block] {
            Block::Paragraph(p) => {
                let marker = marker_len(p);
                let rest = split_runs_at(p, clamped.offset.max(marker)).1;
                rest.iter().all(waits).then(|| p.format.clone())
            }
            _ => None,
        };
        let styled = styled.and_then(|format| self.start_style(&format));

        let (new_para, list) = {
            let Block::Paragraph(ref mut para) = self.doc_mut().blocks[clamped.block] else {
                return Err("position is not inside a paragraph");
            };
            // The marker is not text: a split inside it splits after it.
            let marker = marker_len(para);
            clamped.offset = clamped.offset.max(marker);
            let (mut left, mut right) = split_runs_at(para, clamped.offset);
            // A field without a result at the end stays in its paragraph.
            if right.iter().all(waits) {
                left.append(&mut right)
            }
            let at_end = right.is_empty();
            para.runs = coalesce_runs(left);
            let mut next_fmt = para.format.clone();
            if at_end
                && clamped.offset == 3
                && marker == 0
                && para.runs.iter().all(|r| {
                    r.picture.is_none()
                        && r.format.equation.is_none()
                        && r.format.link.is_none()
                        && !waits(r)
                })
            {
                let text: String = para.runs.iter().map(|r| r.text.as_str()).collect();
                if matches!(text.as_str(), "---" | "===") {
                    para.runs.clear();
                    let frame = Arc::make_mut(para.format.frame.get_or_insert_default());
                    frame.borders[2] = Some(Border {
                        style: if text == "===" {
                            BorderStyle::Double
                        } else {
                            BorderStyle::Single
                        },
                        width: 0.75,
                        space: 1.,
                        color: [0; 3],
                    });
                }
            }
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
            let is_styled = styled.is_some();
            let mut styled_mark = None;
            if let Some((styled, mark)) = styled {
                styled_mark = mark;
                let graphics = next_fmt.graphics.take();
                next_fmt = styled;
                next_fmt.page_break = false;
                next_fmt.graphics = graphics
            } else if at_end && next_fmt.heading > 0 && !next_fmt.restyled {
                // Pressing Enter at the end of a heading starts a body paragraph.
                next_fmt.heading = 0;
                next_fmt.keep = false;
                body_mark(&mut next_fmt)
            }
            let mut runs = coalesce_runs(right);
            // Enter in a list item starts the next item, numbered, as in Word.
            let goes_on = !is_styled && marker > 0 && next_fmt.list == para.format.list;
            let mut list = goes_on.then(|| para.format.list.clone());
            if let Some(mark) = styled_mark {
                // The style that comes after numbers its paragraphs.
                list = Some(next_fmt.list.clone());
                runs.insert(0, mark)
            } else if list.is_some() {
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
            let prefix: usize = runs
                .iter()
                .take_while(|r| r.format.generated_marker)
                .map(|r| r.text.len())
                .sum();
            let mut moved = vec![];
            next_fmt.anchors = None;
            // The end of the paragraph, and what happened to it, is in the
            // second half now.
            next_fmt.mark_revision = para.format.mark_revision.take();
            if let Some(marks) = para.format.anchors.as_mut() {
                Arc::make_mut(marks).retain(|m| {
                    if m.offset < clamped.offset
                        || (m.offset == clamped.offset && m.start.is_some())
                    {
                        return true;
                    }
                    let mut m = m.clone();
                    m.offset = m.offset - clamped.offset + prefix;
                    moved.push(m);
                    false
                });
                if !moved.is_empty() {
                    next_fmt.anchors = Some(Arc::new(moved));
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
        let mut markers = Vec::new();
        if let Some(list) = list {
            markers =
                relabel_list_markers(self.doc_mut(), &[list], clamped.block..clamped.block + 2);
            if let Block::Paragraph(ref para) = self.doc.blocks[next_block] {
                offset = marker_len(para);
            }
        }
        let new_range_bytes = blocks_text_bytes(&self.doc.blocks[clamped.block..clamped.block + 2]);
        let new_range_words = blocks_word_count(&self.doc.blocks[clamped.block..clamped.block + 2]);
        self.text_bytes = self
            .text_bytes
            .saturating_sub(old_range_bytes)
            .saturating_add(new_range_bytes);
        self.word_count = self
            .word_count
            .saturating_sub(old_range_words)
            .saturating_add(new_range_words);
        if !markers.is_empty() {
            self.text_bytes = document_text_bytes(&self.doc);
            self.word_count = document_word_count(&self.doc);
        }
        self.record_change(
            UndoPayload::Blocks {
                start: clamped.block,
                old_blocks,
                new_len: 2,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
        Ok(DocPos::new(next_block, offset))
    }

    /// Merge paragraph `block` onto the end of paragraph `block - 1` (Backspace at paragraph start).
    pub fn merge_with_previous(&mut self, block: usize) -> Result<DocPos> {
        self.ensure_editable()?;
        if block == 0 || block >= self.doc.blocks.len() {
            return Err("no previous block to merge with");
        }
        if let [Block::Paragraph(prev), Block::Paragraph(cur)] = &self.doc.blocks[block - 1..=block]
        {
            if prev.format.control_locked || cur.format.control_locked {
                return Err(locks::LOCKED);
            }
        }
        if self.doc.track_changes {
            let at = self
                .paragraph_text(block - 1)
                .ok_or("block index out of bounds")?
                .len();
            return self.record_break(DocPos::new(block - 1, at), false);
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
                let old_text_bytes = self.text_bytes;
                let old_word_count = self.word_count;
                let old_sections =
                    (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
                self.last_typing_pos = None;
                let removed = self.doc_mut().blocks.remove(block - 1);
                rebase_sections_remove(&mut self.doc_mut().sections, block - 1, 1);
                self.record_change(
                    UndoPayload::Blocks {
                        start: block - 1,
                        old_blocks: vec![removed],
                        new_len: 0,
                        old_sections,
                        old_text_bytes,
                        old_word_count,
                        markers: Vec::new(),
                    },
                    true,
                );
                return Ok(DocPos::new(block - 1, 0));
            }
            _ => return Err("adjacent block is not mergeable"),
        }
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_blocks = self.doc.blocks[block - 1..=block].to_vec();
        let old_range_bytes = blocks_text_bytes(&old_blocks);
        let old_range_words = blocks_word_count(&old_blocks);
        let old_sections = (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
        self.last_typing_pos = None;

        let Block::Paragraph(removed) = self.doc_mut().blocks.remove(block) else {
            return Err("target block is not a paragraph");
        };
        rebase_sections_remove(&mut self.doc_mut().sections, block, 1);
        let Document {
            blocks,
            lists: styles,
            ..
        } = self.doc_mut();
        let Block::Paragraph(ref mut prev) = blocks[block - 1] else {
            return Err("previous block is not a paragraph");
        };
        let first_text = !mark::has_text(&prev.runs);
        // Without the number: the item can have another one after this.
        let mut join_offset = paragraph_text_bytes(prev) - marker_len(prev);
        // The joined paragraph's marker goes with it: its text is the item's now.
        let lists = [prev.format.list.clone(), removed.format.list.clone()];
        if let Some(marks) = &removed.format.anchors {
            let base = paragraph_text_bytes(prev);
            let skip = marker_len(&removed);
            Arc::make_mut(prev.format.anchors.get_or_insert_with(Default::default)).extend(
                marks.iter().cloned().map(|mut m| {
                    m.offset = base + m.offset.saturating_sub(skip);
                    m
                }),
            );
        }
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
        prev.format.fields_out = removed.format.fields_out.clone();
        prev.format.mark_revision = removed.format.mark_revision.clone();
        prev.format.undrawn |= removed.format.undrawn;
        prev.runs.extend(
            removed
                .runs
                .into_iter()
                .filter(|r| !r.format.generated_marker),
        );
        prev.runs = coalesce_runs(std::mem::take(&mut prev.runs));
        if first_text && mark::has_text(&prev.runs) {
            mark::dress(prev, styles, None)
        }
        // Items after it count one fewer.
        let markers = relabel_list_markers(self.doc_mut(), &lists, block - 1..block);
        if let Block::Paragraph(prev) = &self.doc.blocks[block - 1] {
            join_offset += marker_len(prev)
        }
        let new_bytes = block_text_bytes(&self.doc.blocks[block - 1]);
        let new_words = block_word_count(&self.doc.blocks[block - 1]);
        self.text_bytes = self
            .text_bytes
            .saturating_sub(old_range_bytes)
            .saturating_add(new_bytes);
        self.word_count = self
            .word_count
            .saturating_sub(old_range_words)
            .saturating_add(new_words);
        if !markers.is_empty() {
            self.text_bytes = document_text_bytes(&self.doc);
            self.word_count = document_word_count(&self.doc);
        }
        self.record_change(
            UndoPayload::Blocks {
                start: block - 1,
                old_blocks,
                new_len: 1,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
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
        if self.doc.track_changes && self.doc.reviewed_as_odt() {
            return crate::patch::odt_review::format(
                self,
                DocRange::new(start, end),
                Some(patch),
                None,
            );
        }
        if self.doc.track_changes && !self.doc.reviewed_as_odt() {
            return self.record_format(start.block, end.block, false, |e| {
                e.apply_run_format(range, patch)
            });
        }
        if patch.proofing.is_some() {
            tracing::debug!("apply text language");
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
            let marked = mark::has_text(&para.runs);
            for r in &mid {
                if marked && r.format.generated_marker {
                    continue;
                }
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
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_blocks = self.doc.blocks[start.block..=end.block].to_vec();
        self.last_typing_pos = None;
        self.last_typing_explicit_fmt = None;

        let Document { blocks, lists, .. } = self.doc_mut();
        for (b_idx, block) in blocks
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
            // The mark of an item follows its text, if it has any.
            let marked = mark::has_text(&para.runs);
            for r in &mut mid {
                if !(marked && r.format.generated_marker) {
                    patch.apply_to(&mut r.format);
                }
            }
            let mut rebuilt = left;
            rebuilt.extend(mid);
            rebuilt.extend(right);
            tmp.runs.clear();
            para.runs = coalesce_runs(rebuilt);
            mark::dress(para, lists, Some(patch));
        }
        self.record_change(
            UndoPayload::Blocks {
                start: start.block,
                old_blocks,
                new_len: end.block - start.block + 1,
                old_sections: None,
                old_text_bytes,
                old_word_count,
                markers: Vec::new(),
            },
            true,
        );
        Ok(())
    }

    /// The direction of what is added beside a block. Few Arabic documents
    /// say theirs of the section itself, so the block counts too.
    fn rtl_beside(&self, block: usize) -> bool {
        let section = self.section_rtl_at(block);
        let own = match self.doc.blocks.get(block) {
            Some(Block::Paragraph(p)) => p.format.bidi == Some(true),
            Some(Block::Table(rows)) => rows.iter().flatten().next().is_some_and(|c| c.mirrored),
            _ => false,
        };
        tracing::debug!(section, own, "direction of what is added");
        section || own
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
        if self.doc.track_changes && self.doc.reviewed_as_odt() && !patch.is_empty() {
            return crate::patch::odt_review::format(
                self,
                DocRange::new(DocPos::new(lo, 0), DocPos::new(hi, 0)),
                None,
                Some(patch),
            );
        }
        if self.doc.track_changes && !self.doc.reviewed_as_odt() {
            return self.record_format(lo, hi, true, |e| e.apply_paragraph_format(lo, hi, patch));
        }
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
                if paragraphs::looks(&after) != paragraphs::looks(&para.format) {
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
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_blocks = self.doc.blocks[lo..=hi].to_vec();
        let old_range_bytes = blocks_text_bytes(&old_blocks);
        let old_range_words = blocks_word_count(&old_blocks);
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

        let Document {
            blocks,
            lists: styles,
            ..
        } = self.doc_mut();
        for block in &mut blocks[lo..=hi] {
            if let Block::Paragraph(ref mut para) = block {
                patch.apply_to(&mut para.format);
                if patch.heading.is_some() {
                    mark::plain(para, styles)
                }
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
        let mut markers = Vec::new();
        if !lists.is_empty() {
            markers = relabel_list_markers(self.doc_mut(), &lists, lo..hi + 1);
        }
        let new_range_bytes = blocks_text_bytes(&self.doc.blocks[lo..=hi]);
        let new_range_words = blocks_word_count(&self.doc.blocks[lo..=hi]);
        self.text_bytes = self
            .text_bytes
            .saturating_sub(old_range_bytes)
            .saturating_add(new_range_bytes);
        self.word_count = self
            .word_count
            .saturating_sub(old_range_words)
            .saturating_add(new_range_words);
        if !markers.is_empty() {
            self.text_bytes = document_text_bytes(&self.doc);
            self.word_count = document_word_count(&self.doc);
        }
        self.record_change(
            UndoPayload::Blocks {
                start: lo,
                old_blocks,
                new_len: hi - lo + 1,
                old_sections: None,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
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
        self.unlocked_between(after_block + 1)?;
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_sections = (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
        self.last_typing_pos = None;

        let rtl = self.rtl_beside(after_block);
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
        self.record_change(
            UndoPayload::Blocks {
                start: insert_at,
                old_blocks: Vec::new(),
                new_len: 2,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers: Vec::new(),
            },
            true,
        );
        Ok(insert_at + 1)
    }

    /// Insert a new table with `rows` × `cols` empty cells after `after_block`, returning its block index.
    pub fn insert_table(&mut self, after_block: usize, rows: usize, cols: usize) -> Result<usize> {
        self.ensure_editable()?;
        if rows == 0
            || cols == 0
            || rows > MAX_TABLE_ROWS
            || cols > MAX_TABLE_COLS
            || rows * cols > MAX_NEW_CELLS
        {
            return Err("invalid table dimensions");
        }
        if after_block >= self.doc.blocks.len() {
            return Err("block index out of bounds");
        }
        let idx = after_block + 1;
        self.unlocked_between(idx)?;
        let before = matches!(self.doc.blocks[after_block], Block::Table(_));
        let after = matches!(self.doc.blocks.get(idx), Some(Block::Table(_)));
        let count = 1 + usize::from(before) + usize::from(after);
        if self.doc.blocks.len().saturating_add(count) > MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        let old_sections = (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
        self.last_typing_pos = None;

        let rtl = self.rtl_beside(after_block);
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
                    sides: [Some(Border {
                        color: [180, 180, 180],
                        width: 0.5,
                        space: 0.,
                        style: BorderStyle::Single,
                    }); 4],
                    paragraphs: vec![Paragraph {
                        format: pf,
                        runs: Vec::new(),
                    }],
                    ..Cell::default()
                });
            }
            table_rows.push(row);
        }
        // Word joins adjacent tables unless a paragraph separates them.
        let separator = || {
            let mut p = Paragraph::default();
            p.format.bidi = rtl.then_some(true);
            p.format.rtl = rtl;
            Block::Paragraph(Box::new(p))
        };
        let blocks = before
            .then(separator)
            .into_iter()
            .chain([Block::Table(table_rows)])
            .chain(after.then(separator));
        let doc = self.doc_mut();
        doc.blocks.splice(idx..idx, blocks);
        rebase_sections_insert(&mut doc.sections, idx, count);
        self.record_change(
            UndoPayload::Blocks {
                start: idx,
                old_blocks: Vec::new(),
                new_len: count,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers: Vec::new(),
            },
            true,
        );
        Ok(idx + usize::from(before))
    }

    /// Replace the text of cell `(row, col)` inside table block `block`.
    pub fn set_cell_text(
        &mut self,
        block: usize,
        row: usize,
        col: usize,
        text: &str,
    ) -> Result<()> {
        self.set_cell_text_as(block, row, col, text, None)
    }

    /// The same, with a format for what is new: where the two texts differ.
    pub fn set_cell_text_as(
        &mut self,
        block: usize,
        row: usize,
        col: usize,
        text: &str,
        format: Option<&Format>,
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
                    if cell.paragraphs.iter().any(locks::is_locked) {
                        return Err(locks::LOCKED);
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
        let next_doc_bytes = self
            .text_bytes
            .saturating_sub(old_cell_bytes)
            .saturating_add(text.len());
        if next_doc_bytes > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        let old_text_bytes = self.text_bytes;
        let old_word_count = self.word_count;
        self.last_typing_pos = None;

        let Block::Table(rows) = &mut self.doc_mut().blocks[block] else {
            return Err("table cell out of bounds");
        };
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
                && p.runs.iter().any(|r| !r.text.is_empty() || waits(r))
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
            let inserted = &text[prefix..text.len() - (old.len() - end)];
            let (mut left, mid_right) = split_runs(para, prefix, prefix != end);
            let (_, right) = split_runs_at(para, end);
            if !inserted.is_empty() {
                let mut run_fmt = inherited(
                    [
                        (prefix != end).then(|| mid_right.first()).flatten(),
                        left.last(),
                        mid_right.first(),
                        right.first(),
                    ],
                    (&left, &right),
                    &fmt,
                );
                if let Some(f) = format {
                    run_fmt = authored(f.clone(), &fmt)
                } else if prefix == end {
                    run_fmt = outside_link(run_fmt, &left, &right, &fmt)
                }
                left.push(Run {
                    text: inserted.to_string(),
                    format: run_fmt,
                    picture: None,
                });
            }
            left.extend(right);
            coalesce_runs(left)
        } else {
            let run_fmt = authored(format.unwrap_or(&fmt).clone(), &fmt);
            vec![Run {
                text: text.to_string(),
                format: run_fmt,
                picture: None,
            }]
        };
        let edited = Paragraph { format: fmt, runs };
        let new_words = paragraph_word_count(&edited);
        let previous = std::mem::replace(&mut cell.paragraphs, vec![edited]);
        let old_words: usize = previous.iter().map(paragraph_word_count).sum();
        let old = vec![(row, col, previous)];
        self.text_bytes = next_doc_bytes;
        self.word_count = old_word_count
            .saturating_sub(old_words)
            .saturating_add(new_words);
        self.record_change(
            UndoPayload::Cells {
                block,
                old,
                old_text_bytes,
                old_word_count,
                markers: Vec::new(),
            },
            true,
        );
        Ok(())
    }

    /// A link around a form field is written around all of the field, so a
    /// link change is refused where it covers part of one. So is a tracked
    /// change around a field, and the link goes around that.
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
                if f.control != 0 && (f.control_in_link || f.change.is_some()) {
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
        DocPos::new(pos.block, cells::clear_of_objects(para, pos.offset, end))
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
            let goes = block == start.block && start != end;
            let (_, rest) = split_runs(para, from, goes);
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

fn paragraph_word_count(p: &Paragraph) -> usize {
    let mut words = 0usize;
    let mut in_word = false;
    // The mark of a list item is not a word, as in Word.
    for r in p.runs.iter().filter(|r| !r.format.generated_marker) {
        for ch in r.text.chars() {
            if ch.is_whitespace() {
                in_word = false;
            } else if !in_word {
                words += 1;
                in_word = true;
            }
        }
    }
    words
}

fn block_text_bytes(b: &Block) -> usize {
    match b {
        Block::Paragraph(p) => paragraph_text_bytes(p),
        Block::Table(rows) => rows
            .iter()
            .flat_map(|r| r.iter())
            .flat_map(|c| c.paragraphs.iter())
            .map(paragraph_text_bytes)
            .fold(0usize, usize::saturating_add),
        Block::Break => 0,
    }
}

fn blocks_text_bytes(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(block_text_bytes)
        .fold(0usize, usize::saturating_add)
}

fn block_word_count(b: &Block) -> usize {
    match b {
        Block::Paragraph(p) => paragraph_word_count(p),
        Block::Table(rows) => rows
            .iter()
            .flat_map(|r| r.iter())
            .flat_map(|c| c.paragraphs.iter())
            .map(paragraph_word_count)
            .fold(0usize, usize::saturating_add),
        Block::Break => 0,
    }
}

fn blocks_word_count(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(block_word_count)
        .fold(0usize, usize::saturating_add)
}

fn document_text_bytes(doc: &Document) -> usize {
    blocks_text_bytes(&doc.blocks)
}

fn document_word_count(doc: &Document) -> usize {
    blocks_word_count(&doc.blocks)
}

fn approx_block_bytes(b: &Block) -> usize {
    let mut total = std::mem::size_of::<Block>();
    match b {
        Block::Paragraph(p) => total = total.saturating_add(approx_para_bytes(p)),
        Block::Table(rows) => {
            total =
                total.saturating_add(rows.len().saturating_mul(std::mem::size_of::<Vec<Cell>>()));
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
    total
}

fn change_from_payload(payload: &UndoPayload) -> Option<EditChange> {
    Some(match payload {
        // Every page can look different after it.
        UndoPayload::Design(_)
        | UndoPayload::Properties(_)
        | UndoPayload::Pages(_)
        | UndoPayload::Group(_) => return None,
        UndoPayload::Paragraphs { old, .. } => replace::paragraphs_change(old),
        UndoPayload::Cells { block, markers, .. } => {
            let mut start = *block;
            let mut end = *block;
            for (at, _, _) in markers {
                start = start.min(*at);
                end = end.max(*at);
            }
            EditChange {
                start_block: start,
                old_len: end + 1 - start,
                new_len: end + 1 - start,
            }
        }
        UndoPayload::Blocks {
            start,
            old_blocks,
            new_len,
            markers,
            ..
        } => {
            let mut s = *start;
            let mut old_l = old_blocks.len();
            let mut new_l = *new_len;
            if !markers.is_empty() {
                let min_m = markers.iter().map(|(b, _, _)| *b).min().unwrap_or(s);
                let max_m = markers.iter().map(|(b, _, _)| *b).max().unwrap_or(s);
                let end_new = (s + new_l).max(max_m + 1);
                let new_start = s.min(min_m);
                let shift_left = s - new_start;
                let shift_right = end_new.saturating_sub(s + new_l);
                s = new_start;
                old_l += shift_left + shift_right;
                new_l += shift_left + shift_right;
            }
            EditChange {
                start_block: s,
                old_len: old_l,
                new_len: new_l,
            }
        }
    })
}

fn apply_undo_payload(
    doc: &mut Document,
    text_bytes: &mut usize,
    word_count: &mut usize,
    payload: UndoPayload,
) -> (UndoPayload, Option<EditChange>) {
    match payload {
        UndoPayload::Properties(mut previous) => {
            previous.swap(doc);
            (UndoPayload::Properties(previous), None)
        }
        UndoPayload::Design(mut previous) => {
            std::mem::swap(doc, &mut *previous);
            // A save in another format is not taken back with the text.
            doc.format = previous.format;
            doc.text_file = previous.text_file.clone();
            doc.rtf_unread = previous.rtf_unread.clone();
            *text_bytes = document_text_bytes(doc);
            *word_count = document_word_count(doc);
            (UndoPayload::Design(previous), None)
        }
        UndoPayload::Pages(mut pages) => {
            pages.swap(doc);
            (UndoPayload::Pages(pages), None)
        }
        UndoPayload::Group(group) => {
            let undone = group.into_iter().rev();
            let inverse = undone
                .map(|payload| apply_undo_payload(doc, text_bytes, word_count, payload).0)
                .collect();
            (UndoPayload::Group(inverse), None)
        }
        UndoPayload::Cells {
            block,
            mut old,
            old_text_bytes,
            old_word_count,
            mut markers,
        } => {
            if let Block::Table(rows) = &mut doc.blocks[block] {
                for (r, c, paragraphs) in &mut old {
                    std::mem::swap(&mut rows[*r][*c].paragraphs, paragraphs);
                }
            }
            for (at, cell, label) in &mut markers {
                if let Some(marker) = replace::paragraph_at_mut(doc, (*at, *cell))
                    .and_then(|p| p.runs.iter_mut().find(|r| r.format.generated_marker))
                {
                    std::mem::swap(label, &mut marker.text);
                }
            }
            let inverse = UndoPayload::Cells {
                block,
                old,
                markers,
                old_text_bytes: std::mem::replace(text_bytes, old_text_bytes),
                old_word_count: std::mem::replace(word_count, old_word_count),
            };
            let change = change_from_payload(&inverse);
            (inverse, change)
        }
        UndoPayload::Paragraphs {
            mut old,
            old_text_bytes,
            old_word_count,
        } => {
            replace::swap_paragraphs(doc, &mut old);
            let change = replace::paragraphs_change(&old);
            let inverse = UndoPayload::Paragraphs {
                old,
                old_text_bytes: std::mem::replace(text_bytes, old_text_bytes),
                old_word_count: std::mem::replace(word_count, old_word_count),
            };
            (inverse, Some(change))
        }
        UndoPayload::Blocks {
            start,
            old_blocks,
            new_len,
            old_sections,
            old_text_bytes,
            old_word_count,
            markers,
        } => {
            let cur_text_bytes = *text_bytes;
            let cur_word_count = *word_count;
            let restored_len = old_blocks.len();
            let delta = restored_len as isize - new_len as isize;
            let mut inv_markers = Vec::with_capacity(markers.len());
            for (b_idx, cell_loc, old_label) in markers {
                let para = match (doc.blocks.get_mut(b_idx), cell_loc) {
                    (Some(Block::Paragraph(p)), None) => Some(p.as_mut()),
                    (Some(Block::Table(rows)), Some((r, c, pi))) => rows
                        .get_mut(r)
                        .and_then(|row| row.get_mut(c))
                        .and_then(|cell| cell.paragraphs.get_mut(pi)),
                    _ => None,
                };
                if let Some(para) = para {
                    if let Some(m) = para.runs.iter_mut().find(|r| r.format.generated_marker) {
                        let prev_label = std::mem::replace(&mut m.text, old_label);
                        let inv_idx = if b_idx >= start + new_len {
                            (b_idx as isize + delta) as usize
                        } else {
                            b_idx
                        };
                        inv_markers.push((inv_idx, cell_loc, prev_label));
                    }
                }
            }
            let replaced: Vec<Block> = doc
                .blocks
                .splice(start..start + new_len, old_blocks)
                .collect();
            let inv_sections = old_sections.map(|secs| std::mem::replace(&mut doc.sections, secs));
            *text_bytes = old_text_bytes;
            *word_count = old_word_count;
            let inverse = UndoPayload::Blocks {
                start,
                old_blocks: replaced,
                new_len: restored_len,
                old_sections: inv_sections,
                old_text_bytes: cur_text_bytes,
                old_word_count: cur_word_count,
                markers: inv_markers,
            };
            let mut change_start = start;
            let mut change_old_len = new_len;
            let mut change_new_len = restored_len;
            if let Some(inv_m) = inverse.markers().filter(|m| !m.is_empty()) {
                let min_m = inv_m.iter().map(|(b, _, _)| *b).min().unwrap_or(start);
                let max_m = inv_m.iter().map(|(b, _, _)| *b).max().unwrap_or(start);
                let end_new = (start + restored_len).max(max_m + 1);
                let new_start = start.min(min_m);
                let shift_left = start - new_start;
                let shift_right = end_new.saturating_sub(start + restored_len);
                change_start = new_start;
                change_old_len += shift_left + shift_right;
                change_new_len += shift_left + shift_right;
            }
            (
                inverse,
                Some(EditChange {
                    start_block: change_start,
                    old_len: change_old_len,
                    new_len: change_new_len,
                }),
            )
        }
    }
}

fn approx_format_heap_bytes(f: &Format) -> usize {
    f.cs_font
        .len()
        .saturating_add(f.western_font.len())
        .saturating_add(f.font.len())
        .saturating_add(std::mem::size_of_val(&*f.tab_clears))
        .saturating_add(std::mem::size_of_val(
            f.tab_stops.as_deref().unwrap_or_default(),
        ))
        .saturating_add(f.align.len())
        .saturating_add(f.list.len())
        .saturating_add(f.note.as_ref().map_or(0, |s| s.len()))
        .saturating_add(f.link.as_ref().map_or(0, |s| s.len()))
        .saturating_add(match &f.reference {
            Some(
                crate::Reference::Target(s)
                | crate::Reference::Sequence(s)
                | crate::Reference::Note(s)
                | crate::Reference::Figures(s),
            ) => s.len(),
            None => 0,
        })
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
                // The steps that keep a picture share its data.
                .saturating_add(pic.data.as_ref().map_or(0, |d| d.len().min(256 * 1024)));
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

/// Text typed strictly between two runs of the same field has a source
/// for the package patcher even after every original character is deleted.
fn inside_result(mut f: Format, left: &[Run], right: &[Run]) -> Format {
    let before = left.iter().rev().find(|r| !waits(r));
    if let (Some(a), Some(b)) = (before, right.iter().find(|r| !waits(r))) {
        let (a, b) = (&a.format, &b.format);
        if a.complex_field != 0 && a.complex_field == b.complex_field {
            f.complex_field = a.complex_field;
        }
        if a.simple_field != 0 && a.simple_field == b.simple_field {
            f.simple_field = a.simple_field;
        }
        if f.complex_field != 0 || f.simple_field != 0 {
            f.run = a.run;
            f.stands_in = true;
        }
    }
    f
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
        None => {
            let f = inherited([left.last(), right.first()], (&left, &right), &para.format);
            outside_link(f, &left, &right, &para.format)
        }
    };
    left.push(Run {
        text: text.to_string(),
        format: inside_result(fmt, &left, &right),
        picture: None,
    });
    left.extend(right);
    para.runs = coalesce_runs(left);
    if !text.is_empty() {
        shift_graphics(para, offset, text.len());
    }
    offset + text.len()
}

type Boundaries = Option<Arc<Vec<crate::BookmarkBoundary>>>;
fn rebase_anchors(
    blocks: &[Block],
    from: usize,
    to: usize,
    after: usize,
    split: bool,
) -> (Boundaries, Boundaries) {
    let mut left = vec![];
    let mut right = vec![];
    for (i, b) in blocks.iter().enumerate() {
        let Block::Paragraph(p) = b else { continue };
        for mut m in p.format.anchors.iter().flat_map(|v| v.iter()).cloned() {
            if i == 0 && m.offset <= from {
                left.push(m);
                continue;
            }
            let tail = i + 1 == blocks.len() && m.offset >= to;
            m.offset = if tail { after + m.offset - to } else { from };
            if split && tail {
                right.push(m)
            } else {
                left.push(m)
            }
        }
    }
    (
        (!left.is_empty()).then(|| Arc::new(left)),
        (!right.is_empty()).then(|| Arc::new(right)),
    )
}

/// Take the drawings of a part of the text away with it, and move those after
/// it. `kept` bytes of the part stay. With `all` every drawing stays.
pub(crate) fn cut_graphics(
    para: &mut Paragraph,
    part: std::ops::Range<usize>,
    kept: usize,
    all: bool,
) {
    if let Some(marks) = para.format.anchors.as_mut() {
        for m in Arc::make_mut(marks) {
            if m.offset > part.start {
                m.offset = part.start + kept + m.offset.saturating_sub(part.end);
            }
        }
    }
    if let Some(existing) = para.format.graphics.as_deref() {
        let left: Vec<crate::Graphic> = existing
            .iter()
            .filter(|g| {
                all || g.preserve_on_text_edit
                    || !(g.text_offset > part.start && g.text_offset < part.end)
            })
            .cloned()
            .map(|mut g| {
                if g.text_offset >= part.end {
                    g.text_offset = g.text_offset.saturating_sub(part.len()) + kept;
                } else if g.text_offset > part.start {
                    g.text_offset = part.start + kept;
                }
                g
            })
            .collect();
        para.format.graphics = (!left.is_empty()).then(|| Arc::from(left));
    }
}

/// Move the drawings after a place where text was put in.
fn shift_graphics(para: &mut Paragraph, offset: usize, shift: usize) {
    if let Some(marks) = para.format.anchors.as_mut() {
        for m in Arc::make_mut(marks) {
            if m.offset > offset || (m.offset == offset && m.start.is_none()) {
                m.offset += shift;
            }
        }
    }
    if let Some(existing) = para.format.graphics.as_deref() {
        let updated: Vec<crate::Graphic> = existing
            .iter()
            .cloned()
            .map(|mut g| {
                if (offset == 0 && g.text_offset > 0) || (offset > 0 && g.text_offset >= offset) {
                    g.text_offset = g.text_offset.saturating_add(shift);
                }
                g
            })
            .collect();
        para.format.graphics = Some(Arc::from(updated));
    }
}

/// Text typed beside a link is not in it: only text between two parts of one
/// is.
fn outside_link(f: Format, left: &[Run], right: &[Run], paragraph: &Format) -> Format {
    let link = |r: Option<&Run>| r.and_then(|r| r.format.link.clone());
    if f.link.is_some() && link(left.last()) != link(right.first()) {
        links::unlinked(f, paragraph)
    } else {
        f
    }
}

/// Whether text typed beside this run may take its format: not from an object,
/// and not from text a tracked change deleted.
fn lends_format(f: &Format) -> bool {
    f.object == 0 && f.note.is_none() && f.change != Some(crate::Change::Deletion)
}

/// Put the fonts of the text around in place of fonts of signs, such as
/// Wingdings: in those, letters are not to be read. Whether there were any.
pub fn readable_fonts(f: &mut Format, around: [&Arc<str>; 3]) -> bool {
    let mut any = false;
    for (font, real) in [&mut f.font, &mut f.western_font, &mut f.cs_font]
        .into_iter()
        .zip(around)
    {
        if SymbolFont::named(font).is_some() {
            any = true;
            *font = if SymbolFont::named(real).is_some() {
                "".into()
            } else {
                real.clone()
            }
        }
    }
    any
}

/// The fonts of a format, in the order [`readable_fonts`] takes them.
pub fn fonts(f: &Format) -> [&Arc<str>; 3] {
    [&f.font, &f.western_font, &f.cs_font]
}

/// Text beside the mark of a list is not in the font of a bullet.
fn unmarked(f: &mut Format, paragraph: &Format) {
    if f.generated_marker {
        readable_fonts(f, fonts(paragraph));
        f.generated_marker = false
    }
}

/// The format of typed text given a format to use. What marks the text as
/// something other than typed text goes: a list marker, an object, a deletion.
fn authored(mut f: Format, paragraph: &Format) -> Format {
    unmarked(&mut f, paragraph);
    locks::leave(&mut f);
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
            control_fixed: f.control_fixed,
            control_in_link: f.control_in_link,
            size: if deleted { f.size } else { plain.size },
            ..plain
        };
    }
    f.field_code = None;
    f.complex_field = 0;
    f.simple_field = 0;
    f.reference = None;
    f.symbol = None;
    f.stands_in = false;
    f.change_author = Some(author());
    f
}

/// Whether one of these paragraphs holds something that is not shown.
fn undrawn_in(blocks: &[Block]) -> bool {
    let undrawn = |b: &Block| matches!(b, Block::Paragraph(p) if p.format.undrawn);
    blocks.iter().any(undrawn)
}

/// The paragraph after a heading does not go on with the look of its mark. An
/// item keeps it: there it is that of the number.
fn body_mark(f: &mut Format) {
    let item = !matches!(&*f.list, "" | "0");
    if !item && f.mark.take().is_some_and(|mark| mark.size.is_some()) {
        f.para_mark_size = None
    }
}

/// The look of the text nearest to a caret that has only a note mark, an
/// object or deleted text beside it: typing goes on as before the mark. No
/// link, field or form field comes along. `around` is what is before the caret
/// and what is after it. The first text of a paragraph looks like its mark, as
/// in Word.
fn nearest_look((left, right): (&[Run], &[Run]), paragraph: &Format) -> Format {
    let text = |r: &&Run| {
        let f = &r.format;
        lends_format(f) && !f.generated_marker && f.link.is_none() && !r.text.trim().is_empty()
    };
    let near = left.iter().rev().find(text);
    let Some(near) = near.or_else(|| right.iter().find(text)) else {
        let mut f = paragraph.clone();
        let linked = |r: &Run| r.format.link.is_some() && !r.format.generated_marker;
        if let Some(mark) = &paragraph.mark {
            if !left.iter().chain(right).any(linked) {
                // Its style is that of the number of an item alone.
                let mut look = mark::MarkLook {
                    style: None,
                    ..(**mark).clone()
                };
                // A mark in a font of signs says nothing about letters.
                for font in &mut look.fonts {
                    font.take_if(|name| SymbolFont::named(name).is_some());
                }
                look.apply_to(&mut f)
            }
        }
        return f;
    };
    let f = near.format.clone();
    Format {
        font: f.font,
        western_font: f.western_font,
        cs_font: f.cs_font,
        size: f.size,
        cs_size: f.cs_size,
        color: f.color,
        theme: f.theme,
        bold: f.bold,
        italic: f.italic,
        underline: f.underline,
        underline_kind: f.underline_kind,
        underline_color: f.underline_color,
        text_scale: f.text_scale,
        kern: f.kern,
        features: f.features,
        art: f.art,
        effects: f.effects,
        emphasis: f.emphasis,
        hidden: f.hidden,

        strike: f.strike,
        double_strike: f.double_strike,
        script: f.script,
        raised: f.raised,
        caps: f.caps,
        small_caps: f.small_caps,
        bold_set: f.bold_set,
        cs_bold: f.cs_bold,
        cs_italic: f.cs_italic,
        rtl: f.rtl,
        letter_spacing: f.letter_spacing,
        proofing: f.proofing,
        highlight: f.highlight,
        shade: f.shade,
        run_border: f.run_border,
        pattern: f.pattern,
        ..paragraph.clone()
    }
}

/// The look that the paragraph Enter starts at `offset` has from the text
/// before it, where that is another than its own. The one after a heading has
/// the look of its style.
pub fn next_paragraph_format(para: &Paragraph, offset: usize) -> Option<Format> {
    let (left, right) = split_runs_at(para, offset);
    if para.format.heading > 0 || !right.iter().all(waits) {
        return None;
    }
    let look = nearest_look((&left, &[]), &para.format);
    (!formats_match(&look, &para.format)).then_some(look)
}

/// The format of text typed at `offset` of a paragraph.
pub fn typed_format(para: &Paragraph, offset: usize) -> Format {
    let (left, right) = split_runs_at(para, offset);
    let beside = [left.last(), right.first()];
    inherited(beside, (&left, &right), &para.format)
}

/// The format typed text takes from its neighbours, the first that lends one,
/// or else from the nearest text of the paragraph. A field without a result
/// has no look to lend: what is beyond it counts.
fn inherited<const N: usize>(
    neighbours: [Option<&Run>; N],
    around: (&[Run], &[Run]),
    paragraph: &Format,
) -> Format {
    let field = neighbours.iter().flatten().any(|r| waits(r));
    let beyond = [
        around.0.iter().rev().find(|r| !waits(r)),
        around.1.iter().find(|r| !waits(r)),
    ];
    let near = neighbours
        .into_iter()
        .chain(beyond.into_iter().filter(|_| field))
        .flatten()
        .filter(|r| !waits(r))
        .map(|r| &r.format)
        // The mark of a list has a look of its own.
        .filter(|f| lends_format(f) && !f.generated_marker);
    // Beside a locked control, typed text goes with what can be edited.
    let mut f = near
        .clone()
        .find(|f| !f.control_locked)
        .or_else(|| near.clone().next())
        .cloned()
        .unwrap_or_else(|| {
            let mut f = nearest_look(around, paragraph);
            // The first text goes with its paragraph, as in one that the user
            // turned or that a blank document starts with.
            if !mark::has_text(around.0) && !mark::has_text(around.1) {
                f.rtl |= paragraph.bidi == Some(true)
            }
            f
        });
    locks::leave(&mut f);
    f.generated_marker = false;
    f.field_code = None;
    f.complex_field = 0;
    f.simple_field = 0;
    f.reference = None;
    f.symbol = None;
    f.stands_in = false;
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
    let (mut left, _) = split_runs(para, start, start < end);
    let (_, right) = split_runs_at(para, end);
    left.extend(kept);
    left.extend(right);
    para.runs = coalesce_runs(left);
}

/// Whether this run is a field of the file that has no result yet. It has no
/// text, but it is there to be updated.
pub(crate) fn waits(run: &Run) -> bool {
    run.text.is_empty()
        && run.picture.is_none()
        && run.format.field_code.is_some()
        && !run.format.stands_in
}

/// The runs on each side of a caret. A field without a result there comes
/// after it, so that text typed in front of the field stays in front.
fn split_runs_at(para: &Paragraph, offset: usize) -> (Vec<Run>, Vec<Run>) {
    split_runs(para, offset, false)
}

/// [`split_runs_at`], or with `goes` for the start of text that is to go: a
/// field without a result there comes before that text, and stays.
fn split_runs(para: &Paragraph, offset: usize, goes: bool) -> (Vec<Run>, Vec<Run>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut cursor = 0usize;
    for run in &para.runs {
        let len = run.text.len();
        let end = cursor + len;
        let after = !right.is_empty() || end == offset && !goes && waits(run);
        if end <= offset && !after {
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
        && a.equation == b.equation
        && a.symbol == b.symbol
        && a.bold == b.bold
        && a.cs_bold == b.cs_bold
        && a.bold_set == b.bold_set
        && a.italic == b.italic
        && a.cs_italic == b.cs_italic
        && a.underline == b.underline
        && a.underline_kind == b.underline_kind
        && a.underline_color == b.underline_color
        && a.text_scale == b.text_scale
        && a.kern == b.kern
        && a.effects == b.effects
        && a.features == b.features
        && a.art == b.art
        && a.ruby == b.ruby
        && a.emphasis == b.emphasis
        && a.strike == b.strike
        && a.double_strike == b.double_strike
        && a.script == b.script
        && a.raised.to_bits() == b.raised.to_bits()
        && a.caps == b.caps
        && a.small_caps == b.small_caps
        && a.rtl == b.rtl
        && a.bidi == b.bidi
        && a.font == b.font
        && a.western_font == b.western_font
        && a.cs_font == b.cs_font
        && a.size == b.size
        && a.cs_size == b.cs_size
        && a.color == b.color
        && a.color_in_theme() == b.color_in_theme()
        && a.highlight == b.highlight
        && a.run_border == b.run_border
        && a.pattern == b.pattern
        && a.shade == b.shade
        && a.link == b.link
        && a.change == b.change
        && a.change_author == b.change_author
        && a.revision_info == b.revision_info
        && a.format_revision == b.format_revision
        && a.commented == b.commented
        && a.hidden == b.hidden
        && a.column_break == b.column_break
        && a.language == b.language
        && a.proofing == b.proofing
        && a.note == b.note
        && a.run == b.run
        && a.control == b.control
        && a.control_locked == b.control_locked
        && a.simple_field == b.simple_field
        && a.complex_field == b.complex_field
        && a.stands_in == b.stands_in
        && a.generated_marker == b.generated_marker
        && a.field_code == b.field_code
        && a.reference == b.reference
        && a.field == b.field
        && a.letter_spacing.to_bits() == b.letter_spacing.to_bits()
        && a.restyled == b.restyled
        && a.cleared == b.cleared
        && a.char_style == b.char_style
}

pub(crate) fn coalesce_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        // An empty one can be all that is left of a deleted paragraph, or a
        // field of the file that has no result yet.
        let joins = |c: &crate::review::Commented| c.joined.is_some();
        if run.text.is_empty()
            && run.picture.is_none()
            && !waits(&run)
            && !run.format.commented.as_deref().is_some_and(joins)
        {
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

/// The lists that these blocks have items of.
fn lists_of(blocks: &[Block]) -> Vec<Arc<str>> {
    let mut lists: Vec<Arc<str>> = Vec::new();
    let mut add = |p: &Paragraph| {
        let list = &p.format.list;
        if !matches!(&**list, "" | "0") && !lists.contains(list) {
            lists.push(list.clone())
        }
    };
    for block in blocks {
        match block {
            Block::Paragraph(p) => add(p),
            Block::Table(rows) => {
                let cells = rows.iter().flatten();
                cells.flat_map(|c| &c.paragraphs).for_each(&mut add)
            }
            Block::Break => {}
        }
    }
    lists
}

/// Label the list markers the reader drew for `lists` again, in document order,
/// from each list's own levels, exactly as the reader labels them on open: an
/// item's number counts on at its level and starts again under each item of a
/// shallower one. Lists the document does not define keep their markers.
fn relabel_list_markers(
    doc: &mut Document,
    lists: &[Arc<str>],
    skip_blocks: std::ops::Range<usize>,
) -> Vec<MarkerDelta> {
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
    if counters.is_empty() {
        return Vec::new();
    }
    let mut counts: std::collections::HashMap<Arc<str>, [usize; 9]> =
        std::collections::HashMap::new();
    let mut changed: Vec<MarkerDelta> = Vec::new();
    let mut relabel = |b_idx: usize, cell: Option<(usize, usize, usize)>, para: &mut Paragraph| {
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
                let prev = std::mem::replace(&mut marker.text, label);
                if !skip_blocks.contains(&b_idx) {
                    changed.push((b_idx, cell, prev));
                }
            }
        }
    };
    for (b_idx, block) in blocks.iter_mut().enumerate() {
        match block {
            Block::Paragraph(para) => relabel(b_idx, None, para),
            Block::Table(rows) => {
                for (ri, row) in rows.iter_mut().enumerate() {
                    for (ci, cell) in row.iter_mut().enumerate() {
                        for (pi, para) in cell.paragraphs.iter_mut().enumerate() {
                            relabel(b_idx, Some((ri, ci, pi)), para);
                        }
                    }
                }
            }
            Block::Break => {}
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_thousand_cells_keep_small_independent_undo_steps() {
        let mut edit = EditSession::new_blank(false);
        let block = edit.insert_table(0, 200, 50).unwrap();
        let snapshot =
            std::mem::size_of::<UndoPayload>() + approx_block_bytes(&edit.doc.blocks[block]);
        let initial = edit.history_bytes;
        for step in 0..32 {
            if step % 2 == 0 {
                edit.set_cell_text(block, step, 49, "x").unwrap();
            } else {
                edit.edit_cell(block, (step, 49), |cell| {
                    cell.insert_text(DocPos::new(0, 0), "x", None, false)
                })
                .unwrap();
            }
            let bytes = edit.undo_stack.back().unwrap().approx_bytes;
            assert!(bytes <= 2048, "{bytes} bytes, full snapshot {snapshot}");
            assert!(matches!(&edit.undo_stack.back().unwrap().payload,
                UndoPayload::Cells { old, .. } if old.len() == 1));
        }
        assert!(edit.history_bytes - initial <= 64 * 1024);
        for step in (0..32).rev() {
            assert!(edit.undo());
            assert!(edit.table(block).unwrap()[step][49].paragraphs[0]
                .runs
                .is_empty());
            assert_eq!(edit.word_count(), step);
        }
        for step in 0..32 {
            assert!(edit.redo());
            assert_eq!(
                edit.table(block).unwrap()[step][49].paragraphs[0].runs[0].text,
                "x"
            );
        }
    }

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

    #[test]
    fn transaction_rollback_preserves_document_words_and_undo_redo_stacks() {
        let mut s = EditSession::new_blank(false);
        let p = s
            .insert_text(DocPos::default(), "hello world", None, false)
            .unwrap();
        let p = s.insert_text(p, " again", None, false).unwrap();
        assert_eq!(s.word_count(), 3);
        assert!(s.undo());
        assert_eq!(s.full_text(), "hello world");
        assert_eq!(s.word_count(), 2);
        assert!(s.can_undo() && s.can_redo());

        // Roll back a multi-step transaction (insert + split) and verify exact restoration.
        s.begin_transaction();
        let p2 = s.insert_text(DocPos::new(0, 5), "X", None, true).unwrap();
        s.split_paragraph(p2).unwrap();
        assert_eq!(s.block_count(), 2);
        s.rollback_transaction();
        assert_eq!(s.block_count(), 1);
        assert_eq!(s.full_text(), "hello world");
        assert_eq!(s.word_count(), 2);
        assert!(s.can_undo() && s.can_redo());

        // Redo must still restore "hello world again" verbatim.
        assert!(s.redo());
        assert_eq!(s.full_text(), "hello world again");
        assert_eq!(s.word_count(), 3);
        let _ = p;
    }

    #[test]
    fn rollback_after_an_edit_too_large_for_the_history_keeps_the_earlier_steps() {
        let mut doc = EditSession::new_blank(false).document().clone();
        let block = doc.blocks[0].clone();
        doc.blocks = vec![block; 60_000];
        let mut s = EditSession::from_document(doc);
        s.insert_text(DocPos::default(), "before", None, false)
            .unwrap();
        let blocks = s.block_count();
        s.begin_transaction();
        s.insert_text(DocPos::new(1, 0), "one", None, false)
            .unwrap();
        s.delete_range(DocRange::new(DocPos::new(2, 0), DocPos::new(blocks - 1, 0)))
            .unwrap();
        assert!(!s.can_undo(), "the edit fits the history");
        s.rollback_transaction();
        assert_eq!(s.block_count(), blocks);
        assert_eq!(s.full_text().trim_end(), "before");
        assert!(s.undo());
        assert!(s.full_text().trim_end().is_empty());
        assert!(!s.can_undo());
    }

    #[test]
    fn rollback_of_more_steps_than_the_history_holds_keeps_the_earlier_ones() {
        let mut s = EditSession::new_blank(false);
        s.insert_text(DocPos::default(), "a", None, false).unwrap();
        s.insert_text(DocPos::default(), "b", None, false).unwrap();
        s.begin_transaction();
        for _ in 0..MAX_UNDO_STEPS + 5 {
            s.insert_text(DocPos::default(), "x", None, false).unwrap();
        }
        s.rollback_transaction();
        for text in ["ba", "a", ""] {
            assert_eq!(s.full_text(), text);
            assert_eq!(s.undo(), !text.is_empty());
        }
    }
}
