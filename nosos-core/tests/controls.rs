// SPDX-License-Identifier: MPL-2.0
//! Every edit the editor accepts can be saved, whatever the text is wrapped
//! in: form fields, simple fields, links, tracked changes and the rest.
//!
//! An edit the file has no way to write is turned, when it is made, into one
//! it can (Enter in a form field adds a line break, as in Word), or refused
//! then. It never shows up later as a save that fails.
use nosos_core::{
    edit::{
        set_author, DocPos, DocRange, EditSession, ParaFormatPatch, RunFormatPatch, SortKey,
        SortKind, TextMatch,
    },
    is_signed, parse,
    scholar::ContentKind,
    write::write_docx,
    Block, Document, Paragraph,
};
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
const SIGNATURE: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature";

fn zip(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn names(bytes: &[u8]) -> Vec<String> {
    let zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    zip.file_names().flatten().map(|n| n.into_owned()).collect()
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

/// A Word file with this body, and these settings when there are any.
fn package(body: &str, settings: Option<&str>, signed: bool) -> Vec<u8> {
    let mut types = format!(
        r#"<Override PartName="/word/document.xml" ContentType="{MAIN}.document.main+xml"/>"#
    );
    let mut rels = String::new();
    let mut root = format!(
        r#"<Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/>"#
    );
    let mut parts = vec![];
    if let Some(settings) = settings {
        types += &format!(
            r#"<Override PartName="/word/settings.xml" ContentType="{MAIN}.settings+xml"/>"#
        );
        rels += &format!(r#"<Relationship Id="rId2" Type="{R}/settings" Target="settings.xml"/>"#);
        parts.push((
            "word/settings.xml",
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="{W}">{settings}</w:settings>"#),
        ));
    }
    if signed {
        types += r#"<Default Extension="sigs" ContentType="application/vnd.openxmlformats-package.digital-signature-origin"/><Override PartName="/_xmlsignatures/sig1.xml" ContentType="application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml"/>"#;
        root += &format!(
            r#"<Relationship Id="rId9" Type="{SIGNATURE}/origin" Target="_xmlsignatures/origin.sigs"/>"#
        );
        parts.push(("_xmlsignatures/origin.sigs", String::new()));
        parts.push((
            "_xmlsignatures/_rels/origin.sigs.rels",
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{SIGNATURE}/signature" Target="sig1.xml"/></Relationships>"#),
        ));
        parts.push((
            "_xmlsignatures/sig1.xml",
            r#"<Signature xmlns="http://www.w3.org/2000/09/xmldsig#"><SignedInfo/></Signature>"#
                .into(),
        ));
    }
    rels += &format!(
        r#"<Relationship Id="rId6" Type="{R}/hyperlink" Target="https://example.org/" TargetMode="External"/>"#
    );
    let mut all = vec![
        (
            "[Content_Types].xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{types}</Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{root}</Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
            ),
        ),
    ];
    all.extend(parts);
    zip(&all)
}

const TEXT: &str = "Middle part";
fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}
fn control(properties: &str, content: &str) -> String {
    format!("<w:sdt><w:sdtPr>{properties}<w:id w:val=\"77\"/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>")
}

/// Each kind of element text can be wrapped in inside a paragraph, around
/// the words "Middle part".
fn wrappers() -> Vec<(&'static str, String)> {
    let text = run(TEXT);
    let two = r#"<w:r><w:t xml:space="preserve">Middle </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>part</w:t></w:r>"#;
    let link = |inner: &str| format!(r#"<w:hyperlink r:id="rId6">{inner}</w:hyperlink>"#);
    let insertion = |inner: &str| {
        format!(
            r#"<w:ins w:id="5" w:author="Someone" w:date="2024-01-01T00:00:00Z">{inner}</w:ins>"#
        )
    };
    vec![
        ("rich text control", control("", &text)),
        (
            "rich text control of two runs",
            control("<w:richText/>", two),
        ),
        ("plain text control", control("<w:text/>", &text)),
        (
            "plain text control of many lines",
            control(r#"<w:text w:multiLine="1"/>"#, &text),
        ),
        (
            "list control",
            control(
                r#"<w:dropDownList><w:listItem w:displayText="Middle part" w:value="1"/></w:dropDownList>"#,
                &text,
            ),
        ),
        (
            "date control",
            control(
                r#"<w:date><w:dateFormat w:val="d/M/yyyy"/></w:date>"#,
                &text,
            ),
        ),
        (
            "control showing its placeholder",
            control(
                r#"<w:placeholder><w:docPart w:val="DefaultPlaceholder"/></w:placeholder><w:showingPlcHdr/><w:text/>"#,
                &format!(
                    r#"<w:r><w:rPr><w:rStyle w:val="PlaceholderText"/></w:rPr><w:t>{TEXT}</w:t></w:r>"#
                ),
            ),
        ),
        (
            "control with a bookmark at each end",
            control(
                "",
                &format!(
                    r#"<w:bookmarkStart w:id="9" w:name="b"/>{text}<w:bookmarkEnd w:id="9"/>"#
                ),
            ),
        ),
        (
            "control in a control",
            control("", &control("<w:text/>", &text)),
        ),
        ("control in a link", link(&control("", &text))),
        ("link in a control", control("", &link(&text))),
        ("control in an insertion", insertion(&control("", &text))),
        ("insertion in a control", control("", &insertion(&text))),
        (
            "simple field",
            format!(r#"<w:fldSimple w:instr=" AUTHOR ">{text}</w:fldSimple>"#),
        ),
        (
            "field in a control",
            control(
                "",
                &format!(r#"<w:fldSimple w:instr=" AUTHOR ">{text}</w:fldSimple>"#),
            ),
        ),
        ("link", link(&text)),
        ("insertion", insertion(&text)),
        (
            "move",
            format!(
                r#"<w:moveTo w:id="6" w:author="Someone" w:date="2024-01-01T00:00:00Z">{text}</w:moveTo>"#
            ),
        ),
        (
            "deletion",
            format!(
                r#"<w:del w:id="7" w:author="Someone" w:date="2024-01-01T00:00:00Z"><w:r><w:delText>{TEXT}</w:delText></w:r></w:del>"#
            ),
        ),
        (
            "smart tag",
            format!(r#"<w:smartTag w:uri="urn:x" w:element="place">{text}</w:smartTag>"#),
        ),
        (
            "custom markup",
            format!(r#"<w:customXml w:element="name">{text}</w:customXml>"#),
        ),
        ("direction", format!(r#"<w:dir w:val="rtl">{text}</w:dir>"#)),
        ("override", format!(r#"<w:bdo w:val="rtl">{text}</w:bdo>"#)),
        (
            "complex field",
            format!(
                r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> AUTHOR </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{text}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
            ),
        ),
    ]
}

/// Two paragraphs, the first with the wrapper between plain text; or, for
/// a control around a whole paragraph, that paragraph.
fn body(wrapped: &str) -> String {
    format!(
        "<w:p>{}{wrapped}{}</w:p><w:p>{}</w:p>",
        run("Before "),
        run(" after."),
        run("Second paragraph.")
    )
}

type Edit = fn(&mut EditSession, usize) -> nosos_core::Result<()>;

/// Each kind of edit the editor makes, at a place in the first paragraph.
fn edits() -> Vec<(&'static str, Edit)> {
    fn range(s: &mut EditSession, from: usize, to: usize) -> DocRange {
        let len = s.paragraph_text(0).unwrap().len();
        DocRange::new(DocPos::new(0, from.min(len)), DocPos::new(0, to.min(len)))
    }
    vec![
        ("typing", |s, at| {
            s.insert_text(DocPos::new(0, at), "X", None, true)
                .map(|_| ())
        }),
        ("a line break", |s, at| {
            s.insert_text(DocPos::new(0, at), "\n", None, false)
                .map(|_| ())
        }),
        ("Enter", |s, at| {
            s.split_paragraph(DocPos::new(0, at)).map(|_| ())
        }),
        ("Enter, then typing", |s, at| {
            let next = s.split_paragraph(DocPos::new(0, at))?;
            s.insert_text(next, "Y", None, true).map(|_| ())
        }),
        ("Enter, then Backspace", |s, at| {
            let next = s.split_paragraph(DocPos::new(0, at))?;
            if next.block > 0 && next.offset == 0 {
                s.merge_with_previous(next.block)?;
            }
            Ok(())
        }),
        ("Enter twice", |s, at| {
            let next = s.split_paragraph(DocPos::new(0, at))?;
            s.split_paragraph(next).map(|_| ())
        }),
        ("a paste of lines", |s, at| {
            s.replace_selection(
                DocRange::collapsed(DocPos::new(0, at)),
                "one\ntwo\nthree",
                None,
            )
            .map(|_| ())
        }),
        ("lines over a selection", |s, at| {
            let r = range(s, at, at + 4);
            s.replace_selection(r, "a\nb", None).map(|_| ())
        }),
        ("lines over a selection back to the start", |s, at| {
            let r = range(s, 2, at);
            s.replace_selection(r, "a\nb", None).map(|_| ())
        }),
        ("text over a selection", |s, at| {
            let r = range(s, at, at + 4);
            s.replace_selection(r, "Z", None).map(|_| ())
        }),
        ("deleting", |s, at| {
            let r = range(s, at.saturating_sub(3), at + 3);
            s.delete_range(r).map(|_| ())
        }),
        ("deleting into the next paragraph", |s, at| {
            s.delete_range(DocRange::new(DocPos::new(0, at), DocPos::new(1, 3)))
                .map(|_| ())
        }),
        ("deleting from the next paragraph", |s, at| {
            let len = s.paragraph_text(1).unwrap().len();
            let end = s.paragraph_text(0).unwrap().len();
            s.delete_range(DocRange::new(
                DocPos::new(0, at.min(end)),
                DocPos::new(1, len),
            ))
            .map(|_| ())
        }),
        ("joining the next paragraph", |s, _| {
            s.merge_with_previous(1).map(|_| ())
        }),
        ("bold", |s, at| {
            let r = range(s, at, at + 4);
            let bold = RunFormatPatch {
                bold: Some(true),
                ..Default::default()
            };
            s.apply_run_format(r, &bold)
        }),
        ("a new link", |s, at| {
            let r = range(s, at, at + 4);
            let link = RunFormatPatch {
                link: Some(Some("https://example.com/".into())),
                ..Default::default()
            };
            s.apply_run_format(r, &link)
        }),
        ("no link", |s, at| {
            let r = range(s, at, at + 4);
            let link = RunFormatPatch {
                link: Some(None),
                ..Default::default()
            };
            s.apply_run_format(r, &link)
        }),
        ("centring", |s, _| {
            let center = ParaFormatPatch {
                align: Some("center".into()),
                ..Default::default()
            };
            s.apply_paragraph_format(0, 0, &center).map(|_| ())
        }),
        ("a list", |s, _| {
            let list = ParaFormatPatch {
                list: Some("bullet".into()),
                ..Default::default()
            };
            s.apply_paragraph_format(0, 0, &list).map(|_| ())
        }),
        ("a page break", |s, _| s.insert_page_break(0).map(|_| ())),
        ("a table", |s, _| s.insert_table(0, 2, 2).map(|_| ())),
        ("undo", |s, at| {
            s.split_paragraph(DocPos::new(0, at))?;
            s.undo();
            Ok(())
        }),
    ]
}

#[test]
fn every_edit_the_editor_accepts_saves_whatever_wraps_the_text() {
    let before = "Before ".len();
    let (mut accepted, mut refused) = (0, 0);
    let mut failed = vec![];
    for (wrapper, xml) in wrappers() {
        let bytes = package(&body(&xml), None, false);
        let fresh = EditSession::open(&bytes).unwrap();
        let text = fresh.paragraph_text(0).unwrap();
        assert!(text.contains(TEXT), "{wrapper}: {text:?}");
        // At the start, in the middle and at the end of the wrapped words,
        // and just outside them.
        let start = text.find(TEXT).unwrap_or(before);
        let places = [
            start.saturating_sub(1),
            start,
            start + 1,
            start + 6,
            start + TEXT.len() - 1,
            start + TEXT.len(),
            start + TEXT.len() + 1,
        ];
        for (edit, apply) in edits() {
            for at in places {
                let mut session = fresh.clone();
                let what = format!("{edit} at {at} in a {wrapper}");
                if apply(&mut session, at).is_err() {
                    // Refused when it was made: nothing changed.
                    refused += 1;
                    continue;
                }
                accepted += 1;
                let saved = match write_docx(session.document()) {
                    Ok(saved) => saved,
                    Err(error) => {
                        failed.push(format!("{what}: {error}"));
                        continue;
                    }
                };
                let again = parse(&saved).unwrap();
                assert_eq!(words(&again), words(session.document()), "{what}");
                let xml = part(&saved, "word/document.xml");
                // No control or field was cut in two.
                for tag in ["<w:sdt>", "<w:fldSimple "] {
                    assert!(
                        xml.matches(tag).count()
                            <= part(&bytes, "word/document.xml").matches(tag).count(),
                        "{what}: {xml}"
                    )
                }
                assert_unique_changes(&what, &xml);
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {accepted} edits did not save:\n{}",
        failed.len(),
        failed.join("\n")
    );
    assert!(
        accepted > 20 * refused,
        "{accepted} accepted, {refused} refused"
    );
}

/// The text of a document, without the list markers the reader draws.
fn words(doc: &Document) -> String {
    let line = |p: &Paragraph| -> String {
        p.runs
            .iter()
            .filter(|r| !r.format.generated_marker)
            .map(|r| r.text.as_str())
            .collect()
    };
    let mut out = vec![];
    for block in &doc.blocks {
        out.push(match block {
            Block::Paragraph(p) => line(p),
            Block::Table(rows) => rows
                .iter()
                .flatten()
                .flat_map(|c| c.paragraphs.iter().map(line))
                .collect::<Vec<_>>()
                .join("|"),
            Block::Break => "\u{c}".into(),
        })
    }
    out.join("\n")
}

/// Each tracked change has a number of its own.
fn assert_unique_changes(what: &str, xml: &str) {
    let tree = roxmltree::Document::parse(xml).unwrap();
    let mut ids = std::collections::HashSet::new();
    for n in tree.descendants().filter(|n| {
        matches!(n.tag_name().name(), "ins" | "del" | "moveTo" | "moveFrom")
            && n.parent_element()
                .is_some_and(|p| p.tag_name().name() != "rPr")
    }) {
        let id = n.attribute((W, "id")).unwrap();
        assert!(
            ids.insert(id.to_owned()),
            "{what}: two changes are {id}: {xml}"
        );
    }
}

/// The reviewer's case: Enter inside a form field, then typing in the next
/// paragraph. Every save used to fail after it.
#[test]
fn enter_in_a_form_field_adds_a_line_break_as_word_does() {
    let field = control("", &run("Click or tap here to enter text."));
    let bytes = package(&body(&field), None, false);
    let mut session = EditSession::open(&bytes).unwrap();
    let at = session.paragraph_text(0).unwrap().find("here").unwrap();
    let next = session.split_paragraph(DocPos::new(0, at)).unwrap();
    // One paragraph still: the field holds a line break now.
    assert_eq!(session.block_count(), 2);
    assert_eq!(next, DocPos::new(0, at + 1));
    session.insert_text(next, "Y", None, true).unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = part(&saved, "word/document.xml");
    let inside = &xml[xml.find("<w:sdtContent>").unwrap()..xml.find("</w:sdtContent>").unwrap()];
    assert!(inside.contains("<w:br/>"), "{xml}");
    assert!(inside.contains("Y"), "{xml}");
    assert_eq!(xml.matches("<w:sdt>").count(), 1);
    assert_eq!(
        EditSession::open(&saved).unwrap().full_text(),
        session.full_text()
    );
    // A paste of lines into it keeps them as lines of the field.
    let mut session = EditSession::open(&bytes).unwrap();
    session
        .replace_selection(DocRange::collapsed(DocPos::new(0, at)), "one\ntwo", None)
        .unwrap();
    assert_eq!(session.block_count(), 2);
    let saved = write_docx(session.document()).unwrap();
    assert_eq!(
        EditSession::open(&saved)
            .unwrap()
            .paragraph_text(0)
            .unwrap(),
        "Before Click or tap one\ntwohere to enter text. after."
    );
    // The same goes for a simple field.
    let field = format!(
        r#"<w:fldSimple w:instr=" AUTHOR ">{}</w:fldSimple>"#,
        run("Jane Doe")
    );
    let mut session = EditSession::open(&package(&body(&field), None, false)).unwrap();
    let at = session.paragraph_text(0).unwrap().find("Doe").unwrap();
    session.split_paragraph(DocPos::new(0, at)).unwrap();
    assert_eq!(session.block_count(), 2);
    write_docx(session.document()).unwrap();
}

#[test]
fn enter_in_a_one_line_field_does_nothing_as_word_does() {
    for properties in [
        "<w:text/>",
        r#"<w:date><w:dateFormat w:val="d/M/yyyy"/></w:date>"#,
        "<w:dropDownList/>",
    ] {
        let field = control(properties, &run("A and B"));
        let bytes = package(&body(&field), None, false);
        let mut session = EditSession::open(&bytes).unwrap();
        let at = session.paragraph_text(0).unwrap().find("and").unwrap();
        let revision = session.revision();
        assert_eq!(
            session.split_paragraph(DocPos::new(0, at)).unwrap(),
            DocPos::new(0, at)
        );
        assert_eq!(session.revision(), revision, "{properties}");
        // Pasted lines become one line.
        session
            .replace_selection(DocRange::collapsed(DocPos::new(0, at)), "x\ny", None)
            .unwrap();
        assert_eq!(
            session.paragraph_text(0).unwrap(),
            "Before A x yand B after.",
            "{properties}"
        );
        write_docx(session.document()).unwrap();
    }
}

#[test]
fn a_link_changes_only_on_all_of_a_field_inside_it() {
    let field = format!(
        r#"<w:hyperlink r:id="rId6">{}</w:hyperlink>"#,
        control("", &run(TEXT))
    );
    let bytes = package(&body(&field), None, false);
    let start = "Before ".len();
    for link in [None, Some("https://example.com/".into())] {
        let patch = RunFormatPatch {
            link: Some(link),
            ..Default::default()
        };
        let mut session = EditSession::open(&bytes).unwrap();
        let part = DocRange::new(DocPos::new(0, start + 2), DocPos::new(0, start + 6));
        assert_eq!(
            session.apply_run_format(part, &patch),
            Err(nosos_core::edit::PART_OF_LINKED_FIELD)
        );
        assert!(!session.is_dirty());
        // All of it, and more, is fine.
        let all = DocRange::new(DocPos::new(0, 2), DocPos::new(0, start + TEXT.len() + 2));
        session.apply_run_format(all, &patch).unwrap();
        let saved = write_docx(session.document()).unwrap();
        assert_eq!(part_count(&saved, "<w:sdt>"), 1);
    }
}
fn part_count(bytes: &[u8], what: &str) -> usize {
    part(bytes, "word/document.xml").matches(what).count()
}

#[test]
fn a_split_tracked_change_gives_each_part_its_own_number() {
    for tag in ["ins", "del", "moveTo"] {
        let text = if tag == "del" {
            r#"<w:r><w:delText>Deleted words</w:delText></w:r>"#.to_owned()
        } else {
            run("Inserted words")
        };
        let xml = format!(
            r#"<w:{tag} w:id="3" w:author="Someone" w:date="2024-01-01T00:00:00Z">{text}</w:{tag}><w:bookmarkStart w:id="4" w:name="x"/><w:bookmarkEnd w:id="4"/>"#
        );
        let mut session = EditSession::open(&package(&body(&xml), None, false)).unwrap();
        let at = "Before ".len() + 5;
        session.split_paragraph(DocPos::new(0, at)).unwrap();
        assert_eq!(session.block_count(), 3, "{tag}");
        let saved = write_docx(session.document()).unwrap();
        let xml = part(&saved, "word/document.xml");
        assert_eq!(xml.matches(&format!("<w:{tag} ")).count(), 2, "{xml}");
        assert_unique_changes(tag, &xml);
        // The new number is used by nothing else in the part.
        assert!(xml.contains(r#"w:id="5""#), "{xml}");
    }
}

/// Every tracked insertion of a part: who made it, the time and its text.
fn insertions(xml: &str) -> Vec<(String, Option<String>, String)> {
    let tree = roxmltree::Document::parse(xml).unwrap();
    tree.descendants()
        .filter(|n| {
            n.tag_name().name() == "ins"
                && n.parent_element()
                    .is_some_and(|p| !matches!(p.tag_name().name(), "rPr" | "trPr"))
        })
        .map(|n| {
            let text: String = n
                .descendants()
                .filter(|t| t.tag_name().name() == "t")
                .filter_map(|t| t.text())
                .collect();
            (
                n.attribute((W, "author")).unwrap().to_owned(),
                n.attribute((W, "date")).map(str::to_owned),
                text,
            )
        })
        .collect()
}
/// Who made each insertion and its text.
fn authors(xml: &str) -> Vec<(String, String)> {
    insertions(xml)
        .into_iter()
        .map(|(author, _, text)| (author, text))
        .collect()
}
const TYPIST: &str = "Typist & Co";
fn someone(text: &str) -> (String, String) {
    ("Someone".to_owned(), text.to_owned())
}
fn typist(text: &str) -> (String, String) {
    (TYPIST.to_owned(), text.to_owned())
}

static AUTHOR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn text_typed_in_someone_elses_insertion_is_the_typers_own() {
    let _author_guard = AUTHOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    set_author(TYPIST);
    let xml = format!(
        r#"<w:ins w:id="3" w:author="Someone" w:date="2024-01-01T00:00:00Z">{}</w:ins>"#,
        run("Inserted words")
    );
    let type_in = |settings: Option<&str>| {
        let mut session = EditSession::open(&package(&body(&xml), settings, false)).unwrap();
        let at = "Before Inserted".len();
        session
            .insert_text(DocPos::new(0, at), "MINE", None, true)
            .unwrap();
        let saved = write_docx(session.document()).unwrap();
        let again = EditSession::open(&saved).unwrap();
        assert_eq!(again.full_text(), session.full_text());
        part(&saved, "word/document.xml")
    };
    let xml = type_in(None);
    assert_eq!(
        authors(&xml),
        [someone("Inserted"), typist("MINE"), someone(" words")],
        "{xml}"
    );
    assert!(insertions(&xml)[1].1.is_some(), "{xml}");
    assert_unique_changes("typed", &xml);
    // A file that asks for changes without a name or a time, as Word's
    // "remove personal information" does, gets them so.
    let xml = type_in(Some(
        r#"<w:removePersonalInformation/><w:removeDateAndTime w:val="1"/>"#,
    ));
    let (author, date, text) = &insertions(&xml)[1];
    assert_eq!(
        (author.as_str(), date, text.as_str()),
        ("Author", &None, "MINE"),
        "{xml}"
    );
    let xml = type_in(Some(r#"<w:removePersonalInformation w:val="0"/>"#));
    assert_eq!(insertions(&xml)[1].0, TYPIST, "{xml}");
}

/// A table that came in whole as one tracked insertion: typing in a cell of
/// it is the typer's own insertion, as in a paragraph.
#[test]
fn text_typed_in_a_cell_of_someone_elses_insertion_is_the_typers_own() {
    let _author_guard = AUTHOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    set_author(TYPIST);
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:p><w:pPr><w:rPr><w:ins w:id="{id}" w:author="Someone" w:date="2024-01-01T00:00:00Z"/></w:rPr></w:pPr><w:ins w:id="1{id}" w:author="Someone" w:date="2024-01-01T00:00:00Z">{run}</w:ins></w:p></w:tc>"#,
            id = text.len(),
            run = run(text)
        )
    };
    let multi = format!(
        r#"<w:tc><w:p><w:pPr><w:rPr><w:ins w:id="5" w:author="Someone" w:date="2024-01-01T00:00:00Z"/></w:rPr></w:pPr><w:ins w:id="15" w:author="Someone" w:date="2024-01-01T00:00:00Z">{}{}</w:ins></w:p></w:tc>"#,
        run("Two "),
        run("runs")
    );
    let table = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:ins w:id="2" w:author="Someone" w:date="2024-01-01T00:00:00Z"/></w:trPr>{}{}</w:tr></w:tbl><w:p>{}</w:p>"#,
        cell("Cell words"),
        multi,
        run("After.")
    );
    let bytes = package(&table, None, false);
    let mut session = EditSession::open(&bytes).unwrap();
    session.set_cell_text(0, 0, 0, "Cell MINE words").unwrap();
    session.set_cell_text(0, 0, 1, "Two MINE runs").unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = part(&saved, "word/document.xml");
    assert_eq!(
        authors(&xml),
        [
            someone("Cell "),
            typist("MINE "),
            someone("words"),
            someone("Two "),
            typist("MINE "),
            someone("runs"),
        ],
        "{xml}"
    );
    assert_unique_changes("cell", &xml);
    let again = EditSession::open(&saved).unwrap();
    assert_eq!(again.full_text(), session.full_text());
}

#[test]
fn changing_the_author_keeps_earlier_edits_under_their_own_author() {
    let _author_guard = AUTHOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = package(
        &format!(
            r#"<w:p><w:ins w:id="1" w:author="Someone" w:date="2024-01-01T00:00:00Z">{}</w:ins></w:p>"#,
            run("One two")
        ),
        None,
        false,
    );
    let mut session = EditSession::open(&bytes).unwrap();
    set_author("Alice");
    session
        .insert_text(DocPos::new(0, 4), "ALICE ", None, false)
        .unwrap();
    let first = write_docx(session.document()).unwrap();
    assert_eq!(
        authors(&part(&first, "word/document.xml")),
        [
            someone("One "),
            ("Alice".into(), "ALICE ".into()),
            someone("two"),
        ]
    );

    set_author("Bob");
    session
        .insert_text(DocPos::new(0, 13), " BOB", None, false)
        .unwrap();
    let second = write_docx(session.document()).unwrap();
    let xml = part(&second, "word/document.xml");
    assert_eq!(
        authors(&xml),
        [
            someone("One "),
            ("Alice".into(), "ALICE ".into()),
            someone("two"),
            ("Bob".into(), " BOB".into()),
        ],
        "{xml}"
    );
    assert_unique_changes("author_switch", &xml);
    set_author(TYPIST);
}

#[test]
fn a_signed_document_loses_its_signature_only_when_it_changes() {
    let bytes = package(&body(&run("Signed text")), None, true);
    let session = EditSession::open(&bytes).unwrap();
    assert!(session.document().is_signed());
    assert!(is_signed(&bytes));
    // Saved as it is, it is the same file, signature and all.
    assert!(write_docx(session.document()).unwrap() == bytes);
    let mut session = session;
    session
        .insert_text(DocPos::new(0, 0), "New ", None, false)
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    assert!(!is_signed(&saved));
    assert!(
        names(&saved)
            .iter()
            .all(|n| !n.starts_with("_xmlsignatures")),
        "{:?}",
        names(&saved)
    );
    assert!(!part(&saved, "_rels/.rels").contains("digital-signature"));
    let types = part(&saved, "[Content_Types].xml");
    assert!(
        !types.contains("sigs") && !types.contains("_xmlsignatures"),
        "{types}"
    );
    assert!(types.contains("document.main+xml"));
    let again = EditSession::open(&saved).unwrap();
    assert_eq!(again.full_text(), session.full_text());
    assert!(!again.document().is_signed());
}

/// A signed template, saved as a document without an edit: the file is no
/// longer the one that was signed, so the signature goes with the template.
#[test]
fn a_signed_template_saved_as_a_document_loses_its_signature() {
    let signed = package(&body(&run("Signed text")), None, true);
    // The same package, as a template.
    let mut zip = zip::ZipArchive::new(Cursor::new(&signed)).unwrap();
    let mut parts = vec![];
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let mut data = String::new();
        file.read_to_string(&mut data).unwrap();
        let data = data.replace("document.main+xml", "template.main+xml");
        parts.push((file.name().unwrap().into_owned(), data));
    }
    let parts: Vec<_> = parts.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
    let template = self::zip(&parts);
    assert!(is_signed(&template));
    let session = EditSession::open(&template).unwrap();
    let saved = write_docx(session.document()).unwrap();
    assert!(!is_signed(&saved));
    assert!(
        names(&saved)
            .iter()
            .all(|n| !n.starts_with("_xmlsignatures")),
        "{:?}",
        names(&saved)
    );
    assert!(!part(&saved, "_rels/.rels").contains("digital-signature"));
    let types = part(&saved, "[Content_Types].xml");
    assert!(types.contains("document.main+xml"), "{types}");
    assert!(
        !types.contains("template.main+xml") && !types.contains("sigs"),
        "{types}"
    );
    assert_eq!(
        EditSession::open(&saved).unwrap().full_text(),
        session.full_text()
    );
}

#[test]
fn restricted_editing_is_found() {
    let body = body(&run("Text"));
    for (settings, restricted) in [
        (
            r#"<w:documentProtection w:edit="readOnly" w:enforcement="1"/>"#,
            true,
        ),
        (
            r#"<w:documentProtection w:edit="forms" w:enforcement="true"/>"#,
            true,
        ),
        (
            r#"<w:documentProtection w:edit="trackedChanges" w:enforcement="on"/>"#,
            true,
        ),
        (
            r#"<w:documentProtection w:edit="comments" w:enforcement="1"/>"#,
            true,
        ),
        (
            r#"<w:documentProtection w:edit="readOnly" w:enforcement="0"/>"#,
            false,
        ),
        (r#"<w:documentProtection w:edit="readOnly"/>"#, false),
        (
            r#"<w:documentProtection w:edit="none" w:enforcement="1"/>"#,
            false,
        ),
        ("<w:zoom w:percent=\"100\"/>", false),
    ] {
        let session = EditSession::open(&package(&body, Some(settings), false)).unwrap();
        assert_eq!(
            session.document().editing_restricted(),
            restricted,
            "{settings}"
        );
    }
    let session = EditSession::open(&package(&body, None, false)).unwrap();
    assert!(!session.document().editing_restricted());
}

#[test]
fn change_limits_without_touching_body_or_replacing_a_verifier() {
    let body = body(&run("Contract"));
    for settings in [None, Some(r#"<w:zoom w:percent="100"/>"#)] {
        let mut data = package(&body, settings, true);
        assert!(nosos_core::is_signed(&data));
        for mode in ["readOnly", "comments", "forms", "trackedChanges", ""] {
            data = nosos_core::set_restriction(&data, mode).unwrap();
            let edit = EditSession::open(&data).unwrap();
            assert_eq!(edit.document().restriction().unwrap_or_default(), mode);
            assert!(edit.full_text().contains("Contract"));
            assert!(!edit.document().is_signed());
        }
    }
    let locked = package(
        &body,
        Some(r#"<w:documentProtection w:edit="forms" w:enforcement="1" w:hash="abc"/>"#),
        false,
    );
    for mode in ["", "readOnly"] {
        assert_eq!(
            nosos_core::set_restriction(&locked, mode),
            Err("protected settings require Word")
        );
    }
    assert!(nosos_core::set_restriction(&locked, "invalid").is_err());
}

#[test]
fn comments_keep_restrictions_and_previous_comments() {
    let data = package(&body(&run("Contract")), None, false);
    let mut data = nosos_core::set_restriction(&data, "comments").unwrap();
    for message in ["أوافق", "A & B < C {}"] {
        data = nosos_core::add_document_comment(&data, message, "A & B").unwrap();
        let edit = EditSession::open(&data).unwrap();
        assert_eq!(edit.document().restriction(), Some("comments"));
        assert!(edit
            .document()
            .comments
            .iter()
            .flat_map(|p| &p.runs)
            .any(|r| r.text == message));
    }
    assert_eq!(
        EditSession::open(&data).unwrap().document().comments.len(),
        2
    );
}

#[test]
fn fill_word_controls_and_reopen() {
    let mut e = EditSession::new_blank(false);
    for kind in ["check", "list", "date"] {
        e.insert_control(kind, "A & B", "اختر", "First|ثان")
            .unwrap();
    }
    e.fill_control(0, "1").unwrap();
    e.fill_control(1, "1").unwrap();
    assert!(e.fill_control(1, "2").is_err());
    assert!(e.fill_control(2, "2023-02-29").is_err());
    e.fill_control(2, "2024-02-29").unwrap();
    let bytes = write_docx(e.document()).unwrap();
    let xml = part(&bytes, "word/document.xml");
    assert!(xml.contains("2024-02-29T00:00:00Z"));
    let fields = EditSession::open(&bytes).unwrap().controls().unwrap();
    assert_eq!(fields.len(), 3);
    assert_eq!(fields[0].value, "1");
    assert_eq!(fields[1].title, "A & B");
    assert_eq!(fields[1].hint, "اختر");
    assert_eq!(fields[1].value, "1");
    assert_eq!(fields[2].value, "2024-02-29");
}

#[test]
fn protected_legacy_and_modern_forms_keep_codes_and_labels() {
    let body = r#"<w:p><w:r><w:t>Fixed</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="Agree"/><w:checkBox><w:sizeAuto/></w:checkBox></w:ffData></w:fldChar></w:r><w:r><w:instrText> FORMCHECKBOX </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:sdt><w:sdtPr><w:dropDownList><w:listItem w:displayText="Yes" w:value="Y"/><w:listItem w:displayText="No" w:value="N"/></w:dropDownList></w:sdtPr><w:sdtContent><w:r><w:t>Yes</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let bytes = package(
        body,
        Some(r#"<w:documentProtection w:edit="forms" w:enforcement="1"/>"#),
        false,
    );
    let mut e = EditSession::open(&bytes).unwrap();
    assert!(e.insert_control("check", "x", "", "").is_err());
    e.fill_control(0, "1").unwrap();
    e.fill_control(1, "1").unwrap();
    let saved = write_docx(e.document()).unwrap();
    let text = part(&saved, "word/document.xml");
    for expected in ["Fixed", "FORMCHECKBOX", "checked", ">No<", r#"w:value="N""#] {
        assert!(text.contains(expected));
    }
    assert_eq!(parse(&saved).unwrap().restriction(), Some("forms"));
}

#[test]
fn mapped_choice_uses_machine_value_and_undo_restores_custom_xml() {
    let body = r#"<w:p><w:sdt><w:sdtPr><w:dataBinding w:storeItemID="{ABC}" w:prefixMappings="xmlns:t='urn:test'" w:xpath="/t:form[1]/t:answer[1]"/><w:dropDownList><w:listItem w:value="Y" w:displayText="Yes"/><w:listItem w:value="N" w:displayText="No"/></w:dropDownList></w:sdtPr><w:sdtContent><w:r><w:t>Yes</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    let base = package(body, None, false);
    let mut missing = EditSession::open(&base).unwrap();
    assert!(missing.fill_control(0, "1").is_err());
    assert_eq!(missing.full_text(), "Yes");
    let paths = names(&base);
    let mut parts: Vec<_> = paths.iter().map(|s| (s.as_str(), part(&base, s))).collect();
    parts.push(("customXml/itemProps1.xml",r#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{ABC}"/>"#.into()));
    parts.push((
        "customXml/item1.xml",
        r#"<form xmlns="urn:test"><answer>Y</answer></form>"#.into(),
    ));
    let mut edit = EditSession::open(&zip(&parts)).unwrap();
    edit.fill_control(0, "1").unwrap();
    let answer =
        |edit: &EditSession| part(&write_docx(edit.document()).unwrap(), "customXml/item1.xml");
    assert!(answer(&edit).contains(">N<"));
    assert_eq!(edit.full_text(), "No");
    assert!(edit.undo());
    assert!(answer(&edit).contains(">Y<"));
    assert!(edit.redo());
    assert!(answer(&edit).contains(">N<"));
}

#[test]
fn old_dropdown_and_date_results_preserve_field_instructions() {
    let field = |props: &str, code: &str, text: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"><w:ffData>{props}</w:ffData></w:fldChar></w:r><w:r><w:instrText>{code}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{text}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let list = field(
        r#"<w:ddList><w:listEntry w:val="A"/><w:listEntry w:val="B"/></w:ddList>"#,
        "FORMDROPDOWN",
        "A",
    );
    let date = field(
        r#"<w:textInput><w:type w:val="date"/><w:format w:val="dd/MM/yyyy"/></w:textInput>"#,
        "FORMTEXT",
        "01/01/2020",
    );
    let mut edit =
        EditSession::open(&package(&format!("<w:p>{list}{date}</w:p>"), None, false)).unwrap();
    edit.fill_control(0, "1").unwrap();
    edit.fill_control(1, "2024-03-11").unwrap();
    let xml = part(&write_docx(edit.document()).unwrap(), "word/document.xml");
    for expected in ["FORMDROPDOWN", "FORMTEXT", ">B<", "11/03/2024"] {
        assert!(xml.contains(expected));
    }
}

#[test]
fn locked_controls_are_skipped_and_empty_unlocked_dates_can_be_filled() {
    let body = r#"<w:p><w:sdt><w:sdtPr><w:lock w:val="contentLocked"/><w:date/></w:sdtPr><w:sdtContent><w:r><w:t>Fixed</w:t></w:r></w:sdtContent></w:sdt><w:sdt><w:sdtPr><w:date/></w:sdtPr><w:sdtContent/></w:sdt></w:p>"#;
    let mut e = EditSession::open(&package(body, None, false)).unwrap();
    assert_eq!(e.controls().unwrap().len(), 1);
    e.fill_control(0, "2024-02-29").unwrap();
    assert_eq!(e.full_text(), "Fixed2024-02-29");
    let mut locked = EditSession::open(&package(
        body,
        Some(r#"<w:documentProtection w:edit="readOnly" w:enforcement="1"/>"#),
        false,
    ))
    .unwrap();
    assert!(locked.fill_control(0, "2024-02-29").is_err());
}

const LOCKED: &str = "the content control is locked";
const LOCK: &str = r#"<w:lock w:val="contentLocked"/>"#;

/// Every way to change "held", which begins here in the first paragraph, is
/// refused, and nothing is left to undo.
fn assert_held(session: &mut EditSession, start: usize, what: &str) {
    let (text, revision) = (session.full_text(), session.revision());
    assert_eq!(
        &session.paragraph_text(0).unwrap()[start..start + 4],
        "held"
    );
    let place = |offset: usize| DocPos::new(0, start + offset);
    let part = DocRange::new(place(1), place(3));
    let whole = DocRange::new(place(0), place(4));
    let typed = session.insert_text(place(2), "x", None, true);
    assert_eq!(typed, Err(LOCKED), "{what}");
    for range in [part, whole] {
        for typed in ["x", "x\ny"] {
            let done = session.replace_selection(range, typed, None);
            assert_eq!(done, Err(LOCKED), "{what}");
        }
        assert_eq!(session.delete_range(range), Err(LOCKED), "{what}");
    }
    assert_eq!(session.split_paragraph(place(2)), Err(LOCKED), "{what}");
    // Find and replace leaves it, and counts it.
    let found = TextMatch {
        at: (0, None),
        start,
        end: start + 4,
    };
    assert!(!session.can_replace(&found), "{what}");
    let done = session.replace_matches(&[found], |_| "gone".into());
    assert!(done.unwrap().is_empty(), "{what}");
    let now = (session.full_text(), session.revision());
    assert_eq!(now, (text, revision), "{what}");
    assert!(!session.can_undo(), "{what}");
}

#[test]
fn text_in_a_locked_control_stays_and_text_beside_it_does_not_go_in() {
    let held = run("held");
    let both = r#"<w:lock w:val="sdtContentLocked"/>"#;
    let inner = control("<w:text/>", &held);
    for (what, own) in [
        ("its own lock", control(LOCK, &held)),
        ("a lock on the control too", control(both, &held)),
        ("the lock of the control around it", control(LOCK, &inner)),
        (
            "a lock two controls away",
            control(both, &control("", &inner)),
        ),
    ] {
        let tracked = Some("<w:trackRevisions/>");
        for (before, after, settings) in [
            ("before ", " after", None),
            ("", "", None),
            ("before ", " after", tracked),
            ("", "", tracked),
        ] {
            let around = |text: &str| match text {
                "" => String::new(),
                text => run(text),
            };
            let body = format!("<w:p>{}{own}{}</w:p><w:p/>", around(before), around(after));
            let mut session = EditSession::open(&package(&body, settings, false)).unwrap();
            assert_eq!(session.document().track_changes, settings.is_some());
            assert_held(&mut session, before.len(), what);
            // At both of its edges, text is typed beside the control.
            let start = DocPos::new(0, before.len());
            let next = session.insert_text(start, "a", None, false).unwrap();
            let end = DocPos::new(0, next.offset + 4);
            session.insert_text(end, "b", None, false).unwrap();
            let line = format!("{before}aheldb{after}");
            assert_eq!(session.paragraph_text(0).unwrap(), line, "{what}");
            let saved = write_docx(session.document()).unwrap();
            let mut again = EditSession::open(&saved).unwrap();
            assert_eq!(again.paragraph_text(0).unwrap(), line, "{what}");
            let (controls, _) = again.content_controls(None).unwrap();
            assert!(controls.iter().all(|c| c.text == "held"), "{controls:?}");
            assert_held(&mut again, before.len() + 1, what);
        }
    }
}

#[test]
fn a_lock_around_paragraphs_and_cells_holds() {
    let line = |text: &str| format!("<w:p>{}</w:p>", run(text));
    let two = control(LOCK, &(line("one") + &line("two")));
    let body = format!("{}{two}{}", line("top"), line("end"));
    let mut session = EditSession::open(&package(&body, None, false)).unwrap();
    assert_eq!(session.full_text(), "top\none\ntwo\nend");
    for block in [1, 2] {
        let at = DocPos::new(block, 1);
        assert_eq!(session.insert_text(at, "x", None, false), Err(LOCKED));
        assert_eq!(session.split_paragraph(at), Err(LOCKED));
    }
    for block in 1..4 {
        assert_eq!(session.merge_with_previous(block), Err(LOCKED));
    }
    let across = DocRange::new(DocPos::new(0, 1), DocPos::new(3, 1));
    assert_eq!(session.delete_range(across), Err(LOCKED));
    assert_eq!(session.insert_page_break(1), Err(LOCKED));
    assert_eq!(session.insert_table(1, 1, 1), Err(LOCKED));
    assert!(!session.can_undo());
    for (block, text) in [(0, "top!"), (3, "end!")] {
        let end = DocPos::new(block, 3);
        session.insert_text(end, "!", None, false).unwrap();
        assert_eq!(session.paragraph_text(block).unwrap(), text);
    }
    let again = EditSession::open(&write_docx(session.document()).unwrap()).unwrap();
    assert_eq!(again.full_text(), "top!\none\ntwo\nend!");
    assert_eq!(again.content_controls(None).unwrap().0[0].text, "one\ntwo");

    let cell = |inside: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p>{inside}</w:p></w:tc>"#
        )
    };
    let held = cell(&control(LOCK, &control("<w:text/>", &run("held"))));
    let body = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr>{held}{}</w:tr></w:tbl><w:p/>"#,
        cell(&run("free"))
    );
    let mut session = EditSession::open(&package(&body, None, false)).unwrap();
    let typed = |session: &mut EditSession, col: usize| {
        session.edit_cell(0, (0, col), |cell| {
            cell.insert_text(DocPos::new(0, 2), "x", None, false)
        })
    };
    assert_eq!(typed(&mut session, 0).err(), Some(LOCKED));
    assert_eq!(session.set_cell_text(0, 0, 0, "x"), Err(LOCKED));
    assert_eq!(session.delete_table(0), Err(LOCKED));
    assert!(!session.can_replace(&TextMatch {
        at: (0, Some((0, 0, 0))),
        start: 0,
        end: 4,
    }));
    assert!(!session.can_undo());
    // The cell beside it is free.
    typed(&mut session, 1).unwrap();
    let saved = write_docx(session.document()).unwrap();
    let text = part(&saved, "word/document.xml");
    assert!(text.contains(">held<"), "{text}");
    let again = EditSession::open(&saved).unwrap();
    assert_eq!(again.full_text(), session.full_text());
    assert_eq!(again.content_controls(None).unwrap().0[0].text, "held");
}

#[test]
fn pickers_in_a_locked_control_are_not_offered() {
    let list = |own: &str| {
        let items = r#"<w:listItem w:displayText="Yes" w:value="Y"/><w:listItem w:displayText="No" w:value="N"/>"#;
        control(
            &format!("<w:dropDownList>{items}</w:dropDownList>"),
            &run(own),
        )
    };
    let date = control("<w:date/>", &run("2020-01-01"));
    let old = r#"<w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="Kind"/><w:ddList><w:listEntry w:val="A"/><w:listEntry w:val="B"/></w:ddList></w:ffData></w:fldChar></w:r><w:r><w:instrText> FORMDROPDOWN </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>A</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let locked = control(LOCK, &format!("{}{date}{old}", list("Yes")));
    let body = format!("<w:p>{locked}{}{}</w:p>", run(" / "), list("Yes"));
    let mut session = EditSession::open(&package(&body, None, false)).unwrap();
    let text = session.full_text();
    assert_eq!(session.controls().unwrap().len(), 1);
    assert!(session.fill_control(1, "1").is_err());
    assert_eq!(session.full_text(), text);
    // The one that is offered is the one outside.
    session.fill_control(0, "1").unwrap();
    let now = session.full_text();
    let kept = text.strip_suffix("Yes").unwrap();
    assert_eq!(now, format!("{kept}No"));
}

/// The answer of the data in a file, which a control can be bound to.
const BOUND: &str = r#"<w:dataBinding w:storeItemID="{ABC}" w:prefixMappings="xmlns:t='urn:test'" w:xpath="/t:form[1]/t:answer[1]"/>"#;
fn with_data(body: &str, answer: &str) -> EditSession {
    let data =
        format!(r#"<form xmlns="urn:test"><answer>{answer}</answer><other>kept</other></form>"#);
    with_part(&package(body, None, false), data)
}
/// This file with the data that `{ABC}` names.
fn with_part(base: &[u8], data: String) -> EditSession {
    let paths = names(base);
    let mut parts: Vec<_> = paths.iter().map(|s| (s.as_str(), part(base, s))).collect();
    parts.push(("customXml/itemProps1.xml", r#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{ABC}"/>"#.into()));
    parts.push(("customXml/item1.xml", data));
    EditSession::open(&zip(&parts)).unwrap()
}
fn data_of(session: &EditSession) -> String {
    let saved = write_docx(session.document()).unwrap();
    part(&saved, "customXml/item1.xml")
}

#[test]
fn text_typed_into_a_bound_control_goes_to_its_data() {
    let list = r#"<w:comboBox><w:listItem w:displayText="Yes" w:value="Y"/></w:comboBox>"#;
    for (kind, typed, stored) in [
        ("<w:text/>", "نعم & no", "نعم &amp; no"),
        (list, "Yes", "Y"),
        (list, "Other", "Other"),
    ] {
        let own = control(&format!("{BOUND}{kind}"), &run("old"));
        let mut session = with_data(&format!("<w:p>{own}</w:p>"), "old");
        let all = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 3));
        session.replace_selection(all, typed, None).unwrap();
        let data = data_of(&session);
        assert!(
            data.contains(&format!("<answer>{stored}</answer>")),
            "{data}"
        );
        assert!(data.contains("<other>kept</other>"), "{data}");
        let saved = write_docx(session.document()).unwrap();
        let mut again = EditSession::open(&saved).unwrap();
        assert_eq!(again.full_text(), typed);
        // Find and replace is typing too.
        let found = TextMatch {
            at: (0, None),
            start: 0,
            end: typed.len(),
        };
        let done = again.replace_matches(&[found], |_| "third".into());
        assert_eq!(done.unwrap().len(), 1);
        assert!(data_of(&again).contains("<answer>third</answer>"));
        assert!(session.undo());
        assert!(data_of(&session).contains("<answer>old</answer>"));
    }
}

const FORM: &str =
    r#"<form xmlns="urn:test" xmlns:k="urn:k" note="held" k:mark="m"><answer>held</answer></form>"#;
fn bound_to(id: &str, path: &str) -> String {
    format!(
        r#"<w:dataBinding w:storeItemID="{id}" w:prefixMappings="xmlns:t='urn:test' xmlns:k='urn:k'" w:xpath="{path}"/>"#
    )
}

#[test]
fn text_typed_into_a_control_bound_to_an_attribute_goes_there() {
    for (path, old, stored) in [
        ("/t:form[1]/@note", "held", r#" note="{}""#),
        ("/t:form/@k:mark", "m", r#" k:mark="{}""#),
    ] {
        let kind = r#"<w:text w:multiLine="1"/>"#;
        let own = control(&format!("{}{kind}", bound_to("{abc}", path)), &run(old));
        let base = package(&format!("<w:p>{own}</w:p>"), None, false);
        let mut session = with_part(&base, FORM.into());
        let all = DocRange::new(DocPos::new(0, 0), DocPos::new(0, old.len()));
        session
            .replace_selection(all, "\"نعم\" & <no>", None)
            .unwrap();
        let data = data_of(&session);
        let now = "&quot;نعم&quot; &amp; &lt;no&gt;";
        assert!(data.contains(&stored.replace("{}", now)), "{data}");
        assert!(data.contains("<answer>held</answer>"), "{data}");
        // A line break is one in the data too.
        session
            .insert_text(DocPos::new(0, 1), "\n", None, false)
            .unwrap();
        let data = data_of(&session);
        let now = now.replacen(";", ";&#10;", 1);
        assert!(data.contains(&stored.replace("{}", &now)), "{data}");
        assert!(session.undo() && session.undo());
        assert_eq!(data_of(&session), FORM);
    }
}

#[test]
fn text_that_cannot_go_to_the_data_it_shows_is_refused_when_it_is_typed() {
    const NEWER: &str = r#"<w15:dataBinding xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" w15:storeItemID="{ABC}" w15:prefixMappings="xmlns:t='urn:test'" w15:xpath="/t:form[1]/t:answer[1]"/>"#;
    let list = r#"<w:comboBox><w:listItem w:displayText="Yes" w:value="Y"/></w:comboBox>"#;
    let own = |path: &str| bound_to("{ABC}", path);
    let mut all = vec![format!("{NEWER}<w:text/>"), NEWER.to_owned()];
    for path in [
        "/t:form[1]/@gone",
        "/t:form[1]/t:gone[1]",
        "/t:form[1]/t:answer[2]",
        "/t:form[1]/u:answer[1]",
        "/t:form[1]/@note/t:answer[1]",
        // One with elements in it, and what only a whole XPath reader can find.
        "/t:form[1]",
        "//t:answer",
        "/t:form[1]/t:answer[last()]",
        "/*[local-name()='form'][1]/t:answer[1]",
        "",
    ] {
        all.push(own(path) + "<w:text/>");
        all.push(own(path) + list);
    }
    for settings in all {
        let inline = format!("<w:p>{}</w:p>", control(&settings, &run("held")));
        let block = control(&settings, &format!("<w:p>{}</w:p>", run("held")));
        for body in [inline, block + "<w:p/>"] {
            let base = package(&body, None, false);
            let mut session = with_part(&base, FORM.into());
            assert_held(&mut session, 0, &settings);
            // Neither does its dialog write what Word would not show.
            let (controls, _) = session.content_controls(None).unwrap();
            let mut form = controls[0].clone();
            // A list has no text of its own in that dialog.
            if form.kind != ContentKind::Other {
                form.text = "other".into();
                assert!(session.change_content(0, &form).is_err(), "{settings}");
            }
            assert_eq!(session.full_text().trim_end(), "held", "{settings}");
            assert!(!session.can_undo(), "{settings}");
            assert_eq!(data_of(&session), FORM, "{settings}");
            // Without the control it is text like all other.
            session.unwrap_content(0).unwrap();
            session
                .insert_text(DocPos::new(0, 2), "x", None, false)
                .unwrap();
            let again = EditSession::open(&write_docx(session.document()).unwrap()).unwrap();
            assert_eq!(again.full_text().trim_end(), "hexld", "{settings}");
        }
    }
    // Data that is not in the file says nothing else than the text.
    let away = bound_to("{DEF}", "/t:form[1]/@gone") + "<w:text/>";
    let body = format!("<w:p>{}</w:p>", control(&away, &run("held")));
    let mut session = with_part(&package(&body, None, false), FORM.into());
    session
        .insert_text(DocPos::new(0, 2), "x", None, false)
        .unwrap();
    let again = EditSession::open(&write_docx(session.document()).unwrap()).unwrap();
    assert_eq!(again.full_text(), "hexld");
    assert_eq!(data_of(&session), FORM);
}

#[test]
fn other_text_is_saved_beside_a_control_whose_data_cannot_be_written() {
    // Two copies with one number that do not say the same.
    let own = |text: &str| {
        let binding = bound_to("{ABC}", "/t:form[1]/@gone");
        control(&format!("{binding}<w:text/>"), &run(text))
    };
    let body = format!(
        "<w:p>{}</w:p><w:p>{}{}</w:p>",
        run("free"),
        own("one"),
        own("two")
    );
    let mut session = with_part(&package(&body, None, false), FORM.into());
    session
        .insert_text(DocPos::new(0, 4), "!", None, false)
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    let again = EditSession::open(&saved).unwrap();
    assert_eq!(again.full_text(), "free!\nonetwo");
    assert_eq!(data_of(&session), FORM);
}

/// Bound to data that it does not name.
fn unnamed(path: &str) -> String {
    format!(r#"<w:dataBinding w:prefixMappings="xmlns:t='urn:test'" w:xpath="{path}"/><w:text/>"#)
}
/// This file with a part more.
fn beside(base: &[u8], name: &str, data: &str) -> Vec<u8> {
    let paths = names(base);
    let mut parts: Vec<_> = paths.iter().map(|s| (s.as_str(), part(base, s))).collect();
    parts.push((name, data.into()));
    zip(&parts)
}

#[test]
fn text_is_held_when_nobody_can_say_which_data_it_shows() {
    let file = |path: &str| {
        let own = control(&unnamed(path), &run("held"));
        package(&format!("<w:p>{own}</w:p>"), None, false)
    };
    const ITEM: &str = "customXml/item2.xml";
    for path in [
        "/t:form[1]/t:answer[last()]",
        "/t:form[1]/t:answer[position()=1]",
        "//t:answer",
        "/t:form[1]/*",
        "/t:form[1]/t:answer[1]/text()",
        "/t:form[1]/child::t:answer",
        "/*[local-name()='form'][1]/t:answer[1]",
        "/t:form[1]/t:answer[1]|/t:form[1]/@note",
        "/t:form[1]/u:answer[1]",
        // What is not there does not hide what cannot be read after it.
        "/t:form[1]/t:gone[1]/t:answer[last()]",
        // One with elements in it.
        "/t:form[1]",
        "",
    ] {
        let mut session = with_part(&file(path), FORM.into());
        assert_held(&mut session, 0, path);
        assert_eq!(data_of(&session), FORM, "{path}");
        // Data without properties is data too.
        let mut session = EditSession::open(&beside(&file(path), ITEM, FORM)).unwrap();
        assert_held(&mut session, 0, path);
        // Without any data in the file there is only the text.
        let mut session = EditSession::open(&file(path)).unwrap();
        session
            .insert_text(DocPos::new(0, 2), "x", None, false)
            .unwrap();
        let saved = write_docx(session.document()).unwrap();
        let again = EditSession::open(&saved).unwrap();
        assert_eq!(again.full_text(), "hexld", "{path}");
    }
    // The path leads into both of them.
    let answer = "/t:form[1]/t:answer[1]";
    let mut session = with_part(&beside(&file(answer), ITEM, FORM), FORM.into());
    assert_held(&mut session, 0, "two parts");
    // It leads into one of them, or into none.
    const OTHER: &str = r#"<other xmlns="urn:other">kept</other>"#;
    for (path, now) in [
        (answer, "<answer>hexld</answer>"),
        ("/t:form[1]/t:gone[1]", "<answer>held</answer>"),
        ("/t:gone[1]/@note", "<answer>held</answer>"),
    ] {
        let mut session = with_part(&beside(&file(path), ITEM, OTHER), FORM.into());
        session
            .insert_text(DocPos::new(0, 2), "x", None, false)
            .unwrap();
        let data = data_of(&session);
        assert!(data.contains(now), "{path}: {data}");
        let saved = write_docx(session.document()).unwrap();
        assert_eq!(part(&saved, ITEM), OTHER, "{path}");
        assert_eq!(EditSession::open(&saved).unwrap().full_text(), "hexld");
    }
}

#[test]
fn copies_with_one_number_go_to_their_own_data() {
    let data = |note: &str, answer: &str| {
        format!(r#"<form xmlns="urn:test" note="{note}"><answer>{answer}</answer></form>"#)
    };
    let (note, answer) = ("/t:form[1]/@note", "/t:form[1]/t:answer[1]");
    let file = |second: &str| {
        let own = |path: &str, text: &str| {
            let settings = bound_to("{ABC}", path) + "<w:text/>";
            format!("<w:p>{}</w:p>", control(&settings, &run(text)))
        };
        let body = own(note, "one") + &own(second, "two");
        with_part(&package(&body, None, false), data("one", "two"))
    };
    let whole = |block: usize| DocRange::new(DocPos::new(block, 0), DocPos::new(block, 3));
    // Each one gets what the other one said.
    let mut session = file(answer);
    session.replace_selection(whole(0), "two", None).unwrap();
    assert_eq!(data_of(&session), data("two", "two"));
    session.replace_selection(whole(1), "one", None).unwrap();
    assert_eq!(data_of(&session), data("two", "one"));
    assert!(session.undo() && session.undo());
    assert_eq!(data_of(&session), data("one", "two"));
    session.replace_selection(whole(1), "one", None).unwrap();
    assert_eq!(data_of(&session), data("one", "one"));
    // The same for two of the same data that did not say the same.
    let mut session = file(note);
    session.replace_selection(whole(0), "two", None).unwrap();
    assert_eq!(data_of(&session), data("two", "two"));
}

#[test]
fn a_prompt_in_a_control_without_a_number_is_answered() {
    const EMPTY: &str = r#"<form xmlns="urn:test" note=""><answer></answer></form>"#;
    let own = |settings: &str, prompt: &str| {
        let words = run(prompt);
        format!("<w:p><w:sdt><w:sdtPr>{settings}<w:showingPlcHdr/><w:text/></w:sdtPr><w:sdtContent>{words}</w:sdtContent></w:sdt></w:p>")
    };
    let answer = bound_to("{ABC}", "/t:form[1]/t:answer[1]");
    let body = [
        own(&answer, "Your name"),
        own(&bound_to("{ABC}", "/t:form[1]/@note"), "Your city"),
        // Nothing but their place tells these two apart.
        own("", "Your work"),
        own("", "Your town"),
        "<w:p/>".into(),
    ];
    let base = package(&body.concat(), None, false);
    let mut session = with_part(&base, EMPTY.into());
    let prompts = |session: &EditSession| {
        let main = part(
            &write_docx(session.document()).unwrap(),
            "word/document.xml",
        );
        let controls = main.split("<w:sdt>").skip(1);
        controls
            .map(|c| c.contains("showingPlcHdr"))
            .collect::<Vec<_>>()
    };
    let whole = |block: usize| DocRange::new(DocPos::new(block, 0), DocPos::new(block, 9));
    // Text beside them answers none of them.
    session
        .insert_text(DocPos::new(4, 0), "x", None, false)
        .unwrap();
    assert_eq!(prompts(&session), [true; 4]);
    assert_eq!(data_of(&session), EMPTY);

    session
        .replace_selection(whole(0), "نعم & no", None)
        .unwrap();
    assert_eq!(prompts(&session), [false, true, true, true]);
    let data = data_of(&session);
    assert!(data.contains("<answer>نعم &amp; no</answer>"), "{data}");
    assert!(data.contains(r#"note="""#), "{data}");

    session
        .replace_selection(whole(2), "Your town", None)
        .unwrap();
    assert_eq!(prompts(&session), [false, true, false, true]);
    session.replace_selection(whole(1), "Cairo", None).unwrap();
    assert_eq!(prompts(&session), [false, false, false, true]);
    let data = data_of(&session);
    assert!(data.contains(r#"note="Cairo""#), "{data}");
    assert!(data.contains("<answer>نعم &amp; no</answer>"), "{data}");

    assert!(session.undo() && session.undo() && session.undo());
    assert_eq!(prompts(&session), [true; 4]);
    assert_eq!(data_of(&session), EMPTY);
}

const UNANSWERED: &str = r#"<form xmlns="urn:test" note=""><answer></answer></form>"#;
/// Two prompts that only their own words tell apart, `work` before `town`, in
/// paragraphs or in the rows of a table.
fn alike(settings: &str, table: bool) -> EditSession {
    let own = |prompt: &str| {
        let words = run(prompt);
        let line = format!("<w:p><w:sdt><w:sdtPr>{settings}<w:showingPlcHdr/><w:text/></w:sdtPr><w:sdtContent>{words}</w:sdtContent></w:sdt></w:p>");
        if table {
            format!(
                r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/></w:tcPr>{line}</w:tc></w:tr>"#
            )
        } else {
            line
        }
    };
    let mut body = own("Your work") + &own("Your town");
    if table {
        body = format!("<w:tbl>{body}</w:tbl>");
    }
    let base = package(&(body + "<w:p/>"), None, false);
    with_part(&base, UNANSWERED.into())
}
/// What each control of the saved file says, and whether that is a prompt.
fn said(session: &EditSession) -> Vec<(String, bool)> {
    let saved = write_docx(session.document()).unwrap();
    let main = part(&saved, "word/document.xml");
    let tree = roxmltree::Document::parse(&main).unwrap();
    tree.descendants()
        .filter(|n| n.tag_name().name() == "sdt")
        .map(|control| {
            let has = |tag: &'static str| {
                let all = control.descendants();
                all.filter(move |n| n.tag_name().name() == tag)
            };
            let words = has("t").filter_map(|n| n.text()).collect();
            (words, has("showingPlcHdr").count() == 1)
        })
        .collect()
}
fn by_text(session: &mut EditSession, blocks: std::ops::Range<usize>) {
    let key = SortKey {
        column: 0,
        kind: SortKind::Text,
        descending: false,
    };
    session.sort_blocks(blocks, &[key], false, false).unwrap();
}

#[test]
fn prompts_that_are_sorted_stay_prompts_until_they_are_answered() {
    let bound = bound_to("{ABC}", "/t:form[1]/t:answer[1]");
    // One has a number that its copy has too.
    let copies = format!(r#"<w:id w:val="5"/>{bound}"#);
    let whole = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 9));
    let as_were = [
        ("Your work".to_owned(), true),
        ("Your town".to_owned(), true),
    ];
    let sorted = [
        ("Your town".to_owned(), true),
        ("Your work".to_owned(), true),
    ];
    for settings in ["", r#"<w:tag w:val="same"/>"#, &bound, &copies] {
        // The last words are those that the other one asks with.
        for typed in ["Baker", "Your town"] {
            for table in [false, true] {
                let what = format!("{settings} {typed} {table}");
                let mut session = alike(settings, table);
                assert_eq!(said(&session), as_were, "{what}");
                by_text(&mut session, 0..if table { 1 } else { 2 });
                assert_eq!(said(&session), sorted, "{what}");
                assert_eq!(data_of(&session), UNANSWERED, "{what}");

                if table {
                    session
                        .edit_cell(0, (1, 0), |cell| cell.replace_selection(whole, typed, None))
                        .unwrap();
                } else {
                    let second = DocRange::new(DocPos::new(1, 0), DocPos::new(1, 9));
                    session.replace_selection(second, typed, None).unwrap();
                }
                let now = [sorted[0].clone(), (typed.to_owned(), false)];
                assert_eq!(said(&session), now, "{what}");
                let answer = if settings.contains("dataBinding") {
                    typed
                } else {
                    ""
                };
                let data = UNANSWERED.replace("><answer>", &format!("><answer>{answer}"));
                assert_eq!(data_of(&session), data, "{what}");
                let saved = write_docx(session.document()).unwrap();
                assert_eq!(said(&EditSession::open(&saved).unwrap()), now, "{what}");

                assert!(session.undo());
                assert_eq!(said(&session), sorted, "{what}");
                assert!(session.undo());
                assert_eq!(said(&session), as_were, "{what}");
                assert_eq!(data_of(&session), UNANSWERED, "{what}");
            }
        }
    }
}

/// While a file is saved, the marks of its controls have names with numbers
/// in them. Those of other programs can look like that, and none is left.
#[test]
fn elements_named_like_marks_of_a_save_stay_as_they_are() {
    let bound = bound_to("{ABC}", "/t:form[1]/t:answer[1]");
    let ext = r#"xmlns:ext="urn:ext""#;
    for theirs in [
        format!("<ext:prompt0 {ext}/><ext:bound0 {ext}/>"),
        format!("<ext:prompt1 {ext}>1</ext:prompt1><ext:bound1 {ext}>1</ext:bound1>"),
        format!("<ext:prompt0000000 {ext}/><ext:bound000000 {ext}/>"),
        "<w:prompt0000000/><w:bound000000/>".to_owned(),
        "<w:prompt0000001/><w:bound000001/><w:prompa0000001/><w:bouna000001/>".to_owned(),
    ] {
        for typed in ["Baker", "prompt0000000 bound000000"] {
            let what = format!("{theirs} {typed}");
            let mut session = alike(&format!("{theirs}{bound}"), false);
            let first = DocRange::new(DocPos::new(0, 0), DocPos::new(0, 9));
            session.replace_selection(first, typed, None).unwrap();
            let saved = write_docx(session.document()).unwrap();
            let mut again = EditSession::open(&saved).unwrap();
            // Another save, in which only the other one is still a prompt.
            again
                .insert_text(DocPos::new(2, 0), "x", None, false)
                .unwrap();
            for session in [&session, &again] {
                let now = [(typed.to_owned(), false), ("Your town".to_owned(), true)];
                assert_eq!(said(session), now, "{what}");
                let data = UNANSWERED.replace("<answer>", &format!("<answer>{typed}"));
                assert_eq!(data_of(session), data, "{what}");

                let saved = write_docx(session.document()).unwrap();
                let main = part(&saved, "word/document.xml");
                assert_eq!(main.matches(&theirs).count(), 2, "{what}: {main}");
                assert_eq!(main.matches("<w:dataBinding ").count(), 2, "{what}");
                for name in names(&saved) {
                    let rest = part(&saved, &name).replace(&theirs, "");
                    let tree = roxmltree::Document::parse(&rest).unwrap();
                    for n in tree.descendants() {
                        let own = n.tag_name().name();
                        let digits = own.bytes().rev().take_while(u8::is_ascii_digit);
                        assert!(digits.count() < 6, "{what}: {own} in {name}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_bound_choice_is_picked_and_not_typed_over() {
    let list = r#"<w:dropDownList><w:listItem w:displayText="held" w:value="H"/><w:listItem w:displayText="No" w:value="N"/></w:dropDownList>"#;
    for kind in [list, "<w:date/>"] {
        let own = control(&format!("{BOUND}{kind}"), &run("held"));
        let mut session = with_data(&format!("<w:p>{own}</w:p>"), "H");
        assert_held(&mut session, 0, kind);
        assert!(data_of(&session).contains("<answer>H</answer>"));
        assert_eq!(session.controls().unwrap().len(), 1);
    }
    let own = control(&format!("{BOUND}{list}"), &run("held"));
    let mut session = with_data(&format!("<w:p>{own}</w:p>"), "H");
    session.fill_control(0, "1").unwrap();
    assert_eq!(session.full_text(), "No");
    assert!(data_of(&session).contains("<answer>N</answer>"));
    // One without data can still be typed over, as before.
    let free = control(list, &run("held"));
    let body = format!("<w:p>{free}</w:p>");
    let mut session = EditSession::open(&package(&body, None, false)).unwrap();
    session
        .insert_text(DocPos::new(0, 2), "x", None, false)
        .unwrap();
    assert_eq!(session.full_text(), "hexld");
}
