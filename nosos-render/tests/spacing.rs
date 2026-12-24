// SPDX-License-Identifier: MPL-2.0
//! The space between paragraphs and the lines of tables, beside where Word
//! puts them. `spacing/*.docx` were made for this test. Beside each is where
//! Word shows its words: the page, and the baseline from the top of the page.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, EditSession, ParaFormatPatch},
    layout, parse,
    write::write_docx,
    Block, Document, DocumentLayout, Gap, Item, Page,
};
use std::collections::HashMap;
use std::io::{Read, Write};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn pack(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, data) in parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap()
    }
    zip.finish().unwrap().into_inner()
}
fn docx(body: &str) -> Vec<u8> {
    pack(&[
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            &format!("<w:document {W}><w:body>{body}</w:body></w:document>"),
        ),
    ])
}
/// A paragraph of one line that is 12 points high.
fn para(properties: &str, spacing: &str, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{properties}<w:spacing w:line="240" w:lineRule="exact" {spacing}/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
    )
}
fn table(properties: &str, rows: &[&[&str]]) -> String {
    let rows: String = rows
        .iter()
        .map(|cells| {
            let cells: String = cells
                .iter()
                .map(|c| format!("<w:tc><w:tcPr/>{c}</w:tc>"))
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr>{properties}<w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr>{rows}</w:tbl>"#
    )
}
/// The last word of every line, with its page and the top of the line.
fn words(pages: &[Page]) -> HashMap<String, (usize, f32)> {
    let mut out = HashMap::new();
    for (number, page) in pages.iter().enumerate() {
        for line in &page.lines {
            let text = page.text[line.start..].lines().next().unwrap_or("");
            if let Some(word) = text.split_whitespace().last() {
                let at = (number, line.bounds.y);
                if word.starts_with("fn") {
                    // The mark of the note is a word like that too, above.
                    out.insert(word.to_owned(), at);
                } else {
                    out.entry(word.to_owned()).or_insert(at);
                }
            }
        }
    }
    out
}
fn cells(doc: &mut Document, change: impl Fn(&mut nosos_core::Cell)) {
    for block in &mut doc.blocks {
        if let Block::Table(rows) = block {
            rows.iter_mut().flatten().for_each(&change)
        }
    }
}

// The files of mode 14 leave out one place, w1 and the w2 below it: a paragraph
// that begins with a page break keeps its space above there, which Nosos does
// not do yet.
#[test]
fn paragraphs_stand_where_word_puts_them() {
    let mut wrong = vec![];
    for name in [
        "paragraphs-14",
        "paragraphs-14-sum",
        "paragraphs-15",
        "paragraphs-15-sum",
        "places-14",
        "places-15",
        "places-15-sum",
    ] {
        let path =
            |kind: &str| format!("{}/tests/spacing/{name}.{kind}", env!("CARGO_MANIFEST_DIR"));
        let mut doc = parse(&std::fs::read(path("docx")).unwrap()).unwrap();
        assert_eq!(doc.gap == Gap::Both, name.ends_with("sum"), "{name}");
        // These files leave out the margins of cells, which Word then has not.
        cells(&mut doc, |c| c.cell_margins = Some([0., 5.4, 0., 5.4]));
        let pages = layout(&doc).unwrap();
        let ours = words(&pages);
        let expected = std::fs::read_to_string(path("tsv")).unwrap();
        for line in expected.lines() {
            let parts: Vec<_> = line.split('\t').collect();
            let [word, page, baseline] = parts[..] else {
                if parts[1] != pages.len().to_string() {
                    wrong.push(format!("{name}: {} pages, not {}", pages.len(), parts[1]))
                }
                continue;
            };
            // The baseline of these lines is 9.6 below their top.
            let word_has = (
                page.parse::<usize>().unwrap(),
                baseline.parse::<f32>().unwrap() - 9.6,
            );
            match ours.get(word) {
                Some(at) if at.0 == word_has.0 && (at.1 - word_has.1).abs() < 0.7 => (),
                at => wrong.push(format!("{name}: {word} at {at:?}, in Word {word_has:?}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The lines across a table: from where to where down the page, the width of
/// one line and how many there are at it.
fn rules_across(page: &Page) -> Vec<(f32, f32)> {
    use nosos_core::PathCommand::{LineTo, MoveTo};
    let mut out: Vec<_> = page
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Path {
                commands,
                stroke: Some(s),
                ..
            } => match commands[..] {
                [MoveTo(a), LineTo(b)] if a[1] == b[1] => Some((a[1], s.width)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.dedup_by(|a, b| (a.0 - b.0).abs() < 0.01);
    out
}

#[test]
fn table_lines_have_the_width_and_kind_of_the_file() {
    let row = |t: &str| para("", "", t);
    let (a, b) = (row("a"), row("b"));
    let with = |inside: &str| {
        let borders = format!(
            r#"<w:tblBorders><w:top w:val="single" w:sz="4"/><w:bottom w:val="single" w:sz="4"/><w:insideH {inside}/></w:tblBorders>"#
        );
        let p = layout(&parse(&docx(&table(&borders, &[&[&a], &[&b]]))).unwrap())
            .unwrap()
            .remove(0);
        let at = words(std::slice::from_ref(&p));
        (at["b"].1 - at["a"].1 - 12., rules_across(&p))
    };
    // Word makes the row below a line higher by the line: half a point for a
    // single one of size 4, 3 for size 24 and 1.5 for a double one of size 4.
    let (single, lines) = with(r#"w:val="single" w:sz="4""#);
    assert!((single - 0.5).abs() < 0.01, "{single}");
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines.iter().all(|l| l.1 == 0.5));
    let (thick, lines) = with(r#"w:val="single" w:sz="24""#);
    assert!((thick - 3.).abs() < 0.01, "{thick}");
    assert_eq!(lines[1].1, 3.);
    let (double, lines) = with(r#"w:val="double" w:sz="4""#);
    assert!((double - 1.5).abs() < 0.01, "{double}");
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert!((lines[2].0 - lines[1].0 - 1.).abs() < 0.01, "{lines:?}");
    let (none, lines) = with(r#"w:val="nil""#);
    assert_eq!((none, lines.len()), (0., 2));
}

#[test]
fn a_cell_does_not_move_the_lines_of_its_neighbour() {
    let spaced: String = (0..4)
        .map(|i| para("", r#"w:before="100" w:after="200""#, &format!("s{i}")))
        .collect();
    let plain: String = (0..6).map(|i| para("", "", &format!("p{i}"))).collect();
    let body = table(
        "",
        &[&[&spaced, &plain], &["<w:p/>", &para("", "", "next")]],
    );
    let at = words(&layout(&parse(&docx(&body)).unwrap()).unwrap());
    let top = at["p0"].1;
    for i in 0..6 {
        assert!((at[&format!("p{i}")].1 - top - 12. * i as f32).abs() < 0.01);
    }
    // Five points before the first, then ten between, and ten after the last.
    for i in 0..4 {
        assert!((at[&format!("s{i}")].1 - top - 5. - 22. * i as f32).abs() < 0.01);
    }
    assert!((at["next"].1 - top - 5. - 22. * 4.).abs() < 0.01);
}

#[test]
fn a_long_row_goes_on_with_every_cell_where_it_stopped() {
    let cell = |name: &str, spacing: &str, count: usize| -> String {
        (0..count)
            .map(|i| para("", spacing, &format!("{name}{i}")))
            .collect()
    };
    let (a, b) = (cell("a", r#"w:after="120""#, 90), cell("b", "", 130));
    let body = format!("{}{}", table("", &[&[&a, &b]]), para("", "", "end"));
    let doc = parse(&docx(&body)).unwrap();
    let pages = layout(&doc).unwrap();
    let at = words(&pages);
    for (name, count, step) in [("a", 90, 18.), ("b", 130, 12.)] {
        for i in 1..count {
            let (page, y) = at[&format!("{name}{i}")];
            let (before, above) = at[&format!("{name}{}", i - 1)];
            if page == before {
                assert!((y - above - step).abs() < 0.01, "{name}{i}");
            } else {
                assert_eq!(page, before + 1, "{name}{i}");
                assert!(y < doc.section.margins[0] + 1., "{name}{i} at {y}");
                // Nothing more fitted there.
                let bottom = doc.section.height - doc.section.margins[2];
                assert!(above + 12. + 18. + 12. > bottom, "{name}{i} after {above}");
            }
        }
    }
    let end = at["end"];
    assert!(end.0 == pages.len() - 1 && end.1 > at["a89"].1);
}

#[test]
fn open_document_spacing_follows_its_own_setting() {
    let content = |settings: Option<&str>| {
        let content = r#"<office:document-content xmlns:office="o" xmlns:text="t" xmlns:style="s" xmlns:fo="f"><office:automatic-styles><style:style style:name="A" style:family="paragraph"><style:paragraph-properties fo:margin-top="0pt" fo:margin-bottom="10pt"/></style:style><style:style style:name="B" style:family="paragraph"><style:paragraph-properties fo:margin-top="24pt" fo:margin-bottom="0pt"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="A">a</text:p><text:p text:style-name="B">b</text:p></office:text></office:body></office:document-content>"#;
        let mut parts = vec![("content.xml", content.to_owned())];
        if let Some(value) = settings {
            parts.push(("settings.xml", format!(r#"<office:document-settings xmlns:office="o" xmlns:config="c"><office:settings><config:config-item config:name="AddParaTableSpacing" config:type="boolean">{value}</config:config-item></office:settings></office:document-settings>"#)));
        }
        let parts: Vec<_> = parts.iter().map(|(n, d)| (*n, d.as_str())).collect();
        let page = layout(&parse(&pack(&parts)).unwrap()).unwrap().remove(0);
        page.lines[1].bounds.y - page.lines[0].bounds.y - page.lines[0].bounds.h
    };
    for (settings, gap) in [(None, 34.), (Some("true"), 34.), (Some("false"), 24.)] {
        let got = content(settings);
        assert!((got - gap).abs() < 0.01, "{settings:?}: {got}");
    }
}

fn body(bytes: &[u8]) -> String {
    let mut out = String::new();
    zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .unwrap()
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}

#[test]
fn saving_keeps_the_spacing_and_lines_of_the_file() {
    let auto = r#"w:beforeAutospacing="1" w:before="100" w:afterAutospacing="1" w:after="100""#;
    let borders = r#"<w:tblBorders><w:top w:val="double" w:sz="12" w:space="0" w:color="auto"/></w:tblBorders>"#;
    let xml = format!(
        "{}{}{}{}",
        para("", "", "first"),
        para("", auto, "auto"),
        table(borders, &[&[&para("", auto, "cell")]]),
        para("<w:contextualSpacing/>", r#"w:after="200""#, "last")
    );
    let file = docx(&xml);
    let mut session = EditSession::open(&file).unwrap();
    session
        .insert_text(DocPos::new(1, 0), "an ", None, false)
        .unwrap();
    session.set_cell_text(2, 0, 0, "new").unwrap();
    let saved = body(&write_docx(session.document()).unwrap());
    assert_eq!(saved.matches(auto).count(), 2, "{saved}");
    assert!(saved.contains(borders) && saved.contains("<w:contextualSpacing/>"));
    // A space that is set takes the place of the automatic one, on its side.
    let patch = ParaFormatPatch {
        spacing: Some([Some(30.), Some(5.), None]),
        ..Default::default()
    };
    session.apply_paragraph_format(1, 1, &patch).unwrap();
    let Block::Paragraph(p) = &session.document().blocks[1] else {
        panic!()
    };
    assert_eq!(p.format.auto_spacing, [false, true]);
    let saved = body(&write_docx(session.document()).unwrap());
    assert!(saved.contains(r#"w:before="600""#), "{saved}");
    assert_eq!(
        saved.matches(r#"beforeAutospacing="1""#).count(),
        1,
        "{saved}"
    );
    // The style may ask for it, so the paragraph says no.
    assert!(saved.contains(r#"w:beforeAutospacing="0""#), "{saved}");
    assert_eq!(saved.matches("afterAutospacing").count(), 2, "{saved}");
}

/// What is above a paragraph depends on the one before it. A layout that goes
/// on after an edit has to see that as one from the start does.
#[test]
fn spacing_is_the_same_after_an_edit_as_from_the_start() {
    let kinds = [
        ("", r#"w:before="300" w:after="100""#),
        ("<w:contextualSpacing/>", r#"w:before="200" w:after="400""#),
        ("", r#"w:beforeAutospacing="1" w:afterAutospacing="1""#),
        ("<w:pageBreakBefore/>", r#"w:before="500""#),
        ("", ""),
    ];
    let xml: String = (0..160)
        .map(|i| {
            let (properties, spacing) = kinds[if i % 41 == 40 { 3 } else { [0, 1, 2, 4][i % 4] }];
            para(properties, spacing, &format!("w{i}"))
        })
        .collect();
    let mut session = EditSession::open(&docx(&xml)).unwrap();
    let mut engine = DocumentLayout::new(session.document(), true).unwrap();
    engine.ensure_all(session.document()).unwrap();
    let mut seed = 0x2545_f491u32;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    for step in 0..60 {
        let at = next(session.block_count());
        match next(5) {
            0 => {
                let space = |v: usize| Some(v as f32 * 5.);
                let patch = ParaFormatPatch {
                    spacing: Some([space(next(6)), space(next(6)), Some(12.)]),
                    ..Default::default()
                };
                session.apply_paragraph_format(at, at, &patch).unwrap();
            }
            1 if session.can_undo() => {
                session.undo();
            }
            2 => {
                session.split_paragraph(DocPos::new(at, 0)).unwrap();
            }
            3 if at > 0 => {
                session.merge_with_previous(at).unwrap();
            }
            _ => {
                let text = "longer text ".repeat(1 + next(20));
                session
                    .insert_text(DocPos::new(at, 0), &text, None, false)
                    .unwrap();
            }
        }
        engine
            .apply_edit(session.document(), session.last_change(), 0)
            .unwrap();
        engine.ensure_all(session.document()).unwrap();
        let fresh = layout(session.document()).unwrap();
        assert_eq!(engine.pages().len(), fresh.len(), "step {step}");
        for (n, (a, b)) in engine.pages().iter().zip(&fresh).enumerate() {
            assert_eq!(a, b, "step {step}, block {at}, page {n}");
        }
    }
}

/// The baselines of the text of a page from the top, each once.
fn baselines(page: &Page) -> Vec<f32> {
    let mut all: Vec<_> = page
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Glyphs { origin, .. } => Some(origin[1]),
            _ => None,
        })
        .collect();
    all.sort_by(f32::total_cmp);
    all.dedup_by(|a, b| (*a - *b).abs() < 1.);
    all
}

/// Arabic letters are drawn in another font than the file asks for, and the
/// lines are as high as with the one it asks for.
#[test]
fn arabic_lines_are_as_high_as_in_word() {
    let path = format!(
        "{}/tests/spacing/arabic-lines.docx",
        env!("CARGO_MANIFEST_DIR")
    );
    let pages = layout(&parse(&std::fs::read(path).unwrap()).unwrap()).unwrap();
    // The title, two lines, a heading, a box, a heading, six rows of a table,
    // a quote, a heading and a line, below the header.
    let word = [
        43.8, 96.2, 131.8, 147.2, 175.5, 196.7, 225.6, 247.2, 260.6, 274.4, 288.4, 302.4, 317.2,
        355.9, 400.5, 421.7,
    ];
    if let Some(path) = std::env::var_os("NOSOS_LINES_IMAGE") {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let drawn = nosos_render::render_checked(&pages[0], 2., &stop).unwrap();
        drawn.pixmap.save_png(path).unwrap();
    }
    assert_eq!(pages.len(), 1);
    let ours = baselines(&pages[0]);
    assert!(
        ours.len() == word.len() && ours.iter().zip(word).all(|(a, b)| (a - b).abs() < 1.),
        "{ours:?}\nin Word\n{word:?}"
    );
}

/// Beside Arabic text a number stands on the same line, in cells of one row.
#[test]
fn numbers_and_arabic_text_line_up_across_a_row() {
    let cell = |font: &str, text: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="{font}"/><w:szCs w:val="24"/><w:sz w:val="24"/><w:rtl/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let line = |font: &str| {
        let row = table("", &[&[&cell(font, "خزان"), &cell(font, "24")]]);
        let page = layout(&parse(&docx(&row)).unwrap()).unwrap().remove(0);
        let height = page.lines.iter().map(|l| l.bounds.h).fold(0., f32::max);
        (baselines(&page), height)
    };
    let (at, height) = line("Arial");
    assert_eq!(at.len(), 1, "{at:?}");
    assert!((height - 14.65).abs() < 0.1, "{height}");
    // The heights Word has for fonts that are not here.
    for (font, em) in [
        ("Traditional Arabic", 1.494),
        ("Sakkal Majalla", 1.397),
        ("Times New Roman", 1.2207),
        ("Noto Naskh Arabic", 1.703),
    ] {
        let (_, height) = line(font);
        assert!((height - em * 12.).abs() < 0.1, "{font}: {height}");
    }
}

/// Letters in place of those of another font stay inside its line, so that
/// none hang out of a shaded cell, where the next row would cover them.
#[test]
fn arabic_letters_stay_inside_a_lower_line() {
    for font in ["Arial", "Times New Roman", "Calibri", "Tahoma", "Segoe UI"] {
        let run = format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:cs="{font}"/><w:szCs w:val="40"/><w:rtl/></w:rPr><w:t>أحمد في النمو السنوي قديم ج ع</w:t></w:r></w:p>"#
        );
        let page = layout(&parse(&docx(&run)).unwrap()).unwrap().remove(0);
        let line = page.lines[0].bounds;
        let mut letters = 0;
        for item in &page.items {
            let Item::Glyphs { origin, glyphs, .. } = item else {
                continue;
            };
            for g in glyphs {
                let face = g.font.try_face().unwrap();
                let Some(ink) = face.glyph_bounding_box(nosos_text::ttf_parser::GlyphId(g.id))
                else {
                    continue;
                };
                letters += 1;
                assert_eq!(g.size, 20., "{font}: the size of the text is the file's");
                assert!(g.fit < 1., "{font}: drawn at {}", g.fit);
                let em = g.size * g.fit / f32::from(face.units_per_em());
                let at = origin[1] + g.y;
                let (top, bottom) = (
                    at - f32::from(ink.y_max) * em,
                    at - f32::from(ink.y_min) * em,
                );
                // Half a point at the size of ordinary text.
                assert!(
                    top > line.y - 1. && bottom < line.y + line.h + 1.,
                    "{font}: {top} to {bottom} in {line:?}"
                );
            }
        }
        assert!(letters > 15, "{font}: {letters}");
    }
}
