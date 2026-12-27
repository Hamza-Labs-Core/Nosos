// SPDX-License-Identifier: MPL-2.0
//! Giving paragraphs and text a style of the document, and taking away what
//! they say beside it.
use super::*;
use crate::{parse::styles::Open, patch::same_paragraph_format, write::Lists, StyleKind, Styles};
use std::ops::Range;

/// What a style works on: a mark of a list, an object and a note have a look
/// for another reason.
fn takes_style(f: &Format) -> bool {
    !f.generated_marker && f.object == 0 && f.note.is_none()
}

/// Give a part of the text of a paragraph a character style, or none.
fn restyle_part(
    open: &mut Open<'_>,
    para: &mut Paragraph,
    part: Range<usize>,
    id: &str,
) -> Result<()> {
    if part.is_empty() {
        return Ok(());
    }
    let (mut runs, rest) = split_runs_at(para, part.start);
    let rest = Paragraph {
        runs: rest,
        ..Default::default()
    };
    let (mut middle, right) = split_runs_at(&rest, part.len());
    for run in middle.iter_mut().filter(|r| takes_style(&r.format)) {
        open.restyle_text(&para.format, id, &mut run.format)?
    }
    runs.extend(middle);
    runs.extend(right);
    para.runs = coalesce_runs(runs);
    Ok(())
}

impl EditSession {
    /// The styles to choose from in this document.
    pub fn styles(&self) -> Arc<Styles> {
        let own = self.doc.styles.clone();
        own.unwrap_or_else(Styles::new_document)
    }

    /// Whether the style with a key of [`Styles::list`] is for paragraphs.
    pub fn style_kind(&self, key: &str) -> Result<StyleKind> {
        let (styles, id) = self.styles().find(key)?;
        styles.kind(&id)
    }

    /// Give the paragraphs of a selection a style of [`Styles::list`], by its
    /// key, or the selected text if it is one for text.
    pub fn apply_style(&mut self, range: DocRange, key: &str) -> Result<()> {
        self.ensure_editable()?;
        let (styles, id) = self.styles().find(key)?;
        let (from, to) = range.ordered();
        let (from, to) = (self.clamp_pos(from)?, self.clamp_pos(to)?);
        if styles.kind(&id)? == StyleKind::Paragraph {
            return self.restyle(styles, from.block..to.block + 1, |open, _, para, lists| {
                open.restyle(para, &id, lists)
            });
        }
        let from = self.clear_of_objects(from, false);
        let to = self.clear_of_objects(to, true);
        if from == to {
            return Ok(());
        }
        self.restyle(styles, from.block..to.block + 1, |open, block, para, _| {
            let part = selected(para, block, from, to);
            restyle_part(open, para, part, &id)
        })
    }

    /// Take away what the selected text says beside the style of its
    /// paragraph. Where all of a paragraph is selected, or at a caret, what the
    /// paragraph says goes too.
    pub fn clear_formatting(&mut self, range: DocRange) -> Result<()> {
        self.ensure_editable()?;
        let (from, to) = range.ordered();
        let (from, to) = (self.clamp_pos(from)?, self.clamp_pos(to)?);
        let caret = from == to;
        let styles = self.styles();
        self.restyle(
            styles,
            from.block..to.block + 1,
            |open, block, para, lists| {
                let marker = marker_len(para);
                let len: usize = para.runs.iter().map(|r| r.text.len()).sum();
                let part = selected(para, block, from, to);
                if caret || part.start <= marker && part.end == len {
                    for run in para
                        .runs
                        .iter_mut()
                        .filter(|r| takes_style(&r.format) && !(caret && r.format.hidden))
                    {
                        open.restyle_text(&para.format, "", &mut run.format)?
                    }
                    return open.clear_paragraph(para, lists);
                }
                restyle_part(open, para, part, "")
            },
        )
    }

    /// The lists that paragraphs can be in, also by their style alone.
    pub(super) fn all_lists(&self, styles: &Styles) -> Lists {
        let mut all = self.doc.lists.clone();
        for (id, list) in styles.lists() {
            if !all.contains_key(id) {
                all.insert(id.clone(), list.clone());
            }
        }
        all
    }

    /// Change paragraphs, those in the cells of tables too, that have a mark of
    /// their list again afterwards. Nothing is to undo when none looks new.
    fn restyle(
        &mut self,
        styles: Arc<Styles>,
        blocks: Range<usize>,
        mut change: impl FnMut(&mut Open<'_>, usize, &mut Paragraph, &Lists) -> Result<()>,
    ) -> Result<()> {
        let mut new = self.doc.blocks[blocks.clone()].to_vec();
        let mut lists: Vec<Arc<str>> = vec![];
        let known = &self.all_lists(&styles);
        styles.open(|open| {
            let mut one = |at: usize, para: &mut Paragraph| -> Result<()> {
                let was = para.format.list.clone();
                change(open, at, para, known)?;
                if para.format.list == was && marker_len(para) == 0 {
                    return Ok(());
                }
                // The mark is that of the new list, and looks like the text.
                let marker = marker_len(para);
                cut_graphics(para, 0..marker, 0, false);
                para.runs.retain(|r| !r.format.generated_marker);
                lists.extend([was, para.format.list.clone()]);
                if let Some(mark) = new_mark(&para.format, known) {
                    para.runs.insert(0, mark)
                }
                Ok(())
            };
            for (i, block) in new.iter_mut().enumerate() {
                match block {
                    Block::Paragraph(para) => one(blocks.start + i, para)?,
                    Block::Table(rows) => {
                        let cells = rows.iter_mut().flatten();
                        for para in cells.flat_map(|c| &mut c.paragraphs) {
                            // All of a table is selected with the text around it.
                            one(usize::MAX, para)?
                        }
                    }
                    Block::Break => {}
                }
            }
            Ok(())
        })?;
        let old = self.doc.blocks[blocks.clone()].iter();
        if old.zip(&new).all(|(old, new)| same_block(old, new)) {
            return Ok(());
        }
        let mut needed: Vec<_> = lists
            .iter()
            .filter_map(|l| known.get_key_value(l))
            .collect();
        needed.retain(|(id, _)| !self.doc.lists.contains_key(*id));
        let needed: Lists = needed
            .into_iter()
            .map(|(i, l)| (i.clone(), l.clone()))
            .collect();
        let (old_text_bytes, old_word_count) = (self.text_bytes, self.word_count);
        let old_blocks = self.doc.blocks[blocks.clone()].to_vec();
        self.break_typing_coalesce();
        let doc = self.doc_mut();
        doc.styles = Some(styles);
        doc.lists.extend(needed);
        for (block, new) in doc.blocks[blocks.clone()].iter_mut().zip(new) {
            *block = new
        }
        lists.sort();
        lists.dedup();
        lists.retain(|list| !matches!(&**list, "" | "0"));
        let mut markers = vec![];
        if !lists.is_empty() {
            markers = relabel_list_markers(doc, &lists, blocks.clone());
            let shift = |para: &mut Paragraph| {
                if lists.contains(&para.format.list) {
                    let marker = marker_len(para);
                    shift_graphics(para, 0, marker)
                }
            };
            for block in &mut doc.blocks[blocks.clone()] {
                match block {
                    Block::Paragraph(para) => shift(para),
                    Block::Table(rows) => {
                        let cells = rows.iter_mut().flatten();
                        cells.flat_map(|c| &mut c.paragraphs).for_each(shift)
                    }
                    Block::Break => {}
                }
            }
        }
        self.text_bytes = document_text_bytes(&self.doc);
        self.word_count = document_word_count(&self.doc);
        self.record_change(
            UndoPayload::Blocks {
                start: blocks.start,
                old_blocks,
                new_len: blocks.len(),
                old_sections: None,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
        Ok(())
    }

    /// The format of the paragraph that Enter starts at the end of one, when
    /// the style of that asks for another style after it. An item of a list
    /// that is not of its style goes on with the list, unless it is a heading.
    pub fn next_style(&self, format: &Format) -> Option<Format> {
        let listed = !matches!(&*format.list, "" | "0");
        if format.style_id.is_empty() {
            return None;
        }
        let styles = self.styles();
        let next = styles.open(|open| {
            let Some(id) = open.next(&format.style_id) else {
                return Ok(None);
            };
            let item = listed && !(1..=9).contains(&format.heading);
            if item && open.look(None, &format.style_id)?.list != format.list {
                return Ok(None);
            }
            let mut para = Paragraph {
                format: format.clone(),
                runs: vec![],
            };
            open.restyle(&mut para, &id, &self.all_lists(&styles))?;
            Ok(Some(para.format))
        });
        next.ok().flatten()
    }

    /// The same, with its mark where that style numbers its paragraphs.
    pub(super) fn start_style(&mut self, format: &Format) -> Option<(Format, Option<Run>)> {
        let next = self.next_style(format)?;
        if !self.doc.lists.contains_key(&next.list) {
            if let Some(list) = self.styles().lists().get(&next.list) {
                self.doc_mut().lists.insert(next.list.clone(), list.clone());
            }
        }
        let mark = new_mark(&next, &self.doc.lists);
        Some((next, mark))
    }

    /// How text typed at `offset` of a paragraph looks in a character style,
    /// or with an empty key without any look of its own.
    pub fn typed_in_style(&mut self, para: &Paragraph, offset: usize, key: &str) -> Result<Format> {
        let mut format = typed_format(para, offset);
        let (styles, id) = match key {
            "" => (self.styles(), "".into()),
            key => self.styles().find(key)?,
        };
        if !id.is_empty() && styles.kind(&id)? != StyleKind::Character {
            return Err(crate::NO_STYLE);
        }
        styles.open(|open| open.restyle_text(&para.format, &id, &mut format))?;
        // The style is in the document once text can have it.
        self.doc_mut().styles = Some(styles);
        Ok(format)
    }
}

/// The mark of a paragraph of a list, which has yet to get its number.
pub(super) fn new_mark(f: &Format, lists: &Lists) -> Option<Run> {
    if matches!(&*f.list, "" | "0") {
        return None;
    }
    let level = lists.get(&f.list).map(|s| &s.levels[f.level.min(8)]);
    Some(Run {
        text: String::new(),
        format: mark::mark_format(f, level),
        picture: None,
    })
}

fn same_block(a: &Block, b: &Block) -> bool {
    match (a, b) {
        (Block::Paragraph(a), Block::Paragraph(b)) => same_look(a, b),
        (Block::Table(a), Block::Table(b)) => {
            let a = a.iter().flatten().flat_map(|c| &c.paragraphs);
            let b = b.iter().flatten().flat_map(|c| &c.paragraphs);
            a.zip(b).all(|(a, b)| same_look(a, b))
        }
        _ => true,
    }
}
/// Whether a paragraph has the style and the look that it had. The number of
/// an item may still be missing.
fn same_look(a: &Paragraph, b: &Paragraph) -> bool {
    let as_before = |a: &Format, b: &Format| Format {
        restyled: a.restyled,
        ..b.clone()
    };
    let (f, g) = (&a.format, &as_before(&a.format, &b.format));
    let tabs = |f: &Format| format!("{:?}", f.tab_stops);
    let text = |p: &Paragraph| {
        let own = p.runs.iter().filter(|r| !r.format.generated_marker);
        own.cloned().collect::<Vec<_>>()
    };
    let (own, new) = (text(a), text(b));
    same_paragraph_format(f, g)
        && f.style_id == g.style_id
        && f.frame == g.frame
        && f.contextual_spacing == g.contextual_spacing
        && f.hyphenate == g.hyphenate
        && tabs(f) == tabs(g)
        && own.len() == new.len()
        && own.iter().zip(&new).all(|(a, b)| {
            a.text == b.text
                && a.format.char_style == b.format.char_style
                && formats_match(&a.format, &as_before(&a.format, &b.format))
        })
}

/// The part of a paragraph that is between two places.
fn selected(para: &Paragraph, block: usize, from: DocPos, to: DocPos) -> Range<usize> {
    let len = para.runs.iter().map(|r| r.text.len()).sum();
    let start = if block == from.block { from.offset } else { 0 };
    let end = if block == to.block { to.offset } else { len };
    start.min(len)..end.clamp(start.min(len), len)
}

impl EditSession {
    /// Local settings only. An empty key starts a new style.
    pub fn style_definition(&self, key: &str) -> Result<StyleDefinition> {
        if key.is_empty() {
            return Ok(StyleDefinition::default());
        }
        let (styles, id) = self.styles().find(key)?;
        crate::patch::definition::read(&styles, &id)
    }

    /// Reimport the edited package so direct properties (even those equal to
    /// the old inherited value), table layers and character styles keep priority.
    pub fn define_style(&mut self, key: &str, definition: &StyleDefinition) -> Result<()> {
        self.ensure_editable()?;
        if self.doc.odt_origin.is_some() {
            return Err("styles require DOCX");
        }
        let target = if key.is_empty() {
            None
        } else {
            Some(self.styles().find(key)?)
        };
        let doc = crate::patch::definition::apply(&self.doc, target, definition)?;
        let next = Self::from_document(doc);
        if next.block_count() != self.block_count() || next.full_text() != self.full_text() {
            return Err("style would change document text");
        }
        self.commit_package(next)
    }
}
