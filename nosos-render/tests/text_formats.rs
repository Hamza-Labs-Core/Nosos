// SPDX-License-Identifier: MPL-2.0
//! Fonts, sizes and colours of text, from the edit to the file and back.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::*, layout, parse, write::write_docx, Block, Document, Format, Item, Paragraph,
};
use std::io::{Read, Write};
const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const OD: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A file with this body, and the colours of Office for a theme.
fn docx(body: &str) -> Vec<u8> {
    let mut colors = String::new();
    for (name, color) in [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "44546A"),
        ("lt2", "E7E6E6"),
        ("accent1", "4472C4"),
        ("accent2", "ED7D31"),
        ("accent3", "A5A5A5"),
        ("accent4", "FFC000"),
        ("accent5", "5B9BD5"),
        ("accent6", "70AD47"),
    ] {
        colors += &format!(r#"<a:{name}><a:srgbClr val="{color}"/></a:{name}>"#)
    }
    let theme = format!(
        r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="x">{colors}</a:clrScheme></a:themeElements></a:theme>"#
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, data) in [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>"#.to_owned(),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r" Type="{OD}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="t" Type="{OD}/theme" Target="theme/theme1.xml"/></Relationships>"#
            ),
        ),
        ("word/theme/theme1.xml", theme),
        (
            "word/document.xml",
            format!("<w:document {W}><w:body>{body}</w:body></w:document>"),
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap()
    }
    zip.finish().unwrap().into_inner()
}
fn saved(edit: &EditSession) -> (String, Document) {
    let bytes = write_docx(edit.document()).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    let mut part = zip.by_name("word/document.xml").unwrap();
    part.read_to_string(&mut xml).unwrap();
    (xml, parse(&bytes).unwrap())
}
fn words(from: usize, to: usize) -> DocRange {
    DocRange::new(DocPos::new(0, from), DocPos::new(0, to))
}
fn formats(document: &Document) -> Vec<Format> {
    match &document.blocks[0] {
        Block::Paragraph(p) => p.runs.iter().map(|run| run.format.clone()).collect(),
        _ => panic!("a paragraph"),
    }
}

#[test]
fn a_colour_of_the_theme_keeps_its_name_in_the_file() {
    let run = r#"<w:p><w:r><w:rPr><w:color w:val="8EAADB" w:themeColor="accent1" w:themeTint="99"/></w:rPr><w:t xml:space="preserve">kept </w:t></w:r><w:r><w:t>words</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&docx(run)).unwrap();
    let colors = edit.document().theme_colors.clone();
    // Ten colours, then five lighter or darker ones of each.
    assert_eq!(colors.len(), 60);
    let names: Vec<_> = colors[..5].iter().map(|c| c.name).collect();
    assert_eq!(
        names,
        ["background1", "text1", "background2", "text2", "accent1"]
    );
    let pick = |name, lighter| {
        let mut all = colors.iter();
        *all.find(|c| (c.name, c.lighter) == (name, lighter))
            .unwrap()
    };
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2);
    // As Word has them.
    let darker = pick("accent1", -25);
    assert!(near(darker.color, [0x2f, 0x54, 0x96]), "{darker:?}");
    let lighter = pick("accent1", 40);
    assert!(near(lighter.color, [0x8e, 0xaa, 0xdb]), "{lighter:?}");

    let patch = RunFormatPatch {
        theme_color: Some(darker),
        ..Default::default()
    };
    edit.apply_run_format(words(5, 10), &patch).unwrap();
    let (xml, document) = saved(&edit);
    assert!(
        xml.contains(r#"w:themeColor="accent1" w:themeShade="BF""#),
        "{xml}"
    );
    // The colour that was there is written as it was.
    assert!(
        xml.contains(r#"<w:color w:val="8EAADB" w:themeColor="accent1" w:themeTint="99"/>"#),
        "{xml}"
    );
    let again = &formats(&document)[1];
    assert_eq!(again.color, Some(darker.color));
    assert!(again.color_in_theme().is_some());

    // A plain colour takes its place, the same one too.
    let patch = RunFormatPatch {
        color: Some(Some(darker.color)),
        ..Default::default()
    };
    edit.apply_run_format(words(5, 10), &patch).unwrap();
    let (xml, document) = saved(&edit);
    assert!(!xml.contains("themeShade"), "{xml}");
    assert!(xml.contains("themeTint"), "{xml}");
    assert_eq!(formats(&document)[1].color, Some(darker.color));
    assert!(formats(&document)[1].color_in_theme().is_none());
}

#[test]
fn latin_and_arabic_text_take_a_font_and_a_size_of_their_own() {
    let run = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia" w:cs="Amiri"/><w:sz w:val="24"/><w:szCs w:val="28"/></w:rPr><w:t>words</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&docx(run)).unwrap();
    let latin = RunFormatPatch {
        font: Some("Some Font Not Here".into()),
        latin_size: Some(13.5),
        ..Default::default()
    };
    edit.apply_run_format(words(0, 5), &latin).unwrap();
    let (xml, document) = saved(&edit);
    for part in [
        r#"w:ascii="Some Font Not Here""#,
        r#"w:hAnsi="Some Font Not Here""#,
        r#"w:cs="Amiri""#,
        r#"<w:sz w:val="27"/>"#,
        r#"<w:szCs w:val="28"/>"#,
    ] {
        assert!(xml.contains(part), "{part} in {xml}")
    }
    let fonts: Vec<_> = document.fonts().iter().map(|f| f.to_string()).collect();
    assert_eq!(fonts, ["Some Font Not Here"], "no Arabic letter, no font");

    let arabic = RunFormatPatch {
        cs_font: Some("Other Font Not Here".into()),
        cs_size: Some(1638.),
        ..Default::default()
    };
    edit.apply_run_format(words(0, 5), &arabic).unwrap();
    let (xml, _) = saved(&edit);
    for part in [
        r#"w:ascii="Some Font Not Here""#,
        r#"w:cs="Other Font Not Here""#,
        r#"<w:sz w:val="27"/>"#,
        r#"<w:szCs w:val="3276"/>"#,
    ] {
        assert!(xml.contains(part), "{part} in {xml}")
    }
}

/// Arabic text with no size and font of its own is as the Latin text: it stays
/// so when only the Latin text changes.
#[test]
fn arabic_text_stays_when_only_latin_text_changes() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "one", None, false)
        .unwrap();
    let both = |font: &str, size| RunFormatPatch {
        font: Some(font.into()),
        cs_font: Some(font.into()),
        size: Some(size),
        ..Default::default()
    };
    edit.apply_run_format(words(0, 3), &both("Caladea", 20.))
        .unwrap();
    let latin = RunFormatPatch {
        font: Some("Carlito".into()),
        latin_size: Some(9.),
        ..Default::default()
    };
    edit.apply_run_format(words(0, 3), &latin).unwrap();
    let format = &formats(edit.document())[0];
    assert_eq!((&*format.font, &*format.cs_font), ("Carlito", "Caladea"));
    assert_eq!((format.size, format.cs_size), (Some(9.), Some(20.)));
}

/// Text that names no font at all gets no Arabic font from a Latin one.
#[test]
fn a_latin_font_alone_names_no_arabic_font() {
    let run = "<w:p><w:r><w:t>words</w:t></w:r></w:p>";
    let mut edit = EditSession::open(&docx(run)).unwrap();
    let latin = RunFormatPatch {
        font: Some("Georgia".into()),
        ..Default::default()
    };
    edit.apply_run_format(words(0, 5), &latin).unwrap();
    let (xml, _) = saved(&edit);
    assert!(xml.contains(r#"w:ascii="Georgia""#), "{xml}");
    assert!(!xml.contains("Noto Naskh Arabic"), "{xml}");
}

#[test]
fn the_largest_text_stays_in_a_table_cell() {
    let cell = |text| {
        format!("<w:tc><w:tcPr><w:tcW w:w=\"4500\" w:type=\"dxa\"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
    };
    let body = format!(
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"4500\"/><w:gridCol w:w=\"4500\"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl><w:p/>",
        cell("wide"),
        cell("next")
    );
    let mut edit = EditSession::open(&docx(&body)).unwrap();
    let patch = RunFormatPatch {
        size: Some(1638.),
        ..Default::default()
    };
    edit.format_cell_text((0, Some((0, 0, 0))), 0..4, &patch)
        .unwrap();
    let (xml, document) = saved(&edit);
    assert!(xml.contains(r#"<w:sz w:val="3276"/>"#), "{xml}");
    let pages = layout(&document).unwrap();
    assert!(!pages.is_empty() && pages.len() < 50, "{}", pages.len());
    let text: String = pages.iter().map(|page| page.text.as_str()).collect();
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    assert_eq!(letters, 8, "{text:?}");
}

/// The letters of this size on the first page: how many, and whether a part of
/// the highest is on the paper.
fn shown(document: &Document, size: f32) -> (usize, bool) {
    let pages = layout(document).unwrap();
    assert!(pages.len() < 4, "{size}: {} pages", pages.len());
    assert!(pages[0].text.contains("body"), "{size}: {}", pages[0].text);
    let mut letters = 0;
    let mut seen = false;
    for item in &pages[0].items {
        if let Item::Glyphs { origin, glyphs, .. } = item {
            let large = glyphs.iter().filter(|g| g.size == size).count();
            letters += large;
            // Capitals are higher than 0.6 of the size.
            let top = origin[1] - size * 0.6;
            seen |= large > 0 && origin[1] > 0. && top < pages[0].height;
        }
    }
    (letters, seen)
}
fn body() -> (Document, Paragraph) {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "body", None, false)
        .unwrap();
    let document = edit.document().clone();
    let Block::Paragraph(paragraph) = &document.blocks[0] else {
        panic!("a paragraph")
    };
    let mut large = paragraph.as_ref().clone();
    large.runs[0].text = "AB".into();
    (document, large)
}

/// A line of a header or footer that is higher than the room for them is
/// there, and so is the text of the document.
#[test]
fn large_text_in_a_header_or_footer_is_never_left_out() {
    for header in [true, false] {
        for size in [100., 144., 200., 300., 400., 700., 1638.] {
            let (mut document, mut line) = body();
            line.runs[0].format.size = Some(size);
            let lines = if size == 300. { 2 } else { 1 };
            let part = if header {
                &mut document.header
            } else {
                &mut document.footer
            };
            *part = vec![line; lines];
            let (letters, seen) = shown(&document, size);
            assert!(seen, "header {header}, {size}");
            // The largest are wider than the page, and go on under it.
            if size <= 400. {
                assert_eq!(letters, 2 * lines, "header {header}, {size}");
            }
        }
    }
    // Both at once.
    let (mut document, mut line) = body();
    line.runs[0].format.size = Some(400.);
    document.header = vec![line.clone()];
    document.footer = vec![line];
    assert_eq!(shown(&document, 400.), (4, true));
}

#[test]
fn large_text_in_a_note_is_never_left_out() {
    for size in [144., 400., 700., 1638.] {
        let (mut document, mut line) = body();
        let Block::Paragraph(paragraph) = &mut document.blocks[0] else {
            panic!("a paragraph")
        };
        let mut mark = paragraph.runs[0].clone();
        mark.text = "1".into();
        mark.format.note = Some("n".into());
        paragraph.runs.push(mark);
        line.runs[0].format.size = Some(size);
        line.format.note = Some("n".into());
        document.footnotes = vec![line];
        let (letters, seen) = shown(&document, size);
        assert!(letters > 0 && seen, "{size}: {letters}");
    }
}

/// A font, a size and a colour across paragraphs go back one by one, and come
/// again.
#[test]
fn formats_of_several_paragraphs_are_undone() {
    let body = r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia" w:cs="Amiri"/><w:color w:val="8EAADB" w:themeColor="accent1" w:themeTint="99"/><w:sz w:val="24"/></w:rPr><w:t>first</w:t></w:r></w:p><w:p><w:r><w:t>second</w:t></w:r></w:p><w:p><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>third</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&docx(body)).unwrap();
    let across = DocRange::new(DocPos::new(0, 2), DocPos::new(2, 3));
    let mut states = vec![saved(&edit).0];
    for patch in [
        RunFormatPatch {
            font: Some("Caladea".into()),
            cs_font: Some("Caladea".into()),
            ..Default::default()
        },
        RunFormatPatch {
            size: Some(33.5),
            ..Default::default()
        },
        RunFormatPatch {
            color: Some(Some([1, 2, 3])),
            ..Default::default()
        },
    ] {
        edit.apply_run_format(across, &patch).unwrap();
        let now = saved(&edit).0;
        assert_ne!(states.last(), Some(&now));
        states.push(now);
    }
    for before in states.iter().rev().skip(1) {
        assert!(edit.undo());
        assert_eq!(&saved(&edit).0, before);
    }
    assert!(!edit.undo());
    for after in &states[1..] {
        assert!(edit.redo());
        assert_eq!(&saved(&edit).0, after);
    }
}

#[test]
fn sizes_go_from_1_to_1638_and_each_piece_grows_from_its_own() {
    let run = r#"<w:p><w:r><w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr><w:t>small</w:t></w:r><w:r><w:rPr><w:sz w:val="61"/><w:szCs w:val="61"/></w:rPr><w:t>large</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&docx(run)).unwrap();
    let sizes = |edit: &EditSession| -> Vec<f32> {
        let all = formats(&saved(edit).1);
        all.iter().map(|f| f.size.unwrap()).collect()
    };
    let by = |points| RunFormatPatch {
        size_by: Some(points),
        ..Default::default()
    };
    edit.apply_run_format(words(0, 10), &by(1.)).unwrap();
    assert_eq!(sizes(&edit), [11., 31.5]);
    edit.apply_run_format(words(0, 10), &by(-20.)).unwrap();
    assert_eq!(sizes(&edit), [1., 11.5]);
    for (size, kept) in [
        (0.2, 1.),
        (1., 1.),
        (7.3, 7.5),
        (1638., 1638.),
        (4000., 1638.),
    ] {
        let patch = RunFormatPatch {
            size: Some(size),
            ..Default::default()
        };
        edit.apply_run_format(words(0, 10), &patch).unwrap();
        let all = sizes(&edit);
        assert!(all.iter().all(|size| *size == kept), "{size}: {all:?}");
        // The pages end, with letters higher than the paper too.
        let pages = layout(edit.document()).unwrap();
        assert!(!pages.is_empty() && pages.len() < 50, "{}", pages.len());
        // And no letter is left out.
        let text: String = pages.iter().map(|page| page.text.as_str()).collect();
        let letters = text.chars().filter(|c| c.is_alphabetic()).count();
        assert_eq!(letters, 10, "{size}: {text:?}");
    }
}

#[test]
fn effects_are_painted_after_arabic_shaping_and_patched_individually() {
    use nosos_core::typography::Change;
    let raw = r#"<w14:glow w14:rad="25400"  w14:custom="retained"><w14:srgbClr w14:val="1166EE"/></w14:glow>"#;
    let doc = docx(&format!(
        r#"<w:p xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:r><w:rPr>{raw}</w:rPr><w:t>سلام</w:t></w:r></w:p>"#
    ));
    let mut edit = EditSession::open(&doc).unwrap();
    let plain = parse(&docx("<w:p><w:r><w:t>سلام</w:t></w:r></w:p>")).unwrap();
    let joined = layout(&plain)
        .unwrap()
        .remove(0)
        .lines
        .remove(0)
        .line
        .glyphs;
    for change in [
        Change::Outline,
        Change::Shadow,
        Change::Reflection,
        Change::Gradient,
    ] {
        edit.apply_run_format(
            words(0, "سلام".len()),
            &RunFormatPatch {
                typography: Some(change),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let (xml, doc) = saved(&edit);
    assert!(xml.contains(raw), "{xml}");
    let pages = layout(&doc).unwrap();
    assert_eq!(pages[0].lines[0].line.glyphs, joined);
    assert!(
        pages[0]
            .items
            .iter()
            .filter(|i| matches!(i, Item::Path { .. }))
            .count()
            > 5
    );
    nosos_render::render_checked(&pages[0], 1., &false.into()).unwrap();
    edit.apply_run_format(
        words(0, "سلام".len()),
        &RunFormatPatch {
            typography: Some(Change::Clear),
            ..Default::default()
        },
    )
    .unwrap();
    let (xml, _) = saved(&edit);
    for key in ["glow", "shadow", "textFill", "reflection", "textOutline"] {
        assert!(!xml.contains(&format!("<w14:{key}")));
    }
}
#[test]
fn wordart_is_editable_native_drawing_text() {
    use nosos_core::typography::{Change, Warp};
    let mut edit = EditSession::open(&docx("<w:p><w:r><w:t>Title</w:t></w:r></w:p>")).unwrap();
    let mut shapes = Vec::new();
    for warp in [
        Warp::Arch,
        Warp::Wave,
        Warp::Inflate,
        Warp::Slant,
        Warp::Circle,
        Warp::Plain,
    ] {
        edit.apply_run_format(
            words(0, 5),
            &RunFormatPatch {
                typography: Some(Change::Warp(warp)),
                ..Default::default()
            },
        )
        .unwrap();
        let (xml, doc) = saved(&edit);
        assert!(xml.contains("a:prstTxWarp"), "{xml}");
        assert_eq!(formats(&doc)[0].art, Some(warp));
        let pages = layout(&doc).unwrap();
        let shape = pages[0]
            .items
            .iter()
            .find_map(|i| {
                if let Item::Path { commands, .. } = i {
                    Some(commands.clone())
                } else {
                    None
                }
            })
            .unwrap();
        assert!(!shapes.contains(&shape));
        shapes.push(shape);
    }
}
#[test]
fn vertical_ruby_and_emphasis_do_not_enter_the_arabic_run() {
    let ruby = r#"<w:ruby><w:rubyPr><w:rubyAlign w:val="center"/><w:hps w:val="10"/><w:hpsRaise w:val="24"/></w:rubyPr><w:rt><w:r><w:t>kan</w:t></w:r></w:rt><w:rubyBase><w:r><w:rPr><w:em w:val="circle"/></w:rPr><w:t>漢</w:t></w:r></w:rubyBase></w:ruby>"#;
    for direction in ["tbRl", "btLr", "tbRlV"] {
        let data = docx(&format!(
            r#"<w:p><w:r>{ruby}</w:r></w:p><w:p><w:r><w:t>سلام</w:t></w:r></w:p><w:sectPr><w:textDirection w:val="{direction}"/></w:sectPr>"#
        ));
        let mut edit = EditSession::open(&data).unwrap();
        let pages = layout(edit.document()).unwrap();
        let items = &pages[0].items;
        assert!(!pages[0].text.contains("kan"));
        assert!(items.iter().any(
            |i| matches!(i,Item::Glyphs{glyphs,..} if glyphs.first().is_some_and(|g|g.size==5.))
        ));
        assert!(items.iter().any(|i|matches!(i,Item::Glyphs{turn:nosos_core::table::Turn::Horizontal,glyphs,..} if glyphs.len()>1 && glyphs[0].size>5.)));
        edit.apply_run_format(
            DocRange::new(DocPos::new(1, 0), DocPos::new(1, "سلام".len())),
            &RunFormatPatch {
                bold: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(saved(&edit).0.contains(ruby));
    }
}

#[test]
fn number_styles_and_sets_survive_a_second_edit() {
    use nosos_core::typography::Change;
    let mut edit = EditSession::open(&docx("<w:p><w:r><w:t>1234</w:t></w:r></w:p>")).unwrap();
    for change in [
        Change::Ligatures(8),
        Change::OldStyle(true),
        Change::Tabular(true),
        Change::Set(17),
    ] {
        edit.apply_run_format(
            words(0, 4),
            &RunFormatPatch {
                typography: Some(change),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let (xml, doc) = saved(&edit);
    assert!(
        xml.contains("oldStyle") && xml.contains("tabular") && xml.contains("discretionary"),
        "{xml}"
    );
    assert_eq!(
        formats(&doc)[0].features,
        nosos_text::Features {
            ligatures: Some(8),
            old_style: Some(true),
            tabular: Some(true),
            sets: 1 << 16
        }
    );
}
#[test]
fn legacy_wordart_and_vertical_cells() {
    let xml = r##"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape type="#_x0000_t156"><v:textpath string="Title"/></v:shape></w:pict></w:r></w:p><w:tbl><w:tr><w:tc><w:tcPr><w:textDirection w:val="tbRlV"/></w:tcPr><w:p><w:r><w:rPr><w:em w:val="underDot"/></w:rPr><w:t>日本</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"##;
    let document = parse(&docx(xml)).unwrap();
    assert_eq!(
        formats(&document)[0].art,
        Some(nosos_core::typography::Warp::Wave)
    );
    let pages = layout(&document).unwrap();
    assert!(pages[0]
        .lines
        .iter()
        .any(|l| l.turn == nosos_core::table::Turn::Down));
}
