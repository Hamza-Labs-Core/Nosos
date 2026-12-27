// SPDX-License-Identifier: MPL-2.0
#![cfg(feature = "bundled-fonts")]
use nosos_core::{layout, parse};
use std::io::Write;
use zip::{write::SimpleFileOptions, ZipWriter};

fn docx_parts(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(&mut buf);
    let opts = SimpleFileOptions::default();
    for (name, content) in parts {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    buf.into_inner()
}

fn docx(body: &str) -> Vec<u8> {
    docx_parts(&[(
        "word/document.xml",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>{body}</w:body>
</w:document>"#
        ),
    )])
}

#[test]
fn font_metrics_and_default_zero_after_match_word_line_density() {
    // 40 single-spaced 11pt Cambria (Caladea) paragraphs with no explicit w:after
    // must fit on a single Letter page (11 * 1.15 * 40 = 506pt < 684pt), not spill
    // onto 2 pages from hardcoded 1.65x line height + 6pt after spacing.
    let mut body = String::new();
    for i in 0..40 {
        body.push_str(&format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Cambria" w:hAnsi="Cambria"/><w:sz w:val="22"/></w:rPr><w:t>Line {i}</w:t></w:r></w:p>"#
        ));
    }
    let bytes = docx(&body);
    let doc = parse(&bytes).unwrap();
    let pages = layout(&doc).unwrap();
    assert_eq!(
        pages.len(),
        1,
        "40 single-spaced 11pt lines must fit on 1 page"
    );
    assert_eq!(pages[0].lines.len(), 40);
    let dy = pages[0].lines[1].bounds.y - pages[0].lines[0].bounds.y;
    assert!(
        (11.5..=14.0).contains(&dy),
        "11pt Caladea single-spaced line step should follow font metrics, got {dy}"
    );
}

#[test]
fn empty_spacer_paragraph_respects_para_mark_size_and_exact_line() {
    let bytes = docx(
        r#"<w:p><w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>First</w:t></w:r></w:p>
        <w:p><w:pPr><w:spacing w:line="20" w:lineRule="exact"/><w:rPr><w:sz w:val="2"/></w:rPr></w:pPr></w:p>
        <w:p><w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>Second</w:t></w:r></w:p>"#,
    );
    let doc = parse(&bytes).unwrap();
    let pages = layout(&doc).unwrap();
    assert_eq!(pages[0].lines.len(), 3);
    let spacer_h = pages[0].lines[1].bounds.h;
    assert!(
        (0.9..=1.5).contains(&spacer_h),
        "empty 1pt exact spacer paragraph should be ~1pt tall, got {spacer_h}"
    );
}

#[test]
fn natural_overflow_collapses_spacing_before_and_contextual_spacing_collapses_same_style() {
    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="ListItem">
    <w:pPr>
      <w:spacing w:before="200" w:after="200"/>
      <w:contextualSpacing/>
    </w:pPr>
  </w:style>
</w:styles>"#;
    let body = r#"<w:p><w:pPr><w:pStyle w:val="ListItem"/></w:pPr><w:r><w:t>One</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="ListItem"/></w:pPr><w:r><w:t>Two</w:t></w:r></w:p>
        <w:p><w:r><w:t>Normal</w:t></w:r></w:p>"#;
    let bytes = docx_parts(&[
        (
            "word/document.xml",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
            ),
        ),
        ("word/styles.xml", styles),
    ]);
    let doc = parse(&bytes).unwrap();
    let pages = layout(&doc).unwrap();
    assert_eq!(pages[0].lines.len(), 3);
    // Page 1 keeps w:before (54pt margin + 10pt before = 64pt).
    assert!(
        (pages[0].lines[0].bounds.y - 64.0).abs() < 0.5,
        "page 1 keeps w:before, got y={}",
        pages[0].lines[0].bounds.y
    );
    // Contextual spacing collapses gap between One and Two (same style).
    let gap_1_2 =
        pages[0].lines[1].bounds.y - (pages[0].lines[0].bounds.y + pages[0].lines[0].bounds.h);
    let gap_2_3 =
        pages[0].lines[2].bounds.y - (pages[0].lines[1].bounds.y + pages[0].lines[1].bounds.h);
    assert!(
        gap_1_2 < 0.5,
        "contextualSpacing should collapse gap, got {gap_1_2}"
    );
    assert!(
        gap_2_3 >= 9.5,
        "different style keeps after=10pt, got {gap_2_3}"
    );

    // Natural overflow to page 2 collapses w:before on the first line of page 2.
    let mut overflow_body = String::new();
    for i in 0..55 {
        overflow_body.push_str(&format!(
            r#"<w:p><w:pPr><w:spacing w:before="200"/></w:pPr><w:r><w:t>Overflow {i}</w:t></w:r></w:p>"#
        ));
    }
    let odoc = parse(&docx(&overflow_body)).unwrap();
    let opages = layout(&odoc).unwrap();
    assert!(opages.len() >= 2);
    assert!(
        (opages[1].lines[0].bounds.y - 54.0).abs() < 0.5,
        "natural page overflow should collapse w:before at top of page 2, got y={}",
        opages[1].lines[0].bounds.y
    );
}

#[test]
fn run_character_spacing_and_custom_tab_stops_affect_line_width() {
    let bytes = docx(
        r#"<w:p><w:r><w:rPr><w:sz w:val="24"/><w:spacing w:val="-20"/></w:rPr><w:t>Tight spacing text</w:t></w:r></w:p>
        <w:p><w:r><w:rPr><w:sz w:val="24"/><w:spacing w:val="40"/></w:rPr><w:t>Tight spacing text</w:t></w:r></w:p>
        <w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="2880"/></w:tabs></w:pPr><w:r><w:t>A</w:t><w:tab/><w:t>B</w:t></w:r></w:p>"#,
    );
    let doc = parse(&bytes).unwrap();
    let pages = layout(&doc).unwrap();
    let w_tight = pages[0].lines[0].bounds.w;
    let w_wide = pages[0].lines[1].bounds.w;
    assert!(
        w_wide > w_tight + 30.0,
        "positive letter spacing ({w_wide}) must be wider than negative ({w_tight})"
    );
    let tab_line = &pages[0].lines[2].line;
    let b_glyph = tab_line.glyphs.last().unwrap();
    assert!(
        (b_glyph.x - 144.0).abs() < 2.0,
        "custom tab stop at 2880 twips (144pt) should place 'B' near x=144, got {}",
        b_glyph.x
    );
}

#[test]
fn numbering_level_indents_and_hanging_indent_width_work() {
    let numbering = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="0">
    <w:lvl w:ilvl="0">
      <w:start w:val="1"/>
      <w:numFmt w:val="bullet"/>
      <w:lvlText w:val="•"/>
      <w:pPr><w:ind w:left="880" w:hanging="360"/></w:pPr>
      <w:rPr><w:color w:val="636363"/></w:rPr>
    </w:lvl>
  </w:abstractNum>
  <w:num w:numId="2"><w:abstractNumId w:val="0"/></w:num>
</w:numbering>"#;
    let body = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega</w:t></w:r></w:p>"#;
    let bytes = docx_parts(&[
        (
            "word/document.xml",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
            ),
        ),
        ("word/numbering.xml", numbering),
    ]);
    let doc = parse(&bytes).unwrap();
    let pages = layout(&doc).unwrap();
    assert!(pages[0].lines.len() >= 2, "bullet paragraph should wrap");
    let margin = 54.0;
    // Bullet starts at margin + 44 - 18 = 80pt; continuation line starts at margin + 44 = 98pt.
    assert!(
        (pages[0].lines[0].bounds.x - (margin + 26.0)).abs() < 1.0,
        "line 0 should start at hanging indent {}, got {}",
        margin + 26.0,
        pages[0].lines[0].bounds.x
    );
    assert!(
        (pages[0].lines[1].bounds.x - (margin + 44.0)).abs() < 1.0,
        "line 1 should align to left indent {}, got {}",
        margin + 44.0,
        pages[0].lines[1].bounds.x
    );
}

#[test]
fn continuous_section_break_stays_on_same_page() {
    let body = r#"<w:p>
          <w:pPr><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr></w:pPr>
          <w:r><w:t>Section one</w:t></w:r>
        </w:p>
        <w:p><w:r><w:t>Section two continuous</w:t></w:r></w:p>
        <w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#;
    let bytes = docx(body);
    let doc = parse(&bytes).unwrap();
    let pages = layout(&doc).unwrap();
    assert_eq!(
        pages.len(),
        1,
        "continuous section break must not force a new page"
    );
    assert!(pages[0].text.contains("Section one"));
    assert!(pages[0].text.contains("Section two continuous"));
}

#[test]
fn table_respects_row_height_and_cell_margins() {
    let body = r#"<w:tbl>
      <w:tblPr>
        <w:tblW w:w="0" w:type="auto"/>
        <w:tblInd w:w="200" w:type="dxa"/>
        <w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>
      </w:tblPr>
      <w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>
      <w:tr>
        <w:trPr><w:trHeight w:val="480"/></w:trPr>
        <w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>A1</w:t></w:r></w:p></w:tc>
        <w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>B1</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:trPr><w:trHeight w:val="360"/></w:trPr>
        <w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>A2</w:t></w:r></w:p></w:tc>
        <w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>B2</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>"#;
    let bytes = docx(body);
    let doc = parse(&bytes).unwrap();
    let pages = layout(&doc).unwrap();
    assert_eq!(pages.len(), 1);
    let row0_y = pages[0].lines[0].bounds.y;
    let row1_y = pages[0].lines[2].bounds.y;
    assert!(
        ((row1_y - row0_y) - 24.0).abs() < 1.0,
        "row 0 height should respect trHeight=480 twips (24pt), got dy={}",
        row1_y - row0_y
    );
    // tblInd=200 twips (10pt) + default margin 54pt = 64pt, with left cell margin 0pt.
    assert!(
        (pages[0].lines[0].bounds.x - 64.0).abs() < 1.0,
        "table indent + zero left cell margin should start at 64pt, got {}",
        pages[0].lines[0].bounds.x
    );
}

#[test]
fn new_documents_identify_the_writer_and_supply_explicit_spacing() {
    use nosos_core::{edit::EditSession, write::write_docx, Block};
    use std::io::{Cursor, Read};
    let session = EditSession::new_blank(false);
    let bytes = write_docx(session.document()).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut part = |name: &str| {
        let mut text = String::new();
        zip.by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    };
    let styles = part("word/styles.xml");
    let root = part("_rels/.rels");
    let types = part("[Content_Types].xml");
    let app = part("docProps/app.xml");
    assert!(app.contains("<Application>Nosos</Application>"));
    assert!(root.contains(r#"Target="docProps/app.xml""#));
    assert!(types.contains(r#"PartName="/docProps/app.xml""#));
    assert!(styles.contains(r#"<w:spacing w:after="160" w:line="276" w:lineRule="auto"/>"#));

    // Exercise the style cascade with no direct paragraph formatting.
    let main = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p></w:body></w:document>"#;
    let spacing = |parts: &[(&str, &str)]| {
        let doc = parse(&docx_parts(parts)).unwrap();
        let Block::Paragraph(first) = &doc.blocks[0] else {
            panic!()
        };
        let Block::Paragraph(second) = &doc.blocks[1] else {
            panic!()
        };
        assert_eq!(second.format.spacing[1], Some(0.));
        first.format.spacing
    };
    let comfortable = [None, Some(8.), Some(-1.15)];
    let Block::Paragraph(blank) = &session.document().blocks[0] else {
        panic!()
    };
    assert_eq!(blank.format.spacing, comfortable);
    assert_eq!(
        spacing(&[("word/document.xml", main), ("word/styles.xml", &styles)]),
        comfortable
    );
    assert_eq!(
        spacing(&[("word/document.xml", main), ("docProps/app.xml", &app)]),
        [None; 3]
    );

    // Reconstruct the unmarked package produced before explicit defaults.
    let remove = |xml: &str, start: &str, end: &str| {
        let mut text = xml.to_owned();
        let i = text.find(start).unwrap();
        let j = i + text[i..].find(end).unwrap() + end.len();
        text.replace_range(i..j, "");
        text
    };
    let old_styles = remove(&styles, "<w:docDefaults>", "</w:docDefaults>");
    let old_root = remove(&root, r#"<Relationship Id="rId2""#, "/>");
    let old_types = remove(&types, r#"<Override PartName="/docProps/app.xml""#, "/>");
    let legacy = [
        ("word/document.xml", main),
        ("word/styles.xml", old_styles.as_str()),
        ("_rels/.rels", old_root.as_str()),
        ("[Content_Types].xml", old_types.as_str()),
    ];
    assert_eq!(spacing(&legacy), comfortable);
    for index in 1..legacy.len() {
        let mut modified = legacy;
        let changed = format!("{} ", legacy[index].1);
        modified[index].1 = &changed;
        assert_eq!(spacing(&modified), [None; 3], "{}", legacy[index].0);
    }
}

#[test]
fn omitted_spacing_matches_explicit_zero_after() {
    let step = |properties: &str| {
        let body = format!(
            "<w:p>{properties}<w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p>"
        );
        let pages = layout(&parse(&docx(&body)).unwrap()).unwrap();
        pages[0].lines[1].bounds.y - pages[0].lines[0].bounds.y
    };
    assert_eq!(step(""), step(r#"<w:pPr><w:spacing w:after="0"/></w:pPr>"#));
}

fn invoice() -> Vec<u8> {
    docx_parts(&[("word/document.xml", include_str!("tabs/document.xml"))])
}

#[test]
fn aligned_tabs_keep_amounts_on_one_line_in_both_directions() {
    let pages = layout(&parse(&invoice()).unwrap()).unwrap();
    let page = &pages[0];
    for (index, stop) in [
        (0, 296.),
        (1, 196.),
        (2, 216.),
        (4, 64.),
        (5, 164.),
        (6, 144.),
    ] {
        let row = &page.lines[index];
        let glyphs = &row.line.glyphs;
        let digits: Vec<_> = glyphs
            .iter()
            .filter(|g| {
                page.text[row.start + g.byte - row.line.range.start..]
                    .starts_with(|c: char| c.is_ascii_digit() || c == '.')
            })
            .collect();
        assert_eq!(digits.len(), 7, "row {index}");
        let left = digits[0].x;
        let right = digits[6].x + digits[6].advance;
        let anchor = row.bounds.x
            + match index {
                0 => right,
                4 => left,
                1 | 5 => (left + right) * 0.5,
                _ => digits[4].x,
            };
        assert!((anchor - stop).abs() < 0.5, "row {index} at {anchor}");
    }
    for x in [236., 124.] {
        assert!(page.items.iter().any(
            |item| matches!(item,nosos_core::Item::Line(a,b,_) if (a[0]-x).abs()<0.1 && a[0]==b[0])
        ));
    }
    assert_eq!(
        page.items
            .iter()
            .filter(|i| matches!(i, nosos_core::Item::Leader(..)))
            .count(),
        6
    );
}

#[test]
fn exact_and_minimum_line_heights_are_distinct() {
    for (rule, exact) in [("exact", true), ("atLeast", false)] {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="200" w:lineRule="{rule}"/></w:pPr><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>A</w:t><w:br/><w:t>B</w:t></w:r></w:p>"#
        );
        let pages = layout(&parse(&docx(&body)).unwrap()).unwrap();
        let lines = &pages[0].lines;
        let step = lines[1].bounds.y - lines[0].bounds.y;
        if exact {
            assert_eq!(step, 10.)
        } else {
            assert!(step >= 20.)
        }
    }
}

#[test]
fn keep_source_tab_and_spacing_xml() {
    use nosos_core::{
        edit::{DocPos, EditSession},
        write::write_docx,
    };
    let bytes = invoice();
    let mut edit = EditSession::open(&bytes).unwrap();
    assert_eq!(bytes, write_docx(edit.document()).unwrap());
    edit.insert_text(DocPos::new(0, 0), "X", None, false)
        .unwrap();
    let saved = write_docx(edit.document()).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(saved)).unwrap();
    let xml = std::io::read_to_string(archive.by_name("word/document.xml").unwrap()).unwrap();
    for props in include_str!("tabs/document.xml").split("<w:pPr>").skip(1) {
        assert!(xml.contains(props.split("</w:pPr>").next().unwrap()));
    }
}

#[test]
fn render_invoice_at_double_scale() {
    let Some(path) = std::env::var_os("NOSOS_TAB_IMAGE") else {
        return;
    };
    let pages = layout(&parse(&invoice()).unwrap()).unwrap();
    let after =
        nosos_render::render_checked(&pages[0], 2., &std::sync::atomic::AtomicBool::new(false))
            .unwrap()
            .pixmap;
    after.save_png(&path).unwrap();
    let before = tiny_skia::Pixmap::load_png("tests/tabs/before.png").unwrap();
    let word = tiny_skia::Pixmap::load_png("tests/tabs/word.png").unwrap();
    let mut strip = tiny_skia::Pixmap::new(after.width() * 3, after.height()).unwrap();
    for (i, image) in [&before, &after, &word].into_iter().enumerate() {
        assert_eq!(
            (image.width(), image.height()),
            (after.width(), after.height())
        );
        strip.draw_pixmap(
            i as i32 * after.width() as i32,
            0,
            image.as_ref(),
            &Default::default(),
            Default::default(),
            None,
        );
    }
    strip
        .save_png(std::path::Path::new(&path).with_file_name("before-after-word-2x.png"))
        .unwrap();
}

#[test]
fn a_bar_does_not_advance_the_text_or_consume_a_tab() {
    let body = r#"<w:p><w:pPr><w:tabs><w:tab w:val="bar" w:pos="800"/><w:tab w:val="right" w:pos="2000"/><w:tab w:val="center" w:pos="4000"/></w:tabs></w:pPr><w:r><w:t>A</w:t><w:tab/><w:t>B</w:t><w:tab/><w:t>C</w:t></w:r></w:p>"#;
    let pages = layout(&parse(&docx(body)).unwrap()).unwrap();
    let line = &pages[0].lines[0].line;
    let b = &line.glyphs[2];
    let c = &line.glyphs[4];
    assert!((b.x + b.advance - 100.).abs() < 0.1);
    assert!((c.x + c.advance / 2. - 200.).abs() < 0.1);
    assert!(line.carets.windows(2).all(|w| w[0].x <= w[1].x));
}

#[test]
fn decimal_tabs_skip_grouping_separators() {
    for amount in ["1,234.56", "1.234,56", "1234٫56"] {
        let body = format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="decimal" w:pos="3600"/></w:tabs></w:pPr><w:r><w:t>Total</w:t><w:tab/><w:t>{amount}</w:t></w:r></w:p>"#
        );
        let pages = layout(&parse(&docx(&body)).unwrap()).unwrap();
        let glyphs = &pages[0].lines[0].line.glyphs;
        assert!((glyphs[glyphs.len() - 3].x - 180.).abs() < 0.1, "{amount}");
    }
}

#[test]
fn adjacent_tab_fields_remain_distinct() {
    for bidi in ["", "<w:bidi/>"] {
        for kind in ["right", "center", "decimal"] {
            for (a, b) in [("1234567890", "9876543210"), ("Order total", "$125,500.00")] {
                let body = format!(
                    r#"<w:p><w:pPr><w:tabs><w:tab w:val="{kind}" w:pos="1800"/></w:tabs>{bidi}</w:pPr><w:r><w:t>{a}</w:t><w:tab/><w:t>{b}</w:t></w:r></w:p>"#
                );
                let pages = layout(&parse(&docx(&body)).unwrap()).unwrap();
                let line = &pages[0].lines[0].line;
                let tab = line.glyphs.iter().find(|g| g.byte == a.len()).unwrap();
                assert!(tab.advance >= 2., "{bidi} {kind} {a} {b}");
            }
        }
    }
}

#[test]
fn tight_tab_leaders_leave_a_rendered_space_in_both_directions() {
    let mut body = String::new();
    for bidi in ["", "<w:bidi/>"] {
        for kind in ["right", "center", "decimal"] {
            for leader in ["dot", "hyphen"] {
                body.push_str(&format!(
                    r#"<w:p><w:pPr><w:tabs><w:tab w:val="{kind}" w:pos="1600" w:leader="{leader}"/></w:tabs>{bidi}</w:pPr><w:r><w:rPr><w:sz w:val="32"/></w:rPr><w:t>556600</w:t><w:tab/><w:t>9876543210.1234567890</w:t></w:r></w:p>"#
                ));
            }
        }
    }
    body.push_str(r#"<w:p><w:r><w:rPr><w:sz w:val="32"/></w:rPr><w:t>1 2</w:t></w:r></w:p>"#);
    let pages = layout(&parse(&docx(&body)).unwrap()).unwrap();
    let page = &pages[0];
    assert_eq!(page.lines.len(), 13);
    let space = page.lines[12]
        .line
        .glyphs
        .iter()
        .find(|g| g.byte == 1)
        .unwrap()
        .advance;
    let pix = nosos_render::render_checked(page, 4., &std::sync::atomic::AtomicBool::new(false))
        .unwrap()
        .pixmap;
    for (i, row) in page.lines[..12].iter().enumerate() {
        let tab = row.line.glyphs.iter().find(|g| g.byte == 6).unwrap();
        assert!(
            tab.advance + 0.001 >= space,
            "row {i}: {} < {space}",
            tab.advance
        );
        let left = (row.bounds.x + tab.x) * 4.;
        let right = left + tab.advance * 4.;
        let top = row.bounds.y * 4.;
        let bottom = top + row.bounds.h * 4.;
        for x in left.ceil() as u32..right.floor() as u32 {
            for y in top.ceil() as u32..bottom.floor() as u32 {
                assert!(
                    pix.pixel(x, y).unwrap().red() > 240,
                    "ink in row {i} at {x},{y}"
                );
            }
        }
    }
}

#[test]
fn leaders_start_at_three_complete_marks() {
    for (leader, threshold) in [("dot", 8.7), ("hyphen", 11.9)] {
        let body = format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="3000" w:leader="{leader}"/></w:tabs></w:pPr><w:r><w:t>1</w:t><w:tab/><w:t>2</w:t></w:r></w:p>"#
        );
        let mut pages = layout(&parse(&docx(&body)).unwrap()).unwrap();
        let page = &mut pages[0];
        page.items
            .retain(|item| matches!(item, nosos_core::Item::Leader(..)));
        assert_eq!(page.items.len(), 1);
        for (width, expected) in [(threshold - 0.05, 0), (threshold + 0.05, 3)] {
            if let nosos_core::Item::Leader(gap, _, _, _) = &mut page.items[0] {
                gap.end = gap.start + width;
            }
            let pix =
                nosos_render::render_checked(page, 2., &std::sync::atomic::AtomicBool::new(false))
                    .unwrap()
                    .pixmap;
            let mut ink = false;
            let mut marks = 0;
            for x in 0..pix.width() {
                let drawn = (0..pix.height()).any(|y| pix.pixel(x, y).unwrap().red() < 240);
                if drawn && !ink {
                    marks += 1;
                }
                ink = drawn;
            }
            assert_eq!(marks, expected, "{leader} at {width}");
        }
    }
}

#[test]
fn long_dotted_index_keeps_every_entry() {
    let body=(0..3200).map(|i|format!(r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="8400" w:leader="dot"/></w:tabs></w:pPr><w:r><w:t>Entry {i}</w:t><w:tab/><w:t>123</w:t></w:r></w:p>"#)).collect::<String>();
    let pages = layout(&parse(&docx(&body)).unwrap()).unwrap();
    assert!(pages.iter().all(|p| !p.truncated));
    assert_eq!(
        pages
            .iter()
            .map(|p| p.text.matches("Entry ").count())
            .sum::<usize>(),
        3200
    );
    assert!(pages.last().unwrap().text.contains("Entry 3199"));
}

#[test]
fn a_passed_stop_is_skipped_and_a_grouped_integer_ends_at_the_decimal_stop() {
    for bidi in ["", "<w:bidi/>"] {
        for stops in [
            r#"<w:tab w:val="right" w:pos="400"/><w:tab w:val="right" w:pos="4000"/>"#,
            r#"<w:tab w:val="decimal" w:pos="4000"/>"#,
        ] {
            let body = format!(
                r#"<w:p><w:pPr><w:tabs>{stops}</w:tabs>{bidi}</w:pPr><w:r><w:t>1234567890</w:t><w:tab/><w:t>1,234</w:t></w:r></w:p>"#
            );
            let page = &layout(&parse(&docx(&body)).unwrap()).unwrap()[0];
            let row = &page.lines[0];
            let amount: Vec<_> = row.line.glyphs.iter().filter(|g| g.byte > 10).collect();
            let end = amount.last().unwrap();
            let rtl = !bidi.is_empty();
            let edge = if rtl && stops.contains("right") {
                amount[0].x
            } else {
                end.x + end.advance
            };
            let expected = if rtl {
                page.width - 54. - 200.
            } else {
                54. + 200.
            };
            assert!(
                (row.bounds.x + edge - expected).abs() < 0.5,
                "{bidi} {stops}"
            );
        }
    }
}

#[test]
fn cells_align_inside_the_finished_row_and_turn_the_glyphs() {
    use nosos_core::{table::Turn, Item};
    let cells:String=[("top","lrTb"),("center","tbRl"),("bottom","btLr")].into_iter().map(|(v,t)|format!(r#"<w:tc><w:tcPr><w:textDirection w:val="{t}"/><w:vAlign w:val="{v}"/></w:tcPr><w:p><w:r><w:t>ABC</w:t></w:r></w:p></w:tc>"#)).collect();
    let bytes = docx(&format!(
        r#"<w:tbl><w:tr><w:trPr><w:trHeight w:val="2400"/></w:trPr>{cells}</w:tr></w:tbl>"#
    ));
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    let lines = &pages[0].lines;
    assert!(lines[0].bounds.y < lines[1].bounds.y && lines[1].bounds.y < lines[2].bounds.y);
    for t in [Turn::Down, Turn::Up] {
        assert!(pages[0]
            .items
            .iter()
            .any(|item| matches!(item,Item::Glyphs{turn,..} if *turn==t)));
    }
}

#[test]
fn columns_paint_in_reading_order_with_a_rule_and_independent_hits() {
    for rtl in [false, true] {
        let direction = if rtl { "<w:bidi/>" } else { "" };
        let bytes = docx(&format!(
            r#"<w:p><w:r><w:t>MMMMMMMM</w:t><w:br w:type="column"/><w:t>I</w:t></w:r></w:p>
<w:sectPr><w:cols w:num="2" w:sep="true"/>{direction}</w:sectPr>"#
        ));
        let doc = parse(&bytes).unwrap();
        let pages = layout(&doc).unwrap();
        assert_eq!(pages.len(), 1);
        let p = &pages[0];
        assert_eq!(p.lines.len(), 2);
        let first = &p.lines[0];
        let second = &p.lines[1];
        assert_eq!(first.bounds.x > second.bounds.x, rtl);
        assert!((first.bounds.y - second.bounds.y).abs() < 0.1);
        let rendered =
            nosos_render::render_checked(p, 2., &std::sync::atomic::AtomicBool::new(false))
                .unwrap();
        assert!(!rendered.partial);
        let image = rendered.pixmap;
        let ink = |left: u32, right: u32, top: u32, bottom: u32| {
            (top..bottom)
                .map(|y| {
                    (left..right)
                        .filter(|&x| image.pixel(x, y).unwrap().red() < 240)
                        .count()
                })
                .sum::<usize>()
        };
        let left = ink(100, 580, 100, 190);
        let right = ink(644, 1124, 100, 190);
        assert!(left > 0 && right > 0);
        assert_eq!(right > left, rtl);
        assert!(ink(609, 615, 300, 600) > 100);
        for line in &p.lines {
            let b = line.bounds;
            let hit = p.hit(b.x + b.w * 0.5, b.y + b.h * 0.5);
            assert!((line.start..=line.start + line.line.range.len()).contains(&hit.byte));
        }
        let selected = p.selection(0..p.text.len());
        for line in &p.lines {
            assert!(
                selected.iter().any(|r| r.x >= line.column.2 - 0.01
                    && r.x < line.column.2 + line.column.3
                    && r.w > 0.),
                "missing selection in column {:?}, rtl={rtl}",
                line.column
            );
        }
    }
}

#[test]
fn natural_overflow_visits_each_column_before_the_next_page() {
    for rtl in [false, true] {
        let body = "<w:p><w:r><w:t>Words</w:t></w:r></w:p>".repeat(40);
        let bytes = docx(&format!(
            r#"{body}<w:sectPr><w:pgSz w:w="12240" w:h="3600"/><w:cols w:num="2"/><w:bidi w:val="{rtl}"/></w:sectPr>"#
        ));
        let doc = parse(&bytes).unwrap();
        let (pages, source) = nosos_core::layout_for_editing(&doc).unwrap();
        assert!(pages.len() > 1);
        assert_eq!(source.len(), 40);
        let first = &pages[0].lines;
        let last = first.last().unwrap();
        assert_eq!(last.column.0, 1);
        assert_eq!(first[0].bounds.x > last.bounds.x, rtl);
        assert_eq!(pages[1].lines[0].column.0, 0);
    }
}

#[test]
fn unequal_rtl_columns_wrap_then_a_page_break_resets_the_flow() {
    let bytes = docx(
        r#"<w:p><w:r><w:t>A</w:t><w:br w:type="column"/><w:t>B</w:t></w:r></w:p>
<w:p><w:r><w:br w:type="page"/><w:t>C</w:t></w:r></w:p>
<w:sectPr><w:cols w:equalWidth="0"><w:col w:w="3000" w:space="480"/><w:col w:w="6600" w:space="0"/></w:cols><w:bidi/></w:sectPr>"#,
    );
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].lines[0].column, (0, 2, 408., 150.));
    assert_eq!(pages[0].lines[1].column, (1, 2, 54., 330.));
    assert_eq!(pages[1].lines[0].column, (0, 2, 408., 150.));
}

#[test]
fn continuous_transition_balances_short_text_above_full_width_paragraph() {
    let bytes = docx(
        r#"<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p>
<w:p><w:r><w:t>three</w:t></w:r></w:p><w:p><w:pPr><w:sectPr><w:cols w:num="2"/></w:sectPr></w:pPr><w:r><w:t>four</w:t></w:r></w:p>
<w:p><w:r><w:t>below</w:t></w:r></w:p><w:sectPr><w:type w:val="continuous"/></w:sectPr>"#,
    );
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    assert_eq!(pages.len(), 1);
    let lines = &pages[0].lines;
    assert_eq!(lines[2].column.0, 1);
    assert_eq!(lines[4].column.1, 1);
    assert!(lines[4].bounds.y > lines[1].bounds.y);
}
