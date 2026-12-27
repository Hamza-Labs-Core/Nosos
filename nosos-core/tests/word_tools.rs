// SPDX-License-Identifier: MPL-2.0
use nosos_core::edit::{DocPos, DocRange, EditSession, SortKey, SortKind};
use nosos_core::mail::{envelope, labels, Sheet, ENVELOPES, SHEETS};
use nosos_core::write::{write_docx, write_template};
use nosos_core::{layout_for_editing, Block, Document, TextFrame};
use std::io::{Cursor, Read};

fn session(s: &str, rtl: bool) -> EditSession {
    let mut e = EditSession::new_blank(rtl);
    e.replace_selection(DocRange::collapsed(DocPos::new(0, 0)), s, None)
        .unwrap();
    e
}

fn part(bytes: &[u8], path: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(path).unwrap().read_to_string(&mut out).unwrap();
    out
}

fn paragraph(doc: &Document, i: usize) -> &nosos_core::Paragraph {
    let Block::Paragraph(p) = &doc.blocks[i] else {
        panic!()
    };
    p
}

#[test]
fn named_parts_survive_template_and_document_edits() {
    let mut e = session("Letter", false);
    let fragment = session("مع التحية\nA & B", true);
    e.save_block("A & B", fragment.document()).unwrap();
    assert!(e.undo());
    assert!(e.block_names().unwrap().is_empty());
    assert!(e.redo());
    let template = write_template(e.document(), false).unwrap();
    assert!(part(&template, "word/glossary/document.xml").contains("w:docPartBody"));
    assert!(part(&template, "word/_rels/document.xml.rels").contains("glossaryDocument"));
    let mut copy = EditSession::open(&template).unwrap();
    assert_eq!(copy.block_names().unwrap(), ["A & B"]);
    let blocks = copy.named_block("A & B").unwrap();
    copy.paste_blocks(DocRange::collapsed(DocPos::new(0, 6)), blocks)
        .unwrap();
    let bytes = write_docx(copy.document()).unwrap();
    let reopened = EditSession::open(&bytes).unwrap();
    assert!(reopened.full_text().contains("مع التحية"));
    assert_eq!(reopened.block_names().unwrap(), ["A & B"]);
    assert!(reopened.named_block("absent").is_err());
}

#[test]
fn six_distinct_covers_in_each_direction() {
    for rtl in [true, false] {
        let mut variants = std::collections::BTreeSet::new();
        for style in 0..6 {
            let mut doc = session("Body", rtl).document().clone();
            for (key, value) in [
                ("title", "Report"),
                ("subtitle", "March"),
                ("author", "ريم"),
                ("date", "2026"),
            ] {
                doc.field_properties.insert(key.into(), value.into());
            }
            let mut e = EditSession::from_document(doc);
            e.insert_cover(style, rtl).unwrap();
            for word in ["Report", "March", "ريم", if rtl { "٢٠٢٦" } else { "2026" }] {
                assert!(e.full_text().contains(word));
            }
            assert_eq!(paragraph(e.document(), 0).format.bidi, Some(rtl));
            let bytes = write_docx(e.document()).unwrap();
            assert!(variants.insert(part(&bytes, "word/document.xml")));
            let opened = EditSession::open(&bytes).unwrap();
            assert_eq!(layout_for_editing(opened.document()).unwrap().0.len(), 2);
            assert!(e.undo());
            assert_eq!(e.full_text(), "Body");
        }
    }
}

#[test]
fn three_keys_skip_header_and_convert_rtl() {
    let data="Title\tN\tDate\nالـتِين\t١\t2026-12-19\nبدر\t٢\t2025-01-01\nالبدر\t٢\t2024-01-01\nبدر\t١\t2023-01-01";
    let keys = [
        SortKey {
            column: 0,
            kind: SortKind::Text,
            descending: false,
        },
        SortKey {
            column: 1,
            kind: SortKind::Number,
            descending: true,
        },
        SortKey {
            column: 2,
            kind: SortKind::Date,
            descending: false,
        },
    ];
    let mut e = session(data, true);
    e.sort_blocks(0..5, &keys, true, true).unwrap();
    assert!(e.paragraph_text(1).unwrap().starts_with("البدر"));
    assert!(e.undo());
    e.text_to_table(0..5, '\t').unwrap();
    assert!(e.table(0).unwrap()[0][0].mirrored);
    e.sort_blocks(0..1, &keys, true, true).unwrap();
    let bytes = write_docx(e.document()).unwrap();
    assert!(part(&bytes, "word/document.xml").contains("bidiVisual"));
    let mut copy = EditSession::open(&bytes).unwrap();
    copy.table_to_text(0, ';').unwrap();
    assert_eq!(copy.paragraph_text(0).unwrap(), "Title;N;Date");
    assert_eq!(copy.paragraph_text(1).unwrap(), "البدر;٢;2024-01-01");
    assert!(copy.paragraph_text(4).unwrap().starts_with("الـتِين"));
    assert!(copy.undo());
    assert!(copy.table(0).is_some());
    assert!(e.undo() && e.undo());
    assert_eq!(e.paragraph_text(0).unwrap(), "Title\tN\tDate");
}

#[test]
fn word_fields_are_numeric_and_directional_on_both_save_paths() {
    for rtl in [false, true] {
        for (formula, expected) in [
            ("=SUM(ABOVE)", "4"),
            ("=AVERAGE(BELOW)", "6"),
            ("=COUNT(RIGHT)", "1"),
            ("=SUM(LEFT)", if rtl { "8" } else { "2" }),
            ("=SUM(RIGHT)", if rtl { "2" } else { "8" }),
        ] {
            let mut e = session(",٤,\n2,,8\n,6,", rtl);
            e.text_to_table(0..3, ',').unwrap();
            for patched in [false, true] {
                let mut copy = if patched {
                    EditSession::open(&write_docx(e.document()).unwrap()).unwrap()
                } else {
                    EditSession::from_document(e.document().clone())
                };
                copy.table_formula(0, 1, 1, formula).unwrap();
                let bytes = write_docx(copy.document()).unwrap();
                let xml = part(&bytes, "word/document.xml");
                assert!(
                    xml.contains(formula)
                        && (xml.contains("w:fldSimple") || xml.contains("w:instrText"))
                );
                let opened = EditSession::open(&bytes).unwrap();
                let r = &opened.table(0).unwrap()[1][1].paragraphs[0].runs[0];
                assert_eq!(r.text, expected);
                assert_eq!(r.format.field_code.as_deref().map(str::trim), Some(formula));
                assert!(copy.undo());
            }
        }
    }
}

#[test]
fn drop_cap_word_frame_round_trip_and_clear() {
    for (rtl, first, tail) in [
        (false, "A", "long paragraph"),
        (true, "العربية", " لغة جميلة"),
    ] {
        for mode in ["drop", "margin"] {
            let original = format!("{first}{tail}");
            let mut e = session(&original, rtl);
            let frame = TextFrame::cap(mode, 3, 80);
            e.set_text_frame(0, Some(frame.clone()), rtl).unwrap();
            assert_eq!(e.paragraph_text(0).unwrap(), first);
            let bytes = write_docx(e.document()).unwrap();
            let mut copy = EditSession::open(&bytes).unwrap();
            assert_eq!(
                paragraph(copy.document(), 0).format.text_frame.as_deref(),
                Some(&frame)
            );
            let (pages, lines) = layout_for_editing(copy.document()).unwrap();
            assert!(lines.len() >= 2);
            let bounds = |i: usize| pages[lines[i].page].lines[lines[i].line].bounds;
            assert!(bounds(0).h > bounds(1).h);
            assert!((bounds(0).y - bounds(1).y).abs() < 5.);
            copy.set_text_frame(0, None, false).unwrap();
            assert_eq!(copy.paragraph_text(0).unwrap(), original);
            assert!(
                !part(&write_docx(copy.document()).unwrap(), "word/document.xml")
                    .contains("framePr")
            );
            assert!(copy.undo());
        }
    }
}

#[test]
fn positioned_frame_preserves_word_units_and_excludes_text() {
    let mut e = session("Note\nBody text", false);
    let f = TextFrame {
        width: 2400,
        height: 960,
        x: 240,
        y: 40,
        h_space: 80,
        v_space: 60,
        wrap: "around".into(),
        ..Default::default()
    };
    e.set_text_frame(0, Some(f.clone()), false).unwrap();
    let bytes = write_docx(e.document()).unwrap();
    let opened = EditSession::open(&bytes).unwrap();
    assert_eq!(
        paragraph(opened.document(), 0).format.text_frame.as_deref(),
        Some(&f)
    );
    let (pages, _) = layout_for_editing(opened.document()).unwrap();
    assert!(pages[0].lines[1].bounds.x > pages[0].lines[0].bounds.x + 100.);
}

#[test]
fn stationery_has_physical_dimensions_and_logical_order() {
    for size in ENVELOPES {
        let doc = envelope(size, "From", "To", true).unwrap();
        let copy = EditSession::open(&write_docx(&doc).unwrap()).unwrap();
        assert!((copy.document().section.width - size[0] * 72. / 25.4).abs() < 0.1);
        assert!(copy.full_text().contains("To"));
    }
    let list =
        nosos_core::merge::Recipients::read(b"Name,City\nAna,Lima\nBen,Rome\n", "csv").unwrap();
    let addresses = list.addresses(&[0, 1], false).unwrap();
    for sheet in SHEETS {
        let doc = labels(sheet, &addresses, false, true).unwrap();
        let bytes = write_docx(&doc).unwrap();
        let xml = part(&bytes, "word/document.xml");
        assert!(xml.contains("bidiVisual") && xml.contains("trHeight") && xml.contains("fixed"));
        let copy = EditSession::open(&bytes).unwrap();
        let table = copy.table(0).unwrap();
        assert!(table[0][0].mirrored);
        assert_eq!(table[0][0].paragraphs[0].runs[0].text, "Ana");
        let (_, lines) = layout_for_editing(copy.document()).unwrap();
        let left = |i| {
            lines
                .iter()
                .filter_map(|l| l.cell)
                .find(|(r, c, _, _)| (*r, *c) == (0, i))
                .unwrap()
                .3
                .x
        };
        assert!(left(0) > left(1));
        let repeated = labels(sheet, &["Repeat".into()], true, false).unwrap();
        assert_eq!(
            EditSession::from_document(repeated)
                .full_text()
                .matches("Repeat")
                .count(),
            sheet.across * sheet.down
        );
    }
    let sheet = Sheet {
        across: 1,
        down: 1,
        ..SHEETS[0]
    };
    let doc = labels(sheet, &addresses, false, false).unwrap();
    assert_eq!(layout_for_editing(&doc).unwrap().0.len(), 2);
    assert!(labels(Sheet { across: 0, ..sheet }, &addresses, false, false).is_err());
}
