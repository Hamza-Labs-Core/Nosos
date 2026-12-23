// SPDX-License-Identifier: MPL-2.0
//! Slint bridge. The embeddable component lives in ui/viewer.slint; the
//! windows in ui/app.slint wrap it, and the editor, in the Maktab chrome.
mod chrome;
pub mod desktop;
mod editor;
pub mod plural;
mod recovery;
mod settings;
pub mod update;
pub use editor::{Desktop, EditorController};
use nosos_core::{Page, Rect, Result};
pub use recovery::{recovered, recovery_folder, Recovered};
pub use settings::{author, settings_folder};
use slint::{ComponentHandle, Image, Model, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::{cell::RefCell, collections::VecDeque, ops::Range, rc::Rc};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use unicode_casefold::UnicodeCaseFold;

// The windows, compiled by the build script with the Maktab kit.
slint::include_modules!();
pub use nosos_core;

fn document_fonts() -> Result<()> {
    nosos_text::register_alexandria(&ALEXANDRIA).map_err(|_| "invalid Alexandria font")
}
pub use nosos_render::PARTIAL_NOTICE;
type Pixels = SharedPixelBuffer<Rgba8Pixel>;
#[derive(Clone, Copy, PartialEq, Debug)]
struct Job {
    mode: i32,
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
    /// Ask for a raster. Returns whether it was queued: false when the same
    /// one is already wanted.
    fn request(&mut self, key: Job) -> bool {
        let slot = (key.page, key.thumbnail);
        if self.desired.insert(slot, key) == Some(key) {
            return false;
        }
        self.abandon(slot);
        self.queue.retain(|j| (j.page, j.thumbnail) != slot);
        self.queue.push_back(key);
        true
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
            .filter(|j| !wanted(j))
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
/// points, and `gap` is the space the view leaves between pages: the list
/// puts half of it above each page and half under it. The gap is not part of
/// its page: a view that shows only the gap beside a page does not show that
/// page.
fn visible_pages(
    pages: &[(f32, f32)],
    top: f32,
    bottom: f32,
    scale: f32,
    gap: f32,
) -> Range<usize> {
    let start = |i: usize| pages[i].0 * scale + gap * i as f32 + gap / 2.;
    let first = (0..pages.len())
        .find(|&i| start(i) + pages[i].1 * scale > top)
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
    /// The raster asked for and whether part of its page was left out.
    fn get(&mut self, key: Job) -> Option<(Pixels, bool)> {
        let i = self.entries.iter().position(|e| e.0 == key)?;
        let entry = self.entries.remove(i)?;
        let result = (entry.1.clone(), entry.2);
        self.entries.push_back(entry);
        Some(result)
    }
    /// The raster the view shows for a request: the one asked for, or, until
    /// that is drawn, the newest one of the same page at another scale.
    fn shown(&self, key: Job) -> Option<&(Job, Pixels, bool)> {
        self.entries.iter().find(|e| e.0 == key).or_else(|| {
            self.entries
                .iter()
                .rev()
                .find(|e| e.0.page == key.page && e.0.mode == key.mode)
        })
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
    raster_mode(page, scale, stop, 0)
}

fn display(
    page: &Page,
    scale: f32,
    stop: &AtomicBool,
    mode: i32,
) -> Result<nosos_render::Rendered> {
    match maktab_kit::paper::theme(mode) {
        None => nosos_render::render_checked(page, scale, stop),
        Some(p) => nosos_render::render_display(
            page,
            scale,
            stop,
            p.page,
            |c, marked| if marked { p.marked_ink(c) } else { p.ink(c) },
            |c, marked| if marked { p.marker(c) } else { p.shading(c) },
        ),
    }
}

fn raster_mode(page: &Page, scale: f32, stop: &AtomicBool, mode: i32) -> Result<(Pixels, bool)> {
    let rendered = display(page, scale, stop, mode)?;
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
        mode: 0,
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
    /// Specific reason the document or layout is incomplete (local omission,
    /// early layout stop, or incomplete file read).
    pub truncation: nosos_core::TruncationKind,
    /// One or more objects in the document could not be drawn, while text is intact.
    pub undrawn: bool,
    /// Kinds of undrawn objects in the document, deduplicated in encounter order.
    pub undrawn_kinds: Vec<nosos_core::UndrawnKind>,
    /// Count of undrawn objects per kind, in encounter order.
    pub undrawn_counts: Vec<(nosos_core::UndrawnKind, usize)>,
    pages: Arc<Vec<Page>>,
    cache: [Cache; 2],
    selection: Selection,
    pub external: Vec<Arc<str>>,
    /// Full-size renders that left part of the page out, by page and scale.
    partial: std::collections::HashSet<(usize, u32)>,
    /// Whether the raster last handed to the view for a page, full-size or
    /// thumbnail, has part of the page left out. This is what is on screen:
    /// the view keeps a raster after the cache has let it go.
    shown: std::collections::HashMap<(usize, bool), bool>,
}
/// What the view is given for a request.
struct Handed {
    /// The raster asked for, or one of the same page standing in for it.
    pixels: Option<Pixels>,
    /// The raster is the one asked for.
    exact: bool,
    /// The page now shows a different answer to "is part of it left out".
    changed: bool,
}
impl Session {
    /// Parse and paginate on a worker. Move the result to the Slint event loop.
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let doc = nosos_core::parse(bytes)?;
        Self::from_document(&doc)
    }
    /// Paginate an already-parsed or freshly edited [`nosos_core::Document`].
    pub fn from_document(doc: &nosos_core::Document) -> Result<Self> {
        document_fonts()?;
        let pages = Arc::new(nosos_core::layout(doc)?);
        let truncation = resolve_truncation(doc.truncated, &pages);
        Ok(Self {
            truncated: truncation != nosos_core::TruncationKind::None,
            truncation,
            undrawn: doc.undrawn || pages.iter().any(|p| p.undrawn),
            undrawn_kinds: doc.undrawn_kinds.clone(),
            undrawn_counts: doc.undrawn_counts.clone(),
            pages,
            cache: Default::default(),
            selection: Selection::default(),
            external: doc.external.clone(),
            partial: Default::default(),
            shown: Default::default(),
        })
    }
    /// Paginate the live document of a [`nosos_core::edit::EditSession`].
    pub fn from_edit_session(edit: &nosos_core::edit::EditSession) -> Result<Self> {
        Self::from_document(edit.document())
    }
    /// Re-paginate after an edit, invalidating stale rasters, selection, and partial flags.
    pub fn reload_document(&mut self, doc: &nosos_core::Document) -> Result<()> {
        let pages = Arc::new(nosos_core::layout(doc)?);
        let truncation = resolve_truncation(doc.truncated, &pages);
        self.truncated = truncation != nosos_core::TruncationKind::None;
        self.truncation = truncation;
        self.undrawn = doc.undrawn || pages.iter().any(|p| p.undrawn);
        self.undrawn_kinds = doc.undrawn_kinds.clone();
        self.undrawn_counts = doc.undrawn_counts.clone();
        self.pages = pages;
        self.cache = Default::default();
        self.selection = Selection::default();
        self.external = doc.external.clone();
        self.partial.clear();
        self.shown.clear();
        Ok(())
    }
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }
    /// Synchronous adapter for hosts managing their own rendering workers.
    pub fn raster(&mut self, i: usize, scale: f32) -> Result<Image> {
        let page = self.pages.get(i).ok_or("page index")?;
        let key = job(i, page, scale, false);
        let (pixels, partial) = if let Some(hit) = self.cache[0].get(key) {
            hit
        } else {
            let (pixels, partial) = raster(page, key.scale)?;
            self.cache[0].insert(key, pixels.clone(), partial);
            self.note(key, partial);
            (pixels, partial)
        };
        self.shown.insert((i, false), partial);
        Ok(Image::from_rgba8_premultiplied(pixels))
    }
    /// Hand the view what it shows for a request, and remember it: the raster
    /// asked for, or, until that is drawn, the newest one of the same page at
    /// another scale, or nothing.
    fn hand_out(&mut self, key: Job) -> Handed {
        let cache = &mut self.cache[key.thumbnail as usize];
        let (pixels, exact, partial) = match cache.get(key) {
            Some((pixels, partial)) => (Some(pixels), true, partial),
            None => match cache.shown(key) {
                Some(e) => (Some(e.1.clone()), false, e.2),
                None => (None, false, false),
            },
        };
        let before = self.shown.insert((key.page, key.thumbnail), partial);
        Handed {
            pixels,
            exact,
            changed: before.unwrap_or(false) != partial,
        }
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
    /// Whether the raster last handed out for this page has part of the page
    /// left out: the raster on screen, which the view keeps after the cache
    /// has let it go. While a page is being drawn at a new scale the view
    /// shows its raster from the old one, and this is the answer for that
    /// raster. `thumbnail` asks about the small page in the rail.
    pub fn displayed_partial(&self, i: usize, thumbnail: bool) -> bool {
        self.shown.get(&(i, thumbnail)).copied().unwrap_or(false)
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
/// last reported.
fn noticed(state: &Session, spans: &[(f32, f32)], view: Option<[f32; 4]>) -> bool {
    match view {
        Some([top, height, scale, gap]) if height > 0. => {
            visible_pages(spans, top, top + height, scale, gap)
                .any(|i| state.displayed_partial(i, false))
        }
        // Until the list has reported itself, every page handed out counts.
        _ => state
            .shown
            .iter()
            .any(|(slot, partial)| !slot.1 && *partial),
    }
}
/// Instrumentation of the render worker for the tests of this workspace. It
/// is public only with the feature `test-probe`, which no release build has.
mod probe {
    use super::Job;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    /// A step in the life of a render, for [`Probe`].
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Step {
        /// The view asked for the raster and it was queued.
        Requested,
        /// The worker took it.
        Started,
        /// The worker gave it up: it was replaced or scrolled out of view.
        Abandoned,
        /// It was drawn and handed to the view.
        Completed,
    }
    /// One entry of the log of a [`Probe`]: step, page, scale, thumbnail.
    pub type Record = (Step, usize, f32, bool);
    /// Instrumentation of the render worker for the tests of this workspace. It
    /// is not part of the supported interface and may change without notice.
    pub struct Probe {
        /// The page whose full-size render waits on the worker, or `usize::MAX`.
        hold: std::sync::atomic::AtomicUsize,
        /// Every step so far: step, page, scale, thumbnail. `None` records nothing.
        log: Option<Mutex<Vec<Record>>>,
    }
    impl Default for Probe {
        fn default() -> Self {
            Self {
                hold: std::sync::atomic::AtomicUsize::new(usize::MAX),
                log: None,
            }
        }
    }
    // Only the tests record, hold and read the log.
    #[cfg_attr(not(feature = "test-probe"), allow(dead_code))]
    impl Probe {
        /// A probe that keeps a log.
        pub fn recording() -> Self {
            Self {
                log: Some(Mutex::new(vec![])),
                ..Default::default()
            }
        }
        /// Keep the worker waiting when it takes a full-size render of `page`,
        /// until the render is abandoned or the hold is lifted with `None`.
        pub fn hold(&self, page: Option<usize>) {
            self.hold
                .store(page.unwrap_or(usize::MAX), Ordering::Relaxed)
        }
        /// The steps recorded so far: step, page, scale, thumbnail.
        pub fn log(&self) -> Vec<Record> {
            self.log
                .as_ref()
                .map(|log| log.lock().unwrap().clone())
                .unwrap_or_default()
        }
        pub(crate) fn note(&self, step: Step, job: Job) {
            if let Some(log) = &self.log {
                log.lock()
                    .unwrap()
                    .push((step, job.page, job.scale, job.thumbnail))
            }
        }
        /// Wait while `job` is held and not yet abandoned.
        pub(crate) fn wait(&self, job: Job, stop: &AtomicBool) {
            while !job.thumbnail
                && self.hold.load(Ordering::Relaxed) == job.page
                && !stop.load(Ordering::Relaxed)
            {
                std::thread::sleep(std::time::Duration::from_millis(1))
            }
        }
    }
}
#[cfg(feature = "test-probe")]
#[doc(hidden)]
pub use probe::{Probe, Record, Step};
#[cfg(not(feature = "test-probe"))]
use probe::{Probe, Step};
fn invalidate(model: &VecModel<i32>, i: usize) {
    if let Some(old) = model.row_data(i) {
        model.set_row_data(i, old.wrapping_add(1))
    }
}
/// Connects the title bar of a viewer window: the command palette, the
/// suite switcher and the window buttons. [`window`] does this; a window made
/// with `ViewerWindow::new` to show an error needs it too.
pub fn attach_chrome(win: &ViewerWindow) {
    attach_chrome_with_path(win, None);
}

/// Connects the title bar and signed in-app updater of a viewer window,
/// tracking `document_path` so update handoff blocks if the open document
/// resides inside the managed installation folder.
pub fn attach_chrome_with_path(win: &ViewerWindow, document_path: Option<std::path::PathBuf>) {
    maktab_kit::install_page_view!(win, Nosos, crate);
    // The words typed in the palette, for its first row: find them.
    let typed = Rc::new(RefCell::new(String::new()));
    let words = typed.clone();
    win.on_filter_commands(move |all, query| {
        let query = query.trim();
        *words.borrow_mut() = query.to_owned();
        let shown = all
            .iter()
            .filter_map(|command| {
                if command.id == FIND_ROW {
                    // The search of the document for the words typed.
                    (!query.is_empty()).then(|| PaletteItem {
                        ar: format!("{}{query}", command.ar).into(),
                        en: format!("{}{query}", command.en).into(),
                        ..command
                    })
                } else {
                    chrome::matches(&command, query).then_some(command)
                }
            })
            .collect::<Vec<_>>();
        Rc::new(VecModel::from(shown)).into()
    });
    let weak = win.as_weak();
    win.on_command(move |row| {
        if let Some(win) = weak.upgrade() {
            if row == FIND_ROW {
                win.invoke_run("find".into(), typed.borrow().as_str().into());
            } else {
                win.invoke_run_command(row);
            }
        }
    });
    chrome::attach(win);
    update::attach_viewer(win, document_path);
}
/// The row of the palette that finds the words typed in the document.
const FIND_ROW: i32 = 0;
pub fn window(session: Session) -> std::result::Result<ViewerWindow, slint::PlatformError> {
    open(session, Arc::new(Probe::default()), None)
}
/// Opens a [`ViewerWindow`] on `session` while propagating `document_path` to
/// the in-app updater.
pub fn window_with_path(
    session: Session,
    document_path: Option<std::path::PathBuf>,
) -> std::result::Result<ViewerWindow, slint::PlatformError> {
    open(session, Arc::new(Probe::default()), document_path)
}
/// [`window`] with the render worker instrumented. For tests.
#[cfg(feature = "test-probe")]
#[doc(hidden)]
pub fn window_probed(
    session: Session,
    probe: Arc<Probe>,
) -> std::result::Result<ViewerWindow, slint::PlatformError> {
    open(session, probe, None)
}
/// A viewer window with no document: the welcome state, with its Open
/// action. The host answers `open-file` and hands the document to [`show`].
pub fn welcome() -> std::result::Result<ViewerWindow, slint::PlatformError> {
    let win = ViewerWindow::new()?;
    attach_chrome(&win);
    win.set_welcome(true);
    Ok(win)
}
/// Shows the document in a viewer window that has none: one from
/// [`welcome`]. The welcome state goes.
pub fn show(win: &ViewerWindow, session: Session) {
    bind(win, session, Arc::new(Probe::default()))
}
/// Shows the document in a viewer window from [`welcome`] and updates the
/// updater's tracked open-document path to `document_path`.
pub fn show_with_path(win: &ViewerWindow, session: Session, document_path: std::path::PathBuf) {
    update::set_viewer_document_path(win, Some(document_path));
    bind(win, session, Arc::new(Probe::default()))
}
fn open(
    session: Session,
    probe: Arc<Probe>,
    document_path: Option<std::path::PathBuf>,
) -> std::result::Result<ViewerWindow, slint::PlatformError> {
    let win = ViewerWindow::new()?;
    attach_chrome_with_path(&win, document_path);
    bind(&win, session, probe);
    Ok(win)
}
fn resolve_truncation(doc_truncated: bool, pages: &[Page]) -> nosos_core::TruncationKind {
    use nosos_core::TruncationKind;
    if doc_truncated {
        return TruncationKind::IncompleteRead;
    }
    let mut kind = TruncationKind::None;
    for p in pages {
        let pk = if p.truncation != TruncationKind::None {
            p.truncation
        } else if p.truncated {
            TruncationKind::LayoutStopped
        } else {
            TruncationKind::None
        };
        kind = match (kind, pk) {
            (TruncationKind::IncompleteRead, _) | (_, TruncationKind::IncompleteRead) => {
                TruncationKind::IncompleteRead
            }
            (TruncationKind::LayoutStopped, _) | (_, TruncationKind::LayoutStopped) => {
                TruncationKind::LayoutStopped
            }
            (TruncationKind::LocalOmission, _) | (_, TruncationKind::LocalOmission) => {
                TruncationKind::LocalOmission
            }
            _ => TruncationKind::None,
        };
    }
    kind
}

fn format_undrawn_item(kind: nosos_core::UndrawnKind, count: usize, arabic: bool) -> String {
    use nosos_core::UndrawnKind;
    if !arabic {
        let (singular, plural) = match kind {
            UndrawnKind::Chart => ("chart", "charts"),
            UndrawnKind::SmartArt => ("SmartArt diagram", "SmartArt diagrams"),
            UndrawnKind::Shape => ("shape", "shapes"),
            UndrawnKind::Drawing => ("drawing", "drawings"),
            UndrawnKind::EmbeddedObject => ("embedded object", "embedded objects"),
            UndrawnKind::LinkedPicture => ("linked picture", "linked pictures"),
            _ => ("object", "objects"),
        };
        return if count == 1 {
            format!("1 {singular}")
        } else {
            format!("{count} {plural}")
        };
    }
    const CHART: plural::ArabicForms<'static> = plural::ArabicForms {
        zero: "0 مخططات",
        one: "مخطط واحد",
        two: "مخططان",
        few: "{n} مخططات",
        many: "{n} مخططًا",
        other: "{n} مخطط",
    };
    const SMARTART: plural::ArabicForms<'static> = plural::ArabicForms {
        zero: "0 رسوم SmartArt",
        one: "رسم SmartArt واحد",
        two: "رسما SmartArt",
        few: "{n} رسوم SmartArt",
        many: "{n} رسم SmartArt",
        other: "{n} رسم SmartArt",
    };
    const SHAPE: plural::ArabicForms<'static> = plural::ArabicForms {
        zero: "0 أشكال",
        one: "شكل واحد",
        two: "شكلان",
        few: "{n} أشكال",
        many: "{n} شكلًا",
        other: "{n} شكل",
    };
    const DRAWING: plural::ArabicForms<'static> = plural::ArabicForms {
        zero: "0 رسومات",
        one: "رسم واحد",
        two: "رسمان",
        few: "{n} رسومات",
        many: "{n} رسمًا",
        other: "{n} رسم",
    };
    const EMBEDDED: plural::ArabicForms<'static> = plural::ArabicForms {
        zero: "0 عناصر مضمّنة",
        one: "عنصر مضمّن واحد",
        two: "عنصران مضمّنان",
        few: "{n} عناصر مضمّنة",
        many: "{n} عنصرًا مضمّنًا",
        other: "{n} عنصر مضمّن",
    };
    const LINKED_PICTURE: plural::ArabicForms<'static> = plural::ArabicForms {
        zero: "0 صور مرتبطة",
        one: "صورة مرتبطة واحدة",
        two: "صورتان مرتبطتان",
        few: "{n} صور مرتبطة",
        many: "{n} صورة مرتبطة",
        other: "{n} صورة مرتبطة",
    };
    const OBJECT: plural::ArabicForms<'static> = plural::ArabicForms {
        zero: "0 عناصر",
        one: "عنصر واحد",
        two: "عنصران",
        few: "{n} عناصر",
        many: "{n} عنصرًا",
        other: "{n} عنصر",
    };
    let forms = match kind {
        UndrawnKind::Chart => &CHART,
        UndrawnKind::SmartArt => &SMARTART,
        UndrawnKind::Shape => &SHAPE,
        UndrawnKind::Drawing => &DRAWING,
        UndrawnKind::EmbeddedObject => &EMBEDDED,
        UndrawnKind::LinkedPicture => &LINKED_PICTURE,
        _ => &OBJECT,
    };
    forms.format(count as u64)
}

/// Format the compact info-bar notice for a document with undrawn objects,
/// counting and naming what could not be shown, in one language only.
pub fn undrawn_notice(
    counts: &[(nosos_core::UndrawnKind, usize)],
    editing: bool,
    arabic: bool,
) -> String {
    let entries: Vec<(nosos_core::UndrawnKind, usize)> =
        counts.iter().copied().filter(|(_, n)| *n > 0).collect();
    if entries.is_empty() {
        return if arabic {
            if editing {
                "لا تظهر بعض العناصر هنا، وتبقى محفوظة في الملف عند الحفظ.".to_owned()
            } else {
                "لا تظهر بعض العناصر هنا، لكنها محفوظة في الملف كما هي.".to_owned()
            }
        } else if editing {
            "Some objects aren't shown here. They stay in the file when you save.".to_owned()
        } else {
            "Some objects aren't shown here. They remain in the file.".to_owned()
        };
    }
    // Only the link is stored. Keep the promise about embedded objects
    // separate from the sentence about linked pictures.
    if entries.len() > 1 {
        if let Some(index) = entries
            .iter()
            .position(|(kind, _)| *kind == nosos_core::UndrawnKind::LinkedPicture)
        {
            let mut objects = entries;
            let linked = objects.remove(index);
            return format!(
                "{} {}",
                undrawn_notice(&objects, editing, arabic),
                undrawn_notice(&[linked], editing, arabic)
            );
        }
    }
    let total: usize = entries.iter().map(|(_, n)| *n).sum();
    let names: Vec<String> = entries
        .iter()
        .map(|&(k, n)| format_undrawn_item(k, n, arabic))
        .collect();
    let list = if arabic {
        names.join(" و")
    } else {
        match names.as_slice() {
            [only] => only.clone(),
            [a, b] => format!("{a} and {b}"),
            [init @ .., last] => format!("{}, and {last}", init.join(", ")),
            [] => String::new(),
        }
    };
    let only_linked = entries.len() == 1 && entries[0].0 == nosos_core::UndrawnKind::LinkedPicture;
    if arabic {
        if only_linked {
            if total == 1 {
                if editing {
                    format!("{list} غير معروضة هنا، ويبقى رابطها في المستند عند الحفظ.")
                } else {
                    format!("{list} غير معروضة هنا، لكن رابطها يبقى في المستند كما هو.")
                }
            } else if total == 2 {
                if editing {
                    format!("{list} غير معروضتان هنا، ويبقى رابطاهما في المستند عند الحفظ.")
                } else {
                    format!("{list} غير معروضتان هنا، ورابطاهما يبقيان في المستند كما هما.")
                }
            } else if editing {
                format!("{list} غير معروضة هنا، وتبقى روابطها في المستند عند الحفظ.")
            } else {
                format!("{list} غير معروضة هنا، لكن روابطها تبقى في المستند كما هي.")
            }
        } else if total == 1 {
            if editing {
                format!("لا يظهر {list} هنا، ويبقى محفوظًا في الملف عند الحفظ.")
            } else {
                format!("لا يظهر {list} هنا، لكنه محفوظ في الملف كما هو.")
            }
        } else if entries.len() == 1 && total == 2 {
            if editing {
                format!("لا يظهر {list} هنا، ويبقيان محفوظَين في الملف عند الحفظ.")
            } else {
                format!("لا يظهر {list} هنا، لكنهما محفوظان في الملف كما هما.")
            }
        } else if editing {
            format!("لا تظهر {list} هنا، وتبقى محفوظة في الملف عند الحفظ.")
        } else {
            format!("لا تظهر {list} هنا، لكنها محفوظة في الملف كما هي.")
        }
    } else if only_linked {
        if total == 1 {
            if editing {
                format!("{list} isn't shown here. Its link stays in the document when you save.")
            } else {
                format!("{list} isn't shown here. Its link stays in the document.")
            }
        } else if editing {
            format!("{list} aren't shown here. Their links stay in the document when you save.")
        } else {
            format!("{list} aren't shown here. Their links stay in the document.")
        }
    } else if total == 1 {
        if editing {
            format!("{list} isn't shown here. It stays in the file when you save.")
        } else {
            format!("{list} isn't shown here. It remains in the file.")
        }
    } else if editing {
        format!("{list} aren't shown here. They stay in the file when you save.")
    } else {
        format!("{list} aren't shown here. They remain in the file.")
    }
}

/// Format the compact info-bar notice for an incomplete document or layout,
/// separating local omissions, early layout stops, and incomplete file reads.
pub fn truncation_notice(
    kind: nosos_core::TruncationKind,
    pages_shown: usize,
    arabic: bool,
) -> String {
    use nosos_core::TruncationKind;
    match kind {
        TruncationKind::None => String::new(),
        TruncationKind::LocalOmission => {
            if arabic {
                "تعذّر عرض جزء من المحتوى. لم يتغيّر ملفك.".to_owned()
            } else {
                "Some content couldn't be displayed. Your file hasn't been changed.".to_owned()
            }
        }
        TruncationKind::LayoutStopped => {
            if arabic {
                match pages_shown {
                    0 | 1 => "هذا المستند أكبر من أن يُعرض بالكامل؛ تُعرض الصفحة 1 فقط، ولم يتغيّر ملفك.".to_owned(),
                    2 => "هذا المستند أكبر من أن يُعرض بالكامل؛ تُعرض الصفحتان 1 و2 فقط، ولم يتغيّر ملفك.".to_owned(),
                    n => format!("هذا المستند أكبر من أن يُعرض بالكامل؛ تُعرض الصفحات 1–{n} فقط، ولم يتغيّر ملفك."),
                }
            } else if pages_shown <= 1 {
                "This document is too large to display in full. You're seeing page 1 only. Your file hasn't been changed.".to_owned()
            } else {
                format!(
                    "This document is too large to display in full. You're seeing pages 1–{pages_shown}. Your file hasn't been changed."
                )
            }
        }
        TruncationKind::IncompleteRead => {
            if arabic {
                match pages_shown {
                    0 | 1 => "لم يُقرأ هذا المستند بالكامل؛ تُعرض الصفحة 1 فقط، وعُطّل الحفظ لحماية ملفك.".to_owned(),
                    2 => "لم يُقرأ هذا المستند بالكامل؛ تُعرض الصفحتان 1 و2 فقط، وعُطّل الحفظ لحماية ملفك.".to_owned(),
                    n => format!("لم يُقرأ هذا المستند بالكامل؛ تُعرض الصفحات 1–{n} فقط، وعُطّل الحفظ لحماية ملفك."),
                }
            } else if pages_shown <= 1 {
                "This document wasn't read in full. You're seeing page 1 only, and saving is disabled to protect your file.".to_owned()
            } else {
                format!(
                    "This document wasn't read in full. You're seeing pages 1–{pages_shown}, and saving is disabled to protect your file."
                )
            }
        }
        _ => {
            if arabic {
                "تعذّر عرض جزء من المحتوى. لم يتغيّر ملفك.".to_owned()
            } else {
                "Some content couldn't be displayed. Your file hasn't been changed.".to_owned()
            }
        }
    }
}

/// Format the compact info-bar notice for a document whose layout stopped after `pages_shown`.
pub fn truncated_notice(pages_shown: usize, arabic: bool) -> String {
    truncation_notice(
        nosos_core::TruncationKind::LayoutStopped,
        pages_shown,
        arabic,
    )
}

/// Document-level notice text for the viewer's compact info bar, in one language.
pub fn document_notice(session: &Session, arabic: bool) -> String {
    let kind = if session.truncation != nosos_core::TruncationKind::None {
        session.truncation
    } else if session.truncated {
        nosos_core::TruncationKind::LayoutStopped
    } else {
        nosos_core::TruncationKind::None
    };
    if kind != nosos_core::TruncationKind::None {
        truncation_notice(kind, session.pages.len(), arabic)
    } else if session.undrawn {
        if !session.undrawn_counts.is_empty() {
            undrawn_notice(&session.undrawn_counts, false, arabic)
        } else {
            let fallback: Vec<_> = session.undrawn_kinds.iter().map(|&k| (k, 1)).collect();
            undrawn_notice(&fallback, false, arabic)
        }
    } else {
        String::new()
    }
}

/// Connects the pages of the document to the window, and starts the worker
/// that draws them.
fn bind(win: &ViewerWindow, session: Session, probe: Arc<Probe>) {
    win.set_welcome(false);
    win.set_document_truncated(session.truncated);
    win.set_document_notice_en(document_notice(&session, false).into());
    win.set_document_notice_ar(document_notice(&session, true).into());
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
    let watch = probe.clone();
    std::thread::spawn(move || {
        while receive.recv().is_ok() {
            loop {
                let next = jobs.lock().unwrap().start();
                let Some((key, stop)) = next else { break };
                watch.note(Step::Started, key);
                watch.wait(key, &stop);
                let result = raster_mode(&pages[key.page], key.scale, &stop, key.mode);
                if stop.load(Ordering::Relaxed) {
                    // Abandoned: the replacement is already queued, or the
                    // page was scrolled out of view.
                    watch.note(Step::Abandoned, key);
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
    // Show or hide the warning from what the view was last handed.
    let announce: Rc<dyn Fn()> = {
        let (s, weak, spans, viewport) = (
            session.clone(),
            win.as_weak(),
            spans.clone(),
            viewport.clone(),
        );
        Rc::new(move || {
            if let Some(w) = weak.upgrade() {
                let due = noticed(&s.borrow(), &spans, viewport.get());
                w.set_partial_notice(due)
            }
        })
    };
    let pending = requests.clone();
    let s = session.clone();
    let weak = win.as_weak();
    let (changed, tell, watch) = (versions.clone(), announce.clone(), probe.clone());
    win.on_refresh(move || {
        if let Ok((key, result)) = completed.try_recv() {
            let error = result.as_ref().err().copied();
            if !pending.lock().unwrap().complete(key, error) {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_error_text(error.unwrap_or_default().into())
            }
            if let Ok((pixels, partial)) = result {
                let mut state = s.borrow_mut();
                state.note(key, partial);
                state.cache[key.thumbnail as usize].insert(key, pixels, partial);
                // This is the raster the view is waiting for: it shows it as
                // soon as the page is marked changed.
                state.shown.insert((key.page, key.thumbnail), partial);
                drop(state);
                watch.note(Step::Completed, key);
                invalidate(&changed, key.page * 2 + key.thumbnail as usize);
                tell()
            }
        }
    });
    let s = session.clone();
    // The view reads the raster first, so this is the answer for the raster
    // it was just handed and shows, not for what the cache holds.
    win.on_partial(move |i, _, thumb, _| s.borrow().displayed_partial(i.max(0) as usize, thumb));
    let scrolling = requests.clone();
    let tell = announce.clone();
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
        tell()
    });
    let s = session.clone();
    let view = win.as_weak();
    win.on_raster(move |i, k, thumb, _| {
        let mut state = s.borrow_mut();
        let i = i as usize;
        let Some(p) = state.pages.get(i) else {
            return Image::default();
        };
        let mut key = job(i, p, k, thumb);
        key.mode = view
            .upgrade()
            .map_or(0, |ui| ui.global::<PageView>().get_active());
        let handed = state.hand_out(key);
        drop(state);
        if handed.exact {
            requests.lock().unwrap().cancel(key);
        } else {
            if requests.lock().unwrap().request(key) {
                probe.note(Step::Requested, key)
            }
            let _ = send.try_send(());
        }
        if handed.changed && !thumb {
            // The view is being drawn and its properties cannot be set from
            // here. The warning is brought up to date right after.
            let tell = announce.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || tell())
        }
        // Until the page is drawn at this scale, its last raster stands in.
        handed
            .pixels
            .map(Image::from_rgba8_premultiplied)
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
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    #[test]
    fn lru_promotes_hits_and_separates_previews() {
        let pixels = Pixels::new(1, 1);
        let mut stores = [Cache::default(), Cache::default()];
        let key = |page| Job {
            mode: 0,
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
        mode: 0,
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
        mode: 0,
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
        mode: 0,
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
        mode: 0,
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
        q.request(job(page));
    }
    // The newest request is on the worker when the reader jumps far ahead.
    let (running, stop) = q.start().unwrap();
    assert_eq!(running, job(5));
    let mut dropped = q.view(20..22);
    dropped.sort_unstable();
    assert_eq!(dropped, [0, 1, 2, 3, 4, 5], "the pages to mark changed");
    assert!(
        stop.load(Ordering::Relaxed),
        "the stale page kept the worker"
    );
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
    assert!(
        q.complete(again, None),
        "the page that came back was refused"
    );
    assert_eq!(q.pop(), Some(job(5)));
    assert!(q.complete(job(5), None));

    // The pages next to the visible ones are kept for a short scroll.
    let mut q = Requests::default();
    for page in [3, 18, 19, 20, 21, 22, 23, 30] {
        q.request(job(page));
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
    // Three pages of 100 points at scale 2: each takes 200 px in a row of
    // 218 px, with 9 px of the gap above it and 9 px under it. The pages are
    // at 9..209, 227..427 and 445..645.
    let pages = [(0., 100.), (100., 100.), (200., 100.)];
    assert_eq!(visible_pages(&pages, 0., 150., 2., 18.), 0..1);
    assert_eq!(visible_pages(&pages, 0., 227., 2., 18.), 0..1);
    assert_eq!(visible_pages(&pages, 0., 228., 2., 18.), 0..2);
    assert_eq!(visible_pages(&pages, 208., 300., 2., 18.), 0..2);
    // The gap beside a page is not the page.
    assert_eq!(visible_pages(&pages, 209., 300., 2., 18.), 1..2);
    assert_eq!(visible_pages(&pages, 217., 300., 2., 18.), 1..2);
    assert_eq!(visible_pages(&pages, 210., 227., 2., 18.), 1..1);
    assert_eq!(visible_pages(&pages, 0., 9., 2., 18.), 0..0);
    assert_eq!(visible_pages(&pages, 300., 900., 2., 18.), 1..3);
    assert_eq!(visible_pages(&pages, 5000., 6000., 2., 18.), 3..3);
    assert_eq!(visible_pages(&[], 0., 100., 1., 18.), 0..0);
    // The gap is the one the list reports.
    assert_eq!(visible_pages(&pages, 201., 300., 2., 4.), 0..2);
    assert_eq!(visible_pages(&pages, 202., 300., 2., 4.), 1..2);
    assert_eq!(visible_pages(&pages, 203., 205., 2., 4.), 1..1);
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
        truncation: nosos_core::TruncationKind::None,
        undrawn: false,
        undrawn_kinds: Vec::new(),
        undrawn_counts: Vec::new(),
        pages: Arc::new((0..pages).map(|_| page()).collect()),
        cache: Default::default(),
        selection: Selection::default(),
        external: vec![],
        partial: Default::default(),
        shown: Default::default(),
    }
}

#[cfg(test)]
fn extents(s: &Session) -> Vec<(f32, f32)> {
    let mut below = 0.;
    s.pages
        .iter()
        .map(|p| {
            below += p.height;
            (below - p.height, p.height)
        })
        .collect()
}

/// While a page is drawn at a new scale the view shows its old raster. The
/// warning is the one of the raster handed out, thumbnails included.
#[test]
fn warning_follows_the_raster_on_screen() {
    let mut s = blank_session(3);
    let key = |page, scale, thumbnail| job(page, &s.pages[page], scale, thumbnail);
    let (old, new, small) = (key(0, 1., false), key(0, 2., false), key(0, 0.157, true));
    let sound = key(1, 1., false);
    // Nothing is drawn yet: the page is blank, and blank is not partial.
    let handed = s.hand_out(old);
    assert!(handed.pixels.is_none() && !handed.exact && !handed.changed);
    assert!(!s.displayed_partial(0, false));
    s.cache[0].insert(old, Pixels::new(1, 1), true);
    s.cache[0].insert(sound, Pixels::new(1, 1), false);
    // In the cache is not on screen: only what was handed out counts.
    assert!(!s.displayed_partial(0, false));
    let handed = s.hand_out(old);
    assert!(handed.pixels.is_some() && handed.exact && handed.changed);
    assert!(s.displayed_partial(0, false));
    // The old raster stands in at the new zoom, and it is partial.
    let handed = s.hand_out(new);
    assert!(handed.pixels.is_some() && !handed.exact && !handed.changed);
    assert!(s.displayed_partial(0, false));
    assert!(!s.hand_out(sound).changed);
    assert!(!s.displayed_partial(1, false));
    assert!(!s.displayed_partial(2, false));
    assert!(!s.displayed_partial(9, false));
    // The raster at the new scale is whole: once it is handed out the
    // warning goes, and it comes back with the old raster.
    s.cache[0].insert(new, Pixels::new(1, 1), false);
    assert!(s.displayed_partial(0, false), "not handed out yet");
    let handed = s.hand_out(new);
    assert!(handed.exact && handed.changed);
    assert!(!s.displayed_partial(0, false));
    assert!(s.hand_out(old).changed);
    assert!(s.displayed_partial(0, false));
    // A thumbnail has its own answer.
    assert!(!s.displayed_partial(0, true));
    s.cache[1].insert(small, Pixels::new(1, 1), true);
    assert!(s.hand_out(small).changed);
    assert!(s.displayed_partial(0, true));
    assert!(!s.displayed_partial(1, true));
}

/// The warning is due while a partial page is in view, and only then.
#[test]
fn warning_is_due_while_a_partial_page_is_in_view() {
    let mut s = blank_session(3);
    let spans = extents(&s);
    let height = s.pages[0].height;
    assert!(!noticed(&s, &spans, None));
    let key = job(0, &s.pages[0], 1., false);
    s.cache[0].insert(key, Pixels::new(1, 1), true);
    assert!(!noticed(&s, &spans, None), "drawn but not shown");
    s.hand_out(key);
    // Before the list reports itself, any partial raster handed out counts.
    assert!(noticed(&s, &spans, None));
    assert!(noticed(&s, &spans, Some([0., 0., 1., 18.])));
    // The first page is in view, then scrolled out, then back.
    assert!(noticed(&s, &spans, Some([0., 500., 1., 18.])));
    assert!(noticed(&s, &spans, Some([height - 10., 500., 1., 18.])));
    // Only the gap under the page is in view: the page is not.
    assert!(noticed(&s, &spans, Some([height + 8., 500., 1., 18.])));
    assert!(!noticed(&s, &spans, Some([height + 9., 500., 1., 18.])));
    assert!(!noticed(&s, &spans, Some([height + 18., 500., 1., 18.])));
    assert!(!noticed(&s, &spans, Some([2. * height, 500., 1., 18.])));
    assert!(noticed(&s, &spans, Some([10., 500., 1., 18.])));
    // At another zoom the old raster is still the one shown.
    s.hand_out(job(0, &s.pages[0], 0.5, false));
    assert!(noticed(&s, &spans, Some([0., 500., 0.5, 18.])));
    // A partial thumbnail is marked in the rail and does not raise the bar.
    let mut s = blank_session(1);
    let small = job(0, &s.pages[0], 0.157, true);
    s.cache[1].insert(small, Pixels::new(1, 1), true);
    s.hand_out(small);
    assert!(s.displayed_partial(0, true));
    assert!(!noticed(&s, &extents(&s), None));
}

/// The view keeps a raster after the cache has let it go. The warning for a
/// partial page on screen must outlive its cache entry.
#[test]
fn warning_outlives_the_cache_entry() {
    let mut s = blank_session(20);
    let spans = extents(&s);
    let key = |page: usize| job(page, &s.pages[page], 1., false);
    let (partial, others) = (key(0), (1..20).map(key).collect::<Vec<_>>());
    s.cache[0].insert(partial, Pixels::new(1, 1), true);
    assert!(s.hand_out(partial).changed);
    // More pages than the cache holds are drawn while page 0 stays on screen.
    for other in others {
        s.cache[0].insert(other, Pixels::new(1, 1), false);
        s.hand_out(other);
    }
    assert!(
        s.cache[0].get(partial).is_none(),
        "the entry is still cached"
    );
    assert!(s.displayed_partial(0, false));
    assert!(noticed(&s, &spans, Some([0., 500., 1., 18.])));
    assert!(noticed(&s, &spans, None));
    // When the view asks again it gets a blank page, and the warning goes
    // until the page is drawn again.
    let handed = s.hand_out(partial);
    assert!(handed.pixels.is_none() && handed.changed);
    assert!(!noticed(&s, &spans, Some([0., 500., 1., 18.])));
}

/// Two rasters on screen that the cache cannot hold together: drawing the
/// second evicts the first, which the view still shows.
#[test]
fn warning_holds_when_two_visible_rasters_exceed_the_cache() {
    let mut s = blank_session(2);
    let spans = extents(&s);
    let key = |page: usize| job(page, &s.pages[page], 1., false);
    let (first, second) = (key(0), key(1));
    // 52 MB each, against a cache of 96 MiB (101 MB).
    let large = || Pixels::new(3600, 3600);
    s.cache[0].insert(first, large(), true);
    s.hand_out(first);
    s.cache[0].insert(second, large(), false);
    s.hand_out(second);
    assert_eq!(s.cache[0].entries.len(), 1, "both rasters fit the cache");
    assert!(s.cache[0].get(first).is_none());
    let both = Some([0., 2. * s.pages[0].height, 1., 18.]);
    assert!(noticed(&s, &spans, both), "the warning went with the cache");
    assert!(s.displayed_partial(0, false) && !s.displayed_partial(1, false));
    // The other way round: the partial raster is the one that stays cached.
    let mut s = blank_session(2);
    s.cache[0].insert(second, large(), false);
    s.hand_out(second);
    s.cache[0].insert(first, large(), true);
    s.hand_out(first);
    assert!(noticed(&s, &spans, both));
}

/// The worker probe records nothing unless asked, and holds only the page named.
#[test]
fn probe_is_inert_by_default() {
    let job = |page, thumbnail| Job {
        mode: 0,
        page,
        scale: 1.,
        thumbnail,
    };
    let probe = Probe::default();
    probe.note(Step::Started, job(0, false));
    assert!(probe.log().is_empty());
    let stop = AtomicBool::new(false);
    probe.wait(job(0, false), &stop);
    let probe = Probe::recording();
    probe.hold(Some(3));
    probe.wait(job(2, false), &stop);
    probe.wait(job(3, true), &stop);
    stop.store(true, Ordering::Relaxed);
    probe.wait(job(3, false), &stop);
    probe.hold(None);
    stop.store(false, Ordering::Relaxed);
    probe.wait(job(3, false), &stop);
    probe.note(Step::Abandoned, job(3, false));
    assert_eq!(probe.log(), [(Step::Abandoned, 3, 1., false)]);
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
        truncation: nosos_core::TruncationKind::None,
        undrawn: false,
        undrawn_kinds: Vec::new(),
        undrawn_counts: Vec::new(),
        pages: Arc::new(vec![page]),
        cache: Default::default(),
        selection: Selection::default(),
        external: vec![],
        partial: Default::default(),
        shown: Default::default(),
    };
    assert!(!s.partial(0, 1.));
    assert!(!s.displayed_partial(0, false));
    s.raster(0, 1.).unwrap();
    assert!(s.partial(0, 1.), "the omission never reached the host");
    assert!(s.displayed_partial(0, false));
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

#[test]
fn white_table_rules_follow_dark_paper_even_over_a_coloured_cell() {
    use nosos_core::Item;
    let mut page = nosos_core::layout(&nosos_core::Document::default())
        .unwrap()
        .remove(0);
    page.width = 64.;
    page.height = 40.;
    let white = [255; 3];
    let ivory = [252, 250, 248];
    let blue = [15, 80, 170];
    let rect = |x, y, w, h, c| Item::Rect(Rect { x, y, w, h }, c);
    let rule = |x, c| Item::Line([x, 4.], [x, 36.], c);
    // A two-cell table with white rules and a smaller table in its blue cell.
    page.items = vec![
        rect(4., 4., 20., 32., white),
        rect(24., 4., 36., 32., blue),
        rule(4., white),
        rule(24., white),
        rule(60., white),
        Item::Line([4., 4.], [60., 4.], white),
        Item::Line([4., 36.], [60., 36.], white),
        rect(28., 8., 28., 1., ivory),
        rect(28., 26., 28., 6., ivory),
        rule(36., white),
        rule(44., ivory),
        rule(12., [0; 3]),
        rule(18., blue),
    ];
    let stop = AtomicBool::new(false);
    for mode in 0..=3 {
        let rendered = display(&page, 4., &stop, mode).unwrap();
        let pixel = |x: u32, y: u32| {
            let p = rendered.pixmap.pixel(x * 4u32, y * 4u32).unwrap();
            [p.red(), p.green(), p.blue()]
        };
        let theme = maktab_kit::paper::theme(mode);
        let paper = theme.map_or(white, |p| p.page);
        for x in [4, 8, 24, 36, 60] {
            assert_eq!(pixel(x, 16), paper);
        }
        let pale = if mode == 0 { ivory } else { paper };
        assert_eq!(pixel(44, 16), pale);
        assert_eq!(pixel(32, 8), pale);
        assert_eq!(pixel(32, 28), pale);
        assert_eq!(pixel(32, 16), theme.map_or(blue, |p| p.shading(blue)));
        for (x, colour) in [(12, [0; 3]), (18, blue)] {
            assert_eq!(pixel(x, 16), theme.map_or(colour, |p| p.ink(colour)));
            assert_ne!(pixel(x, 16), paper);
        }
    }
}

#[test]
fn alexandria_has_one_backing_array() {
    document_fonts().unwrap();
    let binary = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    // Search for the complete face. Skip near-matches in unrelated resources.
    let mut copies = 0;
    for (i, &byte) in binary.iter().enumerate() {
        if byte == ALEXANDRIA[0] && binary[i..].starts_with(&ALEXANDRIA) {
            copies += 1;
        }
    }
    assert_eq!(copies, 1);
}
