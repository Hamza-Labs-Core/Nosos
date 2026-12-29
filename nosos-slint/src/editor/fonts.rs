// SPDX-License-Identifier: MPL-2.0
//! The panel of fonts and the size of the text: every font of the computer, for
//! all text or for the Latin or the Arabic part of it.
use super::*;
use crate::FontRow;
use nosos_core::is_arabic;
use nosos_text::{font_names, Font, FontName};
use std::cell::{Cell, RefCell};

/// The size that was typed is no size.
pub(super) const BAD_SIZE: &str = "font size must be 1–1638 pt";
/// The text of a document takes no such font.
pub(super) const BAD_FONT: &str = "invalid font name";
/// The fonts chosen last that are kept.
const RECENT: usize = 6;
/// The room of a name in the list and of the letters beside it, and the
/// height of both, in logical pixels.
const NAME: f32 = 200.;
const SAMPLE: f32 = 40.;
const HEIGHT: f32 = 32.;

/// The fonts of the window. The name of each is drawn when it comes in view.
struct Rows {
    fonts: Vec<(FontName, bool, bool)>,
    scale: f32,
    drawn: RefCell<HashMap<usize, FontRow>>,
}
impl slint::Model for Rows {
    type Data = FontRow;
    fn row_count(&self) -> usize {
        self.fonts.len()
    }
    fn row_data(&self, row: usize) -> Option<FontRow> {
        let (font, recent, missing) = self.fonts.get(row)?;
        if let Some(row) = self.drawn.borrow().get(&row) {
            return Some(row.clone());
        }
        let picture = |words: &str, width: f32| {
            let [width, height] = [width, HEIGHT].map(|side| (side * self.scale).round() as u32);
            nosos_render::words(&font.name, words, width, height).map_or_else(
                Image::default,
                |map| {
                    let (w, h) = (map.width(), map.height());
                    let pixels = crate::Pixels::clone_from_slice(map.data(), w, h);
                    Image::from_rgba8_premultiplied(pixels)
                },
            )
        };
        let shown = FontRow {
            name: font.name.as_str().into(),
            picture: picture(&font.name, NAME),
            sample: if font.arabic {
                picture("أبجد", SAMPLE)
            } else {
                Image::default()
            },
            recent: *recent,
            missing: *missing,
            large: Font::too_large(&font.name),
        };
        self.drawn.borrow_mut().insert(row, shown.clone());
        Some(shown)
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

/// The number that was typed: with a point or a comma, in Arabic digits too,
/// and with or without the unit after it.
pub(super) fn typed_size(text: &str) -> Result<f32> {
    let digits: String = text
        .trim()
        .chars()
        .map(|c| match c {
            '٠'..='٩' | '۰'..='۹' => char::from(b'0' + (c as u32 % 16) as u8),
            ',' | '٫' | '،' => '.',
            c => c,
        })
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let size = digits.parse::<f32>().map_err(|_| BAD_SIZE)?;
    let [least, most] = nosos_core::SIZES;
    if (least..=most).contains(&size) {
        Ok(size)
    } else {
        Err(BAD_SIZE)
    }
}

/// Whether a font can have this name.
pub(super) fn is_font_name(font: &str) -> bool {
    !font.trim().is_empty() && font.len() <= 128 && !font.contains(char::is_control)
}

/// Tashkeel Kitab draws vowel marks that are not in the text.
fn draws_marks(font: &str) -> bool {
    let letters = font.chars().filter(|c| c.is_alphanumeric());
    let name: String = letters.flat_map(char::to_lowercase).collect();
    name.starts_with("tashkeelkitab")
}
fn marks_note(arabic: bool) -> &'static str {
    if arabic {
        "يرسم خط Tashkeel Kitab تشكيلًا مقترحًا قد يخطئ، وهو ليس جزءًا من النص."
    } else {
        "Tashkeel Kitab draws vowel marks that are only suggestions. They can be wrong, and they are not part of the text."
    }
}

/// Say that text in these fonts is shown in another one, and why.
fn other_font(missing: &[&str], large: &[&str], arabic: bool) -> String {
    let mut said = String::new();
    for (fonts, why) in [
        (missing, ["Not on this computer", "ليس في هذا الجهاز"]),
        (large, ["Too large to use here", "أكبر من أن يُستخدم هنا"]),
    ] {
        if fonts.is_empty() {
            continue;
        }
        let shown = &fonts[..fonts.len().min(3)];
        let names = shown.join(if arabic { "، " } else { ", " });
        let more = if fonts.len() > 3 { "…" } else { "" };
        said += &format!("{}: {names}{more}. ", why[usize::from(arabic)]);
    }
    if !said.is_empty() {
        said += if arabic {
            "يظهر النص بخط آخر، ويبقى اسم الخط في الملف."
        } else {
            "The text is shown in another font, and the file keeps the name."
        };
    }
    said
}

/// The name of a font as the computer writes it, however it was typed.
pub(super) fn known_font(typed: &str) -> String {
    let typed = typed.trim();
    let known = font_names().into_iter().map(|f| f.name);
    let mut known = known.filter(|name| name.eq_ignore_ascii_case(typed));
    known.next().unwrap_or_else(|| typed.to_owned())
}

/// The fonts whose names have the words that were typed, the ones that begin
/// with them first.
fn found(all: Vec<FontName>, query: &str) -> Vec<FontName> {
    let wanted = crate::normalize(query.trim()).0;
    let mut best: Vec<(usize, FontName)> = all
        .into_iter()
        .filter_map(|font| {
            let name = crate::normalize(&font.name).0;
            let at = name.find(&wanted)?;
            let rank = match at {
                0 => 0,
                at if name[..at].ends_with(' ') => 1,
                _ => 2,
            };
            Some((rank, font))
        })
        .collect();
    best.sort_by_key(|(rank, _)| *rank);
    best.into_iter().map(|(_, font)| font).collect()
}

impl EditorController {
    /// What the font, or the size, that was chosen in the panel is for.
    pub(super) fn font_patch(script: i32, font: &str) -> Result<RunFormatPatch> {
        if !is_font_name(font) {
            return Err(BAD_FONT);
        }
        let font: Arc<str> = font.trim().into();
        Ok(RunFormatPatch {
            font: (script != 2).then(|| font.clone()),
            cs_font: (script != 1).then_some(font),
            ..Default::default()
        })
    }

    pub(super) fn font_command(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        let script = ui.get_font_script();
        match cmd {
            "fonts" => {
                self.edit.ensure_editable()?;
                ui.set_font_query("".into());
                ui.set_font_script(0);
                let mut note = self.missing_fonts(ui.get_ui_rtl());
                if note.is_empty() && font_names().iter().any(|f| draws_marks(&f.name)) {
                    note = marks_note(ui.get_ui_rtl()).to_owned();
                }
                ui.set_font_missing(note.into());
                self.show_fonts(ui);
                ui.set_dialog("fonts".into());
            }
            "font-pick" => {
                let name = known_font(arg);
                self.restyle(Self::font_patch(script, &name)?, Default::default())?;
                ui.set_dialog("".into());
                if draws_marks(&name) {
                    self.hint = Some(marks_note(ui.get_ui_rtl()));
                }
                if let Some(folder) = self.settings.as_deref() {
                    let mut recent = crate::settings::fonts(folder);
                    recent.retain(|font| *font != name);
                    recent.insert(0, name);
                    recent.truncate(RECENT);
                    crate::settings::keep_fonts(folder, &recent);
                }
            }
            _ => {
                let size = Some(typed_size(arg)?);
                let patch = match script {
                    1 => RunFormatPatch {
                        latin_size: size,
                        ..Default::default()
                    },
                    2 => RunFormatPatch {
                        cs_size: size,
                        ..Default::default()
                    },
                    _ => RunFormatPatch {
                        size,
                        ..Default::default()
                    },
                };
                self.restyle(patch, Default::default())?;
                self.tell_font(ui);
            }
        }
        Ok(())
    }

    /// Fill the list for the script and the words of the window.
    pub(super) fn show_fonts(&self, ui: &EditorWindow) {
        self.tell_font(ui);
        let query = ui.get_font_query();
        let arabic = ui.get_font_script() == 2;
        let mut all = font_names();
        all.retain(|font| font.arabic || !arabic);
        let plain = |font| (font, false, false);
        let current = ui.get_font_current();
        // What Enter takes: nothing when the text has several fonts, or one that
        // is not in the list.
        let mut chosen = Some(0);
        let fonts = if query.trim().is_empty() {
            let folder = self.settings.as_deref();
            let recent = folder.map(crate::settings::fonts).unwrap_or_default();
            let recent = recent.iter().take(RECENT);
            let recent = recent.filter_map(|name| all.iter().find(|font| font.name == *name));
            let mut fonts: Vec<_> = recent.map(|font| (font.clone(), true, false)).collect();
            let at = all.iter().position(|font| font.name == *current);
            chosen = at.map(|at| at + fonts.len());
            fonts.extend(all.into_iter().map(plain));
            fonts
        } else {
            let mut fonts: Vec<_> = found(all, &query).into_iter().map(plain).collect();
            if fonts.is_empty() && Self::font_patch(0, &query).is_ok() {
                // The text may go to a computer that has it.
                let name = FontName {
                    name: query.trim().into(),
                    arabic: false,
                };
                fonts.push((name, false, true))
            }
            fonts
        };
        let rows = Rows {
            fonts,
            scale: ui.window().scale_factor(),
            drawn: Default::default(),
        };
        ui.set_font_rows(ModelRc::new(rows));
        ui.set_font_chosen(chosen.map_or(-1, |at| at as i32));
    }

    /// Say which font and size the text has now, for the script chosen.
    fn tell_font(&self, ui: &EditorWindow) {
        let Ok(format) = self.run() else { return };
        let script = ui.get_font_script();
        let arabic = match script {
            0 => self.in_arabic(&format),
            script => script == 2,
        };
        let (font, size) = Self::font_of(&format, arabic);
        // Pieces of the text that differ have none in common.
        let [_, fonts, sizes, _] = self.differences(script);
        let font = if fonts { "" } else { font.as_str() };
        ui.set_font_current(font.into());
        let size = if sizes {
            String::new()
        } else {
            size.to_string()
        };
        ui.set_font_size(size.into());
    }

    /// Whether the text at the caret takes the font of Arabic text.
    pub(super) fn in_arabic(&self, format: &Format) -> bool {
        if format.rtl {
            return true;
        }
        let (start, end) = self.cursor.range.ordered();
        let text = self.text().unwrap_or_default();
        let part = |range: Range<usize>| text.get(range).unwrap_or_default();
        let first = |text: &str| text.chars().find(|c| c.is_alphabetic());
        let letter = if self.cursor.range.is_collapsed() {
            let before = part(0..start.offset).chars().rev();
            let before = before.into_iter().find(|c| c.is_alphabetic());
            before.or_else(|| first(part(start.offset..text.len())))
        } else if start.block == end.block {
            first(part(start.offset..end.offset))
        } else {
            let block = self.edit.document().blocks.get(start.block);
            match block {
                Some(Block::Paragraph(p)) => {
                    let mut skip = start.offset;
                    p.runs.iter().find_map(|run| {
                        let from = skip.min(run.text.len());
                        skip -= from;
                        first(run.text.get(from..)?)
                    })
                }
                _ => None,
            }
        };
        letter.map_or_else(
            || {
                let format = self.paragraph().map(|p| &p.format);
                format.is_ok_and(|f| f.bidi.unwrap_or(f.rtl))
            },
            is_arabic,
        )
    }

    /// The font and the size of the Latin or the Arabic text of a format.
    pub(super) fn font_of(format: &Format, arabic: bool) -> (String, f32) {
        let latin = [&format.font, &format.western_font];
        let own = [&format.cs_font, latin[0], latin[1]];
        let names: &[&Arc<str>] = if arabic { &own } else { &latin };
        let name = names.iter().find(|name| !name.is_empty());
        let plain = if arabic {
            "Noto Naskh Arabic"
        } else {
            "Carlito"
        };
        let size = if arabic {
            format.cs_size.or(format.size)
        } else {
            format.size
        };
        (
            name.map_or(plain, |name| name).to_owned(),
            size.unwrap_or(12.),
        )
    }

    /// Which fonts of the document this computer does not have, or cannot use as
    /// they are too large, in words.
    pub(super) fn missing_fonts(&self, arabic: bool) -> String {
        let named = self.body().document().fonts();
        let named = named.iter().map(|name| &**name);
        let (large, missing): (Vec<&str>, Vec<&str>) = named
            .filter(|name| Font::stand_in(name, false).is_some())
            .partition(|name| Font::too_large(name));
        other_font(&missing, &large, arabic)
    }

    /// Whether pieces of the selected text differ in how high they stand, in
    /// their fonts, in their sizes and in their colours. Fonts and sizes are
    /// those of all text, or with 1 of Latin and with 2 of Arabic text alone.
    pub(super) fn differences(&self, script: i32) -> [bool; 4] {
        let differ = [(); 4].map(|()| Cell::new(false));
        let (start, end) = self.cursor.range.ordered();
        if start == end {
            return [false; 4];
        }
        let blocks = self.edit.document().blocks.iter().enumerate();
        let mut first: Option<&Format> = None;
        for (i, block) in blocks.take(end.block + 1).skip(start.block) {
            let p = match (block, self.cursor.cell) {
                (Block::Paragraph(p), None) => p.as_ref(),
                (_, Some(_)) => match self.paragraph() {
                    Ok(p) => p,
                    Err(_) => return [false; 4],
                },
                _ => continue,
            };
            let from = if i == start.block { start.offset } else { 0 };
            let to = if i == end.block {
                end.offset
            } else {
                usize::MAX
            };
            let mut at = 0;
            for run in &p.runs {
                let begin = at;
                at += run.text.len();
                if begin >= to || at <= from || run.format.generated_marker {
                    continue;
                }
                let (now, first) = (&run.format, *first.get_or_insert(&run.format));
                let (latin, arabic) = (script != 2, script != 1);
                let cs_size = |f: &Format| f.cs_size.or(f.size);
                for (cell, other) in differ.iter().zip([
                    now.raised != first.raised,
                    latin && now.font != first.font || arabic && now.cs_font != first.cs_font,
                    latin && now.size != first.size || arabic && cs_size(now) != cs_size(first),
                    now.color != first.color,
                ]) {
                    cell.set(cell.get() || other)
                }
                if differ.iter().all(Cell::get) {
                    return [true; 4];
                }
            }
        }
        differ.map(|cell| cell.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_read_as_people_type_it() {
        for (text, size) in [
            ("12", 12.),
            (" 13.5 pt", 13.5),
            ("13,5", 13.5),
            ("١٣٫٥ نقطة", 13.5),
            ("1", 1.),
            ("1638", 1638.),
        ] {
            assert_eq!(typed_size(text), Ok(size), "{text}");
        }
        for text in ["", "large", "0", "0.5", "1639", "-3", "1.2.3"] {
            assert_eq!(typed_size(text), Err(BAD_SIZE), "{text}");
        }
    }

    #[test]
    fn a_font_that_draws_marks_of_its_own_is_known() {
        for name in [
            "Tashkeel Kitab",
            "TashkeelKitab",
            "TASHKEEL KITAB V2",
            "tashkeel-kitab",
        ] {
            assert!(draws_marks(name), "{name}");
        }
        for name in ["", "Kitab", "Noto Naskh Arabic", "Tashkeel"] {
            assert!(!draws_marks(name), "{name}");
        }
        assert!(marks_note(true).contains("ليس جزءًا من النص"));
        assert!(marks_note(false).contains("not part of the text"));
    }

    #[test]
    fn it_is_said_why_text_is_in_another_font() {
        assert_eq!(other_font(&[], &[], false), "");
        assert_eq!(
            other_font(&["A", "B", "C", "D"], &[], false),
            "Not on this computer: A, B, C…. The text is shown in another font, and the file keeps the name."
        );
        assert_eq!(
            other_font(&["A"], &["B", "C"], false),
            "Not on this computer: A. Too large to use here: B, C. The text is shown in another font, and the file keeps the name."
        );
        assert_eq!(
            other_font(&[], &["A", "B"], true),
            "أكبر من أن يُستخدم هنا: A، B. يظهر النص بخط آخر، ويبقى اسم الخط في الملف."
        );
    }

    #[test]
    fn fonts_that_begin_with_what_was_typed_come_first() {
        let font = |name: &str| FontName {
            name: name.into(),
            arabic: false,
        };
        let all = ["Bangers", "Gill Sans", "Noto Sans", "Sans Forgetica"].map(font);
        let names: Vec<String> = found(all.to_vec(), "sAns ")
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(names, ["Sans Forgetica", "Gill Sans", "Noto Sans"]);
    }
}
