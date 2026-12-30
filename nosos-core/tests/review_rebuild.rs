// SPDX-License-Identifier: MPL-2.0
//! Tracked changes, comments and notes in a file that is written anew: a Word
//! file from OpenDocument text, OpenDocument text from a Word file, and a text
//! whose own package cannot be patched. The Word files go to the Open XML SDK
//! in CI.
use nosos_core::{
    edit::{DocPos, DocRange, EditSession, RunFormatPatch},
    parse,
    review::{Kind, Review, View},
    rtf::RtfLoss,
    write::{
        assess_save, write_docx, write_fodt, write_odt, SaveIssue, SaveRoute, REVISION_SAVE_ERROR,
    },
    Block, Change, Document, DocumentFormat, Format, Paragraph, Run,
};
use std::io::{Cursor, Read, Write};
use std::sync::Arc;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const ODT: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0" xmlns:nr="urn:nosos:review:1" office:version="1.3""#;

fn zipped(files: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, text) in files {
        zip.start_file(*name, stored).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn odt(regions: &str, body: &str) -> Vec<u8> {
    zipped(&[
        ("mimetype", "application/vnd.oasis.opendocument.text".into()),
        (
            "content.xml",
            format!(
                r#"<office:document-content {ODT}><office:automatic-styles><style:style style:name="Strong" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style></office:automatic-styles><office:body><office:text><text:tracked-changes text:track-changes="true">{regions}</text:tracked-changes>{body}</office:text></office:body></office:document-content>"#
            ),
        ),
        (
            "styles.xml",
            format!("<office:document-styles {ODT}><office:styles/></office:document-styles>"),
        ),
        (
            "META-INF/manifest.xml",
            r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/></manifest:manifest>"#.into(),
        ),
    ])
}
fn region(id: &str, more: &str, kind: &str, payload: &str) -> String {
    format!(
        r#"<text:changed-region text:id="{id}"{more}><text:{kind}><office:change-info><dc:creator>Mona</dc:creator><dc:date>2026-03-04T05:06:07.123456789</dc:date></office:change-info>{payload}</text:{kind}></text:changed-region>"#
    )
}
/// Every kind of review and note at once, as LibreOffice and Nosos write it.
fn reviewed_odt() -> Vec<u8> {
    let regions = [
        region("c1", "", "insertion", ""),
        region(
            "c2",
            "",
            "deletion",
            r#"<text:p>old<text:s text:c="2"/>words</text:p>"#,
        ),
        region(
            "c3",
            r#" nr:scope="text" nr:previous-style="""#,
            "format-change",
            "",
        ),
        region("c4", r#" nr:paragraph-break="true""#, "insertion", ""),
    ]
    .concat();
    odt(
        &regions,
        r#"<text:p>Start <text:change-start text:change-id="c1"/>added<text:change-end text:change-id="c1"/> then <text:change text:change-id="c2"/> and <text:change-start text:change-id="c3"/><text:span text:style-name="Strong">strong</text:span><text:change-end text:change-id="c3"/>.<text:change-start text:change-id="c4"/></text:p><text:p><text:change-end text:change-id="c4"/>A <office:annotation office:name="n1" loext:resolved="true"><dc:creator>Omar</dc:creator><dc:date>2026-03-04T05:06:07</dc:date><text:p>first line</text:p><text:p>second line</text:p></office:annotation><office:annotation office:name="n2" loext:parent-name="n1"><dc:creator>Mona</dc:creator><dc:date>2026-03-05T05:06:07</dc:date><text:p>جواب</text:p></office:annotation>marked phrase<office:annotation-end office:name="n1"/> with a note<text:note text:id="ftn1" text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>Foot text</text:p><text:p>more of it</text:p></text:note-body></text:note> and an end<text:note text:id="edn1" text:note-class="endnote"><text:note-citation>i</text:note-citation><text:note-body><text:p>End text</text:p></text:note-body></text:note>.</text:p>"#,
    )
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name)
        .unwrap_or_else(|_| panic!("{name} is missing"))
        .read_to_string(&mut out)
        .unwrap();
    roxmltree::Document::parse(&out).unwrap();
    out
}
fn keep(name: &str, bytes: &[u8]) {
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join(format!("review-{name}.docx"));
        std::fs::write(path, bytes).unwrap();
    }
}
/// The words in each of these elements.
fn said(xml: &str, tag: (&str, &str)) -> Vec<String> {
    let tree = roxmltree::Document::parse(xml).unwrap();
    let words = |n: roxmltree::Node<'_, '_>| -> String {
        let all = n.descendants().filter(|x| x.is_text());
        all.map(|x| x.text().unwrap()).collect()
    };
    let all = tree.descendants().filter(|n| n.has_tag_name(tag));
    all.map(words).collect()
}
/// The package with these parts added, or in the place of its own.
fn with_parts(bytes: &[u8], changes: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut files: Vec<(String, String)> = vec![];
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        files.push((file.name().unwrap().into_owned(), text));
    }
    for (name, text) in changes {
        files.retain(|(old, _)| old != name);
        files.push((name.to_string(), text.clone()))
    }
    let files: Vec<_> = files.iter().map(|(n, t)| (n.as_str(), t.clone())).collect();
    zipped(&files)
}
/// The document of a file, as if it had none.
fn alone(bytes: &[u8]) -> Document {
    let mut doc = parse(bytes).unwrap();
    assert!(!doc.incomplete());
    (doc.origin, doc.odt_origin) = (None, None);
    doc
}
fn typed(doc: Document, block: usize) -> Document {
    let mut edit = EditSession::from_document(doc);
    edit.insert_text(DocPos::new(block, 0), "Now ", None, false)
        .unwrap();
    edit.document().clone()
}
fn runs(doc: &Document) -> Vec<&Run> {
    let mut all = vec![];
    for block in &doc.blocks {
        if let Block::Paragraph(p) = block {
            all.extend(&p.runs)
        }
    }
    all
}
fn kinds(edit: &EditSession) -> Vec<Kind> {
    Review::new(edit.document(), View::All)
        .entries
        .iter()
        .map(|e| e.info.kind)
        .collect()
}
fn at(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("no {needle} in {text}"))
}

#[test]
fn open_document_review_becomes_native_word_review() {
    let source = parse(&reviewed_odt()).unwrap();
    let saved = write_docx(&source).unwrap();
    keep("from-odt", &saved);
    let xml = part(&saved, "word/document.xml");
    for tag in [
        "<w:ins w:id=",
        "<w:del w:id=",
        "<w:delText",
        "<w:rPrChange ",
        "<w:commentRangeStart ",
        "<w:commentRangeEnd ",
        "<w:commentReference ",
        "<w:footnoteReference ",
        "<w:endnoteReference ",
    ] {
        assert!(xml.contains(tag), "{tag} is not in {xml}");
    }
    assert!(xml.contains(r#"w:author="Mona" w:date="2026-03-04T05:06:07""#));
    assert!(at(&xml, "<w:commentRangeStart ") < at(&xml, "marked phrase"));
    assert!(at(&xml, "marked phrase") < at(&xml, "<w:commentRangeEnd "));
    // The change of the paragraph mark goes before the look of the mark.
    assert!(xml.contains("<w:rPr><w:ins "));
    assert!(part(&saved, "word/settings.xml").contains("trackRevisions"));

    let edit = EditSession::open(&saved).unwrap();
    let mut found = kinds(&edit);
    found.sort_by_key(|k| *k as u8);
    assert_eq!(
        found,
        [
            Kind::Insertion,
            Kind::Insertion,
            Kind::Deletion,
            Kind::Formatting
        ]
    );
    assert_eq!(edit.block_count(), 2);
    let mut accepted = EditSession::open(&saved).unwrap();
    accepted.decide_changes(None, true).unwrap();
    assert_eq!(
        accepted.paragraph_text(0).unwrap(),
        "Start added then  and strong."
    );
    let mut rejected = EditSession::open(&saved).unwrap();
    rejected.decide_changes(None, false).unwrap();
    assert!(rejected
        .paragraph_text(0)
        .unwrap()
        .starts_with("Start  then old  words and strong.A "));
}

#[test]
fn threads_authors_and_status_go_to_the_word_comment_parts() {
    let saved = write_docx(&parse(&reviewed_odt()).unwrap()).unwrap();
    keep("threads-from-odt", &saved);
    let notes = part(&saved, "word/comments.xml");
    assert!(notes.contains(r#"w:author="Omar""#) && notes.contains("w14:paraId="));
    assert!(notes.contains("جواب"));
    let threads = part(&saved, "word/commentsExtended.xml");
    assert!(threads.contains("w15:paraIdParent=") && threads.contains(r#"w15:done="1""#));
    let types = part(&saved, "[Content_Types].xml");
    let rels = part(&saved, "word/_rels/document.xml.rels");
    for name in ["comments", "commentsExtended", "footnotes", "endnotes"] {
        assert!(types.contains(&format!("/word/{name}.xml")), "{types}");
        assert!(rels.contains(&format!("{name}.xml")), "{rels}");
    }
    let mut edit = EditSession::open(&saved).unwrap();
    let comments = edit.comments().unwrap();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0].author, "Omar");
    assert!(comments[0].text.contains("first line") && comments[0].text.contains("second line"));
    assert!(comments[0].resolved && !comments[1].resolved);
    assert_eq!(comments[1].parent, Some(0));
    // The thread is one the editor can go on with.
    let caret = nosos_core::edit::DocRange::collapsed(DocPos::default());
    edit.comment(caret, 0, "reply", "third").unwrap();
    edit.comment(caret, 0, "resolve", "").unwrap();
    let comments = edit.comments().unwrap();
    assert_eq!(comments.len(), 3);
    assert!(!comments[0].resolved);
    keep("continued-thread", &write_docx(edit.document()).unwrap());
    edit.comment(caret, 0, "delete", "").unwrap();
    assert!(edit.comments().unwrap().is_empty());
}

#[test]
fn foreign_notes_get_parts_with_separators_in_schema_order() {
    let saved = write_docx(&parse(&reviewed_odt()).unwrap()).unwrap();
    keep("foreign-notes", &saved);
    for (kind, text) in [("footnote", "Foot text"), ("endnote", "End text")] {
        let xml = part(&saved, &format!("word/{kind}s.xml"));
        let tree = roxmltree::Document::parse(&xml).unwrap();
        let ids: Vec<_> = tree
            .root_element()
            .children()
            .map(|n| (n.attribute((W, "type")), n.attribute((W, "id")).unwrap()))
            .collect();
        assert_eq!(ids[0], (Some("separator"), "-1"));
        assert_eq!(ids[1], (Some("continuationSeparator"), "0"));
        assert_eq!(ids[2], (None, "1"));
        // The mark of the endnote is a letter, and not its number.
        let mark = if kind == "endnote" {
            r#"<w:t xml:space="preserve">i</w:t>"#
        } else {
            "<w:footnoteRef/>"
        };
        assert!(xml.contains(mark), "{xml}");
        assert!(said(&xml, (W, kind)).iter().any(|n| n.contains(text)));
        roxmltree::Document::parse(&part(&saved, "word/document.xml"))
            .unwrap()
            .descendants()
            .find(|n| n.has_tag_name((W, format!("{kind}Reference").as_str())))
            .unwrap();
    }
    let edit = EditSession::open(&saved).unwrap();
    assert_eq!(edit.document().footnotes.len(), 2);
    assert_eq!(edit.document().endnotes.len(), 1);
}

#[test]
fn an_authored_footnote_leaves_open_document_comments_and_notes_whole() {
    let source = odt(
        "",
        r#"<text:p>A <office:annotation office:name="n1" loext:resolved="true"><dc:creator>Omar</dc:creator><dc:date>2026-03-04T05:06:07</dc:date><text:p>look</text:p></office:annotation>marked phrase<office:annotation-end office:name="n1"/> and<text:note text:id="ftn1" text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>Foreign words</text:p></text:note-body></text:note> end</text:p><text:p>Next</text:p>"#,
    );
    let mut edit = EditSession::open(&source).unwrap();
    edit.footnote(DocPos::new(1, 4), "authored", false).unwrap();
    for _ in 0..2 {
        let saved = write_odt(edit.document()).unwrap();
        let xml = part(&saved, "content.xml");
        assert!(xml.contains("Foreign") && xml.contains("words"), "{xml}");
        assert!(xml.contains("<dc:creator>Omar</dc:creator>"), "{xml}");
        assert!(xml.contains("<dc:date>2026-03-04T05:06:07</dc:date>"));
        assert!(at(&xml, "<office:annotation ") < at(&xml, "marked"));
        assert!(at(&xml, "phrase") < at(&xml, "<office:annotation-end "));
        edit = EditSession::open(&saved).unwrap();
        let notes = edit.comments().unwrap();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].resolved);
        assert_eq!(notes[0].author, "Omar");
        assert_eq!(edit.document().footnotes.len(), 2);
    }
    // The two kinds of footnote share one part of a Word file.
    let word = write_docx(edit.document()).unwrap();
    keep("both-footnotes", &word);
    // OpenDocument text has an element for each space, so the words of a note
    // can be in more than one run.
    let notes = said(&part(&word, "word/footnotes.xml"), (W, "footnote"));
    let count = |words: &str| notes.iter().filter(|n| n.contains(words)).count();
    assert_eq!(notes.len(), 4, "{notes:?}");
    assert_eq!((count("Foreign words"), count("authored")), (1, 1));
}

fn word(body: &str) -> Vec<u8> {
    let types = ["comments", "commentsExtended", "footnotes", "endnotes"]
        .map(|k| format!(r#"<Override PartName="/word/{k}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{k}+xml"/>"#))
        .concat();
    let note = |kind: &str, text: &str| {
        format!(
            r#"<w:{kind}s xmlns:w="{W}"><w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}><w:{kind} w:id="2"><w:p><w:r><w:{kind}Ref/></w:r><w:r><w:t xml:space="preserve"> {text}</w:t></w:r></w:p></w:{kind}></w:{kind}s>"#
        )
    };
    zipped(&[
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>{types}</Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/comments" Target="comments.xml"/><Relationship Id="rId2" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/><Relationship Id="rId3" Type="{REL}/footnotes" Target="footnotes.xml"/><Relationship Id="rId4" Type="{REL}/endnotes" Target="endnotes.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(r#"<w:document xmlns:w="{W}"><w:body>{body}<w:sectPr/></w:body></w:document>"#),
        ),
        (
            "word/comments.xml",
            format!(
                r#"<w:comments xmlns:w="{W}" xmlns:w14="{W14}"><w:comment w:id="4" w:author="Omar" w:date="2026-03-04T05:06:07Z" w:initials="O"><w:p w14:paraId="00000011"><w:r><w:t>look here</w:t></w:r></w:p></w:comment><w:comment w:id="7" w:author="Mona" w:date="2026-03-05T05:06:07Z"><w:p w14:paraId="00000012"><w:r><w:t>answer</w:t></w:r></w:p></w:comment></w:comments>"#
            ),
        ),
        (
            "word/commentsExtended.xml",
            format!(
                r#"<w15:commentsEx xmlns:w15="{W15}"><w15:commentEx w15:paraId="00000011" w15:done="1"/><w15:commentEx w15:paraId="00000012" w15:paraIdParent="00000011" w15:done="0"/></w15:commentsEx>"#
            ),
        ),
        ("word/footnotes.xml", note("footnote", "Foot text")),
        ("word/endnotes.xml", note("endnote", "End text")),
    ])
}
const WHO: &str = r#"w:author="Mona" w:date="2026-03-04T05:06:07Z""#;
fn reviewed_word() -> Vec<u8> {
    word(&format!(
        r#"<w:p><w:pPr><w:rPr><w:del w:id="1" {WHO}/></w:rPr></w:pPr><w:r><w:t xml:space="preserve">Keep </w:t></w:r><w:ins w:id="2" {WHO}><w:r><w:t>new</w:t></w:r></w:ins><w:del w:id="3" {WHO}><w:r><w:delText xml:space="preserve">old  text</w:delText></w:r></w:del></w:p><w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="4" {WHO}><w:rPr><w:i/></w:rPr></w:rPrChange></w:rPr><w:t>strong</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">A </w:t></w:r><w:commentRangeStart w:id="4"/><w:commentRangeStart w:id="7"/><w:r><w:t>marked phrase</w:t></w:r><w:commentRangeEnd w:id="4"/><w:r><w:commentReference w:id="4"/></w:r><w:commentRangeEnd w:id="7"/><w:r><w:commentReference w:id="7"/></w:r><w:r><w:t>, a note</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:t xml:space="preserve"> and an end</w:t></w:r><w:r><w:endnoteReference w:id="2"/></w:r></w:p>"#
    ))
}

#[test]
fn word_review_becomes_native_open_document_review() {
    let saved = write_odt(&parse(&reviewed_word()).unwrap()).unwrap();
    let xml = part(&saved, "content.xml");
    for tag in [
        "<text:tracked-changes ",
        "<text:insertion>",
        "<text:deletion>",
        "<text:format-change>",
        "<office:annotation-end ",
        r#"loext:resolved="true""#,
        "loext:parent-name=",
        r#"text:note-class="endnote""#,
    ] {
        assert!(xml.contains(tag), "{tag} is not in {xml}");
    }
    assert!(!xml.contains("[1]") && !xml.contains("[4]"), "{xml}");
    let mut edit = EditSession::open(&saved).unwrap();
    let notes = edit.comments().unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!((&*notes[0].author, &*notes[0].text), ("Omar", "look here"));
    assert!(notes[0].resolved);
    assert_eq!(notes[1].parent, Some(0));
    assert_eq!(edit.document().footnotes.len(), 1);
    assert_eq!(edit.document().endnotes.len(), 1);
    assert!(kinds(&edit).contains(&Kind::Formatting));
    // The paragraph mark Word deleted is a join until it is rejected.
    assert_eq!(edit.block_count(), 2);
    edit.decide_changes(None, false).unwrap();
    assert_eq!(edit.block_count(), 3);
    assert_eq!(edit.paragraph_text(0).unwrap(), "Keep old  text");
    assert_eq!(edit.paragraph_text(1).unwrap(), "strong");
    let mut edit = EditSession::open(&saved).unwrap();
    edit.decide_changes(None, true).unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "Keep newstrong");
}

#[test]
fn a_word_text_without_its_package_keeps_its_review() {
    let mut doc = parse(&reviewed_word()).unwrap();
    doc.origin = None;
    let saved = write_docx(&doc).unwrap();
    keep("rebuilt", &saved);
    let xml = part(&saved, "word/document.xml");
    assert!(xml.contains("<w:rPr><w:del "), "{xml}");
    assert!(xml.contains("<w:rPrChange ") && xml.contains("<w:i/>"));
    assert_eq!(xml.matches("<w:commentReference ").count(), 2);
    let edit = EditSession::open(&saved).unwrap();
    let before = EditSession::open(&reviewed_word()).unwrap();
    assert_eq!(kinds(&edit), kinds(&before));
    let notes = edit.comments().unwrap();
    assert_eq!(notes[1].parent, Some(0));
    assert_eq!(notes[0].text, "look here");
}

#[test]
fn changes_of_a_table_are_still_refused_when_a_file_is_written_anew() {
    let row = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:ins w:id="1" {WHO}/></w:trPr><w:tc><w:tcPr/><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
    );
    let nested = format!(
        r#"<w:p><w:ins w:id="1" {WHO}><w:del w:id="2" {WHO}><w:r><w:delText>both</w:delText></w:r></w:del></w:ins></w:p>"#
    );
    for body in [row, nested] {
        let source = word(&body);
        let mut doc = parse(&source).unwrap();
        assert!(write_docx(&doc).unwrap() == source);
        assert!(write_odt(&doc).unwrap_err().contains("tracked changes"));
        doc.origin = None;
        assert_eq!(write_docx(&doc), Err(REVISION_SAVE_ERROR));
    }
}

#[test]
fn an_edit_of_a_word_file_leaves_its_review_parts_as_they_were() {
    let source = reviewed_word();
    let mut edit = EditSession::open(&source).unwrap();
    edit.insert_text(DocPos::new(2, 0), "Now ", None, false)
        .unwrap();
    let saved = write_docx(edit.document()).unwrap();
    keep("edited-word-review", &saved);
    for name in [
        "word/comments.xml",
        "word/commentsExtended.xml",
        "word/footnotes.xml",
        "word/endnotes.xml",
    ] {
        assert_eq!(part(&saved, name), part(&source, name), "{name}");
    }
}

#[test]
fn a_recorded_paragraph_mark_goes_first_in_its_properties() {
    let body = r#"<w:p><w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:pPr><w:r><w:t>one two</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&word(body)).unwrap();
    edit.set_tracking(true).unwrap();
    edit.split_paragraph(DocPos::new(0, 3)).unwrap();
    let saved = write_docx(edit.document()).unwrap();
    let xml = part(&saved, "word/document.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let mark = tree
        .descendants()
        .find(|n| n.has_tag_name((W, "ins")) && n.parent().unwrap().has_tag_name((W, "rPr")))
        .unwrap();
    assert!(mark.prev_sibling_element().is_none(), "{xml}");
    keep("paragraph-mark", &saved);
}

const CHART: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const DC: &str = "http://purl.org/dc/elements/1.1/";

/// A chart of a kind that is not drawn.
fn chart_part() -> String {
    let values = r#"<c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit>"#;
    let axis = |id: u8, side: &str, other: u8| {
        format!(
            r#"<c:valAx><c:axId val="{id}"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="{side}"/><c:crossAx val="{other}"/></c:valAx>"#
        )
    };
    format!(
        r#"<c:chartSpace xmlns:c="{CHART}"><c:chart><c:plotArea><c:layout/><c:scatterChart><c:scatterStyle val="lineMarker"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:xVal>{values}</c:xVal><c:yVal>{values}</c:yVal></c:ser><c:axId val="1"/><c:axId val="2"/></c:scatterChart>{}{}</c:plotArea><c:plotVisOnly val="1"/></c:chart></c:chartSpace>"#,
        axis(1, "b", 2),
        axis(2, "l", 1)
    )
}
fn drawn_chart(number: usize) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="2540000" cy="1270000"/><wp:docPr id="{number}" name="Chart {number}"/><wp:cNvGraphicFramePr/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="{CHART}"><c:chart xmlns:c="{CHART}" xmlns:r="{REL}" r:id="rIdChart"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}
/// A Word file whose main part has a link `rIdChart`, and a chart part.
fn linked(body: &str, link: &str) -> Vec<u8> {
    let source = word(body);
    let rels = part(&source, "word/_rels/document.xml.rels");
    let types = part(&source, "[Content_Types].xml");
    with_parts(
        &source,
        &[
            (
                "word/_rels/document.xml.rels",
                rels.replace("</Relationships>", &format!("{link}</Relationships>")),
            ),
            (
                "[Content_Types].xml",
                types.replace("</Types>", r#"<Override PartName="/word/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/></Types>"#),
            ),
            ("word/charts/chart1.xml", chart_part()),
        ],
    )
}
fn chart_link() -> String {
    format!(r#"<Relationship Id="rIdChart" Type="{REL}/chart" Target="charts/chart1.xml"/>"#)
}
fn charted_word() -> Vec<u8> {
    let body = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">Before </w:t></w:r>{}<w:r><w:t xml:space="preserve"> after</w:t></w:r></w:p><w:p><w:r><w:t>Other</w:t></w:r></w:p>"#,
        drawn_chart(1)
    );
    linked(&body, &chart_link())
}
fn framed(link: &str) -> String {
    format!(
        r#"<text:p>Before <draw:frame xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" draw:name="Object1" text:anchor-type="as-char" svg:width="2in" svg:height="1in">{link}</draw:frame> after</text:p><text:p>Other</text:p>"#
    )
}
fn charted_odt(link: &str) -> Vec<u8> {
    let source = odt("", &framed(link));
    let manifest = part(&source, "META-INF/manifest.xml");
    let object = format!(
        r#"<office:document-content {ODT}><office:body><office:chart/></office:body></office:document-content>"#
    );
    with_parts(
        &source,
        &[
            (
                "META-INF/manifest.xml",
                manifest.replace("</manifest:manifest>", r#"<manifest:file-entry manifest:full-path="Object 1/" manifest:media-type="application/vnd.oasis.opendocument.chart"/><manifest:file-entry manifest:full-path="Object 1/content.xml" manifest:media-type="text/xml"/></manifest:manifest>"#),
            ),
            ("Object 1/content.xml", object),
        ],
    )
}
const OBJECT: &str =
    r#"<draw:object xlink:href="./Object 1" xlink:type="simple" xlink:show="embed"/>"#;

#[test]
fn an_undrawn_chart_goes_into_a_new_word_file_whole() {
    let mut source = charted_word();
    for round in 0..2 {
        let doc = alone(&source);
        assert!(doc.undrawn);
        let doc = typed(doc, 1);
        let found = assess_save(&doc, DocumentFormat::Word);
        assert_eq!(found.route, SaveRoute::Rebuild);
        assert_eq!((found.issues, found.preserved_objects), (vec![], 1));
        let saved = write_docx(&doc).unwrap();
        keep(&format!("chart-{round}"), &saved);
        assert_eq!(part(&saved, "word/charts/chart1.xml"), chart_part());
        let types = part(&saved, "[Content_Types].xml");
        assert!(types.contains("/word/charts/chart1.xml") && types.contains("drawingml.chart+xml"));
        let xml = part(&saved, "word/document.xml");
        let tree = roxmltree::Document::parse(&xml).unwrap();
        let chart = tree
            .descendants()
            .find(|n| n.has_tag_name((CHART, "chart")));
        let id = chart.unwrap().attribute((REL, "id")).unwrap();
        let rels = part(&saved, "word/_rels/document.xml.rels");
        let tree = roxmltree::Document::parse(&rels).unwrap();
        let link = tree.descendants().find(|n| n.attribute("Id") == Some(id));
        assert!(link
            .unwrap()
            .attribute("Target")
            .unwrap()
            .ends_with("charts/chart1.xml"));
        // It is where it was in the text.
        assert!(at(&xml, "Before ") < at(&xml, "<w:drawing"));
        assert!(at(&xml, "<w:drawing") < at(&xml, " after"));
        assert!(said(&xml, (W, "p"))[1].contains("Now "));
        source = saved
    }
}

#[test]
fn an_undrawn_object_goes_into_a_new_open_document_file_whole() {
    let mut source = charted_odt(OBJECT);
    let object = part(&source, "Object 1/content.xml");
    for _ in 0..2 {
        let doc = typed(alone(&source), 1);
        let found = assess_save(&doc, DocumentFormat::OpenDocument);
        assert_eq!(found.route, SaveRoute::Rebuild);
        assert_eq!((found.issues, found.preserved_objects), (vec![], 1));
        let saved = write_odt(&doc).unwrap();
        assert_eq!(part(&saved, "Object 1/content.xml"), object);
        let manifest = part(&saved, "META-INF/manifest.xml");
        for name in ["Object 1/", "Object 1/content.xml"] {
            let entry = format!(r#"manifest:full-path="{name}""#);
            assert_eq!(manifest.matches(&entry).count(), 1, "{manifest}");
        }
        assert!(manifest.contains("opendocument.chart"));
        let xml = part(&saved, "content.xml");
        assert_eq!(xml.matches("./Object 1").count(), 1, "{xml}");
        // The object is between the words it was between.
        let tree = roxmltree::Document::parse(&xml).unwrap();
        let object = tree
            .descendants()
            .find(|n| n.has_tag_name((DRAW, "object")))
            .unwrap();
        let p = object
            .ancestors()
            .find(|n| n.has_tag_name((TEXT, "p")))
            .unwrap();
        let place = object.range();
        assert_eq!(words_in(p, 0..place.start), "Before ", "{xml}");
        assert_eq!(words_in(p, place.end..xml.len()), " after", "{xml}");
        source = saved
    }
    // One flat file has no room for the parts of an object.
    let found = assess_save(&alone(&source), DocumentFormat::FlatOpenDocument);
    assert_eq!(found.issues, [SaveIssue::UndrawnObjects]);
}

#[test]
fn an_undrawn_object_never_goes_unsaid_into_another_format() {
    let word = parse(&charted_word()).unwrap();
    let odt = parse(&charted_odt(OBJECT)).unwrap();
    for (doc, format) in [
        (&word, DocumentFormat::OpenDocument),
        (&odt, DocumentFormat::Word),
    ] {
        let found = assess_save(doc, format);
        assert_eq!(found.route, SaveRoute::Convert);
        assert!(found.issues.contains(&SaveIssue::UndrawnObjects));
        assert_eq!(found.preserved_objects, 0);
        let written = if format == DocumentFormat::Word {
            write_docx(doc)
        } else {
            write_odt(doc)
        };
        assert_eq!(written.err(), found.refusal());
        assert!(found.refusal().is_some());
    }
}

#[test]
fn objects_that_run_or_lead_outside_are_refused() {
    let chart = |link: &str| linked(&format!("<w:p>{}</w:p>", drawn_chart(1)), link);
    let to = |kind: &str, target: &str, more: &str| {
        format!(r#"<Relationship Id="rIdChart" Type="{REL}/{kind}" Target="{target}"{more}/>"#)
    };
    let control = format!(
        r#"<w:p><w:r><w:object><w:control xmlns:r="{REL}" r:id="rIdChart"/></w:object></w:r></w:p>"#
    );
    let macros = with_parts(
        &chart(&chart_link()),
        &[
            (
                "word/charts/_rels/chart1.xml.rels",
                format!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/package" Target="../embeddings/book.xlsm"/></Relationships>"#
                ),
            ),
            ("word/embeddings/book.xlsm", "book".into()),
        ],
    );
    let many: String = (1..=257).map(drawn_chart).collect();
    let words = [
        chart(&to(
            "chart",
            "https://example.org/chart.xml",
            r#" TargetMode="External""#,
        )),
        chart(&to("chart", "../../../chart1.xml", "")),
        chart(&to("chart", "charts/missing.xml", "")),
        linked(&control, &to("control", "activeX/activeX1.xml", "")),
        macros,
        linked(&format!("<w:p>{many}</w:p>"), &chart_link()),
    ];
    let odts = [
        r#"<draw:object xlink:href="https://example.org/Object 1"/>"#,
        r#"<draw:object xlink:href="../../Object 1"/>"#,
        r#"<draw:object xlink:href="./Object 2"/>"#,
        r#"<draw:object-ole xlink:href="./Object 1"/>"#,
    ]
    .map(charted_odt);
    for (i, bytes) in words.iter().chain(&odts).enumerate() {
        let doc = alone(bytes);
        assert!(doc.undrawn, "{i}");
        for format in [DocumentFormat::Word, DocumentFormat::OpenDocument] {
            let found = assess_save(&doc, format);
            assert!(found.issues.contains(&SaveIssue::UndrawnObjects), "{i}");
            assert!(found.refusal().is_some(), "{i}");
        }
        assert!(write_docx(&doc).is_err(), "{i}");
        assert!(write_odt(&doc).is_err(), "{i}");
    }
}

#[test]
fn a_save_is_assessed_as_the_writers_do_it() {
    let source = charted_word();
    let mut doc = parse(&source).unwrap();
    let found = assess_save(&doc, DocumentFormat::Word);
    assert_eq!(found.route, SaveRoute::Patch);
    assert!(found.issues.is_empty());
    assert_eq!(found.refusal(), None);
    assert!(write_docx(&doc).unwrap() == source);
    let found = assess_save(&doc, DocumentFormat::RichText);
    assert_eq!(found.route, SaveRoute::Convert);
    assert!(found.rtf_losses.contains(&RtfLoss::Drawings));
    assert_eq!(found.refusal(), None);
    doc.truncated = true;
    for format in [DocumentFormat::Word, DocumentFormat::OpenDocument] {
        assert_eq!(assess_save(&doc, format).issues[0], SaveIssue::Truncated);
    }
    let odt = parse(&reviewed_odt()).unwrap();
    let found = assess_save(&odt, DocumentFormat::OpenDocument);
    assert_eq!(found.route, SaveRoute::Patch);
    assert!(found.rtf_losses.is_empty());
}

#[test]
fn a_change_without_a_date_is_still_valid_open_document_text() {
    let body = r#"<w:p><w:r><w:t>Start </w:t></w:r><w:ins w:id="1" w:author="Mona"><w:r><w:t>new</w:t></w:r></w:ins><w:del w:id="2" w:author="Mona"><w:r><w:delText>old</w:delText></w:r></w:del></w:p>"#;
    let saved = write_odt(&parse(&word(body)).unwrap()).unwrap();
    let xml = part(&saved, "content.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let regions: Vec<_> = tree
        .descendants()
        .filter(|n| n.has_tag_name((TEXT, "changed-region")))
        .collect();
    assert_eq!(regions.len(), 2);
    for region in regions {
        let id = region.attribute(("http://www.w3.org/XML/1998/namespace", "id"));
        assert_eq!(id, region.attribute((TEXT, "id")));
        assert!(id.unwrap().starts_with(|c: char| c.is_ascii_alphabetic()));
        let info = region
            .descendants()
            .find(|n| n.has_tag_name((OFFICE, "change-info")))
            .unwrap();
        let names: Vec<_> = info.children().map(|n| n.tag_name().name()).collect();
        assert_eq!(names, ["creator", "date"]);
        let date = info.children().find(|n| n.has_tag_name((DC, "date")));
        assert_eq!(date.unwrap().text(), Some("1970-01-01T00:00:00"));
    }
}

#[test]
fn a_deleted_paragraph_end_survives_a_second_new_file() {
    let first = write_odt(&parse(&reviewed_word()).unwrap()).unwrap();
    let doc = alone(&first);
    assert!(!doc.unsupported_revisions);
    let second = write_odt(&doc).unwrap();
    let mut edit = EditSession::open(&second).unwrap();
    assert_eq!(edit.block_count(), 2);
    edit.decide_changes(None, false).unwrap();
    assert_eq!(edit.block_count(), 3);
    assert_eq!(edit.paragraph_text(0).unwrap(), "Keep old  text");
    assert_eq!(edit.paragraph_text(1).unwrap(), "strong");
    let word = write_docx(&doc).unwrap();
    keep("deleted-mark", &word);
    let xml = part(&word, "word/document.xml");
    assert!(xml.contains("<w:rPr><w:del "), "{xml}");
    let told = |bytes: &[u8]| -> Vec<_> {
        let edit = EditSession::open(bytes).unwrap();
        let entries = Review::new(edit.document(), View::All).entries;
        entries
            .iter()
            .map(|e| (e.info.kind, e.info.author.clone(), e.sample.clone()))
            .collect()
    };
    assert_eq!(told(&word), told(&reviewed_word()));
}

#[test]
fn much_commented_text_shares_its_comments() {
    let mark = |kind: &str, id: usize| format!(r#"<w:commentRange{kind} w:id="{id}"/>"#);
    let all = |kind: &str, count: usize| -> String { (0..count).map(|i| mark(kind, i)).collect() };
    let text = "<w:r><w:t>x</w:t></w:r>";
    let body = format!(
        "<w:p>{}{}{}</w:p>",
        all("Start", 1_500),
        text.repeat(1_000),
        all("End", 1_500)
    );
    let doc = parse(&word(&body)).unwrap();
    assert!(!doc.truncated);
    let runs = runs(&doc);
    assert_eq!(runs.len(), 1_000);
    let ids = |r: &Run| r.format.commented.as_ref().unwrap().ids.clone();
    assert_eq!(ids(runs[0]).len(), 1_500);
    for pair in runs.windows(2) {
        assert!(Arc::ptr_eq(&ids(pair[0]), &ids(pair[1])));
    }
    // One comment ends after each piece of text, so nothing can be shared.
    let ends: String = (0..4_000)
        .map(|i| format!("{text}{}", mark("End", i)))
        .collect();
    let body = format!("<w:p>{}{ends}</w:p>", all("Start", 4_000));
    assert!(parse(&word(&body)).unwrap().truncated);
}

/// The marks of the notes in OpenDocument text, with the ones it says itself.
fn citations(bytes: &[u8]) -> Vec<String> {
    said(&part(bytes, "content.xml"), (TEXT, "note-citation"))
}

#[test]
fn the_marks_of_notes_stay_what_the_author_chose() {
    let note = |class: &str, mark: &str, words: &str| {
        format!(
            r#"<text:note text:id="{class}1" text:note-class="{class}"><text:note-citation{mark}</text:note-citation><text:note-body><text:p>{words}</text:p></text:note-body></text:note>"#
        )
    };
    let body = format!(
        "<text:p>One{} two{} three</text:p>",
        note("footnote", r#" text:label="*">*"#, "Star"),
        note("endnote", ">i", "Letter")
    );
    let doc = alone(&odt("", &body));
    let saved = write_odt(&doc).unwrap();
    assert_eq!(citations(&saved), ["*", "i"]);
    assert!(part(&saved, "content.xml").contains(r#"text:label="*""#));
    let word = write_docx(&doc).unwrap();
    keep("note-marks", &word);
    let xml = part(&word, "word/document.xml");
    assert_eq!(xml.matches(r#"w:customMarkFollows="1""#).count(), 2);
    assert_eq!(said(&xml, (W, "p"))[0], "One* twoi three");
    assert_eq!(citations(&write_odt(&alone(&word)).unwrap()), ["*", "i"]);
}

#[test]
fn a_custom_mark_of_word_stays_in_both_formats() {
    let body = r#"<w:p><w:r><w:t>Marked</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:customMarkFollows="1" w:id="2"/><w:t>†</w:t></w:r><w:r><w:t xml:space="preserve"> text</w:t></w:r></w:p>"#;
    let source = word(body);
    let notes = part(&source, "word/footnotes.xml").replace("<w:footnoteRef/>", "<w:t>†</w:t>");
    let doc = alone(&with_parts(&source, &[("word/footnotes.xml", notes)]));
    let saved = write_docx(&doc).unwrap();
    keep("dagger", &saved);
    let xml = part(&saved, "word/document.xml");
    assert!(xml.contains(r#"w:customMarkFollows="1""#), "{xml}");
    assert_eq!(said(&xml, (W, "p"))[0], "Marked† text");
    let notes = said(&part(&saved, "word/footnotes.xml"), (W, "footnote"));
    assert_eq!(notes[2], "† Foot text");
    let saved = write_odt(&doc).unwrap();
    assert_eq!(citations(&saved), ["†"]);
    let words = said(&part(&saved, "content.xml"), (TEXT, "note-body"));
    assert!(!words[0].contains('†') && words[0].contains("Foot"));
    let again = write_docx(&alone(&saved)).unwrap();
    keep("dagger-again", &again);
    assert_eq!(part(&again, "word/document.xml").matches('†').count(), 1);
    assert_eq!(part(&again, "word/footnotes.xml").matches('†').count(), 1);
}

#[test]
fn one_change_on_many_runs_stays_one_change() {
    let body = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">A </w:t></w:r><w:ins w:id="2" {WHO}><w:r><w:t xml:space="preserve">one </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>two</w:t></w:r></w:ins><w:del w:id="3" {WHO}><w:r><w:delText>three</w:delText></w:r><w:r><w:rPr><w:i/></w:rPr><w:delText>four</w:delText></w:r></w:del></w:p>"#
    );
    let doc = alone(&word(&body));
    let saved = write_docx(&doc).unwrap();
    keep("grouped", &saved);
    let xml = part(&saved, "word/document.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    for tag in ["ins", "del"] {
        let all: Vec<_> = tree
            .descendants()
            .filter(|n| n.has_tag_name((W, tag)))
            .collect();
        assert_eq!(all.len(), 1, "{xml}");
        let runs = all[0].children().filter(|n| n.has_tag_name((W, "r")));
        assert_eq!(runs.count(), 2, "{xml}");
    }
    let expected = [Kind::Insertion, Kind::Deletion];
    assert_eq!(kinds(&EditSession::open(&saved).unwrap()), expected);
    let saved = write_odt(&doc).unwrap();
    let xml = part(&saved, "content.xml");
    assert_eq!(xml.matches("<text:changed-region ").count(), 2, "{xml}");
    assert_eq!(xml.matches("<text:change-start ").count(), 1);
    assert_eq!(xml.matches("<text:change-end ").count(), 1);
    assert_eq!(xml.matches("<text:change ").count(), 1);
    let mut edit = EditSession::open(&saved).unwrap();
    assert_eq!(kinds(&edit), expected);
    edit.decide_changes(None, false).unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "A threefour");
}

#[test]
fn moved_text_is_kept_in_its_file_and_refused_in_a_new_one() {
    let body = format!(
        r#"<w:p><w:moveFromRangeStart w:id="1" w:name="move1" {WHO}/><w:moveFrom w:id="2" {WHO}><w:r><w:t>moved</w:t></w:r></w:moveFrom><w:moveFromRangeEnd w:id="1"/></w:p><w:p><w:moveToRangeStart w:id="3" w:name="move1" {WHO}/><w:moveTo w:id="4" {WHO}><w:r><w:t>moved</w:t></w:r></w:moveTo><w:moveToRangeEnd w:id="3"/></w:p>"#
    );
    let source = word(&body);
    let mut doc = parse(&source).unwrap();
    assert!(write_docx(&doc).unwrap() == source);
    assert!(write_odt(&doc).unwrap_err().contains("tracked changes"));
    doc.origin = None;
    assert_eq!(write_docx(&doc), Err(REVISION_SAVE_ERROR));
    let found = assess_save(&doc, DocumentFormat::Word);
    assert_eq!(found.issues, [SaveIssue::TrackedChanges]);
}

#[test]
fn the_paragraphs_of_a_comment_stay_apart() {
    let doc = alone(&reviewed_odt());
    let check = |bytes: &[u8]| {
        let xml = part(bytes, "content.xml");
        let tree = roxmltree::Document::parse(&xml).unwrap();
        let comment = tree
            .descendants()
            .find(|n| n.has_tag_name((OFFICE, "annotation")))
            .unwrap();
        let words = comment.children().filter(|n| n.has_tag_name((TEXT, "p")));
        assert_eq!(words.count(), 2, "{xml}");
    };
    check(&write_odt(&doc).unwrap());
    let word = write_docx(&doc).unwrap();
    keep("comment-paragraphs", &word);
    let xml = part(&word, "word/comments.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let comment = tree.root_element().first_element_child().unwrap();
    let named: Vec<_> = comment
        .children()
        .filter(|n| n.has_tag_name((W, "p")))
        .map(|p| p.has_attribute((W14, "paraId")))
        .collect();
    assert_eq!(named, [false, true], "{xml}");
    check(&write_odt(&alone(&word)).unwrap());
}

#[test]
fn a_comment_that_is_not_there_is_refused_in_both_formats() {
    let run = Run {
        text: "Annotated".into(),
        format: Format {
            change: Some(Change::Comment),
            ..Default::default()
        },
        picture: None,
    };
    let doc = Document {
        blocks: vec![Block::Paragraph(Box::new(Paragraph {
            format: Format::default(),
            runs: vec![run],
        }))],
        ..Default::default()
    };
    for (format, saved) in [
        (DocumentFormat::Word, write_docx(&doc)),
        (DocumentFormat::OpenDocument, write_odt(&doc)),
    ] {
        assert!(saved.unwrap_err().contains("comment"));
        let found = assess_save(&doc, format);
        assert_eq!(found.issues, [SaveIssue::CommentsAndNotes]);
    }
}

#[test]
fn a_comment_can_go_over_the_items_of_a_list() {
    let source = odt(
        "",
        r#"<text:p>Before <office:annotation office:name="n1"><dc:creator>Omar</dc:creator><dc:date>2026-03-04T05:06:07</dc:date><text:p>all of it</text:p></office:annotation>from here</text:p><text:list text:style-name="L1"><text:list-item><text:p>first</text:p></text:list-item><text:list-item><text:p>second</text:p></text:list-item></text:list><text:p>to here<office:annotation-end office:name="n1"/> after</text:p>"#,
    );
    let content = part(&source, "content.xml").replace(
        "</office:automatic-styles>",
        r#"<text:list-style style:name="L1"><text:list-level-style-number text:level="1" style:num-format="1" style:num-suffix="."/></text:list-style></office:automatic-styles>"#,
    );
    let doc = alone(&with_parts(&source, &[("content.xml", content)]));
    assert!(runs(&doc).iter().any(|r| r.format.generated_marker));
    let word = write_docx(&doc).unwrap();
    keep("comment-on-list", &word);
    let xml = part(&word, "word/document.xml");
    assert!(at(&xml, "<w:commentRangeStart ") < at(&xml, "first"));
    assert!(at(&xml, "second") < at(&xml, "<w:commentRangeEnd "));
    let saved = write_odt(&doc).unwrap();
    let xml = part(&saved, "content.xml");
    assert!(at(&xml, "<office:annotation ") < at(&xml, "first"));
    assert!(at(&xml, "second") < at(&xml, "<office:annotation-end "));
}

#[test]
fn a_mixed_arabic_and_english_text_keeps_all_of_its_review() {
    let rtl = "<w:pPr><w:bidi/></w:pPr>";
    let run = |text: &str| {
        format!(r#"<w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let body = format!(
        r#"<w:p>{rtl}{}<w:ins w:id="1" {WHO}>{}<w:r><w:t>report</w:t></w:r></w:ins><w:del w:id="2" {WHO}><w:r><w:rPr><w:rtl/></w:rPr><w:delText>قديم</w:delText></w:r></w:del></w:p><w:p>{rtl}<w:commentRangeStart w:id="4"/>{}<w:commentRangeEnd w:id="4"/><w:r><w:commentReference w:id="4"/></w:r><w:r><w:rPr><w:b/><w:rPrChange w:id="3" {WHO}><w:rPr/></w:rPrChange></w:rPr><w:t>English</w:t></w:r><w:r><w:commentReference w:id="7"/></w:r>{}<w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:t xml:space="preserve"> end</w:t></w:r><w:r><w:endnoteReference w:customMarkFollows="1" w:id="2"/><w:t>※</w:t></w:r></w:p>"#,
        run("مرحبا "),
        run("جديد "),
        run("عبارة"),
        run("حاشية")
    );
    let check = |bytes: &[u8]| {
        let edit = EditSession::open(bytes).unwrap();
        assert_eq!(
            kinds(&edit),
            [Kind::Insertion, Kind::Deletion, Kind::Formatting]
        );
        let doc = edit.document();
        assert_eq!(edit.comments().unwrap().len(), 2);
        assert_eq!((doc.footnotes.len(), doc.endnotes.len()), (1, 1));
        for block in &doc.blocks {
            let Block::Paragraph(p) = block else { panic!() };
            assert_eq!(p.format.bidi, Some(true));
        }
        let text = edit.full_text();
        for words in ["مرحبا ", "جديد ", "report", "عبارة", "English", "حاشية"] {
            assert!(text.contains(words), "{words} is not in {text}");
        }
    };
    let doc = alone(&word(&body));
    let first = write_docx(&doc).unwrap();
    keep("mixed", &first);
    check(&first);
    assert!(part(&first, "word/document.xml").contains('※'));
    let odt = write_odt(&parse(&first).unwrap()).unwrap();
    check(&odt);
    assert!(citations(&odt).contains(&"※".to_owned()));
    let back = write_docx(&parse(&odt).unwrap()).unwrap();
    keep("mixed-back", &back);
    check(&back);
    assert!(part(&back, "word/document.xml").contains('※'));
}

/// The names in a package, which are all different.
fn names(bytes: &[u8]) -> Vec<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let all: Vec<String> = (0..zip.len())
        .map(|i| {
            let file = zip.by_index(i).unwrap();
            file.name().unwrap().into_owned()
        })
        .collect();
    let mut different: Vec<_> = all.iter().map(|n| n.to_ascii_lowercase()).collect();
    different.sort();
    different.dedup();
    assert_eq!(different.len(), all.len(), "{all:?}");
    all
}
const NAMES: &str = r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const SHARED: &str = "Pictures/shared.svg";
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;

fn frame(inner: &str) -> String {
    format!(
        r#"<draw:frame {NAMES} text:anchor-type="as-char" svg:width="2in" svg:height="1in">{inner}</draw:frame>"#
    )
}
/// OpenDocument text with these files in its package. A folder has a type only.
fn packed_odt(body: &str, files: &[(&str, &str, String)]) -> Vec<u8> {
    let source = odt("", body);
    let entries: String = files
        .iter()
        .map(|(name, mime, _)| {
            format!(
                r#"<manifest:file-entry manifest:full-path="{name}" manifest:media-type="{mime}"/>"#
            )
        })
        .collect();
    let manifest = part(&source, "META-INF/manifest.xml").replace(
        "</manifest:manifest>",
        &format!("{entries}</manifest:manifest>"),
    );
    let mut parts = vec![("META-INF/manifest.xml", manifest)];
    let real = files.iter().filter(|(name, ..)| !name.ends_with('/'));
    parts.extend(real.map(|(name, _, text)| (*name, text.clone())));
    with_parts(&source, &parts)
}
fn chart_object(inner: &str) -> String {
    format!(
        r#"<office:document-content {ODT} {NAMES}><office:scripts/><office:body><office:chart>{inner}</office:chart></office:body></office:document-content>"#
    )
}
/// What each frame has: the link of its object, and the one of its picture.
fn frames(bytes: &[u8]) -> Vec<(Option<String>, Option<String>)> {
    let xml = part(bytes, "content.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let all = tree
        .descendants()
        .filter(|n| n.has_tag_name((DRAW, "frame")));
    all.map(|n| {
        let link = |name: &str| {
            let own = n.children().find(|c| c.has_tag_name((DRAW, name)))?;
            own.attribute((XLINK, "href")).map(str::to_owned)
        };
        (link("object"), link("image"))
    })
    .collect()
}

#[test]
fn an_edit_that_needs_a_new_open_document_file_is_assessed_as_one() {
    let bytes = charted_odt(r#"<draw:object-ole xlink:href="./Object 1"/>"#);
    let doc = parse(&bytes).unwrap();
    assert!(doc.odt_origin.is_some() && doc.undrawn);
    let found = assess_save(&doc, DocumentFormat::OpenDocument);
    assert_eq!(found.route, SaveRoute::Patch);
    assert_eq!((found.issues.as_slice(), found.refusal()), (&[][..], None));
    assert!(write_odt(&doc).is_ok());
    no_flat_file(&doc);

    // Words that change still fit the file. A new paragraph does not.
    let mut edit = EditSession::from_document(doc);
    edit.set_tracking(false).unwrap();
    edit.insert_text(DocPos::new(1, 0), "Now ", None, false)
        .unwrap();
    let found = assess_save(edit.document(), DocumentFormat::OpenDocument);
    assert_eq!((found.route, found.refusal()), (SaveRoute::Patch, None));
    assert!(write_odt(edit.document()).is_ok());
    edit.split_paragraph(DocPos::new(1, 3)).unwrap();
    let doc = edit.document();
    assert!(doc.odt_origin.is_some());
    let found = assess_save(doc, DocumentFormat::OpenDocument);
    assert_eq!(found.route, SaveRoute::Rebuild);
    assert!(found.issues.contains(&SaveIssue::UndrawnObjects));
    assert!(found.refusal().is_some());
    assert_eq!(found.refusal(), write_odt(doc).err());
    no_flat_file(doc);
}

/// One flat file has no room for the object of this document, and both the
/// assessment and the writer say so.
fn no_flat_file(doc: &Document) {
    let flat = assess_save(doc, DocumentFormat::FlatOpenDocument);
    assert_ne!(flat.route, SaveRoute::Patch);
    assert_eq!(flat.issues, [SaveIssue::UndrawnObjects]);
    let reason = "an object cannot be saved into this file yet";
    assert_eq!(flat.refusal(), Some(reason));
    assert_eq!(flat.refusal(), write_fodt(doc).err());
}
/// The document after an edit that its file cannot be patched with.
fn parted(doc: Document, block: usize) -> Document {
    let mut edit = EditSession::from_document(doc);
    edit.set_tracking(false).unwrap();
    edit.split_paragraph(DocPos::new(block, 3)).unwrap();
    edit.document().clone()
}

#[test]
fn a_flat_file_is_assessed_as_it_is_written() {
    for link in [OBJECT, r#"<draw:object-ole xlink:href="./Object 1"/>"#] {
        let doc = parse(&charted_odt(link)).unwrap();
        assert!(doc.odt_origin.is_some());
        no_flat_file(&doc);
        let doc = parted(doc, 1);
        let found = assess_save(&doc, DocumentFormat::OpenDocument);
        assert_eq!(found.route, SaveRoute::Rebuild);
        no_flat_file(&doc);
    }
    // A formula and a picture do have a place in one.
    let formula = r#"<draw:object><math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math></draw:object>"#;
    let picture = format!(r#"<draw:image xlink:href="{SHARED}"/>"#);
    for inner in [formula, &picture] {
        let body = format!(
            "<text:p>Before {}</text:p><text:p>Other</text:p>",
            frame(inner)
        );
        let source = packed_odt(&body, &[(SHARED, "image/svg+xml", SVG.into())]);
        let doc = parse(&source).unwrap();
        assert!(doc.odt_origin.is_some() && !doc.undrawn);
        for doc in [doc.clone(), parted(doc, 1)] {
            let flat = assess_save(&doc, DocumentFormat::FlatOpenDocument);
            assert_eq!((flat.issues.as_slice(), flat.refusal()), (&[][..], None));
            assert!(write_fodt(&doc).is_ok(), "{inner}");
        }
    }
}

#[test]
fn a_deletion_that_open_document_text_cannot_have_is_assessed() {
    let words = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let deleted = |inner: &str| format!(r#"<w:del w:id="9" {WHO}>{inner}</w:del>"#);
    let whole = |inner: &str| format!("<w:p>{}{inner}{}</w:p>", words("Some "), words(" text"));
    // A paragraph whose end is deleted.
    let end = format!(
        r#"<w:p><w:pPr><w:rPr><w:del w:id="9" {WHO}/></w:rPr></w:pPr>{}</w:p>"#,
        words("One ")
    );
    let level = r#"<w:pPr><w:outlineLvl w:val="0"/></w:pPr>"#;
    let picture = r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="127000" cy="127000"/><wp:docPr id="1" name="Picture"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:embed="rIdPicture"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let link =
        format!(r#"<Relationship Id="rIdPicture" Type="{REL}/image" Target="media/image1.svg"/>"#);
    let read = |body: &str| {
        let source = linked(body, &link);
        alone(&with_parts(
            &source,
            &[("word/media/image1.svg", SVG.into())],
        ))
    };
    let gone = |doc: &Document, what: fn(&Run) -> bool| {
        let deleted = |r: &&Run| r.format.change == Some(Change::Deletion);
        runs(doc).into_iter().filter(deleted).any(what)
    };
    let note = read(&whole(&deleted(
        r#"<w:r><w:footnoteReference w:id="2"/></w:r>"#,
    )));
    assert!(gone(&note, |r| r.format.note.is_some()));
    let picture = read(&whole(&deleted(picture)));
    assert!(gone(&picture, |r| r.picture.is_some()));
    let field = read(&whole(&format!(
        r#"<w:fldSimple w:instr=" PAGE ">{}</w:fldSimple>"#,
        deleted("<w:r><w:delText>1</w:delText></w:r>")
    )));
    assert!(gone(&field, |r| r.format.field.is_some()));
    let heading = read(&format!("{end}<w:p>{level}{}</w:p>", words("Two")));
    let table = read(&format!(
        r#"{end}<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p>{}</w:p></w:tc></w:tr></w:tbl>{}"#,
        words("Cell"),
        whole("")
    ));
    for (name, doc) in [
        ("note", note),
        ("picture", picture),
        ("field", field),
        ("heading", heading),
        ("table", table),
    ] {
        let found = assess_save(&doc, DocumentFormat::OpenDocument);
        assert!(found.issues.contains(&SaveIssue::TrackedChanges), "{name}");
        assert!(found.refusal().is_some(), "{name}");
        assert_eq!(found.refusal(), write_odt(&doc).err(), "{name}");
    }
    // Words, and the end between two plain paragraphs, can go.
    for body in [
        whole(&deleted("<w:r><w:delText>old</w:delText></w:r>")),
        format!("{end}{}", whole("")),
        end,
    ] {
        let doc = read(&body);
        let found = assess_save(&doc, DocumentFormat::OpenDocument);
        assert_eq!((found.issues.as_slice(), found.refusal()), (&[][..], None));
        assert!(write_odt(&doc).is_ok(), "{body}");
    }
}

#[test]
fn objects_with_the_same_preview_as_a_picture_stay_apart() {
    let image = format!(r#"<draw:image xlink:href="{SHARED}"/>"#);
    let object = |n: u8| {
        let link = format!(r#"<draw:object xlink:href="./Object {n}"/>"#);
        frame(&(link + &image))
    };
    let body = format!(
        "<text:p>Picture {}</text:p><text:p>First {}</text:p><text:p>Second {}</text:p>",
        frame(&image),
        object(1),
        object(2)
    );
    let kind = "application/vnd.oasis.opendocument.chart";
    let mut source = packed_odt(
        &body,
        &[
            (SHARED, "image/svg+xml", SVG.into()),
            ("Object 1/", kind, String::new()),
            ("Object 1/content.xml", "text/xml", chart_object("")),
            ("Object 2/", kind, String::new()),
            ("Object 2/content.xml", "text/xml", chart_object("")),
        ],
    );
    let links = |bytes: &[u8]| -> Vec<_> { frames(bytes).into_iter().map(|f| f.0).collect() };
    let (one, two) = (Some("./Object 1".to_owned()), Some("./Object 2".to_owned()));
    for _ in 0..2 {
        let doc = alone(&source);
        let found = assess_save(&doc, DocumentFormat::OpenDocument);
        assert_eq!((found.issues, found.preserved_objects), (vec![], 2));
        let saved = write_odt(&doc).unwrap();
        let xml = part(&saved, "content.xml");
        assert_eq!(xml.matches("./Object 1").count(), 1, "{xml}");
        assert_eq!(xml.matches("./Object 2").count(), 1, "{xml}");
        assert_eq!(links(&saved), [None, one.clone(), two.clone()], "{xml}");
        for (_, picture) in frames(&saved) {
            assert_eq!(part(&saved, &picture.unwrap()), SVG);
        }
        source = saved
    }
    // The user takes one of the objects out. The others stay where they are.
    for (gone, left) in [(1, two), (2, one)] {
        let mut doc = alone(&source);
        doc.track_changes = false;
        let mut edit = EditSession::from_document(doc);
        let at = edit.paragraph_text(gone).unwrap().find('\u{fffc}').unwrap();
        edit.remove_picture((gone, None), at).unwrap();
        let found = assess_save(edit.document(), DocumentFormat::OpenDocument);
        assert_eq!((found.issues, found.preserved_objects), (vec![], 1));
        let saved = write_odt(edit.document()).unwrap();
        assert_eq!(links(&saved), [None, left]);
        let object = format!("Object {gone}/content.xml");
        assert!(!names(&saved).contains(&object));
    }
}

#[test]
fn a_change_of_a_paragraph_in_a_note_or_comment_is_never_lost() {
    let source = word(
        r#"<w:p><w:r><w:t>Text</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:endnoteReference w:id="2"/></w:r><w:commentRangeStart w:id="4"/><w:r><w:t>marked</w:t></w:r><w:commentRangeEnd w:id="4"/><w:r><w:commentReference w:id="4"/></w:r></w:p>"#,
    );
    let two = |change: &str, id: &str| {
        format!(
            r#"<w:p><w:pPr>{change}</w:pPr><w:r><w:t>One</w:t></w:r></w:p><w:p{id}><w:r><w:t>Two</w:t></w:r></w:p>"#
        )
    };
    let note = |kind: &str, change: &str| {
        let words = two(change, "");
        format!(
            r#"<w:{kind}s xmlns:w="{W}"><w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}><w:{kind} w:id="2">{words}</w:{kind}></w:{kind}s>"#
        )
    };
    let comment = |change: &str| {
        let old = r#"<w:p w14:paraId="00000011"><w:r><w:t>look here</w:t></w:r></w:p>"#;
        let xml = part(&source, "word/comments.xml");
        assert!(xml.contains(old));
        xml.replace(old, &two(change, r#" w14:paraId="00000011""#))
    };
    let added = format!(r#"<w:rPr><w:ins w:id="1" {WHO}/></w:rPr>"#);
    let deleted = format!(r#"<w:rPr><w:del w:id="2" {WHO}/></w:rPr>"#);
    let look =
        format!(r#"<w:jc w:val="center"/><w:pPrChange w:id="3" {WHO}><w:pPr/></w:pPrChange>"#);
    for (i, change) in [added, deleted, look].iter().enumerate() {
        for (name, xml) in [
            ("footnotes", note("footnote", change)),
            ("endnotes", note("endnote", change)),
            ("comments", comment(change)),
        ] {
            let path = format!("word/{name}.xml");
            let bytes = with_parts(&source, &[(path.as_str(), xml)]);
            let doc = alone(&bytes);
            let found = assess_save(&doc, DocumentFormat::OpenDocument);
            assert!(
                found.issues.contains(&SaveIssue::TrackedChanges),
                "{name} {i}"
            );
            assert!(found.refusal().is_some(), "{name} {i}");
            assert_eq!(found.refusal(), write_odt(&doc).err(), "{name} {i}");
            // A Word file has a place for it, new or not.
            for doc in [&parse(&bytes).unwrap(), &doc] {
                assert_eq!(assess_save(doc, DocumentFormat::Word).refusal(), None);
                assert!(write_docx(doc).is_ok(), "{name} {i}");
            }
            keep(&format!("aside-{name}-{i}"), &write_docx(&doc).unwrap());
        }
    }
}

#[test]
fn a_picture_beside_a_deleted_object_stays() {
    let image = format!(r#"<draw:image xlink:href="{SHARED}"/>"#);
    let object = format!(r#"<draw:object xlink:href="./Object 1"/>{image}"#);
    let body = format!(
        "<text:p>Both {} and {}</text:p>",
        frame(&image),
        frame(&object)
    );
    let source = packed_odt(
        &body,
        &[
            (SHARED, "image/svg+xml", SVG.into()),
            (
                "Object 1/",
                "application/vnd.oasis.opendocument.chart",
                String::new(),
            ),
            ("Object 1/content.xml", "text/xml", chart_object("")),
        ],
    );
    let mut own = parse(&source).unwrap();
    own.track_changes = false;
    let mut new = alone(&source);
    new.track_changes = false;
    for doc in [new, own] {
        let mut edit = EditSession::from_document(doc);
        let at = edit.paragraph_text(0).unwrap().rfind('\u{fffc}').unwrap();
        edit.remove_picture((0, None), at).unwrap();
        let found = assess_save(edit.document(), DocumentFormat::OpenDocument);
        assert_eq!((found.issues, found.preserved_objects), (vec![], 0));
        let saved = write_odt(edit.document()).unwrap();
        let all = frames(&saved);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].0, None);
        // It has the same bytes as the preview, which must not go with it.
        assert_eq!(part(&saved, all[0].1.as_ref().unwrap()), SVG);
        assert!(!names(&saved).iter().any(|n| n.starts_with("Object 1/")));
    }
}

#[test]
fn a_deleted_object_leaves_nothing_in_the_package() {
    let kind = "application/vnd.oasis.opendocument.chart";
    let object = |n: u8| {
        frame(&format!(
            r#"<draw:object xlink:href="./Object {n}"/><draw:image xlink:href="Pictures/preview{n}.svg"/>"#
        ))
    };
    let body = format!(
        "<text:p>First {}</text:p><text:p>Second {}</text:p><text:p>Other</text:p>",
        object(1),
        object(2)
    );
    // Both use one picture, and each has one of its own.
    let fill = |name: &str| format!(r#"<draw:fill-image xlink:href="../Pictures/{name}.svg"/>"#);
    let chart = |own: &str| chart_object(&(fill("both") + &fill(own)));
    let source = packed_odt(
        &body,
        &[
            ("Pictures/preview1.svg", "image/svg+xml", SVG.into()),
            ("Pictures/preview2.svg", "image/svg+xml", SVG.into()),
            ("Pictures/both.svg", "image/svg+xml", SVG.into()),
            ("Pictures/one.svg", "image/svg+xml", SVG.into()),
            ("Pictures/two.svg", "image/svg+xml", SVG.into()),
            ("Object 1/", kind, String::new()),
            ("Object 1/content.xml", "text/xml", chart("one")),
            ("Object 2/", kind, String::new()),
            ("Object 2/content.xml", "text/xml", chart("two")),
        ],
    );
    let mut edit = EditSession::from_document(parse(&source).unwrap());
    edit.set_tracking(false).unwrap();
    let at = edit.paragraph_text(0).unwrap().find('\u{fffc}').unwrap();
    edit.remove_picture((0, None), at).unwrap();
    edit.split_paragraph(DocPos::new(2, 3)).unwrap();
    let doc = edit.document();
    assert!(doc.odt_origin.is_some());
    let found = assess_save(doc, DocumentFormat::OpenDocument);
    assert_eq!(found.route, SaveRoute::Rebuild);
    assert_eq!((found.issues, found.preserved_objects), (vec![], 1));
    let saved = write_odt(doc).unwrap();
    let all = names(&saved);
    let manifest = part(&saved, "META-INF/manifest.xml");
    let listed = |name: &str| {
        let entry = format!(r#"manifest:full-path="{name}""#);
        manifest.matches(&entry).count()
    };
    assert!(!all.iter().any(|n| n.starts_with("Object 1/")), "{all:?}");
    for name in ["Object 1/", "Object 1/content.xml"] {
        assert_eq!(listed(name), 0, "{manifest}");
    }
    for name in ["Pictures/preview1.svg", "Pictures/one.svg"] {
        assert!(!all.iter().any(|n| n == name), "{all:?}");
        assert_eq!(listed(name), 0, "{manifest}");
    }
    assert_eq!(listed("Object 2/"), 1, "{manifest}");
    assert_eq!(part(&saved, "Object 2/content.xml"), chart("two"));
    for name in [
        "Object 2/content.xml",
        "Pictures/preview2.svg",
        "Pictures/both.svg",
        "Pictures/two.svg",
    ] {
        assert!(all.iter().any(|n| n == name), "{all:?}");
        assert_eq!(listed(name), 1, "{manifest}");
    }
    assert_eq!(frames(&saved).len(), 1);
}

#[test]
fn an_object_that_a_style_still_uses_keeps_its_pictures() {
    let kind = "application/vnd.oasis.opendocument.chart";
    let preview = "Pictures/preview.svg";
    let body = format!(
        "<text:p>First {}</text:p><text:p>Other</text:p>",
        frame(&format!(
            r#"<draw:object xlink:href="./Object 1"/><draw:image xlink:href="{preview}"/>"#
        ))
    );
    let chart = chart_object(r#"<draw:fill-image xlink:href="../Pictures/bg.png"/>"#);
    let source = packed_odt(
        &body,
        &[
            (preview, "image/svg+xml", SVG.into()),
            ("Pictures/bg.png", "image/png", "<picture/>".into()),
            ("Object 1/", kind, String::new()),
            ("Object 1/content.xml", "text/xml", chart.clone()),
        ],
    );
    // Only the object itself says that it needs the other picture.
    let styles = format!(
        r#"<office:document-styles {ODT} {NAMES}><office:styles><style:style style:name="Kept" style:family="graphic"><draw:object xlink:href="./Object 1"/></style:style></office:styles></office:document-styles>"#
    );
    let source = with_parts(&source, &[("styles.xml", styles)]);
    let mut edit = EditSession::from_document(parse(&source).unwrap());
    edit.set_tracking(false).unwrap();
    let at = edit.paragraph_text(0).unwrap().find('\u{fffc}').unwrap();
    edit.remove_picture((0, None), at).unwrap();
    edit.split_paragraph(DocPos::new(1, 3)).unwrap();
    let doc = edit.document();
    assert!(doc.odt_origin.is_some());
    let found = assess_save(doc, DocumentFormat::OpenDocument);
    assert_eq!(found.route, SaveRoute::Rebuild);
    assert_eq!((found.issues, found.preserved_objects), (vec![], 0));
    let saved = write_odt(doc).unwrap();
    assert!(part(&saved, "styles.xml").contains("./Object 1"));
    assert_eq!(part(&saved, "Object 1/content.xml"), chart);
    let all = names(&saved);
    let manifest = part(&saved, "META-INF/manifest.xml");
    for (name, count) in [
        ("Object 1/content.xml", 1),
        ("Pictures/bg.png", 1),
        (preview, 0),
    ] {
        assert_eq!(all.iter().filter(|n| *n == name).count(), count, "{all:?}");
        let entry = format!(r#"manifest:full-path="{name}""#);
        assert_eq!(manifest.matches(&entry).count(), count, "{manifest}");
    }
}

/// A Word file with charts that each have these links, and these other parts.
fn many_charts(count: usize, links: &str, more: &[(&str, String)]) -> Vec<u8> {
    let (mut body, mut rels, mut types) = (String::new(), String::new(), String::new());
    let mut parts: Vec<(String, String)> = vec![];
    for n in 1..=count {
        let drawn = drawn_chart(n).replace("rIdChart", &format!("rIdChart{n}"));
        body.push_str(&format!("<w:p>{drawn}</w:p>"));
        rels.push_str(&format!(
            r#"<Relationship Id="rIdChart{n}" Type="{REL}/chart" Target="charts/chart{n}.xml"/>"#
        ));
        if n > 1 {
            types.push_str(&format!(r#"<Override PartName="/word/charts/chart{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>"#));
        }
        parts.push((format!("word/charts/chart{n}.xml"), chart_part()));
        parts.push((
            format!("word/charts/_rels/chart{n}.xml.rels"),
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{links}</Relationships>"#
            ),
        ));
    }
    let source = linked(&body, &rels);
    let all = part(&source, "[Content_Types].xml").replace("</Types>", &format!("{types}</Types>"));
    let mut changes: Vec<(&str, String)> = vec![("[Content_Types].xml", all)];
    changes.extend(
        parts
            .iter()
            .map(|(name, text)| (name.as_str(), text.clone())),
    );
    changes.extend(more.iter().cloned());
    with_parts(&source, &changes)
}
/// A Word file with charts that share this part, which changes the theme.
fn themed_charts(count: usize, target: &str, theme: &str) -> Vec<u8> {
    let link =
        format!(r#"<Relationship Id="rId1" Type="{REL}/themeOverride" Target="../{target}"/>"#);
    let name = format!("word/{target}");
    let source = many_charts(count, &link, &[(name.as_str(), theme.to_owned())]);
    let entry = format!(
        r#"<Override PartName="/{name}" ContentType="application/vnd.openxmlformats-officedocument.themeOverride+xml"/></Types>"#
    );
    let types = part(&source, "[Content_Types].xml").replace("</Types>", &entry);
    with_parts(&source, &[("[Content_Types].xml", types)])
}
const CHART_STYLE: &str = "http://schemas.microsoft.com/office/2011/relationships/chartStyle";

#[test]
fn objects_pay_once_for_a_part_they_share() {
    // Two copies of it would be more than all objects can have.
    let theme = format!(
        r#"<a:themeOverride xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><!-- {} --></a:themeOverride>"#,
        "style ".repeat(10 * 1024 * 1024 / 6)
    );
    let doc = alone(&themed_charts(2, "theme/themeOverride1.xml", &theme));
    let found = assess_save(&doc, DocumentFormat::Word);
    assert_eq!((found.issues, found.preserved_objects), (vec![], 2));
    let saved = write_docx(&doc).unwrap();
    keep("charts-shared-10mb", &saved);
    let all = names(&saved);
    let shared: Vec<_> = all.iter().filter(|n| n.contains("themeOverride")).collect();
    assert_eq!(shared.len(), 1, "{all:?}");
    assert!(part(&saved, shared[0]) == theme);
}

#[test]
fn charts_share_one_part_of_a_theme() {
    let theme =
        r#"<a:themeOverride xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#;
    let doc = alone(&themed_charts(2, "theme/themeOverride1.xml", theme));
    let found = assess_save(&doc, DocumentFormat::Word);
    assert_eq!((found.issues, found.preserved_objects), (vec![], 2));
    let saved = write_docx(&doc).unwrap();
    keep("charts-shared-theme", &saved);
    let all = names(&saved);
    let shared: Vec<_> = all.iter().filter(|n| n.contains("themeOverride")).collect();
    assert_eq!(shared.len(), 1, "{all:?}");
    assert_eq!(part(&saved, shared[0]), theme);
}

#[test]
fn the_links_of_the_text_beside_an_object_count_too() {
    let long = "r".repeat(1024 * 1024);
    let links: String = (0..17)
        .map(|n| {
            format!(
                r#"<Relationship Id="{long}{n}" Type="{REL}/hyperlink" Target="https://example.org/" TargetMode="External"/>"#
            )
        })
        .collect();
    let body = format!("<w:p>{}</w:p>", drawn_chart(1));
    let doc = alone(&linked(&body, &(chart_link() + &links)));
    let found = assess_save(&doc, DocumentFormat::Word);
    assert_eq!(found.issues, [SaveIssue::UndrawnObjects]);
    assert!(found.refusal().is_some());
    assert_eq!(found.refusal(), write_docx(&doc).err());
}

#[test]
fn what_the_links_of_objects_say_counts_too() {
    let long = "r".repeat(6 * 1024 * 1024);
    let link = format!(r#"<Relationship Id="{long}" Type="{CHART_STYLE}" Target="style1.xml"/>"#);
    let doc = alone(&many_charts(
        3,
        &link,
        &[("word/charts/style1.xml", "<style/>".into())],
    ));
    let found = assess_save(&doc, DocumentFormat::Word);
    assert_eq!(found.issues, [SaveIssue::UndrawnObjects]);
    assert_eq!(found.refusal(), write_docx(&doc).err());
}

#[test]
fn an_object_takes_the_pictures_it_uses_and_nothing_else() {
    let kind = "application/vnd.oasis.opendocument.chart";
    let with = |inner: &str| {
        let body = format!(
            "<text:p>Before {}</text:p>",
            frame(r#"<draw:object xlink:href="./Object 1"/>"#)
        );
        packed_odt(
            &body,
            &[
                ("Object 1/", kind, String::new()),
                ("Object 1/content.xml", "text/xml", chart_object(inner)),
                ("Pictures/bg.png", "image/png", "<picture/>".into()),
            ],
        )
    };
    let fill = |link: &str| format!(r#"<draw:fill-image xlink:href="{link}"/>"#);
    let doc = alone(&with(&fill("../Pictures/bg.png")));
    let found = assess_save(&doc, DocumentFormat::OpenDocument);
    assert_eq!((found.issues, found.preserved_objects), (vec![], 1));
    let saved = write_odt(&doc).unwrap();
    assert_eq!(part(&saved, "Pictures/bg.png"), "<picture/>");
    let manifest = part(&saved, "META-INF/manifest.xml");
    let entry = r#"manifest:full-path="Pictures/bg.png" manifest:media-type="image/png""#;
    assert_eq!(manifest.matches(entry).count(), 1, "{manifest}");

    for inner in [
        fill("https://example.org/x"),
        fill("../Pictures/missing.png"),
        fill("../../bg.png"),
        fill("../styles.xml"),
        fill("missing.png"),
        "<office:script/>".to_owned(),
        "<office:event-listeners/>".to_owned(),
        r#"<draw:object-ole xlink:href="content.xml"/>"#.to_owned(),
    ] {
        let doc = alone(&with(&inner));
        let found = assess_save(&doc, DocumentFormat::OpenDocument);
        assert_eq!(found.issues, [SaveIssue::UndrawnObjects], "{inner}");
        assert!(found.refusal().is_some(), "{inner}");
        assert_eq!(found.refusal(), write_odt(&doc).err(), "{inner}");
    }
}

fn cited_odt(mark: &str) -> Vec<u8> {
    let note = format!(
        r#"<text:note text:id="ftn1" text:note-class="footnote"><text:note-citation text:label="{mark}">{mark}</text:note-citation><text:note-body><text:p>Words</text:p></text:note-body></text:note>"#
    );
    odt("", &format!("<text:p>Cited{note} text</text:p>"))
}
fn cited_word(mark: &str) -> Vec<u8> {
    let source = word(&format!(
        r#"<w:p><w:r><w:t>Cited</w:t></w:r><w:r><w:footnoteReference w:customMarkFollows="1" w:id="2"/><w:t>{mark}</w:t></w:r><w:r><w:t xml:space="preserve"> text</w:t></w:r></w:p>"#
    ));
    let notes = part(&source, "word/footnotes.xml");
    let notes = notes.replace("<w:footnoteRef/>", &format!("<w:t>{mark}</w:t>"));
    with_parts(&source, &[("word/footnotes.xml", notes)])
}

#[test]
fn a_long_mark_of_a_note_is_whole_or_refused() {
    let long = "mark".repeat(20);
    for (name, source) in [("odt", cited_odt(&long)), ("word", cited_word(&long))] {
        let doc = alone(&source);
        assert_eq!(citations(&write_odt(&doc).unwrap()), [long.as_str()]);
        let saved = write_docx(&doc).unwrap();
        keep(&format!("long-citation-{name}"), &saved);
        let xml = part(&saved, "word/document.xml");
        assert!(xml.contains(r#"w:customMarkFollows="1""#), "{xml}");
        assert_eq!(said(&xml, (W, "p"))[0], format!("Cited{long} text"));
        let again = write_odt(&alone(&saved)).unwrap();
        assert_eq!(citations(&again), [long.as_str()]);
    }
    let most = "m".repeat(1024);
    for source in [cited_odt(&most), cited_word(&most)] {
        let saved = write_odt(&alone(&source)).unwrap();
        assert_eq!(citations(&saved), [most.as_str()]);
    }
    let over = "m".repeat(1025);
    for source in [cited_odt(&over), cited_word(&over)] {
        let doc = alone(&source);
        for (format, saved) in [
            (DocumentFormat::Word, write_docx(&doc)),
            (DocumentFormat::OpenDocument, write_odt(&doc)),
        ] {
            let found = assess_save(&doc, format);
            assert_eq!(found.issues, [SaveIssue::CommentsAndNotes]);
            assert_eq!(found.refusal(), saved.err());
        }
    }
}

#[test]
fn a_chart_keeps_its_part_beside_one_the_new_file_has() {
    let theme =
        r#"<a:themeOverride xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#;
    for (i, target) in ["theme/theme1.xml", "styles.xml"].iter().enumerate() {
        let doc = alone(&themed_charts(1, target, theme));
        let found = assess_save(&doc, DocumentFormat::Word);
        assert_eq!((found.issues, found.preserved_objects), (vec![], 1));
        let saved = write_docx(&doc).unwrap();
        keep(&format!("chart-shared-core-{i}"), &saved);
        let all = names(&saved);
        let types = part(&saved, "[Content_Types].xml");
        let tree = roxmltree::Document::parse(&types).unwrap();
        let mut said: Vec<_> = tree
            .descendants()
            .filter_map(|n| n.attribute("PartName"))
            .map(str::to_ascii_lowercase)
            .collect();
        let count = said.len();
        said.sort();
        said.dedup();
        assert_eq!(said.len(), count, "{types}");
        // The link of the chart leads to its own part, which is as it was.
        let rels = part(&saved, "word/charts/_rels/chart1.xml.rels");
        let tree = roxmltree::Document::parse(&rels).unwrap();
        let link = tree.descendants().find_map(|n| n.attribute("Target"));
        let link = link.unwrap().trim_start_matches('/').to_owned();
        assert!(all.contains(&link), "{link}");
        assert_ne!(link, format!("word/{target}"));
        assert_eq!(part(&saved, &link), theme);
        assert!(part(&saved, "word/styles.xml").contains("Heading1"));
    }
}

/// OpenDocument text without the file it came in, in a package and in one file.
fn originless(body: &str) -> [Document; 2] {
    let source = odt("", body);
    let flat = write_fodt(&parse(&source).unwrap()).unwrap();
    let docs = [alone(&source), alone(&flat)];
    assert_eq!(docs[0].format, DocumentFormat::OpenDocument);
    assert_eq!(docs[1].format, DocumentFormat::FlatOpenDocument);
    docs
}
/// The document is of the format it was, and still has no file.
fn stays(edit: &EditSession, format: DocumentFormat) {
    let doc = edit.document();
    assert_eq!(doc.format, format);
    assert!(doc.odt_origin.is_none() && doc.origin.is_none());
    assert!(!doc.directed_runs);
}

#[test]
fn changes_in_open_document_text_without_its_file_leave_it_open_document_text() {
    for doc in originless("<text:p>One</text:p><text:p>Two</text:p>") {
        let format = doc.format;
        let mut edit = EditSession::from_document(doc);
        for block in 0..2 {
            edit.insert_text(DocPos::new(block, 0), "Now ", None, false)
                .unwrap();
            stays(&edit, format);
        }
        assert_eq!(kinds(&edit), [Kind::Insertion; 2]);
        // Each decision is about the change the user sees at that place.
        edit.decide_changes(Some(1), false).unwrap();
        stays(&edit, format);
        assert_eq!(edit.paragraph_text(0).unwrap(), "Now One");
        assert_eq!(edit.paragraph_text(1).unwrap(), "Two");
        edit.decide_changes(Some(0), true).unwrap();
        stays(&edit, format);
        assert_eq!(edit.paragraph_text(0).unwrap(), "Now One");
        assert!(kinds(&edit).is_empty());

        edit.split_paragraph(DocPos::new(0, 4)).unwrap();
        stays(&edit, format);
        assert_eq!(edit.block_count(), 3);
        edit.decide_changes(None, true).unwrap();
        stays(&edit, format);
        assert_eq!(edit.block_count(), 3);

        for on in [false, true] {
            edit.set_tracking(on).unwrap();
            stays(&edit, format);
            assert_eq!(edit.document().track_changes, on);
        }
        let bold = RunFormatPatch {
            bold: Some(true),
            ..Default::default()
        };
        let word = DocRange::new(DocPos::new(2, 0), DocPos::new(2, 3));
        edit.apply_run_format(word, &bold).unwrap();
        stays(&edit, format);
        assert_eq!(kinds(&edit), [Kind::Formatting]);
        let found = assess_save(edit.document(), format);
        assert_eq!((found.route, found.refusal()), (SaveRoute::Rebuild, None));
    }
}

#[test]
fn comments_in_open_document_text_without_its_file_leave_it_open_document_text() {
    for doc in originless("<text:p>One</text:p><text:p>Two</text:p>") {
        let format = doc.format;
        let mut edit = EditSession::from_document(doc);
        assert!(edit.comments().unwrap().is_empty());
        let word = DocRange::new(DocPos::new(1, 0), DocPos::new(1, 3));
        edit.comment(word, 0, "add", "look here").unwrap();
        stays(&edit, format);
        edit.comment(word, 0, "reply", "an answer").unwrap();
        stays(&edit, format);
        edit.comment(word, 0, "resolve", "").unwrap();
        stays(&edit, format);
        let notes = edit.comments().unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!((&*notes[0].text, notes[0].resolved), ("look here", true));
        assert_eq!((&*notes[1].text, notes[1].parent), ("an answer", Some(0)));
        edit.comment(word, 0, "delete", "").unwrap();
        stays(&edit, format);
        assert!(edit.comments().unwrap().is_empty());
        assert_eq!(edit.paragraph_text(1).unwrap(), "Two");
    }
}

#[test]
fn a_change_after_a_list_is_in_its_own_paragraph() {
    let source = odt(
        "",
        "<text:list><text:list-item><text:p>item</text:p></text:list-item></text:list><text:p>One</text:p><text:p>Two</text:p>",
    );
    for doc in [parse(&source).unwrap(), alone(&source)] {
        let mut edit = EditSession::from_document(doc);
        assert_eq!(edit.block_count(), 3);
        edit.insert_text(DocPos::new(1, 0), "Now ", None, false)
            .unwrap();
        assert_eq!(edit.paragraph_text(1).unwrap(), "Now One");
        assert_eq!(edit.paragraph_text(2).unwrap(), "Two");
    }
}

#[test]
fn a_word_file_saved_as_open_document_text_keeps_its_package() {
    let source = word("<w:p><w:r><w:t>One</w:t></w:r></w:p>");
    let mut edit = EditSession::open(&source).unwrap();
    edit.set_format(DocumentFormat::OpenDocument);
    edit.set_tracking(true).unwrap();
    edit.insert_text(DocPos::new(0, 0), "Now ", None, false)
        .unwrap();
    let doc = edit.document();
    assert_eq!(doc.format, DocumentFormat::OpenDocument);
    assert!(doc.origin.is_some() && doc.directed_runs);
    assert_eq!(kinds(&edit), [Kind::Insertion]);
}

/// A paragraph with this between its words, in the file it came in and without
/// one. Only what a flat file has room for is read from one too.
fn between(inner: &str, files: &[(&str, &str, String)], flat: bool) -> Vec<Document> {
    let source = packed_odt(&format!("<text:p>A {inner} tail</text:p>"), files);
    let doc = parse(&source).unwrap();
    assert!(doc.odt_origin.is_some());
    let mut docs = vec![alone(&source)];
    if flat {
        docs.push(alone(&write_fodt(&doc).unwrap()));
    }
    docs.push(doc);
    docs
}
/// The text of `n` in this part of the file, with the spaces that are elements.
fn words_in(n: roxmltree::Node<'_, '_>, place: std::ops::Range<usize>) -> String {
    n.descendants()
        .filter(|x| place.contains(&x.range().start))
        .map(|x| {
            if x.has_tag_name((TEXT, "s")) {
                let count = x.attribute((TEXT, "c")).map_or(1, |c| c.parse().unwrap());
                " ".repeat(count)
            } else if x.is_text() {
                x.text().unwrap().to_owned()
            } else {
                String::new()
            }
        })
        .collect()
}
/// Whether a save changes the file the document came in. One with a text box, or
/// with an object and its picture, is written anew even so.
fn patched(doc: &Document) -> bool {
    assess_save(doc, DocumentFormat::OpenDocument).route == SaveRoute::Patch
}
/// The only frame of the document has these words once and no mark of a review.
/// In a file that is only changed it is `own`, as it was.
fn whole(doc: &Document, own: &str, words: &[&str]) {
    let xml = part(&write_odt(doc).unwrap(), "content.xml");
    if patched(doc) {
        assert!(xml.contains(own), "{xml}");
    }
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let mut frames = tree
        .descendants()
        .filter(|n| n.has_tag_name((DRAW, "frame")));
    let frame = frames.next().unwrap();
    assert!(frames.next().is_none(), "{xml}");
    let marks = [
        "annotation",
        "annotation-end",
        "change",
        "change-start",
        "change-end",
    ];
    assert!(
        !frame
            .descendants()
            .any(|n| marks.contains(&n.tag_name().name())),
        "{xml}"
    );
    let all = words_in(frame, frame.range());
    for text in words {
        assert_eq!(all.matches(text).count(), 1, "{xml}");
    }
}
/// Every kind of review of the last word of `doc`, whose text is `text`.
fn reviews_the_tail(doc: &Document, text: &str, unharmed: &dyn Fn(&EditSession)) {
    let start = at(text, "tail");
    let tail = DocRange::new(DocPos::new(0, start), DocPos::new(0, text.len()));
    let fresh = || {
        let edit = EditSession::from_document(doc.clone());
        assert_eq!(edit.paragraph_text(0).unwrap(), text);
        edit
    };
    let bold = RunFormatPatch {
        bold: Some(true),
        ..Default::default()
    };

    let mut edit = fresh();
    edit.insert_text(DocPos::new(0, start), "new ", None, false)
        .unwrap();
    assert_eq!(
        edit.paragraph_text(0).unwrap(),
        text.replace("tail", "new tail")
    );
    assert_eq!(kinds(&edit), [Kind::Insertion]);
    unharmed(&edit);

    let mut edit = fresh();
    edit.delete_range(tail).unwrap();
    assert_eq!(kinds(&edit), [Kind::Deletion]);
    unharmed(&edit);
    for accept in [true, false] {
        let mut edit = EditSession::from_document(edit.document().clone());
        edit.decide_changes(None, accept).unwrap();
        let left = if accept {
            text.replace("tail", "")
        } else {
            text.to_owned()
        };
        assert_eq!(edit.paragraph_text(0).unwrap(), left);
        assert!(kinds(&edit).is_empty());
        unharmed(&edit);
    }

    let mut edit = fresh();
    edit.apply_run_format(tail, &bold).unwrap();
    assert_eq!(kinds(&edit), [Kind::Formatting]);
    let thick: String = runs(edit.document())
        .into_iter()
        .filter(|r| r.format.bold)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(thick, "tail");
    unharmed(&edit);

    let mut edit = fresh();
    edit.comment(tail, 0, "add", "note").unwrap();
    assert_eq!(
        edit.paragraph_text(0).unwrap(),
        text.replace("tail", "[*]tail")
    );
    let notes = edit.comments().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].text, "note");
    // The comment is about the word and nothing beside it.
    let xml = part(&write_odt(edit.document()).unwrap(), "content.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let mark = |name: &str| {
        let mut all = tree
            .descendants()
            .filter(|n| n.has_tag_name((OFFICE, name)));
        let one = all.next().unwrap();
        assert!(all.next().is_none(), "{xml}");
        one.range()
    };
    let about = mark("annotation").end..mark("annotation-end").start;
    assert_eq!(words_in(tree.root(), about), "tail", "{xml}");
    unharmed(&edit);

    // An object is changed as a whole or not at all.
    let Some(object) = text.find('\u{fffc}') else {
        return;
    };
    let after = object + '\u{fffc}'.len_utf8();
    for (from, to) in [(object, after), (object, text.len()), (0, text.len())] {
        let range = DocRange::new(DocPos::new(0, from), DocPos::new(0, to));
        let mut edit = fresh();
        assert!(edit.delete_range(range).is_err());
        assert!(edit.comment(range, 0, "add", "note").is_err());
        assert!(edit.apply_run_format(range, &bold).is_err());
        assert_eq!(edit.paragraph_text(0).unwrap(), text);
        assert!(kinds(&edit).is_empty() && edit.comments().unwrap().is_empty());
        unharmed(&edit);
    }
}

#[test]
fn a_review_after_a_picture_or_an_object_is_at_its_words() {
    let files = [
        (SHARED, "image/svg+xml", SVG.to_owned()),
        (
            "Object 1/",
            "application/vnd.oasis.opendocument.chart",
            String::new(),
        ),
        ("Object 1/content.xml", "text/xml", chart_object("")),
    ];
    let image = format!(r#"<draw:image xlink:href="{SHARED}"/>"#);
    let picture = frame(&format!(
        "{image}<svg:title>Long title text</svg:title><svg:desc>Long desc text</svg:desc>"
    ));
    for doc in between(&picture, &files[..1], true) {
        // A picture in a new file has one description.
        let words: &[&str] = if doc.odt_origin.is_some() {
            &["Long title text", "Long desc text"]
        } else {
            &["Long desc text"]
        };
        reviews_the_tail(&doc, "A \u{fffc} tail", &|edit| {
            assert_eq!(patched(edit.document()), doc.odt_origin.is_some());
            whole(edit.document(), &picture, words)
        });
    }
    let preview = frame(&format!(
        "{OBJECT}{image}<svg:title>Chart title</svg:title>"
    ));
    for doc in between(&preview, &files, false) {
        reviews_the_tail(&doc, "A \u{fffc} tail", &|edit| {
            whole(edit.document(), &preview, &["Chart title"])
        });
    }
    // One without a picture has no place in the text.
    let quiet = frame(&format!("{OBJECT}<svg:title>Placeholder title</svg:title>"));
    for doc in between(&quiet, &files[1..], false) {
        reviews_the_tail(&doc, "A  tail", &|edit| {
            whole(edit.document(), &quiet, &["Placeholder title"])
        });
    }
}

#[test]
fn a_review_after_a_text_box_a_formula_or_a_page_number_is_at_its_words() {
    let boxed = frame("<draw:text-box><text:p>Box words</text:p></draw:text-box>");
    let formula = frame(
        r#"<draw:object><math:math xmlns:math="http://www.w3.org/1998/Math/MathML"><math:mi>x</math:mi></math:math></draw:object>"#,
    );
    for (own, words) in [(&boxed, "Box words"), (&formula, "x")] {
        for doc in between(own, &[], true) {
            reviews_the_tail(&doc, "A \u{fffc} tail", &|edit| {
                whole(edit.document(), own, &[words])
            });
        }
    }
    for field in ["page-number", "page-count"] {
        for doc in between(&format!("<text:{field}/>"), &[], true) {
            reviews_the_tail(&doc, "A 1 tail", &|_| ());
        }
    }
}

#[test]
fn a_review_after_a_note_a_deletion_and_a_shape_is_at_its_words() {
    let shape = format!(
        r#"<draw:rect {NAMES} text:anchor-type="paragraph" svg:width="1in" svg:height="1in"><svg:desc>A shape</svg:desc></draw:rect>"#
    );
    let note = r#"<text:note text:id="ftn1" text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>Foot text</text:p></text:note-body></text:note>"#;
    let source = odt(
        &region("c2", "", "deletion", "<text:p>old</text:p>"),
        &format!(
            r#"<text:p>A<text:change text:change-id="c2"/> B{note}{shape} <text:bookmark text:name="m"/>tail</text:p>"#
        ),
    );
    let text = "Aold B[1]\u{fffc} tail";
    let start = at(text, "tail");
    let open = || {
        let edit = EditSession::open(&source).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), text);
        edit
    };
    let mut edit = open();
    edit.insert_text(DocPos::new(0, start), "new ", None, false)
        .unwrap();
    assert_eq!(
        edit.paragraph_text(0).unwrap(),
        text.replace("tail", "new tail")
    );
    let mut edit = open();
    edit.delete_range(DocRange::new(
        DocPos::new(0, start),
        DocPos::new(0, text.len()),
    ))
    .unwrap();
    assert_eq!(kinds(&edit), [Kind::Deletion; 2]);
    edit.decide_changes(Some(1), true).unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), text.replace("tail", ""));
    // None of them is changed in part, or with the words around it.
    for from in [0, at(text, "B"), at(text, "[1]") + 1, at(text, "\u{fffc}")] {
        let range = DocRange::new(DocPos::new(0, from), DocPos::new(0, text.len()));
        let mut edit = open();
        assert!(edit.delete_range(range).is_err());
        assert!(edit.comment(range, 0, "add", "note").is_err());
        assert_eq!(edit.paragraph_text(0).unwrap(), text);
    }
}

#[test]
fn words_typed_before_a_picture_go_before_its_frame() {
    let picture = frame(&format!(r#"<draw:image xlink:href="{SHARED}"/>"#));
    let source = packed_odt(
        &format!("<text:p>{picture}tail</text:p>"),
        &[(SHARED, "image/svg+xml", SVG.into())],
    );
    for doc in [parse(&source).unwrap(), alone(&source)] {
        let mut edit = EditSession::from_document(doc);
        edit.insert_text(DocPos::new(0, 0), "new ", None, false)
            .unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "new \u{fffc}tail");
        assert_eq!(kinds(&edit), [Kind::Insertion]);
        whole(edit.document(), &picture, &[]);
    }
}

/// This paragraph with changes recorded, in the file it came in and without one.
fn recorded(words: &str) -> [EditSession; 2] {
    let source = odt("", &format!("<text:p>{words}</text:p>"));
    [parse(&source).unwrap(), alone(&source)].map(|doc| {
        assert!(doc.track_changes);
        EditSession::from_document(doc)
    })
}
fn type_at(edit: &mut EditSession, block: usize, offset: usize, text: &str) {
    edit.insert_text(DocPos::new(block, offset), text, None, false)
        .unwrap();
}
/// The text, which has no change with another one in it.
fn apart(edit: &EditSession) -> String {
    let xml = part(&write_odt(edit.document()).unwrap(), "content.xml");
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let mut open = 0;
    for n in tree.descendants() {
        match n.tag_name().name() {
            "change-start" => {
                open += 1;
                assert_eq!(open, 1, "{xml}");
            }
            "change-end" => open -= 1,
            _ => (),
        }
    }
    assert_eq!(open, 0, "{xml}");
    xml
}

#[test]
fn words_typed_beside_a_tracked_insertion_are_changes_of_their_own() {
    for mut edit in recorded("Hello") {
        type_at(&mut edit, 0, 5, "one");
        type_at(&mut edit, 0, 8, "two");
        type_at(&mut edit, 0, 5, "zero");
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hellozeroonetwo");
        apart(&edit);
        assert_eq!(kinds(&edit), [Kind::Insertion; 3]);
        edit.decide_changes(Some(1), false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hellozerotwo");
        assert_eq!(kinds(&edit), [Kind::Insertion; 2]);
        edit.decide_changes(None, false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello");
    }
    // The same where the paragraph starts and goes on with the insertion.
    for mut edit in recorded("tail") {
        type_at(&mut edit, 0, 0, "one");
        type_at(&mut edit, 0, 3, "two");
        type_at(&mut edit, 0, 0, "zero");
        assert_eq!(edit.paragraph_text(0).unwrap(), "zeroonetwotail");
        apart(&edit);
        edit.decide_changes(Some(1), false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "zerotwotail");
    }
    // Its words can end with a space or a sign that is written in another way.
    for words in ["one ", "a&", "a&b<"] {
        for mut edit in recorded("Hello") {
            type_at(&mut edit, 0, 5, words);
            type_at(&mut edit, 0, 5 + words.len(), "two");
            assert_eq!(edit.paragraph_text(0).unwrap(), format!("Hello{words}two"));
            apart(&edit);
            edit.decide_changes(Some(0), false).unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), "Hellotwo");
        }
    }
}

#[test]
fn words_typed_beside_a_tracked_look_are_not_in_it() {
    let bold = RunFormatPatch {
        bold: Some(true),
        ..Default::default()
    };
    let word = DocRange::new(DocPos::new(0, 6), DocPos::new(0, 9));
    for mut edit in recorded("Hello one") {
        edit.apply_run_format(word, &bold).unwrap();
        type_at(&mut edit, 0, 9, " tail");
        apart(&edit);
        assert_eq!(kinds(&edit), [Kind::Formatting, Kind::Insertion]);
        edit.decide_changes(Some(0), false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello one tail");
        assert_eq!(kinds(&edit), [Kind::Insertion]);
        assert!(!runs(edit.document()).iter().any(|r| r.format.bold));
    }
    for mut edit in recorded("Hello one") {
        edit.apply_run_format(word, &bold).unwrap();
        type_at(&mut edit, 0, 6, "new ");
        apart(&edit);
        assert_eq!(kinds(&edit), [Kind::Insertion, Kind::Formatting]);
        edit.decide_changes(Some(1), false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello new one");
    }
    // A word whose look changed can still be typed in.
    for mut edit in recorded("Hello one") {
        edit.apply_run_format(word, &bold).unwrap();
        type_at(&mut edit, 0, 7, "X");
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello oXne");
        assert!(kinds(&edit).contains(&Kind::Insertion));
    }
}

#[test]
fn words_typed_after_a_comment_are_not_what_it_is_about() {
    for words in ["Hello marked", "Hello marked words"] {
        for mut edit in recorded(words) {
            let marked = DocRange::new(DocPos::new(0, 6), DocPos::new(0, 12));
            edit.comment(marked, 0, "add", "note").unwrap();
            type_at(&mut edit, 0, "Hello [*]marked".len(), " after");
            assert_eq!(
                edit.paragraph_text(0).unwrap(),
                words.replace("marked", "[*]marked after")
            );
            let xml = apart(&edit);
            let end = at(&xml, "<office:annotation-end");
            assert!(at(&xml, "marked<") < end, "{xml}");
            assert!(end < at(&xml, "<text:change-start"), "{xml}");
            assert_eq!(edit.comments().unwrap().len(), 1);
        }
    }
}

#[test]
fn words_typed_beside_a_tracked_break_leave_it_whole() {
    for mut edit in recorded("Hello world") {
        edit.split_paragraph(DocPos::new(0, 5)).unwrap();
        type_at(&mut edit, 0, 5, "!");
        type_at(&mut edit, 1, 0, " big");
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello!");
        assert_eq!(edit.paragraph_text(1).unwrap(), " big world");
        apart(&edit);
        // The change of the first paragraph is the first one.
        edit.decide_changes(Some(0), false).unwrap();
        assert_eq!(edit.block_count(), 1);
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello! big world");
        assert_eq!(kinds(&edit), [Kind::Insertion; 2]);
    }
    // A break right after a tracked insertion is not in it.
    for mut edit in recorded("Hello world") {
        type_at(&mut edit, 0, 5, "one");
        edit.split_paragraph(DocPos::new(0, 8)).unwrap();
        apart(&edit);
        assert_eq!(edit.paragraph_text(0).unwrap(), "Helloone");
        assert_eq!(edit.paragraph_text(1).unwrap(), " world");
        edit.decide_changes(None, false).unwrap();
        assert_eq!(edit.block_count(), 1);
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello world");
    }
    // One right after a tracked look closes what is around both.
    let bold = RunFormatPatch {
        bold: Some(true),
        ..Default::default()
    };
    for mut edit in recorded("Hello one world") {
        let word = DocRange::new(DocPos::new(0, 6), DocPos::new(0, 9));
        edit.apply_run_format(word, &bold).unwrap();
        edit.split_paragraph(DocPos::new(0, 9)).unwrap();
        apart(&edit);
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello one");
        assert_eq!(edit.paragraph_text(1).unwrap(), " world");
    }
}

#[test]
fn a_tracked_look_of_a_paragraph_is_around_words_typed_at_its_ends() {
    let source = odt(
        &region(
            "p1",
            r#" nr:scope="paragraph" nr:previous-style="""#,
            "format-change",
            "",
        ),
        r#"<text:p text:style-name="P1"><text:change-start text:change-id="p1"/>Hello<text:change-end text:change-id="p1"/></text:p>"#,
    );
    let mut edit = EditSession::open(&source).unwrap();
    type_at(&mut edit, 0, 5, "two");
    type_at(&mut edit, 0, 0, "one");
    assert_eq!(edit.paragraph_text(0).unwrap(), "oneHellotwo");
    let xml = part(&write_odt(edit.document()).unwrap(), "content.xml");
    let own = xml.split_once("<text:p ").unwrap().1;
    let first = r#"text:style-name="P1"><text:change-start text:change-id="p1"/><"#;
    assert!(own.starts_with(first), "{xml}");
    let last = r#"/><text:change-end text:change-id="p1"/></text:p>"#;
    assert!(own.contains(last), "{xml}");
}

#[test]
fn a_change_in_a_tracked_insertion_is_refused() {
    for mut edit in recorded("Hello") {
        type_at(&mut edit, 0, 5, "one");
        for offset in [6, 7] {
            let inside = DocPos::new(0, offset);
            assert!(edit.insert_text(inside, "X", None, false).is_err());
            assert!(edit.split_paragraph(inside).is_err());
        }
        let letter = DocRange::new(DocPos::new(0, 6), DocPos::new(0, 7));
        assert!(edit.replace_selection(letter, "X", None).is_err());
        assert_eq!(edit.paragraph_text(0).unwrap(), "Helloone");
        assert_eq!(kinds(&edit), [Kind::Insertion]);
        apart(&edit);
    }
    // One of more paragraphs, as other programs write it.
    let source = odt(
        &region("i1", "", "insertion", ""),
        r#"<text:p>A<text:change-start text:change-id="i1"/>one</text:p><text:p>two<text:change-end text:change-id="i1"/> B</text:p>"#,
    );
    let mut edit = EditSession::open(&source).unwrap();
    for pos in [DocPos::new(0, 2), DocPos::new(1, 0), DocPos::new(1, 1)] {
        assert!(edit.insert_text(pos, "X", None, false).is_err());
    }
    type_at(&mut edit, 1, 3, "X");
    type_at(&mut edit, 0, 1, "Y");
    apart(&edit);
    assert_eq!(edit.paragraph_text(0).unwrap(), "AYone");
    assert_eq!(edit.paragraph_text(1).unwrap(), "twoX B");
}

#[test]
fn text_that_is_partly_character_data_is_changed_whole() {
    let italic = RunFormatPatch {
        italic: Some(true),
        ..Default::default()
    };
    let letter = DocRange::new(DocPos::new(0, 1), DocPos::new(0, 2));
    // What looks like a tag in it is text.
    for (inner, end) in [
        ("A<![CDATA[B]]>C", "C"),
        ("<![CDATA[A]]>BC", "C"),
        ("A<![CDATA[B</]]>", "</"),
        ("A&#66;<![CDATA[</text:p>]]>", "</text:p>"),
    ] {
        let text = format!("AB{end}");
        let source = odt(
            "",
            &format!(r#"<text:p><text:span text:style-name="Strong">{inner}</text:span></text:p>"#),
        );
        for doc in [parse(&source).unwrap(), alone(&source)] {
            let fresh = || {
                let edit = EditSession::from_document(doc.clone());
                assert_eq!(edit.paragraph_text(0).unwrap(), text);
                edit
            };
            for offset in 0..=text.len() {
                let mut edit = fresh();
                type_at(&mut edit, 0, offset, "X");
                let mut typed = text.clone();
                typed.insert(offset, 'X');
                assert_eq!(edit.paragraph_text(0).unwrap(), typed);
                edit.decide_changes(None, false).unwrap();
                assert_eq!(edit.paragraph_text(0).unwrap(), text);
            }

            let mut edit = fresh();
            edit.delete_range(letter).unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), text);
            assert_eq!(kinds(&edit), [Kind::Deletion]);
            for (accept, left) in [(true, format!("A{end}")), (false, text.clone())] {
                let mut edit = EditSession::from_document(edit.document().clone());
                edit.decide_changes(None, accept).unwrap();
                assert_eq!(edit.paragraph_text(0).unwrap(), left);
            }

            let mut edit = fresh();
            edit.comment(letter, 0, "add", "note").unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), format!("A[*]B{end}"));
            assert_eq!(edit.comments().unwrap().len(), 1);

            let mut edit = fresh();
            edit.apply_run_format(letter, &italic).unwrap();
            assert_eq!(edit.paragraph_text(0).unwrap(), text);
            assert_eq!(kinds(&edit), [Kind::Formatting]);
            let slanted: String = runs(edit.document())
                .into_iter()
                .filter(|r| r.format.italic)
                .map(|r| r.text.as_str())
                .collect();
            assert_eq!(slanted, "B");

            let mut edit = fresh();
            edit.split_paragraph(DocPos::new(0, 2)).unwrap();
            assert_eq!(edit.block_count(), 2);
            assert_eq!(edit.paragraph_text(0).unwrap(), "AB");
            assert_eq!(edit.paragraph_text(1).unwrap(), end);
            assert!(runs(edit.document())
                .iter()
                .all(|r| r.format.bold || r.text.is_empty()));
            edit.decide_changes(None, false).unwrap();
            assert_eq!(edit.block_count(), 1);
            assert_eq!(edit.paragraph_text(0).unwrap(), text);
        }
    }
}

#[test]
fn a_deletion_in_a_tracked_insertion_is_refused() {
    let range = |from, to| DocRange::new(DocPos::new(0, from), DocPos::new(0, to));
    for mut edit in recorded("Hello world") {
        type_at(&mut edit, 0, 5, "one");
        assert!(edit.replace_selection(range(3, 7), "X", None).is_err());
        // Over its start, in it, all of it, over its end and around it.
        for (from, to) in [(3, 7), (6, 7), (5, 8), (7, 10), (3, 10)] {
            assert!(edit.delete_range(range(from, to)).is_err());
        }
        assert_eq!(edit.paragraph_text(0).unwrap(), "Helloone world");
        assert_eq!(kinds(&edit), [Kind::Insertion]);
        // The words beside it are not in it.
        edit.delete_range(range(8, 10)).unwrap();
        edit.delete_range(range(3, 5)).unwrap();
        apart(&edit);
        edit.decide_changes(None, false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello world");
        assert!(kinds(&edit).is_empty());
    }
}

#[test]
fn a_deletion_of_a_tracked_break_is_refused() {
    let end = DocRange::new(DocPos::new(0, 5), DocPos::new(1, 0));
    for mut edit in recorded("Hello world") {
        edit.split_paragraph(DocPos::new(0, 5)).unwrap();
        assert!(edit.delete_range(end).is_err());
        assert_eq!(edit.block_count(), 2);
        edit.decide_changes(None, false).unwrap();
        assert_eq!(edit.block_count(), 1);
        assert_eq!(edit.paragraph_text(0).unwrap(), "Hello world");
    }
    // The end is in an insertion of more paragraphs.
    let source = odt(
        &region("i1", "", "insertion", ""),
        r#"<text:p>Hell<text:change-start text:change-id="i1"/>o</text:p><text:p>two<text:change-end text:change-id="i1"/></text:p>"#,
    );
    let mut edit = EditSession::open(&source).unwrap();
    assert!(edit.delete_range(end).is_err());
    assert_eq!(edit.block_count(), 2);
}
