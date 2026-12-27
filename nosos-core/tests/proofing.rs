// SPDX-License-Identifier: MPL-2.0
//! The languages a file gives its text, for checking the spelling.
use nosos_core::{edit::EditSession, write::write_docx, Block, Document, Proofing};
use std::io::{Cursor, Read, Write};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn docx(body: &str, styles: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, text) in [
        ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#.to_owned()),
        ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned()),
        ("word/_rels/document.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#.to_owned()),
        ("word/document.xml", format!("<w:document {NS}><w:body>{body}</w:body></w:document>")),
        ("word/styles.xml", format!("<w:styles {NS}>{styles}</w:styles>")),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn proofs(doc: &Document) -> Vec<(String, Proofing)> {
    let Block::Paragraph(p) = &doc.blocks[0] else {
        panic!("not a paragraph")
    };
    let proof = |f: &nosos_core::Format| f.proofing.as_deref().cloned().unwrap_or_default();
    p.runs
        .iter()
        .map(|r| (r.text.clone(), proof(&r.format)))
        .collect()
}

// ODT represents spaces as text:s elements. A single language span can
// therefore be read back as several runs, including one for the space.
fn proof_spans(doc: &Document) -> Vec<(String, Proofing)> {
    let mut spans: Vec<(String, Proofing)> = Vec::new();
    for (text, tags) in proofs(doc) {
        match spans.last_mut() {
            Some((previous, previous_tags)) if *previous_tags == tags => previous.push_str(&text),
            _ => spans.push((text, tags)),
        }
    }
    spans
}

fn proof(latin: &str, complex: &str, east_asia: &str, off: bool) -> Proofing {
    Proofing {
        latin: Some(latin.into()),
        complex: Some(complex.into()),
        east_asia: Some(east_asia.into()),
        off,
    }
}

#[test]
fn languages_come_from_the_styles_and_stay_in_the_file() {
    let bytes = docx(
        r#"<w:p><w:r><w:t xml:space="preserve">One </w:t></w:r><w:r><w:rPr><w:lang w:val="en-GB"/></w:rPr><w:t xml:space="preserve">colour </w:t></w:r><w:r><w:rPr><w:noProof/></w:rPr><w:t>kode</w:t></w:r></w:p><w:sectPr/>"#,
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault></w:docDefaults>"#,
    );
    let mut edit = EditSession::open(&bytes).unwrap();
    let want = [
        ("One ".to_owned(), proof("en-US", "ar-SA", "en-US", false)),
        (
            "colour ".to_owned(),
            proof("en-GB", "ar-SA", "en-US", false),
        ),
        ("kode".to_owned(), proof("en-US", "ar-SA", "en-US", true)),
    ];
    assert_eq!(proofs(edit.document()), want);

    // An edit leaves what the file says as it is.
    let end = nosos_core::edit::DocPos::new(0, 11);
    edit.insert_text(end, "too ", None, false).unwrap();
    let saved = write_docx(edit.document()).unwrap();
    let mut xml = String::new();
    zip::ZipArchive::new(Cursor::new(&saved))
        .unwrap()
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert!(
        xml.contains(
            r#"<w:rPr><w:lang w:val="en-GB"/></w:rPr><w:t xml:space="preserve">colour too </w:t>"#
        ),
        "{xml}"
    );
    assert_eq!(xml.matches("w:lang").count(), 1);

    // A new file has them too.
    let mut new = EditSession::new_blank(false).document().clone();
    new.blocks = nosos_core::parse(&bytes).unwrap().blocks;
    let copy = EditSession::open(&write_docx(&new).unwrap()).unwrap();
    assert_eq!(proofs(copy.document()), want);
}

#[test]
fn selected_run_languages_survive_splitting_patch_and_odt_conversion() {
    use nosos_core::{
        edit::{DocPos, DocRange, RunFormatPatch},
        write::write_odt,
    };
    let original = docx(
        r#"<w:p><w:r><w:rPr><w:lang w:val="fr-FR" w:bidi="fa-IR" w:eastAsia="ko-KR"/></w:rPr><w:t>Aword نصZ</w:t></w:r></w:p>"#,
        "",
    );
    let mut edit = EditSession::open(&original).unwrap();
    let range = DocRange::new(DocPos::new(0, 1), DocPos::new(0, "Aword نص".len()));
    let outside = proof("fr-FR", "fa-IR", "ko-KR", false);
    let languages = proof("en-GB", "ar-EG", "ja-JP", false);
    edit.apply_run_format(
        range,
        &RunFormatPatch {
            proofing: Some(languages.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let expected = [
        ("A".to_owned(), outside.clone()),
        ("word نص".to_owned(), languages),
        ("Z".to_owned(), outside.clone()),
    ];
    assert_eq!(proofs(edit.document()), expected);
    for (format, bytes) in [
        ("DOCX", write_docx(edit.document()).unwrap()),
        ("ODT", write_odt(edit.document()).unwrap()),
    ] {
        let reopened = EditSession::open(&bytes).unwrap();
        assert_eq!(reopened.full_text(), "Aword نصZ", "{format}");
        assert_eq!(proof_spans(reopened.document()), expected, "{format}");
    }
    assert!(edit.undo());
    assert_eq!(proofs(edit.document()), [("Aword نصZ".to_owned(), outside)]);
}
