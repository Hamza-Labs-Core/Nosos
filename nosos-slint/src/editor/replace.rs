// SPDX-License-Identifier: MPL-2.0
//! Replace, for one match and for all of them.
use super::*;
use crate::matching::{Look, Mode, Worn};
use crate::LookForm;
use maktab_kit::plural::ArabicForms;
use nosos_core::{
    edit::{Clear, ParagraphAt, TextMatch},
    Color, StyleKind, Styles,
};

/// Matches were replaced. The notice says how many.
pub(super) const REPLACED: &str = "matches were replaced";
/// This match is on the page but cannot be written over.
pub(super) const KEPT: &str = "this match cannot be replaced";
/// A paragraph was too long for the pattern to be searched to its end.
pub(super) const CUT: &str = "search stopped at its limit";
/// The same, before all matches were to be replaced. None was.
pub(super) const UNFINISHED: &str = "search for all matches stopped at its limit";

/// A style that is new to the document cannot come in with a header.
const NEW_IN_HEADER: &str = "no such style";

/// The look that replaced text gets, beside its new letters.
#[derive(Clone, Default)]
struct Dress {
    clear: bool,
    paragraph: Option<Arc<str>>,
    character: Option<Arc<str>>,
    run: RunFormatPatch,
}

impl Dress {
    fn is_empty(&self) -> bool {
        !self.clear && self.paragraph.is_none() && self.character.is_none() && self.run.is_empty()
    }

    fn on_text(&self, edit: &mut EditSession, range: DocRange) -> Result<()> {
        if self.clear {
            edit.clear_direct(range, Clear::Characters)?
        }
        if let Some(key) = &self.character {
            edit.apply_style(range, key)?
        }
        if self.run.is_empty() {
            return Ok(());
        }
        edit.apply_run_format(range, &self.run)
    }

    fn on(
        &self,
        edit: &mut EditSession,
        done: &[(TextMatch, Range<usize>)],
        in_header: bool,
    ) -> Result<()> {
        let new = |key: &Option<Arc<str>>| key.as_ref().is_some_and(|key| key.starts_with('+'));
        if in_header && (new(&self.paragraph) || new(&self.character)) {
            return Err(NEW_IN_HEADER);
        }
        for (found, part) in done.iter().filter(|(_, part)| !part.is_empty()) {
            place(edit, found.at, part, |edit, range| {
                self.on_text(edit, range)
            })?
        }
        // A style can give a paragraph a number, so it comes after all that
        // counts letters.
        if let Some(key) = &self.paragraph {
            for same in done.chunk_by(|(a, _), (b, _)| a.at == b.at) {
                place(edit, same[0].0.at, &(0..0), |edit, range| {
                    edit.apply_style(range, key)
                })?
            }
        }
        Ok(())
    }
}

/// Work on a part of a paragraph, where it is or in its cell.
fn place(
    edit: &mut EditSession,
    at: ParagraphAt,
    part: &Range<usize>,
    how: impl FnOnce(&mut EditSession, DocRange) -> Result<()>,
) -> Result<()> {
    let range = |block| DocRange::new(DocPos::new(block, part.start), DocPos::new(block, part.end));
    match at {
        (block, None) => how(edit, range(block)),
        (block, Some((r, c, p))) => edit.edit_cell(block, (r, c), |cell| how(cell, range(p))),
    }
}

/// What a condition of the form with three states asks for.
fn asked(state: i32) -> Option<bool> {
    match state {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// A colour of the form: nothing, none at all, or one of six digits.
fn ink(text: &str) -> Result<Option<Option<Color>>> {
    match text.trim() {
        "" => Ok(None),
        "auto" | "none" => Ok(Some(None)),
        own => inks::read(own).map(|c| Some(Some(c))).ok_or(inks::BAD_INK),
    }
}

/// How many matches a step over all of them changed and left.
#[derive(Clone, Copy, Default)]
pub(super) struct Outcome {
    pub done: usize,
    pub kept: usize,
}

impl Outcome {
    pub fn told(self, arabic: bool) -> String {
        let (done, kept) = (self.done, self.kept);
        if arabic {
            const DONE: ArabicForms<'static> = ArabicForms {
                zero: "لم يُستبدل شيء.",
                one: "استُبدلت نتيجة واحدة.",
                two: "استُبدلت نتيجتان.",
                few: "استُبدلت {n} نتائج.",
                many: "استُبدلت {n} نتيجة.",
                other: "استُبدلت {n} نتيجة.",
            };
            const KEPT: ArabicForms<'static> = ArabicForms {
                zero: "",
                one: " بقيت نتيجة واحدة لا يمكن تعديلها هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
                two: " بقيت نتيجتان لا يمكن تعديلهما هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
                few: " بقيت {n} نتائج لا يمكن تعديلها هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
                many: " بقيت {n} نتيجة لا يمكن تعديلها هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
                other: " بقيت {n} نتيجة لا يمكن تعديلها هنا، كنص في حاشية أو تعليق، أو نص حُذف في المراجعة.",
            };
            return DONE.format(done as u64) + &KEPT.format(kept as u64);
        }
        let done = match done {
            0 => "Nothing was replaced.".to_owned(),
            1 => "1 match was replaced.".to_owned(),
            n => format!("{n} matches were replaced."),
        };
        let kept = match kept {
            0 => String::new(),
            1 => " 1 match can't be edited here, such as text in a note or a comment, or text deleted in review.".to_owned(),
            n => format!(" {n} matches can't be edited here, such as text in a note or a comment, or text deleted in review."),
        };
        done + &kept
    }
}

/// The matches in the paragraphs and the tables of a document.
pub(super) fn matches_in(query: &Query, doc: &Document) -> Vec<TextMatch> {
    let mut all = vec![];
    for (i, block) in doc.blocks.iter().enumerate() {
        let mut find = |cell, p: &Paragraph| {
            all.extend(query.matches(p).into_iter().map(|r| TextMatch {
                at: (i, cell),
                start: r.start,
                end: r.end,
            }))
        };
        match block {
            Block::Paragraph(p) => find(None, p),
            Block::Table(rows) => {
                for (r, row) in rows.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        for (n, p) in cell.paragraphs.iter().enumerate() {
                            find(Some((r, c, n)), p)
                        }
                    }
                }
            }
            _ => {}
        }
    }
    all
}

impl EditorController {
    /// What the search bar asks for, with the look the text has to have.
    pub(super) fn query(&self, ui: &EditorWindow, words: &str) -> Result<Option<Query>> {
        let mode = match ui.get_find_mode() {
            1 => Mode::Wildcards,
            2 => Mode::Expression,
            _ => Mode::Words,
        };
        let look = self.look(&ui.get_find_look())?;
        let query = Query::read(words, mode, ui.get_find_exact(), ui.get_find_whole(), look)?;
        if let Some(query) = query
            .as_ref()
            .filter(|q| mode != Mode::Words || q.has_look())
        {
            tracing::debug!(
                ?mode,
                exact = ui.get_find_exact(),
                whole = ui.get_find_whole(),
                conditions = query.conditions(),
                "search with a pattern or a look"
            );
        }
        Ok(query)
    }

    /// Whether the search bar asks for words alone, as a macro can repeat.
    pub(super) fn plain_search(ui: &EditorWindow) -> bool {
        ui.get_find_mode() == 0
            && ui.get_find_look() == LookForm::default()
            && ui.get_replace_look() == LookForm::default()
    }

    /// The styles with this name, in the file or as the app calls them.
    fn worn(styles: &Styles, name: &str, kind: StyleKind) -> Result<(Arc<str>, Worn)> {
        let name = name.trim();
        let all = styles.list()?;
        let mut same = all.iter().filter(|s| {
            s.kind == kind
                && (s.name.eq_ignore_ascii_case(name)
                    || [false, true]
                        .into_iter()
                        .any(|ar| styles::called(&s.name, ar) == name))
        });
        let first = same.next().ok_or(nosos_core::NO_STYLE)?;
        let level = first.name.to_ascii_lowercase();
        let level = level.strip_prefix("heading ").and_then(|n| n.parse().ok());
        let plain = first.id == *styles.plain() || &*first.name == "Normal";
        let ids = std::iter::once(first).chain(same).map(|s| s.id.clone());
        let worn = Worn {
            ids: ids.filter(|id| !id.is_empty()).collect(),
            level: level.unwrap_or(0),
            plain,
        };
        Ok((first.key.clone(), worn))
    }

    fn look(&self, form: &LookForm) -> Result<Look> {
        if *form == LookForm::default() {
            return Ok(Look::default());
        }
        let styles = self.edit.styles();
        let worn = |name: &str, kind| {
            let named = !name.trim().is_empty();
            let worn = named.then(|| Self::worn(&styles, name, kind));
            worn.transpose().map(|worn| worn.map(|(_, worn)| worn))
        };
        let size = match form.size.trim() {
            "" => None,
            size => Some((fonts::typed_size(size)? * 2.).round() as u32),
        };
        let font = form.font.trim().to_lowercase();
        Ok(Look {
            paragraph: worn(&form.paragraph, StyleKind::Paragraph)?,
            character: worn(&form.character, StyleKind::Character)?,
            bold: asked(form.bold),
            italic: asked(form.italic),
            underline: asked(form.underline),
            font: (!font.is_empty()).then_some(font),
            size,
            color: ink(&form.color)?,
            highlight: ink(&form.highlight)?,
        })
    }

    fn dress(&self, form: &LookForm) -> Result<Dress> {
        if *form == LookForm::default() {
            return Ok(Dress::default());
        }
        let styles = self.edit.styles();
        let key = |name: &str, kind| {
            let named = !name.trim().is_empty();
            let worn = named.then(|| Self::worn(&styles, name, kind));
            worn.transpose().map(|worn| worn.map(|(key, _)| key))
        };
        let mut run = match form.font.trim() {
            "" => RunFormatPatch::default(),
            font => Self::font_patch(0, font)?,
        };
        run.size = match form.size.trim() {
            "" => None,
            size => Some(fonts::typed_size(size)?),
        };
        run.bold = asked(form.bold);
        run.italic = asked(form.italic);
        run.underline = asked(form.underline);
        run.color = ink(&form.color)?;
        run.highlight = ink(&form.highlight)?;
        Ok(Dress {
            clear: form.clear,
            paragraph: key(&form.paragraph, StyleKind::Paragraph)?,
            character: key(&form.character, StyleKind::Character)?,
            run,
        })
    }

    /// The names of the styles for the lists of the search bar, after a first
    /// row for any style.
    pub(super) fn show_find_styles(&self, ui: &EditorWindow) -> Result<()> {
        let ar = ui.get_ui_rtl();
        let all = self.edit.styles().list()?;
        let names = |kind| {
            let any = if ar { "أي نمط" } else { "Any style" };
            let mut names: Vec<slint::SharedString> = vec![any.into()];
            names.extend(
                all.iter()
                    .filter(|s| s.kind == kind && !s.hidden)
                    .map(|s| styles::called(&s.name, ar).into()),
            );
            ModelRc::new(slint::VecModel::from(names))
        };
        ui.set_find_styles(names(StyleKind::Paragraph));
        ui.set_find_text_styles(names(StyleKind::Character));
        Ok(())
    }

    /// A match as the document knows it, when it is in the body.
    fn in_document(((_, part, (block, cell, start)), end): &(Spot, usize)) -> Option<TextMatch> {
        (*part == 1).then_some(TextMatch {
            at: (*block, *cell),
            start: *start,
            end: *end,
        })
    }

    /// Replace the match that is selected, if one is.
    pub(super) fn replace_one(&mut self, ui: &EditorWindow) -> Result<()> {
        let Some(query) = self.query(ui, &ui.get_find_text())? else {
            return Ok(());
        };
        let with = ui.get_replace_text();
        query.fits(&with)?;
        let dress = self.dress(&ui.get_replace_look())?;
        if self.viewed.as_ref().is_some_and(|(_, r)| !r.is_empty()) {
            self.hint = Some(KEPT);
            return Ok(());
        }
        let (start, end) = self.cursor.range.ordered();
        let selected = TextMatch {
            at: (start.block, self.cursor.cell),
            start: start.offset,
            end: end.offset,
        };
        let found = self.found(&query);
        let on_match = start.block == end.block
            && found
                .hits
                .iter()
                .any(|hit| Self::in_document(hit).as_ref() == Some(&selected));
        self.found = Some(found);
        if !on_match {
            return Ok(());
        }
        if !self.edit.can_replace(&selected) {
            self.hint = Some(KEPT);
            return Ok(());
        }
        let mut done = vec![];
        self.edit.edit_together(|edit| {
            done = edit.replace_in_text(&[selected], |text, range| {
                Self::written(&query, &dress, text, range, &with)
            })?;
            dress.on(edit, &done, false)
        })?;
        if let Some((_, range)) = done.first() {
            // The search goes on after what was put in.
            self.caret_at(DocPos::new(start.block, range.end));
        }
        Ok(())
    }

    /// The new letters for the match that is here in `text`. As in Word, a new
    /// look without any keeps the old ones.
    fn written(
        query: &Query,
        dress: &Dress,
        text: &str,
        range: Range<usize>,
        with: &str,
    ) -> String {
        if with.is_empty() && !dress.is_empty() {
            text[range].to_owned()
        } else {
            query.replacement(text, range, with)
        }
    }

    /// Replace every match in the document, as one step to undo. When some text
    /// could not be searched to its end, nothing is replaced.
    pub(super) fn replace_all(&mut self, ui: &EditorWindow) -> Result<()> {
        let started = std::time::Instant::now();
        let Some(query) = self.query(ui, &ui.get_find_text())? else {
            return Ok(());
        };
        let with = ui.get_replace_text();
        query.fits(&with)?;
        let dress = self.dress(&ui.get_replace_look())?;
        let found = self.found(&query);
        let matches: Vec<TextMatch> = found.hits.iter().filter_map(Self::in_document).collect();
        let count = |paragraphs: &[Paragraph]| {
            let texts = paragraphs.iter().map(|p| query.matches(p).len());
            texts.sum::<usize>()
        };
        // The notes and comments stay, and so do the headers of an OpenDocument
        // file.
        let doc = self.edit.document();
        let aside = [
            &doc.footnotes,
            &doc.endnotes,
            &doc.comments,
            &doc.header,
            &doc.footer,
        ];
        let aside: usize = aside.map(|part| count(part)).iter().sum();
        if found.cut || query.is_cut() {
            return Err(UNFINISHED);
        }
        // All headers and footers are searched before the first change.
        let find = |doc: &Document| {
            let all = matches_in(&query, doc);
            if query.is_cut() {
                Err(UNFINISHED)
            } else {
                Ok(all)
            }
        };
        let new =
            |text: &str, range: Range<usize>| Self::written(&query, &dress, text, range, &with);
        let (done, [headers, changed]) = if dress.is_empty() {
            self.edit.replace_everywhere(&matches, find, new)?
        } else {
            self.edit
                .replace_and_format(&matches, find, new, |edit, done, in_header| {
                    dress.on(edit, done, in_header)
                })?
        };
        // The caret stays beside the letters it was beside.
        let pos = self.cursor.range.focus;
        let offset = text_tools::moved(&done, (pos.block, self.cursor.cell), pos.offset);
        if !done.is_empty() {
            self.viewed = None;
            self.caret_at(DocPos::new(pos.block, offset));
        }
        ui.set_find_status("".into());
        self.outcome = Outcome {
            done: done.len() + changed,
            kept: matches.len() - done.len() + headers - changed + aside,
        };
        self.hint = Some(REPLACED);
        tracing::info!(
            done = self.outcome.done,
            kept = self.outcome.kept,
            formatted = !dress.is_empty(),
            conditions = query.conditions(),
            ms = started.elapsed().as_millis() as u64,
            "replaced all matches"
        );
        Ok(())
    }

    pub(super) fn caret_at(&mut self, pos: DocPos) {
        self.cursor.range = DocRange::collapsed(pos);
        self.cursor.cells = None;
        self.cursor.forget();
        self.typing = None;
    }
}
