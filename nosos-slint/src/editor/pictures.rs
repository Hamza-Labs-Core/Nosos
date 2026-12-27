// SPDX-License-Identifier: MPL-2.0
//! Pictures: put in from a file, a drop or the clipboard, then sized, placed,
//! described and replaced. A picture is chosen when it is all that is
//! selected.
mod art;
use super::*;
use crate::{
    photo::{self, Photo, Source},
    PictureState,
};
use nosos_core::{
    edit::{ParagraphAt, NO_PICTURE_HERE, PICTURE_LOCKED},
    AnchorRef, Float, Item, Picture, Rect, Side, WrapMode,
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Mutex,
};

/// The picture is large and is made ready while the window goes on.
pub(super) const PREPARING: &str = "the picture is being prepared";
/// The picture that was replaced was cropped, and the new one is not.
pub(super) const CROP_GONE: &str = "the crop was removed";
/// The command is about a picture, and none is chosen.
pub(super) const NONE_CHOSEN: &str = "no picture is chosen";
/// What was typed is no width a picture can have.
pub(super) const BAD_WIDTH: &str = "not a width for a picture";

/// The character that stands for a picture in the text.
const MARK: usize = '\u{fffc}'.len_utf8();
/// Points in a centimeter.
const CM: f32 = 72. / 2.54;
/// A pixel of a picture is this many points, as on a screen at full size.
const PIXEL: f32 = 0.75;
/// The least width of a picture: its handles still fit.
const LEAST: f32 = 8.;

/// What a picture is made ready for.
#[derive(Clone)]
enum Purpose {
    Insert,
    /// To take the place of this one, unless it is gone by then.
    Replace(ParagraphAt, usize, Arc<[u8]>),
}

type Ready = Arc<Mutex<Vec<(Purpose, Result<Photo>)>>>;

/// Pictures on their way into the document.
#[derive(Default)]
pub(super) struct Photos {
    /// Those made ready on other threads.
    ready: Ready,
    /// The picture copied here last, and what the clipboard holds of it.
    copied: Option<(Picture, u64)>,
}

fn print(width: usize, height: usize, pixels: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    (width, height, pixels).hash(&mut hash);
    hash.finish()
}

/// A length in centimeters, however its digits and its point are written.
pub(super) fn centimeters(typed: &str) -> Option<f32> {
    let plain: String = typed
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            ',' | '٫' | '،' => '.',
            c => c,
        })
        .collect();
    let plain = plain.trim_end_matches("cm").trim_end_matches("سم");
    let value: f32 = plain.parse().ok()?;
    (value.is_finite() && value >= 0.).then_some(value)
}

impl EditorController {
    /// The picture that is chosen: its paragraph and its place in the text.
    fn chosen_at(&self) -> Option<(ParagraphAt, usize)> {
        let (start, end) = self.cursor.range.ordered();
        if self.cursor.multi
            || self.viewed.is_some()
            || start.block != end.block
            || end.offset != start.offset + MARK
        {
            return None;
        }
        let at = (start.block, self.cursor.cell);
        self.edit.picture_at(at, start.offset)?;
        Some((at, start.offset))
    }

    pub(super) fn has_picture(&self) -> bool {
        self.chosen_at().is_some()
    }

    fn choose(&mut self, at: ParagraphAt, offset: usize) {
        self.cursor = Cursor {
            range: DocRange::new(DocPos::new(at.0, offset), DocPos::new(at.0, offset + MARK)),
            cell: at.1,
            ..Cursor::default()
        };
        self.viewed = None;
        self.typing = None;
        self.edit.break_typing_coalesce();
    }

    /// Put the caret after the picture that is chosen. What is typed or
    /// pasted goes there: it does not take the place of the picture.
    pub(super) fn leave_picture(&mut self) {
        if self.has_picture() {
            let (_, end) = self.cursor.range.ordered();
            self.caret_at(end)
        }
    }

    /// The pictures on a page and where each is, in the order they are drawn.
    pub(super) fn pictures_on(&self, page: usize) -> Vec<(ParagraphAt, usize, Rect)> {
        let Some(sheet) = self.layout.page(page) else {
            return vec![];
        };
        let mut drawn: Vec<(usize, Rect, *const ())> = sheet
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                Item::Image(rect, Some(data)) | Item::Adjusted(rect, data, _) => {
                    Some((i, *rect, data.as_ptr().cast()))
                }
                Item::Drawing(rect, art) => Some((i, *rect, Arc::as_ptr(art).cast())),
                _ => None,
            })
            .collect();
        let identity = |p: &Picture| {
            p.data
                .as_ref()
                .map(|d| d.as_ptr().cast::<()>())
                .or_else(|| p.art.as_ref().map(|a| Arc::as_ptr(a).cast()))
        };
        let mut out = vec![];
        for &(block, offset, rect, _) in &sheet.floating {
            let at = (block, None);
            let Some(picture) = self.edit.picture_at(at, offset) else {
                continue;
            };
            let order = if picture.floating.as_ref().is_some_and(|fl| fl.behind) {
                0
            } else {
                sheet.items.len() + 1
            };
            if let Some(index) = drawn
                .iter()
                .position(|(_, r, d)| *r == rect && identity(picture) == Some(*d))
            {
                drawn.remove(index);
            }
            out.push((order, at, offset, rect));
        }
        let mut last = None;
        for line in self.layout.page_lines(page) {
            if drawn.is_empty() {
                break;
            }
            let at = (line.block, line.cell.map(|(r, c, p, _)| (r, c, p)));
            if last.replace(at) == Some(at) {
                continue;
            }
            let Some(para) = self.paragraph_at(at) else {
                continue;
            };
            let mut next = 0;
            for run in &para.runs {
                let offset = next;
                next += run.text.len();
                let Some(picture) = &run.picture else {
                    continue;
                };
                if picture.floating.is_some() {
                    continue;
                }
                let Some(data) = identity(picture) else {
                    continue;
                };
                // One in the text is where its mark is. The others are drawn
                // in the order of the text.
                let near = if picture.anchor.is_none() {
                    match self.mark(at, offset) {
                        Some((on, spot)) if on == page => Some(spot),
                        _ => continue,
                    }
                } else {
                    None
                };
                let far = |rect: &Rect| {
                    near.map_or(0., |[x, y]: [f32; 2]| (rect.x - x).hypot(rect.y - y))
                };
                let found = drawn
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, _, d))| *d == data)
                    .min_by(|(_, a), (_, b)| far(&a.1).total_cmp(&far(&b.1)))
                    .map(|(i, _)| i);
                if let Some(i) = found {
                    let (order, rect, _) = drawn.remove(i);
                    out.push((order, at, offset, rect));
                }
            }
        }
        out.sort_by_key(|(order, ..)| *order);
        out.into_iter()
            .map(|(_, at, offset, rect)| (at, offset, rect))
            .collect()
    }

    /// The page the mark of a picture is on, and where on it.
    fn mark(&self, at: ParagraphAt, offset: usize) -> Option<(usize, [f32; 2])> {
        let (page, line) = self.layout.find_line_for_cursor(at.0, at.1, offset)?;
        let row = self.line(&self.body_line((page, line))?);
        let span = row.line.selection(offset..offset + MARK);
        let x = row.bounds.x + span.first()?.start;
        Some((page, [x, row.bounds.y]))
    }

    pub(super) fn paragraph_at(&self, at: ParagraphAt) -> Option<&Paragraph> {
        match (self.edit.document().blocks.get(at.0)?, at.1) {
            (Block::Paragraph(p), None) => Some(p),
            (Block::Table(rows), Some((r, c, p))) => rows.get(r)?.get(c)?.paragraphs.get(p),
            _ => None,
        }
    }

    /// Choose the picture at this point of the page, if there is one.
    pub(super) fn hit_picture(&mut self, page: usize, x: f32, y: f32) -> bool {
        let inside = |r: &Rect| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h;
        let words = self.layout.page(page).is_some_and(|sheet| {
            sheet
                .lines
                .iter()
                .any(|row| y >= row.bounds.y && y <= row.bounds.y + row.bounds.h)
        });
        let found = self
            .pictures_on(page)
            .into_iter()
            .rev()
            .find(|(at, offset, rect)| {
                let Some(picture) = self.edit.picture_at(*at, *offset) else {
                    return false;
                };
                // One that floats may stand behind the text, as a letterhead
                // does: there a click is meant for the words.
                let floats = picture
                    .floating
                    .as_ref()
                    .map_or(picture.anchor.is_some() && picture.side.is_none(), |fl| {
                        fl.behind
                    });
                inside(rect) && !(floats && words)
            });
        if let Some((at, offset, _)) = found {
            self.choose(at, offset);
            return true;
        }
        false
    }

    /// Whether a drag that started on the chosen picture is still on it.
    pub(super) fn on_chosen(&self, x: f32, y: f32) -> bool {
        self.chosen_rect().is_some_and(|r| {
            x >= r.x - 2. && x <= r.x + r.w + 2. && y >= r.y - 2. && y <= r.y + r.h + 2.
        })
    }

    fn chosen_rect(&self) -> Option<Rect> {
        let (at, offset) = self.chosen_at()?;
        self.pictures_on(self.shown())
            .into_iter()
            .find(|(a, o, _)| *a == at && *o == offset)
            .map(|(_, _, rect)| rect)
    }

    /// What the window shows of the chosen picture.
    pub(super) fn picture_state(&self) -> PictureState {
        let shown = || {
            let (at, offset) = self.chosen_at()?;
            let rect = self.chosen_rect()?;
            let picture = self.edit.picture_at(at, offset)?;
            Some(PictureState {
                shown: true,
                artwork: picture.art.is_some(),
                floating: picture.anchor.is_some(),
                anchor_top: self.anchor_top(at, offset).unwrap_or(rect.y),
                margin_left: self.section_here(at.0).margins[3],
                margin_right: self.section_here(at.0).margins[1],
                margin_top: self.section_here(at.0).margins[0],
                margin_bottom: self.section_here(at.0).margins[2],
                columns: self.section_here(at.0).columns.unwrap_or(1).max(1).into(),
                gap: self.section_here(at.0).column_gap.unwrap_or(36.),
                place: format!("{at:?} {offset}").into(),
                locked: picture.locked || self.view_only.is_some() || self.restricted,
                body: at.1.is_none(),
                side: match picture.side {
                    None if picture.anchor.is_some() => "floating",
                    None => "inline",
                    Some(Side::Left) => "left",
                    Some(Side::Right) => "right",
                }
                .into(),
                description: picture
                    .alt
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .into(),
                width: format!("{:.1}", rect.w / CM).into(),
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h,
            })
        };
        shown().unwrap_or_default()
    }

    /// The largest size of these proportions that fits a page here.
    fn fitted(&self, block: usize, width: f32, height: f32) -> (f32, f32) {
        let section = self.section_here(block);
        let [top, right, bottom, left] = section.margins;
        // A line is a little taller than the picture in it.
        let tall = (section.height - top - bottom) * 0.96;
        let available = self
            .cursor
            .cell
            .and_then(|cell| {
                let at = self.layout.find_line_for_cursor(
                    block,
                    Some(cell),
                    self.cursor.range.focus.offset,
                )?;
                let area = self.body_line(at)?.cell?.3;
                let margins = self
                    .edit
                    .table(block)?
                    .get(cell.0)?
                    .get(cell.1)?
                    .cell_margins
                    .unwrap_or([3., 5., 3., 5.]);
                Some((area.w - margins[1] - margins[3]).max(1.))
            })
            .unwrap_or(section.width - left - right);
        let scale = (available / width).min(tall / height).clamp(0., 1.);
        ((width * scale).max(1.), (height * scale).max(1.))
    }

    /// Take a picture in: at once, or once it is made ready.
    fn take(&mut self, ui: &EditorWindow, source: Source, purpose: Purpose) -> Result<()> {
        if let Some(reason) = self.view_only {
            return Err(reason);
        }
        if self.restricted {
            return Err(RESTRICTED);
        }
        if !source.slow() {
            return self.put(purpose, source.prepare()?);
        }
        let ready = Arc::downgrade(&self.photos.ready);
        let ui = ui.as_weak();
        std::thread::spawn(move || {
            let photo = source.prepare();
            // The document it is for may be closed by now.
            let Some(ready) = ready.upgrade() else { return };
            if let Ok(mut ready) = ready.lock() {
                ready.push((purpose, photo));
            }
            let _ = ui.upgrade_in_event_loop(|ui| {
                ui.invoke_command("picture-ready".into(), "".into());
            });
        });
        self.hint = Some(PREPARING);
        Ok(())
    }

    /// Put in what other threads made ready.
    fn put_ready(&mut self) -> Result<()> {
        let ready = match self.photos.ready.lock() {
            Ok(mut ready) if !ready.is_empty() => ready.remove(0),
            _ => return Ok(()),
        };
        self.put(ready.0, ready.1?)
    }

    fn put(&mut self, purpose: Purpose, photo: Photo) -> Result<()> {
        let (width, height) = (photo.width as f32 * PIXEL, photo.height as f32 * PIXEL);
        match purpose {
            Purpose::Insert => {
                let (width, height) = self.fitted(self.cursor.range.focus.block, width, height);
                self.put_picture(Picture {
                    data: Some(photo.data),
                    width,
                    height,
                    ..Default::default()
                })
            }
            Purpose::Replace(at, offset, old) => {
                let picture = self
                    .edit
                    .picture_at(at, offset)
                    .filter(|p| p.data.as_ref().is_some_and(|d| Arc::ptr_eq(d, &old)))
                    .ok_or(NONE_CHOSEN)?;
                let mut picture = picture.clone();
                // It takes the width, the place and the description over.
                let wide = picture.width;
                (picture.width, picture.height) = self.fitted(at.0, wide, height * wide / width);
                picture.data = Some(photo.data);
                picture.compressed = false;
                let cropped = picture.cropped;
                self.edit.change_picture(at, offset, picture)?;
                if cropped {
                    self.hint = Some(CROP_GONE)
                }
                self.choose(at, offset);
                Ok(())
            }
        }
    }

    /// Put a picture at the caret, or after what is selected, and choose it.
    fn put_picture(&mut self, picture: Picture) -> Result<()> {
        if self.has_cells() {
            return Err(NO_PICTURE_HERE);
        }
        let (_, end) = self.cursor.range.ordered();
        let at = (end.block, self.cursor.cell);
        let pos = self.edit.insert_picture_at(at, end.offset, picture)?;
        tracing::debug!(in_table = at.1.is_some(), "insert picture");
        self.choose(at, pos.offset);
        Ok(())
    }

    /// Whether `command` asks for a picture with the system's own window.
    pub(super) fn asks_picture(&self, command: &str) -> bool {
        let wanted = match command {
            "picture" => !self.has_cells(),
            "picture-replace" => {
                let chosen = self.chosen_at();
                chosen
                    .and_then(|(at, offset)| self.edit.picture_at(at, offset))
                    .is_some_and(|p| !p.locked && p.art.is_none())
            }
            _ => false,
        };
        wanted && self.desktop.pick && self.view_only.is_none() && !self.restricted
    }

    /// Asks for a picture with the system's own window, for `command`.
    pub(super) fn pick_picture(shared: &Rc<RefCell<Self>>, ui: &EditorWindow, command: &str) {
        let arabic = ui.get_ui_rtl();
        let say = |ar: &str, en: &str| if arabic { ar } else { en }.to_owned();
        let ask = Ask {
            title: say("اختيار صورة", "Choose a picture"),
            kinds: vec![
                (
                    say("الصور", "Pictures"),
                    ["png", "jpg", "jpeg", "jpe", "jfif", "gif", "bmp"]
                        .map(str::to_owned)
                        .to_vec(),
                ),
                (say("كل الملفات", "All files"), vec!["*".to_owned()]),
            ],
            // Where the documents are says nothing about the pictures.
            folder: None,
            many: false,
        };
        let chosen = shared.borrow().chosen_at();
        let (shared, weak, command) = (shared.clone(), ui.as_weak(), command.to_owned());
        files::open(ui.window(), ask, move |answer| {
            let Some(ui) = weak.upgrade() else { return };
            let mut editor = shared.borrow_mut();
            if editor.is_update_installing(&ui) {
                return;
            }
            let done = match answer {
                Answer::Files(paths) => {
                    let Some(path) = paths.first() else { return };
                    editor.transact(|e| {
                        // Some desktops let the user go on in the document
                        // meanwhile: another picture is not replaced.
                        if command == "picture-replace" && e.chosen_at() != chosen {
                            return Err(NONE_CHOSEN);
                        }
                        e.picked_picture(&ui, &command, path)
                    })
                }
                Answer::Cancelled => {
                    drop(editor);
                    return ui.invoke_focus_editor();
                }
                // The user types the path instead.
                Answer::Unavailable => editor.transact(|e| e.command(&ui, &command, "")),
            };
            editor.sync(&ui, done.err());
            drop(editor);
            ui.invoke_focus_dialog();
        });
    }

    /// Take the picture in this file in.
    pub(super) fn picked_picture(
        &mut self,
        ui: &EditorWindow,
        command: &str,
        path: &Path,
    ) -> Result<()> {
        let purpose = if command == "picture-replace" {
            let (at, offset) = self.chosen_at().ok_or(NONE_CHOSEN)?;
            let picture = self.edit.picture_at(at, offset).ok_or(NONE_CHOSEN)?;
            if picture.locked {
                return Err(PICTURE_LOCKED);
            }
            let data = picture.data.clone().ok_or(NONE_CHOSEN)?;
            Purpose::Replace(at, offset, data)
        } else {
            Purpose::Insert
        };
        if !path.is_file() {
            return Err(FILE_UNREADABLE);
        }
        self.take(ui, Source::File(path.to_owned()), purpose)
    }

    /// A file was dropped on the window: a document is opened, and anything
    /// else has to be a picture.
    fn dropped(&mut self, ui: &EditorWindow, path: &Path) -> Result<()> {
        // Nothing changes behind a question, such as the one about unsaved changes,
        // and the document is as it is printed until that window closes.
        if !ui.get_dialog().is_empty() || ui.global::<crate::PrintState>().get_open() {
            return Ok(());
        }
        if has_extension(path, &["doc", "docx", "docm", "odt", "rtf", "dotx", "dotm"]) {
            return self.open(ui, path);
        }
        self.leave_picture();
        self.picked_picture(ui, "picture", path)
    }

    /// Change the chosen picture, as one step.
    fn change(&mut self, change: impl FnOnce(&Self, &mut Picture)) -> Result<()> {
        let (at, offset) = self.chosen_at().ok_or(NONE_CHOSEN)?;
        let mut picture = self.edit.picture_at(at, offset).ok_or(NONE_CHOSEN)?.clone();
        if picture.locked {
            return Err(PICTURE_LOCKED);
        }
        change(self, &mut picture);
        self.edit.change_picture(at, offset, picture)
    }

    fn set_width(&mut self, width: f32) -> Result<()> {
        let block = self.cursor.range.focus.block;
        self.change(|editor, picture| {
            let width = width.max(LEAST);
            let height = picture.height * width / picture.width.max(0.1);
            let (w, h) = editor.fitted(block, width, height);
            if let Some(nosos_core::artwork::Artwork::Ink(strokes)) =
                picture.art.as_mut().map(std::sync::Arc::make_mut)
            {
                let scale = w / picture.width.max(0.1);
                for stroke in strokes {
                    stroke.width = (stroke.width * scale).clamp(0.3, 96.);
                    for point in &mut stroke.points {
                        *point = point.map(|v| v * scale);
                    }
                }
            }
            (picture.width, picture.height) = (w, h);
        })
    }

    pub(super) fn remove_picture(&mut self) -> Result<()> {
        let (at, offset) = self.chosen_at().ok_or(NONE_CHOSEN)?;
        self.edit.remove_picture(at, offset)?;
        self.caret_at(DocPos::new(at.0, offset));
        Ok(())
    }

    /// Put the chosen picture on the clipboard.
    pub(super) fn copy_picture(&mut self) -> Result<()> {
        const FAILED: &str = "clipboard write failed";
        let (at, offset) = self.chosen_at().ok_or(NONE_CHOSEN)?;
        let picture = self.edit.picture_at(at, offset).ok_or(FAILED)?.clone();
        let data = picture.data.as_ref().ok_or(FAILED)?;
        let pixels = photo::pixels(data).ok_or(FAILED)?;
        let (width, height) = (pixels.width() as usize, pixels.height() as usize);
        let bytes = pixels.into_raw();
        let held = print(width, height, &bytes);
        self.clipboard()?
            .set_image(arboard::ImageData {
                width,
                height,
                bytes: bytes.into(),
            })
            .map_err(|_| FAILED)?;
        self.photos.copied = Some((picture, held));
        Ok(())
    }

    /// Paste what is no text: picture files, or the pixels of a picture.
    pub(super) fn paste_picture(&mut self, ui: &EditorWindow) -> Result<()> {
        const FAILED: &str = "clipboard read failed";
        let files = self.clipboard()?.get().file_list().unwrap_or_default();
        let files: Vec<_> = files
            .into_iter()
            .filter(|path| has_extension(path, &photo::ENDINGS))
            .collect();
        if !files.is_empty() {
            for path in files {
                self.leave_picture();
                self.take(ui, Source::File(path), Purpose::Insert)?
            }
            return Ok(());
        }
        let image = self.clipboard()?.get_image().map_err(|_| FAILED)?;
        self.paste_pixels(ui, image.width, image.height, image.bytes.into_owned())
    }

    fn paste_pixels(
        &mut self,
        ui: &EditorWindow,
        width: usize,
        height: usize,
        pixels: Vec<u8>,
    ) -> Result<()> {
        self.leave_picture();
        // One copied here comes back whole, with its size and description.
        if let Some((picture, held)) = &self.photos.copied {
            if *held == print(width, height, &pixels) {
                let mut picture = picture.clone();
                picture.floating = None;
                picture.side = None;
                picture.anchor = None;
                let block = self.cursor.range.focus.block;
                (picture.width, picture.height) = self.fitted(block, picture.width, picture.height);
                return self.put_picture(picture);
            }
        }
        let side = |v: usize| u32::try_from(v).map_err(|_| photo::TOO_LARGE);
        let source = Source::Pixels(side(width)?, side(height)?, pixels);
        self.take(ui, source, Purpose::Insert)
    }

    fn anchor_top(&self, at: ParagraphAt, offset: usize) -> Option<f32> {
        let page = self.layout.page(self.shown())?;
        page.floating
            .iter()
            .find(|(b, o, ..)| (*b, *o) == (at.0, offset))
            .map(|v| v.3)
            .or_else(|| {
                self.layout
                    .page_lines(self.shown())
                    .iter()
                    .find(|line| line.block == at.0)
                    .map(|line| page.lines[line.line].bounds.y)
            })
    }

    fn layer(&mut self, cmd: &str) -> Result<()> {
        let (at, offset) = self.chosen_at().ok_or(NONE_CHOSEN)?;
        let layer = |b, o| {
            self.edit
                .picture_at((b, None), o)?
                .floating
                .as_ref()
                .map(|f| f.behind)
        };
        let behind = layer(at.0, offset).ok_or(NO_PICTURE_HERE)?;
        let mut order: Vec<_> = self
            .layout
            .page(self.shown())
            .ok_or(NONE_CHOSEN)?
            .floating
            .iter()
            .filter(|(b, o, ..)| layer(*b, *o) == Some(behind))
            .map(|(b, o, ..)| (*b, *o))
            .collect();
        let index = order
            .iter()
            .position(|v| *v == (at.0, offset))
            .ok_or(NONE_CHOSEN)?;
        let selected = order.remove(index);
        let dest = match cmd {
            "front" => order.len(),
            "back" => 0,
            "forward" => (index + 1).min(order.len()),
            _ => index.saturating_sub(1),
        };
        order.insert(dest, selected);
        self.edit.order_pictures(&order)
    }

    fn position(&mut self, cmd: &str, delta: [f32; 2]) -> Result<()> {
        let (at, offset) = self.chosen_at().ok_or(NONE_CHOSEN)?;
        if at.1.is_some() {
            return Err(NO_PICTURE_HERE);
        }
        let rect = self.chosen_rect().ok_or(NONE_CHOSEN)?;
        let top = self.anchor_top(at, offset).unwrap_or(rect.y);
        let column = self
            .layout
            .page_lines(self.shown())
            .iter()
            .find(|line| line.block == at.0)
            .map(|line| self.line(line).column);
        self.change(|editor, picture| {
            let section = editor.section_here(at.0);
            let rtl = editor
                .paragraph_at(at)
                .and_then(|p| p.format.bidi)
                .or(section.rtl)
                == Some(true);
            let mut fl = picture
                .floating
                .as_deref()
                .cloned()
                .unwrap_or_else(|| Float {
                    wrap: WrapMode::Square,
                    distance: [0., 9., 0., 9.],
                    ..Default::default()
                });
            match cmd {
                "square" => fl.wrap = WrapMode::Square,
                "tight" => fl.wrap = WrapMode::Tight,
                "through" => fl.wrap = WrapMode::Through,
                "above" => fl.wrap = WrapMode::TopAndBottom,
                "behind" | "over" => {
                    fl.wrap = WrapMode::None;
                    fl.behind = cmd == "behind"
                }
                _ => (),
            }
            if matches!(cmd, "tight" | "through") && fl.polygon.is_empty() {
                if let Some(img) = picture.data.as_deref().and_then(photo::pixels) {
                    let (w, h) = img.dimensions();
                    let mut left = vec![];
                    let mut right = vec![];
                    for y in (0..h).step_by(h.div_ceil(128).max(1) as usize) {
                        let opaque = |x: &u32| img.get_pixel(*x, y)[3] > 0;
                        if let (Some(l), Some(r)) = ((0..w).find(opaque), (0..w).rfind(opaque)) {
                            left.push([l as f32 / w as f32, y as f32 / h as f32]);
                            right.push([(r + 1) as f32 / w as f32, y as f32 / h as f32])
                        }
                    }
                    left.extend(right.into_iter().rev());
                    if let Some(&first) = left.first() {
                        left.push(first)
                    }
                    fl.polygon = left.into()
                }
            }
            if picture.floating.is_none() || matches!(cmd, "move" | "fixed" | "follow") {
                let fixed = cmd == "fixed" || cmd == "move" && fl.vertical != AnchorRef::Paragraph;
                let x = (rect.x + delta[0]).clamp(0., (section.width - rect.w).max(0.));
                let y = (rect.y + delta[1]).clamp(0., (section.height - rect.h).max(0.));
                fl.horizontal = if fixed {
                    AnchorRef::Page
                } else {
                    AnchorRef::Paragraph
                };
                fl.vertical = fl.horizontal;
                fl.align = Default::default();
                fl.odt_anchor = None;
                let (left, right) = column.map_or(
                    (section.margins[3], section.width - section.margins[1]),
                    |(_, _, left, width)| (left, left + width),
                );
                picture.anchor = Some(if fixed {
                    [x, y]
                } else {
                    [if rtl { right - rect.w - x } else { x - left }, y - top]
                });
            }
            picture.side = None;
            picture.floating = Some(Arc::new(fl))
        })
    }

    /// The commands about pictures. Whether this was one.
    pub(super) fn picture_command(
        &mut self,
        ui: &EditorWindow,
        cmd: &str,
        arg: &str,
    ) -> Result<bool> {
        if self.drawing_command(ui, cmd, arg)? {
            return Ok(true);
        }
        let dialog = ui.get_dialog();
        match cmd {
            "picture" | "picture-replace" => {
                if cmd == "picture-replace" {
                    // Refused now and not once a path is typed.
                    self.change(|_, _| ())?;
                } else if self.has_cells() {
                    return Err(NO_PICTURE_HERE);
                }
                ui.set_destination("".into());
                ui.set_dialog(cmd.into());
            }
            "picture-describe" => {
                let (at, offset) = self.chosen_at().ok_or(NONE_CHOSEN)?;
                let picture = self.edit.picture_at(at, offset).ok_or(NONE_CHOSEN)?;
                if picture.locked {
                    return Err(PICTURE_LOCKED);
                }
                ui.set_destination(picture.alt.as_ref().into());
                ui.set_dialog(cmd.into());
                self.note_form(ui);
            }
            "write" if dialog == "picture-describe" => {
                let words: String = arg.trim().chars().take(1000).collect();
                self.change(|_, picture| picture.alt = words.into())?;
                ui.set_dialog("".into());
            }
            "write" if dialog == "picture" || dialog == "picture-replace" => {
                // "Copy as path" puts quotes around it.
                let path = arg.trim().trim_matches('"').trim();
                self.picked_picture(ui, &dialog, Path::new(path))?;
                ui.set_dialog("".into());
            }
            "picture-ready" => self.put_ready()?,
            "picture-float" => {
                match arg {
                    "front" | "back" | "forward" | "backward" => self.layer(arg)?,
                    _ => self.position(arg, [0.; 2])?,
                }
                let (en, ar) = match arg {
                    "square" => ("Square wrap", "التفاف مربع"),
                    "tight" => ("Tight wrap", "التفاف محكم"),
                    "through" => ("Through wrap", "التفاف عبر العنصر"),
                    "above" => ("Top and bottom", "أعلى وأسفل"),
                    "behind" => ("Behind text", "خلف النص"),
                    "over" => ("In front of text", "أمام النص"),
                    "follow" => ("Move with text", "تحريك مع النص"),
                    "fixed" => ("Fix position on page", "تثبيت الموضع في الصفحة"),
                    "front" => ("Bring to front", "إحضار إلى المقدمة"),
                    "forward" => ("Bring forward", "تقديم خطوة"),
                    "backward" => ("Send backward", "إرسال خطوة للخلف"),
                    "back" => ("Send to back", "إرسال إلى الخلف"),
                    _ => return Err(NO_PICTURE_HERE),
                };
                self.hint = Some(if ui.get_ui_rtl() { ar } else { en });
            }
            "picture-move" => {
                let (x, y) = arg.split_once(',').ok_or(NO_PICTURE_HERE)?;
                let delta = [x, y].map(|s| {
                    s.parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .unwrap_or_default()
                });
                self.position("move", delta)?;
                self.hint = Some(if ui.get_ui_rtl() {
                    "تم نقل العنصر"
                } else {
                    "Object moved"
                });
            }
            "drop" => self.dropped(ui, Path::new(arg))?,
            "picture-inline" => self.change(|_, picture| {
                picture.floating = None;
                picture.side = None;
                picture.anchor = None;
            })?,
            "picture-left" | "picture-right" => self.change(|_, picture| {
                let fl = Arc::make_mut(picture.floating.get_or_insert_with(|| {
                    Arc::new(Float {
                        distance: [0., 9., 0., 9.],
                        ..Default::default()
                    })
                }));
                fl.horizontal = AnchorRef::Paragraph;
                fl.vertical = AnchorRef::Paragraph;
                fl.odt_anchor = None;
                fl.wrap = WrapMode::Square;
                fl.behind = false;
                fl.text = Default::default();
                fl.align = [
                    Some(
                        if cmd == "picture-left" {
                            "left"
                        } else {
                            "right"
                        }
                        .into(),
                    ),
                    None,
                ];
                if picture.side.is_none() {
                    picture.anchor = Some([0.; 2])
                }
                picture.side = Some(if cmd == "picture-left" {
                    Side::Left
                } else {
                    Side::Right
                });
            })?,
            "picture-width" => {
                let width = arg.parse().map_err(|_| BAD_WIDTH)?;
                self.set_width(width)?
            }
            "picture-centimeters" => {
                let width = centimeters(arg).filter(|w| *w > 0.).ok_or(BAD_WIDTH)?;
                self.set_width(width * CM)?
            }
            "picture-delete" => self.remove_picture()?,
            "picture-leave" => self.leave_picture(),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_width_is_read_in_both_kinds_of_digits() {
        for (typed, value) in [
            ("5", Some(5.)),
            (" 5.5 cm", Some(5.5)),
            ("5,5", Some(5.5)),
            ("٥٫٥ سم", Some(5.5)),
            ("", None),
            ("wide", None),
            ("-2", None),
            ("0", Some(0.)),
            ("inf", None),
        ] {
            assert_eq!(centimeters(typed), value, "{typed}");
        }
    }

    #[test]
    fn a_picture_from_the_clipboard_comes_back_as_it_was() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = EditorWindow::new().unwrap();
        let mut editor = EditorController::new(EditSession::new_blank(false), None).unwrap();
        editor
            .transact(|e| e.paste_pixels(&ui, 40, 20, vec![200; 40 * 20 * 4]))
            .unwrap();
        let first = editor.picture_state();
        assert!(first.shown);
        assert_eq!((first.w.round(), first.h.round()), (30., 15.));
        editor.transact(|e| e.set_width(60.)).unwrap();
        let (at, offset) = editor.chosen_at().unwrap();
        let picture = editor.edit.picture_at(at, offset).unwrap().clone();
        let pixels = photo::pixels(picture.data.as_ref().unwrap()).unwrap();
        editor.photos.copied = Some((picture.clone(), print(40, 20, pixels.as_raw())));
        editor
            .transact(|e| e.paste_pixels(&ui, 40, 20, pixels.into_raw()))
            .unwrap();
        // It went after the first one, at the size the first one has now.
        let (_, second) = editor.chosen_at().unwrap();
        assert_eq!(second, offset + MARK);
        assert_eq!(editor.edit.picture_at(at, second), Some(&picture));
        assert_eq!(editor.pictures_on(0).len(), 2);
    }
}
