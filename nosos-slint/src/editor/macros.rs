// SPDX-License-Identifier: MPL-2.0
//! Quick macros: steps that were recorded under a name, to play them again as
//! one step to undo. They are data, not a program. See [`steps`] for all that
//! they can do.
use super::*;
use crate::MacroForm;
use nosos_core::edit::{Clear, TextMatch, TextTool};
use slint::Model;
use steps::{good_name, Library, Macro, Step, MOST_MACROS, MOST_STEPS};

mod steps;

pub(super) const NAME_NEEDED: &str = "a macro needs a name";
pub(super) const NAME_TAKEN: &str = "a macro has this name";
pub(super) const NOTHING_RECORDED: &str = "no step was recorded";
pub(super) const NOT_CHOSEN: &str = "no macro is chosen";
pub(super) const TOO_MANY: &str = "there are too many macros";
pub(super) const CLOSE_MARGIN: &str = "a macro that replaces needs the text";
pub(super) const STYLE_MISSING: &str = "a macro has a style the document lacks";
pub(super) const RECORDING: &str = "a macro is being recorded";
pub(super) const NOT_READ: &str = "the macros are of another version";

/// The document as it is, to see whether a command changed it: whether its
/// header is open, and the versions of what is open and of the text.
type Version = (bool, u64, u64);

#[derive(Debug)]
struct Recorded {
    step: Step,
    before: Version,
    after: Version,
}

/// The macro that is being recorded.
#[derive(Debug, Default)]
struct Recording {
    steps: Vec<Recorded>,
    /// Steps that were undone, to come back when that is taken back.
    undone: Vec<Vec<Recorded>>,
    /// The user knows that the last changes are not in it.
    told: bool,
}

#[derive(Debug, Default)]
pub(super) struct Recorder {
    now: Option<Recording>,
}

impl Recorder {
    pub fn recording(&self) -> bool {
        self.now.is_some()
    }

    /// The recording goes on in another document, which has versions of its
    /// own: an undo there takes back none of these steps.
    pub fn go_on(&mut self) -> Self {
        let mut own = std::mem::take(self);
        if let Some(now) = &mut own.now {
            now.undone.clear();
            for step in &mut now.steps {
                step.before = step.after
            }
        }
        own
    }
}

/// What a command is compared with, to record it.
pub(super) struct Before {
    version: Version,
    picture: bool,
}

/// The steps for the list of the dialog.
fn told<'a>(steps: impl Iterator<Item = &'a Step>, arabic: bool) -> ModelRc<SharedString> {
    let lines = steps
        .enumerate()
        .map(|(i, step)| format!("{}. {}", i + 1, step.told(arabic)).into());
    model(lines.collect())
}

impl EditorController {
    fn version(&self) -> Version {
        let open = self.in_margin();
        (open, self.edit.revision(), self.body().revision())
    }

    /// Nothing while no macro is recorded.
    pub(super) fn before_step(&self) -> Option<Before> {
        self.macros.now.as_ref()?;
        Some(Before {
            version: self.version(),
            picture: self.has_picture(),
        })
    }

    /// Put a command that worked in the macro that is being recorded.
    pub(super) fn record(&mut self, ui: &EditorWindow, cmd: &str, arg: &str, before: Before) {
        let after = self.version();
        let changed = after != before.version;
        // What a command does to a picture is not a step.
        let step = if before.picture {
            None
        } else {
            self.step_of(ui, cmd, arg)
        };
        let Some(now) = &mut self.macros.now else {
            return;
        };
        let say = |en, ar| Some(if ui.get_ui_rtl() { ar } else { en });
        match (cmd, step) {
            ("undo", _) => {
                let made = |s: &Recorded| s.before == after && s.after != s.before;
                if let Some(at) = now.steps.iter().rposition(made) {
                    let gone = now.steps.split_off(at);
                    now.undone.push(gone);
                }
            }
            ("redo", _) => {
                let first = now.undone.last().and_then(|gone| gone.first());
                if first.is_some_and(|s| s.after == after) {
                    now.steps.extend(now.undone.pop().into_iter().flatten());
                }
            }
            (_, Some(_)) if now.steps.len() >= MOST_STEPS => {
                self.hint = say(
                    "A quick macro has 200 steps at most. This step was not recorded.",
                    "لا يزيد الماكرو السريع على 200 خطوة. لم تُسجَّل هذه الخطوة.",
                );
            }
            (_, Some(step)) => {
                tracing::debug!(steps = now.steps.len() + 1, "recorded a macro step");
                now.steps.push(Recorded {
                    step,
                    before: before.version,
                    after,
                });
                now.undone.clear();
                now.told = false;
            }
            (_, None) if changed => {
                now.undone.clear();
                if !std::mem::replace(&mut now.told, true) {
                    self.hint = say(
                        "This change is not in the macro. It records formatting, styles, Replace all and text clean-up.",
                        "هذا التغيير ليس في الماكرو. يُسجَّل التنسيق والأنماط و«استبدال الكل» وتنظيف النص.",
                    );
                }
            }
            _ => {}
        }
    }

    /// The step that does again what a command just did, if there is one.
    fn step_of(&self, ui: &EditorWindow, cmd: &str, arg: &str) -> Option<Step> {
        let ink = |color| Step::set("ink", &inks::digits(color));
        match cmd {
            // How it is now, so that playing it twice does not turn it back.
            "bold" | "italic" | "underline" | "strike" | "superscript" | "subscript" | "caps"
            | "small-caps" => {
                let now = self.run().ok()?;
                let on = match cmd {
                    "bold" => now.bold,
                    "italic" => now.italic,
                    "underline" => now.underline,
                    "strike" => now.strike || now.double_strike,
                    "superscript" => now.script == Script::Above,
                    "subscript" => now.script == Script::Below,
                    "caps" => now.caps,
                    _ => now.small_caps,
                };
                Step::switch(cmd, on)
            }
            "bullet" | "decimal" => {
                let kind = list_kind(self.edit.document(), self.paragraph().ok()?);
                Step::set("list", kind)
            }
            "to-left" | "to-right" => {
                let at_end = self.paragraph().ok()?.format.align.as_ref() == "end";
                Step::set(if at_end { "end-align" } else { "start" }, "")
            }
            "font-pick" => {
                let name = ["font", "font-latin", "font-arabic"];
                let script = usize::try_from(ui.get_font_script()).ok()?;
                Step::set(name.get(script)?, &fonts::known_font(arg))
            }
            "size" | "font-size" => {
                let name = ["size", "size-latin", "size-arabic"];
                let script = match cmd {
                    "size" => 0,
                    _ => usize::try_from(ui.get_font_script()).ok()?,
                };
                let size = fonts::typed_size(arg).ok()?;
                Step::set(name.get(script)?, &size.to_string())
            }
            "font" => Step::set(cmd, arg.trim()),
            "ink" => ink(inks::read(arg)?),
            "ink-auto" => Step::set("ink", "auto"),
            // Another document has other colours in its theme.
            "ink-theme" => {
                let colors = &self.body().document().theme_colors;
                ink(colors.get(arg.parse::<usize>().ok()?)?.color)
            }
            "highlight" | "underline-color" => match inks::read(arg) {
                Some(color) => Step::set(cmd, &inks::digits(color)),
                None => Step::set(cmd, arg),
            },
            "style" => self.style_step(arg),
            // A step has words alone, and not a pattern or a look.
            "replace-all" if !Self::plain_search(ui) => None,
            "replace-all" => Step::replace(
                &ui.get_find_text(),
                &ui.get_replace_text(),
                ui.get_find_exact(),
                ui.get_find_whole(),
            ),
            // These are written as steps, and are no commands.
            "list" | "font-latin" | "font-arabic" | "size-latin" | "size-arabic" => None,
            _ => Step::set(cmd, arg),
        }
    }

    /// The styles of Word have the same name in every document, but not the
    /// same id.
    fn style_step(&self, key: &str) -> Option<Step> {
        let Some(id) = key.strip_prefix('=') else {
            return Step::set("style", key);
        };
        let styles = self.edit.styles();
        if id == styles.plain().as_ref() {
            return Step::set("heading", "0");
        }
        let name = styles.name(id).map(|name| format!("+{name}"));
        let everywhere = name.filter(|name| {
            let kind = self.edit.style_kind(name);
            kind.is_ok() && kind == self.edit.style_kind(key)
        });
        Step::set("style", everywhere.as_deref().unwrap_or(key))
    }

    /// Do the steps for what is selected, or else for the paragraph with the
    /// caret, as one step to undo. When one cannot be done, none is.
    fn play(&mut self, steps: &[Step]) -> Result<()> {
        self.edit.ensure_editable()?;
        let replaces = |step: &Step| matches!(step, Step::Replace { .. });
        if self.in_margin() && steps.iter().any(replaces) {
            return Err(CLOSE_MARGIN);
        }
        self.leave_picture();
        self.typing = None;
        let selected = !self.cursor.range.is_collapsed() || self.multiple() || self.has_cells();
        let own = self.edit.begin_group();
        let done = steps.iter().try_for_each(|step| {
            if selected {
                self.play_step(step).map(|_| ())
            } else {
                self.play_in_paragraph(step)
            }
        });
        if own {
            self.edit.end_group();
        }
        done
    }

    /// Do a step for the whole paragraph. The caret stays beside its letter.
    fn play_in_paragraph(&mut self, step: &Step) -> Result<()> {
        let (block, cell) = (self.cursor.range.focus.block, self.cursor.cell);
        let text = self.text()?;
        let marker = self.marker_at(block, cell);
        let caret = self.cursor.range.focus.offset.clamp(marker, text.len());
        self.cursor.range =
            DocRange::new(DocPos::new(block, marker), DocPos::new(block, text.len()));
        let changed = self.play_step(step)?;
        let now = self.text()?;
        // The number of a list may have come or gone.
        let start = self.marker_at(block, cell);
        let place = if matches!(step, Step::Set("change-case", _)) {
            // Capitals can have other lengths than small letters.
            let letters = text[marker..caret].chars().count();
            let mut after = now[start..].char_indices();
            after.nth(letters).map_or(now.len(), |(i, _)| start + i)
        } else {
            let place = text_tools::moved(&changed, (block, cell), caret);
            (place.saturating_sub(marker) + start).min(now.len())
        };
        self.cursor.range = DocRange::collapsed(DocPos::new(block, place));
        self.cursor.forget();
        Ok(())
    }

    /// Gives the pieces of text that were replaced.
    fn play_step(&mut self, step: &Step) -> Result<Vec<(TextMatch, Range<usize>)>> {
        let mut run = RunFormatPatch::default();
        match step {
            Step::Switch(name, on) => {
                let on = *on;
                let script = |own| Some(if on { own } else { Script::None });
                match *name {
                    "bold" => run.bold = Some(on),
                    "italic" => run.italic = Some(on),
                    "underline" => run.underline = Some(on),
                    "strike" => run.strike = Some(on),
                    "superscript" => run.script = script(Script::Above),
                    "subscript" => run.script = script(Script::Below),
                    "caps" => run.caps = Some(on),
                    "small-caps" => run.small_caps = Some(on),
                    _ => return Err("unknown command"),
                }
                self.restyle(run, Default::default())?
            }
            Step::Replace {
                find,
                with,
                exact,
                whole,
            } => {
                let query = Query::new(find, *exact, *whole).ok_or("unknown command")?;
                return self.replace_words(&query, with);
            }
            Step::Set(name, value) => match *name {
                "font" => self.restyle(Self::font_patch(0, value)?, Default::default())?,
                "font-latin" => self.restyle(Self::font_patch(1, value)?, Default::default())?,
                "font-arabic" => self.restyle(Self::font_patch(2, value)?, Default::default())?,
                "size-latin" => {
                    run.latin_size = Some(fonts::typed_size(value)?);
                    self.restyle(run, Default::default())?
                }
                "size-arabic" => {
                    run.cs_size = Some(fonts::typed_size(value)?);
                    self.restyle(run, Default::default())?
                }
                "ink" => {
                    run.color = Some(match value.as_str() {
                        "auto" => None,
                        own => Some(inks::read(own).ok_or(inks::BAD_INK)?),
                    });
                    self.restyle(run, Default::default())?
                }
                "list" => {
                    let kind = list_kind(self.edit.document(), self.paragraph()?);
                    if kind != value {
                        self.make_list(value)?
                    }
                }
                "style" => self.take_style(value).map_err(|error| match error {
                    nosos_core::NO_STYLE => STYLE_MISSING,
                    error => error,
                })?,
                "heading" => {
                    let level = value.parse().map_err(|_| "invalid heading level")?;
                    let key = self.edit.styles().heading(level);
                    self.take_style(&key)?
                }
                "clear-format" => self.clear_formatting()?,
                "clear-characters" => self.clear_layer(Clear::Characters)?,
                "clear-paragraphs" => self.clear_layer(Clear::Paragraphs)?,
                "clear-all" => self.clear_layer(Clear::All)?,
                "change-case" => self.turn_case(value)?,
                "text-tool" => {
                    let tool = TextTool::named(value).ok_or("unknown command")?;
                    return self.use_text_tool(tool);
                }
                name => self.format(name, value)?,
            },
        }
        Ok(vec![])
    }

    /// Replace the words in the whole document. The selection stays.
    fn replace_words(
        &mut self,
        query: &Query,
        with: &str,
    ) -> Result<Vec<(TextMatch, Range<usize>)>> {
        let mut found = replace::matches_in(query, self.edit.document());
        if !self.show_hidden {
            found.retain(|piece| !self.hides(piece));
        }
        let (done, _) = self.edit.replace_everywhere(
            &found,
            |doc| Ok(replace::matches_in(query, doc)),
            |text, range| query.replacement(text, range, with),
        )?;
        if !done.is_empty() {
            self.viewed = None;
        }
        self.follow_text(&done);
        Ok(done)
    }

    /// Whether some of this text is hidden.
    fn hides(&self, piece: &TextMatch) -> bool {
        let mut at = 0;
        let runs = self.selected_paragraph(piece.at).map(|p| &p.runs);
        runs.into_iter().flatten().any(|run| {
            let start = at;
            at += run.text.len();
            run.format.hidden && start < piece.end && piece.start < at
        })
    }

    fn library(&self) -> Result<Library> {
        let folder = self.settings.as_deref();
        let folder = folder.ok_or(crate::settings::MACROS_NOT_READ)?;
        Library::read(&crate::settings::macros(folder)?).ok_or(NOT_READ)
    }

    /// Change the macros that are kept now, also by another window.
    fn change_library<T>(&self, change: impl FnOnce(&mut Library) -> Result<T>) -> Result<T> {
        let folder = self.settings.as_deref();
        let folder = folder.ok_or(crate::settings::MACROS_NOT_KEPT)?;
        crate::settings::change_macros(folder, |text| {
            let mut all = Library::read(text).ok_or(NOT_READ)?;
            let done = change(&mut all)?;
            Ok((all.text(), done))
        })
    }

    /// Fill the dialog. The macro of this name is chosen, or the first.
    fn show_macros(&self, ui: &EditorWindow, name: &str) -> Result<()> {
        let arabic = ui.get_ui_rtl();
        let mut form = MacroForm::default();
        if let Some(now) = &self.macros.now {
            form.recording = true;
            form.steps = told(now.steps.iter().map(|s| &s.step), arabic);
        } else {
            let all = self.library()?;
            let chosen = all.named(name).unwrap_or(0);
            if let Some(one) = all.macros.get(chosen) {
                form.name = one.name.as_str().into();
                form.steps = told(one.steps.iter(), arabic);
            }
            form.chosen = chosen as i32;
            let names = all.macros.iter().map(|one| one.name.as_str().into());
            form.names = model(names.collect());
        }
        ui.set_macro_form(form);
        Ok(())
    }

    pub(super) fn macro_command(&mut self, ui: &EditorWindow, cmd: &str) -> Result<()> {
        let form = ui.get_macro_form();
        // By its name: another window may have changed the list.
        let chosen = usize::try_from(form.chosen).ok();
        let chosen = chosen.and_then(|at| form.names.row_data(at));
        let say = |en, ar| Some(if ui.get_ui_rtl() { ar } else { en });
        if self.macros.now.is_some() && matches!(cmd, "macro-run" | "macro-rename" | "macro-delete")
        {
            return Err(RECORDING);
        }
        match cmd {
            "macros" => {
                self.show_macros(ui, "")?;
                ui.set_dialog("macros".into());
            }
            "macro-show" => self.show_macros(ui, &chosen.unwrap_or_default())?,
            "macro-record" => {
                self.edit.ensure_editable()?;
                if self.macros.now.is_none() {
                    self.macros.now = Some(Default::default());
                    self.log_feature("quick macro: recording");
                }
                ui.set_dialog("".into());
                self.hint = say(
                    "Recording a quick macro. Format or clean up text, then choose Stop recording in the status bar.",
                    "يجري تسجيل ماكرو سريع. نسّق النص أو نظّفه، ثم اختر «إيقاف التسجيل» في شريط الحالة.",
                );
            }
            "macro-save" => {
                let now = self.macros.now.as_ref().ok_or(NOTHING_RECORDED)?;
                if now.steps.is_empty() {
                    return Err(NOTHING_RECORDED);
                }
                let name = good_name(&form.name).ok_or(NAME_NEEDED)?;
                let steps: Vec<Step> = now.steps.iter().map(|s| s.step.clone()).collect();
                let count = steps.len();
                self.change_library(|all| {
                    if all.named(&name).is_some() {
                        return Err(NAME_TAKEN);
                    }
                    if all.macros.len() >= MOST_MACROS {
                        return Err(TOO_MANY);
                    }
                    let name = name.clone();
                    all.macros.push(Macro { name, steps });
                    Ok(())
                })?;
                self.macros.now = None;
                tracing::info!(steps = count, "kept a quick macro");
                self.log_feature("quick macro: saved");
                self.show_macros(ui, &name)?;
                self.hint = say("The macro is saved.", "حُفظ الماكرو.");
            }
            "macro-discard" => {
                if self.macros.now.take().is_some() {
                    self.log_feature("quick macro: discarded");
                }
                ui.set_dialog("".into());
            }
            "macro-run" => {
                let name = chosen.ok_or(NOT_CHOSEN)?;
                let mut all = self.library()?;
                let at = all.named(&name).ok_or(NOT_CHOSEN)?;
                let steps = all.macros.swap_remove(at).steps;
                let revision = self.edit.revision();
                let done = self.play(&steps);
                tracing::info!(
                    steps = steps.len(),
                    success = done.is_ok(),
                    "played a quick macro"
                );
                self.log_feature(if done.is_ok() {
                    "quick macro: played"
                } else {
                    "quick macro: not played"
                });
                done?;
                ui.set_dialog("".into());
                self.hint = if self.edit.revision() == revision {
                    say(
                        "The macro changed nothing here.",
                        "لم يغيّر الماكرو شيئًا هنا.",
                    )
                } else {
                    say(
                        "The macro was played. Undo takes all of it back at once.",
                        "شُغّل الماكرو. يلغيه «تراجع» كله مرة واحدة.",
                    )
                };
            }
            "macro-rename" => {
                let old = chosen.ok_or(NOT_CHOSEN)?;
                let name = good_name(&form.name).ok_or(NAME_NEEDED)?;
                self.change_library(|all| {
                    let at = all.named(&old).ok_or(NOT_CHOSEN)?;
                    // Its own name in other letters is no other macro.
                    if all.named(&name).is_some_and(|other| other != at) {
                        return Err(NAME_TAKEN);
                    }
                    all.macros[at].name = name.clone();
                    Ok(())
                })?;
                self.show_macros(ui, &name)?;
                self.hint = say("The macro has its new name.", "تغيّر اسم الماكرو.");
            }
            "macro-delete" => {
                let name = chosen.ok_or(NOT_CHOSEN)?;
                self.change_library(|all| {
                    let at = all.named(&name).ok_or(NOT_CHOSEN)?;
                    all.macros.remove(at);
                    Ok(())
                })?;
                self.log_feature("quick macro: deleted");
                self.show_macros(ui, "")?;
                self.hint = say("The macro is deleted.", "حُذف الماكرو.");
            }
            _ => return Err("unknown command"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nosos_core::Run;

    type Editor = Rc<RefCell<EditorController>>;

    fn folder(name: &str) -> PathBuf {
        let name = format!("nosos-macros-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }
    fn show(paragraphs: &[&str], folder: &Path) -> (EditorWindow, Editor) {
        thread_local!(static READY: () = i_slint_backend_testing::init_no_event_loop());
        READY.with(|_| ());
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks = paragraphs
            .iter()
            .map(|text| {
                Block::Paragraph(Box::new(Paragraph {
                    runs: vec![Run {
                        text: (*text).into(),
                        format: Default::default(),
                        picture: None,
                    }],
                    format: Default::default(),
                }))
            })
            .collect();
        let ui = EditorWindow::new().unwrap();
        let mut editor = EditorController::new(EditSession::from_document(doc), None).unwrap();
        editor.settings = Some(folder.to_owned());
        let editor = editor.attach(&ui);
        ui.set_ui_rtl(false);
        ui.show().unwrap();
        (ui, editor)
    }
    fn send(ui: &EditorWindow, cmd: &str, arg: &str) {
        ui.invoke_dispatch(cmd.into(), arg.into());
    }
    fn select(editor: &Editor, block: usize, bytes: Range<usize>) {
        let mut e = editor.borrow_mut();
        e.cursor = Cursor::at(DocPos::new(block, bytes.end));
        e.cursor.range.anchor.offset = bytes.start;
        e.typing = None;
    }
    fn text(editor: &Editor) -> String {
        editor.borrow().edit.full_text()
    }
    fn paragraph(editor: &Editor, block: usize) -> Paragraph {
        match &editor.borrow().edit.document().blocks[block] {
            Block::Paragraph(p) => (**p).clone(),
            _ => panic!("no paragraph"),
        }
    }
    fn bold(editor: &Editor, block: usize) -> bool {
        paragraph(editor, block).runs.iter().all(|r| r.format.bold)
    }
    fn named(ui: &EditorWindow, name: &str) {
        let mut form = ui.get_macro_form();
        form.name = name.into();
        ui.set_macro_form(form);
    }
    fn names(ui: &EditorWindow) -> Vec<String> {
        let all = ui.get_macro_form().names;
        all.iter().map(|name| name.to_string()).collect()
    }
    fn steps(ui: &EditorWindow) -> Vec<String> {
        let all = ui.get_macro_form().steps;
        let plain = all
            .iter()
            .map(|step| step.replace(['\u{2068}', '\u{2069}'], ""));
        plain.collect()
    }
    /// The steps recorded so far, as the dialog shows them.
    fn recorded(ui: &EditorWindow) -> Vec<String> {
        send(ui, "macros", "");
        assert!(ui.get_macro_form().recording);
        send(ui, "cancel", "");
        steps(ui)
    }
    fn keep(folder: &Path, macros: &str) {
        let text = format!("nosos-macros 1\n{macros}");
        crate::settings::change_macros(folder, |_| Ok((text, ()))).unwrap();
    }

    #[test]
    fn a_macro_is_recorded_named_played_and_undone_at_once() {
        for arabic in [false, true] {
            let folder = folder(if arabic { "ar" } else { "en" });
            let (ui, editor) = show(&["one  two", "three  four"], &folder);
            ui.set_ui_rtl(arabic);
            send(&ui, "macros", "");
            assert_eq!(ui.get_dialog(), "macros");
            assert!(names(&ui).is_empty() && steps(&ui).is_empty());
            send(&ui, "macro-record", "");
            assert!(ui.get_macro_recording() && ui.get_dialog().is_empty());

            select(&editor, 0, 0..8);
            send(&ui, "bold", "");
            send(&ui, "text-tool", "spaces");
            send(&ui, "center", "");
            ui.set_find_text("two".into());
            ui.set_replace_text("2".into());
            send(&ui, "replace-all", "");
            assert_eq!(text(&editor), "one 2\nthree  four");

            send(&ui, "macros", "");
            assert!(ui.get_macro_form().recording);
            let expected = if arabic {
                [
                    "1. غامق: تشغيل",
                    "2. تنظيف النص: إزالة المسافات الزائدة",
                    "3. توسيط",
                    "4. استبدال الكل: two ⟵ 2",
                ]
            } else {
                [
                    "1. Bold: on",
                    "2. Clean up text: Remove extra spaces",
                    "3. Center",
                    "4. Replace all: two ⟶ 2",
                ]
            };
            assert_eq!(steps(&ui), expected);
            // It needs a name.
            send(&ui, "macro-save", "");
            assert!(ui.get_macro_recording());
            let said = ui.get_notice();
            assert_eq!(said, explained(NAME_NEEDED, arabic).unwrap());
            named(&ui, " تقرير 1 ");
            send(&ui, "macro-save", "");
            assert!(!ui.get_macro_recording());
            assert_eq!(names(&ui), ["تقرير 1"]);
            assert_eq!(steps(&ui), expected);
            send(&ui, "cancel", "");

            while editor.borrow().edit.can_undo() {
                send(&ui, "undo", "");
            }
            assert_eq!(text(&editor), "one  two\nthree  four");
            assert!(!bold(&editor, 0));

            // With only a caret, it is for the paragraph of the caret.
            select(&editor, 1, 7..7);
            send(&ui, "macros", "");
            send(&ui, "macro-run", "");
            assert_eq!(ui.get_dialog(), "");
            assert_eq!(text(&editor), "one  2\nthree four");
            assert!(!bold(&editor, 0) && bold(&editor, 1));
            assert_eq!(&*paragraph(&editor, 1).format.align, "center");
            // Still before "four".
            let caret = editor.borrow().cursor.range;
            assert_eq!(caret, DocRange::collapsed(DocPos::new(1, 6)));

            send(&ui, "undo", "");
            assert_eq!(text(&editor), "one  two\nthree  four");
            assert!(!bold(&editor, 1) && !editor.borrow().edit.can_undo());
            send(&ui, "redo", "");
            assert_eq!(text(&editor), "one  2\nthree four");
            // Again: on stays on, and nothing is left to change.
            let revision = editor.borrow().edit.revision();
            send(&ui, "macros", "");
            send(&ui, "macro-run", "");
            assert!(bold(&editor, 1));
            assert_eq!(text(&editor), "one  2\nthree four");
            assert!(editor.borrow().edit.revision() >= revision);
            ui.hide().unwrap();
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn typing_is_not_recorded_and_undo_takes_a_step_out() {
        let folder = folder("undo");
        let (ui, editor) = show(&["one two"], &folder);
        send(&ui, "macro-record", "");
        select(&editor, 0, 0..3);
        send(&ui, "bold", "");
        send(&ui, "italic", "");
        send(&ui, "text", "x");
        assert!(ui.get_notice().contains("not in the macro"));
        // That is said once.
        send(&ui, "text", "y");
        assert!(!ui.get_notice().contains("not in the macro"));
        assert_eq!(recorded(&ui), ["1. Bold: on", "2. Italic: on"]);
        while text(&editor) != "one two" {
            send(&ui, "undo", "");
        }
        assert_eq!(recorded(&ui).len(), 2);
        send(&ui, "undo", "");
        assert_eq!(recorded(&ui), ["1. Bold: on"]);
        send(&ui, "redo", "");
        assert_eq!(recorded(&ui), ["1. Bold: on", "2. Italic: on"]);
        send(&ui, "undo", "");
        send(&ui, "undo", "");
        assert!(recorded(&ui).is_empty());
        send(&ui, "macros", "");
        send(&ui, "macro-save", "");
        assert_eq!(ui.get_notice(), explained(NOTHING_RECORDED, false).unwrap());
        send(&ui, "macro-discard", "");
        assert!(!ui.get_macro_recording());
        assert!(!folder.join("macros.txt").exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Nothing that reaches out of the text can be in a macro.
    #[test]
    fn only_changes_of_text_and_look_are_steps() {
        let folder = folder("steps");
        let (ui, editor) = show(&["text"], &folder);
        ui.set_find_text("".into());
        for (cmd, arg) in [
            ("open", ""),
            ("write", "C:\\a.docx"),
            ("save", ""),
            ("save-as", ""),
            ("export", ""),
            ("print", ""),
            ("link", ""),
            ("open-link", ""),
            ("link-save", ""),
            ("paste", ""),
            ("text", "a"),
            ("enter", ""),
            ("delete", ""),
            ("undo", ""),
            ("mail-merge", "export"),
            ("file-tools", "clean"),
            ("file-apply", ""),
            ("template", "letter"),
            ("dictate", ""),
            ("protect", ""),
            ("macros", ""),
            ("macro-run", ""),
            ("change-case", "cycle"),
            // Without words to find there is nothing to replace.
            ("replace-all", ""),
            ("list", "bullet"),
            ("font-arabic", "Amiri"),
        ] {
            assert_eq!(editor.borrow().step_of(&ui, cmd, arg), None, "{cmd}");
        }
        for (cmd, arg, step) in [
            ("ink", "#2686EB", Step::set("ink", "2686eb")),
            ("ink-auto", "", Step::set("ink", "auto")),
            ("highlight", "none", Step::set("highlight", "none")),
            ("size", "١٤", Step::set("size", "14")),
            ("change-case", "upper", Step::set("change-case", "upper")),
            ("heading", "2", Step::set("heading", "2")),
            ("bullet", "", Step::set("list", "")),
        ] {
            assert!(step.is_some(), "{cmd}");
            assert_eq!(editor.borrow().step_of(&ui, cmd, arg), step, "{cmd}");
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Another document may have the style under another id.
    #[test]
    fn a_style_is_recorded_by_its_name() {
        let folder = folder("style");
        let (ui, editor) = show(&["Title"], &folder);
        send(&ui, "style", "+heading 1");
        let e = editor.borrow();
        let all = e.edit.styles().list().unwrap();
        let own = all
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case("heading 1"));
        let own = own.unwrap();
        assert!(own.key.starts_with('='), "{}", own.key);
        let step = e.style_step(&own.key).unwrap();
        assert!(step.told(false).ends_with("\u{2068}Heading 1\u{2069}"));
        assert_ne!(Some(step), Step::set("style", &own.key));
        let plain = format!("={}", e.edit.styles().plain());
        assert_eq!(e.style_step(&plain), Step::set("heading", "0"));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_step_that_cannot_be_done_leaves_the_document_as_it_was() {
        let folder = folder("fails");
        keep(
            &folder,
            "macro\tA\nswitch\tbold\ton\nreplace\tone\ttwo\texact\tpart\nset\tstyle\t=Nowhere\n",
        );
        let (ui, editor) = show(&["one", "one"], &folder);
        let before = editor.borrow().edit.revision();
        send(&ui, "macros", "");
        send(&ui, "macro-run", "");
        assert_eq!(ui.get_notice(), explained(STYLE_MISSING, false).unwrap());
        assert_eq!(text(&editor), "one\none");
        assert!(!bold(&editor, 0));
        assert_eq!(editor.borrow().edit.revision(), before);
        assert!(!editor.borrow().edit.can_undo());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_macro_that_replaces_waits_for_the_header_to_close() {
        let folder = folder("header");
        keep(&folder, "macro\tA\nreplace\tone\ttwo\texact\tpart\n");
        let (ui, editor) = show(&["one"], &folder);
        send(&ui, "header", "");
        assert!(editor.borrow().in_margin());
        send(&ui, "macros", "");
        send(&ui, "macro-run", "");
        assert_eq!(ui.get_notice(), explained(CLOSE_MARGIN, false).unwrap());
        send(&ui, "cancel", "");
        send(&ui, "margin-close", "");
        send(&ui, "macros", "");
        send(&ui, "macro-run", "");
        assert_eq!(text(&editor), "two");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn every_step_can_be_played() {
        let folder = folder("all");
        let (_ui, editor) = show(&["كتاب one  two", "three"], &folder);
        let mut e = editor.borrow_mut();
        for step in steps::every_step() {
            // One is of a style that only some documents have.
            if step == Step::set("style", "=MyStyle").unwrap() {
                continue;
            }
            for selected in [false, true] {
                e.cursor = Cursor::at(DocPos::new(0, 0));
                if selected {
                    let end = e.edit.paragraph_text(1).map_or(0, |text| text.len());
                    e.cursor.range.focus = DocPos::new(1, end);
                }
                let done = e.transact(|e| e.play(std::slice::from_ref(&step)));
                assert_eq!(done, Ok(()), "{step:?}");
                let text = e.text().unwrap();
                assert!(text.is_char_boundary(e.cursor.range.focus.offset));
            }
        }
        drop(e);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn names_are_changed_and_macros_of_another_window_stay() {
        let folder = folder("names");
        keep(
            &folder,
            "macro\tOne\nswitch\tbold\ton\nmacro\tTwo\nswitch\titalic\ton\n",
        );
        let (ui, _editor) = show(&["text"], &folder);
        send(&ui, "macros", "");
        assert_eq!(names(&ui), ["One", "Two"]);
        assert_eq!(steps(&ui), ["1. Bold: on"]);
        named(&ui, "two");
        send(&ui, "macro-rename", "");
        assert_eq!(ui.get_notice(), explained(NAME_TAKEN, false).unwrap());
        named(&ui, "ONE");
        send(&ui, "macro-rename", "");
        assert_eq!(names(&ui), ["ONE", "Two"]);

        // Another window adds one in the meantime.
        keep(
            &folder,
            "macro\tThree\nswitch\tcaps\ton\nmacro\tONE\nswitch\tbold\ton\nmacro\tTwo\nswitch\titalic\ton\n",
        );
        let mut form = ui.get_macro_form();
        form.chosen = 1;
        ui.set_macro_form(form);
        send(&ui, "macro-show", "");
        assert_eq!(steps(&ui), ["1. Italic: on"]);
        assert_eq!(ui.get_macro_form().name, "Two");
        send(&ui, "macro-delete", "");
        assert_eq!(names(&ui), ["Three", "ONE"]);
        let _ = std::fs::remove_dir_all(folder);
    }
}
