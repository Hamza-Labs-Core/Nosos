// SPDX-License-Identifier: MPL-2.0
//! Slint bridge. The embeddable component lives in ui/viewer.slint.
use nosos_core::{Page, Rect, Result};
use slint::{ComponentHandle, Image, Model, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::{cell::RefCell, collections::VecDeque, ops::Range, rc::Rc};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use unicode_casefold::UnicodeCaseFold;

slint::slint! {
    #[edition = "1.19"]
    import { AboutSlint, Button } from "std-widgets.slint";
    import { DocumentViewer, Highlight, SheetSize } from "ui/viewer.slint";
    export component ViewerWindow inherits Window {
        title: "نصوص  ·  Nosos";
        preferred-width: 990px;
        preferred-height: 780px;
        in property <int> pages <=> view.pages;
        in property <float> paper-width <=> view.paper-width;
        in property <float> paper-height <=> view.paper-height;
        in-out property <bool> dark <=> view.dark;
        // The interface is Arabic and laid out from the right, or English.
        in-out property <bool> rtl <=> view.rtl;
        // Pixels per point. Zero fits the page to the width of the window.
        in-out property <float> zoom <=> view.zoom;
        in property <bool> partial-notice <=> view.partial-notice;
        out property <string> partial-text: view.partial-text;
        pure callback raster <=> view.raster;
        pure callback partial <=> view.partial;
        callback scrolled <=> view.scrolled;
        pure callback highlights <=> view.highlights;
        callback select <=> view.select;
        callback copy <=> view.copy;
        callback find <=> view.find;
        callback refresh();
        in property <[SheetSize]> sizes <=> view.sizes;
        in property <[int]> versions <=> view.versions;
        in property <[int]> marks <=> view.marks;
        in property <string> status <=> view.status;
        in property <float> match-y <=> view.match-y;
        in property <string> error-text <=> view.error-text;
        forward-focus: view;
        callback activate <=> view.activate;
        callback link(string);
        view := DocumentViewer { about => { about-popup.show(); } }
        about-popup := PopupWindow {
            width: 360px; height: 210px;
            x: (root.width - self.width)/2; y: (root.height - self.height)/2;
            Rectangle { background: white;
                VerticalLayout { padding: 12px;
                    Text { text: "نصوص · Nosos"; horizontal-alignment: center; color: black; }
                    AboutSlint {}
                    Button { text: root.rtl ? "إغلاق" : "Close"; clicked => { about-popup.close(); } }
                }
            }
        }
    }
}
pub use nosos_render::PARTIAL_NOTICE;
type Pixels = SharedPixelBuffer<Rgba8Pixel>;
#[derive(Clone, Copy, PartialEq, Debug)]
struct Job {
    page: usize,
    scale: f32,
    thumbnail: bool,
}
// One desired job per page and kind. New viewport requests take priority.
#[derive(Default)]
struct Requests {
    desired: std::collections::HashMap<(usize, bool), Job>,
    queue: VecDeque<Job>,
    error: Option<&'static str>,
    /// The job on the worker and the flag that abandons it.
    running: Option<(Job, Arc<AtomicBool>)>,
}
impl Requests {
    fn request(&mut self, key: Job) {
        let slot = (key.page, key.thumbnail);
        if self.desired.insert(slot, key) == Some(key) {
            return;
        }
        self.abandon(slot);
        self.queue.retain(|j| (j.page, j.thumbnail) != slot);
        self.queue.push_back(key);
    }
    fn pop(&mut self) -> Option<Job> {
        self.queue.pop_back()
    }
    /// Take the next job for the worker, with the flag that stops it.
    fn start(&mut self) -> Option<(Job, Arc<AtomicBool>)> {
        let job = self.pop()?;
        let stop = Arc::new(AtomicBool::new(false));
        self.running = Some((job, stop.clone()));
        Some((job, stop))
    }
    /// Stop the worker when the page it is drawing is no longer wanted at
    /// that scale, so a heavy stale page does not delay the visible one.
    fn abandon(&mut self, slot: (usize, bool)) {
        if let Some((job, stop)) = &self.running {
            if (job.page, job.thumbnail) == slot {
                stop.store(true, Ordering::Relaxed)
            }
        }
    }
    fn complete(&mut self, key: Job, error: Option<&'static str>) -> bool {
        let slot = (key.page, key.thumbnail);
        if self.desired.get(&slot) != Some(&key) {
            return false;
        }
        self.desired.remove(&slot);
        self.error = error;
        true
    }
    fn cancel(&mut self, key: Job) {
        let slot = (key.page, key.thumbnail);
        if self.desired.remove(&slot).is_some() {
            self.abandon(slot);
            self.queue.retain(|j| (j.page, j.thumbnail) != slot)
        }
    }
    /// The reader now sees these pages. Requests for full-size pages that
    /// were scrolled past are dropped, queued or on the worker, so the pages
    /// on screen are not kept waiting behind them. The pages next to the
    /// visible ones are kept: a short scroll finds them ready. A dropped page
    /// is asked for again when it comes back into view.
    ///
    /// Returns the pages dropped. The caller marks them changed, so that a
    /// page the list still shows, whatever was worked out here, asks again
    /// and is never left blank.
    fn view(&mut self, visible: Range<usize>) -> Vec<usize> {
        let keep = visible.start.saturating_sub(NEAR)..visible.end.saturating_add(NEAR);
        let wanted = |j: &Job| j.thumbnail || keep.contains(&j.page);
        let dropped = self
            .desired
            .values()
            .filter(|j| !wanted(*j))
            .map(|j| j.page)
            .collect();
        self.queue.retain(wanted);
        self.desired.retain(|_, j| wanted(j));
        if let Some((job, stop)) = &self.running {
            if !wanted(job) {
                stop.store(true, Ordering::Relaxed)
            }
        }
        dropped
    }
}
/// Pages kept on each side of the visible ones.
const NEAR: usize = 1;
/// The pages that touch the part of the view from `top` to `bottom`, in
/// logical pixels. `pages` holds the offset and height of each page in
/// points, and `gap` is the space the view leaves under every page.
fn visible_pages(
    pages: &[(f32, f32)],
    top: f32,
    bottom: f32,
    scale: f32,
    gap: f32,
) -> Range<usize> {
    let start = |i: usize| pages[i].0 * scale + gap * i as f32;
    let first = (0..pages.len())
        .find(|&i| start(i) + pages[i].1 * scale + gap > top)
        .unwrap_or(pages.len());
    let end = (first..pages.len())
        .find(|&i| start(i) >= bottom)
        .unwrap_or(pages.len());
    first..end
}
/// Finished rasters, each with whether part of its page was left out.
#[derive(Default)]
struct Cache {
    entries: VecDeque<(Job, Pixels, bool)>,
    bytes: usize,
}
impl Cache {
    fn get(&mut self, key: Job) -> Option<Pixels> {
        let i = self.entries.iter().position(|e| e.0 == key)?;
        let pair = self.entries.remove(i)?;
        let result = pair.1.clone();
        self.entries.push_back(pair);
        Some(result)
    }
    /// The raster the view shows for a request: the one asked for, or, until
    /// that is drawn, the newest one of the same page at another scale.
    fn shown(&self, key: Job) -> Option<&(Job, Pixels, bool)> {
        self.entries
            .iter()
            .find(|e| e.0 == key)
            .or_else(|| self.entries.iter().rev().find(|e| e.0.page == key.page))
    }
    fn insert(&mut self, key: Job, pixels: Pixels, partial: bool) {
        let max = if key.thumbnail { 12 << 20 } else { 96 << 20 };
        self.bytes += pixels.as_bytes().len();
        self.entries.push_back((key, pixels, partial));
        while self.entries.len() > 1
            && (self.bytes > max || self.entries.len() > if key.thumbnail { 96 } else { 12 })
        {
            if let Some((_, old, _)) = self.entries.pop_front() {
                self.bytes -= old.as_bytes().len()
            } else {
                break;
            }
        }
    }
}
fn raster(page: &Page, scale: f32) -> Result<(Pixels, bool)> {
    raster_with(page, scale, &AtomicBool::new(false))
}
/// The pixels of a page, and whether part of it was left out.
fn raster_with(page: &Page, scale: f32, stop: &AtomicBool) -> Result<(Pixels, bool)> {
    let rendered = nosos_render::render_checked(page, scale, stop)?;
    let map = &rendered.pixmap;
    Ok((
        Pixels::clone_from_slice(map.data(), map.width(), map.height()),
        rendered.partial,
    ))
}
fn job(i: usize, p: &Page, scale: f32, thumbnail: bool) -> Job {
    let k = if scale.is_finite() {
        scale.clamp(0.01, 8.)
    } else {
        1.
    };
    let scale = ((k * 128.).round() / 128.)
        .max(0.01)
        .min((15_000_000. / (p.width * p.height)).sqrt())
        .min(8000. / p.width.max(p.height));
    Job {
        page: i,
        scale,
        thumbnail,
    }
}
#[derive(Default)]
struct Selection {
    page: usize,
    anchor: usize,
    range: Range<usize>,
    query: String,
    hits: Vec<(usize, Range<usize>)>,
    current: usize,
}
fn normalize(s: &str) -> (String, Vec<(usize, usize)>) {
    let mut out = String::new();
    let mut offsets = Vec::<(usize, usize)>::new();
    for (i, c) in s.char_indices() {
        let end = i + c.len_utf8();
        let c = match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ؤ' => 'و',
            'ئ' | 'ى' | 'ی' => 'ي',
            'ة' => 'ه',
            'ک' => 'ك',
            '\u{610}'..='\u{61a}'
            | '\u{64b}'..='\u{65f}'
            | '\u{670}'
            | '\u{6d6}'..='\u{6ed}'
            | 'ـ' => {
                if let Some(pair) = offsets.last_mut() {
                    pair.1 = end
                }
                continue;
            }
            '٠'..='٩' | '۰'..='۹' => char::from(b'0' + (c as u32 % 16) as u8),
            _ => c,
        };
        for lower in std::iter::once(c).case_fold() {
            out.push(lower);
            offsets.resize(out.len(), (i, end))
        }
    }
    (out, offsets)
}
pub struct Session {
    pub truncated: bool,
    pages: Arc<Vec<Page>>,
    cache: [Cache; 2],
    selection: Selection,
    pub external: Vec<Arc<str>>,
    /// Full-size renders that left part of the page out, by page and scale.
    partial: std::collections::HashSet<(usize, u32)>,
}
impl Session {
    /// Parse and paginate on a worker. Move the result to the Slint event loop.
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let doc = nosos_core::parse(bytes)?;
        let pages = Arc::new(nosos_core::layout(&doc)?);
        Ok(Self {
            truncated: doc.truncated || pages.iter().any(|p| p.truncated),
            pages,
            cache: Default::default(),
            selection: Selection::default(),
            external: doc.external,
            partial: Default::default(),
        })
    }
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }
    /// Synchronous adapter for hosts managing their own rendering workers.
    pub fn raster(&mut self, i: usize, scale: f32) -> Result<Image> {
        let page = self.pages.get(i).ok_or("page index")?;
        let key = job(i, page, scale, false);
        let pixels = if let Some(hit) = self.cache[0].get(key) {
            hit
        } else {
            let (pixels, partial) = raster(page, key.scale)?;
            self.cache[0].insert(key, pixels.clone(), partial);
            self.note(key, partial);
            pixels
        };
        Ok(Image::from_rgba8_premultiplied(pixels))
    }
    /// Whether the page, as last drawn at this scale, had part of its content
    /// left out to keep the work for one page bounded. The limit grows with
    /// the pixel size, so the answer can differ between zoom levels. A host
    /// that shows the page must tell the reader, as the viewer does with
    /// [`nosos_render::PARTIAL_NOTICE`].
    pub fn partial(&self, i: usize, scale: f32) -> bool {
        self.pages.get(i).is_some_and(|page| {
            let key = job(i, page, scale, false);
            self.partial.contains(&(key.page, key.scale.to_bits()))
        })
    }
    /// Whether the raster the viewer shows for this page has part of the
    /// page left out. While a page is being drawn at a new scale the viewer
    /// shows its raster from the old one, and this is the answer for that
    /// raster. `thumbnail` asks about the small page in the rail.
    pub fn displayed_partial(&self, i: usize, scale: f32, thumbnail: bool) -> bool {
        self.pages.get(i).is_some_and(|page| {
            let key = job(i, page, scale, thumbnail);
            self.cache[thumbnail as usize]
                .shown(key)
                .is_some_and(|e| e.2)
        })
    }
    fn note(&mut self, key: Job, partial: bool) {
        let slot = (key.page, key.scale.to_bits());
        if key.thumbnail {
            return;
        }
        if partial {
            self.partial.insert(slot);
        } else {
            self.partial.remove(&slot);
        }
    }
    pub fn select(&mut self, i: usize, x: f32, y: f32, begin: bool) {
        let Some(page) = self.pages.get(i) else {
            return;
        };
        let end = page.hit(x, y).byte;
        let s = &mut self.selection;
        s.query.clear();
        s.hits.clear();
        if begin || s.page != i {
            s.anchor = end;
            s.page = i
        }
        s.range = s.anchor.min(end)..s.anchor.max(end)
    }
    pub fn highlights(&self, i: usize) -> Vec<Rect> {
        if i == self.selection.page {
            self.pages[i].selection(self.selection.range.clone())
        } else {
            vec![]
        }
    }
    pub fn selected(&self) -> &str {
        self.pages[self.selection.page]
            .text
            .get(self.selection.range.clone())
            .unwrap_or("")
    }
    pub fn copy(&mut self) -> Result<()> {
        let text = self.selected().to_owned();
        if text.is_empty() {
            return Ok(());
        }
        thread_local! {static CLIP:RefCell<Option<arboard::Clipboard>>=const{RefCell::new(None)};}
        CLIP.with_borrow_mut(|slot| {
            if slot.is_none() {
                *slot = Some(arboard::Clipboard::new().map_err(|_| "clipboard unavailable")?)
            }
            slot.as_mut()
                .ok_or("clipboard unavailable")?
                .set_text(text)
                .map_err(|_| "clipboard write failed")
        })
    }
    pub fn find(&mut self, query: &str) -> Option<usize> {
        self.search(query, false)
    }
    pub fn previous(&mut self, query: &str) -> Option<usize> {
        self.search(query, true)
    }
    pub fn match_count(&self) -> usize {
        self.selection.hits.len()
    }
    fn search(&mut self, query: &str, back: bool) -> Option<usize> {
        let s = &mut self.selection;
        let needle = normalize(query).0;
        if needle.is_empty() {
            *s = Selection::default();
            return None;
        }
        if needle != s.query {
            *s = Selection {
                query: needle,
                ..Default::default()
            };
            for (page, p) in self.pages.iter().enumerate() {
                let (text, map) = normalize(&p.text);
                for (i, _) in text.match_indices(&s.query) {
                    let r = map[i].0..map[i + s.query.len() - 1].1;
                    if s.hits
                        .last()
                        .is_none_or(|(i, range)| *i != page || *range != r)
                    {
                        s.hits.push((page, r))
                    }
                }
            }
            if back {
                s.current = s.hits.len().saturating_sub(1)
            }
        } else if !s.hits.is_empty() {
            s.current = (s.current + if back { s.hits.len() - 1 } else { 1 }) % s.hits.len()
        }
        let (page, range) = s.hits.get(s.current)?;
        s.page = *page;
        s.anchor = range.start;
        s.range = range.clone();
        Some(*page)
    }
}
/// Whether the warning is due: a page in view is shown with part of it left
/// out. `view` is the top, the height, the scale and the page gap the list
/// last reported, and `dpr` the device pixels in one logical pixel.
fn noticed(state: &Session, spans: &[(f32, f32)], view: Option<[f32; 4]>, dpr: f32) -> bool {
    match view {
        Some([top, height, scale, gap]) if height > 0. => {
            visible_pages(spans, top, top + height, scale, gap)
                .any(|i| state.displayed_partial(i, scale * dpr, false))
        }
        // Until the list has reported itself, every page drawn so far counts.
        _ => state.cache[0].entries.iter().any(|e| e.2),
    }
}
fn invalidate(model: &VecModel<i32>, i: usize) {
    if let Some(old) = model.row_data(i) {
        model.set_row_data(i, old.wrapping_add(1))
    }
}
pub fn window(session: Session) -> std::result::Result<ViewerWindow, slint::PlatformError> {
    let win = ViewerWindow::new()?;
    win.set_pages(session.pages.len() as i32);
    win.set_paper_width(session.pages[0].width);
    win.set_paper_height(session.pages[0].height);
    let mut offset = 0.;
    let sizes = session
        .pages
        .iter()
        .map(|p| {
            let size = SheetSize {
                w: p.width,
                h: p.height,
                offset,
            };
            offset += p.height;
            size
        })
        .collect::<Vec<_>>();
    win.set_paper_width(session.pages.iter().map(|p| p.width).fold(1., f32::max));
    win.set_sizes(Rc::new(VecModel::from(sizes)).into());
    let versions = Rc::new(VecModel::from(vec![0; session.pages.len() * 2]));
    let marks = Rc::new(VecModel::from(vec![0; session.pages.len()]));
    win.set_versions(versions.clone().into());
    win.set_marks(marks.clone().into());
    let pages = session.pages.clone();
    let session = Rc::new(RefCell::new(session));
    let (send, receive) = mpsc::sync_channel::<()>(1);
    let requests = Arc::new(Mutex::new(Requests::default()));
    let jobs = requests.clone();
    let (ready, completed) = mpsc::sync_channel(1);
    let weak = win.as_weak();
    std::thread::spawn(move || {
        while receive.recv().is_ok() {
            loop {
                let next = jobs.lock().unwrap().start();
                let Some((key, stop)) = next else { break };
                let result = raster_with(&pages[key.page], key.scale, &stop);
                if stop.load(Ordering::Relaxed) {
                    // Abandoned: the replacement is already queued, or the
                    // page was scrolled out of view.
                    continue;
                }
                if ready.send((key, result)).is_err()
                    || weak.upgrade_in_event_loop(|w| w.invoke_refresh()).is_err()
                {
                    return;
                }
            }
        }
    });
    // The offset and height of every page, in points.
    let mut below = 0.;
    let spans: Rc<[(f32, f32)]> = session
        .borrow()
        .pages
        .iter()
        .map(|p| {
            below += p.height;
            (below - p.height, p.height)
        })
        .collect();
    // What the list last said about itself: top, height, scale and page gap.
    let viewport = Rc::new(std::cell::Cell::new(None::<[f32; 4]>));
    let pending = requests.clone();
    let s = session.clone();
    let weak = win.as_weak();
    let (changed, seen, extents) = (versions.clone(), viewport.clone(), spans.clone());
    win.on_refresh(move || {
        if let Ok((key, result)) = completed.try_recv() {
            let error = result.as_ref().err().copied();
            if !pending.lock().unwrap().complete(key, error) {
                return;
            }
            let window = weak.upgrade();
            if let Some(w) = &window {
                w.set_error_text(error.unwrap_or_default().into())
            }
            if let Ok((pixels, partial)) = result {
                let mut state = s.borrow_mut();
                state.note(key, partial);
                state.cache[key.thumbnail as usize].insert(key, pixels, partial);
                drop(state);
                invalidate(&changed, key.page * 2 + key.thumbnail as usize);
                if let Some(w) = &window {
                    let due = noticed(
                        &s.borrow(),
                        &extents,
                        seen.get(),
                        w.window().scale_factor(),
                    );
                    w.set_partial_notice(due)
                }
            }
        }
    });
    let s = session.clone();
    win.on_partial(move |i, k, thumb, _| {
        s.borrow().displayed_partial(i.max(0) as usize, k, thumb)
    });
    let scrolling = requests.clone();
    let s = session.clone();
    let weak = win.as_weak();
    win.on_scrolled(move |top, height, scale, gap| {
        if !(scale > 0. && top.is_finite() && height.is_finite() && gap.is_finite()) {
            return;
        }
        viewport.set(Some([top, height, scale, gap]));
        let visible = visible_pages(&spans, top, top + height, scale, gap);
        let dropped = scrolling.lock().unwrap().view(visible);
        // The geometry above repeats what the list does. Should the two ever
        // differ, a page the list still shows asks to be drawn again here.
        for page in dropped {
            invalidate(&versions, page * 2)
        }
        if let Some(w) = weak.upgrade() {
            let due = noticed(
                &s.borrow(),
                &spans,
                viewport.get(),
                w.window().scale_factor(),
            );
            w.set_partial_notice(due)
        }
    });
    let s = session.clone();
    win.on_raster(move |i, k, thumb, _| {
        let mut state = s.borrow_mut();
        let i = i as usize;
        let Some(p) = state.pages.get(i) else {
            return Image::default();
        };
        let key = job(i, p, k, thumb);
        let cache = &mut state.cache[thumb as usize];
        if let Some(hit) = cache.get(key) {
            requests.lock().unwrap().cancel(key);
            return Image::from_rgba8_premultiplied(hit);
        }
        requests.lock().unwrap().request(key);
        let _ = send.try_send(());
        // Until the page is drawn at this scale, its last raster stands in.
        cache
            .shown(key)
            .map(|e| Image::from_rgba8_premultiplied(e.1.clone()))
            .unwrap_or_default()
    });
    let s = session.clone();
    let dirty = marks.clone();
    win.on_select(move |i, x, y, b| {
        let prev = s.borrow().selection.page;
        s.borrow_mut().select(i as usize, x, y, b);
        invalidate(&dirty, prev);
        if prev != i as usize {
            invalidate(&dirty, i as usize)
        }
    });
    let s = session.clone();
    win.on_copy(move || {
        if let Err(e) = s.borrow_mut().copy() {
            eprintln!("{e}")
        }
    });
    let s = session.clone();
    let weak = win.as_weak();
    win.on_find(move |q, back| {
        let prev = s.borrow().selection.page;
        let found = s.borrow_mut().search(&q, back);
        invalidate(&marks, prev);
        if let Some(i) = found {
            invalidate(&marks, i)
        }
        if let Some(win) = weak.upgrade() {
            let state = s.borrow();
            win.set_status(if let Some(i) = found {
                win.set_match_y(state.highlights(i).first().map_or(0., |b| b.y));
                format!("{} / {}", state.selection.current + 1, state.match_count()).into()
            } else {
                "0 / 0".into()
            });
        }
        found.map_or(-1, |i| i as i32)
    });
    let s = session.clone();
    win.on_highlights(move |i, _| {
        Rc::new(VecModel::from(
            s.borrow()
                .highlights(i as usize)
                .into_iter()
                .map(|r| Highlight {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                })
                .collect::<Vec<_>>(),
        ))
        .into()
    });
    let weak = win.as_weak();
    win.on_activate(move |i, x, y| {
        let url = session
            .borrow()
            .pages
            .get(i as usize)
            .and_then(|p| p.link(x, y))
            .map(slint::SharedString::from);
        if let (Some(w), Some(url)) = (weak.upgrade(), url) {
            w.invoke_link(url)
        }
    });
    Ok(win)
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    #[test]
    fn lru_promotes_hits_and_separates_previews() {
        let pixels = Pixels::new(1, 1);
        let mut stores = [Cache::default(), Cache::default()];
        let key = |page| Job {
            page,
            scale: 1.,
            thumbnail: false,
        };
        for i in 0..12 {
            stores[0].insert(key(i), pixels.clone(), false)
        }
        assert!(stores[0].get(key(0)).is_some());
        stores[0].insert(key(12), pixels.clone(), false);
        stores[1].insert(
            Job {
                thumbnail: true,
                ..key(0)
            },
            pixels,
            false,
        );
        assert!(stores[0].get(key(0)).is_some());
        assert!(stores[0].get(key(1)).is_none());
        assert_eq!(stores[1].entries.len(), 1)
    }
    #[test]
    fn session_can_move_from_open_worker() {
        fn assert_send<T: Send>() {}
        assert_send::<Session>();
    }
}

#[test]
fn oversized_preview() {
    let k = Job {
        page: 0,
        scale: 1.,
        thumbnail: true,
    };
    let mut cache = Cache::default();
    cache.insert(k, Pixels::new(2000, 2000), false);
    assert!(cache.get(k).is_some());
}
#[test]
fn fold_variants() {
    assert_eq!(normalize("ىةیک").0, "يهيك")
}

#[test]
fn pending_zoom_and_scroll() {
    let mut q = Requests::default();
    let old = Job {
        page: 0,
        scale: 1.,
        thumbnail: false,
    };
    q.request(old);
    let new = Job { scale: 2., ..old };
    q.request(new);
    let latest = Job { page: 2, ..new };
    q.request(latest);
    assert_eq!(q.pop(), Some(latest));
    assert_eq!(q.pop(), Some(new));
    assert!(q.pop().is_none());
    assert!(!q.complete(old, Some("stale")));
    assert!(q.complete(new, Some("failed")));
    assert_eq!(q.error, Some("failed"));
    assert!(q.complete(latest, None));
    assert_eq!(q.error, None);
}

#[test]
fn stale_render_is_abandoned() {
    let mut q = Requests::default();
    let old = Job {
        page: 0,
        scale: 1.,
        thumbnail: false,
    };
    q.request(old);
    let (job, stop) = q.start().unwrap();
    assert_eq!(job, old);
    // Another page does not disturb the one being drawn.
    q.request(Job { page: 1, ..old });
    assert!(!stop.load(Ordering::Relaxed));
    // A new scale for the same page does.
    q.request(Job { scale: 2., ..old });
    assert!(stop.load(Ordering::Relaxed));
    let (job, stop) = q.start().unwrap();
    assert_eq!(job.scale, 2.);
    q.cancel(job);
    assert!(stop.load(Ordering::Relaxed));
}

#[test]
fn scrolling_drops_renders_outside_the_view() {
    let job = |page| Job {
        page,
        scale: 1.,
        thumbnail: false,
    };
    let mut q = Requests::default();
    let thumb = Job {
        thumbnail: true,
        ..job(3)
    };
    q.request(thumb);
    for page in 0..6 {
        q.request(job(page))
    }
    // The newest request is on the worker when the reader jumps far ahead.
    let (running, stop) = q.start().unwrap();
    assert_eq!(running, job(5));
    let mut dropped = q.view(20..22);
    dropped.sort_unstable();
    assert_eq!(dropped, [0, 1, 2, 3, 4, 5], "the pages to mark changed");
    assert!(stop.load(Ordering::Relaxed), "the stale page kept the worker");
    // Only the thumbnail is left: every full-size page was scrolled past.
    assert_eq!(q.pop(), Some(thumb));
    assert_eq!(q.pop(), None);
    assert!(!q.complete(running, None), "a stale result was accepted");
    assert!(q.complete(thumb, None));
    // A dropped page that comes back into view is asked for and drawn again,
    // the one that was on the worker included.
    q.request(job(5));
    q.request(job(4));
    assert_eq!(q.view(4..6), [0usize; 0]);
    let (again, stop) = q.start().unwrap();
    assert_eq!(again, job(4));
    assert!(!stop.load(Ordering::Relaxed));
    assert!(q.complete(again, None), "the page that came back was refused");
    assert_eq!(q.pop(), Some(job(5)));
    assert!(q.complete(job(5), None));

    // The pages next to the visible ones are kept for a short scroll.
    let mut q = Requests::default();
    for page in [3, 18, 19, 20, 21, 22, 23, 30] {
        q.request(job(page))
    }
    q.view(20..22);
    let mut kept = vec![];
    while let Some(j) = q.pop() {
        kept.push(j.page)
    }
    kept.sort_unstable();
    assert_eq!(kept, [19, 20, 21, 22]);

    // A neighbour on the worker is left to finish, and its result is used.
    let mut q = Requests::default();
    q.request(job(19));
    let (running, stop) = q.start().unwrap();
    q.view(20..22);
    assert!(!stop.load(Ordering::Relaxed));
    assert!(q.complete(running, None));
    // A visible page on the worker is not disturbed by scrolling either.
    q.request(job(21));
    let (running, stop) = q.start().unwrap();
    q.view(21..23);
    assert!(!stop.load(Ordering::Relaxed));
    assert!(q.complete(running, None));
}

#[test]
fn visible_pages_follow_the_scroll_position() {
    // Three pages of 100 points at scale 2: each takes 200 px and an 18 px gap.
    let pages = [(0., 100.), (100., 100.), (200., 100.)];
    assert_eq!(visible_pages(&pages, 0., 150., 2., 18.), 0..1);
    assert_eq!(visible_pages(&pages, 0., 219., 2., 18.), 0..2);
    assert_eq!(visible_pages(&pages, 217., 300., 2., 18.), 0..2);
    assert_eq!(visible_pages(&pages, 218., 300., 2., 18.), 1..2);
    assert_eq!(visible_pages(&pages, 300., 900., 2., 18.), 1..3);
    assert_eq!(visible_pages(&pages, 5000., 6000., 2., 18.), 3..3);
    assert_eq!(visible_pages(&[], 0., 100., 1., 18.), 0..0);
    // The gap is the one the list reports.
    assert_eq!(visible_pages(&pages, 205., 300., 2., 4.), 1..2);
}

#[cfg(test)]
fn blank_session(pages: usize) -> Session {
    let page = || {
        nosos_core::layout(&nosos_core::Document::default())
            .unwrap()
            .remove(0)
    };
    Session {
        truncated: false,
        pages: Arc::new((0..pages).map(|_| page()).collect()),
        cache: Default::default(),
        selection: Selection::default(),
        external: vec![],
        partial: Default::default(),
    }
}

/// While a page is drawn at a new scale the view shows its old raster. The
/// warning is the one of the raster on screen, thumbnails included.
#[test]
fn warning_follows_the_raster_on_screen() {
    let mut s = blank_session(3);
    let key = |page, scale, thumbnail| job(page, &s.pages[page], scale, thumbnail);
    let (old, new, small) = (key(0, 1., false), key(0, 2., false), key(0, 0.157, true));
    let sound = key(1, 1., false);
    assert!(!s.displayed_partial(0, 1., false), "nothing is shown yet");
    s.cache[0].insert(old, Pixels::new(1, 1), true);
    s.cache[0].insert(sound, Pixels::new(1, 1), false);
    assert!(s.displayed_partial(0, 1., false));
    assert!(
        s.displayed_partial(0, 2., false),
        "the old raster stands in at the new zoom, and it is partial"
    );
    assert!(!s.displayed_partial(1, 2., false));
    assert!(!s.displayed_partial(2, 1., false));
    assert!(!s.displayed_partial(9, 1., false));
    // The raster at the new scale is whole: the warning goes with the old one.
    s.cache[0].insert(new, Pixels::new(1, 1), false);
    assert!(!s.displayed_partial(0, 2., false));
    assert!(s.displayed_partial(0, 1., false));
    // A thumbnail has its own answer.
    assert!(!s.displayed_partial(0, 0.157, true));
    s.cache[1].insert(small, Pixels::new(1, 1), true);
    assert!(s.displayed_partial(0, 0.157, true));
    assert!(!s.displayed_partial(1, 0.157, true));
}

/// The warning is due while a partial page is in view, and only then.
#[test]
fn warning_is_due_while_a_partial_page_is_in_view() {
    let mut s = blank_session(3);
    let mut below = 0.;
    let spans: Vec<(f32, f32)> = s
        .pages
        .iter()
        .map(|p| {
            below += p.height;
            (below - p.height, p.height)
        })
        .collect();
    let height = s.pages[0].height;
    assert!(!noticed(&s, &spans, None, 1.));
    let key = job(0, &s.pages[0], 1., false);
    s.cache[0].insert(key, Pixels::new(1, 1), true);
    // Before the list reports itself, any partial raster counts.
    assert!(noticed(&s, &spans, None, 1.));
    assert!(noticed(&s, &spans, Some([0., 0., 1., 18.]), 1.));
    // The first page is in view, then scrolled out, then back.
    assert!(noticed(&s, &spans, Some([0., 500., 1., 18.]), 1.));
    assert!(noticed(&s, &spans, Some([height - 10., 500., 1., 18.]), 1.));
    assert!(!noticed(&s, &spans, Some([height + 18., 500., 1., 18.]), 1.));
    assert!(!noticed(&s, &spans, Some([2. * height, 500., 1., 18.]), 1.));
    assert!(noticed(&s, &spans, Some([10., 500., 1., 18.]), 1.));
    // At another zoom the old raster is still the one shown.
    assert!(noticed(&s, &spans, Some([0., 500., 0.5, 18.]), 1.));
    assert!(noticed(&s, &spans, Some([0., 500., 1., 18.]), 2.));
}

#[test]
fn partial_render_reaches_the_session() {
    let mut page = nosos_core::layout(&nosos_core::Document::default())
        .unwrap()
        .remove(0);
    let stop = AtomicBool::new(false);
    assert!(!raster_with(&page, 1., &stop).unwrap().1);
    let full = Rect {
        x: 0.,
        y: 0.,
        w: page.width,
        h: page.height,
    };
    // More full-page fills than one page is allowed to draw.
    for _ in 0..64 {
        page.items.push(nosos_core::Item::Rect(full, [0, 0, 0]))
    }
    assert!(raster_with(&page, 1., &stop).unwrap().1);
    let mut s = Session {
        truncated: false,
        pages: Arc::new(vec![page]),
        cache: Default::default(),
        selection: Selection::default(),
        external: vec![],
        partial: Default::default(),
    };
    assert!(!s.partial(0, 1.));
    assert!(!s.displayed_partial(0, 1., false));
    s.raster(0, 1.).unwrap();
    assert!(s.partial(0, 1.), "the omission never reached the host");
    assert!(s.displayed_partial(0, 1., false));
    assert!(!s.partial(0, 2.), "another zoom has its own answer");
    assert!(!s.partial(7, 1.));
}

/// The warning shown on a partial page is the one the renderer documents, in
/// both languages of the viewer.
#[test]
fn partial_notice_is_in_the_viewer() {
    let ui = include_str!("../ui/viewer.slint");
    for notice in nosos_render::PARTIAL_NOTICE {
        assert!(ui.contains(notice), "{notice:?} is not in the viewer");
    }
}
