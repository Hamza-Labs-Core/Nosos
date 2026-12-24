// SPDX-License-Identifier: MPL-2.0
//! The dialog that sets the space around the lines of paragraphs, and how
//! pages divide them.
use super::*;
use crate::ParagraphForm;
use nosos_core::{
    edit::{LINES, MAX_SPACE},
    Gap,
};

/// What was typed is no space above or below a paragraph.
pub(super) const BAD_SPACE: &str = "not a space for a paragraph";
/// What was typed is no number of lines.
pub(super) const BAD_LINES: &str = "not a number of lines";
/// What was typed is no height of a line.
pub(super) const BAD_HEIGHT: &str = "not a height for a line";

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
fn points(typed: &str) -> Option<f32> {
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
    let set = |now: i32, old: i32| (now != old && now != 2).then_some(now == 1);
    let line = (form.rule, &form.line) != (old.rule, &old.line);
    Ok(ParaFormatPatch {
        line: line.then(|| pitch(form.rule, &form.line)).transpose()?,
        before: space(&form.before, &old.before)?,
        after: space(&form.after, &old.after)?,
        keep: set(form.next, old.next),
        keep_lines: set(form.together, old.together),
        page_break: set(form.page, old.page),
        widow_control: set(form.alone, old.alone),
        ..Default::default()
    })
}

impl EditorController {
    /// The formats of the paragraphs a command changes.
    fn chosen_formats(&self) -> Result<Vec<&Format>> {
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

    fn apply_to_paragraphs(&mut self, patch: &ParaFormatPatch) -> Result<()> {
        let range = self.cursor.range;
        let (from, to) = (range.anchor.block, range.focus.block);
        match self.cursor.cell {
            Some(cell) => self.edit.format_cell_paragraph((to, Some(cell)), patch),
            None => self.edit.apply_paragraph_format(from, to, patch),
        }
    }

    /// Whether the text of a paragraph runs from right to left, as the page
    /// shows it.
    fn runs_rtl(&self, f: &Format, block: usize) -> bool {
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
        let (start, end) = self.cursor.range.ordered();
        let align = |f: &Format, block| -> Arc<str> {
            let starts = self.runs_rtl(f, block) == right;
            if starts { "start" } else { "end" }.into()
        };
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
        Ok(ParagraphForm {
            rule,
            line: line.into(),
            before: space(0),
            after: space(1),
            next: on(|f| f.keep),
            together: on(|f| f.keep_lines),
            page: on(|f| f.page_break),
            alone: on(|f| f.widow_control.unwrap_or(true)),
            paged: !in_cell && !self.in_margin(),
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
                Ok(())
            }
            "paragraph-rule" => {
                let rule = arg.parse().ok().filter(|r| (0..=2).contains(r));
                self.change_rule(ui, rule.ok_or("invalid spacing")?)
            }
            _ => {
                let old = self.paragraph_form(ui.get_ui_rtl())?;
                let patch = read_form(&ui.get_paragraph_form(), &old)?;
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
            next: 2,
            together: 0,
            page: 0,
            alone: 1,
            paged: true,
        }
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
