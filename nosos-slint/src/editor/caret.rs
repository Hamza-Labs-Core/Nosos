// SPDX-License-Identifier: MPL-2.0
//! Where the keys and the pointer bring the caret. The rules are the kit's, the
//! same in every app; here they get the rows of the pages as they are drawn.
use super::*;
use maktab_kit::caret::{self, outer, step, step_word, toward, word_beside, Rows, Spot};
use nosos_text::Caret;
use std::{borrow::Cow, cell::Cell};

/// A line of a page: the page, and which of its lines.
type Row = (usize, usize);

/// The lines of all pages.
struct Drawn<'a> {
    editor: &'a EditorController,
    /// The selection grows, from where it starts.
    extend: bool,
    /// The places of the last row that was asked for.
    range: Cell<Option<(Row, usize, usize)>>,
}

impl<'a> Drawn<'a> {
    fn new(editor: &'a EditorController, extend: bool) -> Self {
        let range = Cell::new(None);
        Self {
            editor,
            extend,
            range,
        }
    }

    fn source(&self, row: Row) -> Option<BodyLine> {
        self.editor.body_line(row)
    }

    /// The carets come from the left, two for each letter: its sides. The
    /// break at the end of a page has one of its two taken away.
    fn carets(&self, row: Row) -> &'a [Caret] {
        let Some(src) = self.source(row) else {
            return &[];
        };
        let line = &self.editor.line(&src).line;
        let odd = line.carets.len() % 2;
        if line.rtl {
            &line.carets[odd..]
        } else {
            &line.carets[..line.carets.len() - odd]
        }
    }

    /// How far a spot is from the left of its row.
    fn x(&self, spot: Spot<Row>) -> f32 {
        let carets = self.carets(spot.row);
        let caret = carets.get(2 * spot.left).or(carets.last());
        caret.map_or(0., |c| c.x)
    }

    fn at_x(&self, row: Row, at: usize, x: f32) -> Spot<Row> {
        match self.carets(row).iter().position(|c| c.x == x) {
            Some(i) => Spot {
                row,
                at,
                left: i.div_ceil(2),
            },
            None => self.spot(row, at),
        }
    }

    /// Where the caret is drawn at a place, when no key brought it there:
    /// beside the letter before it. The place after a picture that floats has
    /// no letter at it, and an item without text has only its mark: there it
    /// is the end of what comes before.
    fn spot(&self, row: Row, at: usize) -> Spot<Row> {
        let beside = |at: usize| {
            let mut letters = (0..self.letters(row)).filter_map(|i| self.letter(row, i));
            letters.any(|(a, b)| a == at || b == at)
        };
        if beside(at) {
            return caret::spot(self, row, at);
        }
        let before = self.carets(row).iter().filter(|c| c.byte <= at);
        let Some(near) = before.min_by_key(|c| at - c.byte) else {
            return caret::spot(self, row, at);
        };
        if beside(near.byte) {
            let near = caret::spot(self, row, near.byte);
            return Spot { at, ..near };
        }
        self.at_x(row, at, near.x)
    }

    /// The start or the end of a row.
    fn edge(&self, row: Row, end: bool) -> Spot<Row> {
        let range = self.range(row);
        self.spot(row, if end { range.end } else { range.start })
    }

    fn runs(&self, row: Row) -> &'a [nosos_core::Run] {
        let Some(src) = self.source(row) else {
            return &[];
        };
        let blocks = &self.editor.edit.document().blocks;
        let paragraph = match (blocks.get(src.block), src.cell) {
            (Some(Block::Paragraph(p)), None) => Some(&**p),
            (Some(Block::Table(rows)), Some((r, c, p, _))) => {
                let cell = rows.get(r).and_then(|row| row.get(c));
                cell.and_then(|cell| cell.paragraphs.get(p))
            }
            _ => None,
        };
        paragraph.map_or(&[], |p| &p.runs)
    }
}

impl Rows for Drawn<'_> {
    type Row = Row;

    fn below(&self, row: Row) -> Option<Row> {
        self.editor.row_beside(row, true)
    }

    fn above(&self, row: Row) -> Option<Row> {
        self.editor.row_beside(row, false)
    }

    fn same_paragraph(&self, a: Row, b: Row) -> bool {
        let paragraph = |row| self.source(row).map(|src| (src.block, cell_of(&src)));
        paragraph(a) == paragraph(b)
    }

    fn starts_right(&self, row: Row) -> bool {
        self.source(row)
            .is_some_and(|src| self.editor.line(&src).line.rtl)
    }

    fn range(&self, row: Row) -> Range<usize> {
        if let Some((_, start, end)) = self.range.get().filter(|known| known.0 == row) {
            return start..end;
        }
        let Some(src) = self.source(row) else {
            return 0..0;
        };
        let range = self.editor.line(&src).line.range.clone();
        let start = range
            .start
            .max(self.editor.marker_at(src.block, cell_of(&src)));
        let goes_on = |next: &Row| self.same_paragraph(row, *next);
        let end = if self.below(row).filter(goes_on).is_some() {
            // The break itself, or the space where the line is broken.
            let text = self.paragraph(row);
            let shown = text.get(range.clone()).unwrap_or_default();
            // The layout leaves the break to a new page or column out of the
            // row. The spaces before it were typed, as those before any break.
            let after = text.get(range.end..).unwrap_or_default();
            let shown = if after.starts_with(['\u{c}', '\u{b}']) {
                shown
            } else {
                shown
                    .strip_suffix('\n')
                    .unwrap_or_else(|| shown.trim_end_matches(' '))
            };
            range.start + shown.len()
        } else {
            range.end
        }
        .max(start);
        self.range.set(Some((row, start, end)));
        start..end
    }

    fn letters(&self, row: Row) -> usize {
        self.carets(row).len() / 2
    }

    fn letter(&self, row: Row, letter: usize) -> Option<(usize, usize)> {
        let sides = self.carets(row).get(2 * letter..2 * letter + 2)?;
        let [a, b] = [sides[0], sides[1]];
        let range = self.range(row);
        // What takes no room in the line, such as the place of a picture that
        // floats, is passed with the letter beside it.
        let shown =
            a.x != b.x && a.byte.min(b.byte) >= range.start && a.byte.max(b.byte) <= range.end;
        shown.then_some((a.byte, b.byte))
    }

    fn paragraph(&self, row: Row) -> Cow<'_, str> {
        match self.runs(row) {
            [run] => run.text.as_str().into(),
            runs => runs.iter().map(|run| run.text.as_str()).collect(),
        }
    }

    fn anchor(&self, row: Row) -> Option<usize> {
        let block = self.source(row)?.block;
        let anchor = self.editor.cursor.range.anchor;
        self.extend.then(|| match anchor.block.cmp(&block) {
            std::cmp::Ordering::Less => 0,
            std::cmp::Ordering::Equal => anchor.offset,
            std::cmp::Ordering::Greater => usize::MAX,
        })
    }
}

fn cell_of(src: &BodyLine) -> Option<(usize, usize, usize)> {
    src.cell.map(|(r, c, p, _)| (r, c, p))
}

/// What a press that deletes takes, by letters or by words.
pub(super) enum Taken {
    Text(Range<usize>),
    /// Something that is not text, or all the text of a field, which goes with
    /// it or is left empty. The first press only selects this, as Word does with the mark
    /// of a note, and the next one deletes it.
    Whole(Range<usize>),
}

/// What a part of a paragraph is.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Text, and the form field it is in.
    Text(u32),
    /// A picture that floats: it stands nowhere in the line.
    Floats,
    /// A picture in the line, the mark of a note, a page number and the like.
    Object(u32),
}

fn parts(paragraph: &Paragraph) -> Vec<(Range<usize>, Part)> {
    let mut parts: Vec<(Range<usize>, Part)> = vec![];
    let mut end = 0;
    for run in paragraph.runs.iter().filter(|run| !run.text.is_empty()) {
        let f = &run.format;
        let start = end;
        end += run.text.len();
        let part = match &run.picture {
            Some(picture) if picture.anchor.is_some() => Part::Floats,
            Some(_) => Part::Object(f.object),
            None if f.object != 0
                || f.note.is_some()
                || f.field.is_some()
                || f.field_continuation =>
            {
                Part::Object(f.object)
            }
            None => Part::Text(f.control),
        };
        // An object without a number is one of its own.
        let goes_on = part != Part::Object(0) || f.field_continuation;
        match parts.last_mut() {
            Some((range, last)) if *last == part && goes_on => range.end = end,
            _ => parts.push((start..end, part)),
        }
    }
    parts
}

/// A result crossing a paragraph boundary survives a local deletion. Once
/// joined, both ends are here and its last visible run needs confirmation.
pub(super) fn takes_a_field(paragraph: &Paragraph, covers: impl Fn(Range<usize>) -> bool) -> bool {
    let mut end = 0;
    let mut fields = std::collections::HashMap::new();
    let p = &paragraph.format;
    for run in &paragraph.runs {
        let start = end;
        end += run.text.len();
        if start == end {
            continue;
        }
        let f = &run.format;
        let goes = covers(start..end) && f.change != Some(nosos_core::Change::Deletion);
        for (kind, id) in [f.control, f.simple_field, f.complex_field]
            .into_iter()
            .enumerate()
        {
            if id == 0
                || (kind == 2
                    && [p.fields_in.as_deref(), p.fields_out.as_deref()]
                        .into_iter()
                        .flatten()
                        .any(|ids| ids.contains(&id)))
            {
                continue;
            }
            *fields.entry((kind, id)).or_insert(true) &= goes;
        }
    }
    fields.into_values().any(|gone| gone)
}

fn taken_from(paragraph: &Paragraph, part: Range<usize>) -> Taken {
    if takes_a_field(paragraph, |run| {
        part.start <= run.start && run.end <= part.end
    }) {
        Taken::Whole(part)
    } else {
        Taken::Text(part)
    }
}

/// A drawn sign that stands for a thing, as a word does.
fn is_emoji(c: char) -> bool {
    matches!(c, '\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}')
}

/// How far a press that deletes by words goes in a text from `at`, by the rules
/// of the kit's text boxes. There is text on that side.
fn word_from(text: &str, at: usize, back: bool, rtl: bool) -> usize {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    // The break between two lines goes by itself.
    if back && at == start {
        return start.saturating_sub(1);
    }
    if !back && at == end {
        return text.len().min(end + 1);
    }
    let (line, from) = (&text[start..end], at - start);
    let far = if back { 0 } else { line.len() };
    let to = if cfg!(target_vendor = "apple") {
        // To the far side of the word. In a text box Slint does this. An emoji
        // goes by itself, and other signs go with the word they stand at.
        let mut words = line
            .split_word_bound_indices()
            .filter(|(_, w)| w.chars().any(|c| c.is_alphanumeric() || is_emoji(c)))
            .map(|(i, w)| (i, i + w.len()));
        if back {
            words.rfind(|word| word.0 < from).map(|word| word.0)
        } else {
            words.find(|word| word.1 > from).map(|word| word.1)
        }
    } else {
        // The kit tells the direction of a line by its first letter. A
        // paragraph has its own, which a mark in front of the line tells.
        let way = if rtl { "\u{200f} " } else { "\u{200e} " };
        let to = word_beside(&format!("{way}{line}"), way.len() + from, !back);
        to.map(|to| to.saturating_sub(way.len()))
    };
    start + to.unwrap_or(far)
}

impl EditorController {
    /// Only text inside one content control. At a shared boundary a
    /// collapsed caret can inherit the neighbouring unprotected run.
    pub(super) fn in_form_field(&self, range: DocRange, value: &str) -> Result<bool> {
        let (start, end) = range.ordered();
        if self.has_cells()
            || start.block != end.block
            || start.block != self.cursor.range.focus.block
            || value.contains(['\r', '\n'])
        {
            return Ok(false);
        }
        let paragraph = self.paragraph()?;
        Ok(parts(paragraph).iter().any(|(span, kind)| {
            matches!(kind,Part::Text(id) if *id!=0 && !paragraph.runs.iter().any(|r|r.format.control==*id && (r.format.control_fixed || r.format.control_locked)))
                && span.start <= start.offset
                && end.offset <= span.end
                && (!range.is_collapsed() || (span.start < start.offset && start.offset < span.end))
                && (!value.is_empty() || start.offset > span.start || end.offset < span.end)
        }))
    }

    /// What Ctrl with Backspace, or with Delete when it is not `back`, takes
    /// beside the caret. It stops at what is not text and at the edges of a
    /// form field. None at the start and the end of the paragraph.
    pub(super) fn word_to_delete(&self, back: bool) -> Result<Option<Taken>> {
        let focus = self.cursor.range.focus;
        let first = self.marker_at(focus.block, self.cursor.cell);
        let row = self.current().and_then(|row| self.body_line(row));
        let rtl = row.is_some_and(|src| self.line(&src).line.rtl);
        let text = self.text()?;
        let paragraph = self.paragraph()?;
        let parts = parts(paragraph);
        let mut at = focus.offset.max(first);
        loop {
            let beside = parts.iter().find(|(range, _)| {
                if back {
                    at > first && range.start < at && at <= range.end
                } else {
                    range.contains(&at)
                }
            });
            let Some((range, part)) = beside else {
                return Ok(None);
            };
            let range = range.start.max(first)..range.end;
            match part {
                Part::Floats => at = if back { range.start } else { range.end },
                Part::Object(_) => return Ok(Some(Taken::Whole(range))),
                Part::Text(_) => {
                    let words = text.get(range.clone()).ok_or("invalid selection")?;
                    let to = range.start + word_from(words, at - range.start, back, rtl);
                    let taken = at.min(to)..at.max(to);
                    return Ok(Some(taken_from(paragraph, taken)));
                }
            }
        }
    }

    /// What a press that deletes this letter takes. A picture, a page number or
    /// the mark of a note is seen to go. That a field goes with its last letter,
    /// or a form field is left empty, is not.
    pub(super) fn letter_taken(&self, letter: Range<usize>) -> Result<Taken> {
        let paragraph = self.paragraph()?;
        let mut at = 0;
        for run in &paragraph.runs {
            let end = at + run.text.len();
            if (at..end).contains(&letter.start) {
                if run.format.field.is_some() {
                    return Ok(Taken::Text(letter));
                }
                if run.picture.is_some() || run.format.note.is_some() || run.format.object != 0 {
                    return Ok(taken_from(paragraph, at..end));
                }
                break;
            }
            at = end;
        }
        Ok(taken_from(paragraph, letter))
    }

    /// Select a part of the paragraph the caret is in.
    pub(super) fn choose_whole(&mut self, range: Range<usize>) {
        let block = self.cursor.range.focus.block;
        let [start, end] = [range.start, range.end].map(|at| DocPos::new(block, at));
        self.cursor = Cursor {
            range: DocRange::new(start, end),
            cell: self.cursor.cell,
            whole: Some(DocRange::new(start, end)),
            ..Cursor::default()
        };
        self.viewed = None;
        self.typing = None;
        self.edit.break_typing_coalesce();
    }

    /// Where the caret is drawn: where a key or the pointer left it, or else
    /// beside the letter before it.
    fn stand(&self, rows: &Drawn) -> Option<Spot<Row>> {
        let row = self.current()?;
        let at = self.cursor.range.focus.offset;
        Some(match self.cursor.visual {
            Some((page, line, x)) if (page, line) == row => rows.at_x(row, at, x),
            _ => rows.spot(row, at),
        })
    }

    /// How far the caret is from the left of its line.
    pub(super) fn caret_x(&self) -> f32 {
        let rows = Drawn::new(self, false);
        self.stand(&rows).map_or(0., |spot| rows.x(spot))
    }

    /// Bring the caret to the place of a row that is the closest to `x`.
    pub(super) fn go_near(&mut self, row: Row, x: f32, extend: bool) -> Result<()> {
        let src = self.body_line(row).ok_or("no editable line")?;
        let caret = self.line(&src).line.hit(x);
        let rows = Drawn::new(self, extend);
        let range = rows.range(row);
        let at = caret.byte.clamp(range.start, range.end);
        let near = if at == caret.byte {
            rows.at_x(row, at, caret.x)
        } else {
            rows.spot(row, at)
        };
        let near = outer(&rows, near);
        let x = rows.x(near);
        self.go(row.0, row.1, near.at, Some(x), extend)
    }

    /// Bring the caret to the start or the end of a row.
    pub(super) fn go_to_edge(&mut self, row: Row, end: bool, extend: bool) -> Result<()> {
        let rows = Drawn::new(self, extend);
        let to = rows.edge(row, end);
        let x = rows.x(to);
        self.go(row.0, row.1, to.at, Some(x), extend)
    }

    /// The left and the right arrow, by a letter or a word, and the keys that
    /// go to the ends of a line.
    pub(super) fn go_along(&mut self, cmd: &str, extend: bool) -> Result<()> {
        let rows = Drawn::new(self, extend);
        let now = self.stand(&rows).ok_or("no editable line")?;
        let left_down = self.cursor.left_down;
        let right = matches!(cmd, "right" | "word-right");
        let chosen = self.cursor.range.anchor;
        let chosen = Some(chosen)
            .filter(|anchor| !extend && *anchor != self.cursor.range.focus)
            .and_then(|at| {
                let row = self.layout.find_line_for_cursor(
                    at.block,
                    self.cursor.start_cell(),
                    at.offset,
                )?;
                Some(rows.spot(row, at.offset))
            });
        let (to, left_down) = match (cmd, chosen) {
            ("home" | "end", _) => (rows.edge(now.row, cmd == "end"), None),
            ("line-left" | "line-right", _) => {
                let end = (cmd == "line-left") == rows.starts_right(now.row);
                (rows.edge(now.row, end), None)
            }
            // Without Shift an arrow first ends the selection, on its side.
            ("left" | "right", Some(anchor)) => (toward(&rows, now, anchor, right), None),
            ("left" | "right", None) => step(&rows, now, right, left_down),
            _ => step_word(&rows, now, right, left_down),
        };
        // The kit does not know where the mark of an item without text ends.
        let empty = (0..rows.letters(to.row)).all(|i| rows.letter(to.row, i).is_none());
        let to = if empty { rows.spot(to.row, to.at) } else { to };
        if to == now && (extend || self.cursor.range.is_collapsed()) {
            return Ok(());
        }
        let x = rows.x(to);
        self.go(to.row.0, to.row.1, to.at, Some(x), extend)?;
        self.cursor.left_down = left_down;
        Ok(())
    }

    /// The row after another one or before it, as they are read. In a table
    /// that is one of the same cell, or else of the next cell: the rows of all
    /// its columns are drawn side by side.
    fn row_beside(&self, from: Row, down: bool) -> Option<Row> {
        let step = |(page, line)| {
            if down {
                self.layout.next_line(page, line)
            } else {
                self.layout.prev_line(page, line)
            }
        };
        let key = |src: &BodyLine| (cell_of(src), self.line(src).line.range.start);
        let here = self.body_line(from)?;
        let mut near = step(from);
        if here.cell.is_some() {
            let own = key(&here);
            let rows = self.rows_of(here.block).map(|(src, row)| (key(&src), row));
            let found = if down {
                rows.filter(|(key, _)| *key > own).min()
            } else {
                rows.filter(|(key, _)| *key < own).max()
            };
            if let Some((_, row)) = found {
                return Some(row);
            }
            while near.and_then(|row| self.body_line(row))?.block == here.block {
                near = near.and_then(step);
            }
        }
        let there = near.and_then(|row| self.body_line(row))?;
        if there.cell.is_none() {
            return near;
        }
        let rows = self.rows_of(there.block).map(|(src, row)| (key(&src), row));
        let entry = if down { rows.min() } else { rows.max() };
        entry.map(|(_, row)| row)
    }

    /// The rows of a block, on all its pages.
    fn rows_of(&self, block: usize) -> impl Iterator<Item = (BodyLine, Row)> + '_ {
        let first = self.layout.find_first_line_of_block(block);
        let pages = first.map_or(0..0, |(page, _)| page..self.layout.pages().len());
        pages
            .map(|page| (page, self.layout.page_lines(page)))
            .take_while(move |(_, lines)| lines.first().is_none_or(|src| src.block <= block))
            .flat_map(|(page, lines)| {
                let rows = lines.iter().enumerate();
                rows.map(move |(line, src)| (*src, (page, line)))
            })
            .filter(move |(src, _)| src.block == block)
    }
}

/// The rules and their tables are tested in the kit. Here they get the lines of
/// real pages.
#[cfg(test)]
mod tests {
    use super::*;

    /// Paragraphs, each with whether it is read from right to left.
    fn pages(paragraphs: &[(&str, bool)]) -> EditorController {
        let mut edit = EditSession::new_blank(false);
        let mut at = DocPos::default();
        for (i, (text, rtl)) in paragraphs.iter().enumerate() {
            if i > 0 {
                at = edit.split_paragraph(at).unwrap();
            }
            let format = ParaFormatPatch {
                rtl: Some(*rtl),
                ..Default::default()
            };
            edit.apply_paragraph_format(at.block, at.block, &format)
                .unwrap();
            at = edit.insert_text(at, text, None, false).unwrap();
        }
        EditorController::new(edit, None).unwrap()
    }

    fn put(e: &mut EditorController, block: usize, offset: usize) {
        e.cursor.range = DocRange::collapsed(DocPos::new(block, offset));
        e.cursor.forget();
    }

    fn place(e: &EditorController) -> (usize, usize) {
        let focus = e.cursor.range.focus;
        (focus.block, focus.offset)
    }

    fn walk(e: &mut EditorController, key: &str) -> Vec<(usize, usize)> {
        let mut way = vec![];
        loop {
            let before = (e.cursor.range, e.cursor.visual);
            e.move_cursor(key, false).unwrap();
            if (e.cursor.range, e.cursor.visual) == before {
                return way;
            }
            way.push(place(e));
            assert!(way.len() < 500, "{way:?}");
        }
    }

    #[test]
    fn one_arrow_gets_through_paragraphs_of_both_directions() {
        let mut e = pages(&[("مرفأ", true), ("III", false), ("بحر", true)]);
        put(&mut e, 0, 0);
        #[rustfmt::skip]
        let way = [
            (0, 2), (0, 4), (0, 6), (0, 8), (1, 3), (1, 2), (1, 1), (1, 0),
            (2, 0), (2, 2), (2, 4), (2, 6),
        ];
        assert_eq!(walk(&mut e, "left"), way);
        let mut back = way.to_vec();
        back.reverse();
        back.push((0, 0));
        assert_eq!(walk(&mut e, "right"), back[1..]);
    }

    #[test]
    fn ctrl_and_an_arrow_go_to_the_side_they_point_to() {
        let mut e = pages(&[("ميناء Port 12 بحر", true)]);
        put(&mut e, 0, 0);
        // On a Mac a word is passed to its far side.
        let way = if cfg!(target_vendor = "apple") {
            [10, 16, 11, 25]
        } else {
            [11, 15, 19, 25]
        };
        let way = way.map(|at| (0, at));
        assert_eq!(walk(&mut e, "word-left"), way);
        let way = [19, 15, 18, 0].map(|at| (0, at));
        assert_eq!(walk(&mut e, "word-right"), way);
    }

    #[test]
    fn a_press_deletes_to_where_a_word_starts() {
        let mac = cfg!(target_vendor = "apple");
        // A text, whether it is read from the right, whether Backspace is
        // pressed at its end or Delete at its start, and what each press
        // leaves, here and on a Mac.
        type Case = (
            &'static str,
            bool,
            bool,
            &'static [&'static str],
            &'static [&'static str],
        );
        #[rustfmt::skip]
        let cases: &[Case] = &[
            ("Port of Suez", false, true, &["Port of ", "Port ", ""], &["Port of ", "Port ", ""]),
            ("one, two", false, true, &["one, ", "one", ""], &["one, ", ""]),
            ("one, two", false, false, &[", two", "two", ""], &[", two", ""]),
            ("cost 1,250.50 SAR", false, true, &["cost 1,250.50 ", "cost ", ""], &["cost 1,250.50 ", "cost ", ""]),
            ("كَتَبَ الدَّرْسَ", true, true, &["كَتَبَ ", ""], &["كَتَبَ ", ""]),
            ("كَتَبَ الدَّرْسَ", true, false, &["الدَّرْسَ", ""], &[" الدَّرْسَ", ""]),
            ("ميناء Port 12 بحر", true, true, &["ميناء Port 12 ", "ميناء Port ", "ميناء ", ""], &["ميناء Port 12 ", "ميناء Port ", "ميناء ", ""]),
            ("في 12/05/2026", true, true, &["في ", ""], &["في 12/05/", "في 12/", "في ", ""]),
            ("+966 رقم", true, false, &["رقم", ""], &[" رقم", ""]),
            ("ربح 50%", true, false, &["50%", ""], &[" 50%", "%", ""]),
            ("hi 😀", false, true, &["hi ", ""], &["hi ", ""]),
            ("😀 hi", false, false, &["hi", ""], &[" hi", ""]),
        ];
        for (text, rtl, back, here, on_a_mac) in cases {
            let mut e = pages(&[(text, *rtl)]);
            put(&mut e, 0, if *back { text.len() } else { 0 });
            let left = if mac { on_a_mac } else { here };
            for (i, left) in left.iter().enumerate() {
                e.transact(|e| e.erase(*back, true)).unwrap();
                let now = e.edit.paragraph_text(0).unwrap();
                assert_eq!(now, *left, "press {i} in {text}");
                assert_eq!(place(&e).1, if *back { now.len() } else { 0 });
            }
            // Each press is one step to undo.
            for left in left.iter().rev().skip(1).chain([text]) {
                assert!(e.edit.undo());
                assert_eq!(e.edit.paragraph_text(0).unwrap(), *left, "undo in {text}");
            }
        }
    }

    #[test]
    fn a_line_break_goes_by_itself() {
        assert_eq!(word_from("one\ntwo", 4, true, false), 3);
        assert_eq!(word_from("one\ntwo", 3, false, false), 4);
        assert_eq!(word_from("one\ntwo", 7, true, false), 4);
        assert_eq!(word_from("one\ntwo", 0, false, false), 3);
    }

    #[test]
    fn home_and_end_go_to_the_edges_of_the_line() {
        for (word, rtl) in [("ميناء ", true), ("port ", false)] {
            let text = word.repeat(80);
            let mut e = pages(&[(&text, rtl)]);
            let src = e.layout.page_lines(0)[1];
            let line = e.line(&src).line.range.clone();
            put(&mut e, 0, line.start + word.len());
            e.move_cursor("end", false).unwrap();
            // Before the space where the line is broken.
            assert_eq!(place(&e), (0, line.end - 1), "{word}");
            assert_eq!(e.current(), Some((0, 1)));
            e.move_cursor("home", true).unwrap();
            assert_eq!(place(&e), (0, line.start), "{word}");
            assert_eq!(e.cursor.range.anchor.offset, line.end - 1);
            // Cmd and an arrow on a Mac.
            let to_end = if rtl { "line-left" } else { "line-right" };
            e.move_cursor(to_end, false).unwrap();
            assert_eq!(place(&e), (0, line.end - 1), "{word}");
        }
    }

    /// The caret can be put between them, as before any other letter.
    #[test]
    fn the_arrows_stop_at_each_space_before_a_break_in_the_text() {
        // A column break, and the page break of a cell or a text box.
        let breaks = ['\u{b}', '\u{c}'];
        for (text, rtl, on, back, way) in [
            (
                "one   |two",
                false,
                "right",
                "left",
                vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            ),
            (
                "بحر   |مرفأ",
                true,
                "left",
                "right",
                vec![2, 4, 6, 7, 8, 9, 10, 12, 14, 16, 18],
            ),
        ] {
            let end = text.find('|').unwrap();
            let way: Vec<_> = way.into_iter().map(|at| (0, at)).collect();
            let mut again = way.clone();
            again.pop();
            again.reverse();
            again.push((0, 0));
            for sign in breaks {
                let text = text.replace('|', &sign.to_string());
                let mut e = pages(&[(&text, rtl)]);
                put(&mut e, 0, 0);
                assert_eq!(walk(&mut e, on), way, "{text:?}");
                assert_eq!(walk(&mut e, back), again, "{text:?}");
                // The end of the line is after them, and before the break.
                e.move_cursor("end", false).unwrap();
                assert_eq!(place(&e), (0, end), "{text:?}");
            }
        }
    }

    #[test]
    fn the_arrows_stop_at_each_space_before_a_new_page() {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::default(), "one   ", None, false)
            .unwrap();
        let next = edit.insert_page_break(0).unwrap();
        edit.insert_text(DocPos::new(next, 0), "two", None, false)
            .unwrap();
        let mut e = EditorController::new(edit, None).unwrap();
        assert_eq!(e.layout.pages().len(), 2);
        put(&mut e, 0, 0);
        let first = (1..=6).map(|at| (0, at));
        let second = (0..=3).map(|at| (next, at));
        let way: Vec<_> = first.chain(second).collect();
        assert_eq!(walk(&mut e, "right"), way);
        let mut again = way;
        again.pop();
        again.reverse();
        again.push((0, 0));
        assert_eq!(walk(&mut e, "left"), again);
    }

    #[test]
    fn trailing_spaces_can_be_hit_and_selected_in_both_directions() {
        for (word, rtl) in [("one", false), ("بحر", true)] {
            for tail in ["", "\ntwo", "\u{b}two", "\u{c}two"] {
                let text = format!("{word}   {tail}");
                let e = pages(&[(&text, rtl)]);
                let first = e.layout.page_lines(0)[0];
                let line = &e.line(&first).line;
                for at in word.len()..word.len() + 3 {
                    let spans = line.selection(at..at + 1);
                    assert_eq!(spans.len(), 1, "{text:?} at {at}");
                    let span = &spans[0];
                    assert!(span.start < span.end);
                    let x = if rtl { span.end } else { span.start };
                    assert_eq!(line.hit(x).byte, at, "{text:?} at {at}");
                }
            }
        }
    }

    /// A space where a line is broken is still passed in one step.
    #[test]
    fn a_space_where_a_line_wraps_is_not_a_stop() {
        let text = "wrap ".repeat(60);
        let mut e = pages(&[(&text, false)]);
        let src = e.layout.page_lines(0)[0];
        let end = e.line(&src).line.range.end;
        put(&mut e, 0, 0);
        e.move_cursor("end", false).unwrap();
        assert_eq!(place(&e), (0, end - 1));
        e.move_cursor("right", false).unwrap();
        assert_eq!(place(&e), (0, end));
    }

    /// Shift and an arrow that points out of a cell never ends in a message:
    /// it goes on to whole cells or to the text beside the table, and does
    /// nothing where there is no more.
    #[test]
    fn shift_and_an_arrow_go_over_the_edge_of_a_cell() {
        let cells = |rows, columns, alone| {
            let mut edit = EditSession::new_blank(false);
            edit.insert_table(0, rows, columns).unwrap();
            for (r, c) in (0..rows).flat_map(|r| (0..columns).map(move |c| (r, c))) {
                edit.set_cell_text(1, r, c, "ab").unwrap();
            }
            if alone {
                let mut doc = edit.document().clone();
                doc.blocks = vec![doc.blocks[1].clone()];
                edit = EditSession::from_document(doc);
            }
            EditorController::new(edit, None).unwrap()
        };
        let stand = |e: &mut EditorController, block, cell, offset| {
            e.cursor = Cursor::at(DocPos::new(block, offset));
            e.cursor.cell = Some(cell);
        };
        for (rows, columns, alone) in [(1, 1, true), (2, 2, true), (1, 1, false), (2, 2, false)] {
            let mut e = cells(rows, columns, alone);
            let block = usize::from(!alone);
            for (r, c) in (0..rows).flat_map(|r| (0..columns).map(move |c| (r, c))) {
                for offset in [0, 2] {
                    for key in [
                        "left",
                        "right",
                        "word-left",
                        "word-right",
                        "up",
                        "down",
                        "home",
                        "end",
                    ] {
                        stand(&mut e, block, (r, c, 0), offset);
                        for _ in 0..3 {
                            let done = e.move_cursor(key, true);
                            assert_eq!(done, Ok(()), "{rows}x{columns} {r},{c} {offset} {key}");
                        }
                    }
                }
            }
        }
        // A table with nothing around it: the caret stays at both ends of it.
        let mut e = cells(1, 1, true);
        for (key, offset) in [("left", 0), ("right", 2)] {
            stand(&mut e, 0, (0, 0, 0), offset);
            e.move_cursor(key, true).unwrap();
            assert_eq!(place(&e), (0, offset), "{key}");
            assert!(e.cursor.range.is_collapsed() && e.cursor.cells.is_none());
        }
        // Whole cells, as soon as the next one is reached.
        let mut e = cells(2, 2, true);
        stand(&mut e, 0, (0, 0, 0), 2);
        e.move_cursor("right", true).unwrap();
        assert!(e.cursor.cells.is_some());
    }

    #[test]
    fn a_number_at_the_end_of_an_arabic_line_is_left_behind() {
        let mut e = pages(&[("ميناء 12", true)]);
        put(&mut e, 0, 0);
        let way = walk(&mut e, "left");
        assert_eq!(way[way.len() - 1], (0, 13));
    }

    #[test]
    fn up_and_down_keep_their_place_over_a_short_line() {
        let line = ("IIIII", false);
        let mut e = pages(&[line, ("I", false), line]);
        put(&mut e, 0, 4);
        e.move_cursor("down", false).unwrap();
        assert_eq!(place(&e), (1, 1));
        e.move_cursor("down", false).unwrap();
        assert_eq!(place(&e), (2, 4));
    }

    #[test]
    fn an_arrow_ends_a_selection_on_its_side() {
        for (key, at) in [("left", 6), ("right", 2)] {
            let mut e = pages(&[("ميناء", true)]);
            put(&mut e, 0, 2);
            for _ in 0..2 {
                e.move_cursor("left", true).unwrap();
            }
            assert_eq!(place(&e), (0, 6));
            e.move_cursor(key, false).unwrap();
            assert_eq!(place(&e), (0, at), "{key}");
            assert!(e.cursor.range.is_collapsed());
        }
    }

    /// How far from the left the first caret with this place is.
    fn x_of(e: &EditorController, byte: usize) -> f32 {
        let src = e.body_line(e.current().unwrap()).unwrap();
        let carets = &e.line(&src).line.carets;
        carets.iter().find(|c| c.byte == byte).unwrap().x
    }

    /// What is typed there goes after the mark.
    #[test]
    fn the_caret_of_an_empty_item_is_after_its_mark() {
        for rtl in [false, true] {
            let mut e = pages(&[("", rtl), ("", rtl), ("I", rtl)]);
            e.edit.set_list(0, 1, "bullet").unwrap();
            e.layout = e.laid_out().unwrap();
            let mark = e.marker_len(0);
            assert!(mark > 0);
            put(&mut e, 0, mark);
            let x = x_of(&e, mark);
            // The other side of the mark is where its paragraph starts.
            assert_eq!(x < x_of(&e, 0), rtl);
            assert_eq!(e.caret_x(), x);
            for key in ["home", "end"] {
                e.move_cursor(key, false).unwrap();
                assert_eq!((place(&e), e.caret_x()), ((0, mark), x), "{key}");
            }
            let [on, back] = if rtl {
                ["left", "right"]
            } else {
                ["right", "left"]
            };
            for (key, block) in [(on, 1), (on, 2), (back, 1), (back, 0)] {
                e.move_cursor(key, false).unwrap();
                assert_eq!(place(&e).0, block, "{key}");
                if block < 2 {
                    assert_eq!((place(&e).1, e.caret_x()), (mark, x), "{key}");
                }
            }
        }
    }

    #[test]
    fn a_picture_that_floats_does_not_move_the_caret_by_a_letter() {
        let run = |text: &str, picture| nosos_core::Run {
            text: text.into(),
            format: Default::default(),
            picture,
        };
        let floats = nosos_core::Picture {
            anchor: Some([60., 500.]),
            width: 40.,
            height: 20.,
            ..Default::default()
        };
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks = vec![Block::Paragraph(Box::new(Paragraph {
            format: Default::default(),
            runs: vec![
                run("ab", None),
                run("\u{fffc}", Some(floats)),
                run("cd", None),
            ],
        }))];
        let open = || EditorController::new(EditSession::from_document(doc.clone()), None).unwrap();
        // After `c` is deleted, the caret is between `b` and `d`.
        let mut e = open();
        put(&mut e, 0, 6);
        e.erase(true, false).unwrap();
        e.layout = e.laid_out().unwrap();
        assert_eq!(e.edit.paragraph_text(0).unwrap(), "ab\u{fffc}d");
        assert_eq!(place(&e), (0, 5));
        assert_eq!(e.caret_x(), x_of(&e, 2));
        // An arrow ends the selection of the picture, beside its place.
        for (key, at) in [("left", 2), ("right", 5)] {
            let mut e = open();
            put(&mut e, 0, 2);
            e.cursor.range.focus.offset = 5;
            e.move_cursor(key, false).unwrap();
            assert_eq!((place(&e), e.caret_x()), ((0, at), x_of(&e, 2)), "{key}");
        }
    }

    /// Not to the cell beside it, whose lines are drawn at the same height.
    #[test]
    fn an_arrow_goes_through_all_lines_of_a_cell() {
        let mut edit = EditSession::new_blank(false);
        edit.insert_table(0, 1, 2).unwrap();
        let text = "wrap ".repeat(50);
        for c in 0..2 {
            edit.set_cell_text(1, 0, c, &text).unwrap();
        }
        let mut e = EditorController::new(edit, None).unwrap();
        e.move_cursor("next", false).unwrap();
        assert_eq!(e.cursor.cell, Some((0, 0, 0)));
        e.move_cursor("end", false).unwrap();
        let (_, end) = place(&e);
        assert!(end + 1 < text.len());
        e.move_cursor("right", false).unwrap();
        assert_eq!((e.cursor.cell, place(&e).1), (Some((0, 0, 0)), end + 1));
        put(&mut e, 1, text.len());
        e.move_cursor("right", false).unwrap();
        assert_eq!((e.cursor.cell, place(&e).1), (Some((0, 1, 0)), 0));
        e.move_cursor("left", false).unwrap();
        assert_eq!((e.cursor.cell, place(&e).1), (Some((0, 0, 0)), text.len()));
    }
}
