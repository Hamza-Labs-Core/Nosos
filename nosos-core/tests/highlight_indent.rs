// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::{DocPos, DocRange, EditSession, ListEdit, ParaFormatPatch, RunFormatPatch},
    write::{write_docx, write_odt},
    Block, Document, Paragraph,
};

fn first(doc: &Document) -> &Paragraph {
    let Block::Paragraph(p) = &doc.blocks[0] else {
        panic!()
    };
    p
}

#[test]
fn highlight_and_start_indent_survive_editing_both_formats() {
    for rtl in [false, true] {
        for save in [write_docx, write_odt] {
            let mut edit = EditSession::new_blank(rtl);
            let start = DocPos::new(0, 0);
            edit.insert_text(start, "abc", None, false).unwrap();
            let mut edit = EditSession::open(&save(edit.document()).unwrap()).unwrap();
            let range = DocRange::new(start, DocPos::new(0, 3));
            let patch = |color| RunFormatPatch {
                highlight: Some(color),
                ..Default::default()
            };
            let purple = Some([128, 0, 128]);
            edit.apply_run_format(range, &patch(purple)).unwrap();
            edit.apply_paragraph_format(
                0,
                0,
                &ParaFormatPatch {
                    rtl: Some(rtl),
                    start_by: Some(36.),
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(edit.undo());
            assert_eq!(first(edit.document()).format.indent[0], 0.);
            assert!(edit.redo());
            let mut edit = EditSession::open(&save(edit.document()).unwrap()).unwrap();
            let p = first(edit.document());
            assert_eq!(p.format.indent, [36., 0., 0.]);
            assert_eq!(p.format.bidi, Some(rtl));
            assert_eq!(p.runs[0].format.highlight, purple);
            edit.apply_run_format(range, &patch(None)).unwrap();
            assert!(edit.undo());
            assert_eq!(first(edit.document()).runs[0].format.highlight, purple);
            assert!(edit.redo());
            let doc = nosos_core::parse(&save(edit.document()).unwrap()).unwrap();
            assert_eq!(first(&doc).runs[0].format.highlight, None);
        }
    }
}

#[test]
fn list_level_history_and_interchange() {
    let mut edit = EditSession::new_blank(true);
    edit.insert_text(DocPos::new(0, 0), "بند", None, false)
        .unwrap();
    edit.set_list(0, 0, "bullet").unwrap();
    edit.edit_list(0, 0, ListEdit::Indent).unwrap();
    assert!(edit.undo());
    assert_eq!(first(edit.document()).format.level, 0);
    assert!(edit.redo());
    for save in [write_docx, write_odt] {
        let mut reopened = EditSession::open(&save(edit.document()).unwrap()).unwrap();
        assert_eq!(first(reopened.document()).format.level, 1);
        reopened.edit_list(0, 0, ListEdit::Outdent).unwrap();
        assert_eq!(first(reopened.document()).format.level, 0);
    }
}
