// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::{DocPos, DocRange, EditSession, RunFormatPatch},
    review::{Review, View},
    write::{write_docx, write_odt},
};
fn sample(odt: bool) -> EditSession {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::default(), "one two", None, false)
        .unwrap();
    reopen(&edit, odt)
}
fn reopen(edit: &EditSession, odt: bool) -> EditSession {
    let bytes = if odt {
        write_odt(edit.document())
    } else {
        write_docx(edit.document())
    }
    .unwrap();
    EditSession::open(&bytes).unwrap()
}
#[test]
fn threaded_comments_survive_save_and_delete_undo() {
    for odt in [false, true] {
        let mut edit = sample(odt);
        let range = DocRange::new(DocPos::new(0, 4), DocPos::new(0, 7));
        edit.comment(range, 0, "add", "ملاحظة & <note>").unwrap();
        edit.comment(range, 0, "reply", "answer").unwrap();
        edit.comment(range, 0, "resolve", "").unwrap();
        let mut edit = reopen(&edit, odt);
        let notes = edit.comments().unwrap();
        assert_eq!(notes.len(), 2);
        assert!(notes[0].resolved);
        assert_eq!(notes[1].parent, Some(0));
        assert_eq!(notes[0].text, "ملاحظة & <note>");
        edit.comment(range, 0, "resolve", "").unwrap();
        assert!(!edit.comments().unwrap()[0].resolved);
        edit.comment(range, 1, "edit", "second").unwrap();
        assert_eq!(edit.comments().unwrap()[1].text, "second");
        edit.comment(range, 0, "delete", "").unwrap();
        assert!(edit.comments().unwrap().is_empty());
        assert!(edit.undo());
        assert_eq!(edit.comments().unwrap().len(), 2);
        assert!(edit.redo());
        assert!(edit.comments().unwrap().is_empty());
    }
}
#[test]
fn record_decide_and_undo() {
    for odt in [false, true] {
        let mut edit = sample(odt);
        edit.set_tracking(true).unwrap();
        let mut edit = reopen(&edit, odt);
        assert!(edit.document().track_changes);
        edit.insert_text(DocPos::new(0, 3), "!", None, false)
            .unwrap();
        edit.set_tracking(false).unwrap();
        let mut edit = reopen(&edit, odt);
        assert!(!edit.document().track_changes);
        assert_eq!(Review::new(edit.document(), View::All).entries.len(), 1);
        edit.decide_changes(Some(0), false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "one two");
        assert!(edit.undo());
        edit.decide_changes(None, true).unwrap();
        assert_eq!(reopen(&edit, odt).paragraph_text(0).unwrap(), "one! two");
        edit.set_tracking(true).unwrap();
        edit.delete_range(DocRange::new(DocPos::new(0, 0), DocPos::new(0, 3)))
            .unwrap();
        edit.decide_changes(None, false).unwrap();
        assert_eq!(edit.paragraph_text(0).unwrap(), "one! two");
    }
}
#[test]
fn reject_word_paragraph_mark_and_run_properties() {
    let mut edit = sample(false);
    edit.set_tracking(true).unwrap();
    edit.split_paragraph(DocPos::new(0, 3)).unwrap();
    edit.decide_changes(None, false).unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "one two");
    edit.apply_run_format(
        DocRange::new(DocPos::default(), DocPos::new(0, 3)),
        &RunFormatPatch {
            bold: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!Review::new(edit.document(), View::All).entries.is_empty());
    edit.decide_changes(None, false).unwrap();
    assert!(Review::new(edit.document(), View::All).entries.is_empty());
}

#[test]
fn multi_paragraph_change_is_one_history_step() {
    for odt in [false, true] {
        let mut edit = sample(odt);
        edit.split_paragraph(DocPos::new(0, 3)).unwrap();
        edit.set_tracking(true).unwrap();
        let original = edit.full_text();
        edit.replace_selection(
            DocRange::new(DocPos::new(0, 1), DocPos::new(1, 2)),
            "X",
            None,
        )
        .unwrap();
        assert!(edit.undo());
        assert_eq!(edit.full_text(), original);
        assert!(edit.redo());
        let mut edit = reopen(&edit, odt);
        edit.decide_changes(None, false).unwrap();
        assert_eq!(edit.full_text(), original);
    }
}
#[test]
fn odt_break_and_format_decisions_survive_reopen() {
    let mut edit = sample(true);
    edit.set_tracking(true).unwrap();
    edit.split_paragraph(DocPos::new(0, 3)).unwrap();
    let mut edit = reopen(&edit, true);
    assert_eq!(edit.block_count(), 2);
    edit.decide_changes(None, false).unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "one two");
    edit.apply_run_format(
        DocRange::new(DocPos::default(), DocPos::new(0, 3)),
        &RunFormatPatch {
            bold: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    let mut edit = reopen(&edit, true);
    assert!(!Review::new(edit.document(), View::All).entries.is_empty());
    edit.decide_changes(None, false).unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "one two");
    edit.apply_paragraph_format(
        0,
        0,
        &nosos_core::edit::ParaFormatPatch {
            rtl: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    let mut edit = reopen(&edit, true);
    edit.decide_changes(None, true).unwrap();
    assert!(Review::new(edit.document(), View::All).entries.is_empty());
}
