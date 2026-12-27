// SPDX-License-Identifier: MPL-2.0
// These tests draw through the plain entry point, which is kept for hosts
// that do not show the result to a reader.
use nosos_core::*;
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

fn pack(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        w.start_file(*name, SimpleFileOptions::default()).unwrap();
        w.write_all(data.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}
fn word(xml: &str) -> String {
    format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="urn:relationships" xmlns:a="urn:drawing"><w:body>{xml}<w:sectPr><w:pgSz w:w="8400" w:h="9600"/><w:pgMar w:left="900" w:right="900" w:top="800" w:bottom="800"/></w:sectPr></w:body></w:document>"#
    )
}
fn doc(xml: &str) -> Vec<u8> {
    pack(&[("word/document.xml", &word(xml))])
}
fn odt(xml: &str) -> Vec<u8> {
    pack(&[(
        "content.xml",
        &format!(
            r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:text" xmlns:table="urn:table" xmlns:draw="urn:draw" xmlns:xlink="urn:xlink"><office:body><office:text>{xml}</office:text></office:body></office:document-content>"#
        ),
    )])
}
fn ensure_fonts() {
    #[cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]
    {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let registry = nosos_text::FontRegistry::default();
            let fonts =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nosos-text/fonts");
            for (name, weight, italic, file) in [
                ("Carlito", 400, false, "Carlito-Regular.ttf"),
                ("Carlito", 700, false, "Carlito-Bold.ttf"),
                ("Carlito", 400, true, "Carlito-Italic.ttf"),
                ("Carlito", 700, true, "Carlito-BoldItalic.ttf"),
                ("Noto Naskh Arabic", 400, false, "NotoNaskhArabic.ttf"),
                ("Noto Naskh Arabic", 700, false, "NotoNaskhArabic.ttf"),
            ] {
                let bytes = std::fs::read(fonts.join(file)).unwrap();
                registry.register(name, weight, italic, &bytes, 0).unwrap();
            }
        });
    }
}
fn golden(name: &str, bytes: Vec<u8>) {
    ensure_fonts();
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    let pix =
        nosos_render::render_checked(&pages[0], 2., &std::sync::atomic::AtomicBool::new(false))
            .unwrap()
            .pixmap;
    let path = format!("{}/../docs/{name}.png", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        pix.save_png(&path).unwrap();
    }
    let old = image::open(path).unwrap().into_rgba8();
    assert_eq!(old.dimensions(), (pix.width(), pix.height()));
    let changed = pix
        .data()
        .iter()
        .zip(old.as_raw())
        .filter(|(a, b)| a.abs_diff(**b) > 4)
        .count();
    assert!(changed == 0, "{changed} changed channels");
}
#[test]
fn english() {
    golden(
        "english",
        doc(
            r#"<w:p><w:r><w:rPr><w:sz w:val="48"/><w:b/><w:color w:val="155D64"/></w:rPr><w:t>Letters from the coast</w:t></w:r></w:p>
<w:p><w:r><w:rPr><w:i/></w:rPr><w:t>Field notes   /   Alexandria, 14 May</w:t></w:r></w:p>
<w:p><w:r><w:t>At sunrise the fishing boats returned to the eastern harbour. We walked along the breakwater, counting the little blue doors of the boat sheds.</w:t></w:r></w:p>
<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Observations</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:tcPr><w:shd w:fill="D4EDE9"/></w:tcPr><w:p><w:r><w:t>Location</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Eastern harbour</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>Wind</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Northwest</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        ),
    )
}
#[test]
fn arabic() {
    golden(
        "arabic",
        doc(
            r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:sz w:val="50"/><w:color w:val="155D64"/></w:rPr><w:t>رسائل من الساحل</w:t></w:r></w:p>
<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>الإسكندرية  •  ١٤ مايو  •  Alexandria</w:t></w:r></w:p>
<w:p><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:sz w:val="32"/><w:rtl/></w:rPr><w:t>مع شروق الشمس عادت قوارب الصيد إلى الميناء الشرقي. مشينا على طول الحاجز الحجري نعدّ الأبواب الزرقاء الصغيرة، وكان النسيم يحمل إلينا رائحة البحر وصوت النوارس. جلسنا قرب المنارة وكتبنا أولى رسائلنا إلى الأصدقاء في القاهرة.</w:t></w:r></w:p>"#,
        ),
    )
}
#[test]
fn mixed_break() {
    ensure_fonts();
    let p = layout(
        &parse(&doc(
            "<w:p><w:r><w:t>hello مرحبا</w:t><w:br w:type=\"page\"/><w:t>world</w:t></w:r></w:p>",
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(p.len(), 2);
    assert!(p[0].text.contains("hello مرحبا"));
    assert!(p[1].text.contains("world"))
}
#[test]
fn odf_list_table_image() {
    ensure_fonts();
    let d=parse(&odt(r#"<text:list><text:list-item><text:p>أهلا</text:p></text:list-item></text:list><table:table><table:table-row><table:table-cell><text:p>cell</text:p></table:table-cell></table:table-row></table:table><text:p><draw:image xlink:href="https://invalid.example/p"/></text:p>"#)).unwrap();
    assert_eq!(d.external.len(), 1);
    let p = layout(&d).unwrap();
    assert!(p[0].text.contains("•"));
    assert!(p[0].text.contains("cell"));
    assert!(p[0].items.iter().any(|i| matches!(i, Item::Image(_, None))))
}
#[test]
fn damaged() {
    let data = doc("<w:p/>");
    for i in 0..data.len() {
        assert!(parse(&data[..i]).is_err());
        let mut bad = data.clone();
        bad[i] ^= 255;
        let _ = parse(&bad);
    }
}
#[test]
fn forbidden() {
    for path in ["../escape", "a\\b", "/root", "C:/path"] {
        assert!(parse(&pack(&[("word/document.xml", &word("")), (path, "x")])).is_err())
    }
    assert!(parse(&doc(&format!(
        "{}{}",
        "<w:p>".repeat(150),
        "</w:p>".repeat(150)
    )))
    .is_err());
    assert!(parse(&pack(&[(
        "content.xml",
        "<!DOCTYPE document-content [<!ENTITY a 'b'>]><document-content><body><text><p>&a;</p></text></body></document-content>"
    )]))
    .is_err());
}

#[test]
fn inheritance_review_and_links() {
    ensure_fonts();
    let xml = word(
        r#"<w:p><w:pPr><w:pStyle w:val="leaf"/></w:pPr><w:hyperlink r:id="a"><w:r><w:t>link</w:t></w:r></w:hyperlink><w:del><w:r><w:delText>old</w:delText></w:r></w:del><w:ins><w:r><w:t>new</w:t></w:r></w:ins></w:p><w:p><w:r><w:drawing><a:blip r:link="b"/></w:drawing><w:drawing><a:blip r:embed="bad"/></w:drawing></w:r></w:p>"#,
    );
    let bytes = pack(&[
        (
            "word/document.xml",
            &xml.replace(
                "<w:sectPr>",
                "<w:sectPr><w:footerReference w:type='default' r:id='f'/>",
            ),
        ),
        (
            "word/styles.xml",
            r#"<styles><style styleId="base"><rPr><b/></rPr></style><style styleId="leaf"><basedOn val="base"/><rPr><i/></rPr></style></styles>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<Relationships><Relationship Id="f" Target="footer1.xml"/><Relationship Id="bad" Target="media/image.png"/><Relationship Id="a" TargetMode="External" Target="https://example.org"/><Relationship Id="b" TargetMode="External" Target="media/image.png"/></Relationships>"#,
        ),
        ("word/media/image.png", "invalid"),
        (
            "word/comments.xml",
            "<comments><comment id='2'><p><r><t>review</t></r></p></comment></comments>",
        ),
        ("word/footer1.xml", "<ftr><p><r><t>Footer</t></r></p></ftr>"),
        (
            "word/footnotes.xml",
            "<footnotes><footnote id='1'><p><r><t>note</t></r></p></footnote></footnotes>",
        ),
    ]);
    let d = parse(&bytes).unwrap();
    assert_eq!(d.external.len(), 2);
    assert_eq!(d.comments.len(), 1);
    let Block::Paragraph(p) = &d.blocks[0] else {
        panic!()
    };
    assert!(p.runs[0].format.bold && p.runs[0].format.italic);
    assert_eq!(p.runs[1].format.change, Some(Change::Deletion));
    assert_eq!(p.runs[2].format.change, Some(Change::Insertion));
    let pages = layout(&d).unwrap();
    let pg = &pages[0];
    nosos_render::render_checked(pg, 1., &std::sync::atomic::AtomicBool::new(false)).unwrap();
    for s in ["review", "Footer", "note"] {
        assert!(pg.text.contains(s))
    }
    assert!(pg.items.iter().any(|i| matches!(i, Item::Image(_, None))));
    assert!(pg.items.iter().any(
        |i| matches!(i,Item::Link(r,_) if pg.link(r.x+1.,r.y+1.)==Some("https://example.org"))
    ));
}
#[test]
fn merged_paginated_table() {
    ensure_fonts();
    let row="<w:tr><w:tc><w:tcPr><w:gridSpan w:val='2'/></w:tcPr><w:p><w:r><w:t>data</w:t></w:r></w:p></w:tc></w:tr>";
    let d = parse(&doc(&format!("<w:tbl>{}</w:tbl>", row.repeat(50)))).unwrap();
    let Block::Table(rows) = &d.blocks[0] else {
        panic!()
    };
    assert_eq!(rows[0][0].span, 2);
    let pages = layout(&d).unwrap();
    assert!(pages.len() > 1);
    assert_eq!(
        pages
            .iter()
            .map(|p| p.text.matches("data").count())
            .sum::<usize>(),
        50
    );
}
#[test]
fn inline_png() {
    ensure_fonts();
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    w.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    w.write_all(
        word(r#"<w:p><w:r><w:drawing><a:blip r:embed="p"/></w:drawing></w:r></w:p>"#).as_bytes(),
    )
    .unwrap();
    w.start_file("word/_rels/document.xml.rels", SimpleFileOptions::default())
        .unwrap();
    w.write_all(b"<Relationships><Relationship Id='p' Target='media/p.png'/></Relationships>")
        .unwrap();
    w.start_file("word/media/p.png", SimpleFileOptions::default())
        .unwrap();
    let mut png = tiny_skia::Pixmap::new(4, 4).unwrap();
    png.fill(tiny_skia::Color::BLACK);
    w.write_all(&png.encode_png().unwrap()).unwrap();
    let d = parse(&w.finish().unwrap().into_inner()).unwrap();
    let pages = layout(&d).unwrap();
    let map =
        nosos_render::render_checked(&pages[0], 1., &std::sync::atomic::AtomicBool::new(false))
            .unwrap()
            .pixmap;
    assert_eq!(map.pixel(50, 45).unwrap().red(), 0);
}
#[test]
fn zip_limits() {
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    w.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    w.write_all(word("<w:p/>").as_bytes()).unwrap();
    w.add_symlink(
        "word/link",
        "word/document.xml",
        SimpleFileOptions::default(),
    )
    .unwrap();
    assert!(parse(&w.finish().unwrap().into_inner()).is_err());
    assert!(parse(&pack(&[
        ("word/document.xml", &word("")),
        ("large", &"a".repeat(1 << 20))
    ]))
    .is_err());
    let deep = format!("{}{}", "<w:p>".repeat(90), "</w:p>".repeat(90));
    assert!(parse(&doc(&deep)).is_err());
}
#[test]
fn odt_styles_and_breaks() {
    ensure_fonts();
    let data=pack(&[("content.xml",r#"<document-content><automatic-styles><style name="P" parent-style-name="Base"><paragraph-properties break-before="page" writing-mode="rl-tb"/></style></automatic-styles><body><text><p>page one</p><p style-name="P">نصوص</p></text></body></document-content>"#),("styles.xml","<styles><style name='Base'><text-properties font-weight='bold' font-size='16pt'/></style></styles>")]);
    let d = parse(&data).unwrap();
    let Block::Paragraph(p) = &d.blocks[1] else {
        panic!()
    };
    assert!(p.format.bold);
    assert_eq!(p.format.size, Some(16.));
    assert_eq!(layout(&d).unwrap().len(), 2)
}
#[test]
fn odf_revision_markers() {
    ensure_fonts();
    let d=parse(&odt(r#"<text:tracked-changes><text:changed-region text:id="d"><text:deletion><text:p>old</text:p></text:deletion></text:changed-region><text:changed-region text:id="i"><text:insertion/></text:changed-region></text:tracked-changes><text:p><text:change text:change-id="d"/><text:change-start text:change-id="i"/>new<text:change-end text:change-id="i"/></text:p>"#)).unwrap();
    let Block::Paragraph(p) = &d.blocks[0] else {
        panic!()
    };
    assert_eq!(p.runs[0].format.change, Some(Change::Deletion));
    assert_eq!(p.runs[1].format.change, Some(Change::Insertion));
    assert_eq!(layout(&d).unwrap()[0].text.trim(), "oldnew");
}

#[test]
fn kept_rows_move_whole_unless_taller_than_a_page() {
    ensure_fonts();
    let line = "<w:p><w:r><w:t>kept</w:t></w:r></w:p>";
    for count in [10, 100] {
        let body = format!(
            r#"<w:tbl><w:tr><w:trPr><w:trHeight w:val="6800" w:hRule="exact"/></w:trPr><w:tc><w:p/></w:tc></w:tr><w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
            line.repeat(count)
        );
        let pages = layout(&parse(&doc(&body)).unwrap()).unwrap();
        if count == 10 {
            assert_eq!(pages[1].text.matches("kept").count(), 10);
        }
        assert_eq!(
            pages
                .iter()
                .map(|p| p.text.matches("kept").count())
                .sum::<usize>(),
            count
        );
    }
}
