// SPDX-License-Identifier: MPL-2.0
//! Tracked changes, comments and notes in a file that is written anew: a Word
//! file from OpenDocument text, OpenDocument text from a Word file, and a text
//! whose own package cannot be patched. The Word files go to the Open XML SDK
//! in CI.
use nosos_core::{
    edit::{DocPos, EditSession},
    parse,
    review::{Kind, Review, View},
    write::{write_docx, write_odt},
};
use std::io::{Cursor, Read, Write};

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
        assert!(xml.contains(text) && xml.contains(&format!("<w:{kind}Ref/>")));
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
    let notes = part(&word, "word/footnotes.xml");
    assert!(notes.contains("Foreign words") && notes.contains("authored"));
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
        assert_eq!(
            write_docx(&doc),
            Err(nosos_core::write::REVISION_SAVE_ERROR)
        );
    }
}

#[test]
fn an_edit_of_a_word_file_leaves_its_review_parts_as_they_were() {
    let source = reviewed_word();
    let mut edit = EditSession::open(&source).unwrap();
    edit.insert_text(DocPos::new(2, 0), "Now ", None, false)
        .unwrap();
    let saved = write_docx(edit.document()).unwrap();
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
