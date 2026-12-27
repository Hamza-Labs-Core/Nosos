// SPDX-License-Identifier: MPL-2.0
//! Adding, changing, removing and following links.
use super::*;
use crate::LinkRow;
use slint::Model;
pub(super) const BAD_NAME: &str = "invalid bookmark name";
use nosos_core::{
    classify_link,
    edit::{LinkPlace, ParagraphAt, TextMatch},
    LinkScheme,
};

/// The new link needs somewhere to go.
pub(super) const NO_ADDRESS: &str = "the link has no address";
/// The address is none that a link is written to.
pub(super) const BAD_ADDRESS: &str = "the link address cannot be used";
/// The heading or bookmark a link leads to is not there any more.
pub(super) const GONE: &str = "the place of the link is gone";

/// What the link dialog is about, from when it opened.
#[derive(Clone)]
pub(super) struct Linking {
    pieces: Vec<TextMatch>,
    /// The text of the only piece, when it can be written over.
    text: Option<String>,
    old: Option<String>,
    places: Vec<LinkPlace>,
    revision: u64,
}

/// The address to write for what was typed: a web or mail address, which may
/// leave out how it starts.
fn completed(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let full = match classify_link(typed) {
        LinkScheme::Http | LinkScheme::Https | LinkScheme::Mailto => typed.to_owned(),
        // example.com:8080 looks like a scheme, but for its dot.
        LinkScheme::Relative | LinkScheme::Other => {
            let host = typed.split(['/', '?', '#']).next().unwrap_or_default();
            if typed.contains(char::is_whitespace) || typed.contains('\\') || !host.contains('.') {
                return None;
            }
            let name = host.split_once(':').map_or(host, |(name, _)| name);
            if !name.contains('.') || name.starts_with('.') || name.ends_with('.') {
                return None;
            }
            if host.contains('@') {
                format!("mailto:{typed}")
            } else {
                format!("https://{typed}")
            }
        }
        _ => return None,
    };
    let bare = full.trim_start_matches("mailto:");
    if bare.is_empty() || bare == "//" {
        return None;
    }
    crate::desktop::address(&full)
}

impl EditorController {
    pub(super) fn bookmarks(&mut self, ui: &EditorWindow, cmd: &str) -> Result<()> {
        if matches!(cmd, "bookmarks" | "bookmarks-name" | "bookmarks-location") {
            let mut places: Vec<_> = self
                .edit
                .link_places()
                .into_iter()
                .filter(|p| p.level == 0 && p.name.as_deref() == Some(p.title.as_str()))
                .collect();
            if cmd != "bookmarks-location" {
                places.sort_by_cached_key(|p| p.title.to_lowercase());
            }
            ui.set_link_places(model(
                places
                    .into_iter()
                    .map(|p| LinkRow {
                        title: p.title.into(),
                        level: 0,
                    })
                    .collect(),
            ));
            ui.set_link_place(-1);
            ui.set_link_text("".into());
            ui.set_link_address("".into());
            ui.set_link_exists(false);
            ui.set_link_text_fixed(false);
            ui.set_dialog("bookmarks".into());
            return Ok(());
        }
        let selected = usize::try_from(ui.get_link_place())
            .ok()
            .and_then(|i| ui.get_link_places().row_data(i))
            .map(|r| r.title);
        match cmd {
            "bookmark-go" => {
                self.follow(ui, format!("#{}", selected.ok_or(GONE)?))?;
            }
            "bookmark-rename" => {
                let name = ui.get_link_text();
                if !EditSession::valid_bookmark(&name) {
                    return Err(BAD_NAME);
                }
                self.edit.rename_bookmark(&selected.ok_or(GONE)?, &name)?;
            }
            "bookmark-delete" => self.edit.set_bookmark(&selected.ok_or(GONE)?, None)?,
            _ => {
                let name = ui.get_link_text();
                if !EditSession::valid_bookmark(&name) {
                    return Err(BAD_NAME);
                }
                let pos = self.cursor.range.focus;
                self.edit
                    .set_bookmark(&name, Some(((pos.block, self.cursor.cell), pos.offset)))?;
            }
        }
        ui.set_dialog("".into());
        Ok(())
    }

    /// The text a link would go on: the selection, or all of the link that the
    /// caret or the selection is in.
    fn link_pieces(&self) -> (Vec<TextMatch>, Option<String>) {
        if let Some((block, cells)) = self.chosen_cells() {
            let mut pieces = Vec::new();
            let mut old = None;
            if let Some(rows) = self.edit.table(block) {
                for (r, c) in cells {
                    for (i, p) in rows[r][c].paragraphs.iter().enumerate() {
                        let at = (block, Some((r, c, i)));
                        let start = self.marker_at(block, at.1);
                        let end = p.runs.iter().map(|run| run.text.len()).sum::<usize>();
                        if start < end {
                            pieces.push(TextMatch { at, start, end });
                            if old.is_none() {
                                old = p
                                    .runs
                                    .iter()
                                    .find_map(|run| run.format.link.as_deref().map(str::to_owned));
                            }
                        }
                    }
                }
            }
            return (pieces, old);
        }
        let (start, end) = self.cursor.range.ordered();
        let cell = self.cursor.cell;
        let at = (start.block, cell);
        if start.block == end.block {
            if let Some((range, link)) = self.edit.link_at(at, start.offset) {
                if range.contains(&start.offset) && end.offset <= range.end
                    || start == end && start.offset == range.end
                {
                    let piece = TextMatch {
                        at,
                        start: range.start,
                        end: range.end,
                    };
                    return (vec![piece], Some(link.to_string()));
                }
            }
        }
        let blocks = &self.edit.document().blocks;
        let mut old = None;
        let pieces = (start.block..=end.block)
            .filter_map(|block| {
                let len = match (blocks.get(block)?, cell) {
                    (Block::Paragraph(p), None) => p.runs.iter().map(|r| r.text.len()).sum(),
                    (Block::Table(_), Some(_)) => end.offset,
                    _ => return None,
                };
                let from = if block == start.block {
                    start.offset
                } else {
                    0
                };
                let to = if block == end.block { end.offset } else { len };
                let piece = TextMatch {
                    at: (block, cell),
                    start: from.min(len),
                    end: to.min(len),
                };
                // Any link in it can be taken off, or changed with the rest.
                let link = self
                    .edit
                    .link_at(piece.at, (piece.start + 1).min(piece.end));
                old = old.take().or(link.map(|(_, link)| link.to_string()));
                (start == end || piece.start < piece.end).then_some(piece)
            })
            .collect();
        (pieces, old.filter(|_| start != end))
    }

    /// Open the dialog that adds a link, or changes the one that is there.
    pub(super) fn edit_link(&mut self, ui: &EditorWindow) -> Result<()> {
        self.edit.ensure_editable()?;
        if self.viewed.as_ref().is_some_and(|(_, r)| !r.is_empty()) {
            return Err(AWAY);
        }
        let (pieces, old) = self.link_pieces();
        let text = match &pieces[..] {
            [] => return Err(nosos_core::edit::NOT_LINKABLE),
            [one] if one.start == one.end => Some(String::new()),
            [one] if self.edit.can_replace(one) => {
                let all = self.text_of(one.at);
                all.get(one.start..one.end).map(str::to_owned)
            }
            _ => None,
        }
        .filter(|text| !text.contains(['\n', '\t']));
        let places = self.edit.link_places();
        let name = old.as_deref().and_then(|link| link.strip_prefix('#'));
        let target = name.and_then(|name| self.edit.link_target(name));
        let place = target.and_then(|at| {
            places
                .iter()
                .position(|p| p.name.as_deref() == name)
                .or_else(|| places.iter().position(|p| p.at == at))
        });
        ui.set_link_places(model(
            places
                .iter()
                .map(|p| LinkRow {
                    title: p.title.as_str().into(),
                    level: p.level.into(),
                })
                .collect(),
        ));
        ui.set_link_place(place.map_or(-1, |i| i as i32));
        ui.set_link_text(text.as_deref().unwrap_or_default().into());
        ui.set_link_text_fixed(text.is_none());
        let shown = old.as_deref().filter(|_| place.is_none());
        ui.set_link_address(shown.unwrap_or_default().into());
        ui.set_link_exists(old.is_some());
        ui.set_dialog("link-edit".into());
        self.linking = Some(Linking {
            pieces,
            text,
            old,
            places,
            revision: self.edit.revision(),
        });
        self.note_form(ui);
        Ok(())
    }

    /// Write what the dialog says.
    pub(super) fn save_link(&mut self, ui: &EditorWindow) -> Result<()> {
        let linking = self.linking.clone().ok_or(NO_LINK)?;
        if linking.revision != self.edit.revision() {
            ui.set_dialog("".into());
            return Err(NO_LINK);
        }
        let place = usize::try_from(ui.get_link_place())
            .ok()
            .and_then(|i| linking.places.get(i));
        let typed = ui.get_link_address();
        let typed = typed.trim();
        let address = match place {
            Some(_) => None,
            None if typed.is_empty() => return Err(NO_ADDRESS),
            // One that Nosos would not write stays as it is.
            None if linking.old.as_deref() == Some(typed) => Some(typed.to_owned()),
            None => Some(match typed.strip_prefix('#') {
                Some(name) if self.edit.link_target(name).is_some() => typed.to_owned(),
                Some(_) => return Err(GONE),
                None => completed(typed).ok_or(BAD_ADDRESS)?,
            }),
        };
        let words = ui.get_link_text().to_string();
        let text = linking.text.as_ref().map(|_| match words.trim() {
            "" => place.map_or_else(|| typed.to_owned(), |p| p.title.clone()),
            _ => words,
        });
        let done =
            self.edit
                .set_link(&linking.pieces, text.as_deref(), address.as_deref(), place)?;
        self.close_link(ui);
        if self.has_cells() {
            return Ok(());
        }
        if let [.., last] = &done[..] {
            self.cursor.cell = last.at.1;
            self.caret_at(DocPos::new(last.at.0, last.end));
        }
        Ok(())
    }

    /// Take the link off, and leave its text.
    pub(super) fn remove_link(&mut self, ui: &EditorWindow) -> Result<()> {
        let (pieces, old) = self.link_pieces();
        if old.is_none() {
            return Err(NO_LINK);
        }
        self.edit.set_link(&pieces, None, None, None)?;
        self.typing = None;
        self.close_link(ui);
        Ok(())
    }

    fn close_link(&mut self, ui: &EditorWindow) {
        self.linking = None;
        self.viewed = None;
        if ui.get_dialog() == "link-edit" {
            ui.set_dialog("".into());
        }
    }

    /// Follow a link: to a place in the document at once, to an address once
    /// the user confirmed it.
    pub(super) fn follow(&mut self, ui: &EditorWindow, link: String) -> Result<()> {
        let Some(name) = link.strip_prefix('#') else {
            return self.ask_link(ui, link);
        };
        let ((block, cell), offset) = self.edit.link_position(name).ok_or(GONE)?;
        self.layout.ensure_all(self.edit.document())?;
        let (page, line) = self
            .layout
            .find_line_for_cursor(block, cell, offset)
            .ok_or(GONE)?;
        self.go(page, line, offset, None, false)
    }

    fn text_of(&self, at: ParagraphAt) -> String {
        let para = match (self.edit.document().blocks.get(at.0), at.1) {
            (Some(Block::Paragraph(p)), None) => Some(p.as_ref()),
            (Some(Block::Table(rows)), Some((r, c, p))) => rows
                .get(r)
                .and_then(|row| row.get(c))
                .and_then(|cell| cell.paragraphs.get(p)),
            _ => None,
        };
        para.into_iter()
            .flat_map(|p| p.runs.iter().map(|r| r.text.as_str()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_may_leave_out_how_it_starts() {
        for (typed, address) in [
            ("example.com", Some("https://example.com/")),
            (
                " www.example.com/a?b#c ",
                Some("https://www.example.com/a?b#c"),
            ),
            ("example.com:8080/x", Some("https://example.com:8080/x")),
            ("http://localhost/", Some("http://localhost/")),
            ("someone@example.com", Some("mailto:someone@example.com")),
            ("mailto:a@b.c", Some("mailto:a@b.c")),
            ("مثال.إختبار", Some("https://xn--mgbh0fb.xn--kgbechtv/")),
            ("mailto:", None),
            ("two words.com", None),
            ("word", None),
            ("", None),
            ("javascript:alert(1.0)", None),
            ("file:///c:/a.txt", None),
            (r"\\server\share.x", None),
            (r"c:\file.txt", None),
        ] {
            assert_eq!(completed(typed).as_deref(), address, "{typed}");
        }
    }
}
