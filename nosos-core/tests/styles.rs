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
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, xml) in [
        ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#.to_owned()),
        ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned()),
        ("word/_rels/document.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#.to_owned()),
        ("word/styles.xml", format!(r#"<w:styles xmlns:w="{W}">{styles}</w:styles>"#)),
        ("word/document.xml", format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#)),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap()
    }
    zip.finish().unwrap().into_inner()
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
