// SPDX-License-Identifier: MPL-2.0
//! DOCX operations exercise the same package transactions as the desktop editor.
use nosos_core::{
    edit::{DocPos, EditSession},
    scholar::{bibtex, equation_xml, CitationStyle, Listing, NoteOptions, Source},
    write::write_docx,
    Block, DocumentLayout,
};
use std::io::{Cursor, Read};

fn part(edit: &EditSession, name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(write_docx(edit.document()).unwrap())).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    roxmltree::Document::parse(&s).unwrap();
    s
}
// The CI Open XML SDK validator consumes these native Word packages.
fn validate(edit: &EditSession, name: &str) {
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join(format!("scholar-{name}.docx"));
        std::fs::write(path, write_docx(edit.document()).unwrap()).unwrap();
    }
}
fn reopened(edit: &EditSession) -> EditSession {
    EditSession::open(&write_docx(edit.document()).unwrap()).unwrap()
}
fn end(edit: &EditSession) -> DocPos {
    DocPos::new(0, edit.paragraph_text(0).unwrap().len())
}

#[test]
fn notes_are_numbered_by_reference_order_and_move_between_parts() {
    let mut edit = EditSession::new_blank(true);
    edit.insert_note(end(&edit), false, "نص أول").unwrap();
    edit.insert_note(end(&edit), false, "ثان").unwrap();
    edit.insert_note(end(&edit), true, "existing").unwrap();
    for (format, expected) in [
        ("decimal", "3"),
        ("lowerRoman", "iii"),
        ("upperRoman", "III"),
        ("lowerLetter", "c"),
        ("upperLetter", "C"),
        ("chicago", "‡"),
        ("hindiNumbers", "٣"),
        ("arabicAbjad", "ج"),
        ("arabicAlpha", "ت"),
    ] {
        let opts = NoteOptions::new(format, 3, "eachSect", "beneathText").unwrap();
        edit.set_note_options(false, opts.clone()).unwrap();
        let saved = reopened(&edit);
        assert_eq!(saved.document().section.notes[0], opts);
        assert!(saved.paragraph_text(0).unwrap().starts_with(expected));
        assert!(saved.document().footnotes[0].runs[0]
            .text
            .starts_with(expected));
    }
    edit.convert_notes(false, Some("1")).unwrap();
    assert_eq!(edit.document().footnotes.len(), 1);
    assert_eq!(edit.document().endnotes.len(), 2);
    assert!(part(&edit, "word/endnotes.xml").contains("نص أول"));
    validate(&edit, "converted-notes");
    edit.convert_notes(true, None).unwrap();
    assert_eq!(reopened(&edit).document().footnotes.len(), 3);
    assert!(edit.undo());
    assert_eq!(edit.document().endnotes.len(), 2);
    for position in ["sectEnd", "docEnd"] {
        edit.set_note_options(
            true,
            NoteOptions::new("lowerRoman", 1, "continuous", position).unwrap(),
        )
        .unwrap();
        assert!(part(&edit, "word/settings.xml").contains(position));
    }
}

#[test]
fn page_restart_and_beneath_text_use_layout() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_note(end(&edit), false, "One").unwrap();
    let after = edit.insert_page_break(0).unwrap();
    edit.insert_note(DocPos::new(after, 0), false, "Two")
        .unwrap();
    let mut positions = vec![];
    for place in ["pageBottom", "beneathText"] {
        edit.set_note_options(
            false,
            NoteOptions::new("upperLetter", 2, "eachPage", place).unwrap(),
        )
        .unwrap();
        let d = edit.document();
        assert!(d.footnotes.iter().all(|p| p.runs[0].text.trim() == "B"));
        let mut layout = DocumentLayout::new(d, true).unwrap();
        layout.ensure_all(d).unwrap();
        assert_eq!(layout.pages().len(), 2);
        positions.push(layout.pages()[0].lines.last().unwrap().baseline());
    }
    assert!(positions[1] < positions[0]);
}

#[test]
fn bibliography_is_a_word_data_store_and_updates_in_place() {
    let mut edit = EditSession::new_blank(false);
    let entries = bibtex(r#"@book{lee, author={Lee, Ann and Roe, Ben}, title={A {Book} & More}, publisher="River", year=2020}
@article{arab, author={زيد, عمر}, title={اللغة}, journal={علم}, year={2022}}"#).unwrap();
    assert_eq!(entries.len(), 2);
    edit.save_sources(&entries, CitationStyle::Apa).unwrap();
    for key in ["lee", "arab"] {
        edit.cite(end(&edit), key).unwrap();
    }
    edit.make_listing(Listing::Bibliography).unwrap();
    validate(&edit, "sources");
    let store = part(&edit, "customXml/item1.xml");
    for marker in [
        "b:Sources",
        "b:SourceType",
        "b:NameList",
        "b:Person",
        "b:Tag",
        "b:Last",
        "A Book &amp; More",
    ] {
        assert!(store.contains(marker), "{marker}");
    }
    assert!(part(&edit, "customXml/itemProps1.xml").contains("bibliography"));
    assert!(part(&edit, "customXml/_rels/item1.xml.rels").contains("customXmlProps"));
    assert!(part(&edit, "word/_rels/document.xml.rels").contains("../customXml/item1.xml"));
    let mut edit = reopened(&edit);
    let (mut sources, _) = edit.sources().unwrap();
    assert_eq!(sources.len(), 2);
    sources[0].title = "Updated".into();
    for (style, expected) in [
        (CitationStyle::Apa, "(Lee & Roe, 2020)"),
        (CitationStyle::Mla, "(Lee and Roe)"),
        (CitationStyle::Chicago, "(Lee and Roe 2020)"),
        (CitationStyle::Ieee, "[1]"),
    ] {
        edit.save_sources(&sources, style).unwrap();
        edit.refresh_listings().unwrap();
        let saved = reopened(&edit);
        assert_eq!(saved.sources().unwrap().1, style);
        assert!(
            saved.full_text().contains(expected),
            "{}",
            saved.full_text()
        );
        assert!(saved.full_text().contains("Updated"));
        let main = part(&saved, "word/document.xml");
        assert_eq!(main.matches("BIBLIOGRAPHY").count(), 1);
        assert!(main.contains("CITATION") && main.contains("w:bidi"));
        if style == CitationStyle::Apa {
            assert!(main.contains("زيد، 2022"));
        }
    }
    edit.save_sources(&sources[1..], CitationStyle::Apa)
        .unwrap();
    assert_eq!(reopened(&edit).sources().unwrap().0.len(), 1);
    assert!(edit
        .save_sources(&[Source::default()], CitationStyle::Apa)
        .is_err());
}

#[test]
fn word_marks_feed_an_arabic_index_and_categorized_authorities() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::default(), "Text", None, false)
        .unwrap();
    for term in ["Zebra", "ثوب", "تاريخ", "أدب", "باب"] {
        edit.mark_index(end(&edit), term, "", "").unwrap();
    }
    edit.mark_index(end(&edit), "Book", "Page", "See Leaf")
        .unwrap();
    for (category, term) in [(1, "Case A"), (2, "Law A"), (5, "Treatise A")] {
        edit.mark_authority(end(&edit), term, category).unwrap();
    }
    assert_eq!(edit.full_text(), "Text");
    for columns in 1..=4 {
        edit.make_listing(Listing::Index(columns)).unwrap();
        edit.refresh_listings().unwrap();
        let saved = reopened(&edit);
        let main = part(&saved, "word/document.xml");
        assert!(main.contains(&format!("INDEX \\c \"{columns}\"")));
        let text = saved.full_text();
        assert!(text.find("أدب").unwrap() < text.find("باب").unwrap());
        assert!(text.find("تاريخ").unwrap() < text.find("ثوب").unwrap());
        assert!(text.contains("See Leaf") && text.contains("Zebra"));
        assert_eq!(main.matches("INDEX ").count(), 1);
    }
    edit.make_listing(Listing::Authorities).unwrap();
    edit.refresh_listings().unwrap();
    let main = part(&edit, "word/document.xml");
    validate(&edit, "index-and-authorities");
    for word in [" XE ", " TA ", " TOA ", "Case A", "Law A", "Treatise A"] {
        assert!(main.contains(word), "{word}");
    }
    assert!(edit.make_listing(Listing::Index(5)).is_err());
}

#[test]
fn live_and_saved_math_share_structure_and_can_be_edited_again() {
    for (formula, kind) in [
        (r"\frac{a}{b}", "f"),
        ("a/b", "f"),
        (r"\sqrt{x}", "rad"),
        (r"\sum_{i=1}^n", "nary"),
        (r"\int_0^1 x dx", "nary"),
        (r"\begin{matrix}a&b\\c&d\end{matrix}", "m"),
        ("■(1&2@3&4)", "m"),
        ("x_i^2", "sSubSup"),
    ] {
        let xml = equation_xml(formula, false, false).unwrap();
        assert!(xml.contains(&format!("<m:{kind}>")), "{xml}");
    }
    let mut edit = EditSession::new_blank(true);
    edit.insert_text(DocPos::default(), "أب", None, false)
        .unwrap();
    let pos = DocPos::new(0, "أ".len());
    edit.set_equation(pos, r"\frac{س}{ص}", true, false).unwrap();
    let mut edit = reopened(&edit);
    assert_eq!(edit.paragraph_text(0).unwrap(), "أ\u{fffc}ب");
    assert!(edit.equation_at(pos).unwrap().0.contains('س'));
    edit.set_equation(pos, "جا(س)+جتا(س)+ظا(س)+لو(س)+نها_س", true, true)
        .unwrap();
    let main = part(&edit, "word/document.xml");
    validate(&edit, "arabic-equation");
    assert!(main.contains("m:oMathPara") && main.contains("w:rtl") && main.contains("m:func"));
    assert!(!main.contains("<m:f>"));
    let Block::Paragraph(p) = &edit.document().blocks[0] else {
        panic!()
    };
    assert_eq!(
        p.runs
            .iter()
            .filter(|r| r.format.equation.is_some())
            .count(),
        1
    );
    assert!(equation_xml(r"\frac{x}", false, false).is_err());
    assert!(equation_xml(&"{".repeat(3000), false, false).is_err());
}

#[test]
fn sections_reset_independently_and_endnotes_follow_the_requested_story() {
    let mut e = EditSession::new_blank(false);
    let next = e.split_paragraph(DocPos::default()).unwrap();
    e.insert_text(next, "Second section", None, false).unwrap();
    e.start_section(next.block).unwrap();
    e.insert_note(DocPos::default(), true, "First story")
        .unwrap();
    e.insert_note(next, true, "Last story").unwrap();
    for (position, restart, expected) in
        [("sectEnd", "eachSect", "iv"), ("docEnd", "continuous", "v")]
    {
        e.set_note_options(
            true,
            NoteOptions::new("lowerRoman", 4, restart, position).unwrap(),
        )
        .unwrap();
        let e = reopened(&e);
        assert_eq!(e.document().endnotes[1].runs[0].text.trim(), expected);
        let pages = nosos_core::layout(e.document()).unwrap();
        assert_eq!(pages[0].text.contains("First story"), position == "sectEnd");
        assert!(pages.last().unwrap().text.contains("Last story"));
    }
}
#[test]
fn updated_index_uses_the_page_of_each_mark_and_keeps_user_text() {
    let mut e = EditSession::new_blank(false);
    e.insert_text(DocPos::default(), "Blue", None, false)
        .unwrap();
    e.mark_index(end(&e), "Blue", "", "").unwrap();
    let second = e.insert_page_break(0).unwrap();
    let at = e
        .insert_text(DocPos::new(second, 0), "Blue again", None, false)
        .unwrap();
    e.mark_index(at, "Blue", "", "").unwrap();
    e.make_listing(Listing::Index(2)).unwrap();
    assert!(e.full_text().contains("1, 2"), "{}", e.full_text());
    let bytes = part(&e, "word/document.xml");
    assert!(bytes.contains("w:cols w:num=\"2\""));
    assert!(bytes.contains("<w:vanish/>"));
    e.mark_index(DocPos::new(0, 2), "New", "", "").unwrap();
    e.refresh_listings().unwrap();
    let saved = reopened(&e);
    assert_eq!(saved.paragraph_text(0).unwrap(), "Blue");
    assert!(saved.full_text().contains("New"));
}
