// SPDX-License-Identifier: MPL-2.0
//! Any style of a document can be given to paragraphs and to text, and the
//! file then names that style.
use nosos_core::{
    edit::{DocPos, DocRange, EditSession, ParaFormatPatch, RunFormatPatch},
    write::write_docx,
    Block, Document, Paragraph, Style, StyleKind, NO_STYLE,
};
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
/// The styles of a French Word, with one of the user.
const OWN: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="Normal"/><w:qFormat/><w:rPr><w:sz w:val="22"/></w:rPr></w:style><w:style w:type="character" w:default="1" w:styleId="Policepardfaut"><w:name w:val="Default Paragraph Font"/><w:semiHidden/></w:style><w:style w:type="paragraph" w:styleId="Titre1"><w:name w:val="heading 1"/><w:basedOn w:val="a"/><w:next w:val="Rapport"/><w:link w:val="Titre1Car"/><w:pPr><w:keepNext/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style><w:style w:type="character" w:customStyle="1" w:styleId="Titre1Car"><w:name w:val="Titre 1 Car"/><w:link w:val="Titre1"/><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Rapport"><w:name w:val="Report &amp; notes"/><w:basedOn w:val="a"/><w:pPr><w:spacing w:before="120"/><w:jc w:val="both"/></w:pPr><w:rPr><w:color w:val="1F4E79"/></w:rPr></w:style><w:style w:type="character" w:customStyle="1" w:styleId="Cle"><w:name w:val="Key word"/><w:rPr><w:b/><w:color w:val="C00000"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Cache"><w:name w:val="Old style"/><w:semiHidden/></w:style>"#;

fn package(styles: &str, body: &str) -> Vec<u8> {
    zipped(&parts(styles, body))
}
fn zipped(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, xml) in parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap()
    }
    zip.finish().unwrap().into_inner()
}
fn parts(styles: &str, body: &str) -> Vec<(&'static str, String)> {
    vec![
        ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#.to_owned()),
        ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned()),
        ("word/_rels/document.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#.to_owned()),
        ("word/styles.xml", format!(r#"<w:styles xmlns:w="{W}">{styles}</w:styles>"#)),
        ("word/document.xml", format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#)),
    ]
}
/// A file with a numbering part.
fn numbered(styles: &str, body: &str, numbering: &str) -> Vec<u8> {
    let mut all = parts(styles, body);
    all[0].1 = all[0].1.replace("</Types>", r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#);
    all[2].1 = all[2].1.replace("</Relationships>", r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#);
    let numbering = format!(r#"<w:numbering xmlns:w="{W}">{numbering}</w:numbering>"#);
    all.push(("word/numbering.xml", numbering));
    zipped(&all)
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}
/// The file as it is saved, its text and its styles. CI checks the files it
/// keeps with the Open XML SDK.
fn saved(edit: &EditSession, name: &str) -> (EditSession, String, String) {
    let bytes = write_docx(edit.document()).unwrap();
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::path::Path::new(&folder).join(format!("styles-{name}.docx"));
        std::fs::write(file, &bytes).unwrap();
    }
    (
        EditSession::open(&bytes).unwrap(),
        part(&bytes, "word/document.xml"),
        part(&bytes, "word/styles.xml"),
    )
}
fn text(words: &str) -> String {
    format!("<w:p><w:r><w:t>{words}</w:t></w:r></w:p>")
}
fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
    let all = doc.blocks.iter().filter_map(|b| match b {
        Block::Paragraph(p) => Some(&**p),
        _ => None,
    });
    all.collect()
}
fn range(from: (usize, usize), to: (usize, usize)) -> DocRange {
    DocRange::new(DocPos::new(from.0, from.1), DocPos::new(to.0, to.1))
}
fn style(edit: &EditSession, name: &str) -> Style {
    let mut all = edit.styles().list().unwrap().into_iter();
    all.find(|s| &*s.name == name).unwrap()
}
fn key(edit: &EditSession, name: &str) -> std::sync::Arc<str> {
    style(edit, name).key
}
/// The parts of a look that a style of these tests says.
fn look(p: &Paragraph) -> (u8, String, Option<f32>, bool, Option<[u8; 3]>) {
    let r = &p.runs.last().unwrap().format;
    (
        p.format.heading,
        p.format.align.to_string(),
        r.size,
        r.bold,
        r.color,
    )
}

#[test]
fn the_list_has_the_styles_of_the_file_and_the_usual_ones() {
    let edit = EditSession::open(&package(OWN, &text("one"))).unwrap();
    let all = edit.styles().list().unwrap();
    let names: Vec<_> = all.iter().map(|s| &*s.name).collect();
    assert_eq!(names[0], "Normal", "{names:?}");
    for name in [
        "heading 1",
        "heading 6",
        "Report & notes",
        "Key word",
        "Title",
        "Subtitle",
        "Quote",
        "Strong",
        "caption",
    ] {
        let count = names.iter().filter(|n| **n == name).count();
        assert_eq!(count, 1, "{name} in {names:?}");
    }
    // The other face of a heading, and what a character has without a style.
    for name in ["Titre 1 Car", "Default Paragraph Font"] {
        assert!(!names.contains(&name), "{name}");
    }
    assert!(style(&edit, "Old style").hidden);
    let heading = style(&edit, "heading 1");
    assert_eq!((&*heading.id, heading.look.size), ("Titre1", Some(18.)));
    assert!(heading.look.bold && heading.look.heading == 1);
    assert_eq!(style(&edit, "heading 2").look.heading, 2);
    let word = style(&edit, "Key word");
    assert_eq!(word.kind, StyleKind::Character);
    assert_eq!(word.look.color, Some([0xc0, 0, 0]));
}

/// The file names the style and says nothing beside it.
#[test]
fn a_paragraph_takes_a_style_of_the_file_by_its_name_there() {
    let body = text("one") + &text("two") + &text("three");
    let mut edit = EditSession::open(&package(OWN, &body)).unwrap();
    let before = edit.document().blocks.clone();
    let report = key(&edit, "Report & notes");
    edit.apply_style(range((0, 1), (0, 1)), &report).unwrap();
    let heading = key(&edit, "heading 1");
    edit.apply_style(range((1, 1), (1, 1)), &heading).unwrap();
    let (again, xml, styles) = saved(&edit, "own");
    for doc in [edit.document(), again.document()] {
        let all = paragraphs(doc);
        let blue = Some([0x1f, 0x4e, 0x79]);
        assert_eq!(look(all[0]), (0, "both".into(), Some(11.), false, blue));
        assert_eq!(all[0].format.spacing[0], Some(6.));
        assert_eq!(look(all[1]).0, 1);
        assert_eq!(look(all[1]).2, Some(18.));
        assert!(look(all[1]).3 && all[1].format.keep);
        assert_eq!(look(all[2]).2, Some(11.));
    }
    assert!(xml.contains(r#"<w:pStyle w:val="Rapport"/>"#), "{xml}");
    assert!(xml.contains(r#"<w:pStyle w:val="Titre1"/>"#), "{xml}");
    for direct in ["w:jc", "w:color", "w:sz", "<w:b/>", "w:spacing"] {
        assert!(!xml.contains(direct), "{direct} in {xml}");
    }
    assert!(!styles.contains("Heading1"), "{styles}");
    // Two steps back.
    assert!(edit.undo() && edit.undo());
    let texts = |blocks: &[Block]| format!("{blocks:?}");
    assert_eq!(texts(&edit.document().blocks), texts(&before));
}

#[test]
fn a_usual_style_comes_into_the_file_when_it_is_used() {
    let mut edit = EditSession::open(&package(OWN, &(text("one") + &text("two")))).unwrap();
    for (block, name) in [(0, "Title"), (1, "heading 3")] {
        let key = key(&edit, name);
        edit.apply_style(range((block, 0), (block, 0)), &key)
            .unwrap();
    }
    let (again, xml, styles) = saved(&edit, "usual");
    assert!(xml.contains(r#"<w:pStyle w:val="Title"/>"#), "{xml}");
    assert!(xml.contains(r#"<w:pStyle w:val="Heading3"/>"#), "{xml}");
    for id in ["Title", "Heading3"] {
        let own = format!(r#"w:styleId="{id}""#);
        assert_eq!(styles.matches(&own).count(), 1, "{styles}");
    }
    // Those that were only looked at do not.
    assert!(!styles.contains("Subtitle"), "{styles}");
    let all = paragraphs(again.document());
    assert_eq!(look(all[0]).2, Some(28.));
    assert_eq!(look(all[1]).0, 3);
    // It is one of the file from then on.
    assert_eq!(&*style(&again, "Title").id, "Title");
}

/// A file without styles, and a new document.
#[test]
fn a_document_without_styles_takes_the_usual_ones() {
    let bare = EditSession::open(&package("", &(text("one") + &text("two")))).unwrap();
    let mut new = EditSession::new_blank(false);
    let end = new
        .insert_text(DocPos::new(0, 0), "one", None, false)
        .unwrap();
    let next = new.split_paragraph(end).unwrap();
    new.insert_text(next, "two", None, false).unwrap();
    for (name, mut edit) in [("bare", bare), ("new", new)] {
        for (block, style) in [(0, "heading 2"), (1, "Quote")] {
            let key = key(&edit, style);
            edit.apply_style(range((block, 0), (block, 0)), &key)
                .unwrap();
        }
        let strong = key(&edit, "Strong");
        edit.apply_style(range((1, 0), (1, 1)), &strong).unwrap();
        let (again, xml, _) = saved(&edit, name);
        assert!(xml.contains(r#"<w:pStyle w:val="Heading2"/>"#), "{xml}");
        assert!(xml.contains(r#"<w:pStyle w:val="Quote"/>"#), "{xml}");
        assert!(xml.contains(r#"<w:rStyle w:val="Strong"/>"#), "{xml}");
        for doc in [edit.document(), again.document()] {
            let all = paragraphs(doc);
            assert_eq!(all[0].format.heading, 2, "{name}");
            assert!(all[1].runs.iter().all(|r| r.format.italic), "{name}");
            let bold: Vec<_> = all[1].runs.iter().map(|r| r.format.bold).collect();
            assert_eq!(bold, [true, false], "{name}");
            assert_eq!(&*all[1].format.align, "center", "{name}");
        }
        // Back to plain text.
        let mut edit = again;
        let plain = edit.styles().heading(0);
        edit.apply_style(range((0, 0), (1, 0)), &plain).unwrap();
        let (again, ..) = saved(&edit, &format!("{name}-back"));
        for p in paragraphs(again.document()) {
            assert_eq!(p.format.heading, 0, "{name}");
            assert_ne!(&*p.format.align, "center", "{name}");
        }
    }
}

/// As in Word: what most of the text says goes, and a word that stands out
/// goes on standing out.
#[test]
fn a_style_keeps_the_words_that_stand_out() {
    let words = r#"<w:p><w:pPr><w:ind w:left="720"/><w:jc w:val="right"/></w:pPr><w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t xml:space="preserve">most of it </w:t></w:r><w:r><w:rPr><w:i/><w:sz w:val="40"/></w:rPr><w:t>word</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&package(OWN, words)).unwrap();
    let report = key(&edit, "Report & notes");
    edit.apply_style(range((0, 0), (0, 0)), &report).unwrap();
    let (again, xml, _) = saved(&edit, "words");
    for doc in [edit.document(), again.document()] {
        let p = paragraphs(doc)[0];
        assert_eq!((&*p.format.align, p.format.indent), ("both", [0.; 3]));
        let runs: Vec<_> = p
            .runs
            .iter()
            .map(|r| (r.format.italic, r.format.size))
            .collect();
        assert_eq!(runs, [(false, Some(11.)), (true, Some(11.))]);
    }
    assert!(!xml.contains("w:sz") && !xml.contains("w:ind"), "{xml}");
    // Clearing takes that word too, and leaves the style.
    edit.clear_formatting(range((0, 0), (0, 0))).unwrap();
    let (again, xml, _) = saved(&edit, "words-clear");
    let p = paragraphs(again.document())[0];
    assert_eq!(&*p.format.style_id, "Rapport");
    assert!(p.runs.iter().all(|r| !r.format.italic));
    assert!(!xml.contains("<w:i"), "{xml}");
}

#[test]
fn selected_text_takes_a_character_style_and_loses_it() {
    let body = r#"<w:p><w:r><w:rPr><w:i/></w:rPr><w:t>one two three</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&package(OWN, body)).unwrap();
    let word = key(&edit, "Key word");
    edit.apply_style(range((0, 4), (0, 7)), &word).unwrap();
    let (again, xml, _) = saved(&edit, "text");
    assert!(xml.contains(r#"<w:rStyle w:val="Cle"/>"#), "{xml}");
    for doc in [edit.document(), again.document()] {
        let p = paragraphs(doc)[0];
        let runs = p.runs.iter().map(|r| {
            let f = &r.format;
            (&*r.text, f.bold, f.italic, f.color)
        });
        let runs: Vec<_> = runs.collect();
        let red = Some([0xc0, 0, 0]);
        let expected = [
            ("one ", false, true, None),
            ("two", true, false, red),
            (" three", false, true, None),
        ];
        assert_eq!(runs, expected);
    }
    // Only what is selected is cleared.
    let mut edit = again;
    edit.clear_formatting(range((0, 4), (0, 7))).unwrap();
    let (again, xml, _) = saved(&edit, "text-clear");
    assert!(!xml.contains("w:rStyle"), "{xml}");
    let p = paragraphs(again.document())[0];
    let italic: Vec<_> = p.runs.iter().map(|r| r.format.italic).collect();
    assert_eq!(italic, [true, false, true]);
}

/// Enter at the end goes on in the style that comes after, and in the middle
/// in the same one.
#[test]
fn enter_goes_on_in_the_next_style() {
    let mut edit = EditSession::open(&package(OWN, &text("one"))).unwrap();
    let heading = key(&edit, "heading 1");
    edit.apply_style(range((0, 0), (0, 0)), &heading).unwrap();
    let next = edit.split_paragraph(DocPos::new(0, 3)).unwrap();
    edit.insert_text(next, "under", None, false).unwrap();
    edit.split_paragraph(DocPos::new(0, 1)).unwrap();
    let (again, ..) = saved(&edit, "next");
    let ids: Vec<_> = paragraphs(again.document())
        .iter()
        .map(|p| p.format.style_id.to_string())
        .collect();
    assert_eq!(ids, ["Titre1", "Titre1", "Rapport"]);
}

/// The place of a style in a list, a cell and right-to-left text.
#[test]
fn lists_cells_and_arabic_take_styles() {
    let mut edit = EditSession::open(&package(OWN, &(text("one") + &text("نص عربي")))).unwrap();
    edit.set_list(0, 0, "decimal").unwrap();
    let rtl = ParaFormatPatch {
        rtl: Some(true),
        ..Default::default()
    };
    edit.apply_paragraph_format(1, 1, &rtl).unwrap();
    let report = key(&edit, "Report & notes");
    edit.apply_style(range((0, 0), (1, 1)), &report).unwrap();
    let table = edit.insert_table(1, 1, 1).unwrap();
    edit.edit_cell(table, (0, 0), |cell| {
        cell.insert_text(DocPos::new(0, 0), "cell", None, false)?;
        cell.apply_style(range((0, 0), (0, 0)), "+Quote")
    })
    .unwrap();
    let (again, xml, styles) = saved(&edit, "places");
    assert!(!xml.contains("w:numPr"), "{xml}");
    assert!(styles.contains(r#"w:styleId="Quote""#), "{styles}");
    for doc in [edit.document(), again.document()] {
        let all = paragraphs(doc);
        assert_eq!(all[0].runs[0].text, "one");
        assert_eq!(all[1].format.bidi, Some(true));
        assert_eq!(&*all[1].format.align, "both");
        let cell = doc.blocks.iter().find_map(|b| match b {
            Block::Table(rows) => Some(&rows[0][0].paragraphs[0]),
            _ => None,
        });
        let cell = cell.unwrap();
        assert!(&*cell.format.style_id == "Quote" && cell.runs[0].format.italic);
    }
}

/// What was changed after the style is said beside it.
#[test]
fn a_look_given_after_the_style_is_kept_beside_it() {
    let mut edit = EditSession::open(&package(OWN, &text("one two"))).unwrap();
    let heading = key(&edit, "heading 1");
    edit.apply_style(range((0, 0), (0, 0)), &heading).unwrap();
    let small = RunFormatPatch {
        size: Some(10.),
        bold: Some(false),
        ..Default::default()
    };
    edit.apply_run_format(range((0, 0), (0, 3)), &small)
        .unwrap();
    let center = ParaFormatPatch {
        align: Some("center".into()),
        ..Default::default()
    };
    edit.apply_paragraph_format(0, 0, &center).unwrap();
    let (again, xml, _) = saved(&edit, "beside");
    assert!(xml.contains(r#"<w:pStyle w:val="Titre1"/>"#), "{xml}");
    let p = paragraphs(again.document())[0];
    assert_eq!(&*p.format.align, "center");
    let runs: Vec<_> = p
        .runs
        .iter()
        .map(|r| (r.format.bold, r.format.size))
        .collect();
    assert_eq!(runs, [(false, Some(10.)), (true, Some(18.))]);
}

/// A file that is wrong about its styles, and keys of none.
#[test]
fn strange_styles_do_no_harm() {
    let loops = r#"<w:style w:type="paragraph" w:styleId="A"><w:name w:val="A"/><w:basedOn w:val="B"/><w:next w:val="gone"/></w:style><w:style w:type="paragraph" w:styleId="B"><w:name w:val="B"/><w:basedOn w:val="A"/></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Of the user {}"/></w:style><w:style w:type="paragraph"><w:name w:val="no id"/></w:style><w:style w:type="paragraph" w:styleId="q&quot;&lt;"><w:name w:val=""/></w:style>"#;
    let mut edit = EditSession::open(&package(loops, &text("one"))).unwrap();
    let all = edit.styles().list().unwrap();
    for style in &all {
        // Each gives a file that opens, or says why not.
        if edit.apply_style(range((0, 0), (0, 3)), &style.key).is_ok() {
            let bytes = write_docx(edit.document()).unwrap();
            EditSession::open(&bytes).unwrap();
        }
    }
    // Word's own Quote gets an id that is free.
    edit.apply_style(range((0, 0), (0, 3)), "+Quote").unwrap();
    let (again, _, styles) = saved(&edit, "strange");
    assert!(styles.contains("Of the user {}"), "{styles}");
    assert_eq!(styles.matches(r#"w:styleId="Quote""#).count(), 1);
    assert!(paragraphs(again.document())[0].runs[0].format.italic);
    let revision = edit.revision();
    for key in ["", "=gone", "+gone", "Quote"] {
        let refused = edit.apply_style(range((0, 0), (0, 3)), key);
        assert_eq!(refused.unwrap_err(), NO_STYLE, "{key}");
    }
    assert_eq!(edit.revision(), revision);
}

/// Word hides the headings that a file does not use yet.
#[test]
fn the_usual_styles_are_never_hidden() {
    let hidden = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:uiPriority w:val="9"/><w:semiHidden/><w:unhideWhenUsed/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style>"#;
    let edit = EditSession::open(&package(hidden, &text("one"))).unwrap();
    let heading = style(&edit, "heading 2");
    assert_eq!((&*heading.key, heading.hidden), ("=Heading2", false));
}

/// The mark and the indent of an item are there before the file is read again.
#[test]
fn a_style_with_a_list_of_its_own_numbers_the_paragraph() {
    let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:numPr><w:numId w:val="2"/></w:numPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="ListBullet"><w:name w:val="List Bullet"/><w:basedOn w:val="Normal"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Intro"><w:name w:val="Intro"/><w:basedOn w:val="Normal"/><w:next w:val="ListBullet"/></w:style>"#;
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:pStyle w:val="ListBullet"/><w:lvlText w:val="•"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="Heading1"/><w:lvlText w:val="%1)"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="432" w:hanging="432"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>"#;
    let body = ["one", "two", "three", "four"].map(text).concat();
    let mut edit = EditSession::open(&numbered(styles, &body, numbering)).unwrap();
    let before = format!("{:?}", edit.document().blocks);
    let names = ["heading 1", "List Bullet", "heading 1", "Intro"];
    for (block, name) in names.into_iter().enumerate() {
        let key = key(&edit, name);
        edit.apply_style(range((block, 0), (block, 0)), &key)
            .unwrap()
    }
    let seen = |doc: &Document| -> Vec<_> {
        let all = paragraphs(doc).into_iter();
        all.map(|p| (p.runs[0].text.trim().to_owned(), p.format.indent))
            .collect()
    };
    let (again, xml, _) = saved(&edit, "numbered");
    let now = seen(edit.document());
    assert_eq!(now, seen(again.document()));
    assert_eq!((&*now[0].0, &*now[1].0, &*now[2].0), ("1)", "•", "2)"));
    assert!(now[1].1.iter().any(|side| *side > 0.), "{now:?}");
    // The style says it all.
    assert!(!xml.contains("w:numPr") && !xml.contains("w:ind"), "{xml}");
    let texts: Vec<_> = paragraphs(edit.document())
        .iter()
        .map(|p| p.runs[1..].iter().map(|r| &*r.text).collect::<String>())
        .collect();
    assert_eq!(texts, ["one", "two", "three", ""]);

    // A heading of the file goes on in the style after it, without its number.
    let end = |p: &Paragraph| p.runs.iter().map(|r| r.text.len()).sum::<usize>();
    let mut typed = again;
    let at = end(paragraphs(typed.document())[2]);
    let next = typed.split_paragraph(DocPos::new(2, at)).unwrap();
    typed.insert_text(next, "under", None, false).unwrap();
    let (again, ..) = saved(&typed, "numbered-next");
    for doc in [typed.document(), again.document()] {
        let p = paragraphs(doc)[3];
        assert_eq!((&*p.format.style_id, &*p.runs[0].text), ("Normal", "under"));
        assert_eq!((p.format.heading, &*p.format.list), (0, ""));
    }
    assert!(typed.undo() && typed.undo());

    // Enter starts an item where that is the style that comes after.
    let next = typed.split_paragraph(DocPos::new(3, 4)).unwrap();
    typed.insert_text(next, "five", None, false).unwrap();
    let (again, ..) = saved(&typed, "numbered-enter");
    let now = seen(typed.document());
    assert_eq!(&*now[4].0, "•");
    assert_eq!(now, seen(again.document()));

    for _ in names {
        assert!(edit.undo())
    }
    assert_eq!(format!("{:?}", edit.document().blocks), before);
}

/// Word draws the number of an item in the character style of its paragraph
/// mark, under what is written on the mark and what the level of the list says.
#[test]
fn the_number_of_an_item_shows_the_style_of_its_paragraph_mark() {
    let level = |i: u8, look: &str| {
        format!(
            r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%{}."/><w:lvlJc w:val="left"/>{look}</w:lvl>"#,
            i + 1
        )
    };
    let numbering = format!(
        r#"<w:abstractNum w:abstractNumId="0">{}{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
        level(0, ""),
        level(1, r#"<w:rPr><w:color w:val="008000"/></w:rPr>"#),
    );
    let item = |level: u8, mark: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr><w:rPr>{mark}</w:rPr></w:pPr><w:r><w:t>text</w:t></w:r></w:p>"#
        )
    };
    let named = r#"<w:rStyle w:val="Cle"/>"#;
    let body = [
        item(0, named),
        item(0, &format!(r#"{named}<w:b w:val="0"/><w:sz w:val="40"/>"#)),
        item(1, named),
        // Not a style of text, and one the file does not have.
        item(0, r#"<w:rStyle w:val="Rapport"/>"#),
        item(0, r#"<w:rStyle w:val="Nowhere"/>"#),
        "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"4000\"/></w:tblGrid><w:tr><w:tc><w:tcPr/>"
            .to_owned()
            + &item(0, named)
            + "</w:tc></w:tr></w:tbl><w:p/>",
    ]
    .concat();
    let numbers = |doc: &Document| -> Vec<_> {
        let cell = doc.blocks.iter().filter_map(|b| match b {
            Block::Table(rows) => Some(&rows[0][0].paragraphs[0]),
            _ => None,
        });
        let items = paragraphs(doc).into_iter().take(5).chain(cell);
        items
            .map(|p| {
                let (number, text) = (&p.runs[0].format, &p.runs[1].format);
                assert!(number.generated_marker && !text.bold && text.color.is_none());
                (number.color, number.bold, number.size)
            })
            .collect()
    };
    let red = Some([0xC0, 0, 0]);
    let mut edit = EditSession::open(&numbered(OWN, &body, &numbering)).unwrap();
    let seen = [
        (red, true, Some(11.)),
        (red, false, Some(20.)),
        (Some([0, 0x80, 0]), true, Some(11.)),
        (None, false, Some(11.)),
        (None, false, Some(11.)),
        (red, true, Some(11.)),
    ];
    assert_eq!(numbers(edit.document()), seen);

    // It stays when the text is edited, and the file goes on naming the style.
    let at = paragraphs(edit.document())[0].runs[0].text.len();
    edit.insert_text(DocPos::new(0, at), "more ", None, false)
        .unwrap();
    let (again, xml, _) = saved(&edit, "mark-style");
    assert_eq!(numbers(edit.document()), seen);
    assert_eq!(numbers(again.document()), seen);
    assert_eq!(xml.matches(r#"<w:rStyle w:val="Cle"/>"#).count(), 4);

    // Text that is given a colour gives it to its number, over the style.
    let end = |edit: &EditSession, block: usize| -> usize {
        let p = paragraphs(edit.document())[block];
        p.runs.iter().map(|r| r.text.len()).sum()
    };
    let blue = RunFormatPatch {
        color: Some(Some([0, 0, 0xFF])),
        ..Default::default()
    };
    edit.apply_run_format(range((0, 0), (0, end(&edit, 0))), &blue)
        .unwrap();
    let (again, ..) = saved(&edit, "mark-style-over");
    for doc in [edit.document(), again.document()] {
        let number = &paragraphs(doc)[0].runs[0].format;
        assert_eq!((number.color, number.bold), (Some([0, 0, 0xFF]), true));
    }
    assert!(edit.undo());

    // The number after Enter has it too, and what is typed goes on as before.
    let next = edit.split_paragraph(DocPos::new(0, end(&edit, 0))).unwrap();
    edit.insert_text(next, "next", None, false).unwrap();
    let (again, ..) = saved(&edit, "mark-style-enter");
    for doc in [edit.document(), again.document()] {
        let runs = &paragraphs(doc)[1].runs;
        let [number, text] = [0, 1].map(|i| &runs[i].format);
        assert_eq!((number.color, number.bold), (red, true));
        assert_eq!((text.color, text.bold), (None, false));
    }
}

/// Files from before the first marked version have the spacing of a new
/// document without saying so.
#[test]
fn an_old_file_of_nosos_keeps_its_spacing_with_a_new_style() {
    let new = EditSession::new_blank(false);
    let bytes = write_docx(new.document()).unwrap();
    let remove = |name: &'static str, start: &str, end: &str| {
        let mut text = part(&bytes, name);
        let from = text.find(start).unwrap();
        let to = from + text[from..].find(end).unwrap() + end.len();
        text.replace_range(from..to, "");
        (name, text)
    };
    let old = [
        remove("word/styles.xml", "<w:docDefaults>", "</w:docDefaults>"),
        remove("_rels/.rels", r#"<Relationship Id="rId2""#, "/>"),
        remove(
            "[Content_Types].xml",
            r#"<Override PartName="/docProps/app.xml""#,
            "/>",
        ),
        // Its paragraphs say nothing of their spacing, unlike those of today.
        (
            "word/document.xml",
            parts("", &["one", "two", "three"].map(text).concat())
                .pop()
                .unwrap()
                .1,
        ),
    ];
    let with = |changed: &[(&str, String)]| -> Vec<u8> {
        let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let names = zip.file_names().flatten();
        let mut names: Vec<_> = names.map(|n| n.into_owned()).collect();
        names.retain(|n| n != "docProps/app.xml");
        let all: Vec<_> = names
            .iter()
            .map(|name| {
                let new = changed.iter().rev().find(|(n, _)| n == name);
                let mut xml = String::new();
                zip.by_name(name).unwrap().read_to_string(&mut xml).unwrap();
                (&**name, new.map_or(xml, |(_, new)| new.clone()))
            })
            .collect();
        zipped(&all)
    };
    let spacing = |edit: &EditSession| -> Vec<_> {
        let all = paragraphs(edit.document());
        all[1..3].iter().map(|p| p.format.spacing).collect()
    };
    let comfortable = vec![[None, Some(8.), Some(-1.15)]; 2];
    let open = |bytes: &[u8]| EditSession::open(bytes).unwrap();
    let legacy = with(&old);
    assert_eq!(spacing(&open(&legacy)), comfortable);

    let mut titled = open(&legacy);
    titled.apply_style(range((0, 0), (0, 0)), "+Title").unwrap();
    let (mut again, xml, styles) = saved(&titled, "old");
    assert!(!xml.contains("w:spacing"), "{xml}");
    assert!(styles.contains(r#"w:styleId="Title""#), "{styles}");
    assert_eq!(spacing(&titled), comfortable);
    assert_eq!(spacing(&again), comfortable);
    // And once more, with another one.
    again.apply_style(range((0, 0), (0, 0)), "+Quote").unwrap();
    assert_eq!(spacing(&saved(&again, "old-twice").0), comfortable);
    // The first list and the first picture.
    let mut listed = open(&legacy);
    listed.set_list(0, 0, "bullet").unwrap();
    assert_eq!(spacing(&saved(&listed, "old-list").0), comfortable);
    let mut more = old.to_vec();
    let types = old[2].1.replace(
        "</Types>",
        r#"<Default Extension="png" ContentType="image/png"/></Types>"#,
    );
    more.push(("[Content_Types].xml", types));
    assert_eq!(spacing(&open(&with(&more))), comfortable);
    // A file that had pictures when it was first written has their types in the
    // middle, right after that of XML.
    let xml = r#"<Default Extension="xml" ContentType="application/xml"/>"#;
    let typed = |after: &str| {
        let mut more = old.to_vec();
        let types = old[2].1.replacen(xml, &format!("{xml}{after}"), 1);
        assert_ne!(types, old[2].1);
        more.push(("[Content_Types].xml", types));
        open(&with(&more))
    };
    let png = r#"<Default Extension="png" ContentType="image/png"/>"#;
    let jpg = r#"<Default Extension="jpg" ContentType="image/jpeg"/>"#;
    for types in [png.to_owned(), jpg.to_owned(), format!("{jpg}{png}")] {
        let pictured = typed(&types);
        assert_eq!(spacing(&pictured), comfortable, "{types}");
        let again = saved(&pictured, "old-picture").0;
        assert_eq!(spacing(&again), comfortable, "{types}");
    }
    // The old writer did not write these.
    for types in [
        format!("{png}{png}"),
        png.replace("png", "PNG"),
        png.replace("image/png", "image/jpeg"),
        png.replace("/>", " />"),
        r#"<Default Extension="bin" ContentType="application/octet-stream"/>"#.to_owned(),
        format!(" {png}"),
    ] {
        assert_eq!(spacing(&typed(&types)), [[None; 3]; 2], "{types}");
    }
    // Another app may have changed what is there, or said what it wants.
    for (from, to) in [
        ("w:val=\"24\"", "w:val=\"22\""),
        ("</w:styles>", "<w:docDefaults/></w:styles>"),
        ("</w:styles>", "</w:styles> "),
    ] {
        let mut more = old.to_vec();
        more.push(("word/styles.xml", old[0].1.replace(from, to)));
        assert_eq!(spacing(&open(&with(&more))), [[None; 3]; 2], "{to}");
    }
}

/// Their color and line are of the link and the change, and the rest is of
/// the text.
#[test]
fn links_and_tracked_text_take_the_font_of_a_style() {
    let body = r#"<w:p><w:hyperlink w:anchor="there"><w:r><w:rPr><w:color w:val="0563C1"/><w:sz w:val="40"/><w:u w:val="single"/></w:rPr><w:t>link</w:t></w:r></w:hyperlink></w:p><w:p><w:ins w:id="7" w:author="A" w:date="2026-01-01T00:00:00Z"><w:r><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:sz w:val="40"/></w:rPr><w:t>new</w:t></w:r></w:ins></w:p>"#;
    let mut edit = EditSession::open(&package(OWN, body)).unwrap();
    let colors = |doc: &Document| -> Vec<_> {
        let runs = paragraphs(doc).into_iter().map(|p| &p.runs[0].format);
        runs.map(|f| (f.color, f.underline)).collect()
    };
    let before = colors(edit.document());
    assert_eq!(before[0], (Some([5, 0x63, 0xc1]), true));
    let report = key(&edit, "Report & notes");
    edit.apply_style(range((0, 0), (1, 0)), &report).unwrap();
    assert_eq!(before[1], (None, false));
    assert_eq!(colors(edit.document()), before);
    let (again, xml, _) = saved(&edit, "links");
    // Override the report style's blue without storing any preview ink.
    assert!(xml.contains(r#"<w:color w:val="auto"/>"#), "{xml}");
    for doc in [edit.document(), again.document()] {
        assert_eq!(colors(doc), before);
        for p in paragraphs(doc) {
            assert_eq!(p.runs[0].format.size, Some(11.));
            assert_ne!(&*p.runs[0].format.font, "Georgia");
        }
    }
    assert!(!xml.contains("Georgia") && !xml.contains("w:sz"), "{xml}");
    assert!(xml.contains("w:ins ") && xml.contains("0563C1"), "{xml}");
}

/// The place of a drop cap is not of its look. Its borders and shade are.
#[test]
fn a_frame_on_the_page_stays_and_borders_go() {
    let body = r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/><w:pBdr><w:top w:val="single" w:sz="8" w:space="1" w:color="FF0000"/></w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/></w:pPr><w:r><w:t>D</w:t></w:r></w:p>"#.to_owned()
        + &text("rop");
    let mut edit = EditSession::open(&package(OWN, &body)).unwrap();
    assert!(paragraphs(edit.document())[0].format.frame.is_some());
    let report = key(&edit, "Report & notes");
    edit.apply_style(range((0, 0), (0, 0)), &report).unwrap();
    let (again, xml, _) = saved(&edit, "frame");
    for doc in [edit.document(), again.document()] {
        assert!(paragraphs(doc)[0].format.frame.is_none());
    }
    assert!(xml.contains(r#"<w:framePr w:dropCap="drop""#), "{xml}");
    assert!(!xml.contains("w:pBdr") && !xml.contains("w:shd"), "{xml}");
}

#[test]
fn hidden_text_stays_editable_but_out_of_plain_text() {
    let body = r#"<w:p><w:r><w:t>one</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>two</w:t></w:r><w:r><w:br w:type="column"/></w:r></w:p>"#;
    let edit = EditSession::open(&package(OWN, body)).unwrap();
    let p = paragraphs(edit.document())[0];
    assert!(p.runs.iter().any(|r| r.format.hidden && r.text == "two"));
    assert!(p.runs.last().unwrap().format.column_break);
    assert!(!edit.full_text().contains("two"));
    use nosos_core::write::{export_text, ExportFormat};
    for format in [
        ExportFormat::PlainText,
        ExportFormat::Markdown,
        ExportFormat::Html,
    ] {
        let text = export_text(edit.document(), format).unwrap();
        assert!(!text.contains("two"));
        assert!(text.contains("one"));
    }
}

#[test]
fn clearing_takes_what_is_not_on_the_page_too() {
    let body = r#"<w:p><w:r><w:rPr><w:b/><w:outline/><w:shadow/><w:bdr w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:em w:val="dot"/></w:rPr><w:t>one</w:t></w:r><w:r><w:rPr><w:b/><w:vanish/></w:rPr><w:t>two</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&package(OWN, body)).unwrap();
    edit.clear_formatting(range((0, 0), (0, 0))).unwrap();
    // A second time there is nothing to take away.
    let revision = edit.revision();
    edit.clear_formatting(range((0, 0), (0, 0))).unwrap();
    assert_eq!(edit.revision(), revision);
    let (again, xml, _) = saved(&edit, "unseen");
    let hidden = r#"<w:r><w:rPr><w:b/><w:vanish/></w:rPr><w:t>two</w:t></w:r>"#;
    assert!(xml.contains(hidden), "{xml}");
    let seen = xml.replace(hidden, "");
    for gone in ["<w:b/>", "w:outline", "w:shadow", "w:bdr", "<w:em "] {
        assert!(!seen.contains(gone), "{gone} in {xml}");
    }
    let runs = &paragraphs(again.document())[0].runs;
    assert_eq!(runs.len(), 2, "{xml}");
    assert!(!runs[0].format.bold);
    assert!(runs[1].format.hidden && runs[1].format.bold);
}

#[test]
fn the_same_style_again_is_nothing_to_undo() {
    let mut edit = EditSession::open(&package(OWN, &text("one"))).unwrap();
    let plain = key(&edit, "Normal");
    edit.apply_style(range((0, 0), (0, 0)), &plain).unwrap();
    assert!(!edit.can_undo() && !edit.is_dirty());
    for name in ["Report & notes", "heading 1", "Title"] {
        let key = key(&edit, name);
        edit.apply_style(range((0, 0), (0, 0)), &key).unwrap();
        let revision = edit.revision();
        edit.apply_style(range((0, 0), (0, 0)), &key).unwrap();
        assert_eq!(edit.revision(), revision, "{name}");
        // And in the file that was saved.
        let (mut again, ..) = saved(&edit, "same");
        let key = self::key(&again, name);
        again.apply_style(range((0, 0), (0, 0)), &key).unwrap();
        assert!(!again.can_undo(), "{name}");
    }
}

/// As in Word, the cells of a table between the ends of the selection too.
#[test]
fn a_selection_across_a_table_styles_its_cells() {
    let cell = |words: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/></w:tcPr>{}</w:tc>"#,
            text(words)
        )
    };
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>"#,
        cell("left"),
        cell("right")
    );
    let body = text("one") + &table + &text("two");
    let mut edit = EditSession::open(&package(OWN, &body)).unwrap();
    let before = format!("{:?}", edit.document().blocks);
    let all = |doc: &Document| -> Vec<Paragraph> {
        let blocks = doc.blocks.iter().flat_map(|block| match block {
            Block::Paragraph(p) => vec![(**p).clone()],
            Block::Table(rows) => {
                let cells = rows.iter().flatten();
                cells.flat_map(|c| c.paragraphs.clone()).collect()
            }
            _ => vec![],
        });
        blocks.collect()
    };
    let report = key(&edit, "Report & notes");
    edit.apply_style(range((0, 0), (2, 3)), &report).unwrap();
    let word = key(&edit, "Key word");
    edit.apply_style(range((0, 1), (2, 1)), &word).unwrap();
    let (again, xml, _) = saved(&edit, "across");
    assert_eq!(xml.matches(r#"w:val="Rapport""#).count(), 4, "{xml}");
    for doc in [edit.document(), again.document()] {
        let all = all(doc);
        assert_eq!(all.len(), 4);
        assert!(all.iter().all(|p| &*p.format.style_id == "Rapport"));
        assert!(all[1..3].iter().all(|p| p.runs[0].format.bold));
        assert!(!all[0].runs[0].format.bold && all[0].runs[1].format.bold);
    }
    assert!(edit.undo() && edit.undo());
    assert_eq!(format!("{:?}", edit.document().blocks), before);
}

/// Only a heading stays with the next paragraph without saying so.
#[test]
fn a_style_with_an_outline_level_says_itself_what_it_keeps() {
    let chapter = r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Chapter"><w:name w:val="Chapter"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#;
    let mut edit = EditSession::open(&package(&(OWN.to_owned() + chapter), &text("one"))).unwrap();
    let chapter = key(&edit, "Chapter");
    edit.apply_style(range((0, 0), (0, 0)), &chapter).unwrap();
    let (again, xml, _) = saved(&edit, "outline");
    assert!(!xml.contains("w:keepNext"), "{xml}");
    for doc in [edit.document(), again.document()] {
        assert!(!paragraphs(doc)[0].format.keep);
    }
}

/// Whole texts are written in these two, and an item of a list goes on with
/// the list whatever comes after its style.
#[test]
fn enter_goes_on_in_a_style_without_a_next_one_and_in_a_list() {
    for (key, id, list) in [
        ("+No Spacing", "NoSpacing", false),
        ("+List Paragraph", "ListParagraph", true),
        ("+Quote", "Quote", true),
    ] {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "one", None, false)
            .unwrap();
        edit.apply_style(range((0, 0), (0, 0)), key).unwrap();
        if list {
            edit.set_list(0, 0, "bullet").unwrap()
        }
        // The last time in the file as it was saved.
        for block in 0..2 {
            let p = paragraphs(edit.document())[block];
            let end = p.runs.iter().map(|r| r.text.len()).sum();
            let next = edit.split_paragraph(DocPos::new(block, end)).unwrap();
            edit.insert_text(next, "more", None, false).unwrap();
            let (again, ..) = saved(&edit, &format!("on-{id}-{block}"));
            for doc in [edit.document(), again.document()] {
                let all = paragraphs(doc);
                assert_eq!(all.len(), block + 2, "{id}");
                for p in all {
                    assert_eq!(&*p.format.style_id, id);
                    assert_eq!(p.runs[0].format.generated_marker, list, "{id}");
                    assert_eq!(p.format.list, paragraphs(doc)[0].format.list);
                    assert_eq!(p.format.spacing, paragraphs(doc)[0].format.spacing);
                }
            }
            edit = again
        }
    }
}

/// Also one that was numbered by hand, before it is saved and after.
#[test]
fn plain_text_comes_after_a_numbered_heading() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "one", None, false)
        .unwrap();
    edit.apply_style(range((0, 0), (0, 0)), "+heading 1")
        .unwrap();
    edit.set_list(0, 0, "decimal").unwrap();
    let (again, ..) = saved(&edit, "heading-item");
    for mut edit in [edit, again] {
        let p = paragraphs(edit.document())[0];
        assert!(p.format.heading == 1 && p.runs[0].format.generated_marker);
        let end = p.runs.iter().map(|r| r.text.len()).sum();
        let next = edit.split_paragraph(DocPos::new(0, end)).unwrap();
        edit.insert_text(next, "two", None, false).unwrap();
        let p = paragraphs(edit.document())[1];
        assert_eq!((p.format.heading, &*p.format.list), (0, ""));
        assert_eq!(&*p.runs[0].text, "two");
    }
}

#[test]
fn painting_respects_paragraph_boundaries_and_round_trips() {
    let body = r#"<w:p><w:pPr><w:shd w:val="clear" w:fill="ABCDEF"/><w:bidi/><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t>سلام</w:t></w:r></w:p><w:p><w:pPr><w:bidi w:val="0"/></w:pPr><w:r><w:t>hello</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&package(OWN, body)).unwrap();
    let target = range((1, 0), (1, 5));
    let inline = edit.copy_formatting(range((0, 0), (0, 2))).unwrap();
    edit.paint_formatting(target, &inline).unwrap();
    let (again, _, _) = saved(&edit, "inline-paint");
    for doc in [edit.document(), again.document()] {
        let p = paragraphs(doc)[1];
        assert!(p.runs[0].format.bold);
        assert_eq!(p.format.bidi, Some(false));
        assert_ne!(&*p.format.align, "center");
        assert!(p.format.frame.is_none());
    }
    for end in [(0, "سلام".len()), (1, 0)] {
        let whole = edit.copy_formatting(range((0, 0), end)).unwrap();
        edit.paint_formatting(target, &whole).unwrap();
        let (again, _, _) = saved(&edit, "whole-paint");
        for doc in [edit.document(), again.document()] {
            let p = paragraphs(doc)[1];
            assert_eq!(p.format.bidi, Some(true));
            assert_eq!(&*p.format.align, "center");
            assert_eq!(p.format.frame.as_ref().unwrap().fill, Some([171, 205, 239]));
        }
        assert!(edit.undo());
        assert_eq!(paragraphs(edit.document())[1].format.bidi, Some(false));
    }
}

#[test]
fn painting_and_clearing_a_patterned_frame_survive_save() {
    use nosos_core::edit::Clear;
    let body = r#"<w:p><w:pPr><w:pBdr><w:left w:val="dashed" w:sz="12" w:space="3" w:color="112233"/></w:pBdr><w:shd w:val="diagCross" w:fill="FFFFFF" w:color="223344"/></w:pPr><w:r><w:t>from</w:t></w:r></w:p>"#.to_owned() + &text("to");
    let mut edit = EditSession::open(&package(OWN, &body)).unwrap();
    let brush = edit.copy_formatting(range((0, 0), (0, 4))).unwrap();
    let target = range((1, 0), (1, 2));
    edit.paint_formatting(target, &brush).unwrap();
    let (mut painted, xml, _) = saved(&edit, "paint-pattern");
    assert_eq!(xml.matches("diagCross").count(), 2);
    let original = &paragraphs(edit.document())[0].format.frame;
    for doc in [edit.document(), painted.document()] {
        assert_eq!(&paragraphs(doc)[1].format.frame, original);
    }
    painted.clear_direct(target, Clear::Paragraphs).unwrap();
    let (cleared, _, _) = saved(&painted, "clear-pattern");
    let rows = paragraphs(cleared.document());
    assert_eq!(&rows[0].format.frame, original);
    assert!(rows[1].format.frame.is_none());
}

#[test]
fn clear_layers_independently_or_as_one_edit() {
    use nosos_core::edit::Clear;
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Rapport"/><w:shd w:val="clear" w:fill="ABCDEF"/><w:bidi/><w:ind w:left="720"/><w:jc w:val="center"/></w:pPr><w:hyperlink w:anchor="here"><w:r><w:rPr><w:i/><w:sz w:val="40"/><w:vertAlign w:val="superscript"/></w:rPr><w:t>link</w:t></w:r></w:hyperlink></w:p>"#;
    for layer in [Clear::Characters, Clear::Paragraphs, Clear::All] {
        let mut edit = EditSession::open(&package(OWN, body)).unwrap();
        edit.clear_direct(range((0, 0), (0, 4)), layer).unwrap();
        assert!(edit.undo());
        let original = paragraphs(edit.document())[0];
        assert!(original.runs[0].format.italic && original.format.frame.is_some());
        assert!(edit.redo());
        let (again, _, _) = saved(&edit, "clear-layers");
        for doc in [edit.document(), again.document()] {
            let p = paragraphs(doc)[0];
            let run = &p.runs[0];
            assert_eq!(run.text, "link");
            assert_eq!(run.format.link.as_deref(), Some("#here"));
            assert_eq!(p.format.bidi, Some(true));
            assert_eq!(run.format.italic, layer == Clear::Paragraphs);
            assert_eq!(
                run.format.script == nosos_core::Script::Above,
                layer == Clear::Paragraphs
            );
            assert_eq!(
                run.format.size,
                Some(if layer == Clear::Paragraphs { 20. } else { 11. })
            );
            assert_eq!(p.format.frame.is_some(), layer == Clear::Characters);
            assert_eq!(
                &*p.format.align,
                if layer == Clear::Characters {
                    "center"
                } else {
                    "both"
                }
            );
        }
    }
}

#[test]
fn definition_edits_are_surgical_inherited_and_reversible() {
    let prefix = r#"<w:docDefaults/><w:latentStyles/><!--keep-->"#;
    let base = r#"<w:style w:type="paragraph" w:styleId="Base"><w:name w:val="Base"/><w:rPr><w:rFonts w:eastAsia="Keep"/><w:sz w:val="22"/><w:vanish w:val="0"/></w:rPr></w:style>"#;
    let rest = r#"<w:style w:type="paragraph" w:styleId="Mid"><w:name w:val="Middle"/><w:basedOn w:val="Base"/></w:style><w:style w:type="paragraph" w:styleId="End"><w:name w:val="End"/><w:basedOn w:val="Mid"/></w:style><x:extra xmlns:x="urn:test"/>"#;
    let bytes = package(
        &format!("{prefix}{base}{rest}"),
        r#"<w:p><w:pPr><w:pStyle w:val="End"/></w:pPr><w:r><w:t>Hello مرحبا</w:t></w:r><w:r><w:rPr><w:sz w:val="22"/></w:rPr><w:t>local</w:t></w:r></w:p>"#,
    );
    let mut e = EditSession::open(&bytes).unwrap();
    let mut d = e.style_definition("=Base").unwrap();
    d.based_on = "End".into();
    assert!(e.define_style("=Base", &d).is_err());
    assert!(!e.undo());
    d.based_on.clear();
    d.next = "Mid".into();
    d.outline = Some(3);
    d.latin = "Cambria".into();
    d.arabic = "Amiri".into();
    d.size = Some(13.5);
    d.cs_size = Some(18.);
    e.define_style("=Base", &d).unwrap();
    let check = |s: &EditSession| {
        let p = paragraphs(s.document())[0];
        assert_eq!(p.format.heading, 3);
        let f = &p.runs[0].format;
        assert_eq!(
            (&*f.font, &*f.western_font, &*f.cs_font),
            ("Cambria", "Cambria", "Amiri")
        );
        assert_eq!((f.size, f.cs_size), (Some(13.5), Some(18.)));
        assert_eq!(p.runs.last().unwrap().format.size, Some(11.));
    };
    check(&e);
    // This fixture deliberately contains a foreign extension.
    let saved_bytes = write_docx(e.document()).unwrap();
    let again = EditSession::open(&saved_bytes).unwrap();
    let xml = part(&saved_bytes, "word/styles.xml");
    check(&again);
    assert!(xml.starts_with(&format!(r#"<w:styles xmlns:w="{W}">{prefix}"#)));
    assert!(xml.ends_with(&format!("{rest}</w:styles>")));
    for keep in [
        r#"w:eastAsia="Keep""#,
        r#"<w:vanish w:val="0"/>"#,
        r#"w:val="27""#,
        r#"w:val="36""#,
    ] {
        assert!(xml.contains(keep), "{xml}");
    }
    assert_eq!(again.style_definition("=Base").unwrap(), d);
    assert!(e.undo());
    assert_eq!(
        part(&write_docx(e.document()).unwrap(), "word/styles.xml"),
        part(&bytes, "word/styles.xml")
    );
    assert!(e.redo());
    check(&e);
}

#[test]
fn creating_a_character_style_and_updating_its_base() {
    let mut e = EditSession::open(&package(
        OWN,
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="Cle"/></w:rPr><w:t>key</w:t></w:r></w:p>"#,
    ))
    .unwrap();
    let mut d = e.style_definition("").unwrap();
    d.character = true;
    d.name = "خاص & New".into();
    d.based_on = "Rapport".into();
    assert!(e.define_style("", &d).is_err());
    d.based_on = "Cle".into();
    e.define_style("", &d).unwrap();
    assert!(e.define_style("", &d).is_err());
    let k = key(&e, &d.name);
    assert!(e.undo());
    assert!(e.style_definition(&k).is_err());
    assert!(e.redo());
    let mut base = e.style_definition("=Cle").unwrap();
    base.italic = Some(true);
    e.define_style("=Cle", &base).unwrap();
    assert!(paragraphs(e.document())[0].runs[0].format.italic);
    let (again, _, xml) = saved(&e, "new-character");
    assert!(style(&again, &d.name).look.italic);
    assert!(xml.contains("خاص &amp; New"));
}

#[test]
fn selection_updates_paragraph_settings_and_explicit_body_text() {
    let mut e = EditSession::open(&package(
        OWN,
        r#"<w:p><w:pPr><w:pStyle w:val="Titre1"/></w:pPr><w:r><w:t>Sample</w:t></w:r></w:p>"#,
    ))
    .unwrap();
    let mut d = e.style_definition("=Titre1").unwrap();
    let mut sample = nosos_core::Format {
        bidi: Some(true),
        align: "right".into(),
        spacing: [Some(5.), Some(8.), Some(-1.5)],
        indent: [12., 18., -6.],
        color: Some([10, 20, 30]),
        underline: true,
        italic: true,
        ..Default::default()
    };
    d.match_selection(&sample, &sample);
    e.define_style("=Titre1", &d).unwrap();
    let (again, _, xml) = saved(&e, "selection");
    let p = paragraphs(again.document())[0];
    assert_eq!(p.format.heading, 0);
    assert_eq!(p.format.indent, sample.indent);
    assert_eq!(p.format.spacing, sample.spacing);
    assert_eq!(p.format.bidi, Some(true));
    assert_eq!(p.runs[0].format.color, sample.color);
    assert!(p.runs[0].format.italic && p.runs[0].format.underline);
    assert!(xml.contains(r#"w:hanging="120""#));
    assert!(xml.contains(r#"w:line="360""#));
    sample.size = Some(f32::NAN);
    d.match_selection(&sample, &sample);
    assert!(e.define_style("=Titre1", &d).is_err());
    d.size = Some(12.);
    d.based_on = "Titre1".into();
    assert!(e.define_style("=Titre1", &d).is_err());
}
