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
        pure callback raster <=> view.raster;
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
                    Button { text: "إغلاق"; clicked => { about-popup.close(); } }
                }
            }
        }
    }
}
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
}
#[derive(Default)]
struct Cache {
    entries: VecDeque<(Job, Pixels)>,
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
    fn insert(&mut self, key: Job, pixels: Pixels) {
        let max = if key.thumbnail { 12 << 20 } else { 96 << 20 };
        self.bytes += pixels.as_bytes().len();
        self.entries.push_back((key, pixels));
        while self.entries.len() > 1
            && (self.bytes > max || self.entries.len() > if key.thumbnail { 96 } else { 12 })
        {
            if let Some((_, old)) = self.entries.pop_front() {
                self.bytes -= old.as_bytes().len()
            } else {
                break;
            }
        }
    }
}
fn raster(page: &Page, scale: f32) -> Result<Pixels> {
    raster_with(page, scale, &AtomicBool::new(false))
}
fn raster_with(page: &Page, scale: f32, stop: &AtomicBool) -> Result<Pixels> {
    let map = nosos_render::render_with(page, scale, stop)?;
    Ok(Pixels::clone_from_slice(
        map.data(),
        map.width(),
        map.height(),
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
            let pixels = raster(page, key.scale)?;
            self.cache[0].insert(key, pixels.clone());
            pixels
        };
        Ok(Image::from_rgba8_premultiplied(pixels))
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
                    // Abandoned: the replacement is already queued.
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
    let pending = requests.clone();
    let s = session.clone();
    let weak = win.as_weak();
    win.on_refresh(move || {
        if let Ok((key, result)) = completed.try_recv() {
            let error = result.as_ref().err().copied();
            if !pending.lock().unwrap().complete(key, error) {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_error_text(error.unwrap_or_default().into())
            }
            if let Ok(pixels) = result {
                s.borrow_mut().cache[key.thumbnail as usize].insert(key, pixels);
                invalidate(&versions, key.page * 2 + key.thumbnail as usize)
            }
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
        cache
            .entries
            .iter()
            .rev()
            .find(|e| e.0.page == i)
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
            stores[0].insert(key(i), pixels.clone())
        }
        assert!(stores[0].get(key(0)).is_some());
        stores[0].insert(key(12), pixels.clone());
        stores[1].insert(
            Job {
                thumbnail: true,
                ..key(0)
            },
            pixels,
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
    cache.insert(k, Pixels::new(2000, 2000));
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
