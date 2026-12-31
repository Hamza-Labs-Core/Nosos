// SPDX-License-Identifier: MPL-2.0
//! Links: to an address, or to a heading or bookmark of the document. One
//! change is one undo step, in the body and in table cells.
use super::replace::{paragraph_at, paragraph_at_mut};
use super::*;
use std::ops::Range;

/// The colour of a link to an address, as a new link is written.
pub(crate) const LINK_COLOR: Color = [23, 95, 174];

/// Nothing selected can hold a link: a picture, a note mark, a list number.
pub const NOT_LINKABLE: &str = "only text can be a link";

/// Word keeps the names of bookmarks to forty characters.
const NAME_LEN: usize = 40;

/// Somewhere in the document that a link can lead to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPlace {
    pub title: String,
    /// The level of a heading. Zero for a bookmark.
    pub level: u8,
    pub at: ParagraphAt,
    /// The name of its bookmark, if it has one already.
    pub name: Option<Arc<str>>,
}

/// The format without its link, and without the look of one.
pub(super) fn unlinked(mut f: Format, paragraph: &Format) -> Format {
    f.link = None;
    if f.reference.take().is_some() {
        f.field_code = None;
    }
    // Underlined and in a colour of its own: that is how links look.
    if f.underline && f.color != paragraph.color {
        f.underline = paragraph.underline;
        f.color = paragraph.color;
    }
    f
}

fn relinked(f: &Format, paragraph: &Format, link: Option<&Arc<str>>) -> Format {
    let Some(link) = link else {
        return unlinked(f.clone(), paragraph);
    };
    let mut new = f.clone();
    if f.link.is_none() || !link.starts_with('#') {
        new.underline = true;
        new.color = Some(LINK_COLOR);
    }
    new.link = Some(link.clone());
    new
}

/// Whether a link can start or end around this text.
fn linkable(run: &Run) -> bool {
    let f = &run.format;
    f.object == 0 && f.note.is_none() && !f.generated_marker && run.picture.is_none()
}

/// The paragraph with this link on a piece of its text, or none on it. None
/// when the text cannot be a link.
fn with_link(
    para: &Paragraph,
    range: Range<usize>,
    link: Option<&Arc<str>>,
) -> Result<Option<Paragraph>> {
    let (mut covered, mut left) = (vec![], vec![]);
    let mut runs = Vec::with_capacity(para.runs.len() + 2);
    let mut any = false;
    let mut at = 0;
    for run in &para.runs {
        let (start, end) = (at, at + run.text.len());
        at = end;
        let f = &run.format;
        let (from, to) = (range.start.max(start), range.end.min(end));
        // The file writes a link around all of a form field that is in one,
        // and a tracked change around all of a form field that is in that.
        if f.control != 0 && (f.control_in_link || f.change.is_some()) {
            if from < to {
                covered.push(f.control)
            }
            if start < range.start || end > range.end {
                left.push(f.control)
            }
        }
        if from >= to || !linkable(run) {
            runs.push(run.clone());
            continue;
        }
        any = true;
        for (piece, inside) in [(start..from, false), (from..to, true), (to..end, false)] {
            if piece.is_empty() {
                continue;
            }
            runs.push(Run {
                text: run.text[piece.start - start..piece.end - start].to_owned(),
                format: if inside {
                    relinked(f, &para.format, link)
                } else {
                    f.clone()
                },
                picture: None,
            })
        }
    }
    if covered.iter().any(|c| left.contains(c)) {
        return Err(PART_OF_LINKED_FIELD);
    }
    Ok(any.then(|| Paragraph {
        format: para.format.clone(),
        runs: coalesce_runs(runs),
    }))
}

pub(crate) fn paragraphs(doc: &Document) -> impl Iterator<Item = (ParagraphAt, &Paragraph)> {
    doc.blocks.iter().enumerate().flat_map(|(b, block)| {
        let (one, rows) = match block {
            Block::Paragraph(p) => (Some(((b, None), p.as_ref())), None),
            Block::Table(rows) => (None, Some(rows)),
            Block::Break => (None, None),
        };
        let cells = rows.into_iter().flatten().enumerate();
        one.into_iter().chain(cells.flat_map(move |(r, row)| {
            row.iter().enumerate().flat_map(move |(c, cell)| {
                let paragraphs = cell.paragraphs.iter().enumerate();
                paragraphs.map(move |(p, para)| ((b, Some((r, c, p))), para))
            })
        }))
    })
}

fn same_name(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

/// Letters and digits only: vowel marks and stretching are no part of a name.
fn in_name(c: char) -> bool {
    c.is_alphanumeric() && !matches!(c, '\u{640}' | '\u{64b}'..='\u{65f}' | '\u{670}')
}

/// A name the program that wrote the file may take away again, as Word does
/// with those of a table of contents.
fn passing(name: &str) -> bool {
    ["_toc", "_goback", "_hlk"]
        .iter()
        .any(|start| name.to_lowercase().starts_with(start))
}

impl Document {
    /// Live document positions, keyed by case-insensitive bookmark name.
    pub fn bookmark_positions(&self) -> std::collections::BTreeMap<String, (ParagraphAt, usize)> {
        let mut out = std::collections::BTreeMap::new();
        let mut sources = std::collections::HashMap::new();
        for (at, p) in paragraphs(self) {
            out.entry("_top".into()).or_insert((at, 0));
            if p.format.source != 0 {
                sources.entry(p.format.source).or_insert(at);
            }
            for m in p
                .format
                .anchors
                .iter()
                .flat_map(|v| v.iter())
                .filter(|m| m.start != Some(false))
            {
                out.entry(m.name.to_lowercase()).or_insert((at, m.offset));
            }
            for n in p.format.bookmarks.as_deref().unwrap_or_default() {
                out.entry(n.to_lowercase()).or_insert((at, 0));
            }
        }
        for (name, id) in &self.bookmarks {
            let key = name.to_lowercase();
            if !self.inline_names.contains(&key) {
                if let Some(at) = sources.get(id) {
                    out.entry(key).or_insert((*at, 0));
                }
            }
        }
        out
    }
}

impl EditSession {
    /// The link at a place in a paragraph, and all of the text that has it.
    pub fn link_at(&self, at: ParagraphAt, offset: usize) -> Option<(Range<usize>, Arc<str>)> {
        let mut found: Option<(Range<usize>, Arc<str>)> = None;
        let mut pos = 0;
        for run in &paragraph_at(&self.doc, at)?.runs {
            let next = pos + run.text.len();
            match (&mut found, &run.format.link) {
                (Some((range, link)), Some(new)) if link == new => range.end = next,
                // A mark between two parts of one link belongs to it.
                (Some(_), None) if !linkable(run) => (),
                (Some((range, _)), _) if range.end > offset => break,
                (_, Some(new)) if pos <= offset => found = Some((pos..next, new.clone())),
                (Some((range, _)), _) if range.end == offset => break,
                _ => found = None,
            }
            pos = next;
        }
        found.filter(|(range, _)| range.start <= offset && offset <= range.end)
    }

    /// The zero-based comment reference in body order, including table cells.
    pub fn comment_at(&self, mut n: usize) -> Option<(ParagraphAt, usize)> {
        for (at, p) in paragraphs(&self.doc) {
            let mut offset = 0;
            for run in &p.runs {
                if run.format.comment_reference {
                    if n == 0 {
                        return Some((at, offset));
                    }
                    n -= 1;
                }
                offset += run.text.len();
            }
        }
        None
    }

    /// The headings of the document in reading order, then its bookmarks.
    pub fn link_places(&self) -> Vec<LinkPlace> {
        let mut places = vec![];
        let mut marks = vec![];
        let mut starts = std::collections::HashMap::new();
        let mut interior = std::collections::HashSet::new();
        let mut note_rows = std::collections::HashMap::new();
        for (at, para) in paragraphs(&self.doc) {
            for mark in para
                .format
                .anchors
                .iter()
                .flat_map(|v| v.iter())
                .filter(|m| m.start != Some(false))
            {
                if mark.offset > 0 {
                    interior.insert(mark.name.clone());
                }
                marks.push((mark.name.clone(), at));
            }
            if para.format.source != 0 {
                starts.entry(para.format.source).or_insert(at);
            }
            for name in para.format.bookmarks.as_deref().unwrap_or(&[]) {
                if !para
                    .format
                    .anchors
                    .iter()
                    .flat_map(|v| v.iter())
                    .any(|m| m.name == *name)
                {
                    marks.push((name.clone(), at));
                }
            }
            if let Some(title) = super::captions::caption_title(para) {
                places.push(LinkPlace {
                    title,
                    at,
                    level: 0,
                    name: None,
                });
            }
            for (i, note) in para
                .runs
                .iter()
                .filter(|r| r.format.note.is_some())
                .enumerate()
            {
                note_rows.insert(places.len(), i + 1);
                places.push(LinkPlace {
                    title: note.text.clone(),
                    at,
                    level: 0,
                    name: None,
                });
            }
            if para.format.heading > 0 {
                let title: String = para
                    .runs
                    .iter()
                    .filter(|r| r.format.change != Some(crate::Change::Deletion))
                    .flat_map(|r| r.text.chars())
                    .take(120)
                    .collect();
                if !title.trim().is_empty() {
                    places.push(LinkPlace {
                        title: title.trim().to_owned(),
                        level: para.format.heading,
                        at,
                        name: None,
                    })
                }
            }
        }
        for (name, source) in &self.doc.bookmarks {
            if self.doc.inline_names.contains(&name.to_lowercase()) {
                continue;
            }
            if let Some(at) = starts.get(source) {
                marks.push((name.clone(), *at))
            }
        }
        let mut by_place = std::collections::HashMap::new();
        for (name, at) in &marks {
            if !passing(name) && !interior.contains(name) {
                by_place
                    .entry((*at, super::note_index(name)))
                    .or_insert_with(|| name.clone());
            }
        }
        for (i, place) in places.iter_mut().enumerate() {
            place.name = by_place
                .get(&(place.at, note_rows.get(&i).copied()))
                .cloned();
        }
        marks.sort_by_key(|(_, at)| *at);
        places.extend(
            marks
                .into_iter()
                .filter(|(name, _)| !name.starts_with('_'))
                .map(|(name, at)| LinkPlace {
                    title: name.to_string(),
                    level: 0,
                    at,
                    name: Some(name),
                }),
        );
        places
    }

    /// Resolve a local fragment to a paragraph and UTF-8 byte position.
    pub fn link_position(&self, name: &str) -> Option<(ParagraphAt, usize)> {
        self.doc
            .bookmark_positions()
            .get(&name.to_lowercase())
            .copied()
    }
    pub fn link_target(&self, name: &str) -> Option<ParagraphAt> {
        self.link_position(name).map(|t| t.0)
    }

    /// Add or replace a point, or remove the named range. All boundaries
    /// participate in the same paragraph undo record.
    pub fn set_bookmark(&mut self, name: &str, target: Option<(ParagraphAt, usize)>) -> Result<()> {
        self.ensure_editable()?;
        if let Some((at, offset)) = target {
            let p = paragraph_at(&self.doc, at).ok_or("invalid selection")?;
            if !Self::valid_bookmark(name)
                || !p
                    .runs
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>()
                    .is_char_boundary(offset)
            {
                return Err("invalid selection");
            }
        }
        let mut fresh = vec![];
        for (at, p) in paragraphs(&self.doc) {
            let add = target.filter(|t| t.0 == at);
            let names = p.format.bookmarks.as_deref().unwrap_or_default();
            let marks = p
                .format
                .anchors
                .as_deref()
                .map(Vec::as_slice)
                .unwrap_or_default();
            if add.is_none()
                && !names.iter().any(|n| same_name(n, name))
                && !marks.iter().any(|m| same_name(&m.name, name))
            {
                continue;
            }
            let mut next = p.clone();
            let mut kept = marks.to_vec();
            kept.retain(|m| !same_name(&m.name, name));
            if let Some((_, offset)) = add {
                kept.push(crate::BookmarkBoundary {
                    name: name.into(),
                    offset,
                    start: None,
                });
                kept.sort_by_key(|m| m.offset);
            }
            next.format.anchors = (!kept.is_empty()).then(|| Arc::new(kept));
            let names: Vec<_> = names
                .iter()
                .filter(|n| !same_name(n, name))
                .cloned()
                .collect();
            next.format.bookmarks = (!names.is_empty()).then(|| names.into());
            fresh.push((at, next));
        }
        if fresh.is_empty() {
            return Err("invalid selection");
        }
        self.put_paragraphs(fresh, self.text_bytes, self.word_count);
        Ok(())
    }
    pub fn valid_bookmark(name: &str) -> bool {
        name.chars().next().is_some_and(char::is_alphabetic)
            && name.chars().count() <= NAME_LEN
            && name.chars().all(|c| c == '_' || in_name(c))
    }

    /// Keep the range intact and update literal internal hyperlinks in one step.
    pub fn rename_bookmark(&mut self, old: &str, name: &str) -> Result<()> {
        self.ensure_editable()?;
        if !Self::valid_bookmark(name)
            || self.link_position(old).is_none()
            || (!same_name(old, name) && self.link_position(name).is_some())
        {
            return Err("invalid selection");
        }
        let mut fresh = vec![];
        for (at, p) in paragraphs(&self.doc) {
            let mut next = p.clone();
            let mut changed = false;
            if let Some(marks) = &mut next.format.anchors {
                for m in Arc::make_mut(marks) {
                    if same_name(&m.name, old) {
                        m.name = name.into();
                        changed = true
                    }
                }
            }
            if let Some(names) = &mut next.format.bookmarks {
                for n in Arc::make_mut(names) {
                    if same_name(n, old) {
                        *n = name.into();
                        changed = true
                    }
                }
            }
            for run in &mut next.runs {
                if run
                    .format
                    .link
                    .as_deref()
                    .and_then(|s| s.strip_prefix('#'))
                    .is_some_and(|s| same_name(s, old))
                {
                    run.format.link = Some(format!("#{name}").into());
                    changed = true;
                }
            }
            if changed {
                fresh.push((at, next));
            }
        }
        if fresh.is_empty() {
            return Err("invalid selection");
        }
        self.put_paragraphs(fresh, self.text_bytes, self.word_count);
        Ok(())
    }

    /// A bookmark name for this title that nothing in the document has.
    pub(super) fn fresh_name(&self, title: &str) -> Arc<str> {
        let mut base = "_".to_owned();
        for word in title.split(|c: char| c.is_whitespace() || c == '_') {
            let word: String = word.chars().filter(|c| in_name(*c)).collect();
            if !word.is_empty() && base.len() > 1 {
                base.push('_')
            }
            base += &word;
        }
        let used: std::collections::HashSet<String> = self
            .doc
            .bookmarks
            .iter()
            .map(|(name, _)| name)
            .chain(
                paragraphs(&self.doc)
                    .filter_map(|(_, p)| p.format.bookmarks.as_deref())
                    .flatten(),
            )
            .chain(paragraphs(&self.doc).flat_map(|(_, p)| {
                p.format
                    .anchors
                    .iter()
                    .flat_map(|v| v.iter())
                    .map(|m| &m.name)
            }))
            .map(|name| name.to_lowercase())
            .collect();
        (1..)
            .map(|n| {
                let end = if n == 1 {
                    String::new()
                } else {
                    format!("_{n}")
                };
                let mut name = String::new();
                let mut len = end.len();
                for c in base.chars() {
                    len += c.len_utf16();
                    if len > NAME_LEN {
                        break;
                    }
                    name.push(c)
                }
                name + &end
            })
            .find(|name| name.len() > 1 && !used.contains(&name.to_lowercase()))
            .unwrap_or_else(|| "_1".to_owned())
            .into()
    }

    /// Put a link on these pieces of text, or take it off with `None`. With
    /// `text`, that text takes the place of the one piece there is, which may
    /// be empty. The link leads to `link`, or to the heading or bookmark
    /// `place` when that is given. Gives the range of the linked text.
    pub fn set_link(
        &mut self,
        pieces: &[TextMatch],
        text: Option<&str>,
        link: Option<&str>,
        place: Option<&LinkPlace>,
    ) -> Result<Vec<TextMatch>> {
        self.ensure_editable()?;
        let note = place.filter(|p| p.level == 0).and_then(|dest| {
            paragraph_at(&self.doc, dest.at)?
                .runs
                .iter()
                .filter(|r| r.format.note.is_some())
                .position(|r| r.text == dest.title)
        });
        let named = place.map(|p| {
            p.name.clone().unwrap_or_else(|| match note {
                Some(i) => self.fresh_name(&format!("NososNote{}", i + 1)),
                None => self.fresh_name(&p.title),
            })
        });
        let link: Option<Arc<str>> = match &named {
            Some(name) => Some(format!("#{name}").into()),
            None => link.map(Into::into),
        };
        let mut text_bytes = self.text_bytes;
        let mut word_count = self.word_count;
        let mut fresh: Vec<(ParagraphAt, Paragraph)> = vec![];
        let mut done = vec![];
        let mut object = pictures::next_object(&self.doc);
        for piece in pieces {
            let para = paragraph_at(&self.doc, piece.at).ok_or("invalid selection")?;
            let old: String = para.runs.iter().map(|r| r.text.as_str()).collect();
            let under = old.get(piece.start..piece.end).ok_or("invalid selection")?;
            let mut piece = piece.clone();
            let mut next = None;
            if let Some(new) = text.filter(|t| *t != under) {
                if pieces.len() != 1 || new.is_empty() || new.contains(['\n', '\r', '\u{c}']) {
                    return Err("invalid selection");
                }
                if super::locks::touches(para, piece.start..piece.end) {
                    return Err(super::locks::LOCKED);
                }
                let mut changed = para.clone();
                if piece.start == piece.end {
                    insert_into_paragraph(&mut changed, piece.start, new, None);
                } else if self.can_replace(&piece) {
                    changed = super::replace::with_text(para, piece.start..piece.end, under, new);
                } else {
                    return Err(NOT_LINKABLE);
                }
                piece.end = piece.start + new.len();
                let grown = paragraph_text_bytes(&changed);
                if grown > MAX_PARAGRAPH_BYTES {
                    return Err("paragraph text exceeds 128 KiB layout limit");
                }
                text_bytes = (text_bytes + grown).saturating_sub(old.len());
                if text_bytes > MAX_DOC_BYTES {
                    return Err("document text exceeds size limit");
                }
                word_count = (word_count + paragraph_word_count(&changed))
                    .saturating_sub(paragraph_word_count(para));
                next = Some(changed);
            }
            let changed = with_link(
                next.as_ref().unwrap_or(para),
                piece.start..piece.end,
                link.as_ref(),
            )?;
            if let Some(mut changed) = changed {
                // The default title is live. Explicit link text stays literal.
                if let (Some(dest), Some(name)) = (place, named.as_ref()) {
                    if text == Some(dest.title.as_str())
                        && crate::Reference::valid(name)
                        && paragraph_at(&self.doc, dest.at).is_some_and(|p| {
                            note.is_some()
                                || p.format.heading > 0
                                || super::captions::caption_title(p).is_some()
                                || name.as_ref() == dest.title
                        })
                    {
                        let mut offset = 0;
                        for run in &mut changed.runs {
                            let start = offset;
                            offset += run.text.len();
                            if start == piece.start
                                && offset == piece.end
                                && run.format.control == 0
                            {
                                run.format.reference = Some(if note.is_some() {
                                    crate::Reference::Note(name.clone())
                                } else {
                                    crate::Reference::Target(name.clone())
                                });
                                run.format.field_code = run
                                    .format
                                    .reference
                                    .as_ref()
                                    .map(|r| r.instruction().into());
                                run.format.object = object;
                                object = object.saturating_add(1);
                            }
                        }
                    }
                }
                fresh.push((piece.at, changed));
                done.push(piece);
            }
        }
        if done.is_empty() {
            return Err(NOT_LINKABLE);
        }
        if let (Some(place), Some(name)) = (place.filter(|p| p.name.is_none()), named) {
            let i = match fresh.iter().position(|(at, _)| *at == place.at) {
                Some(i) => i,
                None => {
                    let para = paragraph_at(&self.doc, place.at).ok_or("invalid selection")?;
                    fresh.push((place.at, para.clone()));
                    fresh.len() - 1
                }
            };
            let format = &mut fresh[i].1.format;
            let mut names = format.bookmarks.as_deref().unwrap_or(&[]).to_vec();
            names.push(name);
            format.bookmarks = Some(names.into());
        }
        self.put_paragraphs(fresh, text_bytes, word_count);
        Ok(done)
    }

    /// Put these in the place of the paragraphs that are there, as one step.
    pub(super) fn put_paragraphs(
        &mut self,
        fresh: Vec<(ParagraphAt, Paragraph)>,
        text_bytes: usize,
        word_count: usize,
    ) {
        debug_assert!(fresh
            .iter()
            .all(|(at, _)| paragraph_at_mut(&mut self.doc, *at).is_some()));
        self.break_typing_coalesce();
        let undo = UndoPayload::Paragraphs {
            old: fresh,
            old_text_bytes: text_bytes,
            old_word_count: word_count,
        };
        let (undo, _) = apply_undo_payload(
            &mut self.doc,
            &mut self.text_bytes,
            &mut self.word_count,
            undo,
        );
        self.record_change(undo, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(lines: &[(&str, u8)]) -> EditSession {
        let mut doc = EditSession::new_blank(false).document().clone();
        doc.blocks = lines
            .iter()
            .map(|(text, heading)| {
                Block::Paragraph(Box::new(Paragraph {
                    format: Format {
                        heading: *heading,
                        ..Default::default()
                    },
                    runs: vec![Run {
                        text: (*text).into(),
                        format: Format::default(),
                        picture: None,
                    }],
                }))
            })
            .collect();
        EditSession::from_document(doc)
    }
    fn piece(block: usize, start: usize, end: usize) -> TextMatch {
        TextMatch {
            at: (block, None),
            start,
            end,
        }
    }
    fn links(s: &EditSession, block: usize) -> Vec<(String, Option<String>)> {
        let para = paragraph_at(&s.doc, (block, None)).unwrap();
        para.runs
            .iter()
            .map(|r| {
                (
                    r.text.clone(),
                    r.format.link.as_ref().map(|l| l.to_string()),
                )
            })
            .collect()
    }

    #[test]
    fn named_points_move_with_text_and_history() {
        let mut edit = session(&[("one two", 0), ("آخر", 0)]);
        for bad in ["", "1abc", "_GoBack", "a b", "two-parts", &"a".repeat(41)] {
            assert!(!EditSession::valid_bookmark(bad));
        }
        let at = Some(((0, None), 4));
        edit.set_bookmark("باب_2", at).unwrap();
        edit.insert_text(DocPos::new(0, 1), "أ", None, false)
            .unwrap();
        assert_eq!(edit.link_position("باب_2"), Some(((0, None), 6)));
        edit.split_paragraph(DocPos::new(0, 3)).unwrap();
        assert_eq!(edit.link_position("باب_2"), Some(((1, None), 3)));
        assert!(edit.undo());
        assert!(edit.undo());
        assert_eq!(edit.link_position("باب_2"), at);
        edit.rename_bookmark("باب_2", "Part").unwrap();
        edit.set_bookmark("PART", Some(((1, None), 0))).unwrap();
        assert_eq!(edit.link_places().len(), 1);
        edit.set_bookmark("part", None).unwrap();
        assert_eq!(edit.link_position("Part"), None);
        assert!(edit.undo());
        assert_eq!(edit.link_position("Part"), Some(((1, None), 0)));
        assert!(edit.redo());
        assert_eq!(edit.link_position("Part"), None);
    }

    #[test]
    fn points_round_trip_inside_a_single_run() {
        let mut edit = session(&[("قبل وبعد", 0)]);
        let at = Some(((0, None), "قبل ".len()));
        edit.set_bookmark("هنا", at).unwrap();
        for write in [crate::write::write_docx, crate::write::write_odt] {
            let bytes = write(edit.document()).unwrap();
            let mut again = EditSession::open(&bytes).unwrap();
            assert_eq!(again.link_position("هنا"), at);
            again.set_bookmark("هنا", None).unwrap();
            let bytes = write(again.document()).unwrap();
            assert_eq!(
                EditSession::open(&bytes).unwrap().link_position("هنا"),
                None
            );
        }
    }

    #[test]
    fn add_change_and_remove_are_one_step_each() {
        let mut s = session(&[("see the site now", 0)]);
        let url = "https://example.com/";
        s.set_link(&[piece(0, 8, 12)], None, Some(url), None)
            .unwrap();
        assert_eq!(s.link_at((0, None), 9), Some((8..12, url.into())));
        assert_eq!(s.link_at((0, None), 12), Some((8..12, url.into())));
        assert_eq!(s.link_at((0, None), 13), None);
        assert_eq!(s.link_at((0, None), 7), None);
        // Typing right after a link, or right before it, does not grow it.
        s.insert_text(DocPos::new(0, 12), "s", None, false).unwrap();
        s.insert_text(DocPos::new(0, 8), "x", None, false).unwrap();
        let linked = links(&s, 0).into_iter().filter(|(_, link)| link.is_some());
        assert_eq!(
            linked.collect::<Vec<_>>(),
            [("site".into(), Some(url.into()))]
        );
        s.undo();
        s.undo();
        s.set_link(&[piece(0, 8, 12)], Some("page"), Some("mailto:a@b.c"), None)
            .unwrap();
        assert_eq!(s.full_text(), "see the page now");
        assert_eq!(links(&s, 0)[1].1.as_deref(), Some("mailto:a@b.c"));
        s.set_link(&[piece(0, 8, 12)], None, None, None).unwrap();
        let Block::Paragraph(p) = &s.document().blocks[0] else {
            panic!()
        };
        assert!(p
            .runs
            .iter()
            .all(|r| r.format.link.is_none() && !r.format.underline && r.format.color.is_none()));
        for _ in 0..3 {
            s.undo();
        }
        assert!(!s.can_undo());
        assert_eq!(s.full_text(), "see the site now");
        assert_eq!(links(&s, 0).len(), 1);
    }

    #[test]
    fn a_new_link_can_bring_its_own_text() {
        let mut s = session(&[("", 0)]);
        let done = s
            .set_link(
                &[piece(0, 0, 0)],
                Some("موقعنا"),
                Some("https://e.com/"),
                None,
            )
            .unwrap();
        assert_eq!((done[0].start, done[0].end), (0, "موقعنا".len()));
        assert_eq!(s.full_text(), "موقعنا");
        assert!(links(&s, 0)[0].1.is_some());
        assert!(s
            .set_link(&[piece(0, 0, 0)], None, Some("https://e.com/"), None)
            .is_err());
    }

    #[test]
    fn a_heading_gets_one_name_for_all_links_to_it() {
        let long = "A very long heading that goes on and on, far past forty letters";
        let mut s = session(&[("مُقدِّمة العمل", 1), (long, 2), ("go there", 0), (long, 2)]);
        let places = s.link_places();
        assert_eq!(places.len(), 3);
        s.set_link(&[piece(2, 0, 2)], None, None, Some(&places[0]))
            .unwrap();
        assert_eq!(links(&s, 2)[0].1.as_deref(), Some("#_مقدمة_العمل"));
        assert_eq!(s.link_target("_مقدمة_العمل"), Some((0, None)));
        let again = s.link_places();
        assert_eq!(again[0].name.as_deref(), Some("_مقدمة_العمل"));
        s.set_link(&[piece(2, 3, 8)], None, None, Some(&again[1]))
            .unwrap();
        let first = s.link_places()[1].name.clone().unwrap();
        assert!(first.encode_utf16().count() <= NAME_LEN);
        s.set_link(&[piece(2, 3, 8)], None, None, Some(&again[2]))
            .unwrap();
        let second = s.link_places()[2].name.clone().unwrap();
        assert_ne!(first, second);
        assert_eq!(s.link_target(&second), Some((3, None)));
        // A heading can hold a link to itself.
        let own = &s.link_places()[1];
        s.set_link(&[piece(1, 0, 1)], None, None, Some(own))
            .unwrap();
        assert_eq!(s.link_target("nowhere"), None);
        assert_eq!(s.link_target("_top"), Some((0, None)));
    }
}
