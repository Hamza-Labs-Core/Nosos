// SPDX-License-Identifier: MPL-2.0
//! Page setup, headers, footers and page numbers.
//!
//! A header or footer is edited as a document of its own
//! ([`EditSession::open_story`]) and put back as one step
//! ([`EditSession::put_story`]).
use super::*;
use crate::{package, patch::pages, PageField, Story};
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

/// The size and the margins of a page do not leave room for text.
pub const NO_ROOM: &str = "the margins leave no room for text";
/// Which pages of a section a header or footer is for.
pub const EVERY: usize = 0;
pub const FIRST: usize = 1;
pub const EVEN: usize = 2;

/// A header or footer: of a section (by its index), at the top or the bottom,
/// and for [`EVERY`], the [`FIRST`] or [`EVEN`] pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoryAt {
    pub section: usize,
    pub header: bool,
    pub which: usize,
}

/// What was replaced in the body, and where the new text is.
pub type Replaced = Vec<(TextMatch, Range<usize>)>;

/// What was found in the headers and footers that are shown.
#[derive(Default)]
struct InHeaders {
    /// Each by its name, with the matches in it.
    stories: Vec<(String, Arc<Story>, Vec<TextMatch>)>,
    /// How many matches are in those that can't be opened.
    closed: usize,
}

/// The paper and the margins, in points. The margins are top, right, bottom
/// and left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSetup {
    pub width: f32,
    pub height: f32,
    pub margins: [f32; 4],
    pub header_distance: f32,
    pub footer_distance: f32,
}
impl PageSetup {
    pub fn of(s: &Section) -> Self {
        Self {
            width: s.width,
            height: s.height,
            margins: s.margins,
            header_distance: s.header_distance,
            footer_distance: s.footer_distance,
        }
    }
    fn put(&self, s: &mut Section) {
        s.width = self.width;
        s.height = self.height;
        s.margins = self.margins;
        s.header_distance = self.header_distance;
        s.footer_distance = self.footer_distance;
    }
    /// The page turned on its side. The margins turn with it, as in Word.
    pub fn turned(mut self) -> Self {
        let [top, right, bottom, left] = self.margins;
        self.margins = if self.width < self.height {
            [left, top, right, bottom]
        } else {
            [right, bottom, left, top]
        };
        (self.width, self.height) = (self.height, self.width);
        self
    }
}

/// Everything about pages that a step can change.
#[derive(Clone, Debug)]
pub(super) struct Pages {
    hyphenation: crate::Hyphenation,
    design: crate::PageDesign,
    sections: Vec<(usize, Section)>,
    section: Section,
    running: HashMap<String, Vec<Paragraph>>,
    stories: BTreeMap<String, Arc<Story>>,
}
impl Pages {
    fn of(doc: &Document) -> Self {
        Self {
            hyphenation: doc.hyphenation,
            design: doc.design.clone(),
            sections: doc.sections.clone(),
            section: doc.section.clone(),
            running: doc.running.clone(),
            stories: doc.stories.clone(),
        }
    }
    pub(super) fn swap(&mut self, doc: &mut Document) {
        std::mem::swap(&mut self.hyphenation, &mut doc.hyphenation);
        std::mem::swap(&mut self.design, &mut doc.design);
        std::mem::swap(&mut self.sections, &mut doc.sections);
        std::mem::swap(&mut self.section, &mut doc.section);
        std::mem::swap(&mut self.running, &mut doc.running);
        std::mem::swap(&mut self.stories, &mut doc.stories);
    }
    pub(super) fn approx_bytes(&self) -> usize {
        let bytes = match &self.design.watermark {
            Some(crate::Watermark::Picture(data)) => data.len(),
            Some(crate::Watermark::Text(text)) => text.len(),
            None => 0,
        };
        self.sections
            .iter()
            .map(|(_, s)| approx_section_bytes(s))
            .chain([bytes])
            .chain(self.running.values().flatten().map(approx_para_bytes))
            .fold(approx_section_bytes(&self.section), usize::saturating_add)
            .min(MAX_HISTORY_BYTES / 4)
    }
    fn get(&self, index: usize) -> &Section {
        self.sections.get(index).map_or(&self.section, |(_, s)| s)
    }
    fn get_mut(&mut self, index: usize) -> &mut Section {
        match self.sections.get_mut(index) {
            Some((_, s)) => s,
            None => &mut self.section,
        }
    }
    fn count(&self) -> usize {
        self.sections.len() + 1
    }
    /// Set the paper and the margins of some sections.
    fn set_up(
        &mut self,
        sections: std::ops::RangeInclusive<usize>,
        setup: PageSetup,
    ) -> Result<()> {
        for index in sections {
            if index >= self.count() {
                break;
            }
            let s = self.get_mut(index);
            setup.put(s);
            let [_, right, _, left] = s.margins;
            // Room for a few words in each line, and for a few lines.
            if crate::layout::validate_section(s).is_err()
                || s.width - left - right < 72.
                || s.height - s.margins[0] - s.margins[2] < 72.
                || s.width > 1584.
                || s.height > 1584.
                || !(0. ..=s.height / 2.).contains(&s.header_distance)
                || !(0. ..=s.height / 2.).contains(&s.footer_distance)
            {
                return Err(NO_ROOM);
            }
        }
        Ok(())
    }
    fn slot(&mut self, at: StoryAt) -> &mut Option<String> {
        let s = self.get_mut(at.section);
        let set = if at.header {
            &mut s.headers
        } else {
            &mut s.footers
        };
        &mut set[at.which]
    }
    /// Name another part for a section and for those after it that show the
    /// same one because they say nothing of their own.
    fn name(&mut self, mut at: StoryAt, part: Option<String>) {
        let old = self.slot(at).clone();
        while at.section < self.count() && *self.slot(at) == old {
            self.slot(at).clone_from(&part);
            at.section += 1
        }
    }
}

/// The part a section names for a header or footer.
fn part(s: &Section, header: bool, which: usize) -> Option<&String> {
    let set = if header { &s.headers } else { &s.footers };
    set[which].as_ref()
}

impl EditSession {
    /// The index of the section a block is in. The last section comes after
    /// the ends of the others.
    pub fn section_of(&self, block: usize) -> usize {
        self.doc
            .sections
            .iter()
            .position(|(end, _)| *end > block)
            .unwrap_or(self.doc.sections.len())
    }
    pub fn section(&self, index: usize) -> &Section {
        self.doc
            .sections
            .get(index)
            .map_or(&self.doc.section, |(_, s)| s)
    }

    fn change_pages(&mut self, mut now: Pages) {
        self.break_typing_coalesce();
        now.swap(&mut self.doc);
        self.record_change(UndoPayload::Pages(Box::new(now)), true);
        self.last_change = None;
    }

    /// Replace text in the body, as [`replace_in_text`](Self::replace_in_text)
    /// does, and in the headers and footers that are shown, all in one step.
    /// `find` gives the matches in a header. It looks at all of them before
    /// anything changes, and nothing does when it fails. Also gives how many
    /// matches there were in headers, and how many of them were replaced.
    pub fn replace_everywhere(
        &mut self,
        found: &[TextMatch],
        find: impl Fn(&Document) -> Result<Vec<TextMatch>>,
        with: impl Fn(&str, Range<usize>) -> String,
    ) -> Result<(Replaced, [usize; 2])> {
        let headers = self.find_in_headers(find)?;
        let body = self.replace_in_text(found, &with)?;
        let counts = self.replace_in_headers(headers, with, |_, _| Ok(()));
        if counts[1] > 0 && !body.is_empty() {
            self.join_steps()
        }
        Ok((body, counts))
    }

    /// The same, and `dress` then gives a look to what was replaced, in the
    /// body and in each header by itself. The last argument says that it is in
    /// a header. All of it is one step to undo.
    pub fn replace_and_format(
        &mut self,
        found: &[TextMatch],
        find: impl Fn(&Document) -> Result<Vec<TextMatch>>,
        with: impl Fn(&str, Range<usize>) -> String,
        dress: impl Fn(&mut EditSession, &Replaced, bool) -> Result<()>,
    ) -> Result<(Replaced, [usize; 2])> {
        let headers = self.find_in_headers(find)?;
        let mut out = Default::default();
        self.edit_together(|edit| {
            let body = edit.replace_in_text(found, &with)?;
            dress(edit, &body, false)?;
            let dress = |own: &mut EditSession, done: &Replaced| dress(own, done, true);
            let counts = edit.replace_in_headers(headers, with, dress);
            out = (body, counts);
            Ok(())
        })?;
        tracing::info!(
            replaced = out.0.len(),
            in_headers = out.1[1],
            "text replaced with a look"
        );
        Ok(out)
    }

    /// The headers and footers that are shown and have a match. Nothing is
    /// changed.
    fn find_in_headers(
        &self,
        find: impl Fn(&Document) -> Result<Vec<TextMatch>>,
    ) -> Result<InHeaders> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = InHeaders::default();
        // Unpacking a large file for each of its headers would take long.
        let parts = OnceCell::new();
        for section in 0..=self.doc.sections.len() {
            for (header, which) in [true, false]
                .into_iter()
                .flat_map(|header| [EVERY, FIRST, EVEN].map(|which| (header, which)))
            {
                let s = self.section(section);
                if which == FIRST && !s.first || which == EVEN && !s.even {
                    continue;
                }
                let Some(name) = part(s, header, which).cloned() else {
                    continue;
                };
                // Reading a header takes longer than looking at its text.
                let mut text = Document::default();
                let shown = self.doc.running.get(&name).into_iter().flatten();
                text.blocks = shown
                    .map(|p| Block::Paragraph(Box::new(p.clone())))
                    .collect();
                if !seen.insert(name.clone()) {
                    continue;
                }
                let there = find(&text)?.len();
                if there == 0 {
                    continue;
                }
                let at = StoryAt {
                    section,
                    header,
                    which,
                };
                // One that can't be opened is left as it is, and counted.
                let Ok((name, story)) = self.open_story_from(&parts, at, 1, 1, 1) else {
                    out.closed += there;
                    continue;
                };
                let matches = find(&story.doc)?;
                out.stories.push((name, story, matches));
            }
        }
        Ok(out)
    }

    /// The body has changed by now: a header that can't be changed is left as
    /// it is, and counted.
    fn replace_in_headers(
        &mut self,
        headers: InHeaders,
        with: impl Fn(&str, Range<usize>) -> String,
        dress: impl Fn(&mut EditSession, &Replaced) -> Result<()>,
    ) -> [usize; 2] {
        let mut now = Pages::of(&self.doc);
        let mut counts = [headers.closed, 0];
        for (name, story, matches) in headers.stories {
            counts[0] += matches.len();
            let mut own = Self::from_document(story.doc.clone());
            if own.ensure_editable().is_err() {
                continue;
            }
            let done = match own.replace_in_text(&matches, &with) {
                Ok(done) if !done.is_empty() => done,
                _ => continue,
            };
            if dress(&mut own, &done).is_err() {
                continue;
            }
            counts[1] += done.len();
            let doc = own.document().clone();
            now.running.insert(name.clone(), paragraphs(&doc));
            let base = story.base.clone();
            now.stories.insert(name, Arc::new(Story { base, doc }));
        }
        if counts[1] > 0 {
            self.change_pages(now);
        }
        counts
    }

    /// Apply a document-wide background without changing the text selection.
    pub fn set_page_design(&mut self, design: crate::PageDesign) -> Result<()> {
        self.ensure_editable()?;
        if self.doc.design != design {
            let mut now = Pages::of(&self.doc);
            now.design = design;
            self.change_pages(now);
        }
        Ok(())
    }
    /// Word stores automatic hyphenation on the document. Paragraphs may opt out.
    pub fn set_hyphenation(&mut self, value: crate::Hyphenation) -> Result<()> {
        self.ensure_editable()?;
        if value != self.doc.hyphenation {
            let mut now = Pages::of(&self.doc);
            now.hyphenation = value;
            self.change_pages(now);
        }
        Ok(())
    }

    pub fn set_line_numbers(
        &mut self,
        sections: std::ops::RangeInclusive<usize>,
        value: Option<crate::LineNumbers>,
    ) -> Result<()> {
        self.ensure_editable()?;
        let mut now = Pages::of(&self.doc);
        if sections.is_empty() || *sections.end() >= now.count() {
            return Err("invalid section");
        }
        let mut changed = false;
        for index in sections {
            let section = now.get_mut(index);
            changed |= section.line_numbers != value;
            section.line_numbers = value;
        }
        if changed {
            self.change_pages(now);
        }
        Ok(())
    }

    /// Apply a column preset (1–3 equal, 4 narrow left, 5 narrow right,
    /// or zero to retain the imported widths) as one undoable change.
    pub fn set_columns(
        &mut self,
        sections: std::ops::RangeInclusive<usize>,
        preset: u8,
        separator: bool,
        rtl: bool,
    ) -> Result<()> {
        self.ensure_editable()?;
        let mut now = Pages::of(&self.doc);
        if *sections.start() >= now.count() || preset > 5 || sections.is_empty() {
            return Err("invalid section");
        }
        for i in sections.take_while(|&i| i <= self.doc.sections.len()) {
            let s = now.get_mut(i);
            s.rtl = Some(rtl);
            s.column_separator = separator;
            if preset != 0 {
                s.columns = Some(if preset > 3 { 2 } else { preset.into() });
                s.column_sizes.clear();
                s.column_gap = Some(36.);
                if preset > 3 {
                    // Split in whole twips so both widths survive Word's
                    // integer serialization and add up to the available space.
                    let available = ((s.width - s.margins[1] - s.margins[3] - 36.) * 20.)
                        .round()
                        .max(60.);
                    let narrow = (available / 3.).round();
                    let first = if (preset == 4) != rtl {
                        narrow
                    } else {
                        available - narrow
                    };
                    s.column_sizes = vec![(first / 20., 36.), ((available - first) / 20., 0.)];
                }
            }
        }
        self.change_pages(now);
        Ok(())
    }
    /// Set the paper and the margins of some sections.
    pub fn set_page_setup(
        &mut self,
        sections: std::ops::RangeInclusive<usize>,
        setup: PageSetup,
    ) -> Result<()> {
        self.ensure_editable()?;
        let mut now = Pages::of(&self.doc);
        now.set_up(sections, setup)?;
        self.change_pages(now);
        Ok(())
    }

    /// Set the paper and the margins of the pages from this block on, as one
    /// step. The block starts a page. Gives the index of its section.
    pub fn set_page_setup_from(&mut self, block: usize, setup: PageSetup) -> Result<usize> {
        self.ensure_editable()?;
        let index = self.section_of(block);
        Pages::of(&self.doc).set_up(index..=usize::MAX, setup)?;
        let (block, joined) = self.take_break_before(block)?;
        let mut now = Pages::of(&self.doc);
        let index = self.split_section(&mut now, block);
        now.set_up(index..=usize::MAX, setup)?;
        self.change_pages(now);
        if joined {
            self.join_steps()
        }
        Ok(index)
    }

    /// End a section before this block, so that the pages from there on can
    /// have a setup of their own. Gives the index of the section that starts
    /// there, which may have done so already.
    pub fn start_section(&mut self, block: usize) -> Result<usize> {
        self.ensure_editable()?;
        let (block, joined) = self.take_break_before(block)?;
        let mut now = Pages::of(&self.doc);
        let index = self.split_section(&mut now, block);
        if now.count() > self.doc.sections.len() + 1 {
            self.change_pages(now);
            if joined {
                self.join_steps()
            }
        }
        Ok(index)
    }
    /// A section starts a page, so a page break right before it goes: the two
    /// would leave an empty page. Gives where the block is then, and whether
    /// there was a break.
    fn take_break_before(&mut self, block: usize) -> Result<(usize, bool)> {
        if self.doc.sections.iter().any(|(end, _)| *end == block) {
            return Ok((block, false));
        }
        let there = |i: usize| self.doc.blocks.get(i);
        let before = block.checked_sub(1).and_then(there);
        if !matches!(
            (before, there(block)),
            (Some(Block::Break), Some(Block::Paragraph(_)))
        ) {
            return Ok((block, false));
        }
        self.merge_with_previous(block)?;
        Ok((block - 1, true))
    }
    fn split_section(&self, now: &mut Pages, block: usize) -> usize {
        let index = self.section_of(block);
        let start = index
            .checked_sub(1)
            .map_or(0, |before| self.doc.sections[before].0);
        if block == start || block >= self.doc.blocks.len() {
            return index;
        }
        let mut before = now.get(index).clone();
        before.added = true;
        now.sections.insert(index, (block, before));
        let next = now.get_mut(index + 1);
        next.continuous = false;
        next.parity = None;
        next.page_start = None;
        index + 1
    }

    /// Change the start of this section, or remove its preceding boundary.
    pub fn set_section_options(
        &mut self,
        index: usize,
        kind: usize,
        format: Option<&'static str>,
        start: Option<u32>,
        vertical: &'static str,
    ) -> Result<()> {
        self.ensure_editable()?;
        let mut now = Pages::of(&self.doc);
        if index >= now.count() {
            return Err("invalid section");
        }
        if kind == 4 && index > 0 {
            let (_, previous) = now.sections.remove(index - 1);
            let merged = now.get_mut(index - 1);
            merged.continuous = previous.continuous;
            merged.parity = previous.parity;
            merged.page_start = previous.page_start;
        } else {
            let section = now.get_mut(index);
            if index > 0 {
                section.continuous = kind == 1;
                section.parity = match kind {
                    2 => Some(true),
                    3 => Some(false),
                    _ => None,
                };
            }
            section.page_format = format;
            section.page_start = start;
            section.vertical = vertical;
        }
        self.change_pages(now);
        Ok(())
    }

    /// Give the first page of a section headers and footers of its own.
    pub fn set_first_page(&mut self, section: usize, on: bool) -> Result<()> {
        self.ensure_editable()?;
        let mut now = Pages::of(&self.doc);
        now.get_mut(section).first = on;
        self.change_pages(now);
        Ok(())
    }

    /// Give even pages headers and footers of their own, in all of the
    /// document: the file has one setting for that.
    pub fn set_even_pages(&mut self, on: bool) -> Result<()> {
        self.ensure_editable()?;
        let mut now = Pages::of(&self.doc);
        for index in 0..now.count() {
            now.get_mut(index).even = on
        }
        self.change_pages(now);
        Ok(())
    }

    /// Whether a section shows the header or footer of the one before it.
    pub fn linked(&self, at: StoryAt) -> bool {
        at.section.checked_sub(1).is_some_and(|before| {
            part(self.section(before), at.header, at.which)
                == part(self.section(at.section), at.header, at.which)
        })
    }

    /// Show the header or footer of the section before, or a copy of it that
    /// can change on its own.
    pub fn set_linked(&mut self, at: StoryAt, on: bool) -> Result<()> {
        self.ensure_editable()?;
        if at.section == 0 || self.linked(at) == on {
            return Ok(());
        }
        let mut now = Pages::of(&self.doc);
        if on {
            let before = part(self.section(at.section - 1), at.header, at.which).cloned();
            now.name(at, before);
        } else {
            let old = part(self.section(at.section), at.header, at.which).cloned();
            let name = self.new_part(at.header)?;
            let story = match old.as_ref().and_then(|old| self.doc.stories.get(old)) {
                Some(story) => story.clone(),
                None => {
                    let rtl = self.section(at.section).rtl == Some(true);
                    let base = match &old {
                        Some(old) => pages::Base::Part(old.as_str().into()),
                        None => pages::Base::Blank { rtl },
                    };
                    Arc::new(Story {
                        doc: pages::read(&pages::parts(&self.doc)?, &base)?,
                        base,
                    })
                }
            };
            now.running.insert(name.clone(), paragraphs(&story.doc));
            now.stories.insert(name.clone(), story);
            now.name(at, Some(name));
        }
        self.change_pages(now);
        Ok(())
    }

    /// A name for a new part that the package has no other use for.
    fn new_part(&self, header: bool) -> Result<String> {
        let parts = match &self.doc.origin {
            Some(origin) => crate::package::unpack(&origin.0)?,
            None => Default::default(),
        };
        let folder = crate::parse::main_part(&parts)?
            .map_or_else(|| "word/".into(), |path| crate::parse::directory(&path));
        let kind = if header { "header" } else { "footer" };
        (1..)
            .map(|n| format!("{folder}{kind}{n}.xml"))
            .find(|name| {
                !self.doc.running.contains_key(name)
                    && !parts.keys().any(|part| part.eq_ignore_ascii_case(name))
            })
            .ok_or("invalid entry name")
    }

    /// Open a header or footer to edit it. Its page fields show `page` and
    /// `pages`. One that does not exist yet is empty. Gives its name too.
    pub fn open_story(
        &self,
        at: StoryAt,
        page: usize,
        pages: usize,
    ) -> Result<(String, Arc<Story>)> {
        self.open_story_with_section_count(at, page, pages, pages)
    }

    /// Open a running story with both totals from the current pagination.
    pub fn open_story_with_section_count(
        &self,
        at: StoryAt,
        page: usize,
        pages: usize,
        section_pages: usize,
    ) -> Result<(String, Arc<Story>)> {
        self.open_story_from(&OnceCell::new(), at, page, pages, section_pages)
    }
    /// Open the running text with the same numbering as the displayed page.
    pub fn open_story_on(
        &self,
        at: StoryAt,
        page: usize,
        layout: &crate::DocumentLayout,
    ) -> Result<(String, Arc<Story>)> {
        let (name, mut story) = self.open_story(at, page + 1, layout.pages().len())?;
        if let Some(numbers) = layout.numbers_on(&self.doc, page) {
            let update = |p: &mut Paragraph| {
                for r in &mut p.runs {
                    if let Some(text) = r
                        .format
                        .field
                        .and_then(|field| numbers.display(field, &r.text))
                    {
                        r.text = text
                    }
                }
            };
            for block in &mut Arc::make_mut(&mut story).doc.blocks {
                match block {
                    Block::Paragraph(p) => update(p),
                    Block::Table(rows) => rows
                        .iter_mut()
                        .flatten()
                        .flat_map(|c| &mut c.paragraphs)
                        .for_each(update),
                    Block::Break => {}
                }
            }
        }
        Ok((name, story))
    }
    /// The same, with the parts of the file kept for the next one.
    fn open_story_from(
        &self,
        parts: &OnceCell<Result<package::Parts>>,
        at: StoryAt,
        page: usize,
        pages: usize,
        section_pages: usize,
    ) -> Result<(String, Arc<Story>)> {
        let read = |base: &pages::Base| {
            let parts = parts.get_or_init(|| pages::parts(&self.doc));
            pages::read(parts.as_ref().map_err(|e| *e)?, base)
        };
        self.ensure_editable()?;
        let section = self.section(at.section);
        let old = part(section, at.header, at.which);
        let (name, mut story) = match old {
            Some(old) => match self.doc.stories.get(old) {
                Some(story) => (old.clone(), (**story).clone()),
                None if self.doc.odt_origin.is_some() && old.starts_with("odt:") => {
                    let blocks = self.doc.story_blocks(old).map_or_else(
                        || {
                            self.doc.running[old]
                                .iter()
                                .cloned()
                                .map(|p| Block::Paragraph(Box::new(p)))
                                .collect()
                        },
                        <[Block]>::to_vec,
                    );
                    let doc = Document {
                        blocks,
                        gap: self.doc.gap,
                        ..Default::default()
                    };
                    (
                        old.clone(),
                        Story {
                            doc,
                            base: pages::Base::Blank {
                                rtl: section.rtl == Some(true),
                            },
                        },
                    )
                }
                None => {
                    let base = pages::Base::Part(old.as_str().into());
                    let doc = read(&base)?;
                    (old.clone(), Story { doc, base })
                }
            },
            None => {
                let base = pages::Base::Blank {
                    rtl: section.rtl == Some(true) || self.starts_rtl(at.section),
                };
                let doc = read(&base)?;
                (self.new_part(at.header)?, Story { doc, base })
            }
        };
        for block in &mut story.doc.blocks {
            match block {
                Block::Paragraph(p) => number_fields(p, page, pages, section_pages),
                Block::Table(rows) => rows
                    .iter_mut()
                    .flatten()
                    .flat_map(|cell| &mut cell.paragraphs)
                    .for_each(|p| number_fields(p, page, pages, section_pages)),
                Block::Break => {}
            }
        }
        Ok((name, Arc::new(story)))
    }

    /// Whether the first text of a section runs from right to left. Few
    /// Arabic documents say so of the section itself.
    fn starts_rtl(&self, section: usize) -> bool {
        let before = section
            .checked_sub(1)
            .and_then(|i| self.doc.sections.get(i));
        let from = before.map_or(0, |(end, _)| *end);
        let paragraphs = || {
            self.doc.blocks.iter().skip(from).filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
        };
        // A template can have no text yet. Its first paragraph says it then.
        paragraphs()
            .find(|p| p.runs.iter().any(|r| !r.text.trim().is_empty()))
            .or_else(|| paragraphs().next())
            .is_some_and(|p| p.format.bidi == Some(true))
    }

    /// Put an edited header or footer back, as one step. `name` and `story`
    /// are those [`open_story`](Self::open_story) gave, and `doc` is the
    /// document it was edited to.
    pub fn put_story(
        &mut self,
        mut at: StoryAt,
        name: String,
        story: &Story,
        doc: Document,
    ) -> Result<()> {
        self.ensure_editable()?;
        let old = part(self.section(at.section), at.header, at.which).cloned();
        let mut now = Pages::of(&self.doc);
        now.running.insert(name.clone(), paragraphs(&doc));
        now.stories.insert(
            name.clone(),
            Arc::new(Story {
                base: story.base.clone(),
                doc,
            }),
        );
        if old.as_ref() != Some(&name) {
            // A section that has none goes with those before it.
            while let Some(section) = at.section.checked_sub(1) {
                if now.slot(StoryAt { section, ..at }).is_some() {
                    break;
                }
                at.section = section
            }
            now.name(at, Some(name));
        }
        self.change_pages(now);
        Ok(())
    }

    /// Show other paragraphs in a header or footer for now, without a step to
    /// undo. Gives those that were there.
    pub fn show_running(
        &mut self,
        name: &str,
        paragraphs: Option<Vec<Paragraph>>,
    ) -> Option<Vec<Paragraph>> {
        match paragraphs {
            Some(paragraphs) => self.doc.running.insert(name.to_owned(), paragraphs),
            None => self.doc.running.remove(name),
        }
    }

    /// Put a field that shows the page number, or the number of pages, in the
    /// text. `result` is what it shows now: its digits are those it goes on
    /// using. Gives the place after it.
    pub fn insert_page_field(
        &mut self,
        pos: DocPos,
        field: PageField,
        result: &str,
    ) -> Result<DocPos> {
        self.insert_cached_field(pos, Some(field), None, result)
    }

    pub(super) fn insert_cached_field(
        &mut self,
        pos: DocPos,
        field: Option<PageField>,
        code: Option<Arc<str>>,
        result: &str,
    ) -> Result<DocPos> {
        self.ensure_editable()?;
        let at = (pos.block, None);
        let pos = self.clear_of_objects(self.clamp_pos(pos)?, true);
        let para =
            replace::paragraph_at(&self.doc, at).ok_or("position is not inside a paragraph")?;
        if self.text_bytes + result.len() > MAX_DOC_BYTES
            || paragraph_text_bytes(para) + result.len() > MAX_PARAGRAPH_BYTES
        {
            return Err("inserted text exceeds size limit");
        }
        if locks::touches(para, pos.offset..pos.offset) {
            return Err(locks::LOCKED);
        }
        let (left, right) = split_runs_at(para, pos.offset);
        let control = |r: Option<&Run>| r.map_or(0, |r| r.format.control);
        let inside = control(left.last());
        if inside != 0 && inside == control(right.first()) {
            return Err("position is not inside a paragraph");
        }
        let mut format = inherited([left.last(), right.first()], (&left, &right), &para.format);
        format = links::unlinked(format, &para.format);
        format.object = pictures::next_object(&self.doc);
        format.run = 0;
        format.control = 0;
        format.field = field;
        format.reference = code.as_deref().and_then(crate::Reference::word);
        format.field_code = code;
        format.field_continuation = false;
        let mut next = para.clone();
        next.runs = left;
        next.runs.push(Run {
            text: result.to_owned(),
            format,
            picture: None,
        });
        next.runs.extend(right);
        shift_graphics(&mut next, pos.offset, result.len());
        let text_bytes = self.text_bytes + result.len();
        let word_count = (self.word_count + paragraph_word_count(&next))
            .saturating_sub(paragraph_word_count(para));
        self.put_paragraphs(vec![(at, next)], text_bytes, word_count);
        Ok(DocPos::new(pos.block, pos.offset + result.len()))
    }

    /// Change the digits of the page fields in the text to Arabic (`٣`) or
    /// Western (`3`) ones. Gives whether there was one to change.
    pub fn set_field_digits(&mut self, arabic: bool) -> Result<bool> {
        self.ensure_editable()?;
        let mut fresh = vec![];
        let mut grown = 0isize;
        let mut change = |at: ParagraphAt, p: &Paragraph| {
            let mut next = p.clone();
            for r in &mut next.runs {
                if r.format.field.is_some() {
                    let text = digits(&western(&r.text), arabic);
                    grown += text.len() as isize - r.text.len() as isize;
                    r.text = text
                }
            }
            if next.runs.iter().zip(&p.runs).any(|(a, b)| a.text != b.text) {
                fresh.push((at, next))
            }
        };
        for (b, block) in self.doc.blocks.iter().enumerate() {
            match block {
                Block::Paragraph(p) => change((b, None), p),
                Block::Table(rows) => {
                    for (r, row) in rows.iter().enumerate() {
                        for (c, cell) in row.iter().enumerate() {
                            for (i, p) in cell.paragraphs.iter().enumerate() {
                                change((b, Some((r, c, i))), p)
                            }
                        }
                    }
                }
                Block::Break => {}
            }
        }
        if fresh.is_empty() {
            return Ok(false);
        }
        let text_bytes = self.text_bytes.saturating_add_signed(grown);
        self.put_paragraphs(fresh, text_bytes, self.word_count);
        Ok(true)
    }
}

/// The paragraphs of a header, as the pages show them.
pub fn paragraphs(doc: &Document) -> Vec<Paragraph> {
    let mut out = vec![];
    for block in &doc.blocks {
        match block {
            Block::Paragraph(p) => out.push((**p).clone()),
            Block::Table(rows) => out.extend(
                rows.iter()
                    .flatten()
                    .flat_map(|cell| cell.paragraphs.iter().cloned()),
            ),
            Block::Break => {}
        }
    }
    out
}

fn western(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '٠'..='٩' => (b'0' + (c as u32 - '٠' as u32) as u8) as char,
            '۰'..='۹' => (b'0' + (c as u32 - '۰' as u32) as u8) as char,
            c => c,
        })
        .collect()
}
/// A number in Arabic (`٣`) or Western (`3`) digits.
pub fn digits(number: &str, arabic: bool) -> String {
    number
        .chars()
        .map(|c| match c {
            '0'..='9' if arabic => char::from_u32('٠' as u32 + (c as u32 - '0' as u32)),
            c => Some(c),
        })
        .map(|c| c.unwrap_or('0'))
        .collect()
}
/// A page number in the digits that a field used before.
pub(crate) fn like(number: usize, before: &str) -> String {
    let zero = before.chars().find_map(|c| match c {
        '٠'..='٩' => Some('٠'),
        '۰'..='۹' => Some('۰'),
        _ => None,
    });
    let text = number.to_string();
    match zero {
        None => text,
        Some(zero) => text
            .bytes()
            .map(|b| char::from_u32(zero as u32 + u32::from(b - b'0')).unwrap_or('0'))
            .collect(),
    }
}
/// Show the number of the page in the fields of a paragraph.
fn number_fields(p: &mut Paragraph, page: usize, pages: usize, section_pages: usize) {
    p.runs
        .retain(|r| r.format.field.is_none() || !r.format.field_continuation);
    for r in &mut p.runs {
        match r.format.field {
            Some(PageField::Page) => r.text = like(page, &r.text),
            Some(PageField::NumPages) => r.text = like(pages, &r.text),
            Some(PageField::SectionPages) => r.text = like(section_pages, &r.text),
            None => {}
        }
    }
}
