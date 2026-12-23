// SPDX-License-Identifier: MPL-2.0
//! Theme fonts and colours, shading and borders of a Word file, drawn as Word
//! draws them and kept by their names when the file is saved.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, DocRange, EditSession, RunFormatPatch},
    layout, parse,
    write::write_docx,
    Block, Color, DocumentLayout, Item, Page,
};
use std::io::{Read, Write};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const OD: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const THEME: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="x"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F3864"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2></a:clrScheme><a:fontScheme name="x"><a:majorFont><a:latin typeface="Cambria"/><a:cs typeface=""/><a:font script="Arab" typeface="Times New Roman"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:cs typeface=""/><a:font script="Arab" typeface="Arial"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;
const STYLES: &str = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:cstheme="minorBidi"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Head"><w:name w:val="Head"/><w:link w:val="HeadChar"/><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi" w:cstheme="majorBidi"/><w:color w:val="111111" w:themeColor="accent1" w:themeShade="BF"/></w:rPr></w:style><w:style w:type="character" w:styleId="HeadChar"><w:name w:val="HeadChar"/><w:link w:val="Head"/><w:rPr><w:color w:val="222222" w:themeColor="accent2"/></w:rPr></w:style><w:style w:type="table" w:styleId="Grid"><w:name w:val="Grid"/><w:tblPr><w:tblStyleRowBandSize w:val="1"/><w:tblBorders><w:top w:val="single" w:color="auto" w:themeColor="accent1"/><w:insideH w:val="single" w:color="auto" w:themeColor="accent1"/></w:tblBorders></w:tblPr><w:tblStylePr w:type="firstRow"><w:rPr><w:b/><w:color w:val="FFFFFF" w:themeColor="background1"/></w:rPr><w:tcPr><w:tcBorders><w:bottom w:val="single" w:color="auto" w:themeColor="accent2"/></w:tcBorders><w:shd w:val="clear" w:color="auto" w:fill="000001" w:themeFill="accent1"/></w:tcPr></w:tblStylePr><w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="000002" w:themeFill="accent1" w:themeFillTint="33"/></w:tcPr></w:tblStylePr></w:style>"#;

fn package(body: &str, theme: Option<&str>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let mut add = |name: &str, data: &str| {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap()
    };
    add(
        "[Content_Types].xml",
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>"#,
    );
    add(
        "_rels/.rels",
        &format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r" Type="{OD}/officeDocument" Target="word/document.xml"/></Relationships>"#
        ),
    );
    add(
        "word/_rels/document.xml.rels",
        &format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="t" Type="{OD}/theme" Target="theme/other.xml"/><Relationship Id="s" Type="{OD}/styles" Target="styles.xml"/></Relationships>"#
        ),
    );
    add(
        "word/styles.xml",
        &format!("<w:styles {W}>{STYLES}</w:styles>"),
    );
    if let Some(theme) = theme {
        add("word/theme/other.xml", theme)
    }
    add(
        "word/document.xml",
        &format!("<w:document {W}><w:body>{body}</w:body></w:document>"),
    );
    zip.finish().unwrap().into_inner()
}
fn docx(body: &str) -> Vec<u8> {
    package(body, Some(THEME))
}
fn body(bytes: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}
fn para(properties: &str, text: &str) -> String {
    format!("<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
}
fn page(body: &str) -> Page {
    layout(&parse(&docx(body)).unwrap()).unwrap().remove(0)
}
fn inks(page: &Page) -> Vec<Color> {
    let ink = |i: &Item| match i {
        Item::Glyphs { color, .. } => Some(*color),
        _ => None,
    };
    page.items.iter().filter_map(ink).collect()
}
fn fills(page: &Page) -> Vec<(nosos_core::Rect, Color)> {
    let fill = |i: &Item| match i {
        Item::Rect(r, c) => Some((*r, *c)),
        _ => None,
    };
    page.items.iter().filter_map(fill).collect()
}
/// The lines of borders, each from where to where.
fn rules(page: &Page) -> Vec<([f32; 2], [f32; 2], Color)> {
    use nosos_core::PathCommand::{LineTo, MoveTo};
    let rule = |i: &Item| match i {
        Item::Path {
            commands,
            stroke: Some(s),
            ..
        } => match commands[..] {
            [MoveTo(a), LineTo(b)] => Some((a, b, s.color)),
            _ => None,
        },
        _ => None,
    };
    page.items.iter().filter_map(rule).collect()
}

#[test]
fn text_takes_the_fonts_and_colours_of_the_theme() {
    let doc = parse(&docx(&format!(
        "{}{}",
        para(r#"<w:pStyle w:val="Head"/>"#, "Heading"),
        para("", "Body")
    )))
    .unwrap();
    let format = |i: usize| match &doc.blocks[i] {
        Block::Paragraph(p) => p.runs[0].format.clone(),
        _ => panic!(),
    };
    let (head, text) = (format(0), format(1));
    assert_eq!(
        (&*head.font, &*head.cs_font),
        ("Cambria", "Times New Roman")
    );
    assert_eq!((&*text.font, &*text.cs_font), ("Calibri", "Arial"));
    assert_eq!((head.color, text.color), (Some([47, 84, 150]), None));
}

#[test]
fn without_a_theme_the_plain_values_are_used() {
    let broken = "<a:theme xmlns:a=\"a\"><a:themeElements>";
    let many: String = (0..1_000_000).map(|i| format!("<x i=\"{i}\"/>")).collect();
    let huge = format!("<t>{many}</t>");
    for theme in [None, Some(broken), Some("<other/>"), Some(huge.as_str())] {
        let doc = parse(&package(
            &para(r#"<w:pStyle w:val="Head"/>"#, "Heading"),
            theme,
        ))
        .unwrap();
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        assert_eq!(p.runs[0].format.color, Some([17; 3]));
        assert!(!doc.truncated);
    }
}

#[test]
fn a_style_of_the_wrong_kind_is_ignored_as_in_word() {
    let run = |style: &str| {
        format!(r#"<w:p><w:r><w:rPr><w:rStyle w:val="{style}"/></w:rPr><w:t>x</w:t></w:r></w:p>"#)
    };
    let auto = [30, 38, 48];
    assert_eq!(inks(&page(&run("HeadChar"))), [[237, 125, 49]]);
    assert_eq!(inks(&page(&run("Head"))), [auto]);
    assert_eq!(
        inks(&page(&para(r#"<w:pStyle w:val="HeadChar"/>"#, "x"))),
        [auto]
    );
}

#[test]
fn run_shading_is_drawn_under_the_text_and_highlight_goes_before_it() {
    let run = |p: &str, t: &str| format!("<w:r><w:rPr>{p}</w:rPr><w:t>{t}</w:t></w:r>");
    let shade = r#"<w:shd w:val="clear" w:color="auto" w:fill="000000" w:themeFill="text2"/>"#;
    let p = page(&format!(
        "<w:p>{}{}{}</w:p>",
        run(shade, "one"),
        run(&format!("<w:b/>{shade}"), "two"),
        run(&format!("<w:highlight w:val=\"yellow\"/>{shade}"), "three"),
    ));
    // Two neighbours of one colour make one band, without a seam.
    let fills = fills(&p);
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].1, [31, 56, 100]);
    assert!(p
        .items
        .iter()
        .any(|i| matches!(i, Item::Highlight(_, [255, 255, 0]))));
    // Automatic text turns white on a dark ground.
    assert_eq!(inks(&p)[..2], [[255; 3]; 2]);
}

const BOX: &str = r#"<w:pBdr><w:top w:val="single" w:sz="8" w:space="4" w:color="auto" w:themeColor="accent1"/><w:left w:val="single" w:sz="8" w:space="4" w:color="auto" w:themeColor="accent1"/><w:bottom w:val="single" w:sz="8" w:space="4" w:color="auto" w:themeColor="accent1"/><w:right w:val="single" w:sz="8" w:space="4" w:color="auto" w:themeColor="accent1"/></w:pBdr>"#;
const PALE: &str = r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFFFF" w:themeFill="accent1" w:themeFillTint="33"/>"#;

#[test]
fn paragraphs_with_the_same_borders_share_one_box() {
    let space = r#"<w:spacing w:before="200" w:after="200"/>"#;
    let boxed = |t: &str| para(&format!("{BOX}{PALE}{space}"), t);
    let p = page(&format!(
        "{}{}{}",
        boxed("one"),
        boxed("two"),
        para("", "out")
    ));
    let rules = rules(&p);
    assert_eq!(rules.len(), 4, "{rules:?}");
    assert!(rules.iter().all(|r| r.2 == [68, 114, 196]));
    let fills = fills(&p);
    assert_eq!(fills.len(), 1, "one shade, over the space between the two");
    let (first, last) = (p.lines[0].bounds, p.lines[1].bounds);
    let fill = fills[0].0;
    assert!((first.y - fill.y - 4.).abs() < 0.1);
    assert!((fill.y + fill.h - last.y - last.h - 4.).abs() < 0.1);
    // The text after the box stands below its border.
    assert!((p.lines[2].bounds.y - (last.y + last.h + 5. + 10.)).abs() < 0.1);
}

#[test]
fn a_box_stays_open_where_the_page_ends() {
    let boxed = para(&format!("{BOX}{PALE}"), &"word ".repeat(1200));
    let doc = parse(&docx(&boxed)).unwrap();
    let pages = layout(&doc).unwrap();
    assert!(pages.len() > 1);
    let level = |p: &Page| rules(p).iter().filter(|(a, b, _)| a[1] == b[1]).count();
    assert_eq!(level(&pages[0]), 1);
    assert_eq!(level(pages.last().unwrap()), 1);
    for p in &pages {
        assert_eq!(fills(p).len(), 1);
        let last = p.lines.last().unwrap().bounds;
        assert!(last.y + last.h <= p.height - 54. + 0.1);
    }
}

#[test]
fn a_table_style_shades_its_header_and_bands() {
    let row = |t: &str| format!("<w:tr><w:tc>{0}</w:tc><w:tc>{0}</w:tc></w:tr>", para("", t));
    let table = |look: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="Grid"/>{look}</w:tblPr>{}{}{}</w:tbl>"#,
            row("a"),
            row("b"),
            row("c")
        )
    };
    let cells = |body: &str| -> Vec<Option<Color>> {
        match &parse(&docx(body)).unwrap().blocks[0] {
            Block::Table(rows) => rows.iter().map(|r| r[1].fill).collect(),
            _ => panic!(),
        }
    };
    let (dark, pale) = (Some([68, 114, 196]), Some([218, 227, 243]));
    let close = |a: &[Option<Color>], b: [Option<Color>; 3]| {
        a.iter().zip(b).all(|(a, b)| match (a, b) {
            (Some(a), Some(b)) => a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1),
            (a, b) => a.is_none() && b.is_none(),
        })
    };
    for look in ["", r#"<w:tblLook w:val="04A0"/>"#] {
        let got = cells(&table(look));
        assert!(close(&got, [dark, pale, None]), "{got:?}");
    }
    let got = cells(&table(r#"<w:tblLook w:val="04A0" w:firstRow="0"/>"#));
    assert!(close(&got, [pale, None, pale]), "{got:?}");
    assert!(close(
        &cells(&table(r#"<w:tblLook w:val="0600"/>"#)),
        [None; 3]
    ));
    let p = page(&table(""));
    assert_eq!(inks(&p)[0], [255; 3]);
    // The line below the header is the header's own, on both sides of it.
    let Block::Table(rows) = &parse(&docx(&table(""))).unwrap().blocks[0] else {
        panic!()
    };
    let orange = Some([237, 125, 49]);
    assert_eq!((rows[0][0].sides[2], rows[1][0].sides[0]), (orange, orange));
    assert_eq!(rows[1][0].sides[2], Some([68, 114, 196]));
}

fn range(a: (usize, usize), b: (usize, usize)) -> DocRange {
    DocRange::new(DocPos::new(a.0, a.1), DocPos::new(b.0, b.1))
}

#[test]
fn a_save_keeps_theme_names_unless_the_property_was_changed() {
    let run = r#"<w:r><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi" w:cstheme="majorBidi"/><w:color w:val="4472C4" w:themeColor="accent1"/><w:shd w:val="clear" w:color="auto" w:fill="000000" w:themeFill="accent2" w:themeFillTint="33"/></w:rPr><w:t>Some words</w:t></w:r>"#;
    let source = docx(&format!("<w:p><w:pPr>{BOX}{PALE}</w:pPr>{run}</w:p>"));
    let fonts =
        r#"<w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi" w:cstheme="majorBidi"/>"#;
    let color = r#"<w:color w:val="4472C4" w:themeColor="accent1"/>"#;
    let shade = r#"<w:shd w:val="clear" w:color="auto" w:fill="000000" w:themeFill="accent2" w:themeFillTint="33"/>"#;
    let open = || EditSession::open(&source).unwrap();
    let saved = |s: &EditSession| body(&write_docx(s.document()).unwrap());

    let mut typed = open();
    typed
        .insert_text(DocPos::new(0, 4), " more", None, false)
        .unwrap();
    let mut bold = open();
    let patch = RunFormatPatch {
        bold: Some(true),
        ..Default::default()
    };
    bold.apply_run_format(range((0, 0), (0, 4)), &patch)
        .unwrap();
    for xml in [saved(&typed), saved(&bold)] {
        for kept in [fonts, color, shade, BOX, PALE] {
            assert!(xml.contains(kept), "{kept} is gone from {xml}")
        }
    }

    let mut recoloured = open();
    let patch = RunFormatPatch {
        color: Some(Some([1, 2, 3])),
        ..Default::default()
    };
    let all = range((0, 0), (0, 10));
    recoloured.apply_run_format(all, &patch).unwrap();
    let xml = saved(&recoloured);
    assert!(xml.contains(r#"<w:color w:val="010203"/>"#) && !xml.contains("accent1\"/><w:shd"));
    assert!(xml.contains(fonts) && xml.contains(shade));

    let mut refonted = open();
    let patch = RunFormatPatch {
        font: Some("Arial".into()),
        cs_font: Some("Arial".into()),
        ..Default::default()
    };
    refonted.apply_run_format(all, &patch).unwrap();
    let xml = saved(&refonted);
    assert!(!xml.contains("asciiTheme") && !xml.contains("cstheme"));
    assert!(xml.contains(r#"w:ascii="Arial""#) && xml.contains(color) && xml.contains(shade));
}

#[test]
fn text_joined_to_another_paragraph_keeps_its_theme_names() {
    let source = docx(&format!(
        "{}{}",
        para("", "Body"),
        para(r#"<w:pStyle w:val="Head"/>"#, "Heading")
    ));
    let mut session = EditSession::open(&source).unwrap();
    session.merge_with_previous(1).unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = body(&saved);
    for name in [
        r#"w:asciiTheme="majorHAnsi""#,
        r#"w:hAnsiTheme="majorHAnsi""#,
        r#"w:cstheme="majorBidi""#,
        r#"w:themeColor="accent1" w:themeShade="BF""#,
    ] {
        assert!(xml.contains(name), "{name} is gone from {xml}")
    }
    assert!(!xml.contains("Cambria"));
    let text = |bytes: &[u8]| match &parse(bytes).unwrap().blocks[0] {
        Block::Paragraph(p) => p.runs.last().unwrap().format.clone(),
        _ => panic!(),
    };
    let format = text(&saved);
    assert_eq!(
        (&*format.font, format.color),
        ("Cambria", Some([47, 84, 150]))
    );
}

/// Pages laid out again after an edit are the ones a fresh layout makes, with
/// boxes that depend on the paragraph before and after.
#[test]
fn boxes_are_the_same_after_an_edit_as_from_the_start() {
    let mut text = String::new();
    for i in 0..90 {
        text += &match i % 9 {
            0..=4 => para(&format!("{BOX}{PALE}"), &format!("boxed {i}")),
            _ => para("", &format!("plain {i} {}", "word ".repeat(i))),
        }
    }
    let mut session = EditSession::open(&docx(&text)).unwrap();
    let mut live = DocumentLayout::new(session.document(), true).unwrap();
    live.ensure_all(session.document()).unwrap();
    for block in [0, 3, 13, 22, 27, 40, 45, 58, 63] {
        for round in 0..3 {
            match round {
                0 => drop(
                    session
                        .insert_text(DocPos::new(block, 0), &"more words ".repeat(9), None, false)
                        .unwrap(),
                ),
                1 => drop(session.split_paragraph(DocPos::new(block, 5)).unwrap()),
                _ => drop(session.merge_with_previous(block + 1).unwrap()),
            }
            let change = session.last_change().unwrap();
            live.apply_edit(session.document(), Some(change), 0)
                .unwrap();
            live.ensure_all(session.document()).unwrap();
            let mut fresh = DocumentLayout::new(session.document(), true).unwrap();
            fresh.ensure_all(session.document()).unwrap();
            assert!(
                live.pages() == fresh.pages(),
                "block {block}, round {round}"
            );
        }
    }
}

/// Word draws plain digits in Arabic text in the Latin font, and in the one
/// for Arabic where they follow Latin letters.
#[test]
fn digits_in_arabic_text_take_the_latin_font() {
    let fonts = |text: &str| -> Vec<nosos_text::Font> {
        let p = page(&format!(
            r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Cambria" w:hAnsi="Cambria" w:cs="Arial"/><w:rtl/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        ));
        let glyph = |i: &Item| match i {
            Item::Glyphs { glyphs, .. } => Some(glyphs.iter().map(|g| g.font).collect::<Vec<_>>()),
            _ => None,
        };
        p.items.iter().filter_map(glyph).flatten().collect()
    };
    let latin = nosos_text::Font::resolve("Cambria", false, false);
    let arabic = nosos_text::Font::resolve("Arial", false, false);
    assert_ne!(latin, arabic);
    let count = |text: &str| fonts(text).iter().filter(|f| **f == latin).count();
    assert_eq!(count("عدد 3,600.5 كتاب"), 7);
    assert_eq!(count("word 27"), 0);
    assert_eq!(count("عدد"), 0);
}

#[test]
fn cells_of_one_colour_are_filled_without_a_seam() {
    let cell = |fill: &str, text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:shd w:val="clear" w:fill="{fill}"/></w:tcPr>{}</w:tc>"#,
            para("", text)
        )
    };
    let long = "word ".repeat(60);
    let p = page(&format!(
        "<w:tbl><w:tr>{}{}{}</w:tr></w:tbl>",
        cell("DDEEFF", &long),
        cell("DDEEFF", "two"),
        cell("FFEEDD", "three")
    ));
    let fills = fills(&p);
    assert_eq!(fills.len(), 2, "{fills:?}");
    assert!((fills[0].0.w - 2. * fills[1].0.w).abs() < 0.1);
    assert_eq!(fills[0].0.h, fills[1].0.h);
}
