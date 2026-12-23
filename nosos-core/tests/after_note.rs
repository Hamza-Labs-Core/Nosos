// SPDX-License-Identifier: MPL-2.0
//! Text typed beside a footnote mark goes on as the text of the paragraph.
use nosos_core::{
    edit::{DocPos, EditSession},
    Block, Format, Paragraph,
};

const REPORT: &[u8] = include_bytes!("../../docs/Loom Yard.docx");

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
    let mut edit = EditSession::open(REPORT).unwrap();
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
