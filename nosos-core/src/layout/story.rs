// SPDX-License-Identifier: MPL-2.0
//! A page with its header or footer open for editing.
use super::*;
use crate::edit::{StoryAt, EVEN, EVERY, FIRST};

/// A header or footer takes no more than this part of the page.
pub const STORY_TOO_TALL: &str = "the header or footer is too tall";

/// A running table uses the ordinary block pager, with no running parts
/// of its own. Keep its display list separate from editable body lines.
pub(super) struct Template {
    page: Page,
    height: f32,
    cost: usize,
    plain: usize,
}

impl<'a> Pager<'a> {
    pub(super) fn draw_story(
        &mut self,
        blocks: &'a [Block],
        header: bool,
        text: &'a [Paragraph],
    ) -> Result<()> {
        let s = self.section;
        let limit = (s.height * 0.45).max(32.);
        let key: Running = (
            blocks.as_ptr() as usize,
            blocks.len(),
            self.width.to_bits(),
            limit.to_bits(),
            s.rtl,
            [self.left.to_bits(), s.width.to_bits()],
        );
        let template = if let Some(saved) = self.templates.get(&key) {
            saved.clone()
        } else {
            // Copy the source blocks only once per pagination pass, including
            // for a story whose page fields require fresh shaping.
            let (doc, dynamic) = self.story_docs.entry(key.0).or_insert_with(|| {
                let dynamic = text.iter().any(|p| {
                    p.runs.iter().any(|r| r.format.field.is_some())
                        || p.format
                            .graphics
                            .as_deref()
                            .unwrap_or_default()
                            .iter()
                            .any(|g| !g.textboxes.is_empty())
                });
                let doc = Document {
                    blocks: blocks.to_vec(),
                    compat: self.doc.compat,
                    hyphenation: self.doc.hyphenation,
                    directed_runs: self.doc.directed_runs,
                    gap: self.doc.gap,
                    default_tab_stop: self.doc.default_tab_stop,
                    ..Default::default()
                };
                (doc, dynamic)
            });
            let dynamic = *dynamic;
            doc.section = Section {
                width: s.width,
                height: s.height,
                margins: [0., s.margins[1], s.height - limit, self.left],
                rtl: s.rtl,
                ..Default::default()
            };
            let mut layout = DocumentLayout::with_hidden(doc, false, self.show_hidden)?;
            layout.running_page = Some(PageNumbers::for_page(
                self.doc,
                &self.page_starts,
                self.section_idx,
                self.pages.len(),
                self.total_pages,
                self.section_totals.get(self.section_idx).copied(),
            ));
            layout.total_pages = self.total_pages;
            layout.run_from(doc, None, None, None)?;
            self.saw_numpages |= layout.frontier.saw_numpages;
            self.running_shaped += layout.shaped;
            if self.over_running() {
                return Err("layout limit");
            }
            let start = &layout.page_starts[0];
            let template = Arc::new(Template {
                page: layout.pages.remove(0),
                height: layout.laid_height.clamp(0., limit),
                cost: start.cost,
                plain: start.plain_cost,
            });
            if !dynamic {
                self.templates.insert(key, template.clone());
            }
            template
        };
        self.clipped |= template.page.truncated;
        self.budget += template.plain;
        self.points += template.cost - template.plain;
        if self.over_budget() {
            return Err("layout limit");
        }
        // Keep a usable body even when both stories are taller than their bands.
        let height = template.height;
        let room = (self.bottom - self.top - 44.).max(0.);
        let y = if header {
            let start = s.header_distance.min((self.top + room - height).max(0.));
            self.top = self.top.max(start + height).min(self.top + room);
            start
        } else {
            let start = (s.height - s.footer_distance - height)
                .max(self.bottom - room)
                .min(s.height - height);
            self.bottom = self.bottom.min(start).max(self.bottom - room);
            start
        };
        let first = self.page().items.len();
        for mut item in template.page.items.iter().cloned() {
            lower(&mut item, y);
            if let Item::Glyphs { glyphs, .. } = &item {
                self.page_glyphs += glyphs.len();
            }
            if matches!(&item, Item::Image(r,data) if !self.picture(r.w*r.h,data.is_some())) {
                continue;
            }
            self.page().items.push(item);
        }
        let page = self.page();
        page.aside[usize::from(!header)] = [0..0, first..page.items.len()];
        let offset = page.text.len();
        page.text.push_str(&template.page.text);
        page.lines
            .extend(template.page.lines.iter().cloned().map(|mut line| {
                line.bounds.y += y;
                line.start += offset;
                line
            }));
        Ok(())
    }
}

impl DocumentLayout {
    /// Number of laid out pages that start in this section.
    pub fn section_page_count(&self, section: usize) -> usize {
        self.page_starts
            .iter()
            .filter(|p| p.section_idx == section && !p.blank)
            .count()
    }

    /// The header or footer that a page shows.
    pub fn story_on(&self, doc: &Document, page: usize, header: bool) -> Option<StoryAt> {
        let start = self.page_starts.get(page)?;
        if start.blank {
            return None;
        }
        let (_, _, s) = section_at(doc, start.section_idx);
        let which = if s.first && page == start.first_page {
            FIRST
        } else if s.even && (page + 1).is_multiple_of(2) {
            EVEN
        } else {
            EVERY
        };
        Some(StoryAt {
            section: start.section_idx,
            header,
            which,
        })
    }
}

impl Page {
    /// Where the header (`true`) or footer of the page is, from its top to
    /// its bottom, if it has text.
    pub fn story_band(&self, header: bool) -> Option<[f32; 2]> {
        let [_, front] = &self.aside[usize::from(!header)];
        let mut band: Option<[f32; 2]> = None;
        for item in &self.items[front.clone()] {
            let (a, b) = match item {
                Item::Glyphs { origin, glyphs, .. } => {
                    let size = glyphs.first().map_or(12., |g| g.size);
                    (origin[1] - size, origin[1] + size * 0.3)
                }
                Item::Rect(r, _)
                | Item::Drawing(r, _)
                | Item::Adjusted(r, _, _)
                | Item::Image(r, _) => (r.y, r.y + r.h),
                Item::Line(a, b, _) => (a[1].min(b[1]), a[1].max(b[1])),
                _ => continue,
            };
            let [top, bottom] = band.unwrap_or([f32::MAX, 0.]);
            band = Some([top.min(a), bottom.max(b)]);
        }
        band
    }
}

/// Lay out the header or footer `story` in its place on the page `under`,
/// which is drawn around it. The page of the layout is the whole page; its
/// lines are those of the header. Large text may go past the page.
pub fn story_layout(
    under: &Page,
    section: &Section,
    header: bool,
    story: &Document,
) -> Result<DocumentLayout> {
    story_layout_visible(under, section, header, story, false)
}
pub fn story_layout_visible(
    under: &Page,
    section: &Section,
    header: bool,
    story: &Document,
    show_hidden: bool,
) -> Result<DocumentLayout> {
    const LEAST: f32 = 32.;
    const HIGHEST: f32 = 2400.;
    let mut doc = story.clone();
    doc.sections.clear();
    doc.section = Section {
        first: false,
        even: false,
        headers: Default::default(),
        footers: Default::default(),
        columns: None,
        vertical: "top",
        ..section.clone()
    };
    let tall = section.height;
    let large = story.any_paragraph(super::large);
    if large {
        doc.section.height = HIGHEST
    }
    doc.section.margins[2] = 0.;
    doc.section.margins[0] = section.header_distance.min(tall / 2.);
    let lay = |doc: &Document| -> Result<DocumentLayout> {
        let mut layout = DocumentLayout::with_hidden(doc, true, show_hidden)?;
        layout.ensure_all(doc)?;
        Ok(layout)
    };
    let mut layout = lay(&doc)?;
    let after = match doc.blocks.last() {
        Some(Block::Paragraph(p)) => p.format.spacing[1].unwrap_or(0.),
        _ => 0.,
    };
    let bottom = |layout: &DocumentLayout| {
        let lines = layout.pages.first().map_or(&[][..], |p| &p.lines);
        lines
            .iter()
            .map(|l| l.bounds.y + l.bounds.h)
            .fold(0., f32::max)
    };
    let height = if story.blocks.iter().any(|b| matches!(b, Block::Table(_))) {
        layout.laid_height
    } else {
        bottom(&layout) - doc.section.margins[0] + after
    };
    if layout.pages.len() != 1 || layout.frontier.stopped || !large && height > tall * 0.45 {
        return Err(STORY_TOO_TALL);
    }
    // The same place that a page gives it.
    let foot = tall - section.margins[2];
    let start = if header {
        let lowest = (foot - 44. - height).max(4.);
        section.header_distance.clamp(4., lowest)
    } else {
        let lowest = (tall - height - 4.).max(4.);
        let highest = (section.margins[0] + 44.).min(lowest);
        (tall - section.footer_distance - height).clamp(highest, lowest)
    };
    let top = start.min(doc.section.height - LEAST - height).max(0.);
    if (top - doc.section.margins[0]).abs() > 0.01 {
        doc.section.margins[0] = top;
        layout = lay(&doc)?;
        if layout.pages.len() != 1 {
            return Err(STORY_TOO_TALL);
        }
    }
    let down = start - top;
    let page = &mut layout.pages[0];
    page.height = tall;
    if down.abs() > 0.01 {
        for item in &mut page.items {
            lower(item, down)
        }
        for line in &mut page.lines {
            line.bounds.y += down
        }
        for line in &mut layout.page_lines[0] {
            if let Some((_, _, _, area)) = &mut line.cell {
                area.y += down
            }
        }
    }
    let [behind, front] = &under.aside[usize::from(!header)];
    let rest = under
        .items
        .iter()
        .enumerate()
        .filter(|(i, _)| !behind.contains(i) && !front.contains(i));
    page.items.extend(rest.map(|(_, item)| item.clone()));
    page.truncated |= under.truncated;
    page.undrawn |= under.undrawn;
    Ok(layout)
}

pub(super) fn lower(item: &mut Item, down: f32) {
    match item {
        Item::Glyphs { origin, .. } => origin[1] += down,
        Item::Rect(r, _)
        | Item::Highlight(r, _)
        | Item::Drawing(r, _)
        | Item::Adjusted(r, _, _)
        | Item::Image(r, _)
        | Item::Link(r, _)
        | Item::Placeholder(r) => r.y += down,
        Item::Line(a, b, _) | Item::TextLine(a, b, _) => {
            a[1] += down;
            b[1] += down
        }
        Item::Leader(_, y, ..) => *y += down,
        Item::Path { commands, .. } => {
            for command in commands {
                match command {
                    PathCommand::MoveTo(a) | PathCommand::LineTo(a) => a[1] += down,
                    PathCommand::CubicTo(a, b, c) => {
                        a[1] += down;
                        b[1] += down;
                        c[1] += down
                    }
                    PathCommand::Close => {}
                }
            }
        }
    }
}
pub(super) fn shift(item: &mut Item, right: f32) {
    match item {
        Item::Glyphs { origin, .. } => origin[0] += right,
        Item::Rect(r, _)
        | Item::Highlight(r, _)
        | Item::Drawing(r, _)
        | Item::Adjusted(r, _, _)
        | Item::Image(r, _)
        | Item::Link(r, _)
        | Item::Placeholder(r) => r.x += right,
        Item::Line(a, b, _) | Item::TextLine(a, b, _) => {
            a[0] += right;
            b[0] += right
        }
        Item::Leader(x, ..) => {
            x.start += right;
            x.end += right
        }
        Item::Path { commands, .. } => {
            for command in commands {
                match command {
                    PathCommand::MoveTo(a) | PathCommand::LineTo(a) => a[0] += right,
                    PathCommand::CubicTo(a, b, c) => {
                        a[0] += right;
                        b[0] += right;
                        c[0] += right
                    }
                    PathCommand::Close => {}
                }
            }
        }
    }
}
