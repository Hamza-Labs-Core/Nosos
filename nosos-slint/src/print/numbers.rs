// SPDX-License-Identifier: MPL-2.0
//! The number of the page, and how many there are, in the text itself. The
//! layout of the editor shows there what the file says, so that the places in
//! the text stay those of the file. On paper they have to be right.
use super::*;
use nosos_core::Paragraph;
use std::ops::Range;

/// Text of a paragraph that is replaced, and how long the new text is.
type Changed = (Range<usize>, usize);

/// The document with the numbers of the pages it is laid out on. None when it
/// has them.
pub(super) fn numbered(doc: &Document, layout: &DocumentLayout) -> Option<Document> {
    let mut out: Option<Document> = None;
    for (block, found) in doc.blocks.iter().enumerate() {
        match found {
            Block::Paragraph(p) => {
                let Some(new) = renumbered(doc, layout, p, block, None) else {
                    continue;
                };
                let out = out.get_or_insert_with(|| doc.clone());
                out.blocks[block] = Block::Paragraph(Box::new(new));
            }
            Block::Table(rows) => {
                for (r, row) in rows.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        for (i, p) in cell.paragraphs.iter().enumerate() {
                            let at = Some((r, c, i));
                            let Some(new) = renumbered(doc, layout, p, block, at) else {
                                continue;
                            };
                            let out = out.get_or_insert_with(|| doc.clone());
                            if let Block::Table(rows) = &mut out.blocks[block] {
                                rows[r][c].paragraphs[i] = new;
                            }
                        }
                    }
                }
            }
            Block::Break => {}
        }
    }
    // What refers to a page moves with the page it is about.
    nosos_core::page_references(doc, layout, out)
}

fn renumbered(
    doc: &Document,
    layout: &DocumentLayout,
    p: &Paragraph,
    block: usize,
    cell: Option<(usize, usize, usize)>,
) -> Option<Paragraph> {
    if p.runs.iter().all(|run| run.format.field.is_none()) {
        return None;
    }
    let mut out = p.clone();
    let mut changed: Vec<Changed> = vec![];
    let mut offset = 0;
    for run in &mut out.runs {
        let start = offset;
        offset += run.text.len();
        let Some(field) = run.format.field else {
            continue;
        };
        let text = if run.format.field_continuation {
            // The number is all in the first part.
            Some(String::new())
        } else {
            layout
                .find_line_for_cursor(block, cell, start)
                .and_then(|(page, _)| layout.page_field_text(doc, page, field, &run.text))
        };
        if let Some(text) = text.filter(|text| *text != run.text) {
            changed.push((start..offset, text.len()));
            run.text = text;
        }
    }
    if changed.is_empty() {
        return None;
    }
    // Links to a place in the paragraph, and pictures in it, move with the text.
    if let Some(anchors) = &mut out.format.anchors {
        for mark in Arc::make_mut(anchors) {
            mark.offset = moved(mark.offset, &changed);
        }
    }
    if let Some(graphics) = out.format.graphics.as_deref() {
        let graphics = graphics.iter().cloned().map(|mut graphic| {
            graphic.text_offset = moved(graphic.text_offset, &changed);
            graphic
        });
        out.format.graphics = Some(graphics.collect());
    }
    Some(out)
}

/// Where a place in the text is once these parts of it are replaced. One
/// inside a part goes to its start.
fn moved(offset: usize, changed: &[Changed]) -> usize {
    let (mut old, mut new) = (0, 0);
    for (range, length) in changed {
        if offset < range.end {
            return new + offset.min(range.start) - old;
        }
        new += range.start - old + length;
        old = range.end;
    }
    new + offset - old
}

#[test]
fn places_in_the_text_move_with_the_numbers() {
    // "ab1cd23e" becomes "ab100cd4e".
    let changed = [(2..3, 3), (5..7, 1)];
    let places: Vec<_> = (0..=8).map(|at| moved(at, &changed)).collect();
    assert_eq!(places, [0, 1, 2, 5, 6, 7, 7, 8, 9]);
    assert_eq!(moved(4, &[]), 4);
}
