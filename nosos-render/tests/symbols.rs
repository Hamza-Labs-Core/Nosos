// SPDX-License-Identifier: MPL-2.0
//! Signs of Wingdings and the like, fixed hyphens and optional ones: read,
//! drawn without those fonts, exported, and kept by a save.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{signs_in, DocPos, DocRange, EditSession, RunFormatPatch},
    layout, parse,
    write::{export_text, write_docx, ExportFormat},
    Block, Item, Page,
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
fn page(body: &str) -> Page {
    let doc = parse(&docx(&format!("<w:p>{body}</w:p>"))).unwrap();
    layout(&doc).unwrap().remove(0)
}
fn all(page: &Page) -> Vec<Glyph> {
    pieces(page).into_iter().flat_map(|p| p.1).collect()
}
fn sym(font: &str, code: &str) -> String {
    format!(r#"<w:sym w:font="{font}" w:char="{code}"/>"#)
}

#[test]
fn signs_are_drawn_without_their_fonts() {
    for (font, code, sign) in [
        ("Wingdings", "F0FC", '✔'),
        ("Wingdings", "fc", '✔'),
        ("Wingdings 2", "F052", '☑'),
        ("Wingdings 3", "F070", '▲'),
        ("Symbol", "F061", 'α'),
        ("Symbol", "F0A5", '∞'),
        // A letter of a font that is no symbol font.
        ("Arial", "0041", 'A'),
        // Nobody knows what these look like.
        ("Unknown Signs", "F041", '□'),
        ("Wingdings", "zz", '□'),
        ("Wingdings", "D800", '□'),
    ] {
        for look in [
            "",
            r#"<w:rPr><w:rFonts w:ascii="Wingdings" w:hAnsi="Wingdings" w:cs="Wingdings"/></w:rPr>"#,
        ] {
            let page = page(&format!("<w:r>{look}{}</w:r>", sym(font, code)));
            assert_eq!(page.text, format!("{sign}\n"), "{font} {code}");
            let glyphs = all(&page);
            assert!(
                glyphs.len() == 1 && glyph(&glyphs[0], sign),
                "{font} {code}"
            );
        }
    }
}

#[test]
fn letters_in_a_symbol_font_are_drawn_as_signs_and_stay_letters() {
    let font = |name: &str, text: &str| {
        format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="{name}" w:hAnsi="{name}"/></w:rPr><w:t>{text}</w:t></w:r>"#
        )
    };
    let shown = page(&font("Wingdings", "J&#xF0FC;"));
    let glyphs = all(&shown);
    assert!(glyph(&glyphs[0], '☺') && glyph(&glyphs[1], '✔'));
    assert_eq!(shown.text, "J\u{f0fc}\n");
    // Arabic beside it stays Arabic, and text in another font is as it was.
    assert!(glyph(&all(&page(&font("Arial", "J")))[0], 'J'));
    let body = format!("<w:p>{}</w:p>", font("Symbol", "abc"));
    let doc = parse(&docx(&body)).unwrap();
    for format in [
        ExportFormat::Html,
        ExportFormat::Markdown,
        ExportFormat::PlainText,
    ] {
        let text = export_text(&doc, format).unwrap();
        assert!(text.contains("αβχ"), "{text}");
    }
}

#[test]
fn a_fixed_hyphen_holds_its_word_together_and_an_optional_one_shows_at_the_end() {
    let shown =
        page("<w:r><w:t>a</w:t><w:noBreakHyphen/><w:t>b</w:t><w:softHyphen/><w:t>c</w:t></w:r>");
    assert_eq!(shown.text, "a\u{2011}b\u{ad}c\n");
    let glyphs = all(&shown);
    assert!(glyph(&glyphs[1], '-') && glyphs[1].advance > 1.);
    let hyphens = glyphs.iter().filter(|g| glyph(g, '-') && g.advance > 0.);
    assert_eq!(hyphens.count(), 1, "the optional one is not seen");
    // Long words, each with a hyphen in the middle.
    let mut broken = 0;
    for start in (0..60).step_by(5) {
        let long = |hyphen: &str| {
            let word =
                format!(r#"<w:t>mmmmmmmm</w:t>{hyphen}<w:t xml:space="preserve">mmmmmmmm </w:t>"#);
            page(&format!(
                "<w:r><w:t>{}</w:t>{}</w:r>",
                "i".repeat(start),
                word.repeat(20)
            ))
        };
        let ends = |page: &Page, c: char| {
            let lines = page.lines.iter();
            lines
                .filter(|l| page.text[l.start..l.start + l.line.range.len()].ends_with(c))
                .count()
        };
        let fixed = long("<w:noBreakHyphen/>");
        assert!(fixed.lines.len() > 3);
        assert_eq!(ends(&fixed, '\u{2011}'), 0);
        let optional = long("<w:softHyphen/>");
        let seen = all(&optional)
            .iter()
            .filter(|g| glyph(g, '-') && g.advance > 0.)
            .count();
        assert_eq!(seen, ends(&optional, '\u{ad}'));
        broken += seen;
    }
    assert!(broken > 0);
}

#[test]
fn an_edit_beside_a_sign_keeps_it_as_it_is_in_the_file() {
    let marks = format!(
        "<w:noBreakHyphen/>{}<w:softHyphen/>",
        sym("Wingdings", "F0FC")
    );
    let source = docx(&format!(
        r#"<w:p><w:r><w:t>one</w:t>{marks}<w:t>two</w:t></w:r></w:p>"#
    ));
    let mut edit = EditSession::open(&source).unwrap();
    assert!(write_docx(edit.document()).unwrap() == source);
    // Text before and after, and another look for all of it.
    edit.insert_text(DocPos::new(0, 0), "x", None, false)
        .unwrap();
    let end = edit.paragraph_text(0).unwrap().len();
    edit.insert_text(DocPos::new(0, end), "y", None, false)
        .unwrap();
    let range = DocRange::new(DocPos::new(0, 0), DocPos::new(0, end + 1));
    let bold = RunFormatPatch {
        bold: Some(true),
        ..Default::default()
    };
    edit.apply_run_format(range, &bold).unwrap();
    let saved = write_docx(edit.document()).unwrap();
    let body = xml(&saved);
    for part in [
        "<w:noBreakHyphen/>",
        "<w:softHyphen/>",
        &sym("Wingdings", "F0FC"),
    ] {
        assert_eq!(body.matches(part).count(), 1, "{part}: {body}");
    }
    let again = EditSession::open(&saved).unwrap();
    assert_eq!(again.paragraph_text(0).unwrap(), "xone\u{2011}✔\u{ad}twoy");
    // Deleted, it is gone, and undone it is what it was.
    let at = "xone\u{2011}".len();
    let sign = DocRange::new(DocPos::new(0, at), DocPos::new(0, at + '✔'.len_utf8()));
    edit.delete_range(sign).unwrap();
    assert!(!xml(&write_docx(edit.document()).unwrap()).contains("w:sym"));
    assert!(edit.undo());
    assert!(xml(&write_docx(edit.document()).unwrap()).contains(&sym("Wingdings", "F0FC")));
}

#[test]
fn text_typed_beside_a_sign_is_not_saved_in_its_font() {
    let fonts = |font: &str| {
        format!(r#"<w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/></w:rPr>"#)
    };
    let signs = fonts("Wingdings");
    let styles = |default: &str| {
        format!(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{default}<w:style w:type="character" w:styleId="C">{signs}</w:style><w:style w:type="paragraph" w:styleId="P">{signs}</w:style></w:styles>"#
        )
    };
    let arial = format!(
        "<w:docDefaults><w:rPrDefault>{}</w:rPrDefault></w:docDefaults>",
        fonts("Arial")
    );
    let run = |look: &str| format!("<w:r>{look}{}</w:r>", sym("Wingdings", "F0FC"));
    for (body, font) in [
        // The font of the run, of its style and of the paragraph's.
        (run(&signs), "Arial"),
        (run(r#"<w:rPr><w:rStyle w:val="C"/></w:rPr>"#), "Arial"),
        (
            format!(r#"<w:pPr><w:pStyle w:val="P"/></w:pPr>{}"#, run("")),
            "Times New Roman",
        ),
    ] {
        for default in ["", &arial] {
            let source = package(&[
                (
                    "word/document.xml",
                    format!(
                        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>{body}</w:p></w:body></w:document>"#
                    ),
                ),
                ("word/styles.xml", styles(default)),
            ]);
            let mut edit = EditSession::open(&source).unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), "✔");
            edit.insert_text(DocPos::new(0, '✔'.len_utf8()), "J©ب", None, false)
                .unwrap();
            let saved = write_docx(edit.document()).unwrap();
            let written = xml(&saved);
            assert_eq!(written.matches(&sym("Wingdings", "F0FC")).count(), 1);
            let font = if default.is_empty() {
                "Times New Roman"
            } else {
                font
            };
            for script in ["ascii", "hAnsi", "cs"] {
                let name = format!(r#"w:{script}="{font}""#);
                assert!(written.contains(&name), "{name}: {written}");
            }
            for doc in [edit.document(), &parse(&saved).unwrap()] {
                let glyphs = all(&layout(doc).unwrap().remove(0));
                for (g, c) in glyphs.iter().zip(['✔', 'J', '©']) {
                    assert!(glyph(g, c), "{c}: {written}");
                }
            }
        }
    }
}

#[test]
fn an_unknown_sign_moved_to_another_place_keeps_its_font_and_code() {
    let mark = sym("Bookshelf Symbol 7", "F041");
    let source = docx(&format!(
        "<w:p><w:r><w:t>one</w:t>{mark}</w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p>"
    ));
    let mut edit = EditSession::open(&source).unwrap();
    let Block::Paragraph(p) = &edit.document().blocks[0] else {
        panic!()
    };
    let signs = signs_in(p, 3..6);
    let from = DocRange::new(DocPos::new(0, 3), DocPos::new(0, 6));
    edit.delete_range(from).unwrap();
    edit.insert_text(DocPos::new(1, 0), "□□", None, false)
        .unwrap();
    edit.mark_signs(1, None, &signs);
    // What is typed after it is not a sign, even if it looks like one.
    edit.insert_text(DocPos::new(1, 3), "□", None, false)
        .unwrap();
    let saved = write_docx(edit.document()).unwrap();
    let body = xml(&saved);
    assert_eq!(body.matches(&mark).count(), 1, "{body}");
    assert_eq!(parse(&saved).unwrap().blocks.len(), 2);
    let again = EditSession::open(&saved).unwrap();
    assert_eq!(again.paragraph_text(0).unwrap(), "one");
    assert_eq!(again.paragraph_text(1).unwrap(), "□□□two");
}

#[test]
fn a_sign_pasted_over_another_is_the_one_that_is_saved() {
    let (a, b) = (
        sym("Bookshelf Symbol 7", "F041"),
        sym("Bookshelf Symbol 7", "F042"),
    );
    let source = docx(&format!(
        "<w:p><w:r>{a}</w:r></w:p><w:p><w:r>{b}</w:r></w:p>"
    ));
    let mut edit = EditSession::open(&source).unwrap();
    let Block::Paragraph(p) = &edit.document().blocks[0] else {
        panic!()
    };
    let signs = signs_in(p, 0..3);
    let over = DocRange::new(DocPos::new(1, 0), DocPos::new(1, 3));
    edit.replace_selection(over, "□", None).unwrap();
    edit.mark_signs(1, None, &signs);
    let body = xml(&write_docx(edit.document()).unwrap());
    assert_eq!(body.matches(&a).count(), 2, "{body}");
    assert_eq!(body.matches(&b).count(), 0, "{body}");
}

#[test]
fn signs_that_look_the_same_are_told_apart_by_a_save() {
    let look = r#"<w:rPr><w:b/><w:lang w:val="fr-FR"/></w:rPr>"#;
    let (a, b) = (
        sym("Bookshelf Symbol 7", "F041"),
        sym("Bookshelf Symbol 7", "F042"),
    );
    let source = docx(&format!("<w:p><w:r>{look}{a}{b}</w:r></w:p>"));
    let range = |from, to| DocRange::new(DocPos::new(0, from), DocPos::new(0, to));
    let order = |edit: &EditSession| {
        let saved = write_docx(edit.document()).unwrap();
        let body = xml(&saved);
        let mut found: Vec<_> = [("a", &a), ("b", &b)]
            .into_iter()
            .flat_map(|(name, sign)| body.match_indices(&**sign).map(move |(at, _)| (at, name)))
            .chain(body.match_indices('□').map(|(at, _)| (at, "□")))
            .collect();
        found.sort();
        let found: String = found.into_iter().map(|(_, name)| name).collect();
        // The text is what it was in the window.
        let again = EditSession::open(&saved).unwrap();
        assert_eq!(again.paragraph_text(0), edit.paragraph_text(0));
        (found, body)
    };
    let open = || EditSession::open(&source).unwrap();
    // One of two is deleted.
    for (gone, left) in [(range(0, 3), "b"), (range(3, 6), "a")] {
        let mut edit = open();
        edit.delete_range(gone).unwrap();
        let (found, body) = order(&edit);
        assert_eq!(found, left, "{body}");
        assert!(body.contains(look), "{body}");
    }
    // The first is cut and pasted after the second.
    let mut edit = open();
    let Block::Paragraph(p) = &edit.document().blocks[0] else {
        panic!()
    };
    let signs = signs_in(p, 0..3);
    edit.delete_range(range(0, 3)).unwrap();
    edit.insert_text(DocPos::new(0, 3), "□", None, false)
        .unwrap();
    let signs: Vec<_> = signs.into_iter().map(|(at, s)| (at + 3, s)).collect();
    edit.mark_signs(0, None, &signs);
    assert_eq!(order(&edit).0, "ba");
    // A box that is no sign, over one and typed with the look of one.
    let mut edit = open();
    edit.replace_selection(range(0, 3), "□", None).unwrap();
    assert_eq!(order(&edit).0, "□b");
    let mut edit = open();
    let Block::Paragraph(p) = &edit.document().blocks[0] else {
        panic!()
    };
    let look = p.runs[0].format.clone();
    edit.replace_selection(range(0, 3), "□", Some(&look))
        .unwrap();
    assert_eq!(order(&edit).0, "□b");
    // And undone, the file is as it was.
    assert!(edit.undo());
    assert!(xml(&write_docx(edit.document()).unwrap()) == xml(&source));
}

#[test]
fn hyphens_that_are_typed_are_written_as_word_does() {
    for source in [None, Some(docx("<w:p><w:r><w:t>ab</w:t></w:r></w:p>"))] {
        let mut edit = match &source {
            Some(bytes) => EditSession::open(bytes).unwrap(),
            None => {
                let mut edit = EditSession::new_blank(false);
                edit.insert_text(DocPos::new(0, 0), "ab", None, false)
                    .unwrap();
                edit
            }
        };
        edit.insert_text(DocPos::new(0, 1), "\u{2011}\u{ad}\u{a0}✓", None, false)
            .unwrap();
        let saved = write_docx(edit.document()).unwrap();
        let body = xml(&saved);
        assert!(body.contains("<w:noBreakHyphen/><w:softHyphen/>"), "{body}");
        let again = EditSession::open(&saved).unwrap();
        let text = again.paragraph_text(0).unwrap();
        assert_eq!(text, "a\u{2011}\u{ad}\u{a0}✓b");
    }
}
