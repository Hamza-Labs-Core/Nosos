// SPDX-License-Identifier: MPL-2.0
//! The window that finds a character and inserts it, the ones used last, and
//! Alt+X, which makes a character of its code and the other way round.
use super::*;
use crate::SymbolTile;
use nosos_core::{edit, Sign};
use nosos_text::Font;
use std::{
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};

/// There is no character or code to change before the caret.
pub(super) const NO_CODE: &str = "no character code at the cursor";
/// The most characters found at a time.
const FOUND: usize = 300;
/// The characters used last that are kept.
const RECENT: usize = 30;
/// The size of a picture in the window, in logical pixels.
const SIDE: f32 = 40.;

/// A character in the list, with its names.
struct Entry {
    sign: char,
    names: [&'static str; 2],
    /// The names in both languages, as they are searched.
    key: String,
}
struct Group {
    names: [&'static str; 2],
    entries: Vec<Entry>,
}
static GROUPS: LazyLock<Vec<Group>> = LazyLock::new(|| {
    let mut groups: Vec<Group> = vec![];
    for line in include_str!("characters.txt").lines() {
        let mut parts = line.trim_end().split('|');
        let (Some(code), Some(en), Some(ar)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if code.starts_with('#') {
            groups.push(Group {
                names: [en, ar],
                entries: vec![],
            });
            continue;
        }
        let sign = u32::from_str_radix(code, 16).ok().and_then(char::from_u32);
        if let (Some(group), Some(sign)) = (groups.last_mut(), sign) {
            group.entries.push(Entry {
                sign,
                names: [en, ar],
                key: format!(" {}", crate::normalize(&format!("{en} {ar}")).0),
            })
        }
    }
    groups
});
fn entries() -> impl Iterator<Item = &'static Entry> {
    GROUPS.iter().flat_map(|g| &g.entries)
}

/// What the window is about.
#[derive(Default)]
pub(super) struct Symbols {
    recent: Vec<char>,
    /// Pictures of characters, for one size.
    drawn: HashMap<char, Image>,
    side: u32,
}

/// Letters that stand for a character with nothing to see.
fn abbreviation(sign: char) -> &'static str {
    match sign {
        '\u{a0}' => "NBSP",
        '\u{202f}' => "NNBSP",
        '\u{ad}' => "SHY",
        '\u{2002}' => "EN",
        '\u{2003}' => "EM",
        '\u{2009}' => "THIN",
        '\u{200a}' => "HAIR",
        '\u{200b}' => "ZWSP",
        '\u{200c}' => "ZWNJ",
        '\u{200d}' => "ZWJ",
        '\u{200e}' => "LRM",
        '\u{200f}' => "RLM",
        _ => "",
    }
}
/// Whether a character can be in a text at all, and means the same everywhere.
fn is_text(c: char) -> bool {
    let code = c as u32;
    !c.is_control()
        && !matches!(code, 0xe000..=0xf8ff | 0xfdd0..=0xfdef | 0xfff9..=0xfffc | 0x40000..=0xdffff | 0xf0000..)
        && code & 0xfffe != 0xfffe
}
/// The character for what was typed: itself, or its code, as in U+2713.
fn exact(query: &str) -> Option<char> {
    let query = query.trim();
    let mut letters = query.chars();
    if let (Some(only), None) = (letters.next(), letters.next()) {
        return Some(only).filter(|c| is_text(*c) && !c.is_ascii_alphanumeric());
    }
    let digits = query.strip_prefix("U+").or(query.strip_prefix("u+"));
    let code = digits.unwrap_or(query);
    if digits.is_none() && code.len() < 4 || code.starts_with('+') {
        return None;
    }
    let sign = char::from_u32(u32::from_str_radix(code, 16).ok()?)?;
    Some(sign).filter(|c| is_text(*c))
}
/// The characters whose names have words that begin as those typed, the best
/// first: a name that begins with them, then one where a word does.
fn found(query: &str) -> Vec<char> {
    let wanted = crate::normalize(query).0;
    let words: Vec<String> = wanted.split_whitespace().map(|w| format!(" {w}")).collect();
    let mut all: Vec<(usize, char)> = entries()
        .filter(|e| !words.is_empty() && words.iter().all(|w| e.key.contains(w.as_str())))
        .map(|e| (e.key.find(words[0].as_str()).unwrap_or(0).min(1), e.sign))
        .collect();
    all.sort_by_key(|(place, _)| *place);
    let mut signs: Vec<char> = all.into_iter().map(|(_, sign)| sign).collect();
    if let Some(sign) = exact(query) {
        signs.retain(|s| *s != sign);
        signs.insert(0, sign);
    }
    signs.truncate(FOUND);
    signs
}
fn name(sign: char, arabic: bool) -> String {
    entries().find(|e| e.sign == sign).map_or_else(
        || {
            let word = if arabic { "محرف" } else { "Character" };
            format!("{word} {sign}")
        },
        |e| {
            // Other words to find it by come after it.
            let full = e.names[usize::from(arabic)];
            let first = full.split([',', '،']).next().unwrap_or(full);
            // پ is shown with what it is.
            let own = first.trim().chars().count() == 1;
            let shown = if own { full } else { first };
            let mut letters = shown.trim().chars();
            letters.next().map_or_else(String::new, |c| {
                c.to_uppercase().chain(letters).collect::<String>()
            })
        },
    )
}

/// The signs of a text, and where they are in it.
type Signs = Vec<(usize, Arc<Sign>)>;
/// The text copied last in this window, and its signs. The plain fallback and HTML
/// may show only a placeholder for a legacy symbol font.
static COPIED: Mutex<(String, Signs)> = Mutex::new((String::new(), vec![]));

pub(super) fn keep_copied(text: String, signs: Signs) {
    *COPIED.lock().unwrap_or_else(|e| e.into_inner()) = (text, signs)
}
/// The signs of what is pasted, when it is what was copied last.
pub(super) fn copied(text: &str) -> Signs {
    let kept = COPIED.lock().unwrap_or_else(|e| e.into_inner());
    if kept.0 == text.replace("\r\n", "\n") {
        kept.1.clone()
    } else {
        vec![]
    }
}

/// Whether letters and digits that could be a code are meant as one, with
/// `before` in front of them. Word takes them all and leaves it to
/// the user to select fewer. The end of a word without a digit in it, as in
/// "made", is no code: there it is about the last letter.
fn is_code(digits: &str, before: &str) -> bool {
    digits.contains(|c: char| c.is_ascii_digit())
        || !digits.is_empty() && !before.ends_with(char::is_alphanumeric)
}

/// What Alt+X makes of the end of `text`, and where that begins: a character of
/// the code there, or the code of the last character. All of a selection has to
/// be the code or the character.
fn switched(text: &str, whole: bool) -> Option<(usize, String)> {
    let digits = text
        .bytes()
        .rev()
        .take(if whole { 9 } else { 6 })
        .take_while(u8::is_ascii_hexdigit)
        .count();
    let begin = text.len() - digits;
    let prefix = ["U+", "u+"].iter().any(|p| text[..begin].ends_with(p));
    let read = |count: usize| {
        let code = u32::from_str_radix(&text[text.len() - count..], 16).ok()?;
        char::from_u32(code).filter(|c| is_text(*c))
    };
    let sign = if whole || prefix {
        let start = if prefix { begin - 2 } else { begin };
        read(digits)
            .filter(|_| (2..=6).contains(&digits) && (start == 0 || !whole))
            .map(|sign| (start, sign))
    } else {
        // Digits may stand right before the code: the longest code of a
        // character that can be seen, or else all of them.
        (2..=digits)
            .rev()
            .filter(|count| is_code(&text[text.len() - count..], &text[..text.len() - count]))
            .filter_map(|count| Some((text.len() - count, read(count)?)))
            .find(|(_, sign)| Font::draws(*sign))
            .or_else(|| {
                let sign = read(digits).filter(|_| is_code(&text[begin..], &text[..begin]))?;
                (digits >= 2).then_some((begin, sign))
            })
    };
    if let Some((start, sign)) = sign {
        return Some((start, sign.to_string()));
    }
    let (start, last) = text.char_indices().next_back()?;
    ((!whole || start == 0) && is_text(last)).then(|| (start, format!("{:04X}", u32::from(last))))
}

impl EditorController {
    pub(super) fn symbol_command(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        match cmd {
            "symbols" => {
                self.edit.ensure_editable()?;
                // Another window may have added some.
                if let Some(folder) = self.settings.as_deref() {
                    self.symbols.recent = crate::settings::symbols(folder);
                }
                ui.set_symbol_query("".into());
                ui.set_symbol_group(i32::from(self.symbols.recent.is_empty()));
                self.show_symbols(ui);
                ui.set_dialog("symbols".into());
                Ok(())
            }
            "symbol-insert" => {
                let code = u32::from_str_radix(arg, 16).ok();
                let sign = code.and_then(char::from_u32).filter(|c| is_text(*c));
                let sign = sign.ok_or(NO_CODE)?;
                self.put_readable(self.cursor.range, &sign.to_string())?;
                ui.set_dialog("".into());
                self.symbols.recent.retain(|s| *s != sign);
                self.symbols.recent.insert(0, sign);
                self.symbols.recent.truncate(RECENT);
                // Not kept is no reason to refuse the character.
                if let Some(folder) = self.settings.as_deref() {
                    crate::settings::keep_symbols(folder, &self.symbols.recent);
                }
                Ok(())
            }
            _ => self.switch_code(),
        }
    }

    /// Fill the window: with a group, or with what was typed.
    pub(super) fn show_symbols(&mut self, ui: &EditorWindow) {
        let arabic = ui.get_ui_rtl();
        let query = ui.get_symbol_query();
        let group = usize::try_from(ui.get_symbol_group()).unwrap_or(0);
        let signs: Vec<char> = if !query.trim().is_empty() {
            found(&query)
        } else if let Some(group) = group.checked_sub(1).and_then(|i| GROUPS.get(i)) {
            group.entries.iter().map(|e| e.sign).collect()
        } else {
            self.symbols.recent.clone()
        };
        let side = (SIDE * ui.window().scale_factor()).round().clamp(8., 512.) as u32;
        if self.symbols.side != side {
            self.symbols.side = side;
            self.symbols.drawn.clear();
        }
        let tiles = signs
            .into_iter()
            .map(|sign| SymbolTile {
                code: format!("{:04X}", u32::from(sign)).into(),
                name: name(sign, arabic).into(),
                mark: abbreviation(sign).into(),
                picture: self.symbol_picture(sign),
            })
            .collect();
        ui.set_symbol_tiles(model(tiles));
        let recent = if arabic { "الأخيرة" } else { "Recent" };
        let names = GROUPS.iter().map(|g| g.names[usize::from(arabic)]);
        let names = std::iter::once(recent).chain(names).map(Into::into);
        ui.set_symbol_groups(model(names.collect()));
        ui.set_symbol_chosen(0);
    }

    fn symbol_picture(&mut self, sign: char) -> Image {
        if !abbreviation(sign).is_empty() {
            return Image::default();
        }
        let side = self.symbols.side;
        let draw = || {
            // A mark stands on a letter: here, on a dotted circle.
            let mut text = String::new();
            if UnicodeSegmentation::graphemes(format!("a{sign}").as_str(), true).count() == 1 {
                text.push('◌')
            }
            text.push(sign);
            let map = nosos_render::sign(&text, side);
            map.map_or_else(Image::default, |map| {
                let (w, h) = (map.width(), map.height());
                let pixels = crate::Pixels::clone_from_slice(map.data(), w, h);
                Image::from_rgba8_premultiplied(pixels)
            })
        };
        // Codes that were typed may be of any character.
        if self.symbols.drawn.len() > 2_000 {
            self.symbols.drawn.clear();
        }
        self.symbols.drawn.entry(sign).or_insert_with(draw).clone()
    }

    fn switch_code(&mut self) -> Result<()> {
        let (start, end) = self.cursor.range.ordered();
        if start.block != end.block {
            return Err(NO_CODE);
        }
        let text = self.text()?;
        let whole = !self.cursor.range.is_collapsed();
        // The number of a list is no text.
        let from = if whole {
            start.offset
        } else {
            self.marker_at(start.block, self.cursor.cell)
        };
        let piece = text.get(from..end.offset).ok_or(NO_CODE)?;
        let (at, with) = switched(piece, whole).ok_or(NO_CODE)?;
        let range = DocRange {
            anchor: DocPos::new(start.block, from + at),
            focus: end,
        };
        self.put_readable(range, &with)
    }

    pub(super) fn signs(&self, block: usize, part: Range<usize>) -> Vec<(usize, Arc<Sign>)> {
        let para = match self.edit.document().blocks.get(block) {
            Some(Block::Paragraph(p)) => Some(p.as_ref()),
            _ => self.paragraph().ok(),
        };
        para.map_or_else(Vec::new, |p| edit::signs_in(p, part))
    }

    /// `text` was put in between these two places, and it has these signs.
    pub(super) fn put_signs(
        &mut self,
        start: DocPos,
        cell: Option<(usize, usize, usize)>,
        end: DocPos,
        text: &str,
        signs: &Signs,
    ) {
        if signs.is_empty() {
            return;
        }
        let text = text.replace("\r\n", "\n");
        // The first and the last paragraph, by their number in the cell or in
        // the document.
        let last = self.cursor.cell;
        let (first, stop) = match (cell, last) {
            (Some(a), Some(b)) => (a.2, b.2),
            _ => (start.block, end.block),
        };
        // In a form field, all of it is in one paragraph.
        if first == stop {
            let from = end.offset.saturating_sub(text.len());
            let all: Vec<_> = signs.iter().map(|(at, s)| (from + at, s.clone())).collect();
            return self.edit.mark_signs(end.block, last, &all);
        }
        // Each line is a paragraph now, also one that was not when copied.
        let mut at = 0;
        for (i, line) in text.split('\n').enumerate() {
            if first + i > stop {
                break;
            }
            let (block, cell) = match cell {
                Some((r, c, p)) => (end.block, Some((r, c, p + i))),
                None => (start.block + i, None),
            };
            // The number of a list is not part of the text.
            let from = self
                .marker_at(block, cell)
                .max(if i == 0 { start.offset } else { 0 });
            let here = at..at + line.len();
            at = here.end + 1;
            let line: Vec<_> = signs
                .iter()
                .filter(|(at, _)| here.contains(at))
                .map(|(at, s)| (from + at - here.start, s.clone()))
                .collect();
            self.edit.mark_signs(block, cell, &line)
        }
    }

    /// Put in a character that is meant as it is: in text set in Wingdings or
    /// the like, it would be another sign.
    fn put_readable(&mut self, range: DocRange, value: &str) -> Result<()> {
        let mut look = self.run()?;
        let around = self.paragraph()?.format.clone();
        if !edit::readable_fonts(&mut look, edit::fonts(&around)) {
            return self.replace_input(range, value, false);
        }
        let typing = self.typing.replace(look);
        let done = self.replace_input(range, value, false);
        self.typing = typing;
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_character_of_the_list_can_be_seen_and_has_its_names() {
        let mut seen = std::collections::HashSet::new();
        assert_eq!(GROUPS.len(), 10);
        for entry in entries() {
            let sign = entry.sign;
            assert!(seen.insert(sign), "{sign} is there twice");
            assert!(is_text(sign));
            let hidden = !abbreviation(sign).is_empty() || sign == '\u{2011}';
            assert!(hidden || Font::draws(sign), "no font has {sign}");
            for (name, arabic) in entry.names.into_iter().zip([false, true]) {
                assert!(!name.trim().is_empty());
                let letters = name.chars().any(|c| ('\u{620}'..='\u{64a}').contains(&c));
                assert_eq!(letters, arabic, "{name}");
            }
        }
    }

    #[test]
    fn names_codes_and_the_character_itself_find_it() {
        for (query, sign) in [
            ("check mark", '✓'),
            ("CHECK", '✓'),
            ("علامة صح", '✓'),
            ("شدة", '\u{651}'),
            ("فاصلة عربية", '،'),
            ("قوس قرآني", '﴾'),
            ("2713", '✓'),
            ("U+20AC", '€'),
            ("u+1f600", '😀'),
            ("€", '€'),
            ("non-breaking hyphen", '\u{2011}'),
            ("alpha", 'α'),
        ] {
            assert_eq!(found(query).first(), Some(&sign), "{query}");
        }
        assert!(found("arrow").len() > 15);
        for nothing in [
            "", "  ", "zzzz", "U+D800", "U+110000", "U+0007", "+123", "U+E000",
        ] {
            assert!(found(nothing).is_empty(), "{nothing}");
        }
        assert_eq!(name('✓', false), "Check mark");
        assert_eq!(name('✓', true), "علامة صح");
    }

    #[test]
    fn in_a_cell_of_a_symbol_font_a_character_is_the_one_that_was_chosen() {
        let signs = Format {
            font: "Wingdings".into(),
            western_font: "Wingdings".into(),
            ..Default::default()
        };
        let mut session = EditSession::new_blank(false);
        let table = session.insert_table(0, 1, 1).unwrap();
        session
            .set_cell_text_as(table, 0, 0, "J", Some(&signs))
            .unwrap();
        let mut ctrl = EditorController::new(session, None).unwrap();
        ctrl.cursor.cell = Some((0, 0, 0));
        ctrl.cursor.range = DocRange::collapsed(DocPos::new(table, 1));
        ctrl.transact(|e| e.put_readable(e.cursor.range, "©"))
            .unwrap();
        let saved = nosos_core::write::write_docx(ctrl.edit.document()).unwrap();
        let again = EditSession::open(&saved).unwrap();
        for edit in [&ctrl.edit, &again] {
            let Block::Table(rows) = &edit.document().blocks[table] else {
                panic!()
            };
            let runs = &rows[0][0].paragraphs[0].runs;
            let signs = |f| nosos_core::SymbolFont::named(edit::fonts(f)[0]).is_some();
            let runs: Vec<_> = runs.iter().map(|r| (&*r.text, signs(&r.format))).collect();
            assert_eq!(runs, [("J", true), ("©", false)]);
        }
    }

    #[test]
    fn a_sign_that_is_copied_stays_the_sign_it_is() {
        let sign = |shown, code: &str| {
            Arc::new(Sign {
                font: "Bookshelf Symbol 7".into(),
                code: code.into(),
                shown,
            })
        };
        let mut session = EditSession::new_blank(false);
        session
            .insert_text(DocPos::new(0, 0), "a□b□", None, false)
            .unwrap();
        session.mark_signs(0, None, &[(1, sign('□', "F041")), (5, sign('□', "F042"))]);
        let mut ctrl = EditorController::new(session, None).unwrap();
        // What copy keeps, for the text "□b□", and what paste does with it.
        keep_copied("□b□".into(), ctrl.signs(0, 1..8));
        assert!(copied("other").is_empty());
        let end = DocRange::collapsed(DocPos::new(0, 8));
        ctrl.transact(|e| {
            e.replace_input(end, "\nx□b□", false)?;
            // Not where the text is another.
            let mut put = |from, to| {
                let (from, to) = (DocPos::new(1, from), DocPos::new(1, to));
                e.put_signs(from, e.cursor.cell, to, "□b□", &copied("□b□"))
            };
            put(0, 7);
            put(1, 8);
            Ok(())
        })
        .unwrap();
        let codes = |edit: &EditSession, block: usize| {
            let Block::Paragraph(p) = &edit.document().blocks[block] else {
                panic!()
            };
            let signs = edit::signs_in(p, 0..99);
            let signs = signs.iter().map(|(at, s)| (*at, s.code.to_string()));
            signs.collect::<Vec<_>>()
        };
        let pasted = [(1, "F041".to_owned()), (5, "F042".to_owned())];
        let saved = write_docx(ctrl.edit.document()).unwrap();
        for edit in [&ctrl.edit, &EditSession::open(&saved).unwrap()] {
            assert_eq!(codes(edit, 0), pasted);
            assert_eq!(codes(edit, 1), pasted);
        }
        // One step to undo, and to do again.
        assert!(ctrl.edit.undo());
        assert_eq!(ctrl.edit.document().blocks.len(), 1);
        assert!(ctrl.edit.redo());
        assert_eq!(codes(&ctrl.edit, 1), pasted);
    }

    #[test]
    fn signs_after_a_line_break_are_pasted_where_they_were() {
        let sign = |code: &str| {
            Arc::new(Sign {
                font: "Bookshelf Symbol 7".into(),
                code: code.into(),
                shown: '□',
            })
        };
        let text = "a□\nb□";
        let signs = vec![(1, sign("F041")), (6, sign("F042"))];
        let mut ctrl = EditorController::new(EditSession::new_blank(false), None).unwrap();
        // The line break makes a paragraph of its own.
        let start = DocRange::collapsed(DocPos::new(0, 0));
        ctrl.transact(|e| {
            e.replace_input(start, text, false)?;
            let end = e.cursor.range.focus;
            e.put_signs(DocPos::new(0, 0), None, end, "a□\r\nb□", &signs);
            Ok(())
        })
        .unwrap();
        for (block, code) in [(0, "F041"), (1, "F042")] {
            let Block::Paragraph(p) = &ctrl.edit.document().blocks[block] else {
                panic!()
            };
            let found = edit::signs_in(p, 0..99);
            assert_eq!(found, [(1, sign(code))]);
        }
        assert_eq!(ctrl.edit.block_count(), 2);
    }

    #[test]
    fn text_typed_in_a_cell_is_new_where_the_caret_is() {
        let mut session = EditSession::new_blank(false);
        let table = session.insert_table(0, 1, 1).unwrap();
        session.set_cell_text(table, 0, 0, "book").unwrap();
        let mut ctrl = EditorController::new(session, None).unwrap();
        ctrl.cursor.cell = Some((0, 0, 0));
        let mut put = |from, to, text: &str, bold| {
            ctrl.cursor.range = DocRange::new(DocPos::new(table, from), DocPos::new(table, to));
            let mut look = ctrl.run().unwrap();
            look.bold = bold;
            ctrl.typing = Some(look);
            ctrl.transact(|e| e.replace_input(e.cursor.range, text, false))
                .unwrap();
            let Block::Table(rows) = &ctrl.edit.document().blocks[table] else {
                panic!()
            };
            let runs = &rows[0][0].paragraphs[0].runs;
            let runs = runs.iter().map(|r| (r.text.clone(), r.format.bold));
            runs.collect::<Vec<_>>()
        };
        let bold = |text: &str| (text.to_owned(), true);
        let plain = |text: &str| (text.to_owned(), false);
        assert_eq!(put(0, 0, "b", true), [bold("b"), plain("book")]);
        assert_eq!(
            put(3, 3, "o", true),
            [bold("b"), plain("bo"), bold("o"), plain("ok")]
        );
        // The same letter, with another look.
        assert_eq!(
            put(0, 1, "b", false),
            [plain("bbo"), bold("o"), plain("ok")]
        );
    }

    #[test]
    fn a_code_and_its_character_take_each_others_place() {
        for (text, whole, result) in [
            ("tick 2713", false, Some((5, "✓"))),
            ("U+2713", false, Some((0, "✓"))),
            ("12713", false, Some((1, "✓"))),
            ("see 1F600", false, Some((4, "😀"))),
            ("✓", false, Some((0, "2713"))),
            ("a", false, Some((0, "0061"))),
            ("0061", false, Some((0, "a"))),
            ("شَ", false, Some((2, "064E"))),
            // As in Word, all that could be a code is one.
            ("cafe", false, Some((0, "쫾"))),
            ("the bed", false, Some((4, "\u{bed}"))),
            ("word2713", false, Some((4, "✓"))),
            ("رمز2713", false, Some((6, "✓"))),
            // The end of a word is none.
            ("made", false, Some((3, "0065"))),
            ("decade", false, Some((5, "0065"))),
            ("added", false, Some((4, "0064"))),
            ("facade", false, Some((5, "0065"))),
            ("word", false, Some((3, "0064"))),
            ("made", true, None),
            ("😀", false, Some((0, "1F600"))),
            ("2713", true, Some((0, "✓"))),
            ("U+2713", true, Some((0, "✓"))),
            ("€", true, Some((0, "20AC"))),
            // Several characters, or none that can be written.
            ("tick 2713", true, None),
            ("ab✓", true, None),
            ("", false, None),
            ("\u{fffc}", false, None),
            ("a\t", false, None),
        ] {
            let result = result.map(|(at, text): (usize, &str)| (at, text.to_owned()));
            assert_eq!(switched(text, whole), result, "{text}");
        }
    }
}
