// SPDX-License-Identifier: MPL-2.0
//! What an RTF file would not keep of a document is known before it is
//! written, and nothing is said of a document it keeps whole.
use nosos_core::{
    edit::{DocPos, EditSession},
    parse,
    rtf::{self, rtf_losses, RtfLoss},
    Block, Document, ListStyle, Paragraph, Script,
};

#[path = "support/rich.rs"]
mod rich;

/// Nothing is lost.
const NONE: [RtfLoss; 0] = [];

fn first(doc: &mut Document) -> &mut Paragraph {
    let Some(Block::Paragraph(p)) = doc.blocks.first_mut() else {
        panic!("expected a paragraph")
    };
    p
}
fn cell(doc: &mut Document) -> &mut nosos_core::Cell {
    let table = doc.blocks.iter_mut().find_map(|b| match b {
        Block::Table(rows) => Some(rows),
        _ => None,
    });
    &mut table.unwrap()[0][0]
}

#[test]
fn a_report_loses_each_thing_that_rtf_has_no_place_for() {
    let doc = parse(&rich::report()).unwrap();
    assert_eq!(
        rtf_losses(&doc),
        [
            RtfLoss::Headers,
            RtfLoss::Fields,
            RtfLoss::Notes,
            RtfLoss::Comments,
            RtfLoss::Changes,
            RtfLoss::Drawings,
            RtfLoss::Equations,
        ]
    );
    // It is true of the file: read again, it has nothing left to lose.
    let read = parse(&rtf::write(&doc).unwrap()).unwrap();
    assert_eq!(rtf_losses(&read), NONE);
    let text = EditSession::from_document(read).full_text();
    assert!(!text.contains("canary"), "{text}");
}

#[test]
fn each_thing_is_named_alone() {
    use rich::*;
    for (body, parts, lost) in [
        (HEADED, &[HEADER_PART][..], RtfLoss::Headers),
        (PAGE, &[], RtfLoss::Fields),
        (CONTENTS, &[], RtfLoss::Fields),
        (REFERENCE, &[], RtfLoss::Fields),
        (FOOTNOTE, &[FOOTNOTES_PART], RtfLoss::Notes),
        (ENDNOTE, &[ENDNOTES_PART], RtfLoss::Notes),
        (COMMENT, &[COMMENTS_PART], RtfLoss::Comments),
        (CHANGES, &[], RtfLoss::Changes),
        (FLOATING, &[], RtfLoss::Drawings),
        (SHAPE, &[], RtfLoss::Drawings),
        (EQUATION, &[], RtfLoss::Equations),
    ] {
        let doc = parse(&docx(&format!("{PLAIN}{body}"), parts)).unwrap();
        assert_eq!(rtf_losses(&doc), [lost], "{body}");
    }
}

/// A change to a document, and what it makes an RTF file lose.
type Change = (fn(&mut Document), RtfLoss);

#[test]
fn what_is_made_in_the_editor_counts_as_well() {
    let look: [Change; 14] = [
        (|d| first(d).runs[0].format.control = 1, RtfLoss::Forms),
        (
            |d| first(d).runs[0].format.link = Some("https://example.org".into()),
            RtfLoss::Links,
        ),
        (|d| d.section.columns = Some(2), RtfLoss::Layout),
        (
            |d| std::mem::swap(&mut d.section.width, &mut d.section.height),
            RtfLoss::Layout,
        ),
        (|d| d.sections.push((1, d.section.clone())), RtfLoss::Layout),
        (|d| first(d).format.page_break = true, RtfLoss::Layout),
        (|d| first(d).format.heading = 1, RtfLoss::Headings),
        (
            |d| {
                let mut list = ListStyle::default();
                list.levels[0].format = "upperRoman".into();
                list.levels[0].text = "%1.".into();
                d.lists.insert("7".into(), list);
                first(d).format.list = "7".into()
            },
            RtfLoss::Lists,
        ),
        (|d| cell(d).fill = Some([9, 9, 9]), RtfLoss::Tables),
        (|d| cell(d).span = 2, RtfLoss::Tables),
        (|d| cell(d).mirrored = true, RtfLoss::Tables),
        (|d| first(d).runs[0].format.hidden = true, RtfLoss::Hidden),
        (|d| first(d).runs[0].format.caps = true, RtfLoss::Formatting),
        (
            |d| first(d).runs[0].format.script = Script::Above,
            RtfLoss::Formatting,
        ),
    ];
    let simple = parse(&rich::docx(rich::SIMPLE, &[])).unwrap();
    for (n, (change, lost)) in look.into_iter().enumerate() {
        let mut doc = simple.clone();
        change(&mut doc);
        assert_eq!(rtf_losses(&doc), [lost], "{n}");
        let read = parse(&rtf::write(&doc).unwrap()).unwrap();
        assert_eq!(rtf_losses(&read), NONE, "{n}");
    }
}

#[test]
fn macros_are_named() {
    let bytes = rich::with_macros(rich::docx(rich::PLAIN, &[]));
    let doc = parse(&bytes).unwrap();
    assert_eq!(rtf_losses(&doc), [RtfLoss::Macros]);
}

#[test]
fn a_simple_document_loses_nothing() {
    let mut simple = parse(&rich::docx(rich::SIMPLE, &[])).unwrap();
    assert_eq!(rtf_losses(&simple), NONE);
    // A header with nothing in it is no loss, and neither is a Letter page.
    let mut empty = Paragraph::clone(first(&mut simple));
    empty.runs.clear();
    simple.header.push(empty);
    (simple.section.width, simple.section.height) = (612., 792.);
    assert_eq!(rtf_losses(&simple), NONE);
    for rtl in [false, true] {
        assert_eq!(rtf_losses(EditSession::new_blank(rtl).document()), NONE);
    }
    // Neither do lists, cells and pictures in the line, as RTF has them.
    let read = parse(br"{\rtf1\pard\ls1{\listtext\bullet\tab}item\par\pard\ls2{\listtext 1.\tab}number\par\trowd\cellx1440\cellx4320\pard\intbl A\cell\pard\intbl B\cell\row\pard{\pict\pngblip\picwgoal720\pichgoal360 89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c020000000b4944415478da6364f80f00010501012718e3660000000049454e44ae426082}\par}").unwrap();
    assert_eq!(rtf_losses(&read), NONE);
}

/// Another program's RTF file with this in it loses one thing when it is saved
/// over, before and after an edit, and the file that is written has none of it.
fn is_lost(body: &str, lost: RtfLoss) {
    let doc = parse(rich::rtf(body).as_bytes()).unwrap();
    assert_eq!(rtf_losses(&doc), [lost], "{body}");
    let mut edit = EditSession::from_document(doc);
    edit.insert_text(DocPos::new(0, 0), "A", None, false)
        .unwrap();
    assert_eq!(rtf_losses(edit.document()), [lost], "{body}");
    assert!(edit.undo());
    assert_eq!(rtf_losses(edit.document()), [lost], "{body}");
    let read = parse(&rtf::write(edit.document()).unwrap()).unwrap();
    assert_eq!(rtf_losses(&read), NONE, "{body}");
    let text = EditSession::from_document(read).full_text();
    assert!(text.starts_with("letter") && text.contains("end"), "{text}");
    assert!(!text.contains("canary"), "{text}");
}
/// Nothing of this is worth a question.
fn is_kept(body: &str) {
    let doc = parse(rich::rtf(body).as_bytes()).unwrap();
    assert_eq!(rtf_losses(&doc), NONE, "{body}");
}

#[test]
fn what_was_not_read_from_an_rtf_file_is_lost_when_it_is_saved_over() {
    for (body, lost) in [
        (r"{\header\pard canary\par}", RtfLoss::Headers),
        (r"{\footerf\pard\u1587?\par}", RtfLoss::Headers),
        // The number in a header is one of its things, not another.
        (
            r"{\footer\pard{\field{\*\fldinst PAGE }{\fldrslt 1}}\par}",
            RtfLoss::Headers,
        ),
        (r"{\headerr\pard\chpgn\par}", RtfLoss::Headers),
        (r"{\field{\*\fldinst PAGE }{\fldrslt 1}}", RtfLoss::Fields),
        (r"{\field{\fldinst PAGE }{\fldrslt 1}}", RtfLoss::Fields),
        (
            r"{\field{\*\fldinst{\b0  TOC \\o }}{\fldrslt Scope}}",
            RtfLoss::Fields,
        ),
        (
            r#"{\field{\*\fldinst{\rtlch  HYPERLINK "https://example.org" }{\*\datafield 00}}{\fldrslt there}}"#,
            RtfLoss::Links,
        ),
        (
            r"{\*\bkmkstart scope}text{\*\bkmkend scope}",
            RtfLoss::Links,
        ),
        (
            r"{\field{\*\fldinst{FORMTEXT}{\*\formfield{\fftype0}}}{\fldrslt name}}",
            RtfLoss::Forms,
        ),
        (
            r"{\shp{\*\shpinst\shpleft0{\sp{\sn shapeType}{\sv 1}}}{\shprslt canary}}",
            RtfLoss::Drawings,
        ),
        (
            r"{\object\objemb{\*\objdata 0105}{\result canary}}",
            RtfLoss::Drawings,
        ),
        // A picture of a kind that is not read, and one for old programs alone.
        (
            r"{\pict\wmetafile8\picwgoal20\pichgoal20 0100}",
            RtfLoss::Drawings,
        ),
        (r"{\nonshppict{\pict\wmetafile8 0100}}", RtfLoss::Drawings),
        (
            r"{\*\atnid R}{\*\atnauthor Reviewer}{\*\annotation\pard canary}",
            RtfLoss::Comments,
        ),
        (r"noted{\*\footnote\pard canary}", RtfLoss::Notes),
        (r"noted{\footnote\pard note}", RtfLoss::Notes),
        (r"{\*\mmath{\*\moMath{\mr x}}}", RtfLoss::Equations),
        (r"{\*\revtbl{Unknown;}{Reviewer;}}", RtfLoss::Changes),
        (r"{\revised\revauth1 new}", RtfLoss::Changes),
        (r"{\deleted\revauthdel1 old}", RtfLoss::Changes),
    ] {
        is_lost(body, lost)
    }
    let all = [
        r"{\header canary}{\shp{\*\shpinst}}",
        r"{\field{\*\fldinst PAGE}{\fldrslt 1}}{\*\annotation canary}",
    ];
    let doc = parse(rich::rtf(&all.concat()).as_bytes()).unwrap();
    assert_eq!(
        rtf_losses(&doc),
        [
            RtfLoss::Headers,
            RtfLoss::Fields,
            RtfLoss::Comments,
            RtfLoss::Drawings
        ]
    );
}

#[test]
fn what_word_puts_into_every_rtf_file_is_no_loss() {
    let doc = parse(rich::rtf(rich::WORD_RTF).as_bytes()).unwrap();
    assert_eq!(rtf_losses(&doc), NONE);
    let text = EditSession::from_document(doc).full_text();
    assert!(text.contains("letter") && text.contains('\u{fffc}'));
    assert!(!text.contains("canary"), "{text}");
}

#[test]
fn a_change_by_way_of_a_package_does_not_forget_what_was_not_read() {
    let doc = parse(rich::rtf(r"{\header canary}").as_bytes()).unwrap();
    let mut edit = EditSession::from_document(doc);
    let told = |edit: &EditSession| rtf_losses(edit.document()).contains(&RtfLoss::Headers);
    edit.set_tracking(true).unwrap();
    assert!(told(&edit));
    assert!(edit.undo());
    assert!(told(&edit));
    assert!(edit.redo());
    assert!(told(&edit));
}

#[test]
fn hidden_text_of_an_rtf_file_is_known() {
    is_lost(r"{\v secret}", RtfLoss::Hidden);
    is_lost(r"\v secret\v0  shown", RtfLoss::Hidden);
    for body in [r"{\v0 visible}", r"{\v}", r"{\v\plain visible}"] {
        is_kept(body)
    }
}

#[test]
fn the_look_of_a_table_in_an_rtf_file_is_known() {
    const COLOR: &str = r"{\colortbl;\red200\green200\blue200;}";
    // What is said of a row, and of its one cell.
    let table = |look: &str| format!(r"{COLOR}\trowd{look}\cellx1440\pard\intbl A\cell\row");
    for look in [
        r"\trhdr",
        r"\rtlrow",
        r"\clmgf",
        r"\clmrg",
        r"\clvmgf",
        r"\clvmrg",
        r"\clcbpat1",
        r"\clcfpat1",
        r"\clcbpatraw1",
        r"\clshdng2500",
        r"\clshdngraw2500",
        r"\clbrdrt\brdrs\brdrw10",
        r"\clbrdrb\brdrdb",
        r"\clbrdrl\brdrw15",
        r"\trbrdrt\brdrs\brdrw10\brdrcf1",
        r"\trbrdrh\brdrth",
        // One side without a line does not speak for the next.
        r"\clbrdrt\brdrnone\clbrdrb\brdrs",
    ] {
        is_lost(&table(look), RtfLoss::Tables)
    }
    for look in [
        "",
        r"\ltrrow\trgaph108\trleft-108\trpaddl108\trpaddfl3",
        r"\trhdr0\rtlrow0",
        r"\clcbpat0\clcfpat0\clshdng0\clshdrawnil",
        // A colour that the file does not have.
        r"\clcbpat7",
        r"\trgaph108\clbrdrt\brdrnone\clbrdrb\brdrnone\clcbpat0",
        r"\clbrdrt\brdrnil\clbrdrl\brdrw0\brdrcf1",
        // Word says this of each side of a cell without lines.
        r"\clbrdrt\brdrtbl\clbrdrl\brdrtbl\clbrdrb\brdrtbl\clbrdrr\brdrtbl",
    ] {
        is_kept(&table(look))
    }
    // The line of a paragraph is not the line of a table.
    is_kept(r"\trowd\clbrdrt\cellx1440\pard\intbl\brdrt\brdrs\brdrw10 A\cell\row");
}

#[test]
fn a_picture_for_old_programs_is_the_twin_of_the_one_right_before_it() {
    const NEW: &str = r"{\*\shppict{\pict\pngblip\picwgoal720\pichgoal360 89504e470d0a1a0a}}";
    const OLD: &str = r"{\nonshppict{\pict\wmetafile8 0100}}";
    const STARRED: &str = r"{\*\nonshppict{\pict\wmetafile8 0100}}";
    for body in [
        format!("{NEW}{OLD}"),
        format!("{NEW}\r\n{OLD}"),
        format!("{NEW}{STARRED}"),
        format!("{NEW}{OLD}{NEW}{OLD}"),
        format!(r"{{\b {NEW}{OLD}}}"),
        NEW.to_string(),
    ] {
        is_kept(&body)
    }
    for body in [
        OLD.to_string(),
        STARRED.to_string(),
        format!("{NEW}between{OLD}"),
        format!(r"{NEW}\tab{OLD}"),
        format!(r"{NEW}\par{OLD}"),
        format!(r"{NEW}{{\b hi}}{OLD}"),
        format!("{NEW}{{{OLD}}}"),
        format!("{{{NEW}}}{OLD}"),
        format!("{NEW}{OLD}{OLD}"),
        format!(r"{{\*\shppict}}{OLD}"),
        format!(r"{{\*\shppict{{\pict\wmetafile8 0100}}}}{OLD}"),
        // A picture in the text has no twin.
        format!(r"{{\pict\pngblip 89504e470d0a1a0a}}{OLD}"),
    ] {
        is_lost(&body, RtfLoss::Drawings)
    }
}

/// A document whose first paragraph is in a list as the editor makes it.
fn listed(kind: &str) -> Document {
    let mut edit = EditSession::from_document(parse(&rich::docx(rich::SIMPLE, &[])).unwrap());
    edit.set_list(0, 0, kind).unwrap();
    edit.document().clone()
}
fn list(doc: &mut Document) -> &mut ListStyle {
    let name = first(doc).format.list.clone();
    doc.lists.get_mut(&name).unwrap()
}

#[test]
fn the_header_row_of_a_table_is_lost() {
    let mut doc = parse(&rich::docx(rich::SIMPLE, &[])).unwrap();
    cell(&mut doc).header_row = true;
    assert_eq!(rtf_losses(&doc), [RtfLoss::Tables]);
}

#[test]
fn a_list_that_does_not_start_at_one_is_lost() {
    let mut doc = listed("decimal");
    assert_eq!(rtf_losses(&doc), NONE);
    for start in [0, 5] {
        list(&mut doc).levels[0].start = start;
        assert_eq!(rtf_losses(&doc), [RtfLoss::Lists], "{start}");
    }
}

#[test]
fn bullets_other_than_the_usual_ones_are_lost() {
    for level in 0..9 {
        let mut doc = listed("bullet");
        first(&mut doc).format.level = level;
        assert_eq!(rtf_losses(&doc), NONE, "{level}");
    }
    for mark in ["✓", "→", "★"] {
        let mut doc = listed("bullet");
        list(&mut doc).levels[0].text = mark.into();
        assert_eq!(rtf_losses(&doc), [RtfLoss::Lists], "{mark}");
    }
    let mut doc = listed("bullet");
    list(&mut doc).levels[0].after_text = r#"<w:lvlPicBulletId w:val="0"/>"#.into();
    assert_eq!(rtf_losses(&doc), [RtfLoss::Lists]);
}

#[test]
fn the_bullets_word_makes_are_usual_ones() {
    let level = |i: usize, font: &str, mark: &str| {
        format!(
            r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="{mark}"/><w:lvlJc w:val="left"/><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/></w:rPr></w:lvl>"#
        )
    };
    let numbering = |marks: [(&str, &str); 3]| {
        let levels: String = marks
            .iter()
            .enumerate()
            .map(|(i, (font, mark))| level(i, font, mark))
            .collect();
        let inner = format!(
            r#"<w:abstractNum w:abstractNumId="0">{levels}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#
        );
        // A part has text that lives as long as the program.
        let inner: &'static str = Box::leak(inner.into_boxed_str());
        ("numbering", "numbering", "numbering", inner)
    };
    let body: String = (0..3)
        .map(|i| {
            format!(
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{i}"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p>"#
            )
        })
        .collect();
    let usual = [
        ("Symbol", "&#xF0B7;"),
        ("Courier New", "o"),
        ("Wingdings", "&#xF0A7;"),
    ];
    let doc = parse(&rich::docx(&body, &[numbering(usual)])).unwrap();
    assert!(!doc.lists.is_empty());
    assert_eq!(rtf_losses(&doc), NONE);
    // The same place in the font of signs is another sign there.
    let mut ticks = usual;
    ticks[0] = ("Wingdings", "&#xF0FC;");
    let doc = parse(&rich::docx(&body, &[numbering(ticks)])).unwrap();
    assert_eq!(rtf_losses(&doc), [RtfLoss::Lists]);
}

#[test]
fn a_list_with_both_bullets_and_numbers_is_lost() {
    let mut doc = listed("decimal");
    list(&mut doc).levels[1].format = "bullet".into();
    list(&mut doc).levels[1].text = "◦".into();
    assert_eq!(rtf_losses(&doc), NONE);
    let mut inner = first(&mut doc).clone();
    inner.format.level = 1;
    doc.blocks.push(Block::Paragraph(Box::new(inner)));
    assert_eq!(rtf_losses(&doc), [RtfLoss::Lists]);
}
