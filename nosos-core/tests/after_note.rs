// SPDX-License-Identifier: MPL-2.0
//! Text typed beside a footnote mark goes on as the text of the paragraph.
use nosos_core::{
    edit::{DocPos, EditSession},
    Block, Format, Paragraph,
};

/// A paragraph with a footnote mark in it.
fn report() -> Vec<u8> {
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    const KIND: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let look =
        r#"<w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:sz w:val="28"/></w:rPr>"#;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, text) in [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{PACKAGE}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{KIND}.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="{KIND}.footnotes+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{REL}/footnotes" Target="footnotes.xml"/></Relationships>"#
            ),
        ),
        (
            "word/footnotes.xml",
            format!(
                r#"<w:footnotes {w}><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> The note.</w:t></w:r></w:p></w:footnote></w:footnotes>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {w}><w:body><w:p><w:r>{look}<w:t>Sales rose</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r><w:r>{look}<w:t xml:space="preserve"> in spring.</w:t></w:r></w:p></w:body></w:document>"#
            ),
        ),
    ] {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).unwrap();
        std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn paragraph(edit: &EditSession, block: usize) -> &Paragraph {
    match &edit.document().blocks[block] {
        Block::Paragraph(p) => p,
        _ => panic!("no paragraph"),
    }
}
/// The block with the first footnote mark, and where the mark ends.
fn mark(edit: &EditSession) -> (usize, usize) {
    for (block, content) in edit.document().blocks.iter().enumerate() {
        let Block::Paragraph(p) = content else {
            continue;
        };
        let mut end = 0;
        for run in &p.runs {
            end += run.text.len();
            if run.format.note.is_some() {
                return (block, end);
            }
        }
    }
    panic!("no footnote mark")
}
fn look(f: &Format) -> impl PartialEq + std::fmt::Debug {
    (f.font.clone(), f.size, f.color, f.bold, f.italic)
}

#[test]
fn typing_after_a_footnote_mark_goes_on_as_the_text() {
    let mut edit = EditSession::open(&report()).unwrap();
    let (block, end) = mark(&edit);
    let text = paragraph(&edit, block).runs[0].format.clone();
    assert!(text.size.is_some() && !text.font.is_empty());
    let note = |edit: &EditSession| {
        let runs = &paragraph(edit, block).runs;
        runs.iter().filter(|r| r.format.note.is_some()).count()
    };
    assert_eq!(note(&edit), 1);

    // Letter by letter, as typed, and as a paste.
    let mut at = DocPos::new(block, end);
    for letter in [" ", "a", "b"] {
        at = edit.insert_text(at, letter, None, true).unwrap();
    }
    edit.insert_text(at, "cd", None, false).unwrap();
    for saved in [false, true] {
        if saved {
            let bytes = nosos_core::write::write_docx(edit.document()).unwrap();
            edit = EditSession::open(&bytes).unwrap();
        }
        let runs = &paragraph(&edit, block).runs;
        let typed = runs.iter().find(|r| r.text.contains("abcd")).unwrap();
        assert_eq!(look(&typed.format), look(&text), "saved: {saved}");
        assert!(typed.format.note.is_none() && typed.format.object == 0);
        assert_eq!(note(&edit), 1);
    }
}
