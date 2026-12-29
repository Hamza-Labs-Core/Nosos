// SPDX-License-Identifier: MPL-2.0
#![cfg(feature = "bundled-fonts")]
// Re-review adversarial reproductions. Each asserts the CORRECT behaviour.
use nosos_core::*;
use nosos_text::{Font, Options, Span, Style};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

fn pack_bytes(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        w.start_file(
            *name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}
fn pack(parts: &[(&str, &str)]) -> Vec<u8> {
    let v: Vec<(&str, &[u8])> = parts.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
    pack_bytes(&v)
}
const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="urn:relationships" xmlns:a="urn:drawing" xmlns:wp="urn:wp" xmlns:mc="urn:mc" xmlns:v="urn:v""#;
fn word_sect(xml: &str, sect: &str) -> String {
    format!(r#"<w:document {NS}><w:body>{xml}<w:sectPr>{sect}</w:sectPr></w:body></w:document>"#)
}
const SECT: &str = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:left="1440" w:right="1440" w:top="1440" w:bottom="1440"/>"#;
fn doc(xml: &str) -> Vec<u8> {
    pack(&[("word/document.xml", &word_sect(xml, SECT))])
}
fn all_text(p: &[Page]) -> String {
    p.iter().map(|p| p.text.as_str()).collect()
}
fn visual(text: &str, line: &nosos_text::Line) -> String {
    line.glyphs
        .iter()
        .map(|g| text[g.byte..].chars().next().unwrap())
        .collect()
}
fn lay(text: &str, spans: &[(std::ops::Range<usize>, bool)], rtl: Option<bool>) -> String {
    let spans: Vec<_> = spans
        .iter()
        .map(|(r, rtl)| Span {
            range: r.clone(),
            style: Style {
                rtl: *rtl,
                ..Default::default()
            },
        })
        .collect();
    let l = &nosos_text::layout(
        text,
        &spans,
        Options {
            rtl,
            width: 2000.,
            ..Default::default()
        },
    )
    .unwrap()[0];
    visual(text, l)
}

// A1: w:rtl isolates reorder Arabic words when a non-rtl neutral run sits between rtl runs.
#[test]
fn a1_rtl_runs_split_by_plain_space_keep_word_order() {
    let a = "أحمد";
    let b = "علي";
    let text = format!("Name: {a} {b}");
    let s1 = 6..6 + a.len();
    let s2 = s1.end..s1.end + 1;
    let s3 = s2.end..text.len();
    let with_rtl = lay(
        &text,
        &[
            (0..6, false),
            (s1.clone(), true),
            (s2.clone(), false),
            (s3.clone(), true),
        ],
        Some(false),
    );
    let plain = lay(
        &text,
        &[(0..6, false), (s1, false), (s2, false), (s3, false)],
        Some(false),
    );
    eprintln!("with w:rtl runs: {with_rtl:?}\nplain UAX#9:     {plain:?}");
    assert_eq!(
        with_rtl, plain,
        "w:rtl isolation changed the order of the Arabic words"
    );
}

// A1b: numbers / times / percentages / negatives in rtl runs vs plain UAX#9 in an RTL paragraph
#[test]
fn a1b_rtl_run_numeric_variants() {
    let mut bad = vec![];
    for t in [
        "الساعة 10:30 صباحا",
        "بتاريخ 14/12/2026 م",
        "نسبة 50% من",
        "درجة -5 تحت",
        "هاتف +966 50 123 4567",
        "عدد 1,234.56 ريال",
        "نظام Windows 11 Pro جديد",
        "الفقرة (3) أعلاه",
    ] {
        let r = lay(t, &[(0..t.len(), true)], Some(true));
        let p = lay(t, &[(0..t.len(), false)], Some(true));
        eprintln!("{t:?}\n  rtl-run: {r:?}\n  plain:   {p:?}");
        if r != p {
            bad.push(t)
        }
    }
    assert!(bad.is_empty(), "differs from UAX#9: {bad:?}");
}

// A2: toggle properties must not toggle along a basedOn chain (child overrides parent).
#[test]
fn a2_based_on_chain_does_not_toggle_bold() {
    let styles = r#"<w:styles xmlns:w="w"><w:style w:type="paragraph" w:styleId="Base"><w:rPr><w:b/><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Derived"><w:basedOn w:val="Base"/><w:rPr><w:b/><w:i/></w:rPr></w:style></w:styles>"#;
    let bytes = pack(&[
        (
            "word/document.xml",
            &word_sect(
                r#"<w:p><w:pPr><w:pStyle w:val="Derived"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
                SECT,
            ),
        ),
        ("word/styles.xml", styles),
    ]);
    let d = parse(&bytes).unwrap();
    let Block::Paragraph(p) = &d.blocks[0] else {
        panic!()
    };
    let f = &p.runs[0].format;
    eprintln!("bold={} italic={}", f.bold, f.italic);
    assert!(
        f.bold && f.italic,
        "style based on a bold style that also sets bold renders NOT bold"
    );
}

// A3: full-page letterhead image anchored in the header (very common) must not blank the document.
#[test]
fn a3_letterhead_header_image_keeps_body() {
    let mut png = tiny_skia::Pixmap::new(4, 4).unwrap();
    png.fill(tiny_skia::Color::BLACK);
    let png = png.encode_png().unwrap();
    let body = word_sect(
        "<w:p><w:r><w:t>BODY-TEXT</w:t></w:r></w:p>",
        &format!("<w:headerReference w:type='default' r:id='h'/>{SECT}"),
    );
    let header = r#"<w:hdr xmlns:w="w" xmlns:wp="wp" xmlns:a="a" xmlns:r="r"><w:p><w:r><w:drawing><wp:anchor behindDoc="1"><wp:extent cx="7772400" cy="10058400"/><a:blip r:embed="img"/></wp:anchor></w:drawing></w:r></w:p></w:hdr>"#;
    let bytes = pack_bytes(&[
        ("word/document.xml", body.as_bytes()),
        (
            "word/_rels/document.xml.rels",
            b"<Relationships><Relationship Id='h' Target='header1.xml'/></Relationships>",
        ),
        ("word/header1.xml", header.as_bytes()),
        (
            "word/_rels/header1.xml.rels",
            b"<Relationships><Relationship Id='img' Target='media/bg.png'/></Relationships>",
        ),
        ("word/media/bg.png", &png),
    ]);
    let d = nosos_core::parse(&bytes).unwrap();
    let pages = layout(&d).unwrap();
    let t = all_text(&pages);
    assert!(matches!(pages[0].items.first(),Some(Item::Image(r,Some(_))) if r.y==0. && r.h==792.));
    assert_eq!(pages[0].lines[0].bounds.y, 72.);
    nosos_render::render_checked(&pages[0], 0.5, &std::sync::atomic::AtomicBool::new(false))
        .unwrap();
    assert!(
        t.contains("BODY-TEXT"),
        "body lost behind a letterhead header"
    );
}

// A4: the 96k XML event cap truncates ordinary mid-sized Word documents.
#[test]
fn a4_typical_word_markup_40_pages_not_truncated() {
    let run = |t: &str| {
        format!(
            r#"<w:r w:rsidRPr="00A1B2C3"><w:rPr><w:rFonts w:hint="cs"/><w:rtl/><w:lang w:bidi="ar-SA"/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#
        )
    };
    let mut body = String::new();
    let n = 1500;
    for i in 0..n {
        body.push_str(r#"<w:p w:rsidR="00A1B2C3" w:rsidRDefault="00A1B2C3"><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr>"#);
        for w in ["هذه ", "فقرة ", "عادية ", "من ", "تقرير ", "سنوي "] {
            body.push_str(&run(w));
            body.push_str(r#"<w:proofErr w:type="gramStart"/>"#);
        }
        body.push_str(&run(&format!("رقم {i}")));
        body.push_str("</w:p>");
    }
    let d = nosos_core::parse(&doc(&body)).unwrap();
    let pages = layout(&d).unwrap();
    let t = all_text(&pages);
    let kept = (0..n)
        .rev()
        .find(|i| t.contains(&format!("رقم {i}\n")))
        .unwrap_or(0);
    eprintln!(
        "xml bytes={} pages={} truncated={} last paragraph kept={kept} of {n}; last page tail={:?}",
        body.len(),
        pages.len(),
        d.truncated,
        pages
            .last()
            .unwrap()
            .text
            .chars()
            .rev()
            .take(40)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>()
    );
    assert!(
        !d.truncated && t.contains(&format!("رقم {}", n - 1)),
        "document of {} pages truncated",
        pages.len()
    );
}

// A5: one oversized grapheme (zalgo) truncates everything after it.
#[test]
fn a5_one_bad_paragraph_drops_rest_of_document() {
    let zalgo = format!("e{}", "\u{301}".repeat(600)); // 1201-byte grapheme
    let body = format!("<w:p><w:r><w:t>BEFORE</w:t></w:r></w:p><w:p><w:r><w:t>{zalgo}</w:t></w:r></w:p><w:p><w:r><w:t>AFTER-CONTENT</w:t></w:r></w:p>");
    let d = nosos_core::parse(&doc(&body)).unwrap();
    let pages = layout(&d).unwrap();
    let t = all_text(&pages);
    eprintln!(
        "text={:?}",
        t.chars().filter(|c| *c != '\u{301}').collect::<String>()
    );
    assert!(
        t.contains("AFTER-CONTENT"),
        "content after one bad paragraph was dropped"
    );
}
#[test]
fn a5b_one_long_paragraph_drops_rest_of_document() {
    let long: String = (0..140_000u32)
        .map(|i| char::from(b'a' + ((i.wrapping_mul(2654435761) >> 7) % 26) as u8))
        .collect();
    let body = format!(
        "<w:p><w:r><w:t>{long}</w:t></w:r></w:p><w:p><w:r><w:t>AFTER-CONTENT</w:t></w:r></w:p>"
    );
    let d = nosos_core::parse(&doc(&body)).unwrap();
    let pages = layout(&d).unwrap();
    let t = all_text(&pages);
    eprintln!("pages={} len={}", pages.len(), t.len());
    assert!(
        t.contains("AFTER-CONTENT"),
        "content after one long paragraph was dropped"
    );
}

// A6: external references that evade doc.external
#[test]
fn a6_uppercase_rels_extension_hides_attached_template() {
    let bytes = pack(&[
        (
            "word/document.xml",
            &word_sect("<w:p><w:r><w:t>x</w:t></w:r></w:p>", SECT),
        ),
        (
            "word/settings.xml",
            r#"<w:settings xmlns:w="w" xmlns:r="r"><w:attachedTemplate r:id="rId1"/></w:settings>"#,
        ),
        (
            "word/_rels/settings.xml.RELS",
            r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/attachedTemplate" Target="file://example.test/share/t.dotm" TargetMode="External"/></Relationships>"#,
        ),
    ]);
    let d = nosos_core::parse(&bytes).unwrap();
    eprintln!("external={:?}", d.external);
    assert!(!d.external.is_empty(), "external template not reported");
}
#[test]
fn a6b_includepicture_field_not_reported() {
    let body = r#"<w:p><w:fldSimple w:instr=' INCLUDEPICTURE "http://example.test/p.png" \d '><w:r><w:t>img</w:t></w:r></w:fldSimple></w:p><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> INCLUDETEXT "\\\\example.test\\share\\x.docx" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    let d = nosos_core::parse(&doc(body)).unwrap();
    eprintln!("external={:?}", d.external);
    assert!(
        !d.external.is_empty(),
        "field-based external fetch not reported"
    );
}

// A7: header rels rId collision, plus a footnote hyperlink with no footnote rels must not borrow other rels.
#[test]
fn a7_header_and_footnote_rels_isolated() {
    let xml = word_sect(
        r#"<w:p><w:hyperlink r:id="rId1"><w:r><w:t>Body</w:t></w:r></w:hyperlink><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#,
        &format!("<w:headerReference w:type='default' r:id='h'/>{SECT}"),
    );
    let bytes = pack(&[
        ("word/document.xml", &xml),
        ("word/_rels/document.xml.rels", "<Relationships><Relationship Id='h' Target='header1.xml'/><Relationship Id='rId1' TargetMode='External' Target='https://body.example.test/'/></Relationships>"),
        ("word/header1.xml", "<w:hdr xmlns:w='w' xmlns:r='r'><w:p><w:hyperlink r:id='rId1'><w:r><w:t>Hdr</w:t></w:r></w:hyperlink></w:p></w:hdr>"),
        ("word/_rels/header1.xml.rels", "<Relationships><Relationship Id='rId1' TargetMode='External' Target='https://header.example.test/'/></Relationships>"),
        ("word/footnotes.xml", "<w:footnotes xmlns:w='w' xmlns:r='r'><w:footnote w:id='2'><w:p><w:hyperlink r:id='h'><w:r><w:t>Note</w:t></w:r></w:hyperlink></w:p></w:footnote></w:footnotes>"),
    ]);
    let d = nosos_core::parse(&bytes).unwrap();
    let pages = layout(&d).unwrap();
    let mut urls: Vec<_> = pages[0]
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Link(_, u) => Some(u.to_string()),
            _ => None,
        })
        .collect();
    urls.sort();
    urls.dedup();
    eprintln!("links={urls:?}");
    assert_eq!(
        urls,
        ["https://body.example.test/", "https://header.example.test/"]
    );
}

// A8: kashida checks
fn tatweels(text: &str, width: f32, lang: Option<&'static str>) -> Vec<(usize, String)> {
    let f = Font::resolve("Noto Naskh Arabic", false, false);
    let tatweel = f.face().glyph_index('ـ').unwrap().0;
    let mut out = vec![];
    for l in nosos_text::layout(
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
            language: lang,
            ..Default::default()
        },
    )
    .unwrap()
    {
        for g in &l.glyphs {
            if g.id == tatweel && !text[g.byte..].starts_with('ـ') {
                let ctx: String = text[g.byte..].chars().take(3).collect();
                out.push((g.byte, ctx))
            }
        }
    }
    out
}
#[test]
fn a8_kashida_variants() {
    let mut bad = vec![];
    // ٱلله with wasla, Allah ligature, Allah with harakat and superscript alef
    for (s, forbidden) in [
        ("قال اللہ ثم للہ الحمد في كل وقت وحين", "للہ"),
        ("قال ٱللَّهُ تعالى في كتابه الكريم بسم ٱلله الرحمن", "ٱلل"),
        ("والحمد ﷲ رب العالمين والصلاة والسلام على رسوله الكريم", "ﷲ"),
        ("بِسْمِ اللّٰهِ الرَّحْمٰنِ الرَّحِيْمِ والحمد للّٰه رب العالمين", "للّٰه"),
    ] {
        for w in [120., 150., 180., 220., 260.] {
            for (b, ctx) in tatweels(s, w, None) {
                // Compare the actual source word, including combining marks.
                // Fixed byte padding can extend into the next Arabic word.
                let start = s[..b].rfind(' ').map_or(0, |at| at + 1);
                let word = s[start..].split_whitespace().next().unwrap();
                if word.contains(forbidden) {
                    bad.push(format!("{w}: tatweel in Allah at {b} ({ctx})"))
                }
            }
        }
    }
    // lam + alef wasla must not be separated
    let s = "فاستمع ٱلقول وٱلعمل في ٱلأرض وٱلسماء حين يلٱ يلٲ يلٳ ونسير برفق في الطريق";
    for w in [100., 130., 160., 200.] {
        for (_b, ctx) in tatweels(s, w, None) {
            if ctx.starts_with('ل') && ctx.chars().nth(1).is_some_and(|c| "اأإآٱٲٳ".contains(c))
            {
                bad.push(format!("{w}: lam-alef split ({ctx})"))
            }
        }
    }
    // Persian ZWNJ & Urdu
    for (s, lang) in [
        (
            "من می‌خواهم به خانه بروم و کتاب‌ها را بخوانم و نامه‌ها را بنویسم",
            Some("fa"),
        ),
        (
            "یہ ایک مثال ہے کہ اردو متن میں کشیدہ نہیں ہونا چاہیے",
            Some("ur"),
        ),
    ] {
        for w in [110., 140., 170., 200.] {
            for (b, ctx) in tatweels(s, w, lang) {
                if ctx.contains('\u{200c}') {
                    bad.push(format!(
                        "{lang:?} {w}: tatweel next to ZWNJ at {b} ({ctx:?})"
                    ))
                }
                if lang == Some("ur") {
                    bad.push(format!("urdu {w}: tatweel at {b} ({ctx:?})"))
                }
            }
        }
    }
    eprintln!("{bad:#?}");
    assert!(bad.is_empty());
}

// A9: caret API round-trip on mixed bidi text.
#[test]
fn a9_visual_step_round_trip() {
    let text = "abc أبجد 123 def";
    let l = &nosos_text::layout(
        text,
        &[],
        Options {
            width: 2000.,
            rtl: Some(false),
            ..Default::default()
        },
    )
    .unwrap()[0];
    let mut failures = vec![];
    for c in &l.carets {
        if let Some(r) = l.visual_step(*c, true) {
            match l.visual_step(r, false) {
                Some(b) if b.x == c.x => {}
                other => failures.push(format!(
                    "{:?} -> {:?} -> {:?}",
                    (c.byte, c.affinity, c.x),
                    (r.byte, r.affinity, r.x),
                    other.map(|b| (b.byte, b.affinity, b.x))
                )),
            }
        }
    }
    // every hit at caret x returns a caret at that x
    for c in &l.carets {
        let h = l.hit(c.x);
        if (h.x - c.x).abs() > 0.01 {
            failures.push(format!("hit({}) -> x {}", c.x, h.x))
        }
    }
    eprintln!("{failures:#?}");
    assert!(failures.is_empty());
}

// A10: ODF short writing-mode "rl" on page layout
#[test]
fn a10_odf_page_writing_mode_short_rl() {
    let content = r#"<office:document-content xmlns:office="o" xmlns:text="t"><office:body><office:text><text:p>مرحبا</text:p></office:text></office:body></office:document-content>"#;
    let styles = r#"<office:document-styles xmlns:office="o" xmlns:style="s"><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties style:writing-mode="rl"/></style:page-layout></office:automatic-styles></office:document-styles>"#;
    let d = nosos_core::parse(&pack(&[("content.xml", content), ("styles.xml", styles)])).unwrap();
    eprintln!("section.rtl={:?}", d.section.rtl);
    assert_eq!(d.section.rtl, Some(true));
}

// A11: hostile-but-bounded: time and memory with many headers + footnotes at work limit
#[test]
fn a11_hostile_parse_time_bounded() {
    let para =
        r#"<w:p><w:r><w:t>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</w:t></w:r></w:p>"#
            .repeat(20_000);
    let mut parts: Vec<(String, String)> = vec![("word/document.xml".into(), word_sect(&para, &format!("<w:headerReference w:type='default' r:id='h'/><w:footerReference w:type='default' r:id='h'/>{SECT}")))];
    parts.push((
        "word/_rels/document.xml.rels".into(),
        "<Relationships><Relationship Id='h' Target='header1.xml'/></Relationships>".into(),
    ));
    parts.push((
        "word/header1.xml".into(),
        format!(
            "<w:hdr xmlns:w='w'>{}</w:hdr>",
            "<w:p><w:r><w:t>H</w:t></w:r></w:p>".repeat(30_000)
        ),
    ));
    let refs: Vec<(&str, &str)> = parts
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let bytes = pack(&refs);
    let t = std::time::Instant::now();
    let parsed = nosos_core::parse(&bytes);
    let parsing = t.elapsed();
    let laid = parsed
        .as_ref()
        .map(|d| layout(d).map(|p| (d.truncated, p.len())));
    let r = format!("{laid:?}");
    let whole = t.elapsed();
    // The body alone, so that a slow run tells which of the two was slow.
    if let Ok(mut d) = parsed {
        d.header.clear();
        d.footer.clear();
        d.running.clear();
        let t = std::time::Instant::now();
        let pages = layout(&d).map(|p| p.len());
        let body = t.elapsed();
        let running = (whole - parsing).saturating_sub(body);
        eprintln!(
            "parsed in {parsing:?}, body {body:?} ({pages:?} pages), header and footer {running:?}"
        );
    }
    eprintln!("{r} in {whole:?}");
    // The bound is for a release build. A debug build is many times slower.
    let most = if cfg!(debug_assertions) { 150. } else { 5. };
    assert!(whole.as_secs_f32() < most, "{whole:?}");
}

// A12: Word Online / SharePoint main part named word/document2.xml (declared via _rels/.rels)
#[test]
fn a12_main_part_from_package_rels() {
    let bytes = pack(&[
        (
            "[Content_Types].xml",
            r#"<Types><Override PartName="/word/document2.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document2.xml"/></Relationships>"#,
        ),
        (
            "word/document2.xml",
            &word_sect("<w:p><w:r><w:t>hello</w:t></w:r></w:p>", SECT),
        ),
    ]);
    let r = nosos_core::parse(&bytes).map(|d| d.blocks.len());
    eprintln!("{r:?}");
    assert!(r.is_ok());
}
// A13: Truncation is flagged on the page without injecting a banner into page text.
#[test]
fn a13_truncation_notice_on_first_page() {
    let zalgo = format!("e{}", "\u{301}".repeat(600));
    let mut body = "<w:p><w:r><w:t>x</w:t></w:r></w:p>".repeat(3);
    body.push_str(&format!("<w:p><w:r><w:t>{zalgo}</w:t></w:r></w:p>"));
    let pages = layout(&nosos_core::parse(&doc(&body)).unwrap()).unwrap();
    assert!(pages[0].truncated);
    assert!(!pages[0].text.contains("Display limit reached"));
}

fn pages(data: &[u8]) -> Vec<Page> {
    let result = layout(&parse(data).unwrap()).unwrap();
    nosos_render::render_checked(&result[0], 0.5, &std::sync::atomic::AtomicBool::new(false))
        .unwrap();
    result
}
fn odt(content: &str) -> Vec<u8> {
    pack(&[(
        "content.xml",
        &format!("<document-content><body><text>{content}</text></body></document-content>"),
    )])
}
#[test]
fn complex_digits() {
    let pp=pages(&doc("<w:p><w:r><w:rPr><w:rtl/><w:sz w:val='20'/><w:szCs w:val='48'/><w:bCs/></w:rPr><w:t>10 20</w:t></w:r></w:p>"));
    assert!(pp[0].lines[0]
        .line
        .glyphs
        .iter()
        .all(|g| g.size == 24. && g.font == Font::resolve("", true, false)));
}
#[test]
fn embedding_resumes_after_break() {
    let s = "a\n10 20";
    let spans = [Span {
        range: 0..s.len(),
        style: Style {
            rtl: true,
            ..Default::default()
        },
    }];
    let lines = nosos_text::layout(
        s,
        &spans,
        Options {
            rtl: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(visual(s, &lines[1]), "20 10");
}
#[test]
fn physical_alignment() {
    let pp = pages(&doc(
        "<w:p><w:pPr><w:jc w:val='left'/></w:pPr><w:r><w:t>نص</w:t></w:r></w:p>",
    ));
    assert_eq!(pp[0].lines[0].bounds.x, 72.);
}
#[test]
fn physical_odf() {
    let pp=pages(&odt("<style name='x'><paragraph-properties writing-mode='rl-tb' text-align='left'/></style><p style-name='x'>نص</p>"));
    assert!(pp[0].lines[0].bounds.x < 100.);
}
#[test]
fn first_indent_wrap() {
    let pp = pages(&doc(&format!(
        "<w:p><w:pPr><w:ind w:firstLine='3000'/></w:pPr><w:r><w:t>{}</w:t></w:r></w:p>",
        "word ".repeat(40)
    )));
    let b = pp[0].lines[0].bounds;
    assert!(b.x + b.w <= 541., "right edge {}", b.x + b.w);
}
#[test]
fn mirrored_border() {
    let data=doc("<w:tbl><w:tblPr><w:bidiVisual/></w:tblPr><w:tr><w:tc><w:tcPr><w:tcBorders><w:left w:val='single'/></w:tcBorders></w:tcPr><w:p/></w:tc></w:tr></w:tbl>");
    pages(&data);
    let d = parse(&data).unwrap();
    let Block::Table(rows) = &d.blocks[0] else {
        panic!()
    };
    assert!(rows[0][0].sides[1].is_some());
}
#[test]
fn odf_grid() {
    let data=odt("<style name='col'><table-column-properties column-width='40pt'/></style><table><table-column style-name='col' number-columns-repeated='2'/><table-row><table-cell number-rows-spanned='3'/><table-cell/></table-row><table-row><covered-table-cell/><table-cell/></table-row><table-row><covered-table-cell/><table-cell/></table-row></table>");
    pages(&data);
    let d = parse(&data).unwrap();
    let Block::Table(rows) = &d.blocks[0] else {
        panic!()
    };
    assert_eq!((rows[1][0].continues, rows[0][1].width), (true, Some(40.)));
}
#[test]
fn alternate_and_groups() {
    let pp=pages(&doc("<w:p><mc:AlternateContent><mc:Choice Requires='unknown'><v:unsupported/></mc:Choice><mc:Fallback><w:r><w:t>fallback</w:t></w:r></mc:Fallback></mc:AlternateContent><w:drawing><w:txbxContent><w:p><w:r><w:t>A</w:t></w:r></w:p></w:txbxContent><w:txbxContent><w:p><w:r><w:t>B</w:t></w:r></w:p></w:txbxContent></w:drawing></w:p>"));
    assert_eq!(pp[0].text.trim(), "fallbackAB");
}
#[test]
fn missing_fallback() {
    let d = parse(&doc(
        "<mc:AlternateContent><mc:Choice/></mc:AlternateContent>",
    ))
    .unwrap();
    assert!(d.undrawn && !d.truncated);
}
#[test]
fn odf_inventory() {
    let d=parse(&odt("<table-source href='https://example.test/a'/><object href='https://example.test/b'/><floating-frame href='https://example.test/c'/>")).unwrap();
    assert_eq!(d.external.len(), 3);
}
#[test]
fn fields() {
    let d=parse(&doc(r#"<w:p><w:fldSimple w:instr='HYPERLINK "https://example.test/a"'/><w:r><w:instrText> INCLUDE</w:instrText></w:r><w:r><w:instrText>TEXT "https://example.test/b"</w:instrText></w:r></w:p>"#)).unwrap();
    assert_eq!(d.external.len(), 2);
}
#[test]
fn cdata_doctype() {
    assert!(all_text(&pages(&doc(
        "<w:p><w:r><w:t><![CDATA[<!DOCTYPE]]></w:t></w:r></w:p>"
    )))
    .contains("<!DOCTYPE"))
}
#[test]
fn note_order() {
    let pp = pages(&pack(&[
        (
            "word/document.xml",
            &word_sect(
                "<w:p><w:r><w:t>body</w:t><w:footnoteReference w:id='1'/></w:r></w:p>",
                SECT,
            ),
        ),
        (
            "word/footnotes.xml",
            "<footnotes><footnote id='1'><p><r><t>note</t></r></p></footnote></footnotes>",
        ),
    ]));
    assert!(pp[0].text.starts_with("body"), "{:?}", pp[0].text);
}
#[test]
fn inherit_number() {
    let data=pack(&[("word/document.xml",&word_sect("<w:p><w:pPr><w:pStyle w:val='list'/><w:numPr><w:ilvl w:val='1'/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p>",SECT)),("word/styles.xml","<styles><style styleId='list'><pPr><numPr><numId val='7'/></numPr></pPr></style></styles>")]);
    pages(&data);
    let d = parse(&data).unwrap();
    let Block::Paragraph(p) = &d.blocks[0] else {
        panic!()
    };
    assert_eq!(&*p.format.list, "7");
}
fn with_header(header: &str) -> Vec<u8> {
    pack(&[("word/document.xml",&word_sect("<w:p><w:r><w:t>body</w:t></w:r></w:p>",&format!("<w:headerReference w:type='default' r:id='h'/>{SECT}"))),("word/_rels/document.xml.rels","<Relationships><Relationship Id='h' Target='/header1.xml'/></Relationships>"),("header1.xml",&format!("<hdr>{header}</hdr>")),("_rels/header1.xml.rels","<Relationships><Relationship Id='x' Target='https://example.test/' TargetMode='External'/></Relationships>")])
}
#[test]
fn header_once() {
    let pp=pages(&with_header("<AlternateContent><Choice><p><drawing><txbxContent><p><r><t>X</t></r></p></txbxContent></drawing></p></Choice><Fallback><p><r><t>Y</t></r></p></Fallback></AlternateContent>"));
    assert_eq!(pp[0].text, "X\nbody\n")
}
#[test]
fn header_link() {
    let pp = pages(&with_header(
        "<p><hyperlink id='x'><r><t>X</t></r></hyperlink></p>",
    ));
    assert!(pp[0]
        .items
        .iter()
        .any(|i| matches!(i,Item::Link(_,url) if &**url=="https://example.test/")))
}
#[test]
fn tall_header() {
    let pp = pages(&with_header(&"<p><r><t>X</t></r></p>".repeat(100)));
    assert!(pp[0].text.contains("body"))
}
#[test]
fn preserve_section() {
    let data = pack(&[(
        "word/document.xml",
        &word_sect(
            &"<w:p/>".repeat(950000),
            "<w:bidi/><w:pgSz w:w='10000' w:h='13000'/>",
        ),
    )]);
    let d = parse(&data).unwrap();
    assert_eq!(
        (d.truncated, d.section.rtl, d.section.width),
        (true, Some(true), 500.)
    )
}
#[test]
fn empty_metrics() {
    assert!(
        nosos_text::measure("", &[], Options::default())
            .unwrap()
            .metrics
            .ascent
            > 0.
    )
}
#[test]
fn rewind_width() {
    let width = nosos_text::measure("Hi…", &[], Options::default())
        .unwrap()
        .width
        + 0.1;
    let line = nosos_text::measure(
        "Hi iiiiiiiiiiiiiiiiiiiiiiiiii",
        &[],
        Options {
            ellipsis: true,
            width,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(line.range, 0..2)
}
#[test]
fn a_point_past_the_text_lands_on_the_nearest_row() {
    let pp = pages(&doc(concat!(
        "<w:p><w:r><w:t>first</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>a much longer line than the last one on this page</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>end</w:t></w:r></w:p>",
    )));
    let page = &pp[0];
    let before = |x: f32, y: f32| &page.text[..page.hit(x, y).byte];
    // The bottom right corner is nearer the long line than the short last
    // one, and still means the end of the text.
    let corner = before(page.width, page.height);
    assert!(corner.ends_with("end"), "{corner:?}");
    assert!(page.text[corner.len()..].trim().is_empty());
    let below = before(0., page.height);
    assert!(below.ends_with("page\n"), "{below:?}");
    // Past the end of a line is the end of that line.
    let first = page.lines[0].bounds;
    assert_eq!(before(page.width, first.y + first.h / 2.), "first");
    assert_eq!(page.hit(0., 0.).byte, 0)
}
#[test]
fn caret_type() {
    let pp = pages(&doc("<w:p/>"));
    assert!(std::any::type_name_of_val(&pp[0].hit(0., 0.)).ends_with("Caret"))
}

#[test]
fn odt_work() {
    let data = pack(&[
        (
            "content.xml",
            "<document-content><body><text><p>body</p></text></body></document-content>",
        ),
        (
            "styles.xml",
            // The work limit is reached through a style that is costly to
            // apply. Plain paragraphs no longer come near it.
            &format!(
                "<styles><style name='s'>{}</style><header>{}</header></styles>",
                "<text-properties font-size='12pt'/>".repeat(1000),
                "<p style-name='s'>header</p>".repeat(24000)
            ),
        ),
    ]);
    let t = std::time::Instant::now();
    let d = parse(&data).unwrap();
    eprintln!("parsed in {:?}", t.elapsed());
    assert!(d.truncated);
    assert!(all_text(&pages(&data)).contains("body"));
}
#[test]
fn localized_notice() {
    let pp = pages(&doc(&format!(
        "<w:p><w:r><w:t>body</w:t></w:r></w:p><w:p><w:r><w:t>{}</w:t></w:r></w:p>",
        "x".repeat(135000)
    )));
    assert!(pp[0].truncated);
    assert!(
        !pp[0].text.contains("Display limit reached") && !pp[0].text.contains("بلغ العرض حدّ الأمان"),
        "notice must live in the window info bar, never inside the page"
    );
}

#[test]
fn table_paragraph_character_toggles() {
    let data=pack(&[("word/document.xml",&word_sect("<w:tbl><w:tblPr><w:tblStyle w:val='T'/></w:tblPr><w:tr><w:tc><w:p><w:pPr><w:pStyle w:val='P'/></w:pPr><w:r><w:t>A</w:t></w:r><w:r><w:rPr><w:rStyle w:val='C'/></w:rPr><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",SECT)),("word/styles.xml","<styles><style styleId='T' type='table'><rPr><b/><i/></rPr></style><style styleId='P' type='paragraph'><rPr><b/></rPr></style><style styleId='C' type='character'><rPr><b/><i val='0'/></rPr></style></styles>")]);
    pages(&data);
    let d = parse(&data).unwrap();
    let Block::Table(rows) = &d.blocks[0] else {
        panic!()
    };
    let runs = &rows[0][0].paragraphs[0].runs;
    assert_eq!(
        (
            runs[0].format.bold,
            runs[0].format.italic,
            runs[1].format.bold,
            runs[1].format.italic
        ),
        (false, true, true, false)
    );
}
#[test]
fn discarded_drawing_is_visible() {
    let bytes = doc("<w:p><w:drawing><v:unsupported/></w:drawing></w:p>");
    let d = parse(&bytes).unwrap();
    assert!(d.undrawn && !d.truncated);
    let pp = layout(&d).unwrap();
    assert!(pp[0].undrawn && !pp[0].truncated);
}
#[test]
fn empty_choice_payload() {
    let pp=pages(&doc("<mc:AlternateContent><mc:Choice><w:p><w:r><w:t/></w:r></w:p></mc:Choice><mc:Fallback><w:p><w:r><w:t>F</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent>"));
    assert_eq!(pp[0].text, "F\n");
}
#[test]
fn no_clash_with_notes() {
    let mut d = parse(&with_header(&"<p><r><t>X</t></r></p>".repeat(50))).unwrap();
    d.footer = d.running.values().next().unwrap().clone();
    let Block::Paragraph(body) = &mut d.blocks[0] else {
        panic!()
    };
    body.runs[0].format.note = Some("1".into());
    d.footnotes = d.footer.clone();
    let pp = layout(&d).unwrap();
    nosos_render::render_checked(&pp[0], 0.4, &std::sync::atomic::AtomicBool::new(false)).unwrap();
    let mut bounds = pp[0].lines.iter().map(|l| l.bounds).collect::<Vec<_>>();
    bounds.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert!(bounds.windows(2).all(|p| p[0].y + p[0].h <= p[1].y + 0.01));
    assert!(pp[0].text.contains("body"))
}
