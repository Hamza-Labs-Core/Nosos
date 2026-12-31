// SPDX-License-Identifier: MPL-2.0
//! Citation styles, kinds of sources, and a list of sources that keeps what
//! Word or another program put into it.
use nosos_core::{
    edit::{DocPos, EditSession},
    scholar::{CitationStyle, Listing, Source, SourceKind},
    write::write_docx,
};
use std::io::{Cursor, Read, Write};

const STORE: &str = "customXml/item1.xml";

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    roxmltree::Document::parse(&text).unwrap();
    text
}
/// The file with another text in one of its parts.
fn with(bytes: &[u8], name: &str, text: &str) -> Vec<u8> {
    let mut source = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..source.len() {
        let mut part = source.by_index(i).unwrap();
        let own = part.name().unwrap().into_owned();
        let mut data = vec![];
        part.read_to_end(&mut data).unwrap();
        if own == name {
            data = text.into();
        }
        out.start_file(own, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap().into_inner()
}
fn saved(edit: &EditSession) -> Vec<u8> {
    write_docx(edit.document()).unwrap()
}
fn end(edit: &EditSession) -> DocPos {
    DocPos::new(0, edit.paragraph_text(0).unwrap().len())
}
fn book() -> Source {
    Source {
        tag: "rivers".into(),
        kind: "Book".into(),
        author: "Lee, Ann and Roe, Ben".into(),
        title: "Rivers".into(),
        year: "2020".into(),
        publisher: "Dune".into(),
        city: "Cairo".into(),
        edition: "2".into(),
        ..Default::default()
    }
}

#[test]
fn a_book_in_every_style() {
    use CitationStyle::{Apa, Chicago, Harvard, Ieee, Iso690, Mla, Nature, Vancouver};
    for (style, cited, listed) in [
        (
            Apa,
            "(Lee & Roe, 2020)",
            "Lee, A., & Roe, B. (2020). Rivers (2nd ed.). Dune.",
        ),
        (
            Mla,
            "(Lee and Roe)",
            "Lee, Ann, and Ben Roe. Rivers. 2nd ed., Dune, 2020.",
        ),
        (
            Chicago,
            "(Lee and Roe 2020)",
            "Lee, Ann, and Ben Roe. 2020. Rivers. 2nd ed. Cairo: Dune.",
        ),
        (
            Ieee,
            "[1]",
            "[1] A. Lee and B. Roe, Rivers, 2nd ed., Cairo: Dune, 2020.",
        ),
        (
            Harvard,
            "(Lee and Roe, 2020)",
            "Lee, A. and Roe, B. (2020) Rivers, 2nd ed. Cairo: Dune.",
        ),
        (
            Vancouver,
            "(1)",
            "1. Lee A, Roe B. Rivers. 2nd ed. Cairo: Dune; 2020.",
        ),
        (
            Iso690,
            "(Lee and Roe, 2020)",
            "LEE, Ann and ROE, Ben (2020). Rivers. 2nd ed. Cairo: Dune.",
        ),
        (
            Nature,
            "1",
            "1. Lee, A. & Roe, B. Rivers (2nd ed., Cairo: Dune, 2020).",
        ),
    ] {
        assert_eq!(
            book().preview(style, 1),
            (cited.to_owned(), listed.to_owned()),
            "{style:?}"
        );
    }
}

#[test]
fn an_article_a_page_and_an_arabic_book() {
    let article = Source {
        kind: "JournalArticle".into(),
        author: "Lee, Ann".into(),
        title: "Flow".into(),
        journal: "Water".into(),
        year: "2021".into(),
        volume: "4".into(),
        issue: "2".into(),
        pages: "10-20".into(),
        doi: "https://doi.org/10.1000/xyz".into(),
        ..Default::default()
    };
    assert_eq!(
        article.preview(CitationStyle::Apa, 1).1,
        "Lee, A. (2021). Flow. Water, 4(2), 10-20. https://doi.org/10.1000/xyz"
    );
    let page = Source {
        kind: "InternetSite".into(),
        title: "Home".into(),
        year: "2023".into(),
        url: "https://example.org".into(),
        accessed: "2024-3-5".into(),
        ..Default::default()
    };
    assert_eq!(
        page.preview(CitationStyle::Apa, 1).1,
        "Home. (2023). Retrieved March 5, 2024, from https://example.org"
    );
    let arabic = Source {
        author: "زيد، عمر".into(),
        title: "اللغة".into(),
        year: "2022".into(),
        publisher: "النهضة".into(),
        ..Default::default()
    };
    let (cited, listed) = arabic.preview(CitationStyle::Apa, 1);
    assert_eq!(cited, "(زيد، 2022)");
    assert_eq!(listed, "عمر زيد. (2022). اللغة. النهضة.");
    // A source without a year says so, and no style writes nothing at all.
    for style in CitationStyle::ALL {
        let bare = Source {
            title: "Untitled notes".into(),
            ..Default::default()
        };
        let (cited, listed) = bare.preview(style, 3);
        assert!(!cited.is_empty(), "{style:?}");
        assert!(listed.contains("Untitled notes"), "{style:?}: {listed}");
        assert!(!listed.contains("..") && !listed.contains("()"), "{listed}");
    }
}

#[test]
fn every_kind_and_every_field_comes_back_from_the_file() {
    let mut edit = EditSession::new_blank(false);
    let all: Vec<Source> = SourceKind::ALL
        .into_iter()
        .enumerate()
        .map(|(i, kind)| {
            let mut source = Source {
                tag: format!("s{i}"),
                author: "Lee, Ann & Co".into(),
                editor: "أمين, سامي".into(),
                title: "A <title>".into(),
                year: "2020".into(),
                month: "3".into(),
                day: "9".into(),
                publisher: "Dune".into(),
                journal: "Water".into(),
                volume: "4".into(),
                issue: "2".into(),
                pages: "1-9".into(),
                url: "https://example.org/?a=1&b=2".into(),
                edition: "2".into(),
                city: "Cairo".into(),
                accessed: "2024-1-2".into(),
                doi: "10.1000/1".into(),
                number: "77".into(),
                ..Default::default()
            };
            kind.give(&mut source);
            assert_eq!(SourceKind::of(&source), kind);
            source
        })
        .collect();
    for style in CitationStyle::ALL {
        edit.save_sources(&all, style).unwrap();
        let again = EditSession::open(&saved(&edit)).unwrap();
        let (sources, own) = again.sources().unwrap();
        assert_eq!(own, style);
        assert_eq!(sources, all, "{style:?}");
    }
    let store = part(&saved(&edit), STORE);
    for element in [
        "b:BookTitle",
        "b:ConferenceName",
        "b:InternetSiteTitle",
        "b:PatentNumber",
        "b:StandardNumber",
        "b:ThesisType",
        "b:YearAccessed",
        "b:Editor",
    ] {
        assert!(store.contains(&format!("<{element}>")), "{element}");
    }
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join("every-source.docx");
        std::fs::write(path, saved(&edit)).unwrap();
    }
}

#[test]
fn what_another_program_wrote_stays_in_the_list() {
    let mut edit = EditSession::new_blank(false);
    let other = Source {
        tag: "other".into(),
        title: "Other".into(),
        ..Default::default()
    };
    edit.save_sources(&[book(), other], CitationStyle::Apa)
        .unwrap();
    let bytes = saved(&edit);
    let store = part(&bytes, STORE);
    let first = store.find("<b:Source>").unwrap();
    let last = store.find("</b:Source>").unwrap() + "</b:Source>".len();
    let foreign = r#"<b:Source><b:Tag>rivers</b:Tag><b:SourceType>Book</b:SourceType><b:Guid>{0F3A1C5E-0000-4000-8000-000000000001}</b:Guid><b:LCID>en-GB</b:LCID><b:Author><b:Author><b:NameList><b:Person><b:Last>Lee</b:Last><b:Middle>Q</b:Middle><b:First>Ann</b:First></b:Person></b:NameList></b:Author><b:Translator><b:NameList><b:Person><b:Last>Kay</b:Last></b:Person></b:NameList></b:Translator></b:Author><b:Title>Rivers</b:Title><b:Year>1999</b:Year><b:Medium>Microfilm</b:Medium><b:NumberVolumes>3</b:NumberVolumes></b:Source>"#;
    let store = format!("{}{foreign}{}", &store[..first], &store[last..]);
    let mut edit = EditSession::open(&with(&bytes, STORE, &store)).unwrap();
    let (mut sources, style) = edit.sources().unwrap();
    assert_eq!(sources[0].author, "Lee, Ann");

    // Another source changes: this one stays as it was, letter for letter.
    sources[1].title = "Changed".into();
    edit.save_sources(&sources, style).unwrap();
    assert!(part(&saved(&edit), STORE).contains(foreign));

    // This one changes: what the form does not show stays.
    sources[0].year = "2001".into();
    edit.save_sources(&sources, style).unwrap();
    let now = part(&saved(&edit), STORE);
    assert!(now.contains("<b:Year>2001</b:Year>") && !now.contains("1999"));
    for kept in [
        "0F3A1C5E",
        "<b:LCID>en-GB</b:LCID>",
        "<b:Middle>Q</b:Middle>",
        "<b:Translator>",
        "<b:Medium>Microfilm</b:Medium>",
        "<b:NumberVolumes>3</b:NumberVolumes>",
    ] {
        assert!(now.contains(kept), "{kept}");
    }
    assert!(edit.undo());
    assert!(part(&saved(&edit), STORE).contains(foreign));
    assert!(edit.redo());
    assert!(part(&saved(&edit), STORE).contains("2001"));
}

#[test]
fn numbered_styles_follow_the_text_and_titles_are_italic() {
    const RAISED: &str = r#"<w:rPr><w:vertAlign w:val="superscript"/>"#;
    let mut edit = EditSession::new_blank(false);
    let mut second = book();
    second.tag = "a-second".into();
    second.author = "Abel, Zoe".into();
    second.title = "Aral".into();
    edit.save_sources(&[second, book()], CitationStyle::Vancouver)
        .unwrap();
    for key in ["rivers", "a-second"] {
        edit.cite(end(&edit), key).unwrap();
    }
    assert_eq!(edit.paragraph_text(0).unwrap(), "(1)(2)");
    edit.make_listing(Listing::Bibliography).unwrap();
    let text = edit.full_text();
    assert!(text.find("Rivers").unwrap() < text.find("Aral").unwrap());

    // By name in a style without numbers.
    let (sources, _) = edit.sources().unwrap();
    edit.save_sources(&sources, CitationStyle::Harvard).unwrap();
    edit.refresh_listings().unwrap();
    let text = edit.full_text();
    assert!(text.contains("(Lee and Roe, 2020)"), "{text}");
    assert!(text.find("Aral").unwrap() < text.find("Rivers").unwrap());
    let main = part(&saved(&edit), "word/document.xml");
    assert!(main.contains("<w:i/>"), "{main}");
    assert!(!main.contains('\u{1}'));

    edit.save_sources(&sources, CitationStyle::Nature).unwrap();
    edit.refresh_listings().unwrap();
    let main = part(&saved(&edit), "word/document.xml");
    assert!(main.contains(r#"w:vertAlign w:val="superscript""#));
    // Both citations stand above the line, and in another style neither does.
    assert_eq!(main.matches(RAISED).count(), 2, "{main}");
    edit.save_sources(&sources, CitationStyle::Harvard).unwrap();
    edit.refresh_listings().unwrap();
    let main = part(&saved(&edit), "word/document.xml");
    assert!(!main.contains(RAISED), "{main}");
}
