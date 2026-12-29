//! Theme names through edits and saving, and limits that a themed file must not reach.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{edit::*, parse, write::write_docx, Block};
use std::io::{Read, Write};
const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const OD: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const THEME: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="x"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F3864"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2></a:clrScheme><a:fontScheme name="x"><a:majorFont><a:latin typeface="Cambria"/><a:cs typeface="Tahoma"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:cs typeface="Arial"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;
const STYLES: &str = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:eastAsiaTheme="minorEastAsia" w:hAnsiTheme="minorHAnsi" w:cstheme="minorBidi"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Q"><w:name w:val="Q"/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="111111" w:themeFill="accent1" w:themeFillTint="33"/></w:pPr><w:rPr><w:color w:val="2F5496" w:themeColor="accent1" w:themeShade="BF"/><w:shd w:val="clear" w:color="auto" w:fill="FF0000" w:themeFill="accent2"/></w:rPr></w:style><w:style w:type="table" w:styleId="Grid"><w:name w:val="Grid"/><w:tblPr><w:tblStyleRowBandSize w:val="1"/></w:tblPr><w:tblStylePr w:type="firstRow"><w:rPr><w:b/><w:color w:val="FFFFFF" w:themeColor="background1"/></w:rPr><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="000001" w:themeFill="accent1"/></w:tcPr></w:tblStylePr></w:style>"#;
fn docx(body: &str) -> Vec<u8> {
    package_with_styles(body, STYLES, THEME)
}
fn package_with_styles(body: &str, styles: &str, theme: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let mut add = |n: &str, d: &str| {
        zip.start_file(n, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(d.as_bytes()).unwrap()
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
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="t" Type="{OD}/theme" Target="theme/theme1.xml"/><Relationship Id="s" Type="{OD}/styles" Target="styles.xml"/></Relationships>"#
        ),
    );
    add(
        "word/styles.xml",
        &format!("<w:styles {W}>{styles}</w:styles>"),
    );
    add("word/theme/theme1.xml", theme);
    add(
        "word/document.xml",
        &format!("<w:document {W}><w:body>{body}</w:body></w:document>"),
    );
    zip.finish().unwrap().into_inner()
}
fn part(b: &[u8], n: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(b)).unwrap();
    let mut s = String::new();
    z.by_name(n).unwrap().read_to_string(&mut s).unwrap();
    s
}
fn xml(s: &EditSession) -> String {
    part(&write_docx(s.document()).unwrap(), "word/document.xml")
}
const RPR: &str = r#"<w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:eastAsiaTheme="majorEastAsia" w:hAnsiTheme="majorHAnsi" w:cstheme="majorBidi"/><w:color w:val="8EAADB" w:themeColor="accent1" w:themeTint="99"/><w:shd w:val="pct20" w:color="FF0000" w:themeColor="accent2" w:fill="000000" w:themeFill="accent2" w:themeFillTint="33"/></w:rPr>"#;
const PPR: &str = r#"<w:pPr><w:pBdr><w:top w:val="wave" w:sz="8" w:space="4" w:color="4472C4" w:themeColor="accent1" w:themeTint="99" w:shadow="1"/><w:bar w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:pBdr><w:shd w:val="pct10" w:color="auto" w:fill="DDDDDD" w:themeFill="accent1" w:themeFillShade="BF"/></w:pPr>"#;
const TBL: &str = r#"<w:tbl><w:tblPr><w:tblStyle w:val="Grid"/><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:cnfStyle w:val="100000000000" w:firstRow="1"/></w:trPr><w:tc><w:tcPr><w:cnfStyle w:val="001000000000"/><w:tcW w:w="2000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="4472C4" w:themeFill="accent1"/></w:tcPr><w:p><w:pPr><w:cnfStyle w:val="101000000000"/></w:pPr><w:r><w:t>head</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>two</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
fn source() -> Vec<u8> {
    docx(&format!("<w:p>{PPR}<w:r>{RPR}<w:t>Some words here</w:t></w:r></w:p><w:p><w:r><w:t>plain</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val=\"Q\"/></w:pPr><w:r><w:t>quoted</w:t></w:r></w:p>{TBL}<w:p><w:r><w:t>after</w:t></w:r></w:p>"))
}
fn open() -> EditSession {
    EditSession::open(&source()).unwrap()
}
fn r(a: (usize, usize), b: (usize, usize)) -> DocRange {
    DocRange::new(DocPos::new(a.0, a.1), DocPos::new(b.0, b.1))
}
fn has(x: &str, what: &[&str]) {
    for w in what {
        assert!(x.contains(w), "LOST {w}\nIN {x}")
    }
}

#[test]
fn split_keeps_everything_twice() {
    let mut s = open();
    s.split_paragraph(DocPos::new(0, 5)).unwrap();
    let x = xml(&s);
    assert_eq!(x.matches(RPR).count(), 2, "{x}");
    assert_eq!(x.matches(&PPR[7..PPR.len() - 8]).count(), 2, "{x}");
    has(&x, &[TBL]);
}
#[test]
fn merge_plain_and_themed() {
    let mut s = open();
    s.merge_with_previous(1).unwrap();
    let x = xml(&s);
    has(&x, &[RPR, &PPR[7..PPR.len() - 8], TBL]);
    let mut s = open();
    s.merge_with_previous(2).unwrap();
    let x = xml(&s);
    has(
        &x,
        &[
            r#"w:themeColor="accent1" w:themeShade="BF""#,
            r#"w:themeFill="accent2""#,
        ],
    );
}
#[test]
fn undo_redo_restore_exactly() {
    let src = source();
    let mut s = open();
    s.split_paragraph(DocPos::new(0, 5)).unwrap();
    s.merge_with_previous(3).unwrap();
    s.apply_run_format(
        r((0, 0), (0, 4)),
        &RunFormatPatch {
            color: Some(Some([1, 2, 3])),
            font: Some("Arial".into()),
            cs_font: Some("Arial".into()),
            ..Default::default()
        },
    )
    .unwrap();
    while s.undo() {}
    assert_eq!(
        part(&write_docx(s.document()).unwrap(), "word/document.xml"),
        part(&src, "word/document.xml")
    );
}
#[test]
fn font_change_removes_theme_and_keeps_east_asian() {
    let mut s = open();
    s.apply_run_format(
        r((0, 0), (0, 4)),
        &RunFormatPatch {
            font: Some("Georgia".into()),
            cs_font: Some("Tahoma".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let x = xml(&s);
    has(
        &x,
        &[
            r#"w:eastAsiaTheme="majorEastAsia""#,
            r#"w:ascii="Georgia""#,
            r#"w:hAnsi="Georgia""#,
            RPR,
        ],
    );
    let first = &x[..x.find("<w:t").unwrap()];
    assert!(!first.contains("asciiTheme") && !first.contains("hAnsiTheme"));
}
#[test]
fn colour_change_then_same_value_and_auto() {
    for (want, text) in [
        (Some([9, 9, 9]), r#"<w:color w:val="090909"/>"#),
        (None, r#"<w:color w:val="auto"/>"#),
    ] {
        let mut s = open();
        s.apply_run_format(
            r((0, 0), (0, 15)),
            &RunFormatPatch {
                color: Some(want),
                ..Default::default()
            },
        )
        .unwrap();
        let x = xml(&s);
        has(&x, &[text, r#"w:asciiTheme="majorHAnsi""#]);
    }
    let mut s = open();
    s.apply_run_format(
        r((2, 0), (2, 6)),
        &RunFormatPatch {
            color: Some(Some([9, 9, 9])),
            font: Some("Georgia".into()),
            cs_font: Some("Georgia".into()),
            ..Default::default()
        },
    )
    .unwrap();
}
#[test]
fn cell_edit_keeps_table() {
    let mut s = open();
    let t = (0..s.block_count())
        .find(|i| matches!(&s.document().blocks[*i], Block::Table(_)))
        .unwrap();
    s.set_cell_text(t, 0, 0, "changed").unwrap();
    let x = xml(&s);
    has(
        &x,
        &[
            "w:tblLook w:val=\"04A0\" w:firstRow=\"1\"",
            "<w:cnfStyle w:val=\"100000000000\" w:firstRow=\"1\"/>",
            "<w:cnfStyle w:val=\"001000000000\"/>",
            "<w:cnfStyle w:val=\"101000000000\"/>",
            "w:themeFill=\"accent1\"",
        ],
    );
    assert!(!x.contains("FFFFFF"));
}
#[test]
fn heading_and_list_and_align() {
    let mut s = open();
    s.apply_paragraph_format(
        0,
        0,
        &ParaFormatPatch {
            align: Some("center".into()),
            rtl: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    let x = xml(&s);
    has(
        &x,
        &[RPR, "w:val=\"wave\"", "<w:bar ", "w:themeFillShade=\"BF\""],
    );
    let mut s = open();
    s.apply_paragraph_format(
        0,
        0,
        &ParaFormatPatch {
            heading: Some(2),
            ..Default::default()
        },
    )
    .unwrap();
    has(&xml(&s), &[RPR]);
}
/// The number follows a change of the theme, as the text of the item does.
#[test]
fn the_number_of_an_item_names_the_font_of_the_theme_as_its_text_does() {
    // What is said of the paragraph mark, the last in its properties.
    let mark = |s: &EditSession| {
        let x = xml(s);
        let ppr = x.split("</w:pPr>").next().unwrap().to_owned();
        ppr.rsplit_once("<w:rPr>").unwrap().1.to_owned()
    };
    let mut s = open();
    s.set_list(0, 0, "decimal").unwrap();
    let themed = [
        r#"w:asciiTheme="majorHAnsi""#,
        r#"w:hAnsiTheme="majorHAnsi""#,
        r#"w:cstheme="majorBidi""#,
    ];
    has(&mark(&s), &themed);
    assert!(!mark(&s).contains("w:ascii="), "{}", mark(&s));

    // Also after saving and opening again, and after more of an edit.
    let mut s = EditSession::open(&write_docx(s.document()).unwrap()).unwrap();
    let end = s.paragraph_text(0).unwrap().len();
    s.insert_text(DocPos::new(0, end), " more", None, false)
        .unwrap();
    has(&mark(&s), &themed);

    // A font that was chosen is named itself.
    let end = s.paragraph_text(0).unwrap().len();
    let patch = RunFormatPatch {
        font: Some("Arial".into()),
        cs_font: Some("Arial".into()),
        ..Default::default()
    };
    s.apply_run_format(r((0, 0), (0, end)), &patch).unwrap();
    has(&mark(&s), &[r#"w:ascii="Arial""#, r#"w:cs="Arial""#]);
    assert!(!mark(&s).contains("Theme="), "{}", mark(&s));
}

#[test]
fn replace_and_multiline() {
    let mut s = open();
    s.replace_selection(r((0, 5), (2, 3)), "new\nlines\nthere", None)
        .unwrap();
    let x = xml(&s);
    has(&x, &[TBL, RPR]);
    let q = parse(&write_docx(s.document()).unwrap()).unwrap();
    assert!(q.blocks.len() >= 4);
}

/// Every number in Arabic text has a font of its own, up to a limit for one
/// paragraph. Past it the text is shown without that, never left out.
#[test]
fn long_arabic_paragraph_with_numbers_is_still_shown() {
    let text: String = (0..6500)
        .map(|i| format!("كلمة {} ", i % 90 + 10))
        .collect();
    let bytes = docx(&format!("<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>"));
    let pages = nosos_core::layout(&parse(&bytes).unwrap()).unwrap();
    let shown: usize = pages.iter().map(|p| p.text.chars().count()).sum();
    assert!(shown > 40_000, "only {shown} characters shown");
}
/// The parts of a table style are read once, however many cells there are.
#[test]
fn a_large_table_style_part_is_not_read_for_every_cell() {
    let mut x = 7u64;
    let junk: String = (0..60_000)
        .map(|_| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            format!("<w:j{:x} w:val=\"{:x}\"/>", x >> 40, x >> 20)
        })
        .collect();
    let row = format!("<w:tr>{}</w:tr>", "<w:tc><w:tcPr/></w:tc>".repeat(20));
    let table = format!(
        "<w:tbl><w:tblPr><w:tblStyle w:val=\"Grid\"/></w:tblPr>{}</w:tbl>",
        row.repeat(300)
    );
    let mut bytes = std::io::Cursor::new(vec![]);
    {
        let source = docx(&table);
        let mut from = zip::ZipArchive::new(std::io::Cursor::new(source)).unwrap();
        let mut to = zip::ZipWriter::new(&mut bytes);
        for i in 0..from.len() {
            let mut f = from.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut s = String::new();
            f.read_to_string(&mut s).unwrap();
            if name == "word/styles.xml" {
                s = s.replace("</w:tblStylePr></w:style>", &format!("</w:tblStylePr><w:tblStylePr w:type=\"band1Horz\"><w:tcPr>{junk}</w:tcPr></w:tblStylePr></w:style>"))
            }
            to.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
                .unwrap();
            to.write_all(s.as_bytes()).unwrap();
        }
        to.finish().unwrap();
    }
    let start = std::time::Instant::now();
    parse(&bytes.into_inner()).unwrap();
    // The bound is for a release build. A debug build is many times slower.
    let most = if cfg!(debug_assertions) { 150 } else { 5 };
    assert!(start.elapsed().as_secs() < most, "{:?}", start.elapsed());
}

#[test]
fn design_refreshes_tables_and_runs_and_reopens_as_one_undo_step() {
    let mut s = open();
    let original = s.full_text();
    let before = xml(&s);
    let old_revision = s.revision();
    s.apply_design(2, 2, 2).unwrap();
    assert_eq!(s.full_text(), original);
    assert!(s.last_change().is_none());
    let check = |session: &EditSession| {
        let blocks = &session.document().blocks;
        let Block::Paragraph(plain) = &blocks[1] else {
            panic!()
        };
        let body = &plain.runs[0].format;
        assert_eq!(
            (&*body.font, &*body.cs_font),
            ("Georgia", "Traditional Arabic")
        );
        let Block::Paragraph(first) = &blocks[0] else {
            panic!()
        };
        assert_eq!(&*first.runs[0].format.font, "Cambria");
        let Block::Table(rows) = &blocks[3] else {
            panic!()
        };
        for cell in &rows[0] {
            assert_eq!(cell.fill, Some([0x14, 0x66, 0x57]));
        }
    };
    check(&s);
    let bytes = write_docx(s.document()).unwrap();
    check(&EditSession::open(&bytes).unwrap());
    assert_eq!(part(&bytes, "word/document.xml"), before);
    has(
        &part(&bytes, "word/theme/theme1.xml"),
        &["146657", "Traditional Arabic", "Georgia"],
    );
    has(
        &part(&bytes, "word/styles.xml"),
        &["minorBidi", "tblStylePr", "themeFillTint"],
    );
    assert!(s.undo());
    assert_eq!(s.revision(), old_revision);
    assert_eq!(
        part(&write_docx(s.document()).unwrap(), "word/theme/theme1.xml"),
        THEME
    );
    assert!(s.redo());
    check(&s);
}

#[test]
fn independent_choices_keep_other_schemes_and_explicit_formatting() {
    let mut s = open();
    s.apply_run_format(
        r((1, 0), (1, 5)),
        &RunFormatPatch {
            font: Some("Verdana".into()),
            color: Some(Some([1, 2, 3])),
            ..Default::default()
        },
    )
    .unwrap();
    s.apply_design(1, 0, 0).unwrap();
    let theme = |s: &EditSession| part(&write_docx(s.document()).unwrap(), "word/theme/theme1.xml");
    assert_eq!(theme(&s), THEME);
    s.apply_design(0, 3, 0).unwrap();
    let palette = theme(&s);
    assert!(palette.ends_with(&THEME[THEME.find("<a:fontScheme").unwrap()..]));
    s.apply_design(0, 0, 3).unwrap();
    assert!(theme(&s).starts_with(&palette[..palette.find("<a:fontScheme").unwrap()]));
    let Block::Paragraph(p) = &s.document().blocks[1] else {
        panic!()
    };
    assert_eq!(&*p.runs[0].format.font, "Verdana");
    assert_eq!(p.runs[0].format.color, Some([1, 2, 3]));
}

#[test]
fn blank_design_creates_word_parts_once_and_rolls_back() {
    for rtl in [true, false] {
        let mut s = EditSession::new_blank(rtl);
        s.insert_text(DocPos::new(0, 0), "مرحبا Hello", None, false)
            .unwrap();
        let revision = s.revision();
        assert!(s.apply_design(4, 1, 1).is_err());
        s.apply_design(0, 0, 0).unwrap();
        assert_eq!(s.revision(), revision);
        s.begin_transaction();
        s.apply_design(3, 1, 1).unwrap();
        assert!(!s.document().theme_colors.is_empty());
        s.rollback_transaction();
        assert_eq!(s.revision(), revision);
        assert!(s.document().theme_colors.is_empty());
        s.apply_design(1, 1, 1).unwrap();
        s.apply_design(3, 2, 3).unwrap();
        let bytes = write_docx(s.document()).unwrap();
        for path in ["[Content_Types].xml", "word/_rels/document.xml.rels"] {
            assert_eq!(part(&bytes, path).matches("theme/theme1.xml").count(), 1);
        }
        has(
            &part(&bytes, "word/styles.xml"),
            &["majorHAnsi", "minorBidi", "accent1"],
        );
        assert_eq!(
            EditSession::open(&bytes).unwrap().full_text(),
            "مرحبا Hello"
        );
    }
}

#[test]
fn localized_heading_and_foreign_theme_extensions_survive_repeated_edits() {
    let styles = format!(
        r#"{STYLES}<w:style w:type="paragraph" w:styleId="Titre1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/></w:pPr><w:rPr><w:i/><w:rFonts w:eastAsia="Yu Mincho"/></w:rPr></w:style>"#
    );
    let theme = THEME
        .replace(
            "</a:majorFont>",
            r#"<a:font script="Jpan" typeface="Yu Mincho"/></a:majorFont>"#,
        )
        .replace(
            "</a:themeElements>",
            r#"<a:fmtScheme name="keep"/></a:themeElements><a:extLst/>"#,
        );
    let bytes = package_with_styles(
        r#"<w:p><w:pPr><w:pStyle w:val="Titre1"/></w:pPr><w:r><w:t>عنوان</w:t></w:r></w:p>"#,
        &styles,
        &theme,
    );
    let mut s = EditSession::open(&bytes).unwrap();
    for (style, palette, size, rgb) in [(2, 2, 16., [20, 102, 87]), (3, 3, 26., [133, 56, 85])] {
        s.apply_design(style, palette, 1).unwrap();
        let Block::Paragraph(p) = &s.document().blocks[0] else {
            panic!()
        };
        let f = &p.runs[0].format;
        assert_eq!(f.color, Some(rgb));
        assert_eq!(f.size, Some(size));
        assert_eq!(&*f.cs_font, "Tahoma");
        let bytes = write_docx(s.document()).unwrap();
        has(
            &part(&bytes, "word/styles.xml"),
            &["Titre1", "keepNext", "Yu Mincho", "majorBidi", "<w:i/>"],
        );
        has(
            &part(&bytes, "word/theme/theme1.xml"),
            &[
                "Jpan",
                "Yu Mincho",
                r#"<a:fmtScheme name="keep"/>"#,
                "<a:extLst/>",
            ],
        );
        s = EditSession::open(&bytes).unwrap();
    }
}
