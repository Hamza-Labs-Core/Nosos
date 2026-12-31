// SPDX-License-Identifier: MPL-2.0
//! Content controls for text, pictures and sections that repeat: made, filled,
//! locked, saved and read again, with what Nosos does not know left alone.
#[path = "support/rich.rs"]
mod rich;
use nosos_core::{
    edit::{DocPos, DocRange, EditSession},
    parse,
    scholar::{ContentControl, ContentKind},
    write::{write_docx, write_odt},
};
use std::io::{Cursor, Read};

const LOCKED: &str = "the content control is locked";
/// A picture of one point.
const PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54,
    0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0,
    0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn part(edit: &EditSession, name: &str) -> String {
    let bytes = write_docx(edit.document()).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    roxmltree::Document::parse(&text).unwrap();
    text
}
fn main_part(edit: &EditSession) -> String {
    part(edit, "word/document.xml")
}
fn reopened(edit: &EditSession) -> EditSession {
    EditSession::open(&write_docx(edit.document()).unwrap()).unwrap()
}
// The CI Open XML SDK validator reads these.
fn validate(edit: &EditSession, name: &str) {
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join(format!("content-{name}.docx"));
        std::fs::write(path, write_docx(edit.document()).unwrap()).unwrap();
    }
}
fn all(edit: &EditSession) -> Vec<ContentControl> {
    edit.content_controls(None).unwrap().0
}
fn at(block: usize) -> DocRange {
    DocRange::collapsed(DocPos::new(block, 0))
}
fn new(kind: ContentKind, text: &str) -> ContentControl {
    ContentControl {
        kind,
        title: "Client & Co".into(),
        tag: "client".into(),
        text: text.into(),
        ..Default::default()
    }
}

#[test]
fn text_controls_are_made_filled_and_saved() {
    for (arabic, kind) in [
        (false, ContentKind::Rich),
        (true, ContentKind::Rich),
        (false, ContentKind::Plain),
        (true, ContentKind::Plain),
    ] {
        let mut edit = EditSession::new_blank(arabic);
        edit.insert_content(at(0), &new(kind, ""), None).unwrap();
        let made = reopened(&edit);
        let own = &all(&made)[0];
        assert_eq!(own.kind, kind);
        assert_eq!((&*own.title, &*own.tag), ("Client & Co", "client"));
        // Without a text it says what to write there.
        assert!(own.prompt);
        let words = if arabic { "انقر" } else { "Click or tap" };
        assert!(own.text.starts_with(words), "{}", own.text);
        assert!(main_part(&made).contains("<w:showingPlcHdr/>"));

        let mut edit = made;
        let mut form = own_form(&edit, 0);
        form.text = "شركة A".into();
        form.prompt = false;
        edit.change_content(0, &form).unwrap();
        assert_eq!(edit.full_text(), "شركة A");
        let saved = reopened(&edit);
        assert_eq!(all(&saved)[0], form);
        assert!(!main_part(&saved).contains("showingPlcHdr"));
        assert_eq!(
            main_part(&saved).contains("<w:text"),
            kind == ContentKind::Plain
        );
        validate(&edit, &format!("text-{arabic}-{kind:?}"));

        // One step each, back and forth.
        assert!(edit.undo());
        assert!(all(&edit)[0].prompt);
        assert!(edit.redo());
        assert_eq!(edit.full_text(), "شركة A");
    }
}
fn own_form(edit: &EditSession, index: usize) -> ContentControl {
    all(edit)[index].clone()
}

#[test]
fn a_plain_control_has_lines_only_when_it_may() {
    let mut edit = EditSession::new_blank(false);
    let mut form = new(ContentKind::Plain, "one\ntwo");
    assert!(edit.insert_content(at(0), &form, None).is_err());
    form.lines = true;
    edit.insert_content(at(0), &form, None).unwrap();
    let main = main_part(&edit);
    assert!(main.contains(r#"<w:text w:multiLine="1"/>"#) && main.contains("<w:br/>"));
    assert_eq!(all(&reopened(&edit))[0].text, "one\ntwo");
}

#[test]
fn typing_over_the_prompt_answers_it() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_content(at(0), &new(ContentKind::Rich, ""), None)
        .unwrap();
    edit.insert_text(DocPos::new(0, 3), "XY", None, false)
        .unwrap();
    let saved = reopened(&edit);
    assert!(all(&saved)[0].text.starts_with("CliXYck"));
    assert!(!all(&saved)[0].prompt);
    assert_eq!(all(&saved)[0].title, "Client & Co");
}

#[test]
fn locks_hold_and_can_be_taken_off() {
    let mut edit = EditSession::new_blank(false);
    let mut form = new(ContentKind::Rich, "fixed");
    form.keep = true;
    form.fixed = true;
    edit.insert_content(at(0), &form, None).unwrap();
    assert!(main_part(&edit).contains(r#"<w:lock w:val="sdtContentLocked"/>"#));
    assert_eq!(edit.unwrap_content(0), Err(LOCKED));
    form.text = "other".into();
    assert_eq!(edit.change_content(0, &form), Err(LOCKED));
    assert_eq!(edit.full_text(), "fixed");
    // Without the lock on the text it can be written, and the control stays.
    form.fixed = false;
    edit.change_content(0, &form).unwrap();
    assert_eq!(edit.full_text(), "other");
    assert!(main_part(&edit).contains(r#"<w:lock w:val="sdtLocked"/>"#));
    assert_eq!(edit.unwrap_content(0), Err(LOCKED));
    form.keep = false;
    edit.change_content(0, &form).unwrap();
    edit.unwrap_content(0).unwrap();
    assert_eq!(edit.full_text(), "other");
    assert!(all(&edit).is_empty() && !main_part(&edit).contains("<w:sdt>"));
    assert!(edit.undo());
    assert_eq!(all(&edit).len(), 1);
}

#[test]
fn an_equation_in_a_locked_control_stays() {
    let math = |lock: &str| {
        format!(
            r#"<w:p><w:sdt><w:sdtPr><w:id w:val="5"/>{lock}</w:sdtPr><w:sdtContent><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:sdtContent></w:sdt></w:p>"#
        )
    };
    let locked = math(r#"<w:lock w:val="contentLocked"/>"#);
    let mut edit = EditSession::open(&rich::docx(&locked, &[])).unwrap();
    let before = main_part(&edit);
    let place = DocPos::default();
    assert_eq!(edit.set_equation(place, "y", false, false), Err(LOCKED));
    assert_eq!(main_part(&edit), before);
    assert!(!edit.can_undo());
    let mut edit = EditSession::open(&rich::docx(&math(""), &[])).unwrap();
    edit.set_equation(place, "y", false, false).unwrap();
    assert!(main_part(&edit).contains("<m:t>y</m:t>"));
}

#[test]
fn a_new_equation_does_not_go_into_a_locked_control() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let math = "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>";
    let around = |lock: &str, inside: &str| {
        format!(
            r#"<w:sdt><w:sdtPr><w:id w:val="5"/><w:lock w:val="{lock}"/></w:sdtPr><w:sdtContent>{inside}</w:sdtContent></w:sdt>"#
        )
    };
    let line = |inside: &str| format!("<w:p>{inside}</w:p>");
    let plain = line(&run("free"));
    for lock in ["contentLocked", "sdtContentLocked"] {
        let block = |inside: &str| format!("{plain}{}{plain}", around(lock, inside));
        let inline = |inside: &str| format!("{plain}{}{plain}", line(&around(lock, inside)));
        let deep = around("sdtLocked", &line(&run("held")));
        for (what, body, places) in [
            ("text", block(&line(&run("held"))), &[0, 2, 4][..]),
            ("an empty line", block("<w:p/>"), &[0][..]),
            ("an equation", block(&line(math)), &[0][..]),
            (
                "text before an equation",
                block(&line(&(run("held") + math))),
                &[1, 4][..],
            ),
            ("a control in it", block(&deep), &[0, 2, 4][..]),
            ("text in a line", inline(&run("held")), &[2][..]),
            ("an equation in a line", inline(math), &[0][..]),
        ] {
            let mut edit = EditSession::open(&rich::docx(&body, &[])).unwrap();
            let before = main_part(&edit);
            for offset in places {
                for display in [false, true] {
                    let place = DocPos::new(1, *offset);
                    let done = edit.set_equation(place, "y", false, display);
                    assert_eq!(done, Err(LOCKED), "{lock}, {what}, {offset}");
                }
            }
            assert_eq!(main_part(&edit), before, "{lock}, {what}");
            assert!(!edit.can_undo(), "{lock}, {what}");
            // Outside of it there is room.
            edit.set_equation(DocPos::new(0, 2), "y", false, false)
                .unwrap();
            assert!(main_part(&edit).contains("<m:t>y</m:t>"));
        }
    }
    // A control that only has to stay takes one.
    let body = around("sdtLocked", &line(&run("open")));
    let mut edit = EditSession::open(&rich::docx(&body, &[])).unwrap();
    edit.set_equation(DocPos::new(0, 2), "y", false, false)
        .unwrap();
    assert!(main_part(&edit).contains("<m:t>y</m:t>"));
}

#[test]
fn an_item_with_a_lock_in_it_is_not_removed() {
    let control = |id: usize, own: &str, inside: &str| {
        format!(
            r#"<w:sdt><w:sdtPr><w:id w:val="{id}"/>{own}</w:sdtPr><w:sdtContent>{inside}</w:sdtContent></w:sdt>"#
        )
    };
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    const ITEM: &str = "<w15:repeatingSectionItem/>";
    for lock in ["sdtLocked", "contentLocked", "sdtContentLocked"] {
        let lock = format!(r#"<w:lock w:val="{lock}"/>"#);
        let cell = |inside: &str| {
            format!(
                r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{inside}</w:tc></w:tr></w:tbl><w:p/>"#
            )
        };
        let own = control(20, &format!("{lock}<w:text/>"), &run("held"));
        let line = format!("<w:p>{own}</w:p>");
        let deep = format!("<w:p>{}</w:p>", control(21, "", &own));
        for (what, held) in [
            ("one in its text", control(7, ITEM, &line)),
            ("one in a control in it", control(7, ITEM, &deep)),
            ("one in a table in it", control(7, ITEM, &cell(&line))),
            (
                "its own",
                control(
                    7,
                    &format!("{lock}{ITEM}"),
                    &format!("<w:p>{}</w:p>", run("held")),
                ),
            ),
        ] {
            let free = |id: usize| control(id, ITEM, &format!("<w:p>{}</w:p>", run("free")));
            let items = format!("{}{held}{}", free(6), free(8));
            let body = control(5, "<w15:repeatingSection/>", &items).replacen(
                "<w:sdt>",
                r#"<w:sdt xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml">"#,
                1,
            );
            let file = rich::docx(&format!("{body}<w:p/>"), &[]);
            let mut edit = EditSession::open(&file).unwrap();
            let section = own_form(&edit, 0);
            assert_eq!((section.items, &section.held[..]), (3, &[1][..]), "{what}");
            let before = main_part(&edit);
            assert_eq!(edit.remove_item(0, 1), Err(LOCKED), "{what}");
            assert_eq!(main_part(&edit), before, "{what}");
            assert!(!edit.can_undo(), "{what}");
            // The items beside it can go.
            edit.remove_item(0, 2).unwrap();
            edit.remove_item(0, 0).unwrap();
            let left = own_form(&reopened(&edit), 0);
            assert_eq!((left.items, &left.held[..]), (1, &[0][..]), "{what}");
            assert!(main_part(&edit).contains(">held<"), "{what}");
        }
    }
}

#[test]
fn copies_with_one_number_keep_their_own_prompts() {
    let own = |text: &str| {
        format!(
            r#"<w:p><w:sdt><w:sdtPr><w:id w:val="5"/><w:showingPlcHdr/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>{text}</w:t></w:r></w:sdtContent></w:sdt></w:p>"#
        )
    };
    let body = own("Your name") + &own("Your city") + "<w:p/>";
    let mut edit = EditSession::open(&rich::docx(&body, &[])).unwrap();
    let whole = |block: usize| DocRange::new(DocPos::new(block, 0), DocPos::new(block, 9));
    let prompts = |edit: &EditSession| {
        let all = all(&reopened(edit));
        all.iter().map(|c| c.prompt).collect::<Vec<_>>()
    };
    edit.insert_text(DocPos::new(2, 0), "x", None, false)
        .unwrap();
    assert_eq!(prompts(&edit), [true, true]);
    // What the other one asks for is an answer here.
    edit.replace_selection(whole(0), "Your city", None).unwrap();
    assert_eq!(prompts(&edit), [false, true]);
    edit.replace_selection(whole(1), "Cairo", None).unwrap();
    assert_eq!(prompts(&edit), [false, false]);
}

#[test]
fn a_picture_control_starts_blank_and_takes_an_image() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_content(at(0), &new(ContentKind::Picture, ""), None)
        .unwrap();
    let own = own_form(&edit, 0);
    assert_eq!((own.kind, own.prompt), (ContentKind::Picture, true));
    assert!(main_part(&edit).contains("<w:picture/>"));
    validate(&edit, "blank-picture");
    edit.content_picture(0, &PNG).unwrap();
    let saved = reopened(&edit);
    let own = own_form(&saved, 0);
    assert_eq!((own.kind, own.prompt), (ContentKind::Picture, false));
    let bytes = write_docx(saved.document()).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut image = vec![];
    zip.by_name("word/media/NososContent2.png")
        .unwrap()
        .read_to_end(&mut image)
        .unwrap();
    assert_eq!(image, PNG);
    validate(&edit, "picture");
    assert!(edit.undo());
    assert!(own_form(&edit, 0).prompt);
    assert!(edit.content_picture(0, b"no picture").is_err());
    // A control with text is no place for one.
    let mut edit = EditSession::new_blank(false);
    edit.insert_content(at(0), &new(ContentKind::Rich, "a"), None)
        .unwrap();
    assert!(edit.content_picture(0, &PNG).is_err());
}

#[test]
fn a_repeating_section_gets_items_and_loses_them() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "First line", None, false)
        .unwrap();
    let next = edit.split_paragraph(DocPos::new(0, 10)).unwrap();
    edit.insert_text(next, "Second line", None, false).unwrap();
    let both = DocRange::new(DocPos::new(0, 0), next);
    edit.insert_content(both, &new(ContentKind::Repeating, ""), None)
        .unwrap();
    let mut edit = reopened(&edit);
    assert_eq!(edit.full_text(), "First line\nSecond line");
    let own = own_form(&edit, 0);
    assert_eq!((own.kind, own.items), (ContentKind::Repeating, 1));
    assert!(main_part(&edit).contains("w15:repeatingSectionItem"));

    edit.add_item(0, 0, true).unwrap();
    assert_eq!(
        edit.full_text(),
        "First line\nSecond line\nFirst line\nSecond line"
    );
    edit.add_item(0, 0, false).unwrap();
    assert_eq!(
        edit.full_text(),
        "First line\nSecond line\n\n\nFirst line\nSecond line"
    );
    let saved = reopened(&edit);
    assert_eq!(own_form(&saved, 0).items, 3);
    validate(&edit, "repeating");
    // Every control in the file has a number of its own.
    let main = main_part(&edit);
    let tree = roxmltree::Document::parse(&main).unwrap();
    let mut ids: Vec<&str> = tree
        .descendants()
        .filter(|n| n.tag_name().name() == "id")
        .filter_map(|n| n.attributes().find(|a| a.name() == "val"))
        .map(|a| a.value())
        .collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!((count, ids.len()), (4, 4));

    edit.remove_item(0, 1).unwrap();
    assert_eq!(own_form(&edit, 0).items, 2);
    edit.remove_item(0, 1).unwrap();
    // The last one stays.
    assert!(edit.remove_item(0, 0).is_err());
    assert_eq!(edit.full_text(), "First line\nSecond line");
    assert!(edit.undo() && edit.undo());
    assert_eq!(own_form(&edit, 0).items, 3);
    // Without the controls, the text of all items is there.
    edit.unwrap_content(0).unwrap();
    assert!(all(&edit).is_empty());
    assert_eq!(edit.full_text().matches("Second line").count(), 2);
}

/// A control of Word with settings that Nosos does not show.
const FOREIGN: &str = r#"<w:p><w:r><w:t xml:space="preserve">Name: </w:t></w:r><w:sdt><w:sdtPr><w:rPr><w:b/></w:rPr><w:alias w:val="Old"/><w:tag w:val="old"/><w:id w:val="-1234567"/><w:placeholder><w:docPart w:val="DefaultPlaceholder_1"/></w:placeholder><w:showingPlcHdr/><w15:color xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" w:val="FF0000"/><w:text/></w:sdtPr><w:sdtEndPr><w:rPr/></w:sdtEndPr><w:sdtContent><w:r><w:rPr><w:rStyle w:val="PlaceholderText"/></w:rPr><w:t>Write a name</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;

#[test]
fn settings_that_are_not_known_stay_in_the_file() {
    let mut edit = EditSession::open(&rich::docx(FOREIGN, &[])).unwrap();
    let (controls, current) = edit
        .content_controls(Some(DocPos::new(0, "Name: Wr".len())))
        .unwrap();
    assert_eq!(current, Some(0));
    assert!(controls[0].prompt);
    let before = edit.content_controls(Some(DocPos::new(0, 1))).unwrap();
    assert_eq!(before.1, None);
    let mut form = controls[0].clone();
    form.title = "New".into();
    form.text = "Ann".into();
    form.prompt = false;
    edit.change_content(0, &form).unwrap();
    let main = main_part(&edit);
    for kept in [
        r#"<w:id w:val="-1234567"/>"#,
        "DefaultPlaceholder_1",
        "w15:color",
        "<w:sdtEndPr>",
        r#"<w:tag w:val="old"/>"#,
    ] {
        assert!(main.contains(kept), "{kept} is not in {main}");
    }
    assert!(!main.contains("showingPlcHdr") && !main.contains(r#"w:val="Old""#));
    assert_eq!(edit.full_text(), "Name: Ann");
}

#[test]
fn what_a_control_holds_is_never_thrown_away_for_text() {
    let table = r#"<w:sdt><w:sdtPr><w:id w:val="9"/></w:sdtPr><w:sdtContent><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr/><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:sdtContent></w:sdt><w:p/>"#;
    let mut edit = EditSession::open(&rich::docx(table, &[])).unwrap();
    let mut form = own_form(&edit, 0);
    form.text = "gone".into();
    assert_eq!(
        edit.change_content(0, &form),
        Err("invalid content control")
    );
    assert!(main_part(&edit).contains("<w:tbl>") && !edit.can_undo());
}

#[test]
fn an_open_document_file_has_the_text_and_says_what_is_lost() {
    let mut edit = EditSession::new_blank(true);
    edit.insert_content(at(0), &new(ContentKind::Rich, "نص"), None)
        .unwrap();
    assert_eq!(edit.document().content_control_count(), 1);
    let odt = write_odt(edit.document()).unwrap();
    let doc = parse(&odt).unwrap();
    assert_eq!(doc.content_control_count(), 0);
    let mut edit = EditSession::from_document(doc);
    assert_eq!(edit.full_text(), "نص");
    // There is nothing to put a control into there.
    assert!(edit
        .insert_content(at(0), &new(ContentKind::Rich, ""), None)
        .is_err());
}
