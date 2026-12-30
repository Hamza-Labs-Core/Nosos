// SPDX-License-Identifier: MPL-2.0
//! Columns of about one height at the end of a section, where the next one
//! goes on below them on the same page.
//!
//! What is left of the section is laid out as a trial, with the code that lays
//! it out for good, onto a blank copy of the page and with a floor above the
//! foot of the page. The lowest floor all of it fits above is taken. So
//! whatever may stand in a column takes the room in the trial that it takes on
//! the page: tables, headings with the text they are kept with, pictures,
//! drawings, notes, and lines that are broken again for a column of another
//! width.
use super::*;

/// The marker of a trial whose text does not fit.
pub(super) const STOP_TRIAL: &str = "__nosos_trial";
/// The block that opened a page has to start again, now above a floor.
pub(super) const STOP_BALANCED: &str = "__nosos_balanced";
/// The most blocks one page of columns is tried with.
const MOST_BLOCKS: usize = 8_192;
/// A floor this close to the best one is good enough, in points.
const NEAR: f32 = 0.5;

/// Rows shaped for a trial, by the paragraph, the width they are for, the byte
/// they start at and the most of them that were asked for.
pub(super) type Shaped = std::collections::HashMap<(usize, u32, usize, usize), Again>;
/// They are the same in the next trial and on the page.
pub(super) struct Again {
    rows: Arc<[OwnedRow]>,
    /// What they count for on the page, and in the document.
    cost: usize,
    total_cost: usize,
    clipped: bool,
    saw_numpages: bool,
}

pub(super) struct Trial<'a> {
    /// What was taken from the notes of the document.
    notes: Vec<(String, Vec<&'a Paragraph>)>,
    /// What the page held when this column began, and this block.
    column: usize,
    block: usize,
}

/// Where a layout stands on a page.
struct Place<'a> {
    page: Page,
    lines: Vec<BodyLine>,
    counter: Option<LineCounter>,
    column: usize,
    deepest: f32,
    block: Option<usize>,
    y: f32,
    bottom: f32,
    left: f32,
    width: f32,
    budget: usize,
    points: usize,
    shaped: usize,
    crowded_pages: usize,
    page_glyphs: usize,
    placed: bool,
    pictures: usize,
    picture_area: f32,
    moved: usize,
    kept: Option<usize>,
    clipped: bool,
    saw_numpages: bool,
    layers: Vec<Layer>,
    behind: Vec<Item>,
    boxes: Vec<Boxed>,
    pending: Vec<(OwnedRow, &'a Paragraph, f32, f32)>,
    note_positions: std::collections::BTreeMap<u32, (f32, f32, f32)>,
    exclusions: Vec<(f32, f32)>,
    bands: Vec<Band>,
    suppress_before: bool,
    skip_next_before: bool,
    before_applied: bool,
    in_clean_block_start: bool,
}

impl<'a> Pager<'a> {
    /// How far down a column goes: to the foot of the page or, where the
    /// columns are balanced, to the floor above it.
    pub(super) fn floor(&self) -> f32 {
        self.bottom.min(self.target)
    }

    /// Forget the floor and what was shaped to find it.
    pub(super) fn drop_floor(&mut self) {
        self.target = f32::INFINITY;
        self.leads.clear();
        self.again.clear();
    }

    /// The block that is about to be laid out begins a page.
    pub(super) fn clean_page(&mut self) -> Result<()> {
        self.maybe_stop_at_clean_page()?;
        let Some(start) = self.page_starts.last() else {
            return Ok(());
        };
        if !start.clean_boundary || self.block != Some(start.block_idx) || !self.untried() {
            return Ok(());
        }
        // A layout that resumes at this page begins the block in this state.
        let resumed = (start.suppress_before, start.skip_first_before);
        let now = (
            self.y,
            self.kept,
            self.before_applied,
            self.suppress_before,
            self.skip_next_before,
        );
        (self.y, self.kept, self.before_applied) = (self.top, None, false);
        (self.suppress_before, self.skip_next_before) = resumed;
        if self.balance() {
            return Err(STOP_BALANCED);
        }
        (
            self.y,
            self.kept,
            self.before_applied,
            self.suppress_before,
            self.skip_next_before,
        ) = now;
        Ok(())
    }

    /// Whether this page has columns to balance that were not looked at yet.
    /// They are looked at once, before the first block that begins in the
    /// first of them.
    pub(super) fn untried(&self) -> bool {
        self.trial.is_none()
            && self.columns.len() > 1
            && self.column == 0
            && self.tried != Some((self.pages.len(), self.section_idx))
            && self.section.direction == crate::table::Turn::Horizontal
            && self.section_idx < self.doc.sections.len()
            && section_at(self.doc, self.section_idx + 1).2.continuous
    }

    /// Find the floor for the rest of the section from the next block on, if
    /// all of it fits on this page. Whether there is one.
    pub(super) fn balance(&mut self) -> bool {
        let Some(first) = self.block.filter(|_| self.untried()) else {
            return false;
        };
        self.tried = Some((self.pages.len(), self.section_idx));
        let blocks = first..section_at(self.doc, self.section_idx).1;
        self.may_fit(blocks.clone(), None) && self.balance_with(|pager| pager.lay(blocks.clone()))
    }

    /// The same where a paragraph goes on at the top of a page: for the rows it
    /// has left and the blocks after it.
    pub(super) fn balance_rest(&mut self, p: &Paragraph, around: Around<'_>, flow: &Flow) -> bool {
        let Some(at) = self.block.filter(|_| self.untried()) else {
            return false;
        };
        if p.format.break_after || placed_apart(p) {
            return false;
        }
        self.tried = Some((self.pages.len(), self.section_idx));
        let blocks = at + 1..section_at(self.doc, self.section_idx).1;
        // The rows take about the same area in columns of other widths. Half
        // of it is allowed for what does not.
        let count = self.columns.len() as f32;
        let room = (self.bottom - self.top) * count;
        let mean = self.columns.iter().map(|(_, width)| width).sum::<f32>() / count;
        let scale = flow.width / mean.max(1.) / 2.;
        // Only as many as a page may hold are looked at: a long paragraph asks
        // this on each of its pages.
        let mut above = 0.;
        for row in &flow.rows {
            above += row.h * scale;
            if above > room {
                return false;
            }
        }
        if !self.may_fit(blocks.clone(), Some(above)) {
            return false;
        }
        self.balance_with(|pager| {
            // What pictures at the side did to its lines ended with their page.
            let flow = Flow {
                paired: vec![],
                ..flow.clone()
            };
            pager.place_rows(p, around, flow)?;
            pager.lay(blocks.clone())
        })
    }

    /// Find the lowest floor that what `run` lays out fits above.
    fn balance_with(&mut self, mut run: impl FnMut(&mut Self) -> Result<()>) -> bool {
        if self.trial_shaped >= DOCUMENT_SHAPED {
            return false;
        }
        self.balanced[0] += 1;
        let shaped = self.trial_shaped;
        // On the whole page first. The best floor is not below its end.
        let full = self.fits(f32::INFINITY, &mut run).and_then(|end| {
            let end = end.min(self.bottom);
            if self.fits(end, &mut run).is_some() {
                return Some(end);
            }
            self.fits(self.bottom, &mut run).map(|_| self.bottom)
        });
        let Some(mut best) = full else {
            // What was shaped is still of use to this page.
            self.target = f32::INFINITY;
            self.leads.clear();
            return false;
        };
        let mut short = self.y;
        // Text in columns of other widths is shaped anew for every trial.
        while best - short > NEAR && self.trial_shaped - shaped <= PAGE_SHAPED {
            let middle = (short + best) / 2.;
            if self.fits(middle, &mut run).is_some() {
                best = middle
            } else {
                short = middle
            }
        }
        self.target = best;
        self.balanced[1] += 1;
        true
    }

    /// Whether a trial is worth it: the blocks may all fit on this page, and
    /// nothing in them ends it, goes to a column of its own or moves the lines
    /// beside it. `above` is the least that text before them takes.
    fn may_fit(&self, blocks: Range<usize>, above: Option<f32>) -> bool {
        let Some(blocks) = self.doc.blocks.get(blocks) else {
            return false;
        };
        if blocks.is_empty() && above.is_none() || blocks.len() > MOST_BLOCKS {
            return false;
        }
        let room = (self.bottom - self.top) * self.columns.len() as f32;
        let opens = above.is_none() && self.y <= self.top;
        let mut least = above.unwrap_or_default();
        if least > room {
            return false;
        }
        for (i, block) in blocks.iter().enumerate() {
            let fixed = match block {
                Block::Break => true,
                Block::Table(rows) => {
                    least += rows.len() as f32;
                    rows.iter()
                        .flatten()
                        .flat_map(|c| &c.paragraphs)
                        .any(placed_apart)
                }
                Block::Paragraph(p) => {
                    if !p.runs.is_empty() {
                        least += min_row(p).min(4.)
                    }
                    p.format.page_break && (i > 0 || !opens)
                        || p.format.break_after
                        || p.format.text_frame.is_some()
                        || placed_apart(p)
                }
            };
            if fixed || least > room {
                return false;
            }
        }
        true
    }

    /// Lay out what `run` does above `floor` and take it all back. The lowest
    /// point it reaches, if it fits.
    fn fits(&mut self, floor: f32, run: &mut impl FnMut(&mut Self) -> Result<()>) -> Option<f32> {
        let place = self.leave();
        self.target = floor;
        self.trial = Some(Trial {
            notes: vec![],
            // Something may stand above in the first column already.
            column: if self.y > self.top { usize::MAX } else { 0 },
            block: 0,
        });
        let done = run(self);
        let end = self.deepest.max(self.y);
        if let Some(trial) = self.trial.take() {
            self.notes.extend(trial.notes)
        }
        self.target = f32::INFINITY;
        self.back(place);
        done.is_ok().then_some(end)
    }

    fn lay(&mut self, blocks: Range<usize>) -> Result<()> {
        let doc = self.doc;
        for at in blocks {
            self.block = Some(at);
            let held = self.held();
            if let Some(trial) = &mut self.trial {
                trial.block = held
            }
            match &doc.blocks[at] {
                Block::Paragraph(p) => self.paragraph(p, self.neighbours(at))?,
                Block::Table(rows) => self.table(rows)?,
                Block::Break => return Err(STOP_TRIAL),
            }
        }
        self.block = None;
        self.end_section()
    }

    /// How much is on the page.
    fn held(&self) -> usize {
        let page = self.pages.last();
        page.map_or(0, |p| p.lines.len() + p.items.len()) + self.layers.len() + self.behind.len()
    }

    /// Text that goes on in the next column of a trial, or on the next page.
    pub(super) fn trial_moves(&mut self, last: bool) -> Result<()> {
        let held = self.held();
        let Some(trial) = &mut self.trial else {
            return Ok(());
        };
        // A lower floor must not leave a column without text.
        if last || held == trial.column {
            return Err(STOP_TRIAL);
        }
        trial.column = held;
        // Nor a heading without what it stands above.
        if self.target.is_finite() && held == trial.block {
            let above = self.block.and_then(|at| at.checked_sub(1));
            let above = above.filter(|at| *at >= section_at(self.doc, self.section_idx).0);
            if let Some(Block::Paragraph(p)) = above.and_then(|at| self.doc.blocks.get(at)) {
                if p.format.keep {
                    return Err(STOP_TRIAL);
                }
            }
        }
        Ok(())
    }

    /// What comes next goes below the floor. At the top of a column there is
    /// no better place for it, so the trial ends.
    pub(super) fn trial_overflows(&self) -> Result<()> {
        if self.trial.is_some() && self.y <= self.top {
            return Err(STOP_TRIAL);
        }
        Ok(())
    }

    /// What is kept whole in a full column is not divided for a lower floor.
    pub(super) fn trial_keeps(&self, h: f32) -> Result<()> {
        if self.trial.is_some() && h > self.floor() - self.top && h <= self.bottom - self.top {
            return Err(STOP_TRIAL);
        }
        Ok(())
    }

    /// Take the notes of a reference. A trial gives them back.
    pub(super) fn take_notes(&mut self, id: &str) -> Option<(String, Vec<&'a Paragraph>)> {
        let found = self.notes.remove_entry(id)?;
        if let Some(trial) = &mut self.trial {
            trial.notes.push(found.clone())
        }
        Some(found)
    }

    /// Put back what [`Self::take_notes`] took last, to take it again.
    pub(super) fn give_back_notes(&mut self, taken: Vec<(String, Vec<&'a Paragraph>)>) {
        if let Some(trial) = &mut self.trial {
            let before = trial.notes.len().saturating_sub(taken.len());
            trial.notes.truncate(before)
        }
        self.notes.extend(taken)
    }

    /// The rows of a paragraph of the document for a column or cell of this
    /// width. `shape` makes them, once for all trials and the page.
    pub(super) fn shaped_once(
        &mut self,
        p: &Paragraph,
        width: f32,
        shape: impl FnOnce(&mut Self) -> Result<Vec<OwnedRow>>,
    ) -> Result<Vec<OwnedRow>> {
        self.shaped_once_at(p, width, 0, usize::MAX, shape)
    }

    /// The same for the text from byte `start` on, and for `most` rows of it.
    /// The document pays for them when they are for the page.
    pub(super) fn shaped_once_at(
        &mut self,
        p: &Paragraph,
        width: f32,
        start: usize,
        most: usize,
        shape: impl FnOnce(&mut Self) -> Result<Vec<OwnedRow>>,
    ) -> Result<Vec<OwnedRow>> {
        let key = (std::ptr::from_ref(p) as usize, width.to_bits(), start, most);
        if let Some(again) = self.again.get(&key) {
            self.shaped += again.cost;
            self.clipped |= again.clipped;
            self.saw_numpages |= again.saw_numpages;
            let rows = again.rows.to_vec();
            if self.trial.is_none() {
                self.shaped_total += again.total_cost
            }
            if self.shaped > PAGE_SHAPED || self.trial.is_none() && self.over_shaped() {
                return Err("layout limit");
            }
            return Ok(rows);
        }
        if self.trial.is_none() {
            return shape(self);
        }
        let (shaped, total) = (self.shaped, self.trial_shaped);
        let clipped = std::mem::take(&mut self.clipped);
        let saw_numpages = std::mem::take(&mut self.saw_numpages);
        let rows = shape(self)?;
        let again = Again {
            rows: Arc::from(rows.as_slice()),
            cost: self.shaped.saturating_sub(shaped),
            total_cost: self.trial_shaped.saturating_sub(total),
            clipped: self.clipped,
            saw_numpages: self.saw_numpages,
        };
        self.again.insert(key, again);
        self.clipped |= clipped;
        self.saw_numpages |= saw_numpages;
        Ok(rows)
    }

    /// Keep for later edits what a trial shaped of block `at`, now that it is
    /// on the page.
    pub(super) fn keep_shaped(&mut self, p: &Paragraph, at: usize) {
        let width = self.width.to_bits();
        let key = (std::ptr::from_ref(p) as usize, width, 0, usize::MAX);
        let Some(again) = self.again.get(&key) else {
            return;
        };
        let cached = self.cached(again.rows.clone(), again.clipped, again.cost);
        if let Some(slot) = self.para_cache.get_mut(at) {
            *slot = Some(cached)
        }
    }

    /// Put a blank page in place of this one, and note where the layout is.
    fn leave(&mut self) -> Place<'a> {
        let page = self.page();
        let blank = Page {
            truncated: false,
            truncation: TruncationKind::None,
            undrawn: false,
            width: page.width,
            height: page.height,
            items: vec![],
            floating: vec![],
            lines: vec![],
            text: String::new(),
            aside: Default::default(),
            repeated: vec![],
        };
        let page = std::mem::replace(page, blank);
        let lines = self.page_lines.last_mut().map(std::mem::take);
        Place {
            page,
            lines: lines.unwrap_or_default(),
            counter: self.counter,
            column: self.column,
            deepest: self.deepest,
            block: self.block,
            y: self.y,
            bottom: self.bottom,
            left: self.left,
            width: self.width,
            budget: self.budget,
            points: self.points,
            shaped: self.shaped,
            crowded_pages: self.crowded_pages,
            page_glyphs: self.page_glyphs,
            placed: self.placed,
            pictures: self.pictures,
            picture_area: self.picture_area,
            moved: std::mem::take(&mut self.moved),
            kept: self.kept,
            clipped: self.clipped,
            saw_numpages: self.saw_numpages,
            layers: std::mem::take(&mut self.layers),
            behind: std::mem::take(&mut self.behind),
            boxes: std::mem::take(&mut self.boxes),
            pending: std::mem::take(&mut self.pending),
            note_positions: self.note_positions.clone(),
            exclusions: self.exclusions.clone(),
            bands: self.bands.clone(),
            suppress_before: self.suppress_before,
            skip_next_before: self.skip_next_before,
            before_applied: self.before_applied,
            in_clean_block_start: self.in_clean_block_start,
        }
    }

    fn back(&mut self, place: Place<'a>) {
        let Place {
            page,
            lines,
            counter,
            column,
            deepest,
            block,
            y,
            bottom,
            left,
            width,
            budget,
            points,
            shaped,
            crowded_pages,
            page_glyphs,
            placed,
            pictures,
            picture_area,
            moved,
            kept,
            clipped,
            saw_numpages,
            layers,
            behind,
            boxes,
            pending,
            note_positions,
            exclusions,
            bands,
            suppress_before,
            skip_next_before,
            before_applied,
            in_clean_block_start,
        } = place;
        *self.page() = page;
        if let Some(last) = self.page_lines.last_mut() {
            *last = lines
        }
        // An error may have left these in the middle of a cell or a line.
        self.cell = None;
        self.insets.clear();
        self.counter = counter;
        self.column = column;
        self.deepest = deepest;
        self.block = block;
        self.y = y;
        self.bottom = bottom;
        self.left = left;
        self.width = width;
        self.budget = budget;
        self.points = points;
        self.shaped = shaped;
        self.crowded_pages = crowded_pages;
        self.page_glyphs = page_glyphs;
        self.placed = placed;
        self.pictures = pictures;
        self.picture_area = picture_area;
        self.moved = moved;
        self.kept = kept;
        self.clipped = clipped;
        self.saw_numpages = saw_numpages;
        self.layers = layers;
        self.behind = behind;
        self.boxes = boxes;
        self.pending = pending;
        self.note_positions = note_positions;
        self.exclusions = exclusions;
        self.bands = bands;
        self.suppress_before = suppress_before;
        self.skip_next_before = skip_next_before;
        self.before_applied = before_applied;
        self.in_clean_block_start = in_clean_block_start;
    }
}

/// Whether the paragraph breaks its column, or has something beside or above
/// its lines that they go around.
fn placed_apart(p: &Paragraph) -> bool {
    p.runs.iter().any(|r| {
        r.text.contains(['\u{b}', '\u{c}'])
            || r.picture.as_ref().is_some_and(|i| {
                i.side.is_some()
                    || i.floating
                        .as_ref()
                        .is_some_and(|f| f.wrap != WrapMode::None)
            })
    }) || p.format.graphics.as_deref().is_some_and(|all| {
        all.iter().any(|g| {
            matches!(
                g.placement,
                GraphicPlacement::Anchored {
                    wrap: WrapMode::TopAndBottom,
                    ..
                }
            )
        })
    })
}

#[cfg(all(test, feature = "bundled-fonts"))]
mod tests {
    use super::*;
    use crate::{edit::EditSession, layout};

    fn run(text: &str, field: Option<PageField>) -> Run {
        let mut run = Run {
            text: text.into(),
            format: Format::default(),
            picture: None,
        };
        run.format.field = field;
        run
    }
    fn paragraph(runs: Vec<Run>) -> Paragraph {
        Paragraph {
            format: Format::default(),
            runs,
        }
    }
    /// `blocks` in two columns with a line under them.
    fn document(blocks: Vec<Block>) -> Document {
        let mut doc = EditSession::new_blank(false).document().clone();
        let mut section = doc.section.clone();
        section.columns = Some(2);
        doc.blocks = blocks;
        doc.sections = vec![(doc.blocks.len(), section)];
        let below = paragraph(vec![run("BELOW", None)]);
        doc.blocks.push(Block::Paragraph(Box::new(below)));
        doc.section.continuous = true;
        doc
    }

    #[test]
    fn a_total_on_a_later_page_is_not_seen_by_the_first() {
        let mut blocks: Vec<Block> = (0..200)
            .map(|_| Block::Paragraph(Box::new(paragraph(vec![run("line", None)]))))
            .collect();
        let total = paragraph(vec![run("7", Some(PageField::NumPages))]);
        blocks.push(Block::Paragraph(Box::new(total)));
        let doc = document(blocks);
        let mut pages = DocumentLayout::new(&doc, false).unwrap();
        assert!(pages.ensure_page(&doc, 0).unwrap());
        assert!(!pages.is_finished() && !pages.frontier.saw_numpages);
        pages.ensure_all(&doc).unwrap();
        assert!(pages.frontier.saw_numpages);
    }

    #[test]
    fn a_total_in_a_cell_of_balanced_columns_is_known() {
        let cell = Cell {
            span: 1,
            rows: 1,
            paragraphs: vec![paragraph(vec![
                run("total ", None),
                run("7", Some(PageField::NumPages)),
            ])],
            ..Default::default()
        };
        let row = vec![cell];
        let doc = document(vec![Block::Table(vec![row; 6])]);
        let pages = layout(&doc).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].text.matches("total 1").count(), 6);
    }
}
