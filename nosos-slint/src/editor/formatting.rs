// SPDX-License-Identifier: MPL-2.0
//! Decorations in page points. These never enter a Page or an edit session.
use super::*;
use crate::FormattingMark;

/// Bound the number of Slint elements on unusually dense pages.
const LIMIT: usize = 8192;

#[derive(Default)]
struct Source {
    text: String,
    columns: Vec<usize>,
    hidden: Vec<(usize, SharedString)>,
}

impl Source {
    fn new(p: &Paragraph) -> Self {
        let mut source = Self::default();
        let mut hidden = p
            .format
            .hidden_text
            .iter()
            .flat_map(|runs| runs.iter())
            .peekable();
        for (index, run) in p.runs.iter().enumerate() {
            let at = source.text.len();
            while let Some((_, text)) = hidden.next_if(|(i, _)| *i == index) {
                source.hidden.push((at, text.as_str().into()));
            }
            if run.format.column_break {
                source.columns.push(at);
            }
            source.text.push_str(&run.text);
        }
        for (_, text) in hidden {
            source
                .hidden
                .push((source.text.len(), text.as_str().into()));
        }
        source
    }
}

pub(super) fn marks(
    layout: &DocumentLayout,
    doc: &Document,
    page: usize,
    ar: bool,
) -> Vec<FormattingMark> {
    let mut marks = Vec::new();
    let mut sources = HashMap::new();
    for src in layout.page_lines(page) {
        if marks.len() >= LIMIT {
            break;
        }
        let cell = src.cell.map(|(r, c, p, _)| (r, c, p));
        let para = match (&doc.blocks[src.block], cell) {
            (Block::Paragraph(p), None) => p.as_ref(),
            (Block::Table(rows), Some((r, c, p))) => &rows[r][c].paragraphs[p],
            _ => continue,
        };
        let source = sources
            .entry((src.block, cell))
            .or_insert_with(|| Source::new(para));
        let row = &layout.pages()[page].lines[src.line];
        let line = &row.line;
        let rtl = line.rtl;
        let size = (row.bounds.h * 0.72).clamp(6., 18.);
        let top = row.baseline() - size * 0.8;
        let start = row.bounds.x;
        let end = if rtl {
            start - size
        } else {
            start + line.width
        };
        let mut add = |x, label: &str, rtl, size, y| {
            if marks.len() < LIMIT {
                marks.push(FormattingMark {
                    x,
                    y,
                    size,
                    label: label.into(),
                    rtl,
                    hidden: false,
                });
            }
        };
        // Caret pairs are visual intervals. Their byte order gives the
        // direction of this particular run, including embedded RTL text.
        let skip = if rtl { line.carets.len() % 2 } else { 0 };
        let mut trailing = 0.;
        for [a, b] in line.carets[skip..].as_chunks::<2>().0 {
            let at = a.byte.min(b.byte);
            let Some(ch) = source.text.as_bytes().get(at) else {
                continue;
            };
            let mut middle = start + (a.x + b.x) * 0.5;
            let sign = match ch {
                b' ' => "·",
                0xc2 if source.text[at..].starts_with('\u{a0}') => "°",
                b'\t' => "→",
                _ => continue,
            };
            // Shaping collapses spaces at a line end. Give each dot a
            // separate place beyond the ink, before the paragraph sign.
            if a.x == b.x && *ch == b' ' {
                let step = size * 0.32;
                middle += (trailing + step * 0.5) * if rtl { -1. } else { 1. };
                trailing += step;
            }
            let em = if *ch == b'\t' {
                size.min((b.x - a.x).max(5.))
            } else {
                size
            };
            add(
                middle - em * 0.5,
                sign,
                a.byte > b.byte,
                em,
                top + (size - em) * 0.5,
            );
        }
        let end = if rtl { end - trailing } else { end + trailing };
        let last = line.range.end == source.text.len();
        let after = source.text.as_bytes().get(line.range.end);
        let hard = source
            .text
            .get(line.range.clone())
            .is_some_and(|s| s.ends_with(['\n', '\r']));
        let column = after == Some(&0x0b)
            || hard
                && source
                    .columns
                    .binary_search(&line.range.end.saturating_sub(1))
                    .is_ok();
        if hard && !column {
            add(end, "↵", rtl, size, top);
        }
        if last {
            let shift = if hard { size } else { 0. };
            add(
                if rtl { end - shift } else { end + shift },
                "¶",
                rtl,
                size,
                top,
            );
        }
        let page_break = after == Some(&0x0c)
            || last && para.format.break_after
            || last
                && cell.is_none()
                && matches!(doc.blocks.get(src.block + 1), Some(Block::Break))
            || line.range.start == 0 && para.format.page_break;
        let section =
            last && cell.is_none() && doc.sections.iter().any(|(at, _)| *at == src.block + 1);
        let mut edge = 0.;
        for (show, en, arabic) in [
            (page_break, "Page break", "فاصل صفحة"),
            (column, "Column break", "فاصل عمود"),
            (section, "Section break", "فاصل مقطعي"),
        ] {
            if show {
                let x = if rtl {
                    end - 61. - edge
                } else {
                    end + size + edge
                };
                add(
                    x.clamp(0., (layout.pages()[page].width - 60.).max(0.)),
                    if ar { arabic } else { en },
                    rtl,
                    8.,
                    top,
                );
                edge += 64.;
            }
        }
        let first = source
            .hidden
            .partition_point(|(at, _)| *at < line.range.start);
        for (at, text) in &source.hidden[first..] {
            if marks.len() >= LIMIT {
                break;
            }
            if !(line.range.contains(at) || (last || column) && *at == line.range.end) {
                break;
            }
            let x = line
                .carets
                .iter()
                .find(|c| c.byte == *at)
                .map_or(start, |c| start + c.x);
            marks.push(FormattingMark {
                x,
                y: top - size,
                size,
                label: text.clone(),
                rtl,
                hidden: true,
            });
        }
    }
    marks
}
