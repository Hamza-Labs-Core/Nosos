// SPDX-License-Identifier: MPL-2.0
//! Reference dialogs never log source text, file names or formulas.
use super::*;
use crate::ResearchForm;
use nosos_core::edit::ParagraphAt;
use nosos_core::scholar::{
    bibtex, equation_preview, CitationStyle, Listing, NoteOptions, Source, SourceKind,
};

const BAD: &str = "invalid reference or equation";
const BIB: &str = "invalid bibliography";
const GALLERY: [&str; 36] = [
    r"\frac{a}{b}",
    r"\sqrt{x}",
    "x^2",
    "x_i",
    r"\sum_{i=1}^n x_i",
    r"\int_0^1 x dx",
    "■(a&b@c&d)",
    "π",
    "∞",
    "±",
    "≤",
    "≥",
    "جا(س)",
    "جتا(س)",
    "ظا(س)",
    "لو(س)",
    "نها_{س→0} س",
    "س",
    r"\sqrt[n]{x}",
    r"\binom{n}{k}",
    r"\cases(x&x≥0@-x&x<0)",
    r"\lim_{x→0} x",
    r"\prod_{i=1}^n x_i",
    "x_i^2",
    r"\hat{x}",
    r"\bar{x}",
    r"\vec{x}",
    r"\tilde{x}",
    r"\dot{x}",
    r"\overline{AB}",
    r"\left(\frac{a}{b}\right)",
    r"\bmatrix(a&b@c&d)",
    r"\left|x\right|",
    r"\overbrace{x+y}^{n}",
    r"\bigcup_{i=1}^n A_i",
    r"\iint_D x",
];

fn sources(ui: &EditorWindow, form: &mut ResearchForm, entries: &[Source]) {
    let mut labels = vec![if ui.get_ui_rtl() {
        "مصدر جديد"
    } else {
        "New source"
    }
    .into()];
    labels.extend(
        entries
            .iter()
            .map(|s| SharedString::from(format!("{} · {}", s.tag, s.title))),
    );
    form.choice = form.choice.clamp(0, entries.len() as i32);
    ui.set_research_choices(model(labels));
    let s = entries
        .get((form.choice - 1) as usize)
        .cloned()
        .unwrap_or_default();
    let kind = SourceKind::of(&s);
    form.source_kind = SourceKind::ALL
        .iter()
        .position(|k| *k == kind)
        .unwrap_or_default() as i32;
    form.editor = s.editor.into();
    form.edition = s.edition.into();
    form.city = s.city.into();
    form.month = s.month.into();
    form.day = s.day.into();
    form.volume = s.volume.into();
    form.issue = s.issue.into();
    form.pages = s.pages.into();
    form.doi = s.doi.into();
    form.url = s.url.into();
    form.accessed = s.accessed.into();
    form.number = s.number.into();
    form.genre = if kind == SourceKind::Thesis {
        s.genre.into()
    } else {
        "".into()
    };
    form.author = s.author.into();
    form.title = s.title.into();
    form.tag = s.tag.into();
    form.year = s.year.into();
    form.publisher = s.publisher.into();
    form.journal = s.journal.into();
}
fn kind_of(form: &ResearchForm) -> Result<SourceKind> {
    let kind = SourceKind::ALL.get(form.source_kind as usize);
    kind.copied().ok_or(BIB)
}
/// Write what is in the form into a source. What it does not show stays.
fn fill(kind: SourceKind, form: &ResearchForm, source: &mut Source) {
    for (own, typed) in [
        (&mut source.tag, form.tag.to_string()),
        (&mut source.author, form.author.replace('،', ",")),
        (&mut source.editor, form.editor.replace('،', ",")),
        (&mut source.title, form.title.to_string()),
        (&mut source.year, form.year.to_string()),
        (&mut source.month, form.month.to_string()),
        (&mut source.day, form.day.to_string()),
        (&mut source.publisher, form.publisher.to_string()),
        (&mut source.journal, form.journal.to_string()),
        (&mut source.edition, form.edition.to_string()),
        (&mut source.city, form.city.to_string()),
        (&mut source.volume, form.volume.to_string()),
        (&mut source.issue, form.issue.to_string()),
        (&mut source.pages, form.pages.to_string()),
        (&mut source.doi, form.doi.to_string()),
        (&mut source.url, form.url.to_string()),
        (&mut source.accessed, form.accessed.to_string()),
        (&mut source.number, form.number.to_string()),
    ] {
        *own = typed.trim().to_owned();
    }
    kind.give(source);
    if kind == SourceKind::Thesis && !form.genre.trim().is_empty() {
        source.genre = form.genre.trim().into();
    }
}
/// Show how the chosen style writes the source in the form.
pub(super) fn source_preview(ui: &EditorWindow) {
    let form = ui.get_research();
    let mut source = Source::default();
    let style = CitationStyle::ALL.get(form.style as usize).copied();
    let shown = match (kind_of(&form), style) {
        (Ok(kind), Some(style)) if !form.title.trim().is_empty() => {
            fill(kind, &form, &mut source);
            source.preview(style, form.choice.max(1) as usize)
        }
        _ => Default::default(),
    };
    tracing::trace!(shown = !shown.1.is_empty(), ?style, "previewed a citation");
    ui.set_source_cited(shown.0.into());
    ui.set_source_listed(shown.1.into());
}
fn note_list(edit: &EditSession, end: bool) -> Vec<(&str, String)> {
    let d = edit.document();
    let notes = if end { &d.endnotes } else { &d.footnotes };
    let mut seen = std::collections::HashSet::new();
    notes
        .iter()
        .filter_map(|p| {
            let id = p.format.note.as_deref()?;
            seen.insert(id).then(|| {
                (
                    id,
                    p.runs
                        .iter()
                        .flat_map(|r| r.text.chars())
                        .take(80)
                        .collect(),
                )
            })
        })
        .collect()
}
fn options(form: &ResearchForm) -> Result<NoteOptions> {
    let position = match (form.note_kind, form.place) {
        (0, 0) => "pageBottom",
        (0, 1) => "beneathText",
        (1, 0) => "docEnd",
        (1, 1) => "sectEnd",
        _ => return Err(BAD),
    };
    NoteOptions::new(
        NoteOptions::FORMATS
            .get(form.number_style as usize)
            .ok_or(BAD)?,
        form.start as usize,
        NoteOptions::RESTARTS
            .get(form.restart as usize)
            .ok_or(BAD)?,
        position,
    )
}
pub(super) fn preview(ui: &EditorWindow, add: bool) {
    let mut form = ui.get_research();
    if add {
        if let Some(sample) = GALLERY.get(form.gallery as usize) {
            let start = form.anchor.min(form.caret) as usize;
            let end = form.anchor.max(form.caret) as usize;
            let mut expression = form.formula.to_string();
            if expression.get(start..end).is_none() {
                return;
            }
            expression.replace_range(start..end, sample);
            form.caret = (start + sample.len()) as i32;
            form.anchor = form.caret;
            form.formula = expression.into();
            ui.set_research(form.clone());
        }
    }
    let result = equation_preview(&form.formula, form.rtl).and_then(|page| {
        let (image, _) = render(&page, 1.5, 1., 0)?;
        Ok((image, page.text))
    });
    tracing::trace!(
        success = result.is_ok(),
        gallery = add,
        "Rendered math preview"
    );
    let (image, description) = result.unwrap_or_else(|_| {
        (
            Image::default(),
            if ui.get_ui_rtl() {
                "أكمل المعادلة لمعاينتها"
            } else {
                "Complete the expression to preview it"
            }
            .to_owned(),
        )
    });
    ui.set_math_description(description.into());
    ui.set_math_preview(image);
}

/// Where the mark of this note is, in the text or in a table: the paragraph
/// and the place after the mark.
fn mark_of(edit: &EditSession, id: &str) -> Option<(ParagraphAt, usize)> {
    edit.selection_paragraphs().find_map(|(at, p)| {
        let mut end = 0;
        let mut runs = p.runs.iter();
        let found = runs.any(|r| {
            end += r.text.len();
            r.format.note.as_deref() == Some(id)
        });
        found.then_some((at, end))
    })
}

impl EditorController {
    /// The note whose mark is beside the caret.
    fn note_here(&self) -> Option<std::sync::Arc<str>> {
        let pos = self.cursor.range.focus;
        let note = self.edit.note_at((pos.block, self.cursor.cell), pos.offset);
        note.map(|(id, _)| id)
    }
    fn note_choices(&self, ui: &EditorWindow, form: &mut ResearchForm) {
        let pos = self.cursor.range.focus;
        let end = form.note_kind == 1;
        let opt = &self.edit.section(self.edit.section_of(pos.block)).notes[usize::from(end)];
        form.number_style = NoteOptions::FORMATS
            .iter()
            .position(|&k| k == opt.format)
            .unwrap_or_default() as i32;
        form.start = opt.start as i32;
        form.restart = NoteOptions::RESTARTS
            .iter()
            .position(|&k| k == opt.restart)
            .unwrap_or_default() as i32;
        form.place = i32::from(matches!(opt.position, "sectEnd" | "beneathText"));
        let notes = note_list(&self.edit, end);
        let active = self.note_here();
        form.choice = notes
            .iter()
            .position(|(id, _)| Some(*id) == active.as_deref())
            .unwrap_or_default() as i32;
        ui.set_research_choices(model(
            notes.into_iter().map(|(_, label)| label.into()).collect(),
        ));
    }
    pub(super) fn research_command(
        &mut self,
        ui: &EditorWindow,
        open: bool,
        action: &str,
    ) -> Result<()> {
        if self.in_margin()
            || self.restricted
            || self.view_only.is_some()
            || self.cursor.cell.is_some()
        {
            return Err(RESTRICTED);
        }
        let pos = self.cursor.range.focus;
        if open {
            self.leave_picture();
            let mut form = ResearchForm {
                mode: action.into(),
                columns: 2,
                start: 1,
                ..Default::default()
            };
            match action {
                "notes" => {
                    let end = self.note_here().is_some_and(|id| id.starts_with("end:"));
                    form.note_kind = i32::from(end);
                    self.note_choices(ui, &mut form);
                }
                "sources" => {
                    let (entries, style) = self.edit.sources()?;
                    form.style = style as i32;
                    form.choice = i32::from(!entries.is_empty());
                    sources(ui, &mut form, &entries);
                }
                "index" | "authorities" => {
                    let (a, b) = self.cursor.range.ordered();
                    if a.block == b.block {
                        form.title = self
                            .text()?
                            .get(a.offset..b.offset)
                            .unwrap_or_default()
                            .into();
                    }
                }
                "equation" => {
                    let (formula, rtl, display) = self
                        .edit
                        .equation_at(pos)
                        .unwrap_or_else(|| (String::new(), ui.get_state().rtl, false));
                    form.formula = formula.into();
                    form.rtl = rtl;
                    form.display = display;
                }
                _ => return Err(BAD),
            }
            ui.set_research(form);
            match action {
                "equation" => preview(ui, false),
                "sources" => source_preview(ui),
                _ => {}
            }
            ui.set_dialog("research".into());
            return Ok(());
        }
        let mut form = ui.get_research();
        let end = form.note_kind == 1;
        let mut keep = false;
        let before = self.text()?.len();
        match action {
            "note-type" => {
                form.note = "".into();
                self.note_choices(ui, &mut form);
                keep = true;
            }
            "note-edit" => {
                let notes = note_list(&self.edit, end);
                let id = notes.get(form.choice as usize).ok_or(BAD)?.0;
                form.title = self.edit.note_text(id).ok_or(BAD)?.into();
                form.note = id.into();
                keep = true;
            }
            "note-go" => {
                let notes = note_list(&self.edit, end);
                let id = notes.get(form.choice as usize).ok_or(BAD)?.0;
                let ((block, cell), offset) = mark_of(&self.edit, id).ok_or(BAD)?;
                self.layout.ensure_all(self.edit.document())?;
                self.caret_at(DocPos::new(block, offset));
                self.cursor.cell = cell;
                self.viewed = None;
                self.edit.break_typing_coalesce();
                ui.set_dialog("".into());
                return Ok(());
            }
            "note-save" => self.edit.set_note(&form.note, &form.title)?,
            "note-format" => self.edit.set_note_options(end, options(&form)?)?,
            "note-insert" => self.edit.edit_together(|e| {
                e.set_note_options(end, options(&form)?)?;
                e.insert_note(pos, end, &form.title)
            })?,
            "note-one" | "note-all" => {
                let id = if action == "note-one" {
                    Some(
                        note_list(&self.edit, end)
                            .get(form.choice as usize)
                            .ok_or(BAD)?
                            .0
                            .to_owned(),
                    )
                } else {
                    None
                };
                self.edit.convert_notes(end, id.as_deref())?;
            }
            "source-select" | "source-save" | "source-delete" | "source-import" | "cite"
            | "bibliography" => {
                let (mut entries, old_style) = self.edit.sources()?;
                let style = *CitationStyle::ALL.get(form.style as usize).ok_or(BIB)?;
                let index = (form.choice - 1) as usize;
                match action {
                    "source-save" => {
                        let mut source = entries.get(index).cloned().unwrap_or_default();
                        fill(kind_of(&form)?, &form, &mut source);
                        if let Some(old) = entries.get_mut(index) {
                            *old = source;
                        } else {
                            entries.push(source);
                            form.choice = entries.len() as i32;
                        }
                    }
                    "source-delete" => {
                        if index >= entries.len() {
                            return Err(BIB);
                        }
                        entries.remove(index);
                    }
                    "source-import" => {
                        use std::io::Read;
                        let mut text = String::new();
                        let path = Path::new(form.bib_file.trim().trim_matches('"'));
                        if !has_extension(path, &["bib"]) {
                            return Err(BIB);
                        }
                        std::fs::File::open(path)
                            .map_err(|_| BIB)?
                            .take(4 * 1024 * 1024 + 1)
                            .read_to_string(&mut text)
                            .map_err(|_| BIB)?;
                        form.choice = entries.len() as i32 + 1;
                        entries.extend(bibtex(&text)?);
                    }
                    _ => (),
                }
                if action != "source-select" {
                    self.edit.edit_together(|e| {
                        if old_style != style || action.starts_with("source-") {
                            e.save_sources(&entries, style)?;
                        }
                        if action == "cite" {
                            e.cite(pos, &entries.get(index).ok_or(BIB)?.tag)?;
                        }
                        if action == "bibliography" {
                            e.make_listing(Listing::Bibliography)?;
                        }
                        e.refresh_listings()
                    })?;
                }
                keep = action.starts_with("source-");
                if keep {
                    sources(ui, &mut form, &entries);
                }
            }
            "mark-xe" => self
                .edit
                .mark_index(pos, &form.title, &form.subentry, &form.cross)?,
            "mark-ta" => self
                .edit
                .mark_authority(pos, &form.title, (form.category + 1) as u8)?,
            "build-index" => self.edit.make_listing(Listing::Index(form.columns as u8))?,
            "toa" => self.edit.make_listing(Listing::Authorities)?,
            "apply-equation" => {
                self.edit
                    .set_equation(pos, &form.formula, form.rtl, form.display)?
            }
            _ => return Err(BAD),
        }
        if keep {
            ui.set_research(form);
            if action.starts_with("source-") {
                source_preview(ui);
            }
        } else {
            ui.set_dialog("".into());
        }
        let after = self.text().unwrap_or_default();
        let mut offset = (pos.offset + after.len().saturating_sub(before)).min(after.len());
        while !after.is_char_boundary(offset) {
            offset -= 1;
        }
        if !keep || !matches!(action, "source-select" | "note-type" | "note-edit") {
            self.caret_at(DocPos::new(
                pos.block.min(self.edit.block_count() - 1),
                offset,
            ));
        }
        Ok(())
    }
}
