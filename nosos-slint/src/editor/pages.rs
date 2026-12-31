// SPDX-License-Identifier: MPL-2.0
//! Headers, footers and page setup.
//!
//! An open header or footer is a document of its own: it takes the place of
//! the body in the editor, on a page that shows the rest around it. When it is
//! closed, the body comes back with the changes in it, as one step.
use super::*;
use crate::{LineForm, MarginState, PageForm};
use nosos_core::{
    edit::{digits, PageSetup, StoryAt},
    story_layout_visible, PageField, Section, Story,
};
use nosos_core::{LineNumbers, LineRestart};

/// A page break was asked for in a header or footer.
pub(super) const NO_BREAK_HERE: &str = "a page break cannot stand here";
/// A page number goes in the text, not in a table or a form field.
pub(super) const NO_NUMBER_HERE: &str = "a page number cannot stand here";
/// The command is about a header or footer, and none is open.
pub(super) const NONE_OPEN: &str = "no header or footer is open";
/// What was typed is no length.
pub(super) const BAD_LENGTH: &str = "not a length for a page";

pub(super) const BAD_DESIGN: &str = "invalid page decoration";
pub(super) fn page_color(s: &str) -> Result<Option<nosos_core::Color>> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(BAD_DESIGN);
    }
    let [_, r, g, b] = u32::from_str_radix(s, 16)
        .map_err(|_| BAD_DESIGN)?
        .to_be_bytes();
    Ok(Some([r, g, b]))
}

fn read_design(form: &PageForm, old: &nosos_core::PageDesign) -> Result<nosos_core::PageDesign> {
    use nosos_core::{PageDesign, Watermark};
    let paper = page_color(&form.page_color)?;
    let border = page_color(&form.border_color)?;
    let text = form.watermark.as_str();
    let file = form.picture_path.trim();
    let watermark = match (text, file) {
        ("", "") => None,
        ("", "*") if matches!(old.watermark, Some(Watermark::Picture(_))) => old.watermark.clone(),
        ("", path) => Some(Watermark::Picture(crate::photo::watermark(path)?)),
        (t, "") if t.len() <= 512 && !t.chars().any(char::is_control) => {
            Some(Watermark::Text(t.into()))
        }
        _ => return Err(BAD_DESIGN),
    };
    Ok(PageDesign {
        paper,
        border,
        watermark,
    })
}

/// Points in a centimeter.
const CM: f32 = 72. / 2.54;
/// The kinds of paper to choose from, in points, upright.
const PAPERS: [[f32; 2]; 5] = [
    [595.3, 841.9],
    [841.9, 1190.55],
    [419.55, 595.3],
    [612., 792.],
    [612., 1008.],
];

/// A header or footer that is open, and the body meanwhile.
struct Open {
    body: EditSession,
    /// The pages of the body, with the header as it is now.
    layout: DocumentLayout,
    cursor: Cursor,
    history: HashMap<u64, selection::Snapshot>,
    pieces: selection::Pieces,
    page: usize,
    at: StoryAt,
    name: String,
    story: Arc<Story>,
    /// How far it reaches into the space of the body.
    reach: f32,
}

/// The header or footer that is open, if any.
#[derive(Default)]
pub(super) struct Margins {
    open: Option<Box<Open>>,
    /// The digits chosen for page numbers: Arabic or Western.
    arabic: Option<bool>,
}

/// The top and the bottom of the lines of a header or footer.
fn lines(layout: &DocumentLayout) -> [f32; 2] {
    let lines = layout.page(0).map_or(&[][..], |p| &p.lines);
    lines.iter().fold([f32::MAX, 0.], |[top, bottom], l| {
        [top.min(l.bounds.y), bottom.max(l.bounds.y + l.bounds.h)]
    })
}

impl Open {
    fn section(&self) -> &Section {
        self.body.section(self.at.section)
    }

    fn reach_of(&self, layout: &DocumentLayout) -> f32 {
        let s = self.section();
        let [top, bottom] = lines(layout);
        if self.at.header {
            (bottom - s.margins[0]).max(0.)
        } else {
            (s.height - s.margins[2] - top).max(0.)
        }
    }

    fn lay_once(&self, doc: &Document, show_hidden: bool) -> Result<DocumentLayout> {
        let under = self.layout.page(self.page).ok_or("page index")?;
        story_layout_visible(under, self.section(), self.at.header, doc, show_hidden)
    }

    /// Lay the header out on its page. The body makes room for a tall one.
    fn lay(&mut self, doc: &Document, show_hidden: bool) -> Result<DocumentLayout> {
        let layout = self.lay_once(doc, show_hidden)?;
        let reach = self.reach_of(&layout);
        if (reach - self.reach).abs() < 0.01 {
            return Ok(layout);
        }
        let mut whole = self.body.clone();
        whole.put_story(self.at, self.name.clone(), &self.story, doc.clone())?;
        self.layout = init_visible(whole.document(), show_hidden)?;
        self.page = self.page.min(self.layout.pages().len().saturating_sub(1));
        self.reach = reach;
        self.lay_once(doc, show_hidden)
    }
}

/// Whether the page numbers in these paragraphs are in Arabic digits, if there
/// are any.
fn arabic_fields<'a>(paragraphs: impl Iterator<Item = &'a Paragraph>) -> Option<bool> {
    paragraphs
        .flat_map(|p| &p.runs)
        .find(|r| r.format.field.is_some())
        .map(|r| r.text.chars().any(|c| matches!(c, '٠'..='٩' | '۰'..='۹')))
}

/// A length in centimeters, without needless zeros.
fn shown(points: f32) -> String {
    let text = format!("{:.2}", points / CM);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}
fn length(typed: &str) -> Result<f32> {
    pictures::centimeters(typed)
        .map(|v| v * CM)
        .ok_or(BAD_LENGTH)
}
fn paper(width: f32, height: f32) -> Option<usize> {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    PAPERS.iter().position(|[w, h]| {
        near(*w, width) && near(*h, height) || near(*h, width) && near(*w, height)
    })
}
fn write_form(form: &mut PageForm, setup: &PageSetup) {
    let [top, right, bottom, left] = setup.margins.map(|m| shown(m).into());
    (form.top, form.right, form.bottom, form.left) = (top, right, bottom, left);
    form.width = shown(setup.width).into();
    form.height = shown(setup.height).into();
    form.header = shown(setup.header_distance).into();
    form.footer = shown(setup.footer_distance).into();
    form.paper = paper(setup.width, setup.height).map_or(-1, |i| i as i32);
    form.wide = setup.width > setup.height;
}
/// What the form says. A field that was not touched keeps the exact length the
/// document has (`old`).
fn read_form(form: &PageForm, old: &PageSetup) -> Result<PageSetup> {
    let read = |typed: &SharedString, old: f32| {
        if *typed == shown(old) {
            Ok(old)
        } else {
            length(typed)
        }
    };
    let [top, right, bottom, left] = old.margins;
    let mut setup = PageSetup {
        width: read(&form.width, old.width)?,
        height: read(&form.height, old.height)?,
        margins: [
            read(&form.top, top)?,
            read(&form.right, right)?,
            read(&form.bottom, bottom)?,
            read(&form.left, left)?,
        ],
        header_distance: read(&form.header, old.header_distance)?,
        footer_distance: read(&form.footer, old.footer_distance)?,
    };
    if (setup.width, setup.height) != (old.width, old.height) {
        if let Some(i) = paper(setup.width, setup.height) {
            let [w, h] = PAPERS[i];
            (setup.width, setup.height) = if setup.width > setup.height {
                (h, w)
            } else {
                (w, h)
            }
        }
    }
    Ok(setup)
}

impl EditorController {
    /// The document, also while its header is open.
    pub(super) fn body(&self) -> &EditSession {
        self.margins.open.as_ref().map_or(&self.edit, |o| &o.body)
    }
    /// The caret in the text, also while a header is open.
    pub(super) fn body_cursor(&self) -> Cursor {
        self.margins.open.as_ref().map_or(self.cursor, |o| o.cursor)
    }
    pub(super) fn in_margin(&self) -> bool {
        self.margins.open.is_some()
    }
    /// Something is not in the file yet.
    pub(super) fn dirty(&self) -> bool {
        self.security.changed || self.body().is_dirty() || self.in_margin() && self.edit.is_dirty()
    }
    /// The number of pages, and a page as it is now.
    pub(super) fn page_count(&self) -> usize {
        self.body_layout().pages().len()
    }
    /// The pages of the document, also while its header is open.
    pub(super) fn body_layout(&self) -> &DocumentLayout {
        let open = self.margins.open.as_ref();
        open.map_or(&self.layout, |o| &o.layout)
    }
    /// How far the open header reaches into the pages.
    pub(super) fn margin_reach(&self) -> f32 {
        self.margins.open.as_ref().map_or(0., |o| o.reach)
    }
    pub(super) fn sheet(&self, page: usize) -> Option<&Page> {
        match &self.margins.open {
            Some(open) if open.page != page => open.layout.page(page),
            Some(_) => self.layout.page(0),
            None => self.layout.page(page),
        }
    }
    /// The page on screen, as the document counts them.
    pub(super) fn page_shown(&self) -> usize {
        let open = self.margins.open.as_ref();
        open.map_or_else(|| self.shown(), |o| o.page)
    }
    /// The section whose pages hold this block.
    pub(super) fn section_here(&self, block: usize) -> &Section {
        match &self.margins.open {
            Some(open) => open.section(),
            None => self.edit.section(self.edit.section_of(block)),
        }
    }

    pub(super) fn toggle_hidden(&mut self) -> Result<()> {
        let show = !self.show_hidden;
        let layout = if let Some(open) = &mut self.margins.open {
            let body = init_visible(open.body.document(), show)?;
            let page = open.page.min(body.pages().len().saturating_sub(1));
            let under = body.page(page).ok_or("page index")?;
            let layout = story_layout_visible(
                under,
                open.section(),
                open.at.header,
                self.edit.document(),
                show,
            )?;
            open.layout = body;
            open.page = page;
            layout
        } else {
            self.view_layout(self.mode, self.zoom, show)?
        };
        if layout.layout_stopped() {
            return Err("Edit exceeds layout limits. The document is unchanged.");
        }
        self.layout = layout;
        self.show_hidden = show;
        self.frame = None;
        self.flow.forget();
        self.preview = None;
        self.found = None;
        Ok(())
    }
    /// Lay out what is being edited, all of it.
    pub(super) fn laid_out(&mut self) -> Result<DocumentLayout> {
        match &mut self.margins.open {
            Some(open) => open.lay(self.edit.document(), self.show_hidden),
            None => self.view_layout(self.mode, self.zoom, self.show_hidden),
        }
    }

    /// The document with the open header in it, for a recovery copy, and what
    /// tells two of them apart.
    pub(super) fn whole(&self) -> (Option<EditSession>, u64) {
        let Some(open) = self.margins.open.as_ref().filter(|_| self.edit.is_dirty()) else {
            return (None, 0);
        };
        let mut whole = open.body.clone();
        let doc = self.edit.document().clone();
        let put = whole.put_story(open.at, open.name.clone(), &open.story, doc);
        (put.ok().map(|()| whole), self.edit.revision())
    }

    /// Open the header or footer of a page.
    fn open_margin(&mut self, page: usize, header: bool) -> Result<()> {
        if let Some(reason) = self.view_only {
            return Err(reason);
        }
        if self.restricted {
            return Err(RESTRICTED);
        }
        if !self.signature_told && self.edit.document().is_signed() {
            self.signature_told = true;
            return Err(SIGN_FIRST);
        }
        self.close_margin()?;
        let pages = self.layout.pages().len();
        let page = page.min(pages.saturating_sub(1));
        let at = self
            .layout
            .story_on(self.edit.document(), page, header)
            .ok_or("page index")?;
        let (name, story) = self.edit.open_story_on(at, page, &self.layout)?;
        let own = EditSession::from_document(story.doc.clone());
        own.ensure_editable()?;
        let under = self.layout.page(page).ok_or("page index")?;
        let section = self.edit.section(at.section);
        let layout =
            story_layout_visible(under, section, header, own.document(), self.show_hidden)?;
        let (first_page, first_line) = layout.first_line().ok_or(NO_TEXT)?;
        let mut open = Box::new(Open {
            body: std::mem::replace(&mut self.edit, own),
            layout: std::mem::replace(&mut self.layout, layout),
            cursor: std::mem::take(&mut self.cursor),
            history: std::mem::take(&mut self.history),
            pieces: std::mem::take(&mut self.pieces),
            page,
            at,
            name,
            story,
            reach: 0.,
        });
        open.reach = open.reach_of(&self.layout);
        self.margins.open = Some(open);
        self.turned();
        self.go(first_page, first_line, 0, None, false)
    }

    /// Another document is in the editor: nothing drawn or found counts.
    fn turned(&mut self) {
        self.viewed = None;
        self.typing = None;
        self.frame = None;
        self.preview = None;
        self.found = None;
    }

    /// Go back to the body, with what was changed in the header.
    pub(super) fn close_margin(&mut self) -> Result<()> {
        let Some(open) = self.margins.open.take() else {
            return Ok(());
        };
        let Open {
            body,
            layout,
            cursor,
            history,
            pieces,
            page,
            at,
            name,
            story,
            reach,
        } = *open;
        let own = std::mem::replace(&mut self.edit, body);
        let own_layout = std::mem::replace(&mut self.layout, layout);
        let own_cursor = std::mem::replace(&mut self.cursor, cursor);
        let own_pieces = std::mem::replace(&mut self.pieces, pieces);
        let own_history = std::mem::replace(&mut self.history, history);
        self.turned();
        if own.is_dirty() {
            let doc = own.document().clone();
            let put = self.transact(|e| e.edit.put_story(at, name.clone(), &story, doc));
            if let Err(error) = put {
                // It stays open, so that nothing typed is lost.
                self.margins.open = Some(Box::new(Open {
                    body: std::mem::replace(&mut self.edit, own),
                    layout: std::mem::replace(&mut self.layout, own_layout),
                    cursor: std::mem::replace(&mut self.cursor, own_cursor),
                    history: std::mem::replace(&mut self.history, own_history),
                    pieces: std::mem::replace(&mut self.pieces, own_pieces),
                    page,
                    at,
                    name,
                    story,
                    reach,
                }));
                self.turned();
                return Err(error);
            }
        }
        // The page stays in view.
        let page = page.min(self.layout.pages().len().saturating_sub(1));
        if self.current().map(|(p, _)| p) != Some(page) {
            match self.body_line((page, 0)) {
                Some(src) => {
                    let start = self.line(&src).line.range.start;
                    self.go(page, 0, start, None, false)?
                }
                None => self.viewed = Some((page, 0..0)),
            }
        }
        Ok(())
    }

    /// The page and the side that commands about headers are for.
    fn margin_now(&self) -> (usize, bool) {
        match &self.margins.open {
            Some(open) => (open.page, open.at.header),
            None => (self.shown(), true),
        }
    }

    /// Change how the document uses headers, and show the one that is on this
    /// page then.
    fn change_margins(
        &mut self,
        change: impl FnOnce(&mut EditSession, StoryAt) -> Result<()>,
    ) -> Result<()> {
        let (page, header) = self.margin_now();
        self.close_margin()?;
        let at = self
            .layout
            .story_on(self.edit.document(), page, header)
            .ok_or("page index")?;
        self.transact(|e| change(&mut e.edit, at))?;
        self.open_margin(page, header)
    }

    /// A double click: in the margin at the top or bottom it opens the header
    /// or footer, and elsewhere it closes the one that is open.
    fn margin_at(&mut self, arg: &str) -> Result<()> {
        let mut parts = arg.split(' ').map(str::parse::<f32>);
        let mut part = || parts.next().and_then(std::result::Result::ok);
        let (x, y) = part().zip(part()).ok_or("invalid location")?;
        // The page the point is on follows, when it may be another one.
        let page = part().map_or_else(|| self.page_shown(), |page| page as usize);
        let (layout, body) = match &self.margins.open {
            Some(open) => (&open.layout, &open.body),
            None => (&self.layout, &self.edit),
        };
        let at = layout.story_on(body.document(), page, true);
        let section = body.section(at.ok_or("page index")?.section);
        let sheet = layout.page(page).ok_or("page index")?;
        let mut head = section.margins[0];
        let mut foot = section.height - section.margins[2];
        for line in layout.page_lines(page) {
            let b = sheet.lines[line.line].bounds;
            head = head.min(b.y);
            foot = foot.max(b.y + b.h);
        }
        head = head.max(sheet.story_band(true).map_or(0., |[_, bottom]| bottom));
        foot = foot.min(sheet.story_band(false).map_or(f32::MAX, |[top, _]| top));
        let own = page == self.page_shown();
        let open = self.margins.open.as_ref().map(|o| o.at.header);
        if y < head || y > foot {
            let header = y < head;
            if open != Some(header) || !own {
                self.open_margin(page, header)?
            }
            self.hit(page, x, y, false)
        } else if open.is_some() {
            self.close_margin()?;
            self.hit(page, x, y, false)
        } else {
            Ok(())
        }
    }

    /// The digits of page numbers: those of the open header, those the user
    /// chose, those the file uses in its other headers, or else 123, in Arabic
    /// documents too.
    fn arabic_digits(&self) -> bool {
        let open = nosos_core::edit::paragraphs(self.edit.document());
        let open = arabic_fields(open.iter()).filter(|_| self.in_margin());
        open.or(self.margins.arabic)
            .or_else(|| {
                let headers = self.body().document().running.values();
                let used = headers.filter_map(|h| arabic_fields(h.iter()));
                used.reduce(|a, b| a && b)
            })
            .unwrap_or(false)
    }

    /// Put the number of the page, or how many there are, at the caret of the
    /// open header. With none open it goes in the footer of the page.
    fn put_number(&mut self, field: PageField) -> Result<()> {
        let asked = !self.in_margin();
        if asked {
            let page = self.shown();
            self.open_margin(page, false)?;
            let blocks = &self.edit.document().blocks;
            let last = blocks
                .iter()
                .rposition(|b| matches!(b, Block::Paragraph(_)))
                .ok_or(NO_NUMBER_HERE)?;
            let len = self.edit.paragraph_text(last).map_or(0, |t| t.len());
            self.cursor = Cursor::at(DocPos::new(last, len));
        }
        let page = self.page_shown() + 1;
        let number = match field {
            PageField::NumPages => self.page_count(),
            _ => page,
        };
        let fallback = digits(&number.to_string(), self.arabic_digits());
        let number = self
            .margins
            .open
            .as_ref()
            .and_then(|open| {
                open.layout
                    .page_field_text(open.body.document(), open.page, field, &fallback)
            })
            .unwrap_or(fallback);
        self.transact(|e| {
            if e.cursor.cell.is_some() {
                return Err(NO_NUMBER_HERE);
            }
            if asked && e.edit.full_text().is_empty() {
                e.format("center", "")?
            }
            e.leave_picture();
            if !e.cursor.range.is_collapsed() {
                e.replace(e.cursor.range, "")?
            }
            let pos = e
                .edit
                .insert_page_field(e.cursor.range.focus, field, &number)
                .map_err(|_| NO_NUMBER_HERE)?;
            e.cursor = Cursor::at(pos);
            Ok(())
        })
    }

    fn turn_digits(&mut self) -> Result<()> {
        if !self.in_margin() {
            return Err(NONE_OPEN);
        }
        let arabic = !self.arabic_digits();
        self.transact(|e| {
            if !e.edit.set_field_digits(arabic)? {
                return Ok(());
            }
            // The length of a digit is another one now.
            let pos = e.cursor.range.focus;
            if e.cursor.cell.is_none() {
                let len = e.edit.paragraph_text(pos.block).map_or(0, |t| t.len());
                e.cursor = Cursor::at(DocPos::new(pos.block, len));
            } else {
                e.cursor.range = DocRange::collapsed(DocPos::new(pos.block, 0));
            }
            Ok(())
        })?;
        self.margins.arabic = Some(arabic);
        Ok(())
    }

    /// The section of the page on screen.
    fn section_shown(&self) -> Result<usize> {
        if self.viewed.is_none() && !self.in_margin() {
            return Ok(self.edit.section_of(self.cursor.range.focus.block));
        }
        let at = self
            .layout
            .story_on(self.edit.document(), self.shown(), true);
        Ok(at.ok_or("page index")?.section)
    }

    fn line_form(&self, index: usize) -> Result<LineForm> {
        let doc = self.edit.document();
        let section = self.edit.section(index);
        let number = section.line_numbers.unwrap_or_default();
        let h = doc.hyphenation;
        let f = &self.paragraph()?.format;
        let cm = |v: Option<u32>| {
            v.map(|twips| shown(twips as f32 / 20.))
                .unwrap_or_default()
                .into()
        };
        let start = index.checked_sub(1).map_or(0, |n| doc.sections[n].0);
        let end = doc
            .sections
            .get(index)
            .map_or(doc.blocks.len(), |(end, _)| *end);
        let mut paragraphs = doc.blocks[start..end]
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(&p.format),
                _ => None,
            })
            .peekable();
        let section_skip = paragraphs.peek().is_some()
            && paragraphs.all(|f| f.suppress_auto_hyphens == Some(true));
        Ok(LineForm {
            restart: if section.line_numbers.is_none() {
                0
            } else {
                match number.restart {
                    LineRestart::Continuous => 1,
                    LineRestart::NewPage => 2,
                    LineRestart::NewSection => 3,
                }
            },
            first: number.start.saturating_add(1).to_string().into(),
            interval: number.count_by.to_string().into(),
            distance: cm(number.distance),
            whole: doc.sections.is_empty(),
            sections: !doc.sections.is_empty(),
            automatic: h.automatic.unwrap_or(false),
            zone: cm(h.zone),
            limit: h.limit.unwrap_or(0).to_string().into(),
            skip_lines: f.suppress_line_numbers.unwrap_or(false),
            skip_hyphens: f.suppress_auto_hyphens.unwrap_or(false),
            section_skip,
        })
    }

    fn ask_lines(&mut self, ui: &EditorWindow) -> Result<()> {
        self.edit.ensure_editable()?;
        if let Some(reason) = self.view_only {
            return Err(reason);
        }
        if self.restricted {
            return Err(RESTRICTED);
        }
        let index = self.section_shown()?;
        ui.set_line_form(self.line_form(index)?);
        ui.set_dialog("line-settings".into());
        Ok(())
    }

    fn set_lines(&mut self, ui: &EditorWindow) -> Result<()> {
        let index = self.section_shown()?;
        let old = self.line_form(index)?;
        let form = ui.get_line_form();
        let read = |text: &str, min: u32| -> Result<u32> {
            let value = pictures::centimeters(text).ok_or("invalid spacing")?;
            if value.fract() != 0. || !(min as f32..=65535.).contains(&value) {
                return Err("invalid spacing");
            }
            Ok(value as u32)
        };
        let twips = |text: &str, prior: &str, exact: Option<u32>| -> Result<Option<u32>> {
            if text == prior {
                return Ok(exact);
            }
            if text.trim().is_empty() {
                return Ok(None);
            }
            let points = length(text)?;
            if points > 1584. {
                return Err(BAD_LENGTH);
            }
            Ok(Some((points * 20.).round() as u32))
        };
        let current = self.edit.section(index).line_numbers;
        let numbers = if form.restart == 0 {
            None
        } else {
            Some(LineNumbers {
                start: read(&form.first, 1)? - 1,
                count_by: read(&form.interval, 1)?,
                distance: twips(
                    &form.distance,
                    &old.distance,
                    current.and_then(|n| n.distance),
                )?,
                restart: match form.restart {
                    1 => LineRestart::Continuous,
                    2 => LineRestart::NewPage,
                    _ => LineRestart::NewSection,
                },
            })
        };
        let mut hyph = self.edit.document().hyphenation;
        if form.automatic != old.automatic {
            hyph.automatic = Some(form.automatic);
        }
        if form.limit != old.limit {
            hyph.limit = Some(read(&form.limit, 0)? as u16);
        }
        hyph.zone = twips(&form.zone, &old.zone, hyph.zone)?;
        let patch = ParaFormatPatch {
            suppress_line_numbers: (form.skip_lines != old.skip_lines).then_some(form.skip_lines),
            suppress_auto_hyphens: (form.skip_hyphens != old.skip_hyphens)
                .then_some(form.skip_hyphens),
            ..Default::default()
        };
        tracing::info!(
            section = index,
            whole = form.whole,
            ?numbers,
            ?hyph,
            "apply line settings"
        );
        self.transact(|e| {
            let first = e.edit.revision();
            let last = e.edit.document().sections.len();
            if numbers != current || form.whole != old.whole {
                let scope = if form.whole { 0..=last } else { index..=index };
                e.edit.set_line_numbers(scope, numbers)?;
            }
            let join = |e: &mut Self, before| {
                if first != before && e.edit.revision() != before {
                    e.edit.join_steps();
                }
            };
            let before = e.edit.revision();
            e.edit.set_hyphenation(hyph)?;
            join(e, before);
            if form.section_skip != old.section_skip {
                let before = e.edit.revision();
                let doc = e.edit.document();
                let begin = index.checked_sub(1).map_or(0, |i| doc.sections[i].0);
                let end = doc
                    .sections
                    .get(index)
                    .map_or(doc.blocks.len(), |(end, _)| *end);
                if end > begin {
                    e.edit.apply_paragraph_format(
                        begin,
                        end - 1,
                        &ParaFormatPatch {
                            suppress_auto_hyphens: Some(form.section_skip),
                            ..Default::default()
                        },
                    )?;
                }
                join(e, before);
            }
            if !patch.is_empty() {
                let before = e.edit.revision();
                e.apply_to_paragraphs(&patch)?;
                join(e, before);
            }
            Ok(())
        })?;
        ui.set_dialog("".into());
        Ok(())
    }

    fn ask_setup(&mut self, ui: &EditorWindow) -> Result<()> {
        if let Some(reason) = self.view_only {
            return Err(reason);
        }
        if self.restricted {
            return Err(RESTRICTED);
        }
        let index = self.section_shown()?;
        let section = self.edit.section(index);
        let mut form = PageForm {
            can_remove: index > 0,
            section_kind: match section.break_type() {
                "continuous" => 1,
                "oddPage" => 2,
                "evenPage" => 3,
                _ => 0,
            },
            numbering: Section::FORMATS
                .iter()
                .position(|v| Some(*v) == section.page_format)
                .map_or(0, |i| i as i32 + 1),
            alignment: Section::ALIGNMENTS
                .iter()
                .position(|v| *v == section.vertical)
                .unwrap_or(0) as i32,
            restart: section
                .page_start
                .map(|n| n.to_string())
                .unwrap_or_default()
                .into(),
            column_preset: if section.column_sizes.is_empty() {
                i32::from(section.columns.unwrap_or(1))
            } else {
                0
            },
            column_line: section.column_separator,
            column_rtl: section
                .rtl
                .or(self.edit.document().section.rtl)
                .unwrap_or(false),
            sections: !self.edit.document().sections.is_empty(),
            split: self.viewed.is_none() && self.cursor.range.focus.block > 0,
            ..Default::default()
        };
        let design = &self.edit.document().design;
        form.page_color = design
            .paper
            .map(nosos_core::PageDesign::rgb)
            .unwrap_or_default()
            .into();
        form.border_color = design
            .border
            .map(nosos_core::PageDesign::rgb)
            .unwrap_or_default()
            .into();
        match &design.watermark {
            Some(nosos_core::Watermark::Text(t)) => form.watermark = t.as_ref().into(),
            Some(nosos_core::Watermark::Picture(_)) => form.picture_path = "*".into(),
            None => (),
        }
        form.scope = i32::from(form.sections);
        write_form(&mut form, &PageSetup::of(self.edit.section(index)));
        ui.set_page_form(form);
        ui.set_dialog("page-setup".into());
        self.note_form(ui);
        Ok(())
    }

    fn set_up_pages(&mut self, ui: &EditorWindow) -> Result<()> {
        let index = self.section_shown()?;
        let form = ui.get_page_form();
        let old = PageSetup::of(self.edit.section(index));
        let setup = read_form(&form, &old)?;
        let section = self.edit.section(index);
        let prior = if section.column_sizes.is_empty() {
            i32::from(section.columns.unwrap_or(1))
        } else {
            0
        };
        let preset = if form.column_preset == prior {
            0
        } else {
            form.column_preset as u8
        };
        let columns = preset != 0
            || form.column_line != section.column_separator
            || form.column_rtl
                != section
                    .rtl
                    .or(self.edit.document().section.rtl)
                    .unwrap_or(false);
        let block = self.cursor.range.focus.block;
        let last = self.edit.document().sections.len();
        let design = read_design(&form, &self.edit.document().design)?;
        let changed = design != self.edit.document().design;
        let start = match form.restart.trim() {
            "" => None,
            s => Some(
                s.chars()
                    .map(|c| match c {
                        '٠'..='٩' => char::from(b'0' + (c as u32 - 0x660) as u8),
                        _ => c,
                    })
                    .collect::<String>()
                    .parse::<u32>()
                    .map_err(|_| BAD_LENGTH)?,
            ),
        };
        let format = Section::FORMATS.get((form.numbering - 1) as usize).copied();
        let vertical = Section::ALIGNMENTS
            .get(form.alignment as usize)
            .copied()
            .unwrap_or("top");
        let kind = if form.scope == 2 && form.section_kind == 4 {
            0
        } else {
            form.section_kind as usize
        };
        let options = section.page_start != start
            || section.page_format != format
            || section.vertical != vertical
            || Some(section.break_type())
                != ["nextPage", "continuous", "oddPage", "evenPage"]
                    .get(kind)
                    .copied();
        self.transact(|e| {
            let mut from = index;
            let geometry = setup != old || form.scope == 2 || (form.scope == 0 && last > 0);
            if geometry {
                match form.scope {
                    2 => {
                        let index = e.edit.set_page_setup_from(block, setup)?;
                        from = index;
                        // A page break before it is gone, and the text moved up.
                        let ends = &e.edit.document().sections;
                        let start = index.checked_sub(1).map_or(0, |i| ends[i].0);
                        if start + 1 == block && e.cursor.cell.is_none() {
                            e.cursor = Cursor::at(DocPos::new(start, e.cursor.range.focus.offset))
                        }
                        Ok(())
                    }
                    1 => e.edit.set_page_setup(index..=index, setup),
                    _ => e.edit.set_page_setup(0..=last, setup),
                }?;
            }
            if columns {
                let last = e.edit.document().sections.len();
                let scope = match form.scope {
                    1 => index..=index,
                    2 => from..=last,
                    _ => 0..=last,
                };
                e.edit
                    .set_columns(scope, preset, form.column_line, form.column_rtl)?;
                if geometry {
                    e.edit.join_steps()
                }
            }
            if options || form.scope == 2 {
                e.edit
                    .set_section_options(from, kind, format, start, vertical)?;
                if geometry || columns {
                    e.edit.join_steps()
                }
            }
            if changed {
                tracing::debug!(
                    watermark = design.watermark.is_some(),
                    border = design.border.is_some(),
                    paper = design.paper.is_some(),
                    "page design"
                );
                e.edit.set_page_design(design)?;
                if geometry || columns || options {
                    e.edit.join_steps()
                }
            }
            Ok(())
        })?;
        ui.set_dialog("".into());
        Ok(())
    }

    /// Another paper, or the page turned, in the form.
    fn change_form(&self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        let mut form = ui.get_page_form();
        let old = PageSetup::of(self.edit.section(self.section_shown()?));
        let mut setup = read_form(&form, &old)?;
        let wide = setup.width > setup.height;
        if cmd == "page-paper" {
            let paper = arg.parse().ok().and_then(|i: usize| PAPERS.get(i));
            let [w, h] = *paper.ok_or("invalid location")?;
            (setup.width, setup.height) = if wide { (h, w) } else { (w, h) };
        } else if wide != (arg == "wide") {
            setup = setup.turned()
        }
        write_form(&mut form, &setup);
        ui.set_page_form(form);
        Ok(())
    }

    /// What the window shows of the open header.
    pub(super) fn margin_state(&self) -> MarginState {
        let Some(open) = &self.margins.open else {
            return MarginState::default();
        };
        let s = open.section();
        let [top, bottom] = lines(&self.layout);
        MarginState {
            shown: true,
            header: open.at.header,
            which: open.at.which as i32,
            first: s.first,
            even: s.even,
            later: open.at.section > 0,
            linked: open.body.linked(open.at),
            arabic: self.arabic_digits(),
            edge: if open.at.header {
                (bottom + 2.).max(s.margins[0] - 3.)
            } else {
                (top - 2.).min(s.height - s.margins[2] + 3.)
            },
        }
    }

    /// The commands that change what is in the editor, or go there and back.
    /// They run before a step begins. Gives nothing for the others, which then
    /// find the document they are meant for in the editor.
    pub(super) fn page_command(
        &mut self,
        ui: &EditorWindow,
        cmd: &str,
        arg: &str,
    ) -> Option<Result<()>> {
        if self.update_installing.load(Ordering::SeqCst) {
            return None;
        }
        let result = match cmd {
            "header" | "footer" => {
                let page = self.page_shown();
                self.open_margin(page, cmd == "header")
            }
            "margin-other" => {
                let (page, header) = self.margin_now();
                self.open_margin(page, !header)
            }
            "margin-at" => self.margin_at(arg),
            "margin-close" => self.close_margin(),
            "margin-first" => self.change_margins(|edit, at| {
                let on = !edit.section(at.section).first;
                edit.set_first_page(at.section, on)
            }),
            "margin-even" => self.change_margins(|edit, at| {
                let on = !edit.section(at.section).even;
                edit.set_even_pages(on)
            }),
            "margin-linked" => self.change_margins(|edit, at| {
                let on = !edit.linked(at);
                edit.set_linked(at, on)
            }),
            "page-number" => self.put_number(PageField::Page),
            "page-count" => self.put_number(PageField::NumPages),
            "page-section-count" => self.put_number(PageField::SectionPages),
            "page-digits" => self.turn_digits(),
            "line-settings" => self.close_margin().and_then(|()| self.ask_lines(ui)),
            "line-settings-save" => self.set_lines(ui),
            "page-section-setup" | "page-setup" => {
                self.close_margin().and_then(|()| self.ask_setup(ui))
            }
            "page-paper" | "page-turn" => self.change_form(ui, cmd, arg),
            "page-setup-save" => self.set_up_pages(ui),
            "break" if self.in_margin() => Err(NO_BREAK_HERE),
            _ => {
                let document = || has_extension(Path::new(arg), &OPENS);
                let leaves = match cmd {
                    "save" | "save-close" | "save-as" | "export" | "open" | "find-next"
                    | "find-previous" | "replace" | "replace-all" | "page" | "block"
                    | "goto-run" | "chapter-up" | "chapter-down" | "chapter-drop"
                    | "chapter-raise" | "chapter-lower" | "restore" | "forget" | "author" => true,
                    "file-tools" => arg == "clean",
                    // A field can go into a header. The letters are made of
                    // the whole document.
                    "mail-merge" => !matches!(arg, "" | "load" | "insert" | "greeting" | "address"),
                    "write" => !ui.get_dialog().starts_with("picture"),
                    "drop" => document(),
                    "undo" => !self.edit.can_undo(),
                    _ => false,
                };
                if !self.in_margin() || !leaves {
                    return None;
                }
                match self.close_margin() {
                    Ok(()) => return None,
                    error => error,
                }
            }
        };
        self.hint = None;
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_that_is_not_touched_changes_nothing() {
        let setup = PageSetup {
            width: 595.32,
            height: 841.92,
            margins: [70.85, 71.1, 72., 0.],
            header_distance: 35.4,
            footer_distance: 35.45,
        };
        let mut form = PageForm::default();
        write_form(&mut form, &setup);
        assert_eq!((form.paper, form.wide), (0, false));
        assert_eq!((form.bottom.as_str(), form.left.as_str()), ("2.54", "0"));
        assert_eq!(read_form(&form, &setup), Ok(setup));

        // Digits of either kind, and paper by its size.
        form.left = "٢٫٥".into();
        (form.width, form.height) = ("29.7".into(), "42".into());
        let read = read_form(&form, &setup).unwrap();
        assert!((read.margins[3] - 2.5 * CM).abs() < 0.01);
        assert_eq!([read.width, read.height], PAPERS[1]);
        form.top = "wide".into();
        assert_eq!(read_form(&form, &setup), Err(BAD_LENGTH));
    }

    #[test]
    fn page_numbers_are_123_until_arabic_digits_are_chosen_or_used() {
        let open = |edit: EditSession| {
            let mut editor = EditorController::new(edit, None).unwrap();
            editor.open_margin(0, false).unwrap();
            editor
        };
        // An Arabic document starts with 123 as well.
        for rtl in [false, true] {
            let mut editor = open(EditSession::new_blank(rtl));
            assert!(!editor.arabic_digits());
            editor.put_number(PageField::Page).unwrap();
            assert_eq!(editor.edit.paragraph_text(0).unwrap(), "1");
            assert!(!editor.arabic_digits());
        }
        // A file that uses the others goes on with them in its other headers.
        for arabic in [false, true] {
            let mut editor = open(EditSession::new_blank(true));
            editor.margins.arabic = Some(arabic);
            editor.put_number(PageField::Page).unwrap();
            editor.close_margin().unwrap();
            let bytes = write_docx(editor.edit.document()).unwrap();
            let mut editor = open(EditSession::open(&bytes).unwrap());
            editor.open_margin(0, true).unwrap();
            assert_eq!(editor.arabic_digits(), arabic);
        }
    }

    #[test]
    fn a_recovery_copy_has_the_open_header_in_it() {
        i_slint_backend_testing::init_no_event_loop();
        let mut editor = EditorController::new(EditSession::new_blank(false), None).unwrap();
        assert!(!editor.dirty() && editor.whole().0.is_none());
        editor.open_margin(0, true).unwrap();
        assert!(!editor.dirty() && editor.whole().0.is_none());
        let at = editor.cursor.range;
        editor.transact(|e| e.replace(at, "Report")).unwrap();
        assert!(editor.dirty() && editor.in_margin());
        let (whole, part) = editor.whole();
        let whole = whole.unwrap();
        let texts = |edit: &EditSession| -> Vec<String> {
            let doc = edit.document();
            let paragraphs = doc.running.values().flatten();
            paragraphs
                .map(|p| p.runs.iter().map(|r| r.text.as_str()).collect())
                .collect()
        };
        assert_eq!(texts(&whole), ["Report"]);
        assert!(texts(editor.body()).is_empty());
        let at = editor.cursor.range;
        editor.transact(|e| e.replace(at, "s")).unwrap();
        assert_ne!(editor.whole().1, part);
        editor.close_margin().unwrap();
        assert_eq!(texts(&editor.edit), ["Reports"]);
        assert!(editor.dirty() && editor.whole().0.is_none());

        // An update asks about these changes, also while a header is open that
        // has none of its own, and comes back to the caret in the text.
        let caret = editor.cursor.range;
        editor.open_margin(0, false).unwrap();
        assert!(!editor.edit.is_dirty());
        assert_eq!(editor.body_cursor().range, caret);
        let ui = EditorWindow::new().unwrap();
        let editor = Rc::new(RefCell::new(editor));
        let guards = EditorController::guards(&editor, &ui);
        assert!((guards.has_unsaved_changes)());
    }
}
