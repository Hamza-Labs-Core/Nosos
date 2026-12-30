// SPDX-License-Identifier: MPL-2.0
//! Text in columns that ends at a continuous section break fills its columns
//! to about the same height, whatever the text holds.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, DocRange, EditSession},
    layout, layout_for_editing, Block, Cell, Document, DocumentLayout, Graphic, GraphicPlacement,
    Item, Page, PageField, Paragraph, PathCommand, Picture, Run, TextLine, TruncationKind,
    VectorPath,
};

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
