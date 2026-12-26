// SPDX-License-Identifier: MPL-2.0
#[path = "support/legacy.rs"]
mod fixture;
use fixture::{sample, DOC, TABLE};
use nosos_core::{edit::EditSession, error_kind, parse, write::write_docx, Block, ErrorKind};

#[test]
fn mixed_pieces_and_stories_survive_an_edit_and_docx_save() {
    let bytes = sample();
    let mut edit = EditSession::open(&bytes).unwrap();
    assert!(edit.full_text().contains("سلام"));
    assert!(edit.full_text().contains("عربي 😀 & <>"));
    let doc = edit.document();
    assert!(doc.origin.as_ref().unwrap().bytes().starts_with(b"PK"));
    assert!(!doc.has_macros());
    let Block::Paragraph(first) = &doc.blocks[0] else {
        panic!()
    };
    assert_eq!(first.format.bidi, Some(true));
    assert_eq!(&*first.format.list, "1");
    assert!(first
        .runs
        .iter()
        .any(|r| r.format.bold && r.text.contains("سلام")));
    let Block::Paragraph(second) = &doc.blocks[1] else {
        panic!()
    };
    assert!(second.runs.iter().any(|r| r.picture.is_some()));
    let Block::Table(rows) = &doc.blocks[2] else {
        panic!()
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].len(), 2);
    assert!(rows[0].iter().all(|c| c.mirrored));
    edit.insert_text(Default::default(), "test ", None, false)
        .unwrap();
    let saved = write_docx(edit.document()).unwrap();
    let reopened = EditSession::open(&saved).unwrap();
    assert!(reopened.full_text().contains("test "));
    let doc = reopened.document();
    assert!(doc
        .running
        .values()
        .flatten()
        .flat_map(|p| &p.runs)
        .any(|r| r.text == "Title"));
    assert!(doc
        .footnotes
        .iter()
        .flat_map(|p| &p.runs)
        .any(|r| r.text == "Note"));
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            std::path::Path::new(&folder).join("legacy-word.docx"),
            saved,
        )
        .unwrap();
    }
}

#[test]
fn alternate_table_and_western_codepage() {
    let mut b = sample();
    b[1024 + 256] = b'0';
    b[DOC + 11] = 0;
    b[DOC + 6..DOC + 8].copy_from_slice(&0x409u16.to_le_bytes());
    b[DOC + 1024..DOC + 1028].copy_from_slice(b"\x93Hi\x94");
    assert!(EditSession::open(&b).unwrap().full_text().contains("“Hi”"));
}

#[test]
fn chains_and_offsets_are_checked_before_following_them() {
    use ErrorKind::*;
    for (offset, value, kind) in [
        (512 + 4, 1, Corrupt),          // directory cycle
        (512 + 8, 2, Corrupt),          // WordDocument cycle
        (1024 + 256 + 68, 2, Corrupt),  // directory sibling cycle
        (19 * 512, 0, Corrupt),         // mini stream cycle
        (1024 + 256 + 116, 2, Corrupt), // overlapping streams
        (DOC + 10, 0x304, Unsupported),
        (DOC + 2, 0x65, Unsupported),
        (DOC + 76, u32::MAX, Limit),
        (DOC + 154 + 33 * 8, u32::MAX, Corrupt),
        (TABLE + 9, 0, Corrupt),
        (TABLE + 13, u32::MAX, Limit),
        (TABLE + 27, u32::MAX, Corrupt),
        (TABLE + 136, u32::MAX, Corrupt),
    ] {
        let mut b = sample();
        b[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(error_kind(parse(&b).unwrap_err()), kind, "offset {offset}");
    }
}

#[test]
fn truncations_and_mutations_do_not_panic() {
    let mut b = sample();
    for end in (0..b.len()).step_by(512) {
        assert!(parse(&b[..end]).is_err());
    }
    for at in (0..b.len()).step_by(103) {
        b[at] ^= 0xff;
        let _ = parse(&b);
        b[at] ^= 0xff;
    }
}

#[test]
fn a_simple_import_can_be_saved_as_opendocument() {
    let mut b = sample();
    // Keep the compressed Arabic paragraph only, with no auxiliary stories.
    b[DOC + 76..DOC + 88].fill(0);
    b[DOC + 76] = 5;
    for index in [12, 13] {
        b[DOC + 158 + index * 8..DOC + 162 + index * 8].fill(0);
    }
    b[DOC + 158 + 33 * 8] = 21;
    b[TABLE + 1] = 16;
    b[TABLE + 13..TABLE + 21].fill(0);
    b[TABLE + 15..TABLE + 19].copy_from_slice(&0x4000_0800u32.to_le_bytes());
    let doc = parse(&b).unwrap();
    let saved = nosos_core::write::write_odt(&doc).unwrap();
    assert!(EditSession::open(&saved)
        .unwrap()
        .full_text()
        .contains("سلام"));
}
