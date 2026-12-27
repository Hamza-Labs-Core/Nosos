// SPDX-License-Identifier: MPL-2.0
//! Superscript, subscript, raised text, capitals and double strikethrough:
//! read, drawn, exported, and kept by a save.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, DocRange, EditSession, RunFormatPatch},
    layout, parse,
    write::{export_text, write_docx, write_odt, ExportFormat},
    Block, Format, Item, Page, Script,
};
use nosos_text::{ttf_parser::GlyphId, Glyph};
use std::io::{Cursor, Read, Write};

fn package(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, content) in parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn docx(body: &str) -> Vec<u8> {
    package(&[(
        "word/document.xml",
        format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
        ),
    )])
}
fn run(look: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{look}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}
fn line(runs: &[(&str, &str)]) -> Page {
    let runs: String = runs.iter().map(|(look, text)| run(look, text)).collect();
    let doc = parse(&docx(&format!("<w:p>{runs}</w:p>"))).unwrap();
    layout(&doc).unwrap().remove(0)
}
/// Each piece of text on the page: its baseline and its glyphs.
fn pieces(page: &Page) -> Vec<(f32, Vec<Glyph>)> {
    page.items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { origin, glyphs, .. } => Some((origin[1], glyphs.clone())),
            _ => None,
        })
        .collect()
}
fn glyph(g: &Glyph, c: char) -> bool {
    g.font.try_face().unwrap().glyph_index(c) == Some(GlyphId(g.id))
}
fn xml(bytes: &[u8]) -> String {
    let mut out = String::new();
    zip::ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}
fn formats(bytes: &[u8]) -> Vec<(String, Format)> {
    let doc = parse(bytes).unwrap();
    let Block::Paragraph(p) = &doc.blocks[0] else {
        panic!()
    };
    p.runs
        .iter()
        .map(|r| (r.text.clone(), r.format.clone()))
        .collect()
}

#[test]
fn arabic_and_latin_weights_survive_a_save() {
    let odt = |weight: &str, text: &str| {
        package(&[(
            "content.xml",
            format!(
                r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"><office:automatic-styles><style:style style:name="base" style:family="text"><style:text-properties {weight}/></style:style><style:style style:name="child" style:family="text" style:parent-style-name="base"/></office:automatic-styles><office:body><office:text><text:p><text:span text:style-name="child">{text}</text:span></text:p></office:text></office:body></office:document-content>"#
            ),
        )])
    };
    let face = |doc: &nosos_core::Document| {
        let page = layout(doc).unwrap().remove(0);
        pieces(&page)[0].1[0].font
    };
    for (text, rtl) in [("عربي", "<w:rtl/>"), ("Latin", "")] {
        let word = |weight: &str| {
            let r = run(&format!("{rtl}{weight}"), text);
            parse(&docx(&format!("<w:p>{r}</w:p>"))).unwrap()
        };
        let regular = face(&word(""));
        let bold = face(&word("<w:b/><w:bCs/>"));
        assert_ne!(regular, bold);
        for (properties, tags) in [
            (r#"style:font-weight-complex="bold""#, "<w:bCs/>"),
            (r#"style:font-weight-complex="700""#, "<w:bCs/>"),
            (
                r#"fo:font-weight="bold" style:font-weight-complex="normal""#,
                "<w:b/>",
            ),
            (
                r#"fo:font-weight="bold" style:font-weight-complex="bold""#,
                "<w:b/><w:bCs/>",
            ),
        ] {
            let doc = word(tags);
            let expected = if tags.contains(if rtl.is_empty() { "<w:b/>" } else { "<w:bCs/>" }) {
                bold
            } else {
                regular
            };
            assert_eq!(face(&doc), expected);
            assert_eq!(face(&parse(&write_docx(&doc).unwrap()).unwrap()), expected);
            let mut doc = parse(&odt(properties, text)).unwrap();
            assert_eq!(face(&doc), expected, "{properties} {text}");
            // Force generation of new styles instead of reusing content.xml.
            doc.odt_origin = None;
            let saved = write_odt(&doc).unwrap();
            assert_eq!(
                face(&parse(&saved).unwrap()),
                expected,
                "{properties} {text}"
            );
        }
    }
}

#[test]
fn superscript_and_subscript_are_small_and_off_the_line() {
    let plain = line(&[("", "m2")]);
    let page = line(&[
        ("", "m"),
        (r#"<w:vertAlign w:val="superscript"/>"#, "2"),
        (r#"<w:vertAlign w:val="subscript"/>"#, "2"),
        (r#"<w:vertAlign w:val="baseline"/>"#, "2"),
    ]);
    let pieces = pieces(&page);
    let two = |i: usize| &pieces[i].1[0];
    assert_eq!(two(0).fit, 1.);
    assert!(two(1).fit < 0.7 && two(1).y < -2.);
    assert!(two(2).fit < 0.7 && two(2).y > 1.);
    assert!(two(3).fit == 1. && two(3).y == 0.);
    assert!(two(1).advance < two(3).advance * 0.7);
    // The line stays as high as without them.
    assert_eq!(page.lines[0].bounds.h, plain.lines[0].bounds.h);
    assert_eq!(page.text, "m222\n");
}

#[test]
fn raised_text_moves_and_its_line_makes_room() {
    let height = |look: &str| line(&[("", "a"), (look, "b")]).lines[0].bounds.h;
    let page = line(&[("", "a"), (r#"<w:position w:val="12"/>"#, "b")]);
    let moved = &pieces(&page)[1].1[0];
    assert!((moved.y + 6.).abs() < 0.01 && moved.fit == 1.);
    let plain = height("");
    assert!((height(r#"<w:position w:val="12"/>"#) - plain - 6.).abs() < 0.1);
    assert!((height(r#"<w:position w:val="-12"/>"#) - plain - 6.).abs() < 0.1);
}

#[test]
fn exact_spacing_keeps_the_surrounding_ink_in_place() {
    // Word's PDF keeps the same 20 pt pitch even when the offset
    // exceeds it and the middle word crosses into a neighbouring line.
    let ink = |position: i32| {
        let side = run(r#"<w:color w:val="FF0000"/>"#, "stable ");
        let middle = run(
            &format!(r#"<w:color w:val="0000FF"/><w:position w:val="{position}"/>"#),
            "moves ",
        );
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr>{side}{middle}{side}</w:p>"#
        );
        let page = layout(&parse(&docx(&body)).unwrap()).unwrap().remove(0);
        let pixmap =
            nosos_render::render_checked(&page, 2., &std::sync::atomic::AtomicBool::new(false))
                .unwrap()
                .pixmap;
        let mut stable = Vec::new();
        let mut moved = Vec::new();
        for (i, pixel) in pixmap.pixels().iter().enumerate() {
            if pixel.red() > pixel.blue() {
                stable.push(i);
            } else if pixel.blue() > pixel.red() {
                moved.push(i);
            }
        }
        assert!(!stable.is_empty() && !moved.is_empty());
        (page.lines[0].baseline(), stable, moved[0])
    };
    let (baseline, stable, top) = ink(0);
    for position in [-60, -12, 12, 60] {
        let (actual, surrounding, moved) = ink(position);
        assert_eq!(actual, baseline);
        assert_eq!(surrounding, stable);
        assert_eq!(moved < top, position > 0);
        assert_ne!(moved, top);
    }
}

/// A line of an exact height does not grow, so what is beside a raised word
/// stays where it is.
#[test]
fn raised_text_moves_nothing_else_in_a_line_of_an_exact_height() {
    for (rule, height) in [("exact", 300), ("exact", 800), ("atLeast", 800)] {
        for (bidi, look, word) in [("", "", "word "), ("<w:bidi/>", "<w:rtl/>", "كلمة ")] {
            let page = |position: &str| {
                let moved = format!("{position}{look}");
                let doc = format!(
                    r#"<w:p><w:pPr>{bidi}<w:spacing w:line="{height}" w:lineRule="{rule}"/></w:pPr>{}{}{}</w:p>"#,
                    run(look, word),
                    run(&moved, word),
                    run(look, word)
                );
                layout(&parse(&docx(&doc)).unwrap()).unwrap().remove(0)
            };
            let plain = page("");
            for half_points in [12, -12, 120, -120] {
                let page = page(&format!(r#"<w:position w:val="{half_points}"/>"#));
                assert_eq!(page.lines.len(), 1);
                if rule == "exact" {
                    assert_eq!(page.lines[0].bounds, plain.lines[0].bounds);
                    let (all, before) = (pieces(&page), pieces(&plain)[0].0);
                    assert!(all.iter().all(|p| p.0 == before), "{half_points}");
                    // The word itself did move.
                    let up = |g: &&Glyph| (g.y + half_points as f32 / 2.).abs() < 3.;
                    let moved = all.iter().flat_map(|p| &p.1).filter(up).count();
                    assert!(moved > 0, "{half_points}");
                } else {
                    assert!(page.lines[0].baseline() >= plain.lines[0].baseline());
                }
            }
        }
    }
}

#[test]
fn a_position_that_is_taken_away_is_gone_from_the_file() {
    let body = r#"<w:p><w:r><w:rPr><w:b/><w:position w:val="12"/></w:rPr><w:t>up</w:t></w:r><w:r><w:t xml:space="preserve"> on</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&docx(body)).unwrap();
    let range = |from, to| DocRange::new(DocPos::new(0, from), DocPos::new(0, to));
    let put = |raised| RunFormatPatch {
        raised: Some(raised),
        ..Default::default()
    };
    edit.apply_run_format(range(0, 2), &put(0.)).unwrap();
    edit.apply_run_format(range(3, 5), &put(-4.5)).unwrap();
    let saved = write_docx(edit.document()).unwrap();
    let again = EditSession::open(&saved).unwrap();
    let Block::Paragraph(p) = &again.document().blocks[0] else {
        panic!()
    };
    let runs = p.runs.iter().filter(|r| !r.text.trim().is_empty());
    let found: Vec<_> = runs
        .map(|r| (r.text.trim(), r.format.raised, r.format.bold))
        .collect();
    assert_eq!(found, [("up", 0., true), ("on", -4.5, false)]);
}

#[test]
fn capitals_are_drawn_and_the_text_stays() {
    let page = line(&[("<w:caps/>", "aß é1")]);
    let glyphs = &pieces(&page)[0].1;
    assert!(glyph(&glyphs[0], 'A') && glyph(&glyphs[1], 'ß') && glyph(&glyphs[3], 'É'));
    assert!(glyphs.iter().all(|g| g.fit == 1.));
    assert_eq!(page.text, "aß é1\n");
    let page = line(&[("<w:smallCaps/>", "Ab1")]);
    let glyphs: Vec<Glyph> = pieces(&page).into_iter().flat_map(|p| p.1).collect();
    assert!(glyph(&glyphs[0], 'A') && glyph(&glyphs[1], 'B') && glyph(&glyphs[2], '1'));
    let sizes: Vec<f32> = glyphs.iter().map(|g| g.fit).collect();
    assert_eq!(sizes, [1., 0.8, 1.]);
    // Both at once are capitals, as in Word.
    let page = line(&[("<w:caps/><w:smallCaps/>", "ab")]);
    assert!(pieces(&page)[0].1.iter().all(|g| g.fit == 1.));
}

#[test]
fn arabic_stays_joined_and_in_order_in_small_letters() {
    let shape = |look: &str| {
        let page = line(&[(&format!("{look}<w:rtl/>"), "سلام")]);
        let glyphs = pieces(&page).remove(0).1;
        let bytes: Vec<usize> = glyphs.iter().map(|g| g.byte).collect();
        let ids: Vec<u16> = glyphs.iter().map(|g| g.id).collect();
        (ids, bytes, page.lines[0].line.width)
    };
    let plain = shape("");
    for look in [
        r#"<w:vertAlign w:val="superscript"/>"#,
        r#"<w:vertAlign w:val="subscript"/>"#,
    ] {
        let small = shape(look);
        assert_eq!((&small.0, &small.1), (&plain.0, &plain.1));
        assert!((small.2 / plain.2 - 0.65).abs() < 0.01);
    }
    // Arabic has no capitals.
    assert_eq!(shape("<w:caps/><w:smallCaps/>"), plain);
}

#[test]
fn two_lines_go_through_the_letters_where_they_stand() {
    let strokes = |look: &str| -> Vec<f32> {
        let page = line(&[(look, "word")]);
        let base = pieces(&page)[0].0;
        page.items
            .iter()
            .filter_map(|item| match item {
                Item::TextLine(a, _, _) => Some(a[1] - base),
                _ => None,
            })
            .collect()
    };
    let one = strokes("<w:strike/>");
    let two = strokes("<w:dstrike/>");
    assert_eq!((one.len(), two.len()), (1, 2));
    assert!(two[0] < one[0] && one[0] < two[1]);
    let up = strokes(r#"<w:strike/><w:vertAlign w:val="superscript"/>"#);
    assert!(up[0] < one[0] - 1.);
    let raised = strokes(r#"<w:position w:val="12"/><w:u w:val="single"/>"#);
    assert_eq!(raised, [2. - 6.]);
}

#[test]
fn they_work_in_cells_and_through_styles() {
    let up = r#"<w:vertAlign w:val="superscript"/>"#;
    let doc = package(&[
        (
            "word/styles.xml",
            format!(
                r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="character" w:styleId="Up"><w:rPr>{up}<w:caps/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Loud"><w:rPr><w:caps/></w:rPr></w:style></w:styles>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>{}</w:p><w:p><w:pPr><w:pStyle w:val="Loud"/></w:pPr>{}</w:p><w:tbl><w:tr><w:tc><w:p>{}</w:p></w:tc></w:tr></w:tbl><w:p/></w:body></w:document>"#,
                run(r#"<w:rStyle w:val="Up"/>"#, "a"),
                run(r#"<w:rStyle w:val="Up"/>"#, "a"),
                run(up, "2"),
            ),
        ),
    ]);
    let page = layout(&parse(&doc).unwrap()).unwrap().remove(0);
    let drawn = pieces(&page);
    assert!(glyph(&drawn[0].1[0], 'A') && drawn[0].1[0].y < 0.);
    // Capitals asked for by the style of the paragraph and by that of the
    // text cancel out, as bold does.
    assert!(glyph(&drawn[1].1[0], 'a'));
    assert!(drawn[2].1[0].y < 0. && drawn[2].1[0].fit < 0.7);
}

#[test]
fn an_edit_writes_them_and_leaves_the_rest_of_the_file() {
    let kept = r#"<w:dstrike/><w:emboss/><w:position w:val="7"/><w:vertAlign w:val="subscript"/>"#;
    let source = docx(&format!(
        "<w:p>{}{}</w:p>",
        run("", "area m2 "),
        run(kept, "x")
    ));
    let mut edit = EditSession::open(&source).unwrap();
    let mut set = |from: usize, to: usize, patch: RunFormatPatch| {
        let range = DocRange::new(DocPos::new(0, from), DocPos::new(0, to));
        edit.apply_run_format(range, &patch).unwrap()
    };
    set(
        6,
        7,
        RunFormatPatch {
            script: Some(Script::Above),
            ..Default::default()
        },
    );
    set(
        0,
        4,
        RunFormatPatch {
            caps: Some(true),
            ..Default::default()
        },
    );
    set(
        0,
        4,
        RunFormatPatch {
            small_caps: Some(true),
            ..Default::default()
        },
    );
    let saved = write_docx(edit.document()).unwrap();
    let body = xml(&saved);
    assert!(body.contains(kept), "{body}");
    let read = formats(&saved);
    let find = |text: &str| &read.iter().find(|r| r.0 == text).unwrap().1;
    assert!(find("area").small_caps && !find("area").caps);
    assert_eq!(find("2").script, Script::Above);
    let last = find("x");
    assert!(last.double_strike && !last.strike && last.script == Script::Below);
    assert_eq!(last.raised, 3.5);
    // Back to the line again.
    let mut edit = EditSession::open(&saved).unwrap();
    edit.apply_run_format(
        DocRange::new(DocPos::new(0, 0), DocPos::new(0, 9)),
        &RunFormatPatch {
            script: Some(Script::None),
            strike: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    let read = formats(&write_docx(edit.document()).unwrap());
    assert!(read
        .iter()
        .all(|(_, f)| f.script == Script::None && !f.double_strike));
}

#[test]
fn an_opendocument_text_keeps_them_when_saved_as_word() {
    let odt = package(&[(
        "content.xml",
        r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"><office:automatic-styles><style:style style:name="u" style:family="text"><style:text-properties style:text-position="super 58%"/></style:style><style:style style:name="d" style:family="text"><style:text-properties style:text-position="-25% 58%"/></style:style><style:style style:name="c" style:family="text"><style:text-properties fo:text-transform="uppercase"/></style:style><style:style style:name="s" style:family="text"><style:text-properties fo:font-variant="small-caps" style:text-line-through-style="solid" style:text-line-through-type="double"/></style:style></office:automatic-styles><office:body><office:text><text:p>m<text:span text:style-name="u">2</text:span><text:span text:style-name="d">3</text:span><text:span text:style-name="c">big</text:span><text:span text:style-name="s">small</text:span></text:p></office:text></office:body></office:document-content>"#
            .to_owned(),
    )]);
    let check = |read: Vec<(String, Format)>| {
        let find = |text: &str| read.iter().find(|r| r.0 == text).unwrap().1.clone();
        assert_eq!(find("2").script, Script::Above);
        assert_eq!(find("3").script, Script::Below);
        assert!(find("big").caps);
        let small = find("small");
        assert!(small.small_caps && small.double_strike && !small.strike);
    };
    check(formats(&odt));
    let edit = EditSession::open(&odt).unwrap();
    check(formats(&write_docx(edit.document()).unwrap()));
}

#[test]
fn exported_text_says_what_is_above_and_below() {
    let body = format!(
        "<w:p>{}{}{}</w:p>",
        run("", "m"),
        run(r#"<w:vertAlign w:val="superscript"/>"#, "2"),
        run("<w:smallCaps/><w:dstrike/>", "old"),
    );
    let doc = parse(&docx(&body)).unwrap();
    let html = export_text(&doc, ExportFormat::Html).unwrap();
    assert!(html.contains("m<sup>2</sup>"), "{html}");
    assert!(html.contains("font-variant:small-caps"), "{html}");
    let markdown = export_text(&doc, ExportFormat::Markdown).unwrap();
    assert!(markdown.contains("m<sup>2</sup>~~old~~"), "{markdown}");
}

#[test]
fn underlines_hidden_runs_and_width_survive_both_formats() {
    for kind in [
        "single", "double", "dotted", "dash", "wave", "thick", "words",
    ] {
        let props = format!(
            r#"<w:spacing w:val="25"/><w:w w:val="125"/><w:kern w:val="24"/><w:u w:val="{kind}" w:color="1257A3"/>"#
        );
        let sample = "AV word";
        let body = format!(
            "<w:p>{}{}</w:p>",
            run(&props, sample),
            run("<w:vanish/>", "SECRET")
        );
        let doc = parse(&docx(&body)).unwrap();
        for bytes in [
            write_docx(&doc).unwrap(),
            nosos_core::write::write_odt(&doc).unwrap(),
        ] {
            let saved = parse(&bytes).unwrap();
            let Block::Paragraph(p) = &saved.blocks[0] else {
                panic!()
            };
            let f = &p.runs[0].format;
            assert_eq!(f.underline_kind.as_deref().unwrap_or("single"), kind);
            assert_eq!(f.underline_color, Some([18, 87, 163]));
            assert_eq!(
                (f.letter_spacing, f.text_scale, f.kern),
                (1.25, Some(125), Some(24))
            );
            assert!(p.runs.iter().any(|r| r.format.hidden && r.text == "SECRET"));
            let page = layout(&saved).unwrap().remove(0);
            assert!(!page.text.contains("SECRET"));
            // The space can form its own span. Compare the ink across
            // all the glyph groups, independently of how the file split them.
            let groups = pieces(&page);
            let width: f32 = groups
                .iter()
                .flat_map(|(_, glyphs)| glyphs)
                .map(|g| g.advance)
                .sum();
            let strokes: Vec<_> = page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::TextLine(a, b, [18, 87, 163]) => Some((b[0] - a[0], b[1] - a[1])),
                    _ => None,
                })
                .collect();
            let ink: f32 = strokes.iter().map(|(dx, _)| dx).sum();
            assert!(ink > 0., "{kind}");
            match kind {
                "single" | "double" | "thick" => {
                    let layers = match kind {
                        "single" => 1.,
                        "double" => 2.,
                        _ => 3.,
                    };
                    assert!(
                        (ink - width * layers).abs() < 0.01,
                        "{kind}: {ink} over {width}"
                    );
                    assert!(strokes.iter().all(|(_, dy)| *dy == 0.));
                }
                "wave" => assert!(
                    strokes.iter().any(|(_, dy)| *dy > 0.)
                        && strokes.iter().any(|(_, dy)| *dy < 0.)
                ),
                "dotted" => assert!(ink < width && strokes.iter().all(|(dx, _)| *dx < 1.)),
                "dash" => assert!(ink < width && strokes.iter().any(|(dx, _)| *dx > 2.)),
                "words" => {
                    let letters: f32 = groups
                        .iter()
                        .flat_map(|(_, glyphs)| glyphs)
                        .filter(|g| !sample[g.byte..].starts_with(' '))
                        .map(|g| g.advance)
                        .sum();
                    assert!(ink < width && (ink - letters).abs() < 0.01);
                }
                _ => unreachable!(),
            }
            assert_eq!(groups[0].1[0].width_factor, 1.25);
            let mut reveal = nosos_core::DocumentLayout::with_hidden(&saved, true, true).unwrap();
            reveal.ensure_all(&saved).unwrap();
            let shown = &reveal.pages()[0];
            assert!(shown.text.contains("SECRET"));
            assert!(shown
                .items
                .iter()
                .any(|i| matches!(i,Item::TextLine(_,_,ink) if *ink!=[18,87,163])));
        }
    }
}
