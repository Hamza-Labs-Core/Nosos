// SPDX-License-Identifier: MPL-2.0
//! The panel of styles: those of the document and the usual ones of Word, each
//! with its own look, for paragraphs and for selected text.
use super::*;
use crate::StyleRow;
use nosos_core::edit::{Clear, Formatting};
use nosos_core::{Run, Section, StyleKind, Styles};
use std::cell::RefCell;

/// A row of the list, in logical pixels: all of it is paper.
const ROW: [f32; 2] = [312., 40.];
/// What is left free of it before a name, where the mark of the style in use
/// stands, after it, and for the word at the end of a style for text.
const EDGES: [f32; 3] = [14., 12., 60.];
/// Points in a logical pixel.
const POINT: f32 = 0.75;
/// Text of the list is no smaller and no larger than this, in points.
const SIZES: [f32; 2] = [9., 14.];

/// The styles that Word knows by name: what the file says, and what they are
/// called in English and in Arabic. A number may follow a name.
const KNOWN: [(&str, &str, &str); 42] = [
    ("Normal", "Normal", "عادي"),
    ("No Spacing", "No Spacing", "بلا تباعد"),
    ("heading", "Heading", "عنوان"),
    ("Title", "Title", "العنوان الرئيسي"),
    ("Subtitle", "Subtitle", "العنوان الفرعي"),
    ("Quote", "Quote", "اقتباس"),
    ("Intense Quote", "Intense Quote", "اقتباس بارز"),
    ("Emphasis", "Emphasis", "تأكيد"),
    ("Intense Emphasis", "Intense Emphasis", "تأكيد بارز"),
    ("Subtle Emphasis", "Subtle Emphasis", "تأكيد خفيف"),
    ("Strong", "Strong", "غامق"),
    ("Subtle Reference", "Subtle Reference", "مرجع خفيف"),
    ("Intense Reference", "Intense Reference", "مرجع بارز"),
    ("Book Title", "Book Title", "عنوان كتاب"),
    ("List Paragraph", "List Paragraph", "فقرة في قائمة"),
    ("caption", "Caption", "تسمية توضيحية"),
    ("header", "Header", "ترويسة"),
    ("footer", "Footer", "تذييل"),
    ("page number", "Page Number", "رقم الصفحة"),
    ("Hyperlink", "Hyperlink", "رابط"),
    ("FollowedHyperlink", "Followed Hyperlink", "رابط فُتح"),
    ("Body Text", "Body Text", "نص المتن"),
    (
        "Body Text Indent",
        "Body Text Indent",
        "نص المتن بمسافة بادئة",
    ),
    ("List", "List", "قائمة"),
    ("List Bullet", "List Bullet", "قائمة نقطية"),
    ("List Number", "List Number", "قائمة مرقمة"),
    ("List Continue", "List Continue", "متابعة القائمة"),
    ("toc", "TOC", "جدول المحتويات"),
    ("TOC Heading", "TOC Heading", "عنوان جدول المحتويات"),
    (
        "table of figures",
        "Table of Figures",
        "جدول الرسوم التوضيحية",
    ),
    ("index", "Index", "فهرس"),
    ("footnote text", "Footnote Text", "نص الحاشية السفلية"),
    (
        "footnote reference",
        "Footnote Reference",
        "مرجع الحاشية السفلية",
    ),
    ("endnote text", "Endnote Text", "نص الحاشية الختامية"),
    (
        "endnote reference",
        "Endnote Reference",
        "مرجع الحاشية الختامية",
    ),
    ("annotation text", "Comment Text", "نص التعليق"),
    ("annotation reference", "Comment Reference", "مرجع التعليق"),
    ("annotation subject", "Comment Subject", "موضوع التعليق"),
    ("Balloon Text", "Balloon Text", "نص البالون"),
    ("Plain Text", "Plain Text", "نص مجرد"),
    ("Placeholder Text", "Placeholder Text", "نص بديل"),
    ("Normal (Web)", "Normal (Web)", "عادي (ويب)"),
];

/// What the app calls a style of the file. One that Word does not know keeps
/// the name it was given.
pub(super) fn called(name: &str, arabic: bool) -> String {
    let word = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = &name[word.len()..];
    let word = if number.is_empty() {
        word
    } else {
        word.trim_end()
    };
    let known = KNOWN.iter().find(|(own, ..)| {
        // These are only known with a number, and the others may have one.
        let numbered = matches!(*own, "heading" | "toc" | "index");
        own.eq_ignore_ascii_case(word) && !(numbered && number.is_empty())
    });
    let Some((_, en, ar)) = known else {
        return name.to_owned();
    };
    let shown = if arabic { ar } else { en };
    match number {
        "" => (*shown).to_owned(),
        number => format!("{shown} {number}"),
    }
}

struct Entry {
    key: Arc<str>,
    name: String,
    look: Format,
    text: bool,
    now: bool,
}
/// The styles of the window. The name of each is drawn when it comes in view.
struct Rows {
    styles: Vec<Entry>,
    arabic: bool,
    scale: f32,
    mode: i32,
    drawn: RefCell<HashMap<usize, StyleRow>>,
}
impl slint::Model for Rows {
    type Data = StyleRow;
    fn row_count(&self) -> usize {
        self.styles.len()
    }
    fn row_data(&self, row: usize) -> Option<StyleRow> {
        let style = self.styles.get(row)?;
        if let Some(row) = self.drawn.borrow().get(&row) {
            return Some(row.clone());
        }
        let shown = StyleRow {
            key: style.key.as_ref().into(),
            name: style.name.as_str().into(),
            // Without a picture the list writes the name itself.
            picture: self.picture(style).unwrap_or_default(),
            for_text: style.text,
            now: style.now,
        };
        self.drawn.borrow_mut().insert(row, shown.clone());
        Some(shown)
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}
impl Rows {
    fn picture(&self, style: &Entry) -> Option<Image> {
        let page = sample(&style.name, &style.look, style.text, self.arabic)?;
        let scale = self.scale / POINT;
        let drawn = crate::display(&page, scale, &AtomicBool::new(false), self.mode).ok()?;
        let map = drawn.pixmap;
        let pixels = crate::Pixels::clone_from_slice(map.data(), map.width(), map.height());
        Some(Image::from_rgba8_premultiplied(pixels))
    }
}

/// A strip of paper with a name on it, in the look of a style. None when the
/// look has nothing to see, as hidden text.
fn sample(name: &str, look: &Format, for_text: bool, arabic: bool) -> Option<Page> {
    let [width, height] = ROW.map(|side| side * POINT);
    let [start, end, word] = EDGES.map(|side| side * POINT);
    let end = if for_text { word } else { end };
    let [left, right] = if arabic { [end, start] } else { [start, end] };
    let [least, most] = SIZES;
    let fit = |size: f32| size.clamp(least, most);
    let mut text = look.clone();
    text.size = Some(fit(look.size.unwrap_or(12.)));
    text.cs_size = look.cs_size.map(fit);
    let rtl = name.chars().any(nosos_core::is_arabic);
    (text.rtl, text.bidi) = (rtl, Some(rtl));
    // Where it stands on a page does not count here.
    let format = Format {
        align: if arabic {
            "physical-right"
        } else {
            "physical-left"
        }
        .into(),
        indent: [0.; 3],
        spacing: [Some(0.), Some(0.), None],
        auto_spacing: [false; 2],
        frame: None,
        list: "".into(),
        page_break: false,
        break_after: false,
        ..text.clone()
    };
    // A long name ends in dots.
    let letters = name.chars().count();
    for most in [letters, 32, 24, 18, 12] {
        if most > letters {
            continue;
        }
        let mut shown: String = name.chars().take(most).collect();
        if most < letters {
            shown.push('…')
        }
        let laid = |top: f32| {
            let section = Section {
                width,
                // The engine takes no page as low as the strip.
                height: height + top + 72.,
                margins: [top, right, 0., left],
                ..Default::default()
            };
            let run = Run {
                text: shown.clone(),
                format: text.clone(),
                picture: None,
            };
            let paragraph = Paragraph {
                format: format.clone(),
                runs: vec![run],
            };
            nosos_core::layout(&Document {
                section,
                blocks: vec![Block::Paragraph(Box::new(paragraph))],
                directed_runs: true,
                ..Default::default()
            })
        };
        let pages = laid(0.).ok()?;
        let lines = &pages.first()?.lines;
        if pages.len() > 1 || lines.len() > 1 {
            continue;
        }
        // In the middle of the strip.
        let room = height - lines.first()?.bounds.h;
        let mut pages = laid((room / 2. - 0.5).max(0.)).ok()?;
        let page = (!pages.is_empty()).then(|| pages.swap_remove(0));
        return page.map(|mut page| {
            page.height = height;
            page
        });
    }
    None
}

// Store three gallery indices only. Never persist document text or paths.
fn read_design(path: &std::path::Path) -> Option<[u8; 3]> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = [0; 3];
    file.read_exact(&mut bytes).ok()?;
    (file.metadata().ok()?.len() == 3 && bytes.iter().all(|v| *v <= 3)).then_some(bytes)
}

fn saved_design() -> Option<[u8; 3]> {
    read_design(&crate::settings_folder()?.join("document-design"))
}

#[derive(Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Off,
    Once,
    Locked,
}

#[derive(Default)]
pub(super) struct Painter {
    copied: Option<Formatting>,
    mode: Mode,
}
impl Painter {
    pub(super) fn active(&self) -> bool {
        self.mode != Mode::Off
    }
    pub(super) fn locked(&self) -> bool {
        self.mode == Mode::Locked
    }
}

impl EditorController {
    fn sample(&self) -> Result<Formatting> {
        let range = self.cursor.range;
        if self.cursor.cell.is_some() || range.is_collapsed() {
            let p = self.paragraph()?;
            return Ok(Formatting::capture(&self.run()?, p, p, range));
        }
        self.edit.copy_formatting(range)
    }

    pub(super) fn paint_command(&mut self, ui: &EditorWindow, cmd: &str) -> Result<()> {
        let (en, ar) = match cmd {
            "painter-cancel" | "painter" if self.painter.active() => {
                self.painter.mode = Mode::Off;
                ("Format Painter canceled.", "أُلغي نسخ التنسيق.")
            }
            "painter-cancel" => return Ok(()),
            "painter" | "painter-lock" | "copy-format" => {
                self.painter.copied = Some(self.sample()?);
                match cmd {
                    "painter" => {
                        self.painter.mode = Mode::Once;
                        (
                            "Format Painter ready. Select text.",
                            "ناسخ التنسيق جاهز. حدد النص.",
                        )
                    }
                    "painter-lock" => {
                        self.painter.mode = Mode::Locked;
                        ("Format Painter locked.", "ثُبّت ناسخ التنسيق.")
                    }
                    _ => {
                        self.painter.mode = Mode::Off;
                        ("Formatting copied.", "نُسخ التنسيق.")
                    }
                }
            }
            "paint" if !self.painter.active() => return Ok(()),
            "paint" | "apply-format" => {
                let Some(brush) = self.painter.copied.clone() else {
                    self.hint = Some(if ui.get_ui_rtl() {
                        "انسخ التنسيق أولًا."
                    } else {
                        "Copy formatting first."
                    });
                    return Ok(());
                };
                let mut range = self.cursor.range;
                if range.is_collapsed() && !self.has_cells() && !self.multiple() {
                    let pos = range.focus;
                    let text = self.text()?;
                    if let Some((start, word)) = text
                        .unicode_word_indices()
                        .find(|(i, w)| *i <= pos.offset && pos.offset <= *i + w.len())
                    {
                        range = DocRange::new(
                            DocPos::new(pos.block, start),
                            DocPos::new(pos.block, start + word.len()),
                        );
                    }
                }
                self.typing = None;
                self.format_selection(range, |edit, r| edit.paint_formatting(r, &brush))?;
                if range.is_collapsed() && !self.has_cells() && !self.multiple() {
                    let mut next = self.run()?;
                    brush.apply_to(&mut next);
                    self.typing = Some(next);
                }
                if self.painter.mode == Mode::Once {
                    self.painter.mode = Mode::Off;
                }
                ("Formatting applied.", "طُبّق التنسيق.")
            }
            _ => {
                let layer = match cmd {
                    "clear-characters" => Clear::Characters,
                    "clear-paragraphs" => Clear::Paragraphs,
                    _ => Clear::All,
                };
                self.clear_layer(layer)?;
                match layer {
                    Clear::Characters => ("Character formatting cleared.", "مُسح تنسيق الأحرف."),
                    Clear::Paragraphs => ("Paragraph formatting cleared.", "مُسح تنسيق الفقرات."),
                    Clear::All => ("All formatting cleared.", "مُسح كل التنسيق."),
                }
            }
        };
        self.hint = Some(if ui.get_ui_rtl() { ar } else { en });
        Ok(())
    }

    pub(super) fn style_command(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        match cmd {
            "style-new" | "style-edit" | "style-update" | "style-save" => {
                return self.manage_style(ui, cmd, arg)
            }
            "styles" => {
                self.edit.ensure_editable()?;
                ui.set_design_saved(saved_design().is_some());
                ui.set_style_query("".into());
                self.show_styles(ui)?;
                ui.set_dialog("styles".into());
                return Ok(());
            }
            "design-load" => {
                let [style, colors, fonts] = saved_design().ok_or("no saved design")?;
                ui.set_design_style(style.into());
                ui.set_design_colors(colors.into());
                ui.set_design_fonts(fonts.into());
                return Ok(());
            }
            "design-save" | "design-apply" => {
                let choice = [
                    ui.get_design_style(),
                    ui.get_design_colors(),
                    ui.get_design_fonts(),
                ];
                if choice.iter().any(|v| !(0..=3).contains(v)) {
                    return Err("unsupported document design");
                }
                let [style, colors, fonts] = choice.map(|v| v as u8);
                if cmd == "design-save" {
                    const ERROR: &str = "cannot save design";
                    let folder = crate::settings_folder().ok_or(ERROR)?;
                    std::fs::create_dir_all(&folder).map_err(|_| ERROR)?;
                    nosos_core::write::write_bytes_atomic(
                        &[style, colors, fonts],
                        &folder.join("document-design"),
                        None,
                        true,
                    )
                    .map_err(|_| ERROR)?;
                    ui.set_design_saved(true);
                    tracing::debug!("saved document design");
                    return Ok(());
                }
                // Repackaging removes a signature before the general post-edit check.
                if !self.signature_told && self.edit.document().is_signed() {
                    self.signature_told = true;
                    return Err(SIGN_FIRST);
                }
                self.keep_place(|e| e.edit.apply_design(style, colors, fonts))?;
                self.typing = None;
                tracing::debug!(style, colors, fonts, "applied document design");
            }
            "style" => self.take_style(arg)?,
            "heading" => {
                let level = arg.parse::<u8>().ok().filter(|level| *level <= 6);
                let level = level.ok_or("invalid heading level")?;
                let key = self.edit.styles().heading(level);
                self.take_style(&key)?
            }
            _ => self.clear_formatting()?,
        }
        ui.set_dialog("".into());
        Ok(())
    }

    /// Give the paragraphs of the selection a style, or its text, or with
    /// nothing selected what is typed next.
    pub(super) fn take_style(&mut self, key: &str) -> Result<()> {
        let range = self.cursor.range;
        if self.multiple() {
            return self.apply_pieces(|edit, r| edit.apply_style(r, key));
        }
        if self.has_cells() {
            return self.in_chosen_cells(|cell, all| cell.apply_style(all, key));
        }
        if self.edit.style_kind(key)? == StyleKind::Character && range.is_collapsed() {
            let paragraph = self.paragraph()?.clone();
            let offset = range.focus.offset;
            self.typing = Some(self.edit.typed_in_style(&paragraph, offset, key)?);
            return Ok(());
        }
        self.typing = None;
        self.keep_place(|e| match e.cursor.cell {
            Some((r, c, p)) => {
                let block = range.focus.block;
                e.edit.edit_cell(block, (r, c), |cell| {
                    cell.apply_style(within(range, p), key)
                })
            }
            None => e.edit.apply_style(range, key),
        })
    }

    pub(super) fn clear_formatting(&mut self) -> Result<()> {
        self.typing = None;
        self.format_selection(self.cursor.range, |edit, r| edit.clear_formatting(r))
    }

    /// Take away what text, or paragraphs, say beside their style.
    pub(super) fn clear_layer(&mut self, layer: Clear) -> Result<()> {
        let range = self.cursor.range;
        if layer != Clear::Paragraphs {
            self.typing = None;
        }
        if layer == Clear::Characters
            && range.is_collapsed()
            && !self.has_cells()
            && !self.multiple()
        {
            let p = self.paragraph()?.clone();
            self.typing = Some(self.edit.typed_in_style(&p, range.focus.offset, "")?);
            return Ok(());
        }
        self.format_selection(range, |edit, r| edit.clear_direct(r, layer))
    }

    fn format_selection(
        &mut self,
        range: DocRange,
        mut apply: impl FnMut(&mut EditSession, DocRange) -> Result<()>,
    ) -> Result<()> {
        if self.multiple() {
            return self.apply_pieces(apply);
        }
        if self.has_cells() {
            return self.in_chosen_cells(apply);
        }
        self.keep_place(|e| match e.cursor.cell {
            Some((r, c, p)) => e.edit.edit_cell(range.focus.block, (r, c), |cell| {
                apply(cell, within(range, p))
            }),
            None => apply(&mut e.edit, range),
        })
    }

    /// Fill the list for the words of the window.
    pub(super) fn show_styles(&self, ui: &EditorWindow) -> Result<()> {
        let arabic = ui.get_ui_rtl();
        let styles = self.edit.styles();
        let now = self.styles_here(&styles);
        let used = self.styles_in_use();
        let wanted = crate::normalize(ui.get_style_query().trim()).0;
        let mut found: Vec<(usize, Entry)> = styles
            .list()?
            .into_iter()
            // A search finds those too that the file does not want to offer.
            .filter(|style| !style.hidden || !wanted.is_empty() || used.contains(&style.id))
            .filter_map(|style| {
                // Both languages find it, and the name in the file.
                let name = called(&style.name, arabic);
                let names = [name.as_str(), &called(&style.name, !arabic), &style.name]
                    .map(|name: &str| crate::normalize(name).0);
                let rank = names.iter().filter_map(|name| {
                    Some(match name.find(&wanted)? {
                        0 => 0,
                        at if name[..at].ends_with(' ') => 1,
                        _ => 2,
                    })
                });
                let rank = rank.min()?;
                let entry = Entry {
                    now: now.contains(&style.name),
                    text: style.kind == StyleKind::Character,
                    key: style.key,
                    look: style.look,
                    name,
                };
                Some((rank, entry))
            })
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        let entries: Vec<_> = found.into_iter().map(|(_, entry)| entry).collect();
        // Enter takes the style of the text again, or the best of a search.
        let chosen = if wanted.is_empty() {
            let own = |text| entries.iter().position(|e: &Entry| e.now && e.text == text);
            own(true).or_else(|| own(false))
        } else {
            (!entries.is_empty()).then_some(0)
        };
        let rows = Rows {
            styles: entries,
            arabic,
            scale: ui.window().scale_factor(),
            mode: ui.global::<crate::PageView>().get_active(),
            drawn: Default::default(),
        };
        ui.set_style_rows(ModelRc::new(rows));
        ui.set_style_chosen(chosen.map_or(-1, |at| at as i32));
        Ok(())
    }

    /// The name in the file of the style of a paragraph.
    fn style_of(styles: &Styles, format: &Format) -> Arc<str> {
        let named = styles.name(&format.style_id).cloned();
        named.unwrap_or_else(|| match format.heading {
            // A heading of a file without that style.
            level @ 1..=6 => format!("heading {level}").into(),
            _ => styles
                .name(styles.plain())
                .cloned()
                .unwrap_or("Normal".into()),
        })
    }

    /// The names of the styles of the text at the caret: that of its paragraph,
    /// if all that are selected have one, and that of the text itself.
    fn styles_here(&self, styles: &Styles) -> Vec<Arc<str>> {
        let (start, end) = self.cursor.range.ordered();
        let mut here = vec![];
        if self.cursor.cell.is_some() {
            here.extend(self.paragraph().map(|p| Self::style_of(styles, &p.format)))
        } else {
            let blocks = self.edit.document().blocks.iter();
            let blocks = blocks.take(end.block + 1).skip(start.block);
            let paragraphs = blocks.flat_map(|block| {
                let (one, rows) = match block {
                    Block::Paragraph(p) => (Some(&**p), None),
                    Block::Table(rows) => (None, Some(rows)),
                    Block::Break => (None, None),
                };
                let cells = rows.into_iter().flatten().flatten();
                one.into_iter()
                    .chain(cells.flat_map(|cell| &cell.paragraphs))
            });
            let mut last: Option<&Format> = None;
            for p in paragraphs {
                // Most are like the one before.
                let same = last.is_some_and(|f| {
                    f.style_id == p.format.style_id && f.heading == p.format.heading
                });
                last = Some(&p.format);
                if same {
                    continue;
                }
                let name = Self::style_of(styles, &p.format);
                if !here.contains(&name) {
                    here.push(name)
                }
                if here.len() > 1 {
                    here.clear();
                    break;
                }
            }
        }
        let text = self.run().ok().map(|f| f.char_style);
        here.extend(text.and_then(|id| styles.name(&id).cloned()));
        here
    }

    /// What the style box says. Nothing when the paragraphs have several.
    pub(super) fn style_shown(&self, arabic: bool) -> String {
        let here = self.styles_here(&self.edit.styles());
        // The style of the text itself comes last.
        here.last()
            .map_or_else(String::new, |name| called(name, arabic))
    }

    /// The ids of the styles that paragraphs and text have.
    fn styles_in_use(&self) -> std::collections::HashSet<Arc<str>> {
        let mut used = std::collections::HashSet::new();
        let mut add = |p: &Paragraph| {
            for f in std::iter::once(&p.format).chain(p.runs.iter().map(|r| &r.format)) {
                for id in [&f.style_id, &f.char_style] {
                    if !id.is_empty() && !used.contains(id) {
                        used.insert(id.clone());
                    }
                }
            }
        };
        for block in &self.edit.document().blocks {
            match block {
                Block::Paragraph(p) => add(p),
                Block::Table(rows) => {
                    let cells = rows.iter().flatten();
                    cells.flat_map(|cell| &cell.paragraphs).for_each(&mut add)
                }
                _ => {}
            }
        }
        used
    }
}

/// The selection of a paragraph of a cell, seen from inside the cell.
fn within(range: DocRange, p: usize) -> DocRange {
    let [from, to] = [range.anchor, range.focus].map(|pos| DocPos::new(p, pos.offset));
    DocRange::new(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_design_is_bounded_and_validated() {
        let path = std::env::temp_dir().join(format!("nosos-design-{}", std::process::id()));
        for bytes in [&[1, 2][..], &[0, 1, 2, 3], &[0, 1, 4]] {
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(read_design(&path), None);
        }
        std::fs::write(&path, [0, 3, 1]).unwrap();
        assert_eq!(read_design(&path), Some([0, 3, 1]));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn styles_have_the_names_of_the_language() {
        for (name, en, ar) in [
            ("heading 1", "Heading 1", "عنوان 1"),
            ("Heading 12", "Heading 12", "عنوان 12"),
            ("Normal", "Normal", "عادي"),
            ("Body Text 2", "Body Text 2", "نص المتن 2"),
            ("annotation text", "Comment Text", "نص التعليق"),
            // Of the user.
            ("heading", "heading", "heading"),
            ("Report 2027", "Report 2027", "Report 2027"),
            ("نص التقرير", "نص التقرير", "نص التقرير"),
            ("", "", ""),
        ] {
            assert_eq!(called(name, false), en);
            assert_eq!(called(name, true), ar);
        }
    }

    #[test]
    fn a_sample_is_one_line_in_the_middle_of_the_strip() {
        let look = Format {
            size: Some(56.),
            bold: true,
            ..Default::default()
        };
        for name in [
            "Title",
            "العنوان الرئيسي",
            "A style whose name goes on for much longer than the list has room for",
        ] {
            for arabic in [false, true] {
                let page = sample(name, &look, false, arabic).unwrap();
                assert_eq!(page.lines.len(), 1, "{name}");
                let line = page.lines[0].bounds;
                assert!(line.y >= 0. && line.y + line.h <= page.height + 0.5);
                // It does not touch the edge it starts at.
                let free = if arabic {
                    page.width - line.x - line.w
                } else {
                    line.x
                };
                assert!(free >= 8. * POINT, "{name}: {free}");
                let middle = line.y + line.h / 2.;
                assert!((middle - page.height / 2.).abs() < 2., "{name}: {middle}");
            }
        }
        let hidden = Format {
            hidden: true,
            ..look
        };
        // Its name is still in the list, written by the window.
        let _ = sample("Hidden", &hidden, true, false);
    }
}
