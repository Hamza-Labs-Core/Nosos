// SPDX-License-Identifier: MPL-2.0
//! Spelling: the lines under words that may be wrong, and the card with what
//! may have been meant.
//!
//! Only the page on screen is checked, and what is known of a word is kept, so
//! typing does not wait. The word lists are read on a thread of their own.
use super::*;
use crate::{SpellMark, SpellingState};
use nosos_core::{
    edit::{ParagraphAt, TextMatch},
    Change,
};
use nosos_spell::{words, Language, Tags};
use std::collections::HashSet;

/// Nothing more to put right.
pub(super) const NO_MISTAKES: &str = "no misspelled words";
/// The word cannot be changed where it is.
pub(super) const FIXED_WORD: &str = "this word cannot be changed";

/// Words to choose from.
const MOST: usize = 5;
/// Lines under words on one page. More of them say nothing.
const MARKS: usize = 400;
/// Words whose answer is kept.
const KEPT: usize = 60_000;

/// The word the card is about.
#[derive(Clone)]
struct Card {
    at: ParagraphAt,
    range: Range<usize>,
    word: String,
    /// Words that may have been meant.
    words: Vec<String>,
    /// It is in the user's own dictionary.
    own: bool,
    /// The next word follows when this one is done.
    walk: bool,
    revision: u64,
}

#[derive(Default)]
pub(super) struct Spelling {
    off: Option<bool>,
    /// The user's own dictionary, once it was read.
    own: Option<HashSet<String>>,
    /// Words to leave alone in this document.
    ignored: HashSet<String>,
    known: RefCell<HashMap<Language, HashMap<Box<str>, bool>>>,
    /// Word lists that are being read.
    loading: Vec<Language>,
    card: Option<Card>,
    /// The caret is behind letters that were just typed: the word may go on.
    pub typing: bool,
}

/// A word as the user's dictionary keeps it: vowel marks make no difference.
fn plain(word: &str) -> String {
    word.chars()
        .filter(|c| !matches!(c, '\u{64b}'..='\u{652}' | '\u{670}' | '\u{640}'))
        .map(|c| if c == '\u{2019}' { '\'' } else { c })
        .collect()
}
fn has(words: &HashSet<String>, word: &str) -> bool {
    !words.is_empty() && {
        let word = plain(word);
        words.contains(&word) || words.contains(&word.to_lowercase())
    }
}

fn paragraph_at(doc: &Document, at: ParagraphAt) -> Option<&Paragraph> {
    match (doc.blocks.get(at.0)?, at.1) {
        (Block::Paragraph(p), None) => Some(p),
        (Block::Table(rows), Some((r, c, p))) => rows.get(r)?.get(c)?.paragraphs.get(p),
        _ => None,
    }
}

/// The words of a paragraph that can be checked, with their languages.
/// `within` is the part that is wanted; words at its ends are taken whole.
fn checked(para: &Paragraph, within: Range<usize>) -> Vec<(Range<usize>, String, Language)> {
    let text: String = para.runs.iter().map(|r| r.text.as_str()).collect();
    let mut from = within.start.min(text.len());
    let mut to = within.end.min(text.len());
    while from > 0 && !text.is_char_boundary(from) {
        from -= 1
    }
    while !text.is_char_boundary(to) {
        to += 1
    }
    let from = text[..from].rfind(char::is_whitespace).map_or(0, |i| {
        i + text[i..].chars().next().map_or(1, char::len_utf8)
    });
    let to = text[to..]
        .find(char::is_whitespace)
        .map_or(text.len(), |i| to + i);
    let mut runs = para.runs.iter();
    let mut run = runs.next();
    let mut end = run.map_or(0, |r| r.text.len());
    let mut out = vec![];
    for word in words(&text[from..to.max(from)]) {
        let range = from + word.range.start..from + word.range.end;
        while end <= range.start {
            run = runs.next();
            match run {
                Some(r) => end += r.text.len(),
                None => return out,
            }
        }
        let Some(format) = run.map(|r| &r.format) else {
            return out;
        };
        let proof = format.proofing.as_deref();
        if format.hidden
            || format.generated_marker
            || format.object != 0
            || format.field.is_some()
            || format.change == Some(Change::Deletion)
            || proof.is_some_and(|p| p.off)
        {
            continue;
        }
        let tags = Tags {
            latin: proof.and_then(|p| p.latin.as_deref()),
            complex: proof.and_then(|p| p.complex.as_deref()),
        };
        if let Some(language) = Language::of(word.text, tags) {
            out.push((range, word.text.to_owned(), language))
        }
    }
    out
}

/// A wavy line of this width, in points.
fn wave(width: f32) -> String {
    let mut path = String::from("M 0 1.6");
    let mut x = 0.;
    let mut up = true;
    while x < width {
        let next = (x + 2.).min(width);
        path.push_str(&format!(
            " Q {:.1} {} {next:.1} 1.6",
            (x + next) / 2.,
            if up { "0.2" } else { "3" }
        ));
        x = next;
        up = !up;
    }
    path
}

impl EditorController {
    /// Check spelling or not, whatever the user chose.
    #[must_use]
    pub fn with_spelling(mut self, on: bool) -> Self {
        self.check_spelling(on);
        self
    }
    pub fn check_spelling(&mut self, on: bool) {
        self.spelling.off = Some(!on);
    }
    fn spelling_on(&mut self) -> bool {
        let settings = self.settings.as_deref();
        let off = self
            .spelling
            .off
            .get_or_insert_with(|| settings.is_some_and(crate::settings::spelling_off));
        !*off
    }
    fn own_words(&mut self) -> &mut HashSet<String> {
        let settings = self.settings.as_deref();
        self.spelling
            .own
            .get_or_insert_with(|| settings.map_or_else(HashSet::new, crate::settings::words))
    }

    /// Whether the word is spelled right, or is to be left alone.
    fn is_right(&self, word: &str, language: Language) -> bool {
        let spelling = &self.spelling;
        if has(&spelling.ignored, word) || spelling.own.as_ref().is_some_and(|own| has(own, word)) {
            return true;
        }
        let mut known = spelling.known.borrow_mut();
        let known = known.entry(language).or_default();
        if let Some(right) = known.get(word) {
            return *right;
        }
        if known.len() >= KEPT {
            known.clear()
        }
        let right = language.knows(word);
        known.insert(word.into(), right);
        right
    }

    /// Whether the word list can be asked. If not, it is read, and the window
    /// is told when that is done.
    fn is_ready(&mut self, language: Language, ui: &EditorWindow) -> bool {
        if language.is_loaded() {
            return true;
        }
        if !self.spelling.loading.contains(&language) {
            self.spelling.loading.push(language);
            let ui = ui.as_weak();
            // Without a thread there are no lines, and nothing else is lost.
            let _ = std::thread::Builder::new()
                .name("spelling".into())
                .spawn(move || {
                    language.load();
                    // The window may be closed meanwhile.
                    let _ = ui.upgrade_in_event_loop(|ui| {
                        ui.invoke_command("spelling-ready".into(), "".into())
                    });
                });
        }
        false
    }

    /// Put lines under the words on this page that may be wrong.
    pub(super) fn mark_spelling(&mut self, ui: &EditorWindow) {
        let marks = if self.view_only.is_none() && !self.restricted && self.spelling_on() {
            self.own_words();
            self.spelling_marks(ui)
        } else {
            vec![]
        };
        ui.set_spelling_marks(model(marks));
    }

    fn spelling_marks(&mut self, ui: &EditorWindow) -> Vec<SpellMark> {
        let page = self.shown();
        // The lines of a paragraph are one after the other.
        let mut parts: Vec<(ParagraphAt, Range<usize>, Vec<BodyLine>)> = vec![];
        for src in self.layout.page_lines(page) {
            let at = (src.block, src.cell.map(|(r, c, p, _)| (r, c, p)));
            let range = &self.line(src).line.range;
            match parts.last_mut().filter(|(last, ..)| *last == at) {
                Some((_, all, lines)) => {
                    *all = all.start.min(range.start)..all.end.max(range.end);
                    lines.push(*src)
                }
                None => parts.push((at, range.clone(), vec![*src])),
            }
        }
        let caret = self.cursor.range;
        let caret = (self.spelling.typing && caret.is_collapsed())
            .then_some(((caret.focus.block, self.cursor.cell), caret.focus.offset));
        let mut marks = vec![];
        for (at, range, lines) in parts {
            let Some(para) = paragraph_at(self.edit.document(), at) else {
                continue;
            };
            for (range, word, language) in checked(para, range) {
                let typed = caret == Some((at, range.end));
                if typed || !self.is_ready(language, ui) || self.is_right(&word, language) {
                    continue;
                }
                for src in &lines {
                    let l = self.line(src);
                    if l.line.range.start >= range.end || l.line.range.end <= range.start {
                        continue;
                    }
                    for span in l.line.selection(range.clone()) {
                        let w = span.end - span.start;
                        marks.push(SpellMark {
                            x: l.bounds.x + span.start,
                            y: l.bounds.y + l.bounds.h - 3.,
                            w,
                            wave: wave(w).into(),
                        });
                    }
                }
                if marks.len() >= MARKS {
                    return marks;
                }
            }
        }
        marks
    }

    /// The next word that may be wrong, from the caret on and then from the
    /// beginning.
    fn next_mistake(&self) -> Option<(ParagraphAt, Range<usize>, String, Language)> {
        let doc = self.edit.document();
        let here = (self.cursor.range.focus.block, self.cursor.cell);
        let offset = self.cursor.range.ordered().1.offset;
        let mut all: Vec<ParagraphAt> = vec![];
        for (i, block) in doc.blocks.iter().enumerate() {
            match block {
                Block::Paragraph(_) => all.push((i, None)),
                Block::Table(rows) => {
                    for (r, row) in rows.iter().enumerate() {
                        for (c, cell) in row.iter().enumerate() {
                            all.extend((0..cell.paragraphs.len()).map(|p| (i, Some((r, c, p)))))
                        }
                    }
                }
                _ => {}
            }
        }
        let first = all.iter().position(|at| *at == here).unwrap_or(0);
        let mistake = |at: ParagraphAt, within: Range<usize>| {
            let para = paragraph_at(doc, at)?;
            checked(para, within.clone())
                .into_iter()
                .filter(|(range, ..)| within.start <= range.start && range.start < within.end)
                .find(|(range, word, language)| {
                    !self.is_right(word, *language)
                        && self
                            .layout
                            .find_line_for_cursor(at.0, at.1, range.start)
                            .is_some()
                })
                .map(|(range, word, language)| (at, range, word, language))
        };
        mistake(here, offset..usize::MAX)
            .or_else(|| {
                let after = all[(first + 1).min(all.len())..].iter();
                let before = all[..first].iter();
                after
                    .chain(before)
                    .find_map(|at| mistake(*at, 0..usize::MAX))
            })
            .or_else(|| mistake(here, 0..offset))
    }

    /// Select the word and show what may have been meant.
    fn open_card(
        &mut self,
        (at, range, word, language): (ParagraphAt, Range<usize>, String, Language),
        walk: bool,
    ) -> Result<()> {
        let (page, line) = self
            .layout
            .find_line_for_cursor(at.0, at.1, range.start)
            .ok_or(FIXED_WORD)?;
        self.go(page, line, range.start, None, false)?;
        self.cursor.range =
            DocRange::new(DocPos::new(at.0, range.start), DocPos::new(at.0, range.end));
        self.cursor.visual = None;
        let own = self
            .spelling
            .own
            .as_ref()
            .is_some_and(|own| has(own, &word));
        let place = TextMatch {
            at,
            start: range.start,
            end: range.end,
        };
        let words = if own || !self.edit.can_replace(&place) {
            vec![]
        } else {
            language.suggest(&word, MOST)
        };
        self.spelling.card = Some(Card {
            at,
            range,
            word,
            words,
            own,
            walk,
            revision: self.edit.revision(),
        });
        Ok(())
    }

    fn walk(&mut self) -> Result<()> {
        self.spelling.card = None;
        match self.next_mistake() {
            Some(found) => self.open_card(found, true),
            None => {
                self.hint = Some(NO_MISTAKES);
                let end = self.cursor.range.ordered().1;
                self.caret_at(end);
                Ok(())
            }
        }
    }

    /// The word at the caret, if there is something to say about it.
    fn word_here(&self) -> Option<(ParagraphAt, Range<usize>, String, Language)> {
        let pos = self.cursor.range.focus;
        let at = (pos.block, self.cursor.cell);
        let para = paragraph_at(self.edit.document(), at)?;
        checked(para, pos.offset..pos.offset)
            .into_iter()
            .filter(|(range, ..)| range.start <= pos.offset && pos.offset <= range.end)
            .find(|(_, word, language)| {
                let own = self.spelling.own.as_ref();
                own.is_some_and(|own| has(own, word)) || !self.is_right(word, *language)
            })
            .map(|(range, word, language)| (at, range, word, language))
    }

    /// Take the word the user chose.
    fn use_word(&mut self, arg: &str) -> Result<()> {
        let card = self.valid_card().cloned().ok_or(FIXED_WORD)?;
        let index = arg.parse::<usize>().map_err(|_| FIXED_WORD)?;
        let word = card.words.get(index).ok_or(FIXED_WORD)?;
        let place = TextMatch {
            at: card.at,
            start: card.range.start,
            end: card.range.end,
        };
        let done = self.edit.replace_matches(&[place], |_| word.clone())?;
        let (_, range) = done.first().ok_or(FIXED_WORD)?;
        self.caret_at(DocPos::new(card.at.0, range.end));
        self.spelling.card = None;
        Ok(())
    }

    /// The card, while the word it is about is there and selected.
    fn valid_card(&self) -> Option<&Card> {
        let (start, end) = self.cursor.range.ordered();
        self.spelling.card.as_ref().filter(|card| {
            card.revision == self.edit.revision()
                && self.viewed.is_none()
                && (start.block, self.cursor.cell) == card.at
                && start.block == end.block
                && (start.offset..end.offset) == card.range
        })
    }

    /// What the window shows of the card.
    pub(super) fn spelling_state(&mut self) -> SpellingState {
        let Some(card) = self.valid_card() else {
            self.spelling.card = None;
            return SpellingState::default();
        };
        let page = self.shown();
        let mut spans = self
            .layout
            .page_lines(page)
            .iter()
            .filter(|s| (s.block, s.cell.map(|(r, c, p, _)| (r, c, p))) == card.at)
            .flat_map(|s| {
                let bounds = self.line(s).bounds;
                let spans = self.line(s).line.selection(card.range.clone());
                spans.into_iter().map(move |span| (bounds, span))
            });
        let Some((bounds, span)) = spans.next() else {
            return SpellingState::default();
        };
        SpellingState {
            shown: true,
            word: card.word.as_str().into(),
            words: model(card.words.iter().map(|w| w.as_str().into()).collect()),
            own: card.own,
            x: bounds.x + span.start,
            y: bounds.y,
            w: span.end - span.start,
            h: bounds.h,
        }
    }

    fn remember(&mut self, word: &str, keep: bool) -> Result<()> {
        let word = plain(word);
        let own = self.own_words();
        if keep {
            own.insert(word.clone());
        } else {
            own.retain(|w| *w != word && *w != word.to_lowercase());
        }
        let folder = self.settings.as_deref();
        let folder = folder.ok_or(crate::settings::WORDS_NOT_KEPT)?;
        // Another window may have added words since.
        self.spelling.own = Some(crate::settings::keep_word(folder, &word, keep)?);
        Ok(())
    }

    /// The commands about spelling. Gives nothing for the others.
    pub(super) fn spelling_command(
        &mut self,
        ui: &EditorWindow,
        cmd: &str,
        arg: &str,
    ) -> Option<Result<()>> {
        self.spelling.typing = matches!(cmd, "text" | "commit" | "backspace" | "delete");
        if !cmd.starts_with("spelling") {
            return None;
        }
        self.hint = None;
        self.own_words();
        let word = self.valid_card().map(|c| (c.word.clone(), c.walk));
        Some(match cmd {
            "spelling" => {
                let off = self.spelling_on();
                self.spelling.off = Some(off);
                self.spelling.card = None;
                match self.settings.as_deref() {
                    Some(folder) => crate::settings::set_spelling_off(folder, off),
                    None => Ok(()),
                }
            }
            "spelling-next" => match self.view_only {
                Some(reason) => Err(reason),
                None if self.restricted => Err(RESTRICTED),
                None => self.walk(),
            },
            "spelling-at" | "spelling-here" => {
                if self.view_only.is_some() || self.restricted {
                    return Some(Ok(()));
                }
                let before = self.cursor;
                if cmd == "spelling-at" {
                    let mut parts = arg.split(' ').map(str::parse::<f32>);
                    let mut part = || parts.next().and_then(std::result::Result::ok);
                    let hit = part()
                        .zip(part())
                        .ok_or("invalid location")
                        .and_then(|(x, y)| self.hit(x, y, false));
                    if let Err(error) = hit {
                        return Some(Err(error));
                    }
                }
                match self.word_here() {
                    Some(found) => self.open_card(found, false),
                    None => {
                        // Nothing to say: what was selected stays selected.
                        self.cursor = before;
                        Ok(())
                    }
                }
            }
            "spelling-use" => {
                let walk = word.is_some_and(|(_, walk)| walk);
                let done = self.transact(|e| e.use_word(arg));
                if done.is_ok() && walk {
                    self.walk()
                } else {
                    done
                }
            }
            "spelling-ignore" | "spelling-add" | "spelling-forget" => {
                let Some((word, walk)) = word else {
                    return Some(Ok(()));
                };
                let done = match cmd {
                    "spelling-ignore" => {
                        self.spelling.ignored.insert(plain(&word));
                        Ok(())
                    }
                    _ => self.remember(&word, cmd == "spelling-add"),
                };
                self.spelling.card = None;
                let end = self.cursor.range.ordered().1;
                self.caret_at(end);
                if done.is_ok() && walk {
                    self.walk()
                } else {
                    done
                }
            }
            "spelling-close" => {
                self.spelling.card = None;
                Ok(())
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nosos_core::{Paragraph, Proofing, Run};
    use slint::{
        platform::{Key, WindowEvent},
        ComponentHandle, Model,
    };

    type Editor = Rc<RefCell<EditorController>>;

    fn run(text: &str, latin: Option<&str>, off: bool) -> Run {
        let format = Format {
            proofing: Some(Arc::new(Proofing {
                latin: latin.map(Into::into),
                complex: None,
                off,
            })),
            ..Default::default()
        };
        Run {
            text: text.into(),
            format,
            picture: None,
        }
    }
    fn paragraph(runs: Vec<Run>) -> Block {
        Block::Paragraph(Box::new(Paragraph {
            runs,
            format: Default::default(),
        }))
    }
    fn plain_text(text: &str) -> Block {
        paragraph(vec![run(text, None, false)])
    }
    /// A window with these paragraphs, and an empty folder for its settings.
    fn show(blocks: Vec<Block>, folder: &Path) -> (EditorWindow, Editor) {
        thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if !READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop()
        }
        Language::Arabic.load();
        Language::English.load();
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks = blocks;
        let bytes = nosos_core::write::write_docx(&doc).unwrap();
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let edit = EditSession::open(&bytes).unwrap();
        let mut controller = EditorController::new(edit, None).unwrap();
        controller.settings = Some(folder.to_owned());
        let controller = controller.attach(&ui);
        ui.show().unwrap();
        ui.invoke_focus_editor();
        (ui, controller)
    }
    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("nosos-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }
    fn key(ui: &EditorWindow, key: impl Into<SharedString>) {
        let text = key.into();
        for event in [
            WindowEvent::KeyPressed { text: text.clone() },
            WindowEvent::KeyReleased { text },
        ] {
            ui.window().dispatch_event(event)
        }
    }
    fn text(editor: &Editor, block: usize) -> String {
        editor.borrow().edit.paragraph_text(block).unwrap()
    }
    fn lines(ui: &EditorWindow) -> usize {
        ui.get_spelling_marks().row_count()
    }

    #[test]
    fn each_text_is_checked_in_its_own_language() {
        let folder = folder("languages");
        let (ui, editor) = show(
            vec![
                paragraph(vec![
                    run("The colour and ", Some("en-US"), false),
                    run("the colour, ", Some("en-GB"), false),
                    run("la couleur ", Some("fr-FR"), false),
                    run("teh kode ", Some("en-US"), true),
                    run("كتاب ومدرصة", Some("en-US"), false),
                ]),
                plain_text("Nothing wrong here."),
            ],
            &folder,
        );
        let doc = editor.borrow().edit.document().clone();
        let para = paragraph_at(&doc, (0, None)).unwrap();
        let wrong: Vec<String> = checked(para, 0..usize::MAX)
            .into_iter()
            .filter(|(_, word, language)| !language.knows(word))
            .map(|(_, word, _)| word)
            .collect();
        // In American English, and in Arabic.
        assert_eq!(wrong, ["colour", "ومدرصة"]);
        assert_eq!(lines(&ui), 2);
        ui.invoke_dispatch("spelling".into(), "".into());
        assert_eq!(lines(&ui), 0);
        // The choice is kept for the next window.
        let (next, _editor) = show(vec![plain_text("teh")], &folder);
        assert_eq!(lines(&next), 0);
        next.invoke_dispatch("spelling".into(), "".into());
        assert_eq!(lines(&next), 1);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_word_is_put_right_by_keyboard() {
        let folder = folder("keyboard");
        let (ui, editor) = show(
            vec![
                plain_text("We recieve it. Fine words."),
                plain_text("الكتاب في المدرصة"),
            ],
            &folder,
        );
        assert_eq!(lines(&ui), 2);
        key(&ui, Key::F7);
        let card = ui.get_spelling();
        assert!(card.shown && !card.own, "{}", ui.get_notice());
        assert_eq!(card.word, "recieve");
        assert_eq!(card.words.row_data(0).unwrap(), "receive");
        key(&ui, Key::Return);
        assert_eq!(text(&editor, 0), "We receive it. Fine words.");
        // The next one follows.
        let card = ui.get_spelling();
        assert!(card.shown);
        assert_eq!(card.word, "المدرصة");
        let at = card.words.iter().position(|w| w == "المدرسة").unwrap();
        for _ in 0..at {
            key(&ui, Key::DownArrow);
        }
        key(&ui, Key::Return);
        assert_eq!(text(&editor, 1), "الكتاب في المدرسة");
        assert!(!ui.get_spelling().shown);
        assert_eq!(
            ui.get_notice(),
            "There are no more words to check for spelling."
        );
        assert_eq!(lines(&ui), 0);
        // Each is a step of its own.
        ui.invoke_dispatch("undo".into(), "".into());
        assert_eq!(text(&editor, 1), "الكتاب في المدرصة");
        assert_eq!(text(&editor, 0), "We receive it. Fine words.");
        assert_eq!(lines(&ui), 1);

        // At the caret, and closed again: nothing changes.
        ui.invoke_select_offsets(0, 0);
        ui.invoke_command("spelling-here".into(), "".into());
        assert!(!ui.get_spelling().shown);
        key(&ui, Key::F7);
        assert!(ui.get_spelling().shown);
        key(&ui, Key::Escape);
        assert!(!ui.get_spelling().shown);
        assert_eq!(text(&editor, 1), "الكتاب في المدرصة");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn words_are_ignored_or_kept_in_the_dictionary() {
        let folder = folder("dictionary");
        let blocks = || vec![plain_text("Zalthar wrote Fooble and Zalthar.")];
        let (ui, editor) = show(blocks(), &folder);
        assert_eq!(lines(&ui), 3);
        ui.invoke_dispatch("spelling-next".into(), "".into());
        ui.invoke_dispatch("spelling-add".into(), "".into());
        assert_eq!(ui.get_notice(), "");
        assert_eq!(lines(&ui), 1);
        // It went on to the next word.
        assert_eq!(ui.get_spelling().word, "Fooble");
        ui.invoke_dispatch("spelling-ignore".into(), "".into());
        assert_eq!(lines(&ui), 0);
        assert!(!editor.borrow().edit.is_dirty());

        // Another document knows the one that was kept.
        let (ui, _editor) = show(blocks(), &folder);
        assert_eq!(lines(&ui), 1);
        ui.invoke_select_offsets(3, 3);
        ui.invoke_dispatch("spelling-here".into(), "".into());
        let card = ui.get_spelling();
        assert!(card.shown && card.own);
        ui.invoke_dispatch("spelling-forget".into(), "".into());
        assert_eq!(lines(&ui), 3);
        assert!(crate::settings::words(&folder).is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_word_being_typed_is_left_alone() {
        let folder = folder("typing");
        let (ui, _editor) = show(vec![plain_text("")], &folder);
        for letter in ["r", "e", "c", "i"] {
            ui.invoke_dispatch("text".into(), letter.into());
            assert_eq!(lines(&ui), 0);
        }
        ui.invoke_dispatch("text".into(), " ".into());
        assert_eq!(lines(&ui), 1);
        // A right click on it offers words; on nothing, it does nothing.
        let mark = ui.get_spelling_marks().row_data(0).unwrap();
        ui.invoke_dispatch(
            "spelling-at".into(),
            format!("{} {}", mark.x + 3., mark.y - 4.).into(),
        );
        assert!(ui.get_spelling().shown);
        // Typing goes on in the text, and the card goes.
        ui.invoke_dispatch("text".into(), "x".into());
        assert!(!ui.get_spelling().shown);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A page is checked again on each key, so this has to be nothing.
    #[test]
    fn typing_does_not_wait_for_the_spelling() {
        let folder = folder("speed");
        let words = "الأنوال قديمة والورشة جديدة. The looms are old and teh mill is new. ";
        let (ui, editor) = show(vec![plain_text(&words.repeat(60)); 1], &folder);
        let mut editor = editor.borrow_mut();
        editor.mark_spelling(&ui);
        let start = std::time::Instant::now();
        for _ in 0..20 {
            editor.mark_spelling(&ui);
        }
        let each = start.elapsed() / 20;
        println!("a page of spelling: {each:?}");
        assert!(each.as_millis() < 30, "{each:?}");
        drop(editor);
        let _ = std::fs::remove_dir_all(folder);
    }
}
