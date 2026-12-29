// SPDX-License-Identifier: MPL-2.0
//! Documents that opened in full while one allowance of work covered the whole
//! document open in full, and for editing, with limits by page. Each size is
//! close to the largest that did.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::EditSession, layout, layout_for_editing, parse, Block, Cell, Document, Graphic,
    GraphicPlacement, GraphicTextBox, Item, PageField, Paragraph, PathCommand, Picture, Rect, Run,
    TruncationKind, VectorPath,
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
    // Text shaped again on every page, although little of it is placed.
    let mark = format!("a{}", "\u{301}".repeat(60_000));
    let boxed = |text: String| {
        let mut doc = document(pages(400));
        doc.header = vec![text_box(vec![paragraph(text); 5])];
        doc
    };
    let mut numbered = paragraph(words(100_000));
    numbered.runs.insert(0, page_number());
    let row = vec![vec![cell(vec![numbered.clone(); 3])]];
    std::thread::scope(|s| {
        for (kind, doc) in [
            ("text box in a header", boxed(words(100_000))),
            ("oversized cluster in it", boxed(mark)),
            (
                "row with a page number",
                document(vec![Block::Table(row), body("end".into())]),
            ),
            (
                "paragraphs with a page number",
                document(vec![Block::Paragraph(Box::new(numbered)); 30]),
            ),
        ] {
            s.spawn(move || {
                let start = std::time::Instant::now();
                let pages = layout(&doc).unwrap();
                let took = start.elapsed();
                println!("{kind}: {} pages in {took:?}", pages.len());
                let stopped = pages[0].truncation == TruncationKind::LayoutStopped;
                assert!(stopped, "{kind}: {} pages", pages.len());
                // The bound is for a release build. A debug build is many times slower.
                let most = if cfg!(debug_assertions) { 1800 } else { 60 };
                assert!(took.as_secs() < most, "{kind} took {took:?}");
            });
        }
    });
}

fn page_number() -> Run {
    let mut run = run("1".into());
    run.format.field = Some(PageField::Page);
    run
}
/// A box of 300 by 60 points at the top of the page.
fn text_box(paragraphs: Vec<Paragraph>) -> Paragraph {
    let mut p = paragraph(String::new());
    p.runs.clear();
    p.format.graphics = Some(
        vec![Graphic {
            width: 300.,
            height: 60.,
            placement: GraphicPlacement::Inline,
            paths: vec![],
            textboxes: vec![GraphicTextBox {
                rect: Rect {
                    x: 0.,
                    y: 0.,
                    w: 300.,
                    h: 60.,
                },
                paragraphs,
            }],
            placeholder: None,
            text_offset: 0,
            preserve_on_text_edit: false,
            source_id: 0,
        }]
        .into(),
    );
    p
}

/// An ordinary long report: a text box and a page number in the header, and
/// paragraphs with a page number that go over from one page to the next.
#[test]
fn a_thousand_pages_with_a_header_text_box_open_in_full() {
    let mut boxed = paragraph(words(150));
    boxed.runs.push(page_number());
    let mut header = paragraph("Annual report ".into());
    header.runs.push(page_number());
    let mut doc = document(
        (0..7_600)
            .map(|i| {
                let mut p = paragraph(words(300));
                // One and a half lines, as many reports are set.
                p.format.spacing = [None, Some(12.), Some(-1.5)];
                if i % 3 == 0 {
                    p.runs.push(page_number());
                }
                Block::Paragraph(Box::new(p))
            })
            .collect(),
    );
    doc.header = vec![text_box(vec![boxed]), header];
    for (kind, pages) in [
        ("shown", layout(&doc).unwrap()),
        ("edited", layout_for_editing(&doc).unwrap().0),
    ] {
        println!("{kind}: {} pages, {:?}", pages.len(), pages[0].truncation);
        assert!(pages.len() >= 1_000, "{kind}: {}", pages.len());
        assert_eq!(pages[0].truncation, TruncationKind::None, "{kind}");
        assert!(pages[999].text.contains("Annual report 1000\n"), "{kind}");
    }
}

/// A paragraph or row at the end of a page that goes over to the next takes
/// its floating pictures along. They have room there beside those of the page.
#[test]
fn floating_pictures_that_move_to_the_next_page_are_all_shown() {
    let mut dot = tiny_skia::Pixmap::new(8, 8).unwrap();
    dot.fill(tiny_skia::Color::from_rgba8(24, 96, 168, 255));
    let dot: std::sync::Arc<[u8]> = dot.encode_png().unwrap().into();
    let floating = |text: &str, n: usize, size: [f32; 2], decoded: bool| {
        let mut p = paragraph(text.into());
        p.runs.extend((0..n).map(|_| {
            let mut run = run("\u{fffc}".into());
            run.picture = Some(Picture {
                anchor: Some([0., 0.]),
                data: decoded.then(|| dot.clone()),
                source: "word/media/a.png".into(),
                width: size[0],
                height: size[1],
                ..Default::default()
            });
            run
        }));
        p
    };
    let count = |doc: &Document| {
        let (pages, lines) = layout_for_editing(doc).unwrap();
        let shown: Vec<usize> = pages
            .iter()
            .map(|page| {
                let images = page.items.iter();
                images.filter(|i| matches!(i, Item::Image(..))).count()
            })
            .collect();
        (pages[0].truncation, shown, lines)
    };
    let page = [595.28, 841.89];
    for (kind, n, size, decoded) in [
        ("many", 200, [5., 5.], false),
        ("many to the limit", 256, [5., 5.], true),
        ("large", 4, page, true),
    ] {
        for row in [false, true] {
            let first = || floating("a1", n, size, decoded);
            let build = |fill: usize| {
                let mut blocks: Vec<_> = (0..fill).map(|_| body("a1".into())).collect();
                blocks.push(if row {
                    Block::Table(vec![vec![cell(vec![first()])]])
                } else {
                    Block::Paragraph(Box::new(first()))
                });
                blocks.push(Block::Paragraph(Box::new(first())));
                document(blocks)
            };
            // As many lines as push the first of the two over to page two.
            let fill = (10..200)
                .find(|&fill| {
                    let (_, _, lines) = count(&build(fill));
                    lines.iter().any(|l| l.block == fill && l.page == 1)
                })
                .unwrap();
            let doc = build(fill);
            let (truncation, shown, _) = count(&doc);
            assert_eq!(truncation, TruncationKind::None, "{kind}, row: {row}");
            assert_eq!(shown.iter().sum::<usize>(), 2 * n, "{kind}, row: {row}");
            // The renderer draws all that the layout lets through.
            for page in &layout_for_editing(&doc).unwrap().0 {
                for scale in [0.2, 1., 2.] {
                    let drawn = nosos_render::render_checked(page, scale, &Default::default());
                    assert!(!drawn.unwrap().partial, "{kind}, row: {row}, at {scale}");
                }
            }
        }
    }
}

#[test]
fn floating_layers_straddle_the_same_text_in_print_and_edit_layout() {
    use nosos_core::{Float, WrapMode};
    let mut p = paragraph(words(300));
    for (z, behind) in [(8, false), (4, true), (2, false)] {
        let mut image = run("\u{fffc}".into());
        image.picture = Some(Picture {
            width: 40.,
            height: 20.,
            anchor: Some([z as f32, 0.]),
            floating: Some(
                Float {
                    behind,
                    z,
                    wrap: WrapMode::None,
                    ..Default::default()
                }
                .into(),
            ),
            ..Default::default()
        });
        p.runs.push(image);
    }
    let doc = document(vec![Block::Paragraph(Box::new(p))]);
    for pages in [layout(&doc).unwrap(), layout_for_editing(&doc).unwrap().0] {
        let page = &pages[0];
        let images: Vec<_> = page
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                Item::Image(rect, _) => Some((index, rect.x)),
                _ => None,
            })
            .collect();
        let text = page
            .items
            .iter()
            .position(|i| matches!(i, Item::Glyphs { .. }))
            .unwrap();
        assert_eq!(images.len(), 3);
        assert!(images[0].0 < text && text < images[1].0);
        assert!(images[1].1 < images[2].1);
        nosos_render::render_checked(page, 1., &std::sync::atomic::AtomicBool::new(false)).unwrap();
    }
}
