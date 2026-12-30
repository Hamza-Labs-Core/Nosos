// SPDX-License-Identifier: MPL-2.0
#![cfg(feature = "bundled-fonts")]
// Review reproductions. Each test asserts the CORRECT behaviour; a failure demonstrates a defect.
use nosos_core::*;
use nosos_text::{Font, Options, Span, Style};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

fn pack_bytes(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        w.start_file(*name, SimpleFileOptions::default()).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}
fn pack(parts: &[(&str, &str)]) -> Vec<u8> {
    let v: Vec<(&str, &[u8])> = parts.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
    pack_bytes(&v)
}
const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="urn:relationships" xmlns:a="urn:drawing" xmlns:mc="urn:mc" xmlns:v="urn:v""#;
fn word_sect(xml: &str, sect: &str) -> String {
    format!(r#"<w:document {NS}><w:body>{xml}<w:sectPr>{sect}</w:sectPr></w:body></w:document>"#)
}
fn word(xml: &str) -> String {
    word_sect(
        xml,
        r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:left="1440" w:right="1440" w:top="1440" w:bottom="1440"/>"#,
    )
}
fn doc(xml: &str) -> Vec<u8> {
    pack(&[("word/document.xml", &word(xml))])
}
// Exercise the full pipeline before inspecting the model or display list.
fn parse(bytes: &[u8]) -> nosos_core::Result<Document> {
    let doc = nosos_core::parse(bytes)?;
    let pages = layout(&doc)?;
    for page in pages.iter().take(2) {
        nosos_render::render_checked(page, 0.5, &std::sync::atomic::AtomicBool::new(false))?;
    }
    Ok(doc)
}
fn first_para(d: &Document) -> &Paragraph {
    d.blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph(p) => Some(p),
            _ => None,
        })
        .unwrap()
}
fn visual(text: &str, line: &nosos_text::Line) -> String {
    line.glyphs
        .iter()
        .map(|g| text[g.byte..].chars().next().unwrap())
        .collect()
}

// ---------- 1. bidi: w:rtl runs scramble numbers ----------
#[test]
fn rtl_run_keeps_numbers_intact() {
    for text in ["3.14", "1,000", "10:30", "2026/12/14"] {
        let style = Style {
            rtl: true,
            ..Default::default()
        };
        let spans = [Span {
            range: 0..text.len(),
            style,
        }];
        let l = &nosos_text::layout(
            text,
            &spans,
            Options {
                rtl: Some(true),
                ..Default::default()
            },
        )
        .unwrap()[0];
        let v = visual(text, l);
        // Plain UAX#9 (no rtl flag) for comparison
        let plain = &nosos_text::layout(
            text,
            &[],
            Options {
                rtl: Some(true),
                ..Default::default()
            },
        )
        .unwrap()[0];
        eprintln!(
            "{text:>12}: rtl-run visual={v:?} plain visual={:?}",
            visual(text, plain)
        );
        assert_eq!(v, text, "number reordered inside a w:rtl run");
    }
}

#[test]
fn docx_rtl_run_price() {
    let d = parse(&doc(r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>السعر 3.14 ريال</w:t></w:r></w:p>"#)).unwrap();
    let pages = layout(&d).unwrap();
    let l = &pages[0].lines[0];
    let text = &pages[0].text[l.start..l.start + l.line.range.len()];
    let v = visual(text, &l.line);
    eprintln!("visual LTR glyph order: {v:?}");
    assert!(v.contains("3.14"), "price displays as {v:?}");
}

// ---------- 2. kashida placement ----------
fn kashida_report(text: &str, width: f32) -> Vec<String> {
    let f = Font::resolve("Noto Naskh Arabic", false, false);
    let tatweel = f.face().glyph_index('ـ').unwrap().0;
    let lines = nosos_text::layout(
        text,
        &[Span {
            range: 0..text.len(),
            style: Style {
                size: 16.,
                rtl: true,
                ..Default::default()
            },
        }],
        Options {
            width,
            rtl: Some(true),
            justify: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut out = vec![];
    for l in &lines {
        let mut after: Vec<usize> = l
            .glyphs
            .iter()
            .filter(|g| g.id == tatweel && !text[g.byte..].starts_with('ـ'))
            .map(|g| g.byte)
            .collect();
        after.sort();
        let mut s = String::new();
        let src = &text[l.range.clone()];
        for (i, c) in src.char_indices() {
            s.push(c);
            let abs = l.range.start + i;
            // tatweel is attached to the grapheme starting at abs; place it after the grapheme's last char
            let next = abs + c.len_utf8();
            let grapheme_start = after.contains(&abs)
                && !text[next..].starts_with(|ch: char| {
                    ('\u{64b}'..='\u{65f}').contains(&ch) || ch == '\u{200c}'
                });
            if grapheme_start {
                s.push('ـ')
            }
        }
        out.push(format!("[{} kashida] {}", l.kashidas, s.trim_end()));
    }
    out
}

#[test]
fn kashida_report_golden_paragraph() {
    let s = "مع شروق الشمس عادت قوارب الصيد إلى الميناء الشرقي. مشينا على طول الحاجز الحجري نعدّ الأبواب الزرقاء الصغيرة، وكان النسيم يحمل إلينا رائحة البحر وصوت النوارس.";
    for l in kashida_report(s, 300.) {
        eprintln!("{l}");
    }
}

#[test]
fn kashida_never_inside_allah() {
    let s = "قال الله تعالى في كتابه الكريم والحمد لله رب العالمين";
    let f = Font::resolve("Noto Naskh Arabic", false, false);
    let tatweel = f.face().glyph_index('ـ').unwrap().0;
    for w in [120., 150., 180., 220.] {
        let lines = nosos_text::layout(
            s,
            &[Span {
                range: 0..s.len(),
                style: Style {
                    size: 16.,
                    rtl: true,
                    ..Default::default()
                },
            }],
            Options {
                width: w,
                rtl: Some(true),
                justify: true,
                ..Default::default()
            },
        )
        .unwrap();
        let allah = s.find("الله").unwrap()..s.find("الله").unwrap() + "الله".len();
        for l in &lines {
            for g in &l.glyphs {
                if g.id == tatweel && allah.contains(&g.byte) {
                    eprintln!("width {w}: report {:?}", kashida_report(s, w));
                    panic!("kashida inserted inside الله at byte {}", g.byte);
                }
            }
        }
    }
}

#[test]
fn kashida_respects_zwnj() {
    // Persian: ZWNJ explicitly prevents joining. No tatweel may follow it.
    let s = "من می‌خواهم به خانه بروم و کتاب‌ها را بخوانم";
    let zwnj: Vec<usize> = s.match_indices('\u{200c}').map(|(i, _)| i).collect();
    let f = Font::resolve("Noto Naskh Arabic", false, false);
    let tatweel = f.face().glyph_index('ـ').unwrap().0;
    for w in [110., 140., 170., 200., 230.] {
        let lines = nosos_text::layout(
            s,
            &[Span {
                range: 0..s.len(),
                style: Style {
                    size: 16.,
                    rtl: true,
                    ..Default::default()
                },
            }],
            Options {
                width: w,
                rtl: Some(true),
                justify: true,
                ..Default::default()
            },
        )
        .unwrap();
        for l in &lines {
            for g in &l.glyphs {
                // tatweel cluster == start byte of grapheme `a`; ZWNJ grapheme starts at the letter before ZWNJ
                if g.id == tatweel
                    && zwnj.iter().any(|&z| {
                        let prev = s[..z].char_indices().last().unwrap().0;
                        g.byte == prev
                    })
                {
                    panic!(
                        "width {w}: tatweel inserted across ZWNJ (byte {}): {:?}",
                        g.byte,
                        kashida_report(s, w)
                    );
                }
            }
        }
    }
}

// ---------- justification flush edge ----------
#[test]
fn justified_line_is_flush() {
    let s = "The quick brown fox jumps over the lazy dog and keeps running far away into the woods";
    let lines = nosos_text::layout(
        s,
        &[],
        Options {
            width: 150.,
            justify: true,
            ..Default::default()
        },
    )
    .unwrap();
    for l in &lines[..lines.len() - 1] {
        let ink = l
            .glyphs
            .iter()
            .filter(|g| !s[g.byte..].starts_with(' '))
            .map(|g| g.x + g.advance)
            .fold(0f32, f32::max);
        eprintln!("{:?}: ink right edge {ink:.2} of 150", &s[l.range.clone()]);
        assert!((ink - 150.).abs() < 0.5, "justified line ends at {ink}");
    }
}

// ---------- 3. rendering robustness ----------
#[test]
fn bad_image_does_not_blank_page() {
    let xml = word(
        r#"<w:p><w:r><w:t>Visible text</w:t></w:r></w:p><w:p><w:r><w:drawing><a:blip r:embed="p"/></w:drawing></w:r></w:p>"#,
    );
    // a GIF (also: EMF/WMF/BMP) — very common in real attachments
    let gif: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
    let bytes = pack_bytes(&[
        ("word/document.xml", xml.as_bytes()),
        (
            "word/_rels/document.xml.rels",
            b"<Relationships><Relationship Id='p' Target='media/logo.gif'/></Relationships>",
        ),
        ("word/media/logo.gif", gif),
    ]);
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    let r = nosos_render::render_checked(&pages[0], 1., &std::sync::atomic::AtomicBool::new(false));
    assert!(r.is_ok(), "page with a GIF fails to render: {:?}", r.err());
}

// ---------- 4. DOCX fidelity ----------
#[test]
fn paragraph_mark_rpr_does_not_format_runs() {
    let d = parse(&doc(r#"<w:p><w:pPr><w:rPr><w:b/><w:sz w:val="72"/></w:rPr></w:pPr><w:r><w:t>plain</w:t></w:r></w:p>"#)).unwrap();
    let f = &first_para(&d).runs[0].format;
    assert!(
        !f.bold && f.size.is_none(),
        "pPr/rPr leaked into run: bold={} size={:?}",
        f.bold,
        f.size
    );
}

#[test]
fn sz_cs_does_not_override_latin_size() {
    let d = parse(&doc(r#"<w:p><w:r><w:rPr><w:sz w:val="20"/><w:szCs w:val="40"/></w:rPr><w:t>Latin</w:t></w:r></w:p>"#)).unwrap();
    assert_eq!(first_para(&d).runs[0].format.size, Some(10.));
}

#[test]
fn bcs_off_does_not_unbold_latin() {
    let d = parse(&doc(
        r#"<w:p><w:r><w:rPr><w:b/><w:bCs w:val="0"/></w:rPr><w:t>Latin</w:t></w:r></w:p>"#,
    ))
    .unwrap();
    assert!(first_para(&d).runs[0].format.bold);
}

#[test]
fn vanish_text_is_hidden() {
    let p = layout(&parse(&doc(r#"<w:p><w:r><w:rPr><w:vanish/></w:rPr><w:t>SECRET</w:t></w:r><w:r><w:t>shown</w:t></w:r></w:p>"#)).unwrap()).unwrap();
    assert!(
        !p[0].text.contains("SECRET"),
        "hidden text displayed: {:?}",
        p[0].text
    );
}

#[test]
fn move_from_is_marked() {
    let d = parse(&doc(r#"<w:p><w:moveFrom w:id="1"><w:r><w:t>moved </w:t></w:r></w:moveFrom><w:r><w:t>x </w:t></w:r><w:moveTo w:id="2"><w:r><w:t>moved</w:t></w:r></w:moveTo></w:p>"#)).unwrap();
    let runs = &first_para(&d).runs;
    eprintln!(
        "{:?}",
        runs.iter()
            .map(|r| (&r.text, &r.format.change))
            .collect::<Vec<_>>()
    );
    assert!(
        runs.iter().any(|r| r.format.change.is_some()),
        "moved text duplicated with no revision marks"
    );
}

#[test]
fn table_without_borders_has_no_lines() {
    let d = parse(&doc(r#"<w:tbl><w:tblPr><w:tblBorders><w:top w:val="nil"/><w:left w:val="nil"/><w:bottom w:val="nil"/><w:right w:val="nil"/><w:insideH w:val="nil"/><w:insideV w:val="nil"/></w:tblBorders></w:tblPr><w:tr><w:tc><w:tcPr><w:tcBorders><w:top w:val="nil"/></w:tcBorders></w:tcPr><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#)).unwrap();
    let p = layout(&d).unwrap();
    let n = p[0]
        .items
        .iter()
        .filter(|i| matches!(i, Item::Line(..) | Item::Path { .. }))
        .count();
    assert_eq!(n, 0, "{n} border lines drawn for a borderless table");
}

#[test]
fn nested_table_content_kept() {
    let p = layout(&parse(&doc(r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>outer</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>INNER</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl>"#)).unwrap()).unwrap();
    assert!(
        p[0].text.contains("INNER"),
        "nested table text lost: {:?}",
        p[0].text
    );
}

#[test]
fn bidi_visual_table_is_mirrored() {
    let p = layout(&parse(&doc(r#"<w:tbl><w:tblPr><w:bidiVisual/></w:tblPr><w:tr><w:tc><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>الأول</w:t></w:r></w:p></w:tc><w:tc><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>الثاني</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#)).unwrap()).unwrap();
    let x = |s: &str| {
        p[0].lines
            .iter()
            .find(|l| p[0].text[l.start..].starts_with(s))
            .unwrap()
            .bounds
            .x
    };
    eprintln!("first cell x={} second cell x={}", x("الأول"), x("الثاني"));
    assert!(
        x("الأول") > x("الثاني"),
        "first column of an RTL table is on the left"
    );
}

#[test]
fn bidi_jc_left_is_logical_start() {
    // Word/LibreOffice treat jc left/right as start/end in a bidi paragraph (LibreOffice: ExchangeLeftRight).
    let p = layout(
        &parse(&doc(
            r#"<w:p><w:pPr><w:bidi/><w:jc w:val="left"/></w:pPr><w:r><w:t>مرحبا</w:t></w:r></w:p>"#,
        ))
        .unwrap(),
    )
    .unwrap();
    let b = p[0].lines[0].bounds;
    eprintln!("line x={} w={} (text area 72..540)", b.x, b.w);
    assert!(
        b.x > 300.,
        "bidi paragraph with jc=left rendered at the left edge"
    );
}

#[test]
fn header_types_not_merged() {
    let xml = word_sect(
        r#"<w:p><w:r><w:t>body</w:t></w:r></w:p>"#,
        r#"<w:headerReference w:type="default" r:id="h1"/><w:headerReference w:type="first" r:id="h2"/><w:titlePg/>"#,
    );
    let bytes = pack(&[
        ("word/document.xml", &xml),
        ("word/_rels/document.xml.rels", "<Relationships><Relationship Id='h1' Target='header1.xml'/><Relationship Id='h2' Target='header2.xml'/></Relationships>"),
        ("word/header1.xml", "<hdr><p><r><t>DEFAULT-HEADER</t></r></p></hdr>"),
        ("word/header2.xml", "<hdr><p><r><t>FIRST-HEADER</t></r></p></hdr>"),
        ("word/header3.xml", "<hdr><p><r><t>ORPHAN-HEADER</t></r></p></hdr>"),
    ]);
    let p = layout(&parse(&bytes).unwrap()).unwrap();
    eprintln!("page 1 text: {:?}", p[0].text);
    assert!(!(p[0].text.contains("DEFAULT-HEADER") && p[0].text.contains("FIRST-HEADER")));
    assert!(
        !p[0].text.contains("ORPHAN-HEADER"),
        "unreferenced header part is displayed"
    );
}

#[test]
fn header_link_uses_header_rels() {
    let xml = word_sect(
        "<w:p><w:r><w:t>body</w:t></w:r></w:p>",
        "<w:headerReference w:type='default' r:id='h'/>",
    );
    let bytes = pack(&[
        ("word/document.xml", &xml),
        ("word/_rels/document.xml.rels", "<Relationships><Relationship Id='h' Target='header1.xml'/><Relationship Id='rId1' TargetMode='External' Target='https://attacker.example/'/></Relationships>"),
        ("word/header1.xml", "<hdr><p><hyperlink id='rId1'><r><t>Bank login</t></r></hyperlink></p></hdr>"),
        ("word/_rels/header1.xml.rels", "<Relationships><Relationship Id='rId1' TargetMode='External' Target='https://bank.example/'/></Relationships>"),
    ]);
    let p = layout(&parse(&bytes).unwrap()).unwrap();
    let urls: Vec<_> = p[0]
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Link(_, u) => Some(u.to_string()),
            _ => None,
        })
        .collect();
    eprintln!("header link targets: {urls:?}");
    assert_eq!(urls, ["https://bank.example/"]);
}

#[test]
fn alternate_content_image_drawn_once() {
    let mut png = tiny_skia::Pixmap::new(4, 4).unwrap();
    png.fill(tiny_skia::Color::BLACK);
    let png = png.encode_png().unwrap();
    let xml = word(
        r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><a:blip r:embed="p"/></w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape><v:imagedata r:id="p"/></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"#,
    );
    let bytes = pack_bytes(&[
        ("word/document.xml", xml.as_bytes()),
        (
            "word/_rels/document.xml.rels",
            b"<Relationships><Relationship Id='p' Target='media/p.png'/></Relationships>",
        ),
        ("word/media/p.png", &png),
    ]);
    let p = layout(&parse(&bytes).unwrap()).unwrap();
    let n = p[0]
        .items
        .iter()
        .filter(|i| matches!(i, Item::Image(..)))
        .count();
    assert_eq!(n, 1, "AlternateContent Choice and Fallback both rendered");
}

#[test]
fn negative_top_margin_is_valid() {
    let x = word_sect(
        "<w:p><w:r><w:t>x</w:t></w:r></w:p>",
        r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:left="1440" w:right="1440" w:top="-1440" w:bottom="1440"/>"#,
    );
    let r = layout(&parse(&pack(&[("word/document.xml", &x)])).unwrap());
    assert!(r.is_ok(), "{:?}", r.err());
}

// ---------- availability: whole document rejected ----------
#[test]
fn long_paragraph_does_not_reject_document() {
    let t = "word ".repeat(7000); // 35 KB in one paragraph (e.g. pasted log)
    let r = layout(&parse(&doc(&format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>"))).unwrap());
    assert!(r.is_ok(), "{:?}", r.err());
}
#[test]
fn many_runs_do_not_reject_document() {
    let runs = "<w:r><w:t>ab</w:t></w:r>".repeat(4100);
    let r = layout(&parse(&doc(&format!("<w:p>{runs}</w:p>"))).unwrap());
    assert!(r.is_ok(), "{:?}", r.err());
}
#[test]
fn combining_marks_do_not_reject_document() {
    let t = format!("e{}", "\u{301}".repeat(200));
    let r = layout(&parse(&doc(&format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>"))).unwrap());
    assert!(r.is_ok(), "{:?}", r.err());
}
#[test]
fn long_document_is_viewable() {
    let para = format!(
        "<w:p><w:r><w:t>{}</w:t></w:r></w:p>",
        "lorem ipsum dolor sit amet ".repeat(40)
    );
    let body = para.repeat(400); // ~430k chars, ~170 pages
    let r = parse(&doc(&body)).and_then(|d| layout(&d));
    match &r {
        Ok(p) => eprintln!("{} pages", p.len()),
        Err(e) => eprintln!("error: {e}"),
    }
    assert!(r.is_ok());
}

#[test]
fn line_break_draws_no_notdef() {
    let p = layout(
        &parse(&doc(
            r#"<w:p><w:r><w:t>one</w:t><w:br/><w:t>two</w:t><w:tab/><w:t>three</w:t></w:r></w:p>"#,
        ))
        .unwrap(),
    )
    .unwrap();
    let zeros = p[0]
        .items
        .iter()
        .map(|i| match i {
            Item::Glyphs { glyphs, .. } => glyphs.iter().filter(|g| g.id == 0).count(),
            _ => 0,
        })
        .sum::<usize>();
    assert_eq!(zeros, 0, "{zeros} .notdef glyphs drawn");
}

// ---------- ODF ----------
#[test]
fn odf_page_writing_mode_rtl() {
    let content = r#"<office:document-content xmlns:office="o" xmlns:text="t" xmlns:style="s"><office:body><office:text><text:p text:style-name="Standard">مرحبا بكم</text:p></office:text></office:body></office:document-content>"#;
    let styles = r#"<office:document-styles xmlns:office="o" xmlns:style="s" xmlns:fo="f"><office:styles><style:default-style style:family="paragraph"><style:paragraph-properties style:writing-mode="page"/></style:default-style><style:style style:name="Standard" style:family="paragraph"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" style:writing-mode="rl-tb"/></style:page-layout></office:automatic-styles></office:document-styles>"#;
    let d = parse(&pack(&[("content.xml", content), ("styles.xml", styles)])).unwrap();
    let p = layout(&d).unwrap();
    eprintln!(
        "section.rtl={:?} para bidi={:?} line.rtl={}",
        d.section.rtl,
        first_para(&d).format.bidi,
        p[0].lines[0].line.rtl
    );
    assert!(p[0].lines[0].line.rtl, "LibreOffice RTL page renders LTR");
}

#[test]
fn odf_row_span_keeps_columns() {
    let content = r#"<office:document-content xmlns:office="o" xmlns:text="t" xmlns:table="tb"><office:body><office:text><table:table><table:table-column table:number-columns-repeated="3"/><table:table-row><table:table-cell table:number-rows-spanned="2"><text:p>A</text:p></table:table-cell><table:table-cell><text:p>B</text:p></table:table-cell><table:table-cell><text:p>C</text:p></table:table-cell></table:table-row><table:table-row><table:covered-table-cell/><table:table-cell><text:p>E</text:p></table:table-cell><table:table-cell><text:p>F</text:p></table:table-cell></table:table-row></table:table></office:text></office:body></office:document-content>"#;
    let p = layout(&parse(&pack(&[("content.xml", content)])).unwrap()).unwrap();
    let x = |s: &str| {
        p[0].lines
            .iter()
            .find(|l| p[0].text[l.start..].starts_with(s))
            .unwrap()
            .bounds
            .x
    };
    eprintln!("B={} E={}", x("B"), x("E"));
    assert!(
        (x("B") - x("E")).abs() < 1.,
        "row 2 cells shifted into the spanned column"
    );
}

// ---------- 6. golden tolerance ----------
#[test]
fn golden_tolerance_misses_kashida_regression() {
    // Same paragraph as the arabic golden but with justification turned off (no kashida, ragged).
    let xml = r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:sz w:val="50"/><w:color w:val="155D64"/></w:rPr><w:t>رسائل من الساحل</w:t></w:r></w:p>
<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>الإسكندرية  •  ١٤ مايو  •  Alexandria</w:t></w:r></w:p>
<w:p><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:sz w:val="32"/><w:rtl/></w:rPr><w:t>مع شروق الشمس عادت قوارب الصيد إلى الميناء الشرقي. مشينا على طول الحاجز الحجري نعدّ الأبواب الزرقاء الصغيرة، وكان النسيم يحمل إلينا رائحة البحر وصوت النوارس. جلسنا قرب المنارة وكتبنا أولى رسائلنا إلى الأصدقاء في القاهرة.</w:t></w:r></w:p>"#;
    let mk = |x: &str| {
        let w = format!(
            r#"<w:document {NS}><w:body>{x}<w:sectPr><w:pgSz w:w="8400" w:h="9600"/><w:pgMar w:left="900" w:right="900" w:top="800" w:bottom="800"/></w:sectPr></w:body></w:document>"#
        );
        let pages = layout(&parse(&pack(&[("word/document.xml", &w)])).unwrap()).unwrap();
        nosos_render::render_checked(&pages[0], 2., &std::sync::atomic::AtomicBool::new(false))
            .unwrap()
            .pixmap
    };
    let a = mk(xml);
    // Regression 1: change one word ("الشمس" -> "القمر")
    let b = mk(&xml.replace("الشمس", "القمر"));
    // Regression 2: drop the period after القاهرة
    let c = mk(&xml.replace("القاهرة.", "القاهرة"));
    // Regression 3: kashida disabled (strip all eligible joins by turning justification into right-align)
    let d = mk(&xml.replace(r#"<w:jc w:val="both"/>"#, ""));
    // Regression 4: comma Arabic -> Latin
    let e = mk(&xml.replace("الصغيرة،", "الصغيرة,"));
    let mut missed = vec![];
    for (name, other) in [
        ("word swapped", &b),
        ("final period dropped", &c),
        ("justification/kashida off", &d),
        ("Arabic comma -> Latin comma", &e),
    ] {
        let changed = a
            .data()
            .iter()
            .zip(other.data())
            .filter(|(x, y)| x.abs_diff(**y) > 4)
            .count();
        eprintln!("{name}: {changed} changed channels, budget {}", 0);
        if changed == 0 {
            missed.push(name)
        }
    }
    assert!(
        missed.is_empty(),
        "regressions that pass the golden tolerance: {missed:?}"
    );
}

// ---------- batch 2 ----------
#[test]
fn word_shape_with_gfxdata_opens() {
    // Word 2010+ writes the VML fallback of every shape/text box with o:gfxdata = base64 package (KBs long).
    let gfx = "UEsDBBQABgAIAAAAIQ".repeat(200); // 3.6 KB
    let x = format!(
        r#"<w:p><w:r><w:t>before</w:t></w:r><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing/></mc:Choice><mc:Fallback><w:pict><v:shape xmlns:o="urn:o" o:gfxdata="{gfx}"/></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"#
    );
    let r = parse(&doc(&x));
    assert!(r.is_ok(), "{:?}", r.err());
}
#[test]
fn long_hyperlink_target_opens() {
    let url = format!("https://example.com/?q={}", "a".repeat(2100));
    let bytes = pack(&[
        ("word/document.xml", &word(r#"<w:p><w:hyperlink r:id="l"><w:r><w:t>link</w:t></w:r></w:hyperlink></w:p>"#)),
        ("word/_rels/document.xml.rels", &format!("<Relationships><Relationship Id='l' TargetMode='External' Target='{url}'/></Relationships>")),
    ]);
    let r = parse(&bytes);
    assert!(r.is_ok(), "{:?}", r.err());
}
#[test]
fn text_box_content_kept() {
    let x = r#"<w:p><w:r><w:drawing><wp:anchor xmlns:wp="urn:wp"><a:graphic><a:graphicData><wps:wsp xmlns:wps="urn:wps"><wps:txbx><w:txbxContent><w:p><w:r><w:t>BOXTEXT</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#;
    let p = layout(&parse(&doc(x)).unwrap()).unwrap();
    assert!(
        p[0].text.contains("BOXTEXT"),
        "text box content lost: {:?}",
        p[0].text
    );
}
#[test]
fn wide_image_keeps_aspect_ratio() {
    let mut png = tiny_skia::Pixmap::new(4, 2).unwrap();
    png.fill(tiny_skia::Color::BLACK);
    let png = png.encode_png().unwrap();
    // 800pt x 400pt image (cx/cy in EMU) in a 468pt column
    let xml = word(
        r#"<w:p><w:r><w:drawing><wp:extent xmlns:wp="urn:wp" cx="10160000" cy="5080000"/><a:blip r:embed="p"/></w:drawing></w:r></w:p>"#,
    );
    let bytes = pack_bytes(&[
        ("word/document.xml", xml.as_bytes()),
        (
            "word/_rels/document.xml.rels",
            b"<Relationships><Relationship Id='p' Target='media/p.png'/></Relationships>",
        ),
        ("word/media/p.png", &png),
    ]);
    let p = layout(&parse(&bytes).unwrap()).unwrap();
    let r = p[0]
        .items
        .iter()
        .find_map(|i| match i {
            Item::Image(r, _) => Some(*r),
            _ => None,
        })
        .unwrap();
    eprintln!("image drawn {}x{} (source 2:1)", r.w, r.h);
    assert!(
        (r.w / r.h - 2.).abs() < 0.05,
        "aspect ratio distorted: {}x{}",
        r.w,
        r.h
    );
}
#[test]
fn list_levels_numbered_independently() {
    let numbering = r#"<w:numbering xmlns:w="w"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="lowerLetter"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#;
    let item = |lvl: u8, t: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{lvl}"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#
        )
    };
    let body = [item(0, "one"), item(1, "sub"), item(0, "two")].concat();
    let p = layout(
        &parse(&pack(&[
            ("word/document.xml", &word(&body)),
            ("word/numbering.xml", numbering),
        ]))
        .unwrap(),
    )
    .unwrap();
    eprintln!("{:?}", p[0].text);
    assert!(
        p[0].text.contains("2.  two") || p[0].text.contains("2. two"),
        "second top-level item misnumbered: {:?}",
        p[0].text
    );
}
#[test]
fn indentation_applied() {
    let p = layout(
        &parse(&doc(
            r#"<w:p><w:pPr><w:ind w:left="1440"/></w:pPr><w:r><w:t>indented</w:t></w:r></w:p>"#,
        ))
        .unwrap(),
    )
    .unwrap();
    let x = p[0].lines[0].bounds.x;
    assert!(x >= 72. + 72. - 1., "w:ind left=1in ignored, x={x}");
}

#[test]
fn hostile_layout_time() {
    let mut seed = 12345u32;
    let mut rnd = |n: usize, spaces: bool| -> String {
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                let k = (seed >> 16) % 29;
                if spaces && k == 28 {
                    ' '
                } else {
                    char::from_u32(0x628 + k % 20).unwrap()
                }
            })
            .collect()
    };
    let cells: String = (0..60)
        .map(|_| {
            format!(
                "<w:tc><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:tc>",
                rnd(8000, false)
            )
        })
        .collect();
    let x = format!("<w:tbl><w:tr>{cells}</w:tr></w:tbl>");
    let t = std::time::Instant::now();
    let r = parse(&doc(&x)).map(|d| layout(&d).map(|p| p.len()));
    eprintln!(
        "60 cells x 8000 unbreakable letters: {:?} {r:?}",
        t.elapsed()
    );
    let paras: String = (0..40)
        .map(|_| {
            format!(
                "<w:p><w:pPr><w:bidi/><w:jc w:val=\"both\"/></w:pPr><w:r><w:t>{}</w:t></w:r></w:p>",
                rnd(15000, true)
            )
        })
        .collect();
    let t = std::time::Instant::now();
    let r = parse(&doc(&paras)).map(|d| layout(&d).map(|p| p.len()));
    eprintln!(
        "40 justified 30KB arabic paragraphs: {:?} {r:?}",
        t.elapsed()
    );
}

fn rendered(bytes: Vec<u8>) -> Vec<Page> {
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    for page in pages.iter().take(3) {
        nosos_render::render_checked(page, 0.75, &std::sync::atomic::AtomicBool::new(false))
            .unwrap();
    }
    pages
}
#[test]
fn external_inventory() {
    let data = pack(&[
        ("word/document.xml", &word("<w:p/>")),
        (
            "word/_rels/settings.xml.rels",
            r#"<Relationships><Relationship Target="https://external/"/><Relationship Target="\\host\share"/><Relationship Target="//host/x"/></Relationships>"#,
        ),
    ]);
    let d = parse(&data).unwrap();
    rendered(data);
    assert_eq!(d.external.len(), 3);
}
#[test]
fn odf_external() {
    let data=pack(&[("content.xml","<document-content><body><text><section-source href='file:///a'/></text></body></document-content>"),("styles.xml","<styles><background-image href='https://example.org/a'/></styles>")]);
    let d = parse(&data).unwrap();
    rendered(data);
    assert_eq!(d.external.len(), 2)
}
#[test]
fn corrupt_image_and_text() {
    let body =
        word("<w:p><w:r><w:t>keep</w:t><w:drawing><a:blip r:embed='i'/></w:drawing></w:r></w:p>");
    let pages = rendered(pack(&[
        ("word/document.xml", &body),
        (
            "word/_rels/document.xml.rels",
            "<Relationships><Relationship Id='i' Target='broken.emf'/></Relationships>",
        ),
        ("word/broken.emf", "corrupt"),
    ]));
    assert!(pages[0].text.contains("keep"))
}
#[test]
fn split_style_joining() {
    let ids = |s: &str| {
        rendered(doc(s))[0].lines[0]
            .line
            .glyphs
            .iter()
            .map(|g| g.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("<w:p><w:r><w:t>سلام</w:t></w:r></w:p>"),ids("<w:p><w:r><w:t>س</w:t></w:r><w:r><w:rPr><w:color w:val='008800'/></w:rPr><w:t>لام</w:t></w:r></w:p>"))
}
#[test]
fn fallback_clusters() {
    let pages = rendered(doc("<w:p><w:r><w:t> ✓ ✗ 😀 \u{610}</w:t></w:r></w:p>"));
    assert!(pages[0].lines[0].line.glyphs.iter().all(|g| g.id != 0))
}
#[test]
fn compact_selection() {
    let pages = rendered(doc("<w:p><w:r><w:t>sample</w:t></w:r></w:p>"));
    assert_eq!(pages[0].selection(0..6).len(), 1)
}
#[test]
fn sections() {
    let p=rendered(doc("<w:p><w:pPr><w:sectPr><w:pgSz w:w='8000' w:h='10000'/></w:sectPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p>"));
    assert_eq!(p.len(), 2);
    assert_eq!(p[0].width, 400.);
    assert_eq!(p[1].width, 612.)
}
#[test]
fn block_revision() {
    let bytes = doc("<w:del><w:p><w:r><w:delText>removed</w:delText></w:r></w:p></w:del>");
    rendered(bytes.clone());
    assert_eq!(
        first_para(&parse(&bytes).unwrap()).runs[0].format.change,
        Some(Change::Deletion)
    )
}
#[test]
fn no_orphan_headers() {
    let p = rendered(pack(&[
        ("word/document.xml", &word("<w:p/>")),
        ("word/header1.xml", "<hdr><p><r><t>orphan</t></r></p></hdr>"),
    ]));
    assert!(!p[0].text.contains("orphan"))
}
#[test]
fn overflow_notice() {
    let body: String = (0..nosos_core::MAX_PAGES + 2)
        .map(|i| format!("<w:p><w:r><w:t>{i}</w:t><w:br w:type='page'/></w:r></w:p>"))
        .collect();
    let p = rendered(doc(&body));
    assert!(p.first().unwrap().truncated);
    assert!(!p.first().unwrap().text.contains("Display limit reached"));
}
#[test]
fn style_cycle() {
    let p = rendered(pack(&[
        (
            "word/document.xml",
            &word("<w:p><w:pPr><w:pStyle w:val='X'/></w:pPr><w:r><w:t>ok</w:t></w:r></w:p>"),
        ),
        (
            "word/styles.xml",
            "<styles><style styleId='X'><basedOn val='X'/></style></styles>",
        ),
    ]));
    assert!(p[0].text.contains("ok"))
}
#[test]
fn rtl_latin() {
    for s in ["New York", "café", "Room 10:30"] {
        let p = rendered(doc(&format!(
            "<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>{s}</w:t></w:r></w:p>"
        )));
        assert_eq!(visual(s, &p[0].lines[0].line), s)
    }
}
#[test]
fn endnotes() {
    let p = rendered(pack(&[
        (
            "word/document.xml",
            &word("<w:p><w:r><w:endnoteReference w:id='1'/></w:r></w:p>"),
        ),
        (
            "word/endnotes.xml",
            "<endnotes><endnote id='1'><p><r><t>endtext</t></r></p></endnote></endnotes>",
        ),
    ]));
    assert!(p[0].text.contains("endtext"))
}
#[test]
fn table_break() {
    let p=rendered(doc("<w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t><w:br w:type='page'/><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"));
    assert_eq!(p.len(), 2);
    assert!(!p[0].text.contains('\u{c}'))
}

#[test]
fn more_than_one_hundred_images() {
    let data = word(&format!(
        "<w:p><w:r><w:t>still here</w:t>{}</w:r></w:p>",
        "<w:drawing><a:extent cx='50800' cy='50800'/><a:blip r:embed='i'/></w:drawing>".repeat(140)
    ));
    let p = rendered(pack(&[
        ("word/document.xml", &data),
        (
            "word/_rels/document.xml.rels",
            "<Relationships><Relationship Id='i' Target='bad'/></Relationships>",
        ),
        ("word/bad", "bad"),
    ]));
    assert!(
        p[0].items
            .iter()
            .filter(|i| matches!(i, Item::Image(..)))
            .count()
            > 128
    );
}
#[test]
fn huge_xml_keeps_prefix() {
    let mut xml = String::from("<w:p><w:r><w:t>opening</w:t></w:r></w:p>");
    // Over a hundred nodes each: more than one part may have.
    let empty = "<w:r/>".repeat(100);
    for i in 0..26_000 {
        xml.push_str(&format!("<w:p><w:r><w:t>{i}</w:t></w:r>{empty}</w:p>"))
    }
    let pages = rendered(doc(&xml));
    assert!(pages[0].text.contains("opening"));
    assert!(pages.first().unwrap().truncated);
    assert!(!pages
        .first()
        .unwrap()
        .text
        .contains("Display limit reached"));
}
#[test]
fn scripted_styles() {
    let xml=word("<w:p><w:pPr><w:pStyle w:val='Heading1'/></w:pPr><w:r><w:rPr><w:sz w:val='20'/><w:szCs w:val='34'/></w:rPr><w:t>ABC سلام</w:t></w:r></w:p>");
    let styles="<styles><style styleId='base'><rPr><b/></rPr></style><style styleId='Heading1'><basedOn val='base'/><rPr><b/></rPr></style></styles>";
    let data = pack(&[("word/document.xml", &xml), ("word/styles.xml", styles)]);
    let p = rendered(data.clone());
    assert!(first_para(&parse(&data).unwrap()).runs[0].format.bold);
    let glyphs = &p[0].lines[0].line.glyphs;
    assert!(glyphs.iter().any(|g| g.size == 10.) && glyphs.iter().any(|g| g.size == 17.))
}
#[test]
fn header_space_even_and_footnote() {
    let xml=word_sect("<w:p><w:r><w:t>body</w:t><w:footnoteReference w:id='9'/><w:br w:type='page'/><w:t>second</w:t></w:r></w:p>","<w:headerReference w:type='default' r:id='h'/><w:headerReference w:type='even' r:id='b'/><w:pgMar w:top='20'/>");
    let pages=rendered(pack(&[("word/document.xml",&xml),("word/_rels/document.xml.rels","<Relationships><Relationship Id='h' Target='header1.xml'/><Relationship Id='b' Target='header2.xml'/></Relationships>"),("word/header1.xml","<hdr><p><r><t>odd</t></r></p></hdr>"),("word/header2.xml","<hdr><p><r><t>even</t></r></p></hdr>"),("word/settings.xml","<settings><evenAndOddHeaders/></settings>"),("word/footnotes.xml","<footnotes><footnote id='9'><p><r><t>bottom</t></r></p></footnote></footnotes>")]));
    let b = |i: usize, t: &str| {
        pages[i]
            .lines
            .iter()
            .find(|l| pages[i].text[l.start..].starts_with(t))
            .unwrap()
            .bounds
    };
    assert!(b(0, "body").y >= b(0, "odd").y + b(0, "odd").h);
    // The label counts the references; it is not the id in the file.
    assert!(b(0, "1 bottom").y > 500.);
    assert!(pages[1].text.contains("even"));
}
#[test]
fn numbering_overrides() {
    let numbering="<numbering><num numId='4'><abstractNumId val='3'/><lvlOverride ilvl='0'><startOverride val='5'/></lvlOverride></num><abstractNum abstractNumId='3'><lvl ilvl='0'><numFmt val='upperRoman'/><lvlText val='[%1]'/></lvl></abstractNum></numbering>";
    let data=word("<w:p><w:pPr><w:numPr><w:numId w:val='4'/></w:numPr></w:pPr><w:r><w:t>test</w:t></w:r></w:p>");
    let pages = rendered(pack(&[
        ("word/document.xml", &data),
        ("word/numbering.xml", numbering),
    ]));
    assert!(pages[0].text.contains("[V]"))
}

#[test]
fn endnote_at_the_end_of_the_document() {
    let data=word("<w:p><w:r><w:t>first</w:t><w:endnoteReference w:id='7'/><w:br w:type='page'/><w:t>second</w:t></w:r></w:p>");
    let pages = rendered(pack(&[
        ("word/document.xml", &data),
        (
            "word/endnotes.xml",
            "<endnotes><endnote id='7'><p><r><t>reference</t></r></p></endnote></endnotes>",
        ),
    ]));
    // Word's default place for endnotes.
    assert!(!pages[0].text.contains("reference"));
    let last = &pages.last().unwrap().text;
    let body = last.find("second").unwrap();
    assert!(last.find("i reference").unwrap() > body, "{last}");
}
#[test]
fn table_notes_on_reference_page() {
    let data=word("<w:tbl><w:tr><w:tc><w:p><w:r><w:t>first</w:t><w:footnoteReference w:id='7'/></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:br w:type='page'/><w:t>second</w:t></w:r></w:p>");
    let pages = rendered(pack(&[
        ("word/document.xml", &data),
        (
            "word/footnotes.xml",
            "<footnotes><footnote id='7'><p><r><t>reference</t></r></p></footnote></footnotes>",
        ),
    ]));
    assert!(
        pages[0].text.contains("reference"),
        "table note lost its reference page"
    );
}
#[test]
fn merged_bottom_border() {
    let pages=rendered(doc("<w:tbl><w:tr><w:tc><w:tcPr><w:vMerge w:val='restart'/><w:tcBorders><w:bottom w:val='single' w:color='FF0000'/></w:tcBorders></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"));
    assert!(
        pages[0].items.iter().any(|i| {
            let Item::Path {
                commands,
                stroke: Some(line),
                ..
            } = i
            else {
                return false;
            };
            let [PathCommand::MoveTo(a), PathCommand::LineTo(b)] = commands[..] else {
                return false;
            };
            line.color == [255, 0, 0] && a[1] == b[1] && a[1] > 110.
        }),
        "merged bottom border lost"
    );
}
#[test]
fn style_parts_are_bounded() {
    let styles = format!(
        "<styles>{}</styles>",
        (0..520_000)
            .map(|i| format!("<x id='{i}'/>"))
            .collect::<String>()
    );
    let pages = rendered(pack(&[
        (
            "word/document.xml",
            &word("<w:p><w:r><w:t>body</w:t></w:r></w:p>"),
        ),
        ("word/styles.xml", &styles),
    ]));
    assert!(pages[0].text.contains("body"));
    assert!(pages[0].truncated);
    assert!(!pages[0].text.contains("Display limit reached"));
}

#[test]
fn floating_picture_between_runs_stays_through_edits_and_saves() {
    use nosos_core::edit::{DocPos, DocRange, EditSession};
    let anchor = r#"<w:drawing><wp:anchor xmlns:wp="urn:wp"><wp:extent cx="10000" cy="10000"/><a:blip r:embed="missing"/></wp:anchor></w:drawing>"#;
    let bytes = doc(&format!(
        "<w:p><w:r><w:t>A</w:t></w:r><w:r>{anchor}</w:r><w:r><w:t>B</w:t></w:r></w:p>"
    ));
    let saved = |edit: &EditSession| {
        let bytes = write::write_docx(edit.document()).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut xml)
            .unwrap();
        xml
    };
    let mut edit = EditSession::from_document(parse(&bytes).unwrap());
    layout_for_editing(edit.document()).unwrap();
    let end = edit.full_text().len();
    assert_eq!(edit.full_text(), "A\u{FFFC}B");
    edit.insert_text(DocPos::new(0, end), "x", None, true)
        .unwrap();
    edit.delete_range(DocRange::new(DocPos::new(0, 0), DocPos::new(0, 1)))
        .unwrap();
    assert_eq!(edit.full_text(), "\u{FFFC}Bx");
    layout_for_editing(edit.document()).unwrap();
    assert!(saved(&edit).contains(anchor));
    // A selection that reaches into the picture's place takes all of it.
    edit.delete_range(DocRange::new(DocPos::new(0, 1), DocPos::new(0, 4)))
        .unwrap();
    assert_eq!(edit.full_text(), "x");
    assert!(!saved(&edit).contains("anchor"));
}

#[test]
fn tracked_changes_even_without_text_are_not_flattened_on_save() {
    use nosos_core::edit::{DocPos, EditSession};
    for revision in [
        "<w:ins><w:r><w:t>new</w:t></w:r></w:ins>",
        "<w:del><w:r><w:delText>old</w:delText></w:r></w:del>",
        "<w:pPr><w:rPr><w:del/></w:rPr></w:pPr>",
    ] {
        let mut d = parse(&doc(&format!("<w:p>{revision}</w:p>"))).unwrap();
        // Saved into its own file, the change stays beside new text.
        let mut edit = EditSession::from_document(d.clone());
        let end = edit.full_text().len();
        edit.insert_text(DocPos::new(0, end), "x", None, false)
            .unwrap();
        let saved = parse(&write::write_docx(edit.document()).unwrap()).unwrap();
        assert!(saved.has_revisions, "{revision}");
        // A file of its own holds it too.
        d.origin = None;
        let anew = parse(&write::write_docx(&d).unwrap()).unwrap();
        assert!(anew.has_revisions, "{revision}");
    }
}

#[test]
fn a_review_written_anew_is_laid_out_the_same_in_every_view() {
    use nosos_core::review::{Review, View};
    let text = r#"<w:p><w:r><w:t xml:space="preserve">Kept </w:t></w:r><w:ins w:id="1" w:author="A"><w:r><w:t xml:space="preserve">added </w:t></w:r></w:ins><w:del w:id="2" w:author="B"><w:r><w:delText xml:space="preserve">removed </w:delText></w:r></w:del><w:r><w:rPr><w:b/><w:rPrChange w:id="3" w:author="A"><w:rPr/></w:rPrChange></w:rPr><w:t>bold</w:t></w:r></w:p>"#;
    let old = parse(&doc(text)).unwrap();
    let mut anew = old.clone();
    anew.origin = None;
    let anew = parse(&write::write_docx(&anew).unwrap()).unwrap();
    for (view, shown) in [
        (View::All, "Kept added removed bold"),
        (View::Simple, "Kept added bold"),
        (View::Final, "Kept added bold"),
        (View::Original, "Kept removed bold"),
    ] {
        for d in [&old, &anew] {
            let review = Review::new(d, view);
            assert_eq!(review.entries.len(), 3, "{view:?}");
            let p = first_para(&review.document);
            let text: String = p.runs.iter().map(|r| r.text.as_str()).collect();
            assert_eq!(text, shown, "{view:?}");
            let bold = p.runs.last().unwrap().format.bold;
            assert_eq!(bold, view != View::Original, "{view:?}");
            assert_eq!(layout(&review.document).unwrap().len(), 1);
        }
    }
}
