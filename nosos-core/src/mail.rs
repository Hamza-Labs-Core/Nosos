// SPDX-License-Identifier: MPL-2.0
//! Print stock in millimetres. Table cells are stored in reading order.
//! w:bidiVisual places logical cell zero on the right exactly once.
use crate::edit::tools::{cell_text, plain_paragraph};
use crate::edit::{digits, MAX_DOC_BYTES, MAX_NEW_CELLS, MAX_TABLE_COLS, MAX_TABLE_ROWS};
use crate::table::{CellOrigin, Vertical};
use crate::{Block, Cell, Document, Paragraph, Result, Section};

const PT: f32 = 72. / 25.4;
/// DL, C5, C4, Monarch and US number 10 in landscape orientation.
pub const ENVELOPES: [[f32; 2]; 5] = [
    [220., 110.],
    [229., 162.],
    [324., 229.],
    [190.5, 98.425],
    [241.3, 104.775],
];

#[derive(Debug, Clone, Copy)]
pub struct Sheet {
    pub paper: [f32; 2],
    /// Left/right and top/bottom margins to the pitch grid, in mm.
    pub margins: [f32; 2],
    pub across: usize,
    pub down: usize,
}

/// Avery 5160, L7163, L7160 and 5163. Grid pitch includes the gutter,
/// split equally between neighbouring labels inside the cell padding.
pub const SHEETS: [Sheet; 4] = [
    Sheet {
        paper: [215.9, 279.4],
        margins: [3.175, 12.7],
        across: 3,
        down: 10,
    },
    Sheet {
        paper: [210., 297.],
        margins: [3.4, 15.15],
        across: 2,
        down: 7,
    },
    Sheet {
        paper: [210., 297.],
        margins: [3.4, 15.15],
        across: 3,
        down: 7,
    },
    Sheet {
        paper: [215.9, 279.4],
        margins: [4.7625, 12.7],
        across: 2,
        down: 5,
    },
];

fn page(paper: [f32; 2], margins: [f32; 2], rtl: bool) -> Result<Document> {
    let [width, height] = paper.map(|v| v * PT);
    let [x, y] = margins.map(|v| v * PT);
    if ![width, height].iter().all(|v| (72.0..=1584.).contains(v))
        || ![x, y].iter().all(|v| (0.0..=500.).contains(v))
        || width - 2. * x < 24.
        || height - 2. * y < 32.
    {
        return Err("invalid stationery dimensions");
    }
    Ok(Document {
        section: Section {
            width,
            height,
            rtl: Some(rtl),
            margins: [y, x, y, x],
            ..Default::default()
        },
        directed_runs: true,
        ..Default::default()
    })
}

fn address(value: &str, rtl: bool, size: f32) -> Vec<Paragraph> {
    value
        .split('\n')
        .map(|s| {
            let mut p = plain_paragraph(s.trim(), rtl);
            p.format.spacing = [Some(0.), Some(0.), Some(-1.)];
            p.format.align = "left".into();
            p.format.para_mark_size = Some(size);
            for r in &mut p.runs {
                r.format.size = Some(size);
                r.format.cs_size = Some(size);
            }
            p
        })
        .collect()
}

pub fn envelope(paper: [f32; 2], sender: &str, recipient: &str, rtl: bool) -> Result<Document> {
    envelope_with_margins(paper, [12., 10.], sender, recipient, rtl)
}

pub fn envelope_with_margins(
    paper: [f32; 2],
    margins: [f32; 2],
    sender: &str,
    recipient: &str,
    rtl: bool,
) -> Result<Document> {
    let mut doc = page(paper, margins, rtl)?;
    if recipient.trim().is_empty()
        || sender.len() + recipient.len() > 8192
        || sender.lines().count() > 8
        || recipient.lines().count() > 12
    {
        return Err("invalid recipient list");
    }
    if !sender.trim().is_empty() {
        doc.blocks.extend(
            address(sender, rtl, 10.)
                .into_iter()
                .map(|p| Block::Paragraph(Box::new(p))),
        );
    }
    let offset = (paper[0] - margins[0] * 2.) * PT * 0.38;
    let distance = (paper[1] * 0.43 - margins[1]) * PT - doc.blocks.len() as f32 * 13.;
    for (i, mut p) in address(recipient, rtl, 14.).into_iter().enumerate() {
        if i == 0 {
            p.format.spacing[0] = Some(distance.max(6.));
        }
        p.format.indent[0] = offset;
        p.format.indent_set[0] = true;
        doc.blocks.push(Block::Paragraph(Box::new(p)));
    }
    tracing::info!(rtl, "created envelope");
    Ok(doc)
}

/// A Word table can itself be used as the recipient list.
pub fn table_addresses(rows: &[Vec<Cell>], rtl: bool) -> Vec<String> {
    rows.iter()
        .filter(|row| !row.first().is_some_and(|c| c.header_row))
        .map(|row| {
            let text = row
                .iter()
                .map(cell_text)
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            digits(&text, rtl)
        })
        .collect()
}

pub fn labels(sheet: Sheet, values: &[String], repeat: bool, rtl: bool) -> Result<Document> {
    let Sheet {
        paper,
        margins,
        across,
        down,
    } = sheet;
    let mut doc = page(paper, margins, rtl)?;
    if !(1..=MAX_TABLE_COLS).contains(&across)
        || !(1..=MAX_TABLE_ROWS).contains(&down)
        || values.is_empty()
    {
        return Err("invalid stationery dimensions");
    }
    let slots = across * down;
    let pages = if repeat {
        1
    } else {
        values.len().div_ceil(slots)
    };
    if pages > MAX_NEW_CELLS / slots {
        return Err("mail merge limit");
    }
    let width = (paper[0] - margins[0] * 2.) * PT / across as f32;
    let height = (paper[1] - margins[1] * 2.) * PT / down as f32;
    if width < 36. || height < 18. {
        return Err("invalid stationery dimensions");
    }
    // Leave room under the grid for the page-break paragraph in Word.
    doc.section.margins[2] = (doc.section.margins[2] - 18.).max(0.);
    let mut remaining = MAX_DOC_BYTES;
    for page_index in 0..pages {
        if page_index > 0 {
            doc.blocks.push(Block::Break);
        }
        let mut rows = Vec::with_capacity(down);
        for i in 0..down {
            let mut line = Vec::with_capacity(across);
            for column in 0..across {
                let idx = if repeat {
                    0
                } else {
                    page_index * slots + i * across + column
                };
                let value = values.get(idx).map_or("", String::as_str);
                remaining = remaining
                    .checked_sub(value.len())
                    .ok_or("mail merge limit")?;
                if value.len() > 8192 || value.lines().count() > 32 {
                    return Err("mail merge limit");
                }
                let pad = [0., 9., 0., 9.];
                line.push(Cell {
                    column,
                    mirrored: rtl,
                    span: 1,
                    rows: 1,
                    width: Some(width),
                    table_width: Some(width * across as f32),
                    row_height: Some((height, true)),
                    cell_margins: Some(pad),
                    origin: CellOrigin {
                        vertical: Vertical::Center,
                        keep: true,
                        table_margins: Some(pad),
                        fixed_layout: Some(true),
                        ..Default::default()
                    },
                    paragraphs: address(value, rtl, 10.),
                    ..Default::default()
                });
            }
            rows.push(line);
        }
        doc.blocks.push(Block::Table(rows));
    }
    tracing::info!(pages, across, down, rtl, repeat, "created label sheets");
    Ok(doc)
}
