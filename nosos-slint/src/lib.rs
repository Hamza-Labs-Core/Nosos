// SPDX-License-Identifier: MPL-2.0
//! Slint bridge. The editor's window is in ui/app.slint. Hosts that only show
//! documents import the component in ui/viewer.slint and drive it with a
//! [`Session`].
mod chrome;
mod composing;
pub mod desktop;
mod download_mark;
mod editor;
mod logging;
pub use logging::start_logging;
mod matching;
mod palette;
mod photo;
pub mod plural;
pub mod print;
mod recovery;
pub mod reopen;
mod saving;
mod settings;
mod shared;
pub mod update;
pub use editor::{rtf_export_note, Desktop, EditorController};
use nosos_core::{Page, Rect, Result};
pub use recovery::{recovered, recovery_folder, Recovered};
pub use settings::{author, default_format, move_page_view, set_default_format, settings_folder};
pub use shared::start_settings;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::{cell::RefCell, collections::VecDeque, ops::Range};

use std::sync::{atomic::AtomicBool, Arc};
use unicode_casefold::UnicodeCaseFold;

// The window, compiled by the build script with the Maktab kit.
slint::include_modules!();
maktab_kit::print_window!(EditorWindow);
pub use nosos_core;
#[cfg(not(target_arch = "wasm32"))]
pub use nosos_core::hub;
pub use nosos_spell;
pub use nosos_text::use_installed_fonts;

fn document_fonts() -> Result<()> {
    nosos_text::register_alexandria(&ALEXANDRIA).map_err(|_| "invalid Alexandria font")
}
pub use nosos_render::PARTIAL_NOTICE;
type Pixels = SharedPixelBuffer<Rgba8Pixel>;
#[derive(Clone, Copy, PartialEq, Debug)]
struct Job {
    page: usize,
    scale: f32,
}
/// Finished rasters, the oldest first.
#[derive(Default)]
struct Cache {
    entries: VecDeque<(Job, Pixels)>,
    bytes: usize,
}
impl Cache {
    fn get(&mut self, key: Job) -> Option<Pixels> {
        let i = self.entries.iter().position(|e| e.0 == key)?;
        let entry = self.entries.remove(i)?;
        let pixels = entry.1.clone();
        self.entries.push_back(entry);
        Some(pixels)
    }
    fn insert(&mut self, key: Job, pixels: Pixels) {
        self.bytes += pixels.as_bytes().len();
        self.entries.push_back((key, pixels));
        while self.entries.len() > 1 && (self.bytes > 96 << 20 || self.entries.len() > 12) {
            if let Some((_, old)) = self.entries.pop_front() {
                self.bytes -= old.as_bytes().len()
            } else {
                break;
            }
        }
    }
}
/// The pixels of a page, and whether part of it was left out.
fn raster(page: &Page, scale: f32) -> Result<(Pixels, bool)> {
    let rendered = display(page, scale, &AtomicBool::new(false), 0)?;
    let map = &rendered.pixmap;
    Ok((
        Pixels::clone_from_slice(map.data(), map.width(), map.height()),
        rendered.partial,
    ))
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
            |c, marked| {
                if marked {
                    p.marker(c)
                } else {
                    nosos_render::dark_shading(p.page, c)
                }
            },
        ),
    }
}

/// The scale to draw a page at that is shown at `scale` pixels per point: the
/// same, so that no pixel is stretched, or for a page too large for that a
/// part of it in 1/256, the only steps the window stretches exactly.
fn job(i: usize, p: &Page, scale: f32) -> Job {
    let scale = if scale.is_finite() {
        scale.max(0.01)
    } else {
        1.
    };
    let most = (15_000_000. / (p.width * p.height))
        .sqrt()
        .min(8000. / p.width.max(p.height))
        .min(8.);
    Job {
        page: i,
        scale: if scale <= most {
            scale
        } else {
            part(scale, most / scale)
        },
    }
}
/// At most this part of a scale, in 1/256.
fn part(scale: f32, of: f32) -> f32 {
    scale * (of * 256.).floor().max(1.) / 256.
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
            | 'ـ'
            // Where a word may be divided.
            | '\u{ad}' => {
                if let Some(pair) = offsets.last_mut() {
                    pair.1 = end
                }
                continue;
            }
            '\u{2011}' => '-',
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
    automation: bool,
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
    cache: Cache,
    selection: Selection,
    pub external: Vec<Arc<str>>,
    /// Renders that left part of the page out, by page and scale.
    partial: std::collections::HashSet<(usize, u32)>,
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
            automation: doc.has_automation(),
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
        self.automation = doc.has_automation();
        self.truncation = truncation;
        self.undrawn = doc.undrawn || pages.iter().any(|p| p.undrawn);
        self.undrawn_kinds = doc.undrawn_kinds.clone();
        self.undrawn_counts = doc.undrawn_counts.clone();
        self.pages = pages;
        self.cache = Default::default();
        self.selection = Selection::default();
        self.external = doc.external.clone();
        self.partial.clear();
        Ok(())
    }
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }
    /// Synchronous adapter for hosts managing their own rendering workers.
    pub fn raster(&mut self, i: usize, scale: f32) -> Result<Image> {
        let page = self.pages.get(i).ok_or("page index")?;
        let key = job(i, page, scale);
        let pixels = if let Some(pixels) = self.cache.get(key) {
            pixels
        } else {
            let (pixels, partial) = raster(page, key.scale)?;
            self.cache.insert(key, pixels.clone());
            self.note(key, partial);
            pixels
        };
        Ok(Image::from_rgba8_premultiplied(pixels))
    }
    /// Whether the page, as last drawn at this scale, had part of its content
    /// left out to keep the work for one page bounded. The limit grows with
    /// the pixel size, so the answer can differ between zoom levels. A host
    /// that shows the page must tell the reader, with
    /// [`nosos_render::PARTIAL_NOTICE`].
    pub fn partial(&self, i: usize, scale: f32) -> bool {
        self.pages.get(i).is_some_and(|page| {
            let key = job(i, page, scale);
            self.partial.contains(&(key.page, key.scale.to_bits()))
        })
    }
    fn note(&mut self, key: Job, partial: bool) {
        let slot = (key.page, key.scale.to_bits());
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

fn automation_notice(ar: bool) -> &'static str {
    if ar {
        "يحتوي المستند على وحدات ماكرو أو وظائف إضافية. يحتفظ بها نصوص في الملف الأصلي ولا يشغّلها أبدًا."
    } else {
        "This file contains macros or add-ins. Nosos preserves them in the original format and never runs them."
    }
}

/// Document-level notice text for the viewer component's info bar, in one language.
pub fn document_notice(session: &Session, arabic: bool) -> String {
    if session.automation {
        return automation_notice(arabic).into();
    }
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

#[cfg(test)]
mod cache_tests {
    use super::*;
    #[test]
    fn lru_promotes_hits() {
        let pixels = Pixels::new(1, 1);
        let mut store = Cache::default();
        let key = |page| Job { page, scale: 1. };
        for i in 0..12 {
            store.insert(key(i), pixels.clone())
        }
        assert!(store.get(key(0)).is_some());
        store.insert(key(12), pixels);
        assert!(store.get(key(0)).is_some());
        assert!(store.get(key(1)).is_none());
    }
    #[test]
    fn session_can_move_from_open_worker() {
        fn assert_send<T: Send>() {}
        assert_send::<Session>();
    }
}

#[test]
fn a_page_larger_than_the_cache_is_kept_while_it_is_the_newest() {
    let key = |page| Job { page, scale: 1. };
    let mut cache = Cache::default();
    cache.insert(key(0), Pixels::new(6000, 6000));
    assert!(cache.get(key(0)).is_some());
    cache.insert(key(1), Pixels::new(1, 1));
    assert!(cache.get(key(0)).is_none());
}
#[test]
fn fold_variants() {
    assert_eq!(normalize("ىةیک").0, "يهيك")
}

#[test]
fn partial_render_reaches_the_session() {
    let mut page = nosos_core::layout(&nosos_core::Document::default())
        .unwrap()
        .remove(0);
    assert!(!raster(&page, 1.).unwrap().1);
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
    assert!(raster(&page, 1.).unwrap().1);
    let mut s = Session {
        automation: false,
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
    };
    assert!(!s.partial(0, 1.));
    s.raster(0, 1.).unwrap();
    assert!(s.partial(0, 1.), "the omission never reached the host");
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
        assert_eq!(
            pixel(32, 16),
            theme.map_or(blue, |p| nosos_render::dark_shading(p.page, blue))
        );
        for (x, colour) in [(12, [0; 3]), (18, blue)] {
            assert_eq!(pixel(x, 16), theme.map_or(colour, |p| p.ink(colour)));
            assert_ne!(pixel(x, 16), paper);
        }
    }
}

/// White text on a colored cell keeps its underline on a dark page, and so
/// does black text beside it.
#[test]
fn a_line_under_text_is_seen_on_every_paper() {
    use nosos_core::Item;
    let mut page = nosos_core::layout(&nosos_core::Document::default())
        .unwrap()
        .remove(0);
    page.width = 64.;
    page.height = 40.;
    let cell = Rect {
        x: 24.,
        y: 4.,
        w: 36.,
        h: 32.,
    };
    page.items = vec![
        Item::Rect(cell, [15, 80, 170]),
        Item::TextLine([28., 16.], [56., 16.], [255; 3]),
        Item::TextLine([4., 16.], [20., 16.], [0; 3]),
    ];
    let stop = AtomicBool::new(false);
    for mode in 0..=3 {
        let rendered = display(&page, 4., &stop, mode).unwrap();
        let light = |x: u32, y: u32| {
            let p = rendered.pixmap.pixel(x * 4u32, y * 4u32).unwrap();
            i32::from(p.red()) + i32::from(p.green()) + i32::from(p.blue())
        };
        assert!(light(40, 16) > light(40, 24) + 200, "{mode}");
        assert!((light(12, 16) - light(12, 24)).abs() > 200, "{mode}");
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
