// SPDX-License-Identifier: MPL-2.0
//! Markdown, plain text and the OpenDocument family, read and written in
//! their own formats.

use nosos_core::{
    edit::{list_kind, DocPos, DocRange, EditSession},
    error_kind, parse, parse_as, parse_markdown, parse_text,
    write::{
        write_as, write_docx, write_fodt, write_markdown, write_odt, write_ott, write_text,
        ExportFormat,
    },
    Block, Document, DocumentFormat, ErrorKind, Paragraph,
};
use std::io::{Read, Write};

fn md(text: &str) -> Document {
    parse_markdown(text.as_bytes()).unwrap()
}
fn paragraph(doc: &Document, index: usize) -> &Paragraph {
    match &doc.blocks[index] {
        Block::Paragraph(p) => p,
        other => panic!("expected a paragraph, not {other:?}"),
    }
}
fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
    doc.blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(&**p),
            _ => None,
        })
        .collect()
}
/// What the user typed, without the marks of lists.
fn words(p: &Paragraph) -> String {
    p.runs
        .iter()
        .filter(|r| !r.format.generated_marker)
        .map(|r| r.text.as_str())
        .collect()
}
fn table(doc: &Document) -> &Vec<Vec<nosos_core::Cell>> {
    doc.blocks
        .iter()
        .find_map(|b| match b {
            Block::Table(rows) => Some(rows),
            _ => None,
        })
        .unwrap()
}
/// Written from the document alone, as for one that was never in a file.
fn fresh(doc: &Document) -> String {
    let mut doc = doc.clone();
    doc.text_file = None;
    String::from_utf8(write_markdown(&doc).unwrap()).unwrap()
}

// ---------------------------------------------------------------- Markdown

#[test]
fn markdown_headings_map_to_heading_styles_in_both_syntaxes() {
    let doc = md(
        "# One\n\n## Two ##\n\n###### Six\n\nSetext\n===\n\nSecond\n---\n\n#tag\n\n####### seven\n",
    );
    let levels: Vec<_> = paragraphs(&doc)
        .iter()
        .map(|p| (p.format.heading, words(p)))
        .collect();
    assert_eq!(
        levels,
        [
            (1, "One".into()),
            (2, "Two".into()),
            (6, "Six".into()),
            (1, "Setext".into()),
            (2, "Second".into()),
            (0, "#tag".into()),
            (0, "####### seven".to_owned()),
        ]
    );
    assert_eq!(&*paragraph(&doc, 0).format.style_id, "Heading1");
    // A heading looks like one that was made in the editor.
    assert!(paragraph(&doc, 0).runs[0].format.bold);
    assert_eq!(paragraph(&doc, 0).runs[0].format.size, Some(20.));
}

#[test]
fn markdown_inline_marks_become_runs() {
    let doc = md("plain **bold** *it* ~~gone~~ `code *x*` ***both*** [site](https://example.org/a?b=1&c=2) end");
    let p = paragraph(&doc, 0);
    let run = |text: &str| {
        &p.runs
            .iter()
            .find(|r| r.text == text)
            .unwrap_or_else(|| panic!("{text} in {:?}", p.runs))
            .format
    };
    assert!(run("bold").bold && !run("bold").italic);
    assert!(run("it").italic && !run("it").bold);
    assert!(run("gone").strike);
    assert_eq!(&*run("code *x*").font, "Courier New");
    assert!(run("both").bold && run("both").italic);
    assert_eq!(
        run("site").link.as_deref(),
        Some("https://example.org/a?b=1&c=2")
    );
    assert_eq!(words(p), "plain bold it gone code *x* both site end");
}

#[test]
fn markdown_emphasis_follows_commonmark_flanking() {
    for (source, text, marked) in [
        ("snake_case_name", "snake_case_name", ""),
        ("2 * 3 * 4", "2 * 3 * 4", ""),
        ("in*tra*word", "intraword", "tra"),
        ("**unclosed", "**unclosed", ""),
        ("*a **b* c**", "a b c", "a b c"),
        ("\\*literal\\*", "*literal*", ""),
        ("كلمة*مائلة*هنا", "كلمةمائلةهنا", "مائلة"),
    ] {
        let doc = md(source);
        let p = paragraph(&doc, 0);
        assert_eq!(words(p), text, "{source}");
        let italic: String = p
            .runs
            .iter()
            .filter(|r| r.format.italic)
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(italic, marked, "{source}");
    }
}

#[test]
fn markdown_direction_is_that_of_each_paragraph() {
    let doc = md("# عنوان عربي\n\nEnglish text\n\nنص عربي مع **English**\n\n- بند\n- item\n\n> اقتباس\n\n`npm` ثم نص\n");
    let found: Vec<_> = paragraphs(&doc)
        .iter()
        .map(|p| (p.format.bidi, p.format.rtl))
        .collect();
    let (rtl, ltr) = ((Some(true), true), (Some(false), false));
    assert_eq!(found, [rtl, ltr, rtl, rtl, ltr, rtl, rtl]);
    let mixed = paragraph(&doc, 2);
    assert!(
        mixed
            .runs
            .iter()
            .find(|r| r.text.contains("نص"))
            .unwrap()
            .format
            .rtl
    );
    assert!(
        !mixed
            .runs
            .iter()
            .find(|r| r.text == "English")
            .unwrap()
            .format
            .rtl
    );
    assert_eq!(doc.section.rtl, Some(true));
}

#[test]
fn markdown_lists_nest_number_and_carry_tasks() {
    let doc = md("- one\n  - deep\n    1. first\n    2. second\n- [ ] open\n- [x] done\n\n3. three\n4. four\n");
    let found: Vec<_> = paragraphs(&doc)
        .iter()
        .map(|p| (list_kind(&doc, p), p.format.level, words(p)))
        .collect();
    assert_eq!(
        found,
        [
            ("bullet", 0, "one".to_owned()),
            ("bullet", 1, "deep".into()),
            ("decimal", 2, "first".into()),
            ("decimal", 2, "second".into()),
            ("bullet", 0, "☐ open".into()),
            ("bullet", 0, "☑ done".into()),
            ("decimal", 0, "three".into()),
            ("decimal", 0, "four".into()),
        ]
    );
    let mark = |i: usize| paragraph(&doc, i).runs[0].text.trim().to_owned();
    assert_eq!(mark(3), "2.");
    assert_eq!((mark(6), mark(7)), ("3.".into(), "4.".into()));
}

#[test]
fn markdown_blocks_keep_their_meaning_through_word_and_back() {
    let source = "> quoted\n> > deeper\n\n```rust\nfn main() {\n\n    println!(\"*x*\");\n}\n```\n\n---\n\nafter\n";
    let doc = md(source);
    let out = fresh(&doc);
    assert_eq!(out, "> quoted\n>\n> > deeper\n\n```rust\nfn main() {\n\n    println!(\"*x*\");\n}\n```\n\n---\n\nafter\n");
    // Many edits write a Word package and read it back.
    let word = parse(&write_docx(&doc).unwrap()).unwrap();
    assert_eq!(fresh(&word), out);
}

#[test]
fn markdown_tables_keep_header_and_alignment() {
    let doc = md("| Name | Qty | Price | Note |\n|:-----|:---:|------:|------|\n| a \\| b | **2** | 3 | `x` |\n| short |\n");
    let rows = table(&doc);
    assert_eq!((rows.len(), rows[0].len()), (3, 4));
    assert!(rows[0].iter().all(|c| c.header_row));
    assert!(rows[1].iter().all(|c| !c.header_row));
    let align = |c: usize| rows[1][c].paragraphs[0].format.align.to_string();
    assert_eq!(
        [align(0), align(1), align(2), align(3)],
        ["left", "center", "right", ""]
    );
    assert_eq!(words(&rows[1][0].paragraphs[0]), "a | b");
    assert_eq!(
        fresh(&doc),
        "| Name | Qty | Price | Note |\n| :--- | :---: | ---: | --- |\n| a \\| b | **2** | 3 | `x` |\n| short |  |  |  |\n"
    );
    // An Arabic table reads from the right, and the source says the same.
    let arabic = "| الاسم | العدد |\n| ---: | :--- |\n| قلم | 2 |\n";
    let doc = md(arabic);
    assert!(table(&doc)[0][0].mirrored);
    assert_eq!(fresh(&doc), arabic);
}

#[test]
fn markdown_written_from_scratch_is_stable() {
    for source in [
        "# Title\n\nText with **bold *and italic***, `code` and [a link](https://example.org).\n",
        "- one\n- two\n  - three\n\n1. first\n2. second\n",
        "5. five\n6. six\n",
        "- [ ] open\n- [x] done\n",
        "- item\n\n  second paragraph\n\n  ```\n  code\n  ```\n- next\n",
        "line one\\\nline two\n",
        "H~2~O is not used, H<sub>2</sub>O and m<sup>2</sup> are\n",
        "<https://example.org> and <mailto:a@example.org>\n",
        "1\\. not a list, \\# not a heading, 5 * 3, a_b_c, \\*stars\\*\n",
        "`` a`b `` and &amp;amp;\n",
        "~~~~\n",
        "نص **غامق** و*مائل*\n\n- بند أول\n- بند ثانٍ\n",
    ] {
        let once = fresh(&md(source));
        let twice = fresh(&md(&once));
        assert_eq!(once, twice, "{source}");
        let read = |s: &str| {
            paragraphs(&md(s))
                .iter()
                .map(|p| words(p))
                .collect::<Vec<_>>()
        };
        assert_eq!(read(source), read(&once), "{source} became {once}");
    }
}

#[test]
fn markdown_emphasis_beside_letters_and_signs_survives() {
    // Bold text that ends in a sign, with a letter right after it.
    let mut e = EditSession::new_blank(false);
    let bold = nosos_core::Format {
        bold: true,
        ..Default::default()
    };
    let at = e
        .insert_text(DocPos::new(0, 0), "\"word\"", Some(&bold), false)
        .unwrap();
    e.insert_text(at, "tail", Some(&Default::default()), false)
        .unwrap();
    let out = fresh(e.document());
    let again = md(&out);
    let p = paragraph(&again, 0);
    assert_eq!(words(p), "\"word\"tail", "{out}");
    let marked: String = p
        .runs
        .iter()
        .filter(|r| r.format.bold)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(marked, "\"word\"", "{out}");
}

#[test]
fn an_unchanged_markdown_file_is_written_as_it_was() {
    let source = "Title\n=====\n\n* star\n* bullets\n\nA paragraph\nwrapped by hand with [a ref][r].\n\n\n[r]: https://example.org \"Tip\"\n\n<div align=\"center\">\n  <b>raw</b>\n</div>\n\n~~~ sh\nls\n~~~\n";
    let mut e = EditSession::open_markdown(source.as_bytes()).unwrap();
    assert_eq!(
        String::from_utf8(write_markdown(e.document()).unwrap()).unwrap(),
        source
    );
    // Only the paragraph that was edited changes.
    e.insert_text(DocPos::new(3, 0), "Now: ", None, false)
        .unwrap();
    let out = String::from_utf8(write_markdown(e.document()).unwrap()).unwrap();
    assert!(out.starts_with("Title\n=====\n\n* star\n* bullets\n\nNow: A paragraph wrapped by hand with [a ref](https://example.org).\n"), "{out}");
    assert!(
        out.ends_with("<div align=\"center\">\n  <b>raw</b>\n</div>\n\n~~~ sh\nls\n~~~\n"),
        "{out}"
    );
}

#[test]
fn markdown_keeps_line_endings_and_the_byte_order_mark() {
    let source = "\u{feff}# A\r\n\r\ntext\r\n";
    let mut e = EditSession::open_markdown(source.as_bytes()).unwrap();
    assert_eq!(write_markdown(e.document()).unwrap(), source.as_bytes());
    e.insert_text(DocPos::new(1, 4), "!", None, false).unwrap();
    assert_eq!(
        String::from_utf8(write_markdown(e.document()).unwrap()).unwrap(),
        "\u{feff}# A\r\n\r\ntext!\r\n"
    );
}

#[test]
fn raw_html_front_matter_and_unsafe_links_stay_inert_text() {
    let source = "---\ntitle: x\n---\n\n<script>alert(1)</script>\n\n[run](javascript:alert(1)) <b onclick=\"x\">y</b> ![p](file:///etc/x.png) [rel](other.md)\n";
    let doc = md(source);
    for p in paragraphs(&doc) {
        for r in &p.runs {
            assert!(r.format.link.is_none(), "{:?}", r.format.link);
            assert!(r.picture.is_none());
        }
    }
    // Nothing is lost, and nothing is escaped into something else.
    assert_eq!(fresh(&doc), source);
    let html = nosos_core::write::export_text(&doc, ExportFormat::Html).unwrap();
    assert!(!html.contains("<script>") && !html.contains("javascript:alert(1)\""));
}

#[test]
fn markdown_pictures_travel_as_data() {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let source = format!("before ![وصف](data:image/png;base64,{PNG}) after\n");
    let doc = md(&source);
    let p = paragraph(&doc, 0);
    let picture = p.runs.iter().find_map(|r| r.picture.as_ref()).unwrap();
    assert_eq!(&*picture.alt, "وصف");
    assert!(picture.data.as_ref().unwrap().starts_with(b"\x89PNG"));
    assert_eq!(fresh(&doc), source);
    // The picture is there in the other formats too.
    for bytes in [write_docx(&doc).unwrap(), write_odt(&doc).unwrap()] {
        let read = parse(&bytes).unwrap();
        assert!(paragraphs(&read)
            .iter()
            .any(|p| p.runs.iter().any(|r| r.picture.is_some())));
    }
}

#[test]
fn hostile_markdown_is_bounded() {
    let deep = ">".repeat(50_000) + " x";
    let lists = (0..2_000)
        .map(|i| format!("{}- x\n", "  ".repeat(i % 300)))
        .collect::<String>();
    for source in [
        deep,
        lists,
        "[".repeat(60_000),
        "![".repeat(40_000),
        "*a_".repeat(30_000),
        "`".repeat(300) + &"`a``b".repeat(20_000),
        "<!--".repeat(30_000),
        "<a ".repeat(30_000),
        "[a](<".repeat(20_000),
        "|".repeat(5_000) + "\n" + &"|-".repeat(5_000),
        "&#".repeat(50_000),
    ] {
        let start = std::time::Instant::now();
        // Read or refused, but never slow and never a crash.
        if let Err(error) = parse_markdown(source.as_bytes()) {
            assert_eq!(error_kind(error), ErrorKind::Limit, "{error}");
        }
        // The bound is for a release build. A debug build is many times slower.
        let most = if cfg!(debug_assertions) { 600 } else { 20 };
        assert!(start.elapsed().as_secs() < most, "{source:.20}");
    }
    for bytes in [&b"\xff\xfe\x00"[..], b"a\0b", b"\x1b[31m"] {
        assert_eq!(
            error_kind(parse_markdown(bytes).unwrap_err()),
            ErrorKind::Corrupt
        );
    }
}

#[test]
fn an_edited_word_document_becomes_markdown_with_its_notes() {
    let mut e = EditSession::new_blank(false);
    e.insert_text(DocPos::new(0, 0), "a < b & c | d", None, false)
        .unwrap();
    let word = parse(&write_docx(e.document()).unwrap()).unwrap();
    let out = fresh(&word);
    assert_eq!(words(paragraph(&md(&out), 0)), "a < b & c | d");
}

// -------------------------------------------------------------- Plain text

#[test]
fn plain_text_is_written_byte_for_byte() {
    for source in [
        "one\ntwo\n",
        "one\r\nسطر عربي\r\n\r\nlast",
        "\u{feff}bom\n",
        "",
        "\ttab  spaces\n",
    ] {
        let doc = parse_text(source.as_bytes()).unwrap();
        assert_eq!(doc.format, DocumentFormat::PlainText);
        assert_eq!(write_text(&doc).unwrap(), source.as_bytes(), "{source:?}");
    }
    let doc = parse_text("left\nسطر\n".as_bytes()).unwrap();
    assert_eq!(paragraph(&doc, 0).format.bidi, Some(false));
    assert_eq!(paragraph(&doc, 1).format.bidi, Some(true));
    // UTF-16, as older versions of Notepad save it.
    let wide: Vec<u8> = "\u{feff}نص\r\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(words(paragraph(&parse_text(&wide).unwrap(), 0)), "نص");
    assert_eq!(
        error_kind(parse_text(b"\xc7\xe1\xda").unwrap_err()),
        ErrorKind::Corrupt
    );
}

// ------------------------------------------------------------ OpenDocument

const OFFICE: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0""#;
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAA\nDUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn flat(mimetype: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document {OFFICE} office:version="1.3" office:mimetype="{mimetype}">
<office:meta><dc:title>عنوان</dc:title></office:meta>
<office:styles><style:style style:name="Named" style:family="paragraph"><style:text-properties fo:font-size="13pt"/></style:style></office:styles>
<office:automatic-styles>
<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Named"><style:paragraph-properties style:writing-mode="rl-tb"/></style:style>
<style:style style:name="H1" style:family="paragraph"><style:text-properties fo:font-weight="bold"/></style:style>
<style:page-layout style:name="L"><style:page-layout-properties fo:page-width="595pt" fo:page-height="842pt" fo:margin="50pt"/></style:page-layout>
</office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="L"><style:header><text:p text:style-name="H1">ترويسة</text:p></style:header></style:master-page></office:master-styles>
<office:body><office:text>
<text:tracked-changes text:track-changes="false"><text:changed-region text:id="c1"><text:insertion><office:change-info><dc:creator>A</dc:creator><dc:date>2026-01-01T00:00:00</dc:date></office:change-info></text:insertion></text:changed-region></text:tracked-changes>
<text:p text:style-name="P1">نص <text:change-start text:change-id="c1"/>مضاف<text:change-end text:change-id="c1"/> و<text:a xlink:type="simple" xlink:href="https://example.org">رابط</text:a></text:p>
<text:p><draw:frame text:anchor-type="as-char" svg:width="20pt" svg:height="10pt"><draw:image><office:binary-data>{PIXEL}</office:binary-data></draw:image></draw:frame></text:p>
<table:table table:name="T"><table:table-column table:number-columns-repeated="2"/><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table>
<text:p>end</text:p>
</office:text></office:body></office:document>"#
    )
}
const TEXT: &str = "application/vnd.oasis.opendocument.text";

fn check_flat(doc: &Document) {
    let all = paragraphs(doc);
    assert_eq!(all[0].format.bidi, Some(true));
    assert!(
        words(all[0]).contains("نص مضاف ورابط"),
        "{:?}",
        words(all[0])
    );
    assert!(doc.has_revisions);
    assert!(all[0]
        .runs
        .iter()
        .any(|r| r.format.link.as_deref() == Some("https://example.org")));
    assert_eq!(all[0].runs[0].format.size, Some(13.));
    let picture = all
        .iter()
        .flat_map(|p| &p.runs)
        .find_map(|r| r.picture.as_ref())
        .unwrap();
    assert!(picture.data.as_ref().unwrap().starts_with(b"\x89PNG"));
    assert_eq!(table(doc)[0].len(), 2);
    assert!(doc
        .header
        .iter()
        .chain(doc.running.values().flatten())
        .any(|p| words(p) == "ترويسة"));
    assert_eq!(doc.properties.title, "عنوان");
}

#[test]
fn a_flat_file_is_read_edited_and_written_flat() {
    let source = flat(TEXT);
    let mut e = EditSession::open(source.as_bytes()).unwrap();
    assert_eq!(e.document().format, DocumentFormat::FlatOpenDocument);
    check_flat(e.document());
    let last = e.document().blocks.len() - 1;
    e.insert_text(DocPos::new(last, 0), "النهاية ", None, false)
        .unwrap();
    let saved = write_fodt(e.document()).unwrap();
    let text = std::str::from_utf8(&saved).unwrap();
    assert!(text.starts_with("<?xml") && text.contains("<office:document "));
    assert!(text.contains(&format!(r#"office:mimetype="{TEXT}""#)));
    assert!(text.contains("<office:binary-data>") && !text.contains("Pictures/"));
    // The named style and the tracked change are as they were.
    assert!(text.contains(r#"style:name="Named""#) && text.contains("changed-region"));
    let again = parse(&saved).unwrap();
    assert_eq!(again.format, DocumentFormat::FlatOpenDocument);
    check_flat(&again);
    assert_eq!(words(paragraphs(&again).last().unwrap()), "النهاية end");
    // Saving again changes nothing more.
    assert_eq!(write_fodt(&again).unwrap(), saved);
}

fn mimetype(package: &[u8]) -> (String, String) {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(package)).unwrap();
    let mut read = |name: &str| {
        let mut out = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
        out
    };
    let own = read("mimetype");
    let manifest = read("META-INF/manifest.xml");
    let tree = roxmltree::Document::parse(&manifest).unwrap();
    let root = tree
        .root_element()
        .children()
        .find(|n| {
            n.attributes()
                .any(|a| a.name() == "full-path" && a.value() == "/")
        })
        .unwrap();
    let kind = root
        .attributes()
        .find(|a| a.name() == "media-type")
        .unwrap();
    (own, kind.value().to_owned())
}

#[test]
fn the_opendocument_family_converts_both_ways() {
    let source = flat(TEXT);
    let doc = parse(source.as_bytes()).unwrap();
    let template_type = format!("{TEXT}-template");
    let odt = write_odt(&doc).unwrap();
    assert_eq!(mimetype(&odt), (TEXT.into(), TEXT.into()));
    let ott = write_ott(&doc).unwrap();
    assert_eq!(mimetype(&ott), (template_type.clone(), template_type));
    for (bytes, format) in [
        (&odt, DocumentFormat::OpenDocument),
        (&ott, DocumentFormat::OpenDocumentTemplate),
    ] {
        let read = parse(bytes).unwrap();
        assert_eq!(read.format, format);
        check_flat(&read);
        check_flat(&parse(&write_fodt(&read).unwrap()).unwrap());
    }
    // A template that is saved as a document is one, in both places.
    let back = write_odt(&parse(&ott).unwrap()).unwrap();
    assert_eq!(mimetype(&back), (TEXT.into(), TEXT.into()));
}

#[test]
fn styles_of_the_header_and_the_body_do_not_mix_in_a_flat_file() {
    // In a package both parts may use one name for two looks.
    let content = format!(
        r#"<office:document-content {OFFICE}><office:automatic-styles><style:style style:name="P1" style:family="paragraph"><style:text-properties fo:font-size="30pt"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">body</text:p></office:text></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<office:document-styles {OFFICE}><office:automatic-styles><style:style style:name="P1" style:family="paragraph"><style:text-properties fo:font-size="8pt"/></style:style><style:page-layout style:name="L"><style:page-layout-properties fo:page-width="595pt" fo:page-height="842pt"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="L"><style:header><text:p text:style-name="P1">head</text:p></style:header></style:master-page></office:master-styles></office:document-styles>"#
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, data) in [
        ("mimetype", TEXT),
        ("content.xml", &content),
        ("styles.xml", &styles),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    let package = zip.finish().unwrap().into_inner();
    let doc = parse(&package).unwrap();
    let again = parse(&write_fodt(&doc).unwrap()).unwrap();
    assert_eq!(paragraph(&again, 0).runs[0].format.size, Some(30.));
    let head = again
        .header
        .iter()
        .chain(again.running.values().flatten())
        .find(|p| words(p) == "head")
        .unwrap();
    assert_eq!(head.runs[0].format.size, Some(8.));
}

#[test]
fn hostile_flat_files_are_refused() {
    let sheet = flat("application/vnd.oasis.opendocument.spreadsheet");
    let bomb = format!(
        "<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"b\">]><office:document {OFFICE} office:mimetype=\"{TEXT}\"/>"
    );
    let broken = flat(TEXT).replace("iVBORw0", "!!!!");
    for (source, kind) in [
        (sheet, ErrorKind::Unsupported),
        (bomb.clone(), ErrorKind::Unsupported),
        (broken, ErrorKind::Corrupt),
        ("<office:document".to_owned(), ErrorKind::Corrupt),
    ] {
        let error = parse_as(source.as_bytes(), "fodt").unwrap_err();
        assert_eq!(error_kind(error), kind, "{error}");
    }
    // Its entities are not looked at: the declaration alone is refused.
    let error = parse_as(bomb.as_bytes(), "fodt").unwrap_err();
    assert_eq!(error, "DTD disabled");
}

#[test]
fn an_element_with_many_attributes_is_refused_before_they_are_compared() {
    let many: String = (0..50_000).map(|i| format!(" a{i}=\"\"")).collect();
    let with = |attributes: &str| {
        let source = flat(TEXT).replace("<text:p>end", &format!("<text:p{attributes}>end"));
        error_kind(parse_as(source.as_bytes(), "fodt").unwrap_err())
    };
    assert_eq!(with(&many), ErrorKind::Limit);
    // A name that comes twice hides those after it from the count. The strict
    // parser stops at the name itself.
    let hidden = format!(" b=\"\" b=\" c='\"{many} d=\"'\"");
    assert_eq!(with(&hidden), ErrorKind::Corrupt);
}

#[test]
fn a_picture_in_a_flat_file_is_measured_before_it_is_decoded() {
    // Not base64: decoding it would say that the file is damaged.
    let huge = "!".repeat(24 * 1024 * 1024 / 3 * 4 + 4);
    let source = flat(TEXT).replace(PIXEL, &huge);
    let error = parse_as(source.as_bytes(), "fodt").unwrap_err();
    assert_eq!(error_kind(error), ErrorKind::Limit, "{error}");
}

// ------------------------------------------------------------- All of them

#[test]
fn every_format_opens_and_saves_as_itself() {
    let mut e = EditSession::new_blank(true);
    e.insert_text(DocPos::new(0, 0), "نص canary", None, false)
        .unwrap();
    for ext in ["docx", "odt", "ott", "fodt", "rtf", "md", "markdown", "txt"] {
        let format = DocumentFormat::from_extension(ext).unwrap();
        let bytes = write_as(e.document(), format).unwrap();
        let mut own = EditSession::open_as(&bytes, &ext.to_uppercase()).unwrap();
        assert_eq!(own.document().format, format, "{ext}");
        assert_eq!(own.full_text().trim_end(), "نص canary", "{ext}");
        // An edit keeps the format, and so does taking it back.
        own.insert_text(DocPos::new(0, 0), "س", None, false)
            .unwrap();
        assert_eq!(own.document().format, format);
        assert!(own.undo());
        assert_eq!(own.document().format, format);
        let again = write_as(own.document(), own.document().format).unwrap();
        assert_eq!(parse_as(&again, ext).unwrap().format, format, "{ext}");
    }
    assert_eq!(DocumentFormat::from_extension("exe"), None);
    assert_eq!(DocumentFormat::Markdown.extension(), "md");
    // What a file holds counts more than what its name promises.
    let word = write_docx(e.document()).unwrap();
    assert_eq!(parse_as(&word, "md").unwrap().format, DocumentFormat::Word);
}

#[test]
fn a_package_edit_keeps_the_format_of_a_markdown_document() {
    let mut e = EditSession::open_markdown(b"# A\n\ntext\n").unwrap();
    e.apply_design(1, 1, 0).unwrap();
    assert_eq!(e.document().format, DocumentFormat::Markdown);
    let out = String::from_utf8(write_markdown(e.document()).unwrap()).unwrap();
    assert_eq!(out, "# A\n\ntext\n");
    assert!(e.undo());
    assert_eq!(e.document().format, DocumentFormat::Markdown);
}

#[test]
fn files_of_every_open_format_go_into_a_document() {
    let flat_file = flat(TEXT)
        .replace("change-start", "s")
        .replace("change-end", "s");
    for (extension, data) in [
        (
            "md",
            "# عنوان\n\n- بند\n\n| a |\n| --- |\n| b |\n".as_bytes(),
        ),
        ("markdown", "**عنوان** بند".as_bytes()),
        ("fodt", flat_file.as_bytes()),
    ] {
        let mut e = EditSession::new_blank(false);
        e.insert_text(DocPos::new(0, 0), "AB", None, false).unwrap();
        e.insert_file(DocRange::collapsed(DocPos::new(0, 1)), data, extension)
            .unwrap();
        assert!(e.full_text().contains("عنوان") || extension == "fodt");
        assert!(parse(&write_docx(e.document()).unwrap()).is_ok());
        // The document that takes it stays what it was.
        assert_eq!(e.document().format, DocumentFormat::Word);
        assert!(e.undo());
        assert_eq!(e.full_text(), "AB", "{extension}");
    }
    let mut e = EditSession::new_blank(false);
    e.insert_file(
        DocRange::collapsed(DocPos::new(0, 0)),
        b"- one\n- two\n",
        "md",
    )
    .unwrap();
    let kinds: Vec<_> = paragraphs(e.document())
        .iter()
        .map(|p| list_kind(e.document(), p))
        .collect();
    assert_eq!(&kinds[..2], ["bullet", "bullet"]);
}
