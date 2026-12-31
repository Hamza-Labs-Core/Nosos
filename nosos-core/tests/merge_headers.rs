// SPDX-License-Identifier: MPL-2.0
//! Mail merge with fields in the headers and footers: every page of a letter
//! shows the recipient that the letter is for.
#[path = "support/rich.rs"]
mod rich;
use nosos_core::{
    edit::{EditSession, StoryAt, EVERY},
    merge::{discover, letters, letters_odt, marker, Place, Recipients},
    parse,
    write::write_docx,
    Document, DocumentLayout, Paragraph,
};
use std::io::{Cursor, Read};

const HEADER: &str = r#"<w:p><w:r><w:t xml:space="preserve">Every </w:t></w:r><w:fldSimple w:instr=" MERGEFIELD Name "><w:r><w:rPr><w:b/></w:rPr><w:t>«Name»</w:t></w:r></w:fldSimple></w:p>"#;
const FIRST: &str = r#"<w:p><w:r><w:t xml:space="preserve">First </w:t></w:r><w:fldSimple w:instr=" MERGEFIELD Name "><w:r><w:t>«Name»</w:t></w:r></w:fldSimple></w:p>"#;
const EVEN: &str = r#"<w:p><w:r><w:t xml:space="preserve">Even </w:t></w:r><w:fldSimple w:instr=" MERGEFIELD Name "><w:r><w:t>«Name»</w:t></w:r></w:fldSimple></w:p>"#;
const FOOTER: &str = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> MERGEFIELD </w:instrText></w:r><w:r><w:instrText>Number</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>«Number»</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> kept</w:t></w:r></w:p>"#;
const BODY: &str = r#"<w:p><w:r><w:t xml:space="preserve">Dear </w:t></w:r><w:fldSimple w:instr=" MERGEFIELD City "><w:r><w:t>«City»</w:t></w:r></w:fldSimple></w:p>"#;
const SETUP: &str = r#"<w:sectPr><w:headerReference w:type="default" r:id="header1"/><w:headerReference w:type="first" r:id="header2"/><w:headerReference w:type="even" r:id="header3"/><w:footerReference w:type="default" r:id="footer1"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/><w:cols w:space="708"/>TITLE</w:sectPr>"#;

/// A letter with a field in each header, in its footer and in its text.
fn letter(first_page: bool) -> Vec<u8> {
    let setup = SETUP.replace("TITLE", if first_page { "<w:titlePg/>" } else { "" });
    rich::docx(
        &format!("{BODY}{setup}"),
        &[
            ("header1", "header", "hdr", HEADER),
            ("header2", "header", "hdr", FIRST),
            ("header3", "header", "hdr", EVEN),
            ("footer1", "footer", "ftr", FOOTER),
        ],
    )
}
fn people() -> Recipients {
    let rows = "Name,City,Number\nAnn & Co,Cairo,17\nBob,Amman,23\nليلى,دمشق,45";
    Recipients::read(rows.as_bytes(), "csv").unwrap()
}
fn parts(bytes: &[u8]) -> Vec<(String, String)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let names: Vec<String> = zip
        .file_names()
        .flatten()
        .map(|n| n.into_owned())
        .filter(|n| n.ends_with(".xml") || n.ends_with(".rels"))
        .collect();
    names
        .into_iter()
        .map(|name| {
            let mut text = String::new();
            zip.by_name(&name)
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            roxmltree::Document::parse(&text).unwrap();
            (name, text)
        })
        .collect()
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut all = parts(bytes).into_iter();
    all.find(|(own, _)| own == name).expect(name).1
}
/// How many headers and footers say this.
fn saying(bytes: &[u8], words: &str) -> usize {
    let aside = |name: &str| name.starts_with("word/header") || name.starts_with("word/footer");
    parts(bytes)
        .iter()
        .filter(|(name, text)| aside(name) && text.contains(words))
        .count()
}
fn text_of(paragraphs: &[Paragraph]) -> String {
    let runs = paragraphs.iter().flat_map(|p| &p.runs);
    runs.map(|r| r.text.as_str()).collect()
}
fn aside(doc: &Document) -> String {
    let own = text_of(&doc.header) + &text_of(&doc.footer);
    doc.running.values().fold(own, |all, p| all + &text_of(p))
}

#[test]
fn fields_are_found_with_their_places() {
    use Place::{Body, Footer, Header};
    assert_eq!(
        discover(&letter(true)).unwrap(),
        [
            ("City".to_owned(), vec![Body]),
            ("Name".to_owned(), vec![Header]),
            ("Number".to_owned(), vec![Footer]),
        ]
    );
    assert!(discover(&rich::docx(rich::PLAIN, &[])).unwrap().is_empty());
}

#[test]
fn one_letter_fills_every_header_where_it_is() {
    let one = letters(&letter(true), &people(), &[0], false).unwrap();
    let all = parts(&one);
    assert!(all.iter().all(|(_, text)| !text.contains("MERGEFIELD")));
    assert_eq!(saying(&one, "Ann &amp; Co"), 3);
    let footer = part(&one, "word/footer1.xml");
    assert!(footer.contains("17") && footer.contains(" kept"));
    // The look of the field stays, and nothing is added to the file.
    assert!(part(&one, "word/header1.xml").contains("<w:b/>"));
    assert_eq!(all.len(), parts(&letter(true)).len());
    let text = EditSession::open(&one).unwrap().full_text();
    assert_eq!(text, "Dear Cairo");
}

#[test]
fn each_of_several_letters_has_headers_of_its_own() {
    let source = letter(true);
    let both = letters(&source, &people(), &[0, 1, 2], false).unwrap();
    for name in ["Ann &amp; Co", "Bob", "ليلى"] {
        assert_eq!(saying(&both, name), 3, "{name}");
    }
    for number in ["17", "23", "45"] {
        assert_eq!(saying(&both, number), 1, "{number}");
    }
    let main = part(&both, "word/document.xml");
    assert_eq!(main.matches("<w:sectPr").count(), 3);
    assert_eq!(main.matches("<w:titlePg/>").count(), 3);
    // Every letter begins with page 1.
    assert_eq!(main.matches(r#"w:start="1""#).count(), 2);
    assert!(!main.contains("w:type=\"page\""));
    // Every reference leads to a part that is there and has a content type.
    let rels = part(&both, "word/_rels/document.xml.rels");
    let types = part(&both, "[Content_Types].xml");
    let tree = roxmltree::Document::parse(&main).unwrap();
    let rels = roxmltree::Document::parse(&rels).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for n in tree.descendants() {
        if !matches!(n.tag_name().name(), "headerReference" | "footerReference") {
            continue;
        }
        let id = n.attributes().find(|a| a.name() == "id").unwrap().value();
        assert!(seen.insert(id.to_owned()), "{id} is used twice");
        let mut all = rels.root_element().children();
        let relation = all.find(|r| r.attribute("Id") == Some(id)).unwrap();
        let target = relation.attribute("Target").unwrap();
        assert!(types.contains(&format!("/word/{target}\"")), "{target}");
        part(&both, &format!("word/{target}"));
    }
    assert_eq!(seen.len(), 12);
    // The list and the template do not go into each other.
    assert!(parts(&source).iter().all(|(_, text)| !text.contains("Bob")));
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join("merged-headers.docx");
        std::fs::write(path, &both).unwrap();
    }
}

#[test]
fn a_first_section_without_settings_begins_its_letter_too() {
    // The settings of the first section are there, with nothing in them.
    let cover = r#"<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>Cover</w:t></w:r></w:p>"#;
    let setup = SETUP.replace("TITLE", "");
    let source = rich::docx(
        &format!("{cover}{BODY}{setup}"),
        &[
            ("header1", "header", "hdr", HEADER),
            ("header2", "header", "hdr", FIRST),
            ("header3", "header", "hdr", EVEN),
            ("footer1", "footer", "ftr", FOOTER),
        ],
    );
    let both = letters(&source, &people(), &[0, 1], false).unwrap();
    let main = part(&both, "word/document.xml");
    let tree = roxmltree::Document::parse(&main).unwrap();
    let sections: Vec<_> = tree
        .descendants()
        .filter(|n| n.tag_name().name() == "sectPr")
        .collect();
    assert_eq!(sections.len(), 4, "{main}");
    let has = |at: usize, name: &str| {
        let own = sections[at].children();
        own.filter(|n| n.tag_name().name() == name).count()
    };
    // The cover of the second letter begins with page 1, and has headers of
    // its own that are blank: not those of the letter before.
    assert_eq!([0, 1, 2, 3].map(|at| has(at, "pgNumType")), [0, 0, 1, 0]);
    assert_eq!(
        [0, 1, 2, 3].map(|at| has(at, "headerReference")),
        [0, 3, 3, 3]
    );
    assert_eq!(
        [0, 1, 2, 3].map(|at| has(at, "footerReference")),
        [0, 1, 1, 1]
    );
    for name in ["Ann &amp; Co", "Bob"] {
        assert_eq!(saying(&both, name), 3, "{name}");
    }
    let doc = parse(&both).unwrap();
    assert_eq!(doc.sections.len(), 3);
    let text = EditSession::from_document(doc).full_text();
    assert_eq!(text.matches("Cover").count(), 2);
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join("merged-bare-section.docx");
        std::fs::write(path, &both).unwrap();
    }
}

#[test]
fn pages_show_the_recipient_of_their_own_letter() {
    for first_page in [true, false] {
        let both = letters(&letter(first_page), &people(), &[0, 1], false).unwrap();
        let doc = parse(&both).unwrap();
        assert_eq!(doc.sections.len(), 1);
        let mut layout = DocumentLayout::new(&doc, true).unwrap();
        layout.ensure_all(&doc).unwrap();
        let pages: Vec<&str> = layout.pages().iter().map(|p| p.text.as_str()).collect();
        assert_eq!(pages.len(), 2);
        let which = if first_page { "First" } else { "Every" };
        assert!(pages[0].contains(&format!("{which} Ann & Co")), "{pages:?}");
        assert!(pages[1].contains(&format!("{which} Bob")), "{pages:?}");
        assert!(!pages[0].contains("Bob") && !pages[1].contains("Ann"));
    }
}

#[test]
fn a_field_that_was_put_into_a_header_here_is_a_field_of_the_file() {
    let mut edit = EditSession::new_blank(true);
    let at = StoryAt {
        section: 0,
        header: true,
        which: EVERY,
    };
    let (name, story) = edit.open_story(at, 1, 1).unwrap();
    let mut own = EditSession::from_document(story.doc.clone());
    own.insert_text(Default::default(), &marker("Name"), None, false)
        .unwrap();
    edit.put_story(at, name, &story, own.document().clone())
        .unwrap();
    let template = write_docx(edit.document()).unwrap();
    assert_eq!(
        discover(&template).unwrap(),
        [("Name".to_owned(), vec![Place::Header])]
    );
    assert_eq!(saying(&template, "MERGEFIELD"), 1);
    let filled = letters(&template, &people(), &[2], true).unwrap();
    assert!(aside(&parse(&filled).unwrap()).contains("ليلى"));
    // Taking the header away again is one step.
    assert!(edit.undo());
    let empty = write_docx(edit.document()).unwrap();
    assert!(discover(&empty).unwrap().is_empty());
    assert!(edit.redo());
    let again = write_docx(edit.document()).unwrap();
    assert_eq!(discover(&again).unwrap().len(), 1);
}

#[test]
fn letters_as_open_document_text_keep_their_headers() {
    let odt = letters_odt(&letter(false), &people(), &[0, 1], false).unwrap();
    let doc = parse(&odt).unwrap();
    let text = EditSession::from_document(doc.clone()).full_text();
    assert!(text.contains("Dear Cairo") && text.contains("Dear Amman"));
    let aside = aside(&doc);
    for words in ["Ann & Co", "Bob", "17", "23"] {
        assert!(aside.contains(words), "{words} is not in {aside}");
    }
}

#[test]
fn a_list_without_the_column_of_a_header_is_refused() {
    let list = Recipients::read(b"City,Number\nCairo,1\nAmman,2", "csv").unwrap();
    for rows in [&[0][..], &[0, 1]] {
        assert_eq!(
            letters(&letter(true), &list, rows, false).unwrap_err(),
            "unknown merge field"
        );
    }
    assert!(letters(&letter(true), &people(), &[], false).is_err());
    assert!(letters(&letter(true), &people(), &[3], false).is_err());
}
