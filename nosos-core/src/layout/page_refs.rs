// SPDX-License-Identifier: MPL-2.0
//! The number of the page that a bookmark is on, as a PAGEREF field shows it:
//! in a table of contents, or in "see page 12".
use super::*;
use crate::edit::{
    cut_graphics,
    fields::{groups, tokens},
    links::paragraphs,
    ParagraphAt,
};
use std::collections::BTreeMap;

/// How often pages are laid out for the numbers in the text. A longer number
/// can move the text, and so the number itself.
pub(crate) const MOST_ROUNDS: usize = 3;

/// Where the bookmarks of a document are.
pub(crate) struct PageReferences {
    places: BTreeMap<String, (ParagraphAt, usize)>,
}

/// The name in a PAGEREF instruction, in small letters, and the numbers it
/// asks for. None for another field, or one that asks for more than a number.
fn instruction(code: &str) -> Option<(String, Option<&'static str>)> {
    let mut args = tokens(code)?.into_iter();
    if !args.next()?.eq_ignore_ascii_case("PAGEREF") {
        return None;
    }
    let name = args.next().filter(|name| !name.starts_with('\\'))?;
    let mut numbers = None;
    while let Some(arg) = args.next() {
        // The number is a link, which says nothing of how it looks.
        if arg.eq_ignore_ascii_case("\\h") {
            continue;
        }
        let kind = match arg.strip_prefix("\\*")? {
            "" => args.next()?,
            kind => kind.to_owned(),
        };
        let small = kind.starts_with(|c: char| c.is_ascii_lowercase());
        numbers = match (kind.to_ascii_lowercase().as_str(), small) {
            ("mergeformat" | "charformat", _) => numbers,
            ("arabic", _) => Some("decimal"),
            ("roman", true) => Some("lowerRoman"),
            ("roman", false) => Some("upperRoman"),
            ("alphabetic", true) => Some("lowerLetter"),
            ("alphabetic", false) => Some("upperLetter"),
            ("arabicabjad", _) => Some("arabicAbjad"),
            ("arabicalpha", _) => Some("arabicAlpha"),
            _ => return None,
        }
    }
    Some((name.to_lowercase(), numbers))
}

impl PageReferences {
    pub(crate) fn new(doc: &Document) -> Self {
        Self {
            places: doc.bookmark_positions(),
        }
    }

    /// Whether an instruction asks for the page of a bookmark that is here.
    pub(crate) fn knows(&self, code: &str) -> bool {
        instruction(code).is_some_and(|(name, _)| self.places.contains_key(&name))
    }

    /// What a PAGEREF field shows: the number that a PAGE field on the page of
    /// the bookmark would show there. None when the page is not known.
    pub(crate) fn text(
        &self,
        doc: &Document,
        layout: &DocumentLayout,
        code: &str,
        previous: &str,
    ) -> Option<String> {
        let (name, numbers) = instruction(code)?;
        let ((block, cell), offset) = *self.places.get(&name)?;
        let (page, _) = layout.find_line_for_cursor(block, cell, offset)?;
        match numbers {
            Some(kind) => Some(crate::parse::number(
                layout.numbers_on(doc, page)?.current,
                kind,
            )),
            None => layout.page_field_text(doc, page, PageField::Page, previous),
        }
    }

    fn renumbered(
        &self,
        doc: &Document,
        layout: &DocumentLayout,
        p: &Paragraph,
    ) -> Option<Paragraph> {
        let mut changes = vec![];
        let (mut run, mut at) = (0, 0);
        for group in groups(p) {
            let (first, start) = (run, at);
            let old: String = group.iter().map(|r| r.text.as_str()).collect();
            run += group.len();
            at += old.len();
            let Some(code) = group[0].format.field_code.as_deref() else {
                continue;
            };
            if group.iter().any(|r| r.picture.is_some()) {
                continue;
            }
            let new = self.text(doc, layout, code, &old);
            if let Some(new) = new.filter(|new| *new != old) {
                changes.push((first..run, start..at, new))
            }
        }
        if changes.is_empty() {
            return None;
        }
        let mut out = p.clone();
        for (runs, span, new) in changes.into_iter().rev() {
            cut_graphics(&mut out, span, new.len(), true);
            let mut run = out.runs[runs.start].clone();
            run.text = new;
            out.runs.splice(runs, [run]);
        }
        Some(out)
    }
}

/// Whether the text of a document asks for the page of something.
fn refers(doc: &Document) -> bool {
    paragraphs(doc).any(|(_, p)| {
        let mut codes = p.runs.iter().filter_map(|r| r.format.field_code.as_deref());
        codes.any(|code| instruction(code).is_some())
    })
}

/// The document with the right numbers of the pages it refers to, for the
/// pages of `layout`. They are put into `onto`, the same document with other
/// numbers in its text, if there is one. None when nothing is different.
pub fn page_references(
    doc: &Document,
    layout: &DocumentLayout,
    onto: Option<Document>,
) -> Option<Document> {
    if !refers(doc) {
        return onto;
    }
    let places = PageReferences::new(doc);
    let mut fresh = vec![];
    for (at, p) in paragraphs(onto.as_ref().unwrap_or(doc)) {
        if let Some(new) = places.renumbered(doc, layout, p) {
            fresh.push((at, new))
        }
    }
    if fresh.is_empty() {
        return onto;
    }
    tracing::debug!(paragraphs = fresh.len(), "page references renumbered");
    let mut out = onto.unwrap_or_else(|| doc.clone());
    for ((block, cell), new) in fresh {
        match (&mut out.blocks[block], cell) {
            (Block::Paragraph(p), None) => **p = new,
            (Block::Table(rows), Some((r, c, i))) => rows[r][c].paragraphs[i] = new,
            _ => (),
        }
    }
    Some(out)
}

/// The document as it is read: with the numbers of its own pages where it
/// refers to them. None when it has them, or when its pages are not known: the
/// numbers of the file are better than none.
pub(super) fn settled(doc: &Document) -> Option<Document> {
    if !refers(doc) {
        return None;
    }
    let mut out: Option<Document> = None;
    for _ in 0..MOST_ROUNDS {
        let now = out.as_ref().unwrap_or(doc);
        let Ok(mut layout) = DocumentLayout::new(now, true) else {
            break;
        };
        if layout.ensure_all(now).is_err() {
            break;
        }
        match page_references(now, &layout, None) {
            Some(next) => out = Some(next),
            None => break,
        }
    }
    out
}
