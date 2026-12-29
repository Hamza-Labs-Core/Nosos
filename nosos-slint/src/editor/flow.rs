// SPDX-License-Identifier: MPL-2.0
//! The pages one after the other, or side by side.
//!
//! The page of the caret is the sheet the editor draws at once, as it is typed
//! on. The pages around it are pictures: each is drawn when it comes into view,
//! one at a time, so that scrolling never waits for them. Until then a page is
//! blank, or as it was before the last change.
use super::*;
use crate::{FlowCanvas, PageSpot, PageTile, SpellMark};
use nosos_core::Rect;
use slint::Model;
use std::time::Instant;

/// Logical pixels for a point at a zoom of 1%.
pub(super) const SCALE: f32 = 0.0124;
/// Logical pixels between two pages.
const GAP: f32 = 20.;
/// The most pages side by side.
const MOST: usize = 8;
/// Pages out of view that are kept drawn, in pixels of all of them.
const KEPT: u64 = 16 * 1024 * 1024;
/// A page beside the one that is typed on is drawn anew after such a rest.
const REST: Duration = Duration::from_millis(150);

/// Where a page is: from the middle of the canvas, from its top, and its size,
/// in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Spot {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// A page that was drawn, and what it was drawn from.
struct Drawn {
    page: usize,
    key: Frame,
    image: Image,
    partial: bool,
}
impl Drawn {
    fn pixels(&self) -> u64 {
        let size = self.image.size();
        u64::from(size.width) * u64::from(size.height)
    }
}

#[derive(Default)]
pub(super) struct Flow {
    /// The part of the canvas in view: its top, its width and its height.
    view: (f32, f32, f32),
    /// Pages are side by side when there is room.
    side: bool,
    second: Option<(f32, f32)>,
    /// The zoom before that made them smaller, and the one it chose.
    zoomed: Option<(i32, i32)>,
    columns: usize,
    /// The zoom the pages were arranged for.
    zoom: i32,
    size: (f32, f32),
    spots: Vec<Spot>,
    /// What was drawn, the last used at the end.
    drawn: Vec<Drawn>,
    tiles: Rc<VecModel<PageTile>>,
    /// The lines under words of the other pages are to be looked for.
    unchecked: bool,
    /// The last time something changed.
    changed: Option<Instant>,
}

impl Flow {
    pub(super) fn single_column(&mut self) {
        self.side = false;
        self.zoomed = None;
    }
    pub(super) fn window_width(&self) -> f32 {
        if self.view.1 > 0. {
            self.view.1
        } else {
            800.
        }
    }
    fn visible(&self) -> Vec<usize> {
        let mut pages = self.near().collect::<Vec<_>>();
        if let Some((top, h)) = self.second {
            pages.extend(self.between(top - h, top + 2. * h));
            pages.sort_unstable();
            pages.dedup();
        }
        pages
    }
    /// The pages on the canvas besides that of the caret, for the window.
    pub(super) fn tiles(&self) -> ModelRc<PageTile> {
        self.tiles.clone().into()
    }
    /// The same view, for another document.
    pub(super) fn turned(&mut self) -> Self {
        Self {
            view: self.view,
            side: self.side,
            tiles: std::mem::take(&mut self.tiles),
            unchecked: true,
            ..Self::default()
        }
    }
    /// Another document is in the editor: nothing drawn counts.
    pub(super) fn forget(&mut self) {
        self.drawn.clear()
    }
    pub(super) fn changed(&mut self) {
        self.unchecked = true;
        self.changed = Some(Instant::now());
    }

    fn drawn(&mut self, page: usize, key: Frame) -> Option<(Image, bool)> {
        let at = self
            .drawn
            .iter()
            .position(|d| d.page == page && d.key == key)?;
        let found = self.drawn.remove(at);
        let result = (found.image.clone(), found.partial);
        self.drawn.push(found);
        Some(result)
    }
    fn keep(&mut self, page: usize, key: Frame, image: Image, partial: bool) {
        self.drawn.retain(|d| d.page != page);
        self.drawn.push(Drawn {
            page,
            key,
            image,
            partial,
        });
    }
    /// Let go of what was drawn long ago and is not in view.
    fn tidy(&mut self, used: &[usize]) {
        let mut room = KEPT;
        let mut keep: Vec<bool> = self
            .drawn
            .iter()
            .rev()
            .map(|d| {
                if used.contains(&d.page) {
                    return true;
                }
                let fits = d.pixels() <= room;
                room = if fits { room - d.pixels() } else { 0 };
                fits
            })
            .collect();
        self.drawn.retain(|_| keep.pop().unwrap_or(false));
    }

    /// The pages in view, and as much above and below again.
    fn near(&self) -> Range<usize> {
        let (top, _, height) = self.view;
        if height <= 0. {
            return 0..0;
        }
        self.between(top - height, top + 2. * height)
    }
    /// The pages with a part between these heights. The rows go down, and the
    /// pages of a row begin at the same height.
    fn between(&self, top: f32, bottom: f32) -> Range<usize> {
        let end = self.spots.partition_point(|s| s.y < bottom);
        let columns = self.columns.max(1);
        let rows = self.spots[..end].chunks(columns);
        let hidden = rows
            .take_while(|row| row.iter().all(|s| s.y + s.h <= top))
            .count();
        (hidden * columns).min(end)..end
    }
}

/// How many pages of this width are side by side in a window this wide.
fn fitting(room: f32, page: f32) -> usize {
    let room = room - if room < 850. { 24. } else { 72. };
    (((room + GAP) / (page + GAP)).floor() as usize).clamp(1, MOST)
}

/// Put pages of these sizes in rows, the first at the right when `rtl`. Gives
/// the size of all of them too.
fn spread(sizes: &[(f32, f32)], columns: usize, rtl: bool) -> (Vec<Spot>, (f32, f32)) {
    let columns = columns.max(1);
    let mut spots = Vec::with_capacity(sizes.len());
    let (mut y, mut widest) = (0f32, 0f32);
    for row in sizes.chunks(columns) {
        let mut width = row.iter().map(|s| s.0 + GAP).sum::<f32>() - GAP;
        // The last page stands under the first of the row above it.
        if sizes.len() > columns {
            width += (columns - row.len()) as f32 * (row[0].0 + GAP);
        }
        widest = widest.max(width);
        let mut left = -width / 2.;
        for &(w, h) in row {
            let x = if rtl { -left - w } else { left };
            spots.push(Spot { x, y, w, h });
            left += w + GAP;
        }
        y = (y + row.iter().fold(0f32, |most, s| most.max(s.1)) + GAP).ceil();
    }
    let height = spots.iter().fold(0f32, |most, s| most.max(s.y + s.h));
    (spots, (widest, height))
}

impl EditorController {
    /// What a page is drawn from now. Two states of the document never have
    /// the same.
    fn drawn_from(&self, ui: &EditorWindow, page: usize) -> Frame {
        (
            self.body().revision() ^ (u64::from(self.margin_reach().to_bits()) << 32),
            page,
            self.zoom,
            ui.global::<crate::PageView>().get_active(),
            ui.window().scale_factor(),
        )
    }

    /// The sheet of the caret, drawn before or now.
    pub(super) fn draw_sheet(&mut self, ui: &EditorWindow, key: Frame) -> Result<(Image, bool)> {
        let own = self.drawn_from(ui, self.page_shown());
        // The page with an open header is drawn from that as well.
        if !self.in_margin() {
            if let Some(drawn) = self.flow.drawn(key.1, own) {
                return Ok(drawn);
            }
        }
        let page = self.layout.page(key.1).ok_or("page index")?;
        let (image, partial) = render(page, self.zoom as f32 * SCALE, key.4, key.3)?;
        if !self.in_margin() {
            self.flow.keep(key.1, own, image.clone(), partial);
        }
        Ok((image, partial))
    }

    /// The document runs from right to left, so its first page is at the right.
    pub(super) fn right_to_left(&self) -> bool {
        let layout = self.body_layout();
        self.body().section(0).rtl == Some(true)
            || layout.first_line().is_some_and(|(page, line)| {
                let src = layout.page_lines(page)[line];
                layout.pages()[page].lines[src.line].line.rtl
            })
    }

    /// The width of the widest page, in points.
    fn widest(&self) -> f32 {
        let pages = (0..self.page_count()).filter_map(|i| self.sheet(i));
        pages.fold(0f32, |most, page| most.max(page.width))
    }

    /// Where the caret is on the canvas: its top and bottom.
    fn caret_on_canvas(&self, ui: &EditorWindow) -> Option<(f32, f32)> {
        let state = ui.get_state();
        let spot = self.flow.spots.get(usize::try_from(state.page).ok()?)?;
        let top = spot.y + state.y * self.flow.zoom as f32 * SCALE;
        Some((
            top,
            top + state.caret_height * self.flow.zoom as f32 * SCALE,
        ))
    }

    /// The page to name in the status bar: that of the caret while it is in
    /// view, and else the one that takes most of the window.
    fn page_in_view(&self, ui: &EditorWindow) -> usize {
        let (top, _, height) = self.flow.view;
        let own = self.page_shown();
        let bottom = top + height;
        if height <= 0. || (self.caret_on_canvas(ui)).is_some_and(|(a, b)| b > top && a < bottom) {
            return own;
        }
        let seen = |s: &Spot| ((s.y + s.h).min(bottom) - s.y.max(top)) / s.h.max(1.);
        self.flow
            .between(top, bottom)
            .reduce(|a, b| {
                if seen(&self.flow.spots[b]) > seen(&self.flow.spots[a]) + 0.01 {
                    b
                } else {
                    a
                }
            })
            .unwrap_or(own)
    }

    /// Give every page its place. What was in the middle of the window stays
    /// there when the pages get another size or other neighbours.
    pub(super) fn arrange(&mut self, ui: &EditorWindow) {
        let scale = self.zoom as f32 * SCALE;
        let sizes: Vec<(f32, f32)> = (0..self.page_count())
            .filter_map(|i| self.sheet(i))
            .map(|p| (p.width * scale + 2., p.height * scale + 2.))
            .collect();
        let columns = if self.flow.side {
            fitting(self.flow.view.1, self.widest() * scale + 2.)
        } else {
            1
        };
        let (top, _, height) = self.flow.view;
        let moved = (self.flow.zoom, self.flow.columns) != (self.zoom, columns);
        let anchor = (moved && height > 0. && !self.flow.spots.is_empty()).then(|| {
            // The caret, when it is in view.
            let caret = self.caret_on_canvas(ui).map(|(y, _)| y);
            let caret = caret.filter(|y| (top..top + height).contains(y));
            let page = match caret {
                Some(_) => ui.get_state().page as usize,
                None => self.page_in_view(ui),
            };
            let spot = self.flow.spots.get(page).copied().unwrap_or_default();
            let y = caret.unwrap_or(if columns == self.flow.columns {
                top + height / 2.
            } else {
                spot.y.max(top)
            });
            (page, (y - spot.y) / spot.h.max(1.), y - top)
        });
        (self.flow.spots, self.flow.size) = spread(&sizes, columns, self.right_to_left());
        if self.mode.continuous() {
            let mut y = 0.;
            for spot in &mut self.flow.spots {
                spot.y = y;
                y += spot.h;
            }
            self.flow.size.1 = y;
        }
        (self.flow.zoom, self.flow.columns) = (self.zoom, columns);
        let own = self.flow.spots.get(self.page_shown());
        let own = own.copied().unwrap_or_default();
        ui.set_canvas(FlowCanvas {
            w: self.flow.size.0,
            h: self.flow.size.1,
            x: own.x,
            y: own.y,
            columns: columns as i32,
            side: self.flow.side,
        });
        if let Some((page, part, from_top)) = anchor {
            let spot = self.flow.spots.get(page).copied().unwrap_or_default();
            self.scroll_to(ui, spot.y + part * spot.h - from_top);
        }
    }

    /// Have the canvas at this height at the top of the window.
    fn scroll_to(&mut self, ui: &EditorWindow, y: f32) {
        self.flow.view.0 = y;
        ui.invoke_scroll_canvas(y);
    }

    /// The window shows another part of the canvas, or got another size.
    pub(super) fn scrolled(&mut self, ui: &EditorWindow, y: f32, width: f32, height: f32) {
        let (before, wide) = (self.flow.view.0, self.flow.view.1 != width);
        self.flow.view = (y, width, height);
        if wide && self.mode.continuous() && width >= 120. {
            let result = self.change_view(self.mode, self.zoom);
            self.sync(ui, result.err());
            return;
        }
        if wide && self.flow.side {
            // Other pages may fit side by side. What was in view stays there.
            self.flow.view.0 = before;
            self.arrange(ui);
            if self.flow.view.0 == before {
                self.flow.view.0 = y;
            }
        }
        self.flow.changed();
        self.show_pages(ui);
    }

    pub(super) fn second_scroll(&mut self, ui: &EditorWindow, top: f32, height: f32) {
        self.flow.second = (height > 0.).then_some((top, height));
        self.show_pages(ui);
    }
    /// Put the pages in view on the canvas, as far as they are drawn, and say
    /// whether there is more to draw.
    pub(super) fn show_pages(&mut self, ui: &EditorWindow) {
        ui.set_view_page(self.page_in_view(ui) as i32);
        let own = self.page_shown();
        let near = self.flow.visible();
        let mut used = near.clone();
        used.push(own);
        self.flow.tidy(&used);
        let tiles = self.flow.tiles.clone();
        // A page keeps its row, so that its picture is not loaded again.
        for row in (0..tiles.row_count()).rev() {
            let page = tiles.row_data(row).map_or(-1, |t| t.page) as usize;
            if page == own || !near.contains(&page) {
                tiles.remove(row);
            }
        }
        let mut waits = false;
        let mut marks = vec![];
        let mut symbols = vec![];
        if ui.get_show_formatting() {
            ui.set_formatting(model(super::formatting::marks(
                &self.layout,
                self.edit.document(),
                self.shown(),
                ui.get_ui_rtl(),
            )));
        } else {
            ui.set_formatting(ModelRc::default());
        }
        for page in near.into_iter().filter(|&page| page != own) {
            let spot = self.flow.spots[page];
            let drawn = self.flow.drawn.iter().find(|d| d.page == page);
            waits |= drawn.is_none_or(|d| d.key != self.drawn_from(ui, page));
            let tile = PageTile {
                page: page as i32,
                x: spot.x,
                y: spot.y,
                w: spot.w,
                h: spot.h,
                image: drawn.map(|d| d.image.clone()).unwrap_or_default(),
            };
            match tiles.iter().position(|t| t.page == tile.page) {
                Some(row) if tiles.row_data(row).as_ref() == Some(&tile) => (),
                Some(row) => tiles.set_row_data(row, tile),
                None => tiles.push(tile),
            }
            self.marks_beside(page, spot, &mut marks);
            if ui.get_show_formatting() && drawn.is_some() {
                let scale = self.zoom as f32 * SCALE;
                for mut mark in super::formatting::marks(
                    self.body_layout(),
                    self.body().document(),
                    page,
                    ui.get_ui_rtl(),
                ) {
                    mark.x = spot.x + 1. + mark.x * scale;
                    mark.y = spot.y + 1. + mark.y * scale;
                    symbols.push(mark);
                }
            }
        }
        ui.set_tile_formatting(model(symbols));
        ui.set_tile_marks(model(marks));
        ui.set_drawing(waits || self.flow.unchecked);
    }

    /// The bullets, the numbers and the selection on a page beside that of the
    /// caret, where they are on the canvas.
    fn marks_beside(&self, page: usize, spot: Spot, all: &mut Vec<PaperMark>) {
        let scale = self.zoom as f32 * SCALE;
        let mut marks = Self::list_marks(self.body_layout(), self.body().document(), page);
        if !self.in_margin() && self.viewed.is_none() {
            self.chosen_marks(page, &mut marks);
        }
        all.extend(marks.into_iter().map(|mark| PaperMark {
            x: spot.x + 1. + mark.x * scale,
            y: spot.y + 1. + mark.y * scale,
            w: mark.w * scale,
            h: mark.h * scale,
            label: mark.label,
            deep: mark.deep,
        }));
    }

    /// Draw one more page, the one nearest to what is in view. Says whether a
    /// page turned out to be too much to draw in full.
    pub(super) fn draw_next(&mut self, ui: &EditorWindow) -> bool {
        // Blank pages come first. What only changed waits for a rest.
        let rested = self.flow.changed.is_none_or(|t| t.elapsed() >= REST);
        let (top, _, height) = self.flow.view;
        let middle = top + height / 2.;
        let own = self.page_shown();
        let next = self
            .flow
            .visible()
            .into_iter()
            .filter(|&page| page != own)
            .filter_map(|page| {
                let drawn = self.flow.drawn.iter().find(|d| d.page == page);
                let blank = drawn.is_none();
                let due = blank || rested && drawn?.key != self.drawn_from(ui, page);
                let spot = self.flow.spots[page];
                let away = (spot.y - middle).max(middle - spot.y - spot.h).max(0.);
                due.then_some((!blank, away, page))
            })
            .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut partial = false;
        if let Some((_, _, page)) = next {
            partial = self.draw_page(ui, page);
        } else if rested && self.flow.unchecked {
            self.flow.unchecked = false;
            self.check_pages(ui);
        }
        self.show_pages(ui);
        partial
    }

    fn draw_page(&mut self, ui: &EditorWindow, page: usize) -> bool {
        let key = self.drawn_from(ui, page);
        let Some(sheet) = self.sheet(page) else {
            return false;
        };
        let (image, partial) = match render(sheet, self.zoom as f32 * SCALE, key.4, key.3) {
            Ok(drawn) => drawn,
            // It stays blank, and the notice says that something is missing.
            Err(_) => (Image::default(), true),
        };
        self.flow.keep(page, key, image, partial);
        partial
    }

    /// Something in view could not be drawn.
    pub(super) fn partly_drawn(&self) -> bool {
        let near = self.flow.visible();
        let drawn = self.flow.drawn.iter();
        drawn.filter(|d| near.contains(&d.page)).any(|d| d.partial)
    }

    /// The paper has another color: have all pages in the window follow at once.
    pub(super) fn repaint(&mut self, ui: &EditorWindow) {
        let (top, _, height) = self.flow.view;
        if height > 0. {
            let own = self.page_shown();
            for page in self.flow.between(top, top + height) {
                let key = self.drawn_from(ui, page);
                if page != own && !self.flow.drawn.iter().any(|d| d.key == key) {
                    self.draw_page(ui, page);
                }
            }
        }
        self.show_pages(ui);
    }

    /// Look for words that may be wrong on the pages beside that of the caret.
    fn check_pages(&mut self, ui: &EditorWindow) {
        let mut all = vec![];
        if !self.in_margin() && self.checks_spelling() {
            let scale = self.zoom as f32 * SCALE;
            let own = self.page_shown();
            for page in self.flow.near().filter(|&page| page != own) {
                let spot = self.flow.spots[page];
                let marks = self.spelling_marks(ui, page);
                all.extend(marks.into_iter().map(|mark| SpellMark {
                    x: spot.x + 1. + mark.x * scale,
                    y: spot.y + 1. + mark.y * scale,
                    ..mark
                }));
            }
        }
        ui.set_tile_spelling(model(all));
    }

    /// Where a part of a page is on the canvas.
    pub(super) fn on_canvas(&self, page: usize, part: Rect) -> Option<Rect> {
        let spot = self.flow.spots.get(page)?;
        let scale = self.flow.zoom as f32 * SCALE;
        Some(Rect {
            x: spot.x + 1. + part.x * scale,
            y: spot.y + 1. + part.y * scale,
            w: part.w * scale,
            h: part.h * scale,
        })
    }

    /// The page at a point of the canvas, or the nearest one, and the point on
    /// it. `x` counts from the middle.
    pub(super) fn page_at(&self, x: f32, y: f32) -> PageSpot {
        let away = |s: &Spot| {
            let dx = (s.x - x).max(x - s.x - s.w).max(0.);
            let dy = (s.y - y).max(y - s.y - s.h).max(0.);
            dx.hypot(dy)
        };
        let nearest = self
            .flow
            .spots
            .iter()
            .enumerate()
            .map(|(page, spot)| (page, spot, away(spot)))
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((page, spot, distance)) = nearest else {
            return PageSpot::default();
        };
        let scale = self.flow.zoom.max(1) as f32 * SCALE;
        let (x, y) = ((x - spot.x - 1.) / scale, (y - spot.y - 1.) / scale);
        PageSpot {
            page: page as i32,
            x,
            y,
            inside: distance <= 0.,
            grip: if distance > 0. {
                0
            } else {
                self.grip_at(page, x, y)
            },
        }
    }

    /// The commands about how the pages are shown, and the ends of the document.
    pub(super) fn flow_command(&mut self, cmd: &str, arg: &str) -> Option<Result<()>> {
        if self.update_installing.load(Ordering::SeqCst) {
            return None;
        }
        Some(match cmd {
            "side-by-side" => {
                self.put_side_by_side();
                Ok(())
            }
            "document-start" => match self.layout.first_line() {
                Some((page, line)) => self.go(page, line, 0, None, arg == "extend"),
                None => Err(NO_TEXT),
            },
            "document-end" => {
                let pages = self.layout.pages().len();
                let page = (0..pages)
                    .rev()
                    .find(|&page| !self.layout.page_lines(page).is_empty());
                let last = page.and_then(|page| {
                    let line = self.layout.page_lines(page).len() - 1;
                    let src = self.body_line((page, line))?;
                    Some((page, line, self.line(&src).line.range.end))
                });
                match last {
                    Some((page, line, end)) => self.go(page, line, end, None, arg == "extend"),
                    None => Err(NO_TEXT),
                }
            }
            _ => return None,
        })
    }

    /// Show pages side by side, or one under the other again. Two fit always:
    /// they get smaller when they have to.
    fn put_side_by_side(&mut self) {
        self.flow.side = !self.flow.side;
        if self.flow.side {
            let (room, widest) = (self.flow.view.1, self.widest());
            let scale = |zoom: i32| widest * zoom as f32 * SCALE + 2.;
            if room > 0. && fitting(room, scale(self.zoom)) < 2 {
                let fits = (30..self.zoom)
                    .rev()
                    .find(|&zoom| fitting(room, scale(zoom)) > 1);
                if let Some(zoom) = fits {
                    self.flow.zoomed = Some((self.zoom, zoom));
                    self.zoom = zoom;
                }
            }
        } else if let Some((before, chosen)) = self.flow.zoomed.take() {
            // Unless another zoom was chosen since.
            if self.zoom == chosen {
                self.zoom = before
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nosos_core::{Paragraph, Run};

    #[test]
    fn pages_are_in_rows_and_start_at_the_side_of_the_text() {
        let sizes = [(100., 200.), (200., 100.), (100., 200.)];
        let (one, size) = spread(&sizes, 1, false);
        assert_eq!(size, (200., 200. + 100. + 200. + 2. * GAP));
        assert_eq!(one[1].x, -100.);
        assert_eq!(one[2].y, 300. + 2. * GAP);
        for rtl in [false, true] {
            let (two, size) = spread(&sizes, 2, rtl);
            assert_eq!(size, (300. + GAP, 400. + GAP));
            assert_eq!([two[0].y, two[1].y, two[2].y], [0., 0., 200. + GAP]);
            // The last page is under the first one, not in the middle.
            assert_eq!(two[0].x < two[1].x, !rtl);
            assert_eq!(two[2].x < 0., !rtl);
        }
        // One page alone is in the middle, however many would fit.
        let (alone, _) = spread(&sizes[..1], 3, true);
        assert_eq!(alone[0].x, -50.);
        assert_eq!(spread(&[], 2, false), (vec![], (0., 0.)));
    }

    #[test]
    fn only_the_pages_near_the_view_are_shown() {
        let (spots, size) = spread(&vec![(100., 180.); 1_000], 2, false);
        let flow = Flow {
            spots,
            size,
            columns: 2,
            view: (40_000., 500., 400.),
            ..Default::default()
        };
        // Rows are 200 high, and the view is two of them.
        assert_eq!(flow.between(40_000., 40_400.), 400..404);
        assert_eq!(flow.near(), 396..408);
        assert_eq!(flow.between(-500., 1.), 0..2);
        assert_eq!(flow.between(1e9, 2e9), 1_000..1_000);
        assert_eq!(Flow::default().near(), 0..0);
        assert_eq!([fitting(0., 700.), fitting(1_600., 700.)], [1, 2]);
        assert_eq!(fitting(f32::MAX, 1.), MOST);
    }

    #[test]
    fn split_keeps_both_visible_ranges_without_drawing_the_gap() {
        let (spots, size) = spread(&[(300., 180.); 1000], 1, false);
        let mut flow = Flow {
            spots,
            size,
            view: (0., 320., 400.),
            second: Some((100_000., 400.)),
            ..Default::default()
        };
        assert!(flow.visible().contains(&500));
        assert!(!flow.visible().contains(&250));
        flow.second = Some((0., 400.));
        assert_eq!(flow.visible(), flow.near().collect::<Vec<_>>());
    }
    #[test]
    fn what_is_out_of_view_is_let_go_in_time() {
        i_slint_backend_testing::init_no_event_loop();
        let mut flow = Flow::default();
        let big = || Image::from_rgba8(slint::SharedPixelBuffer::new(2_048, 4_096));
        for page in 0..6 {
            flow.keep(page, (1, page, 100, 0, 1.), big(), false);
        }
        // Two of them fit, besides those in use.
        flow.tidy(&[0]);
        let left: Vec<usize> = flow.drawn.iter().map(|d| d.page).collect();
        assert_eq!(left, [0, 4, 5]);
        assert!(flow.drawn(4, (1, 4, 100, 0, 1.)).is_some());
        assert!(flow.drawn(4, (2, 4, 100, 0, 1.)).is_none());
    }

    #[test]
    fn a_long_document_is_scrolled_without_waiting() {
        i_slint_backend_testing::init_no_event_loop();
        let mut doc = EditSession::new_blank(false).document().clone();
        let line = "Every page has some words of its own to be drawn. ".repeat(6);
        doc.blocks = (0..500)
            .flat_map(|_| {
                let run = Run {
                    text: line.clone(),
                    format: Default::default(),
                    picture: None,
                };
                let paragraph = Paragraph {
                    runs: vec![run],
                    ..Default::default()
                };
                [Block::Paragraph(Box::new(paragraph)), Block::Break]
            })
            .collect();
        let mut editor = EditorController::new(EditSession::from_document(doc), None)
            .unwrap()
            .with_spelling(false);
        let ui = EditorWindow::new().unwrap();
        editor.sync(&ui, None);
        assert!(editor.page_count() >= 500);
        // All of it, in steps of half a window. No step draws a page.
        editor.scrolled(&ui, 0., 1_000., 700.);
        let drawn = editor.flow.drawn.len();
        let end = editor.flow.size.1;
        let start = Instant::now();
        let mut y = 0.;
        while y < end {
            editor.scrolled(&ui, y, 1_000., 700.);
            assert!(editor.flow.tiles.row_count() < 6);
            assert!(editor.flow.drawn.len() <= drawn);
            y += 350.;
        }
        let steps = (end / 350.) as u32;
        let each = start.elapsed() / steps;
        // The bound is for a release build. A debug build is many times slower.
        let most = if cfg!(debug_assertions) { 600 } else { 20 };
        assert!(each < Duration::from_millis(most), "{each:?} a step");
        assert_eq!(ui.get_view_page(), editor.page_count() as i32 - 1);
        // Then the pages in view are drawn one by one, and no others.
        std::thread::sleep(2 * REST);
        let mut rounds = 0;
        while ui.get_drawing() {
            editor.draw_next(&ui);
            rounds += 1;
            assert!(rounds < 12);
        }
        assert!(editor.flow.drawn.len() < 6);
        for tile in editor.flow.tiles.iter() {
            assert!(tile.image.size().width > 0, "page {}", tile.page);
        }
    }
}
