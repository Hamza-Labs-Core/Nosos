// SPDX-License-Identifier: MPL-2.0
//! Giving paragraphs and text a style of the document, and taking away what
//! they say beside it.
use super::*;
use crate::{parse::styles::Open, write::Lists, StyleKind, Styles};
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
                    for run in para.runs.iter_mut().filter(|r| takes_style(&r.format)) {
                        open.restyle_text(&para.format, "", &mut run.format)?
                    }
                    return open.clear_paragraph(para, lists);
                }
                restyle_part(open, para, part, "")
            },
        )
    }

    /// Change paragraphs that have a mark of their list again afterwards.
    fn restyle(
        &mut self,
        styles: Arc<Styles>,
        blocks: Range<usize>,
        mut change: impl FnMut(&mut Open<'_>, usize, &mut Paragraph, &Lists) -> Result<()>,
    ) -> Result<()> {
        let mut new = self.doc.blocks[blocks.clone()].to_vec();
        let mut lists: Vec<Arc<str>> = vec![];
        let known = &self.doc.lists;
        styles.open(|open| {
            for (i, block) in new.iter_mut().enumerate() {
                let Block::Paragraph(para) = block else {
                    continue;
                };
                let was = para.format.list.clone();
                change(open, blocks.start + i, para, known)?;
                if para.format.list == was && marker_len(para) == 0 {
                    continue;
                }
                // The mark is that of the new list, and looks like the text.
                let marker = marker_len(para);
                cut_graphics(para, 0..marker, 0);
                para.runs.retain(|r| !r.format.generated_marker);
                lists.extend([was, para.format.list.clone()]);
                if !matches!(&*para.format.list, "" | "0") {
                    let level = known.get(&para.format.list);
                    let level = level.map(|s| &s.levels[para.format.level.min(8)]);
                    let mark = Run {
                        text: String::new(),
                        format: mark::mark_format(&para.format, level),
                        picture: None,
                    };
                    para.runs.insert(0, mark)
                }
            }
            Ok(())
        })?;
        let (old_text_bytes, old_word_count) = (self.text_bytes, self.word_count);
        let old_blocks = self.doc.blocks[blocks.clone()].to_vec();
        self.break_typing_coalesce();
        let doc = self.doc_mut();
        doc.styles = Some(styles);
        for (block, new) in doc.blocks[blocks.clone()].iter_mut().zip(new) {
            *block = new
        }
        lists.sort();
        lists.dedup();
        lists.retain(|list| !matches!(&**list, "" | "0"));
        let mut markers = vec![];
        if !lists.is_empty() {
            markers = relabel_list_markers(doc, &lists, blocks.clone());
            for block in &mut doc.blocks[blocks.clone()] {
                if let Block::Paragraph(para) = block {
                    if lists.contains(&para.format.list) {
                        let marker = marker_len(para);
                        shift_graphics(para, 0, marker)
                    }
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
    /// the style of that asks for another style after it.
    pub fn next_style(&self, format: &Format) -> Option<Format> {
        let listed = !matches!(&*format.list, "" | "0");
        if format.style_id.is_empty() || listed && !format.restyled {
            return None;
        }
        let next = self.styles().open(|open| {
            let Some(id) = open.next(&format.style_id) else {
                return Ok(None);
            };
            let mut para = Paragraph {
                format: format.clone(),
                runs: vec![],
            };
            open.restyle(&mut para, &id, &self.doc.lists)?;
            Ok(Some(para.format))
        });
        next.ok().flatten()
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

/// The part of a paragraph that is between two places.
fn selected(para: &Paragraph, block: usize, from: DocPos, to: DocPos) -> Range<usize> {
    let len = para.runs.iter().map(|r| r.text.len()).sum();
    let start = if block == from.block { from.offset } else { 0 };
    let end = if block == to.block { to.offset } else { len };
    start.min(len)..end.clamp(start.min(len), len)
}
