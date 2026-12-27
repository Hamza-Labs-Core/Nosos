// SPDX-License-Identifier: MPL-2.0
//! Corrections run after the literal keystroke has passed layout and protection checks.
use super::*;
use crate::{TypingForm, TypingPair};
use nosos_core::edit::{ListEdit, TextMatch};
use slint::Model;

const FILE: &str = "typing-options";
pub(super) const NOT_KEPT: &str = "typing options could not be saved";

pub(super) struct Options {
    switches: TypingForm,
    pairs: Vec<TypingPair>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            switches: TypingForm {
                bullets: true,
                numbers: true,
                quotes: true,
                symbols: true,
                links: true,
                words: true,
                hamza: false,
            },
            pairs: Vec::new(),
        }
    }
}

fn valid(from: &str, to: &str) -> bool {
    !from.is_empty()
        && !to.trim().is_empty()
        && !from.contains(char::is_whitespace)
        && !from.contains(char::is_control)
        && !to.contains(char::is_control)
        && !from.contains('\u{fffc}')
        && !to.contains('\u{fffc}')
}

impl Options {
    pub(super) fn load(folder: Option<&Path>) -> Self {
        let Some(data) = folder.and_then(|p| std::fs::read_to_string(p.join(FILE)).ok()) else {
            return Self::default();
        };
        let mut lines = data.lines();
        let Some(flags) = lines
            .next()
            .filter(|s| s.len() == 7 && s.bytes().all(|b| matches!(b, b'0' | b'1')))
        else {
            return Self::default();
        };
        let on = |i: usize| flags.as_bytes()[i] == b'1';
        let switches = TypingForm {
            bullets: on(0),
            numbers: on(1),
            quotes: on(2),
            symbols: on(3),
            links: on(4),
            words: on(5),
            hamza: on(6),
        };
        let pairs = lines
            .filter_map(|line| {
                let (source, target) = line.split_once('\t')?;
                valid(source, target).then(|| TypingPair {
                    source: source.into(),
                    target: target.into(),
                })
            })
            .collect();
        Self { switches, pairs }
    }

    fn save(&self, folder: &Path) -> Result<()> {
        let f = &self.switches;
        let mut data: String = [
            f.bullets, f.numbers, f.quotes, f.symbols, f.links, f.words, f.hamza,
        ]
        .into_iter()
        .map(|on| if on { '1' } else { '0' })
        .collect();
        for pair in &self.pairs {
            data.push_str(&format!("\n{}\t{}", pair.source, pair.target));
        }
        std::fs::create_dir_all(folder).map_err(|_| NOT_KEPT)?;
        write_bytes_atomic(data.as_bytes(), &folder.join(FILE), None, true)
            .map_err(|_| NOT_KEPT)?;
        Ok(())
    }
}

enum Change {
    List(String),
    Text(Range<usize>, String),
    Link(Range<usize>, String),
}

fn address(word: &str) -> Option<String> {
    if word.contains(['\\', '<', '>', '"']) || word.contains(char::is_control) {
        return None;
    }
    let domain = |s: &str| {
        s.contains('.')
            && s.split('.').all(|part| {
                !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '-')
            })
    };
    if word.starts_with("https://") || word.starts_with("http://") {
        return crate::desktop::address(word);
    }
    if let Some(rest) = word.strip_prefix("www.") {
        if !domain(rest.split(['/', '?', '#', ':']).next()?) {
            return None;
        }
        return crate::desktop::address(&format!("https://{word}"));
    }
    let mail = word.strip_prefix("mailto:").unwrap_or(word);
    let (user, host) = mail.split_once('@')?;
    if user.is_empty() || user.contains(':') || !domain(host) {
        return None;
    }
    crate::desktop::address(&format!("mailto:{mail}"))
}

impl Options {
    fn recognize(&self, text: &str, rtl: bool, enter: bool, listed: bool) -> Option<Change> {
        let f = &self.switches;
        let last = text.chars().next_back()?;
        let before = &text[..text.len() - last.len_utf8()];
        let replace = |bytes: usize, value: &str| {
            Some(Change::Text(text.len() - bytes..text.len(), value.into()))
        };
        if !enter
            && !listed
            && ((f.bullets && matches!(text, "- " | "* "))
                || (f.numbers && matches!(text, "1. " | "1) " | "a. " | "i. " | "١. " | "١) ")))
        {
            return Some(Change::List(text.to_owned()));
        }
        if !enter && f.quotes && matches!(last, '"' | '\'') {
            let opening = before
                .chars()
                .next_back()
                .is_none_or(|c| c.is_whitespace() || "([{«“‘—–".contains(c));
            let arabic = rtl
                || before
                    .chars()
                    .rev()
                    .find(|c| c.is_alphabetic())
                    .is_some_and(|c| matches!(c,'\u{0600}'..='\u{06ff}'|'\u{0750}'..='\u{077f}'));
            let quote = match (arabic, last, opening) {
                (true, _, true) => "«",
                (true, _, false) => "»",
                (_, '"', true) => "“",
                (_, '"', false) => "”",
                (_, _, true) => "‘",
                _ => "’",
            };
            return replace(last.len_utf8(), quote);
        }
        if !enter
            && !last.is_whitespace()
            && !matches!(last, '-' | '.' | ')' | '2' | '4')
            && !before.ends_with("--")
        {
            return None;
        }
        let word = text.split_whitespace().next_back()?;
        let token = word
            .trim_start_matches(['(', '[', '«', '“'])
            .trim_end_matches([
                '.', ',', ';', ':', '!', '?', ')', ']', '»', '”', '،', '؛', '؟',
            ]);
        let boundary = enter || last.is_whitespace();
        if boundary && (enter || !before.ends_with(char::is_whitespace)) && !token.is_empty() {
            let start = text.rfind(token)?;
            let span = start..start + token.len();
            if f.links {
                if let Some(target) = address(token) {
                    return Some(Change::Link(span, target));
                }
            }
            if f.words {
                if let Some(pair) = self.pairs.iter().find(|p| p.source == token) {
                    return Some(Change::Text(span, pair.target.to_string()));
                }
            }
            if f.hamza {
                let fixed = match token {
                    "الان" => Some("الآن"),
                    "الى" => Some("إلى"),
                    "ايضا" => Some("أيضًا"),
                    "مدرسه" => Some("مدرسة"),
                    _ => None,
                };
                if let Some(value) = fixed {
                    return Some(Change::Text(span, value.into()));
                }
            }
        }
        if !enter && f.symbols && !word.contains("://") && !word.starts_with("www.") {
            // Leave a paragraph containing only three hyphens for Enter's border rule.
            if text.ends_with("---") && text != "---" {
                return replace(3, "—");
            }
            if last != '-' && before.ends_with("--") && !before.ends_with("---") && before.len() > 2
            {
                return Some(Change::Text(before.len() - 2..before.len(), "–".into()));
            }
            for (source, target) in [
                ("...", "…"),
                ("(c)", "©"),
                ("(r)", "®"),
                ("(tm)", "™"),
                ("1/2", "½"),
                ("1/4", "¼"),
                ("3/4", "¾"),
            ] {
                if let Some(head) = text.strip_suffix(source) {
                    if !source.contains('/') || !head.ends_with(char::is_numeric) {
                        return replace(source.len(), target);
                    }
                }
            }
        }
        None
    }
}

impl EditorController {
    pub(super) fn typed_command(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        let before = self.cursor;
        let pos = before.range.focus;
        let instant = cmd == "backspace"
            && arg.is_empty()
            && self.cursor.range.is_collapsed()
            && self.corrected
                == Some((
                    self.edit.revision(),
                    (pos.block, self.cursor.cell, pos.offset),
                ));
        if cmd != "refresh" {
            self.corrected = None;
        }
        let cmd = if instant { "undo" } else { cmd };
        let enter = cmd == "enter" && self.cursor.range.is_collapsed() && !self.has_cells();
        let revision = self.edit.revision();
        self.transact(|e| e.command(ui, cmd, arg))?;
        if self.edit.revision() != revision && (enter || matches!(cmd, "text" | "commit")) {
            self.correct(ui, enter.then_some(before));
        }
        Ok(())
    }

    pub(super) fn correct(&mut self, ui: &EditorWindow, enter: Option<Cursor>) {
        if self.restricted || self.has_cells() || !self.cursor.range.is_collapsed() {
            return;
        }
        // Enter has already split the paragraph. Correct its old end while
        // leaving the insertion point in the new paragraph, including in cells.
        let typed = enter.unwrap_or(self.cursor);
        let pos = typed.range.focus;
        let cell = typed.cell;
        if enter.is_some() {
            let split = match (cell, self.cursor.cell) {
                (None, None) => self.cursor.range.focus.block == pos.block + 1,
                (Some((r, c, p)), Some(next)) => next == (r, c, p + 1),
                _ => false,
            };
            if !split {
                return;
            }
        }
        let Some(para) = self.paragraph_at((pos.block, cell)) else {
            return;
        };
        let mark = self.marker_at(pos.block, cell);
        let text: std::borrow::Cow<'_, str> = match para.runs.as_slice() {
            [run] => run.text.as_str().into(),
            runs => runs
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>()
                .into(),
        };
        let Some(prefix) = text.get(mark..pos.offset) else {
            return;
        };
        let rtl = para.format.bidi.unwrap_or(para.format.rtl);
        let Some(change) = self
            .corrections
            .recognize(prefix, rtl, enter.is_some(), mark > 0)
        else {
            return;
        };
        if let Change::Text(span, _) = &change {
            if !Self::preserves_runs(para, mark + span.start, mark + span.end) {
                return;
            }
        }
        let list = matches!(change, Change::List(_));
        let revision = self.edit.revision();
        let result = self.transact(|e| {
            match change {
                Change::List(prefix) => {
                    e.change_list(ListEdit::Typed(&prefix))?;
                    e.cursor.range =
                        DocRange::collapsed(DocPos::new(pos.block, e.marker_at(pos.block, cell)));
                }
                Change::Link(span, target) => {
                    let piece = TextMatch {
                        at: (pos.block, cell),
                        start: mark + span.start,
                        end: mark + span.end,
                    };
                    if e.edit.link_at(piece.at, piece.start).is_none() {
                        e.edit.set_link(&[piece], None, Some(&target), None)?;
                    }
                }
                Change::Text(span, value) => {
                    let start = DocPos::new(pos.block, mark + span.start);
                    let end = DocPos::new(pos.block, mark + span.end);
                    let saved = e.cursor;
                    e.cursor.cell = cell;
                    e.replace_input(DocRange::new(start, end), &value, false)?;
                    if enter.is_some() {
                        e.cursor = saved
                    } else {
                        let next = DocPos::new(
                            pos.block,
                            e.cursor.range.focus.offset + (pos.offset - end.offset),
                        );
                        e.cursor.range = DocRange::collapsed(next);
                    }
                }
            }
            Ok(())
        });
        if result.is_ok() && self.edit.revision() != revision {
            let focus = self.cursor.range.focus;
            self.corrected = Some((
                self.edit.revision(),
                (focus.block, self.cursor.cell, focus.offset),
            ));
            self.hint = Some(match (ui.get_ui_rtl(), list) {
                (true, true) => "بدأت قائمة تلقائيًا.",
                (true, false) => "صُحّح النص تلقائيًا.",
                (false, true) => "List started automatically.",
                (false, false) => "Text corrected automatically.",
            });
        }
    }

    pub(super) fn typing_options(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        match cmd {
            "typing-options" => {
                ui.set_typing_form(self.corrections.switches.clone());
                ui.set_typing_pairs(ModelRc::new(VecModel::from(self.corrections.pairs.clone())));
                ui.set_dialog("typing-options".into());
            }
            "typing-save" => {
                let options = Options {
                    switches: ui.get_typing_form(),
                    pairs: ui.get_typing_pairs().iter().collect(),
                };
                if settings::active() {
                    options.save(self.settings.as_deref().ok_or(NOT_KEPT)?)?;
                }
                self.corrections = options;
                ui.set_dialog("".into());
            }
            _ => {
                let mut pairs: Vec<_> = ui.get_typing_pairs().iter().collect();
                if cmd == "typing-add" {
                    let Some((source, target)) = arg.split_once('\t') else {
                        return Ok(());
                    };
                    if !valid(source, target) {
                        return Ok(());
                    }
                    pairs.retain(|p| p.source != source);
                    pairs.push(TypingPair {
                        source: source.into(),
                        target: target.into(),
                    });
                } else if let Ok(i) = arg.parse::<usize>() {
                    if i < pairs.len() {
                        pairs.remove(i);
                    }
                }
                ui.set_typing_pairs(ModelRc::new(VecModel::from(pairs)));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_and_pairs_round_trip_without_touching_user_settings() {
        let mut options = Options::default();
        assert!(!options.switches.hamza);
        assert!(options.recognize("الى ", true, false, false).is_none());
        options.switches.hamza = true;
        options.switches.links = false;
        options.pairs.push(TypingPair {
            source: "brb".into(),
            target: "be right back".into(),
        });
        let folder = std::env::temp_dir().join(format!("nosos-typing-{}", std::process::id()));
        options.save(&folder).unwrap();
        let loaded = Options::load(Some(&folder));
        std::fs::remove_file(folder.join(FILE)).unwrap();
        std::fs::remove_dir(folder).unwrap();
        assert!(!loaded.switches.links);
        for (text, target) in [("الى ", "إلى"), ("brb ", "be right back")] {
            assert!(
                matches!(loaded.recognize(text,false,false,false),Some(Change::Text(_,v)) if v==target)
            );
        }
    }

    #[test]
    fn boundaries_and_addresses() {
        let options = Options::default();
        for (text, target) in [
            ("https://example.org", "https://example.org/"),
            ("http://example.org", "http://example.org/"),
            ("www.example.org", "https://www.example.org/"),
            ("user@example.org", "mailto:user@example.org"),
            ("mailto:user@example.org", "mailto:user@example.org"),
        ] {
            assert!(
                matches!(options.recognize(text,false,true,false),Some(Change::Link(_,v)) if v==target)
            );
        }
        for text in [
            "---",
            "11/2",
            "http:// ",
            "a@b ",
            "https://example.org/1/2",
            "not a. ",
        ] {
            assert!(
                options.recognize(text, false, false, false).is_none(),
                "{text}"
            );
        }
        for (text, target) in [
            ("hello---", "—"),
            ("a--b", "–"),
            (" -- ", "–"),
            ("...", "…"),
            ("(c)", "©"),
            ("(r)", "®"),
            ("(tm)", "™"),
            ("1/2", "½"),
            ("1/4", "¼"),
            ("3/4", "¾"),
            ("don't'", "’"),
            ("قال \"", "«"),
        ] {
            assert!(
                matches!(options.recognize(text,false,false,false),Some(Change::Text(_,v)) if v==target),
                "{text}"
            );
        }
    }
}
