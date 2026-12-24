// SPDX-License-Identifier: MPL-2.0
//! Where a page may end: headings stay with their text, and a paragraph that
//! asks for it stays on one page. The same after an edit as from the start.
#![cfg(feature = "bundled-fonts")]
use nosos_core::{
    edit::{DocPos, EditSession, ParaFormatPatch, Pitch},
    DocumentLayout,
};
use std::io::Write;

/// Lines are 20 points high, and 10 of them fill the text of a page.
fn docx(paragraphs: &[(&str, usize)]) -> Vec<u8> {
    let mut body = String::new();
    for (properties, lines) in paragraphs {
        let text = vec!["<w:t>line</w:t>"; *lines].join("<w:br/>");
        body += &format!(
            r#"<w:p><w:pPr>{properties}<w:spacing w:before="0" w:after="0" w:line="400" w:lineRule="exact"/></w:pPr><w:r>{text}</w:r></w:p>"#
        );
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(
        zip,
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr><w:pgSz w:w="8000" w:h="6010"/><w:pgMar w:top="1000" w:bottom="1000" w:left="1000" w:right="1000" w:header="0" w:footer="0"/></w:sectPr></w:body></w:document>"#
    )
    .unwrap();
    zip.finish().unwrap().into_inner()
}
fn engine(edit: &EditSession) -> DocumentLayout {
    let mut engine = DocumentLayout::new(edit.document(), true).unwrap();
    engine.ensure_all(edit.document()).unwrap();
    engine
}
/// The block of each line, page by page.
fn blocks(engine: &DocumentLayout) -> Vec<Vec<usize>> {
    (0..engine.pages().len())
        .map(|page| engine.page_lines(page).iter().map(|l| l.block).collect())
        .collect()
}
fn pages(paragraphs: &[(&str, usize)]) -> Vec<Vec<usize>> {
    let edit = EditSession::open(&docx(paragraphs)).unwrap();
    let shown = blocks(&engine(&edit));
    // The same on paper as in the editor, which alone knows the blocks.
    let paper = nosos_core::layout(edit.document()).unwrap();
    let lines: Vec<_> = paper.iter().map(|page| page.lines.len()).collect();
    assert_eq!(lines, shown.iter().map(Vec::len).collect::<Vec<_>>());
    shown
}

const NEXT: &str = "<w:keepNext/>";
const LINES: &str = "<w:keepLines/>";

#[test]
fn a_heading_does_not_stand_alone_at_the_end_of_a_page() {
    // Nine lines, and the tenth is of a paragraph that takes two at least.
    let split = pages(&[("", 8), ("", 1), ("", 4)]);
    assert_eq!(split, [vec![0, 0, 0, 0, 0, 0, 0, 0, 1], vec![2; 4]]);
    let kept = pages(&[("", 8), (NEXT, 1), ("", 4)]);
    assert_eq!(kept, [vec![0; 8], vec![1, 2, 2, 2, 2]]);
    // One line of the next is enough where it may stand alone.
    let alone = r#"<w:widowControl w:val="0"/>"#;
    let kept = pages(&[("", 8), (NEXT, 1), (alone, 4)]);
    assert_eq!(kept[0], [0, 0, 0, 0, 0, 0, 0, 0, 1, 2]);
    // The next one is on one page itself, so both go over.
    let kept = pages(&[("", 5), (NEXT, 1), (LINES, 5)]);
    assert_eq!(kept, [vec![0; 5], vec![1, 2, 2, 2, 2, 2]]);
}

#[test]
fn a_heading_stays_with_a_paragraph_that_no_page_has_room_for() {
    // With "keep lines together", and with only "keep with next".
    for long in [LINES, NEXT] {
        let split = pages(&[("", 5), (NEXT, 1), (long, 24), ("", 1)]);
        assert_eq!(split[0], [0, 0, 0, 0, 0, 1, 2, 2, 2, 2]);
    }
    // This one fits on a page, but not with its heading.
    let split = pages(&[("", 3), (NEXT, 1), (LINES, 10)]);
    assert_eq!(split, [vec![0, 0, 0, 1, 2, 2, 2, 2, 2, 2], vec![2; 4]]);
}

#[test]
fn headings_in_a_row_stay_with_the_text_under_them() {
    let kept = pages(&[("", 7), (NEXT, 1), (NEXT, 1), ("", 4)]);
    assert_eq!(kept, [vec![0; 7], vec![1, 2, 3, 3, 3, 3]]);
    let kept = pages(&[("", 7), (NEXT, 1), (NEXT, 1), ("", 1)]);
    assert_eq!(kept, [[0, 0, 0, 0, 0, 0, 0, 1, 2, 3]]);
    // Where all of it is kept with the next, pages are full all the same.
    let all = pages(&[(NEXT, 1); 25]);
    assert_eq!(all.iter().map(Vec::len).collect::<Vec<_>>(), [10, 10, 5]);
    // Also the page on which they start.
    let mut all = vec![("", 5)];
    all.resize(26, (NEXT, 1));
    assert_eq!(pages(&all)[0].len(), 10);
}

#[test]
fn the_lines_of_a_paragraph_stay_together() {
    assert_eq!(pages(&[("", 7), ("", 6)])[0].len(), 10);
    assert_eq!(pages(&[("", 7), (LINES, 6)]), [vec![0; 7], vec![1; 6]]);
    // No page holds all of this one, so it is divided after all.
    let long = pages(&[("", 7), (LINES, 24)]);
    assert_eq!(long.iter().map(Vec::len).sum::<usize>(), 31);
    assert_eq!(long.len(), 4);
    let long = pages(&[(NEXT, 1), (LINES, 24)]);
    assert_eq!(long[0].first(), Some(&0));
    assert_eq!(long[0].len(), 10);
}

#[test]
fn an_edit_moves_what_is_kept_as_a_layout_from_the_start_does() {
    follow([("", 3), (NEXT, 1), (NEXT, 1), ("", 4), (LINES, 5), ("", 1)]);
    follow([
        (NEXT, 1),
        (NEXT, 2),
        (NEXT, 1),
        (NEXT, 4),
        (LINES, 9),
        ("", 2),
    ]);
}
fn follow(kinds: [(&str, usize); 6]) {
    let all: Vec<_> = (0..90).map(|i| kinds[i % 6]).collect();
    let mut edit = EditSession::open(&docx(&all)).unwrap();
    let mut live = engine(&edit);
    let mut seed = 0x1357_9bdfu32;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    for step in 0..80 {
        let at = next(edit.block_count());
        match next(6) {
            0 => {
                let patch = ParaFormatPatch {
                    keep: Some(next(2) == 0),
                    keep_lines: Some(next(2) == 0),
                    widow_control: Some(next(2) == 0),
                    ..Default::default()
                };
                edit.apply_paragraph_format(at, at, &patch).unwrap()
            }
            1 => {
                let patch = ParaFormatPatch {
                    before: Some(next(4) as f32 * 9.),
                    line: Some(Pitch::Exactly(10. + next(3) as f32 * 10.)),
                    ..Default::default()
                };
                edit.apply_paragraph_format(at, at, &patch).unwrap()
            }
            2 if edit.can_undo() => {
                edit.undo();
            }
            3 if at > 0 => {
                edit.merge_with_previous(at).unwrap();
            }
            _ => {
                let text = "longer text ".repeat(1 + next(40));
                edit.insert_text(DocPos::new(at, 0), &text, None, false)
                    .unwrap();
            }
        }
        live.apply_edit(edit.document(), edit.last_change(), 0)
            .unwrap();
        live.ensure_all(edit.document()).unwrap();
        assert_eq!(blocks(&live), blocks(&engine(&edit)), "step {step}");
    }
}
