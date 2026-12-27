// SPDX-License-Identifier: MPL-2.0
//! The dialog that sets the space around the lines of paragraphs, their
//! indents, and how pages divide them.
use super::*;
use crate::ParagraphForm;
use nosos_core::{
    edit::{Indents, LINES, MAX_INDENT, MAX_SPACE},
    Gap,
};

/// What was typed is no space above or below a paragraph.
pub(super) const BAD_SPACE: &str = "not a space for a paragraph";
/// What was typed is no number of lines.
pub(super) const BAD_LINES: &str = "not a number of lines";
/// What was typed is no height of a line.
pub(super) const BAD_HEIGHT: &str = "not a height for a line";
/// What was typed is no indent.
pub(super) const BAD_INDENT: &str = "not an indent";

/// The points in a centimeter.
const CM: f32 = 72. / 2.54;
/// The special indent the dialog starts with, in centimeters, as in Word.
const SPECIAL: &str = "1.27";

/// Automatic space, in the field where a number stands otherwise.
fn automatic(rtl: bool) -> &'static str {
    if rtl {
        "تلقائي"
    } else {
        "Auto"
    }
}
/// A number without needless zeros.
fn shown(value: f32) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}
pub(super) fn points(typed: &str) -> Option<f32> {
    let plain = typed.trim().trim_end_matches("pt");
    let plain = plain.trim_end_matches("نقطة").trim();
    // A comma in front of three digits, as in 1,000, divides thousands. Before
    // anything else it is a decimal point.
    let parts: Vec<_> = plain.split([',', '،', '٬']).collect();
    let digits = |part: &&str| part.chars().filter(|c| c.is_numeric()).count();
    let thousands = parts.len() > 1
        && matches!(digits(&parts[0]), 1..=3)
        && !parts[0].starts_with(['0', '٠', '۰'])
        && parts[1..]
            .iter()
            .all(|part| digits(part) == 3 && part.chars().count() == 3);
    if thousands {
        return pictures::centimeters(&parts.concat());
    }
    pictures::centimeters(plain)
}
/// An indent in centimeters. The start and the end can be in the margin, so
/// those can have a minus.
fn indent(typed: &str, signed: bool) -> Result<f32> {
    // Marks of the direction stand around a minus in Arabic text.
    let marks = ['\u{200e}', '\u{200f}', '\u{61c}'];
    let plain = typed.trim_matches(|c: char| c.is_whitespace() || marks.contains(&c));
    let positive = plain.strip_prefix(['-', '−']).filter(|_| signed);
    let value = pictures::centimeters(positive.unwrap_or(plain)).map(|v| v * CM);
    // What the field shows is rounded.
    let value = value.filter(|v| *v < MAX_INDENT + 0.2).ok_or(BAD_INDENT)?;
    Ok(if positive.is_some() { -value } else { value })
}
fn pitch(rule: i32, typed: &str) -> Result<Pitch> {
    let value = points(typed);
    if rule == 1 || rule == 2 {
        let value = value.filter(|v| (1.0..=MAX_SPACE).contains(v));
        let value = value.ok_or(BAD_HEIGHT)?;
        return Ok(if rule == 1 {
            Pitch::AtLeast(value)
        } else {
            Pitch::Exactly(value)
        });
    }
    let value = value.filter(|v| (LINES[0]..=LINES[1]).contains(v));
    value.map(Pitch::Lines).ok_or(BAD_LINES)
}
/// The value all of them have.
fn common<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

/// What the dialog changed. What was not touched stays as it is in each of the
/// paragraphs, also where they differ.
fn read_form(form: &ParagraphForm, old: &ParagraphForm) -> Result<ParaFormatPatch> {
    let space = |typed: &SharedString, old: &SharedString| {
        if typed == old {
            return Ok(None);
        }
        let value = points(typed).filter(|v| *v <= MAX_SPACE);
        value.map(Some).ok_or(BAD_SPACE)
    };
    let side = |typed: &SharedString, old: &SharedString| {
        (typed != old).then(|| indent(typed, true)).transpose()
    };
    let special = form.special >= 0 && (form.special, &form.by) != (old.special, &old.by);
    let first = || -> Result<f32> {
        Ok(match form.special {
            0 => 0.,
            1 => indent(&form.by, false)?,
            _ => -indent(&form.by, false)?,
        })
    };
    let set = |now: i32, old: i32| (now != old && now != 2).then_some(now == 1);
    let line = (form.rule, &form.line) != (old.rule, &old.line);
    Ok(ParaFormatPatch {
        line: line.then(|| pitch(form.rule, &form.line)).transpose()?,
        before: space(&form.before, &old.before)?,
        after: space(&form.after, &old.after)?,
        indents: Indents {
            start: side(&form.start, &old.start)?,
            end: side(&form.end, &old.end)?,
            first: special.then(first).transpose()?,
        },
        keep: set(form.next, old.next),
        keep_lines: set(form.together, old.together),
        page_break: set(form.page, old.page),
        widow_control: set(form.alone, old.alone),
        ..Default::default()
    })
}

fn decorations(form: &ParagraphForm, patch: &mut ParaFormatPatch) -> Result<RunFormatPatch> {
    use nosos_core::{Border, BorderStyle};
    let mut run = RunFormatPatch::default();
    let fill = match form.paint {
        1 => Some(pages::page_color(&form.background_hex)?),
        2 => Some(None),
        _ => None,
    };
    if form.on_text {
        run.shade = fill
    } else {
        patch.fill = fill
    }
    if form.edge == 0 {
        return Ok(run);
    }
    let line = if form.edge == 1 {
        None
    } else {
        let width = points(&form.stroke_size)
            .filter(|v| (0.25..=12.).contains(v))
            .ok_or(BAD_SPACE)?;
        let space = points(&form.distance)
            .filter(|v| (0.0..=31.).contains(v))
            .ok_or(BAD_SPACE)?;
        Some(Border {
            width: (width * 8.).round() / 8.,
            space: space.round(),
            color: pages::page_color(&form.stroke_hex)?.unwrap_or([0; 3]),
            style: match form.kind {
                1 => BorderStyle::Double,
                2 => BorderStyle::Dashed,
                3 => BorderStyle::Dotted,
                4 => BorderStyle::Thick,
                _ => BorderStyle::Single,
            },
        })
    };
    if form.on_text {
        run.border = Some(line)
    } else {
        match form.edge {
            1 => patch.borders = [Some(None); 5],
            2 | 3 => {
                patch.borders = [Some(line); 5];
                if form.edge == 3 {
                    patch.borders[4] = Some(None)
                }
            }
            4..=8 => patch.borders[(form.edge - 4) as usize] = Some(line),
            _ => (),
        }
    }
    Ok(run)
}

impl EditorController {
    /// The formats of the paragraphs a command changes.
    fn chosen_formats(&self) -> Result<Vec<&Format>> {
        if let Some((block, cells)) = self.chosen_cells() {
            let rows = self.edit.table(block).ok_or("invalid selection")?;
            let formats: Vec<_> = cells
                .into_iter()
                .flat_map(|(r, c)| &rows[r][c].paragraphs)
                .map(|p| &p.format)
                .collect();
            if !formats.is_empty() {
                return Ok(formats);
            }
        }
        if self.cursor.cell.is_some() {
            return Ok(vec![&self.paragraph()?.format]);
        }
        let (start, end) = self.cursor.range.ordered();
        let blocks = self.edit.document().blocks.get(start.block..=end.block);
        let found: Vec<_> = blocks
            .ok_or("invalid selection")?
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(&p.format),
                _ => None,
            })
            .collect();
        if found.is_empty() {
            return Err("invalid selection");
        }
        Ok(found)
    }

    pub(super) fn apply_to_paragraphs(&mut self, patch: &ParaFormatPatch) -> Result<()> {
        if self.multiple() {
            return self.apply_pieces(|edit, range| {
                edit.apply_paragraph_format(range.anchor.block, range.focus.block, patch)
            });
        }
        if self.has_cells() {
            return self.in_chosen_cells(|cell, all| {
                cell.apply_paragraph_format(0, all.focus.block, patch)
            });
        }
        let range = self.cursor.range;
        let (from, to) = (range.anchor.block, range.focus.block);
        match self.cursor.cell {
            Some(cell) => self.edit.format_cell_paragraph((to, Some(cell)), patch),
            None => self.edit.apply_paragraph_format(from, to, patch),
        }
    }

    /// Whether the text of a paragraph runs from right to left, as the page
    /// shows it.
    pub(super) fn runs_rtl(&self, f: &Format, block: usize) -> bool {
        let shown = || {
            let at = self
                .layout
                .find_line_for_cursor(block, self.cursor.cell, 0)?;
            Some(self.line(&self.body_line(at)?).line.rtl)
        };
        f.bidi.or_else(shown).unwrap_or(f.rtl)
    }

    /// Align the text to the left or right of the page, whichever way each of
    /// the paragraphs runs.
    pub(super) fn align_to_side(&mut self, right: bool) -> Result<()> {
        if self.multiple() {
            let mut aligns = Vec::new();
            for piece in self.pieces().iter() {
                let (b, c) = piece.at;
                let f = &self.selected_paragraph(piece.at)?.format;
                let rtl = f
                    .bidi
                    .or_else(|| {
                        let row = self.layout.find_line_for_cursor(b, c, piece.bytes.start)?;
                        Some(self.line(&self.body_line(row)?).line.rtl)
                    })
                    .unwrap_or(f.rtl);
                aligns.push(if rtl == right { "start" } else { "end" });
            }
            return self.apply_pieces(|edit, range| {
                let align = aligns.pop().ok_or("invalid selection")?;
                edit.align_paragraphs(range.anchor.block, &[align.into()])
            });
        }
        let (start, end) = self.cursor.range.ordered();
        let align = |f: &Format, block| -> Arc<str> {
            let starts = self.runs_rtl(f, block) == right;
            if starts { "start" } else { "end" }.into()
        };
        if let Some((block, cells)) = self.chosen_cells() {
            // Read the direction once per laid-out paragraph, including those
            // whose direction is inferred from their first strong character.
            let mut directions = std::collections::HashMap::new();
            for page in 0..self.layout.pages().len() {
                for line in self.layout.page_lines(page) {
                    if line.block == block {
                        if let Some((r, c, p, _)) = line.cell {
                            directions
                                .entry((r, c, p))
                                .or_insert_with(|| self.line(line).line.rtl);
                        }
                    }
                }
            }
            let mut positions = cells.iter();
            return self.edit.edit_cells(block, &cells, |cell| {
                let &(r, c) = positions.next().ok_or("invalid selection")?;
                let aligns = cell
                    .document()
                    .blocks
                    .iter()
                    .enumerate()
                    .map(|(i, b)| match b {
                        Block::Paragraph(p) => {
                            let rtl = p
                                .format
                                .bidi
                                .or_else(|| directions.get(&(r, c, i)).copied())
                                .unwrap_or(p.format.rtl);
                            if rtl == right { "start" } else { "end" }.into()
                        }
                        _ => "".into(),
                    });
                let aligns: Vec<Arc<str>> = aligns.collect();
                cell.align_paragraphs(0, &aligns)
            });
        }
        if self.cursor.cell.is_some() {
            let patch = ParaFormatPatch {
                align: Some(align(&self.paragraph()?.format, end.block)),
                ..Default::default()
            };
            return self.apply_to_paragraphs(&patch);
        }
        let blocks = &self.edit.document().blocks;
        let aligns: Vec<_> = (start.block..=end.block)
            .map(|i| match blocks.get(i) {
                Some(Block::Paragraph(p)) => align(&p.format, i),
                _ => "".into(),
            })
            .collect();
        self.edit.align_paragraphs(start.block, &aligns)
    }

    /// The window has another language now: so has a word in the open dialog.
    pub(super) fn turn_paragraph_form(ui: &EditorWindow, rtl: bool) {
        let mut form = ui.get_paragraph_form();
        for space in [&mut form.before, &mut form.after] {
            if *space == automatic(!rtl) {
                *space = automatic(rtl).into()
            }
        }
        ui.set_paragraph_form(form)
    }

    fn paragraph_form(&self, rtl: bool) -> Result<ParagraphForm> {
        let doc = self.edit.document();
        let chosen = self.chosen_formats()?;
        let in_cell = self.cursor.cell.is_some();
        // What a paragraph that says nothing has, as the page shows it.
        let below = if doc.directed_runs || in_cell { 0. } else { 6. };
        let space = |side: usize| {
            let of = |f: &&Format| {
                if f.auto_spacing[side] && doc.gap == Gap::Larger {
                    automatic(rtl).to_owned()
                } else {
                    shown(f.spacing[side].unwrap_or(if side == 1 { below } else { 0. }))
                }
            };
            SharedString::from(common(chosen.iter().map(of)).unwrap_or_default())
        };
        let on =
            |of: fn(&Format) -> bool| common(chosen.iter().map(|f| of(f))).map_or(2, i32::from);
        let (rule, line) = match common(chosen.iter().map(|f| Pitch::of(f))) {
            None => (-1, String::new()),
            Some(Pitch::Lines(v)) => (0, shown(v)),
            Some(Pitch::AtLeast(v)) => (1, shown(v)),
            Some(Pitch::Exactly(v)) => (2, shown(v)),
        };
        let indent = |of: fn(Indents) -> Option<f32>| {
            let shown = |f: &&Format| shown(of(Indents::of(f)).unwrap_or(0.) / CM);
            SharedString::from(common(chosen.iter().map(shown)).unwrap_or_default())
        };
        let special = |f: &&Format| match f.indent[2] {
            v if v > 0. => 1,
            v if v < 0. => 2,
            _ => 0,
        };
        let frame = chosen.first().and_then(|f| f.frame.as_deref());
        let border = frame.and_then(|f| f.borders.iter().flatten().next());
        let hex = |[r, g, b]: [u8; 3]| SharedString::from(format!("{r:02X}{g:02X}{b:02X}"));
        use nosos_core::BorderStyle;
        Ok(ParagraphForm {
            rule,
            line: line.into(),
            before: space(0),
            after: space(1),
            start: indent(|i| i.start),
            end: indent(|i| i.end),
            special: common(chosen.iter().map(special)).unwrap_or(-1),
            by: indent(|i| i.first.map(f32::abs)),
            next: on(|f| f.keep),
            together: on(|f| f.keep_lines),
            page: on(|f| f.page_break),
            alone: on(|f| f.widow_control.unwrap_or(true)),
            paged: !in_cell && !self.in_margin(),
            kind: match border.map(|b| b.style) {
                Some(BorderStyle::Double) => 1,
                Some(BorderStyle::Dashed) => 2,
                Some(BorderStyle::Dotted) => 3,
                Some(BorderStyle::Thick) => 4,
                _ => 0,
            },
            stroke_size: shown(border.map_or(1., |b| b.width)).into(),
            distance: shown(border.map_or(1., |b| b.space)).into(),
            stroke_hex: hex(border.map_or([0; 3], |b| b.color)),
            background_hex: hex(frame.and_then(|f| f.fill).unwrap_or([255, 242, 204])),
            ..Default::default()
        })
    }

    /// Another way to space the lines, with a number that suits it.
    fn change_rule(&self, ui: &EditorWindow, rule: i32) -> Result<()> {
        let mut form = ui.get_paragraph_form();
        if form.rule == rule {
            return Ok(());
        }
        let old = self.paragraph_form(ui.get_ui_rtl())?;
        // The same number of points is good for either rule.
        if form.rule < 1 || rule < 1 {
            form.line = if old.rule == rule {
                old.line
            } else if rule == 0 {
                "1".into()
            } else {
                // About what single lines of this text take.
                let size = self.run()?.size.unwrap_or(12.);
                shown((size * 1.25).round()).into()
            };
        }
        form.rule = rule;
        ui.set_paragraph_form(form);
        Ok(())
    }

    /// Another special indent, with a size to start from.
    fn change_special(&self, ui: &EditorWindow, special: i32) -> Result<()> {
        let mut form = ui.get_paragraph_form();
        if form.special == special {
            return Ok(());
        }
        let old = self.paragraph_form(ui.get_ui_rtl())?;
        // The same size is good for either one.
        if special == 0 {
            form.by = "0".into()
        } else if form.special < 1 || form.by.is_empty() {
            form.by = if old.special == special {
                old.by
            } else {
                SPECIAL.into()
            }
        }
        form.special = special;
        ui.set_paragraph_form(form);
        Ok(())
    }

    pub(super) fn paragraph_command(
        &mut self,
        ui: &EditorWindow,
        cmd: &str,
        arg: &str,
    ) -> Result<()> {
        match cmd {
            "paragraph" => {
                self.edit.ensure_editable()?;
                if self.viewed.as_ref().is_some_and(|(_, r)| !r.is_empty()) {
                    return Err(AWAY);
                }
                ui.set_paragraph_form(self.paragraph_form(ui.get_ui_rtl())?);
                ui.set_dialog("paragraph".into());
                self.note_form(ui);
                Ok(())
            }
            "paragraph-rule" => {
                let rule = arg.parse().ok().filter(|r| (0..=2).contains(r));
                self.change_rule(ui, rule.ok_or("invalid spacing")?)
            }
            "paragraph-special" => {
                let special = arg.parse().ok().filter(|r| (0..=2).contains(r));
                self.change_special(ui, special.ok_or(BAD_INDENT)?)
            }
            _ => {
                let old = self.paragraph_form(ui.get_ui_rtl())?;
                let form = ui.get_paragraph_form();
                let mut patch = read_form(&form, &old)?;
                let run = decorations(&form, &mut patch)?;
                if !run.is_empty() {
                    self.restyle(run, ParaFormatPatch::default())?
                }
                if !patch.is_empty() {
                    self.apply_to_paragraphs(&patch)?
                }
                ui.set_dialog("".into());
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> ParagraphForm {
        ParagraphForm {
            rule: 0,
            line: "1.15".into(),
            before: "".into(),
            after: "Auto".into(),
            start: "0".into(),
            end: "".into(),
            special: -1,
            by: "".into(),
            next: 2,
            together: 0,
            page: 0,
            alone: 1,
            paged: true,
            ..Default::default()
        }
    }

    #[test]
    fn borders_and_fill_target_only_the_requested_format() {
        let mut form = ParagraphForm {
            edge: 7,
            kind: 1,
            stroke_size: "1.5".into(),
            distance: "3".into(),
            stroke_hex: "224466".into(),
            paint: 1,
            background_hex: "ABCDEF".into(),
            ..Default::default()
        };
        let mut patch = ParaFormatPatch::default();
        assert!(decorations(&form, &mut patch).unwrap().is_empty());
        assert_eq!(patch.fill, Some(Some([171, 205, 239])));
        assert_eq!(patch.borders[1], None);
        let line = patch.borders[3].unwrap().unwrap();
        assert_eq!(line.style, nosos_core::BorderStyle::Double);
        assert_eq!(line.space, 3.);
        form.on_text = true;
        form.edge = 2;
        let mut patch = ParaFormatPatch::default();
        let run = decorations(&form, &mut patch).unwrap();
        assert_eq!(run.border, Some(Some(line)));
        assert!(patch.is_empty());
    }
    #[test]
    fn only_what_was_touched_changes() {
        assert!(read_form(&form(), &form()).unwrap().is_empty());
        let now = ParagraphForm {
            rule: 2,
            line: "١٨٫٥".into(),
            after: "6 pt".into(),
            next: 1,
            ..form()
        };
        let patch = read_form(&now, &form()).unwrap();
        assert_eq!(patch.line, Some(Pitch::Exactly(18.5)));
        assert_eq!((patch.before, patch.after), (None, Some(6.)));
        assert_eq!((patch.keep, patch.keep_lines), (Some(true), None));
        assert_eq!((patch.page_break, patch.widow_control), (None, None));
    }

    #[test]
    fn indents_are_typed_in_centimeters() {
        let read = |change: fn(&mut ParagraphForm)| {
            let mut now = form();
            change(&mut now);
            read_form(&now, &form()).map(|patch| patch.indents)
        };
        let one = |v: f32| Some(v * CM);
        assert_eq!(read(|f| f.start = "1".into()).unwrap().start, one(1.));
        for minus in ["-1,5", "−1.5 cm", "\u{200e}-١٫٥ سم"] {
            let now = ParagraphForm {
                end: minus.into(),
                ..form()
            };
            let patch = read_form(&now, &form()).unwrap();
            assert_eq!(patch.indents.end, one(-1.5), "{minus}");
            assert_eq!((patch.indents.start, patch.indents.first), (None, None));
        }
        let hanging = read(|f| (f.special, f.by) = (2, "0.5".into()));
        assert_eq!(hanging.unwrap().first, one(-0.5));
        let none = read(|f| (f.special, f.by) = (0, "0".into()));
        assert_eq!(none.unwrap().first, Some(0.));
        // The largest one, as the field shows it.
        assert!(read(|f| f.start = "55.88".into()).is_ok());
        for (special, by) in [(1, ""), (1, "-1"), (2, "56"), (2, "far"), (1, "nan")] {
            let now = ParagraphForm {
                special,
                by: by.into(),
                ..form()
            };
            assert_eq!(read_form(&now, &form()).err(), Some(BAD_INDENT), "{by}");
        }
        assert_eq!(read(|f| f.start = "--1".into()).err(), Some(BAD_INDENT));
        assert_eq!(read(|f| f.start = "".into()).err(), Some(BAD_INDENT));
    }

    #[test]
    fn a_comma_divides_thousands_or_is_a_decimal_point() {
        for (typed, value) in [
            ("1,000", Some(1000.)),
            ("١٬٠٠٠ نقطة", Some(1000.)),
            ("1,000.5 pt", None),
            ("1,5", Some(1.5)),
            ("12،75", Some(12.75)),
            ("0,125", Some(0.125)),
            ("1,00,000", None),
        ] {
            assert_eq!(points(typed), value, "{typed}");
        }
    }

    #[test]
    fn what_is_no_length_is_refused() {
        for (rule, line, error) in [
            (0, "0", BAD_LINES),
            (0, "11", BAD_LINES),
            (0, "wide", BAD_LINES),
            (0, "", BAD_LINES),
            (1, "0.5", BAD_HEIGHT),
            (2, "1001", BAD_HEIGHT),
            (2, "-3", BAD_HEIGHT),
        ] {
            let now = ParagraphForm {
                rule,
                line: line.into(),
                ..form()
            };
            assert_eq!(read_form(&now, &form()).err(), Some(error), "{line}");
        }
        for typed in ["", "-1", "1001", "nan", "inf", "1,2,3"] {
            let now = ParagraphForm {
                after: typed.into(),
                ..form()
            };
            assert_eq!(read_form(&now, &form()).err(), Some(BAD_SPACE), "{typed}");
        }
    }
}
