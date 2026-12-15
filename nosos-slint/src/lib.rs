//! Slint bridge. The embeddable component lives in ui/viewer.slint.
use nosos_core::{Page, Rect, Result};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::{cell::RefCell, collections::VecDeque, ops::Range, rc::Rc};

slint::slint! {
    #[edition = "1.19"]
    import { DocumentViewer, Highlight } from "ui/viewer.slint";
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
        callback activate <=> view.activate;
        callback link(string);
        view := DocumentViewer {}
    }
}
struct CacheEntry {
    page: usize,
    scale: f32,
    image: Image,
    bytes: usize,
}
#[derive(Default)]
struct Selection {
    page: usize,
    anchor: usize,
    range: Range<usize>,
    query: String,
}
pub struct Session {
    pages: Vec<Page>,
    cache: VecDeque<CacheEntry>,
    selection: Selection,
    clipboard: Option<arboard::Clipboard>,
    pub external: Vec<std::sync::Arc<str>>,
}
impl Session {
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let doc = nosos_core::parse(bytes)?;
        let pages = nosos_core::layout(&doc)?;
        Ok(Self {
            pages,
            cache: VecDeque::new(),
            selection: Selection::default(),
            clipboard: None,
            external: doc.external,
        })
    }
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }
    pub fn raster(&mut self, i: usize, scale: f32) -> Result<Image> {
        let page = self.pages.get(i).ok_or("page index")?;
        let scale = scale
            .min((15_000_000. / (page.width * page.height)).sqrt())
            .min(8000. / page.width.max(page.height))
            .min(8.);
        if let Some(c) = self.cache.iter().find(|c| c.page == i && c.scale == scale) {
            return Ok(c.image.clone());
        }
        let map = nosos_render::render(page, scale)?;
        let bytes = map.data().len();
        while self.cache.iter().map(|c| c.bytes).sum::<usize>() + bytes > 96 << 20
            || self.cache.len() >= 32
        {
            self.cache.pop_front();
        }
        let image =
            Image::from_rgba8_premultiplied(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                map.data(),
                map.width(),
                map.height(),
            ));
        self.cache.push_back(CacheEntry {
            page: i,
            scale,
            image: image.clone(),
            bytes,
        });
        Ok(image)
    }
    pub fn select(&mut self, i: usize, x: f32, y: f32, begin: bool) {
        let Some(page) = self.pages.get(i) else {
            return;
        };
        let end = page.hit(x, y);
        let s = &mut self.selection;
        s.query.clear();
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
        if self.clipboard.is_none() {
            self.clipboard = Some(arboard::Clipboard::new().map_err(|_| "clipboard unavailable")?)
        }
        if let Some(c) = &mut self.clipboard {
            c.set_text(text).map_err(|_| "clipboard write failed")?
        }
        Ok(())
    }
    pub fn find(&mut self, query: &str) -> Option<usize> {
        let s = &mut self.selection;
        if query.is_empty() {
            *s = Selection::default();
            return None;
        }
        let same = s.query == query;
        let first = if same { s.page } else { 0 };
        for j in 0..=self.pages.len() {
            let i = (first + j) % self.pages.len();
            let start = if j == 0 && same { s.range.end } else { 0 };
            if let Some(pos) = self.pages[i].text[start..].find(query) {
                let start = start + pos;
                *s = Selection {
                    page: i,
                    anchor: start,
                    range: start..start + query.len(),
                    query: query.to_owned(),
                };
                return Some(i);
            }
        }
        *s = Selection::default();
        None
    }
}
pub fn window(session: Session) -> std::result::Result<ViewerWindow, slint::PlatformError> {
    let win = ViewerWindow::new()?;
    win.set_pages(session.pages.len() as i32);
    win.set_paper_width(session.pages[0].width);
    win.set_paper_height(session.pages[0].height);
    let session = Rc::new(RefCell::new(session));
    let s = session.clone();
    win.on_raster(move |i, k| {
        s.borrow_mut().raster(i as usize, k).unwrap_or_else(|e| {
            eprintln!("{e}");
            Image::default()
        })
    });
    let s = session.clone();
    win.on_select(move |i, x, y, b| s.borrow_mut().select(i as usize, x, y, b));
    let s = session.clone();
    win.on_copy(move || {
        if let Err(e) = s.borrow_mut().copy() {
            eprintln!("{e}")
        }
    });
    let s = session.clone();
    win.on_find(move |q| s.borrow_mut().find(&q).map_or(-1, |i| i as i32));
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
