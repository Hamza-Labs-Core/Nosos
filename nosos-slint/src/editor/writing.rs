// SPDX-License-Identifier: MPL-2.0
//! Offline suggestions use the same per-run script, language and no-proof
//! decisions as spelling. The editor keeps logical byte ranges even in RTL.
use super::*;
use crate::{CountValues, Languages, Metadata};
use nosos_core::{
    edit::{Counts, TextMatch},
    properties::Properties,
    Proofing,
};
use nosos_spell::Language;
use slint::Model;

pub(super) const BAD_TAG: &str = "invalid proofing language";
pub(super) const UNREADABLE: &str = "document properties unavailable";
pub(super) const BAD_CUSTOM: &str = "invalid custom properties";
pub(super) const CLEAN: &str = "no grammar suggestions";
pub(super) const NO_SYNONYM: &str = "no synonyms here";
pub(super) const SCRUBBED: &str = "personal properties removed";

#[derive(Debug, PartialEq)]
enum Rule {
    Repeated,
    Spacing,
    Agreement,
    Hamza,
    Punctuation,
}
impl Rule {
    fn label(&self, ar: bool) -> &'static str {
        let (arabic, english) = match self {
            Self::Repeated => ("كلمة مكررة", "Repeated word"),
            Self::Spacing => ("المسافة حول علامة الترقيم", "Punctuation spacing"),
            Self::Agreement => ("المطابقة بين الفاعل والفعل", "Subject and verb agreement"),
            Self::Hamza => ("كتابة الهمزة", "Hamza spelling"),
            Self::Punctuation => ("علامة ترقيم عربية", "Arabic punctuation"),
        };
        if ar {
            arabic
        } else {
            english
        }
    }
}

#[derive(Debug)]
struct Fix {
    range: Range<usize>,
    replacement: String,
    rule: Rule,
}

fn grammar(p: &Paragraph) -> Vec<Fix> {
    let text: String = p.runs.iter().map(|r| r.text.as_str()).collect();
    let mut fixes = Vec::new();
    let mut previous: Option<(usize, String, bool)> = None;
    for (range, word, lang) in spelling::tagged(p, 0..text.len(), true) {
        let arabic = lang == Language::Arabic;
        let lower = crate::settings::dictionary_word(&word).to_lowercase();
        if let Some((end, prior, was_arabic)) = previous {
            let gap = &text[end..range.start];
            if was_arabic == arabic
                && !gap.is_empty()
                && gap.chars().all(|c| matches!(c, ' ' | '\u{a0}'))
            {
                if prior == lower {
                    fixes.push(Fix {
                        range: end..range.end,
                        replacement: String::new(),
                        rule: Rule::Repeated,
                    });
                } else if !arabic {
                    let corrected = match (prior.as_str(), lower.as_str()) {
                        ("he" | "she" | "it", "are") => Some("is"),
                        ("we" | "you" | "they", "is") => Some("are"),
                        ("i", "is" | "are") => Some("am"),
                        ("he" | "she" | "it", "have") => Some("has"),
                        ("we" | "you" | "they" | "i", "has") => Some("have"),
                        ("he" | "she" | "it", "do") => Some("does"),
                        _ => None,
                    };
                    if let Some(corrected) = corrected {
                        fixes.push(Fix {
                            range: range.clone(),
                            replacement: corrected.into(),
                            rule: Rule::Agreement,
                        });
                    }
                }
            }
        }
        if arabic {
            let corrected = match lower.as_str() {
                "الى" => Some("إلى"),
                "انا" => Some("أنا"),
                "ايضا" => Some("أيضًا"),
                "اين" => Some("أين"),
                "لانني" => Some("لأنني"),
                "هؤلاءك" => Some("أولئك"),
                _ => None,
            };
            if let Some(corrected) = corrected {
                fixes.push(Fix {
                    range: range.clone(),
                    replacement: corrected.into(),
                    rule: Rule::Hamza,
                });
            }
        }
        let tail = &text[range.end..];
        let after = tail.trim_start_matches([' ', '\u{a0}']);
        if let Some(mark @ (',' | '.' | ';' | ':' | '?' | '!' | '،' | '؟' | '؛')) =
            after.chars().next()
        {
            let end = range.end + tail.len() - after.len() + mark.len_utf8();
            let converted = match (arabic, mark) {
                (true, ',') => '،',
                (true, '?') => '؟',
                (true, ';') => '؛',
                _ => mark,
            };
            let space = text[end..].chars().next().is_some_and(char::is_alphabetic) && mark != '.';
            if tail.len() != after.len() || mark != converted || space {
                let mut replacement = converted.to_string();
                if space {
                    replacement.push(' ')
                }
                fixes.push(Fix {
                    range: range.end..end,
                    replacement,
                    rule: if mark == converted {
                        Rule::Spacing
                    } else {
                        Rule::Punctuation
                    },
                });
            }
        }
        previous = Some((range.end, lower, arabic));
    }
    fixes
}

fn synonyms(word: &str, lang: Language) -> Vec<SharedString> {
    let plain = crate::settings::dictionary_word(word).to_lowercase();
    let mut choices = Vec::new();
    for line in include_str!("synonyms.txt")
        .lines()
        .filter(|s| !s.starts_with('#'))
    {
        if !line.split_whitespace().any(|w| w == plain) {
            continue;
        }
        for other in line.split_whitespace().filter(|w| *w != plain) {
            if (lang == Language::Arabic) != other.chars().any(nosos_core::is_arabic) {
                continue;
            }
            let mut next = other.to_owned();
            if word.chars().all(|ch| ch.is_ascii_uppercase()) {
                next.make_ascii_uppercase();
            } else if word.starts_with(char::is_uppercase) && next.is_ascii() {
                next[..1].make_ascii_uppercase();
            }
            if !choices.iter().any(|s: &SharedString| s.as_str() == next) {
                choices.push(next.into());
            }
        }
    }
    choices
}

fn tag(text: &str) -> Result<Option<Arc<str>>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let mut parts = text.split('-');
    let base = parts.next().unwrap_or_default();
    if text.len() > 35
        || !(2..=8).contains(&base.len())
        || !base.bytes().all(|b| b.is_ascii_alphabetic())
        || !parts
            .all(|s| (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err(BAD_TAG);
    }
    Ok(Some(text.into()))
}

fn values(n: Counts) -> CountValues {
    CountValues {
        words: n.words as i32,
        characters: n.characters as i32,
        compact: n.without_spaces as i32,
        paragraphs: n.paragraphs as i32,
        pages: n.pages as i32,
    }
}

fn encode(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('=', "\\=")
}

/// One name=value per line. Escape line breaks and equals signs so imported
/// multiline values are preserved when the user changes another property.
fn custom_lines(p: &Properties) -> String {
    p.custom
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn custom(text: &str) -> Result<std::collections::BTreeMap<String, String>> {
    let mut result = std::collections::BTreeMap::new();
    let mut keys = std::collections::HashSet::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let mut name = None;
        let mut field = String::new();
        let mut chars = line.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some('n') => field.push('\n'),
                    Some(c @ ('=' | '\\')) => field.push(c),
                    Some(c) => {
                        field.push('\\');
                        field.push(c);
                    }
                    None => field.push('\\'),
                },
                '=' if name.is_none() => name = Some(std::mem::take(&mut field)),
                _ => field.push(ch),
            }
        }
        let name = name
            .filter(|n| !n.trim().is_empty() && !n.contains(char::is_control))
            .ok_or(BAD_CUSTOM)?;
        if !keys.insert(name.to_lowercase()) {
            return Err(BAD_CUSTOM);
        }
        result.insert(name, field);
    }
    Ok(result)
}

impl EditorController {
    fn selected_text_ranges(&self) -> Vec<TextMatch> {
        if let Some((block, cells)) = self.chosen_cells().filter(|_| self.has_cells()) {
            let cells: std::collections::HashSet<_> = cells.into_iter().collect();
            return self
                .edit
                .selection_paragraphs()
                .filter_map(|(at, p)| {
                    let (r, c, _) = at.1?;
                    (block == at.0 && cells.contains(&(r, c))).then(|| TextMatch {
                        at,
                        start: 0,
                        end: p.runs.iter().map(|run| run.text.len()).sum(),
                    })
                })
                .collect();
        }
        self.pieces()
            .iter()
            .map(|piece| TextMatch {
                at: piece.at,
                start: piece.bytes.start,
                end: piece.bytes.end,
            })
            .collect()
    }

    fn language_form(&self) -> Result<Languages> {
        let mut current = self.run()?.proofing.as_deref().cloned().unwrap_or_default();
        let mut mixed = [false; 3];
        let mut first = true;
        for span in self.selected_text_ranges() {
            let mut start = 0;
            for run in &self.selected_paragraph(span.at)?.runs {
                let end = start + run.text.len();
                if start < span.end && end > span.start && !run.format.generated_marker {
                    let proof = run.format.proofing.as_deref().cloned().unwrap_or_default();
                    if first {
                        current = proof;
                        first = false;
                    } else {
                        mixed[0] |= current.latin != proof.latin;
                        mixed[1] |= current.complex != proof.complex;
                        mixed[2] |= current.east_asia != proof.east_asia;
                    }
                }
                start = end;
            }
        }
        let show = |value: Option<Arc<str>>, many: bool| {
            SharedString::from(value.as_deref().filter(|_| !many).unwrap_or_default())
        };
        Ok(Languages {
            latin: show(current.latin, mixed[0]),
            complex: show(current.complex, mixed[1]),
            east: show(current.east_asia, mixed[2]),
            mixed: mixed.contains(&true),
        })
    }

    fn show_suggestion(
        &mut self,
        ui: &EditorWindow,
        place: TextMatch,
        label: &str,
        options: Vec<SharedString>,
        dialog: &str,
    ) -> Result<()> {
        let at = place.at;
        self.layout.ensure_block(self.edit.document(), at.0)?;
        let (page, line) = self
            .layout
            .find_line_for_cursor(at.0, at.1, place.start)
            .ok_or(spelling::FIXED_WORD)?;
        self.go(page, line, place.start, None, false)?;
        self.cursor.range =
            DocRange::new(DocPos::new(at.0, place.start), DocPos::new(at.0, place.end));
        let text = self.text()?;
        let sample = text
            .get(place.start..place.end)
            .ok_or(spelling::FIXED_WORD)?;
        ui.set_review_word(sample.into());
        ui.set_review_rule(label.into());
        ui.set_suggestions(model(options));
        ui.set_suggestion_index(0);
        ui.set_dialog(dialog.into());
        Ok(())
    }

    fn grammar_review(&mut self, ui: &EditorWindow) -> Result<()> {
        tracing::debug!("check grammar locally");
        let pos = self.cursor.range.ordered().1;
        let here = ((pos.block, self.cursor.cell), pos.offset);
        let mut first = None;
        'paragraph: for (at, p) in self.edit.selection_paragraphs() {
            for fix in grammar(p) {
                let place = TextMatch {
                    at,
                    start: fix.range.start,
                    end: fix.range.end,
                };
                if !self.edit.can_replace(&place) {
                    continue;
                }
                if (at, place.start) >= here {
                    first = Some((place, fix));
                    break 'paragraph;
                }
                if first.is_none() {
                    first = Some((place, fix));
                }
            }
        }
        let Some((place, fix)) = first else {
            self.hint = Some(CLEAN);
            ui.set_dialog("".into());
            return Ok(());
        };
        self.show_suggestion(
            ui,
            place,
            fix.rule.label(ui.get_ui_rtl()),
            vec![fix.replacement.into()],
            "grammar",
        )
    }

    fn thesaurus(&mut self, ui: &EditorWindow) -> Result<()> {
        tracing::debug!("look up synonyms locally");
        let (start, end) = self.cursor.range.ordered();
        let at = (start.block, self.cursor.cell);
        let found = spelling::tagged(self.paragraph()?, start.offset..end.offset, true)
            .into_iter()
            .find(|(r, ..)| {
                start.block == end.block && r.start <= start.offset && end.offset <= r.end
            });
        if let Some((range, word, language)) = found {
            let place = TextMatch {
                at,
                start: range.start,
                end: range.end,
            };
            let options = synonyms(&word, language);
            if !options.is_empty() && self.edit.can_replace(&place) {
                return self.show_suggestion(ui, place, "", options, "thesaurus");
            }
        }
        self.hint = Some(NO_SYNONYM);
        Ok(())
    }

    fn accept_suggestion(&mut self, ui: &EditorWindow) -> Result<()> {
        if !matches!(ui.get_dialog().as_str(), "grammar" | "thesaurus") {
            return Err(spelling::FIXED_WORD);
        }
        let (a, b) = self.cursor.range.ordered();
        let place = TextMatch {
            at: (a.block, self.cursor.cell),
            start: a.offset,
            end: b.offset,
        };
        if a.block != b.block
            || self.text()?.get(a.offset..b.offset) != Some(ui.get_review_word().as_str())
        {
            return Err(spelling::FIXED_WORD);
        }
        let new = ui
            .get_suggestions()
            .row_data(ui.get_suggestion_index() as usize)
            .ok_or(spelling::FIXED_WORD)?;
        let done = self.edit.replace_matches(&[place], |_| new.to_string())?;
        let (_, span) = done.first().ok_or(spelling::FIXED_WORD)?;
        self.caret_at(DocPos::new(a.block, span.end));
        ui.set_dialog("".into());
        Ok(())
    }

    fn properties_form(&self) -> Metadata {
        let p = &self.edit.document().properties;
        Metadata {
            title: p.title.as_str().into(),
            author: p.author.as_str().into(),
            subject: p.subject.as_str().into(),
            keywords: p.keywords.as_str().into(),
            comments: p.comments.as_str().into(),
            company: p.company.as_str().into(),
            manager: p.manager.as_str().into(),
            last_editor: p.last_modified_by.as_str().into(),
            revision: p.revision.as_str().into(),
            duration: p.editing_time.as_str().into(),
            custom: custom_lines(p).into(),
        }
    }

    pub(super) fn writing(&mut self, ui: &EditorWindow, cmd: &str) -> Result<()> {
        tracing::debug!(
            rtl = ui.get_ui_rtl(),
            selection = !self.cursor.range.is_collapsed(),
            "writing tools requested"
        );
        if matches!(cmd, "properties" | "properties-save" | "remove-personal") {
            if self.in_margin() {
                return Err(RESTRICTED);
            }
            if self.edit.document().properties_unreadable {
                return Err(UNREADABLE);
            }
        }
        match cmd {
            "text-language" => {
                ui.set_languages(self.language_form()?);
                ui.set_dialog(cmd.into());
                self.note_form(ui);
            }
            "language-save" => {
                let form = ui.get_languages();
                let proof = Proofing {
                    latin: tag(&form.latin)?,
                    complex: tag(&form.complex)?,
                    east_asia: tag(&form.east)?,
                    off: false,
                };
                if proof != Proofing::default() {
                    self.restyle(
                        RunFormatPatch {
                            proofing: Some(proof),
                            ..Default::default()
                        },
                        Default::default(),
                    )?;
                }
                ui.set_dialog("".into());
            }
            "word-count" => {
                self.layout.ensure_all(self.edit.document())?;
                let (mut total, selection) =
                    self.edit.counts(&self.layout, &self.selected_text_ranges());
                if self.in_margin() {
                    total = self.body().counts(self.body_layout(), &[]).0;
                }
                ui.set_totals(values(total));
                ui.set_selected_counts(values(selection));
                ui.set_dialog(cmd.into());
            }
            "grammar" => self.grammar_review(ui)?,
            "thesaurus" => self.thesaurus(ui)?,
            "suggestion-use" => self.accept_suggestion(ui)?,
            "properties" => {
                ui.set_metadata(self.properties_form());
                ui.set_dialog(cmd.into());
                self.note_form(ui);
            }
            "properties-save" | "remove-personal" => {
                let scrub = cmd == "remove-personal";
                if ui.get_dialog() == "properties" {
                    let form = ui.get_metadata();
                    let mut p = self.edit.document().properties.clone();
                    p.title = form.title.into();
                    p.subject = form.subject.into();
                    p.keywords = form.keywords.into();
                    p.comments = form.comments.into();
                    if scrub {
                        p.remove_personal_details();
                    } else {
                        p.author = form.author.into();
                        p.company = form.company.into();
                        p.manager = form.manager.into();
                        p.custom = custom(&form.custom)?;
                    }
                    self.edit.set_properties(p)?;
                } else if scrub {
                    self.edit.remove_personal_details()?;
                } else {
                    return Err(BAD_CUSTOM);
                }
                tracing::info!(scrub, "document properties updated");
                if scrub {
                    self.hint = Some(SCRUBBED);
                }
                ui.set_metadata(Default::default());
                ui.set_dialog("".into());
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
    #[test]
    fn rules_follow_script_tags_and_ignore_excluded_runs() {
        let run = |text: &str, proof: Proofing| Run {
            text: text.into(),
            format: Format {
                proofing: Some(Arc::new(proof)),
                ..Default::default()
            },
            picture: None,
        };
        let p = Paragraph {
            runs: vec![
                run(
                    "I is. They is quick quick ,slow. انا هنا ،ثم ",
                    Proofing::default(),
                ),
                run(
                    "he are ",
                    Proofing {
                        latin: Some("fr".into()),
                        ..Default::default()
                    },
                ),
                run(
                    "الى الى",
                    Proofing {
                        off: true,
                        ..Default::default()
                    },
                ),
            ],
            ..Default::default()
        };
        let fixes = grammar(&p);
        assert_eq!(
            fixes
                .iter()
                .map(|f| f.replacement.as_str())
                .collect::<Vec<_>>(),
            ["am", "are", "", ", ", "أنا", "، "]
        );
        assert_eq!(synonyms("Quick", Language::British)[0], "Fast");
        assert_eq!(synonyms("سَرِيع", Language::Arabic)[0], "عاجل");
        assert!(synonyms("quick", Language::Arabic).is_empty());
    }
    fn plain(text: &str) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                text: text.into(),
                format: Format::default(),
                picture: None,
            }],
            ..Default::default()
        }
    }
    /// The text with every suggestion taken.
    fn corrected(text: &str) -> String {
        let mut fixes = grammar(&plain(text));
        fixes.sort_by_key(|f| f.range.start);
        let mut out = text.to_owned();
        for fix in fixes.iter().rev() {
            out.replace_range(fix.range.clone(), &fix.replacement);
        }
        out
    }
    #[test]
    fn mistakes_of_both_languages_are_corrected() {
        for (wrong, right) in [
            ("She have a apple.", "She has an apple."),
            ("We waited a hour.", "We waited an hour."),
            ("He bought an car.", "He bought a car."),
            ("You could of called.", "You could have called."),
            ("It is more then 5 days.", "It is more than 5 days."),
            ("Its been a long day.", "It's been a long day."),
            ("Their is a problem.", "There is a problem."),
            ("The dog lost it's own ball.", "The dog lost its own ball."),
            ("We saw the the end.", "We saw the end."),
            ("Wait , please", "Wait, please"),
            ("One,two", "One, two"),
            ("ذهبت الى المدرسه.", "ذهبت إلى المدرسة."),
            ("قرأت و كتبت الدرس.", "قرأت وكتبت الدرس."),
            ("هل وصلت?", "هل وصلت؟"),
            ("أحب القهوة ,والشاي", "أحب القهوة، والشاي"),
            ("هذا المدرسة جديدة.", "هذه المدرسة جديدة."),
        ] {
            assert_eq!(corrected(wrong), right);
            assert_eq!(corrected(right), right);
        }
    }
    #[test]
    fn text_that_is_right_has_no_suggestions() {
        for text in [
            "He said that that was fine, and she had had enough.",
            "Vitamin A is in an orange; an hour is enough.",
            "It is a one-time fee for a European user.",
            "Would he have come if they were here?",
            "The file is called notes.docx (version 2.0).",
            "Its own colour changed, of course.",
            "See you at 10:30, e.g. in the lobby.",
            "If you are ready, say so: we wait.",
            "ذهبنا إلى المدرسة، ثم عدنا إلى البيت.",
            "اشترى محمد كتابًا كتابًا حتى امتلأ الرف.",
            "قال: «هل وصلت الرسالة؟» فأجبته: نعم.",
            "كتابه الجديد في مكتبه.",
            "استخدام الحاسوب، واجتماع الفريق، وهذا الكتاب جديد.",
            "يبدأ الدرس الساعة 10:30 صباحًا.",
        ] {
            assert_eq!(corrected(text), text);
            assert!(grammar(&plain(text)).is_empty(), "{text}");
        }
    }
    #[test]
    fn escaped_property_values_and_invalid_fields() {
        let p = Properties {
            custom: [("رقم=1".into(), "a=b\nب\\c".into())].into(),
            ..Default::default()
        };
        assert_eq!(custom(&custom_lines(&p)).unwrap(), p.custom);
        assert_eq!(custom("X=1\nx=2"), Err(BAD_CUSTOM));
        assert_eq!(custom("no value separator"), Err(BAD_CUSTOM));
        assert!(tag("ar-EG").is_ok());
        assert_eq!(tag("en !"), Err(BAD_TAG));
    }
}
