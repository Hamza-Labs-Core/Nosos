// SPDX-License-Identifier: MPL-2.0
//! Spelling: the lines under words that may be wrong, and the card with what
//! may have been meant.
//!
//! Only the page on screen is checked, and what is known of a word is kept, so
//! typing does not wait. The word lists are read on a thread of their own.
use super::*;
use crate::{
    settings::{
        dictionary_word as plain, keep_both, WordChange, WORDS_DENIED, WORDS_FULL, WORDS_IN_USE,
        WORDS_NOT_KEPT,
    },
    SpellMark, SpellingState,
};
use nosos_core::{
    edit::{ParagraphAt, TextMatch},
    Change, SymbolFont,
};
use nosos_spell::{proofing_words, Language, Tags};
use std::{
    collections::HashSet,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Nothing more to put right.
pub(super) const NO_MISTAKES: &str = "no misspelled words";
/// The word cannot be changed where it is.
pub(super) const FIXED_WORD: &str = "this word cannot be changed";

/// The same, in a header or footer: the text of the document was not checked.
pub(super) const NO_MISTAKES_IN_MARGIN: &str = "no misspelled words in the header or footer";
/// A long document is being looked through.
pub(super) const SEARCHING: &str = "the spelling is being checked";

/// How long the window may wait for the next word.
const AT_ONCE: Duration = Duration::from_millis(20);
/// How long the window waits for another one that writes the dictionary, and
/// how long when it closes.
const TURN: Duration = Duration::from_millis(500);
const LAST_TURN: Duration = Duration::from_secs(2);
/// How often in a row Windows may refuse the dictionary, at the tries from time
/// to time, before it is no longer taken for one that another program holds.
const DENIALS: u32 = 6;
/// Words a search gives, as some may be on no page.
const CHOICES: usize = 50;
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
    /// They are being looked for, by the question with this number.
    waits: Option<u64>,
    /// It is in the user's own dictionary.
    own: bool,
    /// The next word follows when this one is done.
    walk: bool,
    revision: u64,
}

/// A word that may be wrong, and where it is.
type Mistake = (ParagraphAt, Range<usize>, String, Language);
enum Answer {
    Words(Vec<String>),
    Found(Vec<Mistake>),
}

/// The search for the next word that may be wrong, from a place on and then
/// from the beginning.
struct Search {
    here: ParagraphAt,
    offset: usize,
    /// Words that are right for the user.
    leave: [HashSet<String>; 2],
}
impl Search {
    /// The first `most` words that may be wrong, or fewer when `stop` says so
    /// before a word is looked up.
    fn run(
        &self,
        doc: &Document,
        most: usize,
        mut stop: impl FnMut(Language) -> bool,
    ) -> Vec<Mistake> {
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
        let first = all.iter().position(|at| *at == self.here).unwrap_or(0);
        let after = all[(first + 1).min(all.len())..].iter();
        let rest = after.chain(&all[..first]).map(|at| (*at, 0..usize::MAX));
        let start = [(self.here, self.offset..usize::MAX)];
        let end = [(self.here, 0..self.offset)];
        let mut known: HashMap<(Language, String), bool> = HashMap::new();
        let mut out = vec![];
        for (at, within) in start.into_iter().chain(rest).chain(end) {
            let Some(para) = paragraph_at(doc, at) else {
                continue;
            };
            for (range, word, language) in checked(para, within.clone()) {
                if !within.contains(&range.start) || self.leave.iter().any(|own| has(own, &word)) {
                    continue;
                }
                if stop(language) {
                    return out;
                }
                if known.len() >= KEPT {
                    known.clear()
                }
                let right = known.entry((language, word.clone()));
                if *right.or_insert_with(|| language.knows(&word)) {
                    continue;
                }
                out.push((at, range, word, language));
                if out.len() >= most {
                    return out;
                }
            }
        }
        out
    }
}

#[derive(Default)]
pub(super) struct Spelling {
    off: Option<bool>,
    local: Option<std::path::PathBuf>,
    shared: Option<std::path::PathBuf>,
    /// The user's own dictionary, once it was read.
    own: Option<HashSet<String>>,
    /// Words to add to it, or to take out, that could not be kept because it
    /// was in use. They are tried again.
    waiting: Vec<WordChange>,
    /// The user was told that they are not kept yet.
    told: bool,
    /// How often in a row Windows refused it at the tries from time to time.
    denied: u32,
    /// Words to leave alone in this document.
    ignored: HashSet<String>,
    known: RefCell<HashMap<Language, HashMap<Box<str>, bool>>>,
    /// Word lists that are being read.
    loading: Vec<Language>,
    card: Option<Card>,
    /// What other threads found, by the number of the question.
    answers: Arc<Mutex<Vec<(u64, Answer)>>>,
    asked: u64,
    /// The search under way, with the revision and the caret it is for.
    search: Option<(u64, u64, DocRange)>,
    /// The caret is behind letters that were just typed: the word may go on.
    pub typing: bool,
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
    tagged(para, within, false)
}

pub(super) fn tagged(
    para: &Paragraph,
    within: Range<usize>,
    include_short: bool,
) -> Vec<(Range<usize>, String, Language)> {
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
    let part = &text[from..to.max(from)];
    for word in proofing_words(part, include_short) {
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
            // Signs, written with letters.
            || SymbolFont::named(&format.font).is_some()
        {
            continue;
        }
        let tags = Tags {
            latin: proof.and_then(|p| p.latin.as_deref()),
            complex: proof.and_then(|p| p.complex.as_deref()),
        };
        if let Some(language) = Language::of(word.text, tags) {
            // Where the word may be divided is not part of it.
            out.push((range, word.text.replace('\u{ad}', ""), language))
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
    /// Only the desktop application opts into the user's dictionary.
    /// Embedders and headless test windows start with an in-memory list.
    #[must_use]
    pub fn with_user_dictionary(mut self) -> Self {
        self.spelling.local = self.settings.clone();
        self.spelling.shared = crate::settings::shared_dictionary();
        self
    }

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
        let local = self.spelling.local.as_deref();
        let shared = self.spelling.shared.as_deref();
        self.spelling.own.get_or_insert_with(|| {
            local.map_or_else(HashSet::new, |folder| {
                crate::settings::both_words(folder, shared)
            })
        })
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
        let marks = if self.checks_spelling() {
            self.spelling_marks(ui, self.shown())
        } else {
            vec![]
        };
        ui.set_spelling_marks(model(marks));
        // The other pages follow once the user rests.
        self.flow.changed();
        ui.set_drawing(true);
    }

    /// Whether words that may be wrong are underlined in this document.
    pub(super) fn checks_spelling(&mut self) -> bool {
        let checks = self.view_only.is_none() && !self.restricted && self.spelling_on();
        if checks {
            self.own_words();
        }
        checks
    }

    pub(super) fn spelling_marks(&mut self, ui: &EditorWindow, page: usize) -> Vec<SpellMark> {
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
                            y: l.baseline() + 1.,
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

    /// Look for the next word that may be wrong, and open the card on it. A
    /// long document is looked through on a thread of its own.
    fn walk(&mut self, ui: &EditorWindow) -> Result<()> {
        self.spelling.card = None;
        let own = self.spelling.own.clone().unwrap_or_default();
        let search = Search {
            here: (self.cursor.range.focus.block, self.cursor.cell),
            offset: self.cursor.range.ordered().1.offset,
            leave: [own, self.spelling.ignored.clone()],
        };
        let until = Instant::now() + AT_ONCE;
        let mut late = false;
        let found = search.run(self.edit.document(), CHOICES, |language| {
            late |= !language.is_loaded() || Instant::now() > until;
            late
        });
        if !late {
            return self.searched(ui, found);
        }
        let doc = self.edit.document().clone();
        self.spelling.search = self
            .ask(ui, "spelling-found", move || {
                Answer::Found(search.run(&doc, CHOICES, |_| false))
            })
            .map(|id| (id, self.edit.revision(), self.cursor.range));
        self.hint = Some(SEARCHING);
        Ok(())
    }

    /// Show the first of these words that is on a page.
    fn searched(&mut self, ui: &EditorWindow, found: Vec<Mistake>) -> Result<()> {
        let shown = |(at, range, ..): &Mistake| {
            let line = self.layout.find_line_for_cursor(at.0, at.1, range.start);
            line.is_some()
        };
        if let Some(mistake) = found.into_iter().find(shown) {
            return self.open_card(ui, mistake, true);
        }
        self.hint = Some(if self.in_margin() {
            NO_MISTAKES_IN_MARGIN
        } else {
            NO_MISTAKES
        });
        let end = self.cursor.range.ordered().1;
        self.caret_at(end);
        Ok(())
    }

    /// Do this on a thread of its own. The window is told with `command` when
    /// there is an answer, which has the number given here.
    fn ask(
        &mut self,
        ui: &EditorWindow,
        command: &'static str,
        work: impl FnOnce() -> Answer + Send + 'static,
    ) -> Option<u64> {
        self.spelling.asked += 1;
        let id = self.spelling.asked;
        let answers = Arc::downgrade(&self.spelling.answers);
        let ui = ui.as_weak();
        let work = move || {
            let answer = work();
            // The window may be closed meanwhile.
            let Some(answers) = answers.upgrade() else {
                return;
            };
            if let Ok(mut answers) = answers.lock() {
                answers.push((id, answer))
            }
            let _ = ui.upgrade_in_event_loop(move |ui| {
                if command == "spelling-found" {
                    // The card takes the keyboard.
                    ui.invoke_dispatch(command.into(), "".into())
                } else {
                    ui.invoke_command(command.into(), "".into())
                }
            });
        };
        let thread = std::thread::Builder::new().name("spelling".into());
        thread.spawn(work).ok().map(|_| id)
    }

    /// Take what other threads found. Gives the words of a search that is
    /// still wanted: nothing was typed and the caret is where it was.
    pub(super) fn take_answers(&mut self) -> Option<Vec<Mistake>> {
        let answers = match self.spelling.answers.lock() {
            Ok(mut answers) => std::mem::take(&mut *answers),
            Err(_) => return None,
        };
        let mut found = None;
        for (id, answer) in answers {
            match answer {
                Answer::Words(words) => {
                    let card = self.spelling.card.as_mut();
                    if let Some(card) = card.filter(|card| card.waits == Some(id)) {
                        card.words = words;
                        card.waits = None
                    }
                }
                Answer::Found(words) => {
                    let now = (id, self.edit.revision(), self.cursor.range);
                    let search = self.spelling.search.take_if(|search| search.0 == id);
                    if search == Some(now) {
                        found = Some(words)
                    }
                }
            }
        }
        found
    }

    /// Select the word and show what may have been meant.
    fn open_card(
        &mut self,
        ui: &EditorWindow,
        (at, range, word, language): Mistake,
        walk: bool,
    ) -> Result<()> {
        let (page, line) = self
            .layout
            .find_line_for_cursor(at.0, at.1, range.start)
            .ok_or(FIXED_WORD)?;
        self.go(page, line, range.start, None, false)?;
        self.cursor.range =
            DocRange::new(DocPos::new(at.0, range.start), DocPos::new(at.0, range.end));
        self.cursor.forget();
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
        // Looking through the whole list takes a moment.
        let waits = if own || !self.edit.can_replace(&place) {
            None
        } else {
            let word = word.clone();
            self.ask(ui, "spelling-words", move || {
                Answer::Words(language.suggest(&word, MOST))
            })
        };
        self.spelling.card = Some(Card {
            at,
            range,
            word,
            words: vec![],
            waits,
            own,
            walk,
            revision: self.edit.revision(),
        });
        Ok(())
    }

    /// The word at the caret, if there is something to say about it.
    fn word_here(&self) -> Option<Mistake> {
        let pos = self.cursor.range.focus;
        let at = (pos.block, self.cursor.cell);
        let para = paragraph_at(self.edit.document(), at)?;
        checked(para, pos.offset..pos.offset)
            .into_iter()
            .filter(|(range, ..)| range.start <= pos.offset && pos.offset <= range.end)
            .find(|(_, word, language)| {
                let own = self.spelling.own.as_ref();
                own.is_some_and(|own| has(own, word))
                    // One that is not read yet has nothing to say.
                    || language.is_loaded() && !self.is_right(word, *language)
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
            waiting: card.waits.is_some(),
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
        // Taking a word out takes out its small letters too.
        let small = word.to_lowercase();
        let waiting = &mut self.spelling.waiting;
        waiting.retain(|w| w.word != word && (keep || w.word != small));
        waiting.push(WordChange::now(word, keep));
        match self.keep_waiting(TURN) {
            // It holds here, and is kept a little later.
            Err(WORDS_IN_USE) => Ok(()),
            done => done,
        }
    }

    /// Keep the words that wait for it in the user's dictionary. It waits this
    /// long for another window or program, and tries once when that is nothing.
    /// After [`WORDS_IN_USE`] they go on waiting.
    pub(crate) fn keep_waiting(&mut self, patience: Duration) -> Result<()> {
        if self.spelling.waiting.is_empty() {
            return Ok(());
        }
        let kept = match self.spelling.local.as_deref() {
            Some(folder) => keep_both(
                folder,
                self.spelling.shared.as_deref(),
                &self.spelling.waiting,
                patience,
            ),
            None => Err(WORDS_NOT_KEPT),
        };
        match kept {
            Err(WORDS_DENIED) if self.spelling.denied < DENIALS => return Err(WORDS_IN_USE),
            Err(WORDS_IN_USE) => {
                self.spelling.denied = 0;
                return Err(WORDS_IN_USE);
            }
            _ => {}
        }
        self.spelling.waiting.clear();
        self.spelling.told = false;
        self.spelling.denied = 0;
        let kept = kept.map_err(|e| if e == WORDS_DENIED { WORDS_NOT_KEPT } else { e })?;
        // Another window may have added words since.
        self.spelling.own = Some(kept.words);
        if kept.full {
            Err(WORDS_FULL)
        } else {
            Ok(())
        }
    }
    /// The same from time to time. Gives what to tell the user: once, when the
    /// dictionary is still in use.
    pub(super) fn words_later(&mut self) -> Option<&'static str> {
        if self.spelling.waiting.is_empty() {
            return None;
        }
        // Only these are far enough apart to tell: words can be added quickly.
        self.spelling.denied += 1;
        match self.keep_waiting(Duration::ZERO) {
            Err(WORDS_IN_USE) if self.spelling.told => None,
            Err(WORDS_IN_USE) => {
                self.spelling.told = true;
                Some(WORDS_IN_USE)
            }
            done => done.err(),
        }
    }
    /// The same as the window closes.
    pub(super) fn last_words(&mut self) {
        if let Err(error) = self.keep_waiting(LAST_TURN) {
            tracing::warn!("words were not added to the dictionary: {error}")
        }
    }

    /// The spelling of the next document in this window. The words that wait
    /// for the dictionary are the user's, not the document's.
    pub(super) fn spelling_goes_on(&mut self, next: Spelling) -> Spelling {
        let now = std::mem::take(&mut self.spelling);
        Spelling {
            local: now.local,
            shared: now.shared,
            own: now.own,
            waiting: now.waiting,
            told: now.told,
            denied: now.denied,
            ..next
        }
    }

    /// The commands about spelling. Gives nothing for the others.
    pub(super) fn spelling_command(
        &mut self,
        ui: &EditorWindow,
        cmd: &str,
        arg: &str,
    ) -> Option<Result<()>> {
        if cmd == "spelling-found" {
            let found = self.take_answers();
            if self.spelling.search.is_none() && self.hint == Some(SEARCHING) {
                self.hint = None
            }
            let Some(found) = found else {
                return Some(Ok(()));
            };
            // Another question is open by now.
            return Some(if ui.get_dialog().is_empty() {
                self.searched(ui, found)
            } else {
                Ok(())
            });
        }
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
                None => self.walk(ui),
            },
            "spelling-at" | "spelling-here" => {
                if self.view_only.is_some() || self.restricted {
                    return Some(Ok(()));
                }
                let before = self.cursor;
                if cmd == "spelling-at" {
                    let mut parts = arg.split(' ').map(str::parse::<f32>);
                    let mut part = || parts.next().and_then(std::result::Result::ok);
                    let point = part().zip(part());
                    // The page the point is on follows, when it may be another.
                    let page = part().map_or_else(|| self.page_shown(), |page| page as usize);
                    if self.page_of(page).is_none() {
                        return Some(Ok(()));
                    }
                    let hit = point
                        .ok_or("invalid location")
                        .and_then(|(x, y)| self.hit(page, x, y, false));
                    if let Err(error) = hit {
                        return Some(Err(error));
                    }
                }
                match self.word_here() {
                    Some(found) => self.open_card(ui, found, false),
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
                    self.walk(ui)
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
                    self.walk(ui)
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
                east_asia: None,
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
        controller.spelling.local = Some(folder.to_owned());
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
    /// Wait for what is looked for on another thread. These tests have no event
    /// loop that would tell of it.
    fn settle(ui: &EditorWindow) {
        for _ in 0..4_000 {
            if ui.get_notice() == "Looking for the next word…" {
                ui.invoke_dispatch("spelling-found".into(), "".into())
            } else if ui.get_spelling().waiting {
                ui.invoke_command("spelling-words".into(), "".into())
            } else {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer")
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
        // The card is there at once, and nothing is chosen until it has words.
        if ui.get_spelling().waiting {
            key(&ui, Key::Return);
            assert!(ui.get_spelling().shown);
        }
        settle(&ui);
        let card = ui.get_spelling();
        assert!(card.shown && !card.own, "{}", ui.get_notice());
        assert_eq!(card.word, "recieve");
        assert_eq!(card.words.row_data(0).unwrap(), "receive");
        key(&ui, Key::Return);
        assert_eq!(text(&editor, 0), "We receive it. Fine words.");
        // The next one follows.
        settle(&ui);
        let card = ui.get_spelling();
        assert!(card.shown);
        assert_eq!(card.word, "المدرصة");
        let at = card.words.iter().position(|w| w == "المدرسة").unwrap();
        for _ in 0..at {
            key(&ui, Key::DownArrow);
        }
        key(&ui, Key::Return);
        settle(&ui);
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
        settle(&ui);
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
        settle(&ui);
        ui.invoke_dispatch("spelling-add".into(), "".into());
        settle(&ui);
        assert_eq!(ui.get_notice(), "");
        assert_eq!(lines(&ui), 1);
        // It went on to the next word.
        assert_eq!(ui.get_spelling().word, "Fooble");
        ui.invoke_dispatch("spelling-ignore".into(), "".into());
        settle(&ui);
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

    /// F7 looks through the header when one is open, and says that it was not
    /// the document.
    #[test]
    fn an_open_header_is_checked_alone() {
        let folder = folder("margin");
        let (ui, _editor) = show(vec![plain_text("Teh text.")], &folder);
        ui.invoke_dispatch("header".into(), "".into());
        assert!(ui.get_margin().shown, "{}", ui.get_notice());
        for letter in "Fine words".chars() {
            ui.invoke_dispatch("text".into(), letter.to_string().into());
        }
        ui.invoke_dispatch("spelling-next".into(), "".into());
        settle(&ui);
        assert!(!ui.get_spelling().shown);
        let notice = ui.get_notice();
        assert!(notice.contains("Only this header"), "{notice}");
        ui.invoke_dispatch("margin-close".into(), "".into());
        ui.invoke_dispatch("spelling-next".into(), "".into());
        settle(&ui);
        assert_eq!(ui.get_spelling().word, "Teh");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_long_document_is_searched_like_a_short_one() {
        let doc = |texts: &[&str]| Document {
            blocks: texts.iter().map(|t| plain_text(t)).collect(),
            ..Default::default()
        };
        Language::Arabic.load();
        Language::English.load();
        let doc = doc(&["Teh first", "a recieve and a recieve", "المدرصة"]);
        let search = |here, offset, own: &str| Search {
            here: (here, None),
            offset,
            leave: [HashSet::from([own.to_owned()]), HashSet::new()],
        };
        let words = |search: Search, most| -> Vec<(usize, String)> {
            let found = search.run(&doc, most, |_| false);
            found.into_iter().map(|(at, _, w, _)| (at.0, w)).collect()
        };
        let own = |list: &[(usize, &str)]| -> Vec<(usize, String)> {
            list.iter().map(|(i, w)| (*i, w.to_string())).collect()
        };
        assert_eq!(
            words(search(1, 9, ""), 50),
            own(&[(1, "recieve"), (2, "المدرصة"), (0, "Teh"), (1, "recieve")])
        );
        assert_eq!(words(search(0, 0, "teh"), 1), own(&[(1, "recieve")]));
        assert!(search(0, 0, "").run(&doc, 50, |_| true).is_empty());
    }

    /// Two windows that add words at the same moment.
    #[test]
    fn no_word_is_lost_between_windows() {
        let folder = folder("together");
        std::thread::scope(|scope| {
            for window in 0..4 {
                let folder = &folder;
                scope.spawn(move || {
                    for i in 0..10 {
                        let word = format!("word{window}x{i}");
                        // A slow disk is not what this is about.
                        let patience = Duration::from_secs(60);
                        let word = WordChange::now(word, true);
                        crate::settings::keep_words(folder, &[word], patience).unwrap();
                    }
                });
            }
        });
        assert_eq!(crate::settings::words(&folder).len(), 40);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A word that comes while another window has its turn is right here at
    /// once, and is in the dictionary when that window is done.
    #[test]
    fn a_word_waits_for_another_window() {
        let folder = folder("waits");
        let (ui, editor) = show(vec![plain_text("Zalthar wrote.")], &folder);
        assert_eq!(lines(&ui), 1);
        std::fs::create_dir_all(&folder).unwrap();
        let other = std::fs::File::create(folder.join("words.lock")).unwrap();
        other.lock().unwrap();
        ui.invoke_dispatch("spelling-next".into(), "".into());
        settle(&ui);
        ui.invoke_dispatch("spelling-add".into(), "".into());
        settle(&ui);
        assert_eq!(lines(&ui), 0);
        assert!(crate::settings::words(&folder).is_empty());
        // The user is told when it takes longer, but only once.
        assert_eq!(editor.borrow_mut().words_later(), Some(WORDS_IN_USE));
        assert_eq!(editor.borrow_mut().words_later(), None);
        // The other one has added a word of its own.
        std::fs::write(folder.join("words.txt"), "Fooble\n").unwrap();
        drop(other);
        editor.borrow_mut().closed();
        let kept = crate::settings::words(&folder);
        assert_eq!(kept, HashSet::from(["Fooble", "Zalthar"].map(String::from)));
        assert!(editor.borrow().spelling.waiting.is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// The session of the computer ends while another window has the
    /// dictionary. The work is what counts: its copy does not wait for a word.
    #[test]
    fn the_end_of_the_session_keeps_the_words_that_wait() {
        let folder = folder("session-words");
        let kept = folder.join("recovery");
        let (ui, editor) = show(vec![plain_text("Zalthar wrote.")], &folder);
        editor.borrow_mut().recovery = Recovery::start(&kept);
        let copies = || {
            std::fs::read_dir(&kept)
                .into_iter()
                .flatten()
                .filter(|file| {
                    let path = file.as_ref().unwrap().path();
                    path.extension().is_some_and(|ending| ending == "docx")
                })
                .count()
        };
        let long = Duration::from_secs(60);
        let hold = || {
            let other = std::fs::File::create(folder.join("words.lock")).unwrap();
            other.lock().unwrap();
            other
        };
        std::fs::create_dir_all(&folder).unwrap();
        // The document is unchanged, and only the word waits.
        let other = hold();
        editor.borrow_mut().remember("Zalthar", true).unwrap();
        assert!(!EditorController::keep_now(&editor, &ui, Duration::ZERO));
        assert_eq!(editor.borrow().spelling.waiting.len(), 1);
        drop(other);
        assert!(EditorController::keep_now(&editor, &ui, long));
        assert!(crate::settings::words(&folder).contains("Zalthar"));
        assert_eq!(copies(), 0);
        // The dictionary stays in use, and the document is changed.
        let other = hold();
        editor.borrow_mut().remember("Fooble", true).unwrap();
        key(&ui, "A");
        assert!(editor.borrow().dirty());
        assert!(!EditorController::keep_now(
            &editor,
            &ui,
            Duration::from_secs(5)
        ));
        assert_eq!(copies(), 1);
        assert_eq!(editor.borrow().spelling.waiting.len(), 1);
        drop(other);
        assert!(EditorController::keep_now(&editor, &ui, long));
        assert!(crate::settings::words(&folder).contains("Fooble"));
        assert_eq!(copies(), 1);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// This window waits with a word. Another one takes that word out before
    /// the turn of this one comes, and the word stays out in both.
    #[test]
    fn a_word_that_waits_does_not_undo_what_another_window_did_later() {
        let folder = folder("overtaken");
        let (_ui, editor) = show(vec![plain_text("Zalthar wrote.")], &folder);
        std::fs::create_dir_all(&folder).unwrap();
        let long = Duration::from_secs(60);
        let other = std::fs::File::create(folder.join("words.lock")).unwrap();
        other.lock().unwrap();
        let mut editor = editor.borrow_mut();
        editor.remember("Zalthar", true).unwrap();
        editor.remember("Fooble", true).unwrap();
        assert!(editor.is_right("Zalthar", Language::English));
        assert_eq!(editor.spelling.waiting.len(), 2);
        drop(other);
        let later = WordChange::now("Zalthar".into(), false);
        crate::settings::keep_words(&folder, &[later], long).unwrap();
        editor.keep_waiting(long).unwrap();
        let kept = crate::settings::words(&folder);
        assert_eq!(kept, HashSet::from(["Fooble".to_owned()]));
        assert!(!editor.is_right("Zalthar", Language::English));
        assert!(editor.is_right("Fooble", Language::English));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// They wait too when the window goes on with another document.
    #[test]
    fn words_wait_while_the_document_changes() {
        let folder = folder("goes-on");
        let (_ui, editor) = show(vec![plain_text("Zalthar wrote.")], &folder);
        std::fs::create_dir_all(&folder).unwrap();
        let other = std::fs::File::create(folder.join("words.lock")).unwrap();
        other.lock().unwrap();
        let mut editor = editor.borrow_mut();
        editor.remember("Zalthar", true).unwrap();
        assert_eq!(editor.words_later(), Some(WORDS_IN_USE));
        let next = EditorController::new(EditSession::new_blank(false), None).unwrap();
        editor.go_on_with(next);
        assert!(editor.is_right("Zalthar", Language::English));
        assert_eq!(editor.words_later(), None);
        drop(other);
        editor.keep_waiting(Duration::from_secs(60)).unwrap();
        assert!(crate::settings::words(&folder).contains("Zalthar"));
        // A word that is taken out does not come back with one that waits.
        let other = std::fs::File::create(folder.join("words.lock")).unwrap();
        other.lock().unwrap();
        editor.remember("fooble", true).unwrap();
        editor.remember("Fooble", false).unwrap();
        assert!(!editor.is_right("fooble", Language::English));
        drop(other);
        editor.keep_waiting(Duration::from_secs(60)).unwrap();
        assert!(!crate::settings::words(&folder).contains("fooble"));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Windows says of a folder what it says of a file that may not be written.
    /// That is not tried for ever.
    #[test]
    fn a_dictionary_that_is_always_refused_is_given_up() {
        let folder = folder("refused");
        let (_ui, editor) = show(vec![plain_text("Zalthar wrote.")], &folder);
        std::fs::create_dir_all(folder.join("words.txt")).unwrap();
        let mut editor = editor.borrow_mut();
        let first = editor.remember("Zalthar", true);
        if cfg!(windows) {
            assert_eq!(first, Ok(()));
            // Any number of words can come at once.
            for _ in 0..DENIALS {
                assert_eq!(editor.keep_waiting(Duration::ZERO), Err(WORDS_IN_USE));
            }
            let told: Vec<_> = (0..DENIALS).filter_map(|_| editor.words_later()).collect();
            assert_eq!(told, [WORDS_IN_USE, WORDS_NOT_KEPT]);
        } else {
            assert_eq!(first, Err(WORDS_NOT_KEPT));
        }
        assert!(editor.spelling.waiting.is_empty());
        assert_eq!(editor.words_later(), None);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Another program that lets the dictionary be read but not replaced does
    /// not stop the window, which tries again from time to time.
    #[cfg(windows)]
    #[test]
    fn a_dictionary_that_is_held_does_not_hold_the_window() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let folder = folder("held");
        let (_ui, editor) = show(vec![plain_text("Zalthar wrote.")], &folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("words.txt"), "Fooble\n").unwrap();
        let mut options = std::fs::File::options();
        options.read(true).share_mode(FILE_SHARE_READ);
        let held = options.open(folder.join("words.txt")).unwrap();
        let mut editor = editor.borrow_mut();
        editor.remember("Zalthar", true).unwrap();
        // The fastest of a few: the disk may be slow, the wait is not to be.
        let mut fastest = Duration::MAX;
        for _ in 0..3 {
            let start = Instant::now();
            editor.words_later();
            fastest = fastest.min(start.elapsed());
            assert_eq!(editor.spelling.waiting.len(), 1);
        }
        assert!(fastest < Duration::from_millis(200), "{fastest:?}");
        drop(held);
        editor.keep_waiting(Duration::from_secs(60)).unwrap();
        let kept = crate::settings::words(&folder);
        assert_eq!(kept, HashSet::from(["Fooble", "Zalthar"].map(String::from)));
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
