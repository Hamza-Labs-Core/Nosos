// SPDX-License-Identifier: MPL-2.0
//! A page with its header or footer open for editing.
use super::*;
use crate::edit::{StoryAt, EVEN, EVERY, FIRST};

/// A header or footer takes no more than this part of the page.
pub const STORY_TOO_TALL: &str = "the header or footer is too tall";

impl DocumentLayout {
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
            if let Item::Glyphs { origin, glyphs, .. } = item {
                let size = glyphs.first().map_or(12., |g| g.size);
                let [top, bottom] = band.unwrap_or([f32::MAX, 0.]);
                band = Some([
                    top.min(origin[1] - size),
                    bottom.max(origin[1] + size * 0.3),
                ])
            }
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
    let height = bottom(&layout) - doc.section.margins[0] + after;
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
