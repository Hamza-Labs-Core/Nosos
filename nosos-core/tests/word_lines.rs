// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::EditSession, layout, parse, write::write_docx, Block, Document, DocumentLayout, Format,
    Item, LineNumbers, LineRestart, Page, Paragraph, Run, Section,
};
use std::io::{Cursor, Write};

fn package(body: &str, settings: &str, numbering: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (part, tag, text) in [
        ("document", "document", format!("<w:body>{body}</w:body>")),
        ("settings", "settings", settings.into()),
        ("numbering", "numbering", numbering.into()),
    ] {
        zip.start_file(
            format!("word/{part}.xml"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        write!(zip,r#"<w:{tag} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{text}</w:{tag}>"#).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn list_alignment_moves_only_the_scaled_marker_in_both_directions() {
    for rtl in [false, true] {
        let mut positions = Vec::new();
        for jc in ["left", "center", "right", "start", "end"] {
            let numbering = format!(
                r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%1."/><w:lvlJc w:val="{jc}"/><w:pPr><w:ind w:left="1200" w:hanging="960"/></w:pPr><w:rPr><w:w w:val="150"/></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>"#
            );
            let body = format!(
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:bidi w:val="{}"/></w:pPr><w:r><w:t>Word</w:t></w:r></w:p>"#,
                u8::from(rtl)
            );
            let mut doc = parse(&package(&body, "", &numbering)).unwrap();
            doc.origin = None;
            let doc = parse(&write_docx(&doc).unwrap()).unwrap();
            let pages = layout(&doc).unwrap();
            let line = &pages[0].lines[0];
            let x = |span| {
                line.line
                    .glyphs
                    .iter()
                    .filter(|g| g.span == Some(span) && g.advance > 0.)
                    .map(|g| line.bounds.x + g.x)
                    .fold(f32::INFINITY, f32::min)
            };
            assert!(line
                .line
                .glyphs
                .iter()
                .any(|g| g.span == Some(0) && g.width_factor == 1.5));
            positions.push((x(0), x(1)));
        }
        let sign = if rtl { -1. } else { 1. };
        assert!(
            (positions[2].0 - positions[0].0) * sign > 10.,
            "{positions:?}"
        );
        assert!((positions[1].0 - (positions[2].0 + positions[0].0) / 2.).abs() < 0.1);
        assert_eq!(positions[0], positions[3]);
        assert_eq!(positions[2], positions[4]);
        assert!(positions.iter().all(|p| (p.1 - positions[0].1).abs() < 0.1));
    }
}

#[test]
fn compat_and_paragraph_overrides_survive_rebuilding() {
    let body = r#"<w:p><w:pPr><w:suppressLineNumbers/><w:suppressAutoHyphens/><w:autoSpaceDE/><w:autoSpaceDN w:val="0"/></w:pPr><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t xml:space="preserve">Word   </w:t></w:r></w:p>"#;
    let settings = r#"<w:autoHyphenation/><w:consecutiveHyphenLimit w:val="2"/><w:hyphenationZone w:val="160"/><w:characterSpacingControl w:val="compressPunctuation"/><w:compat><w:ulTrailSpace/><w:shapeLayoutLikeWW8/><w:doNotExpandShiftReturn/><w:balanceSingleByteDoubleByteWidth/><w:compatSetting w:name="compatibilityMode" w:val="14"/></w:compat>"#;
    let mut doc = parse(&package(body, settings, "")).unwrap();
    let width = |doc: &Document| {
        layout(doc).unwrap()[0]
            .items
            .iter()
            .filter_map(|i| match i {
                Item::TextLine(a, b, _) => Some(b[0] - a[0]),
                _ => None,
            })
            .sum::<f32>()
    };
    assert!(width(&doc) > width(&parse(&package(body, "", "")).unwrap()));
    doc.origin = None;
    let copy = parse(&write_docx(&doc).unwrap()).unwrap();
    assert_eq!(doc.compat, copy.compat);
    assert!(
        copy.compat.shape_layout_like_ww8
            && copy.compat.balance_widths
            && copy.compat.do_not_expand_shift_return
    );
    assert_eq!(copy.compat.mode, Some(14));
    assert_eq!(copy.hyphenation, doc.hyphenation);
    assert_eq!(copy.hyphenation.zone, Some(160));
    let Block::Paragraph(p) = &copy.blocks[0] else {
        panic!()
    };
    assert_eq!(p.format.suppress_auto_hyphens, Some(true));
    assert_eq!(p.format.suppress_line_numbers, Some(true));
    assert_eq!(
        (p.format.auto_space_de, p.format.auto_space_dn),
        (Some(true), Some(false))
    );
}

fn numbered(rtl: bool, restart: LineRestart) -> Document {
    let section = Section {
        rtl: Some(rtl),
        line_numbers: Some(LineNumbers {
            start: 3,
            count_by: 1,
            distance: Some(240),
            restart,
        }),
        ..Default::default()
    };
    let blocks = (0..6)
        .map(|i| {
            Block::Paragraph(Box::new(Paragraph {
                format: Format {
                    page_break: i == 2,
                    suppress_line_numbers: (i == 1).then_some(true),
                    ..Default::default()
                },
                runs: vec![Run {
                    text: "text".into(),
                    format: Format::default(),
                    picture: None,
                }],
            }))
        })
        .collect();
    Document {
        blocks,
        sections: vec![(4, section.clone())],
        section,
        ..Default::default()
    }
}
fn margin_ids(page: &Page, rtl: bool) -> Vec<u16> {
    page.items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { origin, glyphs, .. }
                if if rtl {
                    origin[0] >= page.width - 54. + 11.9
                } else {
                    origin[0] < 54. - 11.9
                } =>
            {
                Some(glyphs[0].id)
            }
            _ => None,
        })
        .collect()
}
#[test]
fn numbered_body_lines_restart_only_at_requested_boundaries_even_with_lazy_layout() {
    for rtl in [true, false] {
        for (restart, expected) in [
            (LineRestart::Continuous, "45678"),
            (LineRestart::NewPage, "44545"),
            (LineRestart::NewSection, "45645"),
        ] {
            let doc = numbered(rtl, restart);
            let reopened = parse(&write_docx(&doc).unwrap()).unwrap();
            assert_eq!(reopened.section.line_numbers, doc.section.line_numbers);
            let mut lazy = DocumentLayout::new(&reopened, true).unwrap();
            lazy.ensure_page(&reopened, 0).unwrap();
            lazy.ensure_all(&reopened).unwrap();
            let ids = lazy
                .pages()
                .iter()
                .flat_map(|p| margin_ids(p, rtl))
                .collect::<Vec<_>>();
            let digits = nosos_text::measure(expected, &[], Default::default()).unwrap();
            assert_eq!(
                ids,
                digits.glyphs.iter().map(|g| g.id).collect::<Vec<_>>(),
                "{restart:?}"
            );
            assert!(lazy.pages().iter().all(|p| !p.text.contains('4')));
        }
    }
}
#[test]
fn settings_edits_patch_an_existing_package_and_undo() {
    let doc = numbered(false, LineRestart::Continuous);
    let mut edit = EditSession::open(&write_docx(&doc).unwrap()).unwrap();
    let mut hyph = edit.document().hyphenation;
    hyph.automatic = Some(true);
    hyph.limit = Some(2);
    edit.set_hyphenation(hyph).unwrap();
    edit.set_line_numbers(1..=1, None).unwrap();
    let reopened = parse(&write_docx(edit.document()).unwrap()).unwrap();
    assert_eq!(reopened.hyphenation, hyph);
    assert!(reopened.section.line_numbers.is_none());
    assert!(reopened.sections[0].1.line_numbers.is_some());
    assert!(edit.undo());
    assert_eq!(
        edit.document().section.line_numbers,
        doc.section.line_numbers
    );
}
