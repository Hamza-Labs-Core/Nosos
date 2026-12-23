// SPDX-License-Identifier: MPL-2.0
//! Documents that opened in full while one allowance of work covered the whole
//! document open in full, and for editing, with limits by page. Each size is
//! close to the largest that did.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::EditSession, layout_for_editing, parse, Block, Cell, Document, Graphic, GraphicPlacement,
    PageField, Paragraph, PathCommand, Run, TruncationKind, VectorPath,
};
use std::io::{Cursor, Write};

fn words(n: usize) -> String {
    "library reading evening branch "
        .chars()
        .cycle()
        .take(n)
        .collect()
}
fn run(text: String) -> Run {
    Run {
        text,
        format: Default::default(),
        picture: None,
    }
}
fn paragraph(text: String) -> Paragraph {
    Paragraph {
        runs: vec![run(text)],
        format: Default::default(),
    }
}
fn body(text: String) -> Block {
    Block::Paragraph(Box::new(paragraph(text)))
}
/// `n` characters in paragraphs of an ordinary length.
fn paragraphs(n: usize) -> Vec<Paragraph> {
    let mut all: Vec<_> = (0..n / 2000).map(|_| paragraph(words(2000))).collect();
    all.push(paragraph(words(n % 2000)));
    all
}
fn cell(paragraphs: Vec<Paragraph>) -> Cell {
    Cell {
        span: 1,
        rows: 1,
        paragraphs,
        ..Default::default()
    }
}
fn document(blocks: Vec<Block>) -> Document {
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks = blocks;
    doc
}
fn pages(n: usize) -> Vec<Block> {
    let mut blocks = vec![body("page".into())];
    for _ in 1..n {
        blocks.extend([Block::Break, body("page".into())]);
    }
    blocks
}
fn drawing(points: usize) -> Paragraph {
    let mut commands = vec![PathCommand::MoveTo([0., 0.])];
    commands.extend((1..points).map(|i| PathCommand::LineTo([(i % 50) as f32, (i % 31) as f32])));
    let mut p = paragraph(String::new());
    p.runs.clear();
    p.format.graphics = Some(
        vec![Graphic {
            width: 50.,
            height: 31.,
            placement: GraphicPlacement::Inline,
            paths: vec![VectorPath {
                commands,
                fill: Some([20, 90, 160]),
                stroke: None,
            }],
            textboxes: vec![],
            placeholder: None,
            text_offset: 0,
            preserve_on_text_edit: false,
            source_id: 0,
        }]
        .into(),
    );
    p
}

fn build(kind: &str, n: usize) -> Document {
    match kind {
        "one cell, characters" => document(vec![Block::Table(vec![vec![cell(paragraphs(n))]])]),
        "20 cells in a row, characters" => document(vec![Block::Table(vec![(0..20)
            .map(|_| cell(paragraphs(n / 20)))
            .collect()])]),
        "table in a table, characters" => {
            let text: String = (0..n / 2000)
                .map(|_| format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", words(2000)))
                .collect();
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tr><w:tc><w:tbl><w:tr><w:tc>{text}</w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl><w:p/></w:body></w:document>"#
            );
            let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
            zip.start_file(
                "word/document.xml",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
            parse(&zip.finish().unwrap().into_inner()).unwrap()
        }
        "one paragraph, lines" => document(vec![body("\n".repeat(n))]),
        "long paragraphs, characters" => document(
            (0..n.div_ceil(100_000))
                .map(|i| body(words((n - i * 100_000).min(100_000))))
                .collect(),
        ),
        "header on 500 pages, characters" => {
            let mut doc = document(pages(500));
            let mut header = paragraph(words(n));
            let mut field = run("1".into());
            field.format.field = Some(PageField::Page);
            header.runs.push(field);
            doc.header = vec![header];
            doc
        }
        "footnotes of 700 characters" => {
            let mut doc = document(vec![]);
            for i in 0..n {
                let mut text = paragraph(words(100));
                let mut mark = run("1".into());
                mark.format.note = Some(format!("f{i}").as_str().into());
                text.runs.push(mark);
                doc.blocks.push(Block::Paragraph(Box::new(text)));
                let mut note = paragraph(words(700));
                note.format.note = Some(format!("f{i}").as_str().into());
                doc.footnotes.push(note);
            }
            doc
        }
        "rows of 60 columns" => document(vec![Block::Table(
            (0..n)
                .map(|_| {
                    (0..60)
                        .map(|_| cell(vec![paragraph("a1".into())]))
                        .collect()
                })
                .collect(),
        )]),
        "small rows" => document(vec![Block::Table(
            (0..n)
                .map(|_| vec![cell(vec![paragraph("a1".into())])])
                .collect(),
        )]),
        "small lines in one row" => document(vec![Block::Table(vec![vec![cell(
            (0..n).map(|_| paragraph("a1".into())).collect(),
        )]])]),
        "lines kept with the next" => document(
            (0..n)
                .map(|_| {
                    let mut p = paragraph("a1".into());
                    p.format.keep = true;
                    Block::Paragraph(Box::new(p))
                })
                .collect(),
        ),
        "drawing, points" => document(vec![Block::Paragraph(Box::new(drawing(n)))]),
        "logo on 500 pages, points" => {
            let mut doc = document(pages(500));
            doc.header = vec![drawing(n)];
            doc
        }
        "rows of 17,500 marks" => {
            let marks = || paragraph(format!("a{}", "\u{301}".repeat(500)));
            document(vec![Block::Table(
                (0..n)
                    .map(|_| (0..35).map(|_| cell(vec![marks()])).collect())
                    .collect(),
            )])
        }
        _ => unreachable!(),
    }
}

/// The pages, and whether they hold all of the document.
fn open(doc: &Document) -> (usize, bool) {
    let (pages, lines) = layout_for_editing(doc).unwrap();
    let full = pages[0].truncation == TruncationKind::None && !pages[0].truncated;
    (pages.len(), full && !lines.is_empty())
}

#[test]
fn what_opened_in_full_with_one_allowance_still_does() {
    for (kind, n) in [
        ("one cell, characters", 150_000),
        ("one cell, characters", 190_000),
        ("one cell, characters", 295_000),
        // One row alone may hold more than the whole document could.
        ("one cell, characters", 300_000),
        ("20 cells in a row, characters", 43_000),
        ("table in a table, characters", 300_000),
        ("one paragraph, lines", 24_000),
        ("long paragraphs, characters", 310_000),
        ("header on 500 pages, characters", 600),
        ("footnotes of 700 characters", 380),
        ("rows of 60 columns", 155),
        ("small rows", 16_500),
        ("small lines in one row", 20_000),
        ("lines kept with the next", 22_900),
        ("drawing, points", 400_000),
        ("logo on 500 pages, points", 7_000),
        ("rows of 17,500 marks", 18),
    ] {
        let (pages, full) = open(&build(kind, n));
        assert!(full, "{kind}: {n} stops after {pages} pages");
    }
}

/// Beyond that allowance work stays bounded: the layout stops and says so.
#[test]
fn far_larger_work_still_stops() {
    for (kind, n) in [
        ("one cell, characters", 1_500_000),
        ("rows of 17,500 marks", 200),
        ("header on 500 pages, characters", 4_000),
    ] {
        assert!(!open(&build(kind, n)).1, "{kind}: {n}");
    }
}
