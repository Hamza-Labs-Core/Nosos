// SPDX-License-Identifier: MPL-2.0
//! Text in columns that ends at a continuous section break fills its columns
//! to about the same height, whatever the text holds.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, DocRange, EditSession},
    layout, layout_for_editing, parse, Block, Cell, Document, DocumentLayout, Graphic,
    GraphicPlacement, Item, Page, PageField, Paragraph, PathCommand, Picture, Run, TextLine,
    TruncationKind, VectorPath,
};
use std::io::Write;

/// One line of the default text, with room for rounding.
const LINE: f32 = 20.;

fn run(text: &str) -> Run {
    Run {
        text: text.into(),
        format: Default::default(),
        picture: None,
    }
}
fn paragraph(text: &str) -> Paragraph {
    Paragraph {
        runs: vec![run(text)],
        format: Default::default(),
    }
}
fn block(p: Paragraph) -> Block {
    Block::Paragraph(Box::new(p))
}
fn text(text: &str) -> Block {
    block(paragraph(text))
}
fn lines(count: usize) -> Vec<Block> {
    (0..count).map(|i| text(&format!("line {i}"))).collect()
}
fn wrapped(count: usize) -> Vec<Block> {
    (0..count)
        .map(|i| {
            let words = "library reading evening branch ".repeat(1 + i % 5);
            text(&format!("start{i}x {words}end{i}x"))
        })
        .collect()
}

/// `blocks` in columns, and a line in one column under them on the same page.
fn columns(blocks: Vec<Block>, count: u16, sizes: &[(f32, f32)], rtl: bool) -> Document {
    let mut doc = EditSession::new_blank(false).document().clone();
    let mut section = doc.section.clone();
    section.rtl = Some(rtl);
    section.columns = Some(count);
    section.column_sizes = sizes.to_vec();
    doc.blocks = blocks;
    doc.sections = vec![(doc.blocks.len(), section)];
    doc.blocks.push(text("BELOW"));
    doc.section.continuous = true;
    doc
}

fn shown<'p>(page: &'p Page, line: &TextLine) -> &'p str {
    page.text[line.start..].lines().next().unwrap_or_default()
}
/// How far down the text of each column goes.
fn bottoms(page: &Page, count: usize) -> Vec<f32> {
    let mut out = vec![0f32; count];
    for l in page.lines.iter().filter(|l| l.column.1 == count) {
        let at = &mut out[l.column.0];
        *at = at.max(l.bounds.y + l.bounds.h);
    }
    out
}
/// The columns of the page are all used, and end within `most` of each other.
/// The line after them is under the longest.
fn check(page: &Page, count: usize, most: f32, label: &str) {
    let ends = bottoms(page, count);
    let low = ends.iter().copied().fold(f32::MAX, f32::min);
    let high = ends.iter().copied().fold(0., f32::max);
    assert!(low > 0. && high - low <= most, "{label}: {ends:?}");
    let below = page.lines.iter().find(|l| shown(page, l) == "BELOW");
    let below = below.unwrap_or_else(|| panic!("{label}: the text after is on another page"));
    assert!(below.bounds.y >= high - 0.1, "{label}");
}

#[test]
fn columns_of_different_widths_balance_in_both_directions() {
    for rtl in [false, true] {
        for sizes in [
            [(140., 24.), (287., 0.)],
            [(287., 24.), (140., 0.)],
            [(213.5, 24.), (213.5, 0.)],
        ] {
            let doc = columns(wrapped(14), 2, &sizes, rtl);
            let pages = layout(&doc).unwrap();
            let label = format!("{sizes:?}, rtl: {rtl}");
            assert_eq!(pages.len(), 1, "{label}");
            check(&pages[0], 2, 6. * LINE, &label);
            // The first column stands where reading starts.
            let left = |n: usize| {
                let mut lines = pages[0].lines.iter();
                lines
                    .find(|l| l.column.0 == n && l.column.1 == 2)
                    .unwrap()
                    .column
                    .2
            };
            assert_eq!(left(0) > left(1), rtl, "{label}");
            // Text that goes on in the other column is broken for its width,
            // and none of it is lost or repeated.
            for l in pages[0].lines.iter().filter(|l| l.column.1 == 2) {
                assert!(l.line.width <= l.column.3 + 8., "{label}");
            }
            for name in (0..14).flat_map(|i| [format!("start{i}x "), format!("end{i}x\n")]) {
                let found = pages[0].text.matches(&name).count();
                assert_eq!(found, 1, "{label}: {name}");
            }
        }
    }
}

#[test]
fn three_columns_of_different_widths_balance() {
    let sizes = [(100., 18.), (200., 18.), (115., 0.)];
    let pages = layout(&columns(wrapped(18), 3, &sizes, false)).unwrap();
    assert_eq!(pages.len(), 1);
    check(&pages[0], 3, 6. * LINE, "three columns");
}

#[test]
fn more_than_a_thousand_blocks_balance() {
    let mut blocks = lines(1_500);
    for b in &mut blocks {
        let Block::Paragraph(p) = b else { continue };
        p.runs[0].text = "a".into();
        p.runs[0].format.size = Some(4.);
        p.format.spacing = [Some(0.), Some(0.), Some(2.)];
    }
    let mut doc = columns(blocks, 2, &[], false);
    doc.sections[0].1.height = 2_300.;
    doc.section.height = 2_300.;
    let pages = layout(&doc).unwrap();
    assert_eq!(pages.len(), 1);
    check(&pages[0], 2, 4.1, "small lines");
}

fn cell(text: &str) -> Cell {
    Cell {
        span: 1,
        rows: 1,
        paragraphs: vec![paragraph(text)],
        ..Default::default()
    }
}

#[test]
fn a_table_balances_with_the_text_around_it() {
    for before in 0..5 {
        let mut blocks = lines(before);
        blocks.push(Block::Table(
            (0..10)
                .map(|r| {
                    let long = "library reading evening ".repeat(1 + r % 3);
                    vec![cell(&format!("row {r}")), cell(long.trim_end())]
                })
                .collect(),
        ));
        blocks.extend(lines(4));
        let doc = columns(blocks, 2, &[], false);
        let pages = layout(&doc).unwrap();
        let label = format!("{before} lines before");
        assert_eq!(pages.len(), 1, "{label}");
        check(&pages[0], 2, 5. * LINE, &label);
        // A row stays in one column.
        let (pages, source) = layout_for_editing(&doc).unwrap();
        for r in 0..10 {
            let mut used: Vec<_> = source
                .iter()
                .filter(|s| s.cell.is_some_and(|c| c.0 == r))
                .map(|s| pages[s.page].lines[s.line].column.0)
                .collect();
            used.dedup();
            assert_eq!(used.len(), 1, "{label}, row {r}");
        }
    }
}

#[test]
fn a_heading_goes_to_the_next_column_with_the_text_after_it() {
    for before in 0..12 {
        for after_table in [false, true] {
            let mut blocks = lines(before);
            for level in ["Chapter", "Section"] {
                let mut heading = paragraph(level);
                heading.format.keep = true;
                blocks.push(block(heading));
            }
            blocks.push(if after_table {
                Block::Table(vec![vec![cell("kept\nkept\nkept")]])
            } else {
                text("kept")
            });
            blocks.extend(lines(9));
            let pages = layout(&columns(blocks, 2, &[], false)).unwrap();
            let label = format!("{before} lines before, table: {after_table}");
            assert_eq!(pages.len(), 1, "{label}");
            check(&pages[0], 2, 6. * LINE, &label);
            let column = |name: &str| {
                let mut lines = pages[0].lines.iter();
                lines
                    .find(|l| shown(&pages[0], l) == name)
                    .unwrap()
                    .column
                    .0
            };
            assert_eq!(column("Chapter"), column("kept"), "{label}");
            assert_eq!(column("Section"), column("kept"), "{label}");
        }
    }
}

#[test]
fn pictures_drawings_and_soft_breaks_balance() {
    let mut picture = paragraph("beside ");
    let mut object = run("\u{fffc}");
    object.picture = Some(Picture {
        width: 60.,
        height: 50.,
        source: "word/media/a.png".into(),
        ..Default::default()
    });
    picture.runs.push(object);
    let mut drawing = paragraph("");
    drawing.runs.clear();
    drawing.format.graphics = Some(
        vec![Graphic {
            width: 60.,
            height: 40.,
            placement: GraphicPlacement::Inline,
            paths: vec![VectorPath {
                commands: vec![
                    PathCommand::MoveTo([0., 0.]),
                    PathCommand::LineTo([60., 40.]),
                ],
                fill: None,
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
    for (kind, special) in [
        ("picture", block(picture)),
        ("drawing", block(drawing)),
        ("soft breaks", text("one\ntwo\nthree\nfour")),
    ] {
        let mut blocks = lines(3);
        blocks.push(special);
        blocks.extend(lines(11));
        let pages = layout(&columns(blocks, 2, &[], false)).unwrap();
        assert_eq!(pages.len(), 1, "{kind}");
        check(&pages[0], 2, 3. * LINE, kind);
        if kind == "picture" {
            let drawn = |i: &&Item| matches!(i, Item::Image(..));
            assert_eq!(pages[0].items.iter().filter(drawn).count(), 1, "{kind}");
        }
    }
}

#[test]
fn notes_stay_at_the_foot_of_the_page_under_balanced_columns() {
    for noted in 0..12 {
        let mut blocks = lines(12);
        let Block::Paragraph(p) = &mut blocks[noted] else {
            unreachable!()
        };
        let mut mark = run("1");
        mark.format.note = Some("f1".into());
        p.runs.push(mark);
        let mut doc = columns(blocks, 2, &[], false);
        let mut note = paragraph("NOTE of the page");
        note.format.note = Some("f1".into());
        doc.footnotes.push(note);
        let pages = layout(&doc).unwrap();
        let label = format!("note in line {noted}");
        assert_eq!(pages.len(), 1, "{label}");
        let page = &pages[0];
        let is_note = |l: &&TextLine| shown(page, l).starts_with("NOTE");
        let top = page.lines.iter().find(is_note).unwrap().bounds.y;
        assert!(top > page.height * 0.8, "{label}: the note is at {top}");
        let mut body = [0f32; 2];
        for l in page.lines.iter().filter(|l| l.column.1 == 2 && !is_note(l)) {
            body[l.column.0] = body[l.column.0].max(l.bounds.y + l.bounds.h);
        }
        assert!(
            body[1] > 0. && (body[0] - body[1]).abs() <= 1.5 * LINE,
            "{label}: {body:?}"
        );
    }
}

#[test]
fn text_after_the_columns_does_not_go_over_their_notes() {
    let mut blocks = lines(4);
    let Block::Paragraph(p) = &mut blocks[0] else {
        unreachable!()
    };
    let mut mark = run("1");
    mark.format.note = Some("f1".into());
    p.runs.push(mark);
    let mut doc = columns(blocks, 2, &[], false);
    let mut note = paragraph("NOTE");
    note.format.note = Some("f1".into());
    doc.footnotes.push(note);
    doc.blocks.extend(lines(80));
    let pages = layout(&doc).unwrap();
    assert!(pages.len() > 1);
    let page = &pages[0];
    let note = page
        .lines
        .iter()
        .find(|l| shown(page, l).starts_with("NOTE"))
        .unwrap();
    for l in page.lines.iter().filter(|l| l.column.1 == 1) {
        let bottom = l.bounds.y + l.bounds.h;
        assert!(bottom <= note.bounds.y + 0.1, "{bottom} {}", note.bounds.y);
    }
}

#[test]
fn explicit_column_breaks_keep_their_place() {
    let mut blocks = vec![text("first\u{b}second")];
    blocks.extend(lines(6));
    let pages = layout(&columns(blocks, 2, &[], false)).unwrap();
    assert_eq!(pages.len(), 1);
    let at = |name: &str| {
        let mut lines = pages[0].lines.iter();
        let found = lines.find(|l| shown(&pages[0], l).starts_with(name));
        found.unwrap().column.0
    };
    assert_eq!(at("first"), 0);
    for name in ["second", "line 0", "line 5"] {
        assert_eq!(at(name), 1, "{name}");
    }
}

/// Every page before the last is full. The last one balances, and an edit
/// gives the same pages as a layout from the start.
#[test]
fn the_last_page_of_a_long_section_balances_and_follows_edits() {
    let even: &[(f32, f32)] = &[];
    let uneven: &[(f32, f32)] = &[(140., 24.), (287., 0.)];
    for sizes in [even, uneven] {
        for count in [130, 138, 146] {
            let mut blocks = lines(count);
            blocks[count - 9] = text(&"library reading evening branch ".repeat(4));
            let doc = columns(blocks, 2, sizes, false);
            let pages = layout(&doc).unwrap();
            let label = format!("{count} blocks, {sizes:?}");
            assert!(pages.len() > 1, "{label}");
            check(pages.last().unwrap(), 2, 4. * LINE, &label);

            let mut edit = EditSession::from_document(doc);
            let mut engine = DocumentLayout::new(edit.document(), true).unwrap();
            engine.ensure_all(edit.document()).unwrap();
            let last = count - 3;
            let more = "library reading evening branch ".repeat(6);
            for step in 0..4 {
                match step {
                    0 => {
                        edit.insert_text(DocPos::new(last, 0), &more, None, false)
                            .unwrap();
                    }
                    1 => {
                        edit.split_paragraph(DocPos::new(last, 9)).unwrap();
                    }
                    2 => assert!(edit.undo()),
                    _ => assert!(edit.undo()),
                }
                engine
                    .apply_edit(edit.document(), edit.last_change(), 0)
                    .unwrap();
                engine.ensure_all(edit.document()).unwrap();
                let (fresh, lines) = layout_for_editing(edit.document()).unwrap();
                assert!(engine.pages() == fresh, "{label}, step {step}");
                assert_eq!(engine.all_lines(), lines, "{label}, step {step}");
            }
        }
    }
}

/// Fewer lines on the last page can bring all of the section onto the page
/// before, which then has other column ends.
#[test]
fn an_edit_that_empties_the_last_page_balances_the_one_before() {
    let mut count = 60;
    let doc = loop {
        let doc = columns(lines(count), 2, &[], false);
        if layout(&doc).unwrap().len() == 2 {
            break doc;
        }
        count += 1;
        assert!(count < 200);
    };
    let mut edit = EditSession::from_document(doc);
    let mut engine = DocumentLayout::new(edit.document(), true).unwrap();
    engine.ensure_all(edit.document()).unwrap();
    for _ in 0..4 {
        let block = edit.block_count() - 3;
        let end = edit.paragraph_text(block).unwrap().len();
        edit.delete_range(DocRange::new(
            DocPos::new(block, end),
            DocPos::new(block + 1, 4),
        ))
        .unwrap();
        engine
            .apply_edit(edit.document(), edit.last_change(), 0)
            .unwrap();
        engine.ensure_all(edit.document()).unwrap();
        let (fresh, _) = layout_for_editing(edit.document()).unwrap();
        assert!(engine.pages() == fresh);
    }
}

#[test]
fn unmeasured_content_is_still_shown_in_full() {
    // A page break ends the part before it, which is not balanced.
    let mut blocks = lines(5);
    blocks.push(Block::Break);
    blocks.extend(lines(8));
    let pages = layout(&columns(blocks, 2, &[], false)).unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(bottoms(&pages[0], 2)[1], 0.);
    check(&pages[1], 2, LINE, "after the break");
    // A row that no column can hold.
    let tall = Block::Table(vec![vec![cell(&"a\n".repeat(200))]]);
    let pages = layout(&columns(vec![tall, text("end")], 2, &[], false)).unwrap();
    let all: String = pages.iter().map(|p| p.text.as_str()).collect();
    assert!(all.contains("end\nBELOW"), "{all:?}");
}

/// Words that are all different, so that none is lost or shown twice unseen.
fn words(range: std::ops::Range<usize>) -> String {
    range.map(|i| format!("w{i}x ")).collect()
}
fn bare(text: &str) -> String {
    text.split_whitespace().collect()
}
fn all_text(pages: &[Page]) -> String {
    pages.iter().map(|p| p.text.as_str()).collect()
}
const UNEVEN: [[(f32, f32); 2]; 2] = [[(140., 24.), (287., 0.)], [(287., 24.), (140., 0.)]];

#[test]
fn the_end_of_a_paragraph_of_several_pages_balances() {
    let even: &[(f32, f32)] = &[];
    let [narrow, wide]: [&[(f32, f32)]; 2] = [&UNEVEN[0], &UNEVEN[1]];
    for (sizes, most) in [(even, 2.), (narrow, 6.), (wide, 6.)] {
        for count in [640, 700, 760] {
            let text = words(0..count);
            let blocks = vec![block(paragraph(&text))];
            let pages = layout(&columns(blocks, 2, sizes, false)).unwrap();
            let label = format!("{count} words, {sizes:?}");
            assert_eq!(pages.len(), 2, "{label}");
            let ends = bottoms(&pages[0], 2);
            assert!((ends[0] - ends[1]).abs() <= 4. * LINE, "{label}: {ends:?}");
            check(&pages[1], 2, most * LINE, &label);
            assert_eq!(bare(&all_text(&pages)), bare(&text) + "BELOW", "{label}");
        }
    }
}

#[test]
fn blocks_after_the_end_of_a_long_paragraph_balance_with_it_and_follow_edits() {
    let even: &[(f32, f32)] = &[];
    let uneven: &[(f32, f32)] = &UNEVEN[0];
    for sizes in [even, uneven] {
        let mut blocks = vec![block(paragraph(&words(0..700)))];
        blocks.extend(lines(3));
        let doc = columns(blocks, 2, sizes, false);
        let pages = layout(&doc).unwrap();
        let label = format!("{sizes:?}");
        assert_eq!(pages.len(), 2, "{label}");
        check(&pages[1], 2, 6. * LINE, &label);

        let mut edit = EditSession::from_document(doc);
        let mut engine = DocumentLayout::new(edit.document(), true).unwrap();
        engine.ensure_all(edit.document()).unwrap();
        for (step, at) in [(3, 0), (0, 3_600), (1, 4), (0, 10)]
            .map(|(block, offset)| DocPos::new(block, offset))
            .into_iter()
            .enumerate()
        {
            let more = "library reading evening ".repeat(4);
            edit.insert_text(at, &more, None, false).unwrap();
            engine
                .apply_edit(edit.document(), edit.last_change(), 0)
                .unwrap();
            engine.ensure_all(edit.document()).unwrap();
            let (fresh, lines) = layout_for_editing(edit.document()).unwrap();
            assert!(engine.pages() == fresh, "{label}, step {step}");
            assert_eq!(engine.all_lines(), lines, "{label}, step {step}");
        }
    }
}

/// Every line fits in its column, and those in the wider of the two use it.
fn check_widths(pages: &[Page], sizes: &[(f32, f32); 2], label: &str) {
    let mut widest = [0f32; 2];
    for l in pages.iter().flat_map(|p| &p.lines) {
        if l.column.1 == 2 {
            assert!(l.line.width <= l.column.3 + 8., "{label}: {}", l.line.width);
            widest[l.column.0] = widest[l.column.0].max(l.line.width);
        }
    }
    let wide = usize::from(sizes[1].0 > sizes[0].0);
    assert!(widest[wide] > 160., "{label}: {widest:?}");
}
/// The lines of the first block cover its text from start to end.
fn check_source(doc: &Document, label: &str) {
    let Block::Paragraph(p) = &doc.blocks[0] else {
        panic!("{label}")
    };
    let source: String = p.runs.iter().map(|r| r.text.as_str()).collect();
    let (pages, lines) = layout_for_editing(doc).unwrap();
    let mut end = 0;
    for l in lines.iter().filter(|l| l.block == 0) {
        let line = &pages[l.page].lines[l.line].line;
        assert_eq!(line.range.start, end, "{label}");
        end = line.range.end;
        let inside = |byte: usize| byte >= line.range.start && byte <= line.range.end;
        assert!(line.carets.iter().all(|c| inside(c.byte)), "{label}");
        assert!(line.glyphs.iter().all(|g| inside(g.byte)), "{label}");
        assert!(source.get(line.range.clone()).is_some(), "{label}");
    }
    assert_eq!(end, source.len(), "{label}");
}

#[test]
fn a_paragraph_with_pictures_goes_on_in_a_column_of_another_width() {
    let picture = |width: f32| {
        let mut object = run("\u{fffc}");
        object.picture = Some(Picture {
            width,
            height: 40.,
            source: "word/media/a.png".into(),
            ..Default::default()
        });
        object
    };
    for sizes in UNEVEN {
        let mut p = paragraph(&words(0..60));
        p.runs.push(picture(120.));
        p.runs.push(run(&words(60..200)));
        p.runs.push(picture(200.));
        p.runs.push(run(&words(200..260)));
        let doc = columns(vec![block(p)], 2, &sizes, false);
        let label = format!("{sizes:?}");
        let pages = layout(&doc).unwrap();
        assert_eq!(pages.len(), 1, "{label}");
        check(&pages[0], 2, 7. * LINE, &label);
        check_widths(&pages, &sizes, &label);
        let shown = bare(&pages[0].text).replace('\u{fffc}', "");
        assert_eq!(shown, bare(&words(0..260)) + "BELOW", "{label}");
        let drawn: Vec<_> = pages[0]
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Image(r, _) => Some(*r),
                _ => None,
            })
            .collect();
        assert_eq!(drawn.len(), 2, "{label}");
        for r in drawn {
            let within = |l: &TextLine| {
                l.column.1 == 2
                    && r.x >= l.column.2 - 0.5
                    && r.x + r.w <= l.column.2 + l.column.3 + 0.5
            };
            assert!(pages[0].lines.iter().any(within), "{label}: {r:?}");
        }
        check_source(&doc, &label);
    }
}

#[test]
fn a_paragraph_with_page_numbers_goes_on_in_a_column_of_another_width() {
    let field = |kind| {
        let mut run = run("1");
        run.format.field = Some(kind);
        run
    };
    for sizes in UNEVEN {
        let mut hidden = run("HIDDEN");
        hidden.format.hidden = true;
        let mut p = paragraph(&(words(0..30) + "page["));
        p.runs.push(field(PageField::Page));
        p.runs.push(run("] "));
        p.runs.push(hidden);
        p.runs.push(run(&(words(30..200) + "of[")));
        p.runs.push(field(PageField::NumPages));
        p.runs.push(run(&("] ".to_owned() + &words(200..260))));
        let expected = words(0..30) + "page[1]" + &words(30..200) + "of[1]" + &words(200..260);
        let doc = columns(vec![block(p)], 2, &sizes, false);
        let label = format!("{sizes:?}");
        let pages = layout(&doc).unwrap();
        assert_eq!(pages.len(), 1, "{label}");
        check(&pages[0], 2, 6. * LINE, &label);
        check_widths(&pages, &sizes, &label);
        assert_eq!(bare(&pages[0].text), bare(&expected) + "BELOW", "{label}");
        check_source(&doc, &label);
    }
}

/// The number of the next page can be longer than that of the page the first
/// lines are on. The text goes on after the last of them all the same.
#[test]
fn a_paragraph_goes_on_after_page_nine_where_it_stopped() {
    for sizes in UNEVEN {
        let mut blocks = vec![];
        for _ in 0..8 {
            blocks.extend([text("before"), Block::Break]);
        }
        let mut p = paragraph("");
        for i in 0..60 {
            p.runs.push(run(&(words(i * 11..i * 11 + 11) + "p")));
            let mut number = run("1");
            number.format.field = Some(PageField::Page);
            p.runs.push(number);
            p.runs.push(run(" "));
        }
        blocks.push(block(p));
        let pages = layout(&columns(blocks, 2, &sizes, false)).unwrap();
        let label = format!("{sizes:?}");
        assert_eq!(pages.len(), 10, "{label}");
        check_widths(&pages, &sizes, &label);
        let shown = bare(&all_text(&pages[8..]));
        let numbered = bare(&pages[8].text).matches("p9").count();
        assert!(numbered > 10 && numbered < 60, "{label}: {numbered}");
        let expected: String = (0..60)
            .map(|i| {
                let page = if i < numbered { 9 } else { 10 };
                bare(&words(i * 11..i * 11 + 11)) + &format!("p{page}")
            })
            .collect();
        assert_eq!(shown, expected + "BELOW", "{label}");
    }
}

/// Trying columns out is not work of the document that a limit stops.
#[test]
fn a_thousand_balanced_sections_with_notes_are_laid_out() {
    const COUNT: usize = 1_000;
    let mut doc = columns(vec![text("first")], 2, &[], false);
    let (_, section) = doc.sections.remove(0);
    let mut below = doc.section.clone();
    below.continuous = true;
    doc.blocks.clear();
    for i in 0..COUNT {
        let id = format!("f{i}");
        let mut noted = paragraph("noted");
        let mut mark = run("1");
        mark.format.note = Some(id.as_str().into());
        noted.runs.push(mark);
        doc.blocks.push(block(noted));
        doc.blocks.extend(lines(23));
        doc.sections.push((doc.blocks.len(), section.clone()));
        doc.blocks.push(text("BELOW"));
        if i + 1 < COUNT {
            doc.sections.push((doc.blocks.len(), below.clone()));
        }
        let mut note = paragraph(&"library reading evening branch ".repeat(22));
        note.format.note = Some(id.as_str().into());
        doc.footnotes.push(note);
    }
    let pages = layout(&doc).unwrap();
    assert_eq!(pages[0].truncation, TruncationKind::None);
    assert_eq!(pages.len(), COUNT);
    for i in [0, COUNT / 2, COUNT - 1] {
        let below = pages[i]
            .lines
            .iter()
            .find(|l| shown(&pages[i], l) == "BELOW");
        let below = below.unwrap().bounds.y;
        assert!(below < pages[i].height / 2., "page {i}: {below}");
    }
}

/// Only the last page has columns to balance, however many there are before it.
#[test]
fn a_paragraph_of_many_pages_fills_all_but_the_last() {
    let text = words(0..14_000);
    let doc = columns(vec![block(paragraph(&text))], 2, &[], false);
    let pages = layout(&doc).unwrap();
    assert_eq!(pages[0].truncation, TruncationKind::None);
    let (last, full) = pages.split_last().unwrap();
    assert!(full.len() > 20, "{} pages", pages.len());
    for (i, page) in full.iter().enumerate() {
        for end in bottoms(page, 2) {
            let foot = page.height - 72.;
            assert!(end > foot - 2. * LINE && end <= foot + 0.1, "{i}: {end}");
        }
    }
    check(last, 2, 2. * LINE, "last page");
    assert_eq!(bare(&all_text(&pages)), bare(&text) + "BELOW");
}

/// A note of words that no other text has.
fn note(id: &str, count: usize) -> Paragraph {
    let text: String = (0..count).map(|i| format!("n{i}y ")).collect();
    let mut note = paragraph(&text);
    note.format.note = Some(id.into());
    note
}
fn mark(id: &str) -> Run {
    let mut mark = run("*");
    mark.format.note = Some(id.into());
    mark
}

#[test]
fn a_line_that_goes_to_the_next_column_with_its_note_is_broken_for_it() {
    const COUNT: usize = 760;
    let text = words(0..COUNT);
    let note_text = bare(&note("f1", 60).runs[0].text);
    for sizes in UNEVEN {
        let plain = columns(vec![block(paragraph(&text))], 2, &sizes, false);
        let plain = layout(&plain).unwrap();
        // The words of the last four lines of the first column.
        let first: Vec<_> = plain[0]
            .lines
            .iter()
            .filter(|l| l.column.0 == 0 && l.column.1 == 2)
            .map(|l| l.line.range.clone())
            .collect();
        let before = |byte: usize| text[..byte].split_whitespace().count();
        let from = before(first[first.len() - 4].start);
        let to = before(first[first.len() - 1].end);
        assert!(to > from + 4);
        for at in from..to {
            let start = format!("{}w{at}x", words(0..at));
            let offset = start.len();
            let mut p = paragraph(&start);
            p.runs.push(mark("f1"));
            p.runs.push(run(&format!(" {}", words(at + 1..COUNT))));
            let expected: String = p.runs.iter().map(|r| r.text.as_str()).collect();
            let mut doc = columns(vec![block(p)], 2, &sizes, false);
            doc.footnotes.push(note("f1", 60));
            let pages = layout(&doc).unwrap();
            let label = format!("{sizes:?}, word {at}");

            let page = &pages[0];
            let (body, others): (Vec<_>, Vec<_>) = page.lines.iter().partition(|l| l.column.1 == 2);
            let holds = |l: &&&TextLine| l.line.range.contains(&offset);
            let marked = body.iter().find(holds).expect("the mark is on the page");
            assert_eq!(marked.column.0, 1, "{label}");
            for l in &body {
                assert!(l.line.width <= l.column.3 + 8., "{label}");
            }
            let (_, _, left, width) = marked.column;
            let second: Vec<_> = body.iter().filter(|l| l.column.0 == 1).collect();
            let widest = others.iter().map(|l| l.line.width).fold(0., f32::max);
            assert!(!others.is_empty() && widest <= width + 8., "{label}");
            if width > 200. {
                assert!(widest > 160., "{label}: the note takes {widest}");
                let top = second[0].line.width;
                assert!(top > 160., "{label}: the first line takes {top}");
            }
            let top = others.iter().map(|l| l.bounds.y).fold(f32::MAX, f32::min);
            for l in &others {
                assert!(shown(page, l).starts_with('n'), "{label}");
                assert!(l.bounds.x >= left - 0.5, "{label}");
            }
            for l in &second {
                assert!(l.bounds.y + l.bounds.h <= top + 0.5, "{label}");
            }

            let all = bare(&all_text(&pages));
            assert_eq!(all.matches(&note_text).count(), 1, "{label}");
            let all = all.replace(&note_text, "");
            assert_eq!(all, bare(&expected) + "BELOW", "{label}");
        }
    }
}

#[test]
fn a_line_that_goes_to_the_next_page_with_its_note_has_the_number_of_it() {
    let segment = |i: usize| words(i * 11..i * 11 + 11) + "p";
    let document = |sizes: &[(f32, f32)], noted: Option<usize>| {
        let mut blocks = vec![];
        for _ in 0..8 {
            blocks.extend([text("before"), Block::Break]);
        }
        let mut p = paragraph("");
        for i in 0..60 {
            p.runs.push(run(&segment(i)));
            let mut number = run("1");
            number.format.field = Some(PageField::Page);
            p.runs.push(number);
            if noted == Some(i) {
                p.runs.push(mark("f1"));
            }
            p.runs.push(run(" "));
        }
        blocks.push(block(p));
        let mut doc = columns(blocks, 2, sizes, false);
        if noted.is_some() {
            doc.footnotes.push(note("f1", 90));
        }
        doc
    };
    let note_text = bare(&note("f1", 90).runs[0].text);
    let all_sizes: [&[(f32, f32)]; 3] = [&[], &UNEVEN[0], &UNEVEN[1]];
    for sizes in all_sizes {
        let plain = layout(&document(sizes, None)).unwrap();
        let on_nine = bare(&plain[8].text).matches("p9").count();
        assert!(on_nine > 10 && on_nine < 60, "{on_nine}");
        for noted in on_nine - 2..on_nine {
            let pages = layout(&document(sizes, Some(noted))).unwrap();
            let label = format!("{sizes:?}, note at {noted}");
            assert_eq!(pages.len(), 10, "{label}");
            assert!(!bare(&pages[8].text).contains(&note_text), "{label}");
            assert!(bare(&pages[9].text).contains(&note_text), "{label}");
            let expected: String = (0..60)
                .map(|i| {
                    let page = if i < noted { "9" } else { "10" };
                    let star = if i == noted { "*" } else { "" };
                    bare(&segment(i)) + page + star
                })
                .collect();
            let all = bare(&all_text(&pages[8..])).replace(&note_text, "");
            assert_eq!(all, expected + "BELOW", "{label}");
            // What is left is balanced above the note.
            let ends = bottoms(&pages[9], 2);
            assert!(
                ends[0] > 0. && ends[1] > 0. && (ends[0] - ends[1]).abs() <= 6. * LINE,
                "{label}: {ends:?}"
            );
        }
    }
}

/// A cell with the mark of a note after its text.
fn noted_cell(text: &str, id: &str) -> Cell {
    let mut cell = cell(text);
    cell.paragraphs[0].runs.push(mark(id));
    cell
}
fn page_number() -> Run {
    let mut number = run("1");
    number.format.field = Some(PageField::Page);
    number
}
/// `blocks` from the top of page nine on.
fn from_page_nine(blocks: Vec<Block>, count: u16) -> Document {
    let mut all = vec![];
    for _ in 0..8 {
        all.extend([text("before"), Block::Break]);
    }
    all.extend(blocks);
    columns(all, count, &[], false)
}

#[test]
fn a_table_row_goes_to_the_next_column_with_all_of_its_notes() {
    let all_sizes: [&[(f32, f32)]; 3] = [&[], &UNEVEN[0], &UNEVEN[1]];
    for sizes in all_sizes {
        for above in 36..=45 {
            let mut blocks = lines(above);
            blocks.push(Block::Table(vec![vec![
                noted_cell("A0", "f1"),
                noted_cell("B0", "f2"),
            ]]));
            blocks.extend(lines(80));
            let mut doc = columns(blocks, 2, sizes, false);
            let mut short = paragraph("m0y m1y");
            short.format.note = Some("f1".into());
            doc.footnotes = vec![short, note("f2", 60)];
            let pages = layout(&doc).unwrap();
            let label = format!("{sizes:?}, {above} lines above");
            let page = &pages[0];
            let named = |name: &str| {
                let mut found = page.lines.iter();
                found.find(|l| shown(page, l).starts_with(name))
            };
            let first = named("A0").expect("the first cell");
            let second = named("B0").expect("the second cell");
            assert_eq!(first.column, second.column, "{label}");
            // Only the longer note does not fit under the row there.
            assert!(above < 41 || first.column.0 == 1, "{label}");
            let (at, _, left, width) = first.column;
            let inside = |l: &TextLine| {
                l.bounds.x >= left - 0.5 && l.bounds.x + l.line.width <= left + width + 8.
            };
            assert!(inside(first) && inside(second), "{label}");
            let notes: Vec<_> = page
                .lines
                .iter()
                .filter(|l| shown(page, l).starts_with(['m', 'n']))
                .collect();
            assert!(named("m").is_some() && named("n").is_some(), "{label}");
            assert!(notes.iter().all(|l| inside(l)), "{label}");
            let top = notes.iter().map(|l| l.bounds.y).fold(f32::MAX, f32::min);
            for l in &page.lines {
                if l.column.1 == 2 && l.column.0 == at {
                    assert!(l.bounds.y + l.bounds.h <= top + 0.5, "{label}");
                }
            }
            let all = bare(&all_text(&pages));
            for name in ["A0*", "B0*", "m0ym1y", "n0yn1y", "n58yn59y"] {
                assert_eq!(all.matches(name).count(), 1, "{label}: {name}");
            }
        }
    }
}

#[test]
fn a_table_row_that_goes_to_the_next_page_with_its_note_has_the_number_of_it() {
    for count in [1u16, 2] {
        for rows_above in [0, 1] {
            for above in 42..=45 {
                let above = above - 2 * rows_above;
                let mut blocks = lines(47 * (usize::from(count) - 1) + above);
                let mut numbered = cell("page ");
                numbered.paragraphs[0].runs.push(page_number());
                let mut rows = vec![vec![cell("top"), cell("row")]; rows_above];
                rows.push(vec![numbered, noted_cell("B0", "f1")]);
                blocks.push(Block::Table(rows));
                blocks.extend(lines(5));
                let mut doc = from_page_nine(blocks, count);
                doc.footnotes.push(note("f1", 90));
                let pages = layout(&doc).unwrap();
                let label = format!("{count} columns, {rows_above} rows, {above} lines");
                assert_eq!(pages.len(), 10, "{label}");
                let [nine, ten] = [&pages[8].text, &pages[9].text];
                assert!(!nine.contains("page") && !nine.contains("n0y"), "{label}");
                assert_eq!(ten.matches("page 10").count(), 1, "{label}");
                assert_eq!(ten.matches("n0y").count(), 1, "{label}");
                assert_eq!(nine.matches("top").count(), rows_above, "{label}");
                // A table that begins on a page has its columns balanced.
                if count == 2 && rows_above == 0 {
                    let ends = bottoms(&pages[9], 2);
                    assert!(ends[1] > 0., "{label}: {ends:?}");
                }
            }
        }
    }
}

#[test]
fn a_cell_of_two_pages_goes_on_after_page_nine_where_it_stopped() {
    let segment = |i: usize| words(i * 11..i * 11 + 11) + "p";
    for lines_above in 0..6 {
        let mut p = paragraph("");
        for i in 0..70 {
            p.runs.push(run(&segment(i)));
            p.runs.push(page_number());
            p.runs.push(run(" "));
        }
        let mut long = cell("first of the cell");
        long.paragraphs.push(p);
        long.paragraphs.push(paragraph("last of the cell"));
        let mut blocks = lines(lines_above);
        blocks.push(Block::Table(vec![vec![long]]));
        let pages = layout(&from_page_nine(blocks, 1)).unwrap();
        let label = format!("{lines_above} lines above");
        assert_eq!(pages.len(), 10, "{label}");
        let on_nine = bare(&pages[8].text).matches("p9").count();
        assert!(on_nine > 10 && on_nine < 70, "{label}: {on_nine}");
        let expected: String = (0..70)
            .map(|i| {
                let page = if i < on_nine { "9" } else { "10" };
                bare(&segment(i)) + page
            })
            .collect();
        let all = bare(&all_text(&pages[8..]));
        let expected = format!("firstofthecell{expected}lastofthecell");
        assert!(all.contains(&expected), "{label}: {all}");
    }
}

/// The text that refers to the note has no number, so only the note has to be
/// broken again.
#[test]
fn a_note_that_goes_to_the_next_page_has_the_number_of_it() {
    for count in [1u16, 2] {
        for above in 42..=46 {
            let mut blocks = lines(47 * (usize::from(count) - 1) + above);
            let mut marked = paragraph("marked");
            marked.runs.push(mark("f1"));
            blocks.push(block(marked));
            blocks.extend(lines(5));
            let mut doc = from_page_nine(blocks, count);
            let mut numbered = note("f1", 90);
            numbered.runs.insert(0, page_number());
            numbered.runs.insert(0, run("note page "));
            numbered.runs.insert(2, run(" "));
            doc.footnotes.push(numbered);
            let pages = layout(&doc).unwrap();
            let label = format!("{count} columns, {above} lines");
            assert_eq!(pages.len(), 10, "{label}");
            let [nine, ten] = [&pages[8].text, &pages[9].text];
            assert!(!nine.contains("marked"), "{label}");
            assert!(!nine.contains("note page"), "{label}");
            assert_eq!(ten.matches("marked*").count(), 1, "{label}");
            assert_eq!(ten.matches("note page 10 n0y").count(), 1, "{label}");
        }
    }
}

/// A cell with a table in it and a line under that. Each inner cell has its
/// paragraphs, and each inner column its width in points.
fn nested(rows: Vec<Vec<Vec<Paragraph>>>, widths: &[u32]) -> Cell {
    let grid = |widths: &[u32]| {
        let columns = widths.iter().map(|w| w * 20);
        let columns: String = columns
            .map(|w| format!(r#"<w:gridCol w:w="{w}"/>"#))
            .collect();
        format!(
            r#"<w:tblPr><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid>{columns}</w:tblGrid>"#
        )
    };
    let place = "<w:p><w:r><w:t>a</w:t></w:r></w:p>";
    let inner: String = rows
        .iter()
        .map(|row| {
            let cells: String = row
                .iter()
                .map(|cell| format!("<w:tc>{}</w:tc>", place.repeat(cell.len())))
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>{}<w:tr><w:tc><w:tbl>{}{inner}</w:tbl>{place}</w:tc></w:tr></w:tbl><w:p/></w:body></w:document>"#,
        grid(&[450]),
        grid(widths)
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    let doc = parse(&zip.finish().unwrap().into_inner()).unwrap();
    let table = doc.blocks.into_iter().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    let mut cell = table.expect("the table").remove(0).remove(0);
    let mut texts: Vec<_> = rows.into_iter().flatten().flatten().collect();
    texts.push(paragraph("tail"));
    assert_eq!(cell.paragraphs.len(), texts.len());
    for (p, text) in cell.paragraphs.iter_mut().zip(texts) {
        p.runs = text.runs
    }
    cell
}

/// None of the row is drawn before it goes on, and there its number needs a
/// line more than it did.
#[test]
fn an_inner_table_that_goes_to_page_ten_whole_keeps_all_of_its_lines() {
    let mut longer = 0;
    for width in (44..=66).step_by(2) {
        let table = || {
            let mut numbered = paragraph("word p");
            numbered.runs.push(page_number());
            let row = vec![vec![numbered], vec![paragraph("beta")]];
            Block::Table(vec![vec![nested(vec![row], &[width, 100])]])
        };
        let starts = |page: &Page, with: &str| {
            let mut lines = page.lines.iter();
            lines.any(|l| shown(page, l).starts_with(with))
        };
        let on_nine = layout(&from_page_nine(vec![table()], 1)).unwrap();
        assert!(bare(&on_nine[8].text).contains("p9"), "{width}");

        let mut blocks = lines(47);
        blocks.push(table());
        let pages = layout(&from_page_nine(blocks, 1)).unwrap();
        assert_eq!(pages.len(), 10, "{width}");
        assert!(!pages[8].text.contains("word"), "{width}");
        let ten = bare(&pages[9].text);
        for name in ["word", "p10", "beta", "tail", "BELOW"] {
            assert_eq!(ten.matches(name).count(), 1, "{width}: {name} in {ten}");
        }
        longer += usize::from(starts(&pages[9], "p10") && !starts(&on_nine[8], "p9"));
    }
    assert!(longer > 0, "no width where only the longer number wraps");
}

/// One cell is at its end on page nine, one is within a paragraph and one goes
/// from paragraph to paragraph.
#[test]
fn an_inner_table_row_of_two_pages_goes_on_after_page_nine_where_it_stopped() {
    const NUMBERS: usize = 60;
    for lines_above in 0..6 {
        let mut numbered = paragraph("");
        for i in 0..NUMBERS {
            numbered.runs.push(run(&(words(i * 4..i * 4 + 4) + "p")));
            numbered.runs.push(page_number());
            numbered.runs.push(run(" "));
        }
        let named = |from: usize, to: usize, a: char, b: char| {
            let text: String = (from..to).map(|i| format!("{a}{i}{b} ")).collect();
            paragraph(&text)
        };
        let short = named(0, 10, 'b', 'y');
        let many = (0..12).map(|i| named(i * 30, i * 30 + 30, 'c', 'z'));
        let rows = vec![
            vec![vec![numbered], vec![short], many.collect()],
            vec![
                vec![paragraph("second")],
                vec![paragraph("")],
                vec![paragraph("")],
            ],
        ];
        let mut blocks = lines(lines_above);
        blocks.push(Block::Table(vec![vec![nested(rows, &[140, 140, 140])]]));
        let pages = layout(&from_page_nine(blocks, 1)).unwrap();
        let label = format!("{lines_above} lines above");
        assert!(pages.len() >= 10, "{label}");
        let texts: Vec<_> = pages[8..].iter().map(|p| bare(&p.text)).collect();
        assert!(
            texts[0].contains("c0z") && texts[0].contains("b9y"),
            "{label}"
        );
        assert!(
            !texts[0].contains("c359z") && !texts[0].contains("w239x"),
            "{label}"
        );
        let all = texts.concat();
        let expected = (0..NUMBERS * 4)
            .map(|i| format!("w{i}x"))
            .chain((0..10).map(|i| format!("b{i}y")))
            .chain((0..360).map(|i| format!("c{i}z")))
            .chain(["second", "tail", "BELOW"].map(String::from));
        for name in expected {
            assert_eq!(all.matches(&name).count(), 1, "{label}: {name}");
        }
        // Nothing else there has the letter p.
        let mut numbers = 0;
        for (i, text) in texts.iter().enumerate() {
            let found = text.matches('p').count();
            let right = text.matches(&format!("p{}", i + 9)).count();
            assert_eq!(found, right, "{label}, page {}", i + 9);
            numbers += found;
        }
        assert_eq!(numbers, NUMBERS, "{label}");
    }
}

/// Only the second line of the row refers to the note.
#[test]
fn a_row_that_is_kept_whole_goes_on_with_the_notes_of_all_its_lines() {
    for count in [1u16, 2] {
        for inner in [false, true] {
            for above in 42..=45 {
                let mut kept = paragraph("K0\nK1");
                kept.runs.push(mark("f1"));
                let mut first = if inner {
                    nested(vec![vec![vec![kept]]], &[180])
                } else {
                    let mut plain = cell("");
                    plain.paragraphs = vec![kept];
                    plain
                };
                first.origin.keep = true;
                let mut blocks = lines(above);
                blocks.push(Block::Table(vec![vec![first]]));
                blocks.extend(lines(80));
                let mut doc = columns(blocks, count, &[], false);
                doc.footnotes.push(note("f1", 90));
                let pages = layout(&doc).unwrap();
                let label = format!("{count} columns, inner: {inner}, {above} lines above");
                let page = &pages[2 - usize::from(count)];
                let text = bare(&page.text);
                for name in ["K0", "K1*", "n0y", "n89y"] {
                    assert_eq!(text.matches(name).count(), 1, "{label}: {name}");
                    let all = bare(&all_text(&pages));
                    assert_eq!(all.matches(name).count(), 1, "{label}: {name}");
                }
                let mut at = page
                    .lines
                    .iter()
                    .filter(|l| shown(page, l).starts_with('K'));
                assert!(at.all(|l| l.column.0 + 1 == usize::from(count)), "{label}");
            }
        }
    }
}

/// No page holds the row and its note, so the row is divided after all.
#[test]
fn a_kept_row_with_a_note_that_no_page_holds_with_it_is_still_laid_out() {
    for count in [1u16, 2] {
        let text: Vec<_> = (0..30).map(|i| format!("K{i}z")).collect();
        let mut kept = noted_cell(&text.join("\n"), "f1");
        kept.origin.keep = true;
        let mut blocks = lines(10);
        blocks.push(Block::Table(vec![vec![kept]]));
        blocks.extend(lines(5));
        let mut doc = columns(blocks, count, &[], false);
        doc.footnotes.push(note("f1", 900));
        let pages = layout(&doc).unwrap();
        assert!(pages.len() <= 6, "{count} columns: {} pages", pages.len());
        let all = bare(&all_text(&pages));
        for name in text.iter().map(String::as_str).chain(["n0y", "BELOW"]) {
            assert_eq!(all.matches(name).count(), 1, "{count} columns: {name}");
        }
        for page in &pages {
            let text = bare(&page.text);
            assert_eq!(text.contains("K29z*"), text.contains("n0y"), "{count}");
        }
    }
}

#[test]
fn notes_of_an_inner_table_are_at_the_foot_of_the_page_of_their_line() {
    let short = |id: &str, text: &str| {
        let mut short = paragraph(text);
        short.format.note = Some(id.into());
        short
    };
    for above in [0, 5, 40, 41, 42, 43, 44, 45, 46] {
        let mut long = paragraph("A0");
        long.runs.push(mark("f1"));
        long.runs.push(run("\nA1"));
        long.runs.push(mark("f2"));
        for i in 2..60 {
            long.runs.push(run(&format!("\nA{i}")));
            if i == 50 {
                long.runs.push(mark("f3"))
            }
        }
        let row = vec![vec![long], vec![paragraph("B0")]];
        let mut blocks = lines(above);
        blocks.push(Block::Table(vec![vec![nested(vec![row], &[200, 200])]]));
        blocks.extend(lines(80));
        let mut doc = columns(blocks, 1, &[], false);
        doc.footnotes = vec![
            short("f1", "m0y m1y"),
            note("f2", 30),
            short("f3", "q0y q1y"),
        ];
        let pages = layout(&doc).unwrap();
        let label = format!("{above} lines above");
        let all = bare(&all_text(&pages));
        for (line, note) in [("A0*", "m0ym1y"), ("A1*", "n0yn1y"), ("A50*", "q0yq1y")] {
            assert_eq!(all.matches(line).count(), 1, "{label}: {line}");
            assert_eq!(all.matches(note).count(), 1, "{label}: {note}");
            for page in &pages {
                let text = bare(&page.text);
                assert_eq!(text.contains(line), text.contains(note), "{label}: {line}");
            }
        }
        for page in &pages {
            let is_note = |l: &&TextLine| shown(page, l).starts_with(['m', 'n', 'q']);
            let (notes, body): (Vec<_>, Vec<_>) = page.lines.iter().partition(is_note);
            let top = notes.iter().map(|l| l.bounds.y).fold(f32::MAX, f32::min);
            assert!(top > page.height * 0.7, "{label}: a note at {top}");
            for l in body {
                assert!(l.bounds.y + l.bounds.h <= top + 0.5, "{label}");
            }
        }
    }
}

/// The same with other words, for a document with two of them.
fn other_note(id: &str, count: usize) -> Paragraph {
    let mut other = note(id, count);
    other.runs[0].text = other.runs[0].text.replace('n', "q");
    other
}

#[test]
fn a_kept_row_with_a_page_break_has_its_note_on_the_page_of_the_line() {
    for inner in [false, true] {
        let mut broken = paragraph("KA\u{c}KB");
        broken.runs.push(mark("f1"));
        let mut kept = if inner {
            nested(vec![vec![vec![broken]]], &[200])
        } else {
            let mut plain = cell("");
            plain.paragraphs = vec![broken];
            plain
        };
        kept.origin.keep = true;
        let mut blocks = lines(5);
        blocks.push(Block::Table(vec![vec![kept]]));
        blocks.extend(lines(5));
        let mut doc = columns(blocks, 1, &[], false);
        doc.footnotes.push(note("f1", 30));
        let pages = layout(&doc).unwrap();
        let texts: Vec<_> = pages.iter().map(|p| bare(&p.text)).collect();
        for name in ["KA", "KB*", "n0y", "n29y"] {
            let count = texts.concat().matches(name).count();
            assert_eq!(count, 1, "inner: {inner}: {name}");
        }
        for text in &texts {
            assert_eq!(text.contains("KB*"), text.contains("n0y"), "{inner}");
        }
        // Only a break in the cell itself ends the page.
        if inner {
            assert_eq!(pages.len(), 1);
        } else {
            assert_eq!(pages.len(), 2);
            assert!(texts[0].contains("KA") && !texts[0].contains("KB"));
            assert!(texts[1].contains("KB*") && texts[1].contains("n0y"));
        }
    }
}

/// The row would fit in the second column, but its note only under a column
/// that has no notes of the first one to share the page with.
#[test]
fn a_kept_row_goes_to_a_page_without_the_notes_of_the_first_column() {
    for above in [10, 20, 21, 22, 23, 24, 25, 26, 30] {
        let mut blocks = lines(above);
        let Block::Paragraph(p) = &mut blocks[0] else {
            unreachable!()
        };
        p.runs.push(mark("f1"));
        let mut kept = noted_cell("K0\nK1", "f2");
        kept.origin.keep = true;
        blocks.push(Block::Table(vec![vec![kept]]));
        blocks.extend(lines(80));
        let mut doc = columns(blocks, 2, &[], false);
        doc.footnotes = vec![other_note("f1", 160), note("f2", 200)];
        let pages = layout(&doc).unwrap();
        let label = format!("{above} lines above");
        let [one, two] = [bare(&pages[0].text), bare(&pages[1].text)];
        assert!(one.contains("q0y") && one.contains("q159y"), "{label}");
        assert!(!one.contains("K0") && !one.contains("n0y"), "{label}");
        for name in ["K0", "K1*", "n0y", "n199y"] {
            assert_eq!(two.matches(name).count(), 1, "{label}: {name}");
        }
        let column = |name: &str| {
            let mut lines = pages[1].lines.iter();
            let line = lines.find(|l| shown(&pages[1], l).starts_with(name));
            line.expect("the line").column.0
        };
        assert_eq!(column("K0"), column("K1"), "{label}");
    }
}

/// Each note has room on a page, but the two do not have it together.
#[test]
fn a_kept_row_with_two_long_notes_is_divided_and_shows_all_of_both() {
    let mut p = paragraph("K0");
    p.runs.push(mark("f1"));
    p.runs.push(run("\nK1"));
    p.runs.push(mark("f2"));
    let mut kept = cell("");
    kept.paragraphs = vec![p];
    kept.origin.keep = true;
    let mut blocks = lines(5);
    blocks.push(Block::Table(vec![vec![kept]]));
    blocks.extend(lines(5));
    let mut doc = columns(blocks, 1, &[], false);
    doc.footnotes = vec![note("f1", 360), other_note("f2", 360)];
    let pages = layout(&doc).unwrap();
    for (i, page) in pages.iter().enumerate() {
        assert!(!page.truncated, "page {i}: {:?}", page.truncation);
    }
    let texts: Vec<_> = pages.iter().map(|p| bare(&p.text)).collect();
    let at = |name: &str| {
        let found: Vec<_> = (0..texts.len())
            .filter(|&i| texts[i].contains(name))
            .collect();
        assert_eq!(found.len(), 1, "{name} is on pages {found:?}");
        found[0]
    };
    assert_eq!(at("K1*"), at("K0*") + 1);
    for i in 0..360 {
        assert_eq!(at(&format!("n{i}y")), at("K0*"));
        assert_eq!(at(&format!("q{i}y")), at("K1*"));
    }
}

/// `count` lines of a row that all have a name.
fn tall_row(count: usize, keep: bool) -> (Block, Vec<String>) {
    let names: Vec<_> = (0..count).map(|i| format!("K{i}z")).collect();
    let mut tall = cell(&names.join("\n"));
    tall.origin.keep = keep;
    (Block::Table(vec![vec![tall]]), names)
}
/// `above` in one column, and under it on the same page `blocks` in two.
fn columns_under(above: usize, blocks: Vec<Block>) -> Document {
    let mut all = lines(above);
    all.extend(blocks);
    let mut doc = columns(all, 2, &[], false);
    let mut one = doc.sections[0].1.clone();
    one.columns = Some(1);
    doc.sections[0].1.continuous = true;
    doc.sections.insert(0, (above, one));
    doc
}

/// Notes of the first column, or text above the columns, leave less room than
/// the row takes. A page of its own has enough.
#[test]
fn a_tall_kept_row_goes_whole_to_a_page_that_holds_it() {
    let mut docs = vec![];
    for above in [1, 5, 20, 21, 22, 23, 24, 25, 26] {
        let mut blocks = lines(above);
        let Block::Paragraph(p) = &mut blocks[0] else {
            unreachable!()
        };
        p.runs.push(mark("f1"));
        blocks.push(tall_row(30, true).0);
        blocks.extend(lines(80));
        let mut doc = columns(blocks, 2, &[], false);
        doc.footnotes.push(other_note("f1", 160));
        docs.push((format!("a note and {above} lines"), doc));
    }
    let mut blocks = vec![tall_row(30, true).0];
    blocks.extend(lines(80));
    docs.push(("text above".into(), columns_under(20, blocks)));
    for (label, doc) in docs {
        let pages = layout(&doc).unwrap();
        assert!(!pages[0].text.contains('K'), "{label}");
        let two = bare(&pages[1].text);
        for name in tall_row(30, true).1 {
            assert_eq!(two.matches(&name).count(), 1, "{label}: {name}");
        }
        let mut row = pages[1].lines.iter();
        let first = |l: &TextLine| l.column.0 == 0 || !shown(&pages[1], l).starts_with('K');
        assert!(row.all(first), "{label}");
    }
}

/// A row that may be divided still fills both columns under other text.
#[test]
fn a_tall_row_that_may_be_divided_balances_under_other_text() {
    let (row, names) = tall_row(40, false);
    let pages = layout(&columns_under(20, vec![row])).unwrap();
    assert_eq!(pages.len(), 1);
    check(&pages[0], 2, 3. * LINE, "a tall row");
    let text = bare(&pages[0].text);
    for name in names {
        assert_eq!(text.matches(&name).count(), 1, "{name}");
    }
}

/// A break in an inner table does not end the page, so it is no reason to
/// divide the row around it either.
#[test]
fn a_kept_row_with_a_page_break_in_an_inner_table_stays_whole() {
    for above in 43..=46 {
        let broken = paragraph("K0\nK1\u{c}K2\nK3\nK4");
        let mut kept = nested(vec![vec![vec![broken]]], &[200]);
        kept.origin.keep = true;
        let mut blocks = lines(above);
        blocks.push(Block::Table(vec![vec![kept]]));
        blocks.extend(lines(5));
        let pages = layout(&columns(blocks, 1, &[], false)).unwrap();
        let label = format!("{above} lines above");
        assert_eq!(pages.len(), 2, "{label}");
        assert!(!pages[0].text.contains('K'), "{label}");
        let two = bare(&pages[1].text);
        for name in ["K0", "K1", "K2", "K3", "K4", "tail"] {
            assert_eq!(two.matches(name).count(), 1, "{label}: {name}");
        }
    }
}
