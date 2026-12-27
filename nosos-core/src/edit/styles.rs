// SPDX-License-Identifier: MPL-2.0
//! Giving paragraphs and text a style of the document, and taking away what
//! they say beside it.
use super::*;
use crate::{parse::styles::Open, patch::same_paragraph_format, write::Lists, StyleKind, Styles};
use std::ops::Range;

/// Direct formatting to reset, leaving the paragraph style in place.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    Characters,
    Paragraphs,
    All,
}

/// Only visual properties travel with the brush. In particular, never assign
/// the source run to a destination (it can own a hyperlink, field or object).
#[derive(Clone)]
pub struct Formatting {
    text: Format,
    paragraph: Option<Format>,
}

impl Formatting {
    /// Compare resolved appearance in both directions. A missing property
    /// is a wildcard in the one-way style writer.
    pub fn matches_text(a: &Format, b: &Format) -> bool {
        crate::parse::styles::PARTS_OF_LOOK
            .iter()
            .all(|part| (part.same)(a, b) && (part.same)(b, a))
    }

    pub fn matches_paragraph(a: &Format, b: &Format) -> bool {
        a.bidi.unwrap_or(a.rtl) == b.bidi.unwrap_or(b.rtl)
            && a.align == b.align
            && a.indent == b.indent
            && a.spacing == b.spacing
            && a.auto_spacing == b.auto_spacing
            && a.line_rule_at_least == b.line_rule_at_least
            && a.heading == b.heading
            && a.level == b.level
            && a.list == b.list
            && a.keep == b.keep
            && a.keep_lines == b.keep_lines
            && a.suppress_line_numbers == b.suppress_line_numbers
            && a.suppress_auto_hyphens == b.suppress_auto_hyphens
            && a.auto_space_de == b.auto_space_de
            && a.auto_space_dn == b.auto_space_dn
            && a.page_break == b.page_break
            && a.widow_control.unwrap_or(true) == b.widow_control.unwrap_or(true)
    }

    pub fn capture(text: &Format, first: &Paragraph, last: &Paragraph, range: DocRange) -> Self {
        let (start, end) = range.ordered();
        let len: usize = last.runs.iter().map(|r| r.text.len()).sum();
        let whole = start != end
            && start.offset <= marker_len(first)
            && (end.offset == len || start.block != end.block && end.offset == 0);
        let mut brush = Self {
            text: Format::default(),
            paragraph: whole.then(|| first.format.clone()),
        };
        copy_text(&mut brush.text, text);
        brush
    }

    pub fn apply_to(&self, target: &mut Format) {
        copy_text(target, &self.text);
        target.restyled = true;
    }
}

fn copy_text(target: &mut Format, source: &Format) {
    for part in &crate::parse::styles::PARTS_OF_LOOK {
        if target.symbol.is_none() || part.tag != "rFonts" {
            (part.take)(target, source);
        }
    }
}

fn paint_paragraph(p: &mut Paragraph, source: &Format) {
    let f = &mut p.format;
    f.align.clone_from(&source.align);
    f.indent = source.indent;
    f.indent_set = source.indent_set;
    f.spacing = source.spacing;
    f.auto_spacing = source.auto_spacing;
    f.line_rule_at_least = source.line_rule_at_least;
    f.keep = source.keep;
    f.keep_lines = source.keep_lines;
    f.suppress_line_numbers = source.suppress_line_numbers;
    f.suppress_auto_hyphens = source.suppress_auto_hyphens;
    f.auto_space_de = source.auto_space_de;
    f.auto_space_dn = source.auto_space_dn;
    f.page_break = source.page_break;
    f.widow_control = source.widow_control;
    f.frame.clone_from(&source.frame);
    f.rtl = source.bidi.unwrap_or(source.rtl);
    f.bidi = Some(f.rtl);
    for run in &mut p.runs {
        run.format.bidi = f.bidi;
    }
}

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
    change_text(para, part, |base, run| open.restyle_text(base, id, run))
}

fn change_text(
    para: &mut Paragraph,
    part: Range<usize>,
    mut change: impl FnMut(&Format, &mut Format) -> Result<()>,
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
        change(&para.format, &mut run.format)?
    }
    runs.extend(middle);
    runs.extend(right);
    para.runs = coalesce_runs(runs);
    Ok(())
}

impl EditSession {
    /// Sample the first selected character, or the typing format at the caret.
    pub fn copy_formatting(&self, range: DocRange) -> Result<Formatting> {
        let (from, to) = range.ordered();
        let (from, to) = (self.clamp_pos(from)?, self.clamp_pos(to)?);
        let paragraph = |at: DocPos| match &self.doc.blocks[at.block] {
            Block::Paragraph(p) => Ok(p.as_ref()),
            _ => Err("select a paragraph"),
        };
        let first = paragraph(from)?;
        let last = paragraph(to)?;
        let mut offset = from.offset.max(marker_len(first));
        let run = first.runs.iter().find(|r| {
            if offset < r.text.len() {
                return takes_style(&r.format);
            }
            offset -= r.text.len();
            false
        });
        let text = match run {
            Some(r) if from != to => r.format.clone(),
            _ => typed_format(first, from.offset),
        };
        Ok(Formatting::capture(&text, first, last, range))
    }

    pub fn paint_formatting(&mut self, range: DocRange, brush: &Formatting) -> Result<()> {
        self.format_range(range, |_, p, part, _| {
            if let Some(source) = &brush.paragraph {
                paint_paragraph(p, source)
            }
            // A click on whitespace changes the typing format only.
            if range.is_collapsed() {
                return Ok(());
            }
            change_text(p, part, |_, run| {
                brush.apply_to(run);
                Ok(())
            })
        })
    }

    pub fn clear_direct(&mut self, range: DocRange, layer: Clear) -> Result<()> {
        self.format_range(range, |open, p, part, lists| {
            if layer != Clear::Characters {
                let look = open.look(p.format.under.as_deref(), &p.format.style_id)?;
                open.settle(&mut p.format, &look, lists);
            }
            if layer != Clear::Paragraphs {
                restyle_part(open, p, part, "")?;
            }
            Ok(())
        })
    }

    // A selection ending just after a break excludes the next paragraph.
    // Both layers of an edit share a single undo record.
    fn format_range(
        &mut self,
        range: DocRange,
        mut change: impl FnMut(&mut Open<'_>, &mut Paragraph, Range<usize>, &Lists) -> Result<()>,
    ) -> Result<()> {
        self.ensure_editable()?;
        let (from, to) = range.ordered();
        let (from, to) = (self.clamp_pos(from)?, self.clamp_pos(to)?);
        let from = self.clear_of_objects(from, false);
        let to = self.clear_of_objects(to, true);
        let end = to.block + usize::from(from.block == to.block || to.offset != 0);
        self.restyle(self.styles(), from.block..end, |open, block, p, lists| {
            let part = if from == to {
                0..p.runs.iter().map(|r| r.text.len()).sum()
            } else {
                selected(p, block, from, to)
            };
            change(open, p, part, lists)
        })
    }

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
        if next.block_count() != self.block_count()
            || next.joined_text(true) != self.joined_text(true)
        {
            return Err("style would change document text");
        }
        self.commit_package(next)
    }
}
