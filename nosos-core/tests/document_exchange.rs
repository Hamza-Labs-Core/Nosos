// SPDX-License-Identifier: MPL-2.0
use nosos_core::automation::without_macros;
use nosos_core::compare;
use nosos_core::compare::Options;
use nosos_core::edit::{DocPos, DocRange, EditSession};
use nosos_core::parse;
use nosos_core::write::write_docx;
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:v="urn:schemas-microsoft-com:vml""#;
fn pack(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = ZipWriter::new(Cursor::new(vec![]));
    for &(name, bytes) in parts {
        z.start_file(name, SimpleFileOptions::default()).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}
fn part(bytes: &[u8], key: &str) -> String {
    let mut z = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(key).unwrap().read_to_string(&mut s).unwrap();
    s
}
fn body(p: &str) -> String {
    format!(r#"<w:document {NS}><w:body>{p}</w:body></w:document>"#)
}
fn doc(p: &str) -> Vec<u8> {
    pack(&[("word/document.xml", body(p).as_bytes())])
}
fn para(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}
fn version(text: &str) -> Vec<u8> {
    let p = para(text);
    let main = body(&format!("{p}<w:tbl><w:tr><w:tc>{p}</w:tc></w:tr></w:tbl>"));
    pack(&[
        ("word/document.xml", main.as_bytes()),
        (
            "word/footnotes.xml",
            format!(r#"<w:footnotes {NS}><w:footnote w:id="1">{p}</w:footnote></w:footnotes>"#)
                .as_bytes(),
        ),
        (
            "word/endnotes.xml",
            format!(r#"<w:endnotes {NS}><w:endnote w:id="1">{p}</w:endnote></w:endnotes>"#)
                .as_bytes(),
        ),
        (
            "word/header1.xml",
            format!("<w:hdr {NS}>{p}</w:hdr>").as_bytes(),
        ),
        (
            "word/footer2.xml",
            format!("<w:ftr {NS}>{p}</w:ftr>").as_bytes(),
        ),
    ])
}
#[test]
fn review_every_story_by_word_then_save_again() {
    let out = compare::compare(
        &version("one old three"),
        &version("one new three"),
        Options::default(),
    )
    .unwrap();
    let parsed = parse(&out).unwrap();
    assert!(parsed.has_revisions);
    let saved = write_docx(&parsed).unwrap();
    let mut ids = std::collections::HashSet::new();
    for file in ["document", "footnotes", "endnotes", "header1", "footer2"] {
        let s = part(&saved, &format!("word/{file}.xml"));
        let xml = roxmltree::Document::parse(&s).unwrap();
        let mut count = 0;
        for n in xml
            .descendants()
            .filter(|n| matches!(n.tag_name().name(), "ins" | "del"))
        {
            let attr = |key| n.attributes().find(|a| a.name() == key).unwrap().value();
            assert!(ids.insert(attr("id").to_owned()));
            assert!(!attr("author").is_empty() && attr("date").ends_with('Z'));
            let t = n.descendants().find(|x| x.is_text()).unwrap();
            if n.tag_name().name() == "ins" {
                assert_eq!(t.text(), Some("new"))
            } else {
                assert_eq!(t.text(), Some("old"));
                assert_eq!(t.parent().unwrap().tag_name().name(), "delText")
            }
            count += 1;
        }
        assert_eq!(count, if file == "document" { 4 } else { 2 });
    }
}
#[test]
fn normalization_is_opt_in_and_keeps_revised_spelling() {
    let a = doc(&para("مَـرْحَبًا هٰذا"));
    let b = doc(&para("مرحبا هذا"));
    assert!(
        parse(&compare::compare(&a, &b, Options::default()).unwrap())
            .unwrap()
            .has_revisions
    );
    let out = compare::compare(
        &a,
        &b,
        Options {
            ignore_marks: true,
            ignore_tatweel: true,
            ..Options::default()
        },
    )
    .unwrap();
    assert!(!parse(&out).unwrap().has_revisions);
    assert!(part(&out, "word/document.xml").contains("مرحبا هذا"));
}
#[test]
fn combine_keeps_independent_insertions_and_a_shared_deletion_once() {
    let tracked = |first: bool| {
        let del =
            r#"<w:del w:id="1" w:author="Ali"><w:r><w:delText>old </w:delText></w:r></w:del>"#;
        let left = r#"<w:ins w:id="2" w:author="Ali"><w:r><w:t>before </w:t></w:r></w:ins>"#;
        let right = r#"<w:ins w:id="2" w:author="Lina" w:date="2020-01-01T10:00:00Z"><w:r><w:t> after</w:t></w:r></w:ins>"#;
        doc(&format!(
            "<w:p>{del}{}<w:r><w:t>base</w:t></w:r>{}</w:p>",
            if first { left } else { "" },
            if first { "" } else { right }
        ))
    };
    let out = compare::compare(
        &tracked(true),
        &tracked(false),
        Options {
            combine: true,
            ..Options::default()
        },
    )
    .unwrap();
    let xml = part(&out, "word/document.xml");
    for s in ["Ali", "Lina", "before", "after", "2020-01-01T10:00:00Z"] {
        assert!(xml.contains(s), "{xml}")
    }
    assert_eq!(xml.matches("old").count(), 1);
    assert_eq!(xml.matches("base").count(), 1);
    let t = roxmltree::Document::parse(&xml).unwrap();
    for n in t
        .descendants()
        .filter(|n| matches!(n.tag_name().name(), "ins" | "del"))
    {
        assert_eq!(n.parent().unwrap().tag_name().name(), "p");
    }
}
#[test]
fn project_and_task_pane_survive_edit_but_are_absent_from_copy() {
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="bin" ContentType="application/vnd.ms-office.vbaProject"/><Override PartName="/word/document.xml" ContentType="application/vnd.ms-word.document.macroEnabled.main+xml"/><Override PartName="/word/vbaData.xml" ContentType="application/vnd.ms-word.vbaData+xml"/><Override PartName="/word/webExtensions/taskpanes.xml" ContentType="application/vnd.ms-office.webextensiontaskpanes+xml"/></Types>"#;
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/><Relationship Id="r2" Type="http://schemas.microsoft.com/office/2011/relationships/webextensiontaskpanes" Target="webExtensions/taskpanes.xml"/></Relationships>"#;
    let b = pack(&[
        ("word/document.xml", body(&para("first")).as_bytes()),
        ("[Content_Types].xml", types.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/vbaProject.bin", b"binary\0vba"),
        ("word/vbaData.xml", b"<data/>"),
        ("word/_rels/vbaProject.bin.rels", b"<Relationships/>"),
        ("word/webExtensions/taskpanes.xml", b"<panes/>"),
    ]);
    let mut e = EditSession::open(&b).unwrap();
    assert!(e.document().has_automation());
    e.insert_text(DocPos::new(0, 0), "test ", None, false)
        .unwrap();
    let saved = write_docx(e.document()).unwrap();
    assert_eq!(part(&saved, "word/vbaProject.bin"), "binary\0vba");
    assert_eq!(part(&saved, "word/webExtensions/taskpanes.xml"), "<panes/>");
    let clean = without_macros(e.document()).unwrap();
    assert!(!parse(&clean).unwrap().has_automation());
    assert!(part(&clean, "word/document.xml").contains("test"));
    let z = ZipArchive::new(Cursor::new(&clean)).unwrap();
    let removed = |s: &str| s.contains("vba") || s.contains("webExtensions");
    assert!(!z.file_names().flatten().any(|s| removed(&s)));
    for key in ["[Content_Types].xml", "word/_rels/document.xml.rels"] {
        let s = part(&clean, key).to_lowercase();
        for bad in ["vba", "macroenabled", "webextension"] {
            assert!(!s.contains(bad))
        }
    }
    assert!(part(&clean, "[Content_Types].xml").contains("wordprocessingml.document.main+xml"));
    assert!(e.document().has_macros());
}

#[test]
fn embedded_package_has_locked_preview_or_file_card_and_round_trips() {
    for preview in [true, false] {
        let image = if preview {
            r#"<v:shape style="width:90pt;height:30pt"><v:imagedata r:id="img"/></v:shape>"#
        } else {
            ""
        };
        let object = format!(
            r#"<w:object>{image}<o:OLEObject Type="Embed" ProgID="Excel.Sheet.12" r:id="sheet"/></w:object>"#
        );
        let xml = body(&format!(
            "<w:p><w:r><w:t>near</w:t></w:r><w:r>{object}</w:r></w:p>"
        ));
        let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="sheet" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/package" Target="embeddings/data.xlsx"/><Relationship Id="img" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/preview.emf"/></Relationships>"#;
        let data = pack(&[
            ("word/document.xml", xml.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
            ("word/embeddings/data.xlsx", b"PK\x03\x04sheet"),
            ("word/media/preview.emf", b"vector"),
        ]);
        let mut e = EditSession::open(&data).unwrap();
        let d = e.document();
        let nosos_core::Block::Paragraph(p) = &d.blocks[0] else {
            panic!()
        };
        let run = p.runs.last().unwrap();
        if preview {
            let image = run.picture.as_ref().unwrap();
            assert!(image.locked && image.alt.contains("Excel.Sheet.12"));
            assert_eq!(image.data.as_deref(), Some(b"vector".as_slice()));
        } else {
            assert!(run.text.contains("data.xlsx") && run.text.contains("Excel.Sheet.12"))
        }
        assert_eq!(
            d.embedded_files().unwrap()[0].payload().unwrap(),
            b"PK\x03\x04sheet"
        );
        e.insert_text(DocPos::new(0, 0), "edited ", None, false)
            .unwrap();
        let edited = write_docx(e.document()).unwrap();
        assert!(part(&edited, "word/document.xml").contains(&object));
        assert_eq!(
            part(&edited, "word/embeddings/data.xlsx").as_bytes(),
            b"PK\x03\x04sheet"
        );
        assert_eq!(part(&edited, "word/media/preview.emf"), "vector");
    }
}
#[test]
fn insert_formatted_document_and_utf8_into_a_paragraph_then_undo() {
    let word = doc(
        r#"<w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/><w:b/></w:rPr><w:t>نص</w:t></w:r></w:p>"#,
    );
    let odt=pack(&[("content.xml",r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"><office:automatic-styles><style:style style:name="R" style:family="paragraph"><style:paragraph-properties style:writing-mode="rl-tb"/><style:text-properties fo:font-weight="bold"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="R">نص</text:p></office:text></office:body></office:document-content>"#.as_bytes()),("Basic/Standard/Module1.xml",b"<script/>")]);
    assert!(parse(&odt).unwrap().has_automation());
    for (extension, data) in [
        ("docx", word.as_slice()),
        ("odt", &odt),
        ("txt", "\u{feff}نص\r\ntext".as_bytes()),
    ] {
        let mut e = EditSession::new_blank(false);
        e.insert_text(DocPos::new(0, 0), "AB", None, false).unwrap();
        e.insert_file(DocRange::collapsed(DocPos::new(0, 1)), data, extension)
            .unwrap();
        let saved = write_docx(e.document()).unwrap();
        let d = parse(&saved).unwrap();
        let p = d
            .blocks
            .iter()
            .find_map(|b| match b {
                nosos_core::Block::Paragraph(p) if p.runs.iter().any(|r| r.text.contains("نص")) => {
                    Some(p)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(p.format.bidi, Some(true), "{extension}");
        let r = p.runs.iter().find(|r| r.text.contains("نص")).unwrap();
        if extension != "txt" {
            assert!(r.format.bold || r.format.cs_bold == Some(true))
        }
        if extension == "docx" {
            assert!(r.format.rtl)
        }
        if extension == "txt" {
            assert!(e.full_text().contains("text"))
        }
        e.undo();
        assert_eq!(e.full_text(), "AB");
    }
}

#[test]
fn real_word_package_and_scoped_diffs() {
    let word = |text: &str| {
        let mut session = EditSession::new_blank(false);
        session
            .insert_text(DocPos::new(0, 0), text, None, false)
            .unwrap();
        write_docx(session.document()).unwrap()
    };
    let out = compare::compare(
        &word("one two three"),
        &word("one four three"),
        Options::default(),
    )
    .unwrap();
    let saved = write_docx(&parse(&out).unwrap()).unwrap();
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(std::path::Path::new(&folder).join("compared.docx"), &saved).unwrap();
    }
    let scoped = compare::compare(
        &version("old"),
        &version("new"),
        Options {
            body: false,
            notes: false,
            headers_footers: false,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(
        part(&scoped, "word/document.xml")
            .matches("<w:del ")
            .count(),
        1
    );
    for s in ["footnotes", "endnotes", "header1", "footer2"] {
        assert!(!part(&scoped, &format!("word/{s}.xml")).contains("<w:ins "));
    }
}

#[test]
fn arabic_flags_are_independent_and_words_can_span_runs() {
    for (left, right, marks) in [("حَبّ", "حب", true), ("حـب", "حب", false)] {
        for ignore_marks in [true, false] {
            let out = compare::compare(
                &doc(&para(left)),
                &doc(&para(right)),
                Options {
                    ignore_marks,
                    ignore_tatweel: !ignore_marks,
                    ..Options::default()
                },
            )
            .unwrap();
            assert_eq!(parse(&out).unwrap().has_revisions, marks != ignore_marks);
        }
    }
    let a = doc("<w:p><w:r><w:t>te</w:t></w:r><w:r><w:t>st</w:t></w:r></w:p>");
    let b = doc(&para("tent"));
    let out = compare::compare(&a, &b, Options::default()).unwrap();
    assert!(part(&out, "word/document.xml").contains(">test</w:delText>"));
}

#[test]
fn named_styles_and_mixed_directions_survive_import() {
    let styles = format!(
        r#"<w:styles {NS}><w:style w:type="paragraph" w:styleId="Article"><w:name w:val="Article"/><w:pPr><w:bidi/></w:pPr></w:style><w:style w:type="character" w:styleId="Quoted"><w:name w:val="Quoted"/><w:rPr><w:i/></w:rPr></w:style></w:styles>"#
    );
    let document = body(
        r#"<w:p><w:pPr><w:pStyle w:val="Article"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>كتاب</w:t></w:r><w:r><w:rPr><w:rStyle w:val="Quoted"/><w:rtl w:val="0"/></w:rPr><w:t>Book</w:t></w:r></w:p>"#,
    );
    let source = pack(&[
        ("word/document.xml", document.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
    ]);
    let mut e = EditSession::new_blank(false);
    e.insert_file(DocRange::collapsed(DocPos::new(0, 0)), &source, "docx")
        .unwrap();
    let bytes = write_docx(e.document()).unwrap();
    let sheet = part(&bytes, "word/styles.xml");
    for name in ["Article", "Quoted"] {
        assert!(sheet.contains(name), "{sheet}")
    }
    let d = parse(&bytes).unwrap();
    let nosos_core::Block::Paragraph(p) = &d.blocks[0] else {
        panic!()
    };
    assert_eq!(p.format.bidi, Some(true));
    assert!(p.runs[0].format.rtl);
    assert!(!p.runs[1].format.rtl);
    assert!(p.runs[1].format.italic);
}

#[test]
fn notice_handles_templates_and_odt_scripts_independently() {
    let word = body(&para("Hello"));
    for (key, data) in [
        ("word/vbaProject.bin", "macros"),
        ("word/webExtensions/taskpanes.xml", "<panes/>"),
    ] {
        let bytes = pack(&[
            ("word/document.xml", word.as_bytes()),
            (key, data.as_bytes()),
        ]);
        let document = parse(&bytes).unwrap();
        assert!(document.has_automation());
        assert_eq!(document.has_macros(), key.ends_with(".bin"));
        assert_eq!(part(&write_docx(&document).unwrap(), key), data);
        let clean = without_macros(&document).unwrap();
        assert!(!parse(&clean).unwrap().has_automation());
    }
    let basic=pack(&[("content.xml",br#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:text><text:p>text</text:p></office:text></office:body></office:document-content>"#),("Basic/Standard/Module1.xml",b"<script/>")]);
    let document = parse(&basic).unwrap();
    assert!(document.has_automation());
    assert_eq!(
        part(
            &nosos_core::write::write_odt(&document).unwrap(),
            "Basic/Standard/Module1.xml"
        ),
        "<script/>"
    );
    let clean = without_macros(&document).unwrap();
    assert!(!parse(&clean).unwrap().has_automation());
}

#[test]
fn deleting_a_story_preserves_its_words_as_deletions() {
    use nosos_core::review::{Review, View};
    let removed = compare::compare(
        &version("removed"),
        &doc(&para("still here")),
        Options::default(),
    )
    .unwrap();
    let d = parse(&removed).unwrap();
    assert_eq!(d.running.len(), 2);
    assert!(!d.footnotes.is_empty() && !d.endnotes.is_empty());
    let all = Review::new(&d, View::All);
    assert!(all.entries.iter().filter(|e| e.sample == "removed").count() >= 6);
    for story in d.running.keys() {
        let xml = part(&removed, story);
        assert!(xml.contains("<w:del ") && xml.contains(">removed</w:delText>"));
    }
}

#[test]
fn repeated_paragraphs_align_around_a_new_paragraph() {
    let left = doc(&format!(
        "{}{}{}",
        para("first"),
        para("middle"),
        para("last")
    ));
    let right = doc(&format!(
        "{}{}{}{}",
        para("first"),
        para("extra"),
        para("middle"),
        para("last")
    ));
    let out = compare::compare(&left, &right, Options::default()).unwrap();
    let xml = part(&out, "word/document.xml");
    assert_eq!(xml.matches("<w:ins ").count(), 1);
    assert!(!xml.contains("<w:del "));
}
