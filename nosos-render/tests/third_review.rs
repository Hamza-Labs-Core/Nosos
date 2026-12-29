// SPDX-License-Identifier: MPL-2.0
// Third review reproductions. Each test asserts the CORRECT behaviour and was
// recorded failing before its fix (see docs/rereview.md). The tests added for
// the reviews of that work (b6, b7, b10, r1, r5, r6, h4, u5, e8, e9) were written
// without a local run; the CI run is their record.
#![cfg(feature = "bundled-fonts")]
use nosos_core::*;
use nosos_text::{Font, Glyph, Options, Span, Style};
use std::io::{Cursor, Write};
use std::time::{Duration, Instant};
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
const ONS: &str = r#"xmlns:office="urn:office" xmlns:text="urn:text" xmlns:draw="urn:draw" xmlns:xlink="urn:xlink" xmlns:style="urn:style" xmlns:fo="urn:fo" xmlns:svg="urn:svg" xmlns:script="urn:script""#;
const SECT: &str = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:left="1440" w:right="1440" w:top="1440" w:bottom="1440"/>"#;
const RELS: &str = r#"<Relationships><Relationship Id="h" Target="header1.xml"/></Relationships>"#;
// A second or two is the target. The bound leaves room for a slow shared runner
// while staying far below every recorded failure.
const LIMIT: Duration = Duration::from_secs(4 * SLOW);
/// How much longer a debug build may take. The bounds are for a release build.
const SLOW: u64 = if cfg!(debug_assertions) { 30 } else { 1 };
fn word_sect(xml: &str, sect: &str) -> String {
    format!(r#"<w:document {NS}><w:body>{xml}<w:sectPr>{sect}</w:sectPr></w:body></w:document>"#)
}
fn doc(xml: &str) -> Vec<u8> {
    pack(&[("word/document.xml", &word_sect(xml, SECT))])
}
fn odt(styles: &str, content: &str) -> Vec<u8> {
    pack(&[
        (
            "content.xml",
            &format!("<office:document-content {ONS}>{content}</office:document-content>"),
        ),
        (
            "styles.xml",
            &format!("<office:document-styles {ONS}>{styles}</office:document-styles>"),
        ),
    ])
}
fn all_text(p: &[Page]) -> String {
    p.iter().map(|p| p.text.as_str()).collect()
}
fn visual(text: &str, line: &nosos_text::Line) -> String {
    // A letter can be drawn with several glyphs. Count each source letter once.
    let mut bytes: Vec<usize> = line.glyphs.iter().map(|g| g.byte).collect();
    bytes.dedup();
    bytes
        .into_iter()
        .map(|b| text[b..].chars().next().unwrap())
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect()
}
/// Runs as a DOCX gives them: every run has a direction of its own.
fn lay(parts: &[(&str, bool)], rtl: Option<bool>) -> String {
    lay_with(parts, rtl, true)
}
/// Runs from a source without run directions, such as ODF.
fn lay_undirected(parts: &[(&str, bool)], rtl: Option<bool>) -> String {
    lay_with(parts, rtl, false)
}
fn lay_with(parts: &[(&str, bool)], rtl: Option<bool>, directed_runs: bool) -> String {
    let mut text = String::new();
    let mut spans = vec![];
    for (t, rtl) in parts {
        let start = text.len();
        text.push_str(t);
        spans.push(Span {
            range: start..text.len(),
            style: Style {
                rtl: *rtl,
                ..Default::default()
            },
        });
    }
    let options = Options {
        rtl,
        width: 5000.,
        directed_runs,
        ..Default::default()
    };
    visual(
        &text,
        &nosos_text::layout(&text, &spans, options).unwrap()[0],
    )
}
fn plain(text: &str, rtl: bool) -> String {
    let options = Options {
        rtl: Some(rtl),
        width: 5000.,
        ..Default::default()
    };
    visual(text, &nosos_text::layout(text, &[], options).unwrap()[0])
}
fn rnd_arabic(n: usize, seed: u32, spaces: bool) -> String {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s = s.wrapping_mul(1103515245).wrapping_add(12345);
            let k = (s >> 16) % 29;
            if spaces && k == 28 {
                ' '
            } else {
                char::from_u32(0x628 + k % 20).unwrap()
            }
        })
        .collect()
}
fn rnd_ascii(n: usize, seed: u32) -> String {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            char::from(b'a' + ((s >> 24) % 26) as u8)
        })
        .collect()
}
fn glyphs(p: &Page) -> usize {
    p.items
        .iter()
        .map(|i| match i {
            Item::Glyphs { glyphs, .. } => glyphs.len(),
            _ => 0,
        })
        .sum()
}
fn images(p: &Page) -> Vec<Rect> {
    p.items
        .iter()
        .filter_map(|i| match i {
            Item::Image(r, _) => Some(*r),
            _ => None,
        })
        .collect()
}
/// Render with the report of what was left out.
fn whole(page: &Page, scale: f32) -> nosos_render::Rendered {
    nosos_render::render_checked(page, scale, &std::sync::atomic::AtomicBool::new(false)).unwrap()
}
fn png(w: u32, h: u32) -> Vec<u8> {
    let mut map = tiny_skia::Pixmap::new(w, h).unwrap();
    map.fill(tiny_skia::Color::from_rgba8(200, 30, 30, 255));
    map.encode_png().unwrap()
}

// ---------- 1. Arabic word order in right-to-left paragraphs ----------

/// Word writes digits and Latin words without `w:rtl`, while the Arabic around
/// them carries it. The clause must read from the right.
///
/// The expected strings here and in the tests below are compatibility
/// expectations. They follow the run model of ECMA-376 Part 1, 17.3.2.30
/// (`w:rtl`): the characters of a run take the direction of the run. They were
/// worked out by hand from that rule and UAX #9. No reference render from Word
/// has been captured for them.
#[test]
fn b1_rtl_paragraph_split_plain_runs_keep_clause_order() {
    // Visual order, left to right. A plain run of Latin text or digits is a
    // left-to-right unit, so the percent sign stays on its right.
    let cases: [(&[(&str, bool)], &str); 6] = [
        (
            &[("السعر ", true), ("100", false), (" ريال", true)],
            "لاير 100 رعسلا",
        ),
        (
            &[("مرحبا ", true), ("Word", false), (" عالم", true)],
            "ملاع Word ابحرم",
        ),
        (
            &[("الفقرة (", true), ("3", false), (") أعلاه", true)],
            "هالعأ )3( ةرقفلا",
        ),
        (
            &[("بتاريخ ", true), ("14/12/2026", false), (" تم", true)],
            "مت 14/12/2026 خيراتب",
        ),
        (
            &[("نسبة ", true), ("50%", false), (" فقط", true)],
            "طقف 50% ةبسن",
        ),
        (
            &[
                ("من ", true),
                ("10", false),
                (" إلى ", true),
                ("20", false),
                (" يوما", true),
            ],
            "اموي 20 ىلإ 10 نم",
        ),
    ];
    let mut bad = vec![];
    for (parts, want) in cases {
        let text: String = parts.iter().map(|p| p.0).collect();
        let got = lay(parts, Some(true));
        if got != want {
            bad.push(format!("{text:?}: got {got:?}, want {want:?}"))
        }
    }
    assert!(bad.is_empty(), "clause order reversed:\n{}", bad.join("\n"));
    // Runs split inside a Latin phrase stay one left-to-right unit.
    assert_eq!(
        lay(
            &[
                ("نسخة ", true),
                ("Word", false),
                (" ", false),
                ("2016", false),
                (" جديدة", true)
            ],
            Some(true)
        ),
        "ةديدج Word 2016 ةخسن"
    );
    // A source without run directions follows the plain algorithm, however
    // its text is split into spans.
    assert_eq!(plain("نسبة 50% فقط", true), "طقف %50 ةبسن");
    for mark in [false, true] {
        assert_eq!(
            lay_undirected(
                &[("نسبة ", mark), ("50%", false), (" فقط", mark)],
                Some(true)
            ),
            "طقف %50 ةبسن"
        );
    }
}

/// A run is a left-to-right unit because of its own text and its own
/// direction. What the runs around it hold, and whether any of them is marked
/// right-to-left, does not change it.
#[test]
fn b6_plain_number_run_does_not_depend_on_other_runs() {
    // The case from the review: the Arabic after the number is in a plain run.
    assert_eq!(
        lay(
            &[("نسبة ", true), ("50%", false), ("فقط", false)],
            Some(true)
        ),
        "طقف50% ةبسن"
    );
    // The same number run between every mix of marked and plain neighbours.
    for (before, after) in [(true, true), (true, false), (false, true), (false, false)] {
        assert_eq!(
            lay(
                &[("نسبة ", before), ("50%", false), (" فقط", after)],
                Some(true)
            ),
            "طقف 50% ةبسن",
            "before marked: {before}, after marked: {after}"
        );
    }
    // A plain run that holds Arabic letters is not a left-to-right unit,
    // whatever stands beside it.
    assert_eq!(
        lay(&[("نسبة 50% فقط", false)], Some(true)),
        plain("نسبة 50% فقط", true)
    );
    assert_eq!(
        lay(&[("نسبة 50% ", false), ("فقط", true)], Some(true)),
        "طقف %50 ةبسن"
    );
}

/// Formatting splits a run without changing what it says: bold on half a
/// word, or on the sign after a number, must not move anything.
#[test]
fn b10_split_formatting_runs_read_like_one_run() {
    type Runs = &'static [(&'static str, bool)];
    let cases: [(Runs, Runs, &str); 4] = [
        (
            &[
                ("مرحبا ", true),
                ("Wo", false),
                ("rd", false),
                (" عالم", true),
            ],
            &[("مرحبا ", true), ("Word", false), (" عالم", true)],
            "ملاع Word ابحرم",
        ),
        (
            &[("نسبة ", true), ("50", false), ("%", false), (" فقط", true)],
            &[("نسبة ", true), ("50%", false), (" فقط", true)],
            "طقف 50% ةبسن",
        ),
        (
            &[
                ("السعر ", true),
                ("$", false),
                ("100", false),
                (" فقط", true),
            ],
            &[("السعر ", true), ("$100", false), (" فقط", true)],
            "طقف $100 رعسلا",
        ),
        (
            &[
                ("بتاريخ ", true),
                ("14", false),
                ("/", false),
                ("12", false),
                ("/", false),
                ("2026", false),
                (" تم", true),
            ],
            &[("بتاريخ ", true), ("14/12/2026", false), (" تم", true)],
            "مت 14/12/2026 خيراتب",
        ),
    ];
    let mut bad = vec![];
    for (split, whole, want) in cases {
        let (split, whole) = (lay(split, Some(true)), lay(whole, Some(true)));
        if split != want || whole != want {
            bad.push(format!("split {split:?}, whole {whole:?}, want {want:?}"))
        }
    }
    assert!(bad.is_empty(), "runs moved:\n{}", bad.join("\n"));
}

/// Punctuation and brackets next to a left-to-right run, in the Arabic runs
/// around it.
#[test]
fn b10_punctuation_beside_a_plain_run_stays_with_the_arabic() {
    for (parts, want) in [
        (
            [("السعر ", true), ("100", false), ("، ثم", true)],
            "مث ،100 رعسلا",
        ),
        (
            [("انظر (", true), ("Word", false), (") هنا", true)],
            "انه )Word( رظنا",
        ),
        (
            [("النسبة: ", true), ("50%", false), (".", true)],
            ".50% :ةبسنلا",
        ),
    ] {
        assert_eq!(lay(&parts, Some(true)), want, "{parts:?}");
    }
    // Brackets typed inside the left-to-right run belong to it and are not mirrored.
    assert_eq!(
        lay(
            &[("انظر ", true), ("(Word)", false), (" هنا", true)],
            Some(true)
        ),
        "انه (Word) رظنا"
    );
}

/// An override typed into one run must not reverse the runs after it. The
/// second run is a different run even though it is formatted alike, so a
/// document cannot hide reversed text behind a run boundary.
#[test]
fn b7_typed_override_ends_with_its_run() {
    assert_eq!(
        lay(&[("a\u{202e}bc", false), ("def", false)], Some(false)),
        "acbdef"
    );
    assert_eq!(
        lay_undirected(&[("a\u{202e}bc", false), ("def", false)], Some(false)),
        "acbdef"
    );
    // The same through an embedding and an isolate, and in a right-to-left paragraph.
    assert_eq!(
        lay(&[("a\u{202b}bc", false), ("def", false)], Some(false)),
        "abcdef"
    );
    assert_eq!(
        lay(&[("x \u{2067}12 34", false), (" yz", false)], Some(false)),
        "x 34 12 yz"
    );
    assert_eq!(
        lay(&[("ab\u{202d}", true), ("جد", true)], Some(true)),
        lay(&[("ab", true), ("جد", true)], Some(true))
    );
    // Spans of one source run are one run: a mark typed in it lasts until the
    // run ends, as it does when the run is a single span.
    let text = "a\u{202e}bc def";
    let one = |from: usize, to: usize, run: u32| Span {
        range: from..to,
        style: Style {
            run,
            ..Default::default()
        },
    };
    let options = Options {
        rtl: Some(false),
        width: 5000.,
        ..Default::default()
    };
    let shown =
        |spans: &[Span]| visual(text, &nosos_text::layout(text, spans, options).unwrap()[0]);
    assert_eq!(shown(&[one(0, text.len(), 0)]), "afed cb");
    assert_eq!(shown(&[one(0, 6, 7), one(6, text.len(), 7)]), "afed cb");
    assert_eq!(shown(&[one(0, 6, 7), one(6, text.len(), 8)]), "acb def");
    assert_eq!(shown(&[one(0, 6, 0), one(6, text.len(), 0)]), "acb def");
}

/// The text children of one `w:r` are one run. A DOCX run that holds several
/// of them must read exactly like the same run with one child.
#[test]
fn b7_text_children_of_one_run_are_one_run() {
    let shown = |body: &str, text: &str| {
        let pages = layout(&parse(&doc(body)).unwrap()).unwrap();
        visual(text, &pages[0].lines[0].line)
    };
    // An override typed into a run lasts to the end of that run.
    let text = "a\u{202e}bcdef";
    let one = shown("<w:p><w:r><w:t>a&#x202E;bcdef</w:t></w:r></w:p>", text);
    let children = shown(
        "<w:p><w:r><w:t>a&#x202E;bc</w:t><w:t>def</w:t></w:r></w:p>",
        text,
    );
    let runs = shown(
        "<w:p><w:r><w:t>a&#x202E;bc</w:t></w:r><w:r><w:t>def</w:t></w:r></w:p>",
        text,
    );
    assert_eq!(one, "afedcb");
    assert_eq!(
        children, one,
        "the override ended between two text children"
    );
    assert_eq!(runs, "acbdef", "the override leaked into the next run");

    // A plain run is judged as a whole: its brackets and its sign belong to it.
    let rtl = |t: &str| {
        format!(r#"<w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#)
    };
    for (before, single, split, after, text, want) in [
        (
            "انظر ",
            "<w:t>(Word)</w:t>",
            "<w:t>(</w:t><w:t>Word</w:t><w:t>)</w:t>",
            " هنا",
            "انظر (Word) هنا",
            "انه (Word) رظنا",
        ),
        (
            "نسبة ",
            "<w:t>50%</w:t>",
            "<w:t>50</w:t><w:t>%</w:t>",
            " فقط",
            "نسبة 50% فقط",
            "طقف 50% ةبسن",
        ),
    ] {
        let body = |inner: &str| {
            format!(
                "<w:p><w:pPr><w:bidi/></w:pPr>{}<w:r>{inner}</w:r>{}</w:p>",
                rtl(before),
                rtl(after)
            )
        };
        assert_eq!(shown(&body(single), text), want, "one text child");
        assert_eq!(shown(&body(split), text), want, "several text children");
    }
    // The same pieces as runs of their own are judged one by one: the
    // brackets then go with the Arabic around them.
    let body = format!(
        "<w:p><w:pPr><w:bidi/></w:pPr>{}<w:r><w:t>(</w:t></w:r><w:r><w:t>Word</w:t></w:r><w:r><w:t>)</w:t></w:r>{}</w:p>",
        rtl("انظر "),
        rtl(" هنا")
    );
    assert_eq!(shown(&body, "انظر (Word) هنا"), "انه )Word( رظنا");
}

/// The other reviewer's shapes: numbers inside `w:rtl` runs, and Latin between
/// plain spaces. These were already right and must stay right.
#[test]
fn b1_rtl_paragraph_numbers_inside_rtl_runs_stay_intact() {
    assert_eq!(
        lay(
            &[("السعر: ", true), ("1,250.50", true), (" ريال", true)],
            Some(true)
        ),
        "لاير 1,250.50 :رعسلا"
    );
    assert_eq!(
        lay(
            &[
                ("نسخة", true),
                (" ", false),
                ("Word 2016", false),
                (" ", false),
                ("جديدة", true)
            ],
            Some(true)
        ),
        "ةديدج Word 2016 ةخسن"
    );
    for text in ["3.14", "1,000", "10:30", "2026/12/14", "50%"] {
        assert_eq!(lay(&[(text, true)], Some(true)), plain(text, true));
    }
}

/// The same defect through a document.
#[test]
fn b1_docx_price_clause_reads_from_the_right() {
    let rtl = |t: &str| {
        format!(r#"<w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#)
    };
    let body = format!(
        r#"<w:p><w:pPr><w:bidi/></w:pPr>{}<w:r><w:t>100</w:t></w:r>{}</w:p>"#,
        rtl("السعر "),
        rtl(" ريال")
    );
    let pages = layout(&parse(&doc(&body)).unwrap()).unwrap();
    let line = &pages[0].lines[0].line;
    let text = "السعر 100 ريال";
    assert_eq!(visual(text, line), "لاير 100 رعسلا");
}

/// A stray pop or an unclosed override inside a run must not leak past it.
#[test]
fn b1_literal_bidi_controls_do_not_escape_their_run() {
    // A literal PDF used to close the run embedding early.
    assert_eq!(lay(&[("10\u{202c} 20", true)], Some(false)), "20 10");
    // An unclosed override used to swallow the closing mark of the run.
    let text = "\u{202e}abc def";
    let spans = [
        Span {
            range: 0..6,
            style: Style {
                rtl: true,
                ..Default::default()
            },
        },
        Span {
            range: 6..text.len(),
            style: Style::default(),
        },
    ];
    let options = Options {
        rtl: Some(false),
        width: 5000.,
        ..Default::default()
    };
    let line = &nosos_text::layout(text, &spans, options).unwrap()[0];
    assert_eq!(visual(text, line), "cba def");
    // Balanced literal controls keep their meaning.
    assert_eq!(
        lay(&[("a \u{202e}bcd\u{202c} e", false)], Some(false)),
        "a dcb e"
    );
    // An unclosed isolate is closed with the run as well.
    assert_eq!(
        lay(&[("\u{2067}10 20", true), (" abc def", false)], Some(false)),
        "20 10 abc def"
    );
}

/// A space between Latin and Arabic text stands between them, whichever run
/// holds it: nothing in the file gives it a direction of its own.
#[test]
fn a_space_beside_a_plain_run_stands_between_the_words() {
    type Runs = &'static [(&'static str, bool)];
    let cases: [(Runs, &str); 12] = [
        (&[("Library ", false), ("كتاب", true)], "باتك Library"),
        (&[("Library ", false), ("كتاب", false)], "باتك Library"),
        (&[("كتاب", true), (" Library", false)], "Library باتك"),
        (
            &[("قبل", true), (" Word ", false), ("بعد", true)],
            "دعب Word لبق",
        ),
        (&[("[1] ", false), ("هل", true)], "له [1]"),
        (
            &[("كلفته", true), (" 25 ", false), ("ألفا", true)],
            "افلأ 25 هتفلك",
        ),
        (&[("50% ", false), ("فقط", true)], "طقف 50%"),
        (
            &[("Lib", false), ("rary ", false), ("كتاب", true)],
            "باتك Library",
        ),
        (
            &[("Library", false), (" ", false), ("كتاب", true)],
            "باتك Library",
        ),
        (
            &[("Word ", false), ("2016 ", false), ("هنا", true)],
            "انه Word 2016",
        ),
        (&[("Word  ", false), ("هنا", true)], "انه  Word"),
        (&[("Word\u{a0}", false), ("هنا", true)], "انه\u{a0}Word"),
    ];
    for (parts, want) in cases {
        assert_eq!(lay(parts, Some(true)), want, "{parts:?}");
        // As the plain algorithm has it, but for signs beside a number.
        let text: String = parts.iter().map(|p| p.0).collect();
        if !text.contains(['[', '%']) {
            assert_eq!(plain(&text, true), want, "{text}");
        }
    }
    // A number of its own in a right-to-left run.
    let parts = [("العام ", true), ("2016", true), (" Word", false)];
    assert_eq!(lay(&parts, Some(true)), plain("العام 2016 Word", true));
    // In an English paragraph.
    for (parts, want) in [
        (
            [("the ", false), ("كتاب", false), (" here", false)],
            "the باتك here",
        ),
        (
            [("the ", false), ("كتاب", true), (" here", false)],
            "the باتك here",
        ),
    ] {
        assert_eq!(lay(&parts, Some(false)), want, "{parts:?}");
    }
}

/// The same where lines begin and end, and for the caret and what is selected.
#[test]
fn a_space_beside_a_plain_run_moves_no_line_and_no_caret() {
    let text = "كتاب كتاب Library كتاب";
    let latin = text.find('L').unwrap();
    let after = latin + "Library ".len();
    let span = |range, rtl| Span {
        range,
        style: Style {
            rtl,
            ..Default::default()
        },
    };
    let spans = [
        span(0..latin, true),
        span(latin..after, false),
        span(after..text.len(), true),
    ];
    let lay = |width| {
        let options = Options {
            rtl: Some(true),
            width,
            directed_runs: true,
            ..Default::default()
        };
        nosos_text::layout(text, &spans, options).unwrap()
    };
    let whole = &lay(5000.)[0];
    let glyph = |line: &nosos_text::Line, byte: usize| {
        let g = line.glyphs.iter().find(|g| g.byte == byte).unwrap();
        (g.x, g.x + g.advance)
    };
    let (word, space) = (glyph(whole, latin), glyph(whole, after - 1));
    let first = glyph(whole, after);
    // From the left: the Arabic word, the space, the Latin word.
    assert!((space.1 - word.0).abs() < 0.01, "{space:?} {word:?}");
    assert!((first.1 - space.0).abs() < 0.01, "{first:?} {space:?}");
    // The caret goes over the space from its right edge to its left one.
    let stops = |byte: usize| -> Vec<f32> {
        let here = whole.carets.iter().filter(|c| c.byte == byte);
        here.map(|c| c.x).collect()
    };
    let near = |all: &[f32], x: f32| all.iter().any(|s| (s - x).abs() < 0.01);
    assert!(near(&stops(after - 1), space.1), "{:?}", stops(after - 1));
    assert!(near(&stops(after), space.0), "{:?}", stops(after));
    // Broken before the Latin word and after it: each line begins at the
    // right edge with its first letter, not with a space.
    let mut begins = 0;
    for width in 60..200 {
        for line in lay(width as f32) {
            if line.range.start == latin {
                let last = glyph(&line, latin + "Library".len() - 1);
                assert!((last.1 - line.width).abs() < 0.01, "{width}: {last:?}");
                begins += 1;
            }
            if line.range.end == after {
                let word = glyph(&line, latin);
                assert!(word.0.abs() < 0.01, "{width}: {word:?}");
            }
        }
    }
    assert!(begins > 0);
}

/// Decision on the open question, as a compatibility expectation: by
/// ECMA-376 Part 1, 17.3.2.30 a space takes the direction of its own run, so
/// a trailing space in a `w:rtl` run sits at the left end of that run. Plain
/// UAX #9 without the run property would give "يبرع English". No reference
/// render from Word has been captured.
#[test]
fn b1_ltr_paragraph_rtl_run_space_follows_its_run() {
    assert_eq!(
        lay(&[("عربي ", true), ("English", false)], Some(false)),
        " يبرعEnglish"
    );
    assert_eq!(plain("عربي English", false), "يبرع English");
    // A plain space between two rtl runs still joins them into one clause.
    assert_eq!(
        lay(
            &[
                ("Name: ", false),
                ("أحمد", true),
                (" ", false),
                ("علي", true)
            ],
            Some(false)
        ),
        "Name: يلع دمحأ"
    );
}

// ---------- 2. Header re-flow ----------

fn sections(n: usize, sect: impl Fn(usize) -> String) -> String {
    (0..n)
        .map(|i| {
            format!(
                r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="h"/>{}</w:sectPr></w:pPr><w:r><w:t>x{i}</w:t></w:r></w:p>"#,
                sect(i)
            )
        })
        .collect()
}

#[test]
fn h2_shared_header_is_flowed_once_across_sections() {
    let header = format!(
        r#"<w:hdr {NS}><w:p><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>{}</w:t></w:r></w:p></w:hdr>"#,
        rnd_arabic(62000, 7, true)
    );
    let body = sections(60, |_| SECT.into());
    let bytes = pack(&[
        ("word/document.xml", &word_sect(&body, SECT)),
        ("word/_rels/document.xml.rels", RELS),
        ("word/header1.xml", &header),
    ]);
    let d = parse(&bytes).unwrap();
    let t = Instant::now();
    let pages = layout(&d).unwrap();
    let took = t.elapsed();
    let text = all_text(&pages);
    assert!(text.contains("x0\n") && text.contains("x59\n"), "body lost");
    assert!(took < LIMIT, "60 sections sharing one header took {took:?}");
}

#[test]
fn h2_narrow_header_is_bounded_and_stays_on_the_page() {
    let header = format!(
        r#"<w:hdr {NS}><w:p><w:pPr><w:ind w:left="10000"/></w:pPr><w:r><w:t>{}</w:t></w:r></w:p></w:hdr>"#,
        rnd_ascii(130_000, 7)
    );
    let mut body = format!(
        r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="h"/><w:footerReference w:type="default" r:id="h"/>{SECT}</w:sectPr></w:pPr></w:p>"#
    );
    for _ in 1..3 {
        body.push_str(&format!(
            r#"<w:p><w:pPr><w:sectPr>{SECT}</w:sectPr></w:pPr></w:p>"#
        ));
    }
    let bytes = pack(&[
        ("word/document.xml", &word_sect(&body, SECT)),
        ("word/_rels/document.xml.rels", RELS),
        ("word/header1.xml", &header),
    ]);
    let d = parse(&bytes).unwrap();
    let t = Instant::now();
    let pages = layout(&d).unwrap();
    let took = t.elapsed();
    for l in pages.iter().flat_map(|p| &p.lines) {
        assert!(
            l.bounds.x >= 0. && l.bounds.x + l.bounds.w <= 612.5,
            "line outside the page: {:?}",
            l.bounds
        );
    }
    // An indent wider than the page leaves a usable column, not one letter a line.
    let widest = pages[0]
        .lines
        .iter()
        .map(|l| l.line.glyphs.len())
        .max()
        .unwrap();
    assert!(widest >= 4, "column collapsed to {widest} glyph(s) a line");
    assert!(pages[0].truncated, "clipped header not reported");
    assert!(took < LIMIT, "narrow header took {took:?}");
}

/// A different page width for every section defeats any cache. The repeated
/// shaping has to be charged instead.
#[test]
fn h2_reflow_for_every_section_width_is_charged() {
    let header = format!(
        r#"<w:hdr {NS}><w:p><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>{}</w:t></w:r></w:p></w:hdr>"#,
        rnd_arabic(62000, 7, true)
    );
    let body = sections(200, |i| {
        format!(
            r#"<w:pgSz w:w="{}" w:h="15840"/><w:pgMar w:left="1440" w:right="1440" w:top="1440" w:bottom="1440"/>"#,
            9000 + i * 20
        )
    });
    let bytes = pack(&[
        ("word/document.xml", &word_sect(&body, SECT)),
        ("word/_rels/document.xml.rels", RELS),
        ("word/header1.xml", &header),
    ]);
    let d = parse(&bytes).unwrap();
    let t = Instant::now();
    let pages = layout(&d).unwrap();
    let took = t.elapsed();
    assert!(all_text(&pages).contains("x0\n"));
    assert!(took < LIMIT, "200 section widths took {took:?}");
}

/// A header shared by sections whose margins differ is flowed for each set
/// of margins: how far an outdent may reach depends on the room beside the
/// column, not only on the column width.
#[test]
fn h4_shared_header_follows_each_section_margin() {
    let header = format!(
        r#"<w:hdr {NS}><w:p><w:pPr><w:bidi w:val="0"/><w:ind w:left="-1440"/></w:pPr><w:r><w:t>LTRHEAD</w:t></w:r></w:p><w:p><w:pPr><w:bidi/><w:ind w:left="-1440"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>ترويسة</w:t></w:r></w:p></w:hdr>"#
    );
    // The same column width, 432 pt, with the wide margin on opposite sides.
    let sect = |left: u32, right: u32| {
        format!(
            r#"<w:headerReference w:type="default" r:id="h"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:left="{left}" w:right="{right}" w:top="1440" w:bottom="1440"/>"#
        )
    };
    let body = format!(
        r#"<w:p><w:pPr><w:sectPr>{}</w:sectPr></w:pPr><w:r><w:t>x0</w:t></w:r></w:p><w:p><w:r><w:t>x1</w:t></w:r></w:p>"#,
        sect(720, 2880)
    );
    let bytes = pack(&[
        ("word/document.xml", &word_sect(&body, &sect(2880, 720))),
        ("word/_rels/document.xml.rels", RELS),
        ("word/header1.xml", &header),
    ]);
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    assert!(pages.len() >= 2 && pages[1].text.contains("x1"));
    let line = |page: &Page, needle: &str| {
        page.lines
            .iter()
            .find(|l| page.text[l.start..l.start + l.line.range.len()].contains(needle))
            .unwrap_or_else(|| panic!("{needle} missing from {:?}", page.text))
            .bounds
    };
    // [left edge of the outdented line, right edge of the right-to-left line]
    let edges = |page: &Page| {
        let (ltr, rtl) = (line(page, "LTRHEAD"), line(page, "ترويسة"));
        [ltr.x, rtl.x + rtl.w]
    };
    let (first, second) = (edges(&pages[0]), edges(&pages[1]));
    // 36 pt of room on the left and 144 on the right: the 72 pt outdent
    // stops at the page edge on the left and is whole on the right.
    assert!(
        first[0].abs() < 0.01 && (first[1] - 540.).abs() < 0.01,
        "first section: {first:?}"
    );
    // Swapped: whole on the left, stopped at the page edge on the right.
    assert!(
        (second[0] - 72.).abs() < 0.01 && (second[1] - 612.).abs() < 0.01,
        "second section reused the first one's header: {second:?}"
    );
    for l in pages.iter().flat_map(|p| &p.lines) {
        assert!(
            l.bounds.x >= -0.01 && l.bounds.x + l.bounds.w <= 612.01,
            "line outside the page: {:?}",
            l.bounds
        );
    }
}

// ---------- 3. Floats and images ----------

fn anchors(n: usize, offset: i64) -> String {
    let runs: String = (0..n)
        .map(|_| {
            format!(
                r#"<w:r><w:drawing><wp:anchor><wp:positionH><wp:posOffset>{offset}</wp:posOffset></wp:positionH><wp:positionV><wp:posOffset>{offset}</wp:posOffset></wp:positionV><wp:extent cx="99999999" cy="99999999"/><a:blip r:embed="none"/></wp:anchor></w:drawing></w:r>"#
            )
        })
        .collect();
    format!("<w:p><w:r><w:t>body</w:t></w:r>{runs}</w:p>")
}

#[test]
fn f3_floats_are_capped_on_a_page() {
    let d = parse(&doc(&anchors(20_000, 0))).unwrap();
    let pages = layout(&d).unwrap();
    let n = images(&pages[0]).len();
    assert!(n <= 256, "{n} floating placeholders on one page");
    assert!(pages[0].truncated, "dropped floats not reported");
    assert!(pages[0].text.contains("body"));
    let t = Instant::now();
    whole(&pages[0], 2.);
    let took = t.elapsed();
    assert!(took < LIMIT, "placeholder page took {took:?}");
}

#[test]
fn f3_floats_are_clipped_to_the_page() {
    // Partly on the page.
    let d = parse(&doc(&anchors(1, 3_000_000))).unwrap();
    let pages = layout(&d).unwrap();
    let r = images(&pages[0]);
    assert_eq!(r.len(), 1);
    assert!(
        r[0].x + r[0].w <= 612.01 && r[0].y + r[0].h <= 792.01,
        "placeholder extends past the page: {:?}",
        r[0]
    );
    // Entirely outside.
    let d = parse(&doc(&anchors(3, 900_000_000))).unwrap();
    let pages = layout(&d).unwrap();
    assert!(images(&pages[0]).is_empty(), "off-page float kept");
}

#[test]
fn f3_repeated_anchored_image_is_bounded_by_area() {
    let runs: String = (0..128)
        .map(|_| r#"<w:r><w:drawing><wp:anchor><wp:extent cx="7772400" cy="10058400"/><a:blip r:embed="i"/></wp:anchor></w:drawing></w:r>"#)
        .collect();
    let bytes = pack_bytes(&[
        (
            "word/document.xml",
            word_sect(
                &format!("<w:p><w:r><w:t>body</w:t></w:r>{runs}</w:p>"),
                SECT,
            )
            .as_bytes(),
        ),
        (
            "word/_rels/document.xml.rels",
            br#"<Relationships><Relationship Id="i" Target="media/i.png"/></Relationships>"#,
        ),
        ("word/media/i.png", &png(3000, 3000)),
    ]);
    let d = parse(&bytes).unwrap();
    let pages = layout(&d).unwrap();
    let area: f32 = images(&pages[0]).iter().map(|r| r.w * r.h).sum();
    assert!(
        area <= 612. * 792. * 4.01,
        "{} page areas of pictures on one page",
        area / (612. * 792.)
    );
    assert!(pages[0].truncated, "dropped pictures not reported");
    let t = Instant::now();
    let map = whole(&pages[0], 1.).pixmap;
    let took = t.elapsed();
    let px = map.pixel(300, 400).unwrap();
    assert!(px.red() > 150 && px.green() < 80, "picture not drawn");
    assert!(took < LIMIT, "picture page took {took:?}");
    // What layout let through, the renderer draws in full at every zoom.
    for scale in [0.25, 1., 2.] {
        let r = whole(&pages[0], scale);
        assert!(!r.partial, "layout's own picture page cut at scale {scale}");
    }
}

/// A display list built by a host gets the same protection as one from layout.
#[test]
fn f3_render_bounds_repeated_blits() {
    let mut page = layout(&Document::default()).unwrap().remove(0);
    let full = Rect {
        x: 0.,
        y: 0.,
        w: page.width,
        h: page.height,
    };
    let blob: std::sync::Arc<[u8]> = png(3000, 3000).into();
    // Eight page areas of pictures are allowed, and all eight are drawn.
    for _ in 0..8 {
        page.items.push(Item::Image(full, Some(blob.clone())))
    }
    let r = whole(&page, 2.);
    assert!(!r.partial, "eight full-page blits were cut");
    let px = r.pixmap.pixel(600, 200).unwrap();
    assert!(
        px.red() > 150 && px.green() < 80,
        "the drawn copies are not visible: {px:?}"
    );
    for _ in 8..128 {
        page.items.push(Item::Image(full, Some(blob.clone())))
    }
    let t = Instant::now();
    let r = whole(&page, 2.);
    let took = t.elapsed();
    assert!(r.partial, "120 dropped blits were not reported");
    assert!(took < LIMIT, "128 full-page blits took {took:?}");
    // The copies left out lie over the eight that were drawn, and each is
    // marked where it would be. The reader sees the mark, away from its
    // diagonals, and not the picture under it.
    let px = r.pixmap.pixel(600, 200).unwrap();
    assert!(
        px.red() > 200 && px.red() < 250 && px.green() > 200 && px.blue() > 200,
        "the pictures left out are not marked over the drawn ones: {px:?}"
    );
}

#[test]
fn f3_render_bounds_placeholders() {
    let mut page = layout(&Document::default()).unwrap().remove(0);
    let huge = Rect {
        x: -50_000.,
        y: -50_000.,
        w: 100_000.,
        h: 100_000.,
    };
    for _ in 0..20_000 {
        page.items.push(Item::Image(huge, None))
    }
    let t = Instant::now();
    whole(&page, 2.);
    let took = t.elapsed();
    assert!(took < LIMIT, "20000 placeholders took {took:?}");
}

#[test]
fn f3_render_can_be_cancelled() {
    let page = layout(&parse(&doc("<w:p><w:r><w:t>text</w:t></w:r></w:p>")).unwrap())
        .unwrap()
        .remove(0);
    let stop = std::sync::atomic::AtomicBool::new(true);
    assert_eq!(
        nosos_render::render_checked(&page, 1., &stop).err(),
        Some("cancelled")
    );
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
    assert!(nosos_render::render_checked(&page, 1., &stop).is_ok());
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let cancelled = nosos_render::render_checked(&page, 1., &stop);
    assert_eq!(cancelled.err(), Some("cancelled"));
}

/// Content the renderer leaves out is reported, at every scale, and an
/// ordinary page is never reported.
#[test]
fn r1_omitted_content_is_reported_at_every_scale() {
    let scales = [0.12, 0.5, 1., 2.];
    let page = layout(&parse(&doc("<w:p><w:r><w:t>plain text</w:t></w:r></w:p>")).unwrap())
        .unwrap()
        .remove(0);
    for scale in scales {
        assert!(!whole(&page, scale).partial, "plain page at {scale}");
    }
    // Glyphs: far more ink than a page is allowed.
    let font = Font::resolve("", false, false);
    let id = font.face().glyph_index('W').unwrap().0;
    let mut dense = layout(&Document::default()).unwrap().remove(0);
    dense.items.push(Item::Glyphs {
        turn: Default::default(),
        origin: [100., 300.],
        glyphs: (0..300_000)
            .map(|_| Glyph {
                font,
                size: 144.,
                fit: 1.,
                width_factor: 1.,
                id,
                byte: 0,
                x: 0.,
                y: 0.,
                advance: 0.,
                span: None,
                slant: false,
            })
            .collect(),
        color: [0, 0, 0],
    });
    // Pictures: ten page areas where eight are allowed, and exactly eight.
    let blob: std::sync::Arc<[u8]> = png(64, 64).into();
    let sheet = |copies: usize| {
        let mut page = layout(&Document::default()).unwrap().remove(0);
        let full = Rect {
            x: 0.,
            y: 0.,
            w: page.width,
            h: page.height,
        };
        for _ in 0..copies {
            page.items.push(Item::Image(full, Some(blob.clone())))
        }
        page
    };
    // Rules: more full-page fills than a page is allowed, at a thumbnail too.
    let mut ruled = layout(&Document::default()).unwrap().remove(0);
    for _ in 0..400 {
        ruled.items.push(Item::Rect(
            Rect {
                x: 0.,
                y: 0.,
                w: ruled.width,
                h: ruled.height,
            },
            [240, 240, 240],
        ))
    }
    let mut bad = vec![];
    for scale in scales {
        for (name, page, partial) in [
            ("glyphs", &dense, true),
            ("ten pictures", &sheet(10), true),
            ("eight pictures", &sheet(8), false),
            ("fills", &ruled, true),
        ] {
            let t = Instant::now();
            let got = whole(page, scale).partial;
            if got != partial || t.elapsed() > LIMIT {
                bad.push(format!(
                    "{name} at scale {scale}: partial {got}, want {partial}, took {:?}",
                    t.elapsed()
                ))
            }
        }
    }
    assert!(bad.is_empty(), "omissions misreported:\n{}", bad.join("\n"));
    // Even a partial result has a usable bitmap.
    let rendered = whole(&dense, 1.);
    assert!(rendered.partial);
    assert!(!rendered.pixmap.data().is_empty());
}

/// A picture that does not fit is marked and skipped on its own. The pictures
/// after it are still drawn from what is left of the allowance.
#[test]
fn r1_one_oversized_picture_does_not_blank_the_rest() {
    let mut page = layout(&Document::default()).unwrap().remove(0);
    let full = Rect {
        x: 0.,
        y: 0.,
        w: page.width,
        h: page.height,
    };
    let blob: std::sync::Arc<[u8]> = png(64, 64).into();
    for _ in 0..9 {
        page.items.push(Item::Image(full, Some(blob.clone())))
    }
    let small = Rect {
        x: 10.,
        y: 10.,
        w: 50.,
        h: 50.,
    };
    page.items.push(Item::Image(small, Some(blob)));
    let r = whole(&page, 1.);
    assert!(r.partial, "the ninth page-sized picture was not reported");
    // The ninth copy is a placeholder over the eight drawn before it.
    let px = r.pixmap.pixel(300, 100).unwrap();
    assert!(
        px.red() > 200 && px.green() > 200 && px.blue() > 200 && px.red() < 250,
        "no placeholder where the picture was left out: {px:?}"
    );
    // The small picture after it is drawn.
    let px = r.pixmap.pixel(30, 30).unwrap();
    assert!(
        px.red() > 150 && px.green() < 80,
        "a later picture was dropped with the oversized one: {px:?}"
    );
}

fn encoded(image: image::DynamicImage) -> std::sync::Arc<[u8]> {
    let mut out = Cursor::new(vec![]);
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner().into()
}
/// The colour of a placeholder away from its diagonals.
fn marked(px: tiny_skia::PremultipliedColorU8) -> bool {
    px.red() > 200 && px.red() < 250 && px.green() > 200 && px.blue() > 200
}

/// A sound picture that needs more memory than the decoder may take is
/// content left out, and the page says so. A damaged picture is not.
#[test]
fn r5_sound_picture_over_the_decoder_limit_is_reported() {
    let deep = image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::new(2600, 2600);
    let slot = Rect {
        x: 100.,
        y: 100.,
        w: 200.,
        h: 100.,
    };
    for (name, blob) in [
        (
            "4096 by 4096 RGBA",
            encoded(image::DynamicImage::ImageRgba8(image::RgbaImage::new(
                4096, 4096,
            ))),
        ),
        (
            "2600 by 2600 RGBA with 16 bits a channel",
            encoded(image::DynamicImage::ImageRgba16(deep)),
        ),
    ] {
        assert!(
            blob.len() < 4 << 20,
            "{name}: fixture of {} bytes",
            blob.len()
        );
        let mut page = layout(&Document::default()).unwrap().remove(0);
        page.items.push(Item::Image(slot, Some(blob)));
        for scale in [0.25, 1.] {
            let r = whole(&page, scale);
            assert!(r.partial, "{name} was dropped without a report at {scale}");
        }
        let px = whole(&page, 1.).pixmap.pixel(150, 110).unwrap();
        assert!(marked(px), "{name}: no placeholder: {px:?}");
    }
    // A damaged file is the document's own fault and is not reported.
    let mut broken = png(64, 64);
    broken.truncate(48);
    let mut page = layout(&Document::default()).unwrap().remove(0);
    page.items.push(Item::Image(slot, Some(broken.into())));
    let r = whole(&page, 1.);
    assert!(!r.partial, "a damaged picture was reported as left out");
    assert!(marked(r.pixmap.pixel(150, 110).unwrap()));
}

/// A picture too large to decode takes nothing from the allowance of the
/// pictures after it.
#[test]
fn r5_picture_too_large_to_decode_leaves_the_allowance_alone() {
    let huge = encoded(image::DynamicImage::ImageLuma8(image::GrayImage::new(
        5000, 6000,
    )));
    let sound: std::sync::Arc<[u8]> = png(2000, 2000).into();
    let mut page = layout(&Document::default()).unwrap().remove(0);
    let slot = |y: f32| Rect {
        x: 100.,
        y,
        w: 200.,
        h: 100.,
    };
    page.items.push(Item::Image(slot(100.), Some(huge)));
    page.items.push(Item::Image(slot(300.), Some(sound)));
    let r = whole(&page, 1.);
    assert!(r.partial, "the oversized picture was not reported");
    let px = r.pixmap.pixel(150, 110).unwrap();
    assert!(
        marked(px),
        "no placeholder for the oversized picture: {px:?}"
    );
    let px = r.pixmap.pixel(150, 310).unwrap();
    assert!(
        px.red() > 150 && px.green() < 80,
        "the picture after an oversized one was not drawn: {px:?}"
    );
}

/// A sound picture the decoder turns away for its size gives back what it
/// was charged, so the pictures after it are still decoded.
#[test]
fn r6_picture_over_the_decoder_limit_is_refunded() {
    let bytes = encoded(image::DynamicImage::ImageRgba8(image::RgbaImage::new(
        4096, 4096,
    )));
    // Two separate pictures of 16.8 million pixels against an allowance of 32
    // million. Without the refund the first would leave 15,222,784 pixels, so
    // the last picture is 16 million: grey, which the decoder has room for.
    let (first, second): (std::sync::Arc<[u8]>, std::sync::Arc<[u8]>) =
        (bytes.to_vec().into(), bytes.to_vec().into());
    let sound = encoded(image::DynamicImage::ImageLuma8(
        image::GrayImage::from_pixel(4000, 4000, image::Luma([40])),
    ));
    let mut page = layout(&Document::default()).unwrap().remove(0);
    let slot = |y: f32| Rect {
        x: 100.,
        y,
        w: 200.,
        h: 100.,
    };
    page.items.push(Item::Image(slot(100.), Some(first)));
    page.items.push(Item::Image(slot(250.), Some(second)));
    page.items.push(Item::Image(slot(400.), Some(sound)));
    let r = whole(&page, 1.);
    assert!(r.partial);
    assert!(marked(r.pixmap.pixel(150, 110).unwrap()));
    assert!(marked(r.pixmap.pixel(150, 260).unwrap()));
    let px = r.pixmap.pixel(150, 410).unwrap();
    assert!(
        !marked(px) && px.red() < 80 && px.green() < 80 && px.alpha() == 255,
        "pictures that were never decoded used up the allowance: {px:?}"
    );
}

// ---------- 4. Glyph-dense pages ----------

#[test]
fn d4_exact_spacing_limits_extreme_overlap() {
    // A 1 pt pitch for 144 pt blocks can stack hundreds of large outlines
    // on a page, exhausting the raster allowance before all text is drawn.
    // Bound the actual work per page, without relying on runner speed.
    let text = "\u{2588}".repeat(1800);
    let body = format!(
        r#"<w:p><w:pPr><w:spacing w:line="20" w:lineRule="exact" w:after="0"/></w:pPr><w:r><w:rPr><w:sz w:val="288"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
    );
    let pages = layout(&parse(&doc(&body)).unwrap()).unwrap();
    assert!(pages.len() > 1 && !pages.last().unwrap().truncated);
    assert_eq!(all_text(&pages).trim(), text);
    // Letter with 72 pt margins has 648 pt of body height.
    assert!(pages.iter().all(|p| p.lines.len() <= 18));
    let full = pages.iter().max_by_key(|p| glyphs(p)).unwrap();
    for scale in [1., 2.] {
        assert!(!whole(full, scale).partial);
    }
    for pitch in [14, 10, 6] {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="{}" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>text</w:t></w:r></w:p>"#,
            pitch * 20
        );
        let pages = layout(&parse(&doc(&body)).unwrap()).unwrap();
        assert_eq!(pages[0].lines[0].bounds.h, pitch as f32);
    }
}

#[test]
fn d4_negative_indents_are_clamped_to_the_page() {
    let body = format!(
        r#"<w:p><w:pPr><w:ind w:left="-40000" w:right="-40000"/></w:pPr><w:r><w:t>{}</w:t></w:r></w:p>"#,
        "word ".repeat(600)
    );
    let pages = layout(&parse(&doc(&body)).unwrap()).unwrap();
    for l in pages.iter().flat_map(|p| &p.lines) {
        assert!(
            l.bounds.x >= -0.01 && l.bounds.x + l.bounds.w <= 612.01,
            "line outside the page: {:?}",
            l.bounds
        );
    }
    // A modest outdent into the margin is kept.
    let body = r#"<w:p><w:pPr><w:ind w:left="-720"/></w:pPr><w:r><w:t>out</w:t></w:r></w:p>"#;
    let pages = layout(&parse(&doc(body)).unwrap()).unwrap();
    assert_eq!(pages[0].lines[0].bounds.x, 36.);
}

#[test]
fn d4_single_page_of_huge_glyphs_is_bounded() {
    let mut body = String::new();
    for i in 0..700u32 {
        body.push_str(&format!(
            r#"<w:p><w:pPr><w:ind w:left="-40000" w:right="-40000"/><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="288"/><w:szCs w:val="288"/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
            rnd_arabic(400, 2000 + i, false)
        ));
    }
    let sect = r#"<w:pgSz w:w="48000" w:h="48000"/><w:pgMar w:left="720" w:right="720" w:top="720" w:bottom="720"/>"#;
    let bytes = pack(&[("word/document.xml", &word_sect(&body, sect))]);
    let t = Instant::now();
    let pages = layout(&parse(&bytes).unwrap()).unwrap();
    let laid = t.elapsed();
    let most = pages.iter().map(glyphs).max().unwrap();
    assert!(most <= 40_000, "{most} glyphs on one page");
    let t = Instant::now();
    whole(&pages[0], 1.);
    let drawn = t.elapsed();
    assert!(laid < LIMIT, "layout took {laid:?}");
    assert!(drawn < LIMIT, "render took {drawn:?}");
}

#[test]
fn d4_tiny_text_pages_have_a_glyph_cap() {
    let text: String = "Wm".repeat(30_000);
    let paras: String = (0..40)
        .map(|i| {
            format!(
                r#"<w:p><w:pPr><w:spacing w:line="20" w:lineRule="exact" w:after="0"/></w:pPr><w:r><w:rPr><w:sz w:val="8"/></w:rPr><w:t>{text}</w:t></w:r><w:r><w:t>{i}</w:t></w:r></w:p>"#
            )
        })
        .collect();
    let d = parse(&doc(&paras)).unwrap();
    let t = Instant::now();
    let pages = layout(&d).unwrap();
    let laid = t.elapsed();
    let most = pages.iter().map(glyphs).max().unwrap();
    assert!(most <= 40_000, "{most} glyphs on one page");
    let t = Instant::now();
    whole(&pages[0], 1.);
    let drawn = t.elapsed();
    assert!(laid < LIMIT, "layout took {laid:?}");
    assert!(drawn < LIMIT, "render took {drawn:?}");
    // The fullest page layout produces is drawn whole, as a thumbnail too.
    let full = pages.iter().max_by_key(|p| glyphs(p)).unwrap();
    for scale in [0.12, 0.5, 1., 2.] {
        assert!(
            !whole(full, scale).partial,
            "{} glyphs cut at scale {scale}",
            glyphs(full)
        );
    }
}

/// Glyphs that cannot touch the pixmap cost nothing, and one outline serves
/// every repeat of a glyph.
#[test]
fn d4_render_culls_and_bounds_host_glyph_lists() {
    let font = Font::resolve("", false, false);
    let id = font.face().glyph_index('W').unwrap().0;
    let glyph = |x: f32, size: f32| Glyph {
        font,
        size,
        fit: 1.,
        width_factor: 1.,
        id,
        byte: 0,
        x,
        y: 0.,
        advance: 0.,
        span: None,
        slant: false,
    };
    let mut page = layout(&Document::default()).unwrap().remove(0);
    page.items.push(Item::Glyphs {
        turn: Default::default(),
        origin: [5000., 5000.],
        glyphs: (0..300_000).map(|_| glyph(0., 144.)).collect(),
        color: [0, 0, 0],
    });
    page.items.push(Item::Glyphs {
        turn: Default::default(),
        origin: [100., 100.],
        glyphs: vec![glyph(0., 24.)],
        color: [0, 0, 0],
    });
    let t = Instant::now();
    let map = whole(&page, 1.).pixmap;
    let took = t.elapsed();
    assert!(
        map.pixels().iter().any(|p| p.red() < 100),
        "visible glyph was not drawn"
    );
    assert!(
        took < Duration::from_secs(SLOW),
        "off-page glyphs took {took:?}"
    );

    let mut page = layout(&Document::default()).unwrap().remove(0);
    page.items.push(Item::Glyphs {
        turn: Default::default(),
        origin: [100., 300.],
        glyphs: (0..300_000).map(|_| glyph(0., 144.)).collect(),
        color: [0, 0, 0],
    });
    let t = Instant::now();
    whole(&page, 1.);
    let took = t.elapsed();
    assert!(took < LIMIT, "300000 stacked glyphs took {took:?}");
}

// ---------- 5. Ordinary long documents ----------

#[test]
fn t5_typical_4000_paragraph_document_is_complete() {
    let run = |t: &str| {
        format!(
            r#"<w:r w:rsidRPr="00A1B2C3"><w:rPr><w:rFonts w:hint="cs"/><w:rtl/><w:lang w:bidi="ar-SA"/></w:rPr><w:t xml:space="preserve">{t}</w:t></w:r>"#
        )
    };
    let n = 4000;
    let mut body = String::new();
    for i in 0..n {
        body.push_str(r#"<w:p w:rsidR="00A1B2C3" w:rsidRDefault="00A1B2C3"><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr>"#);
        for w in ["هذه ", "فقرة ", "عادية ", "من ", "تقرير ", "سنوي "] {
            body.push_str(&run(w));
            body.push_str(r#"<w:proofErr w:type="gramStart"/>"#);
        }
        body.push_str(&run(&format!("رقم {i}")));
        body.push_str("</w:p>");
    }
    let d = parse(&doc(&body)).unwrap();
    assert!(!d.truncated, "parser truncated an ordinary document");
    let pages = layout(&d).unwrap();
    assert!(pages.iter().all(|p| !p.truncated), "layout truncated");
    assert!(all_text(&pages).contains(&format!("رقم {}\n", n - 1)));
}

// ---------- 6. External inventory ----------

fn externals(body: &str) -> Vec<String> {
    parse(&doc(body))
        .unwrap()
        .external
        .iter()
        .map(|s| s.to_string())
        .collect()
}
fn complex(instr: &str) -> String {
    format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{instr}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>result</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
    )
}

#[test]
fn e6_padded_field_instruction_is_read() {
    let pad = " ".repeat(5000);
    let got = externals(&format!(
        r#"<w:p><w:fldSimple w:instr='{pad}INCLUDEPICTURE "https://example.test/p.png"'/></w:p>"#
    ));
    assert_eq!(got, ["https://example.test/p.png"]);
}

#[test]
fn e6_switches_before_the_target_do_not_hide_it() {
    for (instr, want) in [
        (
            r#" HYPERLINK \l "top" "https://example.test/x" "#,
            "https://example.test/x",
        ),
        (
            r#" INCLUDEPICTURE \d "https://example.test/p.png" "#,
            "https://example.test/p.png",
        ),
        (
            r#" HYPERLINK \o "tip" "https://example.test/tip" "#,
            "https://example.test/tip",
        ),
        (
            r#" INCLUDETEXT \! "https://example.test/t.docx" "#,
            "https://example.test/t.docx",
        ),
        (
            r#" INCLUDEPICTURE \c PNG32 https://example.test/bare.png \* MERGEFORMAT "#,
            "https://example.test/bare.png",
        ),
    ] {
        assert_eq!(externals(&complex(instr)), [want], "{instr}");
    }
    // A bookmark link stays inside the document.
    assert!(externals(&complex(r#" HYPERLINK \l "top" "#)).is_empty());
}

#[test]
fn e6_every_fetching_field_is_listed() {
    for (instr, want) in [
        (
            r#" LINK Excel.Sheet.12 "\\\\example.test\\share\\book.xlsx" "Sheet1!R1C1" \a \f 4 \h "#,
            r"\\example.test\share\book.xlsx",
        ),
        (
            r#" DDEAUTO excel "\\\\example.test\\s\\a.xls" R1C1 "#,
            r"\\example.test\s\a.xls",
        ),
        (
            r#" DDE excel "https://example.test/dde.xls" R1C1 "#,
            "https://example.test/dde.xls",
        ),
        (
            r#" IMPORT "http://example.test/i.png" "#,
            "http://example.test/i.png",
        ),
        (
            r#" RD "https://example.test/chapter.docx" \f "#,
            "https://example.test/chapter.docx",
        ),
        (
            r#" INCLUDE "https://example.test/inc.docx" "#,
            "https://example.test/inc.docx",
        ),
        (
            r#" DATABASE \d "\\\\example.test\\data\\db.mdb" \s "SELECT * FROM t" "#,
            r"\\example.test\data\db.mdb",
        ),
    ] {
        assert_eq!(externals(&complex(instr)), [want], "{instr}");
    }
}

#[test]
fn e6_nested_fields_are_read() {
    // The inner field supplies the address of the outer one.
    let body = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> INCLUDEPICTURE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> QUOTE "https://example.test/nested.png" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:instrText> \d </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_eq!(externals(body), ["https://example.test/nested.png"]);
    // A field in the result of another one is still inventoried, across paragraphs.
    let body = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> IF 1 = 1 </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> INCLUDETEXT "https://example.test/inner.docx" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_eq!(externals(body), ["https://example.test/inner.docx"]);
}

#[test]
fn e6_odf_references_are_inventoried() {
    let styles = r#"<office:styles><draw:fill-image draw:name="bg" xlink:href="http://example.test/fill.png"/></office:styles>"#;
    let content = r#"<office:body><office:text><draw:frame text:anchor-type="page"><draw:image xlink:href="https://example.test/page.png"/></draw:frame><text:p>a<draw:frame><draw:object xlink:href="/srv/example/object"/></draw:frame><draw:frame><draw:object-ole xlink:href="https://example.test/ole"/></draw:frame><draw:frame><draw:plugin xlink:href="https://example.test/plugin"/></draw:frame><draw:frame><draw:applet xlink:href="https://example.test/applet"/></draw:frame><text:script script:language="JavaScript" xlink:href="https://example.test/s.js"/></text:p><text:p><draw:frame><draw:image xlink:href="Pictures/../../outside.png"/></draw:frame></text:p><text:p><draw:frame><draw:image xlink:href="Pictures/inside.png"/></draw:frame><draw:frame><draw:object xlink:href="./Object 1"/></draw:frame></text:p></office:text></office:body>"#;
    let d = parse(&odt(styles, content)).unwrap();
    let mut got: Vec<_> = d.external.iter().map(|s| s.to_string()).collect();
    got.sort();
    assert_eq!(
        got,
        [
            "/srv/example/object",
            "Pictures/../../outside.png",
            "http://example.test/fill.png",
            "https://example.test/applet",
            "https://example.test/ole",
            "https://example.test/page.png",
            "https://example.test/plugin",
            "https://example.test/s.js",
        ]
    );
}

/// Every ODF hyperlink is listed: on text, on a drawing, and in content that
/// is never laid out, such as a table of contents. One entry for each target.
#[test]
fn e8_odf_links_are_listed_wherever_they_are() {
    let content = r##"<office:body><office:text><text:table-of-content><text:index-body><text:p><text:a xlink:href="https://example.test/toc">entry</text:a></text:p></text:index-body></text:table-of-content><text:p><draw:a xlink:href="https://example.test/drawn"><draw:frame><draw:image xlink:href="Pictures/inside.png"/></draw:frame></draw:a><text:a xlink:href="https://example.test/text">one</text:a> and <text:a xlink:href="https://example.test/text">two</text:a><text:a xlink:href="#top">inside</text:a></text:p></office:text></office:body>"##;
    let d = parse(&odt("", content)).unwrap();
    let mut got: Vec<_> = d.external.iter().map(|s| s.to_string()).collect();
    got.sort();
    assert_eq!(
        got,
        [
            "https://example.test/drawn",
            "https://example.test/text",
            "https://example.test/toc",
        ]
    );
    // The link on the text still works where it is drawn.
    let pages = layout(&d).unwrap();
    assert!(pages[0]
        .items
        .iter()
        .any(|i| matches!(i, Item::Link(_, url) if &**url == "https://example.test/text")));
}

/// The value of a switch is not an address unless the switch names a file.
#[test]
fn e9_switch_values_are_not_addresses() {
    // A date picture with backslashes, alone and inside another field.
    assert!(externals(&complex(r#" DATE \@ "dd\MM\yyyy" "#)).is_empty());
    let nested = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> QUOTE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> DATE \@ "dd\MM\yyyy" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_eq!(externals(nested), [""; 0]);
    // A format switch on a field that does fetch: only the address is listed.
    assert_eq!(
        externals(&complex(
            r#" INCLUDEPICTURE "https://example.test/p.png" \* "a\b" \# "0\x" "#
        )),
        ["https://example.test/p.png"]
    );
    // A switch whose value is a file is still listed.
    assert_eq!(
        externals(&complex(
            r#" INCLUDETEXT "https://example.test/t.docx" \t "\\\\example.test\\xsl\\t.xsl" "#
        )),
        ["https://example.test/t.docx", r"\\example.test\xsl\t.xsl"]
    );
    // A plain argument that looks like a path is still listed.
    let nested = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> IF </w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> QUOTE "\\\\example.test\\share\\a.png" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_eq!(externals(nested), [r"\\example.test\share\a.png"]);
}

/// The connection string of a DATABASE field names its source, as the data
/// file switch does. The query is not an address.
#[test]
fn e9_database_connection_string_is_listed() {
    assert_eq!(
        externals(&complex(
            r#" DATABASE \c "Provider=Microsoft.ACE.OLEDB.12.0;Data Source=\\\\example.test\\share\\x.mdb" \s "SELECT * FROM t" "#
        )),
        [r"Provider=Microsoft.ACE.OLEDB.12.0;Data Source=\\example.test\share\x.mdb"]
    );
    assert_eq!(
        externals(&complex(
            r#" DATABASE \d "\\\\example.test\\data\\db.mdb" \c "DSN=Sales" \s "SELECT a\b FROM t" "#
        )),
        [r"\\example.test\data\db.mdb", "DSN=Sales"]
    );
}

/// A simple field inside the instruction of a complex field supplies an
/// argument of the outer field, as a nested complex field does.
#[test]
fn e9_simple_field_result_inside_an_instruction_is_read() {
    let body = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> INCLUDEPICTURE </w:instrText></w:r><w:fldSimple w:instr=" MERGEFIELD Photo "><w:r><w:t>https://example.test/merged.png</w:t></w:r></w:fldSimple><w:r><w:instrText> \d </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_eq!(externals(body), ["https://example.test/merged.png"]);
    // The same field in the result of the outer one is shown text, not an address.
    let body = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> QUOTE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:fldSimple w:instr=" MERGEFIELD Photo "><w:r><w:t>https://example.test/shown.png</w:t></w:r></w:fldSimple><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert!(externals(body).is_empty());
}

// ---------- Medium ----------

#[test]
fn m_table_wider_than_the_column_limit_is_clamped() {
    let cells: String = (0..70)
        .map(|i| format!("<w:tc><w:p><w:r><w:t>c{i};</w:t></w:r></w:p></w:tc>"))
        .collect();
    let d = parse(&doc(&format!(
        "<w:p><w:r><w:t>BEFORE</w:t></w:r></w:p><w:tbl><w:tr>{cells}</w:tr><w:tr><w:tc><w:tcPr><w:gridSpan w:val='70'/></w:tcPr><w:p><w:r><w:t>wide;</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>AFTER</w:t></w:r></w:p>"
    )))
    .expect("one wide table must not reject the document");
    assert!(d.truncated, "dropped cells not reported");
    let Block::Table(rows) = &d.blocks[1] else {
        panic!()
    };
    assert_eq!(rows[0].len(), 64);
    assert_eq!(rows[1].iter().map(|c| c.span).sum::<usize>(), 64);
    let cell = |row: usize, i: usize| rows[row][i].paragraphs[0].runs[0].text.as_str();
    assert_eq!(
        (cell(0, 0), cell(0, 63), cell(1, 0)),
        ("c0;", "c63;", "wide;")
    );
    let text = all_text(&layout(&d).unwrap());
    assert!(text.contains("BEFORE") && text.contains("AFTER"));
}

#[test]
fn m_long_list_marker_does_not_end_the_body() {
    let numbering = format!(
        r#"<w:numbering {NS}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="900"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="{}"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
        "%1".repeat(2000)
    );
    let body = r#"<w:p><w:r><w:t>BEFORE</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p><w:p><w:r><w:t>AFTER-1</w:t></w:r></w:p><w:p><w:r><w:t>AFTER-2</w:t></w:r></w:p>"#;
    let d = parse(&pack(&[
        ("word/document.xml", &word_sect(body, SECT)),
        ("word/numbering.xml", &numbering),
    ]))
    .unwrap();
    let text = all_text(&layout(&d).unwrap());
    for s in ["BEFORE", "•  item", "AFTER-1", "AFTER-2"] {
        assert!(text.contains(s), "{s:?} missing from {text:?}");
    }
}

fn kashidas(bytes: &[u8]) -> (usize, usize) {
    let pages = layout(&parse(bytes).unwrap()).unwrap();
    (
        pages[0].lines.len(),
        pages[0].lines.iter().map(|l| l.line.kashidas).sum(),
    )
}

#[test]
fn m_urdu_is_recognised_in_every_spelling() {
    let text = "یہ ایک مثال ہے کہ اردو متن میں کشیدہ نہیں ہونا چاہیے اور یہ لمبا جملہ ہے تاکہ سطر مکمل ہو سکے اور دوسری سطر پر جائے ".repeat(4);
    let mut bad = vec![];
    for attr in [
        r#"w:bidi="UR-PK""#,
        r#"w:bidi="ur_PK""#,
        r#"w:bidi="ur-PK""#,
        r#"w:val="UR-PK""#,
        r#"w:val="en-US" w:bidi="Ur""#,
    ] {
        let xml = format!(
            r#"<w:p><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:lang {attr}/><w:rtl/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        );
        let (lines, n) = kashidas(&doc(&xml));
        assert!(lines > 2);
        if n != 0 {
            bad.push(format!("{attr}: {n} kashidas"))
        }
    }
    for props in [
        r#"fo:language="ur" style:language-complex="ur""#,
        r#"fo:language="en" fo:country="US" style:language-complex="UR" style:country-complex="PK""#,
        r#"fo:language="ur""#,
    ] {
        let content = format!(
            r#"<office:automatic-styles><style:style style:name="U" style:family="paragraph"><style:paragraph-properties style:writing-mode="rl-tb" fo:text-align="justify"/><style:text-properties {props}/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="U">{text}</text:p></office:text></office:body>"#
        );
        let (lines, n) = kashidas(&odt("", &content));
        assert!(lines > 2);
        if n != 0 {
            bad.push(format!("ODF {props}: {n} kashidas"))
        }
    }
    assert!(bad.is_empty(), "Urdu stretched:\n{}", bad.join("\n"));
    // Arabic is still stretched.
    let xml = format!(
        r#"<w:p><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:lang w:bidi="AR-SA"/><w:rtl/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
        "هذه فقرة عربية طويلة تستخدم الكشيدة عند ضبط السطور في المستند ".repeat(6)
    );
    assert!(kashidas(&doc(&xml)).1 > 0);
}

/// The language is resolved for each run. An Urdu run inside an Arabic
/// default is not stretched, and the Arabic beside it still is.
#[test]
fn u5_run_language_overrides_the_paragraph_default() {
    let urdu = "یہ ایک مثال ہے کہ اردو متن میں کشیدہ نہیں ہونا چاہیے اور یہ لمبا جملہ ہے تاکہ سطر مکمل ہو سکے اور دوسری سطر پر جائے ".repeat(6);
    let arabic = "هذه فقرة عربية طويلة تستخدم الكشيدة عند ضبط السطور في المستند ".repeat(10);
    let run = |lang: &str, text: &str| {
        format!(r#"<w:r><w:rPr>{lang}<w:rtl/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    // Kashidas on the lines that hold only the first run, and only the second.
    let stretched = |default: &str, first: &str, second: &str| {
        let styles = format!(
            r#"<w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr><w:lang w:val="en-US" w:bidi="{default}"/></w:rPr></w:rPrDefault></w:docDefaults></w:styles>"#
        );
        let body = format!(
            r#"<w:p><w:pPr><w:bidi/><w:jc w:val="both"/></w:pPr>{}{}</w:p>"#,
            run(first, &arabic),
            run(second, &urdu)
        );
        let pages = layout(
            &parse(&pack(&[
                ("word/document.xml", &word_sect(&body, SECT)),
                ("word/styles.xml", &styles),
            ]))
            .unwrap(),
        )
        .unwrap();
        let mut count = [0, 0];
        let mut lines = [0, 0];
        for l in pages.iter().flat_map(|p| &p.lines) {
            let r = &l.line.range;
            let which = if r.end <= arabic.len() {
                0
            } else if r.start >= arabic.len() {
                1
            } else {
                continue;
            };
            count[which] += l.line.kashidas;
            lines[which] += 1
        }
        assert!(lines[0] > 2 && lines[1] > 2, "{lines:?} lines");
        count
    };
    let ur = r#"<w:lang w:bidi="ur-PK"/>"#;
    let ar = r#"<w:lang w:bidi="ar-SA"/>"#;
    // An Arabic default with an explicit Urdu run.
    let [a, u] = stretched("ar-SA", "", ur);
    assert!(a > 0 && u == 0, "Arabic default: Arabic {a}, Urdu {u}");
    // An Urdu default with an explicit Arabic run.
    let [a, u] = stretched("ur-PK", ar, "");
    assert!(a > 0 && u == 0, "Urdu default: Arabic {a}, Urdu {u}");
    // Both runs marked.
    let [a, u] = stretched("en-US", ar, ur);
    assert!(a > 0 && u == 0, "both marked: Arabic {a}, Urdu {u}");

    // The same in the text crate: the span's language wins over the paragraph's.
    let kashidas = |text: &str, span: Option<&'static str>, paragraph: Option<&'static str>| {
        let spans = [Span {
            range: 0..text.len(),
            style: Style {
                rtl: true,
                language: span,
                ..Default::default()
            },
        }];
        let options = Options {
            rtl: Some(true),
            justify: true,
            width: 400.,
            language: paragraph,
            ..Default::default()
        };
        nosos_text::layout(text, &spans, options)
            .unwrap()
            .iter()
            .map(|l| l.kashidas)
            .sum::<usize>()
    };
    assert_eq!(kashidas(&urdu, Some("ur-PK"), Some("ar")), 0);
    assert_eq!(kashidas(&urdu, None, Some("ur")), 0);
    assert!(kashidas(&arabic, Some("ar"), Some("ur")) > 0);
    assert!(kashidas(&arabic, None, Some("ar")) > 0);
}

// ---------- Low ----------

#[test]
fn l_rtl_first_line_indent_stays_inside_the_margin() {
    let body = format!(
        r#"<w:p><w:pPr><w:bidi/><w:jc w:val="right"/><w:ind w:firstLine="1440"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
        "كلمة ".repeat(60)
    );
    let pages = layout(&parse(&doc(&body)).unwrap()).unwrap();
    let first = pages[0].lines[0].bounds;
    assert!(first.x >= 71.99, "first line starts at {}", first.x);
    // A left-to-right first line pushed to the right edge stays inside as well.
    let body = format!(
        r#"<w:p><w:pPr><w:jc w:val="right"/><w:ind w:firstLine="1440"/></w:pPr><w:r><w:t>{}</w:t></w:r></w:p>"#,
        "word ".repeat(60)
    );
    let pages = layout(&parse(&doc(&body)).unwrap()).unwrap();
    let first = pages[0].lines[0].bounds;
    assert!(
        first.x + first.w <= 540.01,
        "first line ends at {}",
        first.x + first.w
    );
    // The default right-aligned first line is indented from the right.
    let body = format!(
        r#"<w:p><w:pPr><w:bidi/><w:ind w:firstLine="1440"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>{}</w:t></w:r></w:p>"#,
        "كلمة ".repeat(60)
    );
    let pages = layout(&parse(&doc(&body)).unwrap()).unwrap();
    let (first, second) = (pages[0].lines[0].bounds, pages[0].lines[1].bounds);
    assert!((first.x + first.w - 468.).abs() < 0.01);
    assert!((second.x + second.w - 540.).abs() < 0.01);
}

#[test]
fn l_line_elided_to_the_ellipsis_keeps_its_metrics() {
    let options = Options {
        width: 2.,
        ellipsis: true,
        ..Default::default()
    };
    let line = nosos_text::measure("مرحبا بالعالم", &[], options).unwrap();
    assert!(line.truncated);
    assert_eq!(line.glyphs.len(), 1);
    assert!(
        line.metrics.ascent > 0. && line.metrics.descent > 0.,
        "ellipsis line has no height: {:?}",
        line.metrics
    );
}

#[test]
fn l_document_default_bold_survives_a_table_and_paragraph_style() {
    let styles = r#"<w:styles xmlns:w="w"><w:docDefaults><w:rPrDefault><w:rPr><w:b/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="table" w:styleId="T"><w:tblPr/></w:style><w:style w:type="paragraph" w:styleId="P"><w:rPr><w:b/></w:rPr></w:style><w:style w:type="character" w:styleId="C"><w:rPr><w:b/></w:rPr></w:style><w:style w:type="table" w:styleId="TB"><w:rPr><w:b/></w:rPr></w:style></w:styles>"#;
    let cell = |table: &str, run: &str| {
        let xml = format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="{table}"/></w:tblPr><w:tr><w:tc><w:p><w:pPr><w:pStyle w:val="P"/></w:pPr><w:r>{run}<w:t>X</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#
        );
        let d = parse(&pack(&[
            ("word/document.xml", &word_sect(&xml, SECT)),
            ("word/styles.xml", styles),
        ]))
        .unwrap();
        let Block::Table(rows) = &d.blocks[0] else {
            panic!()
        };
        rows[0][0].paragraphs[0].runs[0].format.bold
    };
    assert!(
        cell("T", ""),
        "default bold toggled off by a paragraph style"
    );
    assert!(
        cell("T", r#"<w:rPr><w:rStyle w:val="C"/></w:rPr>"#),
        "default bold toggled off by a character style"
    );
    // Two style layers still toggle against each other.
    let plain = r#"<w:styles xmlns:w="w"><w:style w:type="table" w:styleId="TB"><w:rPr><w:b/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="P"><w:rPr><w:b/></w:rPr></w:style></w:styles>"#;
    let xml = r#"<w:tbl><w:tblPr><w:tblStyle w:val="TB"/></w:tblPr><w:tr><w:tc><w:p><w:pPr><w:pStyle w:val="P"/></w:pPr><w:r><w:t>X</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let d = parse(&pack(&[
        ("word/document.xml", &word_sect(xml, SECT)),
        ("word/styles.xml", plain),
    ]))
    .unwrap();
    let Block::Table(rows) = &d.blocks[0] else {
        panic!()
    };
    assert!(!rows[0][0].paragraphs[0].runs[0].format.bold);
}

#[test]
fn l_start_and_end_table_borders_are_drawn() {
    let sides = |table: &str, cell: &str| {
        let xml = format!(
            r#"<w:tbl><w:tblPr>{table}</w:tblPr><w:tr><w:tc><w:tcPr>{cell}</w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#
        );
        let d = parse(&doc(&xml)).unwrap();
        let Block::Table(rows) = &d.blocks[0] else {
            panic!()
        };
        rows[0][0].sides.map(|side| side.map(|b| b.color))
    };
    let (red, blue) = (Some([255, 0, 0]), Some([0, 0, 255]));
    let borders =
        r#"<w:start w:val="single" w:color="FF0000"/><w:end w:val="single" w:color="0000FF"/>"#;
    // [top, right, bottom, left]
    assert_eq!(
        sides(&format!("<w:tblBorders>{borders}</w:tblBorders>"), ""),
        [None, blue, None, red]
    );
    assert_eq!(
        sides(
            &format!("<w:bidiVisual/><w:tblBorders>{borders}</w:tblBorders>"),
            ""
        ),
        [None, red, None, blue]
    );
    assert_eq!(
        sides("", &format!("<w:tcBorders>{borders}</w:tcBorders>")),
        [None, blue, None, red]
    );
    assert_eq!(
        sides(
            "<w:bidiVisual/>",
            &format!("<w:tcBorders>{borders}</w:tcBorders>")
        ),
        [None, red, None, blue]
    );
}
